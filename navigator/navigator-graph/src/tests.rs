use navigator_extract::parse_inventory;
use serde_json::{json, Map, Value};

use crate::{build_reference, choice_id, prompt_text, sha256_hex, validate, Mode, RULES};

fn groups() -> Value {
    json!([
        {"id": "applications", "topic": "applications", "blurb": "Open an application"},
        {"id": "display", "topic": "display", "blurb": "Change the display"},
        {"id": "network", "topic": "network", "blurb": "Change the network"},
        {"id": "playback", "topic": "playback", "blurb": "Control playback"},
        {"id": "session", "topic": "session", "blurb": "Lock or leave the session"},
        {"id": "volume", "topic": "volume", "blurb": "Change the volume"},
        {"id": "window", "topic": "window", "blurb": "Focus or close an open window"},
        {"id": "workspace", "topic": "workspace", "blurb": "Switch workspace"}
    ])
}

fn inventory(actions: Value) -> navigator_extract::Inventory {
    let value = json!({
        "version": 2,
        "vet_sha256": "5a802a6af05de813a383a1e66c9d0676903b55f20e3ba20c75ede51d1a0e7add",
        "groups": groups(),
        "score_slots": [],
        "actions": actions,
        "capabilities": [],
        "rejected": []
    });
    parse_inventory(&value.to_string()).unwrap()
}

fn launch(name: &str, label: &str) -> Value {
    json!({
        "id": format!("applications.omarchy.launch.{name}"),
        "group": "applications",
        "label": label,
        "list": "applications",
        "argv": ["omarchy", "launch", name],
        "summary": format!("Open {label}"),
        "confirm": format!("Open {label}"),
        "slots": []
    })
}

