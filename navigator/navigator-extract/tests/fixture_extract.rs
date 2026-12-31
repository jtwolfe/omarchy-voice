use std::process::Command;

use navigator_extract::{
    action_id, canonical_json, canonical_sha256, extract, validate_schema, FixtureMachine,
};

fn placeholder() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/placeholder")
}

#[test]
fn fixture_inventory_is_canonical_schema_valid_and_deterministic() {
    let (machine, vet) = FixtureMachine::open(placeholder()).unwrap();
    let first = extract(&machine, &vet).unwrap();
    let second = extract(&machine, &vet).unwrap();
    let text = canonical_json(&first).unwrap();
    assert_eq!(text, canonical_json(&second).unwrap());
    assert_eq!(canonical_sha256(&first).unwrap().len(), 64);
    assert!(text.ends_with('\n'));
    assert!(!text.contains('\t'));
    assert_eq!(
        first.vet_sha256,
        "5a802a6af05de813a383a1e66c9d0676903b55f20e3ba20c75ede51d1a0e7add"
    );
    validate_schema(&first).unwrap();

    let ids: Vec<_> = first
        .actions
        .iter()
        .map(|action| action.id.as_str())
        .collect();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids, sorted);

    assert!(ids.contains(&"applications.omarchy.launch.examplebrowser"));
    assert!(ids.contains(&"applications.gtklaunch.examplenoisedesktop"));
    assert!(!ids.contains(&"applications.omarchy.launch.editor"));
    assert!(!ids.iter().any(|id| id.contains("hidden")));
    assert!(!ids
        .iter()
        .any(|id| id.contains("wpctl") || id.contains("pactl")));

    let browser = first
        .actions
        .iter()
        .find(|action| action.id == "applications.omarchy.launch.examplebrowser")
        .unwrap();
    assert_eq!(browser.summary, "Example Browser");
    assert_eq!(browser.list.as_deref(), Some("applications"));
    assert!(browser.phrases.as_ref().is_some_and(
        |phrases| phrases.generated && phrases.items.iter().any(|item| item == "browser")
    ));

    let seek = action_id(
        "playback",
        &["playerctl".into(), "position".into(), "{seconds}+".into()],
        Some("seek_forward"),
    )
    .unwrap();
    let seek_action = first
        .actions
        .iter()
        .find(|action| action.id == seek)
        .unwrap();
    assert_eq!(seek_action.label, "seek-forward");
    assert_eq!(seek_action.confirm, "Skipped ahead");
    assert_eq!(seek_action.list.as_deref(), Some("players"));
    assert!(seek_action.argv.is_none());
    assert_eq!(
        seek_action.argv_template.as_ref().unwrap(),
        &vec![
            "playerctl".to_string(),
            "position".to_string(),
            "{seconds}+".to_string()
        ]
    );

    let focus = first
        .actions
        .iter()
        .find(|action| action.id == "window.omarchywindow.focus.window")
        .unwrap();
    assert_eq!(focus.slots.len(), 1);
    assert_eq!(focus.slots[0].name, "window");
    assert_eq!(focus.confirm, "Focusing window");

    let fullscreen = first
        .actions
        .iter()
        .find(|action| action.id == "window.hyprctl.dispatch.fullscreen")
        .unwrap();
    assert_eq!(fullscreen.origin.as_deref(), Some("hyprland-bind"));
    assert_eq!(fullscreen.classify, Some(true));

    let workspace = first
        .actions
        .iter()
        .find(|action| action.id == "workspace.hyprctl.dispatch.workspace.1")
        .unwrap();
    assert_eq!(workspace.origin.as_deref(), Some("hyprland-bind"));
    assert_eq!(workspace.confirm, "Workspace 1");
    assert!(first
        .actions
        .iter()
        .any(|action| action.id == "workspace.hyprctl.dispatch.workspace.main"));
    assert!(!first.actions.iter().any(|action| action.label == "pin"));

    let speed = first
        .score_slots
        .iter()
        .find(|slot| slot.name == "playback_speed")
        .unwrap();
    assert!(!speed.runnable);

    let shortcut = first
        .capabilities
        .iter()
        .find(|cap| cap.source == "shortcut" && cap.effect == "seek_forward")
        .unwrap();
    assert_eq!(shortcut.action_id.as_deref(), Some(seek.as_str()));
    assert!(shortcut.reason.is_none());

    let mpv = first
        .capabilities
        .iter()
        .find(|cap| cap.source == "mpv" && cap.effect == "seek_relative")
        .unwrap();
    assert!(mpv.action_id.as_deref().unwrap().contains("player"));
    assert_eq!(mpv.score.as_deref(), Some("seek_forward"));

    let reasons: Vec<_> = first
        .rejected
        .iter()
        .map(|row| format!("{}:{}", row.source, row.reason))
        .collect();
    assert!(reasons.iter().any(|row| row == "desktop:nodisplay"));
    assert!(reasons.iter().any(|row| row == "desktop:hidden"));
    assert!(reasons.iter().any(|row| row == "desktop:not-application"));
    assert!(reasons
        .iter()
        .any(|row| row == "desktop:no-allowlisted-argv"));
    assert!(reasons.iter().any(|row| row == "omarchy:no-argv"));
    assert!(reasons.iter().any(|row| row == "omarchy:no-group"));
    assert!(reasons.iter().any(|row| row == "hyprland:no-group"));
    assert!(reasons.iter().any(|row| row == "hyprland:vet"));
    assert!(reasons.iter().any(|row| row == "media:duplicate"));
    assert!(reasons.iter().any(|row| row == "media:query"));
    assert!(!first
        .rejected
        .iter()
        .any(|row| row.detail.contains("example-noise")));
    assert!(first
        .rejected
        .iter()
        .any(|row| row.reason == "vet" && row.detail == "bad name"));
    assert!(
        first
            .actions
            .iter()
            .any(|action| action.label == "focus-left"
                && action.table.as_deref() == Some("navigator"))
    );
    let dialect = first
        .capabilities
        .iter()
        .find(|cap| cap.effect == "dispatch-dialect")
        .unwrap();
    assert_eq!(dialect.source, "hyprland");
    assert_eq!(dialect.detail, "classic; fixture");
}

