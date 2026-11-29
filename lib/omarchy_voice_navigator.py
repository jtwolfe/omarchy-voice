"""Optional local navigator between the phrase table and the planner.

Off unless ``navigator.enabled`` is set in voice-wake.json, or
``OMARCHY_VOICE_NAVIGATOR`` is a true value. The environment wins, so ``0``
turns the config back off.

The daemon listens on ``$XDG_RUNTIME_DIR/omarchy-voice-navigator/nav.sock``
and speaks one JSON line each way. The request is version 1: ``normalized``,
optional ``raw``, and ``active_window`` (class, initialClass, title) when
``hyprctl activewindow -j`` answers. A follow-up also echoes ``pending``
(``kind`` and ``options``) from the question it is answering. No window
list, no player list, no network. A missing socket, a timeout, or a line
that is not a decision falls through to the planner. ``handoff`` does too,
except ``vet``, ``target_not_focused``, ``too_many_presses``,
``didnt_understand``, and ``cancelled``, which stop here.

``act`` runs through ``omarchy_voice_vet.vet`` and then ``harden``, and the
notification is the phrase table's: the daemon's ``confirm`` as the title
and the spoken sentence under the check mark. ``"table": "navigator"`` is
the daemon's own allowlist, so that argv is started without ``vet``. It is
still hardened, and it is still not a shell string. ``perform`` starts an
argv only when the outcome kind is ``act``.

``confirm`` is a destructive action the daemon did not run. The question is
spoken and the offer is stored. The argv is not started. The next utterance,
within ``PENDING_SECONDS``, is the answer: a clear yes runs it, a clear no
drops it, and anything else is "I didn't understand that". ``clarify`` is
the same shape of question, and the answer picks an option. ``not_understood``,
a ``didnt_understand`` handoff, and any disposition this hook does not know
are spoken and do not reach the planner.

A non-zero exit is a failure: the check mark is not shown, the line is
logged, and nothing is written to the learned cache. Learning a navigator
act is off unless ``navigator.learn`` is set. The navigator already decides
the same phrase the same way, so the cache would only duplicate it. A
follow-up is never learned: filing "yes" would replay a destructive argv
later with no question in front of it.
"""

import datetime
import json
import os
import pathlib
import re
import socket
import subprocess
import sys
import tempfile
import time

import omarchy_voice_vet as vetting
from omarchy_voice_rundir import run_dir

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
# The wake listener stays open for a few seconds after it speaks. This is
# long enough for that, plus the transcription of the answer, and short
# enough that a late "yes" is a new utterance. A late yes does not run the
# stored argv.
PENDING_SECONDS = 12
PENDING_NAME = "navigator-pending.json"
NOT_UNDERSTOOD = "I didn't understand that"
# The same words the daemon uses. "don't" splits into "don" and "t", so it
# is not a no; "dont" is. A word that is not in either list is not a yes.
_YES = {"yes", "yeah", "yep", "y", "ok", "okay", "confirm"}
_NO = {"no", "nope", "cancel", "dont"}
# present_act in the daemon wraps these tokens as confirm and does not run
# them. A clarify pick that carries one is asked again, not started.
_DESTRUCTIVE = {"killactive", "closewindow", "kill", "pkill", "quit"}
QUESTION = "\uf036c"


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
    def __init__(self, kind, argv=None, confirm="", reason="", pre_vetted=False, logs=None,
                 prompt="", options=None, table=None):
        self.kind = kind
        self.argv = argv
        self.confirm = confirm
        self.reason = reason
        self.pre_vetted = pre_vetted
        self.logs = list(logs or [])
        self.prompt = prompt or ""
        self.options = list(options or [])
        self.table = table if table == "navigator" else None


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


