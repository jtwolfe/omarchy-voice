# Roadmap

The design in `docs/` is the contract for each step. A step does not start by widening that contract. There is no runtime in the tree until step 2.

The host for step 1 is the Omarchy machine the navigator will run on: 4 cores, x86-64, no GPU. Later steps are Rust. They do not add a Python process to the voice path.

## 1. Benchmark classic against Vega

Measure one question at a time, which is the shape of a traversal call.

Classic, through `laya-onnx` 0.1.0 (`LayaEngine`, `LayaExecutionProvider::Cpu`):

- `LayaCheckpoint::English`
- `LayaCheckpoint::Multilingual`

`LayaCheckpoint::TypedDecisions` is not part of the comparison. Laya documents it for four trained workflows.

Vega, for this measurement only, through Python `laya.Agent()` with no arguments. Since laya 0.5.0 that loads the 0.8B reader. `laya-rust` has no `LayaCheckpoint` for it and does not run it. The Python process exists in the benchmark harness and is not a dependency of the daemon.

Same three questions for every engine:

- one `choice` of four labels (`raise`, `lower`, `mute`, `none`), instructions `Which volume does `transcript` ask for?`, state `{"transcript": "turn the volume up"}`
- one `score` with the `volume_nudge_up` levels (`a little`, `some`, `a lot`, `much louder`), instructions `How much volume does `transcript` ask for?`, the same state
- one `noul`, instructions `Does `item` belong on the same branch as `previous`?`, default false/true wording (`Null`, `Null` in the crate). This is the harness question, not a navigation node. State `{"item": "playback.playerctl.position.seconds.plus.seek-forward", "previous": "playback.playerctl.position.seconds.minus.seek-back"}`

Sequential calls. Three warmup calls, then 50 measured calls, batch size 1. Record median, p95, max, and resident set size after warmup. Record the crate version, the checkpoint directory name, and whether the ONNX file was the fused `model.onnx` layout or the split `encoder.onnx` plus `head.onnx` layout.

The bar for serving `classic` on the voice path is median at or under 300 ms and p95 at or under 800 ms per question, and resident set size at or under 2 GB, on that host. If `english` misses and `multilingual` hits, the default `checkpoint` in `docs/LAYA-TRAVERSAL.md` changes to `multilingual`. If both miss, the daemon stays out of the default voice path until the bar is met. The numbers are a budget for a spoken command, not a claim that the model already meets them.

`vega` becomes a model the daemon can start only when two things are true: a Rust runtime loads it without a Python interpreter, and that runtime meets the same bar. The benchmark records whether such a runtime exists. It does not add one.

## 2. Extractor

A Rust binary reads the sources in `docs/INVENTORY.md` and writes the inventory file. It calls the installed `omarchy_voice_vet.vet` and records `vet_sha256`. It records `playerctl position` templates, the score catalog, `playerctl -l` names that pass the name pattern, mpv as a capability rather than an argv, and the fixed Netflix shortcut table as capabilities that point at those templates when the templates exist. It does not copy the allowlist into this repository. It does not write the inventory into git. Tests use a fixture directory and a stub `vet`, not a live desktop session.

## 3. Validator

A Rust binary reads an inventory and a graph. It checks `docs/graph.schema.json`, then runs one of the two modes in `docs/GRAPH-RULES.md`. Strict mode re-derives the reference tree and rejects any difference in ids, order, questions, placement, or hashes. Structural mode checks the harness graph: list actions stay in their group, score nodes match score slots, options are capped, depth is at most 4, and ids are the hashes of the tree that was written. A graph that fails its mode is not loaded. The daemon runs structural mode at startup, and strict mode when the file claims to be the reference.

The validator is the place that keeps both builders honest. A graph that names an argv, an unknown action id, a seventh option, a sixth level, a score node on an action with no score slot, or a question that is not the template, fails here.

## 4. Traverser daemon

