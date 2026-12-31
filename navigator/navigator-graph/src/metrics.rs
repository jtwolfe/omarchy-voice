//! Comparison of a candidate graph with the strict reference.
//!
//! Tree edit distance is Selkow's constrained distance on ordered trees:
//! cost 1 to insert a node, 1 to delete a node, and 1 to relabel a node.
//! It uses the same costs as the Zhang-Shasha metric in `docs/GRAPH-BUILD-EVAL.md`.

use navigator_extract::Inventory;
use serde_json::{json, Value};

use crate::validate::{validate, Mode};
use crate::words::{best_match, Word};
use crate::RULES;

#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub leaf_placement: f64,
    pub tree_edit_distance: usize,
    pub tree_edit_ratio: f64,
    pub path_agreement: f64,
    pub traversal_reference: f64,
    pub traversal_candidate: f64,
    pub abstain_reference: f64,
    pub abstain_candidate: f64,
    pub validator_reference: u8,
    pub validator_candidate: u8,
}

#[derive(Debug, Clone)]
pub struct Utterance {
    pub id: String,
    pub split: String,
    pub utterance: String,
    pub gold_disposition: String,
    pub gold_argv: Option<Vec<String>>,
    pub gold_reason: Option<String>,
}

pub fn compare(
    inventory: &Inventory,
    reference: &str,
    candidate: &str,
    words: &[Word],
    utterances: &[Utterance],
) -> Result<Metrics, String> {
    let reference_value: Value =
        serde_json::from_str(reference).map_err(|err| format!("reference graph: {err}"))?;
    let candidate_value: Value =
        serde_json::from_str(candidate).map_err(|err| format!("candidate graph: {err}"))?;
    let leaf = leaf_agreement(inventory, &reference_value, &candidate_value);
    let distance = tree_edit_distance(&reference_value, &candidate_value);
    let nodes = reference_value["nodes"]
        .as_object()
        .map(|nodes| nodes.len())
        .unwrap_or(1)
        .max(1);
    let worked: Vec<&Utterance> = utterances
        .iter()
        .filter(|row| row.split == "worked")
        .collect();
    let held: Vec<&Utterance> = utterances
        .iter()
        .filter(|row| row.split == "heldout")
        .collect();
    let path = agreement(
        &worked,
        inventory,
        &reference_value,
        &candidate_value,
        words,
    );
    let traversal_reference = accuracy(&held, inventory, &reference_value, words);
    let traversal_candidate = accuracy(&held, inventory, &candidate_value, words);
    let abstain_reference = abstain(&held, inventory, &reference_value, words);
    let abstain_candidate = abstain(&held, inventory, &candidate_value, words);
    let validator_reference =
        u8::from(validate(inventory, reference, RULES.as_bytes(), Mode::Strict).is_ok());
    let validator_candidate =
        u8::from(validate(inventory, candidate, RULES.as_bytes(), Mode::Structural).is_ok());
    Ok(Metrics {
        leaf_placement: leaf,
        tree_edit_distance: distance,
        tree_edit_ratio: distance as f64 / nodes as f64,
        path_agreement: path,
        traversal_reference,
        traversal_candidate,
        abstain_reference,
        abstain_candidate,
        validator_reference,
        validator_candidate,
    })
}

pub fn metrics_json(
    metrics: &Metrics,
    rules_sha: &str,
    inventory_sha: &str,
    checkpoint: &str,
) -> String {
    let mut text = serde_json::to_string_pretty(&json!({
        "rules_sha256": rules_sha,
        "inventory_sha256": inventory_sha,
        "checkpoint": checkpoint,
        "tree_edit_algorithm": "selkow",
        "leaf_placement_agreement": metrics.leaf_placement,
        "tree_edit_distance": metrics.tree_edit_distance,
        "tree_edit_ratio": metrics.tree_edit_ratio,
        "path_agreement": metrics.path_agreement,
        "traversal_accuracy_reference": metrics.traversal_reference,
        "traversal_accuracy_candidate": metrics.traversal_candidate,
        "abstain_rate_reference": metrics.abstain_reference,
        "abstain_rate_candidate": metrics.abstain_candidate,
        "validator_pass_reference": metrics.validator_reference,
        "validator_pass_candidate": metrics.validator_candidate,
    }))
    .unwrap_or_else(|_| "{}".into());
    text.push('\n');
    text
}

