# Outside model

Laya matches an utterance against the cached graph. It does not write phrases.
The outside model writes the phrase cache at install time and, at runtime,
receives the whole utterance only when that match is not confident. The two
scores are never blended.

## How the command is found

Nothing in this repository names a vendor.

1. `OMARCHY_VOICE_AI_COMMAND`. A JSON array of argv (`["my-agent","--json"]`) or a single program name. The program reads the prompt on stdin and writes the answer on stdout.
2. `ai.command` in `$XDG_CONFIG_HOME/omarchy-voice-navigator/config.json`, with the same shape. `ai.timeout_ms` bounds a runtime handoff (default 60000). `ai.author_timeout_ms` bounds one phrase-authoring batch (default 180000). `ai.batch` is how many actions one authoring call covers (default 12). `OMARCHY_VOICE_AI_TIMEOUT_MS` and `OMARCHY_VOICE_AI_AUTHOR_TIMEOUT_MS` override the two timeouts. `navigator setup --ai-timeout-ms N` and `--phrase-batch N` override them for that run.
3. The Omarchy default agent. That is the first line of `$XDG_CONFIG_HOME/omarchy/defaults/agent`, or `~/.config/omarchy/defaults/agent` when `XDG_CONFIG_HOME` is unset. This is the file `omarchy default agent` reads. If the file is missing, `omarchy-default-agent` is run with no arguments and its stdout is the program name. The program is invoked with the prompt on stdin. No vendor-specific flags are added.

`fallback.command` is still the graph builder. It is not the phrase author and not the runtime fallback.

Phrase authoring is one model call per batch, with a progress line `authoring phrases A-B of N` before each call. The summary prints `external phrases N` and `phrases authored`, `partial`, `failed`, `kept`, `no-provider`, or `inventory`. A warning names the reason when a batch times out or returns nothing. If that run leaves zero external phrases, `navigator setup` exits non-zero. A reference build with no provider keeps the inventory phrases and exits zero.

If no command is found, `navigator setup` on a path that has a daemon keeps the last `words.json` when one exists. A reference build with no daemon keeps the inventory phrases. The running daemon prints the same missing-provider line and answers an unsure utterance with `I didn't understand that`. No packages are installed.

The phrase cache is `$XDG_DATA_HOME/omarchy-voice-navigator/words.json`. The daemon loads it when the file exists. Provenance of authored lines is `external`.

## Runtime replies

| Situation | Reply |
| --- | --- |
| Top choice clears the act floor and the act margin, and the action is not destructive | `disposition: act` |
| Top two real options are both above the clarify floors and closer than the act margin | `disposition: clarify`, prompt `Did you mean X or Y?` |
| Closing a window, `killactive`, `closewindow`, or an argv token `kill` / `quit` / `pkill` | `disposition: confirm`, prompt `Confirm: …?`. Top-level `argv` is the command that will run after a yes. The hook must not spawn it yet. |
| Match is not confident, and the outside model returns an action id that has a concrete argv | that action, then the confirm rule if it is destructive |
| Match is not confident and the outside model is missing, fails, or declines | `disposition: handoff`, `reason: didnt_understand`, prompt `I didn't understand that`. There is no `not_understood` disposition. |
| The outside model process was started | `outside: true`. That is a handoff, not a correct act, unless the process returned an action id and the argv matches |
| The outside model picks a key that belongs to a different app | `disposition: handoff`, `reason: target_not_focused`. The key is not run. |

A runtime handoff usually returns in 5 to 12 seconds and is bounded by `ai.timeout_ms` (default 60 seconds). Before the model is called, the socket writes one progress line and flushes it:

```json
{"v":1,"event":"progress","reason":"outside","prompt":"One moment","expect_ms":12000,"timeout_ms":60000}
```

That line is not a decision. The hook speaks `prompt` and keeps reading until a line has `disposition`. It should wait at least `timeout_ms`.

Key injection (`wtype`, `dotool`, `ydotool`, other than `XF86` media keys) is offered to the outside model, and acted on, only when the focused window matches the key map for that key. `XF86` media keys are global. Closing a window confirms because the dispatcher effect is `killactive` or `closewindow`. That covers classic argv and Lua `hl.dsp.window.close()`, not a search for those words inside the argv.

The hook spawns `argv` only when `disposition` is `act`. On `confirm` it speaks `prompt` and sends a follow-up. The follow-up request is `{"v":1,"normalized":"<yes or no>","pending":{"kind":"confirm","options":[ ...the confirm reply's options... ]}}`. Each option needs `label`, `action_id`, and `argv`. A yes (`yes`, `yeah`, `yep`, `y`, `ok`, `okay`, `confirm`, or `do it`) comes back as `act` with that argv, and only then may the hook spawn it. A no (`no`, `nope`, `cancel`, `dont`, `don't`, `do not`) comes back as `handoff` reason `cancelled`.

On `clarify` the hook speaks `prompt` and does not spawn. The follow-up uses `pending.kind` `clarify` and the same `options`. `yes` / `first` / `1` picks the first option, `second` / `2` the second, or the option `label`. An option may carry `target` (a graph node) instead of `argv`. A destructive pick confirms again before it becomes an `act`. The field list the hook has to honour is in `docs/LAYA-TRAVERSAL.md`.

## Thresholds

Chosen on `eval/heldout` with the seed off. A wrong action was treated as worse than a miss. After the playback and amount fixes, and with these same floors, the held-out run had no wrong actions: reference host unfocused 18 of 21 correct, reference host with Netflix focused 16 of 21, second system 17 of 20. The misses abstained, asked nothing, or said they did not understand. The floor was not lowered to pick those up. The same counts held after destructive detection, key-injection focus, and phrase-authoring batching. `eval/blind`, `eval/blind2`, and `eval/blind3` were not rescored.

| Constant | Value | Meaning |
| --- | --- | --- |
| `CHOICE_FLOOR` | 0.40 | Existing Laya gate. Unchanged. |
| `CHOICE_MARGIN` | 0.10 | Existing Laya gate. Unchanged. |
| `ACT_FLOOR` | 0.55 | Top probability required before an act. |
| `ACT_MARGIN` | 0.15 | Lead over the runner-up required before an act. |
| `CLARIFY_FLOOR` | 0.32 | Top probability required before naming two options. |
| `CLARIFY_SECOND` | 0.24 | Runner-up required before naming two options. |
| `SCORE_FLOOR` | 0.55 | Existing score gate. A spoken amount that fails it is not replaced with the 5% default. |

`a lot` binds the inventory level of that name. `a whisper`, `quite`, `fair`, and the other words in `needs_meaning_choice` ask Laya which size was meant. The choice labels are `smallest step`, `modest step`, `large step`, and `largest step`. The inventory wording (`much louder`, `a lot`) is not shown, because the shared direction word was selecting the largest step. A weak answer does not guess a bucket.