fn build(actions: Value) -> String {
    build_reference(&inventory(actions), RULES.as_bytes()).unwrap()
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn option_labels(value: &Value) -> Vec<String> {
    let root = value["root"].as_str().unwrap();
    value["nodes"][root]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["label"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn choice_hash_is_the_sorted_payload_without_a_trailing_newline() {
    let payload = "choice\nbrowser\nterminal\nnone\napplications.omarchy.launch.browser\napplications.omarchy.launch.terminal";
    let id = choice_id(
        None,
        &[
            "applications.omarchy.launch.terminal".into(),
            "applications.omarchy.launch.browser".into(),
        ],
        &["browser".into(), "terminal".into(), "none".into()],
    );
    assert_eq!(
        id,
        format!("choice/{}", &sha256_hex(payload.as_bytes())[..16])
    );
}

#[test]
fn two_applications_match_the_worked_shape() {
    let text = build(json!([
        launch("terminal", "terminal"),
        launch("browser", "browser")
    ]));
    let value = parsed(&text);
    let root = choice_id(
        None,
        &[
            "applications.omarchy.launch.browser".into(),
            "applications.omarchy.launch.terminal".into(),
        ],
        &["browser".into(), "terminal".into(), "none".into()],
    );
    assert_eq!(value["root"], root);
    assert_eq!(
        value["nodes"][&root]["question"],
        "Which apps does `transcript` ask for?"
    );
    assert_eq!(option_labels(&value), ["browser", "terminal", "none"]);
    assert_eq!(
        value["nodes"][&root]["options"][0]["target"],
        "leaf/applications.omarchy.launch.browser"
    );
    assert_eq!(value["nodes"][&root]["options"][2]["target"], "abstain");
    assert!(value["unplaced"].as_array().unwrap().is_empty());
    assert!(validate(
        &inventory(json!([
            launch("terminal", "terminal"),
            launch("browser", "browser")
        ])),
        &text,
        RULES.as_bytes(),
        Mode::Strict
    )
    .is_ok());
}

#[test]
fn eval_inventory_has_the_reference_shape() {
    let inventory = parse_inventory(include_str!("../../eval/inventory.json")).unwrap();
    let text = build_reference(&inventory, RULES.as_bytes()).unwrap();
    assert_eq!(build_reference(&inventory, RULES.as_bytes()).unwrap(), text);
    validate(&inventory, &text, RULES.as_bytes(), Mode::Strict).unwrap();
    validate(&inventory, &text, RULES.as_bytes(), Mode::Structural).unwrap();
    let value = parsed(&text);
    assert_eq!(
        value["nodes"][value["root"].as_str().unwrap()]["question"],
        "Which area does `transcript` ask for?"
    );
    assert_eq!(
        option_labels(&value),
        ["apps", "media", "volume", "windows", "none"]
    );
    let root = value["root"].as_str().unwrap();
    let windows = value["nodes"][root]["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["label"] == "windows")
        .unwrap();
    let window_node = &value["nodes"][windows["target"].as_str().unwrap()];
    let window_targets: Vec<&str> = window_node["options"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|option| option["target"].as_str())
        .collect();
    assert!(window_targets.contains(&"leaf/display.hyprctl.dispatch.fullscreen"));
    let seek = "leaf/playback.playerctl.position.seconds.plus.seek-forward";
    let seek_parent = value["nodes"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, node)| node["target"] == seek)
        .unwrap();
    assert_eq!(seek_parent.1["type"], "score");
    assert_eq!(seek_parent.1["slot"], "seek_forward");
    assert_eq!(
        seek_parent.1["question"],
        "How much seek does `transcript` ask for?"
    );
    let focus = "leaf/window.omarchywindow.focus.window";
    let focus_parent = value["nodes"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, node)| node["target"] == focus)
        .unwrap();
    assert_eq!(focus_parent.1["options_from"], "open_windows");
    assert_eq!(
        focus_parent.1["question"],
        "Which window does `transcript` ask for?"
    );
    assert!(value["unplaced"].as_array().unwrap().is_empty());
    assert!(!text.contains("\"argv\""));
}

#[test]
fn six_applications_slice_by_plain_names() {
    let actions: Vec<_> = (1..=6)
        .map(|index| launch(&format!("app{index:02}"), &format!("app{index:02}")))
        .collect();
    let text = build(Value::Array(actions));
    let value = parsed(&text);
    assert_eq!(option_labels(&value), ["apps-a-e", "app06", "none"]);
    assert!(value["unplaced"].as_array().unwrap().is_empty());
    assert!(all_labels(&value).iter().all(|label| !opaque(label)));
}

#[test]
fn twenty_six_applications_fit_by_slicing() {
    let actions: Vec<_> = (1..=26)
        .map(|index| launch(&format!("app{index:02}"), &format!("app{index:02}")))
        .collect();
    let owned = inventory(Value::Array(actions));
    let text = build_reference(&owned, RULES.as_bytes()).unwrap();
    let value = parsed(&text);
    assert!(value["unplaced"].as_array().unwrap().is_empty());
    let labels = all_labels(&value);
    assert!(labels.iter().any(|label| label == "app01"));
    assert!(labels.iter().any(|label| label == "app26"));
    assert!(labels.iter().all(|label| !opaque(label)));
}

#[test]
fn open_spotify_keeps_the_plain_app_name() {
    let text = build(json!([
        launch("browser", "browser"),
        launch("editor", "editor"),
        launch("nautilus", "nautilus"),
        launch("signal", "signal"),
        launch("spotify", "spotify"),
        launch("terminal", "terminal")
    ]));
    let value = parsed(&text);
    let labels = all_labels(&value);
    assert!(labels.iter().any(|label| label == "spotify"), "{labels:?}");
    assert!(labels.iter().all(|label| !opaque(label)), "{labels:?}");
}

#[test]
fn the_validator_rejects_a_repeated_sibling_description() {
    let actions = json!([launch("browser", "browser"), launch("terminal", "terminal")]);
    let owned = inventory(actions);
    let text = build_reference(&owned, RULES.as_bytes()).unwrap();
    let mut value = parsed(&text);
    let root = value["root"].as_str().unwrap().to_string();
    value["nodes"][&root]["options"][0]["description"] = json!("Open an application");
    value["nodes"][&root]["options"][1]["description"] = json!("Open an application");
    let edited = format!("{}\n", serde_json::to_string_pretty(&value).unwrap());
    let err = validate(&owned, &edited, RULES.as_bytes(), Mode::Structural).unwrap_err();
    assert!(err.contains("repeats the option description"), "{err}");
}

#[test]
fn the_validator_rejects_a_concatenated_range_label() {
    let owned = inventory(json!([launch("browser", "browser")]));
    for label in [
        "mute-raise",
        "1password-nautilus",
        "5-minus-netflix-fullscreen",
    ] {
        let text = one_choice(
            "Which apps does `transcript` ask for?",
            label,
            "applications.omarchy.launch.browser",
        );
        let err = validate(&owned, &text, RULES.as_bytes(), Mode::Structural).unwrap_err();
        assert!(err.contains("concatenated range"), "{label}: {err}");
    }
}

#[test]
fn the_validator_rejects_an_opaque_chunk_label() {
    let owned = inventory(json!([launch("browser", "browser")]));
    let text = one_choice(
        "Which apps does `transcript` ask for?",
        "c1",
        "applications.omarchy.launch.browser",
    );
    let err = validate(&owned, &text, RULES.as_bytes(), Mode::Structural).unwrap_err();
    assert!(err.contains("opaque"), "{err}");
}

#[test]
fn colliding_labels_gain_a_numeric_suffix() {
    let text = build(json!([
        launch("browser", "browser"),
        launch("terminal", "browser")
    ]));
    let labels = option_labels(&parsed(&text));
    let entities: Vec<_> = labels.into_iter().filter(|label| label != "none").collect();
    assert_eq!(entities.len(), 2);
    assert_ne!(entities[0], entities[1]);
    assert!(
        entities.iter().any(|label| label == "browser"),
        "{entities:?}"
    );
    assert!(
        entities.iter().any(|label| label == "browser-2"),
        "{entities:?}"
    );
}

fn all_labels(value: &Value) -> Vec<String> {
    let mut labels = Vec::new();
    if let Some(nodes) = value["nodes"].as_object() {
        for node in nodes.values() {
            if let Some(options) = node["options"].as_array() {
                for option in options {
                    if let Some(label) = option["label"].as_str() {
                        labels.push(label.to_string());
                    }
                }
            }
        }
    }
    labels
}

fn letter_span_label(label: &str) -> bool {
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
    parts.next().is_none()
        && !head.is_empty()
        && head.chars().all(|ch| ch.is_ascii_lowercase())
        && start.len() == 1
        && end.len() == 1
        && start.chars().all(|ch| ch.is_ascii_lowercase())
        && end.chars().all(|ch| ch.is_ascii_lowercase())
}

fn opaque(label: &str) -> bool {
    let bytes = label.as_bytes();
    bytes.len() >= 2
        && (bytes[0] == b'c' || bytes[0] == b'b')
        && bytes[1..].iter().all(|byte| byte.is_ascii_digit())
}

#[test]
fn schema_rejects_a_non_conforming_graph() {
    let owned = inventory(json!([]));
    let err = validate(&owned, "{}\n", RULES.as_bytes(), Mode::Structural).unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn renaming_a_choice_id_fails_structural_validation() {
    let actions = json!([launch("browser", "browser"), launch("terminal", "terminal")]);
    let owned = inventory(actions);
    let text = build_reference(&owned, RULES.as_bytes()).unwrap();
    let mut value = parsed(&text);
    let root = value["root"].as_str().unwrap().to_string();
    let node = value["nodes"][&root].take();
    value["nodes"].as_object_mut().unwrap().remove(&root);
    let fake = "choice/0123456789abcdef".to_string();
    value["nodes"]
        .as_object_mut()
        .unwrap()
        .insert(fake.clone(), node);
    value["root"] = Value::String(fake);
    let edited = format!("{}\n", serde_json::to_string_pretty(&value).unwrap());
    let err = validate(&owned, &edited, RULES.as_bytes(), Mode::Structural).unwrap_err();
    assert!(err.contains("not the choice hash"), "{err}");
}

#[test]
fn structural_accepts_a_classify_action_under_a_non_keyword_group() {
    let action = json!({
        "id": "display.hyprctl.dispatch.fullscreen",
        "group": "display",
        "label": "fullscreen",
        "classify": true,
        "argv": ["hyprctl", "dispatch", "fullscreen"],
        "summary": "Toggle fullscreen",
        "confirm": "Toggle fullscreen",
        "slots": []
    });
    let owned = inventory(json!([action]));
    let text = one_choice(
        "Which session does `transcript` ask for?",
        "fullscreen",
        "display.hyprctl.dispatch.fullscreen",
    );
    validate(&owned, &text, RULES.as_bytes(), Mode::Structural).unwrap();
    assert!(validate(&owned, &text, RULES.as_bytes(), Mode::Strict).is_err());
}

#[test]
fn structural_rejects_a_list_action_under_the_wrong_group() {
    let owned = inventory(json!([launch("browser", "browser")]));
    let text = one_choice(
        "Which volume does `transcript` ask for?",
        "browser",
        "applications.omarchy.launch.browser",
    );
    let err = validate(&owned, &text, RULES.as_bytes(), Mode::Structural).unwrap_err();
    assert!(err.contains("inventory group"), "{err}");
}

#[test]
fn duplicate_action_ids_are_rejected() {
    let err = build_reference(
        &inventory(json!([
            launch("browser", "browser"),
            launch("browser", "other")
        ])),
        RULES.as_bytes(),
    )
    .unwrap_err();
    assert!(err.contains("duplicate"), "{err}");
}

#[test]
fn the_prompt_includes_the_rulebook() {
    let text = prompt_text();
    assert!(text.contains("Offline reference builder"));
    assert!(text.contains("Choice, not a yes/no node"));
    assert!(text.contains("## Validator"));
}

fn one_choice(question: &str, label: &str, action_id: &str) -> String {
    let leaf_id = format!("leaf/{action_id}");
    let id = choice_id(
        None,
        &[action_id.to_string()],
        &[label.to_string(), "none".to_string()],
    );
    let mut choice = Map::new();
    choice.insert("type".into(), json!("choice"));
    choice.insert("question".into(), json!(question));
    choice.insert(
        "options".into(),
        json!([
            {"label": label, "description": "One action", "target": leaf_id},
            {"label": "none", "description": "none of these", "target": "abstain"}
        ]),
    );
    let mut leaf = Map::new();
    leaf.insert("type".into(), json!("leaf"));
    leaf.insert("action_id".into(), json!(action_id));
    let mut nodes = Map::new();
    let mut pairs = vec![
        (id.clone(), Value::Object(choice)),
        (leaf_id, Value::Object(leaf)),
    ];
    pairs.sort_by(|left, right| left.0.cmp(&right.0));
    for (key, node) in pairs {
        nodes.insert(key, node);
    }
    let mut root = Map::new();
    root.insert("version".into(), json!(2));
    root.insert("rules_sha256".into(), json!("0".repeat(64)));
    root.insert("inventory_sha256".into(), json!("0".repeat(64)));
    root.insert("root".into(), json!(id));
    root.insert("nodes".into(), Value::Object(nodes));
    root.insert("unplaced".into(), json!([]));
    format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(root)).unwrap()
    )
}

#[test]
fn omarchy_4_5_fixture_routes_without_playerctl_or_opaque_labels() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../navigator-extract/tests/fixtures/omarchy-4.5");
    let (machine, vet) = navigator_extract::FixtureMachine::open(&root).unwrap();
    let inventory = navigator_extract::extract(&machine, &vet).unwrap();
    navigator_extract::validate_schema(&inventory).unwrap();

    let lock = inventory
        .actions
        .iter()
        .find(|action| {
            action
                .argv
                .as_ref()
                .is_some_and(|argv| argv[1..].join(" ") == "lock")
        })
        .unwrap();
    assert_eq!(lock.group, "session");
    let text_size = inventory
        .actions
        .iter()
        .find(|action| {
            action
                .argv
                .as_ref()
                .is_some_and(|argv| argv.join(" ").contains("text-size"))
        })
        .unwrap();
    assert_eq!(text_size.group, "display");
    let record = inventory
        .actions
        .iter()
        .find(|action| {
            action
                .argv
                .as_ref()
                .is_some_and(|argv| argv.iter().any(|item| item == "screenrecord"))
        })
        .unwrap();
    assert_eq!(record.group, "display");
    assert!(inventory
        .actions
        .iter()
        .all(|action| action.argv_view().first().map(String::as_str) != Some("playerctl")));
    assert!(inventory
        .actions
        .iter()
        .all(|action| action.argv_view().first().map(String::as_str) != Some("omarchy-window")));

    let set = inventory
        .actions
        .iter()
        .find(|action| {
            action.score.as_deref() == Some("volume_absolute")
                && action.argv_view().first().map(String::as_str) == Some("wpctl")
        })
        .unwrap();
    assert_eq!(set.group, "volume");

    let spotify = inventory
        .actions
        .iter()
        .find(|action| action.argv_view().last().map(String::as_str) == Some("spotify"))
        .unwrap();
    assert_eq!(spotify.label, "spotify");
    let netflix = inventory
        .actions
        .iter()
        .find(|action| action.label == "netflix")
        .unwrap();
    assert_eq!(netflix.table.as_deref(), Some("navigator"));
    assert_eq!(
        netflix.argv_view().first().map(String::as_str),
        Some("chromium")
    );
    assert!(inventory
        .actions
        .iter()
        .any(|action| action.label == "netflix-play"));
    assert!(inventory
        .actions
        .iter()
        .any(|action| action.label == "play-pause"));

    let player = inventory
        .probes
        .iter()
        .find(|probe| probe.tool == "playerctl")
        .unwrap();
    assert!(!player.present);
    assert_eq!(player.requirement, "recommended");
    assert_eq!(
        player.detail,
        "recommended: playerctl — enables precise seek and media control for any player"
    );
    assert!(navigator_extract::recommendation_lines(&inventory)
        .iter()
        .any(|line| line == &player.detail));

    let text = build_reference(&inventory, RULES.as_bytes()).unwrap();
    let value = parsed(&text);
    let labels = all_labels(&value);
    assert!(labels.iter().any(|label| label == "spotify"), "{labels:?}");
    assert!(labels.iter().all(|label| !opaque(label)), "{labels:?}");
    let depth = graph_depth(&value);
    assert!(depth <= 4, "depth {depth}");
    let actions = inventory.actions.len();
    let nodes = value["nodes"].as_object().unwrap().len();
    let drops = value["unplaced"].as_array().unwrap().len();
    println!(
        "omarchy-4.5 graph stats: actions={actions} nodes={nodes} depth={depth} drops={drops}"
    );
    assert_eq!(drops, 0, "{}", value["unplaced"]);
}

