# Laya traversal

The daemon walks a validated graph. The official router is two stages, also described in `docs/ARCHITECTURE.md`.

1. A deterministic word list runs first. It names an inventory action from the transcript, binds an explicit number or a level phrase, and follows that path with `source: transcript`. Laya is not called for a node the words already decided.
2. Laya answers only what the word list leaves open: a choice among options the transcript did not name, or a score when the transcript has a qualitative amount word and no explicit number. One Laya call decides one such node. The call does not see the rest of the tree, the inventory's argv, or a window title.

The word list stays in front. It is not a hint the model may override. A phrase the list names has the same argv whether or not the model is loaded.

App names, generic names, keywords, category roles, and window-dispatcher summaries are not new lines in that hand-written list. The extractor stores them on the action as `phrases` with `generated: true`. The matcher uses those items the same way it uses a label. A later builder can replace the generated items, and the hand-written list, without a new phrase table in the daemon.

Laya here is the `laya-rust` crate published as `laya-onnx` 0.1.0. The library name is `laya`. It runs ONNX Runtime (`ort` 2.0.0-rc.15 in that crate's lock) through `LayaEngine` on `LayaExecutionProvider::Cpu`. The three question types in `QuestionType` are `Choice = 0`, `Score = 1`, and `Noul = 2`. This daemon uses `Choice` to select an entity and `Score` to fill an amount. It does not construct a `Noul` question. Yes/no questions belong to the graph-build harness in `docs/GRAPH-BUILD-EVAL.md`.

## Config

Path: `$XDG_CONFIG_HOME/omarchy-voice-navigator/config.json`, or `~/.config/omarchy-voice-navigator/config.json`.

```json
{
  "model": "classic",
  "checkpoint": "english",
  "intra_op_threads": 3,
  "inter_op_threads": 1,
  "question_timeout_ms": 2500,
  "netflix_class": ["netflix"],
  "netflix_title": ["netflix"],
  "seek_seconds_per_press": 10,
  "seek_max_presses": 12
}
```

| Field | Values | Meaning |
|---|---|---|
| `model` | `classic` (default), `vega` | Which engine answers. `classic` is the encoder family in `laya-onnx`. `vega` is the newer engine described below |
| `checkpoint` | `english` (default), `multilingual` | `LayaCheckpoint::English` (ModernBERT-large, 421M, `max_len` 512, `head_max_len` 192) or `LayaCheckpoint::Multilingual` (mmBERT-base, 322M, `max_len` 1024, `head_max_len` 256). Read only when `model` is `classic` |
| `intra_op_threads` | positive integer, default 3 | `LayaOptions.intra_op_threads`. The target host has 4 cores. On classic english, 3 threads is slightly faster than 4, so 3 is the default |
| `inter_op_threads` | positive integer, default 1 | `LayaOptions.inter_op_threads`. One question is in flight |
| `question_timeout_ms` | positive integer, default 2500 | Wall time for one `predict` call. On expiry the result is `handoff` with reason `timeout`. A finished answer inside the budget is kept. The previous 1000 ms budget discarded finished first questions at 1028 ms and 1234 ms on a loaded VM even though a steady question is about 300 ms |
| `netflix_class` | list of strings, default `["netflix"]` | Case-insensitive substrings matched against `hyprctl activewindow -j` `class` and `initialClass` before a focused-window key is returned |
| `netflix_title` | list of strings, default `["netflix"]` | The same match against the window `title`. A class hit or a title hit is enough. A Chrome window titled `Netflix` matches the default title list |
| `seek_seconds_per_press` | positive number, default 10 | Seconds of Netflix seek per Left or Right press |
| `seek_max_presses` | positive integer, default 12 | Most Left or Right presses the daemon will return. 12 presses is 2 minutes. A longer seek is `handoff` reason `too_many_presses` |

`typed-decisions` is not a value. That checkpoint is documented for four trained workflows, and this graph is not one of them.

One `LayaEngine` is created at startup and shared. It is not created per request. `allow_download` is left false. The operator points `model_directory` at a local ONNX export (`LAYA_ONNX_DIR` or `LayaOptions.model_directory`). A missing export fails startup. The daemon does not download weights.

`model: vega` is valid config and is not started. Python laya, since 0.5.0, loads that engine from `laya.Agent()` with no arguments: a frozen 0.8B reader, with `route`, `abstain`, `unbound`, and `prediction_set` on each answer. `laya-rust` does not construct it. `LayaCheckpoint` has no Vega variant. Until a Rust runtime for that engine exists and the step 1 benchmark accepts it, startup with `model: vega` exits with the error `vega is not available in the rust runtime`. The daemon does not call Python.

## Request state

Every `predict` call gets the same state shape:

```json
{ "transcript": "<normalized transcript>" }
```

`normalized` is the string `omarchy-voice-command` already computed with its `normalize` function. The daemon does not normalize again and does not reimplement that function. The raw transcript is not a state field. Window titles are not a state field.

The `QuestionSet` holds one question. Its id is the graph node id.

Instructions and option descriptions are the strings stored on the node. They already match the templates in `docs/GRAPH-RULES.md`. The daemon does not wrap them in a system prompt.

### Explicit numbers, before the walk

The daemon scans the normalized transcript once, using the grammars in `docs/INVENTORY.md`, and stores each explicit number with its grammar. The scan does not call Laya. At a score node, a stored number whose grammar matches the slot is clamped, formatted, and consumed. The score question is not asked. The trace label is the formatted token and `source` is `transcript`.

A bare integer is grammar `bare`. `set volume to 30` and `set the volume to 15` therefore carry a number even when the word `percent` is absent. At `volume_absolute` or `brightness_absolute`, a bare number is consumed when the transcript says `set`, `to`, or `percent`, and it is not a workspace number. `40 percent` still matches grammar `percent` first.

A level phrase that appears in the slot's `levels` is also consumed before the score call, longest match first. `make it much louder` binds the `much louder` bucket. On a volume or brightness nudge, `a bit` and `a little` bind the smallest bucket before the score call. The classic model scored those phrases at 0.66–0.69 onto the next bucket (`+10` / `-10`), which is the wrong amount, so the words decide. Seek does not use that alias: its own level named `a bit` is the 30 second bucket, and `skip ahead a bit` stays with the model so a low score still snaps to the lowest bucket (`10+`). The fillers `a lot` and `some` stay with the score model, or with the slot default when that gate fails. `volume up` with no number and no amount word is the `raise` leaf, which has no score node.

Before a list choice, the word list follows an option without Laya when the transcript names exactly one action under that option. `workspace 5`, `the fifth workspace`, `open netflix`, `can you put netflix on`, `pause netflix`, `volume up`, `crank it up`, `lock the screen`, `make the screen brighter`, and `dim the screen` are in that set. Ordinals `first` through `tenth` bind like the digits. `pause` is preferred over `stop` for Netflix, and `for a sec`, `for a moment`, `hold on`, and `wait` are pause rather than stop. The trace `source` is `transcript`. Laya is asked only when no single action is named.

When the inventory has a `playerctl` seek action, the word list picks that action instead of a Netflix key. The key path is only the fallback.

### `choice`

```text
Question::choice(<node question>, [(label, description), ...])
```

The pairs are the node's `options`, in stored order. Order is positional: index N is logit N. The `none` option is included. It is a real label, not a missing answer.

The answer is a `ChoiceAnswer`. `probabilities` is the map in label order, each value rounded to 4 decimals. The daemon follows the earliest option among those that share the maximum rounded probability. If `ChoiceAnswer.choice` names a different label, the earliest option still wins. That keeps a tie from depending on an undocumented argmax.

### Live `choice`

A node with `options_from` is a choice whose candidates are read at traversal time. Every candidate shares `target`. `none` is appended and targets `abstain`.

`open_windows`. Run `omarchy-window list`. Keep a row only when it matches `^(0x[0-9a-fA-F]+) (\S+) (\S+) ?(.*)$` after control characters are stripped. The class is group 2. Drop a class that does not match `^[A-Za-z0-9][A-Za-z0-9_.-]*$`. Sort by class, then by workspace text, then by address. The title is not a label, not a description, and not a state field. Deduplicate by class: one option per class, the first row in that order.

`mpris_players`. Run `playerctl -l`. Keep a name that matches `^[A-Za-z0-9][A-Za-z0-9_.-]*$`. Sort byte order. The label is the name lowercased, with characters outside `[a-z0-9]` replaced by `-`, cut to 32 characters.

Zero candidates: `handoff` with reason `unbound_slot`. Laya is not called. Exactly one class or one player name appears as a whole word in the transcript, case-insensitive: bind it and do not call Laya. The trace records `qtype` `choice`, `label` the bound token, and `source` `transcript`, and omits the confidence fields.

Otherwise call `Question::choice` with the node question. At most 5 candidates, then `none`. When more than 5 remain, ask a first choice over slices of 5. A slice label is the first and last candidate labels joined by `-`, lowercased, not `c1`. A slice description is the candidate labels joined by `"; "`. The second call is the entity choice for the chosen slice. Both calls are traced. The first uses node id `live/<options_from>`. The second uses `live/<options_from>/<slice label>`.

The bound token replaces `{window}` or `{player}`. A winning `none`, a label that was not offered, or a failed gate on a window or player choice is `unbound_slot`.

### `score`

Asked only when the node is a score node, no explicit number matched the slot, no level phrase matched, and the transcript contains a qualitative amount word: `much`, `little`, `lot`, `some`, or `bit`. `make the screen brighter` and `dim the screen` have no amount word, so the walk uses the slot default and does not call Laya. The trace `source` is `default` and the confidence fields are omitted.

```text
Question::score(<node question>, <levels from the inventory slot, lowest first>)
```

The answer is a `ScoreAnswer`. `score` is the expected index, fractional, rounded to 4 decimals, between 0 and `len(levels) - 1`. Map it to a token with the catalog in `docs/INVENTORY.md`. Snap to the nearest bucket. An equal distance snaps to the lower index.

The trace `label` is the formatted token. `source` is `model` when the gate passed, and `default` when the slot's `default` was used. A null default with a failed gate is `handoff` with reason `low_confidence`. `seek_absolute` does not invent a timestamp.

## When the walk continues

The daemon asks the node, then applies one gate, then follows one edge.

### Classic gate

A choice uses one margin rule on every node, independent of how many options it has. Let `top` be the highest option probability and `second` the next. The walk continues only when both of these hold:

- `top` is at least `0.40` (`CHOICE_FLOOR`)
- `top - second` is at least `0.10` (`CHOICE_MARGIN`)

The trace `answer_confidence` is `top` rounded to 4 decimals. `margin` is `top - second` rounded the same way. `abstention_threshold` is the floor, `0.40`. A node that clears the floor but not the margin is `abstained`, because two options are still in play. A node under the floor is `abstained` even when one label leads, because the mass is too thin. These two cuts were read off `eval/utterances.jsonl` and the reference host phrases: the named routes never reach this gate, and the phrases that do (`open the editor`, a launch this inventory cannot perform) sit under the floor or inside the margin.

A score node uses a single floor of `0.55`. It does not use the old per-count map (`0.75` for 3–5 options, `0.85` for 6–10). The choice that selected the action has already passed. If the score floor fails, or `act_probability` is below 0.5, the slot `default` is used when it is not null.

`LayaEngine::predict_with_options` is still called with a `MinConfidence` map. The daemon does not read that map's abstention flag. It reads the option probabilities and applies the floor and margin above. `noul:2` stays the harness threshold in `docs/GRAPH-BUILD-EVAL.md`. The daemon does not ask a `noul` question.

`Answer::abstention()` is then `passed`, `abstained`, or `unevaluated`. On a choice, the walk continues only when it is `passed`. `abstained` and `unevaluated` are `handoff` with reason `low_confidence`.

The action head is a second condition on a choice. `Answer::action().act_probability` is the crate's probability of acting rather than escalating. The walk continues only when that value is finite and at least 0.5. Below 0.5 the result is `handoff` with reason `low_confidence`. This is the head's decision boundary, not a calibrated risk.

Both conditions are required on a choice. A high `act_probability` does not override an abstention, and a passed confidence gate does not override an action head below 0.5.

On a score node the choice that selected the action has already passed both conditions. If the score gate is not `passed`, or the score's `act_probability` is below 0.5, use the slot `default` when it is not null. When `default` is null, the result is `handoff` with reason `low_confidence`.

### Classic edge

For a `choice` that passed the gate: follow the option selected by the tie-break above. If the label is `none`, the target is `abstain` and the reason is `abstain`. If the label is not one of the options, the reason is `engine`.

For a `score` that produced a token: follow `target`. The token is substituted at the leaf.

### Vega gate

Used only if a future Rust runtime actually loads Vega. Not used by `classic`.

Do not set `min_confidence`. Laya's Vega integration gates on `route`, not on a confidence number: a fitted head can report a top probability of 1 on a wrong answer while `route` is still `review`.

Continue only when all of these hold:

- `route` is `auto`
- `abstain` is false
- `prediction_set` has length 1
- for a `choice`, that single entry equals the label the tie-break selected
- for a `score`, `score` is finite. `prediction_set` is not required to hold a level name

Otherwise `handoff` with reason `abstain`. `unbound` is copied into the trace and does not by itself force a handoff. That matches `laya/vega.py`: `unbound` is reported and is not a route condition. The daemon does not run this path today.

`act_probability` is not read on the Vega path. The classic action head is not that engine's refusal signal.

## Slots at a leaf

When the walk reaches a leaf, resolve the inventory action:

- An action with `argv` is already concrete.
- `{seconds}` or `{level}` is the token chosen at the score node, or the explicit number consumed there. If the walk reached the leaf without one, the result is `handoff` with reason `unbound_slot`.
- `{window}` and `{player}` are the tokens bound at the live choice.

Substitute the tokens, then call the installed `omarchy_voice_vet.vet` on the resulting argv. A reason from `vet` is `handoff` with reason `vet`. The daemon still returns that argv inside the handoff trace so the hook can log it. The hook does not run it.

A leaf with no hole skips this step.

## Depth and time

The walk follows at most 4 graph nodes, plus at most one live slice question in front of an `options_from` choice. Each Laya call has its own `question_timeout_ms`. A timeout, a `LayaError`, or a non-finite probability is `handoff` with reason `timeout` or `engine`. The daemon does not retry the call and does not ask a broader question.

## Output

One JSON object, one line, on the socket. The request is one line:

```json
{"v":1,"normalized":"volume up","raw":"turn the volume up"}
```

`normalized` is required, 1 to 500 characters. `raw` is optional, at most 500 characters, and is not sent to Laya.

Three optional fields make a request self-contained. When `windows` is present it is the `omarchy-window list` snapshot, one row per string, and the daemon does not spawn that program. When `players` is present it is the `playerctl -l` snapshot. When `duration_seconds` is present it is the track length a `fraction_of_duration` score would otherwise read from `playerctl metadata`. Omit a field and the daemon reads it from the host.

`act`:

```json
{"v":1,"disposition":"act","action_id":"volume.omarchy.audio.output.volume.raise","argv":["omarchy","audio","output","volume","raise"],"confirm":"Volume up","trace":[{"node":"choice/0123abcd0123abcd","qtype":"choice","label":"raise","answer_confidence":0.91,"abstention":"passed","abstention_threshold":0.75,"act_probability":0.88}]}
```

`handoff`:

```json
{"v":1,"disposition":"handoff","reason":"abstain","trace":[]}
```

`reason` on a handoff is one of `abstain`, `low_confidence`, `unbound_slot`, `unsupported`, `target_not_focused`, `too_many_presses`, `vet`, `timeout`, `engine`, `didnt_understand`, `cancelled`. `unsupported` means the utterance asks for a seek this inventory cannot perform, such as an absolute position when `playerctl` was not extracted. `target_not_focused` means the leaf is a focused-window key (`Left`, `Right`, `space`, `m`, or `f`) and `hyprctl activewindow -j` did not match `netflix_class` or `netflix_title`. `too_many_presses` means the bound seek needs more Left or Right presses than `seek_max_presses`. `didnt_understand` means nothing matched and no outside model could help. That reason is the contract. There is no `not_understood` disposition. `cancelled` means the person said no to a confirmation. `table` is present only on `act`, and only when the action is owned by the navigator table (`"navigator"`). For an `act` whose `table` is `navigator`, the voice hook spawns that argv without sending it through `omarchy_voice_vet`. The table is the allowlist for those argv. It is not a wider chromium allowlist.

`disposition` is `act`, `confirm`, `clarify`, or `handoff`. Spawn `argv` only when `disposition` is `act`. A `confirm` or `clarify` line also carries `argv` inside `options`, and a `confirm` line carries it at the top level, so the hook can run it later. That argv is not a command yet.

## Confirm

A destructive argv (`killactive`, `closewindow`, or a token `kill`, `pkill`, or `quit`) is never an `act` on the first reply. The daemon does not spawn anything. The reply is:

```json
{"v":1,"disposition":"confirm","reason":"destructive","action_id":"window.hyprctl.dispatch.killactive","argv":["hyprctl","dispatch","killactive"],"confirm":"Close the window","prompt":"Confirm: Close the window?","options":[{"label":"Close the window","action_id":"window.hyprctl.dispatch.killactive","argv":["hyprctl","dispatch","killactive"]}],"trace":[]}
```

The hook speaks `prompt`. It does not spawn `argv`. It keeps `options`.

The next socket line is a new request. `normalized` is what the person said to the question. `pending` echoes the offer:

```json
{"v":1,"normalized":"yes","pending":{"kind":"confirm","options":[{"label":"Close the window","action_id":"window.hyprctl.dispatch.killactive","argv":["hyprctl","dispatch","killactive"]}]}}
```

`pending.kind` is `confirm`. `pending.options` is the `options` array from the confirm reply. The fields the hook has to copy onto each option are `label`, `action_id`, `argv`, and `confirm` when it was present. `target` is omitted on a confirm option.

A yes is any of `yes`, `yeah`, `yep`, `y`, `ok`, `okay`, `confirm`, or the two words `do it`, and not also a no. The reply is then `disposition: act` with that `argv`. The hook may spawn it, under the same `act` rules as any other act. A no is `no`, `nope`, `cancel`, `dont`, `do not`, or `don't`. The reply is `disposition: handoff`, `reason: cancelled`, and the hook must not spawn. Anything else is `I didn't understand that`.

## Clarify

When the top two real options are close, the reply is `disposition: clarify`, `reason: close`, `prompt` `Did you mean X or Y?`, and `options` of length two. An option has `label` and either `argv` plus `action_id`, or `target` (a graph node id) when the walk still has to finish. There is no top-level `argv`. The hook speaks `prompt` and does not spawn.

The follow-up uses `pending.kind` `clarify` and the same `options`. `yes`, `first`, or `1` picks `options[0]`. `second` or `2` picks `options[1]`. The option's `label` also matches. An option with `argv` is presented again, so a destructive pick confirms before it runs. An option with `target` resumes the walk at that node.

The daemon never executes `argv`. The response is the whole decision. The voice hook, and any other caller that spawns `argv`, must check that process's exit status. A non-zero status is a failure, including a Hyprland Lua error from `hyprctl dispatch`. The daemon does not look at that status. A request may include `active_window` with `class`, `initialClass`, and `title`. When that object is present the daemon does not run `hyprctl`. When it is absent, the daemon runs `hyprctl activewindow -j` at a focused-window key leaf only.

Trace objects use key order `node`, `qtype`, `label`, `source`, `answer_confidence`, `abstention`, `abstention_threshold`, `act_probability`. `source` is present on a score step and is `transcript`, `model`, or `default`. It is also present on a live choice that bound from a whole-word match, with value `transcript`. It is omitted on a choice step that called Laya. A live slice uses the `live/` node id from above. Fields a classic answer does not have are omitted. A parsed number omits `answer_confidence`, `abstention`, `abstention_threshold`, and `act_probability`, because Laya was not called. A future Vega trace may add `route` (`auto` or `review`) and `abstain` (boolean).

`qtype` is `choice` or `score`. `label` is the choice label or the formatted amount.

## Switch to an open window

`switch to X` is decided before the graph walk, so Laya is not asked. The content words after `switch` (dropping `to`, `the`, `a`, `app`, `window`, and the other function words) select one applications-group action by its generated phrases. `switch to workspace …` is left to the graph, because `workspace` is one of those content words and the workspace dispatcher already owns it.

When a window whose class matches that action is already open, the response is the inventory's `focuswindow` argv with `{window}` replaced by the class. Classic Hyprland is `["hyprctl", "dispatch", "focuswindow", "class:CLASS"]`. Lua is `["hyprctl", "dispatch", "hl.dsp.focus({ window = \"class:CLASS\" })"]`. The class match is the action label, a `gtk-launch` desktop stem, or a generated phrase, compared without case. `omarchy-launch-webapp` and `omarchy-launch-or-focus-webapp` are launch argv, not the focus argv. Focus uses the dispatcher the extractor stored.

When no open window matches, the response is that action's launch argv, with no slot left unbound. `open X` does not take this path. An open Netflix window still launches when the utterance is `open netflix`.

The window list is the request's `windows` field when present, otherwise `omarchy-window list`. A row is `0xADDR class workspace title`. One class is kept once.

## Worked examples

These utterances are the `split: worked` rows of `eval/utterances.jsonl`. The path is the sequence of `(qtype, label)` the daemon records. The argv is the result when the choice labels below win. A score row names the source.

| Utterance | Path | Argv |
|---|---|---|
| `open the browser` | choice `apps`, choice `browser` | `["omarchy", "launch", "browser"]` |
| `launch the terminal` | choice `apps`, choice `terminal` | `["omarchy", "launch", "terminal"]` |
| `open spotify` | choice `apps`, choice `spotify` | `["omarchy", "launch", "spotify"]` |
| `focus the firefox window` | choice `windows`, choice `firefox` (live). A whole-word class match binds with no Laya call | `["omarchy-window", "focus", "firefox"]` |
| `skip 30 seconds` | choice `media`, choice `seek-forward`, score `30+` from the transcript | `["playerctl", "position", "30+"]` |
| `skip ahead a bit` | choice `media`, choice `seek-forward`, score `10+` from the model (bucket 10, the lowest) | `["playerctl", "position", "10+"]` |
| `go to near the end` | choice `media`, choice `jump`, score from the model. With a track length of 200 seconds the 0.90 bucket is `180` | `["playerctl", "position", "180"]` |
| `go to near the end` and `playerctl metadata mpris:length` is missing | the same choices, then `handoff` `unbound_slot` | none |
| `set volume to 40 percent` | choice `volume`, choice `set`, score `40%` from the transcript | `["omarchy", "audio", "output", "volume", "40%"]` |
| `volume up` | choice `volume`, choice `raise` | `["omarchy", "audio", "output", "volume", "raise"]` |
| `a bit louder` | choice `volume`, choice `nudge-up`, score `+5` from the words (smallest nudge) | `["omarchy", "audio", "output", "volume", "+5"]` |
| `rewind 10 seconds` | choice `media`, choice `seek-back`, score `10-` from the transcript | `["playerctl", "position", "10-"]` |

When the inventory contains a `playerctl` seek action, spoken seek walks the playerctl path above. The word list prefers that action over a Netflix key. When it does not, a relative seek walks the focused-window Netflix keys, and only after the active window matches. Each `Right` or `Left` press is `seek_seconds_per_press` (10 seconds). `skip 30 seconds` repeats `wtype -k Right` three times and `rewind 10 seconds` presses `Left` once, when Netflix is focused. `skip 2 minutes` is 12 presses, the default cap. `skip 10 minutes` is `handoff` reason `too_many_presses`. `skip ahead a bit` is one forward press. An absolute jump such as `go to near the end` has no key equivalent and is `handoff` with reason `unsupported`. A Netflix key is a navigator-table leaf. The response carries `"table": "navigator"`. The hook spawns that argv and does not send it through `omarchy_voice_vet`. If the active window is not Netflix, the same phrases are `handoff` reason `target_not_focused` and the response has no argv. Play/pause `space`, mute `m`, and fullscreen `f` use the same window check. `XF86` media keys do not.

The same inventory, the same normalized utterance, and the same checkpoint produce the same path and the same argv. An explicit number does not call Laya, so that step does not depend on the checkpoint.

## What the voice hook does with this

The hook is in the omarchy-voice fork, inside `unrecognized`, after the diagnose and help checks and before `omarchy-voice-plan`.

- Socket down, or a line that is not this document: call `omarchy-voice-plan` as today.
- A line with `event: progress` and `reason: outside` is not a decision. Speak `prompt` (`One moment`) and keep reading until a line has `disposition`. A handoff usually takes 5 to 12 seconds. Wait at least the line's `timeout_ms` (default 60 seconds) before treating the socket as stuck.
- `disposition: handoff` and `reason: didnt_understand`: say `prompt` (`I didn't understand that`). Do not spawn. This is the not-understood contract. Do not look for a `not_understood` disposition.
- `disposition: confirm`: speak `prompt`. Do not spawn `argv`. Send the yes or no as the next request's `normalized`, with `pending.kind` `confirm` and `pending.options` copied from this reply's `options`. Spawn only if that next reply is `disposition: act`. Lua `hl.dsp.window.close()` is `confirm` for the same reason classic `killactive` is: the action closes a window.
- `disposition: clarify`: speak `prompt`. Do not spawn. Send the pick as the next request's `normalized`, with `pending.kind` `clarify` and `pending.options` copied from this reply. A later `confirm` still has to be asked. A later `act` is what may spawn.
- `disposition: handoff` and `reason` is `target_not_focused`, `too_many_presses`, `didnt_understand`, or `cancelled`: speak that refusal. Do not spawn, and do not ask the planner to inject keys.
- `disposition: handoff` and `reason` is not `vet`, `target_not_focused`, `too_many_presses`, `didnt_understand`, or `cancelled`: call `omarchy-voice-plan`.
- `disposition: act` and `table` is `navigator`: spawn `harden(argv)` without calling `vet`. The navigator table is the allowlist for that argv. This is how a Netflix web-app launch runs. It does not add chromium to `omarchy_voice_vet`.
- `disposition: act` with no `table`: call `vet` on `argv`. If `vet` returns a reason, speak and notify that reason through the existing refusal path, and do not call the planner. If `vet` returns no reason, spawn `harden(argv)` the way a planner `run` step is spawned, and use `confirm` as the short notification title.
- `disposition: handoff` with reason `vet`: the same refusal path. Do not call the planner. The navigator and the hook agreed the argv is outside the allowlist.

The planner's learned cache is not written by the navigator. A navigator `act` that ran may be learned by the hook under the same normalized key the planner uses, storing the argv and `confirm`, and the cache is still re-vetted on replay. That learning is part of the hook change, not of the daemon.
