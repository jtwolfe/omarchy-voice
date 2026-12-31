"""How the planner's agent is chosen, and which flags it is given.

Claude's tool-free flags were chosen against that CLI's documentation and
confirmed by asking it to run a command and watching it say it could not.
Grok's flags are the documented headless one-shot (`--single`, `--no-plan`,
and `--model` / `--effort` only when set). `--no-auto-update` is passed only
when that install's `--help` lists it. These cases
keep a later edit from substituting a vendor, from inventing a model, or
from handing the tools back.
"""

import importlib.machinery
import importlib.util
import pathlib
import subprocess
import sys
import unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent / "lib"))
import omarchy_voice_agent as agent  # noqa: E402

# What each adapter must say to its CLI. Claude's list is the tool-free form.
# Grok's list is the headless one-shot that is always passed.
REQUIRED = {
    "claude": [("--tools", ""), ("--restricted",), ("--strict-mcp-config",),
               ("--setting-sources", ""), ("--permission-mode", "manual"),
               ("--max-turns", "1")],
    "grok": [("--single",), ("--no-plan",)],
}

GROK_HELP = " ".join([
    "--single", "-p", "--no-plan", "--no-auto-update", "--model", "-m", "--effort",
])


def has(argv, seq):
    n = len(seq)
    return any(tuple(argv[i:i + n]) == seq for i in range(len(argv) - n + 1))


class Completed:
    def __init__(self, stdout="", stderr="", returncode=0):
        self.stdout = stdout
        self.stderr = stderr
        self.returncode = returncode


class ToolFree(unittest.TestCase):
    def test_every_adapter_is_covered_here(self):
        self.assertEqual(set(agent.ADAPTERS), set(REQUIRED))

    def test_required_flags_present(self):
        for name, seqs in REQUIRED.items():
            argv = agent.ADAPTERS[name]["argv"]("hello", None)
            for seq in seqs:
                with self.subTest(agent=name, flag=seq):
                    self.assertTrue(has(argv, seq), f"{name} is missing {seq}: {argv}")

    def test_no_permissive_flag_anywhere(self):
        for name, spec in agent.ADAPTERS.items():
            argv = spec["argv"]("hello", "some-model", "low")
            with self.subTest(agent=name):
                self.assertFalse(set(argv) & agent.PERMISSIVE, f"{name}: {argv}")

    def test_prompt_is_one_argument_never_shell(self):
        prompt = 'say "hi"; $(id) `id` && rm -rf /'
        for name, spec in agent.ADAPTERS.items():
            argv = spec["argv"](prompt, None)
            with self.subTest(agent=name):
                self.assertIn(prompt, argv)
                self.assertNotIn("sh", argv[:2])

    def test_each_adapter_states_its_access(self):
        for name, spec in agent.ADAPTERS.items():
            with self.subTest(agent=name):
                self.assertTrue(spec["access"])
                self.assertIn("verified", spec)

    def test_required_flags_are_declared_and_present(self):
        for name, spec in agent.ADAPTERS.items():
            argv = spec["argv"]("hello", None)
            with self.subTest(agent=name):
                self.assertTrue(spec.get("required_flags"))
                for flag in spec["required_flags"]:
                    self.assertIn(flag, argv)

    def test_read_only_is_not_a_one_shot_here(self):
        for name in ("crush", "codex", "cursor-agent", "copilot", "gemini", "opencode"):
            with self.subTest(agent=name):
                self.assertIn(name, agent.UNSUPPORTED)
                self.assertNotIn(name, agent.ADAPTERS)

    def test_grok_is_the_headless_one_shot(self):
        self.assertNotIn("grok", agent.UNSUPPORTED)
        argv = agent.grok_argv("hello")
        self.assertEqual(argv, ["grok", "--no-plan", "--single", "hello"])
        self.assertNotIn("--always-approve", argv)
        self.assertNotIn("haiku", argv)


