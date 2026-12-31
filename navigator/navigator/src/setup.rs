//! One configure: probe, extract, build, validate, swap.
//!
//! `--rebuild` keeps the checkpoint and the fallback block. A failed rebuild
//! leaves the last graph where it is. The first configure, with Laya and the
//! fallback both unavailable, writes the strict reference.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use navigator_extract::{
    canonical_json, extract, parse_inventory, recommendation_lines, FixtureMachine, LiveMachine,
    Machine, Vet,
};
use navigator_graph::{
    author_in_batches, discover_ai, keyword_harness, merge_authored, parse_words, run_command,
    validate, words_from_inventory, words_json, Mode, Word, RULES,
};
use serde_json::{json, Value};

use crate::keys::key_maps;
use crate::probe::probe_lines;
use crate::swap::swap_all;

const SEED_WORDS: &str = include_str!("../../navigator-daemon/data/seed-phrases.json");

#[derive(Debug, Clone)]
pub struct SetupRequest {
    pub fixture: Option<PathBuf>,
    pub inventory_file: Option<PathBuf>,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub rebuild: bool,
    pub daemon: Option<PathBuf>,
    pub restart: bool,
    pub model_directory: Option<PathBuf>,
    pub intra_op_threads: Option<u32>,
    /// Per-batch phrase authoring timeout. `None` uses `ai.author_timeout_ms` or 180s.
    pub author_timeout_ms: Option<u64>,
    /// Actions per authoring call. `None` uses `ai.batch` or 12.
    pub phrase_batch: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub probes: Vec<String>,
    pub recommendations: Vec<String>,
    pub placed: usize,
    pub unplaced: usize,
    pub mode: String,
    pub source: String,
    pub kept: bool,
    pub note: String,
    /// `authored`, `partial`, `failed`, `kept`, `no-provider`, or `inventory`.
    pub phrase_status: String,
    pub phrases_external: usize,
    pub phrase_warning: String,
}

#[derive(Debug, Clone)]
pub struct Bundle {
    pub inventory: String,
    pub graph: String,
    pub words: String,
    pub key_maps: String,
    pub source: String,
    pub mode: String,
    pub placed: usize,
    pub unplaced: usize,
    pub phrase_status: String,
    pub phrases_external: usize,
    pub phrase_warning: String,
}

#[derive(Debug, Clone)]
pub struct Commit {
    pub kept: bool,
    pub source: String,
    pub mode: String,
    pub placed: usize,
    pub unplaced: usize,
    pub note: String,
    pub phrase_status: String,
    pub phrases_external: usize,
    pub phrase_warning: String,
}

pub fn setup(request: &SetupRequest) -> Result<Report, String> {
    let probes = probe_lines();
    let (inventory_text, desktop_dirs) = load_inventory(request)?;
    let inventory = parse_inventory(&inventory_text)?;
    let recommendations = recommendation_lines(&inventory);
    let previous = read_config(&request.config_dir.join("config.json"));
    let command = if request.daemon.is_some() {
        fallback_command(&previous)
    } else {
        Vec::new()
    };
    let built = produce(
        request,
        &inventory,
        &inventory_text,
        &command,
        &desktop_dirs,
    );
    let commit = commit(&request.data_dir, built)?;
    write_config(request, &previous)?;
    if !commit.kept && request.restart {
        try_restart();
    }
    Ok(Report {
        probes,
        recommendations,
        placed: commit.placed,
        unplaced: commit.unplaced,
        mode: commit.mode,
        source: commit.source,
        kept: commit.kept,
        note: commit.note,
        phrase_status: commit.phrase_status,
        phrases_external: commit.phrases_external,
        phrase_warning: commit.phrase_warning,
    })
}

pub fn commit(data_dir: &Path, built: Result<Bundle, String>) -> Result<Commit, String> {
    match built {
        Ok(bundle) => {
            let source = bundle.source.clone();
            let mode = bundle.mode.clone();
            let placed = bundle.placed;
            let unplaced = bundle.unplaced;
            swap_all(&[
                (data_dir.join("inventory.json"), bundle.inventory),
                (data_dir.join("graph.json"), bundle.graph),
                (data_dir.join("words.json"), bundle.words),
                (data_dir.join("key-maps.json"), bundle.key_maps),
            ])?;
            Ok(Commit {
                kept: false,
                source,
                mode,
                placed,
                unplaced,
                note: String::new(),
                phrase_status: bundle.phrase_status,
                phrases_external: bundle.phrases_external,
                phrase_warning: bundle.phrase_warning,
            })
        }
        Err(err) => {
            if data_dir.join("graph.json").is_file() {
                Ok(Commit {
                    kept: true,
                    source: "kept".into(),
                    mode: "kept".into(),
                    placed: 0,
                    unplaced: 0,
                    note: err,
                    phrase_status: "kept".into(),
                    phrases_external: 0,
                    phrase_warning: String::new(),
                })
            } else {
                Err(err)
            }
        }
    }
}