A Rust binary loads one classic engine, the validated inventory, and the validated graph. It serves the socket and the output document in `docs/LAYA-TRAVERSAL.md`. `model: vega` exits with `vega is not available in the rust runtime` until step 1 has a Rust runtime that passed. The daemon does not spawn a shell and does not spawn Python.

Startup refuses a socket directory that is not mode `0700` and owned by the user. The socket is mode `0600`.

## 5. Voice hook, on the fork

A separate branch of the omarchy-voice fork, not a change in this repository. In `omarchy-voice-command`, `unrecognized` calls the socket after the diagnose and help checks and before `omarchy-voice-plan`. The hook follows the act, handoff, and second `vet` rules in `docs/LAYA-TRAVERSAL.md`. Phrase-table entries stay in the phrase table. The allowlist stays in `omarchy_voice_vet.py`.

That branch is the first time a spoken miss can reach the navigator. It is not merged on the strength of the design alone. Step 1's bar is met, and the hook's dry run (`OMARCHY_VOICE_DRY=1`) shows `act` argv that `vet` accepts and `handoff` utterances that still reach the planner.

## 6. Laya graph-build harness

A Rust binary reads an inventory and asks Laya only the questions in `docs/GRAPH-BUILD-EVAL.md`, in that order, with the tie-break written there. It writes the graph and `eval/laya-answers.jsonl`. The harness assigns ids, chunks, score nodes, and the `none` option. A category, a salience score, or a shared-branch answer is the only thing Laya contributes. The structural validator then runs. This step can land as soon as step 3 exists. It does not wait for the daemon.

## 7. Reference graph and comparison

On the fixed snapshot `eval/inventory.json` and the fixed utterances `eval/utterances.jsonl`, produce `eval/reference-graph.json` with Grok under `docs/GRAPH-RULES.md` and `eval/laya-graph.json` with the harness. Write `eval/results.json` with the six metrics in `docs/GRAPH-BUILD-EVAL.md`: leaf placement agreement, tree edit distance, path agreement on the worked utterances, traversal accuracy and abstain rate on the held-out utterances, and validator pass rate. A disagreement revises one question template or one rule, then both builders run again on the same snapshot. The snapshot and the gold fields are not edited in that same change.

The same comparison is repeated for the reference host fixture. The strict reference is `eval/reference/reference_host.graph.json`. The harness graph and the metric record sit beside it. `docs/AUTO-BUILD.md` is the contract for that run and for the three steps below.

## 8. Automatic builder

`docs/AUTO-BUILD.md` is the flow: install, one configure, go. The extractor writes the inventory. The Laya harness writes the graph and the fast word list. Structural validation gates both. An external command or HTTP endpoint is the fallback and is off unless configured, with no network by default. A failed rebuild keeps the last good graph. The first configure, with Laya and the fallback both unavailable, writes the strict reference so the machine still has a graph.

The hand-written word list, the Netflix key table, the name-based taxonomy, and the seek constants move into data. Provenance on every word-list entry is `laya`, `external`, `generated`, or `user`. The `user` seed remains only as the fallback when a newer entry would name a different action for the same phrase. Key maps are keyed by window class and discovered from web-app desktop entries. The Netflix row is a default in the data file. Seek seconds and the press cap live on that map.

## 9. Setup

`navigator setup` probes the host, extracts, builds, validates, prints which optional tools are missing (`playerctl` is recommended), downloads the pinned Laya ONNX tree when it is missing, and writes the config, the inventory, the graph, the word list, and the key maps. It does not install packages. A fallback URL for the graph builder is stored and is not contacted. The command in the config is the external builder. [docs/INSTALL.md](docs/INSTALL.md) is the sequence for a fresh machine.

## 10. Rebuild

A systemd user path unit watches the XDG applications directories, the Omarchy version, and the Hyprland config. The unit is `systemd/user/omarchy-voice-navigator-rebuild.path`. `navigator watch` is the inotify alternative. A pacman hook is optional and documented, not installed by setup. Events debounce for 5 seconds. The rebuild is the setup pipeline with `--rebuild`. The swap is a rename. The daemon restarts only after the rename succeeds. A failure leaves the previous files where they are.