#[test]
fn a_large_category_is_a_catalog_and_is_not_dropped() {
    let mut rows = Vec::new();
    for index in 0..8 {
        let name = format!("app{index:02}");
        let mut row = launch(&name, &name);
        row["category"] = json!("watch");
        rows.push(row);
    }
    let owned = inventory(Value::Array(rows));
    let text = build_reference(&owned, RULES.as_bytes()).unwrap();
    validate(&owned, &text, RULES.as_bytes(), Mode::Strict).unwrap();
    let value = parsed(&text);
    assert!(
        value["unplaced"].as_array().unwrap().is_empty(),
        "{}",
        value["unplaced"]
    );
    assert!(graph_depth(&value) <= 4, "depth {}", graph_depth(&value));
    let catalog = value["nodes"]
        .as_object()
        .unwrap()
        .values()
        .any(|node| node["options_from"] == "installed_apps");
    assert!(catalog, "a large category was not a catalog");
}

#[test]
fn reference_host_inventory_places_every_action_without_a_cycle() {
    let inventory = parse_inventory(include_str!("../tests/fixtures/reference_host.json")).unwrap();
    assert_eq!(inventory.actions.len(), 85);
    assert!(
        !include_str!("../tests/fixtures/reference_host.json").contains("/home/"),
        "fixture contains a home path"
    );
    let text = build_reference(&inventory, RULES.as_bytes()).unwrap();
    validate(&inventory, &text, RULES.as_bytes(), Mode::Structural).unwrap();
    validate(&inventory, &text, RULES.as_bytes(), Mode::Strict).unwrap();
    let value = parsed(&text);
    let drops = value["unplaced"].as_array().unwrap().len();
    let depth = graph_depth(&value);
    let nodes = value["nodes"].as_object().unwrap().len();
    let root = value["root"].as_str().unwrap();
    let root_labels = option_labels(&value);
    println!(
        "reference_host graph stats: actions={} nodes={nodes} depth={depth} drops={drops} root={root_labels:?}",
        inventory.actions.len()
    );
    assert_eq!(drops, 0, "{}", value["unplaced"]);
    assert!(depth <= 4, "depth {depth}");
    assert!(!text.contains("choice/collision"));
    for label in [
        "volume",
        "display",
        "media",
        "apps",
        "windows",
        "workspaces",
        "system",
    ] {
        assert!(
            root_labels.iter().any(|item| item == label),
            "root is missing {label}: {root_labels:?}"
        );
    }
    let labels = all_labels(&value);
    assert!(
        labels.iter().all(|label| !letter_span_label(label)),
        "letter span survived: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "brighter"),
        "brightness up is not labeled brighter: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "dimmer"),
        "brightness down is not labeled dimmer: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "1-5"),
        "workspaces are not grouped 1-5: {labels:?}"
    );
    let leaves = reachable_leaves(&value, root);
    for (phrase, id) in [
        ("volume up", "volume.omarchy.audio.output.volume.raise"),
        (
            "set volume to 30",
            "volume.omarchy.audio.output.volume.level.volume-absolute",
        ),
        ("pause netflix", "playback.wtype.k.space"),
        (
            "open netflix",
            "applications.omarchylaunchwebapp.httpswwwnetflixcom",
        ),
        ("open spotify", "applications.omarchy.launch.spotify"),
        ("skip forward 30 seconds", "playback.wtype.k.right"),
        (
            "go to workspace 5",
            "workspace.hyprctl.dispatch.workspace.5",
        ),
    ] {
        assert!(
            leaves.iter().any(|leaf| leaf == id),
            "{phrase} leaf {id} is not reachable"
        );
    }
}

