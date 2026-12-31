//! Schema check, structural check, and the deterministic reference builder.
//! The offline prompt is `docs/REFERENCE-PROMPT.md`. The rulebook is `docs/GRAPH-RULES.md`.

#![forbid(unsafe_code)]

mod ai;
mod harness;
mod metrics;
mod tree;
mod validate;
mod words;

use sha2::{Digest, Sha256};

pub use ai::{
    author_in_batches, author_prompt, author_prompt_for, authored_words, discover_ai,
    merge_authored, missing_provider, parse_runtime_action, run_ai, runtime_prompt,
    runtime_prompt_where, AiCommand, Authoring, AUTHOR_BATCH, AUTHOR_TIMEOUT_MS,
    RUNTIME_TIMEOUT_MS,
};
pub use harness::{
    accept_or_fallback, keyword_harness, run_command, run_harness, Decider, HarnessOutput,
    Placement,
};
pub use metrics::{compare, metrics_json, tree_edit_distance, Metrics, Utterance};
pub use tree::{build_assigned, build_reference, build_reference_ordered};
pub use validate::{validate, Mode};
pub use words::{
    best_match, merge_words, parse_words, runtime_words, words_from_inventory, words_json, Word,
};

pub const RULES: &str = include_str!("../../docs/GRAPH-RULES.md");
pub const PROMPT: &str = include_str!("../../docs/REFERENCE-PROMPT.md");
pub const GRAPH_SCHEMA: &str = include_str!("../../docs/graph.schema.json");

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn choice_id(options_from: Option<&str>, actions: &[String], labels: &[String]) -> String {
    let mut parts = vec!["choice".to_string()];
    if let Some(from) = options_from {
        parts.push(from.to_string());
    }
    // Option labels keep a wrapper from hashing to the same id as the choice it wraps.
    if !labels.is_empty() {
        parts.push(labels.join("\n"));
    }
    let mut actions = actions.to_vec();
    actions.sort();
    actions.dedup();
    parts.extend(actions);
    let payload = parts.join("\n");
    format!("choice/{}", &sha256_hex(payload.as_bytes())[..16])
}

pub fn score_id(action_id: &str, slot: &str) -> String {
    let payload = format!("score\n{action_id}\n{slot}");
    format!("score/{}", &sha256_hex(payload.as_bytes())[..16])
}

pub fn prompt_text() -> String {
    format!("{PROMPT}\n\n---\n\n{RULES}")
}

pub fn rules_sha256() -> String {
    sha256_hex(RULES.as_bytes())
}

#[cfg(test)]
mod tests;