def request_body(normalized, raw, active_window=None, pending=None):
    """Version 1: the transcript, plus the focused window when we have it.

    ``pending`` is the question the daemon asked last time, echoed so it can
    apply its own yes/no list and walk a clarify target. The hook still
    decides locally when that reply is not a decision.
    """
    body = {"v": 1, "normalized": normalized}
    if isinstance(raw, str) and raw and len(raw) <= 500:
        body["raw"] = raw
    if isinstance(active_window, dict):
        body["active_window"] = {
            "class": _window_field(active_window.get("class", "")),
            "initialClass": _window_field(active_window.get("initialClass", "")),
            "title": _window_field(active_window.get("title", "")),
        }
    if isinstance(pending, dict) and pending.get("kind") in {"confirm", "clarify"}:
        options = pending.get("options") if isinstance(pending.get("options"), list) else []
        body["pending"] = {"kind": pending["kind"], "options": options}
    return body


def _clean(text, limit, newline=False):
    keep = (lambda c: c.isprintable() or (newline and c == "\n"))
    return "".join(c for c in str(text) if keep(c))[:limit]


def _confirm(value):
    if not isinstance(value, str):
        return "Done"
    text = _clean(value, 120).strip()
    return text or "Done"


def _sentence(value, fallback):
    if not isinstance(value, str):
        return fallback
    text = _clean(value, 300).strip()
    return text or fallback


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


def _not_understood(prompt=None, logs_note=None):
    sentence = _sentence(prompt, NOT_UNDERSTOOD)
    note = f"{sentence} ({logs_note})" if logs_note else sentence
    return Outcome("not_understood", prompt=sentence, logs=[f"voice-nav: {note}"])


def _cancelled():
    return Outcome(
        "cancelled", confirm="Cancelled", prompt="Cancelled",
        logs=["voice-nav: cancelled"],
    )


def _offer(item):
    """One option, shaped the way the daemon reads ``Offer`` back."""
    if not isinstance(item, dict):
        return None
    offer = {}
    label = item.get("label")
    if isinstance(label, str):
        label = _clean(label, 200).strip()
        if label:
            offer["label"] = label
    target = item.get("target")
    if isinstance(target, str):
        target = _clean(target, 200).strip()
        if target:
            offer["target"] = target
    action_id = item.get("action_id")
    if isinstance(action_id, str):
        action_id = _clean(action_id, 200).strip()
        if action_id:
            offer["action_id"] = action_id
    argv = item.get("argv")
    if valid_argv(argv):
        offer["argv"] = list(argv)
    confirm = item.get("confirm")
    if isinstance(confirm, str):
        confirm = _clean(confirm, 200).strip()
        if confirm:
            offer["confirm"] = confirm
    if "label" not in offer:
        # The daemon requires label. Keep a runnable offer addressable.
        if offer.get("confirm"):
            offer["label"] = offer["confirm"]
        elif offer.get("argv") or offer.get("target"):
            offer["label"] = "Confirm"
        else:
            return None
    return offer


def _offers(value):
    if not isinstance(value, list):
        return []
    found = []
    for item in value[:8]:
        offer = _offer(item)
        if offer:
            found.append(offer)
    return found


def _confirm_prompt(data, options):
    prompt = data.get("prompt") if isinstance(data, dict) else None
    if isinstance(prompt, str) and _clean(prompt, 300).strip():
        return _clean(prompt, 300).strip()
    spoken = data.get("confirm") if isinstance(data, dict) else None
    if not isinstance(spoken, str) or not spoken.strip():
        spoken = options[0].get("label") if options else ""
    spoken = _clean(spoken or "", 120).strip().rstrip("?").strip()
    if not spoken:
        return "Are you sure?"
    return f"Confirm: {spoken}?"


def _clarify_prompt(data, options):
    prompt = data.get("prompt") if isinstance(data, dict) else None
    if isinstance(prompt, str) and _clean(prompt, 300).strip():
        return _clean(prompt, 300).strip()
    labels = [item.get("label") for item in options if item.get("label")]
    if len(labels) >= 2:
        return f"Did you mean {labels[0]} or {labels[1]}?"
    if len(labels) == 1:
        return f"Did you mean {labels[0]}?"
    return "Which one did you mean?"


