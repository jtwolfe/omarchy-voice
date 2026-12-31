//! Deterministic capability inventory for the local navigator.
//!
//! The extractor reads desktop files, omarchy commands, Hyprland dispatchers,
//! and media controls. It asks the installed vet whether each argv may run.
//! Tests pass a fixture directory and an accept-list vet. They do not read a
//! live session.

#![forbid(unsafe_code)]

mod catalog;
mod desktop;
mod dispatch;
mod extract;
mod ids;
mod machine;
mod model;
mod phrases;
mod vet;

pub use catalog::keyword_group;
pub use dispatch::{dispatch_argv, dispatch_verb, workspace_token, Dialect};
pub use extract::recommendation_lines;
pub use extract::{extract, parse_command_document, write_inventory};
pub use ids::{action_id, label_for, sanitize_label};
pub use machine::{
    default_inventory_path, DesktopDefaults, DesktopRecord, FixtureMachine, LiveMachine, Machine,
};
pub use model::{
    canonical_json, canonical_sha256, parse_inventory, validate_schema, validate_value, Action,
    Group, Inventory, JsonNum, Phrases, Probe, ScoreSlot,
};
pub use vet::{AcceptVet, PythonVet, Vet};
