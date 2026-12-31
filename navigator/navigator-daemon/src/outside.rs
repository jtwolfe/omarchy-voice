//! The outside model for a runtime handoff. Empty unless `serve` installed one.

use std::sync::OnceLock;

use navigator_graph::AiCommand;

pub struct Outside {
    pub argv: Vec<String>,
    pub timeout_ms: u64,
}

static OUTSIDE: OnceLock<Outside> = OnceLock::new();

pub fn install(command: AiCommand) {
    let _ = OUTSIDE.set(Outside {
        argv: command.argv,
        timeout_ms: command.timeout_ms,
    });
}

pub fn current() -> Option<&'static Outside> {
    OUTSIDE.get()
}
