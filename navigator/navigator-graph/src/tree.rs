//! Reference tree. List actions stay in their group. Classify actions use the keyword table.
//! Chunks are slices of five. Score nodes sit on actions that have a score.

use std::collections::{BTreeMap, BTreeSet};

use navigator_extract::{dispatch_verb, keyword_group, workspace_token, Action, Inventory};
use serde_json::{Map, Value};

use crate::{choice_id, score_id};

#[derive(Clone)]
enum Raw {
    List {
        topic: String,
        options: Vec<RawOpt>,
    },
    Live {
        options_from: String,
        target: Box<Raw>,
    },
    Score {
        topic: String,
        slot: String,
        target: Box<Raw>,
    },
    Leaf {
        action_id: String,
    },
    /// Every app in one category, bound at traversal time. Used when the
    /// category does not fit in one choice. Depth stays one node.
    Catalog {
        topic: String,
        actions: Vec<Action>,
    },
}

#[derive(Clone)]
struct RawOpt {
    label: String,
    description: String,
    target: Target,
}

#[derive(Clone)]
enum Target {
    Node(Box<Raw>),
    Abstain,
}

struct Unplaced {
    action_id: String,
    reason: String,
}

struct Built {
    id: String,
    actions: Vec<String>,
    nodes: BTreeMap<String, Value>,
}

pub fn build_reference(inventory: &Inventory, rules: &[u8]) -> Result<String, String> {
    build_reference_ordered(inventory, rules, &[])
}

/// `order` is `(action id, salience rank, branch)`. An empty list sorts by id,
/// which is the strict reference order. A higher salience rank sorts first
/// inside a branch. Branches sort before salience.
pub fn build_reference_ordered(
    inventory: &Inventory,
    rules: &[u8],
    order: &[(String, i64, u32)],
) -> Result<String, String> {
    build_with(inventory, rules, order, None)
}

/// Place `classify` actions from `assigned` and leave every other classify
/// action unplaced. List actions stay in their inventory group. This does not
/// consult the keyword table. The caller has already chosen the groups.
pub fn build_assigned(
    inventory: &Inventory,
    rules: &[u8],
    order: &[(String, i64, u32)],
    assigned: &BTreeMap<String, String>,
) -> Result<String, String> {
    build_with(inventory, rules, order, Some(assigned))
}

fn build_with(
    inventory: &Inventory,
    rules: &[u8],
    order: &[(String, i64, u32)],
    assigned: Option<&BTreeMap<String, String>>,
) -> Result<String, String> {
    let mut seen = BTreeSet::new();
    for action in &inventory.actions {
        if !seen.insert(action.id.clone()) {
            return Err(format!("duplicate action id {}", action.id));
        }
    }
    let mut unplaced = Vec::new();
    let mut groups: BTreeMap<String, Vec<Action>> = BTreeMap::new();
    for action in &inventory.actions {
        let mut action = action.clone();
        let group = if action.list.is_some() {
            Some(action.group.clone())
        } else if let Some(map) = assigned {
            map.get(&action.id).cloned()
        } else {
            keyword_group(action.argv_view(), &action.summary).map(str::to_string)
        };
        match group {
            Some(group) => {
                if assigned.is_some() && action.list.is_none() {
                    action.group = group.clone();
                }
                groups.entry(group).or_default().push(action);
            }
            None => unplaced.push(unplaced_row(&action.id, "unclassified")),
        }
    }
    let rank = |id: &str| -> (u32, i64) {
        order
            .iter()
            .find(|row| row.0 == id)
            .map(|row| (row.2, -row.1))
            .unwrap_or((0, 0))
    };
    for actions in groups.values_mut() {
        actions.sort_by(|left, right| {
            let left_key = rank(&left.id);
            let right_key = rank(&right.id);
            left_key
                .cmp(&right_key)
                .then_with(|| left.id.cmp(&right.id))
        });
    }
    let (root, extra) = layout(inventory, &groups);
    unplaced.extend(extra);
    let root = root.map(elide);
    let (root_id, mut nodes) = match root {
        Some(raw) => {
            let built = seal(&raw);
            (built.id, built.nodes)
        }
        None => ("abstain".to_string(), BTreeMap::new()),
    };
    if root_id != "abstain" && !nodes.contains_key(&root_id) {
        return Err("root is not a node".into());
    }
    unplaced.sort_by(|left, right| left.action_id.cmp(&right.action_id));
    let root_name = if nodes.is_empty() {
        "abstain".to_string()
    } else {
        root_id
    };
    let graph = document(rules, inventory, root_name, &mut nodes, &unplaced)?;
    report_unplaced(&unplaced);
    crate::validate::validate(inventory, &graph, rules, crate::Mode::Structural)
        .map_err(|err| format!("reference graph failed its own structural check: {err}"))?;
    Ok(graph)
}

fn report_unplaced(rows: &[Unplaced]) {
    if rows.is_empty() {
        return;
    }
    eprintln!(
        "navigator-graph: dropped {} action(s) that did not fit within depth 4",
        rows.len()
    );
    for row in rows {
        eprintln!(
            "navigator-graph: unplaced {} ({})",
            row.action_id, row.reason
        );
    }
}

fn build_group(
    inventory: &Inventory,
    actions: &[Action],
    budget: usize,
) -> (Option<Raw>, Vec<Unplaced>) {
    let topic = taxonomy_label(
        actions
            .first()
            .map(|action| action.group.as_str())
            .unwrap_or(""),
    )
    .to_string();
    // List and classify actions share one choice. A wrapper around both sides
    // spends a depth level and, when one side is a single child, hashes to the
    // same choice id as the node it wraps.
    fit(inventory, actions, budget, &topic)
}

