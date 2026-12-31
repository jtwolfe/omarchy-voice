//! Deterministic inventory assembly. The same host bytes and the same vet produce the same file.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::catalog::{
    confirm_for, groups, keyword_group, sample_argv, score_slots, summary_text, token_ok,
    zoom_argv, DISPATCHERS,
};
use crate::desktop::{companion_base, exclude_reason, launch_token, parse_desktop, DesktopFile};
use crate::ids::{action_id, label_for, pieces_of, sanitize_label};
use crate::machine::{DesktopDefaults, DesktopRecord, Machine};
use crate::model::{
    canonical_argv, canonical_json, cut_chars, validate_schema, Action, Capability, Inventory,
    Phrases, Probe, Rejected, Slot,
};
use crate::phrases::{app_category, phrase_items, phrase_whole, role_name};
use crate::vet::Vet;

#[derive(Clone, Copy)]
enum Placement {
    Fixed {
        list: &'static str,
        group: &'static str,
    },
    Menu,
    Classify,
}

struct Draft {
    argv: Vec<String>,
    template: bool,
    score: Option<String>,
    group: String,
    list: Option<String>,
    classify: bool,
    summary: String,
    confirm: String,
    origin: Option<String>,
    label: Option<String>,
    table: Option<String>,
    category: Option<String>,
    phrases: Option<Phrases>,
    id: String,
}

struct Bag {
    drafts: Vec<Draft>,
    kept: HashSet<String>,
    rejected: Vec<Rejected>,
    mpv_player: bool,
    dialect: crate::dispatch::Dialect,
    dialect_detail: String,
    role_keep: Vec<(String, String)>,
}

pub fn extract(machine: &dyn Machine, vet: &dyn Vet) -> Result<Inventory, String> {
    let mut bag = Bag {
        drafts: Vec::new(),
        kept: HashSet::new(),
        rejected: Vec::new(),
        mpv_player: false,
        dialect: crate::dispatch::Dialect::Classic,
        dialect_detail: "classic; hyprctl absent".into(),
        role_keep: Vec::new(),
    };
    bag.desktops(machine, vet)?;
    bag.commands(machine, vet)?;
    bag.windows(machine, vet)?;
    bag.hyprland(machine, vet)?;
    bag.media(machine, vet)?;
    bag.fill_phrases();
    bag.lock_roles();
    assign_ids(&mut bag.drafts)?;
    let mut actions = bag.drafts.iter().map(Draft::to_action).collect::<Vec<_>>();
    let capabilities = capabilities_for(&actions, bag.mpv_player, &bag.dialect_detail);
    actions.sort_by(|left, right| left.id.cmp(&right.id));
    bag.rejected.sort_by(|left, right| {
        (&left.source, &left.reason, &left.detail).cmp(&(
            &right.source,
            &right.reason,
            &right.detail,
        ))
    });
    let inventory = Inventory {
        version: 2,
        vet_sha256: vet.sha256().to_string(),
        groups: groups(),
        score_slots: score_slots(),
        actions,
        capabilities,
        probes: tool_probes(machine),
        rejected: bag.rejected,
    };
    validate_schema(&inventory)?;
    Ok(inventory)
}

pub fn write_inventory(path: &std::path::Path, inventory: &Inventory) -> Result<(), String> {
    let text = canonical_json(inventory)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
    }
    let tmp = path.with_extension("json.part");
    std::fs::write(&tmp, text.as_bytes()).map_err(|err| err.to_string())?;
    std::fs::rename(&tmp, path).map_err(|err| err.to_string())?;
    Ok(())
}

impl Draft {
    fn to_action(&self) -> Action {
        let slots = slots_of(&self.argv);
        Action {
            id: self.id.clone(),
            group: self.group.clone(),
            label: self
                .label
                .clone()
                .unwrap_or_else(|| label_for(&self.argv, self.score.as_deref())),
            table: self.table.clone(),
            list: self.list.clone(),
            classify: if self.classify { Some(true) } else { None },
            argv: if self.template {
                None
            } else {
                Some(self.argv.clone())
            },
            argv_template: if self.template {
                Some(self.argv.clone())
            } else {
                None
            },
            summary: self.summary.clone(),
            confirm: self.confirm.clone(),
            origin: self.origin.clone(),
            score: self.score.clone(),
            category: self.category.clone(),
            phrases: self.phrases.clone(),
            slots,
        }
    }
}

impl Bag {
    fn desktops(&mut self, machine: &dyn Machine, vet: &dyn Vet) -> Result<(), String> {
        let records = machine.desktop_files()?;
        let raw = machine.desktop_defaults()?;
        let defaults = resolve_defaults(&raw, &records);
        let mut seen = HashSet::new();
        let mut metas = Vec::new();
        for record in &records {
            if !seen.insert(record.file_name.clone()) {
                continue;
            }
            if is_client_server_helper(&record.file_name, &records) {
                self.reject("desktop", "helper", &record.file_name);
                continue;
            }
            let file = parse_desktop(&record.file_name, &record.text);
            let try_ok = file.try_exec.is_empty() || machine.command_exists(&file.try_exec);
            if let Some(reason) = exclude_reason(&file, try_ok) {
                self.reject("desktop", reason, &record.file_name);
                continue;
            }
            let token = launch_token(&file.id);
            if token.is_empty() {
                self.reject("desktop", "no-allowlisted-argv", &record.file_name);
                continue;
            }
            if record.user && web_launcher_url(&file.exec).is_some() {
                self.upsert_web_launcher(&file)?;
                continue;
            }
            let desktop_id = record.file_name.clone();
            let summary = summary_text(&file.name, &format!("Open {token}"));
            let plain = plain_app_label(&file.name, &token);
            let omarchy = vec!["omarchy".into(), "launch".into(), token];
            let accepted = vet.check(&omarchy)?.is_none();
            let argv = if accepted {
                omarchy
            } else {
                vec!["gtk-launch".into(), desktop_id.clone()]
            };
            let phrases = desktop_phrases(&file);
            let category = app_category(&file.categories).to_string();
            let phrases = if phrases.items.is_empty() {
                None
            } else {
                Some(phrases)
            };
            self.consider_with(
                vet,
                "desktop",
                argv.clone(),
                false,
                None,
                Placement::Fixed {
                    list: "applications",
                    group: "applications",
                },
                summary,
                Some(plain),
                if accepted {
                    None
                } else {
                    Some("navigator".to_string())
                },
                accepted,
            )?;
            self.set_meta(&argv, Some(category), phrases);
            metas.push(DeskMeta {
                argv,
                categories: file.categories.clone(),
                desktop_id,
            });
            if record.user && is_web_app(&file) {
                self.web_app(&file)?;
            }
            for action in file.actions {
                if action.exec.is_empty() {
                    self.reject(
                        "desktop",
                        "no-allowlisted-argv",
                        &format!("{} has no argv", action.name),
                    );
                } else {
                    self.reject(
                        "desktop",
                        "raw-exec",
                        &format!("{} is not launched from its Exec line", action.name),
                    );
                }
            }
        }
        self.assign_roles(&metas, &defaults);
        self.exclusive_bare_roles(&metas, &defaults);
        Ok(())
    }

