"""The optional navigator between the phrase table and the planner.

Run: python3 -m unittest discover -s tests

Off unless the config or OMARCHY_VOICE_NAVIGATOR says otherwise. The phrase
table, a complaint, and an Omarchy question never reach the socket. What
does is one transcript, over a Unix socket. A follow-up also echoes the
pending question. A missing socket or a timeout falls through to the
planner. An argv is vetted unless the daemon marks it as its own table.
A confirm is not an act: its argv runs only after a clear yes.
"""

import contextlib
import io
import json
import os
import pathlib
import signal
import socket
import subprocess
import tempfile
import threading
import time
import unittest

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
import sys
sys.path.insert(0, str(ROOT / "lib"))
import omarchy_voice_navigator as nav  # noqa: E402
import omarchy_voice_vet as vetting  # noqa: E402

COMMAND = ROOT / "bin" / "omarchy-voice-command"
CHECK = "\uf012c"
REFUSED = "\uf0026"


class FakeDaemon:
    """One-shot Unix server that speaks the navigator's line protocol."""

    def __init__(self, reply, delay=0, path=None):
        self.delay = delay
        self.reply = reply
        self.requests = []
        self.ready = threading.Event()
        self._stop = threading.Event()
        if path is None:
            self._dir = tempfile.TemporaryDirectory()
            self.path = os.path.join(self._dir.name, "nav.sock")
        else:
            self._dir = None
            self.path = str(path)
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()
        if not self.ready.wait(2):
            raise RuntimeError("fake navigator did not bind")

    def _run(self):
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(self.path)
        srv.listen(1)
        srv.settimeout(0.2)
        self.ready.set()
        try:
            while not self._stop.is_set():
                try:
                    conn, _ = srv.accept()
                except socket.timeout:
                    continue
                with conn:
                    conn.settimeout(2)
                    buf = b""
                    try:
                        while b"\n" not in buf and len(buf) < 65536:
                            chunk = conn.recv(4096)
                            if not chunk:
                                break
                            buf += chunk
                    except socket.timeout:
                        pass
                    self.requests.append(buf.decode("utf-8", "replace"))
                    end = time.monotonic() + self.delay
                    while time.monotonic() < end and not self._stop.is_set():
                        time.sleep(0.02)
                    payload = self.reply(buf) if callable(self.reply) else self.reply
                    if isinstance(payload, str):
                        payload = payload.encode()
                    try:
                        conn.sendall(payload)
                    except OSError:
                        pass
        finally:
            srv.close()

    def close(self):
        self._stop.set()
        self.thread.join(2)
        if self._dir is not None:
            self._dir.cleanup()


def line(obj):
    return json.dumps(obj) + "\n"


def enabled(**env):
    base = {"OMARCHY_VOICE_NAVIGATOR": "1"}
    base.update(env)
    return nav.resolve_settings({}, base)


class Settings(unittest.TestCase):
    def test_off_unless_config_or_env_says_so(self):
        self.assertFalse(nav.resolve_settings({}, {}).enabled)
        self.assertFalse(nav.resolve_settings({"navigator": {}}, {}).enabled)
        self.assertTrue(nav.resolve_settings({"navigator": {"enabled": True}}, {}).enabled)
        self.assertTrue(nav.resolve_settings({"navigator": {"enabled": "true"}}, {}).enabled)
        self.assertFalse(nav.resolve_settings({"navigator": {"enabled": "yes please"}}, {}).enabled)
        self.assertTrue(nav.resolve_settings({}, {"OMARCHY_VOICE_NAVIGATOR": "1"}).enabled)
        self.assertTrue(nav.resolve_settings({}, {"OMARCHY_VOICE_NAVIGATOR": "yes"}).enabled)
        # The environment is the override, in both directions.
        self.assertFalse(nav.resolve_settings(
            {"navigator": {"enabled": True}}, {"OMARCHY_VOICE_NAVIGATOR": "0"}).enabled)
        self.assertTrue(nav.resolve_settings(
            {"navigator": {"enabled": False}}, {"OMARCHY_VOICE_NAVIGATOR": "on"}).enabled)
        self.assertFalse(nav.resolve_settings({}, {"OMARCHY_VOICE_NAVIGATOR": "maybe"}).enabled)

    def test_timeout_defaults_and_is_capped(self):
        self.assertEqual(nav.resolve_settings({}, {}).timeout, 2.5)
        self.assertEqual(nav.resolve_settings({"navigator": {"timeout_secs": 4}}, {}).timeout, 4.0)
        self.assertEqual(nav.resolve_settings(
            {"navigator": {"timeout_secs": 4}},
            {"OMARCHY_VOICE_NAVIGATOR_TIMEOUT": "1.5"}).timeout, 1.5)
        self.assertEqual(nav.resolve_settings({"navigator": {"timeout_secs": "nope"}}, {}).timeout, 2.5)
        self.assertEqual(nav.resolve_settings({"navigator": {"timeout_secs": 0}}, {}).timeout, 2.5)
        self.assertEqual(nav.resolve_settings({"navigator": {"timeout_secs": -3}}, {}).timeout, 2.5)
        self.assertEqual(nav.resolve_settings({"navigator": {"timeout_secs": 9999}}, {}).timeout, 30.0)

    def test_learning_is_off_unless_the_config_asks(self):
        self.assertFalse(nav.resolve_settings({}, {}).learn)
        self.assertFalse(nav.resolve_settings({"navigator": {"enabled": True}}, {}).learn)
        self.assertTrue(nav.resolve_settings({"navigator": {"learn": True}}, {}).learn)
        self.assertFalse(nav.resolve_settings({"navigator": {"learn": "no"}}, {}).learn)

    def test_socket_path_follows_the_runtime_directory(self):
        self.assertIsNone(nav.socket_path({}))
        self.assertEqual(
            nav.socket_path({"XDG_RUNTIME_DIR": "/run/user/1"}),
            "/run/user/1/omarchy-voice-navigator/nav.sock",
        )


