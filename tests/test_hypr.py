"""Phrase-table hyprctl on classic Hyprland and on a Lua config.

Run: python3 -m unittest discover -s tests

`hyprctl dispatch hl.dsp.no_op()` exiting 0 selects Lua. A working
`hyprctl version -j` keeps the classic argv. A `.lua` file in the Hypr
config directory is a signal, not a selector. On Lua the phrase table
sends one `hl.dsp` expression. Closing the window is a confirm: the argv
is stored and a clear yes runs it. A non-zero exit is "That didn't work",
not a check mark, and the planner is not asked to try a different command.
"""

import contextlib
import io
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT / "lib"))
sys.path.insert(0, str(HERE))

import omarchy_voice_hypr as hypr  # noqa: E402
import omarchy_voice_navigator as nav  # noqa: E402
from test_navigator import FakeDaemon, line  # noqa: E402

COMMAND = ROOT / "bin" / "omarchy-voice-command"
NAVIGATOR = ROOT / "lib" / "omarchy_voice_navigator.py"
FOCUS = 'hl.dsp.focus({ workspace = "2" })'
CLOSE = "hl.dsp.window.close()"
FULLSCREEN = "hl.dsp.window.fullscreen()"


class Decide(unittest.TestCase):
    def test_noop_exit_zero_selects_lua(self):
        report = hypr.decide_dialect({
            "hyprctl": True,
            "version_ok": True,
            "version": "0.56.2",
            "lua_config": True,
            "config_provider": "lua",
            "noop_exit": 0,
        })
        self.assertEqual(report.dialect, "lua")
        self.assertIn("hl.dsp.no_op() exit 0", report.detail)
        self.assertIn("0.56.2", report.detail)
        self.assertIn("configProvider lua", report.detail)

    def test_a_failed_probe_stays_classic_when_version_answers(self):
        report = hypr.decide_dialect({
            "hyprctl": True,
            "version_ok": True,
            "version": "0.56.2",
            "lua_config": False,
            "config_provider": "classic",
            "noop_exit": 1,
        })
        self.assertEqual(report.dialect, "classic")
        self.assertIn("hyprctl version -j ok", report.detail)

    def test_a_lua_signal_does_not_override_a_failed_self_test(self):
        for signals in (
            {"lua_config": True, "config_provider": "classic"},
            {"lua_config": False, "config_provider": "lua"},
        ):
            report = hypr.decide_dialect({
                "hyprctl": True,
                "version_ok": True,
                "version": "0.56.2",
                "noop_exit": 1,
                **signals,
            })
            self.assertEqual(report.dialect, "classic")
            self.assertIn("fell back", report.detail)

    def test_no_hyprctl_and_a_probe_that_did_not_run_stay_classic(self):
        absent = hypr.decide_dialect({"hyprctl": False})
        self.assertEqual(absent.dialect, "classic")
        self.assertIn("hyprctl absent", absent.detail)
        skipped = hypr.decide_dialect({
            "hyprctl": True, "version_ok": False, "noop_exit": None,
        })
        self.assertEqual(skipped.dialect, "classic")
        self.assertIn("did not run", skipped.detail)
        failed = hypr.decide_dialect({
            "hyprctl": True, "version_ok": False, "lua_config": False,
            "config_provider": "", "noop_exit": 1,
        })
        self.assertEqual(failed.dialect, "classic")
        self.assertIn("version -j failed", failed.detail)


