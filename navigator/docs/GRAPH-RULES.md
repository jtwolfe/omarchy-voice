# Graph rulebook

You are given three inputs: a capability inventory that validates against `docs/INVENTORY.md`, this file, and `docs/graph.schema.json`. You write one navigation graph as JSON. You write nothing else. No markdown, no commentary, no second file.

You classify and group only where this file tells you to. You phrase questions by filling the templates below. You do not invent an action, an argv, a program, a flag, a path, a URL, a slot, a level, or a group. Every leaf names an `action_id` copied from `inventory.actions`. An id in `rejected` or in `capabilities` is not an action.

`choice` is how the graph selects. A choice picks a category, then an inventory entity: an application, a window, a media player, a menu command, a workspace, or any other list the extractor recorded. `score` is how the graph fills one continuous or ordinal amount on the entity that was selected. Yes/no questions are not nodes in this graph. They are used only by the builder harness in `docs/GRAPH-BUILD-EVAL.md`.

The reference graph is a function of the inventory under the strict rules in this file. The same inventory bytes produce the same reference graph bytes. A Laya harness may place `classify` actions differently. It may not break the structural rules. The validator modes are at the end of this file.

## Output file

UTF-8. LF line endings. One final newline. Two-space indent. No tab, no trailing space, no BOM. Object keys appear in the order named here. The document validates against `docs/graph.schema.json`. `version` is `2`.

Top-level key order: `version`, `rules_sha256`, `inventory_sha256`, `root`, `nodes`, `unplaced`.

`rules_sha256` is the lowercase hex SHA-256 of this file. `inventory_sha256` is the lowercase hex SHA-256 of the canonical inventory bytes. `root` is a node id, or `abstain` when no action is placed. `nodes` is an object whose keys are sorted by id, byte order. `unplaced` is an array sorted by `action_id`. It may be empty. Each entry has key order `action_id`, `reason`. `reason` is `depth`, `branch_limit`, or `unclassified`.

## Node types

`leaf`. Id is `leaf/` plus the action id. Key order: `type`, `action_id`. No question and no argv. The argv stays in the inventory.

`choice`. Two shapes.

- A list choice has key order `type`, `question`, `options`. Its options are inventory entities or child choices, plus `none`.
- A live choice has key order `type`, `question`, `options_from`, `bind_slot`, `target`, `none_target`. `options_from` is `open_windows` (bind slot `window`) or `mpris_players` (bind slot `player`). `none_target` is `abstain`. Every live candidate shares `target`. The daemon fills the candidates at traversal time. You do not write window titles, class lists, or player names into the file.

The id of either choice is `choice/` plus the first 16 lowercase hex digits of the SHA-256 of this payload: the ASCII word `choice`, a newline, then `options_from` and another newline when the node is live, then the sorted action ids in the subtree, one per line, no blank line at the end.

`score`. Key order: `type`, `question`, `slot`, `target`. `slot` is the action's score name. `target` is the leaf for that action. The id is `score/` plus the first 16 hex digits of the SHA-256 of `score`, a newline, the action id, a newline, and the slot name. Levels and buckets stay in the inventory. You do not copy them.

`abstain` is a sentinel. It is never a key in `nodes`.

The subtree of a node is the set of action ids reached through option targets and through `target`. `abstain` adds none. Each action id appears in at most one leaf.

## Questions

One ASCII sentence, at most 80 characters, ending in `?`. It contains the backtick-quoted field `` `transcript` ``. No program name, flag, argv token, path, or URL.

- List choice and live choice: `Which {topic} does `transcript` ask for?`
- Score: `How much {topic} does `transcript` ask for?`

`{topic}` is the group's `topic` for a category or entity choice, `area` for the root and for a chunk of groups, `window` for `open_windows`, `player` for `mpris_players`, and the score slot's `topic` for a score node.

## Options

Option key order: `label`, `description`, `target`.

The last option of every list choice is `none`. Its description is `none of these`. Its target is `abstain`. A choice has 2 to 8 options, so at most 7 options before `none`. Sibling descriptions are unique. Two options that would share a summary get different wording, and the validator rejects a repeated description.

