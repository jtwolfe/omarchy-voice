//! Strict mode rebuilds the reference tree. Structural mode checks the written tree.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use navigator_extract::Inventory;
use serde_json::{Map, Value};

use crate::{build_reference, choice_id, score_id, GRAPH_SCHEMA};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Strict,
    Structural,
}

pub fn validate(
    inventory: &Inventory,
    graph_text: &str,
    rules: &[u8],
    mode: Mode,
) -> Result<(), String> {
    let value = parse_graph(graph_text)?;
    match mode {
        Mode::Strict => {
            let built = build_reference(inventory, rules)?;
            if built != graph_text {
                return Err(
                    "strict mode: the graph differs from the reference tree rebuilt from the inventory"
                        .into(),
                );
            }
            Ok(())
        }
        Mode::Structural => structural(inventory, &value),
    }
}

fn parse_graph(text: &str) -> Result<Value, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|err| format!("graph is not JSON: {err}"))?;
    let schema: Value = serde_json::from_str(GRAPH_SCHEMA).map_err(|err| err.to_string())?;
    let validator = jsonschema::validator_for(&schema).map_err(|err| err.to_string())?;
    let mut errors = Vec::new();
    for error in validator.iter_errors(&value) {
        errors.push(format!("{error} at {}", error.instance_path));
        if errors.len() == 6 {
            break;
        }
    }
    if errors.is_empty() {
        Ok(value)
    } else {
        Err(errors.join("; "))
    }
}

fn structural(inventory: &Inventory, graph: &Value) -> Result<(), String> {
    let nodes = graph
        .get("nodes")
        .and_then(Value::as_object)
        .ok_or("nodes missing")?;
    let root = graph
        .get("root")
        .and_then(Value::as_str)
        .unwrap_or("abstain");
    let unplaced = graph
        .get("unplaced")
        .and_then(Value::as_array)
        .ok_or("unplaced missing")?;
    if root != "abstain" && !nodes.contains_key(root) {
        return Err(format!("root {root} is not a node"));
    }
    let mut leaf_of: BTreeMap<String, String> = BTreeMap::new();
    for (id, node) in nodes {
        check_id(id, node, nodes)?;
        if node.get("type").and_then(Value::as_str) == Some("leaf") {
            let action = node.get("action_id").and_then(Value::as_str).unwrap_or("");
            if id != &format!("leaf/{action}") {
                return Err(format!("{id} is not the leaf id of {action}"));
            }
            if leaf_of.insert(action.to_string(), id.clone()).is_some() {
                return Err(format!("action {action} has two leaves"));
            }
        }
        if let Some(from) = node.get("options_from").and_then(Value::as_str) {
            let actions = subtree_actions(id, nodes)?;
            let ok = actions.iter().any(|action_id| {
                inventory.actions.iter().any(|action| {
                    action.id == *action_id
                        && match from {
                            "open_windows" => action
                                .argv_view()
                                .iter()
                                .any(|item| item.contains("{window}")),
                            "mpris_players" => action
                                .argv_view()
                                .iter()
                                .any(|item| item.contains("{player}")),
                            "installed_apps" => action.group == "applications",
                            _ => false,
                        }
                })
            });
            if !ok {
                return Err(format!("{id} has {from} without a matching template"));
            }
        }
    }
    parents(nodes)?;
    if root != "abstain" {
        let mut seen = HashSet::new();
        reach(root, nodes, &mut seen)?;
        if seen.len() != nodes.len() {
            return Err("the graph has a node that the root does not reach".into());
        }
        if max_depth(root, nodes, &mut HashSet::new())? > 4 {
            return Err("depth is greater than 4".into());
        }
    } else if !nodes.is_empty() {
        return Err("root abstain still has nodes".into());
    }
    let mut accounted = BTreeSet::new();
    let mut seen_unplaced = BTreeSet::new();
    for row in unplaced {
        let id = row.get("action_id").and_then(Value::as_str).unwrap_or("");
        if !seen_unplaced.insert(id.to_string()) {
            return Err(format!("duplicate unplaced {id}"));
        }
    }
    let catalog_of = catalog_actions(nodes);
    for action in &inventory.actions {
        let leaf = leaf_of.get(&action.id);
        let in_catalog = catalog_of.contains(&action.id);
        let row = unplaced
            .iter()
            .find(|row| row.get("action_id").and_then(Value::as_str) == Some(action.id.as_str()));
        match (leaf, in_catalog, row) {
            (Some(_), true, _) => {
                return Err(format!("{} is both a leaf and a catalog app", action.id))
            }
            (Some(_), false, Some(_)) => {
                return Err(format!("{} is both a leaf and unplaced", action.id))
            }
            (None, true, Some(_)) => {
                return Err(format!("{} is both a catalog app and unplaced", action.id))
            }
            (None, false, None) => {
                return Err(format!("{} is neither a leaf nor unplaced", action.id))
            }
            (Some(leaf_id), false, None) => {
                check_score(action, leaf_id, nodes)?;
                check_group(action, root, nodes)?;
            }
            (None, true, None) => {}
            (None, false, Some(_)) => {}
        }
        accounted.insert(action.id.clone());
    }
    for row in unplaced {
        let id = row.get("action_id").and_then(Value::as_str).unwrap_or("");
        if !accounted.contains(id) {
            return Err(format!("unplaced {id} is not an inventory action"));
        }
    }
    for (id, node) in nodes {
        if node.get("options").is_some() {
            check_options(id, node, inventory)?;
        }
        reject_argv(node, inventory)?;
    }
    Ok(())
}