fn layout(
    inventory: &Inventory,
    groups: &BTreeMap<String, Vec<Action>>,
) -> (Option<Raw>, Vec<Unplaced>) {
    let ids: Vec<String> = groups.keys().cloned().collect();
    if ids.is_empty() {
        return (None, Vec::new());
    }
    if ids.len() == 1 {
        let id = &ids[0];
        return build_group(inventory, &groups[id], 4);
    }
    if ids.len() <= 5 {
        return root_of(inventory, &ids, groups);
    }
    // Keep volume, display, media, apps, windows, workspaces, and system on
    // the root. Network is hosted when the root is full.
    let mut ordered = ids;
    ordered.sort_by_key(|id| (root_rank(id), id.clone()));
    let heavy: Vec<String> = ordered.iter().take(REAL_OPTIONS).cloned().collect();
    let light: Vec<String> = ordered.iter().skip(REAL_OPTIONS).cloned().collect();
    let mut unplaced = Vec::new();
    let mut built: Vec<(String, Raw)> = Vec::new();
    for id in &heavy {
        let (tree, extra) = build_group(inventory, &groups[id], 3);
        unplaced.extend(extra);
        if let Some(tree) = tree {
            built.push((id.clone(), tree));
        }
    }
    if !light.is_empty() {
        let host_at = built
            .iter()
            .enumerate()
            .filter(|(_, (_, tree))| spare(tree) >= light.len())
            .min_by_key(|(_, (id, tree))| {
                (
                    host_rank(id),
                    REAL_OPTIONS.saturating_sub(spare(tree)),
                    id.clone(),
                )
            })
            .map(|(index, _)| index);
        if let Some(host_at) = host_at {
            let host_id = built[host_at].0.clone();
            let mut extras = Vec::new();
            for id in &light {
                let (tree, extra) = build_group(inventory, &groups[id], 2);
                unplaced.extend(extra);
                if let Some(tree) = tree {
                    extras.push(group_option(inventory, id, tree));
                }
            }
            let topic = taxonomy_label(&host_id).to_string();
            let tree = attach(built[host_at].1.clone(), extras, &topic);
            built[host_at] = (host_id, tree);
        } else {
            for id in &light {
                unplaced.extend(
                    groups[id]
                        .iter()
                        .map(|action| unplaced_row(&action.id, "branch_limit"))
                        .collect::<Vec<_>>(),
                );
            }
        }
    }
    let mut options = Vec::new();
    let mut used = Vec::new();
    for (id, tree) in built {
        let label = unique_label(taxonomy_label(&id), &used);
        used.push(label.clone());
        options.push(RawOpt {
            label,
            description: group_blurb(inventory, &id),
            target: Target::Node(Box::new(tree)),
        });
    }
    if options.is_empty() {
        return (None, unplaced);
    }
    options.push(none_opt());
    (
        Some(Raw::List {
            topic: "area".to_string(),
            options,
        }),
        unplaced,
    )
}

fn root_of(
    inventory: &Inventory,
    ids: &[String],
    groups: &BTreeMap<String, Vec<Action>>,
) -> (Option<Raw>, Vec<Unplaced>) {
    let mut unplaced = Vec::new();
    let mut options = Vec::new();
    let mut used = Vec::new();
    for id in ids {
        let (tree, extra) = build_group(inventory, &groups[id], 3);
        unplaced.extend(extra);
        let Some(tree) = tree else {
            continue;
        };
        let label = unique_label(taxonomy_label(id), &used);
        used.push(label.clone());
        options.push(RawOpt {
            label,
            description: group_blurb(inventory, id),
            target: Target::Node(Box::new(tree)),
        });
    }
    if options.is_empty() {
        return (None, unplaced);
    }
    options.push(none_opt());
    (
        Some(Raw::List {
            topic: "area".to_string(),
            options,
        }),
        unplaced,
    )
}

fn root_rank(id: &str) -> u8 {
    match id {
        "volume" => 0,
        "display" => 1,
        "playback" => 2,
        "applications" => 3,
        "window" => 4,
        "workspace" => 5,
        "session" => 6,
        "network" => 7,
        _ => 9,
    }
}

fn host_rank(id: &str) -> u8 {
    match id {
        "session" => 0,
        "workspace" => 1,
        "window" => 2,
        "network" => 3,
        _ => 9,
    }
}

fn spare(raw: &Raw) -> usize {
    REAL_OPTIONS.saturating_sub(real_count(raw))
}

fn real_count(raw: &Raw) -> usize {
    match raw {
        Raw::List { options, .. } => options
            .iter()
            .filter(|option| matches!(option.target, Target::Node(_)))
            .count(),
        _ => 1,
    }
}

fn group_option(inventory: &Inventory, id: &str, tree: Raw) -> RawOpt {
    RawOpt {
        label: taxonomy_label(id).to_string(),
        description: group_blurb(inventory, id),
        target: Target::Node(Box::new(tree)),
    }
}

fn attach(host: Raw, extras: Vec<RawOpt>, topic: &str) -> Raw {
    let mut options = match host {
        Raw::List {
            options: mut existing,
            ..
        } => {
            if existing
                .last()
                .is_some_and(|option| matches!(option.target, Target::Abstain))
            {
                existing.pop();
            }
            existing
        }
        Raw::Leaf { action_id } => vec![RawOpt {
            label: leaf_choice_label(&action_id),
            description: leaf_choice_description(&action_id),
            target: Target::Node(Box::new(Raw::Leaf { action_id })),
        }],
        other => vec![RawOpt {
            label: topic.to_string(),
            description: topic.to_string(),
            target: Target::Node(Box::new(other)),
        }],
    };
    options.extend(extras);
    options.push(none_opt());
    Raw::List {
        topic: topic.to_string(),
        options,
    }
}

/// A list choice holds at most this many real options. `none` is the extra one.
const REAL_OPTIONS: usize = 7;

