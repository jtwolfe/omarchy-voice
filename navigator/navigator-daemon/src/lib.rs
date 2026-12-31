//! Keeps one navigation graph loaded and answers one utterance at a time.
//! The ONNX engine is built by the `navigator-daemon` binary. Tests use [`engine::ScriptedEngine`].

#![forbid(unsafe_code)]

pub mod answer;
pub mod config;
pub mod engine;
pub mod focus;
pub mod live;
pub mod load;
mod numbers;
pub mod outside;
mod route;
mod score;
pub mod server;
pub mod walk;

pub use focus::FocusPolicy;
pub use load::{load_graph, load_graph_mode, load_inventory};
pub use route::{set_skip_user_seed, set_word_list};
pub use server::{bind_listener, check_runtime_dir, emit_progress, serve_until, socket_path};
pub use walk::{answer_line, answer_line_with};