class Choice(unittest.TestCase):
    def test_default_agent_is_used_and_claude_is_not_substituted(self):
        with mock.patch.object(agent, "machine_default", return_value="grok"):
            name, model, reasoning = agent.resolve(environ={}, config={})
        self.assertEqual(name, "grok")
        self.assertEqual(model, "")
        self.assertEqual(reasoning, "")
        argv = agent.grok_argv("hello", model, reasoning)
        self.assertEqual(argv[0], "grok")
        self.assertNotIn("claude", argv)
        self.assertNotIn("--model", argv)
        self.assertNotIn("--effort", argv)

    def test_env_overrides_config_and_the_default(self):
        environ = {
            "OMARCHY_VOICE_AGENT": "grok",
            "OMARCHY_VOICE_MODEL": "from-env",
            "OMARCHY_VOICE_REASONING": "low",
        }
        config = {"planner": {"agent": "claude", "model": "from-file", "reasoning": "high"}}
        with mock.patch.object(agent, "machine_default", return_value="codex"):
            name, model, reasoning = agent.resolve(environ=environ, config=config)
        self.assertEqual((name, model, reasoning), ("grok", "from-env", "low"))

    def test_config_agent_overrides_the_default_only(self):
        config = {"planner": {"agent": "grok", "model": "from-file", "reasoning": "low"}}
        with mock.patch.object(agent, "machine_default", return_value="claude"):
            name, model, reasoning = agent.resolve(environ={}, config=config)
        self.assertEqual((name, model, reasoning), ("grok", "from-file", "low"))
        argv = agent.grok_argv("hello", model, reasoning)
        self.assertEqual(argv, [
            "grok", "--no-plan", "--single", "hello",
            "--model", "from-file", "--effort", "low",
        ])
        self.assertNotIn("grok-4.6", argv)
        self.assertNotIn("haiku", argv)

    def test_blank_env_does_not_hide_the_config(self):
        environ = {"OMARCHY_VOICE_MODEL": "  ", "OMARCHY_VOICE_REASONING": ""}
        config = {"planner": {"model": "from-file", "reasoning": "low"}}
        with mock.patch.object(agent, "machine_default", return_value="grok"):
            _, model, reasoning = agent.resolve(environ=environ, config=config)
        self.assertEqual((model, reasoning), ("from-file", "low"))

    def test_defaults_file_is_the_agent_when_the_command_is_absent(self):
        with mock.patch.object(agent.shutil, "which", return_value=None):
            with mock.patch.object(agent.pathlib.Path, "read_text", return_value="grok\n"):
                self.assertEqual(agent.machine_default(environ={}), "grok")

    def test_missing_agent_is_an_error_and_claude_is_not_spawned(self):
        calls = []

        def boom(*args, **kwargs):
            calls.append(args)
            raise AssertionError(args)

        with mock.patch.object(agent, "machine_default", return_value="grok"), \
             mock.patch.object(agent.shutil, "which", return_value=None), \
             mock.patch.object(agent.subprocess, "run", side_effect=boom):
            text, error = agent.ask("hello", environ={}, config={})
        self.assertIsNone(text)
        self.assertEqual(error, "grok is not installed")
        self.assertEqual(calls, [])

    def test_no_agent_configured(self):
        with mock.patch.object(agent, "machine_default", return_value=""):
            text, error = agent.ask("hello", environ={}, config={})
        self.assertIsNone(text)
        self.assertEqual(error, "no coding agent is set")

    def test_a_refused_agent_is_not_replaced(self):
        with mock.patch.object(agent, "machine_default", return_value="codex"), \
             mock.patch.object(agent.shutil, "which", return_value="/bin/claude"), \
             mock.patch.object(agent.subprocess, "run", side_effect=AssertionError("spawned")):
            text, error = agent.ask("hello", environ={}, config={})
        self.assertIsNone(text)
        self.assertIn("codex", error)
        self.assertNotIn("claude", error)

    def test_grok_ask_uses_the_documented_argv(self):
        captured = {}
        agent._help.pop("grok", None)

        def fake_run(argv, **kwargs):
            if "--help" in argv:
                return Completed(stdout=GROK_HELP)
            captured["argv"] = argv
            captured["kwargs"] = kwargs
            return Completed(stdout="the answer\n")

        with mock.patch.object(agent, "machine_default", return_value="grok"), \
             mock.patch.object(agent.shutil, "which", return_value="/bin/grok"), \
             mock.patch.object(agent, "workdir", return_value="/tmp/empty-agent"), \
             mock.patch.object(agent.subprocess, "run", side_effect=fake_run):
            text, error = agent.ask(
                "the prompt",
                environ={},
                config={"planner": {"model": "from-file", "reasoning": "low"}},
            )
        self.assertIsNone(error)
        self.assertEqual(text, "the answer\n")
        self.assertEqual(captured["argv"], [
            "grok", "--no-auto-update", "--no-plan", "--single", "the prompt",
            "--model", "from-file", "--effort", "low",
        ])
        self.assertEqual(captured["kwargs"]["stdin"], subprocess.DEVNULL)
        self.assertNotIn("input", captured["kwargs"])
        self.assertEqual(captured["kwargs"]["cwd"], "/tmp/empty-agent")
        agent._help.pop("grok", None)

    def test_grok_omits_model_and_effort_when_unset(self):
        captured = {}
        agent._help["grok"] = GROK_HELP

        def fake_run(argv, **kwargs):
            captured["argv"] = argv
            return Completed(stdout="ok")

        with mock.patch.object(agent, "machine_default", return_value="grok"), \
             mock.patch.object(agent.shutil, "which", return_value="/bin/grok"), \
             mock.patch.object(agent, "workdir", return_value="/tmp/empty-agent"), \
             mock.patch.object(agent.subprocess, "run", side_effect=fake_run):
            text, error = agent.ask("hello", environ={}, config={})
        self.assertIsNone(error)
        self.assertEqual(text, "ok")
        self.assertEqual(captured["argv"], [
            "grok", "--no-auto-update", "--no-plan", "--single", "hello",
        ])
        agent._help.pop("grok", None)

    def test_grok_is_not_asked_when_help_lacks_a_flag(self):
        agent._help["grok"] = "--single --no-plan"
        with mock.patch.object(agent, "machine_default", return_value="grok"), \
             mock.patch.object(agent.shutil, "which", return_value="/bin/grok"), \
             mock.patch.object(agent.subprocess, "run", side_effect=AssertionError("spawned")):
            text, error = agent.ask(
                "hello", environ={}, config={"planner": {"reasoning": "low"}},
            )
        self.assertIsNone(text)
        self.assertIn("--effort", error)
        self.assertNotIn("--no-auto-update", error)
        agent._help.pop("grok", None)

    def test_grok_omits_no_auto_update_when_help_lacks_it(self):
        # The installed CLI on reference host lists the one-shot, plan, model and
        # effort flags, and does not list --no-auto-update.
        captured = {}
        agent._help["grok"] = " ".join([
            "--single", "-p", "--no-plan", "--model", "-m", "--effort",
            "xhigh", "high", "medium", "low",
            "grok-4.7", "grok-4.6", "grok-4.5",
        ])

        def fake_run(argv, **kwargs):
            captured["argv"] = list(argv)
            captured["cwd"] = kwargs.get("cwd")
            return Completed(stdout="ok")

        with mock.patch.object(agent, "machine_default", return_value="grok"), \
             mock.patch.object(agent.shutil, "which", return_value="/bin/grok"), \
             mock.patch.object(agent, "workdir", return_value="/tmp/empty-agent"), \
             mock.patch.object(agent.subprocess, "run", side_effect=fake_run):
            text, error = agent.ask(
                "the prompt",
                environ={},
                config={"planner": {"model": "grok-4.6", "reasoning": "low"}},
            )
        self.assertIsNone(error)
        self.assertEqual(text, "ok")
        self.assertEqual(captured["argv"], [
            "grok", "--no-plan", "--single", "the prompt",
            "--model", "grok-4.6", "--effort", "low",
        ])
        self.assertEqual(captured["cwd"], "/tmp/empty-agent")
        agent._help.pop("grok", None)

    def test_generic_one_shot_is_stdin_and_stdout(self):
        captured = {}

        def fake_run(argv, **kwargs):
            captured["argv"] = argv
            captured["kwargs"] = kwargs
            return Completed(stdout="ok\n")

        with mock.patch.object(agent, "machine_default", return_value="my-agent"), \
             mock.patch.object(agent.shutil, "which", return_value="/bin/my-agent"), \
             mock.patch.object(agent, "workdir", return_value="/tmp/empty-agent"), \
             mock.patch.object(agent.subprocess, "run", side_effect=fake_run):
            text, error = agent.ask("the prompt", environ={}, config={})
        self.assertIsNone(error)
        self.assertEqual(text, "ok\n")
        self.assertEqual(captured["argv"], ["my-agent"])
        self.assertEqual(captured["kwargs"]["input"], "the prompt")
        self.assertEqual(captured["kwargs"]["cwd"], "/tmp/empty-agent")


