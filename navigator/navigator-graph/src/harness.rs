//! Laya harness placement on top of the reference tree builder.
//!
//! A decider answers the category choice, the salience score, and the
//! shared-branch noul. The keyword decider is the offline stand-in: it
//! repeats the keyword table, so the graph is the strict reference.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use navigator_extract::{keyword_group, Action, Inventory};
use serde_json::{json, Value};

use crate::tree::build_reference_ordered;
use crate::validate::{validate, Mode};
use crate::words::{apply_laya, merge_words, words_from_inventory, Word};

const GROUPS: &[&str] = &[
    "applications",
    "window",
    "workspace",
    "volume",
    "playback",
    "display",
    "network",
    "session",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub action_id: String,
    pub category: String,
    pub salience: i64,
    pub branch: u32,
}

#[derive(Debug, Clone)]
pub struct HarnessOutput {
    pub graph: String,
    pub words: Vec<Word>,
    pub answers: Vec<Value>,
    /// `reference` when the decider matched the keyword table, `laya` when a
    /// category moved a classify action, `external` when the fallback wrote it.
    pub source: String,
    /// True only when the external command supplied the graph.
    pub fallback_used: bool,
}

pub trait Decider {
    fn category(&mut self, action: &Action) -> String;
    fn salience(&mut self, action: &Action) -> f64;
    fn same_branch(&mut self, action: &Action, previous: &Action) -> bool;
    /// `None` when this decider does not accept or reject phrases.
    fn phrase_names(&mut self, phrase: &str, action: &Action) -> Option<bool>;
}

#[derive(Debug, Default)]
pub struct KeywordDecider;

impl Decider for KeywordDecider {
    fn category(&mut self, action: &Action) -> String {
        keyword_category(action)
    }

    fn salience(&mut self, _action: &Action) -> f64 {
        0.0
    }

    fn same_branch(&mut self, _action: &Action, _previous: &Action) -> bool {
        true
    }

    fn phrase_names(&mut self, _phrase: &str, _action: &Action) -> Option<bool> {
        None
    }
}

pub fn keyword_harness(
    inventory: &Inventory,
    rules: &[u8],
    seed: Vec<Word>,
) -> Result<HarnessOutput, String> {
    run_harness(
        inventory,
        rules,
        &mut KeywordDecider,
        seed,
        None,
        None,
        true,
    )
}

pub fn run_harness(
    inventory: &Inventory,
    rules: &[u8],
    decider: &mut dyn Decider,
    seed: Vec<Word>,
    fallback: Option<&[String]>,
    rules_path: Option<&Path>,
    keyword_table: bool,
) -> Result<HarnessOutput, String> {
    let (placements, answers) = place(inventory, decider, keyword_table);
    let (graph, source, fallback_used) =
        match graph_from_placements(inventory, rules, &placements, keyword_table) {
            Ok(graph) => {
                let source = if !keyword_table {
                    "laya"
                } else if same_as_keyword(inventory, &placements) {
                    "reference"
                } else {
                    "laya"
                };
                (graph, source.to_string(), false)
            }
            Err(err) => {
                let Some(command) = fallback else {
                    return Err(err);
                };
                let path = rules_path.ok_or("fallback needs the rulebook path")?;
                let inventory_json = serde_json::to_string(inventory)
                    .map_err(|err| format!("inventory json: {err}"))?;
                let text = run_command(command, &inventory_json, path)?;
                validate(inventory, &text, rules, Mode::Structural)
                    .map_err(|err| format!("fallback graph failed structural validation: {err}"))?;
                (text, "external".to_string(), true)
            }
        };
    let generated = phrase_candidates(inventory);
    let (asked, accepted) = phrase_votes(inventory, decider, &generated);
    let words = merge_words(apply_laya(generated, &asked, &accepted), seed);
    Ok(HarnessOutput {
        graph,
        words,
        answers,
        source,
        fallback_used,
    })
}