Labels match `^[a-z0-9][a-z0-9-]{0,31}$`. They are taxonomy names or plain inventory labels. They are not generated ids.

- A category option's label is the taxonomy name for that group. The description is the group's `blurb`.
- When more than five groups are non-empty, small groups that do not fit on the root become extra options of the direct group that has room, preferring `workspaces`. Those options use the taxonomy names. The nearest taxonomy label on the path is the group.
- A slice of entities uses a semantic subgroup, not a letter range. Volume plains split into `output`, `devices`, and `input`. Display plains split into `capture`, `picture`, and `steps`. Media plains split into `transport` and `netflix`. Workspaces split into numeric spans `1-5` and `6-10`. The description names what is inside the subgroup. A letter span `{topic}-a-e` is only the fallback when a list has no semantic split. It is not the entity names joined by a hyphen.
- Applications that all fall into watch, chat, office, or tools use those subcategory names instead of a letter slice. Watch is video and music. Chat is messages. Office is documents and maps. Tools is system utilities.
- An entity option's label is the action's `label`, or a plain word when that label is an opaque hex id (`bluetooth`). An application label is the plain desktop name (`spotify`, not a file id and not a hash). If two siblings would share it, append `-2`, then `-3`, and so on, shortening the front so the label is at most 32 characters. The description is the action's `summary`.
- A choice with one real option is removed. The parent option targets that child. This keeps a wrapper from hashing to the same id as the node it wraps.

The validator rejects an opaque label. A label is opaque when it is `c` or `b` followed only by digits (`c1`, `b2`), a bare hex string of 6 or more characters, or a name plus a hyphen and a 4-character hex suffix. It also rejects a concatenated range such as `mute-raise`, `1password-nautilus`, or `5-minus-netflix-fullscreen`. A legal label is a category or subcategory name (`output`, `devices`, `transport`, `netflix`, `capture`, `brighter`, `dimmer`), a plain token, an inventory label, a `-2` collision suffix, a numeric workspace span (`1-5`, `6-10`), or a letter span `{topic}-a-e` used only as a fallback. Brightness nudge options are labeled `brighter` and `dimmer`.

### Taxonomy

Choice labels use this fixed map. Group ids in the inventory do not change.

| group id | choice label |
|---|---|
| `applications` | `apps` |
| `playback` | `media` |
| `window` | `windows` |
| `workspace` | `workspaces` |
| `session` | `system` |
| `volume` | `volume` |
| `display` | `display` |
| `network` | `network` |

## What is a list choice

An action with `list` set is an inventory entity. You place it, in `id` order, under the choice for its `group`. You do not move it to another group or rename it. List actions and classify actions in the same group share that group's choice.

Lists:

| `list` | Entities | Choice built from |
|---|---|---|
| `applications` | one action per accepted `omarchy launch` | those actions, label from the desktop name |
| `menu` | one action per accepted `omarchy` command in that group | those actions, label from the command's last token |
| `workspaces` | one action per workspace id | those actions, label from the workspace id |
| `windows` | focus and close templates | a live `open_windows` choice around those actions |
| `players` | seek, transport, and per-player volume templates | a live `mpris_players` choice when a template has `{player}`, otherwise the entity choice |

`classify: true` actions are the only ones you assign to a group. `list` and `classify` do not both hold.

## Tree

Depth counts nodes. The root is depth 1. A node at depth 5 is illegal. `abstain` does not add a node. Aim for 3 (category, entity, leaf). The hard maximum is 4, including a score node or one slice.

Sort placed actions by `id`. Partition by the group you assigned. Sort non-empty groups by group id. Call that count `G`.

Chunk means consecutive slices of 5 after the sort you were told to use. The last slice may be shorter.

A score node is inserted on the edge into a leaf when that action has a `score` object. The score node counts toward depth.

### Categories