/// Place every action inside `budget` nodes. Scored actions sit on the top choice
/// so the score and the leaf still fit. Plain lists use a semantic subgroup
/// (`output`, `netflix`, `1-5`) and fall back to a letter span only when no
/// subgroup covers them. Applications use the freedesktop category buckets.
fn fit(
    inventory: &Inventory,
    actions: &[Action],
    budget: usize,
    topic: &str,
) -> (Option<Raw>, Vec<Unplaced>) {
    if actions.is_empty() || budget == 0 {
        return (None, depth_rows(actions));
    }
    if let Some(built) = app_buckets(inventory, actions, budget, topic) {
        return built;
    }
    if actions.len() == 1 {
        return single(inventory, &actions[0], budget);
    }
    let mut scored: Vec<Action> = actions
        .iter()
        .filter(|action| action.score.is_some())
        .cloned()
        .collect();
    let plain: Vec<Action> = actions
        .iter()
        .filter(|action| action.score.is_none())
        .cloned()
        .collect();
    scored.sort_by(|left, right| left.id.cmp(&right.id));
    if scored.is_empty() && actions.len() <= 5 {
        return many(inventory, actions, budget, topic);
    }
    if actions.len() <= 5 {
        let need = if scored.is_empty() { 2 } else { 3 };
        if budget >= need {
            return many(inventory, actions, budget, topic);
        }
    }
    if budget < 2 {
        return (None, depth_rows(actions));
    }
    if let Some(placed) = place_semantic(inventory, actions, budget, topic) {
        return placed;
    }
    let child_budget = budget - 1;
    let mut options = Vec::new();
    let mut extra = Vec::new();
    let mut used = Vec::new();
    if !scored.is_empty() && child_budget < 2 {
        extra.extend(depth_rows(&scored));
        scored.clear();
    }
    let scored_labels = action_labels(&scored);
    for (action, label) in scored.iter().zip(scored_labels) {
        match terminal(inventory, action, child_budget) {
            Ok(node) => {
                push_option(
                    &mut options,
                    &mut used,
                    &label,
                    &option_description(action),
                    node,
                );
            }
            Err(reason) => extra.push(unplaced_row(&action.id, reason)),
        }
    }
    let mut spans = Vec::new();
    let mut start = 0usize;
    for chunk in plain.chunks(5) {
        spans.push((start, chunk.to_vec()));
        start += chunk.len();
    }
    let slots = REAL_OPTIONS.saturating_sub(options.len());
    if spans.len() > slots {
        if child_budget < 3 || slots == 0 {
            for (_, actions) in spans.iter().skip(slots) {
                extra.extend(
                    actions
                        .iter()
                        .map(|action| unplaced_row(&action.id, "branch_limit")),
                );
            }
            spans.truncate(slots);
        } else {
            let mut folded = Vec::new();
            for group in spans.chunks(5) {
                let start = group[0].0;
                let actions: Vec<Action> = group
                    .iter()
                    .flat_map(|(_, actions)| actions.clone())
                    .collect();
                folded.push((start, actions));
            }
            if folded.len() > slots {
                for (_, actions) in folded.iter().skip(slots) {
                    extra.extend(
                        actions
                            .iter()
                            .map(|action| unplaced_row(&action.id, "branch_limit")),
                    );
                }
                folded.truncate(slots);
            }
            spans = folded;
        }
    }
    for (start, chunk) in spans {
        let (node, chunk_extra) = if chunk.len() == 1 {
            single(inventory, &chunk[0], child_budget)
        } else if chunk.len() <= 5 {
            many(inventory, &chunk, child_budget, topic)
        } else {
            fit(inventory, &chunk, child_budget, topic)
        };
        extra.extend(chunk_extra);
        let Some(node) = node else {
            continue;
        };
        let label = if chunk.len() == 1 {
            shown_label(&chunk[0])
        } else {
            letter_label(topic, start, chunk.len())
        };
        let description = if chunk.len() == 1 {
            chunk[0].summary.clone()
        } else {
            join_cut(
                &chunk
                    .iter()
                    .map(|action| action.summary.clone())
                    .collect::<Vec<_>>(),
            )
        };
        push_option(&mut options, &mut used, &label, &description, node);
    }
    if options.is_empty() {
        return (None, extra);
    }
    disambiguate(&mut options);
    options.push(none_opt());
    let raw = Raw::List {
        topic: topic.to_string(),
        options,
    };
    if depth(&raw) > budget {
        return (None, depth_rows(actions));
    }
    (Some(raw), extra)
}

fn push_option(
    options: &mut Vec<RawOpt>,
    used: &mut Vec<String>,
    label: &str,
    description: &str,
    node: Raw,
) {
    let label = unique_label(label, used);
    used.push(label.clone());
    options.push(RawOpt {
        label,
        description: cut_text(description, 160),
        target: Target::Node(Box::new(node)),
    });
}

fn place_semantic(
    inventory: &Inventory,
    actions: &[Action],
    budget: usize,
    topic: &str,
) -> Option<(Option<Raw>, Vec<Unplaced>)> {
    let mut scored: Vec<Action> = actions
        .iter()
        .filter(|action| action.score.is_some())
        .cloned()
        .collect();
    let plain: Vec<Action> = actions
        .iter()
        .filter(|action| action.score.is_none())
        .cloned()
        .collect();
    let groups = semantic_groups(topic, &plain)?;
    if groups.len() + scored.len() > REAL_OPTIONS || budget < 2 {
        return None;
    }
    let child_budget = budget - 1;
    if !scored.is_empty() && child_budget < 2 {
        return None;
    }
    scored.sort_by_key(|action| (score_order(action), action.id.clone()));
    let mut options = Vec::new();
    let mut extra = Vec::new();
    let mut used = Vec::new();
    let mut pending = groups;
    if topic == "volume" {
        let primary: Vec<_> = pending
            .iter()
            .filter(|(label, _)| label == "output")
            .cloned()
            .collect();
        pending.retain(|(label, _)| label != "output");
        for (label, chunk) in primary {
            push_semantic_group(
                inventory,
                &mut options,
                &mut extra,
                &mut used,
                child_budget,
                &label,
                &chunk,
            );
        }
    }
    for action in &scored {
        match terminal(inventory, action, child_budget) {
            Ok(node) => push_option(
                &mut options,
                &mut used,
                &choice_label(action),
                &option_description(action),
                node,
            ),
            Err(reason) => extra.push(unplaced_row(&action.id, reason)),
        }
    }
    for (label, chunk) in pending {
        push_semantic_group(
            inventory,
            &mut options,
            &mut extra,
            &mut used,
            child_budget,
            &label,
            &chunk,
        );
    }
    if options.is_empty() {
        return Some((None, extra));
    }
    disambiguate(&mut options);
    options.push(none_opt());
    let raw = Raw::List {
        topic: topic.to_string(),
        options,
    };
    if depth(&raw) > budget {
        return None;
    }
    Some((Some(raw), extra))
}

