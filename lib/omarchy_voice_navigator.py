"""Optional local navigator between the phrase table and the planner.

Off unless ``navigator.enabled`` is set in voice-wake.json, or
``OMARCHY_VOICE_NAVIGATOR`` is a true value. The environment wins, so ``0``
turns the config back off.

The daemon listens on ``$XDG_RUNTIME_DIR/omarchy-voice-navigator/nav.sock``
and speaks one JSON line each way. The request is version 1: ``normalized``,
optional ``raw``, and ``active_window`` (class, initialClass, title) when
``hyprctl activewindow -j`` answers. No window list, no player list, no
network. A missing socket, a timeout, or a line that is not a decision
falls through to the planner. ``handoff`` does too, except ``vet``,
``target_not_focused``, and ``too_many_presses``, which are refusals.

``act`` runs through ``omarchy_voice_vet.vet`` and then ``harden``, and the
notification is the phrase table's: the daemon's ``confirm`` as the title
and the spoken sentence under the check mark. ``"table": "navigator"`` is
the daemon's own allowlist, so that argv is started without ``vet``. It is
still hardened, and it is still not a shell string.

A non-zero exit is a failure: the check mark is not shown, the line is
logged, and nothing is written to the learned cache. Learning a navigator
act is off unless ``navigator.learn`` is set. The navigator already decides
the same phrase the same way, so the cache would only duplicate it.
"""

import datetime
import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import time

import omarchy_voice_vet as vetting

DEFAULT_TIMEOUT = 2.5
MAX_TIMEOUT = 30.0
# Long enough to see hyprctl fail after a Lua config error. A program still
# running after this is a start: waiting it out would pin the listener to a
# window. 0.25s was short enough to call that same failure a success.
RUN_GRACE = 3.0
CHECK = "\uf012c"
REFUSED_ICON = "\uf0026"
_ON = {"1", "true", "yes", "on"}
# These two already refused a focused-window key. The planner must not be
# asked to inject that key anyway.
HANDOFF_STOP = {
    "target_not_focused": "Netflix isn't in front",
    "too_many_presses": "That's too far to skip",
}


class Settings:
    def __init__(self, enabled, timeout, learn=False):
        self.enabled = bool(enabled)
        self.timeout = float(timeout)
        self.learn = bool(learn)


class CommandFailure:
    """A navigator argv that exited non-zero."""

    def __init__(self, rc, line):
        self.rc = rc
        self.line = line or ""

    def __bool__(self):
        return True


class Outcome:
    def __init__(self, kind, argv=None, confirm="", reason="", pre_vetted=False, logs=None):
        self.kind = kind
        self.argv = argv
        self.confirm = confirm
        self.reason = reason
        self.pre_vetted = pre_vetted
        self.logs = list(logs or [])


def _flag(value):
    if isinstance(value, bool):
        return value
    if isinstance(value, (int, float)) and value in (0, 1):
        return bool(value)
    if isinstance(value, str):
        return value.strip().lower() in _ON
    return False


def _timeout(value, default):
    try:
        number = float(value)
    except (TypeError, ValueError):
        return default
    if number != number or number <= 0:  # NaN or non-positive
        return default
    if number > MAX_TIMEOUT:
        return MAX_TIMEOUT
    return number


def resolve_settings(config, environ):
    """Enabled flag and socket wait, from config then the environment."""
    if not isinstance(config, dict):
        config = {}
    block = config.get("navigator")
    if not isinstance(block, dict):
        block = {}
    enabled = _flag(block.get("enabled", False))
    if "timeout_secs" in block:
        timeout = _timeout(block.get("timeout_secs"), DEFAULT_TIMEOUT)
    else:
        timeout = DEFAULT_TIMEOUT
    if environ and "OMARCHY_VOICE_NAVIGATOR" in environ:
        enabled = _flag(environ.get("OMARCHY_VOICE_NAVIGATOR"))
    if environ and "OMARCHY_VOICE_NAVIGATOR_TIMEOUT" in environ:
        timeout = _timeout(environ.get("OMARCHY_VOICE_NAVIGATOR_TIMEOUT"), timeout)
    learn = _flag(block.get("learn", False))
    return Settings(enabled, timeout, learn)


def socket_path(environ):
    runtime = (environ or {}).get("XDG_RUNTIME_DIR")
    if not runtime:
        return None
    return str(pathlib.Path(runtime) / "omarchy-voice-navigator" / "nav.sock")


def _window_field(value):
    if not isinstance(value, str):
        return ""
    return _clean(value.replace("\x00", ""), 500)


