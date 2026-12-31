# Install

Run these commands from the navigator directory. Keep the parent Voice checkout in place. From this directory, set `export OMARCHY_VOICE_VET_MODULE="$(realpath ../lib/omarchy_voice_vet.py)"` before setup. For a nonstandard checkout add the same absolute path as `Environment=OMARCHY_VOICE_VET_MODULE=/absolute/path/to/lib/omarchy_voice_vet.py` under `[Service]` in user overrides for both the daemon and rebuild services. A shell export alone does not configure systemd.

One Omarchy machine, any set of apps. The flow is install, then `navigator setup`, then go. Setup does not install packages. It does download the pinned Laya ONNX tree when those files are missing, checks each sha256, and smoke-tests the runtime. [MODEL-PROVISIONING.md](MODEL-PROVISIONING.md) is that step.

## Build

The daemon links classic Laya. The setup binary does not. Both go on `PATH` as `~/.local/bin`.

```
cargo build --release -p navigator -p navigator-daemon -p navigator-extract -p navigator-graph -p navigator-query
install -d ~/.local/bin
install -m 755 target/release/navigator ~/.local/bin/navigator
install -m 755 target/release/navigator-daemon ~/.local/bin/navigator-daemon
install -m 755 target/release/navigator-extract ~/.local/bin/navigator-extract
install -m 755 target/release/navigator-graph ~/.local/bin/navigator-graph
install -m 755 target/release/navigator-query ~/.local/bin/navigator-query
```

You do not export a model and you do not set `LAYA_ONNX_DIR` first. `navigator setup` places the english checkpoint in the cache and writes `model_directory`. The graph it writes is the strict reference. The reference is the encoded rulebook. It is a seed, not a per-app table. Details, the sha256 pins, and what a machine with no network or little RAM does are in [MODEL-PROVISIONING.md](MODEL-PROVISIONING.md).

The voice vet is the installed `omarchy_voice_vet` module. Setup does not copy it. The daemon unit documents the search path.

## Configure

```
navigator setup
```

Setup prints one line per tool. `gtk-launch`, `hyprctl`, and `xdg-settings` are required for app and window actions. `playerctl` is recommended. A missing tool is reported, and setup continues with the actions that do not need it. Precise seek appears on the next rebuild after `playerctl` is installed. Setup never runs `pacman` or `pip`.

On a machine that does not already have the checkpoint, setup then downloads it, checks it, and runs `navigator-daemon smoke`. The config field `model_directory` points at `$XDG_CACHE_HOME/omarchy-voice-navigator/models/english`. A machine with under 9 GiB of RAM gets `intra_op_threads` 1. Running setup again, with the files and `.smoke-ok` already matching, does not download and does not smoke. No network prints a message that contains `no network` and exits 1 after the inventory and the graph are written; run `navigator setup` again when the network is back. `navigator setup --rebuild` keeps going when the network is down so the path unit does not loop.

It writes:

| File | Path |
|---|---|
| Config | `$XDG_CONFIG_HOME/omarchy-voice-navigator/config.json` |
| Inventory | `$XDG_DATA_HOME/omarchy-voice-navigator/inventory.json` |
| Graph | `$XDG_DATA_HOME/omarchy-voice-navigator/graph.json` |
| Word list | `$XDG_DATA_HOME/omarchy-voice-navigator/words.json` |
| Key maps | `$XDG_DATA_HOME/omarchy-voice-navigator/key-maps.json` |

`XDG_CONFIG_HOME` defaults to `~/.config`. `XDG_DATA_HOME` defaults to `~/.local/share`. The config records those paths, the checkpoint (`english` unless you pass another later), and a fallback block with empty `command` and empty `url`. A second `navigator setup` keeps a checkpoint and a fallback you already wrote. `navigator setup --rebuild` does the same, and it is what the watcher runs.

The fallback is a command. The builder writes the inventory JSON to its standard input and passes the rulebook path as the first argument. The command prints a graph JSON document and exits 0. That graph has to pass the same validator. Empty `command` and empty `url` mean the step does not run. This binary does not resolve `url` and does not open a socket. Point `command` at a program when the endpoint is an OpenAI-compatible API or the omarchy-voice Claude planner.

## Run

```
systemctl --user daemon-reload
systemctl --user enable --now omarchy-voice-navigator.service
systemctl --user enable --now omarchy-voice-navigator-rebuild.path
```

The path unit watches:

- `~/.local/share/applications`
- `~/.config/hypr`
- `/usr/share/applications`
- `/usr/local/share/applications`
- `/usr/share/omarchy`

A change starts `omarchy-voice-navigator-rebuild.service`, which runs `navigator setup --rebuild`. The command waits 5 seconds so a burst of writes becomes one rebuild. The new inventory, graph, word list, and key maps are written to `*.part` and renamed into place. The daemon is restarted with `systemctl --user try-restart omarchy-voice-navigator.service` only after every rename. A failed rebuild leaves the previous files and exits 0 when a graph is already there, so the unit does not loop. The first configure exits non-zero only when there is no graph to keep.

When user systemd is not running:

```
navigator watch
```

That watches the same paths, including `$XDG_DATA_DIRS` and `/usr/share/omarchy/version` (or the paths above when the version file is the one that changes). The debounce is the same 5 seconds. An event during a rebuild causes one more rebuild after the current one finishes.

## Optional pacman hook

The hook is not installed by setup. It rebuilds after a transaction that changes desktop files, `hyprland`, or `omarchy`, as the user who owns the navigator config.

```
sudo install -d /etc/pacman.d/hooks /usr/local/lib/omarchy-voice-navigator
sudo install -m 644 install/pacman/omarchy-voice-navigator.hook /etc/pacman.d/hooks/omarchy-voice-navigator.hook
sudo install -m 755 install/pacman/rebuild-hook /usr/local/lib/omarchy-voice-navigator/rebuild-hook
```

The hook uses `runuser` and `~/.local/bin/navigator`.