def load_plan():
    path = pathlib.Path(__file__).resolve().parent.parent / "bin" / "omarchy-voice-plan"
    loader = importlib.machinery.SourceFileLoader("omarchy_voice_plan_under_test", str(path))
    spec = importlib.util.spec_from_loader("omarchy_voice_plan_under_test", loader)
    module = importlib.util.module_from_spec(spec)
    loader.exec_module(module)
    return module


class PlannerFailure(unittest.TestCase):
    def test_an_unreachable_agent_is_spoken(self):
        plan = load_plan()
        spoken = []
        plan.speak = spoken.append
        plan.notify = lambda *args, **kwargs: None
        plan.log = lambda *args, **kwargs: None
        plan.give_up("grok is not installed", "lights", dry=False, reached=True)
        self.assertEqual(spoken, [agent.UNREACHABLE])
        self.assertEqual(agent.UNREACHABLE, "I couldn't reach the assistant")

    def test_a_bad_plan_is_not_that_sentence(self):
        plan = load_plan()
        spoken = []
        plan.speak = spoken.append
        plan.notify = lambda *args, **kwargs: None
        plan.log = lambda *args, **kwargs: None
        plan.give_up("the model did not return a plan", "lights", dry=False, reached=False)
        self.assertEqual(spoken, [])

    def test_ask_model_marks_only_an_agent_failure(self):
        plan = load_plan()
        plan.open_windows = lambda: ""
        plan.agent.ask = lambda *args, **kwargs: (None, "grok is not installed")
        self.assertEqual(plan.ask_model("lights", [])[2], True)
        plan.agent.ask = lambda *args, **kwargs: ("not json", None)
        self.assertEqual(plan.ask_model("lights", [])[2], False)


if __name__ == "__main__":
    unittest.main()