def _confirm_outcome(data):
    """A confirm is a question. Its argv stays on the offer, not on the outcome."""
    options = _offers(data.get("options"))
    if not any(valid_argv(item.get("argv")) for item in options) and valid_argv(data.get("argv")):
        label = _clean(data.get("confirm") or "", 200).strip().rstrip("?").strip() or "Confirm"
        offer = {"label": label, "argv": list(data["argv"])}
        action_id = data.get("action_id")
        if isinstance(action_id, str) and action_id.strip():
            offer["action_id"] = _clean(action_id, 200).strip()
        options = [offer]
    prompt = _confirm_prompt(data, options)
    table = data.get("table") if data.get("table") == "navigator" else None
    return Outcome(
        "confirm", argv=None, confirm=_confirm(data.get("confirm")),
        prompt=prompt, options=options, table=table,
        logs=[f"voice-nav: confirm: {prompt}"],
    )


def _clarify_outcome(data):
    options = _offers(data.get("options"))
    prompt = _clarify_prompt(data, options)
    return Outcome(
        "clarify", argv=None, prompt=prompt, options=options,
        logs=[f"voice-nav: clarify: {prompt}"],
    )


def reply_words(text):
    return re.findall(r"[a-z0-9]+", (text or "").lower())


def reply_polarity(text):
    """True when the utterance is a yes, and when it is a no.

    Both can be true. The daemon treats that as not a yes and not a no.
    """
    words = reply_words(text)
    yes = any(word in _YES for word in words) or any(
        words[i] == "do" and words[i + 1] == "it" for i in range(len(words) - 1)
    )
    no = any(word in _NO for word in words)
    return yes, no


def clarify_index(text, options):
    """Which offer the utterance picks, or None. Same order as the daemon."""
    words = reply_words(text)
    folded = (text or "").lower()
    for index, option in enumerate(options):
        label = (option.get("label") or "").lower()
        if label and (folded == label or any(word == label for word in words)):
            return index
    yes, _no = reply_polarity(text)
    if any(word in {"first", "1"} for word in words) or yes:
        return 0
    if any(word in {"second", "2"} for word in words):
        return 1
    return None


def destructive_argv(argv):
    if not isinstance(argv, (list, tuple)):
        return False
    for part in argv:
        if not isinstance(part, str):
            continue
        if any(word in _DESTRUCTIVE for word in reply_words(part)):
            return True
    return False


def interpret(data):
    """Turn one response object into an outcome. Does not spawn.

    A missing disposition, a bad version, or a line that is not an object
    falls through: that is not a decision. A disposition string this hook
    does not know is a decision to do nothing.
    """
    if not isinstance(data, dict) or data.get("v") != 1:
        return _fallthrough("voice-nav: response was not a decision, falling through")
    disposition = data.get("disposition")
    if not isinstance(disposition, str) or not disposition:
        return _fallthrough("voice-nav: response was not a decision, falling through")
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
        if reason == "didnt_understand":
            # The daemon already asked the outside model, or declined to.
            # Speaking this stops the planner from being a second model.
            return _not_understood(data.get("prompt"))
        if reason == "cancelled":
            return _cancelled()
        return _handoff(reason)
    if disposition == "confirm":
        return _confirm_outcome(data)
    if disposition == "clarify":
        return _clarify_outcome(data)
    if disposition == "not_understood":
        return _not_understood(data.get("prompt"))
    if disposition != "act":
        label = _clean(disposition, 40)
        return _not_understood(logs_note=label)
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