pub fn accept_or_fallback(
    inventory: &Inventory,
    graph: &str,
    rules: &[u8],
    fallback: Option<&[String]>,
    rules_path: Option<&Path>,
) -> Result<String, String> {
    if validate(inventory, graph, rules, Mode::Structural).is_ok() {
        return Ok(graph.to_string());
    }
    let Some(command) = fallback else {
        return Err("graph failed structural validation".into());
    };
    let path = rules_path.ok_or("fallback needs the rulebook path")?;
    let inventory_json =
        serde_json::to_string(inventory).map_err(|err| format!("inventory json: {err}"))?;
    let text = run_command(command, &inventory_json, path)?;
    validate(inventory, &text, rules, Mode::Structural)
        .map_err(|err| format!("fallback graph failed structural validation: {err}"))?;
    Ok(text)
}

pub fn run_command(
    argv: &[String],
    inventory_json: &str,
    rules_path: &Path,
) -> Result<String, String> {
    if argv.is_empty() {
        return Err("fallback command is empty".into());
    }
    let mut command = Command::new(&argv[0]);
    // The rulebook path is the first argument. The inventory JSON is stdin.
    command.arg(rules_path);
    if argv.len() > 1 {
        command.args(&argv[1..]);
    }
    command.stdin(std::process::Stdio::piped());
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|err| format!("fallback {}: {err}", argv[0]))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let _ = stdin.write_all(inventory_json.as_bytes());
    }
    let output = child
        .wait_with_output()
        .map_err(|err| format!("fallback {}: {err}", argv[0]))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "fallback {} exited {}: {err}",
            argv[0],
            output.status.code().unwrap_or(1)
        ));
    }
    String::from_utf8(output.stdout).map_err(|err| format!("fallback stdout: {err}"))
}

fn place(
    inventory: &Inventory,
    decider: &mut dyn Decider,
    keyword_table: bool,
) -> (Vec<Placement>, Vec<Value>) {
    let mut answers = Vec::new();
    let mut by_category: BTreeMap<String, Vec<(String, i64)>> = BTreeMap::new();
    for action in &inventory.actions {
        if action.list.is_some() {
            by_category
                .entry(action.group.clone())
                .or_default()
                .push((action.id.clone(), 0));
            continue;
        }
        let raw = decider.category(action);
        let category = if GROUPS.contains(&raw.as_str()) {
            raw.clone()
        } else if keyword_table {
            keyword_category(action)
        } else {
            "unclassified".to_string()
        };
        if category == "unclassified" {
            let score = decider.salience(action);
            answers.push(json!({
                "action_id": action.id,
                "qtype": "choice",
                "question": "Which category does `item` belong to?",
                "label": raw,
                "taken": "unclassified",
            }));
            answers.push(json!({
                "action_id": action.id,
                "qtype": "score",
                "question": "How often does `item` come up?",
                "score": score,
                "taken": 0,
            }));
            continue;
        }
        answers.push(json!({
            "action_id": action.id,
            "qtype": "choice",
            "question": "Which category does `item` belong to?",
            "label": raw,
            "taken": category,
        }));
        let score = decider.salience(action);
        let salience = if score.is_finite() {
            (score * 10_000.0).round() as i64
        } else {
            0
        };
        answers.push(json!({
            "action_id": action.id,
            "qtype": "score",
            "question": "How often does `item` come up?",
            "score": score,
            "taken": salience,
        }));
        by_category
            .entry(category)
            .or_default()
            .push((action.id.clone(), salience));
    }
    let mut placements = Vec::new();
    for (category, mut rows) in by_category {
        rows.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
        let mut branch = 0u32;
        let mut count = 0u32;
        let mut previous: Option<String> = None;
        for (id, salience) in rows {
            let action = inventory.actions.iter().find(|action| action.id == id);
            if count == 5 {
                branch += 1;
                count = 0;
            } else if let (Some(prev_id), Some(action)) = (previous.clone(), action) {
                if let Some(prev) = inventory.actions.iter().find(|item| item.id == prev_id) {
                    if action.list.is_none() && !decider.same_branch(action, prev) {
                        branch += 1;
                        count = 0;
                        answers.push(json!({
                            "action_id": action.id,
                            "qtype": "noul",
                            "question": "Does `item` belong on the same branch as `previous`?",
                            "previous": prev_id,
                            "taken": false,
                        }));
                    } else if action.list.is_none() {
                        answers.push(json!({
                            "action_id": action.id,
                            "qtype": "noul",
                            "question": "Does `item` belong on the same branch as `previous`?",
                            "previous": prev_id,
                            "taken": true,
                        }));
                    }
                }
            }
            placements.push(Placement {
                action_id: id.clone(),
                category: category.clone(),
                salience,
                branch,
            });
            count += 1;
            previous = Some(id);
        }
    }
    (placements, answers)
}