def active_window_from_payload(text):
    """class, initialClass, and title from ``hyprctl activewindow -j``.

    None when the text is not an object, so the daemon can query the
    compositor itself. Extra fields in that object are dropped.
    """
    try:
        data = json.loads(text)
    except (json.JSONDecodeError, TypeError, ValueError):
        return None
    if not isinstance(data, dict):
        return None
    return {
        "class": _window_field(data.get("class", "")),
        "initialClass": _window_field(data.get("initialClass", "")),
        "title": _window_field(data.get("title", "")),
    }


def read_active_window(command=None):
    """The focused window, or None when hyprctl is missing or unusable."""
    if command is None:
        try:
            proc = subprocess.run(
                ["hyprctl", "activewindow", "-j"],
                capture_output=True, text=True, timeout=0.5,
            )
        except (OSError, subprocess.TimeoutExpired):
            return None
        code, out = proc.returncode, proc.stdout
    else:
        try:
            code, out = command()
        except OSError:
            return None
    if code != 0:
        return None
    return active_window_from_payload(out)


def request_body(normalized, raw, active_window=None):
    """Version 1: the transcript, plus the focused window when we have it."""
    body = {"v": 1, "normalized": normalized}
    if isinstance(raw, str) and raw and len(raw) <= 500:
        body["raw"] = raw
    if isinstance(active_window, dict):
        body["active_window"] = {
            "class": _window_field(active_window.get("class", "")),
            "initialClass": _window_field(active_window.get("initialClass", "")),
            "title": _window_field(active_window.get("title", "")),
        }
    return body


def _clean(text, limit, newline=False):
    keep = (lambda c: c.isprintable() or (newline and c == "\n"))
    return "".join(c for c in str(text) if keep(c))[:limit]


def _confirm(value):
    if not isinstance(value, str):
        return "Done"
    text = _clean(value, 120).strip()
    return text or "Done"


def valid_argv(argv):
    if not isinstance(argv, list) or not argv or len(argv) > 64:
        return False
    return all(
        isinstance(arg, str) and arg and "\n" not in arg and "\x00" not in arg and len(arg) <= 4096
        for arg in argv
    )


def _fallthrough(message=None):
    return Outcome("fallthrough", logs=[message] if message else [])


def _handoff(reason):
    label = reason or "handoff"
    return Outcome("handoff", reason=reason or "", logs=[f"voice-nav: handoff ({label})"])


def _refuse(reason, confirm=""):
    return Outcome(
        "refuse", reason=reason, confirm=confirm,
        logs=[f"voice-nav: refused: {confirm or reason}"],
    )


def _act(argv, confirm, pre_vetted):
    note = "navigator table" if pre_vetted else "vetted"
    return Outcome(
        "act", argv=list(argv), confirm=confirm, pre_vetted=pre_vetted,
        logs=[f"voice-nav: {note}: {' '.join(argv)}"],
    )


def interpret(data):
    """Turn one response object into act, handoff, refuse, or fallthrough."""
    if not isinstance(data, dict) or data.get("v") != 1:
        return _fallthrough("voice-nav: response was not a decision, falling through")
    disposition = data.get("disposition")
    if disposition == "handoff":
        reason = data.get("reason") if isinstance(data.get("reason"), str) else ""
        if reason == "vet":
            argv = data.get("argv")
            detail = vetting.vet(argv) if valid_argv(argv) else None
            # Agreed with the daemon: this argv is outside the allowlist.
            # Do not run it, and do not ask the planner to try again.
            return _refuse(detail or "not allowed")
        if reason in HANDOFF_STOP:
            # The navigator already refused the focused-window key. Speaking
            # it here stops the planner from being asked to inject that key.
            return _refuse(reason, confirm=HANDOFF_STOP[reason])
        return _handoff(reason)
    if disposition != "act":
        return _fallthrough("voice-nav: response was not a decision, falling through")
    argv = data.get("argv")
    if not valid_argv(argv):
        return _fallthrough("voice-nav: response was not a decision, falling through")
    confirm = _confirm(data.get("confirm"))
    if data.get("table") == "navigator":
        return _act(argv, confirm, True)
    reason = vetting.vet(argv)
    if reason:
        return _refuse(reason)
    return _act(argv, confirm, False)


