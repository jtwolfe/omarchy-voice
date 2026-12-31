# Automatic builder

The navigator runs on any Omarchy system, with any set of installed apps. Nothing in the graph or the fast word list is hard-coded to one machine or one application. The flow is install, then one configure, then go. After that, a change to the installed apps, the Omarchy version, or the Hyprland config rebuilds the inventory, the word list, and the graph.

Laya structures both the fast word list and the navigation graph. An external model or agent is the fallback when Laya fails or the validator rejects its output. That fallback is off unless the config names it, and the builder makes no network call by default.

The deterministic pieces stay. The extractor in `docs/INVENTORY.md` is the only writer of argv. The validator in `docs/GRAPH-RULES.md` is the only acceptance test. Laya and the external model choose among actions the extractor already recorded. They do not invent an argv, a program, or a slot.

## Pipeline

Each build runs these steps in order. A later step does not start when an earlier step has failed, except the fallback step, which exists for that failure.

1. **Extract.** `navigator-extract` reads `.desktop` files, xdg defaults, `hyprctl`, and Omarchy's command list. It writes one inventory. App names, generic names, keywords, and command summaries become phrase candidates with provenance `generated`. Freedesktop `Categories` set `category`. Web-app desktop entries contribute a key map keyed by window class (see below). The raw `Exec` line is never an action.

2. **Laya graph.** The harness in `docs/GRAPH-BUILD-EVAL.md` walks the inventory. List actions keep their inventory group. Each `classify: true` action gets the three harness questions, in order: the category `choice`, the salience `score`, and, once every classify action has both, the shared-branch `noul`. The harness owns ids, chunking, the `none` option, score nodes, and depth. Laya only answers those questions.

3. **Laya word list.** From the same inventory, the builder proposes trigger phrases and asks Laya which of them name which action. Number and ordinal binding stays the deterministic parser. The section below is the whole procedure.

4. **Validate.** The graph must pass structural validation. A graph whose `rules_sha256` and placement match the strict reference also passes strict validation. A word-list entry that fails the checks below is dropped, not written. A graph that fails is not loaded.

5. **Fallback.** When step 2 or step 4 fails, and only when a fallback is configured, the external interface is called once. Its graph must pass the same validator. When the fallback is off, or its graph also fails, the builder keeps the last good graph and the last good word list. On the first configure, when there is no last good graph, the deterministic reference builder (`navigator-graph build`, strict mode) writes the graph. That reference is the encoded rulebook. It is a seed, not a per-app special case.

6. **Swap.** The new inventory, word list, and graph are written to temporary files in the same directory, then renamed over the live files. A crash during the write leaves the previous files in place. The daemon is restarted only after the rename succeeds. A failed rebuild does not restart it and does not delete the last good files.

The same inventory bytes, the same checkpoint, and the same question sequence produce the same Laya graph and the same Laya word list. The fallback is not called on a run that already validated.

## Word list

The fast word list is data, loaded with the inventory. The daemon matches it before it asks Laya to walk the graph. A phrase the list names is not a hint the traversal model may override.

Each entry is one object:

| Field | Meaning |
|---|---|
| `phrase` | The spoken words, already lowercased, with the stopwords of `phrase_items` removed |
| `action_id` | An id that exists in the inventory |
| `kind` | `trigger`, `keyword`, or `number` |
| `provenance` | `laya`, `external`, `generated`, or `user` |

`trigger` is a phrase that names one action: "open obsidian", "focus left", "close". `keyword` is a single word that selects a path when the transcript contains it and no longer trigger wins: "browser", "terminal", "files". `number` records that the action's amount or workspace comes from the spoken integer or ordinal. The parser for digits and for `first` through `tenth` stays in code. The entry only says which action consumes that number. "a second" stays a duration of one second, not workspace 2, because the parser already requires the neighbor `workspace`.

Provenance is required. The matcher does not treat the four sources as equal.

1. Candidates are produced by the extractor from `Name`, `GenericName`, `Keywords`, the role words `browser`, `terminal`, `files`, and `text editor`, and from command summaries and examples. Their provenance is `generated`.
2. For each candidate the builder asks one `noul`: "Does `phrase` name `item`?" State is `{"phrase": "<phrase>", "item": "<action id>", "summary": "<summary>"}`. The wording defaults are the crate defaults. `taken` is yes only when `abstention` is `passed` and `value()` is true. A yes rewrites that entry's provenance to `laya`. A no, or a failed gate, drops the candidate. The bucket is `noul:2`, threshold 0.80, the same gate as the shared-branch question.
3. An external fallback that is configured may return extra entries. They are stored with provenance `external` only when the `action_id` exists and the phrase is not empty. They pass the same collision rule.
4. The shipped seed is provenance `user`. It is the hand-written routes that already name volume, brightness, playback, lock, and workspace numbers. It is a fallback. It is not extended with new per-app lines.

