# Capability inventory

The inventory is the list of argv arrays this machine can run, plus the candidates the extractor dropped. The graph may name an id from `actions`. It may not name an id from `rejected`, and it may not invent an id.

The extractor is deterministic. The same files, the same command output, and the same `vet` produce the same bytes. No model is involved.

## File

Path: `$XDG_DATA_HOME/omarchy-voice-navigator/inventory.json`, or `~/.local/share/omarchy-voice-navigator/inventory.json` when `XDG_DATA_HOME` is unset.

Encoding: UTF-8, LF line endings, a final newline, two-space indent. Object keys appear in the order given in the schema below. `groups`, `score_slots`, and `actions` are sorted by `id` or `name` ascending, byte order. `capabilities` is sorted by `source`, then `effect`. `probes` is sorted by `tool`. `rejected` is sorted by `source`, then `reason`, then `detail`.

## Tools

Nothing in this repository installs a package. The extractor probes the tools below and records each one in `probes`. A missing tool is omitted from the action list, and its `detail` is printed on stderr after the inventory is written. The navigator still routes without that tool.

Required to run, and not optional packages: the navigator binaries, a local Laya ONNX tree (`docs/MODEL-PROVISIONING.md`), and `omarchy_voice_vet.py`. The extractor and the daemon locate that module. They do not install it. Set `OMARCHY_VOICE_VET_MODULE` only to override the search.

| tool | requirement | What it adds when present |
|---|---|---|
| `playerctl` | recommended | Precise play, pause, seek, and position for any MPRIS player. Missing detail is `recommended: playerctl — enables precise seek and media control for any player` |
| `omarchy-window` | optional | Focus and close a window by class. Omarchy 4.5 does not ship it. Without it those templates are omitted |
| `wpctl` | optional | Volume raise, lower, mute, and set when the matching `omarchy audio` argv was not accepted |
| `wtype` | optional | Focused-window keys. Preferred key tool for Netflix controls and the media-key fallback |
| `ydotool` | optional | Key injection when `wtype` is absent |
| `dotool` | optional | Key injection when `wtype` and `ydotool` are absent |
| `brightnessctl` | optional | Brightness up, down, and set |

`omarchy` and `hyprctl` are sources when they are on `PATH`. Their absence omits those actions. It does not cause an install.

## Sources

The extractor reads only the sources in this section, plus the tool probes above.

### Desktop applications

Directories, in order, de-duplicated by desktop-file id (the basename):

- `$XDG_DATA_HOME/applications` when `XDG_DATA_HOME` is set, otherwise `~/.local/share/applications`
- each entry of `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`) plus `/applications`

A file is a candidate when `Type` is `Application`. `Hidden` and `NoDisplay` entries are `rejected` (`hidden`, `nodisplay`). A `TryExec` that is not installed is `tryexec-missing`. URL handlers (`URLHandler`, an id ending in `-url-handler`), helper entries (`gcr-*`, `fcitx5-*`, `xsltfilter`, `startcenter`), a client or server companion of another desktop (`footclient.desktop` and `foot-server.desktop` when `foot.desktop` is present; the rule is the id stem plus `-client`, `-server`, `_client`, `_server`, `client`, or `server`, and only when a non-companion desktop has that base), and an `Exec` whose first program is `sudo` or `pkexec` are `rejected` (`url-handler`, `helper`, `privileged`). Anything that is not `Type=Application` is `not-application`. The `Exec` key is parsed only to apply those checks. It is never launched, and it is never passed to a shell. The companion rule is generic. It does not name foot.

The launch candidate is `["omarchy", "launch", <token>]` when `vet` accepts it. `<token>` is the desktop-file id with a trailing `.desktop` removed, lowercased. Otherwise the action is `["gtk-launch", <file name>]` with `"table": "navigator"`. The choice label is the desktop `Name`, sanitized. `GenericName`, `Keywords`, and a single role from `Categories` or the xdg default browser and terminal (`browser`, `terminal`, `files`, `text editor`) become `phrases` with `"generated": true`. `Categories` sets `category` to `watch`, `chat`, `office`, `graphics`, `tools`, `dev`, or `games`.

`[Desktop Action ...]` groups are not launched. An empty `Exec` is `no-allowlisted-argv`. Any other `Exec` is `raw-exec`.

A web app in the user desktop directory is a second candidate. The file is a web app when `Exec` contains `http://`, `https://`, or `--app`, or when the name or id contains `netflix`. Its argv is that `Exec` array, 1 to 8 tokens. It is stored with `"table": "navigator"` and is not sent to `vet`. That is how `chromium --app=https://www.netflix.com` is kept without adding chromium to the allowlist. An `Exec` outside 1 to 8 tokens is `rejected` with reason `no-allowlisted-argv`. System desktop directories are not scanned for web apps.

When that `Exec` program is `omarchy-launch-webapp` or `omarchy-launch-or-focus-webapp` and a later token is an `http://` or `https://` URL, the extractor keeps that one argv. It does not also emit `gtk-launch` or `omarchy launch` for the same file. The desktop `Name`, `GenericName`, and `Keywords` become phrases on the web-app action. A second file with the same argv adds its phrases to that action.