def _exchange(path, payload, timeout):
    """Send one line and read one line. TimeoutError if the wait expires.

    socket.timeout is an OSError, so a bare ``except OSError`` would report
    a slow daemon as a missing socket. Translate it before leaving.
    """
    deadline = time.monotonic() + timeout
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        sock.settimeout(max(0.01, timeout))
        try:
            sock.connect(path)
        except TimeoutError as exc:
            raise TimeoutError("timed out") from exc
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("timed out")
        sock.settimeout(remaining)
        try:
            sock.sendall(payload)
        except TimeoutError as exc:
            raise TimeoutError("timed out") from exc
        buf = b""
        while b"\n" not in buf and len(buf) < 65536:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("timed out")
            sock.settimeout(remaining)
            try:
                chunk = sock.recv(4096)
            except TimeoutError as exc:
                raise TimeoutError("timed out") from exc
            if not chunk:
                break
            buf += chunk
        return buf.decode("utf-8", "replace")
    finally:
        sock.close()


def consult(normalized, raw, *, settings, socket_path, active_window=None):
    """Ask the daemon, or decide not to. Does not spawn anything."""
    if not settings.enabled:
        return _fallthrough()
    if not isinstance(normalized, str) or not normalized or len(normalized) > 500:
        return _fallthrough("voice-nav: transcript is outside the navigator's limit, falling through")
    if not socket_path:
        return _fallthrough("voice-nav: socket unavailable, falling through")
    payload = json.dumps(
        request_body(normalized, raw, active_window), ensure_ascii=False,
    ).encode("utf-8") + b"\n"
    try:
        text = _exchange(socket_path, payload, settings.timeout)
    except TimeoutError:
        return _fallthrough("voice-nav: timed out, falling through")
    except OSError:
        return _fallthrough("voice-nav: socket unavailable, falling through")
    line = (text or "").split("\n", 1)[0].strip()
    if not line:
        return _fallthrough("voice-nav: response was not a decision, falling through")
    try:
        data = json.loads(line)
    except json.JSONDecodeError:
        return _fallthrough("voice-nav: response was not a decision, falling through")
    return interpret(data)


def _first_line(blob):
    text = blob.decode("utf-8", "replace") if isinstance(blob, (bytes, bytearray)) else str(blob)
    for raw in text.splitlines():
        line = _clean(raw, 200).strip()
        if line:
            return line
    return ""


def default_spawn(argv, grace=RUN_GRACE):
    """Run argv and wait until it exits, or until ``grace`` seconds pass.

    None if it exited 0, or if it is still running. A window must not pin
    the listener, so a program that stays up is a start. A non-zero exit is
    a ``CommandFailure`` carrying the status and the first stderr line, or
    the first stdout line when stderr is empty. hyprctl prints its reply on
    stdout, which is where a Lua syntax error shows up.
    """
    err = tempfile.TemporaryFile()
    out = tempfile.TemporaryFile()
    try:
        try:
            proc = subprocess.Popen(
                argv, start_new_session=True,
                stdin=subprocess.DEVNULL,
                stdout=out,
                stderr=err,
            )
        except (OSError, ValueError) as exc:
            return CommandFailure(127, _clean(str(exc), 200))
        try:
            proc.wait(timeout=grace)
        except subprocess.TimeoutExpired:
            return None
        if proc.returncode == 0:
            return None
        err.seek(0)
        out.seek(0)
        line = _first_line(err.read()) or _first_line(out.read())
        return CommandFailure(proc.returncode, line)
    finally:
        err.close()
        out.close()


def _failure_log(argv, failure):
    if isinstance(failure, CommandFailure):
        rc = failure.rc
        line = failure.line or ""
    else:
        rc = "?"
        line = _clean(failure, 200).strip()
    text = f"voice-nav: failed: {' '.join(argv)} rc={rc}"
    if line:
        text = f"{text} {line}"
    return text, line