fn push_semantic_group(
    inventory: &Inventory,
    options: &mut Vec<RawOpt>,
    extra: &mut Vec<Unplaced>,
    used: &mut Vec<String>,
    budget: usize,
    label: &str,
    chunk: &[Action],
) {
    let mut chunk = chunk.to_vec();
    chunk.sort_by_key(|action| (plain_order(action), action.id.clone()));
    let nested_topic = if label.chars().all(|ch| ch.is_ascii_digit() || ch == '-') {
        "workspace"
    } else if matches!(label, "netflix" | "transport") {
        "media"
    } else {
        label
    };
    let (node, chunk_extra) = if chunk.len() == 1 {
        single(inventory, &chunk[0], budget)
    } else {
        many(inventory, &chunk, budget, nested_topic)
    };
    extra.extend(chunk_extra);
    let Some(node) = node else {
        return;
    };
    push_option(
        options,
        used,
        label,
        &subgroup_description(label, &chunk),
        node,
    );
}

fn semantic_groups(topic: &str, plain: &[Action]) -> Option<Vec<(String, Vec<Action>)>> {
    if plain.is_empty() {
        return None;
    }
    match topic {
        "volume" => split_ordered(plain, &["output", "devices", "input"], volume_plain_bucket),
        "display" => split_ordered(
            plain,
            &["capture", "picture", "steps"],
            display_plain_bucket,
        ),
        "media" => split_ordered(plain, &["transport", "netflix"], media_plain_bucket),
        "workspaces" => workspace_groups(plain),
        "windows" => window_groups(plain),
        _ => None,
    }
}

fn split_ordered(
    plain: &[Action],
    order: &[&str],
    bucket: impl Fn(&Action) -> &'static str,
) -> Option<Vec<(String, Vec<Action>)>> {
    let mut map: BTreeMap<&str, Vec<Action>> = BTreeMap::new();
    for action in plain {
        map.entry(bucket(action)).or_default().push(action.clone());
    }
    if map.values().any(|items| items.len() > 5) {
        return None;
    }
    let mut out = Vec::new();
    for name in order {
        if let Some(items) = map.remove(name) {
            out.push(((*name).to_string(), items));
        }
    }
    if !map.is_empty() {
        return None;
    }
    Some(out)
}

fn volume_plain_bucket(action: &Action) -> &'static str {
    let argv = action.argv_view();
    let last = argv.last().map(String::as_str).unwrap_or("");
    if matches!(last, "raise" | "lower" | "mute-toggle" | "+1") {
        return "output";
    }
    if argv.iter().any(|part| part == "input") {
        return "input";
    }
    "devices"
}

fn display_plain_bucket(action: &Action) -> &'static str {
    match action.label.as_str() {
        "qr" | "text" | "region" | "with-desktop-audio" => "capture",
        "5-plus" | "5-minus" => "steps",
        _ => "picture",
    }
}

fn media_plain_bucket(action: &Action) -> &'static str {
    if action.label.starts_with("netflix") {
        "netflix"
    } else {
        "transport"
    }
}

fn window_groups(actions: &[Action]) -> Option<Vec<(String, Vec<Action>)>> {
    if actions.is_empty() {
        return None;
    }
    let mut close = Vec::new();
    let mut close_app = Vec::new();
    let mut focus_app = Vec::new();
    let mut float = Vec::new();
    let mut fullscreen = Vec::new();
    let mut focus = Vec::new();
    let mut place = Vec::new();
    for action in actions {
        let argv = action.argv_view();
        match dispatch_verb(&argv).as_deref() {
            Some("killactive") => close.push(action.clone()),
            Some("closewindow") => close_app.push(action.clone()),
            Some("focuswindow") => focus_app.push(action.clone()),
            Some("togglefloating") => float.push(action.clone()),
            Some("fullscreen") => fullscreen.push(action.clone()),
            Some("movefocus") => focus.push(action.clone()),
            Some("movewindow") | Some("movetoworkspace") | Some("movetoworkspacesilent") => {
                place.push(action.clone())
            }
            _ => return None,
        }
    }
    let mut groups = Vec::new();
    for (name, chunk) in [
        ("close", close),
        ("close-app", close_app),
        ("focus-app", focus_app),
        ("float", float),
        ("fullscreen", fullscreen),
        ("focus", focus),
        ("move", place),
    ] {
        if !chunk.is_empty() {
            groups.push((name.to_string(), chunk));
        }
    }
    if groups.is_empty() {
        None
    } else {
        Some(groups)
    }
}

fn workspace_groups(actions: &[Action]) -> Option<Vec<(String, Vec<Action>)>> {
    let mut numbered = Vec::new();
    for action in actions {
        let number = workspace_token(action.argv_view())?.parse::<u32>().ok()?;
        numbered.push((number, action.clone()));
    }
    if numbered.len() != actions.len() {
        return None;
    }
    numbered.sort_by_key(|(number, _)| *number);
    let mut low = Vec::new();
    let mut high = Vec::new();
    for (number, action) in numbered {
        if number <= 5 {
            low.push(action);
        } else {
            high.push(action);
        }
    }
    if low.len() > 5 || high.len() > 5 {
        return None;
    }
    let mut groups = Vec::new();
    if !low.is_empty() {
        groups.push((span_label(&low), low));
    }
    if !high.is_empty() {
        groups.push((span_label(&high), high));
    }
    Some(groups)
}

fn span_label(actions: &[Action]) -> String {
    let token = |action: &Action| {
        workspace_token(action.argv_view()).or_else(|| action.argv_view().last().cloned())
    };
    let first = actions
        .first()
        .and_then(token)
        .unwrap_or_else(|| "1".into());
    let last = actions
        .last()
        .and_then(token)
        .unwrap_or_else(|| first.clone());
    if first == last {
        first
    } else {
        format!("{first}-{last}")
    }
}

