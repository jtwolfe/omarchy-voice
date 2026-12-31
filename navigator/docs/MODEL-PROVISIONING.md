# Model provisioning

`navigator-daemon` and `navigator-bench` load a local fused ONNX directory. `allow_download` stays false. There is no int8 checkpoint.

`onnx` is the default feature of `navigator-daemon`. `cargo build -p navigator-daemon` and a plain workspace build link `laya-onnx` into the daemon binary. `--no-default-features` compiles the library and a binary that exits 2 saying the Laya runtime was not linked. That flag is for tests. It is not a way to run the navigator. The crate does not install ONNX or any other package.

`https://huggingface.co/convaiinnovations/laya/resolve/main/model.onnx` returns 404. That repository publishes `model.safetensors` only. `laya-onnx` 0.1.0 does not load safetensors.

## Which route setup uses

Two ways to avoid a hand export were considered.

Loading the safetensors inside this process (candle, or an in-process conversion to ONNX) was rejected. The runtime this daemon links is `laya-onnx`, which reads a fused ONNX graph through ONNX Runtime. A second runtime would duplicate that path. Converting safetensors to ONNX in process still needs the PyTorch exporter (`laya-rust/tools/export_onnx.py`) and holds the checkpoint and the ONNX builder at the same time. That does not fit an i5-4570S with 7.6 GB of RAM, and it puts Python on every machine.

Setup therefore downloads a prebuilt fused ONNX tree and checks every file by sha256. The default base is the public export at commit `b8c5eef549fd86632a7d5bee21b528958ae2c81f` of `gueyenono/laya-onnx`, produced with upstream `export_onnx.py --verify` (Apache-2.0). No Python and no compiler are required. `LAYA_ONNX_BASE` replaces that base when the same bytes are hosted elsewhere. The sha256 pins do not change with the host.

Nothing was uploaded to a new host for this change. To rehost the same bytes under an account you control, download the five files below and publish them with the same relative paths (english at the repo root, multilingual under `multilingual/`). Then set `LAYA_ONNX_BASE` to that tree. A Hugging Face repo is the straightforward host. A GitHub release cannot keep the `tokenizer/` path in an asset name, so a release is a poor fit for this layout. Example, after the files are on disk:

```
huggingface-cli upload YOUR_ACCOUNT/laya-onnx ./english-dir .
huggingface-cli upload YOUR_ACCOUNT/laya-onnx ./multilingual-dir multilingual
```

Point `LAYA_ONNX_BASE` at `https://huggingface.co/YOUR_ACCOUNT/laya-onnx/resolve/main`. Setup still refuses a file whose sha256 is not the pin.

## What `navigator setup` does on a fresh machine

1. Probe the host. Missing optional tools are printed. No package is installed.
2. Look in `$XDG_CACHE_HOME/omarchy-voice-navigator/models/english` (`XDG_CACHE_HOME` defaults to `~/.cache`). A file that already matches its pin is left in place.
3. If a pin is missing or wrong, require the remaining bytes plus 256 MiB of free disk. A shortfall stops before any download, with a message that names the free space and the bytes still needed.
4. Stream each missing file with HTTP Range resume into `name.part`, then rename it. A checksum mismatch deletes the partial file and stops. Proxies come from `https_proxy`, `http_proxy`, and `all_proxy`. `no_proxy` of `*` or the exact host skips the proxy.
5. With no network, retry the transfer three times, then exit with a message that contains `no network` and tells you to run `navigator setup` again. The inventory and the graph are still written on that first run. A later run with the network up finishes the model. `navigator setup --rebuild` treats a missing network as non-fatal so the path unit does not loop. A checksum error or a full disk still fails.
6. Run `navigator-daemon smoke --model-dir` on the directory. That is one small choice question. Success writes `.smoke-ok` containing the sha256 of `model.onnx.data`. A later setup with the same checksum skips the download and the smoke.
7. Write `model_directory` in the daemon config to that cache directory. On a machine with less than 9 GiB of RAM (read from `MemTotal`), `intra_op_threads` is 1 so the ONNX Runtime arenas stay small. 7.6 GB is in that range. Larger machines keep 3. Weights are hashed in 1 MiB chunks and are not loaded into the setup process.

The fused layout, and the pins, are:

```
model.onnx
model.onnx.data
rl_agent_config.json
tokenizer/tokenizer.json
tokenizer/tokenizer_config.json
```

