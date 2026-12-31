//! The outside model that authors phrases and answers an utterance Laya will not.
//!
//! The command is discovered. Nothing here names a vendor.
//!
//! 1. `OMARCHY_VOICE_AI_COMMAND` — a JSON array of argv, or a single program name.
//! 2. `ai.command` in the navigator config file (same shape).
//! 3. The Omarchy default agent: the first line of
//!    `$XDG_CONFIG_HOME/omarchy/defaults/agent` (or `~/.config/omarchy/defaults/agent`),
//!    which is the file `omarchy default agent` reads. If that file is missing,
//!    `omarchy-default-agent` is run with no arguments and its stdout is the name.
//!
//! The discovered program reads the prompt on stdin and writes the answer on
//! stdout. No vendor flags are added. Override `ai.command` when the default
//! agent needs different arguments. A missing provider is an error. The caller
//! keeps the last phrase cache or fails the build. At runtime the caller says
//! it did not understand.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use navigator_extract::Inventory;
use serde_json::{json, Value};

use crate::words::Word;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiCommand {
    pub argv: Vec<String>,
    /// Runtime handoff. A reply is usually back in 5 to 12 seconds.
    pub timeout_ms: u64,
    /// One phrase-authoring batch. The whole inventory is not one call.
    pub author_timeout_ms: u64,
    pub batch: usize,
    pub source: String,
}

pub const RUNTIME_TIMEOUT_MS: u64 = 60_000;
pub const AUTHOR_TIMEOUT_MS: u64 = 180_000;
pub const AUTHOR_BATCH: usize = 12;

pub fn discover_ai(config_file: Option<&Path>) -> Result<AiCommand, String> {
    let limits = timeout_limits(config_file);
    if let Some(argv) = env_command()? {
        return Ok(AiCommand {
            argv,
            timeout_ms: limits.timeout_ms,
            author_timeout_ms: limits.author_timeout_ms,
            batch: limits.batch,
            source: "env".into(),
        });
    }
    if let Some(path) = config_file {
        if let Some(mut found) = config_command(path)? {
            found.timeout_ms = limits.timeout_ms;
            found.author_timeout_ms = limits.author_timeout_ms;
            found.batch = limits.batch;
            return Ok(found);
        }
    } else if let Some(mut found) = config_command(&default_navigator_config())? {
        found.timeout_ms = limits.timeout_ms;
        found.author_timeout_ms = limits.author_timeout_ms;
        found.batch = limits.batch;
        return Ok(found);
    }
    if let Some(name) = omarchy_default_agent() {
        return Ok(AiCommand {
            argv: vec![name],
            timeout_ms: limits.timeout_ms,
            author_timeout_ms: limits.author_timeout_ms,
            batch: limits.batch,
            source: "omarchy-default".into(),
        });
    }
    Err(missing_provider())
}

struct Limits {
    timeout_ms: u64,
    author_timeout_ms: u64,
    batch: usize,
}

fn timeout_limits(config_file: Option<&Path>) -> Limits {
    let mut limits = Limits {
        timeout_ms: RUNTIME_TIMEOUT_MS,
        author_timeout_ms: AUTHOR_TIMEOUT_MS,
        batch: AUTHOR_BATCH,
    };
    let path = config_file
        .map(Path::to_path_buf)
        .unwrap_or_else(default_navigator_config);
    if let Some(ai) = read_ai(&path) {
        if let Some(ms) = ai.get("timeout_ms").and_then(Value::as_u64) {
            limits.timeout_ms = ms.max(1);
        }
        if let Some(ms) = ai.get("author_timeout_ms").and_then(Value::as_u64) {
            limits.author_timeout_ms = ms.max(1);
        }
        if let Some(batch) = ai.get("batch").and_then(Value::as_u64) {
            limits.batch = batch.max(1) as usize;
        }
    }
    if let Ok(raw) = std::env::var("OMARCHY_VOICE_AI_TIMEOUT_MS") {
        if let Ok(ms) = raw.trim().parse::<u64>() {
            limits.timeout_ms = ms.max(1);
        }
    }
    if let Ok(raw) = std::env::var("OMARCHY_VOICE_AI_AUTHOR_TIMEOUT_MS") {
        if let Ok(ms) = raw.trim().parse::<u64>() {
            limits.author_timeout_ms = ms.max(1);
        }
    }
    limits
}

fn read_ai(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.get("ai").cloned()
}

pub fn missing_provider() -> String {
    "no Omarchy default AI provider. Set OMARCHY_VOICE_AI_COMMAND, or ai.command in the navigator config, or the agent name in ~/.config/omarchy/defaults/agent (the file `omarchy default agent` reads). No packages were installed.".into()
}

