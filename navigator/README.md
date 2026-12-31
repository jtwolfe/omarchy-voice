# omarchy-voice-navigator

Local intent navigator for [omarchy-voice](../README.md). After the phrase table misses, and before `omarchy-voice-plan`, a small Rust daemon walks a reviewed graph with [Laya](https://github.com/NandhaKishorM/laya) and either returns one allowlisted argv or returns a confirmation, clarification or handoff. Voice handles follow-ups and decides whether a handoff can reach the planner. See the [client contract](../README.md#navigator).

This tree is the design, the step 1 speed benchmark, `navigator-extract`, `navigator-graph`, `navigator-daemon`, and `navigator-query`.

`navigator-query` sends one request to the daemon socket and prints the response line. It is the client for a manual test.

`navigator-daemon` keeps classic Laya loaded and answers one JSON line on `$XDG_RUNTIME_DIR/omarchy-voice-navigator/nav.sock`. The directory must already exist and be mode 0700. The user unit is `systemd/user/omarchy-voice-navigator.service`. Model files are local: [docs/MODEL-PROVISIONING.md](docs/MODEL-PROVISIONING.md).

The daemon binary's default feature is `onnx`, so `cargo build -p navigator-daemon` links Laya. A build that passes `--no-default-features` still produces the binary, and running it exits 2 with a message that Laya was not linked. `cargo test -p navigator-daemon --no-default-features` runs the library tests without downloading the ONNX crate. An invalid inventory or graph also exits 2. The systemd unit sets `RestartPreventExitStatus=2` so that failure does not restart in a loop.

`navigator-graph build` writes the reference graph from an inventory and the rulebook. `navigator-graph validate` checks a graph in `strict` or `structural` mode. `navigator-graph prompt` prints the offline builder prompt and the rulebook.

`navigator setup` is the one-shot configure. It probes the host (`playerctl` is recommended), downloads and smoke-tests the pinned Laya ONNX tree when that cache is empty, extracts, builds, validates, and writes the config, inventory, graph, word list, and key maps. `navigator setup --rebuild` is what the user path unit runs. `navigator watch` is the inotify alternative. [docs/INSTALL.md](docs/INSTALL.md) is the fresh-machine sequence. The fallback command is off unless the config names it. Setup does not install packages. The model download is the only network it opens, and [docs/MODEL-PROVISIONING.md](docs/MODEL-PROVISIONING.md) is the pin.

`navigator-extract` writes the canonical inventory from [docs/INVENTORY.md](docs/INVENTORY.md). On a host it calls the installed `omarchy_voice_vet` module. `--fixture DIR` reads a placeholder directory instead of a live session. The committed fixtures under `navigator-extract/tests/fixtures/placeholder/` are synthetic.

| Document | Contract |
|---|---|
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Pipeline, the three artifacts, and where the vet still sits |
| [docs/INVENTORY.md](docs/INVENTORY.md) | What the extractor reads, and the inventory schema |
| [docs/GRAPH-RULES.md](docs/GRAPH-RULES.md) | The rulebook for the reference graph |
| [docs/graph.schema.json](docs/graph.schema.json) | JSON Schema for that graph |
| [docs/GRAPH-BUILD-EVAL.md](docs/GRAPH-BUILD-EVAL.md) | The Laya builder harness, and how its graph is compared with the reference |
| [docs/AUTO-BUILD.md](docs/AUTO-BUILD.md) | Install, configure, go: Laya builds the word list and the graph, with an external fallback |
| [docs/INSTALL.md](docs/INSTALL.md) | Build, `navigator setup`, the rebuild path unit, and the optional pacman hook |
| [docs/LAYA-TRAVERSAL.md](docs/LAYA-TRAVERSAL.md) | Prompts, thresholds, abstain rules, socket result |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Benchmark, extractor, validator, harness, evaluation, daemon, then the voice hook |

## Benchmark

`navigator-bench` times classic `laya-onnx` 0.1.0 on CPU: cold load, peak resident set, and warm p50/p95/mean for a noul, choices of 2, 4, 5, and 6 options, a score, and one 4-hop walk of the worked example `skip ahead a bit`. No release assets exist for this snapshot. Build the benchmark from this workspace with `cargo build --locked --release -p navigator-bench`. The nested workflow and release helper are historical templates. The helper requires a separate release repository.