pub fn tree_edit_distance(reference: &Value, candidate: &Value) -> usize {
    if reference == candidate {
        return 0;
    }
    let left = tree_of(reference);
    let right = tree_of(candidate);
    node_distance(&left, &right)
}

fn leaf_agreement(inventory: &Inventory, reference: &Value, candidate: &Value) -> f64 {
    if inventory.actions.is_empty() {
        return 1.0;
    }
    let same = inventory
        .actions
        .iter()
        .filter(|action| category_of(reference, &action.id) == category_of(candidate, &action.id))
        .count();
    same as f64 / inventory.actions.len() as f64
}

fn agreement(
    rows: &[&Utterance],
    inventory: &Inventory,
    reference: &Value,
    candidate: &Value,
    words: &[Word],
) -> f64 {
    if rows.is_empty() {
        return 1.0;
    }
    let same = rows
        .iter()
        .filter(|row| {
            walk(inventory, reference, words, &row.utterance)
                == walk(inventory, candidate, words, &row.utterance)
        })
        .count();
    same as f64 / rows.len() as f64
}

fn accuracy(rows: &[&Utterance], inventory: &Inventory, graph: &Value, words: &[Word]) -> f64 {
    if rows.is_empty() {
        return 1.0;
    }
    let good = rows
        .iter()
        .filter(|row| gold_hit(row, &walk(inventory, graph, words, &row.utterance)))
        .count();
    good as f64 / rows.len() as f64
}