fn score_order(action: &Action) -> u8 {
    match action.score.as_deref() {
        Some("volume_absolute") | Some("brightness_nudge_up") => 0,
        Some("volume_nudge_up") | Some("brightness_nudge_down") => 1,
        Some("volume_nudge_down") | Some("brightness_absolute") => 2,
        _ => 5,
    }
}

fn plain_order(action: &Action) -> u8 {
    match action.label.as_str() {
        "raise" | "play-pause" | "netflix-play" => 0,
        "lower" | "next" | "netflix-forward" => 1,
        "mute" | "previous" | "netflix-back" => 2,
        "stop" | "netflix-mute" => 3,
        _ => 9,
    }
}

fn option_description(action: &Action) -> String {
    let argv = action.argv_view();
    let last = argv.last().map(String::as_str).unwrap_or("");
    let text = match (action.score.as_deref(), action.label.as_str(), last) {
        (Some("volume_absolute"), _, _) => "Set the volume to a level",
        (Some("volume_nudge_up"), _, _) => "Raise the volume a little",
        (Some("volume_nudge_down"), _, _) => "Lower the volume a little",
        (Some("brightness_nudge_up"), _, _) => "Make the screen brighter",
        (Some("brightness_nudge_down"), _, _) => "Make the screen dimmer",
        (Some("brightness_absolute"), _, _) => "Set the brightness to a level",
        (Some("seek_forward"), _, _) => "Skip forward by a number of seconds",
        (Some("seek_back"), _, _) => "Skip back by a number of seconds",
        (Some("seek_absolute"), _, _) => "Jump to a position in the track",
        (_, "raise", _) => "Raise the volume",
        (_, "lower", _) => "Lower the volume",
        (_, _, "mute-toggle") => "Mute or unmute the speakers",
        (_, _, "+1") => "Raise the volume by one step",
        (_, _, "mute") if argv.iter().any(|part| part == "input") => {
            "Mute or unmute the microphone"
        }
        (_, "5-plus", _) => "Make the screen one step brighter",
        (_, "5-minus", _) => "Make the screen one step dimmer",
        (_, "netflix-play", _) => "Play or pause Netflix",
        (_, "netflix-forward", _) => "Skip forward on Netflix, ten seconds a press",
        (_, "netflix-back", _) => "Skip back on Netflix, ten seconds a press",
        (_, "netflix-mute", _) => "Mute Netflix",
        (_, "play-pause", _) => "Play or pause the focused player",
        (_, "next", _) => "Next track",
        (_, "previous", _) => "Previous track",
        (_, "stop", _) => "Stop playback",
        (_, "lock", _) => "Lock the screen",
        (_, "qr", _) => "Read a QR code from the screen",
        (_, "text", _) => "Read text from the screen",
        (_, "region", _) => "Take a screenshot of a region",
        _ => return cut_text(&action.summary, 160),
    };
    cut_text(text, 160)
}

fn subgroup_description(label: &str, actions: &[Action]) -> String {
    if label.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
        let ids: Vec<String> = actions
            .iter()
            .filter_map(|action| action.argv_view().last().cloned())
            .collect();
        return cut_text(&format!("Workspaces {}", ids.join(", ")), 160);
    }
    let text = match label {
        "output" => "Raise, lower, or mute the speakers",
        "devices" => "Switch the audio output or choose the default device",
        "input" => "Microphone mute and the default microphone",
        "capture" => "Screenshot, on-screen text, QR code, or recording",
        "picture" => "Fullscreen and one-step brightness",
        "steps" => "Brightness up or down by one step",
        "transport" => "Play, pause, next, previous, or stop",
        "netflix" => "Netflix play, pause, seek, and mute",
        _ => {
            return join_cut(
                &actions
                    .iter()
                    .map(|action| option_description(action))
                    .collect::<Vec<_>>(),
            )
        }
    };
    text.to_string()
}

fn app_bucket_description(name: &str, actions: &[Action]) -> String {
    let intro = match name {
        "watch" => "Video and music",
        "chat" => "Web and chat",
        "office" => "Office",
        "graphics" => "Graphics",
        "tools" => "System tools",
        "dev" => "Development",
        "games" => "Games",
        _ => name,
    };
    let names: Vec<String> = actions
        .iter()
        .map(|action| {
            if action.summary.chars().count() <= 18 {
                action.summary.clone()
            } else {
                action.label.clone()
            }
        })
        .collect();
    cut_text(&format!("{intro}: {}", names.join(", ")), 160)
}

fn disambiguate(options: &mut [RawOpt]) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for option in options.iter() {
        if matches!(option.target, Target::Abstain) {
            continue;
        }
        *counts.entry(option.description.clone()).or_insert(0) += 1;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for option in options.iter_mut() {
        if matches!(option.target, Target::Abstain) {
            continue;
        }
        if counts.get(&option.description).copied().unwrap_or(1) <= 1 {
            continue;
        }
        let nth = seen.entry(option.description.clone()).or_insert(0);
        *nth += 1;
        let suffix = format!(" ({})", option.label);
        let room = 160usize.saturating_sub(suffix.chars().count());
        let head: String = option.description.chars().take(room).collect();
        option.description = format!("{head}{suffix}");
    }
}

fn leaf_choice_label(action_id: &str) -> String {
    if action_id.ends_with(".lock") {
        return "lock".into();
    }
    action_id
        .rsplit('.')
        .next()
        .unwrap_or("item")
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .collect()
}

fn leaf_choice_description(action_id: &str) -> String {
    if action_id.ends_with(".lock") {
        "Lock the screen".into()
    } else {
        "Run this action".into()
    }
}

fn letter_label(topic: &str, start: usize, len: usize) -> String {
    let first = (b'a' + start as u8) as char;
    let last = (b'a' + (start + len - 1) as u8) as char;
    format!("{topic}-{first}-{last}")
}

