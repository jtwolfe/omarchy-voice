# Architecture

omarchy-voice-navigator is a local intent navigator for [omarchy-voice](../../README.md). It runs on the Omarchy host: a low-power 4-core x86-64 machine with no GPU. The implementation is Rust. The running navigator does not start a Python interpreter, a shell, or a network service.

This repository holds the extractor, the graph builder, the daemon, and the design. The voice hook that calls the daemon lives in the omarchy-voice fork.

## Where it sits

A spoken command already moves through omarchy-voice in this order:

1. Wake word, then a transcript.
2. `omarchy-voice-command` normalizes the transcript and matches the phrase table.
3. On a miss, `unrecognized` sends complaints to `omarchy-voice-diagnose` and Omarchy questions to `omarchy-voice-help`.
4. Anything left goes to `omarchy-voice-plan`. That asks the configured coding agent for a JSON plan of argv arrays, then `omarchy_voice_vet.vet` accepts or refuses each array before it runs. A plan that ran is cached and vetted again on every replay.

The navigator is inserted at step 4, before the planner, and only there. A phrase-table hit, a complaint, an Omarchy question, or a deliberate handoff to the coding agent never reaches it.

```
transcript
  -> phrase table (omarchy-voice-command)
  -> diagnose / help, when those routers match
  -> navigator
       act: one argv, then vet and spawn, unless the action's table is "navigator"
       handoff: omarchy-voice-plan, unchanged
```

The navigator chooses one argv that was extracted from this machine. It does not compose a new command. `vet` remains the boundary for every action that is not on the navigator table. A table action (`"table": "navigator"`) is an argv the extractor itself owns, such as a Netflix web-app launch or a focused-window key. The daemon skips `vet` for that argv and the hook spawns it. That table is not a wider chromium allowlist, and `omarchy_voice_vet` is not changed to allow chromium.

## Three artifacts

| Artifact | Who writes it | When | What it contains |
|---|---|---|---|
| Capability inventory | The extractor, with no model | When installed software, binds, or the allowlist changes | One entry per concrete argv this machine may run, plus the entries that were discovered and dropped |
| Navigation graph | Grok, under `docs/GRAPH-RULES.md`, or the Laya harness in `docs/GRAPH-BUILD-EVAL.md` | Rarely, and only after the inventory hash changes | A tree of `choice`, `score`, and `leaf` nodes. Every leaf names an inventory id |
| Traversal result | The daemon, using Laya | Once per utterance that reaches the navigator | `act` with one resolved argv, or `handoff` |

The inventory and the graph live in the user state directory, `$XDG_DATA_HOME/omarchy-voice-navigator/` (`~/.local/share/omarchy-voice-navigator/` when `XDG_DATA_HOME` is unset). They are not committed. A committed copy would publish one machine's applications, binds, and window habits, and it would be stale after the next install. The evaluation snapshot in `eval/` is a small synthetic inventory, not a copy of a machine.

## Inventory

`docs/INVENTORY.md` is the contract. The extractor reads desktop files, `omarchy` commands, Hyprland dispatchers and binds, open-window templates, and media, volume, and display controls. Every candidate is an argv array. `omarchy_voice_vet.vet` from the installed omarchy-voice fork is called on each candidate. `vet` returning no reason is what makes a candidate an action. Anything else is stored beside the actions with the reason, so a review can see the drop, and so the graph builder cannot promote it.

Actions carry the slots a later utterance may fill: a live window class, a live player name, or one score slot for an amount (seek, position, playback speed, volume, brightness). An explicit number in the transcript binds the amount. A vague amount is a `score` question. The extractor does not record free text as an argument.

## Graph

`docs/GRAPH-RULES.md` is the instruction the reference builder receives, together with the inventory and `docs/graph.schema.json`. The reference builder is a large model (Grok). It places `list` actions where the extractor put them, classifies the remaining actions with the keyword table, and fills question templates. It does not invent an action, an argv, a program, or a slot.

`choice` selects the category and then the entity. `score` fills one amount on that entity. The graph has no yes/no node.

A second builder, the Laya harness in `docs/GRAPH-BUILD-EVAL.md`, may assign a different category to a `classify` action. The harness owns ids, chunking, and validation. Laya only answers a fixed sequence of choice, score, and yes/no questions. The same inventory, the same checkpoint, and the same question sequence produce the same harness graph.

The strict validator rebuilds the reference tree and rejects a file that differs. The structural validator checks the harness graph without requiring the keyword table. Both modes are in `docs/GRAPH-RULES.md`.

Limits, enforced by the schema and again by the validator:

- Node types are `choice`, `score`, and `leaf`.
- Depth is at most 4. The builder aims at 3. A score node or one slice uses the fourth level.
- A list `choice` has 2 to 6 options, and the last option is `none`, which targets `abstain`.
- A live `choice` takes its options from `open_windows` or `mpris_players` at traversal time.
- A `score` node exists only on an action that has that score slot, and its only child is that leaf.
- Every action is either one leaf or one `unplaced` entry whose reason is `depth`, `branch_limit`, or `unclassified`.

`abstain` is a sentinel, not a node. Reaching it hands the utterance to the planner.

An explicit number is parsed before the walk and is not asked of Laya. `score` is the question for a vague amount. The mapping from the expected index to an allowlisted token is the catalog in `docs/INVENTORY.md`.

## Runtime

`docs/LAYA-TRAVERSAL.md` is the contract for the daemon, including the socket protocol.

The daemon loads one Laya engine, the validated inventory, and the validated graph. It listens on a Unix socket at `$XDG_RUNTIME_DIR/omarchy-voice-navigator/nav.sock`. The directory is mode `0700` and owned by the user. The daemon refuses to listen if that directory is missing, is not a directory, is not owned by the user, or is group- or world-accessible. The socket is mode `0600`. One JSON request per line, one JSON response per line.

The daemon does not execute the chosen argv. It returns `act` with that argv, or `handoff` with a `reason`. omarchy-voice stays in control: the hook vets and spawns, or it calls the planner. There is no daemon mode that runs the command.

### Two-stage router

The official router is two stages, in this order. The project kept the word list in front of Laya after the reference host retest (21/21 achievable, 0 false acts). Laya handles only what the word list does not name.

1. **Word list.** Before any Laya call, the daemon scans the transcript for an explicit number and for words that name one inventory action: `volume up`, `crank it up`, `set volume to 30`, `open netflix`, `pause netflix`, `workspace 5`, `the fifth workspace`, `lock the screen`, `dim the screen`. When those words pick exactly one action, the walk follows that action and records `source: transcript`. A level phrase or a bare number binds the amount the same way. A volume or brightness nudge with no amount words uses the slot default and does not ask the score model.
2. **Laya.** The model is asked only for a choice the words did not decide, or for a score whose transcript has a qualitative amount (`a lot`, `a little`, `much`, `some`, `a bit`) that was not already bound. The choice gate is a floor of 0.40 and a margin of 0.10. A failed score uses the slot default.

The same words on the same inventory produce the same argv with or without the model. Laya is the fallback for a phrase the list does not cover, not a second opinion on a phrase the list already named.

Spoken app and window forms that come from desktop fields, category roles, or dispatcher summaries are inventory data (`phrases.generated: true`), not new entries in the hand-written list. The matcher treats them like labels. The hand-written list, the Netflix key table, the category taxonomy, and the seek constants are still fixed in code; a later builder is expected to generate those too.

The model in config is `classic` or `vega`. `classic` is the default. It is the encoder family shipped in the `laya-onnx` crate (library name `laya`): `LayaCheckpoint::English` or `LayaCheckpoint::Multilingual`, on `LayaExecutionProvider::Cpu`. The starting checkpoint is `english`, because these transcripts are short English. `LayaCheckpoint::TypedDecisions` is not a config value: Laya documents that checkpoint for four trained workflows, and navigation is not one of them.

`vega` is Laya's newer engine: since Python laya 0.5.0, `laya.Agent()` with no arguments loads a frozen 0.8B reader and returns `route`, `abstain`, and a conformal `prediction_set`. The `laya-rust` tree does not load that engine. The daemon accepts `model: vega` in config and refuses to start with it until the step 1 benchmark has shown a Rust runtime for it that meets the same latency bar as `classic` on this host. Until that exists, `classic` is the only model the daemon runs. The daemon does not shell out to Python to cover the gap.

On `act` with `"table": "navigator"`, the voice hook spawns the argv and does not call `vet`. On any other `act`, the hook runs `vet` on the returned argv and, if it passes, spawns it the way a planner `run` step is spawned. A `vet` refusal stops there. It does not continue into the planner. On `handoff`, or if the socket is down, the hook calls `omarchy-voice-plan` as it does today. Whoever spawns the argv checks the process exit status. A non-zero status is a failure, including a Hyprland error printed by `hyprctl`. The daemon does not spawn the command and does not read that status.

## What stays where

| Piece | Repository |
|---|---|
| Extractor, validator, graph rulebook, daemon | This one |
| Phrase table, planner, `vet`, spawn, speech | The omarchy-voice fork, on its own branch |
| Weights | Local cache of the Laya checkpoints. Not committed |

The hook branch is the only change to omarchy-voice. It calls the socket from `unrecognized`, after the diagnose and help checks, and it does not copy the allowlist into this repository. This repository calls the installed `vet` rather than carrying a second copy.