class Request(unittest.TestCase):
    def test_only_the_transcript_is_sent(self):
        body = nav.request_body("volume up", "turn the volume up")
        self.assertEqual(body, {
            "v": 1,
            "normalized": "volume up",
            "raw": "turn the volume up",
        })
        self.assertNotIn("windows", body)
        self.assertNotIn("players", body)
        self.assertNotIn("duration_seconds", body)
        self.assertNotIn("active_window", body)

    def test_the_active_window_is_sent_when_hyprctl_has_one(self):
        window = nav.active_window_from_payload(
            '{"class":"firefox","initialClass":"firefox","title":"Netflix","workspace":{"id":1}}'
        )
        self.assertEqual(window, {
            "class": "firefox",
            "initialClass": "firefox",
            "title": "Netflix",
        })
        body = nav.request_body("skip 30 seconds", "skip 30 seconds", active_window=window)
        self.assertEqual(body["v"], 1)
        self.assertEqual(body["normalized"], "skip 30 seconds")
        self.assertEqual(body["active_window"], window)
        self.assertNotIn("windows", body)

    def test_a_missing_hyprctl_omits_the_window(self):
        self.assertIsNone(nav.active_window_from_payload("not json"))
        self.assertIsNone(nav.active_window_from_payload("[]"))
        self.assertIsNone(nav.read_active_window(command=lambda: (1, "")))
        body = nav.request_body("volume up", "volume up", active_window=None)
        self.assertNotIn("active_window", body)

    def test_a_raw_transcript_past_the_limit_is_omitted(self):
        body = nav.request_body("volume up", "x" * 501)
        self.assertEqual(set(body), {"v", "normalized"})

    def test_an_empty_raw_transcript_is_omitted(self):
        self.assertNotIn("raw", nav.request_body("volume up", ""))
        self.assertNotIn("raw", nav.request_body("volume up", None))

    def test_a_follow_up_echoes_pending(self):
        pending = {
            "kind": "confirm",
            "options": [{"label": "Closed window", "argv": ["date"], "action_id": "close-window"}],
        }
        body = nav.request_body("yes", "yes", pending=pending)
        self.assertEqual(body["pending"]["kind"], "confirm")
        self.assertEqual(body["pending"]["options"][0]["argv"], ["date"])
        self.assertNotIn("pending", nav.request_body("volume up", "volume up"))


class Socket(unittest.TestCase):
    def setUp(self):
        self.daemon = None

    def tearDown(self):
        if self.daemon is not None:
            self.daemon.close()

    def ask(self, reply, phrase=("volume up", "volume up"), settings=None, delay=0, path=None):
        self.daemon = FakeDaemon(reply, delay=delay, path=path)
        started = time.monotonic()
        outcome = nav.consult(
            phrase[0], phrase[1],
            settings=settings or enabled(),
            socket_path=self.daemon.path,
        )
        outcome.elapsed = time.monotonic() - started
        return outcome

    def test_act_returns_the_argv_and_sends_only_the_transcript(self):
        outcome = self.ask(line({
            "v": 1, "disposition": "act",
            "argv": ["date"], "confirm": "The date",
            "trace": [{"node": "choice/x"}],
        }))
        self.assertEqual(outcome.kind, "act")
        self.assertEqual(outcome.argv, ["date"])
        self.assertEqual(outcome.confirm, "The date")
        self.assertFalse(outcome.pre_vetted)
        sent = json.loads(self.daemon.requests[0])
        self.assertEqual(sent, {"v": 1, "normalized": "volume up", "raw": "volume up"})

    def test_a_navigator_table_action_skips_vet(self):
        outcome = self.ask(line({
            "v": 1, "disposition": "act", "table": "navigator",
            "argv": ["wtype", "-k", "Right"], "confirm": "Skip",
        }))
        self.assertEqual(outcome.kind, "act")
        self.assertTrue(outcome.pre_vetted)
        self.assertEqual(outcome.argv, ["wtype", "-k", "Right"])
        # The same argv without the table mark is a refusal, not an action.
        self.daemon.close()
        self.daemon = None
        refused = self.ask(line({
            "v": 1, "disposition": "act",
            "argv": ["wtype", "-k", "Right"], "confirm": "Skip",
        }))
        self.assertEqual(refused.kind, "refuse")
        self.assertFalse(refused.pre_vetted)

    def test_the_request_includes_the_active_window(self):
        window = {
            "class": "firefox",
            "initialClass": "firefox",
            "title": "Netflix",
        }
        self.daemon = FakeDaemon(line({
            "v": 1, "disposition": "handoff", "reason": "abstain", "trace": [],
        }))
        nav.consult(
            "skip 30 seconds", "skip 30 seconds",
            settings=enabled(), socket_path=self.daemon.path, active_window=window,
        )
        sent = json.loads(self.daemon.requests[0])
        self.assertEqual(sent["active_window"], window)
        self.assertEqual(sent["v"], 1)
        self.assertEqual(sent["normalized"], "skip 30 seconds")
        self.assertNotIn("windows", sent)

    def test_target_not_focused_stops_here(self):
        outcome = self.ask(line({
            "v": 1, "disposition": "handoff", "reason": "target_not_focused", "trace": [],
        }))
        self.assertEqual(outcome.kind, "refuse")
        self.assertEqual(outcome.confirm, "Netflix isn't in front")
        self.assertIsNone(outcome.argv)

    def test_too_many_presses_stops_here(self):
        outcome = self.ask(line({
            "v": 1, "disposition": "handoff", "reason": "too_many_presses", "trace": [],
        }))
        self.assertEqual(outcome.kind, "refuse")
        self.assertEqual(outcome.confirm, "That's too far to skip")
        self.assertIsNone(outcome.argv)

    def test_other_handoff_reasons_still_continue(self):
        for reason in ("abstain", "low_confidence", "unbound_slot", "unsupported", "timeout", "engine"):
            with self.subTest(reason=reason):
                outcome = nav.interpret({"v": 1, "disposition": "handoff", "reason": reason, "trace": []})
                self.assertEqual(outcome.kind, "handoff")

    def test_handoff_lets_the_planner_continue(self):
        outcome = self.ask(line({
            "v": 1, "disposition": "handoff", "reason": "abstain", "trace": [],
        }))
        self.assertEqual(outcome.kind, "handoff")
        self.assertEqual(outcome.reason, "abstain")
        self.assertIsNone(outcome.argv)

    def test_a_vet_handoff_is_a_refusal(self):
        outcome = self.ask(line({
            "v": 1, "disposition": "handoff", "reason": "vet",
            "argv": ["rm", "-rf", "/"],
        }))
        self.assertEqual(outcome.kind, "refuse")
        self.assertIn("allowlist", outcome.reason)
        self.assertIsNone(outcome.argv)

    def test_an_argv_vet_refuses_does_not_fall_through(self):
        outcome = self.ask(line({
            "v": 1, "disposition": "act",
            "argv": ["rm", "-rf", "/"], "confirm": "Nope",
        }))
        self.assertEqual(outcome.kind, "refuse")
        self.assertIn("allowlist", outcome.reason)

    def test_timeout_falls_through_without_waiting_out_the_server(self):
        outcome = self.ask(
            line({"v": 1, "disposition": "handoff", "reason": "abstain"}),
            settings=enabled(OMARCHY_VOICE_NAVIGATOR_TIMEOUT="0.2"),
            delay=5,
        )
        self.assertEqual(outcome.kind, "fallthrough")
        self.assertTrue(any("timed out" in item for item in outcome.logs))
        self.assertLess(outcome.elapsed, 1.0)

    def test_a_missing_socket_falls_through_immediately(self):
        missing = os.path.join(tempfile.mkdtemp(), "nav.sock")
        started = time.monotonic()
        outcome = nav.consult(
            "volume up", "volume up",
            settings=enabled(OMARCHY_VOICE_NAVIGATOR_TIMEOUT="2.5"),
            socket_path=missing,
        )
        elapsed = time.monotonic() - started
        self.assertEqual(outcome.kind, "fallthrough")
        self.assertTrue(any("socket" in item for item in outcome.logs))
        self.assertLess(elapsed, 0.4)

    def test_disabled_does_not_connect(self):
        outcome = self.ask(
            line({"v": 1, "disposition": "act", "argv": ["date"], "confirm": "The date"}),
            settings=nav.resolve_settings({}, {}),
            delay=5,
        )
        self.assertEqual(outcome.kind, "fallthrough")
        self.assertEqual(outcome.logs, [])
        self.assertEqual(self.daemon.requests, [])
        self.assertLess(outcome.elapsed, 0.4)

    def test_a_line_that_is_not_a_decision_falls_through(self):
        for reply in ("not json\n", line({"v": 2, "disposition": "act"}), line({"v": 1}), "\n"):
            if self.daemon is not None:
                self.daemon.close()
                self.daemon = None
            with self.subTest(reply=reply):
                outcome = self.ask(reply)
                self.assertEqual(outcome.kind, "fallthrough")
                self.assertTrue(outcome.logs)

    def test_a_transcript_outside_the_limit_is_not_sent(self):
        outcome = self.ask("unused\n", phrase=("y" * 501, "y" * 501))
        self.assertEqual(outcome.kind, "fallthrough")
        self.assertEqual(self.daemon.requests, [])