    fn commands(&mut self, machine: &dyn Machine, vet: &dyn Vet) -> Result<(), String> {
        let Some(text) = machine.omarchy_commands()? else {
            return Ok(());
        };
        let rows = parse_command_document(&text)?;
        for row in rows {
            if row.get("hidden").and_then(Value::as_bool) == Some(true)
                || row.get("requires_sudo").and_then(Value::as_bool) == Some(true)
            {
                let route = row
                    .get("route")
                    .and_then(Value::as_str)
                    .unwrap_or("command");
                self.reject("omarchy", "vet", &format!("hidden or sudo: {route}"));
                continue;
            }
            let summary = command_summary(&row);
            let argv_list = command_argv(&row);
            if argv_list.is_empty() {
                let detail = row.get("name").and_then(Value::as_str).unwrap_or("command");
                self.reject("omarchy", "no-argv", detail);
                continue;
            }
            for argv in argv_list {
                self.consider(
                    vet,
                    "omarchy",
                    argv,
                    false,
                    None,
                    Placement::Menu,
                    summary.clone(),
                )?;
            }
        }
        Ok(())
    }

    fn windows(&mut self, machine: &dyn Machine, vet: &dyn Vet) -> Result<(), String> {
        if !machine.tool("omarchy-window") {
            return Ok(());
        }
        for (verb, summary) in [("focus", "Focus a window"), ("close", "Close a window")] {
            let argv = vec!["omarchy-window".into(), verb.into(), "{window}".into()];
            self.consider(
                vet,
                "omarchy",
                argv,
                true,
                None,
                Placement::Fixed {
                    list: "windows",
                    group: "window",
                },
                summary.into(),
            )?;
        }
        Ok(())
    }

    fn hyprland(&mut self, machine: &dyn Machine, vet: &dyn Vet) -> Result<(), String> {
        let report = machine.dispatch_probe()?;
        self.dialect = report.dialect;
        self.dialect_detail = report.detail;
        for name in DISPATCHERS {
            if *name == "workspace" || ARGUED_DISPATCHERS.contains(name) {
                continue;
            }
            let summary = summary_text(&format!("Dispatch {name}"), "Dispatch");
            self.emit_dispatch(vet, name, None, false, Placement::Classify, summary, None)?;
        }
        self.consider(
            vet,
            "hyprland",
            zoom_argv(),
            false,
            None,
            Placement::Classify,
            "Zoom the display".into(),
        )?;

        if machine.tool("hyprctl") {
            if let Some(text) = machine.hyprctl_workspaces()? {
                let (names, bad) = parse_workspaces(&text)?;
                for name in bad {
                    self.reject("hyprland", "vet", &cut_chars(&name, 200));
                }
                let mut workspace_argv = Vec::new();
                for id in 1..=10 {
                    workspace_argv.push(id.to_string());
                }
                for name in names {
                    if !workspace_argv.iter().any(|have| have == &name) {
                        workspace_argv.push(name);
                    }
                }
                for name in workspace_argv {
                    self.emit_dispatch(
                        vet,
                        "workspace",
                        Some(&name),
                        false,
                        Placement::Fixed {
                            list: "workspaces",
                            group: "workspace",
                        },
                        format!("Switch to workspace {name}"),
                        None,
                    )?;
                }
                if let Some(binds) = machine.hyprctl_binds()? {
                    self.binds(vet, &binds)?;
                }
            }
        }
        self.window_dispatch()?;
        self.tag_focused_window();
        Ok(())
    }