| File | sha256 | bytes |
|---|---|---|
| english `model.onnx` | `3f46b73df0a05c94d4a0ac16281a817b224295719ddf83e0460dec992b278737` | 2788111 |
| english `model.onnx.data` | `afcc11e72b59193fbec6e5dc8b693c9baa81cf66bec53279cefd687b318c3199` | 1685175296 |
| english `rl_agent_config.json` | `ae287b56bbcf5f8c4f4541ae9dfd00c914c4c48b940b8398c3058af37ba92bbd` | 745 |
| english `tokenizer/tokenizer.json` | `6c8aaa9a542084f2457eab775d4eeb51f92a70c0fd9de28d5edb0ddec3c08d30` | 3583228 |
| english `tokenizer/tokenizer_config.json` | `50044de60daaa73df97d262e15a40d4faf0160e7d742df64b377877a1320dd12` | 308 |
| multilingual `model.onnx` | `1e0a2aa1264f7ad3d6e83546563eb2be29b020facc4cada8b36221a79ef57bf2` | 2235491 |
| multilingual `model.onnx.data` | `f01238e183ace77661282e4eb2dd9b872c7044cb9678f904cf409e6cc1146d09` | 1287635968 |
| multilingual `rl_agent_config.json` | `25061739243b617ad88d1219ba6f8a9c86c5881ca28df024fa2d9b3b2fcc30c6` | 472 |
| multilingual `tokenizer/tokenizer.json` | `609d8f4c067cd3950f88594c5a802616cea245823836ef5848ee4fc40aab5b6f` | 34363188 |
| multilingual `tokenizer/tokenizer_config.json` | `6c6b2d8e3c84ce0e671c129cd6b374b235d6f9863042a5836358d00a89bbb5a1` | 524 |

English weights are 1.69 GB. Multilingual weights are 1287635968 bytes. The default URL is `https://huggingface.co/gueyenono/laya-onnx/resolve/b8c5eef549fd86632a7d5bee21b528958ae2c81f`. English files are at that base. Multilingual files are under `multilingual/`.

If that URL answers 404 and `LAYA_EXPORT_SCRIPT` or `~/src/laya/laya-rust/tools/export_onnx.py` already exists, setup runs that script with `python3` (or `LAYA_PYTHON`). It does not install Python, pip, or a system package. The export is accepted when it matches the pins or when the fused files are present and large enough (`model.onnx` at least 100000 bytes, `model.onnx.data` at least 1000000). It is then smoke-tested. When no exporter is already on the machine, the message names the pins and `LAYA_ONNX_BASE` and says that nothing was installed.

`--fixture` and `--no-laya` skip provisioning so tests do not touch the network.

## Export by hand

From a checkout of `laya` that already contains `laya-rust/tools/export_onnx.py`:

```
python laya-rust/tools/export_onnx.py --model english --verify
python laya-rust/tools/export_onnx.py --model multilingual --verify
```

`--out` chooses the directory and `--force` replaces an existing export. Point `LAYA_ONNX_DIR` at the directory that contains `model.onnx` only when you are not using `navigator setup` to place the files.

## Download a prepared tree

The historical helper requires `NAVIGATOR_BENCH_REPO` pointing to a repository that actually hosts the expected release. This archive contains source only.

`scripts/run-bench.sh` fetches the same pinned tree, resumes with `curl -C -`, and checks the same sha256 values. The default URL is the pin above.

```
LAYA_ONNX_BASE=https://huggingface.co/YOUR_ACCOUNT/laya-onnx/resolve/main scripts/run-bench.sh
scripts/run-bench.sh --onnx-base https://huggingface.co/YOUR_ACCOUNT/laya-onnx/resolve/main
```

The override must serve the same bytes. A checksum mismatch deletes that file and stops. The script writes under the cache `models/english` and `models/multilingual` directories.

## Vet module

The extractor and the daemon import `omarchy_voice_vet.py`. They do not install it and they do not copy the allowlist into this repository. When `OMARCHY_VOICE_VET_MODULE` is set, that path is the module. Otherwise they look, in order, for a file:

- `~/src/omarchy-voice/lib/omarchy_voice_vet.py`
- `~/.local/share/omarchy-voice/lib/omarchy_voice_vet.py`
- `~/.local/lib/omarchy-voice/omarchy_voice_vet.py`
- `~/.local/share/omarchy-voice/omarchy_voice_vet.py`
- `/usr/local/share/omarchy-voice/lib/omarchy_voice_vet.py`
- `/usr/share/omarchy-voice/lib/omarchy_voice_vet.py`
- `/usr/lib/omarchy-voice/omarchy_voice_vet.py`
- each `PATH` directory, `../lib/omarchy_voice_vet.py` and `omarchy_voice_vet.py`

If none of those files exist, they ask `python3 -I` to import the module. If that also fails, the process exits with a message that contains `OMARCHY_VOICE_VET_MODULE`, `not found`, and every path it tried. The systemd unit does not set a default path. A comment in the unit names the search.

## Optional tools

No extra package is required, and nothing in this repository installs one. `playerctl` is optional and recommended: without it the navigator still routes, using keyboard media keys and focused-window keys when `wtype`, `ydotool`, or `dotool` is already on `PATH`. With `playerctl`, play, pause, seek, and position use `playerctl`. The same rule covers `omarchy-window`, `wpctl`, `wtype`, `ydotool`, `dotool`, and `brightnessctl`. Each is optional. The extractor records a probe for each tool and prints a line for each one that is missing, for example:

```
recommended: playerctl — enables precise seek and media control for any player
```

The full table is in `docs/INVENTORY.md`. A missing tool removes the actions that need it. It does not stop extraction, and it does not start a package install.