fn produce(
    request: &SetupRequest,
    inventory: &navigator_extract::Inventory,
    inventory_text: &str,
    command: &[String],
    desktop_dirs: &[PathBuf],
) -> Result<Bundle, String> {
    let rules_path = write_rules()?;
    let seed = seed_for(inventory);
    if let Some(daemon) = &request.daemon {
        if let Ok(bundle) = laya_bundle(daemon, inventory, inventory_text, &seed) {
            return seal(
                request,
                inventory,
                finish(
                    bundle.0,
                    bundle.1,
                    bundle.2,
                    inventory,
                    desktop_dirs,
                    request,
                ),
            );
        }
        if !command.is_empty() {
            if let Ok(graph) = run_command(command, inventory_text, &rules_path) {
                if validate(inventory, &graph, RULES.as_bytes(), Mode::Structural).is_ok() {
                    let words = words_json(&merge_seed(words_from_inventory(inventory), &seed));
                    return seal(
                        request,
                        inventory,
                        finish(
                            graph,
                            words,
                            "external".into(),
                            inventory,
                            desktop_dirs,
                            request,
                        ),
                    );
                }
            }
        }
    }
    let harness = keyword_harness(inventory, RULES.as_bytes(), seed)?;
    seal(
        request,
        inventory,
        finish(
            harness.graph,
            words_json(&harness.words),
            harness.source,
            inventory,
            desktop_dirs,
            request,
        ),
    )
}

/// The outside model authors phrases after the graph exists. A missing
/// provider keeps the last `words.json` when there is one. A first install
/// that was going to call Laya (a daemon path) and has no provider fails
/// with that reason. A reference build with no daemon keeps the inventory
/// phrases so a machine without an agent still gets a graph.
fn seal(
    request: &SetupRequest,
    inventory: &navigator_extract::Inventory,
    mut bundle: Bundle,
) -> Result<Bundle, String> {
    let outcome = phrase_plan(request, inventory)?;
    if let Some(text) = outcome.words {
        bundle.words = text;
    }
    bundle.phrase_status = outcome.status;
    bundle.phrases_external = outcome.external;
    bundle.phrase_warning = outcome.warning;
    Ok(bundle)
}

struct PhraseOutcome {
    words: Option<String>,
    status: String,
    external: usize,
    warning: String,
}

fn phrase_plan(
    request: &SetupRequest,
    inventory: &navigator_extract::Inventory,
) -> Result<PhraseOutcome, String> {
    let config = request.config_dir.join("config.json");
    let discovered = discover_ai(Some(&config));
    let Ok(mut ai) = discovered else {
        let failure = discovered.err().unwrap_or_else(|| "no provider".into());
        return keep_phrases(request, &failure, false);
    };
    if let Some(timeout) = request.author_timeout_ms {
        ai.author_timeout_ms = timeout.max(1);
    }
    if let Some(batch) = request.phrase_batch {
        ai.batch = batch.max(1);
    }
    let authored = author_in_batches(&ai, inventory, |line| eprintln!("{line}"));
    let warning = authored.errors.join("; ");
    if !authored.words.is_empty() {
        let external = authored.words.len();
        let words = merge_authored(words_from_inventory(inventory), authored.words);
        let status = if warning.is_empty() {
            "authored"
        } else {
            "partial"
        };
        return Ok(PhraseOutcome {
            words: Some(words_json(&words)),
            status: status.into(),
            external,
            warning,
        });
    }
    let failure = if warning.is_empty() {
        "phrase authoring returned no phrases".into()
    } else {
        warning
    };
    keep_phrases(request, &failure, true)
}