    /// Argument-bearing window dispatchers. The bare forms are rejected by vet
    /// for too few arguments, so these fixed argv arrays live on the navigator
    /// table and are never a shell of an Exec line.
    fn window_dispatch(&mut self) -> Result<(), String> {
        let rows = [
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "movefocus".into(),
                    "l".into(),
                ],
                "focus-left",
                "Focus left",
                false,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "movefocus".into(),
                    "r".into(),
                ],
                "focus-right",
                "Focus right",
                false,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "movefocus".into(),
                    "u".into(),
                ],
                "focus-up",
                "Focus up",
                false,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "movefocus".into(),
                    "d".into(),
                ],
                "focus-down",
                "Focus down",
                false,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "movewindow".into(),
                    "l".into(),
                ],
                "move-left",
                "Move left",
                false,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "movewindow".into(),
                    "r".into(),
                ],
                "move-right",
                "Move right",
                false,
            ),
            (
                vec!["hyprctl".into(), "dispatch".into(), "togglefloating".into()],
                "float",
                "Float the window",
                false,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "movetoworkspace".into(),
                    "{workspace}".into(),
                ],
                "move-window",
                "Move to workspace",
                false,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "movetoworkspacesilent".into(),
                    "{workspace}".into(),
                ],
                "send-window",
                "Send to workspace",
                false,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "focuswindow".into(),
                    "class:{window}".into(),
                ],
                "focus-app",
                "Focus a window",
                true,
            ),
            (
                vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "closewindow".into(),
                    "class:{window}".into(),
                ],
                "close-app",
                "Close a window",
                true,
            ),
        ];
        for (classic, label, summary, template) in rows {
            let verb = classic.get(2).map(String::as_str).unwrap_or("");
            let arg = classic.get(3).map(String::as_str);
            let Some(argv) = crate::dispatch::dispatch_argv(self.dialect, verb, arg) else {
                self.reject(
                    "hyprland",
                    "unmapped",
                    &crate::dispatch::unmapped_detail(verb),
                );
                continue;
            };
            let phrases = generated_phrases(&phrase_items(summary));
            self.consider_with(
                &AcceptAll,
                "hyprland",
                argv.clone(),
                template,
                None,
                Placement::Fixed {
                    list: if template { "windows" } else { "menu" },
                    group: "window",
                },
                summary.to_string(),
                Some(label.to_string()),
                Some("navigator".to_string()),
                false,
            )?;
            self.set_meta(&argv, None, phrases);
        }
        Ok(())
    }

    fn tag_focused_window(&mut self) {
        for draft in &mut self.drafts {
            let program = draft.argv.first().map(String::as_str);
            if program != Some("hyprctl") {
                continue;
            }
            let summary = match crate::dispatch::dispatch_verb(&draft.argv).as_deref() {
                Some("killactive") => "Close the window",
                Some("fullscreen") => "Fullscreen the window",
                _ => continue,
            };
            draft.summary = summary.to_string();
            draft.confirm = confirm_for(&draft.argv, draft.score.as_deref(), summary);
            draft.phrases = generated_phrases(&phrase_items(summary));
        }
    }

    fn binds(&mut self, vet: &dyn Vet, text: &str) -> Result<(), String> {
        let value: Value = serde_json::from_str(text)
            .map_err(|_| "hyprctl binds is not JSON; inventory not written".to_string())?;
        let rows = value.as_array().ok_or_else(|| {
            "hyprctl binds is not a JSON array; inventory not written".to_string()
        })?;
        for row in rows {
            let dispatcher = row
                .get("dispatcher")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let arg = row
                .get("arg")
                .and_then(Value::as_str)
                .or_else(|| row.get("args").and_then(Value::as_str))
                .unwrap_or("")
                .trim()
                .to_string();
            if dispatcher.is_empty() {
                continue;
            }
            let arg_ref = if arg.is_empty() {
                None
            } else {
                Some(arg.as_str())
            };
            let Some(argv) = crate::dispatch::dispatch_argv(self.dialect, &dispatcher, arg_ref)
            else {
                self.reject(
                    "hyprland",
                    "unmapped",
                    &crate::dispatch::unmapped_detail(&dispatcher),
                );
                continue;
            };
            if self.mark_origin(&argv) {
                continue;
            }
            let mut sample = vec!["hyprctl".into(), "dispatch".into(), dispatcher];
            if !arg.is_empty() {
                sample.push(arg);
            }
            match vet.check(&sample)? {
                None => {}
                Some(reason) => self.reject("hyprland", "vet", &reason),
            }
        }
        Ok(())
    }

    fn media(&mut self, machine: &dyn Machine, vet: &dyn Vet) -> Result<(), String> {
        self.volume(vet)?;
        let player = machine.tool("playerctl");
        if player {
            self.playerctl(machine, vet)?;
        }
        if machine.tool("brightnessctl") {
            self.brightness(vet)?;
            self.reject("media", "query", "brightnessctl get");
        }
        self.audio_fallback(machine, vet)?;
        self.keys(machine, player)?;
        Ok(())
    }

    fn volume(&mut self, vet: &dyn Vet) -> Result<(), String> {
        for (last, summary) in [
            ("raise", "Raise the output volume one step"),
            ("lower", "Lower the output volume one step"),
            ("mute-toggle", "Toggle mute"),
        ] {
            let argv = vec![
                "omarchy".into(),
                "audio".into(),
                "output".into(),
                "volume".into(),
                last.into(),
            ];
            self.consider(
                vet,
                "media",
                argv,
                false,
                None,
                Placement::Menu,
                summary.into(),
            )?;
        }
        for (score, summary) in [
            ("volume_absolute", "Set the output volume"),
            ("volume_nudge_up", "Raise the output volume by an amount"),
            ("volume_nudge_down", "Lower the output volume by an amount"),
        ] {
            let argv = vec![
                "omarchy".into(),
                "audio".into(),
                "output".into(),
                "volume".into(),
                "{level}".into(),
            ];
            self.consider(
                vet,
                "media",
                argv,
                true,
                Some(score),
                Placement::Menu,
                summary.into(),
            )?;
        }
        Ok(())
    }

    fn playerctl(&mut self, machine: &dyn Machine, vet: &dyn Vet) -> Result<(), String> {
        for verb in ["play", "pause", "play-pause", "stop", "next", "previous"] {
            let argv = vec!["playerctl".into(), verb.into()];
            self.consider(
                vet,
                "media",
                argv,
                false,
                None,
                Placement::Fixed {
                    list: "players",
                    group: "playback",
                },
                format!("Player {verb}"),
            )?;
        }
        for (token, score, summary) in [
            ("{seconds}+", "seek_forward", "Seek forward"),
            ("{seconds}-", "seek_back", "Seek backward"),
            ("{seconds}", "seek_absolute", "Jump to a position"),
        ] {
            let argv = vec!["playerctl".into(), "position".into(), token.into()];
            self.consider(
                vet,
                "media",
                argv,
                true,
                Some(score),
                Placement::Fixed {
                    list: "players",
                    group: "playback",
                },
                summary.into(),
            )?;
        }
        self.reject("media", "query", "playerctl status");
        self.reject("media", "query", "playerctl metadata");
        self.reject("media", "query", "playerctl position");

        let Some(list) = machine.playerctl_list()? else {
            return Ok(());
        };
        let mut any_name = false;
        for name in list.lines() {
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            if !token_ok(name) {
                continue;
            }
            any_name = true;
            if name.starts_with("mpv") {
                self.mpv_player = true;
            }
        }
        if !any_name {
            return Ok(());
        }
        for (token, score, summary) in [
            ("{seconds}+", "seek_forward", "Seek forward on a player"),
            ("{seconds}-", "seek_back", "Seek backward on a player"),
            ("{seconds}", "seek_absolute", "Jump on a player"),
        ] {
            let argv = vec![
                "playerctl".into(),
                "-p".into(),
                "{player}".into(),
                "position".into(),
                token.into(),
            ];
            self.consider(
                vet,
                "media",
                argv,
                true,
                Some(score),
                Placement::Fixed {
                    list: "players",
                    group: "playback",
                },
                summary.into(),
            )?;
        }
        let argv = vec![
            "playerctl".into(),
            "-p".into(),
            "{player}".into(),
            "volume".into(),
            "{level}+".into(),
        ];
        self.consider(
            vet,
            "media",
            argv,
            true,
            Some("player_volume_nudge_up"),
            Placement::Fixed {
                list: "players",
                group: "playback",
            },
            "Raise a player volume".into(),
        )?;
        Ok(())
    }

    fn brightness(&mut self, vet: &dyn Vet) -> Result<(), String> {
        for (token, summary) in [
            ("5%+", "Brightness up one step"),
            ("5%-", "Brightness down one step"),
        ] {
            let argv = vec!["brightnessctl".into(), "set".into(), token.into()];
            self.consider(
                vet,
                "media",
                argv,
                false,
                None,
                Placement::Menu,
                summary.into(),
            )?;
        }
        for (score, summary) in [
            ("brightness_absolute", "Set the brightness"),
            ("brightness_nudge_up", "Raise the brightness by an amount"),
            ("brightness_nudge_down", "Lower the brightness by an amount"),
        ] {
            let argv = vec!["brightnessctl".into(), "set".into(), "{level}".into()];
            self.consider(
                vet,
                "media",
                argv,
                true,
                Some(score),
                Placement::Menu,
                summary.into(),
            )?;
        }
        Ok(())
    }

    fn audio_fallback(&mut self, machine: &dyn Machine, vet: &dyn Vet) -> Result<(), String> {
        let effects = [
            (
                "raise",
                vec![
                    "wpctl".into(),
                    "set-volume".into(),
                    "@DEFAULT_AUDIO_SINK@".into(),
                    "5%+".into(),
                ],
                vec![
                    "pactl".into(),
                    "set-sink-volume".into(),
                    "@DEFAULT_SINK@".into(),
                    "+5%".into(),
                ],
            ),
            (
                "lower",
                vec![
                    "wpctl".into(),
                    "set-volume".into(),
                    "@DEFAULT_AUDIO_SINK@".into(),
                    "5%-".into(),
                ],
                vec![
                    "pactl".into(),
                    "set-sink-volume".into(),
                    "@DEFAULT_SINK@".into(),
                    "-5%".into(),
                ],
            ),
            (
                "mute",
                vec![
                    "wpctl".into(),
                    "set-mute".into(),
                    "@DEFAULT_AUDIO_SINK@".into(),
                    "toggle".into(),
                ],
                vec![
                    "pactl".into(),
                    "set-sink-mute".into(),
                    "@DEFAULT_SINK@".into(),
                    "toggle".into(),
                ],
            ),
        ];
        for (effect, wpctl, pactl) in effects {
            if self.omarchy_effect_kept(effect) {
                continue;
            }
            if machine.tool("wpctl") {
                let before = self.drafts.len();
                self.consider(
                    vet,
                    "media",
                    wpctl,
                    false,
                    None,
                    Placement::Classify,
                    format!("Audio {effect}"),
                )?;
                if self.drafts.len() > before {
                    continue;
                }
            }
            if machine.tool("pactl") {
                self.consider(
                    vet,
                    "media",
                    pactl,
                    false,
                    None,
                    Placement::Classify,
                    format!("Audio {effect}"),
                )?;
            }
        }
        if machine.tool("wpctl") && !self.omarchy_absolute_kept() {
            let argv = vec![
                "wpctl".into(),
                "set-volume".into(),
                "@DEFAULT_AUDIO_SINK@".into(),
                "{level}".into(),
            ];
            self.consider(
                vet,
                "media",
                argv,
                true,
                Some("volume_absolute"),
                Placement::Menu,
                "Set the output volume".into(),
            )?;
        }
        Ok(())
    }

    fn omarchy_absolute_kept(&self) -> bool {
        self.drafts.iter().any(|draft| {
            draft.score.as_deref() == Some("volume_absolute")
                && draft.argv.first().map(String::as_str) == Some("omarchy")
                && draft.argv.iter().any(|item| item == "volume")
        })
    }

    fn omarchy_effect_kept(&self, effect: &str) -> bool {
        let last = match effect {
            "raise" => "raise",
            "lower" => "lower",
            "mute" => "mute-toggle",
            _ => return false,
        };
        self.drafts.iter().any(|draft| {
            !draft.template
                && draft.argv.first().map(String::as_str) == Some("omarchy")
                && draft.argv.get(1).map(String::as_str) == Some("audio")
                && draft.argv.last().map(String::as_str) == Some(last)
        })
    }

    fn upsert_web_launcher(&mut self, file: &DesktopFile) -> Result<(), String> {
        let argv = file.exec.clone();
        let phrases = desktop_phrases(file);
        let key = canonical_argv(&argv);
        let existed = self
            .drafts
            .iter()
            .any(|draft| canonical_argv(&draft.argv) == key);
        if existed {
            self.add_phrases(&argv, &phrases.items);
            return Ok(());
        }
        let plain = plain_app_label(&file.name, &file.id);
        let summary = summary_text(&file.name, &format!("Open {plain}"));
        self.consider_with(
            &AcceptAll,
            "desktop",
            argv.clone(),
            false,
            None,
            Placement::Fixed {
                list: "applications",
                group: "applications",
            },
            summary,
            Some(plain),
            Some("navigator".to_string()),
            false,
        )?;
        self.set_meta(
            &argv,
            Some(app_category(&file.categories).to_string()),
            Some(phrases),
        );
        Ok(())
    }

    fn web_app(&mut self, file: &crate::desktop::DesktopFile) -> Result<(), String> {
        if file.exec.is_empty() || file.exec.len() > 8 {
            self.reject(
                "desktop",
                "no-allowlisted-argv",
                &format!("{} web app exec is not a concrete argv", file.name),
            );
            return Ok(());
        }
        let plain = plain_app_label(&file.name, &file.id);
        let summary = summary_text(&file.name, &format!("Open {plain}"));
        self.consider_with(
            &AcceptAll,
            "desktop",
            file.exec.clone(),
            false,
            None,
            Placement::Fixed {
                list: "applications",
                group: "applications",
            },
            summary,
            Some(plain),
            Some("navigator".to_string()),
            false,
        )
    }

    /// Focused-window Netflix keys, and media-key transport when playerctl is absent.
    fn keys(&mut self, machine: &dyn Machine, playerctl: bool) -> Result<(), String> {
        let Some(tool) = key_tool(machine) else {
            return Ok(());
        };
        for (key, label, summary) in [
            ("space", "netflix-play", "Play or pause Netflix"),
            ("Left", "netflix-back", "Seek back on Netflix"),
            ("Right", "netflix-forward", "Seek forward on Netflix"),
            ("f", "netflix-fullscreen", "Fullscreen Netflix"),
            ("m", "netflix-mute", "Mute Netflix"),
        ] {
            self.key_action(tool, key, label, summary)?;
        }
        if !playerctl {
            for (key, label, summary) in [
                ("XF86AudioPlay", "play-pause", "Play or pause"),
                ("XF86AudioNext", "next", "Next track"),
                ("XF86AudioPrev", "previous", "Previous track"),
                ("XF86AudioStop", "stop", "Stop playback"),
            ] {
                self.key_action(tool, key, label, summary)?;
            }
        }
        Ok(())
    }

    fn key_action(
        &mut self,
        tool: &str,
        key: &str,
        label: &str,
        summary: &str,
    ) -> Result<(), String> {
        let Some(argv) = key_argv(tool, key) else {
            self.reject("shortcut", "keystroke-not-allowlisted", key);
            return Ok(());
        };
        self.consider_with(
            &AcceptAll,
            "shortcut",
            argv,
            false,
            None,
            Placement::Classify,
            summary.to_string(),
            Some(label.to_string()),
            Some("navigator".to_string()),
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_dispatch(
        &mut self,
        vet: &dyn Vet,
        verb: &str,
        arg: Option<&str>,
        template: bool,
        placement: Placement,
        summary: String,
        label: Option<String>,
    ) -> Result<(), String> {
        let Some(argv) = crate::dispatch::dispatch_argv(self.dialect, verb, arg) else {
            self.reject(
                "hyprland",
                "unmapped",
                &crate::dispatch::unmapped_detail(verb),
            );
            return Ok(());
        };
        let lua = self.dialect == crate::dispatch::Dialect::Lua;
        self.consider_with(
            vet,
            "hyprland",
            argv,
            template,
            None,
            placement,
            summary,
            label,
            if lua {
                Some("navigator".to_string())
            } else {
                None
            },
            !lua,
        )
    }

    fn consider(
        &mut self,
        vet: &dyn Vet,
        source: &str,
        argv: Vec<String>,
        template: bool,
        score: Option<&str>,
        placement: Placement,
        summary: String,
    ) -> Result<(), String> {
        self.consider_with(
            vet, source, argv, template, score, placement, summary, None, None, true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn consider_with(
        &mut self,
        vet: &dyn Vet,
        source: &str,
        argv: Vec<String>,
        template: bool,
        score: Option<&str>,
        placement: Placement,
        summary: String,
        label: Option<String>,
        table: Option<String>,
        ask_vet: bool,
    ) -> Result<(), String> {
        if argv.is_empty() || argv.len() > 8 || argv.iter().any(String::is_empty) {
            self.reject(source, "no-argv", &canonical_argv(&argv));
            return Ok(());
        }
        for item in &argv {
            if pieces_of(item).is_err() {
                return Err(format!(
                    "an argv item is empty after id normalization ({}); inventory not written",
                    canonical_argv(&argv)
                ));
            }
        }
        let key = keep_key(template, &argv, score);
        if self.kept.contains(&key) {
            self.reject(source, "duplicate", &cut_chars(&canonical_argv(&argv), 200));
            return Ok(());
        }
        let sample = if template {
            sample_argv(&argv, score)
        } else {
            argv.clone()
        };
        if ask_vet {
            if let Some(reason) = vet.check(&sample)? {
                self.reject(source, "vet", &reason);
                return Ok(());
            }
        }
        let (group, list, classify) = match placement {
            Placement::Fixed { list, group } => (group.to_string(), Some(list.to_string()), false),
            Placement::Menu => match keyword_group(&argv, &summary) {
                Some(group) => (group.to_string(), Some("menu".to_string()), false),
                None => {
                    self.reject(source, "no-group", &cut_chars(&canonical_argv(&argv), 200));
                    return Ok(());
                }
            },
            Placement::Classify => match keyword_group(&argv, &summary) {
                Some(group) => (group.to_string(), None, true),
                None => {
                    self.reject(source, "no-group", &cut_chars(&canonical_argv(&argv), 200));
                    return Ok(());
                }
            },
        };
        let summary = summary_text(&summary, "Command");
        let confirm = confirm_for(&argv, score, &summary);
        self.kept.insert(key);
        self.drafts.push(Draft {
            argv,
            template,
            score: score.map(str::to_string),
            group,
            list,
            classify,
            summary,
            confirm,
            origin: None,
            label,
            table,
            category: None,
            phrases: None,
            id: String::new(),
        });
        Ok(())
    }

    fn mark_origin(&mut self, argv: &[String]) -> bool {
        let key = canonical_argv(argv);
        for draft in &mut self.drafts {
            if !draft.template && canonical_argv(&draft.argv) == key {
                draft.origin = Some("hyprland-bind".into());
                return true;
            }
        }
        false
    }

    fn reject(&mut self, source: &str, reason: &str, detail: &str) {
        self.rejected.push(Rejected {
            source: source.to_string(),
            reason: reason.to_string(),
            detail: cut_chars(detail.trim(), 200),
        });
    }

    fn set_meta(&mut self, argv: &[String], category: Option<String>, phrases: Option<Phrases>) {
        let key = canonical_argv(argv);
        let Some(draft) = self
            .drafts
            .iter_mut()
            .rev()
            .find(|draft| canonical_argv(&draft.argv) == key)
        else {
            return;
        };
        if category.is_some() {
            draft.category = category;
        }
        if phrases.is_some() {
            draft.phrases = phrases;
        }
    }

    fn add_phrases(&mut self, argv: &[String], extra: &[String]) {
        let key = canonical_argv(argv);
        let Some(draft) = self
            .drafts
            .iter_mut()
            .rev()
            .find(|draft| canonical_argv(&draft.argv) == key)
        else {
            return;
        };
        let mut items = draft
            .phrases
            .as_ref()
            .map(|phrases| phrases.items.clone())
            .unwrap_or_default();
        for item in extra {
            if !items.iter().any(|have| have == item) {
                items.push(item.clone());
            }
        }
        items.truncate(12);
        if !items.is_empty() {
            draft.phrases = Some(Phrases {
                generated: true,
                items,
            });
        }
    }

    fn assign_roles(&mut self, metas: &[DeskMeta], defaults: &DesktopDefaults) {
        let count = |role: &str| {
            metas
                .iter()
                .filter(|meta| role_name(&meta.categories) == Some(role))
                .count()
        };
        for meta in metas {
            let mut extra = Vec::new();
            if let Some(role) = role_name(&meta.categories) {
                let named = match role {
                    "browser" => defaults
                        .browser
                        .as_deref()
                        .is_some_and(|id| same_desktop(id, &meta.desktop_id)),
                    "terminal" => defaults
                        .terminal
                        .as_deref()
                        .is_some_and(|id| same_desktop(id, &meta.desktop_id)),
                    _ => false,
                };
                let sole = match role {
                    "browser" => defaults.browser.is_none() && count("browser") == 1,
                    "terminal" => defaults.terminal.is_none() && count("terminal") == 1,
                    "files" => count("files") == 1,
                    "text editor" => count("text editor") == 1,
                    _ => false,
                };
                if named || sole {
                    extra.push(role.to_string());
                }
            }
            if defaults
                .browser
                .as_deref()
                .is_some_and(|id| same_desktop(id, &meta.desktop_id))
                && !extra.iter().any(|item| item == "browser")
            {
                extra.push("browser".to_string());
            }
            if defaults
                .terminal
                .as_deref()
                .is_some_and(|id| same_desktop(id, &meta.desktop_id))
                && !extra.iter().any(|item| item == "terminal")
            {
                extra.push("terminal".to_string());
            }
            if !extra.is_empty() {
                self.add_phrases(&meta.argv, &extra);
            }
        }
    }

    /// A bare role word names one desktop. Multi-word phrases stay on every app.
    fn exclusive_bare_roles(&mut self, metas: &[DeskMeta], defaults: &DesktopDefaults) {
        for role in ["browser", "terminal"] {
            let resolved = match role {
                "browser" => defaults.browser.as_deref(),
                "terminal" => defaults.terminal.as_deref(),
                _ => None,
            };
            let keep = resolved.and_then(|id| {
                metas
                    .iter()
                    .find(|meta| same_desktop(id, &meta.desktop_id))
                    .map(|meta| canonical_argv(&meta.argv))
            });
            let holders: Vec<String> = self
                .drafts
                .iter()
                .filter(|draft| {
                    draft.group == "applications" && phrase_equals(&draft.phrases, role)
                })
                .map(|draft| canonical_argv(&draft.argv))
                .collect();
            let keep = keep.or_else(|| match holders.len() {
                1 => holders.into_iter().next(),
                n if n > 1 => holders.into_iter().min(),
                _ => None,
            });
            let Some(keep) = keep else {
                continue;
            };
            self.role_keep.push((role.to_string(), keep.clone()));
            for draft in &mut self.drafts {
                if draft.group != "applications" {
                    continue;
                }
                let key = canonical_argv(&draft.argv);
                if key == keep {
                    let mut items = draft
                        .phrases
                        .as_ref()
                        .map(|phrases| phrases.items.clone())
                        .unwrap_or_default();
                    if !items.iter().any(|item| item == role) {
                        items.push(role.to_string());
                    }
                    items.truncate(12);
                    draft.phrases = Some(Phrases {
                        generated: true,
                        items,
                    });
                } else {
                    if let Some(phrases) = draft.phrases.as_mut() {
                        phrases.items.retain(|item| item != role);
                    }
                    if draft
                        .phrases
                        .as_ref()
                        .is_some_and(|phrases| phrases.items.is_empty())
                    {
                        draft.phrases = None;
                    }
                }
            }
        }
    }

    fn lock_roles(&mut self) {
        for (role, keep) in self.role_keep.clone() {
            for draft in &mut self.drafts {
                if draft.group != "applications" {
                    continue;
                }
                let key = canonical_argv(&draft.argv);
                if key == keep {
                    let mut items = draft
                        .phrases
                        .as_ref()
                        .map(|phrases| phrases.items.clone())
                        .unwrap_or_default();
                    if !items.iter().any(|item| item == &role) {
                        items.push(role.clone());
                    }
                    items.truncate(12);
                    draft.phrases = Some(Phrases {
                        generated: true,
                        items,
                    });
                } else {
                    let empty = if let Some(phrases) = draft.phrases.as_mut() {
                        phrases.items.retain(|item| item != &role);
                        phrases.items.is_empty()
                    } else {
                        false
                    };
                    if empty {
                        draft.phrases = None;
                    }
                }
            }
        }
    }

    fn fill_phrases(&mut self) {
        for draft in &mut self.drafts {
            if draft.phrases.is_some() {
                continue;
            }
            let items = phrase_items(&draft.summary);
            if items.is_empty() {
                continue;
            }
            draft.phrases = Some(Phrases {
                generated: true,
                items,
            });
        }
    }
}

struct DeskMeta {
    argv: Vec<String>,
    categories: Vec<String>,
    desktop_id: String,
}

const ARGUED_DISPATCHERS: &[&str] = &[
    "focuswindow",
    "movetoworkspace",
    "movetoworkspacesilent",
    "movefocus",
    "togglefloating",
];

fn generated_phrases(items: &[String]) -> Option<Phrases> {
    if items.is_empty() {
        None
    } else {
        Some(Phrases {
            generated: true,
            items: items.to_vec(),
        })
    }
}

fn desktop_phrases(file: &DesktopFile) -> Phrases {
    let mut items = phrase_items(&file.name);
    if let Some(whole) = phrase_whole(&file.generic_name) {
        if !items.iter().any(|item| item == &whole) {
            items.push(whole);
        }
    }
    for keyword in &file.keywords {
        for item in phrase_items(keyword) {
            if !items.iter().any(|have| have == &item) {
                items.push(item);
            }
        }
    }
    items.truncate(12);
    Phrases {
        generated: true,
        items,
    }
}

fn token_stem(token: &str) -> String {
    token
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(token)
        .trim_end_matches(".desktop")
        .to_ascii_lowercase()
}

fn same_desktop(defaults_id: &str, desktop_id: &str) -> bool {
    let left = token_stem(defaults_id);
    let right = token_stem(desktop_id);
    !left.is_empty() && left == right
}

fn is_client_server_helper(file_name: &str, records: &[DesktopRecord]) -> bool {
    let Some(base) = companion_base(file_name) else {
        return false;
    };
    records.iter().any(|record| {
        if record.file_name == file_name || companion_base(&record.file_name).is_some() {
            return false;
        }
        token_stem(&record.file_name) == base
    })
}

fn keep_key(template: bool, argv: &[String], score: Option<&str>) -> String {
    format!(
        "{template}|{}|{}",
        score.unwrap_or(""),
        canonical_argv(argv)
    )
}

fn slots_of(argv: &[String]) -> Vec<Slot> {
    let mut slots = Vec::new();
    if argv.iter().any(|item| item.contains("{window}")) {
        slots.push(Slot {
            name: "window".into(),
            grammar: "window_class".into(),
        });
    }
    if argv.iter().any(|item| item.contains("{player}")) {
        slots.push(Slot {
            name: "player".into(),
            grammar: "player_name".into(),
        });
    }
    slots
}

fn assign_ids(drafts: &mut [Draft]) -> Result<(), String> {
    let mut ids = Vec::with_capacity(drafts.len());
    for draft in drafts.iter() {
        let id = action_id(&draft.group, &draft.argv, draft.score.as_deref()).map_err(|_| {
            "an argv item is empty after id normalization; inventory not written".to_string()
        })?;
        ids.push(id);
    }
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, id) in ids.iter().enumerate() {
        groups.entry(id.clone()).or_default().push(index);
    }
    for (id, indexes) in groups {
        let distinct = indexes
            .iter()
            .map(|index| canonical_argv(&drafts[*index].argv))
            .collect::<HashSet<_>>();
        if indexes.len() > 1 && distinct.len() > 1 {
            for index in indexes {
                drafts[index].id = crate::ids::disambiguate(&id, &drafts[index].argv);
            }
        } else {
            for index in indexes {
                drafts[index].id = id.clone();
            }
        }
    }
    Ok(())
}

pub fn parse_command_document(text: &str) -> Result<Vec<Value>, String> {
    let value: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(_) => {
            return Err("omarchy commands is not a JSON array; inventory not written".into());
        }
    };
    // Omarchy 4.5 wraps the rows: {"ok": true, "commands": [...]}.
    // A bare array is the older document and still works.
    let rows = match value.get("commands") {
        Some(inner) => inner,
        None => &value,
    };
    rows.as_array()
        .cloned()
        .ok_or_else(|| "omarchy commands is not a JSON array; inventory not written".to_string())
}

pub fn recommendation_lines(inventory: &Inventory) -> Vec<String> {
    inventory
        .probes
        .iter()
        .filter(|probe| !probe.present)
        .map(|probe| probe.detail.clone())
        .collect()
}

fn command_summary(value: &Value) -> String {
    for key in ["description", "summary", "help"] {
        if let Some(text) = value.get(key).and_then(Value::as_str) {
            return summary_text(text, "Omarchy command");
        }
    }
    "Omarchy command".to_string()
}

fn command_argv(value: &Value) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    if let Some(argv) = value.get("argv").and_then(string_array) {
        out.push(argv);
    }
    if let Some(rows) = value.get("commands").and_then(Value::as_array) {
        for row in rows {
            if let Some(argv) = string_array(row) {
                out.push(argv);
            }
        }
    }
    // Omarchy 4.5 rows carry concrete `examples` and a bare `route`.
    if out.is_empty() {
        if let Some(rows) = value.get("examples").and_then(Value::as_array) {
            for row in rows {
                if let Some(text) = row.as_str() {
                    if !text.contains(['<', '[', '|', '$', '"', '\'', '\\']) {
                        let argv: Vec<String> =
                            text.split_whitespace().map(str::to_string).collect();
                        if argv.first().map(String::as_str) == Some("omarchy")
                            && !out.contains(&argv)
                        {
                            out.push(argv);
                        }
                    }
                }
            }
        }
        let no_args = value
            .get("args")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty);
        if no_args {
            if let Some(route) = value.get("route").and_then(Value::as_str) {
                let argv: Vec<String> = route.split_whitespace().map(str::to_string).collect();
                if argv.first().map(String::as_str) == Some("omarchy") && !out.contains(&argv) {
                    out.push(argv);
                }
            }
        }
    }
    if out.is_empty() {
        if let Some(name) = value.get("name").and_then(Value::as_str) {
            if !name.is_empty() && value.get("route").is_none() {
                let mut argv = vec!["omarchy".to_string(), name.to_string()];
                if let Some(sub) = value.get("subcommands").and_then(string_array) {
                    argv.extend(sub);
                }
                if let Some(args) = value.get("args").and_then(string_array) {
                    argv.extend(args);
                }
                if argv.iter().all(|item| !item.is_empty()) {
                    out.push(argv);
                }
            }
        }
    }
    out
}

