//! Key maps keyed by window class. The shipped Netflix row is provenance
//! `user`. A web-app desktop entry adds a `generated` row only for a class
//! the file does not already contain.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde_json::{json, Value};

const SEED: &str = include_str!("../../navigator-daemon/data/key-maps.json");

pub fn key_maps(existing: Option<&Path>, dirs: &[impl AsRef<Path>]) -> Result<String, String> {
    let mut value: Value = if let Some(path) = existing.filter(|path| path.is_file()) {
        let text =
            fs::read_to_string(path).map_err(|err| format!("reading {}: {err}", path.display()))?;
        serde_json::from_str(&text).map_err(|err| format!("key maps: {err}"))?
    } else {
        serde_json::from_str(SEED).map_err(|err| format!("seed key maps: {err}"))?
    };
    let user = value
        .get("maps")
        .and_then(Value::as_array)
        .and_then(|maps| {
            maps.iter()
                .find(|row| row.get("provenance").and_then(Value::as_str) == Some("user"))
        })
        .cloned()
        .ok_or("key maps have no user row")?;
    let maps = value
        .get_mut("maps")
        .and_then(Value::as_array_mut)
        .ok_or("key maps have no maps array")?;
    let mut seen = BTreeSet::new();
    for row in maps.iter() {
        if let Some(class) = row.get("class").and_then(Value::as_str) {
            seen.insert(class.to_ascii_lowercase());
        }
    }
    for dir in dirs {
        let entries = match fs::read_dir(dir.as_ref()) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.ends_with(".desktop") {
                continue;
            }
            let text = fs::read_to_string(entry.path()).unwrap_or_default();
            let Some(class) = navigator_daemon::focus::discover_class(&name, &text) else {
                continue;
            };
            if !seen.insert(class.clone()) {
                continue;
            }
            let title = desktop_name(&text).unwrap_or_else(|| class.clone());
            let mut row = user.clone();
            row["class"] = json!(class);
            row["title"] = json!([title.to_ascii_lowercase()]);
            row["provenance"] = json!("generated");
            maps.push(row);
        }
    }
    let mut text =
        serde_json::to_string_pretty(&value).map_err(|err| format!("key maps: {err}"))?;
    text.push('\n');
    Ok(text)
}

fn desktop_name(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        line.strip_prefix("Name=")
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_class_is_generated_and_the_user_row_stays() {
        let dir = std::env::temp_dir().join(format!("navigator-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("obsidian.desktop"),
            "[Desktop Entry]\nType=Application\nName=Obsidian\nStartupWMClass=obsidian\n",
        )
        .unwrap();
        fs::write(
            dir.join("netflix.desktop"),
            "[Desktop Entry]\nType=Application\nName=Netflix\nStartupWMClass=netflix\n",
        )
        .unwrap();
        let text = key_maps(None, &[dir.as_path()]).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        let maps = value["maps"].as_array().unwrap();
        assert!(maps
            .iter()
            .any(|row| { row["class"] == "netflix" && row["provenance"] == "user" }));
        assert!(maps.iter().any(|row| {
            row["class"] == "obsidian"
                && row["provenance"] == "generated"
                && row["seconds_per_press"] == 10
                && row["max_presses"] == 12
        }));
        assert_eq!(
            maps.iter().filter(|row| row["class"] == "netflix").count(),
            1
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
