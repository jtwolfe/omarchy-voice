"""Ask the machine's chosen coding agent one question, then exit.

The planner, the manual and the diagnoser want the same shape: one prompt in,
one reply out, no session and no terminal. Which program that is comes from
the environment, then from voice-wake.json, then from Omarchy's own default.
Nothing here names a vendor to use when those are empty, and a missing or
refused agent is an error rather than a switch to another one.

Two adapters know a documented one-shot:

  claude   the tool-free form (`--tools ""` and the flags around it). It is
           used only when the resolved agent is claude.
  grok     the headless one-shot (`--single`, `--no-plan`). `--model` and
           `--effort` are added only when a model or a reasoning effort is
           configured. `--no-auto-update` is added only when that install's
           `--help` lists it. This is not plan mode and not the interactive
           TUI. The docs do not name a flag that withholds every tool the way
           claude's `--tools ""` does, so this row is the invocation, not a
           tool-free check.

Any other name that is not on the refused list is a generic one-shot: the
prompt on stdin, the answer on stdout, the same empty runtime directory and
the same timeout. That matches a navigator `run_ai` command. Agents on the
refused list are not asked that way, because that would hand them the tools
the list exists to keep out.

A model id and a reasoning effort are read from `OMARCHY_VOICE_MODEL` /
`OMARCHY_VOICE_REASONING` and, when those are unset, from `planner.model` /
`planner.reasoning` in voice-wake.json. An empty value adds no flag.

Every agent also runs from an empty runtime directory rather than $HOME, so
none of them picks up a CLAUDE.md, AGENTS.md or project config that happens
to be lying around.

Only the envelope is unwrapped here. Finding the JSON object the caller asked
the model for is the caller's job, because it already has to do that anyway:
agents add banners, and models add prose around JSON no matter how firmly they
are told not to.
"""

import json
import os
import pathlib
import shutil
import subprocess

from omarchy_voice_rundir import private_dir, run_dir

UNREACHABLE = "I couldn't reach the assistant"


def claude_argv(prompt, model=None, reasoning=None):
    # --tools "" removes every built-in tool; --restricted removes the ones
    # that run code or fetch and ignores the user's settings files as well;
    # --strict-mcp-config with no --mcp-config removes every MCP server;
    # --setting-sources "" ignores the settings files that could add any of
    # it back; --permission-mode manual refuses anything that would still
    # ask. Asked to run `id` with Bash and to read a file with Read, it
    # answered "NO TOOLS" to both. `reasoning` is unused: this CLI's one-shot
    # has no documented reasoning-effort flag in this adapter.
    del reasoning
    return ["claude", "-p", prompt, "--output-format", "json",
            "--max-turns", "1", "--restricted", "--tools", "",
            "--strict-mcp-config", "--setting-sources", "",
            "--permission-mode", "manual",
            "--no-session-persistence",
            "--disable-slash-commands"] + (["--model", model] if model else [])


def grok_argv(prompt, model=None, reasoning=None):
    """The documented headless one-shot.

    From the CLI reference and the headless page: `--single` (`-p`) sends one
    prompt and `--no-plan` turns plan mode off. Both are required. `--model`
    (`-m`) and `--effort` are appended only when the caller set them.
    `--no-auto-update` is not in this argv: some installed CLIs do not list
    it, and `ask()` adds it only when `--help` does. `--always-approve` is
    not used.
    """
    argv = ["grok", "--no-plan", "--single", prompt]
    if model:
        argv += ["--model", model]
    if reasoning:
        argv += ["--effort", reasoning]
    return argv


ADAPTERS = {
    "claude": {
        "argv": claude_argv,
        "binary": "claude",
        # The flags the invocation depends on. If the installed CLI does not
        # list every one of them, it is not asked at all - never asked in a
        # looser form.
        "required_flags": ("--restricted", "--tools", "--strict-mcp-config",
                           "--setting-sources", "--permission-mode"),
        "envelope": "json",
        "stdin": "closed",
        "access": "no tools",
        "verified": True,
    },
    "grok": {
        "argv": grok_argv,
        "binary": "grok",
        "required_flags": ("--single", "--no-plan"),
        "optional_flags": {"model": "--model", "reasoning": "--effort"},
        "envelope": "text",
        "stdin": "closed",
        "access": "headless one-shot, plan mode off, empty directory",
        "verified": False,
    },
}