def default_notify(title, body, icon, timeout):
    title = _clean(title, 120)
    body = _clean(body, 600, newline=True)
    try:
        subprocess.run(
            ["omarchy-notification-send", "-g", icon, title, body, "-t", str(int(timeout))],
            check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        pass


def default_speak(text):
    if not text or not str(text).strip():
        return
    try:
        subprocess.run(
            ["omarchy-voice-say", str(text)],
            check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=45,
        )
    except (OSError, subprocess.TimeoutExpired):
        pass


def learned_file():
    # Same file omarchy-voice-plan reads. Replay goes through vet() there.
    return pathlib.Path.home() / ".local/share/omarchy/voice-learned.json"


def remember(path, key, say, commands):
    key = (key or "").strip().lower()
    if not key or not path:
        return
    path = pathlib.Path(path)
    try:
        data = json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}
    except (OSError, json.JSONDecodeError, UnicodeError):
        data = {}
    if not isinstance(data, dict):
        data = {}
    entry = data.get(key)
    if not isinstance(entry, dict):
        entry = {}
    now = datetime.datetime.now().isoformat(timespec="seconds")
    try:
        hits = int(entry.get("hits") or 0) + 1
    except (TypeError, ValueError):
        hits = 1
    data[key] = {
        "kind": "run",
        "say": say,
        "commands": commands,
        "hits": hits,
        "learned": entry.get("learned") or now,
        "last": now,
    }
    if len(data) > 200:
        ordered = sorted(
            data.items(),
            key=lambda kv: kv[1].get("last", "") if isinstance(kv[1], dict) else "",
            reverse=True,
        )
        data = dict(ordered[:200])
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(data, indent=2, ensure_ascii=False), encoding="utf-8")
        tmp.replace(path)
    except OSError:
        pass


def perform(outcome, raw, normalized, *, spawn=None, notify=None, speak=None,
            learned_path=None, dry=False):
    """Show the phrase-table notification and start a decided argv."""
    spawn = default_spawn if spawn is None else spawn
    notify = default_notify if notify is None else notify
    speak = default_speak if speak is None else speak
    if outcome.kind == "refuse":
        reason = outcome.reason or "not allowed"
        if outcome.confirm:
            notify(outcome.confirm, f"“{_clean(raw, 300)}”", REFUSED_ICON, 6000)
            speak(outcome.confirm)
        else:
            notify("Not allowed", f"{reason} — “{_clean(raw, 300)}”", REFUSED_ICON, 6000)
            speak(reason)
        return False
    if outcome.kind != "act" or not outcome.argv:
        return False
    argv = vetting.harden(list(outcome.argv))
    if dry:
        print("voice-nav: would run: " + " ".join(argv), file=sys.stderr)
        return False
    try:
        failure = spawn(argv)
    except Exception as exc:  # a stand-in spawn, or a start error, must not escape
        failure = CommandFailure(127, str(exc)[:200])
    if failure:
        log, line = _failure_log(argv, failure)
        print(log, file=sys.stderr, flush=True)
        notify("That didn't work", line or "That didn't work.", REFUSED_ICON, 6000)
        speak("That didn't work.")
        return False
    title = outcome.confirm or "Done"
    notify(title, f"“{_clean(raw, 300)}”", CHECK, 4000)
    if learned_path is not None:
        remember(learned_path, normalized, title, [list(outcome.argv)])
    return True


def config_path(environ):
    base = (environ or {}).get("XDG_CONFIG_HOME") or str(pathlib.Path.home() / ".config")
    return pathlib.Path(base) / "omarchy" / "voice-wake.json"


def load_config(path):
    try:
        data = json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError, UnicodeError):
        return {}
    return data if isinstance(data, dict) else {}


def handle(raw, normalized, environ=None):
    """One utterance. 0 if this stage finished it, 10 to call the planner."""
    environ = os.environ if environ is None else environ
    settings = resolve_settings(load_config(config_path(environ)), environ)
    outcome = consult(
        normalized, raw,
        settings=settings,
        socket_path=socket_path(environ),
        active_window=read_active_window(),
    )
    for item in outcome.logs:
        print(item, file=sys.stderr, flush=True)
    if outcome.kind in {"handoff", "fallthrough"}:
        return 10
    perform(
        outcome, raw, normalized,
        learned_path=learned_file() if settings.learn else None,
        dry=environ.get("OMARCHY_VOICE_DRY") == "1",
    )
    return 0


def navigator_enabled(environ=None):
    """Whether this process should offer a sentence to the navigator."""
    environ = os.environ if environ is None else environ
    return resolve_settings(load_config(config_path(environ)), environ).enabled


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    try:
        if argv and argv[0] == "enabled":
            return 0 if navigator_enabled() else 1
        if not argv or argv[0] != "handle":
            print("usage: omarchy_voice_navigator.py handle -- <raw> <normalized>", file=sys.stderr)
            return 10
        rest = argv[1:]
        if rest and rest[0] == "--":
            rest = rest[1:]
        if len(rest) != 2:
            print("usage: omarchy_voice_navigator.py handle -- <raw> <normalized>", file=sys.stderr)
            return 10
        return handle(rest[0], rest[1])
    except Exception:
        print("voice-nav: failed, falling through", file=sys.stderr, flush=True)
        return 10


if __name__ == "__main__":
    sys.exit(main())