fn app_buckets(
    inventory: &Inventory,
    actions: &[Action],
    budget: usize,
    topic: &str,
) -> Option<(Option<Raw>, Vec<Unplaced>)> {
    if topic != "apps" || budget < 3 || actions.len() < 6 {
        return None;
    }
    let mut buckets: BTreeMap<&'static str, Vec<Action>> = BTreeMap::new();
    for action in actions {
        let name = app_bucket(action)?;
        buckets.entry(name).or_default().push(action.clone());
    }
    if buckets.len() > REAL_OPTIONS {
        return None;
    }
    let mut options = Vec::new();
    let mut extra = Vec::new();
    let mut used = Vec::new();
    for (name, bucket) in buckets {
        let (node, chunk_extra) = if bucket.len() > REAL_OPTIONS {
            (
                Some(Raw::Catalog {
                    topic: name.to_string(),
                    actions: bucket.clone(),
                }),
                Vec::new(),
            )
        } else if bucket.len() == 1 {
            single(inventory, &bucket[0], budget - 1)
        } else {
            many(inventory, &bucket, budget - 1, name)
        };
        extra.extend(chunk_extra);
        let Some(node) = node else {
            continue;
        };
        push_option(
            &mut options,
            &mut used,
            name,
            &app_bucket_description(name, &bucket),
            node,
        );
    }
    if options.is_empty() {
        return Some((None, extra));
    }
    options.push(none_opt());
    Some((
        Some(Raw::List {
            topic: topic.to_string(),
            options,
        }),
        extra,
    ))
}

fn app_bucket(action: &Action) -> Option<&'static str> {
    if let Some(category) = action.category.as_deref() {
        return Some(match category {
            "watch" => "watch",
            "chat" => "chat",
            "office" => "office",
            "graphics" => "graphics",
            "dev" => "dev",
            "games" => "games",
            _ => "tools",
        });
    }
    let label = action.label.as_str();
    let blob = action.argv_view().join(" ").to_ascii_lowercase();
    if label == "x"
        || blob.contains("youtube")
        || blob.contains("netflix")
        || blob.contains("spotify")
        || blob.contains("photos.google")
        || label == "googlephotos"
    {
        return Some("watch");
    }
    if blob.contains("contacts.google")
        || blob.contains("37signals")
        || blob.contains("maps.google")
        || label == "googlecontacts"
        || label == "googlemaps"
        || label == "basecamp"
    {
        return Some("office");
    }
    if label == "discord"
        || label == "signal"
        || blob
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| word == "signal")
        || blob.contains("whatsapp")
        || blob.contains("messages.google")
        || label == "googlemessages"
    {
        return Some("chat");
    }
    if label == "1password" || label == "about" || label == "nautilus" || label == "screensaver" {
        return Some("tools");
    }
    None
}

fn choice_label(action: &Action) -> String {
    match action.score.as_deref() {
        Some("brightness_nudge_up") => "brighter".into(),
        Some("brightness_nudge_down") => "dimmer".into(),
        _ => shown_label(action),
    }
}

fn shown_label(action: &Action) -> String {
    if crate::validate::opaque_label(&action.label) {
        if action.argv_view().iter().any(|item| item == "bluetooth") {
            return "bluetooth".to_string();
        }
        return "device".to_string();
    }
    action.label.clone()
}

fn depth_rows(actions: &[Action]) -> Vec<Unplaced> {
    actions
        .iter()
        .map(|action| unplaced_row(&action.id, "depth"))
        .collect()
}

fn elide(raw: Raw) -> Raw {
    match raw {
        Raw::List { topic, options } => {
            let options: Vec<RawOpt> = options
                .into_iter()
                .map(|option| match option.target {
                    Target::Node(node) => RawOpt {
                        label: option.label,
                        description: option.description,
                        target: Target::Node(Box::new(elide(*node))),
                    },
                    other => RawOpt {
                        label: option.label,
                        description: option.description,
                        target: other,
                    },
                })
                .collect();
            let real = options
                .iter()
                .filter(|option| matches!(option.target, Target::Node(_)))
                .count();
            if real == 1 {
                let option = options
                    .into_iter()
                    .find(|option| matches!(option.target, Target::Node(_)))
                    .expect("one real option");
                let Target::Node(node) = option.target else {
                    unreachable!("filtered node target");
                };
                return *node;
            }
            Raw::List { topic, options }
        }
        Raw::Score {
            topic,
            slot,
            target,
        } => Raw::Score {
            topic,
            slot,
            target: Box::new(elide(*target)),
        },
        Raw::Live {
            options_from,
            target,
        } => Raw::Live {
            options_from,
            target: Box::new(elide(*target)),
        },
        leaf => leaf,
    }
}

fn many(
    inventory: &Inventory,
    actions: &[Action],
    budget: usize,
    topic: &str,
) -> (Option<Raw>, Vec<Unplaced>) {
    if let Some(from) = shared_placeholder(actions) {
        let (inner, extra) =
            entity_choice(inventory, actions, budget.saturating_sub(1), topic, false);
        if let Some(inner) = inner {
            let raw = Raw::Live {
                options_from: from.to_string(),
                target: Box::new(inner),
            };
            if depth(&raw) <= budget {
                return (Some(raw), extra);
            }
        }
        return (
            None,
            actions
                .iter()
                .map(|action| unplaced_row(&action.id, "depth"))
                .collect(),
        );
    }
    entity_choice(inventory, actions, budget, topic, true)
}

fn entity_choice(
    inventory: &Inventory,
    actions: &[Action],
    budget: usize,
    topic: &str,
    per_option_live: bool,
) -> (Option<Raw>, Vec<Unplaced>) {
    if budget == 0 {
        return (
            None,
            actions
                .iter()
                .map(|action| unplaced_row(&action.id, "depth"))
                .collect(),
        );
    }
    let labels = action_labels(actions);
    let mut options = Vec::new();
    let mut extra = Vec::new();
    for (action, label) in actions.iter().zip(labels) {
        match option_target(inventory, action, budget - 1, per_option_live) {
            Ok(node) => options.push(RawOpt {
                label,
                description: option_description(action),
                target: Target::Node(Box::new(node)),
            }),
            Err(reason) => extra.push(unplaced_row(&action.id, reason)),
        }
    }
    if options.is_empty() {
        return (None, extra);
    }
    disambiguate(&mut options);
    options.push(none_opt());
    let raw = Raw::List {
        topic: topic.to_string(),
        options,
    };
    if depth(&raw) > budget {
        return (
            None,
            actions
                .iter()
                .map(|action| unplaced_row(&action.id, "depth"))
                .collect(),
        );
    }
    (Some(raw), extra)
}