# Agents Omarchy can launch but which this will not ask, and why. A resolved
# name on this list is an error. It is not replaced with another agent.
UNSUPPORTED = {
    "pi": "has no one-shot mode",
    "omp": "has no one-shot mode",
    "openclaw": "has no one-shot mode",
    "hermes": "has no one-shot mode",
    "muse": "has no one-shot mode",
    "crush": "has no way to be asked without its tools",
    "opencode": "merges per-agent tool permissions from the user's own config over any catch-all rule",
    "gemini": "has a deny-all policy file, but it could not be checked here",
    "copilot": "still reaches the network with every tool excluded and url denied",
    "codex": "keeps file reads and a shell even in its read-only sandbox",
    "cursor-agent": "keeps file reads in plan mode, and has no tool-free mode",
}

# Flags that would hand an agent its tools back. Nothing in ADAPTERS may
# contain one; tests/test_agent.py checks.
PERMISSIVE = {
    "--allow-all", "--allow-all-tools", "--allow-all-paths", "--allow-all-urls",
    "--yolo", "--full-auto", "--force", "--always-approve", "--auto",
    "--dangerously-skip-permissions", "--allow-dangerously-skip-permissions",
    "--dangerously-bypass-approvals-and-sandbox", "--approve-for-me",
    "--approve-mcps", "--autopilot", "bypassPermissions", "danger-full-access",
}


def workdir():
    """An empty directory of our own for the agent to run in, inside the
    private runtime directory (see omarchy_voice_rundir)."""
    return private_dir(run_dir() / "agent")


def _config_base(environ):
    return environ.get("XDG_CONFIG_HOME") or str(pathlib.Path.home() / ".config")


def voice_config_path(environ=None):
    environ = os.environ if environ is None else environ
    return pathlib.Path(_config_base(environ)) / "omarchy" / "voice-wake.json"


def defaults_agent_path(environ=None):
    """The file `omarchy default agent` reads: its first line is the program."""
    environ = os.environ if environ is None else environ
    return pathlib.Path(_config_base(environ)) / "omarchy" / "defaults" / "agent"


def read_voice_config(environ=None):
    environ = os.environ if environ is None else environ
    try:
        data = json.loads(voice_config_path(environ).read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError, UnicodeError, TypeError):
        return {}
    return data if isinstance(data, dict) else {}


def _planner(config):
    block = config.get("planner") if isinstance(config, dict) else None
    return block if isinstance(block, dict) else {}


def _setting(environ, config, env_key, key):
    """Env when it is a non-empty string, otherwise the planner key, otherwise ""."""
    raw = environ.get(env_key)
    if isinstance(raw, str) and raw.strip():
        return raw.strip()
    value = _planner(config).get(key)
    if isinstance(value, str) and value.strip():
        return value.strip()
    return ""


def machine_default(environ=None):
    """Omarchy's default agent: the command, then the defaults file.

    `omarchy-default-agent` is the supported interface. The file is the same
    choice when that command is absent or returns nothing. The first line is
    the program name.
    """
    environ = os.environ if environ is None else environ
    if shutil.which("omarchy-default-agent"):
        try:
            out = subprocess.run(["omarchy-default-agent"], capture_output=True,
                                 text=True, timeout=10, stdin=subprocess.DEVNULL)
            if out.returncode == 0 and out.stdout.strip():
                return out.stdout.strip().splitlines()[0].strip()
        except (OSError, subprocess.TimeoutExpired):
            pass
    try:
        line = defaults_agent_path(environ).read_text(encoding="utf-8").splitlines()[0].strip()
    except (OSError, IndexError, UnicodeError):
        return ""
    return line