fn keep_phrases(
    request: &SetupRequest,
    failure: &str,
    attempted: bool,
) -> Result<PhraseOutcome, String> {
    let cache = request.data_dir.join("words.json");
    if cache.is_file() {
        let text =
            fs::read_to_string(&cache).map_err(|err| format!("{failure} (phrase cache: {err})"))?;
        let external = external_count(&text);
        let status = if attempted && external == 0 {
            "failed"
        } else if attempted {
            "kept"
        } else if external == 0 {
            "no-provider"
        } else {
            "kept"
        };
        return Ok(PhraseOutcome {
            words: Some(text),
            status: status.into(),
            external,
            warning: failure.to_string(),
        });
    }
    if attempted || request.daemon.is_some() {
        return Ok(PhraseOutcome {
            words: None,
            status: "failed".into(),
            external: 0,
            warning: format!("phrase authoring failed: {failure}"),
        });
    }
    Ok(PhraseOutcome {
        words: None,
        status: "inventory".into(),
        external: 0,
        warning: String::new(),
    })
}

fn external_count(text: &str) -> usize {
    parse_words(text)
        .unwrap_or_default()
        .iter()
        .filter(|word| word.provenance == "external")
        .count()
}

fn finish(
    graph: String,
    words: String,
    source: String,
    inventory: &navigator_extract::Inventory,
    desktop_dirs: &[PathBuf],
    request: &SetupRequest,
) -> Bundle {
    let mode = if validate(inventory, &graph, RULES.as_bytes(), Mode::Strict).is_ok() {
        "strict"
    } else {
        "structural"
    };
    let value: Value = serde_json::from_str(&graph).unwrap_or(json!({}));
    let unplaced = value
        .get("unplaced")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let placed = inventory.actions.len().saturating_sub(unplaced);
    let existing = request.data_dir.join("key-maps.json");
    let maps = key_maps(
        existing.is_file().then_some(existing.as_path()),
        desktop_dirs,
    )
    .unwrap_or_else(|_| "{}\n".into());
    Bundle {
        inventory: canonical_json(inventory).unwrap_or_default(),
        graph,
        words,
        key_maps: maps,
        source,
        mode: mode.into(),
        placed,
        unplaced,
        phrase_status: "inventory".into(),
        phrases_external: 0,
        phrase_warning: String::new(),
    }
}

fn laya_bundle(
    daemon: &Path,
    inventory: &navigator_extract::Inventory,
    inventory_text: &str,
    seed: &[Word],
) -> Result<(String, String, String), String> {
    let dir = std::env::temp_dir().join(format!(
        "navigator-laya-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let inventory_path = dir.join("inventory.json");
    let out = dir.join("graph.json");
    let words = dir.join("words.json");
    let seed_path = dir.join("seed.json");
    fs::write(&inventory_path, inventory_text).map_err(|err| err.to_string())?;
    fs::write(&seed_path, words_json(seed)).map_err(|err| err.to_string())?;
    let output = Command::new(daemon)
        .arg("harness")
        .arg("--inventory")
        .arg(&inventory_path)
        .arg("--out")
        .arg(&out)
        .arg("--words")
        .arg(&words)
        .arg("--seed")
        .arg(&seed_path)
        .output()
        .map_err(|err| format!("laya harness: {err}"))?;
    let result = if output.status.success() {
        let graph = fs::read_to_string(&out).map_err(|err| err.to_string())?;
        validate(inventory, &graph, RULES.as_bytes(), Mode::Structural)?;
        let words = fs::read_to_string(&words).map_err(|err| err.to_string())?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let source = stderr
            .split("harness source ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or("laya")
            .to_string();
        Ok((graph, words, source))
    } else {
        Err(format!(
            "laya harness exited {}",
            output.status.code().unwrap_or(1)
        ))
    };
    let _ = fs::remove_dir_all(&dir);
    result
}

fn seed_for(inventory: &navigator_extract::Inventory) -> Vec<Word> {
    let words = parse_words(SEED_WORDS).unwrap_or_default();
    words
        .into_iter()
        .filter(|word| {
            inventory
                .actions
                .iter()
                .any(|action| action.id == word.action_id)
        })
        .collect()
}

fn merge_seed(generated: Vec<Word>, seed: &[Word]) -> Vec<Word> {
    navigator_graph::merge_words(generated, seed.to_vec())
}

fn write_rules() -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!("navigator-rules-{}.md", std::process::id()));
    fs::write(&path, RULES).map_err(|err| format!("writing rules: {err}"))?;
    Ok(path)
}

fn load_inventory(request: &SetupRequest) -> Result<(String, Vec<PathBuf>), String> {
    if let Some(path) = &request.inventory_file {
        let text =
            fs::read_to_string(path).map_err(|err| format!("reading {}: {err}", path.display()))?;
        return Ok((text, Vec::new()));
    }
    if let Some(root) = &request.fixture {
        let (machine, vet) = FixtureMachine::open(root)?;
        let inventory = extract(&machine as &dyn Machine, &vet as &dyn Vet)?;
        let text = canonical_json(&inventory)?;
        return Ok((text, fixture_desktop_dirs(root)));
    }
    let vet = navigator_extract::PythonVet::discover(None)?;
    let inventory = extract(&LiveMachine, &vet as &dyn Vet)?;
    let text = canonical_json(&inventory)?;
    Ok((text, live_desktop_dirs()))
}

fn fixture_desktop_dirs(root: &Path) -> Vec<PathBuf> {
    [
        "applications",
        "data-dirs/usr-local/share/applications",
        "data-dirs/usr/share/applications",
    ]
    .into_iter()
    .map(|relative| root.join(relative))
    .collect()
}

fn live_desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("XDG_DATA_HOME") {
        dirs.push(PathBuf::from(home).join("applications"));
    } else if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for dir in std::env::split_paths(&data_dirs) {
        dirs.push(dir.join("applications"));
    }
    dirs
}