#[test]
fn the_binary_prints_the_same_fixture_bytes() {
    let bin = env!("CARGO_BIN_EXE_navigator-extract");
    let output = Command::new(bin)
        .args(["--fixture", placeholder().to_str().unwrap(), "--stdout"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (machine, vet) = FixtureMachine::open(placeholder()).unwrap();
    let expected = canonical_json(&extract(&machine, &vet).unwrap()).unwrap();
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn lua_dispatch_uses_hl_dsp_and_records_the_dialect() {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dispatch-lua");
    let (machine, vet) = FixtureMachine::open(&root).unwrap();
    let inventory = extract(&machine, &vet).unwrap();
    validate_schema(&inventory).unwrap();
    let dialect = inventory
        .capabilities
        .iter()
        .find(|cap| cap.effect == "dispatch-dialect")
        .unwrap();
    assert_eq!(dialect.detail, "lua; fixture");
    let workspace = inventory
        .actions
        .iter()
        .find(|action| action.label == "2" && action.group == "workspace")
        .unwrap();
    assert_eq!(
        workspace.argv.as_ref().unwrap(),
        &vec![
            "hyprctl".to_string(),
            "dispatch".to_string(),
            "hl.dsp.focus({ workspace = \"2\" })".to_string(),
        ]
    );
    assert_eq!(workspace.confirm, "Workspace 2");
    assert_eq!(workspace.table.as_deref(), Some("navigator"));
    let bound = inventory
        .actions
        .iter()
        .find(|action| action.label == "1" && action.group == "workspace")
        .unwrap();
    assert_eq!(bound.origin.as_deref(), Some("hyprland-bind"));
    let close = inventory
        .actions
        .iter()
        .find(|action| action.label == "killactive")
        .unwrap();
    assert_eq!(close.argv.as_ref().unwrap()[2], "hl.dsp.window.close()");
    assert_eq!(close.summary, "Close the window");
    assert_eq!(close.group, "window");
    let fullscreen = inventory
        .actions
        .iter()
        .find(|action| action.label == "fullscreen" && action.group == "window")
        .unwrap();
    assert_eq!(
        fullscreen.argv.as_ref().unwrap()[2],
        "hl.dsp.window.fullscreen()"
    );
    let left = inventory
        .actions
        .iter()
        .find(|action| action.label == "focus-left")
        .unwrap();
    assert_eq!(
        left.argv.as_ref().unwrap()[2],
        "hl.dsp.focus({ direction = \"left\" })"
    );
    let send = inventory
        .actions
        .iter()
        .find(|action| action.label == "send-window")
        .unwrap();
    assert!(send.argv.as_ref().unwrap()[2].contains("follow = false"));
    let focus = inventory
        .actions
        .iter()
        .find(|action| action.label == "focus-app")
        .unwrap();
    assert!(focus.argv_template.as_ref().unwrap()[2].contains("class:{window}"));
    assert!(inventory
        .rejected
        .iter()
        .any(|row| row.reason == "unmapped" && row.detail.contains("togglesplit")));
    assert!(inventory
        .rejected
        .iter()
        .any(|row| row.reason == "unmapped" && row.detail.contains("focusmonitor")));
    assert!(!inventory.actions.iter().any(|action| action.label == "pin"));
    assert!(!inventory.actions.iter().any(|action| {
        action
            .argv
            .as_ref()
            .is_some_and(|argv| argv.len() == 4 && argv[2] == "workspace")
    }));
}

#[test]
fn a_web_launcher_desktop_does_not_duplicate_the_site() {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/webapp-dup");
    let (machine, vet) = FixtureMachine::open(&root).unwrap();
    let inventory = extract(&machine, &vet).unwrap();
    validate_schema(&inventory).unwrap();
    let netflix: Vec<_> = inventory
        .actions
        .iter()
        .filter(|action| action.label == "netflix")
        .collect();
    assert_eq!(netflix.len(), 1);
    assert_eq!(
        netflix[0].argv.as_ref().unwrap(),
        &vec![
            "omarchy-launch-webapp".to_string(),
            "https://www.netflix.com".to_string(),
        ]
    );
    let phrases = &netflix[0].phrases.as_ref().unwrap().items;
    assert!(phrases.iter().any(|item| item == "netflix"));
    assert!(phrases.iter().any(|item| item == "streaming"));
    let discord: Vec<_> = inventory
        .actions
        .iter()
        .filter(|action| action.label == "discord")
        .collect();
    assert_eq!(discord.len(), 1);
    assert_eq!(
        discord[0]
            .argv
            .as_ref()
            .unwrap()
            .first()
            .map(String::as_str),
        Some("omarchy-launch-or-focus-webapp")
    );
    assert!(discord[0]
        .phrases
        .as_ref()
        .unwrap()
        .items
        .iter()
        .any(|item| item == "chat"));
    assert!(!inventory.actions.iter().any(|action| {
        action
            .argv
            .as_ref()
            .is_some_and(|argv| argv.iter().any(|item| item.contains("Netflix.desktop")))
    }));
    let browser_holders: Vec<_> = inventory
        .actions
        .iter()
        .filter(|action| {
            action
                .phrases
                .as_ref()
                .is_some_and(|phrases| phrases.items.iter().any(|item| item == "browser"))
        })
        .map(|action| action.label.as_str())
        .collect();
    assert_eq!(browser_holders, vec!["chromium"]);
    let terminal_holders: Vec<_> = inventory
        .actions
        .iter()
        .filter(|action| {
            action
                .phrases
                .as_ref()
                .is_some_and(|phrases| phrases.items.iter().any(|item| item == "terminal"))
        })
        .map(|action| action.label.as_str())
        .collect();
    assert_eq!(terminal_holders, vec!["foot"]);
    assert!(inventory
        .rejected
        .iter()
        .any(|row| { row.reason == "helper" && row.detail.contains("footclient.desktop") }));
    assert!(inventory
        .rejected
        .iter()
        .any(|row| { row.reason == "helper" && row.detail.contains("foot-server.desktop") }));
    assert!(!inventory.actions.iter().any(|action| {
        action.argv.as_ref().is_some_and(|argv| {
            argv.iter().any(|part| {
                let part = part.to_ascii_lowercase();
                part.contains("footclient") || part.contains("foot-server")
            })
        })
    }));
    assert!(inventory.actions.iter().any(|action| {
        action.label == "firefox"
            && action
                .phrases
                .as_ref()
                .is_some_and(|phrases| phrases.items.iter().any(|item| item == "web browser"))
    }));
}
