# Notes for coding agents

Guidance for an agent working on this repo. Portable on purpose: `CLAUDE.md`
points here rather than repeating it, because this project deliberately works
with any of the agents Omarchy supports.

## Never write a keybinding or a command from memory

This is the one rule that matters. Everything this project does is grounded in
what is installed on the machine it is running on, and an answer recalled from
training data describes some other version of a fast-moving distribution.

Get the live list instead:

    omarchy-voice-reference --print      # keybindings + every command, this machine
    omarchy-voice-reference --force      # rebuild now, and refresh the manual
    hyprctl binds -j                     # just the bindings, raw
    omarchy commands --all --json        # just the commands, raw

That reference is regenerated whenever the installed version changes, and it
includes anything the user has rebound.

It has two layers, and they are not interchangeable:

- **Live bindings**, from `hyprctl binds`. What this machine actually does,
  rebinds included. Authoritative.
- **Documented hotkeys**, from <https://omarchy.org/manual/hotkeys>, cached for
  a week. Upstream defaults - but the only source for keys bound *inside*
  programs (tmux, Neovim, the terminal, the file manager), which `hyprctl`
  cannot see at all. Where the two overlap, live wins.

**Do not paste the output of those into this repo.** A committed snapshot is
wrong for everyone else and stale here the moment Omarchy updates or the user
rebinds a key. For scale: this README recorded 356 commands and 233 bindings
when it was written, and the same machine a few releases later measures 367 and
174. A table checked in "for reference" would have been misleading within
weeks, and would publish that machine's personal bindings as though they were
everyone's.

The same applies to counts in prose. If you write "174 bindings" into a
document, you have just created something that goes stale silently.

## There is also a skill, for agents not working in this repo

`skills/omarchy-hotkeys/` is linked by `install.sh --skills <tools>` into
`~/.agents/skills`, `~/.claude/skills` and/or `~/.codex/skills`, only for the
tools named and only where the directory already exists. It is opt-in: a plain
`./install.sh` installs no skill, and an existing skill of the same name that
is not ours is never replaced. `~/.agents/skills` is Omarchy's agent-agnostic
location, so the answer to "what key does this" does not depend on which coding
agent is running.

This file only applies to an agent working *in this repo*. The skill applies
anywhere on the machine, which is where the question usually gets asked.

It complements Omarchy's own `omarchy` skill rather than overlapping it: that
one covers *changing* a binding and never tells an agent to read the live ones.

## What lives where

    bin/omarchy-voice-wake         always-on listener: detect, record, dispatch
    bin/omarchy-voice-command      phrase table, routing, normalising speech
    bin/omarchy-voice-plan         model fallback, allowlist, learned cache
    bin/omarchy-voice-help         answers questions about Omarchy itself
    bin/omarchy-voice-diagnose     probes the machine, then explains what broke
    bin/omarchy-voice-reference    builds the reference the two above answer from
    lib/omarchy_voice_agent.py     which coding agent answers, and how it is asked
    lib/omarchy_voice_vet.py       the one boundary a model-composed command must pass
    lib/omarchy_voice_navigator.py optional local navigator, after the phrase table
    lib/omarchy_voice_hypr.py      Hyprland dispatch dialect, classic or Lua
    lib/omarchy_voice_transcribe.py which engine transcribes, and how its stdout is read
    lib/omarchy_voice_rundir.py    the private runtime directory, established or refused (and .sh)
    tests/                         python3 -m unittest discover -s tests

## Conventions that are load-bearing

- **argv arrays, never shell strings.** Nothing reaches a shell. If you find
  yourself building a command as a string, that is the bug.
- **The allowlist is the boundary, and it vets shape, not just names.** Several
  allowed programs will do anything given the right flag, so `curl`, `nmcli`
  and `xdg-open` are checked by the shape they are used in. Test changes
  against `vet()` directly.
- **Window titles reaching the planner are attacker-controlled.** A web page
  sets its own title, and that list lands in a prompt whose output becomes
  commands. Do not widen what the planner may run on the strength of something
  it was *told*; in particular do not put anything that acts on a page back on
  its allowlist. A browser action requires the user to have spoken one.
- **The assistant's name comes from config**, never from a literal in the
  source. `wake_words` and `wake_aliases` in `~/.config/omarchy/voice-wake.json`
  drive every regex that matches it.
- **Which agent answers** is `OMARCHY_VOICE_AGENT`, then `planner.agent` in
  `voice-wake.json`, then `omarchy-default-agent` or the first line of
  `~/.config/omarchy/defaults/agent`. The source names no vendor.
  `lib/omarchy_voice_agent.py` owns the invocation. `planner.model` /
  `OMARCHY_VOICE_MODEL` and `planner.reasoning` /
  `OMARCHY_VOICE_REASONING` are passed through only when set.
- **Questions default to the manual.** A "how do I" question goes to
  `omarchy-voice-help` unless it is plainly about the world. The manual leads
  with the key to press, because on a desktop that is the answer.
- **The navigator is optional and local.** It runs only when enabled. A
  miss goes there after the phrase table, and so does a phrase-table
  `hyprctl` dispatch that exits non-zero. If the navigator does not take
  that failure, the utterance ends as "That didn't work" and the planner
  is not asked again. The request is the transcript plus the focused
  window (`class`, `initialClass`, `title`) when `hyprctl` has one, over
  the Unix socket. An argv still goes through `vet()` unless the reply's
  table is `navigator`. `confirm` is spoken and not started; only a clear
  yes on the next utterance runs it, and a no drops it. The phrase table's
  own close is that same confirm: the action is `killactive`, and on Lua
  the argv is `hl.dsp.window.close()`. A local answer uses the fast wait.
  Silence past it, or a progress line (`event: progress`, `reason: outside`),
  is an outside-model handoff: speak that line's prompt and wait up to its
  `timeout_ms`, capped by `outside_timeout_secs` (default 30, well above 12). A
  clarify pick that names only a graph target is sent back with `pending`
  so the daemon can walk it. `clarify` is spoken
  and the next utterance picks. `not_understood`, a `didnt_understand`
  handoff, and any unknown disposition are spoken as "I didn't understand
  that" and do not reach the planner. `target_not_focused` and
  `too_many_presses` are spoken and do not reach the planner. A non-zero
  exit is a failure and is not learned. Learning navigator acts is off
  unless `navigator.learn` is set, and a follow-up answer is never learned.

## Before you claim something works

    omarchy-voice-wake-test      # detector, against real audio, with margins
    omarchy-voice-wake-check     # did the service come up healthy
    bash -n bin/omarchy-voice-command && python3 -m compileall -q bin lib

The detector suite reports the margin between the worst real wake and the best
near-miss. A change that narrows that margin is a regression even if every case
still passes.