fn tool_probes(machine: &dyn Machine) -> Vec<Probe> {
    let mut rows = vec![
        probe(
            machine,
            "playerctl",
            "recommended",
            "recommended: playerctl — enables precise seek and media control for any player",
            "playerctl is available for precise seek and media control",
        ),
        probe(
            machine,
            "omarchy-window",
            "optional",
            "optional: omarchy-window — focus and close a window by class; not part of Omarchy 4.5",
            "omarchy-window is available",
        ),
        probe(
            machine,
            "wpctl",
            "optional",
            "optional: wpctl — volume up, down, mute, and set when omarchy audio is not accepted",
            "wpctl is available",
        ),
        probe(
            machine,
            "wtype",
            "optional",
            "optional: wtype — focused-window keys for Netflix and the media-key fallback",
            "wtype is available",
        ),
        probe(
            machine,
            "ydotool",
            "optional",
            "optional: ydotool — key injection when wtype is absent",
            "ydotool is available",
        ),
        probe(
            machine,
            "dotool",
            "optional",
            "optional: dotool — key injection when wtype and ydotool are absent",
            "dotool is available",
        ),
        probe(
            machine,
            "brightnessctl",
            "optional",
            "optional: brightnessctl — brightness up, down, and set",
            "brightnessctl is available",
        ),
    ];
    rows.sort_by(|left, right| left.tool.cmp(&right.tool));
    rows
}

