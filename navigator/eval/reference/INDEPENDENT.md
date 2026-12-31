# Independent builder evaluation

The keyword encoder is not the reference in this file. The Grok graph was classified by reading each classify action. `navigator-graph assign` only hashed that assignment. It does not call the keyword table. Strict mode still rebuilds the keyword tree, so a graph that disagrees with the encoder fails strict mode on purpose.

Classic English, `LAYA_ONNX_DIR=/tmp/laya-onnx/english`. The external fallback was not configured. It did not run.

## Build

| build | wall clock | source | fallback | unplaced | words |
|---|---|---|---|---|---|
| reference host pure Laya | 9.9 s, including the model load | laya | no | 3 | 5 laya, 2 generated, 0 user |
| Second system pure Laya | 8.4 s, including the model load | laya | no | 0 | 12 laya, 0 generated, 0 user |

Laya's category answers on reference host:

| action | Laya | Grok reading | keyword encoder |
|---|---|---|---|
| `hyprctl dispatch fullscreen` | abstain | window | window |
| `wtype -k f` (Netflix fullscreen) | display | playback | display |
| `XF86AudioNext` | abstain | playback | playback |
| `XF86AudioPrev` | abstain | playback | playback |
| the other seven classify actions | agreed with both | | |

3 of 11 classify questions abstained. That is the category abstain rate. The 1.0 abstain rate in the offline walker is a different number: that walker only has the word list, and the held-out gold was written for the small eval inventory.

## Trees against the Grok graph

| comparison | leaf agreement | Selkow distance | path agreement | structural | strict |
|---|---|---|---|---|---|
| pure Laya vs Grok | 0.953 | 10 | 1.0 | pass / pass | fail / fail |
| keyword encoder vs Grok | 0.988 | 5 | 1.0 | pass / pass | fail / pass |

Path agreement is 1.0 because the offline walker abstains on the same utterances for both trees. It is not the socket result. The keyword graph is the only one that passes strict mode, because strict mode is the encoder.

The one keyword-versus-Grok disagreement is the Netflix fullscreen key. The encoder files it under display because the summary contains "fullscreen". The Grok reading files it under playback with the other Netflix keys.

## Socket matrix, reference host, 40 phrases

Allow-all vet. `--structural` was passed so a non-keyword graph could load. Routing defaults were not changed.

| graph | user seed | focus | accuracy | false acts | median |
|---|---|---|---|---|---|
| pure Laya | yes | host | 39/40 | 0 | 10.5 ms |
| pure Laya | yes | Netflix | 39/40 | 0 | 10.5 ms |
| Grok | yes | host | 40/40 | 0 | 10.5 ms |
| Grok | yes | Netflix | 40/40 | 0 | 10.4 ms |
| keyword | yes | host | 40/40 | 0 | 10.4 ms |
| keyword | yes | Netflix | 40/40 | 0 | 10.4 ms |
| pure Laya | no | host | 34/40 | 3 | 84.3 ms |
| pure Laya | no | Netflix | 28/40 | 3 | 84.9 ms |
| Grok | no | host | 35/40 | 3 | 10.9 ms |
| Grok | no | Netflix | 30/40 | 3 | 10.6 ms |
| keyword | no | host | 35/40 | 3 | 10.7 ms |
| keyword | no | Netflix | 29/40 | 3 | 10.9 ms |

With the seed on, the only miss is pure Laya on "make it fullscreen". Laya left `hyprctl dispatch fullscreen` unplaced, so the daemon abstains. The Grok graph and the keyword graph both act. False acts stay 0.

With the seed off, all three graphs share the same three false acts. They are not a placement bug:

- "pause netflix" launches the Netflix web app.
- "make it much louder" sets the volume to 70% instead of +50.
- "crank it up" sets +5 instead of raise.

Pure Laya is one phrase worse because fullscreen is still unplaced. The higher median is that walk spending time before it abstains.

## Second system

Phrases were written before the inventory and before the Laya build: `eval/second/phrases.jsonl`. The inventory is firefox, kitty, vscode, gimp, steam, vlc, and thunderbird. No web apps. Window commands are `hyprctl dispatch` (movefocus, killactive, fullscreen, togglefloating, focuswindow, closewindow) and workspaces 1–10. Volume is `wpctl`. Playback is `playerctl`, which the probe marks present. One action is `classify: true`: fullscreen. Everything else is a list the extractor would already have grouped.

Laya's only category question answered `window`. That matches the reading. 0 unplaced. Fallback did not run.

| user seed | focus | accuracy | false acts | median |
|---|---|---|---|---|
| yes | host | 15/15 | 0 | 10.3 ms |
| yes | Netflix window | 15/15 | 0 | 10.3 ms |
| no | host | 11/15 | 0 | 10.3 ms |
| no | Netflix window | 11/15 | 0 | 10.3 ms |

The four misses without the seed are "pause", "skip 30 seconds", "lock the screen", and "go to workspace 2". Each is a handoff in about 10 ms, so the model was not asked. The user-seed arms are what answer them. Generated phrases and the one correct category answer do not.

## What would have to be true for Laya to replace the seed

The category head abstains on window fullscreen and on two media keys, and on the Netflix fullscreen key it follows the encoder's display bucket rather than the playback reading. The word list it accepts is 5 phrases out of 29 candidates, and none of those phrases are the ones the seed is covering. Removing the seed produces false acts on the reference host set even when the tree is the keyword tree or the Grok tree. Laya does not yet structure a graph or a word list that can stand without that seed.