fn option_target(
    inventory: &Inventory,
    action: &Action,
    budget: usize,
    per_option_live: bool,
) -> Result<Raw, &'static str> {
    if per_option_live {
        if let Some(from) = placeholder(action) {
            let inner = terminal(inventory, action, budget.saturating_sub(1))?;
            let raw = Raw::Live {
                options_from: from.to_string(),
                target: Box::new(inner),
            };
            if depth(&raw) > budget {
                return Err("depth");
            }
            return Ok(raw);
        }
    }
    terminal(inventory, action, budget)
}

fn single(inventory: &Inventory, action: &Action, budget: usize) -> (Option<Raw>, Vec<Unplaced>) {
    if let Some(from) = placeholder(action) {
        if let Ok(inner) = terminal(inventory, action, budget.saturating_sub(1)) {
            let raw = Raw::Live {
                options_from: from.to_string(),
                target: Box::new(inner),
            };
            if depth(&raw) <= budget {
                return (Some(raw), Vec::new());
            }
        }
        return (None, vec![unplaced_row(&action.id, "depth")]);
    }
    match terminal(inventory, action, budget) {
        Ok(node) => (Some(node), Vec::new()),
        Err(reason) => (None, vec![unplaced_row(&action.id, reason)]),
    }
}

fn terminal(inventory: &Inventory, action: &Action, budget: usize) -> Result<Raw, &'static str> {
    let leaf = Raw::Leaf {
        action_id: action.id.clone(),
    };
    if let Some(slot) = action.score.clone() {
        if budget < 2 {
            return Err("depth");
        }
        let topic = score_topic(inventory, &slot).ok_or("depth")?;
        return Ok(Raw::Score {
            topic,
            slot,
            target: Box::new(leaf),
        });
    }
    if budget < 1 {
        return Err("depth");
    }
    Ok(leaf)
}

fn shared_placeholder(actions: &[Action]) -> Option<&'static str> {
    let first = placeholder(&actions[0])?;
    if actions
        .iter()
        .all(|action| placeholder(action) == Some(first))
    {
        Some(first)
    } else {
        None
    }
}

fn placeholder(action: &Action) -> Option<&'static str> {
    let window = action
        .argv_view()
        .iter()
        .any(|item| item.contains("{window}"));
    let player = action
        .argv_view()
        .iter()
        .any(|item| item.contains("{player}"));
    if window {
        Some("open_windows")
    } else if player {
        Some("mpris_players")
    } else {
        None
    }
}

fn taxonomy_label(group: &str) -> &str {
    match group {
        "applications" => "apps",
        "playback" => "media",
        "window" => "windows",
        "workspace" => "workspaces",
        "session" => "system",
        "volume" => "volume",
        "display" => "display",
        "network" => "network",
        _ => "commands",
    }
}

fn unique_label(label: &str, used: &[String]) -> String {
    if !used.iter().any(|have| have == label) && !crate::validate::opaque_label(label) {
        return label.to_string();
    }
    for index in 2..100 {
        let suffix = format!("-{index}");
        let room = 32usize.saturating_sub(suffix.chars().count());
        let head: String = label.chars().take(room).collect();
        let next = format!("{head}{suffix}");
        if !used.iter().any(|have| have == &next) && !crate::validate::opaque_label(&next) {
            return next;
        }
    }
    "items".to_string()
}

fn seal(raw: &Raw) -> Built {
    match raw {
        Raw::Leaf { action_id } => {
            let id = format!("leaf/{action_id}");
            let mut nodes = BTreeMap::new();
            let mut map = Map::new();
            map.insert("type".into(), Value::String("leaf".into()));
            map.insert("action_id".into(), Value::String(action_id.clone()));
            nodes.insert(id.clone(), Value::Object(map));
            Built {
                id,
                actions: vec![action_id.clone()],
                nodes,
            }
        }
        Raw::Score {
            topic,
            slot,
            target,
        } => {
            let child = seal(target);
            let action = child.actions.first().cloned().unwrap_or_default();
            let id = score_id(&action, slot);
            let question = format!("How much {topic} does `transcript` ask for?");
            let mut map = Map::new();
            map.insert("type".into(), Value::String("score".into()));
            map.insert("question".into(), Value::String(question));
            map.insert("slot".into(), Value::String(slot.clone()));
            map.insert("target".into(), Value::String(child.id.clone()));
            let mut nodes = child.nodes;
            nodes.insert(id.clone(), Value::Object(map));
            Built {
                id,
                actions: child.actions,
                nodes,
            }
        }
        Raw::Live {
            options_from,
            target,
        } => {
            let child = seal(target);
            let id = choice_id(Some(options_from), &child.actions, &[]);
            let topic = if options_from == "open_windows" {
                "window"
            } else {
                "player"
            };
            let question = format!("Which {topic} does `transcript` ask for?");
            let bind = if options_from == "open_windows" {
                "window"
            } else {
                "player"
            };
            let mut map = Map::new();
            map.insert("type".into(), Value::String("choice".into()));
            map.insert("question".into(), Value::String(question));
            map.insert("options_from".into(), Value::String(options_from.clone()));
            map.insert("bind_slot".into(), Value::String(bind.into()));
            map.insert("target".into(), Value::String(child.id.clone()));
            map.insert("none_target".into(), Value::String("abstain".into()));
            let mut nodes = child.nodes;
            nodes.insert(id.clone(), Value::Object(map));
            Built {
                id,
                actions: child.actions,
                nodes,
            }
        }
        Raw::Catalog { topic, actions } => {
            let ids: Vec<String> = actions.iter().map(|action| action.id.clone()).collect();
            let id = choice_id(Some("installed_apps"), &ids, &[]);
            let question = format!("Which {topic} does `transcript` ask for?");
            let mut map = Map::new();
            map.insert("type".into(), Value::String("choice".into()));
            map.insert("question".into(), Value::String(question));
            map.insert(
                "options_from".into(),
                Value::String("installed_apps".into()),
            );
            map.insert("bind_slot".into(), Value::String("app".into()));
            map.insert(
                "catalog".into(),
                Value::Array(ids.iter().cloned().map(Value::String).collect()),
            );
            map.insert("none_target".into(), Value::String("abstain".into()));
            let mut nodes = BTreeMap::new();
            nodes.insert(id.clone(), Value::Object(map));
            Built {
                id,
                actions: ids,
                nodes,
            }
        }
        Raw::List { topic, options } => {
            let mut sealed = Vec::new();
            let mut actions = Vec::new();
            let mut nodes = BTreeMap::new();
            for option in options {
                if let Target::Node(node) = &option.target {
                    let child = seal(node);
                    actions.extend(child.actions.clone());
                    nodes.extend(child.nodes);
                    sealed.push((option, child.id));
                } else {
                    sealed.push((option, "abstain".to_string()));
                }
            }
            actions.sort();
            actions.dedup();
            let labels: Vec<String> = sealed
                .iter()
                .map(|(option, _)| option.label.clone())
                .collect();
            let id = choice_id(None, &actions, &labels);
            if nodes.contains_key(&id) {
                return Built {
                    id: format!("choice/collision"),
                    actions,
                    nodes,
                };
            }
            let question = format!("Which {topic} does `transcript` ask for?");
            let mut option_values = Vec::new();
            for (option, target) in sealed {
                let mut map = Map::new();
                map.insert("label".into(), Value::String(option.label.clone()));
                map.insert(
                    "description".into(),
                    Value::String(option.description.clone()),
                );
                map.insert("target".into(), Value::String(target));
                option_values.push(Value::Object(map));
            }
            let mut map = Map::new();
            map.insert("type".into(), Value::String("choice".into()));
            map.insert("question".into(), Value::String(question));
            map.insert("options".into(), Value::Array(option_values));
            nodes.insert(id.clone(), Value::Object(map));
            Built { id, actions, nodes }
        }
    }
}