fn probe(
    machine: &dyn Machine,
    tool: &str,
    requirement: &str,
    missing: &str,
    present: &str,
) -> Probe {
    let found = machine.tool(tool);
    Probe {
        tool: tool.to_string(),
        present: found,
        requirement: requirement.to_string(),
        detail: cut_chars(if found { present } else { missing }, 200),
    }
}

fn plain_app_label(name: &str, fallback: &str) -> String {
    let from_name = sanitize_label(name);
    if from_name != "item" {
        return from_name;
    }
    let from_token = sanitize_label(fallback);
    if from_token != "item" {
        from_token
    } else {
        "app".to_string()
    }
}

fn phrase_equals(phrases: &Option<Phrases>, role: &str) -> bool {
    phrases
        .as_ref()
        .is_some_and(|phrases| phrases.items.iter().any(|item| item == role))
}

fn web_launcher_url(exec: &[String]) -> Option<&str> {
    let program = exec.first()?.rsplit('/').next()?;
    if program != "omarchy-launch-webapp" && program != "omarchy-launch-or-focus-webapp" {
        return None;
    }
    exec.iter()
        .map(String::as_str)
        .find(|item| item.starts_with("http://") || item.starts_with("https://"))
}

fn resolve_defaults(raw: &DesktopDefaults, records: &[DesktopRecord]) -> DesktopDefaults {
    DesktopDefaults {
        browser: raw
            .browser
            .as_deref()
            .and_then(|token| resolve_desktop(token, records)),
        terminal: raw
            .terminal
            .as_deref()
            .and_then(|token| resolve_desktop(token, records)),
    }
}