def consult(normalized, raw, *, settings, socket_path, active_window=None, pending=None):
    """Ask the daemon, or decide not to. Does not spawn anything."""
    if not settings.enabled:
        return _fallthrough()
    if not isinstance(normalized, str) or not normalized or len(normalized) > 500:
        return _fallthrough("voice-nav: transcript is outside the navigator's limit, falling through")
    if not socket_path:
        return _fallthrough("voice-nav: socket unavailable, falling through")
    payload = json.dumps(
        request_body(normalized, raw, active_window, pending), ensure_ascii=False,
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
    """Show the phrase-table notification and start a decided argv.

    The spawn is the last branch, and it requires kind ``act``. A confirm,
    a clarify, a refusal, or "I didn't understand that" returns before it,
    including when an argv was left on the outcome.
    """
    spawn = default_spawn if spawn is None else spawn
    notify = default_notify if notify is None else notify
    speak = default_speak if speak is None else speak
    if outcome.kind in {"confirm", "clarify"}:
        prompt = outcome.prompt or NOT_UNDERSTOOD
        notify(prompt, f"“{_clean(raw, 300)}”", QUESTION, 8000)
        speak(prompt)
        return False
    if outcome.kind == "not_understood":
        prompt = outcome.prompt or NOT_UNDERSTOOD
        notify(prompt, f"“{_clean(raw, 300)}”", REFUSED_ICON, 6000)
        speak(prompt)
        return False
    if outcome.kind == "cancelled":
        notify("Cancelled", f"“{_clean(raw, 300)}”", REFUSED_ICON, 4000)
        speak("Cancelled")
        return False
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


def _pending_path():
    return run_dir() / PENDING_NAME


def _discard(path):
    try:
        path.unlink()
    except OSError:
        pass


def _write_private(path, text):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        os.write(fd, text.encode("utf-8"))
    finally:
        os.close(fd)


def load_pending(now=None):
    """The live question, or None. An expired or unreadable file is removed."""
    try:
        path = _pending_path()
    except OSError:
        return None
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError, UnicodeError):
        _discard(path)
        return None
    if not isinstance(data, dict) or data.get("v") != 1:
        _discard(path)
        return None
    if data.get("kind") not in {"confirm", "clarify"}:
        _discard(path)
        return None
    try:
        at = float(data.get("at"))
    except (TypeError, ValueError):
        _discard(path)
        return None
    moment = time.time() if now is None else now
    if moment - at > PENDING_SECONDS:
        _discard(path)
        return None
    options = _offers(data.get("options"))
    if data["kind"] == "confirm" and not any(valid_argv(item.get("argv")) for item in options):
        _discard(path)
        return None
    if data["kind"] == "clarify" and not options:
        _discard(path)
        return None
    return {
        "kind": data["kind"],
        "at": at,
        "prompt": _sentence(data.get("prompt"), ""),
        "table": "navigator" if data.get("table") == "navigator" else None,
        "options": options,
    }


def clear_pending():
    try:
        _discard(_pending_path())
    except OSError:
        pass


def save_pending(outcome, now=None):
    """Store a question so the next utterance can answer it. False if it cannot."""
    if outcome.kind not in {"confirm", "clarify"}:
        return False
    options = list(outcome.options or [])
    if outcome.kind == "confirm" and not any(valid_argv(item.get("argv")) for item in options):
        return False
    if outcome.kind == "clarify" and not options:
        return False
    try:
        path = _pending_path()
    except OSError:
        return False
    record = {
        "v": 1,
        "kind": outcome.kind,
        "at": time.time() if now is None else now,
        "prompt": outcome.prompt,
        "options": options,
    }
    if outcome.table == "navigator":
        record["table"] = "navigator"
    tmp = path.with_name(PENDING_NAME + ".tmp")
    try:
        _write_private(tmp, json.dumps(record, ensure_ascii=False))
        os.replace(tmp, path)
        os.chmod(path, 0o600)
    except OSError:
        _discard(tmp)
        return False
    return True


def _act_from_offer(option, table):
    """The offer's argv, vetted, or a refusal. Never a confirm."""
    argv = option.get("argv") if isinstance(option, dict) else None
    if not valid_argv(argv):
        return _not_understood()
    label = option.get("confirm") or option.get("label") or "Done"
    confirm = _confirm(label if isinstance(label, str) else "")
    if table == "navigator":
        return _act(argv, confirm, True)
    reason = vetting.vet(argv)
    if reason:
        return _refuse(reason)
    return _act(argv, confirm, False)


def _confirm_again(option, table):
    """A destructive clarify pick is asked, not started."""
    label = option.get("label") or option.get("confirm") or "that"
    spoken = _clean(label, 120).strip().rstrip("?").strip() or "that"
    prompt = f"Confirm: {spoken}?"
    offer = dict(option)
    offer.setdefault("label", spoken)
    return Outcome(
        "confirm", argv=None, confirm=_confirm(spoken), prompt=prompt,
        options=[offer], table=table,
        logs=[f"voice-nav: confirm: {prompt}"],
    )