class Perform(unittest.TestCase):
    def setUp(self):
        self.daemon = None
        self.spawned = []
        self.notes = []
        self.said = []
        self.learned = pathlib.Path(tempfile.mkdtemp()) / "voice-learned.json"

    def tearDown(self):
        if self.daemon is not None:
            self.daemon.close()

    def act(self, obj):
        self.daemon = FakeDaemon(line(obj))
        outcome = nav.consult(
            "play some jazz", "Play some jazz",
            settings=enabled(), socket_path=self.daemon.path,
        )
        nav.perform(
            outcome, "Play some jazz", "play some jazz",
            spawn=lambda argv: self.spawned.append(list(argv)) or None,
            notify=lambda title, body, icon, timeout: self.notes.append((title, body, icon, timeout)),
            speak=lambda text: self.said.append(text),
            learned_path=self.learned,
        )
        return outcome

    def test_a_vetted_act_is_hardened_notified_and_learned(self):
        outcome = self.act({
            "v": 1, "disposition": "act",
            "argv": ["curl", "https://example.com"], "confirm": "Weather",
        })
        self.assertEqual(outcome.kind, "act")
        self.assertEqual(self.spawned, [vetting.harden(["curl", "https://example.com"])])
        self.assertIn("-q", self.spawned[0])
        title, body, icon, timeout = self.notes[0]
        self.assertEqual(title, "Weather")
        self.assertIn("Play some jazz", body)
        self.assertEqual(icon, CHECK)
        self.assertEqual(timeout, 4000)
        self.assertEqual(self.said, [])
        stored = json.loads(self.learned.read_text())
        self.assertEqual(stored["play some jazz"]["say"], "Weather")
        self.assertEqual(stored["play some jazz"]["commands"], [["curl", "https://example.com"]])
        # Replay still has to pass vet. The stored argv is the one vet accepted.
        self.assertIsNone(vetting.vet(stored["play some jazz"]["commands"][0]))

    def test_a_table_action_runs_and_is_learned_unvetted(self):
        outcome = self.act({
            "v": 1, "disposition": "act", "table": "navigator",
            "argv": ["wtype", "-k", "Right"], "confirm": "Skip",
        })
        self.assertEqual(outcome.kind, "act")
        self.assertEqual(self.spawned, [["wtype", "-k", "Right"]])
        stored = json.loads(self.learned.read_text())
        self.assertEqual(stored["play some jazz"]["commands"], [["wtype", "-k", "Right"]])
        # The planner re-vets on replay, so this entry cannot run from the cache.
        self.assertIsNotNone(vetting.vet(stored["play some jazz"]["commands"][0]))

    def test_a_focused_window_refusal_is_spoken_and_not_started(self):
        for reason, message in (
            ("target_not_focused", "Netflix isn't in front"),
            ("too_many_presses", "That's too far to skip"),
        ):
            with self.subTest(reason=reason):
                self.spawned.clear()
                self.notes.clear()
                self.said.clear()
                outcome = nav.interpret({
                    "v": 1, "disposition": "handoff", "reason": reason, "trace": [],
                })
                nav.perform(
                    outcome, "skip 30 seconds", "skip 30 seconds",
                    spawn=lambda argv: self.spawned.append(list(argv)) or None,
                    notify=lambda title, body, icon, timeout: self.notes.append((title, body, icon, timeout)),
                    speak=lambda text: self.said.append(text),
                    learned_path=self.learned,
                )
                self.assertEqual(self.spawned, [])
                self.assertEqual(self.notes[0][0], message)
                self.assertIn("skip 30 seconds", self.notes[0][1])
                self.assertEqual(self.said, [message])
                self.assertFalse(self.learned.exists())

    def test_a_refusal_is_spoken_and_not_started_or_learned(self):
        outcome = self.act({
            "v": 1, "disposition": "act",
            "argv": ["rm", "-rf", "/"], "confirm": "Nope",
        })
        self.assertEqual(outcome.kind, "refuse")
        self.assertEqual(self.spawned, [])
        self.assertEqual(self.notes[0][0], "Not allowed")
        self.assertEqual(self.notes[0][2], REFUSED)
        self.assertTrue(self.said)
        self.assertFalse(self.learned.exists())

    def test_a_failed_start_is_reported_and_not_learned(self):
        self.daemon = FakeDaemon(line({
            "v": 1, "disposition": "act", "argv": ["date"], "confirm": "The date",
        }))
        outcome = nav.consult("date", "date", settings=enabled(), socket_path=self.daemon.path)
        nav.perform(
            outcome, "date", "date",
            spawn=lambda argv: "exited 1",
            notify=lambda title, body, icon, timeout: self.notes.append((title, body, icon, timeout)),
            speak=lambda text: self.said.append(text),
            learned_path=self.learned,
        )
        self.assertEqual(self.notes[0][0], "That didn't work")
        self.assertFalse(self.learned.exists())

    def test_a_program_that_stays_open_is_not_a_failure(self):
        pidfile = pathlib.Path(tempfile.mkdtemp()) / "pid"
        script = (
            "import os, time, pathlib; "
            f"pathlib.Path({str(pidfile)!r}).write_text(str(os.getpid())); "
            "time.sleep(30)"
        )
        try:
            failure = nav.default_spawn([sys.executable, "-c", script], grace=0.3)
            self.assertIsNone(failure)
        finally:
            deadline = time.monotonic() + 1
            while time.monotonic() < deadline and not pidfile.exists():
                time.sleep(0.02)
            if pidfile.exists():
                os.kill(int(pidfile.read_text()), signal.SIGTERM)

    def test_stdout_carries_the_failure_line_when_stderr_is_empty(self):
        failure = nav.default_spawn([
            sys.executable, "-c",
            "import sys; sys.stdout.write('lua syntax error\\n'); raise SystemExit(1)",
        ])
        self.assertEqual(failure.rc, 1)
        self.assertEqual(failure.line, "lua syntax error")

    def test_a_nonzero_exit_is_a_failure_and_is_not_learned(self):
        self.daemon = FakeDaemon(line({
            "v": 1, "disposition": "act",
            "argv": ["hyprctl", "dispatch", "workspace", "2"], "confirm": "Workspace 2",
        }))
        outcome = nav.consult(
            "workspace 2", "go to workspace 2",
            settings=enabled(), socket_path=self.daemon.path,
        )
        failure = nav.default_spawn([
            sys.executable, "-c",
            "import sys, time; time.sleep(0.4); sys.stderr.write('lua syntax error\\n'); raise SystemExit(1)",
        ])
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            nav.perform(
                outcome, "go to workspace 2", "workspace 2",
                spawn=lambda argv: failure,
                notify=lambda title, body, icon, timeout: self.notes.append((title, body, icon, timeout)),
                speak=lambda text: self.said.append(text),
                learned_path=self.learned,
            )
        self.assertEqual(failure.rc, 1)
        self.assertEqual(failure.line, "lua syntax error")
        self.assertEqual(self.notes[0][0], "That didn't work")
        self.assertEqual(self.notes[0][2], REFUSED)
        self.assertNotEqual(self.notes[0][2], CHECK)
        self.assertEqual(self.said, ["That didn't work."])
        self.assertIn(
            "voice-nav: failed: hyprctl dispatch workspace 2 rc=1 lua syntax error",
            stderr.getvalue(),
        )
        self.assertFalse(self.learned.exists())


