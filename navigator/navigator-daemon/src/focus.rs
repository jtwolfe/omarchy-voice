//! Focused-window keys come from `data/key-maps.json`, keyed by window class.
//! The shipped row is provenance `user`. Discovery may add a class that the
//! file does not already contain. It does not replace a user row.

use std::collections::BTreeMap;
use std::process::Command;

use navigator_extract::Action;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct FocusPolicy {
    pub class_substrings: Vec<String>,
    pub title_substrings: Vec<String>,
    pub seconds_per_press: f64,
    pub max_presses: u32,
}

impl Default for FocusPolicy {
    fn default() -> Self {
        seed_policy()
    }
}

#[derive(Debug, Clone, Deserialize)]
struct KeyMapFile {
    maps: Vec<KeyMapRow>,
}

#[derive(Debug, Clone, Deserialize)]
struct KeyMapRow {
    class: String,
    #[serde(default)]
    title: Vec<String>,
    seconds_per_press: f64,
    max_presses: u32,
    #[serde(default)]
    keys: BTreeMap<String, String>,
    #[serde(default)]
    provenance: String,
}

const SEED_MAPS: &str = include_str!("../data/key-maps.json");

pub fn seed_policy() -> FocusPolicy {
    let file: KeyMapFile = serde_json::from_str(SEED_MAPS).expect("key-maps.json");
    let row = file
        .maps
        .into_iter()
        .find(|row| row.provenance == "user")
        .expect("key-maps.json has a user row");
    FocusPolicy {
        class_substrings: vec![row.class],
        title_substrings: row.title,
        seconds_per_press: row.seconds_per_press,
        max_presses: row.max_presses,
    }
}

/// A web-app desktop entry contributes a generated key map when its class is
/// not already in the seed file. The seek step and the press cap come from
/// the user row. The effect keys are the seed keys; this only records the class.
pub fn discover_class(file_name: &str, text: &str) -> Option<String> {
    let mut class = String::new();
    let mut is_app = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("StartupWMClass=") {
            class = value.trim().to_string();
        }
        if line.eq_ignore_ascii_case("Type=Application") {
            is_app = true;
        }
    }
    if !is_app {
        return None;
    }
    if class.is_empty() {
        class = file_name
            .trim_end_matches(".desktop")
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_string();
    }
    let class = class.to_ascii_lowercase();
    if class.is_empty() {
        return None;
    }
    let file: KeyMapFile = serde_json::from_str(SEED_MAPS).ok()?;
    if file
        .maps
        .iter()
        .any(|row| row.class.eq_ignore_ascii_case(&class))
    {
        return None;
    }
    Some(class)
}

impl FocusPolicy {
    pub fn matches(&self, window: &ActiveWindow) -> bool {
        let class = window.class.to_ascii_lowercase();
        let initial = window.initial_class.to_ascii_lowercase();
        let title = window.title.to_ascii_lowercase();
        let class_hit = self.class_substrings.iter().any(|needle| {
            let needle = needle.to_ascii_lowercase();
            !needle.is_empty() && (class.contains(&needle) || initial.contains(&needle))
        });
        let title_hit = self.title_substrings.iter().any(|needle| {
            let needle = needle.to_ascii_lowercase();
            !needle.is_empty() && title.contains(&needle)
        });
        class_hit || title_hit
    }