`browser` and `terminal` are bare phrases on one desktop. The browser token is `xdg-settings get default-web-browser`. The terminal token is the first of `omarchy-default-terminal` with no arguments, `$TERMINAL` when that value is not `xdg-terminal-exec`, and the first entry of an `xdg-terminals.list` (`$XDG_CONFIG_HOME`, then `$XDG_CONFIG_DIRS`, then `/usr/share/xdg-terminal-exec/*.list`). A `:suffix` on a list entry is removed. The token is compared by basename, so `/usr/bin/foot` is `foot` and matches `foot.desktop`, not `foot-server.desktop`. It resolves to a scanned desktop id by that stem, then by the Omarchy short names `foot`, `alacritty`, `ghostty`, `kitty`, `chromium`, `chrome`, `brave`, `edge`, `firefox`, and `zen`, then by `Exec` basename. When several desktops share that basename, the one whose file stem equals the token wins. The bare phrase stays on that desktop and is removed from the others. Phrases filled later, including a two-word summary such as `Default terminal`, cannot put the bare word back on a different command: the role is locked after phrase fill. A multi-word phrase such as `web browser` stays. When the token does not resolve and several desktops carry the bare phrase, the lexicographically smallest argv keeps it. `launch the terminal` therefore resolves to the default terminal.

`[Desktop Action ...]` groups in the same file are the same kind of candidate. Their `Exec` becomes an action only when that argv, or an `omarchy launch` argv derived as above, passes `vet`.

### Omarchy commands

Run `omarchy commands --all --json` with an empty environment overlay (no shell). Omarchy 4.5 returns `{"ok": true, "commands": [ ... ]}`. An older install returns a bare array. The extractor accepts both. A row with `hidden` or `requires_sudo` true is `rejected` with reason `vet` and detail `hidden or sudo: <route>`.