fn resolve_desktop(token: &str, records: &[DesktopRecord]) -> Option<String> {
    let parsed: Vec<(String, DesktopFile)> = records
        .iter()
        .filter_map(|record| {
            let file = parse_desktop(&record.file_name, &record.text);
            if !file.is_application || file.hidden || file.no_display {
                None
            } else {
                Some((record.file_name.clone(), file))
            }
        })
        .collect();
    if let Some((name, _)) = parsed.iter().find(|(name, _)| same_desktop(token, name)) {
        return Some(name.clone());
    }
    if let Some(mapped) = known_desktop_id(token) {
        if let Some((name, _)) = parsed.iter().find(|(name, _)| same_desktop(mapped, name)) {
            return Some(name.clone());
        }
    }
    let want = token_stem(token);
    let hits: Vec<_> = parsed
        .iter()
        .filter(|(_, file)| {
            file.exec.first().is_some_and(|program| {
                program
                    .rsplit('/')
                    .next()
                    .unwrap_or(program)
                    .eq_ignore_ascii_case(&want)
            })
        })
        .collect();
    if let Some((name, _)) = hits.iter().find(|(name, _)| token_stem(name) == want) {
        return Some((*name).clone());
    }
    if hits.len() == 1 {
        Some(hits[0].0.clone())
    } else {
        None
    }
}