pub fn run_ai(argv: &[String], prompt: &str, timeout_ms: u64) -> Result<String, String> {
    if argv.is_empty() || argv[0].is_empty() {
        return Err("ai command is empty".into());
    }
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("ai command {}: {err}", argv[0]))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "ai command has no stdout".to_string())?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out);
        let _ = tx.send(out);
    });
    let timeout = Duration::from_millis(timeout_ms.max(1));
    match rx.recv_timeout(timeout) {
        Ok(text) => {
            let _ = child.wait();
            Ok(text)
        }
        Err(_) => {
            let _ = child.kill();
            Err(format!(
                "ai command timed out after {timeout_ms} ms: {}",
                argv[0]
            ))
        }
    }
}

pub fn author_prompt(inventory: &Inventory) -> String {
    author_prompt_for(inventory, &inventory.actions)
}

pub fn author_prompt_for(inventory: &Inventory, actions: &[navigator_extract::Action]) -> String {
    let rows: Vec<Value> = actions
        .iter()
        .map(|action| {
            let levels = inventory
                .score_slots
                .iter()
                .find(|slot| action.score.as_deref() == Some(slot.name.as_str()))
                .map(|slot| slot.levels.clone())
                .unwrap_or_default();
            json!({
                "id": action.id,
                "label": action.label,
                "summary": action.summary,
                "group": action.group,
                "levels": levels,
            })
        })
        .collect();
    format!(
        "Write short spoken phrases a person would say to request each action.\n\
         Reply with a JSON array only, no markdown. Each item is {{\"phrase\":\"...\",\"action_id\":\"<id>\"}}.\n\
         Use the action id exactly. Several phrases per action. Include the level words for scored actions.\n\
         Do not invent actions.\n\nActions:\n{}",
        serde_json::to_string(&rows).unwrap_or_else(|_| "[]".into())
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authoring {
    pub words: Vec<Word>,
    pub errors: Vec<String>,
}

/// One model call per batch. `log` receives a progress line before each call.
pub fn author_in_batches(
    command: &AiCommand,
    inventory: &Inventory,
    mut log: impl FnMut(&str),
) -> Authoring {
    let batch = command.batch.max(1);
    let total = inventory.actions.len();
    let mut words = Vec::new();
    let mut errors = Vec::new();
    if total == 0 {
        return Authoring { words, errors };
    }
    let mut start = 0;
    while start < total {
        let end = (start + batch).min(total);
        log(&format!(
            "authoring phrases {}-{} of {total}",
            start + 1,
            end
        ));
        let prompt = author_prompt_for(inventory, &inventory.actions[start..end]);
        match run_ai(&command.argv, &prompt, command.author_timeout_ms) {
            Ok(text) => match authored_words(inventory, &text) {
                Ok(batch_words) if batch_words.is_empty() => {
                    errors.push(format!(
                        "authoring phrases {}-{end} of {total} returned no phrases",
                        start + 1
                    ));
                }
                Ok(batch_words) => words.extend(batch_words),
                Err(err) => errors.push(format!(
                    "authoring phrases {}-{end} of {total}: {err}",
                    start + 1
                )),
            },
            Err(err) => {
                errors.push(err);
                break;
            }
        }
        start = end;
    }
    let reply = serde_json::to_string(
        &words
            .iter()
            .map(|word| json!({"phrase": word.phrase, "action_id": word.action_id}))
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".into());
    let before = words.len();
    words = authored_words(inventory, &reply).unwrap_or(words);
    if before > 0 && words.is_empty() && errors.is_empty() {
        errors.push("authored phrases were all dropped as collisions".into());
    }
    Authoring { words, errors }
}

pub fn runtime_prompt(inventory: &Inventory, utterance: &str) -> String {
    runtime_prompt_where(inventory, utterance, |_| true)
}

pub fn runtime_prompt_where(
    inventory: &Inventory,
    utterance: &str,
    keep: impl Fn(&navigator_extract::Action) -> bool,
) -> String {
    let actions: Vec<Value> = inventory
        .actions
        .iter()
        .filter(|action| keep(action))
        .map(|action| {
            json!({
                "id": action.id,
                "label": action.label,
                "summary": action.summary,
            })
        })
        .collect();
    format!(
        "The person said: {utterance:?}\n\
         Pick one action id from the list, or say you do not understand.\n\
         Reply with JSON only: {{\"action_id\":\"<id>\"}} or {{\"understood\":false}}.\n\
         Do not invent an id.\n\nActions:\n{}",
        serde_json::to_string(&actions).unwrap_or_else(|_| "[]".into())
    )
}

/// Phrases the outside model wrote. Unknown action ids are dropped. A phrase
/// claimed by two actions is dropped. Provenance is `external`.
pub fn authored_words(inventory: &Inventory, reply: &str) -> Result<Vec<Word>, String> {
    let value = json_array(reply)?;
    let mut out = Vec::new();
    for item in value {
        let Some(phrase) = item.get("phrase").and_then(Value::as_str) else {
            continue;
        };
        let Some(action_id) = item.get("action_id").and_then(Value::as_str) else {
            continue;
        };
        let phrase = phrase.trim().to_ascii_lowercase();
        if phrase.is_empty() {
            continue;
        }
        if !inventory
            .actions
            .iter()
            .any(|action| action.id == action_id)
        {
            continue;
        }
        out.push(Word {
            phrase,
            action_id: action_id.to_string(),
            kind: "trigger".into(),
            provenance: "external".into(),
        });
    }
    let mut owners: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for word in &out {
        owners
            .entry(word.phrase.clone())
            .or_default()
            .insert(word.action_id.clone());
    }
    out.retain(|word| owners.get(&word.phrase).is_some_and(|ids| ids.len() == 1));
    out.sort_by(|left, right| {
        (&left.phrase, &left.action_id).cmp(&(&right.phrase, &right.action_id))
    });
    out.dedup();
    Ok(out)
}

pub fn parse_runtime_action(reply: &str) -> Option<String> {
    let value = json_value(reply).ok()?;
    if value.get("understood").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let id = value.get("action_id").and_then(Value::as_str)?.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

/// External phrases win. An inventory phrase is kept when the outside model
/// did not use that wording for a different action.
pub fn merge_authored(mut inventory_words: Vec<Word>, external: Vec<Word>) -> Vec<Word> {
    let external_phrases: Vec<String> = external.iter().map(|word| word.phrase.clone()).collect();
    inventory_words.retain(|word| !external_phrases.iter().any(|phrase| phrase == &word.phrase));
    inventory_words.extend(external);
    inventory_words.sort_by(|left, right| {
        (&left.phrase, &left.provenance, &left.action_id).cmp(&(
            &right.phrase,
            &right.provenance,
            &right.action_id,
        ))
    });
    inventory_words.dedup();
    inventory_words
}

fn env_command() -> Result<Option<Vec<String>>, String> {
    match std::env::var("OMARCHY_VOICE_AI_COMMAND") {
        Ok(raw) if !raw.trim().is_empty() => Ok(Some(parse_argv(&raw)?)),
        _ => Ok(None),
    }
}

fn config_command(path: &Path) -> Result<Option<AiCommand>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let text =
        fs::read_to_string(path).map_err(|err| format!("reading {}: {err}", path.display()))?;
    let value: Value = serde_json::from_str(&text).map_err(|err| format!("config: {err}"))?;
    let Some(ai) = value.get("ai") else {
        return Ok(None);
    };
    let Some(command) = ai.get("command") else {
        return Ok(None);
    };
    let argv = match command {
        Value::String(text) if text.trim().is_empty() => return Ok(None),
        Value::String(text) => parse_argv(text)?,
        Value::Array(items) if items.is_empty() => return Ok(None),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => return Ok(None),
    };
    if argv.is_empty() {
        return Ok(None);
    }
    Ok(Some(AiCommand {
        argv,
        timeout_ms: RUNTIME_TIMEOUT_MS,
        author_timeout_ms: AUTHOR_TIMEOUT_MS,
        batch: AUTHOR_BATCH,
        source: "config".into(),
    }))
}

fn parse_argv(raw: &str) -> Result<Vec<String>, String> {
    let raw = raw.trim();
    if raw.starts_with('[') {
        let items: Vec<String> =
            serde_json::from_str(raw).map_err(|err| format!("OMARCHY_VOICE_AI_COMMAND: {err}"))?;
        if items.is_empty() || items.iter().any(String::is_empty) {
            return Err("ai command array is empty".into());
        }
        return Ok(items);
    }
    Ok(vec![raw.to_string()])
}

fn omarchy_default_agent() -> Option<String> {
    let path = config_home().join("omarchy/defaults/agent");
    if let Ok(text) = fs::read_to_string(&path) {
        let name = text.lines().next().unwrap_or("").trim();
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }
    let output = Command::new("omarchy-default-agent").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&output.stdout);
    let name = name.lines().next().unwrap_or("").trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

fn default_navigator_config() -> PathBuf {
    config_home().join("omarchy-voice-navigator/config.json")
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
}

fn json_array(text: &str) -> Result<Vec<Value>, String> {
    match json_value(text)? {
        Value::Array(items) => Ok(items),
        _ => Err("ai reply was not a JSON array".into()),
    }
}

fn json_value(text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    let start = trimmed.find('[').or_else(|| trimmed.find('{'));
    let end = trimmed.rfind(']').or_else(|| trimmed.rfind('}'));
    let Some((start, end)) = start.zip(end).filter(|(start, end)| end > start) else {
        return Err("ai reply had no JSON".into());
    };
    serde_json::from_str(&trimmed[start..=end]).map_err(|err| format!("ai reply: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_phrases_keep_one_owner_and_drop_unknown_ids() {
        let inventory =
            navigator_extract::parse_inventory(include_str!("../tests/fixtures/reference_host.json"))
                .unwrap();
        let reply = r#"```json
[{"phrase":"crank the speakers","action_id":"volume.omarchy.audio.output.volume.raise"},{"phrase":"crank the speakers","action_id":"volume.omarchy.audio.output.volume.lower"},{"phrase":"no such thing","action_id":"missing"},{"phrase":"lock this computer","action_id":"session.omarchy.system.lock"}]
```"#;
        let words = authored_words(&inventory, reply).unwrap();
        assert!(words.iter().all(|word| word.phrase != "crank the speakers"));
        assert!(words.iter().all(|word| word.provenance == "external"));
        assert_eq!(
            words
                .iter()
                .find(|word| word.phrase == "lock this computer")
                .map(|word| word.action_id.as_str()),
            Some("session.omarchy.system.lock")
        );
    }

    #[test]
    fn a_refusal_is_not_an_action() {
        assert!(parse_runtime_action(r#"{"understood":false}"#).is_none());
        assert_eq!(
            parse_runtime_action(r#"Sure. {"action_id":"session.omarchy.system.lock"}"#).as_deref(),
            Some("session.omarchy.system.lock")
        );
    }

    #[test]
    fn the_omarchy_defaults_file_names_the_command() {
        let root = std::env::temp_dir().join(format!("navigator-ai-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let config_home = root.join("config");
        fs::create_dir_all(config_home.join("omarchy/defaults")).unwrap();
        fs::write(config_home.join("omarchy/defaults/agent"), "some-agent\n").unwrap();
        std::env::set_var("XDG_CONFIG_HOME", &config_home);
        std::env::remove_var("OMARCHY_VOICE_AI_COMMAND");
        let found = discover_ai(Some(Path::new("/no/such/navigator-ai.json"))).unwrap();
        assert_eq!(found.argv, vec!["some-agent".to_string()]);
        assert_eq!(found.source, "omarchy-default");
        std::env::set_var("OMARCHY_VOICE_AI_COMMAND", "[\"stub\",\"--json\"]");
        let found = discover_ai(Some(Path::new("/no/such/navigator-ai.json"))).unwrap();
        assert_eq!(found.argv, vec!["stub".to_string(), "--json".to_string()]);
        assert_eq!(found.source, "env");
        std::env::remove_var("OMARCHY_VOICE_AI_COMMAND");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn authoring_is_batched_and_a_timeout_is_reported() {
        let inventory =
            navigator_extract::parse_inventory(include_str!("../tests/fixtures/reference_host.json"))
                .unwrap();
        let root = std::env::temp_dir().join(format!("navigator-author-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let script = root.join("author.sh");
        fs::write(
            &script,
            "#!/bin/sh\ncat > \"$1\"\nprintf '%s' '[{\"phrase\":\"lock the desk\",\"action_id\":\"session.omarchy.system.lock\"}]'\n",
        )
        .unwrap();
        let _ = std::process::Command::new("chmod")
            .arg("+x")
            .arg(&script)
            .status();
        let command = AiCommand {
            argv: vec![
                "sh".into(),
                script.display().to_string(),
                root.join("prompt.txt").display().to_string(),
            ],
            timeout_ms: 1_000,
            author_timeout_ms: 5_000,
            batch: 40,
            source: "test".into(),
        };
        let mut lines = Vec::new();
        let authored = author_in_batches(&command, &inventory, |line| lines.push(line.to_string()));
        assert!(authored.errors.is_empty(), "{:?}", authored.errors);
        assert!(authored
            .words
            .iter()
            .any(|word| word.phrase == "lock the desk" && word.provenance == "external"));
        assert!(lines.len() > 1, "{lines:?}");
        assert!(lines[0].starts_with("authoring phrases 1-"));
        let slow = root.join("slow.sh");
        fs::write(&slow, "#!/bin/sh\nsleep 5\n").unwrap();
        let _ = std::process::Command::new("chmod")
            .arg("+x")
            .arg(&slow)
            .status();
        let command = AiCommand {
            argv: vec!["sh".into(), slow.display().to_string()],
            timeout_ms: 200,
            author_timeout_ms: 200,
            batch: 80,
            source: "test".into(),
        };
        let authored = author_in_batches(&command, &inventory, |_| {});
        assert!(authored.words.is_empty());
        assert!(
            authored.errors.iter().any(|err| err.contains("timed out")),
            "{:?}",
            authored.errors
        );
        let _ = fs::remove_dir_all(&root);
    }
}