- `G` is 1: that group's tree is the root. Room for the group subtree is 4.
- `G` is 2 to 5: the root is a choice with topic `area`. Its children are the group trees, in group-id order, labeled with the taxonomy names. Room for each group is 3.
- `G` is 6 or more: the root takes up to seven groups, in this order: `volume`, `display`, `playback`, `applications`, `window`, `workspace`, `session`, then `network`. Each direct group has room 3. `window` is one of those seven, labeled `windows`. `session` stays on the root, labeled `system`, so lock is still a first question. Groups past the seventh are options inside the direct group that has spare slots, preferring `system`. Their room is 2. Do not drop a later group only because it was past the 25th. Do not label that host `c1` or with joined entity names.

### Inside one group

List actions and classify actions share the group choice. The group choice topic is the taxonomy label. Scored actions are options of that choice and target the score node, so the score and the leaf still fit under a direct group.

List actions, sorted by `id`:

- 1 action, and its template has neither `{window}` nor `{player}`: the child is the score node or the leaf.
- 1 action, and its template has `{window}` or `{player}`: the child is one live choice. Its `target` is the score node or the leaf.
- 2 to 5 actions: one entity choice. When every action in it uses the same placeholder, one live choice is the parent of that entity choice, and each option targets the score node or the leaf. Otherwise an option whose template has `{window}` or `{player}` targets its own live choice, and that live choice targets the score node or the leaf. An option with neither placeholder targets the score node or the leaf directly.
- 6 or more, and room allows a slice: a semantic subgroup when the topic has one, otherwise slices of 5 labeled `{topic}-a-e`, and then slices of those slices while the depth budget allows. Do not stop at 25. A slice is not labeled with joined entity names and not `b1`. Applications use `watch`, `chat`, `office`, `graphics`, `tools`, `dev`, and `games` from the action `category` when every action fits one of those buckets, and each bucket description lists the application names. A category with more apps than one choice can hold is one `installed_apps` catalog node, not a letter span and not a drop. Windows use `close`, `focus`, `float`, `fullscreen`, and `move`.
- Room does not allow another slice: one entity choice of the first 5, with the same live-choice rule. The rest are `unplaced` with reason `branch_limit` or `depth`. The builder prints each remaining drop on stderr. It does not hide it.

A live `open_windows` choice is omitted when no template in the group contains `{window}`. A live `mpris_players` choice is omitted when none contains `{player}`. A live node uses one depth level. If adding it would pass depth 4, omit it and `unplaced` those templated actions with reason `depth`. The daemon then has no legal argv for them.

Classify actions use the keyword table below for the reference graph. Sort them by `id`, not by a score. They share the group choice with list actions and use the same slice rules.

### Keyword table

Use this only for `classify: true` actions, and only when building the reference graph. First matching row wins. Match whole tokens and route prefixes, not substrings. `play` does not match inside `display`. `lock` and text size do not land in playback. A screen recording stays on display even when the summary mentions audio.

| If the route or a whole token matches | Group |
|---|---|
| `omarchy launch` | `applications` |
| token `lock`, `systemctl`, or `loginctl` | `session` |
| `screenrecord`, `screenshot`, `text-size`, `font`, `brightness`, `zoom`, `fullscreen`, `dpms`, `capture`, or the phrases `text size`, `font size`, `screen recording` | `display` |
| program `playerctl`, or token `wtype`, `ydotool`, `dotool`, or an `xf86` key | `playback` |
| program `wpctl` or `pactl`, or token `volume` or `audio` | `volume` |
| whole token `play`, `pause`, `play-pause`, `seek`, or `position` | `playback` |
| token `workspace` | `workspace` |
| `hyprctl dispatch` of `fullscreen`, `togglefloating`, `movefocus`, `movewindow`, `movetoworkspace`, `movetoworkspacesilent`, `focuswindow`, `closewindow`, or `killactive` | `window` |
| token `omarchy-window`, `focuswindow`, or `killactive` | `window` |
| token `nmcli`, `bluetooth`, or `bluetoothctl` | `network` |

No row matches: `unplaced` with reason `unclassified`. You do not invent a ninth group.

## Negative path

