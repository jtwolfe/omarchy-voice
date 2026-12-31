//! `navigator setup` and `navigator watch`.
//!
//! Setup probes the host, fetches the pinned Laya ONNX tree when it is
//! missing, extracts an inventory, builds a graph, and swaps the files into
//! place. Watch debounces changes and runs the same rebuild. A fallback
//! command is the only external graph builder, and it runs only when one
//! is configured.

mod debounce;
mod keys;
mod probe;
pub mod provision;
mod setup;
mod swap;
mod watch;

pub use debounce::Debounce;
pub use keys::key_maps;
pub use probe::probe_lines;
pub use setup::{setup, SetupRequest};
pub use swap::swap_all;
pub use watch::{watch_loop, watch_paths};