fn known_desktop_id(token: &str) -> Option<&'static str> {
    let stem = token_stem(token);
    match stem.as_str() {
        "foot" => Some("foot.desktop"),
        "alacritty" => Some("Alacritty.desktop"),
        "ghostty" => Some("com.mitchellh.ghostty.desktop"),
        "kitty" => Some("kitty.desktop"),
        "chromium" => Some("chromium.desktop"),
        "chrome" | "google-chrome" => Some("google-chrome.desktop"),
        "brave" | "brave-browser" => Some("brave-browser.desktop"),
        "brave-origin" | "brave-origin-beta" => Some("brave-origin-beta.desktop"),
        "edge" | "microsoft-edge" => Some("microsoft-edge.desktop"),
        "firefox" => Some("firefox.desktop"),
        "zen" => Some("zen.desktop"),
        _ => None,
    }
}

fn is_web_app(file: &crate::desktop::DesktopFile) -> bool {
    let exec = file.exec.join(" ").to_ascii_lowercase();
    let blob = format!("{} {}", file.id, file.name).to_ascii_lowercase();
    exec.contains("http://")
        || exec.contains("https://")
        || exec.contains("--app")
        || blob.contains("netflix")
}

fn key_tool(machine: &dyn Machine) -> Option<&'static str> {
    for name in ["wtype", "ydotool", "dotool"] {
        if machine.tool(name) {
            return Some(name);
        }
    }
    None
}

fn key_argv(tool: &str, key: &str) -> Option<Vec<String>> {
    match tool {
        "wtype" => Some(vec!["wtype".into(), "-k".into(), key.into()]),
        "dotool" => Some(vec!["dotool".into(), "key".into(), key.into()]),
        "ydotool" => {
            let code = ydotool_code(key)?;
            Some(vec![
                "ydotool".into(),
                "key".into(),
                format!("{code}:1"),
                format!("{code}:0"),
            ])
        }
        _ => None,
    }
}