fn phrase_candidates(inventory: &Inventory) -> Vec<crate::words::Word> {
    // Inventory phrases only. Laya does not author phrases. The outside model
    // writes the rest into the phrase cache at install time.
    words_from_inventory(inventory)
}

fn phrase_votes(
    _inventory: &Inventory,
    _decider: &mut dyn Decider,
    words: &[crate::words::Word],
) -> (BTreeSet<(String, String)>, BTreeSet<(String, String)>) {
    // A phrase owned by two actions is dropped. Laya is not asked to pick.
    let mut owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for word in words {
        let ids = owners.entry(word.phrase.clone()).or_default();
        if !ids.contains(&word.action_id) {
            ids.push(word.action_id.clone());
        }
    }
    let mut asked = BTreeSet::new();
    let accepted = BTreeSet::new();
    for word in words {
        let Some(ids) = owners.get(&word.phrase) else {
            continue;
        };
        if ids.len() >= 2 {
            asked.insert((word.phrase.clone(), word.action_id.clone()));
        }
    }
    (asked, accepted)
}

fn graph_from_placements(
    inventory: &Inventory,
    rules: &[u8],
    placements: &[Placement],
    keyword_table: bool,
) -> Result<String, String> {
    if !keyword_table {
        let order: Vec<(String, i64, u32)> = placements
            .iter()
            .map(|row| (row.action_id.clone(), row.salience, row.branch))
            .collect();
        let mut assigned = BTreeMap::new();
        for row in placements {
            if GROUPS.contains(&row.category.as_str()) {
                assigned.insert(row.action_id.clone(), row.category.clone());
            }
        }
        let graph = crate::build_assigned(inventory, rules, &order, &assigned)?;
        validate(inventory, &graph, rules, Mode::Structural)?;
        return Ok(graph);
    }
    let mut owned = inventory.clone();
    if !same_as_keyword(inventory, placements) {
        for action in &mut owned.actions {
            if action.list.is_some() {
                continue;
            }
            let Some(placement) = placements.iter().find(|row| row.action_id == action.id) else {
                continue;
            };
            if GROUPS.contains(&placement.category.as_str())
                && placement.category != keyword_category(action)
            {
                action.group = placement.category.clone();
                action.list = Some("menu".into());
            }
        }
    }
    let order: Vec<(String, i64, u32)> = placements
        .iter()
        .map(|row| (row.action_id.clone(), row.salience, row.branch))
        .collect();
    let use_order = placements
        .iter()
        .any(|row| row.salience != 0 || row.branch != 0);
    let graph = if use_order {
        build_reference_ordered(&owned, rules, &order)?
    } else {
        build_reference_ordered(&owned, rules, &[])?
    };
    validate(inventory, &graph, rules, Mode::Structural)?;
    Ok(graph)
}

fn same_as_keyword(inventory: &Inventory, placements: &[Placement]) -> bool {
    inventory.actions.iter().all(|action| {
        let Some(placement) = placements.iter().find(|row| row.action_id == action.id) else {
            return false;
        };
        if action.list.is_some() {
            placement.category == action.group
        } else {
            placement.category == keyword_category(action)
        }
    })
}

