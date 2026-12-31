//! Daemon config. Classic english and 3 intra-op threads are the defaults.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::focus::FocusPolicy;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub model: String,
    pub checkpoint: String,
    pub intra_op_threads: u32,
    pub inter_op_threads: u32,
    pub question_timeout_ms: u64,
    pub model_directory: Option<PathBuf>,
    pub inventory_path: PathBuf,
    pub graph_path: PathBuf,
    pub words_path: PathBuf,
    pub keys: FocusPolicy,
}

#[derive(Debug, Deserialize)]
struct FileConfig {
    #[serde(default = "classic")]
    model: String,
    #[serde(default = "english")]
    checkpoint: String,
    #[serde(default = "three")]
    intra_op_threads: u32,
    #[serde(default = "one")]
    inter_op_threads: u32,
    #[serde(default = "thousand")]
    question_timeout_ms: u64,
    #[serde(default)]
    model_directory: Option<PathBuf>,
    #[serde(default)]
    inventory_path: Option<PathBuf>,
    #[serde(default)]
    graph_path: Option<PathBuf>,
    #[serde(default)]
    words_path: Option<PathBuf>,
    #[serde(default = "netflix_word")]
    netflix_class: Vec<String>,
    #[serde(default = "seed_titles")]
    netflix_title: Vec<String>,
    #[serde(default = "ten_seconds")]
    seek_seconds_per_press: f64,
    #[serde(default = "twelve_presses")]
    seek_max_presses: u32,
}

fn netflix_word() -> Vec<String> {
    crate::focus::seed_policy().class_substrings
}
fn seed_titles() -> Vec<String> {
    crate::focus::seed_policy().title_substrings
}
fn ten_seconds() -> f64 {
    crate::focus::seed_policy().seconds_per_press
}
fn twelve_presses() -> u32 {
    crate::focus::seed_policy().max_presses
}

fn classic() -> String {
    "classic".into()
}
fn english() -> String {
    "english".into()
}
fn three() -> u32 {
    3
}
fn one() -> u32 {
    1
}
fn thousand() -> u64 {
    2500
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let path = path
            .map(Path::to_path_buf)
            .unwrap_or_else(default_config_path);
        let file = if path.is_file() {
            let text = fs::read_to_string(&path)
                .map_err(|err| format!("reading {}: {err}", path.display()))?;
            serde_json::from_str(&text).map_err(|err| format!("config: {err}"))?
        } else if path.exists() {
            return Err(format!("config path is not a file: {}", path.display()));
        } else {
            FileConfig {
                model: classic(),
                checkpoint: english(),
                intra_op_threads: 3,
                inter_op_threads: 1,
                question_timeout_ms: 2500,
                model_directory: None,
                inventory_path: None,
                graph_path: None,
                words_path: None,
                netflix_class: netflix_word(),
                netflix_title: netflix_word(),
                seek_seconds_per_press: 10.0,
                seek_max_presses: 12,
            }
        };
        Self::from_file(file)
    }

    fn from_file(file: FileConfig) -> Result<Self, String> {
        if file.intra_op_threads == 0 || file.inter_op_threads == 0 || file.question_timeout_ms == 0
        {
            return Err("thread counts and question_timeout_ms must be positive".into());
        }
        if file.seek_seconds_per_press <= 0.0 || file.seek_max_presses == 0 {
            return Err("seek_seconds_per_press and seek_max_presses must be positive".into());
        }
        require_model(&file.model)?;
        if file.model == "classic" {
            require_checkpoint(&file.checkpoint)?;
        }
        let data = data_home();
        Ok(Self {
            model: file.model,
            checkpoint: file.checkpoint,
            intra_op_threads: file.intra_op_threads,
            inter_op_threads: file.inter_op_threads,
            question_timeout_ms: file.question_timeout_ms,
            model_directory: file
                .model_directory
                .or_else(|| std::env::var_os("LAYA_ONNX_DIR").map(PathBuf::from)),
            inventory_path: file
                .inventory_path
                .unwrap_or_else(|| data.join("inventory.json")),
            graph_path: file.graph_path.unwrap_or_else(|| data.join("graph.json")),
            words_path: file.words_path.unwrap_or_else(|| data.join("words.json")),
            keys: FocusPolicy {
                class_substrings: file.netflix_class,
                title_substrings: file.netflix_title,
                seconds_per_press: file.seek_seconds_per_press,
                max_presses: file.seek_max_presses,
            },
        })
    }
}

pub fn require_model(model: &str) -> Result<(), String> {
    match model {
        "classic" => Ok(()),
        "vega" => Err("vega is not available in the rust runtime".into()),
        other => Err(format!("unknown model {other}")),
    }
}

fn require_checkpoint(checkpoint: &str) -> Result<(), String> {
    match checkpoint {
        "english" | "multilingual" => Ok(()),
        "typed-decisions" => Err("typed-decisions is not a checkpoint for this graph".into()),
        other => Err(format!("unknown checkpoint {other}")),
    }
}

pub fn default_config_path() -> PathBuf {
    config_home().join("omarchy-voice-navigator/config.json")
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from(".local/share"))
        .join("omarchy-voice-navigator")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vega_is_the_exact_runtime_error() {
        assert_eq!(
            require_model("vega").unwrap_err(),
            "vega is not available in the rust runtime"
        );
    }

    #[test]
    fn missing_file_uses_three_threads_and_classic_english() {
        let config = Config::load(Some(Path::new("/no/such/navigator-config.json"))).unwrap();
        assert_eq!(config.model, "classic");
        assert_eq!(config.checkpoint, "english");
        assert_eq!(config.intra_op_threads, 3);
        assert_eq!(config.inter_op_threads, 1);
        assert_eq!(config.question_timeout_ms, 2500);
        assert_eq!(config.keys.class_substrings, ["netflix"]);
        assert_eq!(config.keys.title_substrings, ["netflix"]);
        assert_eq!(config.keys.seconds_per_press, 10.0);
        assert_eq!(config.keys.max_presses, 12);
    }
}
