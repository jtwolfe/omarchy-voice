# Omarchy Voice archive

Voice is the root plugin. Its Bash and Python tools handle wake detection, transcription, spoken feedback, desktop commands, help, diagnostics and optional agent planning. The plugin panel is in Panel.qml. An installation of Voice alone needs no Rust compiler.

Navigator is an optional, separately built Rust workspace under [navigator](navigator/README.md). It extracts available actions using the Voice vet module, builds a graph and serves a local Unix socket. See [setup](navigator/docs/INSTALL.md) and the [Voice routing contract](README.md#navigator). Setup can download large model files. Voice handles confirmation and action execution. Keep the daemon and the Voice client from the same snapshot.

## Provenance

- September and October 2026 brought the original Marvin plugin and desktop tools from Cloud First Consulting.
- November 2026 added Superwhisper support, Navigator integration, Hyprland Lua handling, confirmations and configured-agent support. The companion Navigator contributors built the inventory, graph, evaluation suite, Laya daemon, query client, setup and rebuild tools. Both projects included Cursor-assisted changes.
- This retirement snapshot combines the two November 29 main trees. It preserves 50 blind evaluation cases across two sets from Navigator PR 19 under eval/blind in the module. These are historical expectations for particular inventories, not commands to run. The experimental router missed its accuracy goal. Voice PR 6 and Navigator PR 21 proposed a different execution protocol and remain separate experiments. Voice PR 7 duplicated the integrated transcription patch.
- The original histories retain individual credits and development records. This export removes personal and host identifiers, relabels fixtures and related tests, updates installation and release references, and keeps the old benchmark workflow inactive inside the module. Historical design notes describe multiple iterations. The checked-in client and daemon define the archived behavior.

## License scope

The original [MIT notice](LICENSE) covers Voice. The seven Navigator crate manifests each declare Apache-2.0. The [license text](navigator/Apache-2.0.txt) accompanies those declarations. The original Navigator workspace did not have a repository-wide license file. No new license is assigned to standalone documentation, data, scripts or other material outside those declarations. Models and external dependencies retain their own terms.