Argv comes from concrete `examples` first. An example token that contains `<`, `[`, `|`, `$`, `"`, `'`, or `\` is skipped. When `args` is missing or empty, the bare `route` is one argv. The older `name` plus `args` form is still read when no `route` is present. Each candidate is kept only when `vet` returns no reason. A command object that does not yield a concrete argv is `rejected` with reason `no-argv`. If the document is neither a bare array nor an object with a `commands` array, extraction stops and does not write a file.

Help text is the description field on that object when it is a string. The extractor does not run the command to obtain help. The description is stored as `summary` after trimming whitespace and cutting to 120 characters on a UTF-8 boundary.

The same pass records `omarchy-window` focus and close templates when `omarchy-window` is on `PATH`. Those templates are the two actions in the window group. When the program is absent the templates are omitted and the probe detail says what they would have added. `omarchy-window list` is a read the daemon performs. It is not an action.

### Hyprland

Dispatchers. The candidate set is the dispatcher table `vet` already allows (`workspace`, `killactive`, `fullscreen`, `togglefloating`, `focuswindow`, `movetoworkspace`, `movetoworkspacesilent`, `movefocus`, `cyclenext`, `togglesplit`, `pin`, `centerwindow`, `focusmonitor`, `dpms`) plus the one `hyprctl eval` zoom shape `vet` allows. The extractor does not parse human-readable `hyprctl` help and does not add a dispatcher from memory. `workspace` actions are `list: workspaces`. `killactive` and `fullscreen` stay vet-checked and are grouped under windows. The argument-bearing window commands are fixed argv on the navigator table, because the bare dispatcher has too few arguments for vet: `movefocus` `l`/`r`/`u`/`d`, `movewindow` `l`/`r`, `togglefloating`, `movetoworkspace {workspace}`, `movetoworkspacesilent {workspace}`, `focuswindow class:{window}`, and `closewindow class:{window}`. Their summaries generate `phrases` (`close`, `fullscreen`, `float`, `focus left`, `move`, `send`, `switch`, `focus`). `{workspace}` is the spoken workspace number. `{window}` is an open window class, and the daemon hands off when that class is not open.

Dispatch dialect. Before those argv are written, the extractor probes Hyprland. `hyprctl version -j` and a `*.lua` file under `$XDG_CONFIG_HOME/hypr` (or `~/.config/hypr`) are signals. The confirming self-test is `hyprctl dispatch hl.dsp.no_op()`, the dispatcher the Hyprland wiki documents as doing nothing. Exit 0 selects Lua. A non-zero exit together with a successful `hyprctl version -j` selects the classic `hyprctl dispatch <dispatcher> <arg>` spelling. A Lua config whose self-test fails falls back to classic, and the capability detail says so. Version number alone does not select Lua. A fixture names the dialect in `dispatch-dialect` (`classic` or `lua`) and does not run `hyprctl`. The choice is a capability with `source` `hyprland`, `effect` `dispatch-dialect`, and `detail` the probe result.

Lua argv is one expression, `["hyprctl", "dispatch", "<hl.dsp...()>"]`, stored with `"table": "navigator"`, because the classic vet allowlist does not list those strings. The expression names are the Hyprland 0.56 bindings in `LuaBindingsDispatchers.cpp` and `configuring/core/dispatchers.md`: `workspace` is `hl.dsp.focus({ workspace })`, `movetoworkspace` is `hl.dsp.window.move({ workspace })`, `movetoworkspacesilent` is that call with `follow = false`, `killactive` is `hl.dsp.window.close()` (graceful; `kill()` is SIGKILL), `closewindow` is `hl.dsp.window.close({ window })`, `togglefloating` is `hl.dsp.window.float()`, `fullscreen` is `hl.dsp.window.fullscreen()`, `movefocus` is `hl.dsp.focus({ direction })`, `movewindow` is `hl.dsp.window.move({ direction })`, and `focuswindow` is `hl.dsp.focus({ window })`. Directions are `left`, `right`, `up`, and `down`. `togglesplit` and bare `focusmonitor` have no same-meaning form, so a Lua inventory omits them and records `rejected` reason `unmapped`. Classic argv stays vet-checked. The keyword table reads the dispatcher verb from either spelling.

Workspaces. Run `hyprctl workspaces -j`. Emit the dialect's `workspace` argv for each numeric id from 1 to 10, and for each workspace name in that JSON that matches `^[A-Za-z0-9][A-Za-z0-9_.-]*$`. Deduplicate by argv. Names that fail the pattern are `rejected` with reason `vet`.

Binds. Run `hyprctl binds -j`. A bind becomes an action only when its dispatcher and arguments are already one of the argv arrays above. The key combination is stored on that action as `origin` (`"hyprland-bind"`) and is not a spoken phrase. A bind whose dispatcher `vet` refuses is `rejected` with reason `vet`. This includes key-injection dispatchers.

### Open windows

Open windows are not written into the inventory. They change while the graph is sitting on disk, and a window title is set by the program in that window. The inventory holds two templated actions:

| id suffix | argv template | slot |
|---|---|---|
| `omarchy-window.focus` | `["omarchy-window", "focus", "{window}"]` | `window`, grammar `window_class` |
| `omarchy-window.close` | `["omarchy-window", "close", "{window}"]` | `window`, grammar `window_class` |

The daemon fills `{window}` at traversal time from `omarchy-window list`, using the class token, never the title. The parse rules are the ones in `omarchy-voice-plan`: a line must start with an address, a class, and a workspace; a continuation line is dropped; the title is not copied into a prompt.

### Media, volume, and display

Candidates, kept when `vet` accepts them. A `{name}` item is a hole. The extractor asks `vet` with a sample token from the score slot's `min` (for example `10+`, `10-`, `10`, `40%`, `5%+`, `+5`, `0.05+`) and stores the template only when that sample returns no reason.

System volume, through `omarchy`:

- `["omarchy", "audio", "output", "volume", "raise"]` — one step louder. No score.
- `["omarchy", "audio", "output", "volume", "lower"]` — one step quieter. No score.
- `["omarchy", "audio", "output", "volume", "mute-toggle"]`
- `["omarchy", "audio", "output", "volume", "{level}"]` with score `volume_absolute`, `volume_nudge_up`, or `volume_nudge_down`. These are three actions. The placeholder is the same spelling. The id pieces differ because the score name is appended (see Action ids).

`playerctl` is optional and recommended. When it is on `PATH`, playback transport is `play`, `pause`, `play-pause`, `stop`, `next`, `previous`, with no score, and seek uses `playerctl position`. When it is absent, those templates are omitted. Transport falls back to the media keys in Application shortcuts, and the probe detail is `recommended: playerctl — enables precise seek and media control for any player`. The extractor does not install it.

Seek and jump, through `playerctl position`, only when `playerctl` is present. The value is one token. A trailing `+` seeks forward, a trailing `-` seeks backward, and no sign sets an absolute position in seconds. `playerctl position` with no value is a query and is `rejected` with reason `query`.

- `["playerctl", "position", "{seconds}+"]` score `seek_forward`
- `["playerctl", "position", "{seconds}-"]` score `seek_back`
- `["playerctl", "position", "{seconds}"]` score `seek_absolute`

When `playerctl -l` prints a name that matches `^[A-Za-z0-9][A-Za-z0-9_.-]*$`, the extractor also stores the same three templates with `["playerctl", "-p", "{player}", "position", ...]` and a slot `player` of grammar `player_name`. It stores one template, not one copy per name. Names that fail the pattern are skipped. The same pass stores `["playerctl", "-p", "{player}", "volume", "{level}+"]` with score `player_volume_nudge_up` when `vet` accepts the sample `0.05+`.

`mpv` is not on the allowlist. A native mpv IPC command (`seek`, `set_property speed`) is a capability, not an action. When `playerctl -l` includes a name beginning with `mpv` that matches the pattern above, the runnable form is the `playerctl -p` template. The capability's `action_id` points at that template.

Playback speed is not a `playerctl` verb the allowlist accepts. The extractor records a capability with score `playback_speed` and does not emit an argv. That score becomes an action only after `vet` accepts a shape for it.

Brightness:

- `["brightnessctl", "set", "5%+"]` and `["brightnessctl", "set", "5%-"]` — one step, no score.
- `["brightnessctl", "set", "{level}"]` with score `brightness_absolute`, `brightness_nudge_up`, or `brightness_nudge_down`.

`playerctl status`, `playerctl metadata`, and `brightnessctl get` are queries. They are `rejected` with reason `query`. The daemon may still run `playerctl metadata mpris:length` as a read while binding `seek_absolute`. That read is not an action.

When an `omarchy audio output volume` argv is accepted, the extractor does not also emit a `wpctl` or `pactl` argv for the same effect (raise, lower, mute toggle, or absolute set). `wpctl` remains a source for an effect that has no accepted `omarchy` argv. The sink token in that case is `@DEFAULT_AUDIO_SINK@`, not a numeric id. Absolute set is `["wpctl", "set-volume", "@DEFAULT_AUDIO_SINK@", "{level}"]` with score `volume_absolute`, stored only when `wpctl` is on `PATH` and no omarchy `volume_absolute` action was kept. Raise, lower, and mute stay `5%+`, `5%-`, and `set-mute toggle` on that sink.

### Application shortcuts

A shortcut is an action when it is one of the argv arrays already produced above, or a focused-window key from the navigator table below. The extractor does not emit `hyprctl dispatch sendshortcut`, a shell string, or a browser-control command. `omarchy-browser-control` stays on the phrase-table path and is not an inventory source.

Key injection uses the first tool that is on `PATH`: `wtype -k KEY`, then `ydotool key CODE:1 CODE:0`, then `dotool key KEY`. Those argv are stored with `"table": "navigator"` and are not sent to `vet`. When no key tool is present, the key actions are omitted. The probe lines say what `wtype`, `ydotool`, and `dotool` would add. Nothing is installed.

Netflix, and any other site whose controls are keystrokes, is recorded in `capabilities` from this fixed table. The table is part of the extractor. It is not scraped at runtime.

| Keys | Effect | Amount | `action_id` when that action exists |
|---|---|---|---|
| Right, L | seek forward | 10 seconds | the `seek_forward` action |
| Left, J | seek back | 10 seconds | the `seek_back` action |
| Home, 0 | jump to the start | 0 seconds | the `seek_absolute` action |
| Space, K | play or pause | | the `play-pause` action |
| Up | volume up one step | | the `raise` action |
| Down | volume down one step | | the `lower` action |
| M | mute | | the `mute-toggle` action |
| F | fullscreen | | the accepted `fullscreen` action |

When `playerctl` is present, seek and transport stay on the playerctl argv. A key tool still adds the five Netflix leaves below, because those keys go to the focused window. When `playerctl` is absent and a key tool is present, the extractor also emits the four media-key leaves. All of them are navigator-table actions:

| label | key | summary |
|---|---|---|
| `netflix-play` | space | Play or pause Netflix |
| `netflix-back` | Left | Seek back on Netflix |
| `netflix-forward` | Right | Seek forward on Netflix |
| `netflix-fullscreen` | f | Fullscreen Netflix |
| `netflix-mute` | m | Mute Netflix |
| `play-pause` | XF86AudioPlay | Play or pause |
| `next` | XF86AudioNext | Next track |
| `previous` | XF86AudioPrev | Previous track |
| `stop` | XF86AudioStop | Stop playback |

The five Netflix keys are emitted whenever a key tool exists. The four media keys are emitted only when `playerctl` is absent, so a machine with `playerctl` does not also grow generic media-key leaves. ydotool codes are space 57, Left 105, Right 106, f 33, m 50, XF86AudioPlay 164, XF86AudioNext 163, XF86AudioPrev 165, XF86AudioStop 166. When no key tool exists, the capability is stored with reason `keystroke-not-allowlisted` and the graph has no leaf for that keystroke.

## Groups

Every action has one `group` and exactly one of `list` or `classify: true`.

`list` is binding. The graph builder places the action in that group, in `id` order, and does not ask a model which category it belongs to.

| `list` | `group` | What lands here |
|---|---|---|
| `applications` | `applications` | Accepted `omarchy launch` argv |
| `windows` | `window` | The two `omarchy-window` templates |
| `workspaces` | `workspace` | `hyprctl dispatch workspace` |
| `menu` | the group of that command | Accepted `omarchy` commands and accepted `brightnessctl` argv |
| `players` | `playback` | Accepted `playerctl` argv |

`classify: true` is for an accepted argv that is not one of those lists. The extractor sets `group` with the keyword table in `docs/GRAPH-RULES.md`. Matching is by route prefix and whole token, not by substring, so `display` does not match `play` and a screen recording does not land in volume. Lock and text size are not playback. That value is the reference placement. The Laya harness may assign a different group. An argv the table does not cover is `rejected` with reason `no-group`.

Choice labels in the graph are the taxonomy in `docs/GRAPH-RULES.md` (`applications` is spoken as `apps`, `playback` as `media`). The inventory `group` ids stay the names in the table below.

| `id` | `topic` | What lands here |
|---|---|---|
| `applications` | `applications` | Launch actions, and classify actions the table sends here |
| `window` | `window` | Window templates, and classify actions the table sends here |
| `workspace` | `workspace` | Workspace actions |
| `volume` | `volume` | Output volume argv |
| `playback` | `playback` | `playerctl` argv |
| `display` | `display` | Brightness, screenshot, zoom, fullscreen, and other accepted display argv |
| `network` | `network` | Accepted `nmcli` radio argv and accepted bluetooth power argv |
| `session` | `session` | `omarchy system lock` and accepted user-service argv |

`topic` is the noun the question templates use. `blurb` is the option description used when the group is a child of a higher choice:

| group | blurb |
|---|---|
| `applications` | `Open an application` |
| `window` | `Focus or close an open window` |
| `workspace` | `Switch workspace` |
| `volume` | `Change the volume` |
| `playback` | `Control playback` |
| `display` | `Change the display` |
| `network` | `Change the network` |
| `session` | `Lock or leave the session` |

An action that fits none of these groups is `rejected` with reason `no-group`. The extractor does not open a new group.

## Action ids

Each argv item is lowercased. A trailing `+` on an item becomes an extra piece `plus`, and a trailing `-` becomes `minus`, before other characters are removed. Every character outside `[a-z0-9]` is then deleted. A templated item `{level}` becomes `level`. `{seconds}+` becomes `seconds` and `plus`. The id is the group id, a dot, and those pieces joined by dots. When the action has a `score`, the score `name` is the last piece, with underscores written as hyphens. `["playerctl", "position", "{seconds}+"]` with score `seek_forward` has id `playback.playerctl.position.seconds.plus.seek-forward`.

An item that is empty after that deletion is an extractor error and the file is not written. If the id is longer than 64 characters, it is the first 55 characters, a hyphen, and the first 8 hex digits of the SHA-256 of the full id. If two different argv arrays still share an id, the same hyphen and 8 hex digits of the SHA-256 of the canonical JSON array are appended, after shortening so the id stays within 64 characters.

`label` is the choice label for that action. It matches `^[a-z0-9][a-z0-9-]{0,31}$`. The extractor sets it from the last meaningful token: the launch token, the plain desktop name, the playerctl verb, `seek-forward`, `seek-back`, `jump`, `raise`, `lower`, `mute`, `set`, `nudge-up`, `nudge-down`, `focus`, `close`, a navigator-table key label, or the workspace id lowercased. A collision is resolved in the graph by appending `-2`, `-3`, and so on, not by a hex suffix.

`table` is `"navigator"` when the argv is owned by the navigator table (a user web app, or a focused-window key). The daemon does not submit that argv to `vet`. The field is omitted on every other action.

## Slots

A slot is a named hole in `argv_template`. The daemon substitutes one token and then runs `vet` on the result. An action has either `argv` or `argv_template`, not both. A template contains each declared slot exactly once, written as `{name}`, and contains `{seconds}` or `{level}` when it has a score.

Two grammars bind an identity, not an amount:

| grammar | Binds from | Accepts |
|---|---|---|
| `window_class` | a fresh window list, through the live `open_windows` choice | one class token that matches `^[A-Za-z0-9][A-Za-z0-9_.-]*$` |
| `player_name` | `playerctl -l`, through the live `mpris_players` choice | one name that matches the same pattern |

`window_class` never binds a title, an address, or a substring of a title. `player_name` never binds a name that fails the pattern.

An amount is a score slot. The catalog below is the whole set. An action names one of them in `score`. A capability may name one too. The daemon does not invent a slot.

Spoken numbers cover the digits zero through twenty, the tens thirty through ninety, `hundred`, and `percent`. Folding happens before the walk. It does not guess a magnitude for "a bit" or "a lot". Those phrases are answered by `Question::score` on the slot's `levels`.

### Explicit number, then score

Before the first Laya call, the daemon scans the normalized transcript once and stores every explicit number it finds. At a score node it uses a stored number whose grammar matches that slot, clamps it, formats it, and does not call Laya. A number that does not match the slot stays unused.

| `explicit` | Matches | Value |
|---|---|---|
| `duration` | `N second(s)`, `N sec(s)`, `N minute(s)`, `N min(s)`, `N hour(s)`, and the same with a spoken N | seconds, minutes times 60, hours times 3600 |
| `position` | a `duration`, or `H:MM:SS`, or `M:SS`, or `N percent` | seconds, or N/100 of the track when the unit is percent |
| `percent` | `N percent` or `N%` | the integer N |
| `unit_interval` | `N percent`, or a decimal `0.N` | N/100, or the decimal |
| `multiplier` | `N x` or `Nx` | the number N |

`half an hour` is 1800, `a minute` is 60, `a second` is 1. Ordinals `first` through `tenth` are the integers 1 through 10, so `the fifth workspace` is workspace 5. The unit phrase `a second` stays 1 second and is not the ordinal. A relative seek (`skip`, `forward`, `back`, `rewind`) consumes `duration`. An absolute jump (`go to`, `jump to`, `at`) consumes `position`. A bare integer, including `to 30` and `workspace 5`, is stored as grammar `bare`, and a number next to `workspace` is also grammar `workspace`. At `volume_absolute` or `brightness_absolute`, that bare number is the percent when the utterance says `set`, `to`, or `percent`. `volume up` with no number and no amount word is the `raise` leaf, which has no score. `a bit`, `a little`, `a lot`, `much`, `way`, `near`, and `halfway` are not numbers. A slot level that is written out in the utterance, such as `much louder`, is bound before the score call. On a volume or brightness nudge, `a bit` and `a little` bind the smallest bucket. `a lot` and `some` stay with the score model. Seek does not alias `a bit`, because that slot has a level of that name.

When `playerctl` is present in the inventory, a relative seek uses that action. When it is absent, a relative seek still has a leaf if a Netflix key was extracted. The daemon repeats `wtype -k Right` or `wtype -k Left` once per `seek_seconds_per_press` of the bound duration, and only when `hyprctl activewindow -j` matches the configured Netflix class or title. Above `seek_max_presses` the result is `handoff` reason `too_many_presses`. A window that does not match is `handoff` reason `target_not_focused`. An absolute position with no `seek_absolute` action is `handoff` reason `unsupported`.

### Mapping a score to a token

`ScoreAnswer.score` is an expected index into `levels`, fractional, rounded to 4 decimals, from 0 through `n - 1`. The daemon uses that field. It does not use `most_likely_level`.

1. Let `t = score / (n - 1)` when `n > 1`, else `0`.
2. Let `raw = buckets[0] + t * (buckets[n - 1] - buckets[0])`.
3. Snap `raw` to the nearest bucket. An equal distance snaps to the lower index.
4. Format that bucket. Clamp an explicit number to `[min, max]` before formatting. A snapped bucket is already inside the catalog.

| `format` | Token | Example |
|---|---|---|
| `seconds_plus` | the integer and `+` | `10+` |
| `seconds_minus` | the integer and `-` | `10-` |
| `seconds_abs` | the integer | `90` |
| `percent` | the integer and `%` | `40%` |
| `signed_plus` | `+` and the integer | `+5` |
| `signed_minus` | `-` and the integer | `-5` |
| `brightness_plus` | the integer and `%+` | `5%+` |
| `brightness_minus` | the integer and `%-` | `5%-` |
| `player_volume_plus` | the bucket printed to two decimals and `+` | `0.05+` |
| `fraction_of_duration` | `round(bucket * duration_seconds)` | `180` |
| `one_decimal` | the bucket printed to one decimal | `1.5` |

`fraction_of_duration` reads `playerctl metadata mpris:length`, which is microseconds, divides by 1000000, and truncates toward zero. If the leaf has `{player}`, the read uses `playerctl -p` with the bound name. If the length is missing or zero, the result is `handoff` with reason `unbound_slot`. An explicit number of seconds does not need the length. An explicit percent does.

If the score gate fails or `act_probability` is below 0.5: use `default` when it is not null, and hand off with reason `low_confidence` when it is null. `seek_absolute` and `volume_absolute` have a null default. The daemon does not guess a position or a level.

### Score catalog

| `name` | `unit` | `levels`, lowest first | `buckets` | `format` | `explicit` | `min` | `max` | `default` |
|---|---|---|---|---|---|---|---|---|
| `seek_forward` | seconds | a little, a bit, a while, a long way, a very long way | 10, 30, 60, 180, 600 | `seconds_plus` | `duration` | 1 | 36000 | 10 |
| `seek_back` | seconds | a little, a bit, a while, a long way, a very long way | 10, 30, 60, 180, 600 | `seconds_minus` | `duration` | 1 | 36000 | 10 |
| `seek_absolute` | fraction of the track | the start, a little in, about a third, halfway, about two thirds, near the end | 0, 0.10, 0.33, 0.50, 0.67, 0.90 | `fraction_of_duration` | `position` | 0 | 86400 | null |
| `volume_absolute` | percent | quiet, medium, loud, full | 15, 40, 70, 100 | `percent` | `percent` | 0 | 100 | null |
| `volume_nudge_up` | percent | a little, some, a lot, much louder | 5, 10, 20, 50 | `signed_plus` | `percent` | 1 | 100 | 5 |
| `volume_nudge_down` | percent | a little, some, a lot, much quieter | 5, 10, 20, 50 | `signed_minus` | `percent` | 1 | 100 | 5 |
| `player_volume_nudge_up` | fraction of full | a little, some, a lot, much louder | 0.05, 0.10, 0.20, 0.40 | `player_volume_plus` | `unit_interval` | 0.01 | 1 | 0.05 |
| `brightness_absolute` | percent | dark, dim, medium, bright | 15, 40, 70, 100 | `percent` | `percent` | 0 | 100 | null |
| `brightness_nudge_up` | percent | a little, some, a lot, much brighter | 5, 10, 20, 40 | `brightness_plus` | `percent` | 1 | 100 | 5 |
| `brightness_nudge_down` | percent | a little, some, a lot, much dimmer | 5, 10, 20, 40 | `brightness_minus` | `percent` | 1 | 100 | 5 |
| `playback_speed` | multiplier | much slower, a bit slower, normal, a bit faster, fast, much faster | 0.5, 0.75, 1.0, 1.25, 1.5, 2.0 | `one_decimal` | `multiplier` | 0.5 | 2.0 | null |

`playback_speed` has `"runnable": false`. No action names it until `vet` accepts an argv. The other rows are runnable.

`topic` on a seek slot is `seek`. On a volume slot it is `volume`. On a brightness slot it is `brightness`. On `playback_speed` it is `speed`. On `player_volume_nudge_up` it is `volume`. The score question is `How much {topic} does `transcript` ask for?`

## Confirmations

`confirm` is the short string the voice hook may speak or notify. It is at most four words. The extractor sets it from this table when the argv matches, and otherwise from the first four words of `summary`:

| argv tail | confirm |
|---|---|
| `audio output volume raise` | `Volume up` |
| `audio output volume lower` | `Volume down` |
| `audio output volume mute-toggle` | `Mute toggled` |
| `audio output volume {level}` with `volume_absolute` | `Volume set` |
| `audio output volume {level}` with `volume_nudge_up` | `Volume up` |
| `audio output volume {level}` with `volume_nudge_down` | `Volume down` |
| `playerctl position {seconds}+` | `Skipped ahead` |
| `playerctl position {seconds}-` | `Rewound` |
| `playerctl position {seconds}` | `Position set` |
| `playerctl play` / `pause` / `play-pause` / `next` / `previous` / `stop` | `Playback` |
| `brightnessctl set {level}` | `Brightness set` |
| `system lock` | `Locking` |
| `dispatch workspace <id>` | `Workspace <id>` |
| `omarchy-window focus {window}` | `Focusing window` |
| `omarchy-window close {window}` | `Closing window` |

## Dropped candidates

`rejected` entries are part of the review. They are not actions. Reasons:

| reason | Meaning |
|---|---|
| `vet` | `vet` returned a reason. `detail` is that reason, cut to 200 characters |
| `no-allowlisted-argv` | A desktop file or shortcut produced no argv that `vet` could even be asked about |
| `no-argv` | A command description did not determine an argv array |
| `query` | The argv asks for status, list, get, show, or info |
| `keystroke-not-allowlisted` | The only discovered invocation is a keystroke. Stored on a capability, not as an action |
| `no-group` | Nothing in the group table covers the argv |
| `duplicate` | The same argv was already kept |
| `unmapped` | This Hyprland dialect has no dispatcher with the same effect. `detail` says which one and why |

`detail` for a `vet` drop is the reason string `vet` returned. It is data, not a prompt.

## Hashes the file records

- `vet_sha256` is the SHA-256 of the `omarchy_voice_vet.py` bytes that were imported. A change to the allowlist makes this hash change, which makes the inventory stale. The daemon refuses an inventory whose hash does not match the `vet` module it imports.
- The inventory file's own SHA-256 is not stored inside it. The graph stores the hash of these canonical bytes.

## Schema

JSON Schema draft 2020-12. A file that fails this schema is not an inventory. The graph builder is not given it.

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "omarchy-voice-navigator/inventory/v2",
  "type": "object",
  "additionalProperties": false,
  "required": ["version", "vet_sha256", "groups", "score_slots", "actions", "capabilities", "rejected"],
  "properties": {
    "version": { "const": 2 },
    "vet_sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
    "groups": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["id", "topic", "blurb"],
        "properties": {
          "id": { "enum": ["applications", "window", "workspace", "volume", "playback", "display", "network", "session"] },
          "topic": { "type": "string", "pattern": "^[a-z][a-z ]{0,20}$" },
          "blurb": { "type": "string", "minLength": 1, "maxLength": 80 }
        }
      }
    },
    "score_slots": {
      "type": "array",
      "items": { "$ref": "#/$defs/scoreSlot" }
    },
    "actions": {
      "type": "array",
      "items": { "$ref": "#/$defs/action" }
    },
    "capabilities": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["source", "effect", "detail"],
        "properties": {
          "source": { "enum": ["hyprland", "mpv", "shortcut"] },
          "effect": { "type": "string", "minLength": 1, "maxLength": 40 },
          "detail": { "type": "string", "maxLength": 200 },
          "action_id": { "type": "string", "pattern": "^[a-z][a-z0-9.-]{0,63}$" },
          "score": { "type": "string", "pattern": "^[a-z][a-z0-9_]{0,31}$" },
          "reason": { "const": "keystroke-not-allowlisted" }
        }
      }
    },
    "probes": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["tool", "present", "requirement", "detail"],
        "properties": {
          "tool": { "type": "string", "pattern": "^[a-z0-9][a-z0-9-]{0,31}$" },
          "present": { "type": "boolean" },
          "requirement": { "enum": ["recommended", "optional"] },
          "detail": { "type": "string", "minLength": 1, "maxLength": 200 }
        }
      }
    },
    "rejected": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["source", "reason", "detail"],
        "properties": {
          "source": { "enum": ["desktop", "omarchy", "hyprland", "media", "shortcut"] },
          "reason": { "enum": ["vet", "no-allowlisted-argv", "no-argv", "query", "keystroke-not-allowlisted", "no-group", "duplicate", "not-application", "hidden", "nodisplay", "tryexec-missing", "url-handler", "helper", "privileged", "raw-exec", "unmapped"] },
          "detail": { "type": "string", "maxLength": 200 }
        }
      }
    }
  },
  "$defs": {
    "scoreSlot": {
      "type": "object",
      "additionalProperties": false,
      "required": ["name", "topic", "unit", "levels", "buckets", "format", "explicit", "min", "max", "default", "runnable"],
      "properties": {
        "name": { "enum": ["seek_forward", "seek_back", "seek_absolute", "playback_speed", "volume_absolute", "volume_nudge_up", "volume_nudge_down", "player_volume_nudge_up", "brightness_absolute", "brightness_nudge_up", "brightness_nudge_down"] },
        "topic": { "type": "string", "pattern": "^[a-z][a-z ]{0,20}$" },
        "unit": { "type": "string", "minLength": 1, "maxLength": 40 },
        "levels": { "type": "array", "minItems": 2, "maxItems": 8, "items": { "type": "string", "minLength": 1, "maxLength": 40 } },
        "buckets": { "type": "array", "minItems": 2, "maxItems": 8, "items": { "type": "number" } },
        "format": { "enum": ["seconds_plus", "seconds_minus", "seconds_abs", "percent", "signed_plus", "signed_minus", "brightness_plus", "brightness_minus", "player_volume_plus", "fraction_of_duration", "one_decimal"] },
        "explicit": { "enum": ["duration", "position", "percent", "unit_interval", "multiplier"] },
        "min": { "type": "number" },
        "max": { "type": "number" },
        "default": { "type": ["number", "null"] },
        "runnable": { "type": "boolean" }
      }
    },
    "action": {
      "type": "object",
      "additionalProperties": false,
      "required": ["id", "group", "label", "summary", "confirm", "slots"],
      "properties": {
        "id": { "type": "string", "pattern": "^[a-z][a-z0-9.-]{0,63}$" },
        "group": { "enum": ["applications", "window", "workspace", "volume", "playback", "display", "network", "session"] },
        "label": { "type": "string", "pattern": "^[a-z0-9][a-z0-9-]{0,31}$" },
        "list": { "enum": ["applications", "windows", "workspaces", "menu", "players"] },
        "classify": { "const": true },
        "argv": {
          "type": "array",
          "minItems": 1,
          "maxItems": 8,
          "items": { "type": "string", "minLength": 1, "maxLength": 200 }
        },
        "argv_template": {
          "type": "array",
          "minItems": 1,
          "maxItems": 8,
          "items": { "type": "string", "minLength": 1, "maxLength": 200 }
        },
        "summary": { "type": "string", "minLength": 1, "maxLength": 120 },
        "confirm": { "type": "string", "minLength": 1, "maxLength": 40 },
        "origin": { "const": "hyprland-bind" },
        "table": { "const": "navigator" },
        "score": { "type": "string", "pattern": "^[a-z][a-z0-9_]{0,31}$" },
        "category": { "enum": ["watch", "chat", "office", "graphics", "tools", "dev", "games"] },
        "phrases": {
          "type": "object",
          "additionalProperties": false,
          "required": ["generated", "items"],
          "properties": {
            "generated": { "const": true },
            "items": {
              "type": "array",
              "minItems": 1,
              "maxItems": 12,
              "items": { "type": "string", "minLength": 1, "maxLength": 40 }
            }
          }
        },
        "slots": {
          "type": "array",
          "maxItems": 2,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": ["name", "grammar"],
            "properties": {
              "name": { "enum": ["window", "player"] },
              "grammar": { "enum": ["window_class", "player_name"] }
            }
          }
        }
      },
      "oneOf": [
        { "required": ["argv", "list"], "not": { "anyOf": [{ "required": ["argv_template"] }, { "required": ["classify"] }] } },
        { "required": ["argv_template", "list"], "not": { "anyOf": [{ "required": ["argv"] }, { "required": ["classify"] }] } },
        { "required": ["argv", "classify"], "not": { "anyOf": [{ "required": ["argv_template"] }, { "required": ["list"] }] } },
        { "required": ["argv_template", "classify"], "not": { "anyOf": [{ "required": ["argv"] }, { "required": ["list"] }] } }
      ]
    }
  }
}
```

An action has exactly one of `argv` and `argv_template`, and exactly one of `list` and `classify`. A template with `{window}` or `{player}` declares that slot. A template with `{seconds}` or `{level}` names a `score` and does not put that hole in `slots`. A score named by an action has `"runnable": true`. `levels` and `buckets` on one slot have the same length. `probes` may be omitted by an older file. The extractor always writes it. `table` is present only when it is `"navigator"`.