fn read_config(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}))
}

fn fallback_command(config: &Value) -> Vec<String> {
    match config
        .get("fallback")
        .and_then(|block| block.get("command"))
    {
        Some(Value::String(text)) => text
            .split_whitespace()
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn write_config(request: &SetupRequest, previous: &Value) -> Result<(), String> {
    let path = request.config_dir.join("config.json");
    fs::create_dir_all(&request.config_dir)
        .map_err(|err| format!("creating {}: {err}", request.config_dir.display()))?;
    let mut value = if request.rebuild && previous.get("checkpoint").is_some() {
        previous.clone()
    } else if previous.get("fallback").is_some() || previous.get("checkpoint").is_some() {
        previous.clone()
    } else {
        json!({
            "model": "classic",
            "checkpoint": "english",
            "intra_op_threads": request.intra_op_threads.unwrap_or(3),
            "inter_op_threads": 1,
            "question_timeout_ms": 2500,
            "fallback": {
                "command": "",
                "url": "",
                "timeout_ms": 60000
            }
        })
    };
    if value.get("fallback").is_none() {
        value["fallback"] = json!({ "command": "", "url": "", "timeout_ms": 60000 });
    }
    if value.get("checkpoint").is_none() {
        value["checkpoint"] = json!("english");
    }
    if let Some(directory) = &request.model_directory {
        value["model_directory"] = json!(directory);
    }
    value["inventory_path"] = json!(request.data_dir.join("inventory.json"));
    value["graph_path"] = json!(request.data_dir.join("graph.json"));
    value["words_path"] = json!(request.data_dir.join("words.json"));
    value["key_maps_path"] = json!(request.data_dir.join("key-maps.json"));
    let mut text = serde_json::to_string_pretty(&value).map_err(|err| format!("config: {err}"))?;
    text.push('\n');
    fs::write(&path, text).map_err(|err| format!("writing {}: {err}", path.display()))
}

fn try_restart() {
    let _ = Command::new("systemctl")
        .args(["--user", "try-restart", "omarchy-voice-navigator.service"])
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../navigator-extract/tests/fixtures/placeholder")
    }

    #[test]
    fn setup_writes_a_reference_graph_and_keeps_a_later_failure() {
        let root = std::env::temp_dir().join(format!("navigator-setup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let config_dir = root.join("config");
        let data_dir = root.join("data");
        let report = setup(&SetupRequest {
            fixture: Some(fixture()),
            inventory_file: None,
            config_dir: config_dir.clone(),
            data_dir: data_dir.clone(),
            rebuild: false,
            daemon: None,
            restart: false,
            model_directory: None,
            intra_op_threads: None,
            author_timeout_ms: None,
            phrase_batch: None,
        })
        .unwrap();
        assert!(!report.kept);
        assert_eq!(report.source, "reference");
        assert!(report.mode == "strict" || report.mode == "structural");
        assert!(report
            .probes
            .iter()
            .any(|line| line.contains("playerctl") && line.contains("recommended")));
        let config: Value =
            serde_json::from_str(&fs::read_to_string(config_dir.join("config.json")).unwrap())
                .unwrap();
        assert_eq!(config["checkpoint"], "english");
        assert_eq!(config["fallback"]["command"], "");
        assert_eq!(config["fallback"]["url"], "");
        assert!(data_dir.join("graph.json").is_file());
        assert!(data_dir.join("words.json").is_file());
        let maps: Value =
            serde_json::from_str(&fs::read_to_string(data_dir.join("key-maps.json")).unwrap())
                .unwrap();
        assert!(maps["maps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["provenance"] == "user"));

        let mut edited = config;
        edited["checkpoint"] = json!("multilingual");
        edited["fallback"]["command"] = json!("/tmp/navigator-fallback-not-run");
        fs::write(
            config_dir.join("config.json"),
            serde_json::to_string_pretty(&edited).unwrap(),
        )
        .unwrap();
        let again = setup(&SetupRequest {
            fixture: Some(fixture()),
            inventory_file: None,
            config_dir: config_dir.clone(),
            data_dir: data_dir.clone(),
            rebuild: true,
            daemon: None,
            restart: false,
            model_directory: None,
            intra_op_threads: None,
            author_timeout_ms: None,
            phrase_batch: None,
        })
        .unwrap();
        assert_eq!(again.source, "reference");
        let kept: Value =
            serde_json::from_str(&fs::read_to_string(config_dir.join("config.json")).unwrap())
                .unwrap();
        assert_eq!(kept["checkpoint"], "multilingual");
        assert_eq!(
            kept["fallback"]["command"],
            "/tmp/navigator-fallback-not-run"
        );

        fs::write(data_dir.join("graph.json"), "last-good").unwrap();
        let kept_graph = commit(&data_dir, Err("rebuild failed".into())).unwrap();
        assert!(kept_graph.kept);
        assert_eq!(
            fs::read_to_string(data_dir.join("graph.json")).unwrap(),
            "last-good"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_configured_command_supplies_the_graph_when_laya_is_missing() {
        let root = std::env::temp_dir().join(format!("navigator-fallback-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let config_dir = root.join("config");
        let data_dir = root.join("data");
        let first = setup(&SetupRequest {
            fixture: Some(fixture()),
            inventory_file: None,
            config_dir: config_dir.clone(),
            data_dir: data_dir.clone(),
            rebuild: false,
            daemon: None,
            restart: false,
            model_directory: None,
            intra_op_threads: None,
            author_timeout_ms: None,
            phrase_batch: None,
        })
        .unwrap();
        assert_eq!(first.source, "reference");
        let graph = fs::read_to_string(data_dir.join("graph.json")).unwrap();
        let script = root.join("fallback.sh");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\ncat >/dev/null\ncat '{}'\n",
                data_dir.join("reference.json").display()
            ),
        )
        .unwrap();
        fs::write(data_dir.join("reference.json"), &graph).unwrap();
        let _ = Command::new("chmod").arg("+x").arg(&script).status();
        let mut config: Value =
            serde_json::from_str(&fs::read_to_string(config_dir.join("config.json")).unwrap())
                .unwrap();
        config["fallback"]["command"] = json!(script.display().to_string());
        fs::write(
            config_dir.join("config.json"),
            serde_json::to_string_pretty(&config).unwrap(),
        )
        .unwrap();
        let report = setup(&SetupRequest {
            fixture: Some(fixture()),
            inventory_file: None,
            config_dir,
            data_dir: data_dir.clone(),
            rebuild: true,
            daemon: Some(PathBuf::from("/no/such/navigator-daemon")),
            restart: false,
            model_directory: None,
            intra_op_threads: None,
            author_timeout_ms: None,
            phrase_batch: None,
        })
        .unwrap();
        assert_eq!(report.source, "external");
        assert!(!report.kept);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_timed_out_author_is_a_failed_phrase_status() {
        let root =
            std::env::temp_dir().join(format!("navigator-author-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let config_dir = root.join("config");
        let data_dir = root.join("data");
        fs::create_dir_all(&config_dir).unwrap();
        let script = root.join("sleep.sh");
        fs::write(&script, "#!/bin/sh\nsleep 5\n").unwrap();
        let config = json!({
            "ai": {"command": ["sh", script.display().to_string()]}
        });
        fs::write(
            config_dir.join("config.json"),
            serde_json::to_string(&config).unwrap(),
        )
        .unwrap();
        let report = setup(&SetupRequest {
            fixture: Some(fixture()),
            inventory_file: None,
            config_dir,
            data_dir: data_dir.clone(),
            rebuild: false,
            daemon: None,
            restart: false,
            model_directory: None,
            intra_op_threads: None,
            author_timeout_ms: Some(200),
            phrase_batch: Some(80),
        })
        .unwrap();
        assert_eq!(report.phrase_status, "failed");
        assert_eq!(report.phrases_external, 0);
        assert!(
            report.phrase_warning.contains("timed out"),
            "{}",
            report.phrase_warning
        );
        assert!(data_dir.join("graph.json").is_file());
        let _ = fs::remove_dir_all(&root);
    }
}