fn abstain(rows: &[&Utterance], inventory: &Inventory, graph: &Value, words: &[Word]) -> f64 {
    if rows.is_empty() {
        return 0.0;
    }
    let count = rows
        .iter()
        .filter(|row| {
            let outcome = walk(inventory, graph, words, &row.utterance);
            outcome.reason.as_deref() == Some("abstain")
                || outcome.reason.as_deref() == Some("low_confidence")
        })
        .count();
    count as f64 / rows.len() as f64
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Outcome {
    path: Vec<String>,
    disposition: String,
    argv: Option<Vec<String>>,
    reason: Option<String>,
}

fn gold_hit(row: &Utterance, outcome: &Outcome) -> bool {
    if row.gold_disposition == "act" {
        outcome.disposition == "act" && argv_like(outcome.argv.as_deref(), row.gold_argv.as_deref())
    } else {
        outcome.disposition == "handoff"
            && (outcome.reason == row.gold_reason
                || row.gold_reason.as_deref() == Some("abstain")
                    && outcome.reason.as_deref() == Some("abstain"))
    }
}

fn argv_like(got: Option<&[String]>, gold: Option<&[String]>) -> bool {
    match (got, gold) {
        (Some(got), Some(gold)) if got.len() == gold.len() => got
            .iter()
            .zip(gold)
            .all(|(left, right)| left == right || left.contains('{') || right.contains('{')),
        _ => false,
    }
}

fn walk(inventory: &Inventory, graph: &Value, words: &[Word], transcript: &str) -> Outcome {
    let Some(root) = graph.get("root").and_then(Value::as_str) else {
        return handoff(Vec::new(), "engine");
    };
    let Some(hit) = best_match(transcript, words) else {
        return handoff(Vec::new(), "abstain");
    };
    let Some(action) = inventory
        .actions
        .iter()
        .find(|action| action.id == hit.action_id)
    else {
        return handoff(Vec::new(), "abstain");
    };
    let mut path = Vec::new();
    let mut id = root.to_string();
    for _ in 0..8 {
        let Some(node) = graph.get("nodes").and_then(|nodes| nodes.get(&id)) else {
            return handoff(path, "engine");
        };
        let qtype = node.get("type").and_then(Value::as_str).unwrap_or("");
        if qtype == "leaf" {
            path.push(format!("leaf:{}", action.label));
            let argv = action.argv.clone().or_else(|| action.argv_template.clone());
            return Outcome {
                path,
                disposition: "act".into(),
                argv,
                reason: None,
            };
        }
        if let Some(target) = node.get("target").and_then(Value::as_str) {
            if descendants(graph, target)
                .iter()
                .any(|item| item == &action.id)
                || target == format!("leaf/{}", action.id)
            {
                path.push(format!("{qtype}:{}", question_label(node)));
                id = target.to_string();
                continue;
            }
        }
        if let Some(options) = node.get("options").and_then(Value::as_array) {
            let chosen = options.iter().find(|option| {
                let target = option.get("target").and_then(Value::as_str).unwrap_or("");
                target != "abstain"
                    && descendants(graph, target)
                        .iter()
                        .any(|item| item == &action.id)
            });
            if let Some(option) = chosen {
                path.push(format!(
                    "choice:{}",
                    option.get("label").and_then(Value::as_str).unwrap_or("")
                ));
                id = option
                    .get("target")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                continue;
            }
        }
        if let Some(catalog) = node.get("catalog").and_then(Value::as_array) {
            if catalog
                .iter()
                .any(|item| item.as_str() == Some(action.id.as_str()))
            {
                path.push("choice:catalog".into());
                path.push(format!("leaf:{}", action.label));
                let argv = action.argv.clone().or_else(|| action.argv_template.clone());
                return Outcome {
                    path,
                    disposition: "act".into(),
                    argv,
                    reason: None,
                };
            }
        }
        return handoff(path, "abstain");
    }
    handoff(path, "engine")
}

fn handoff(path: Vec<String>, reason: &str) -> Outcome {
    Outcome {
        path,
        disposition: "handoff".into(),
        argv: None,
        reason: Some(reason.into()),
    }
}

fn question_label(node: &Value) -> String {
    node.get("slot")
        .and_then(Value::as_str)
        .or_else(|| node.get("options_from").and_then(Value::as_str))
        .unwrap_or("node")
        .to_string()
}

fn descendants(graph: &Value, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![id.to_string()];
    let mut guard = 0;
    while let Some(current) = stack.pop() {
        guard += 1;
        if guard > 10_000 {
            break;
        }
        let Some(node) = graph.get("nodes").and_then(|nodes| nodes.get(&current)) else {
            continue;
        };
        if let Some(action) = node.get("action_id").and_then(Value::as_str) {
            out.push(action.to_string());
        }
        if let Some(catalog) = node.get("catalog").and_then(Value::as_array) {
            for action in catalog {
                if let Some(action) = action.as_str() {
                    out.push(action.to_string());
                }
            }
        }
        if let Some(target) = node.get("target").and_then(Value::as_str) {
            if target != "abstain" {
                stack.push(target.to_string());
            }
        }
        if let Some(options) = node.get("options").and_then(Value::as_array) {
            for option in options {
                if let Some(target) = option.get("target").and_then(Value::as_str) {
                    if target != "abstain" {
                        stack.push(target.to_string());
                    }
                }
            }
        }
    }
    out
}

fn category_of(graph: &Value, action_id: &str) -> String {
    let unplaced = graph
        .get("unplaced")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .any(|row| row.get("action_id").and_then(Value::as_str) == Some(action_id))
        })
        .unwrap_or(false);
    if unplaced {
        return "unplaced".into();
    }
    let mut current = format!("leaf/{action_id}");
    let mut mapped = None;
    for _ in 0..8 {
        if let Some(group) = group_of_node(graph, &current) {
            mapped = Some(group.to_string());
            break;
        }
        let Some((label, parent)) = parent_of(graph, &current) else {
            break;
        };
        if let Some(group) = group_of_label(&label) {
            mapped = Some(group.to_string());
            break;
        }
        current = parent;
    }
    mapped.unwrap_or_else(|| "unplaced".into())
}

fn group_of_node(graph: &Value, id: &str) -> Option<&'static str> {
    let node = graph.get("nodes")?.get(id)?;
    let question = node.get("question").and_then(Value::as_str)?;
    let topic = question.split('`').next()?.trim();
    let topic = topic.strip_prefix("Which ")?;
    let topic = topic.split(" does ").next()?;
    group_of_label(topic)
}