fn ydotool_code(key: &str) -> Option<u16> {
    Some(match key {
        "space" => 57,
        "Left" => 105,
        "Right" => 106,
        "f" => 33,
        "m" => 50,
        "XF86AudioPlay" => 164,
        "XF86AudioNext" => 163,
        "XF86AudioPrev" => 165,
        "XF86AudioStop" => 166,
        _ => return None,
    })
}

/// Vet stand-in for argv the navigator table already owns. It is not the omarchy allowlist.
struct AcceptAll;

impl Vet for AcceptAll {
    fn check(&self, _argv: &[String]) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn sha256(&self) -> &str {
        ""
    }
}

fn string_array(value: &Value) -> Option<Vec<String>> {
    let rows = value.as_array()?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.as_str()?.to_string());
    }
    Some(out)
}

fn parse_workspaces(text: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| "hyprctl workspaces is not JSON; inventory not written".to_string())?;
    let rows = value.as_array().ok_or_else(|| {
        "hyprctl workspaces is not a JSON array; inventory not written".to_string()
    })?;
    let mut good = Vec::new();
    let mut bad = Vec::new();
    for row in rows {
        if let Some(name) = row.get("name").and_then(Value::as_str) {
            if token_ok(name) {
                if !good.iter().any(|have: &String| have == name) {
                    good.push(name.to_string());
                }
            } else if !name.is_empty() {
                bad.push(name.to_string());
            }
        }
    }
    Ok((good, bad))
}

struct Shortcut {
    effect: &'static str,
    detail: &'static str,
    matches: fn(&Action) -> bool,
}

fn capabilities_for(actions: &[Action], mpv_player: bool, dialect_detail: &str) -> Vec<Capability> {
    let shortcuts = [
        Shortcut {
            effect: "seek_forward",
            detail: "Right or L seeks forward 10 seconds.",
            matches: |action| score_is(action, "seek_forward") && !has_player(action),
        },
        Shortcut {
            effect: "seek_back",
            detail: "Left or J seeks back 10 seconds.",
            matches: |action| score_is(action, "seek_back") && !has_player(action),
        },
        Shortcut {
            effect: "jump_start",
            detail: "Home or 0 jumps to the start.",
            matches: |action| score_is(action, "seek_absolute") && !has_player(action),
        },
        Shortcut {
            effect: "play_pause",
            detail: "Space or K plays or pauses.",
            matches: |action| {
                action.argv.as_ref().is_some_and(|argv| {
                    argv.first().map(String::as_str) == Some("playerctl")
                        && argv.last().map(String::as_str) == Some("play-pause")
                })
            },
        },
        Shortcut {
            effect: "volume_up",
            detail: "Up raises the volume one step.",
            matches: |action| ends_effect(action, "raise"),
        },
        Shortcut {
            effect: "volume_down",
            detail: "Down lowers the volume one step.",
            matches: |action| ends_effect(action, "lower"),
        },
        Shortcut {
            effect: "mute",
            detail: "M toggles mute.",
            matches: |action| ends_effect(action, "mute-toggle"),
        },
        Shortcut {
            effect: "fullscreen",
            detail: "F toggles fullscreen.",
            matches: |action| {
                action.argv.as_ref().is_some_and(|argv| {
                    crate::dispatch::dispatch_verb(argv).as_deref() == Some("fullscreen")
                })
            },
        },
    ];
    let mut caps = Vec::new();
    caps.push(Capability {
        source: "hyprland".into(),
        effect: "dispatch-dialect".into(),
        detail: dialect_detail.to_string(),
        action_id: None,
        score: None,
        reason: None,
    });
    let seek_action = if mpv_player {
        actions
            .iter()
            .find(|action| score_is(action, "seek_forward") && has_player(action))
    } else {
        None
    };
    caps.push(Capability {
        source: "mpv".into(),
        effect: "seek_relative".into(),
        detail: "mpv IPC seek is not an allowlisted argv. The runnable form is playerctl position."
            .into(),
        action_id: seek_action.map(|action| action.id.clone()),
        score: Some("seek_forward".into()),
        reason: None,
    });
    caps.push(Capability {
        source: "mpv".into(),
        effect: "set_speed".into(),
        detail: "Playback speed is not an allowlisted argv yet.".into(),
        action_id: None,
        score: Some("playback_speed".into()),
        reason: None,
    });
    for shortcut in shortcuts {
        let found = actions.iter().find(|action| (shortcut.matches)(action));
        caps.push(Capability {
            source: "shortcut".into(),
            effect: shortcut.effect.into(),
            detail: shortcut.detail.into(),
            action_id: found.map(|action| action.id.clone()),
            score: None,
            reason: if found.is_none() {
                Some("keystroke-not-allowlisted".into())
            } else {
                None
            },
        });
    }
    caps.sort_by(|left, right| {
        (&left.source, &left.effect, &left.detail).cmp(&(
            &right.source,
            &right.effect,
            &right.detail,
        ))
    });
    caps
}

fn score_is(action: &Action, score: &str) -> bool {
    action.score.as_deref() == Some(score)
}

fn has_player(action: &Action) -> bool {
    action
        .argv_template
        .as_ref()
        .is_some_and(|argv| argv.iter().any(|item| item.contains("{player}")))
}

fn ends_effect(action: &Action, last: &str) -> bool {
    action
        .argv
        .as_ref()
        .is_some_and(|argv| argv.last().map(String::as_str) == Some(last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_document_that_is_not_an_array_is_refused() {
        let err = parse_command_document("{}").unwrap_err();
        assert!(err.contains("not written"));
    }

    #[test]
    fn the_wrapped_omarchy_4_5_document_is_read() {
        let doc = r#"{"ok":true,"commands":[{"route":"omarchy lock","name":"lock","args":"","examples":["omarchy audio output volume raise 5","omarchy theme set <name>"]}]}"#;
        let rows = parse_command_document(doc).unwrap();
        assert_eq!(rows.len(), 1);
        let argv = command_argv(&rows[0]);
        assert_eq!(argv.len(), 2);
        assert_eq!(argv[0][1], "audio");
        assert_eq!(argv[1], vec!["omarchy".to_string(), "lock".to_string()]);
    }

    #[test]
    fn a_bare_command_array_is_still_read() {
        let doc = r#"[{"name":"system","args":["lock"]}]"#;
        let rows = parse_command_document(doc).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            command_argv(&rows[0]),
            vec![vec![
                "omarchy".to_string(),
                "system".to_string(),
                "lock".to_string()
            ]]
        );
    }

    #[test]
    fn name_and_args_become_an_omarchy_argv() {
        let value = serde_json::json!({"name": "system", "args": ["lock"]});
        let argv = command_argv(&value);
        assert_eq!(
            argv,
            vec![vec![
                "omarchy".to_string(),
                "system".to_string(),
                "lock".to_string()
            ]]
        );
    }
}