fn keyword_category(action: &Action) -> String {
    if action.list.is_some() {
        return action.group.clone();
    }
    if let Some(category) = action.category.as_deref() {
        if GROUPS.contains(&category) {
            return category.to_string();
        }
    }
    keyword_group(action.argv_view(), &action.summary)
        .unwrap_or("session")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::best_match;
    use crate::RULES;
    use navigator_extract::parse_inventory;

    #[test]
    fn the_keyword_decider_matches_the_strict_reference() {
        let inventory = parse_inventory(include_str!("../tests/fixtures/reference_host.json")).unwrap();
        let reference = crate::build_reference(&inventory, RULES.as_bytes()).unwrap();
        let harness = keyword_harness(&inventory, RULES.as_bytes(), Vec::new()).unwrap();
        assert_eq!(harness.source, "reference");
        assert_eq!(harness.graph, reference);
        assert!(harness
            .words
            .iter()
            .any(|word| word.provenance == "generated"));
        assert!(!harness.fallback_used);
    }

    struct Abstain;

    impl Decider for Abstain {
        fn category(&mut self, _action: &Action) -> String {
            "none".into()
        }
        fn salience(&mut self, _action: &Action) -> f64 {
            0.0
        }
        fn same_branch(&mut self, _action: &Action, _previous: &Action) -> bool {
            true
        }
        fn phrase_names(&mut self, _phrase: &str, _action: &Action) -> Option<bool> {
            Some(false)
        }
    }

    #[test]
    fn without_the_keyword_table_an_abstention_is_unplaced() {
        let inventory = parse_inventory(include_str!("../tests/fixtures/reference_host.json")).unwrap();
        let harness = run_harness(
            &inventory,
            RULES.as_bytes(),
            &mut Abstain,
            Vec::new(),
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(harness.source, "laya");
        assert!(!harness.fallback_used);
        let graph: serde_json::Value = serde_json::from_str(&harness.graph).unwrap();
        let unplaced: Vec<_> = graph["unplaced"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["action_id"].as_str())
            .collect();
        assert!(unplaced.contains(&"display.wtype.k.f"));
        assert!(unplaced.contains(&"playback.wtype.k.space"));
        assert!(harness.words.iter().all(|word| word.provenance != "user"));
        assert!(harness.words.iter().all(|word| word.provenance != "laya"));
    }

    #[test]
    fn a_failed_graph_uses_the_fallback_command() {
        let inventory = parse_inventory(include_str!("../tests/fixtures/reference_host.json")).unwrap();
        let reference = crate::build_reference(&inventory, RULES.as_bytes()).unwrap();
        let path = std::env::temp_dir().join("navigator-fallback-graph.json");
        let script = std::env::temp_dir().join("navigator-fallback.sh");
        std::fs::write(&path, &reference).unwrap();
        std::fs::write(&script, format!("#!/bin/sh\ncat '{}'\n", path.display())).unwrap();
        let mut perm = std::fs::metadata(&script).unwrap().permissions();
        use std::os::unix::fs::PermissionsExt;
        perm.set_mode(0o755);
        std::fs::set_permissions(&script, perm).unwrap();
        let command = vec![script.display().to_string()];
        let accepted = accept_or_fallback(
            &inventory,
            "{",
            RULES.as_bytes(),
            Some(&command),
            Some(Path::new("docs/GRAPH-RULES.md")),
        )
        .unwrap();
        assert_eq!(accepted, reference);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&script);
    }

    #[test]
    fn generated_phrases_stay_when_the_keyword_decider_is_silent() {
        let inventory = parse_inventory(include_str!("../tests/fixtures/reference_host.json")).unwrap();
        let harness = keyword_harness(&inventory, RULES.as_bytes(), Vec::new()).unwrap();
        let hit = best_match("open obsidian", &harness.words).unwrap();
        assert_eq!(hit.provenance, "generated");
        assert_eq!(hit.action_id, "applications.gtklaunch.obsidiandesktop");
    }
}