    pub fn presses(&self, seconds: f64) -> Option<u32> {
        if !seconds.is_finite() || self.seconds_per_press <= 0.0 {
            return None;
        }
        let count = (seconds / self.seconds_per_press).round();
        if !count.is_finite() || count < 1.0 {
            return Some(1);
        }
        Some(count as u32)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ActiveWindow {
    #[serde(default)]
    pub class: String,
    #[serde(default, alias = "initialClass")]
    pub initial_class: String,
    #[serde(default)]
    pub title: String,
}

pub fn read_active_window() -> ActiveWindow {
    let Ok(output) = Command::new("hyprctl")
        .args(["activewindow", "-j"])
        .output()
    else {
        return ActiveWindow::default();
    };
    if !output.status.success() {
        return ActiveWindow::default();
    }
    parse_active_window(&output.stdout).unwrap_or_default()
}

pub fn parse_active_window(bytes: &[u8]) -> Option<ActiveWindow> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    Some(ActiveWindow {
        class: text(&value, "class"),
        initial_class: text(&value, "initialClass"),
        title: text(&value, "title"),
    })
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Left, Right, space, m, and f are injected into the focused window.
/// Media keys such as `XF86AudioPlay` are not.
pub fn focused_window_key(action: &Action) -> Option<String> {
    let argv = action.argv_view();
    let key = if argv.len() >= 3 && argv[0] == "wtype" && argv[1] == "-k" {
        argv[2].as_str()
    } else if argv.len() >= 3 && argv[0] == "dotool" && argv[1] == "key" {
        argv[2].as_str()
    } else {
        return None;
    };
    match key.to_ascii_lowercase().as_str() {
        "left" | "right" | "space" | "m" | "f" => Some(key.to_string()),
        _ => None,
    }
}

/// `wtype`, `dotool`, and `ydotool` key presses land in the focused window.
/// `XF86` media keys do not.
pub fn injects_into_window(argv: &[String]) -> bool {
    let program = argv.first().map(String::as_str).unwrap_or("");
    let program = program.rsplit('/').next().unwrap_or(program);
    if !matches!(program, "wtype" | "dotool" | "ydotool") {
        return false;
    }
    let keys = pressed_keys(argv);
    !keys.is_empty() && keys.iter().all(|key| !is_global_media_key(key))
}

fn is_global_media_key(key: &str) -> bool {
    key.to_ascii_lowercase().starts_with("xf86")
}

fn pressed_keys(argv: &[String]) -> Vec<String> {
    let mut keys = Vec::new();
    let mut index = 0;
    while index < argv.len() {
        if argv[index] == "-k" || argv[index] == "key" {
            if let Some(key) = argv.get(index + 1) {
                keys.push(key.clone());
                index += 2;
                continue;
            }
        }
        index += 1;
    }
    keys
}

/// A window injection is allowed only when the focused window matches a key
/// map that names every pressed key. The map is the action's app.
pub fn key_injection_allowed(argv: &[String], window: &ActiveWindow) -> bool {
    if !injects_into_window(argv) {
        return true;
    }
    let pressed = pressed_keys(argv);
    let Ok(file) = serde_json::from_str::<KeyMapFile>(SEED_MAPS) else {
        return false;
    };
    file.maps.iter().any(|row| {
        let policy = FocusPolicy {
            class_substrings: vec![row.class.clone()],
            title_substrings: row.title.clone(),
            seconds_per_press: row.seconds_per_press,
            max_presses: row.max_presses,
        };
        if !policy.matches(window) {
            return false;
        }
        pressed.iter().all(|key| {
            row.keys
                .values()
                .any(|known| known.eq_ignore_ascii_case(key))
        })
    })
}

pub fn repeat_key(key: &str, presses: u32) -> Vec<String> {
    let mut argv = Vec::with_capacity(1 + presses as usize * 2);
    argv.push("wtype".into());
    for _ in 0..presses {
        argv.push("-k".into());
        argv.push(key.into());
    }
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[test]
    fn a_new_web_app_class_is_discovered_and_the_user_row_stays() {
        let obsidian =
            "[Desktop Entry]\nType=Application\nName=Obsidian\nStartupWMClass=obsidian\n";
        assert_eq!(
            discover_class("obsidian.desktop", obsidian).as_deref(),
            Some("obsidian")
        );
        let netflix = "[Desktop Entry]\nType=Application\nName=Netflix\nStartupWMClass=netflix\n";
        assert!(discover_class("netflix.desktop", netflix).is_none());
    }

    #[test]
    fn a_title_or_class_substring_matches() {
        let policy = FocusPolicy::default();
        assert!(policy.matches(&ActiveWindow {
            class: "google-chrome".into(),
            initial_class: String::new(),
            title: "Netflix - Google Chrome".into(),
        }));
        assert!(policy.matches(&ActiveWindow {
            class: "Netflix".into(),
            initial_class: String::new(),
            title: String::new(),
        }));
        assert!(!policy.matches(&ActiveWindow {
            class: "kitty".into(),
            initial_class: "kitty".into(),
            title: "shell".into(),
        }));
    }

    #[test]
    fn hyprctl_json_keeps_class_and_title() {
        let window = parse_active_window(
            br#"{"class":"firefox","initialClass":"firefox","title":"Netflix"}"#,
        )
        .unwrap();
        assert_eq!(window.class, "firefox");
        assert_eq!(window.initial_class, "firefox");
        assert_eq!(window.title, "Netflix");
    }

    #[test]
    fn a_window_key_requires_that_apps_focus_and_a_media_key_does_not() {
        let foot = ActiveWindow {
            class: "foot".into(),
            initial_class: "foot".into(),
            title: "shell".into(),
        };
        let netflix = ActiveWindow {
            class: "google-chrome".into(),
            initial_class: String::new(),
            title: "Netflix".into(),
        };
        let left = vec!["wtype".into(), "-k".into(), "Left".into()];
        let media = vec!["wtype".into(), "-k".into(), "XF86AudioPlay".into()];
        assert!(injects_into_window(&left));
        assert!(!injects_into_window(&media));
        assert!(!key_injection_allowed(&left, &foot));
        assert!(key_injection_allowed(&left, &netflix));
        assert!(key_injection_allowed(&media, &foot));
    }

    #[test]
    fn two_minutes_is_twelve_presses_and_ten_minutes_is_over_the_cap() {
        let policy = FocusPolicy::default();
        assert_eq!(policy.presses(120.0), Some(12));
        assert_eq!(policy.presses(30.0), Some(3));
        assert!(policy.presses(600.0).unwrap() > policy.max_presses);
    }
}