fn parent_of(graph: &Value, id: &str) -> Option<(String, String)> {
    let nodes = graph.get("nodes")?.as_object()?;
    for (parent, node) in nodes {
        if node.get("target").and_then(Value::as_str) == Some(id) {
            return Some((String::new(), parent.clone()));
        }
        if let Some(options) = node.get("options").and_then(Value::as_array) {
            for option in options {
                if option.get("target").and_then(Value::as_str) == Some(id) {
                    let label = option
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    return Some((label, parent.clone()));
                }
            }
        }
    }
    None
}

fn group_of_label(label: &str) -> Option<&'static str> {
    Some(match label {
        "apps" | "applications" => "applications",
        "windows" | "window" => "window",
        "media" | "playback" => "playback",
        "system" | "session" => "session",
        "workspaces" | "workspace" => "workspace",
        "volume" => "volume",
        "display" => "display",
        "network" => "network",
        _ => return None,
    })
}

#[derive(Clone)]
struct Node {
    label: String,
    children: Vec<Node>,
}

fn tree_of(graph: &Value) -> Node {
    let root = graph
        .get("root")
        .and_then(Value::as_str)
        .unwrap_or("abstain");
    node_at(graph, root)
}

fn node_at(graph: &Value, id: &str) -> Node {
    let Some(node) = graph.get("nodes").and_then(|nodes| nodes.get(id)) else {
        return Node {
            label: id.to_string(),
            children: Vec::new(),
        };
    };
    let qtype = node.get("type").and_then(Value::as_str).unwrap_or("");
    let label = match qtype {
        "leaf" => format!(
            "leaf:{}",
            node.get("action_id").and_then(Value::as_str).unwrap_or("")
        ),
        "score" => format!(
            "score:{}",
            node.get("slot").and_then(Value::as_str).unwrap_or("")
        ),
        "choice" => {
            let labels = node
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .filter_map(|option| option.get("label").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default();
            let from = node
                .get("options_from")
                .and_then(Value::as_str)
                .unwrap_or("");
            format!("choice:{from}:{labels}")
        }
        other => other.to_string(),
    };
    let mut children = Vec::new();
    if let Some(target) = node.get("target").and_then(Value::as_str) {
        if target != "abstain" {
            children.push(node_at(graph, target));
        }
    }
    if let Some(options) = node.get("options").and_then(Value::as_array) {
        for option in options {
            if let Some(target) = option.get("target").and_then(Value::as_str) {
                if target != "abstain" {
                    children.push(node_at(graph, target));
                }
            }
        }
    }
    Node { label, children }
}

fn node_distance(left: &Node, right: &Node) -> usize {
    let relabel = usize::from(left.label != right.label);
    relabel + forest_distance(&left.children, &right.children)
}

fn forest_distance(left: &[Node], right: &[Node]) -> usize {
    let mut dp = vec![vec![0usize; right.len() + 1]; left.len() + 1];
    for i in 1..=left.len() {
        dp[i][0] = dp[i - 1][0] + size(&left[i - 1]);
    }
    for j in 1..=right.len() {
        dp[0][j] = dp[0][j - 1] + size(&right[j - 1]);
    }
    for i in 1..=left.len() {
        for j in 1..=right.len() {
            let delete = dp[i - 1][j] + size(&left[i - 1]);
            let insert = dp[i][j - 1] + size(&right[j - 1]);
            let edit = dp[i - 1][j - 1] + node_distance(&left[i - 1], &right[j - 1]);
            dp[i][j] = delete.min(insert).min(edit);
        }
    }
    dp[left.len()][right.len()]
}

fn size(node: &Node) -> usize {
    1 + node.children.iter().map(size).sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leaf(id: &str) -> Value {
        json!({
            "version": 1,
            "root": format!("leaf/{id}"),
            "nodes": {
                format!("leaf/{id}"): {"type": "leaf", "action_id": id}
            },
            "unplaced": []
        })
    }

    #[test]
    fn identical_graphs_have_distance_zero() {
        let graph = leaf("volume.up");
        assert_eq!(tree_edit_distance(&graph, &graph), 0);
    }

    #[test]
    fn a_relabel_costs_one() {
        let left = leaf("volume.up");
        let right = leaf("volume.down");
        assert_eq!(tree_edit_distance(&left, &right), 1);
    }
}