Every list choice ends with `none` → `abstain`. Every live choice has `none_target` `abstain`. That is the negative path. Low confidence is not an edge. The daemon hands off. You do not add a node for it.

There is no edge to a sibling or a parent.

## What you do not add

- An argv, a template, a level, a bucket, or a summary that is not copied as a description.
- A yes/no node. Selection among entities is a choice. An amount is a score.
- A choice of one entity wrapped in another choice of that same entity.
- Window titles or a baked list of open windows or running players.
- Text from `rejected` or `capabilities`.

## Worked shape

Two list actions in `applications`, ids `applications.omarchy.launch.browser` and `applications.omarchy.launch.terminal`, labels `browser` and `terminal`, and no other groups. `G` is 1. The root is a choice, topic `apps`, options `browser`, `terminal`, `none`. Each of the first two targets its leaf. There is no score node and no yes/no node.

Hashes in a real file are computed. The strict validator rebuilds this tree and rejects any difference.

Traversal examples, with question type and argv, are in `docs/LAYA-TRAVERSAL.md`.

## Choice, not a yes/no node

Measured on the target host (4 cores, no GPU, classic english, `laya-onnx` 0.1.0): a `noul` call is about 395 ms at p50, a choice of 2 options about 209 ms, a choice of 5 about 300 ms, a choice of 6 about 321 ms, and a score about 275 ms. A 4-hop walk is about 1.3 s. Three intra-op threads are slightly faster than four, so the daemon default is 3. One engine stays loaded.

Where this graph can ask a question, the question is a `choice` or a `score`. Do not add a yes/no node for a two-way split: a 2-option `choice` is the faster call, and it is the call the daemon already makes. The shared-branch question in `docs/GRAPH-BUILD-EVAL.md` stays a `noul`. That question is a boolean membership test with the crate's default wording, it is not a navigation node, and it is not on the voice path.

## Validator

Two modes. Both start by checking `docs/graph.schema.json`.

Strict mode rebuilds the reference tree from the inventory by this file: list actions stay in their group, classify actions use the keyword table, order is `id`, chunks are slices of 5, score nodes sit on actions that have a score, live choices sit only on `{window}` and `{player}` templates. Ids, questions, labels, placement, and hashes must match. This is the mode for the Grok reference graph.

Structural mode is the mode for a graph built by the Laya harness. It checks all of the following and does not require the keyword table:

- Every action is one leaf or one `unplaced` entry.
- A `list` action's leaf sits under its inventory `group`. A `classify` action may sit under any group in the group table.
- A score node exists exactly where the action has a `score` object, its `slot` equals that object's `name`, and its target is that leaf.
- A list choice has 2 to 8 options, the last is `none` → `abstain`, sibling descriptions differ, and entity labels are the inventory `label` values plus the collision suffix in this file. Brightness nudges use `brighter` and `dimmer`.
- `options_from` is only `open_windows`, `mpris_players`, or `installed_apps`. `open_windows` and `mpris_players` sit only on a path whose templates contain the matching placeholder. `installed_apps` lists application action ids in `catalog` and has no `target`.
- Depth is at most 4. The graph is a tree. No argv string appears anywhere in it.
- No choice label is opaque (`c1`, `b2`, a bare hex id, or a 4-hex suffix) or a concatenated range (`mute-raise`, `1password-nautilus`). Entity labels are the inventory labels, plus `-2`, `-3`, when siblings collide. Letter slices use `{topic}-a-e`.
- Node ids are the hashes defined above for the tree that was actually written.

A graph that fails its mode is not loaded and is not a result in the evaluation.

## Automatic builder

The running navigator does not keep this keyword table, the hand-written word list, the Netflix key table, or the seek constants as its only source. `docs/AUTO-BUILD.md` is the pipeline that replaces them with generated data: a deterministic extract, the Laya harness in `docs/GRAPH-BUILD-EVAL.md`, structural validation, and an external fallback that is off unless configured. Strict mode, as defined in this file, stays the comparison target and the seed graph when Laya and the fallback both fail. A graph that fails its mode is still not loaded.