Collision rule, applied at build time and again at match time. Among entries whose words all occur in the transcript, the longest phrase wins. A tie of equal length prefers `user`, then `laya`, then `external`, then `generated`. Two entries of the same length and the same provenance that name different actions match nothing: the walk continues, and the traversal model may be asked. A `user` entry and a `laya` entry that name different actions for the same phrase keep the `user` entry. That is how the seed prevents a false act while Laya is learning the list. A `laya` entry that names the same action as the seed is kept, and the seed is not required for that phrase.

The seed may remain in the repository. It is marked `user` in `navigator-daemon/data/seed-phrases.json` and in the route module that loads it. New phrases are not added there by hand. A later builder replaces `laya` and `generated` entries freely. It replaces a `user` entry only when an accepted `laya` or `external` entry names the same action for the same phrase.

## External fallback

The fallback is a pluggable command or an HTTP endpoint. Both are empty in a new config. Empty means the step does not run and no socket is opened.

```json
"fallback": {
  "command": "",
  "url": "",
  "timeout_ms": 60000
}
```

`command` is an argv array, or a single string split on spaces with no shell. The builder writes the inventory JSON to the command's standard input. The first argument after the command is the absolute path of `docs/GRAPH-RULES.md` as shipped beside the binary's data, or the path recorded in the config when the operator overrides it. The command writes a graph JSON document to standard output and exits 0. Any other exit, a timeout, or a document that fails the validator is a failed fallback. The builder does not retry.

`url` is an OpenAI-compatible `POST` to `/v1/chat/completions`. The request body is one user message containing the inventory JSON and the rulebook text, and it asks for a graph JSON document and nothing else. The builder reads the assistant message and parses one JSON object. A non-2xx response, a timeout, or a document that fails the validator is a failed fallback. `omarchy-voice`'s Claude planner can sit behind this URL, or behind `command`, without this repository linking to it.

When both `command` and `url` are set, `command` runs and `url` is not called. When the command fails, `url` is still not called. One configured interface, one attempt.

No API key is read, and no DNS lookup is made, unless `url` is non-empty. Tests point `command` at a local program.

## `navigator setup`

`navigator setup` is the one-shot configure. It is safe to run again. A second run rebuilds and swaps only when the new files validate.

It probes, then extracts, then builds, then validates, then writes.

The probe checks the tools the extractor and the daemon can use. For each tool it prints one line: present or missing, and `required` or `recommended`. `playerctl` is recommended. Its absence does not fail setup. Precise seek stays a capability until `playerctl` is installed, and the next rebuild picks it up. `gtk-launch`, `hyprctl`, and `xdg-settings` are required for the app and window actions. A missing required tool is reported and setup continues with the actions that do not need it. Setup does not install packages.

It writes, under the XDG paths already used by the daemon:

| File | Path |
|---|---|
| Config | `$XDG_CONFIG_HOME/omarchy-voice-navigator/config.json` |
| Inventory | `$XDG_DATA_HOME/omarchy-voice-navigator/inventory.json` |
| Graph | `$XDG_DATA_HOME/omarchy-voice-navigator/graph.json` |
| Word list | `$XDG_DATA_HOME/omarchy-voice-navigator/words.json` |
| Key maps | `$XDG_DATA_HOME/omarchy-voice-navigator/key-maps.json` |

`XDG_CONFIG_HOME` defaults to `~/.config`. `XDG_DATA_HOME` defaults to `~/.local/share`. The config records those paths, the checkpoint (`english` unless the operator passed another), and the fallback block with empty `command` and `url`. It does not record a secret.

The report on stdout is the probe lines, the count of actions placed and unplaced, the validator mode that passed, whether the graph came from Laya, the external fallback, or the reference seed, and the recommendation lines the extractor already prints.

## Automatic rebuild

A rebuild runs the same pipeline as setup, against the installed system, without prompting. It is debounced. Events that arrive within 5 seconds of each other become one rebuild. A rebuild that is still running ignores further events until it finishes, then runs once more if any event was ignored.