class _DispatchHarness:
    """The real dispatcher: phrase table, then this hook, then the planner."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = pathlib.Path(self.tmp.name)
        self.home = root / "home"
        self.config_home = root / "config"
        self.runtime = root / "run"
        self.stubs = root / "bin"
        self.records = root / "records"
        for path in (self.home, self.config_home / "omarchy", self.runtime, self.stubs, self.records):
            path.mkdir(parents=True)
        os.chmod(self.runtime, 0o700)
        (self.config_home / "omarchy" / "voice-wake.json").write_text("{}\n")
        for name in ("omarchy-voice-plan", "omarchy-voice-diagnose", "omarchy-voice-help",
                     "omarchy-notification-send", "omarchy-voice-say", "omarchy",
                     "date", "wtype", "rm", "claude"):
            self.stub(name)
        (self.stubs / "omarchy-default-agent").write_text("#!/bin/sh\necho claude\n")
        (self.stubs / "omarchy-default-agent").chmod(0o755)
        self.daemon = None

    def tearDown(self):
        if self.daemon is not None:
            self.daemon.close()
        self.tmp.cleanup()

    def stub(self, name):
        path = self.stubs / name
        record = self.records / name
        path.write_text(
            "#!/bin/sh\n"
            f"printf '%s\\n' \"$@\" >> {str(record)!r}\n"
            f"touch {str(self.records / (name + '.called'))!r}\n"
        )
        path.chmod(0o755)

    def env(self, **extra):
        env = os.environ.copy()
        env["HOME"] = str(self.home)
        env["XDG_CONFIG_HOME"] = str(self.config_home)
        env["XDG_RUNTIME_DIR"] = str(self.runtime)
        env["PATH"] = str(self.stubs) + os.pathsep + env.get("PATH", "")
        env.pop("OMARCHY_VOICE_NAVIGATOR", None)
        env.pop("OMARCHY_VOICE_NAVIGATOR_TIMEOUT", None)
        env.pop("OMARCHY_VOICE_DRY", None)
        env.update(extra)
        return env

    def listen(self, reply, delay=0):
        directory = self.runtime / "omarchy-voice-navigator"
        directory.mkdir(mode=0o700, exist_ok=True)
        os.chmod(directory, 0o700)
        self.daemon = FakeDaemon(reply, delay=delay, path=directory / "nav.sock")
        return self.daemon

    def say(self, phrase, **extra):
        return subprocess.run(
            ["bash", str(COMMAND), "text", phrase],
            env=self.env(**extra), capture_output=True, text=True, timeout=15,
        )

    def called(self, name):
        return (self.records / f"{name}.called").exists()

    def record(self, name):
        path = self.records / name
        return path.read_text() if path.exists() else ""


class Dispatch(_DispatchHarness, unittest.TestCase):
    def test_the_phrase_table_does_not_ask_the_navigator(self):
        self.listen(line({"v": 1, "disposition": "act", "argv": ["date"], "confirm": "Date"}))
        out = self.say("volume up", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(self.daemon.requests, [])
        self.assertIn("audio", self.record("omarchy"))
        self.assertFalse(self.called("omarchy-voice-plan"))

    def test_the_config_file_enables_it_without_the_environment(self):
        (self.config_home / "omarchy" / "voice-wake.json").write_text(
            json.dumps({"navigator": {"enabled": True, "timeout_secs": 2.5}}) + "\n"
        )
        self.listen(line({"v": 1, "disposition": "handoff", "reason": "abstain", "trace": []}))
        out = self.say("Play some jazz")
        self.assertEqual(out.returncode, 0, out.stderr)
        sent = json.loads(self.daemon.requests[0])
        self.assertEqual(sent["normalized"], "play some jazz")
        self.assertTrue(self.called("omarchy-voice-plan"))

    def test_disabled_by_default_and_the_planner_still_runs(self):
        self.listen(line({"v": 1, "disposition": "act", "argv": ["date"], "confirm": "Date"}))
        out = self.say("Play some jazz")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(self.daemon.requests, [])
        self.assertTrue(self.called("omarchy-voice-plan"))
        self.assertNotIn("voice-nav:", out.stderr)

    def test_handoff_reaches_the_planner_with_only_the_transcript(self):
        self.listen(line({"v": 1, "disposition": "handoff", "reason": "low_confidence", "trace": []}))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        sent = json.loads(self.daemon.requests[0])
        self.assertEqual(set(sent), {"v", "normalized", "raw"})
        self.assertEqual(sent["raw"], "Play some jazz")
        self.assertNotIn("windows", sent)
        self.assertTrue(self.called("omarchy-voice-plan"))
        self.assertIn("Play some jazz", self.record("omarchy-voice-plan"))
        self.assertFalse(self.called("date"))

    def test_act_runs_through_vet_and_shows_the_phrase_table_notification(self):
        self.listen(line({
            "v": 1, "disposition": "act", "argv": ["date"], "confirm": "The date",
        }))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertTrue(self.called("date"))
        self.assertEqual(self.record("date").strip(), "")
        note = self.record("omarchy-notification-send")
        self.assertIn("The date", note)
        self.assertIn("Play some jazz", note)
        learned_path = self.home / ".local/share/omarchy/voice-learned.json"
        self.assertFalse(learned_path.exists())

    def test_learning_is_a_config_option_and_off_by_default(self):
        (self.config_home / "omarchy" / "voice-wake.json").write_text(
            json.dumps({"navigator": {"enabled": True, "learn": True}}) + "\n"
        )
        self.listen(line({
            "v": 1, "disposition": "act", "argv": ["date"], "confirm": "The date",
        }))
        out = self.say("Play some jazz")
        self.assertEqual(out.returncode, 0, out.stderr)
        learned = json.loads((self.home / ".local/share/omarchy/voice-learned.json").read_text())
        self.assertEqual(learned["play some jazz"]["commands"], [["date"]])
        self.assertIsNone(vetting.vet(learned["play some jazz"]["commands"][0]))

    def test_a_failing_command_is_not_announced_as_success(self):
        hypr = self.stubs / "hyprctl"
        hypr.write_text(
            "#!/bin/sh\n"
            "echo 'lua syntax error' >&2\n"
            "exit 1\n"
        )
        hypr.chmod(0o755)
        self.listen(line({
            "v": 1, "disposition": "act",
            "argv": ["hyprctl", "dispatch", "workspace", "2"],
            "confirm": "Workspace 2",
        }))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"))
        note = self.record("omarchy-notification-send")
        self.assertIn("That didn't work", note)
        self.assertNotIn("Workspace 2", note)
        self.assertIn("That didn't work", self.record("omarchy-voice-say"))
        self.assertIn(
            "voice-nav: failed: hyprctl dispatch workspace 2 rc=1 lua syntax error",
            out.stderr,
        )
        self.assertFalse((self.home / ".local/share/omarchy/voice-learned.json").exists())

    def test_a_navigator_table_action_runs_without_vet(self):
        self.listen(line({
            "v": 1, "disposition": "act", "table": "navigator",
            "argv": ["wtype", "-k", "Right"], "confirm": "Skip",
        }))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertEqual(self.record("wtype").splitlines(), ["-k", "Right"])

    def test_a_refused_argv_does_not_run_or_reach_the_planner(self):
        self.listen(line({
            "v": 1, "disposition": "act", "argv": ["rm", "-rf", "/"], "confirm": "Nope",
        }))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertFalse(self.called("rm"))
        self.assertIn("Not allowed", self.record("omarchy-notification-send"))

    def test_the_dispatcher_sends_the_active_window(self):
        hypr = self.stubs / "hyprctl"
        hypr.write_text(
            "#!/bin/sh\n"
            "printf '%s\\n' '{\"class\":\"firefox\",\"initialClass\":\"firefox\",\"title\":\"Netflix\"}'\n"
        )
        hypr.chmod(0o755)
        self.listen(line({"v": 1, "disposition": "handoff", "reason": "abstain", "trace": []}))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        sent = json.loads(self.daemon.requests[0])
        self.assertEqual(sent["active_window"], {
            "class": "firefox",
            "initialClass": "firefox",
            "title": "Netflix",
        })
        self.assertEqual(sent["v"], 1)
        self.assertIn("normalized", sent)

    def test_target_not_focused_does_not_reach_the_planner(self):
        self.listen(line({
            "v": 1, "disposition": "handoff", "reason": "target_not_focused", "trace": [],
        }))
        out = self.say("skip 30 seconds", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("Netflix isn't in front", self.record("omarchy-notification-send"))
        self.assertIn("Netflix isn't in front", self.record("omarchy-voice-say"))

    def test_too_many_presses_does_not_reach_the_planner(self):
        self.listen(line({
            "v": 1, "disposition": "handoff", "reason": "too_many_presses", "trace": [],
        }))
        out = self.say("skip ten minutes", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("That's too far to skip", self.record("omarchy-notification-send"))
        self.assertIn("That's too far to skip", self.record("omarchy-voice-say"))

    def test_a_vet_handoff_does_not_reach_the_planner(self):
        self.listen(line({
            "v": 1, "disposition": "handoff", "reason": "vet", "argv": ["rm", "-rf", "/"],
        }))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertFalse(self.called("rm"))

    def test_a_missing_socket_falls_through_to_the_planner(self):
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertTrue(self.called("omarchy-voice-plan"))
        self.assertIn("voice-nav:", out.stderr)
        self.assertIn("falling through", out.stderr)
        self.assertFalse(self.called("date"))

    def test_a_complaint_and_a_question_never_reach_the_socket(self):
        self.listen(line({"v": 1, "disposition": "act", "argv": ["date"], "confirm": "Date"}))
        out = self.say("the wifi won't connect", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline and not self.called("omarchy-voice-diagnose"):
            time.sleep(0.05)
        self.assertTrue(self.called("omarchy-voice-diagnose"))
        self.assertEqual(self.daemon.requests, [])
        self.assertFalse(self.called("omarchy-voice-plan"))

        out = self.say("how do I lock the screen", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline and not self.called("omarchy-voice-help"):
            time.sleep(0.05)
        self.assertTrue(self.called("omarchy-voice-help"))
        self.assertEqual(self.daemon.requests, [])


CONFIRM = {
    "v": 1,
    "disposition": "confirm",
    "reason": "destructive",
    "action_id": "close-window",
    "argv": ["date"],
    "confirm": "Closed window",
    "prompt": "Confirm: Closed window?",
    "options": [{
        "label": "Closed window",
        "action_id": "close-window",
        "argv": ["date"],
    }],
}


def _quiet_perform(outcome, spawned, said):
    nav.perform(
        outcome, "close this", "close this",
        spawn=lambda argv: spawned.append(list(argv)) or None,
        notify=lambda *args: None,
        speak=lambda text: said.append(text),
    )


class Decisions(unittest.TestCase):
    """Dispositions that must not spawn, and the yes/no that follows a confirm."""

    def test_a_confirm_keeps_its_argv_off_the_outcome(self):
        outcome = nav.interpret(CONFIRM)
        self.assertEqual(outcome.kind, "confirm")
        self.assertIsNone(outcome.argv)
        self.assertEqual(outcome.prompt, "Confirm: Closed window?")
        self.assertEqual(outcome.options[0]["argv"], ["date"])

    def test_a_confirm_with_only_a_top_level_argv_still_is_not_an_act(self):
        outcome = nav.interpret({
            "v": 1, "disposition": "confirm", "reason": "destructive",
            "argv": ["hyprctl", "dispatch", "killactive"], "confirm": "Closed window",
        })
        self.assertEqual(outcome.kind, "confirm")
        self.assertIsNone(outcome.argv)
        self.assertEqual(outcome.options[0]["argv"], ["hyprctl", "dispatch", "killactive"])
        self.assertEqual(outcome.prompt, "Confirm: Closed window?")

    def test_performing_a_confirm_does_not_spawn_even_if_an_argv_is_attached(self):
        outcome = nav.interpret(CONFIRM)
        outcome.argv = ["date"]
        spawned, said = [], []
        _quiet_perform(outcome, spawned, said)
        self.assertEqual(spawned, [])
        self.assertEqual(said, ["Confirm: Closed window?"])

    def test_not_understood_and_an_unknown_disposition_do_nothing(self):
        samples = (
            {"v": 1, "disposition": "not_understood", "prompt": "I didn't understand that", "argv": ["date"]},
            {"v": 1, "disposition": "handoff", "reason": "didnt_understand",
             "prompt": "I didn't understand that", "outside": True, "argv": ["date"]},
            {"v": 1, "disposition": "shrug", "argv": ["date"], "prompt": "Shrug"},
        )
        for data in samples:
            with self.subTest(disposition=data["disposition"], reason=data.get("reason")):
                outcome = nav.interpret(data)
                self.assertEqual(outcome.kind, "not_understood")
                self.assertIsNone(outcome.argv)
                self.assertEqual(outcome.prompt, nav.NOT_UNDERSTOOD)
                spawned, said = [], []
                _quiet_perform(outcome, spawned, said)
                self.assertEqual(spawned, [])
                self.assertEqual(said, [nav.NOT_UNDERSTOOD])

    def test_a_missing_disposition_still_falls_through_and_a_known_handoff_still_continues(self):
        self.assertEqual(nav.interpret({"v": 1}).kind, "fallthrough")
        self.assertEqual(
            nav.interpret({"v": 1, "disposition": "handoff", "reason": "abstain"}).kind,
            "handoff",
        )
        cancelled = nav.interpret({
            "v": 1, "disposition": "handoff", "reason": "cancelled", "argv": ["date"],
        })
        self.assertEqual(cancelled.kind, "cancelled")
        self.assertIsNone(cancelled.argv)

    def test_only_a_clear_yes_turns_a_confirm_into_an_act(self):
        pending = {
            "kind": "confirm", "table": None,
            "options": [{"label": "Closed window", "argv": ["date"]}],
        }
        for text in ("no", "nope", "cancel", "dont", "maybe", "yes no", "close it", ""):
            with self.subTest(text=text):
                outcome = nav.local_followup(pending, text)
                self.assertNotEqual(outcome.kind, "act")
                self.assertIsNone(outcome.argv)
        for text in ("yes", "yeah", "yep", "y", "ok", "okay", "confirm", "do it", "yes please"):
            with self.subTest(text=text):
                outcome = nav.local_followup(pending, text)
                self.assertEqual(outcome.kind, "act")
                self.assertEqual(outcome.argv, ["date"])
                self.assertFalse(outcome.pre_vetted)

    def test_a_yes_does_not_run_an_argv_vet_refuses(self):
        pending = {
            "kind": "confirm", "table": None,
            "options": [{"label": "Nope", "argv": ["rm", "-rf", "/"]}],
        }
        outcome = nav.local_followup(pending, "yes")
        self.assertEqual(outcome.kind, "refuse")
        self.assertIsNone(outcome.argv)
        spawned = []
        _quiet_perform(outcome, spawned, [])
        self.assertEqual(spawned, [])

    def test_a_local_yes_honours_a_navigator_table(self):
        argv = ["wtype", "-k", "Right"]
        bare = {"kind": "confirm", "table": None, "options": [{"label": "Skip", "argv": argv}]}
        self.assertEqual(nav.local_followup(bare, "yes").kind, "refuse")
        marked = {"kind": "confirm", "table": "navigator", "options": [{"label": "Skip", "argv": argv}]}
        outcome = nav.local_followup(marked, "yes")
        self.assertEqual(outcome.kind, "act")
        self.assertTrue(outcome.pre_vetted)
        self.assertEqual(outcome.argv, argv)

    def test_a_clarify_pick_routes_and_a_destructive_pick_asks_again(self):
        pending = {
            "kind": "clarify", "table": None,
            "options": [
                {"label": "Close", "argv": ["hyprctl", "dispatch", "killactive"]},
                {"label": "Calendar", "argv": ["cal"]},
            ],
        }
        closed = nav.local_followup(pending, "close")
        self.assertEqual(closed.kind, "confirm")
        self.assertIsNone(closed.argv)
        spawned = []
        _quiet_perform(closed, spawned, [])
        self.assertEqual(spawned, [])
        chosen = nav.local_followup(pending, "second")
        self.assertEqual(chosen.kind, "act")
        self.assertEqual(chosen.argv, ["cal"])
        # The daemon's clarify rule: a yes selects the first option, even
        # beside a no. That pick is destructive, so it is asked again and
        # still not started. "no" on its own selects nothing.
        again = nav.local_followup(pending, "yes no")
        self.assertEqual(again.kind, "confirm")
        self.assertIsNone(again.argv)
        self.assertEqual(again.options[0]["argv"][0], "hyprctl")
        self.assertEqual(nav.local_followup(pending, "no").kind, "not_understood")

    def test_a_clarify_target_is_not_run_locally(self):
        pending = {
            "kind": "clarify",
            "options": [
                {"label": "Firefox", "target": "choice/firefox"},
                {"label": "Terminal", "target": "choice/terminal"},
            ],
        }
        outcome = nav.local_followup(pending, "firefox")
        self.assertEqual(outcome.kind, "not_understood")
        self.assertIsNone(outcome.argv)

    def test_an_expired_confirm_is_forgotten(self):
        tmp = tempfile.TemporaryDirectory()
        os.chmod(tmp.name, 0o700)
        previous = os.environ.get("XDG_RUNTIME_DIR")
        os.environ["XDG_RUNTIME_DIR"] = tmp.name
        try:
            outcome = nav.interpret(CONFIRM)
            self.assertTrue(nav.save_pending(outcome, now=time.time() - nav.PENDING_SECONDS - 2))
            path = pathlib.Path(tmp.name) / "omarchy-voice" / "navigator-pending.json"
            self.assertEqual(os.stat(path).st_mode & 0o777, 0o600)
            self.assertEqual(nav.main(["pending"]), 1)
            self.assertFalse(path.exists())
        finally:
            if previous is None:
                os.environ.pop("XDG_RUNTIME_DIR", None)
            else:
                os.environ["XDG_RUNTIME_DIR"] = previous
            tmp.cleanup()


class Safety(_DispatchHarness, unittest.TestCase):
    """The real dispatcher: a confirm's argv runs on a clear yes and not otherwise."""

    def wipe(self, *names):
        for name in names:
            called = self.records / f"{name}.called"
            record = self.records / name
            if called.exists():
                called.unlink()
            if record.exists():
                record.unlink()

    def pending_file(self):
        return self.runtime / "omarchy-voice" / "navigator-pending.json"

    def close_daemon(self):
        if self.daemon is not None:
            self.daemon.close()
            self.daemon = None
        sock = self.runtime / "omarchy-voice-navigator" / "nav.sock"
        if sock.exists():
            sock.unlink()

    def ask(self, reply=None):
        self.close_daemon()
        self.wipe("date", "omarchy-voice-plan", "omarchy-voice-say", "omarchy-notification-send")
        self.listen(reply or line(CONFIRM))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("date"), out.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"), out.stderr)
        return out

    def test_a_confirm_disposition_never_spawns_its_argv(self):
        # The argv is on every reply, including the one that follows "yes".
        # Seeing it is not permission to run it.
        self.listen(line(CONFIRM))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("date"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        stored = json.loads(self.pending_file().read_text())
        self.assertEqual(stored["options"][0]["argv"], ["date"])
        self.assertEqual(os.stat(self.pending_file()).st_mode & 0o777, 0o600)
        self.assertIn("Confirm: Closed window?", self.record("omarchy-voice-say"))
        for answer in ("yes", "yeah", "do it", "no", "maybe", "yes no", "close it"):
            with self.subTest(answer=answer):
                self.wipe("date", "omarchy-voice-plan")
                out = self.say(answer, OMARCHY_VOICE_NAVIGATOR="1")
                self.assertEqual(out.returncode, 0, out.stderr)
                self.assertFalse(self.called("date"), answer)
                self.assertFalse(self.called("omarchy-voice-plan"), answer)

    def test_only_a_clear_yes_runs_the_confirmed_command(self):
        # A recording hyprctl, so a phrase-table "close it" cannot hide.
        # The follow-up still probes the focused window, which is not a kill.
        self.stub("hyprctl")
        refused = {
            "no": "Cancelled",
            "nope": "Cancelled",
            "cancel": "Cancelled",
            "maybe": "I didn't understand that",
            "yes no": "I didn't understand that",
            # "close it" is a phrase-table kill. It must not run while a
            # confirm is waiting, and it is not a yes.
            "close it": "I didn't understand that",
        }
        for answer, speech in refused.items():
            with self.subTest(answer=answer):
                self.ask()
                self.close_daemon()
                self.wipe("date", "omarchy-voice-plan", "omarchy-voice-say", "hyprctl")
                out = self.say(answer, OMARCHY_VOICE_NAVIGATOR="1")
                self.assertEqual(out.returncode, 0, out.stderr)
                self.assertFalse(self.called("date"), out.stderr)
                self.assertNotIn("killactive", self.record("hyprctl"))
                self.assertFalse(self.called("omarchy-voice-plan"))
                self.assertNotIn("voice-nav: vetted", out.stderr)
                self.assertIn(speech, self.record("omarchy-voice-say"))
        for answer in ("yes", "yeah", "do it", "yes please"):
            with self.subTest(answer=answer):
                self.ask()
                self.close_daemon()
                self.wipe("date", "omarchy-voice-plan")
                out = self.say(answer, OMARCHY_VOICE_NAVIGATOR="1")
                self.assertEqual(out.returncode, 0, out.stderr)
                self.assertTrue(self.called("date"), out.stderr)
                self.assertFalse(self.called("omarchy-voice-plan"))
                self.wipe("date")
                again = self.say("yes", OMARCHY_VOICE_NAVIGATOR="1")
                self.assertEqual(again.returncode, 0, again.stderr)
                self.assertFalse(self.called("date"))

    def test_a_daemon_yes_is_what_runs_and_a_daemon_no_does_not(self):
        seen = []

        def reply(buf):
            data = json.loads(buf.decode().splitlines()[0])
            seen.append(data)
            if "pending" not in data:
                return line(CONFIRM)
            if data.get("normalized") == "yes":
                return line({
                    "v": 1, "disposition": "act", "argv": ["date"], "confirm": "Closed window",
                })
            return line({"v": 1, "disposition": "handoff", "reason": "cancelled", "argv": ["date"]})

        self.listen(reply)
        self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertFalse(self.called("date"))
        self.wipe("date", "omarchy-voice-plan")
        no = self.say("no", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(no.returncode, 0, no.stderr)
        self.assertFalse(self.called("date"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("Cancelled", self.record("omarchy-voice-say"))
        # The no consumed the question. Ask again, then accept the daemon's act.
        seen.clear()
        self.wipe("date", "omarchy-voice-say")
        self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        yes = self.say("yes", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(yes.returncode, 0, yes.stderr)
        self.assertTrue(self.called("date"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        echoed = [item for item in seen if "pending" in item]
        self.assertTrue(echoed)
        self.assertEqual(echoed[-1]["pending"]["kind"], "confirm")
        self.assertEqual(echoed[-1]["pending"]["options"][0]["argv"], ["date"])
        self.assertNotIn("windows", echoed[-1])

    def test_an_expired_yes_does_not_run_and_a_bare_yes_is_silence(self):
        self.ask()
        self.close_daemon()
        stored = json.loads(self.pending_file().read_text())
        stored["at"] = time.time() - nav.PENDING_SECONDS - 2
        self.pending_file().write_text(json.dumps(stored))
        self.wipe("date", "omarchy-voice-plan", "omarchy-notification-send")
        late = self.say("yes", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(late.returncode, 0, late.stderr)
        self.assertFalse(self.called("date"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("Nothing heard", self.record("omarchy-notification-send"))
        self.assertFalse(self.pending_file().exists())

        self.close_daemon()
        self.listen(line(CONFIRM))
        self.wipe("date", "omarchy-voice-plan", "omarchy-notification-send")
        bare = self.say("yes", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(bare.returncode, 0, bare.stderr)
        self.assertEqual(self.daemon.requests, [])
        self.assertFalse(self.called("date"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("Nothing heard", self.record("omarchy-notification-send"))

    def test_a_yes_is_not_learned(self):
        (self.config_home / "omarchy" / "voice-wake.json").write_text(
            json.dumps({"navigator": {"enabled": True, "learn": True}}) + "\n"
        )
        self.ask()
        self.close_daemon()
        out = self.say("yes", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertTrue(self.called("date"))
        self.assertFalse((self.home / ".local/share/omarchy/voice-learned.json").exists())

    def test_another_command_does_not_sneak_past_a_pending_confirm(self):
        self.ask()
        self.close_daemon()
        self.wipe("date", "omarchy")
        out = self.say("volume up", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("date"))
        self.assertNotIn("audio", self.record("omarchy"))
        self.assertIn("I didn't understand that", self.record("omarchy-voice-say"))

    def test_clarify_speaks_and_the_pick_runs_one_argv(self):
        self.stub("cal")
        clarify = {
            "v": 1, "disposition": "clarify", "reason": "close",
            "prompt": "Did you mean Date or Calendar?",
            "options": [
                {"label": "Date", "argv": ["date"]},
                {"label": "Calendar", "argv": ["cal"]},
            ],
        }
        self.listen(line(clarify))
        out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertFalse(self.called("date"))
        self.assertFalse(self.called("cal"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("Did you mean Date or Calendar?", self.record("omarchy-voice-say"))
        self.close_daemon()
        self.wipe("date", "cal", "omarchy-voice-plan")
        picked = self.say("calendar", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(picked.returncode, 0, picked.stderr)
        self.assertTrue(self.called("cal"))
        self.assertFalse(self.called("date"))
        self.assertFalse(self.called("omarchy-voice-plan"))

    def test_a_clarify_target_is_walked_by_the_daemon_or_not_at_all(self):
        clarify = {
            "v": 1, "disposition": "clarify", "reason": "close",
            "prompt": "Did you mean Firefox or Terminal?",
            "options": [
                {"label": "Firefox", "target": "choice/firefox"},
                {"label": "Terminal", "target": "choice/terminal"},
            ],
        }

        def reply(buf):
            data = json.loads(buf.decode().splitlines()[0])
            if "pending" not in data:
                return line(clarify)
            if data.get("normalized") == "terminal":
                return line({"v": 1, "disposition": "act", "argv": ["date"], "confirm": "Terminal"})
            return line({
                "v": 1, "disposition": "handoff", "reason": "didnt_understand",
                "prompt": "I didn't understand that",
            })

        self.listen(reply)
        self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertFalse(self.called("date"))
        missed = self.say("neither", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertFalse(self.called("date"), missed.stderr)
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("I didn't understand that", self.record("omarchy-voice-say"))
        # The miss consumed the question. Ask again, then take the daemon's act.
        self.wipe("date", "omarchy-voice-plan")
        self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        picked = self.say("terminal", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(picked.returncode, 0, picked.stderr)
        self.assertTrue(self.called("date"))
        echoed = json.loads(self.daemon.requests[-1])
        self.assertEqual(echoed["pending"]["options"][1]["target"], "choice/terminal")
        self.assertNotIn("argv", echoed["pending"]["options"][1])

        self.close_daemon()
        self.wipe("date", "omarchy-voice-plan", "omarchy-voice-say")
        self.listen(line(clarify))
        self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
        self.close_daemon()
        offline = self.say("terminal", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(offline.returncode, 0, offline.stderr)
        self.assertFalse(self.called("date"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("I didn't understand that", self.record("omarchy-voice-say"))

    def test_not_understood_is_spoken_and_does_not_reach_the_planner(self):
        samples = (
            {"v": 1, "disposition": "not_understood", "prompt": "I didn't understand that", "argv": ["date"]},
            {"v": 1, "disposition": "handoff", "reason": "didnt_understand",
             "prompt": "I didn't understand that", "outside": True, "argv": ["date"]},
            {"v": 1, "disposition": "shrug", "argv": ["date"], "prompt": "Shrug"},
        )
        for data in samples:
            with self.subTest(disposition=data["disposition"], reason=data.get("reason")):
                self.close_daemon()
                self.wipe("date", "omarchy-voice-plan", "omarchy-voice-say")
                self.listen(line(data))
                out = self.say("Play some jazz", OMARCHY_VOICE_NAVIGATOR="1")
                self.assertEqual(out.returncode, 0, out.stderr)
                self.assertFalse(self.called("date"))
                self.assertFalse(self.called("omarchy-voice-plan"))
                self.assertIn("I didn't understand that", self.record("omarchy-voice-say"))
                self.assertNotIn("Shrug", self.record("omarchy-voice-say"))


if __name__ == "__main__":
    unittest.main()
