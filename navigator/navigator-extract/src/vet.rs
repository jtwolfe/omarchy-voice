//! Vet boundary. The allowlist stays in the installed `omarchy_voice_vet` module.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::model::{canonical_argv, cut_chars, sha256_hex};

pub trait Vet {
    fn check(&self, argv: &[String]) -> Result<Option<String>, String>;
    fn sha256(&self) -> &str;
}

pub struct AcceptVet {
    accept: HashSet<String>,
    sha: String,
}

impl AcceptVet {
    pub fn new(accept: impl IntoIterator<Item = Vec<String>>, module_bytes: &[u8]) -> Self {
        let accept = accept
            .into_iter()
            .map(|argv| canonical_argv(&argv))
            .collect();
        Self {
            accept,
            sha: sha256_hex(module_bytes),
        }
    }
}

impl Vet for AcceptVet {
    fn check(&self, argv: &[String]) -> Result<Option<String>, String> {
        let key = canonical_argv(argv);
        if self.accept.contains(&key) {
            Ok(None)
        } else {
            Ok(Some(cut_chars(
                &format!("not-in-fixture-allowlist {key}"),
                200,
            )))
        }
    }

    fn sha256(&self) -> &str {
        &self.sha
    }
}

pub struct PythonVet {
    module: PathBuf,
    sha: String,
}

impl PythonVet {
    pub fn discover(explicit: Option<&Path>) -> Result<Self, String> {
        let module = if let Some(path) = explicit {
            path.to_path_buf()
        } else if let Some(env) = std::env::var_os("OMARCHY_VOICE_VET_MODULE") {
            PathBuf::from(env)
        } else {
            locate_module()?
        };
        if !module.is_file() {
            return Err(format!("vet module not found at {}", module.display()));
        }
        let bytes = std::fs::read(&module).map_err(|err| err.to_string())?;
        Ok(Self {
            module,
            sha: sha256_hex(&bytes),
        })
    }
}

impl Vet for PythonVet {
    fn check(&self, argv: &[String]) -> Result<Option<String>, String> {
        let payload = serde_json::to_string(argv).map_err(|err| err.to_string())?;
        let output = Command::new("python3")
            .arg("-I")
            .arg("-c")
            .arg(PYTHON_VET)
            .arg(self.module.as_os_str())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                use std::io::Write;
                if let Some(stdin) = child.stdin.as_mut() {
                    stdin.write_all(payload.as_bytes())?;
                }
                child.wait_with_output()
            })
            .map_err(|err| format!("vet: {err}"))?;
        if !output.status.success() {
            return Err(format!("vet exited {}", output.status));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(cut_chars(trimmed, 200)))
        }
    }

    fn sha256(&self) -> &str {
        &self.sha
    }
}

/// Paths tried when `OMARCHY_VOICE_VET_MODULE` is unset, before `PYTHONPATH`.
pub fn vet_search_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        paths.push(home.join("src/omarchy-voice/lib/omarchy_voice_vet.py"));
        paths.push(home.join(".local/share/omarchy-voice/lib/omarchy_voice_vet.py"));
        paths.push(home.join(".local/lib/omarchy-voice/omarchy_voice_vet.py"));
        paths.push(home.join(".local/share/omarchy-voice/omarchy_voice_vet.py"));
    }
    paths.push(PathBuf::from(
        "/usr/local/share/omarchy-voice/lib/omarchy_voice_vet.py",
    ));
    paths.push(PathBuf::from(
        "/usr/share/omarchy-voice/lib/omarchy_voice_vet.py",
    ));
    paths.push(PathBuf::from("/usr/lib/omarchy-voice/omarchy_voice_vet.py"));
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            paths.push(dir.join("../lib/omarchy_voice_vet.py"));
            paths.push(dir.join("omarchy_voice_vet.py"));
        }
    }
    paths
}

fn locate_module() -> Result<PathBuf, String> {
    let mut looked = Vec::new();
    for path in vet_search_paths() {
        let shown = path.display().to_string();
        if path.is_file() {
            return Ok(path);
        }
        looked.push(shown);
    }
    match python_module_path() {
        Ok(path) => return Ok(path),
        Err(err) => looked.push(format!("python import ({err})")),
    }
    Err(format!(
        "omarchy_voice_vet was not found. Set OMARCHY_VOICE_VET_MODULE to the file, for example ~/src/omarchy-voice/lib/omarchy_voice_vet.py. Looked in: {}",
        looked.join("; ")
    ))
}

fn python_module_path() -> Result<PathBuf, String> {
    let output = Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg("import inspect, omarchy_voice_vet; print(inspect.getfile(omarchy_voice_vet))")
        .output()
        .map_err(|err| format!("vet module lookup: {err}"))?;
    if !output.status.success() {
        return Err("could not import omarchy_voice_vet".into());
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if path.is_empty() {
        return Err("omarchy_voice_vet lookup returned an empty path".into());
    }
    Ok(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_paths_include_a_source_checkout() {
        let paths = vet_search_paths();
        assert!(paths
            .iter()
            .any(|path| path.ends_with("src/omarchy-voice/lib/omarchy_voice_vet.py")));
    }

    #[test]
    fn a_missing_module_names_the_override_and_the_paths() {
        let err = locate_module().unwrap_err();
        assert!(err.contains("OMARCHY_VOICE_VET_MODULE"), "{err}");
        assert!(err.contains("not found"), "{err}");
        assert!(err.contains("omarchy_voice_vet.py"), "{err}");
    }
}

const PYTHON_VET: &str = r#"
import importlib.util
import json
import sys

path = sys.argv[1]
spec = importlib.util.spec_from_file_location("omarchy_voice_vet", path)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
reason = module.vet(json.load(sys.stdin))
if reason:
    sys.stdout.write(str(reason))
"#;

pub fn load_accept_file(path: &Path) -> Result<Vec<Vec<String>>, String> {
    let text = std::fs::read_to_string(path).map_err(|err| err.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    let rows = value
        .as_array()
        .ok_or_else(|| format!("{} is not a JSON array", path.display()))?;
    let mut out = Vec::new();
    for row in rows {
        let items = row
            .as_array()
            .ok_or_else(|| "vet accept row is not an array".to_string())?;
        let mut argv = Vec::new();
        for item in items {
            let text = item
                .as_str()
                .ok_or_else(|| "vet accept item is not a string".to_string())?;
            argv.push(text.to_string());
        }
        out.push(argv);
    }
    Ok(out)
}
