"""The small navigator hook in dispatch().

When omarchy-voice-navigator is on PATH and its socket exists, every
utterance is asked. This speaks `say` and does not run the action. A
missing navigator, or an ask that fails, leaves the upstream phrase table.
"""

import os
import pathlib
import socket
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
COMMAND = ROOT / "bin" / "omarchy-voice-command"


class Dispatch(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = pathlib.Path(self.tmp.name)
        self.runtime = root / "run"
        self.home = root / "home"
        self.config = root / "config"
        self.stubs = root / "bin"
        self.records = root / "records"
        for path in (self.runtime, self.home, self.config, self.stubs, self.records):
            path.mkdir()
        os.chmod(self.runtime, 0o700)
        self.sock = None
        self.reply = self.records / "reply.json"
        self.reply.write_text("")
        self.rc = self.records / "rc"
        self.rc.write_text("0\n")

    def tearDown(self):
        if self.sock is not None:
            self.sock.close()
        self.tmp.cleanup()

    def stub(self, name, body):
        path = self.stubs / name
        path.write_text(body)
        path.chmod(0o755)

    def record_stub(self, name):
        record = self.records / name
        self.stub(
            name,
            "#!/bin/sh\n"
            f"printf '%s\\n' \"$@\" >> {str(record)!r}\n"
            f"touch {str(self.records / (name + '.called'))!r}\n",
        )

    def navigator(self, present=True):
        if not present:
            return
        record = self.records / "omarchy-voice-navigator"
        self.stub(
            "omarchy-voice-navigator",
            "#!/bin/sh\n"
            f"printf '%s\\n' \"$@\" >> {str(record)!r}\n"
            "echo 'One moment' >&2\n"
            f"cat {str(self.reply)!r}\n"
            f"exit $(cat {str(self.rc)!r})\n",
        )

    def listen(self):
        directory = self.runtime / "omarchy-voice-navigator"
        directory.mkdir(mode=0o700)
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.bind(str(directory / "nav.sock"))

    def env(self):
        env = os.environ.copy()
        env["HOME"] = str(self.home)
        env["XDG_CONFIG_HOME"] = str(self.config)
        env["XDG_RUNTIME_DIR"] = str(self.runtime)
        env["PATH"] = str(self.stubs) + os.pathsep + env.get("PATH", "")
        return env

    def say(self, phrase):
        return subprocess.run(
            ["bash", str(COMMAND), "text", phrase],
            env=self.env(), capture_output=True, text=True, timeout=15,
        )

    def called(self, name):
        return (self.records / f"{name}.called").exists()

    def record(self, name):
        path = self.records / name
        return path.read_text() if path.exists() else ""

    def arm(self, payload, rc=0):
        self.navigator()
        self.listen()
        self.reply.write_text(payload)
        self.rc.write_text(f"{rc}\n")
        for name in ("omarchy", "omarchy-voice-say", "omarchy-voice-plan",
                     "omarchy-notification-send", "hyprctl", "omarchy-default-agent"):
            self.record_stub(name)
        (self.stubs / "omarchy-default-agent").write_text("#!/bin/sh\necho claude\n")
        (self.stubs / "omarchy-default-agent").chmod(0o755)

    def test_navigator_absent_uses_the_phrase_table(self):
        self.record_stub("omarchy")
        self.record_stub("omarchy-voice-plan")
        out = self.say("volume up")
        self.assertEqual(out.returncode, 0)
        self.assertIn("audio\noutput\nvolume\nraise", self.record("omarchy"))
        self.assertFalse(self.called("omarchy-voice-navigator"))
        self.assertFalse(self.called("omarchy-voice-plan"))

    def test_act_is_spoken_and_not_run_here(self):
        self.arm('{"say":"Volume up","disposition":"act","layer":"prefer"}\n')
        out = self.say("volume up")
        self.assertEqual(out.returncode, 0)
        self.assertIn("One moment", out.stderr)
        self.assertNotIn("Volume up", out.stdout)
        self.assertEqual(self.record("omarchy-voice-say"), "Volume up\n")
        self.assertFalse(self.called("omarchy"))
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertIn("ask\nvolume up", self.record("omarchy-voice-navigator"))

    def test_confirm_is_spoken_and_the_reply_is_asked(self):
        self.arm('{"say":"Confirm: Close the window?","disposition":"confirm","layer":"prefer"}\n')
        first = self.say("close the window")
        self.assertEqual(first.returncode, 0)
        self.assertEqual(self.record("omarchy-voice-say"), "Confirm: Close the window?\n")
        self.assertFalse(self.called("hyprctl"))
        self.reply.write_text('{"say":"Closed window","disposition":"act","layer":""}\n')
        second = self.say("yes")
        self.assertEqual(second.returncode, 0)
        self.assertIn("ask\nyes", self.record("omarchy-voice-navigator"))
        self.assertFalse(self.called("hyprctl"))
        self.assertFalse(self.called("omarchy-voice-plan"))

    def test_handoff_speaks_and_does_not_call_the_planner(self):
        self.arm('{"say":"I didn\'t understand that","disposition":"handoff","layer":"outside"}\n')
        out = self.say("play some jazz")
        self.assertEqual(out.returncode, 0)
        self.assertEqual(self.record("omarchy-voice-say"), "I didn't understand that\n")
        self.assertFalse(self.called("omarchy-voice-plan"))
        self.assertFalse(self.called("omarchy"))

    def test_error_falls_back_to_the_phrase_table(self):
        self.arm("not json\n", rc=1)
        out = self.say("volume up")
        self.assertEqual(out.returncode, 0)
        self.assertIn("audio\noutput\nvolume\nraise", self.record("omarchy"))
        self.assertFalse(self.called("omarchy-voice-say"))
        self.assertFalse(self.called("omarchy-voice-plan"))