fn check_id(id: &str, node: &Value, nodes: &Map<String, Value>) -> Result<(), String> {
    match node.get("type").and_then(Value::as_str) {
        Some("choice") => {
            let actions = subtree_actions(id, nodes)?;
            let from = node.get("options_from").and_then(Value::as_str);
            let labels = option_label_list(node);
            let expected = choice_id(from, &actions, &labels);
            if id != expected {
                return Err(format!("{id} is not the choice hash of its subtree"));
            }
        }
        Some("score") => {
            let target = node.get("target").and_then(Value::as_str).unwrap_or("");
            let leaf = nodes
                .get(target)
                .ok_or_else(|| format!("{id} target is missing"))?;
            let action = leaf.get("action_id").and_then(Value::as_str).unwrap_or("");
            let slot = node.get("slot").and_then(Value::as_str).unwrap_or("");
            if id != score_id(action, slot) {
                return Err(format!("{id} is not the score hash of {action}"));
            }
        }
        Some("leaf") => {}
        _ => return Err(format!("{id} has no type")),
    }
    Ok(())
}

fn subtree_actions(id: &str, nodes: &Map<String, Value>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut stack = vec![id.to_string()];
    let mut guard = HashSet::new();
    while let Some(current) = stack.pop() {
        if !guard.insert(current.clone()) {
            return Err(format!("cycle at {current}"));
        }
        let node = nodes
            .get(&current)
            .ok_or_else(|| format!("missing node {current}"))?;
        if let Some(action) = node.get("action_id").and_then(Value::as_str) {
            out.push(action.to_string());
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
        if let Some(catalog) = node.get("catalog").and_then(Value::as_array) {
            for action in catalog {
                if let Some(action) = action.as_str() {
                    out.push(action.to_string());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn parents(nodes: &Map<String, Value>) -> Result<(), String> {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for id in nodes.keys() {
        count.insert(id.clone(), 0);
    }
    for node in nodes.values() {
        for target in child_targets(node) {
            if !nodes.contains_key(&target) {
                return Err(format!("target {target} is not a node"));
            }
            *count.entry(target).or_insert(0) += 1;
        }
    }
    if count.values().any(|parents| *parents > 1) {
        return Err("a node has two parents".into());
    }
    Ok(())
}

fn child_targets(node: &Value) -> Vec<String> {
    let mut targets = Vec::new();
    if let Some(target) = node.get("target").and_then(Value::as_str) {
        if target != "abstain" {
            targets.push(target.to_string());
        }
    }
    if let Some(options) = node.get("options").and_then(Value::as_array) {
        for option in options {
            if let Some(target) = option.get("target").and_then(Value::as_str) {
                if target != "abstain" {
                    targets.push(target.to_string());
                }
            }
        }
    }
    targets
}

fn reach(id: &str, nodes: &Map<String, Value>, seen: &mut HashSet<String>) -> Result<(), String> {
    if !seen.insert(id.to_string()) {
        return Err(format!("cycle at {id}"));
    }
    let Some(node) = nodes.get(id) else {
        return Err(format!("missing node {id}"));
    };
    if let Some(target) = node.get("target").and_then(Value::as_str) {
        if target != "abstain" {
            reach(target, nodes, seen)?;
        }
    }
    if let Some(options) = node.get("options").and_then(Value::as_array) {
        for option in options {
            if let Some(target) = option.get("target").and_then(Value::as_str) {
                if target != "abstain" {
                    reach(target, nodes, seen)?;
                }
            }
        }
    }
    Ok(())
}

fn max_depth(
    id: &str,
    nodes: &Map<String, Value>,
    stack: &mut HashSet<String>,
) -> Result<usize, String> {
    if !stack.insert(id.to_string()) {
        return Err(format!("cycle at {id}"));
    }
    let node = nodes.get(id).ok_or_else(|| format!("missing node {id}"))?;
    let mut best = 0;
    if let Some(target) = node.get("target").and_then(Value::as_str) {
        if target != "abstain" {
            best = best.max(max_depth(target, nodes, stack)?);
        }
    }
    if let Some(options) = node.get("options").and_then(Value::as_array) {
        for option in options {
            if let Some(target) = option.get("target").and_then(Value::as_str) {
                if target != "abstain" {
                    best = best.max(max_depth(target, nodes, stack)?);
                }
            }
        }
    }
    stack.remove(id);
    Ok(1 + best)
}

fn check_score(
    action: &navigator_extract::Action,
    leaf_id: &str,
    nodes: &Map<String, Value>,
) -> Result<(), String> {
    let parent = parent_of(leaf_id, nodes);
    match &action.score {
        Some(slot) => {
            let parent_id =
                parent.ok_or_else(|| format!("{} has a score and no score parent", action.id))?;
            let node = nodes.get(&parent_id).unwrap();
            if node.get("type").and_then(Value::as_str) != Some("score") {
                return Err(format!("{} score parent is not a score node", action.id));
            }
            if node.get("slot").and_then(Value::as_str) != Some(slot.as_str()) {
                return Err(format!("{} score slot does not match", action.id));
            }
        }
        None => {
            if let Some(parent_id) = parent {
                if nodes
                    .get(&parent_id)
                    .and_then(|node| node.get("type"))
                    .and_then(Value::as_str)
                    == Some("score")
                {
                    return Err(format!("{} has a score node and no score slot", action.id));
                }
            }
        }
    }
    Ok(())
}

fn parent_of(id: &str, nodes: &Map<String, Value>) -> Option<String> {
    for (parent, node) in nodes {
        if node.get("target").and_then(Value::as_str) == Some(id) {
            return Some(parent.clone());
        }
        if let Some(options) = node.get("options").and_then(Value::as_array) {
            if options
                .iter()
                .any(|option| option.get("target").and_then(Value::as_str) == Some(id))
            {
                return Some(parent.clone());
            }
        }
    }
    None
}

fn check_group(
    action: &navigator_extract::Action,
    root: &str,
    nodes: &Map<String, Value>,
) -> Result<(), String> {
    let leaf = format!("leaf/{}", action.id);
    let labels = path_labels(root, &leaf, nodes).unwrap_or_default();
    let root_topic = nodes.get(root).and_then(question_topic);
    // The nearest category wins, so a workspace slice can host network or windows
    // without those leaves being counted as workspace actions.
    let placed = labels
        .into_iter()
        .rev()
        .find_map(|label| group_of_label(&label).map(str::to_string))
        .or_else(|| {
            root_topic
                .as_ref()
                .filter(|topic| topic.as_str() != "area")
                .and_then(|topic| group_of_label(topic).map(str::to_string))
        });
    if action.list.is_some() {
        if let Some(group) = placed {
            if group != action.group {
                return Err(format!(
                    "list action {} sits under {group}, inventory group is {}",
                    action.id, action.group
                ));
            }
        }
        return Ok(());
    }
    if let Some(group) = placed {
        if !inventory_groups().contains(group.as_str()) {
            return Err(format!(
                "classify action {} sits under unknown group {group}",
                action.id
            ));
        }
    }
    Ok(())
}

fn group_of_label(label: &str) -> Option<&'static str> {
    match label {
        "apps" | "applications" => Some("applications"),
        "media" | "playback" => Some("playback"),
        "windows" | "window" => Some("window"),
        "workspaces" | "workspace" => Some("workspace"),
        "system" | "session" => Some("session"),
        "volume" => Some("volume"),
        "display" => Some("display"),
        "network" => Some("network"),
        _ => None,
    }
}

/// `c1`, `b2`, and bare hashes are not choice labels. Laya abstains on them.
pub fn opaque_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    if bytes.len() >= 2
        && (bytes[0] == b'c' || bytes[0] == b'b')
        && bytes[1..].iter().all(|byte| byte.is_ascii_digit())
    {
        return true;
    }
    if label.len() >= 6 && label.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return true;
    }
    if let Some((head, tail)) = label.rsplit_once('-') {
        if !head.is_empty()
            && tail.len() == 4
            && tail.chars().all(|ch| ch.is_ascii_hexdigit())
            && tail.chars().any(|ch| ch.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

fn inventory_groups() -> HashSet<&'static str> {
    [
        "applications",
        "window",
        "workspace",
        "volume",
        "playback",
        "display",
        "network",
        "session",
    ]
    .into_iter()
    .collect()
}

fn catalog_actions(nodes: &Map<String, Value>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for node in nodes.values() {
        if let Some(catalog) = node.get("catalog").and_then(Value::as_array) {
            for action in catalog {
                if let Some(action) = action.as_str() {
                    out.insert(action.to_string());
                }
            }
        }
    }
    out
}

fn question_topic(node: &Value) -> Option<String> {
    let question = node.get("question")?.as_str()?;
    let rest = question
        .strip_prefix("Which ")?
        .strip_suffix(" does `transcript` ask for?")?;
    Some(rest.to_string())
}

fn path_labels(root: &str, target: &str, nodes: &Map<String, Value>) -> Option<Vec<String>> {
    let mut labels = Vec::new();
    if walk(root, target, nodes, &mut labels) {
        Some(labels)
    } else {
        None
    }
}

fn walk(current: &str, target: &str, nodes: &Map<String, Value>, labels: &mut Vec<String>) -> bool {
    if current == target {
        return true;
    }
    let Some(node) = nodes.get(current) else {
        return false;
    };
    if let Some(next) = node.get("target").and_then(Value::as_str) {
        if next != "abstain" && walk(next, target, nodes, labels) {
            return true;
        }
    }
    if let Some(options) = node.get("options").and_then(Value::as_array) {
        for option in options {
            let Some(next) = option.get("target").and_then(Value::as_str) else {
                continue;
            };
            if next == "abstain" {
                continue;
            }
            let label = option
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            labels.push(label);
            if walk(next, target, nodes, labels) {
                return true;
            }
            labels.pop();
        }
    }
    false
}

fn option_label_list(node: &Value) -> Vec<String> {
    node.get("options")
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .filter_map(|option| {
                    option
                        .get("label")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn check_options(id: &str, node: &Value, inventory: &Inventory) -> Result<(), String> {
    let options = node
        .get("options")
        .and_then(Value::as_array)
        .ok_or("options")?;
    if !(2..=8).contains(&options.len()) {
        return Err(format!("{id} has {} options", options.len()));
    }
    let last = options.last().unwrap();
    if last.get("label").and_then(Value::as_str) != Some("none")
        || last.get("target").and_then(Value::as_str) != Some("abstain")
    {
        return Err(format!("{id} does not end with none"));
    }
    let entities: HashSet<String> = inventory
        .actions
        .iter()
        .map(|action| action.label.clone())
        .collect();
    for option in options {
        let label = option.get("label").and_then(Value::as_str).unwrap_or("");
        if label != "none" && opaque_label(label) {
            return Err(format!("{id} option {label} is an opaque label"));
        }
        if !label_allowed(label, &entities) {
            return Err(format!(
                "{id} option {label} is a concatenated range, not a category or entity"
            ));
        }
    }
    let mut descriptions = HashSet::new();
    for option in options.iter().take(options.len().saturating_sub(1)) {
        let description = option
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !descriptions.insert(description) {
            return Err(format!(
                "{id} repeats the option description \"{description}\""
            ));
        }
    }
    Ok(())
}

fn label_allowed(label: &str, entities: &HashSet<String>) -> bool {
    if label == "none" || category_word(label) || entities.contains(label) || letter_span(label) {
        return true;
    }
    if plain_token(label) {
        return true;
    }
    if let Some((head, tail)) = label.rsplit_once('-') {
        if !tail.is_empty()
            && tail.chars().all(|ch| ch.is_ascii_digit())
            && tail != "0"
            && tail != "1"
            && (entities.contains(head) || category_word(head) || plain_token(head))
        {
            return true;
        }
    }
    false
}

fn category_word(label: &str) -> bool {
    matches!(
        label,
        "apps"
            | "media"
            | "windows"
            | "workspaces"
            | "system"
            | "volume"
            | "display"
            | "network"
            | "watch"
            | "chat"
            | "office"
            | "tools"
            | "places"
    )
}

fn plain_token(label: &str) -> bool {
    !label.is_empty() && label.chars().all(|ch| ch.is_ascii_alphanumeric())
}

fn letter_span(label: &str) -> bool {
    let mut parts = label.split('-');
    let Some(head) = parts.next() else {
        return false;
    };
    let Some(start) = parts.next() else {
        return false;
    };
    let Some(end) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    let start = start.as_bytes();
    let end = end.as_bytes();
    !head.is_empty()
        && head.chars().all(|ch| ch.is_ascii_lowercase())
        && start.len() == 1
        && end.len() == 1
        && start[0].is_ascii_lowercase()
        && end[0].is_ascii_lowercase()
        && start[0] <= end[0]
}

fn reject_argv(node: &Value, inventory: &Inventory) -> Result<(), String> {
    let text = serde_json::to_string(node).unwrap_or_default();
    for action in &inventory.actions {
        let argv = action
            .argv
            .clone()
            .or_else(|| action.argv_template.clone())
            .unwrap_or_default();
        if argv.is_empty() {
            continue;
        }
        let encoded = serde_json::to_string(&argv).unwrap_or_default();
        if text.contains(&encoded) {
            return Err(format!("graph contains argv {}", action.id));
        }
    }
    Ok(())
}