def local_followup(pending, normalized):
    """Answer a stored question without the daemon. Does not spawn.

    A confirm becomes an act only for a yes that is not also a no. A clarify
    pick that names a destructive argv becomes another confirm.
    """
    kind = pending.get("kind")
    options = pending.get("options") or []
    table = pending.get("table")
    yes, no = reply_polarity(normalized)
    if kind == "confirm":
        if yes and not no:
            if not options:
                return _not_understood()
            return _act_from_offer(options[0], table)
        if no and not yes:
            return _cancelled()
        return _not_understood()
    if kind == "clarify":
        index = clarify_index(normalized, options)
        if index is None or index < 0 or index >= len(options):
            return _not_understood()
        option = options[index]
        argv = option.get("argv")
        if valid_argv(argv) and destructive_argv(argv):
            return _confirm_again(option, table)
        if valid_argv(argv):
            return _act_from_offer(option, table)
        # A target is a graph node. Walking it is the daemon's job.
        return _not_understood()
    return _not_understood()


def _daemon_decided(outcome):
    if outcome.kind in {"act", "refuse", "confirm", "clarify", "not_understood", "cancelled"}:
        return True
    return False


def resolve_followup(pending, raw, normalized, settings, environ):
    """The next utterance after a confirm or a clarify. Does not spawn.

    The daemon is asked first, with ``pending`` echoed, because it owns the
    yes/no list and it is the only thing that can walk a clarify target.
    A reply that is not one of its decisions falls through to the same
    rules applied here, so a clear yes still runs when the socket is down.
    The stored table is honoured only on that local path. The daemon's own
    yes returns ``act`` with no table, and that act is vetted.
    """
    asked = consult(
        normalized, raw,
        settings=Settings(True, settings.timeout, False),
        socket_path=socket_path(environ),
        active_window=read_active_window(),
        pending=pending,
    )
    if _daemon_decided(asked):
        return asked
    return local_followup(pending, normalized)


def _finish(outcome, raw, normalized, settings, environ, followup):
    if followup and outcome.kind in {"handoff", "fallthrough"}:
        # The utterance was an answer. The planner must not invent a command
        # from "yes" or from a word that did not pick an option.
        outcome = _not_understood()
    if outcome.kind in {"confirm", "clarify"} and not save_pending(outcome):
        outcome = _not_understood()
    for item in outcome.logs:
        print(item, file=sys.stderr, flush=True)
    if not followup and outcome.kind in {"handoff", "fallthrough"}:
        return 10
    perform(
        outcome, raw, normalized,
        learned_path=None if followup or not settings.learn else learned_file(),
        dry=environ.get("OMARCHY_VOICE_DRY") == "1",
    )
    return 0


def handle(raw, normalized, environ=None):
    """One utterance. 0 if this stage finished it, 10 to call the planner."""
    environ = os.environ if environ is None else environ
    settings = resolve_settings(load_config(config_path(environ)), environ)
    pending = load_pending()
    if pending is not None:
        # Drop the file before any argv exists as an act. A crash on the
        # way to the spawn must not leave a destructive command to replay.
        clear_pending()
        outcome = resolve_followup(pending, raw, normalized, settings, environ)
        return _finish(outcome, raw, normalized, settings, environ, True)
    outcome = consult(
        normalized, raw,
        settings=settings,
        socket_path=socket_path(environ),
        active_window=read_active_window(),
    )
    return _finish(outcome, raw, normalized, settings, environ, False)


def navigator_enabled(environ=None):
    """Whether this process should offer a sentence to the navigator."""
    environ = os.environ if environ is None else environ
    return resolve_settings(load_config(config_path(environ)), environ).enabled


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    try:
        if argv and argv[0] == "enabled":
            return 0 if navigator_enabled() else 1
        if argv and argv[0] == "pending":
            return 0 if load_pending() else 1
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