Watched paths:

- `$XDG_DATA_HOME/applications` and each `applications` directory in `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`)
- the Omarchy version file, `/usr/share/omarchy/version` when it exists, otherwise the mtime of the `omarchy` binary on `PATH`
- the Hyprland config, `$XDG_CONFIG_HOME/hypr/hyprland.conf`

The default watcher is a systemd user path unit, `systemd/user/omarchy-voice-navigator-rebuild.path`, which starts `omarchy-voice-navigator-rebuild.service`. The service runs `navigator setup --rebuild`. `--rebuild` does not rewrite the fallback block or the checkpoint if the config already exists. It only swaps the inventory, the graph, the word list, and the key maps.

An inotify loop, `navigator watch`, is the alternative when user systemd is not running. It watches the same paths, with the same 5 second debounce, and runs the same rebuild. Setup prints the path unit as the one to enable, and prints the watch command as the alternative.

A pacman hook is optional. `install/pacman/omarchy-voice-navigator.hook` runs the same rebuild as the user who owns the navigator config, after a transaction that changes `hyprland`, `omarchy`, or a package that ships desktop files. The hook is not installed by setup. The install doc shows the one copy into `/etc/pacman.d/hooks/`.

Failure keeps the last good files. The service exits 0 after a kept graph so systemd does not restart the daemon in a loop. It exits non-zero only when the first configure has no graph to keep. The swap is `rename` of `graph.json.part` onto `graph.json`, and the same for the inventory, the word list, and the key maps. The daemon process is restarted with `systemctl --user try-restart omarchy-voice-navigator.service` only after every rename has succeeded. If the daemon is not running, the files are still swapped and the next start loads them.

## Hard-coded data moves out of code

These four are seeds today. The builder's job is to stop needing them.

**Key maps.** Focused-window keys are a list of maps, keyed by window class, not a Netflix table in Rust. Each map has `class`, `title` substrings, `seconds_per_press`, `max_presses`, and the key for each effect the daemon already knows (`seek_forward`, `seek_back`, `play_pause`, `mute`, `fullscreen`). Discovery reads web-app `.desktop` entries: `StartupWMClass` when set, otherwise the desktop-file id, plus `Name`. The shipped defaults live in `navigator-daemon/data/key-maps.json` with provenance `user`. Netflix is one row of that file: class `netflix`, 10 seconds per press, at most 12 presses, the keys the daemon already sends. A discovered web app that names the same class replaces nothing in the `user` row. It adds a row with provenance `generated` only for a class the file does not already contain. The config fields `netflix_class` and `seek_seconds_per_press` remain as a user override and apply to the matching class. Code reads the file. It does not contain the class name `netflix` except in tests that load the seed file.

**Taxonomy.** An action with `category` set from freedesktop `Categories` uses that category. An action with no category is classified by the Laya category `choice`. The name and argv lists in the reference builder (`netflix`, `spotify`, and the rest) stay inside strict mode, because strict mode re-derives the reference tree from the keyword table. They are not consulted when a Laya graph or a fallback graph is loaded.

**Word list.** The hand-written routes move to the `user` seed file described above. The match code loads that file. It does not grow a new phrase arm.

**Seek constants.** `seconds_per_press` and `max_presses` live on the key map. The config defaults of 10 and 12 are the override when a map omits them, and they are the values in the Netflix seed row. They are not a second table in the focus module.

## Metrics

Every comparison of a Laya graph with a Grok reference graph reports the six metrics in `docs/GRAPH-BUILD-EVAL.md`: leaf placement agreement, tree edit distance, path agreement, traversal accuracy, abstain rate, and validator pass rate. The reference host reference is `eval/reference/reference_host.graph.json`, built under `docs/GRAPH-RULES.md` in strict mode from `navigator-graph/tests/fixtures/reference_host.json`. The harness graph for that fixture is `eval/reference/reference_host.laya.json`, and the metric record is `eval/reference/reference_host.results.json`.

A live eval of the daemon still uses the graph the daemon loaded. The accuracy of that eval, and its false-act count, are reported beside the six metrics. A Laya graph that fails validation is not what the daemon loaded. The seed word list remains in front of any `laya` phrase that would name a different action, so a rebuild cannot turn a phrase the seed already routes into a false act.

## What this file does not do

It does not change the socket protocol, the vet, or the voice hook. It does not add a network call to the voice path. The fallback runs at build time only. It does not vendor an external model. It does not install packages.