fn document(
    rules: &[u8],
    inventory: &Inventory,
    root: String,
    nodes: &mut BTreeMap<String, Value>,
    unplaced: &[Unplaced],
) -> Result<String, String> {
    let rules_sha = crate::sha256_hex(rules);
    let inventory_sha = navigator_extract::canonical_sha256(inventory)?;
    let mut node_map = Map::new();
    for (id, value) in nodes.iter() {
        node_map.insert(id.clone(), value.clone());
    }
    let mut rows = Vec::new();
    for row in unplaced {
        let mut map = Map::new();
        map.insert("action_id".into(), Value::String(row.action_id.clone()));
        map.insert("reason".into(), Value::String(row.reason.clone()));
        rows.push(Value::Object(map));
    }
    let mut root_map = Map::new();
    root_map.insert("version".into(), Value::from(2));
    root_map.insert("rules_sha256".into(), Value::String(rules_sha));
    root_map.insert("inventory_sha256".into(), Value::String(inventory_sha));
    root_map.insert("root".into(), Value::String(root));
    root_map.insert("nodes".into(), Value::Object(node_map));
    root_map.insert("unplaced".into(), Value::Array(rows));
    let mut text =
        serde_json::to_string_pretty(&Value::Object(root_map)).map_err(|err| err.to_string())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn depth(raw: &Raw) -> usize {
    match raw {
        Raw::Leaf { .. } | Raw::Catalog { .. } => 1,
        Raw::Score { target, .. } | Raw::Live { target, .. } => 1 + depth(target),
        Raw::List { options, .. } => {
            let child = options
                .iter()
                .filter_map(|option| match &option.target {
                    Target::Node(node) => Some(depth(node)),
                    Target::Abstain => None,
                })
                .max()
                .unwrap_or(0);
            1 + child
        }
    }
}

fn action_labels(actions: &[Action]) -> Vec<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut labels = Vec::new();
    for action in actions {
        let label = choice_label(action);
        let count = seen.entry(label.clone()).or_insert(0);
        *count += 1;
        if label == "none" || *count > 1 {
            let nth = if label == "none" { *count + 1 } else { *count };
            labels.push(collision_label(&label, nth));
        } else {
            labels.push(label);
        }
    }
    labels
}

fn collision_label(label: &str, nth: usize) -> String {
    let suffix = format!("-{nth}");
    let room = 32usize.saturating_sub(suffix.chars().count());
    let head: String = label.chars().take(room).collect();
    format!("{head}{suffix}")
}

fn none_opt() -> RawOpt {
    RawOpt {
        label: "none".into(),
        description: "none of these".into(),
        target: Target::Abstain,
    }
}

fn unplaced_row(action_id: &str, reason: &str) -> Unplaced {
    Unplaced {
        action_id: action_id.to_string(),
        reason: reason.to_string(),
    }
}

fn group_blurb(inventory: &Inventory, group: &str) -> String {
    inventory
        .groups
        .iter()
        .find(|item| item.id == group)
        .map(|item| item.blurb.clone())
        .unwrap_or_else(|| group.to_string())
}

fn score_topic(inventory: &Inventory, name: &str) -> Option<String> {
    inventory
        .score_slots
        .iter()
        .find(|slot| slot.name == name)
        .map(|slot| slot.topic.clone())
}

fn join_cut(parts: &[String]) -> String {
    if parts.is_empty() {
        return "items".into();
    }
    let joined = parts.join("; ");
    if joined.chars().count() <= 160 {
        return joined;
    }
    let mut kept: Vec<&str> = Vec::new();
    for part in parts {
        kept.push(part);
        let text = format!("{}...", kept.join("; "));
        if text.chars().count() > 160 {
            kept.pop();
            break;
        }
    }
    if kept.is_empty() {
        let head: String = parts[0].chars().take(157).collect();
        return format!("{head}...");
    }
    format!("{}...", kept.join("; "))
}

fn cut_text(text: &str, max: usize) -> String {
    let text: String = text.chars().take(max).collect();
    if text.is_empty() {
        "item".into()
    } else {
        text
    }
}
