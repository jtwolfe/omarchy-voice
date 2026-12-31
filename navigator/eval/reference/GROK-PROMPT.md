# Prompt for the independent reference host graph

You are given `navigator-graph/tests/fixtures/reference_host.json` and `docs/GRAPH-RULES.md`. Write one navigation graph. Do not run `build_reference`. Do not call `keyword_group` or any other keyword-table function. The keyword table in the rulebook is the encoder's procedure. It is not an input to this classification.

List actions stay in the inventory `group`. The rulebook forbids moving them. Their slices, live choices, score nodes, labels, and hashes follow the mechanical rules in GRAPH-RULES: depth at most 4, slices of 5, taxonomy labels, `{window}` and `{player}` live choices, and the hash formulas in that file.

Classify actions are the only ones you assign. Read `summary` and `argv`. Pick one of the eight groups. Record the reason in a sentence. An action the rules cannot place is unplaced with reason `unclassified`.

The file `eval/reference/reference_host.grok.assignments.json` is that assignment. `navigator-graph assign` only hashes and chunks a tree whose groups were already chosen. It does not consult the keyword table.

## Assignments

| action | group | reason |
|---|---|---|
| `display.hyprctl.dispatch.fullscreen` | `window` | `hyprctl dispatch fullscreen` changes the focused window. The summary says so. |
| `display.wtype.k.f` | `playback` | `wtype -k f` is a Netflix player key, with play, seek, and mute. The word "fullscreen" in the summary does not make it a display setting. |
| `playback.wtype.k.left` | `playback` | Seek back on Netflix. |
| `playback.wtype.k.m` | `playback` | Mute the Netflix player, not the system mixer. |
| `playback.wtype.k.right` | `playback` | Seek forward on Netflix. |
| `playback.wtype.k.space` | `playback` | Play or pause Netflix. |
| `playback.wtype.k.xf86audionext` | `playback` | Next track. |
| `playback.wtype.k.xf86audioplay` | `playback` | Play or pause. |
| `playback.wtype.k.xf86audioprev` | `playback` | Previous track. |
| `playback.wtype.k.xf86audiostop` | `playback` | Stop playback. |
| `window.hyprctl.dispatch.killactive` | `window` | Close the focused window. |

No classify action was left unassigned.