def resolve(environ=None, config=None):
    """(agent, model, reasoning) from env, then voice-wake.json, then the default.

    `model` and `reasoning` are "" when nothing set them. The agent name is ""
    when no default is configured either.
    """
    environ = os.environ if environ is None else environ
    if config is None:
        config = read_voice_config(environ)
    name = _setting(environ, config, "OMARCHY_VOICE_AGENT", "agent")
    if not name:
        name = machine_default(environ)
    model = _setting(environ, config, "OMARCHY_VOICE_MODEL", "model")
    reasoning = _setting(environ, config, "OMARCHY_VOICE_REASONING", "reasoning")
    return name, model, reasoning


_help = {}


def help_text(binary):
    """The installed CLI's `--help`, stdout and stderr, cached per process."""
    if binary not in _help:
        try:
            out = subprocess.run([binary, "--help"], capture_output=True, text=True,
                                 timeout=20, stdin=subprocess.DEVNULL)
            _help[binary] = (out.stdout or "") + (out.stderr or "")
        except (OSError, subprocess.TimeoutExpired):
            _help[binary] = ""
    return _help[binary]


def missing_flags(name, model="", reasoning=""):
    """Flags this invocation needs that the installed `--help` does not list.

    Optional model and reasoning flags are required only when a value is set,
    so an unset override never depends on a flag the CLI may not have.
    """
    spec = ADAPTERS[name]
    text = help_text(spec["binary"])
    missing = [flag for flag in spec.get("required_flags", ()) if flag not in text]
    optional = spec.get("optional_flags", {})
    if model and optional.get("model") and optional["model"] not in text:
        missing.append(optional["model"])
    if reasoning and optional.get("reasoning") and optional["reasoning"] not in text:
        missing.append(optional["reasoning"])
    return missing


def supports_required_flags(name):
    """True when `--help` lists every flag the tool-free claude form relies on."""
    return not missing_flags(name)


def _picked(explicit, configured):
    if isinstance(explicit, str) and explicit.strip():
        return explicit.strip()
    return configured or ""


def ask(prompt, model=None, timeout=60, reasoning=None, environ=None, config=None):
    """Put one question to the resolved agent. Returns (reply_text, error).

    `model` and `reasoning`, when passed as non-empty strings, override the
    config and the environment for this call. Otherwise those sources are
    used, and a value that is still empty is not sent.
    """
    name, configured_model, configured_reasoning = resolve(environ, config)
    model = _picked(model, configured_model)
    reasoning = _picked(reasoning, configured_reasoning)
    if not name:
        return None, "no coding agent is set"
    if name in UNSUPPORTED:
        return None, f"{name} {UNSUPPORTED[name]}"

    if name in ADAPTERS:
        spec = ADAPTERS[name]
        if shutil.which(spec["binary"]) is None:
            return None, f"{name} is not installed"
        missing = missing_flags(name, model, reasoning)
        if missing:
            return None, (f"{name} is installed but does not offer "
                          + ", ".join(missing) + "; not asking")
        argv = spec["argv"](prompt, model or None, reasoning or None)
        # Documented for scripts, and absent from some installed --help
        # texts. The safety-relevant flags stay required above.
        if name == "grok" and "--no-auto-update" in help_text("grok"):
            argv.insert(1, "--no-auto-update")
        feed = None
        envelope = spec["envelope"]
    else:
        if shutil.which(name) is None:
            return None, f"{name} is not installed"
        argv = [name]
        feed = prompt
        envelope = "text"

    assert not any(item in PERMISSIVE for item in argv), "a permissive flag reached an agent"
    try:
        kwargs = {"capture_output": True, "text": True, "cwd": workdir(), "timeout": timeout}
        if feed is None:
            # stdin closed, never inherited. Several of these read stdin when
            # it is open and append it to the prompt.
            kwargs["stdin"] = subprocess.DEVNULL
        else:
            kwargs["input"] = feed
        proc = subprocess.run(argv, **kwargs)
    except subprocess.TimeoutExpired:
        return None, f"{name} took too long"
    except OSError:
        return None, f"{name} could not be run"
    if proc.returncode != 0:
        detail = (proc.stderr or "").strip().splitlines()
        return None, f"{name} failed: {detail[-1][:120] if detail else 'no output'}"

    out = proc.stdout
    if envelope == "json":
        try:
            out = json.loads(out).get("result", "")
        except (json.JSONDecodeError, AttributeError):
            return None, f"could not read {name}'s reply"
    return out, None
