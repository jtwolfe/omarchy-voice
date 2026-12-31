"""Which spelling `hyprctl dispatch` accepts on this machine.

Hyprland 0.56 with a Lua config wraps the dispatch argument as
``return hl.dispatch(<expr>)``. The classic words are then a syntax error
(``')' expected near '2'``). Exit 0 from ``hyprctl dispatch hl.dsp.no_op()``
is what selects Lua. A successful ``hyprctl version -j`` is what confirms
classic. A ``*.lua`` file in the Hypr config directory, and ``configProvider``
from ``hyprctl systeminfo``, are signals: when the self-test fails they
explain a fallback to classic, and they never select Lua on their own.

The Lua names are the ones the navigator inventory uses. ``hyprctl`` wants
the ``hl.dsp`` expression as one argv element, not a shell string.

    workspace N              hl.dsp.focus({ workspace = "N" })
    movetoworkspace N        hl.dsp.window.move({ workspace = "N" })
    movetoworkspacesilent N  hl.dsp.window.move({ workspace = "N", follow = false })
    killactive               hl.dsp.window.close()
    togglefloating           hl.dsp.window.float()
    fullscreen               hl.dsp.window.fullscreen()
    movefocus l|r|u|d        hl.dsp.focus({ direction = "left|right|up|down" })
    movewindow l|r|u|d       hl.dsp.window.move({ direction = "left|right|up|down" })
    focuswindow              hl.dsp.focus({ window = "class:X" })
    dpms                     hl.dsp.dpms()
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys

_DIRECTIONS = {
    "l": "left", "r": "right", "u": "up", "d": "down",
    "left": "left", "right": "right", "up": "up", "down": "down",
}
_FULLSCREEN_ARG = {"0", "1", "2"}
_DPMS_ARG = {"on", "off", "toggle"}


class Report:
    def __init__(self, dialect, detail):
        self.dialect = dialect
        self.detail = detail

    def __eq__(self, other):
        return isinstance(other, Report) and (self.dialect, self.detail) == (other.dialect, other.detail)

    def __repr__(self):
        return f"Report({self.dialect!r}, {self.detail!r})"


def hypr_config_dir(environ=None):
    environ = os.environ if environ is None else environ
    base = environ.get("XDG_CONFIG_HOME")
    if not base:
        home = environ.get("HOME") or ""
        base = str(pathlib.Path(home) / ".config")
    return pathlib.Path(base) / "hypr"


def decide_dialect(signals):
    """``noop_exit`` 0 selects Lua. Everything else stays classic."""
    if not signals.get("hyprctl"):
        return Report("classic", "classic; hyprctl absent")
    version = signals.get("version") or "unknown"
    provider = signals.get("config_provider") or "unknown"
    noop = signals.get("noop_exit")
    if noop == 0:
        return Report(
            "lua",
            f"lua; version {version}; configProvider {provider}; hl.dsp.no_op() exit 0",
        )
    if noop is None:
        return Report("classic", "classic; hl.dsp.no_op() did not run")
    if signals.get("lua_config") or provider == "lua":
        return Report(
            "classic",
            f"classic; lua config seen; hl.dsp.no_op() exit {noop}; fell back",
        )
    if signals.get("version_ok"):
        return Report(
            "classic",
            f"classic; hl.dsp.no_op() exit {noop}; hyprctl version -j ok",
        )
    return Report(
        "classic",
        f"classic; hl.dsp.no_op() exit {noop}; hyprctl version -j failed",
    )


def version_string(text):
    text = text or ""
    try:
        value = json.loads(text)
    except (json.JSONDecodeError, TypeError, ValueError):
        value = None
    if isinstance(value, dict):
        for key in ("version", "tag"):
            found = value.get(key)
            if isinstance(found, str):
                found = found.strip()
                if found.startswith("v"):
                    found = found[1:]
                if found:
                    return found[:40]
    for line in text.splitlines():
        line = line.strip()
        if line:
            return line[:40]
    return ""


def config_provider(text):
    for line in (text or "").splitlines():
        at = line.lower().find("configprovider")
        if at < 0:
            continue
        rest = line[at + len("configprovider"):].strip().lstrip(":= ")
        parts = rest.split()
        token = parts[0].strip(",") if parts else ""
        if token:
            return token[:40]
    return ""


def lua_config_present(config_dir):
    """A ``*.lua`` file directly in the Hypr config directory."""
    directory = pathlib.Path(config_dir)
    try:
        entries = list(directory.iterdir())
    except OSError:
        return False
    return any(entry.is_file() and entry.suffix == ".lua" for entry in entries)


def _call(run, argv):
    try:
        rc, out = run(argv)
    except OSError:
        return None, ""
    if not isinstance(rc, int):
        return None, ""
    return rc, out or ""


def probe(run, config_dir, hyprctl=True):
    """One dialect decision. ``run(argv)`` returns ``(returncode, stdout)``."""
    if not hyprctl:
        return decide_dialect({
            "hyprctl": False,
            "version_ok": False,
            "version": "",
            "lua_config": False,
            "config_provider": "",
            "noop_exit": None,
        })
    version_rc, version_out = _call(run, ["hyprctl", "version", "-j"])
    _info_rc, info_out = _call(run, ["hyprctl", "systeminfo"])
    noop_rc, _noop_out = _call(run, ["hyprctl", "dispatch", "hl.dsp.no_op()"])
    return decide_dialect({
        "hyprctl": True,
        "version_ok": version_rc == 0,
        "version": version_string(version_out) if version_rc == 0 else "",
        "lua_config": lua_config_present(config_dir),
        "config_provider": config_provider(info_out),
        "noop_exit": noop_rc,
    })


def _subprocess_run(argv):
    try:
        proc = subprocess.run(argv, capture_output=True, text=True, timeout=2)
    except subprocess.TimeoutExpired as exc:
        raise OSError("timed out") from exc
    return proc.returncode if proc.returncode is not None else 1, proc.stdout or ""


def live_probe(environ=None):
    environ = os.environ if environ is None else environ
    present = shutil.which("hyprctl", path=environ.get("PATH")) is not None
    return probe(_subprocess_run, hypr_config_dir(environ), hyprctl=present)


def _plain(value):
    """One argv token that cannot break out of a Lua string."""
    if not isinstance(value, str) or not value:
        return None
    if value.startswith("-"):
        return None
    if any(ch.isspace() or ord(ch) < 32 or ch in '"\\' for ch in value):
        return None
    return value


def _window_selector(value):
    token = _plain(value)
    if token is None:
        return None
    if ":" not in token:
        token = "class:" + token
    return token


def _shape_ok(verb, arg):
    if verb in {"killactive", "togglefloating"}:
        return arg is None
    if verb == "fullscreen":
        return arg is None or arg in _FULLSCREEN_ARG
    if verb == "dpms":
        return arg is None or arg in _DPMS_ARG
    if verb in {"workspace", "movetoworkspace", "movetoworkspacesilent"}:
        return _plain(arg) is not None
    if verb in {"movefocus", "movewindow"}:
        return arg in _DIRECTIONS
    if verb == "focuswindow":
        return _plain(arg) is not None
    return False


def lua_expr(verb, arg):
    """The ``hl.dsp`` expression, or None when this verb has no Lua form."""
    if not _shape_ok(verb, arg):
        return None
    if verb == "workspace":
        return f'hl.dsp.focus({{ workspace = "{_plain(arg)}" }})'
    if verb == "movetoworkspace":
        return f'hl.dsp.window.move({{ workspace = "{_plain(arg)}" }})'
    if verb == "movetoworkspacesilent":
        return f'hl.dsp.window.move({{ workspace = "{_plain(arg)}", follow = false }})'
    if verb == "killactive":
        return "hl.dsp.window.close()"
    if verb == "togglefloating":
        return "hl.dsp.window.float()"
    if verb == "fullscreen":
        return "hl.dsp.window.fullscreen()"
    if verb == "movefocus":
        return f'hl.dsp.focus({{ direction = "{_DIRECTIONS[arg]}" }})'
    if verb == "movewindow":
        return f'hl.dsp.window.move({{ direction = "{_DIRECTIONS[arg]}" }})'
    if verb == "focuswindow":
        return f'hl.dsp.focus({{ window = "{_window_selector(arg)}" }})'
    if verb == "dpms":
        return "hl.dsp.dpms()"
    return None


def dispatch_argv(dialect, verb, arg=None):
    """Argv for one phrase-table dispatch, or None when it must not run."""
    if arg == "":
        arg = None
    if not _shape_ok(verb, arg):
        return None
    if dialect == "classic":
        argv = ["hyprctl", "dispatch", verb]
        if arg is not None:
            argv.append(arg)
        return argv
    if dialect == "lua":
        expr = lua_expr(verb, arg)
        if expr is None:
            return None
        return ["hyprctl", "dispatch", expr]
    return None


def _first_line(text):
    for raw in (text or "").splitlines():
        line = "".join(ch for ch in raw if ch.isprintable()).strip()
        if line:
            return line[:200]
    return ""


def _run_hyprctl(argv):
    try:
        proc = subprocess.run(argv, capture_output=True, text=True, timeout=3)
    except subprocess.TimeoutExpired:
        return 1, "timed out"
    except OSError as exc:
        return 127, str(exc)
    source = proc.stderr or proc.stdout or ""
    return proc.returncode if proc.returncode is not None else 1, source


def run_dispatch(dialect, verb, arg=None, run=None):
    """Run one dispatch. The status is hyprctl's. Nothing is passed to a shell."""
    argv = dispatch_argv(dialect, verb, arg)
    if argv is None:
        print(f"phrase-table: no {dialect} form for {verb}", file=sys.stderr)
        return 1
    runner = _run_hyprctl if run is None else run
    try:
        rc, detail = runner(argv)
    except OSError as exc:
        rc, detail = 127, str(exc)
    if not isinstance(rc, int):
        rc = 1
    if rc != 0:
        line = _first_line(detail)
        text = f"phrase-table: failed: {' '.join(argv)} rc={rc}"
        if line:
            text = f"{text} {line}"
        print(text, file=sys.stderr, flush=True)
    return rc


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    if not argv or argv[0] not in {"dialect", "run"}:
        print("usage: omarchy_voice_hypr.py dialect | run --dialect classic|lua -- <verb> [arg]",
              file=sys.stderr)
        return 2
    if argv[0] == "dialect":
        print(live_probe().dialect)
        return 0
    args = argv[1:]
    dialect = None
    if args and args[0] == "--dialect":
        if len(args) < 2:
            print("usage: omarchy_voice_hypr.py run --dialect classic|lua -- <verb> [arg]",
                  file=sys.stderr)
            return 2
        dialect = args[1]
        args = args[2:]
    if args and args[0] == "--":
        args = args[1:]
    if dialect is None:
        dialect = live_probe().dialect
    if dialect not in {"classic", "lua"} or not args or len(args) > 2:
        print("usage: omarchy_voice_hypr.py run --dialect classic|lua -- <verb> [arg]",
              file=sys.stderr)
        return 2
    arg = args[1] if len(args) == 2 else None
    return run_dispatch(dialect, args[0], arg)


if __name__ == "__main__":
    sys.exit(main())
