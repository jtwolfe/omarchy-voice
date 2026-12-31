//! Atomic replace. Each body is written to `path.part` and then renamed.
//! A crash before the rename leaves the previous file in place.

use std::fs;
use std::path::{Path, PathBuf};

pub fn swap_all(files: &[(PathBuf, String)]) -> Result<(), String> {
    let mut parts = Vec::with_capacity(files.len());
    for (path, body) in files {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("creating {}: {err}", parent.display()))?;
            }
        }
        let part = part_path(path);
        fs::write(&part, body).map_err(|err| format!("writing {}: {err}", part.display()))?;
        parts.push((path.clone(), part));
    }
    for (path, part) in parts {
        fs::rename(&part, &path)
            .map_err(|err| format!("renaming {} onto {}: {err}", part.display(), path.display()))?;
    }
    Ok(())
}

fn part_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| "file".into());
    name.push(".part");
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_build_does_not_replace_the_last_graph() {
        let dir = std::env::temp_dir().join(format!("navigator-swap-keep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let graph = dir.join("graph.json");
        fs::write(&graph, "old").unwrap();
        let kept = crate::setup::commit(&dir, Err("validator rejected the graph".into())).unwrap();
        assert!(kept.kept);
        assert_eq!(fs::read_to_string(&graph).unwrap(), "old");
        assert!(dir.join("graph.json.part").exists() == false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_valid_build_renames_over_the_previous_file() {
        let dir = std::env::temp_dir().join(format!("navigator-swap-write-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("graph.json"), "old").unwrap();
        let built = crate::setup::Bundle {
            inventory: "inv".into(),
            graph: "new".into(),
            words: "[]\n".into(),
            key_maps: "{}\n".into(),
            source: "reference".into(),
            mode: "strict".into(),
            placed: 1,
            unplaced: 0,
            phrase_status: "inventory".into(),
            phrases_external: 0,
            phrase_warning: String::new(),
        };
        let wrote = crate::setup::commit(&dir, Ok(built)).unwrap();
        assert!(!wrote.kept);
        assert_eq!(fs::read_to_string(dir.join("graph.json")).unwrap(), "new");
        assert_eq!(
            fs::read_to_string(dir.join("inventory.json")).unwrap(),
            "inv"
        );
        assert!(!dir.join("graph.json.part").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_configure_has_nothing_to_keep() {
        let dir = std::env::temp_dir().join(format!("navigator-swap-empty-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let err = crate::setup::commit(&dir, Err("extract failed".into())).unwrap_err();
        assert!(err.contains("extract failed"));
        let _ = fs::remove_dir_all(&dir);
    }
}