fn reachable_leaves(value: &Value, root: &str) -> Vec<String> {
    fn walk(nodes: &Value, id: &str, out: &mut Vec<String>) {
        let Some(node) = nodes.get(id) else {
            return;
        };
        if let Some(action) = node.get("action_id").and_then(|item| item.as_str()) {
            out.push(action.to_string());
        }
        if let Some(target) = node.get("target").and_then(|item| item.as_str()) {
            if target != "abstain" {
                walk(nodes, target, out);
            }
        }
        if let Some(options) = node.get("options").and_then(|item| item.as_array()) {
            for option in options {
                if let Some(target) = option.get("target").and_then(|item| item.as_str()) {
                    if target != "abstain" {
                        walk(nodes, target, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(&value["nodes"], root, &mut out);
    out
}

fn graph_depth(value: &Value) -> usize {
    let root = value["root"].as_str().unwrap();
    fn walk(nodes: &Value, id: &str) -> usize {
        let Some(node) = nodes.get(id) else {
            return 0;
        };
        let mut best = 0;
        if let Some(target) = node.get("target").and_then(|item| item.as_str()) {
            if target != "abstain" {
                best = best.max(walk(nodes, target));
            }
        }
        if let Some(options) = node.get("options").and_then(|item| item.as_array()) {
            for option in options {
                if let Some(target) = option.get("target").and_then(|item| item.as_str()) {
                    if target != "abstain" {
                        best = best.max(walk(nodes, target));
                    }
                }
            }
        }
        1 + best
    }
    walk(&value["nodes"], root)
}

#[test]
fn lua_workspaces_still_span_one_to_five() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../navigator-extract/tests/fixtures/dispatch-lua");
    let (machine, vet) = navigator_extract::FixtureMachine::open(&root).unwrap();
    let inventory = navigator_extract::extract(&machine, &vet).unwrap();
    let text = build_reference(&inventory, RULES.as_bytes()).unwrap();
    validate(&inventory, &text, RULES.as_bytes(), Mode::Structural).unwrap();
    let value = parsed(&text);
    let labels = all_labels(&value);
    assert!(
        labels.iter().any(|label| label == "1-5"),
        "lua workspaces did not span 1-5: {labels:?}"
    );
    let blob = text;
    assert!(blob.contains("hl.dsp.focus({ workspace = \\\"2\\\" })"));
    assert!(!blob.contains("\"workspace\", \"2\""));
}