class Probe(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.config = pathlib.Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def answer(self, noop=0, provider="classic", version_rc=0):
        calls = []

        def run(argv):
            calls.append(list(argv))
            if argv == ["hyprctl", "version", "-j"]:
                return version_rc, '{"version":"0.56.2"}\n'
            if argv == ["hyprctl", "systeminfo"]:
                return 0, f"configProvider: {provider}\n"
            if argv == ["hyprctl", "dispatch", "hl.dsp.no_op()"]:
                return noop, ""
            raise AssertionError(argv)

        return calls, run

    def test_the_self_test_is_one_argv_and_exit_zero_selects_lua(self):
        calls, run = self.answer(noop=0)
        report = hypr.probe(run, self.config, hyprctl=True)
        self.assertEqual(report.dialect, "lua")
        self.assertEqual(calls, [
            ["hyprctl", "version", "-j"],
            ["hyprctl", "systeminfo"],
            ["hyprctl", "dispatch", "hl.dsp.no_op()"],
        ])

    def test_a_lua_file_in_the_config_dir_is_only_a_signal(self):
        (self.config / "hyprland.lua").write_text("-- omarchy\n")
        _calls, run = self.answer(noop=1, provider="classic")
        report = hypr.probe(run, self.config, hyprctl=True)
        self.assertEqual(report.dialect, "classic")
        self.assertIn("fell back", report.detail)

    def test_a_nested_lua_file_is_not_the_signal(self):
        nested = self.config / "conf"
        nested.mkdir()
        (nested / "extra.lua").write_text("--\n")
        _calls, run = self.answer(noop=1, provider="classic")
        report = hypr.probe(run, self.config, hyprctl=True)
        self.assertEqual(report.dialect, "classic")
        self.assertIn("version -j ok", report.detail)
        self.assertNotIn("fell back", report.detail)

    def test_an_absent_hyprctl_does_not_run(self):
        def run(argv):
            raise AssertionError(argv)

        report = hypr.probe(run, self.config, hyprctl=False)
        self.assertEqual(report.dialect, "classic")
        self.assertIn("absent", report.detail)

    def test_version_and_config_provider_are_read_from_the_reply(self):
        self.assertEqual(hypr.version_string('{"tag":"v0.56.2"}'), "0.56.2")
        self.assertEqual(hypr.config_provider("configProvider: lua\n"), "lua")
        self.assertEqual(hypr.config_provider("ConfigProvider = lua,\n"), "lua")


class Argv(unittest.TestCase):
    def test_both_dialects_cover_the_phrase_table_mapping(self):
        rows = [
            ("workspace", "2", 'hl.dsp.focus({ workspace = "2" })', ["2"]),
            ("movetoworkspace", "3", 'hl.dsp.window.move({ workspace = "3" })', ["3"]),
            ("movetoworkspacesilent", "4",
             'hl.dsp.window.move({ workspace = "4", follow = false })', ["4"]),
            ("killactive", None, "hl.dsp.window.close()", []),
            ("togglefloating", None, "hl.dsp.window.float()", []),
            ("fullscreen", None, "hl.dsp.window.fullscreen()", []),
            ("movefocus", "l", 'hl.dsp.focus({ direction = "left" })', ["l"]),
            ("movefocus", "r", 'hl.dsp.focus({ direction = "right" })', ["r"]),
            ("movefocus", "u", 'hl.dsp.focus({ direction = "up" })', ["u"]),
            ("movefocus", "d", 'hl.dsp.focus({ direction = "down" })', ["d"]),
            ("movefocus", "left", 'hl.dsp.focus({ direction = "left" })', ["left"]),
            ("movewindow", "l", 'hl.dsp.window.move({ direction = "left" })', ["l"]),
            ("movewindow", "down", 'hl.dsp.window.move({ direction = "down" })', ["down"]),
            ("focuswindow", "firefox",
             'hl.dsp.focus({ window = "class:firefox" })', ["firefox"]),
            ("focuswindow", "class:firefox",
             'hl.dsp.focus({ window = "class:firefox" })', ["class:firefox"]),
            ("dpms", None, "hl.dsp.dpms()", []),
            ("dpms", "off", "hl.dsp.dpms()", ["off"]),
        ]
        for verb, arg, expr, classic_tail in rows:
            classic = ["hyprctl", "dispatch", verb, *classic_tail]
            self.assertEqual(hypr.dispatch_argv("classic", verb, arg), classic)
            self.assertEqual(hypr.dispatch_argv("lua", verb, arg), ["hyprctl", "dispatch", expr])
            if verb == "movetoworkspace":
                self.assertNotIn("follow", expr)

    def test_fullscreen_mode_stays_on_classic_and_lua_uses_the_binding(self):
        self.assertEqual(
            hypr.dispatch_argv("classic", "fullscreen", "1"),
            ["hyprctl", "dispatch", "fullscreen", "1"],
        )
        self.assertEqual(
            hypr.dispatch_argv("lua", "fullscreen", "1"),
            ["hyprctl", "dispatch", FULLSCREEN],
        )

    def test_a_quote_or_an_unmapped_verb_does_not_run(self):
        self.assertIsNone(hypr.dispatch_argv("lua", "workspace", '2"); os.execute("id")'))
        self.assertIsNone(hypr.dispatch_argv("classic", "workspace", '2"; id'))
        self.assertIsNone(hypr.dispatch_argv("classic", "exec", "id"))
        self.assertIsNone(hypr.dispatch_argv("lua", "exec", "id"))
        self.assertIsNone(hypr.dispatch_argv("lua", "togglesplit"))
        self.assertIsNone(hypr.dispatch_argv("classic", "killactive", "extra"))
        seen = []

        def run(argv):
            seen.append(argv)
            return 0, ""

        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(hypr.run_dispatch("classic", "exec", "id", run=run), 1)
        self.assertEqual(seen, [])

    def test_run_passes_an_argv_array_and_reports_a_nonzero_exit(self):
        seen = []

        def ok(argv):
            seen.append(list(argv))
            return 0, ""

        self.assertEqual(hypr.run_dispatch("classic", "workspace", "2", run=ok), 0)
        self.assertEqual(hypr.run_dispatch("lua", "killactive", run=ok), 0)
        self.assertEqual(hypr.run_dispatch("lua", "fullscreen", run=ok), 0)
        self.assertEqual(seen, [
            ["hyprctl", "dispatch", "workspace", "2"],
            ["hyprctl", "dispatch", CLOSE],
            ["hyprctl", "dispatch", FULLSCREEN],
        ])

        def fail(argv):
            return 1, "')' expected near '2'\n"

        stderr = io_stderr(lambda: hypr.run_dispatch("lua", "workspace", "2", run=fail))
        self.assertIn("phrase-table: failed:", stderr)
        self.assertIn(FOCUS, stderr)
        self.assertIn("rc=1", stderr)
        self.assertIn("expected near", stderr)


class Enabled(unittest.TestCase):
    def test_the_command_is_off_until_the_config_or_the_environment_says_so(self):
        self.assertFalse(nav.navigator_enabled({}))
        self.assertTrue(nav.navigator_enabled({"OMARCHY_VOICE_NAVIGATOR": "1"}))
        with tempfile.TemporaryDirectory() as tmp:
            env = os.environ.copy()
            env.pop("OMARCHY_VOICE_NAVIGATOR", None)
            env["HOME"] = tmp
            env["XDG_CONFIG_HOME"] = tmp
            off = subprocess.run(
                [sys.executable, str(NAVIGATOR), "enabled"],
                env=env, capture_output=True, text=True, check=False,
            )
            env["OMARCHY_VOICE_NAVIGATOR"] = "1"
            on = subprocess.run(
                [sys.executable, str(NAVIGATOR), "enabled"],
                env=env, capture_output=True, text=True, check=False,
            )
        self.assertEqual(off.returncode, 1, off.stderr)
        self.assertEqual(on.returncode, 0, on.stderr)
        self.assertEqual(off.stdout, "")
        self.assertEqual(on.stdout, "")


class PhraseTable(unittest.TestCase):
    """The real dispatcher, with a hyprctl that records its argv."""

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
                     "omarchy-notification-send", "omarchy-voice-say", "omarchy"):
            self.stub(name)
        (self.stubs / "omarchy-default-agent").write_text("#!/bin/sh\necho claude\n")
        (self.stubs / "omarchy-default-agent").chmod(0o755)
        self.daemon = None

    def tearDown(self):
        if self.daemon is not None:
            self.daemon.close()
        self.tmp.cleanup()

    def stub(self, name, body=None):
        path = self.stubs / name
        record = self.records / name
        if body is None:
            body = (
                "#!/bin/sh\n"
                f"printf '%s\\n' \"$@\" >> {str(record)!r}\n"
                f"touch {str(self.records / (name + '.called'))!r}\n"
            )
        path.write_text(body)
        path.chmod(0o755)

    def install_hyprctl(self, noop, fail=False):
        if noop not in (0, 1):
            raise ValueError(noop)
        record = self.records / "hyprctl"
        if fail:
            action = "printf '%s\\n' \")' expected near '2'\" >&2\nexit 1\n"
        else:
            action = "exit 0\n"
        self.stub("hyprctl", (
            "#!/bin/sh\n"
            f"printf '%s\\n' \"$@\" >> {str(record)!r}\n"
            "if [ \"$1\" = version ]; then printf '%s\\n' '{\"version\":\"0.56.2\"}'; exit 0; fi\n"
            "if [ \"$1\" = systeminfo ]; then printf '%s\\n' 'configProvider: classic'; exit 0; fi\n"
            f"if [ \"$1\" = dispatch ] && [ \"$2\" = \"hl.dsp.no_op()\" ]; then exit {noop}; fi\n"
            "if [ \"$1\" = dispatch ]; then\n"
            f"{action}"
            "fi\n"
            "exit 0\n"
        ))

    def env(self, **extra):
        env = os.environ.copy()
        env["HOME"] = str(self.home)
        env["XDG_CONFIG_HOME"] = str(self.config_home)
        env["XDG_RUNTIME_DIR"] = str(self.runtime)
        env["PATH"] = str(self.stubs) + os.pathsep + env.get("PATH", "")
        env.pop("OMARCHY_VOICE_NAVIGATOR", None)
        env.pop("OMARCHY_VOICE_DRY", None)
        env.update(extra)
        return env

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

    def hypr_lines(self):
        return self.record("hyprctl").splitlines()

    def listen(self, reply):
        directory = self.runtime / "omarchy-voice-navigator"
        directory.mkdir(mode=0o700, exist_ok=True)
        os.chmod(directory, 0o700)
        self.daemon = FakeDaemon(reply, path=directory / "nav.sock")
        return self.daemon

    def test_classic_workspace_close_and_fullscreen_are_unchanged(self):
        self.install_hyprctl(noop=1)
        self.listen(line({"v": 1, "disposition": "act", "argv": ["date"], "confirm": "Nope"}))
        for phrase, tail, title in (
            ("go to workspace 2", ["dispatch", "workspace", "2"], "Workspace 2"),
            ("open workspace 2", ["dispatch", "workspace", "2"], "Workspace 2"),
            ("make it fullscreen", ["dispatch", "fullscreen"], "Fullscreen"),
        ):
            self.records.joinpath("hyprctl").write_text("")
            self.records.joinpath("omarchy-notification-send").unlink(missing_ok=True)
            out = self.say(phrase, OMARCHY_VOICE_NAVIGATOR="1")
            self.assertEqual(out.returncode, 0, out.stderr)
            lines = self.hypr_lines()
            self.assertEqual(lines[-len(tail):], tail, lines)
            self.assertEqual(lines.count("hl.dsp.no_op()"), 1, lines)
            self.assertNotIn("hl.dsp.focus", "\n".join(lines))
            self.assertNotIn("hl.dsp.window", "\n".join(lines))
            note = self.record("omarchy-notification-send")
            self.assertIn(title, note)
            self.assertNotIn("That didn't work", note)
            self.assertEqual(self.daemon.requests, [])
            self.assertFalse(self.called("omarchy-voice-plan"))
            self.assertFalse(self.called("omarchy-voice-say"))

    def test_lua_translates_the_same_phrases(self):
        self.install_hyprctl(noop=0)
        phrases = (
            ("go to workspace 2", ["dispatch", FOCUS], "Workspace 2"),
            ("go to workspace two", ["dispatch", FOCUS], "Workspace 2"),
            ("make it fullscreen", ["dispatch", FULLSCREEN], "Fullscreen"),
        )
        for phrase, tail, title in phrases:
            self.records.joinpath("hyprctl").write_text("")
            self.records.joinpath("omarchy-notification-send").unlink(missing_ok=True)
            out = self.say(phrase)
            self.assertEqual(out.returncode, 0, out.stderr)
            lines = self.hypr_lines()
            self.assertEqual(lines[-len(tail):], tail, lines)
            self.assertEqual(lines.count("hl.dsp.no_op()"), 1, lines)
            self.assertNotIn("workspace", lines)
            self.assertNotIn("killactive", lines)
            note = self.record("omarchy-notification-send")
            self.assertIn(title, note)
            self.assertNotIn("That didn't work", note)
            self.assertFalse(self.called("omarchy-voice-plan"))

    def test_a_lua_file_does_not_select_lua_when_the_self_test_fails(self):
        hypr_dir = self.config_home / "hypr"
        hypr_dir.mkdir()
        (hypr_dir / "hyprland.lua").write_text("--\n")
        self.install_hyprctl(noop=1)
        out = self.say("go to workspace 2")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(self.hypr_lines()[-3:], ["dispatch", "workspace", "2"])
        self.assertIn("Workspace 2", self.record("omarchy-notification-send"))

    def test_a_nonzero_exit_is_a_failure_on_both_dialects(self):
        for noop, tail in (
            (1, ["dispatch", "workspace", "2"]),
            (0, ["dispatch", FOCUS]),
        ):
            self.install_hyprctl(noop=noop, fail=True)
            self.records.joinpath("omarchy-notification-send").unlink(missing_ok=True)
            self.records.joinpath("omarchy-voice-say").unlink(missing_ok=True)
            (self.records / "omarchy-voice-say.called").unlink(missing_ok=True)
            out = self.say("go to workspace 2")
            self.assertEqual(out.returncode, 0, out.stderr)
            self.assertEqual(self.hypr_lines()[-len(tail):], tail)
            self.assertIn("phrase-table: failed:", out.stderr)
            self.assertIn("rc=1", out.stderr)
            self.assertIn("expected near", out.stderr)
            note = self.record("omarchy-notification-send")
            self.assertIn("That didn't work", note)
            self.assertIn("go to workspace 2", note)
            self.assertNotIn("Workspace 2", note)
            self.assertIn("That didn't work.", self.record("omarchy-voice-say"))
            self.assertFalse(self.called("omarchy-voice-plan"))

    def test_a_failed_dispatch_is_offered_to_the_navigator_when_it_is_on(self):
        self.install_hyprctl(noop=0, fail=True)
        self.listen(line({
            "v": 1, "disposition": "act", "argv": ["date"], "confirm": "Recovered",
        }))
        self.stub("date")
        out = self.say("go to workspace 2", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn("phrase-table: failed:", out.stderr)
        sent = json.loads(self.daemon.requests[0])
        self.assertEqual(sent["normalized"], "workspace 2")
        self.assertEqual(sent["raw"], "go to workspace 2")
        self.assertTrue(self.called("date"))
        note = self.record("omarchy-notification-send")
        self.assertIn("Recovered", note)
        self.assertNotIn("That didn't work", note)
        self.assertFalse(self.called("omarchy-voice-plan"))

    def test_a_navigator_handoff_still_ends_as_a_failure(self):
        self.install_hyprctl(noop=1, fail=True)
        self.listen(line({"v": 1, "disposition": "handoff", "reason": "abstain", "trace": []}))
        out = self.say("go to workspace 2", OMARCHY_VOICE_NAVIGATOR="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn("That didn't work", self.record("omarchy-notification-send"))
        self.assertNotIn("Workspace 2", self.record("omarchy-notification-send"))
        self.assertIn("That didn't work.", self.record("omarchy-voice-say"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertEqual(len(self.daemon.requests), 1)

    def test_close_waits_for_a_yes_on_both_dialects(self):
        pending = self.runtime / "omarchy-voice" / "navigator-pending.json"
        for noop, token, phrase in (
            (1, "killactive", "close this"),
            (0, CLOSE, "close it"),
        ):
            with self.subTest(dialect="lua" if noop == 0 else "classic", phrase=phrase):
                self.install_hyprctl(noop=noop)
                for name in ("hyprctl", "omarchy-notification-send", "omarchy-voice-say"):
                    self.records.joinpath(name).unlink(missing_ok=True)
                    (self.records / f"{name}.called").unlink(missing_ok=True)
                pending.unlink(missing_ok=True)
                out = self.say(phrase)
                self.assertEqual(out.returncode, 0, out.stderr)
                self.assertNotIn(token, self.hypr_lines())
                self.assertIn("Confirm: Closed window?", self.record("omarchy-voice-say"))
                stored = json.loads(pending.read_text())
                self.assertEqual(stored["kind"], "confirm")
                self.assertEqual(stored["action"], "killactive")
                self.assertEqual(stored["options"][0]["action"], "killactive")
                self.assertEqual(stored["options"][0]["argv"][-1], token)
                self.records.joinpath("hyprctl").write_text("")
                declined = self.say("no")
                self.assertEqual(declined.returncode, 0, declined.stderr)
                self.assertNotIn(token, self.hypr_lines())
                self.assertFalse(pending.exists())
                self.records.joinpath("hyprctl").write_text("")
                self.say(phrase)
                self.assertNotIn(token, self.hypr_lines())
                self.records.joinpath("hyprctl").write_text("")
                accepted = self.say("yes")
                self.assertEqual(accepted.returncode, 0, accepted.stderr)
                self.assertIn(token, self.hypr_lines())
                self.assertFalse(pending.exists())
                self.records.joinpath("hyprctl").write_text("")
                replay = self.say("yes")
                self.assertEqual(replay.returncode, 0, replay.stderr)
                self.assertNotIn(token, self.hypr_lines())

    def test_volume_does_not_probe_hyprctl(self):
        self.install_hyprctl(noop=1, fail=True)
        out = self.say("volume up")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(self.record("hyprctl"), "")
        self.assertIn("Volume up", self.record("omarchy-notification-send"))
        self.assertIn("audio", self.record("omarchy"))


def io_stderr(fn):
    held = sys.stderr
    buf = io.StringIO()
    sys.stderr = buf
    try:
        rc = fn()
    finally:
        sys.stderr = held
    text = buf.getvalue()
    if rc == 0:
        raise AssertionError(text)
    return text


if __name__ == "__main__":
    unittest.main()
