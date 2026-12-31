//! Inventory types and the canonical JSON encoding from `docs/INVENTORY.md`.

use serde::de::Deserializer;
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const INVENTORY_SCHEMA: &str = include_str!("../schema/inventory.schema.json");

#[derive(Debug, Clone, PartialEq)]
pub struct JsonNum(pub f64);

impl Serialize for JsonNum {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.is_finite() && self.0.fract() == 0.0 && self.0.abs() < 1e15 {
            serializer.serialize_i64(self.0 as i64)
        } else {
            serializer.serialize_f64(self.0)
        }
    }
}

impl<'de> Deserialize<'de> for JsonNum {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f64::deserialize(deserializer)?;
        Ok(JsonNum(value))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub topic: String,
    pub blurb: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreSlot {
    pub name: String,
    pub topic: String,
    pub unit: String,
    pub levels: Vec<String>,
    pub buckets: Vec<JsonNum>,
    pub format: String,
    pub explicit: String,
    pub min: JsonNum,
    pub max: JsonNum,
    pub default: Option<JsonNum>,
    pub runnable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub name: String,
    pub grammar: String,
}

/// Spoken forms generated from a name, a generic name, keywords, a category
/// role, or a command summary. `generated` is always true: these are not
/// hand-written routes, and a later builder can replace the list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Phrases {
    pub generated: bool,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub group: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classify: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argv_template: Option<Vec<String>>,
    pub summary: String,
    pub confirm: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// `navigator` when this argv is owned by the navigator table and is not
    /// submitted to the omarchy vet allowlist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<String>,
    /// Apps sub-taxonomy derived from freedesktop Categories.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Generated spoken forms. Absent on actions the hand-written word list owns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrases: Option<Phrases>,
    pub slots: Vec<Slot>,
}

impl Action {
    pub fn argv_view(&self) -> &[String] {
        self.argv
            .as_deref()
            .or(self.argv_template.as_deref())
            .unwrap_or(&[])
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Capability {
    pub source: String,
    pub effect: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rejected {
    pub source: String,
    pub reason: String,
    pub detail: String,
}

/// One tool probe. The extractor never installs a missing tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    pub tool: String,
    pub present: bool,
    /// `recommended` or `optional`. No extra package is required.
    pub requirement: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inventory {
    pub version: u32,
    pub vet_sha256: String,
    pub groups: Vec<Group>,
    pub score_slots: Vec<ScoreSlot>,
    pub actions: Vec<Action>,
    pub capabilities: Vec<Capability>,
    #[serde(default)]
    pub probes: Vec<Probe>,
    pub rejected: Vec<Rejected>,
}

pub fn canonical_json(inventory: &Inventory) -> Result<String, String> {
    let mut text = serde_json::to_string_pretty(inventory).map_err(|err| err.to_string())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

pub fn canonical_sha256(inventory: &Inventory) -> Result<String, String> {
    let text = canonical_json(inventory)?;
    Ok(sha256_hex(text.as_bytes()))
}

pub fn parse_inventory(bytes: &str) -> Result<Inventory, String> {
    serde_json::from_str(bytes).map_err(|err| err.to_string())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn sha256_prefix(bytes: &[u8], hex_digits: usize) -> String {
    let full = sha256_hex(bytes);
    full.chars().take(hex_digits).collect()
}

pub fn validate_schema(inventory: &Inventory) -> Result<(), String> {
    let text = canonical_json(inventory)?;
    let value: Value = serde_json::from_str(&text).map_err(|err| err.to_string())?;
    validate_value(&value)
}

pub fn validate_value(value: &Value) -> Result<(), String> {
    let schema: Value = serde_json::from_str(INVENTORY_SCHEMA).map_err(|err| err.to_string())?;
    let validator = jsonschema::validator_for(&schema).map_err(|err| err.to_string())?;
    let mut errors = Vec::new();
    for error in validator.iter_errors(value) {
        errors.push(format!("{error} at {}", error.instance_path));
        if errors.len() == 8 {
            break;
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

pub fn cut_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

pub fn first_words(text: &str, words: usize, max_chars: usize) -> String {
    let joined = text
        .split_whitespace()
        .take(words)
        .collect::<Vec<_>>()
        .join(" ");
    let cut = cut_chars(joined.trim(), max_chars);
    if cut.is_empty() {
        "Done".to_string()
    } else {
        cut
    }
}

pub fn canonical_argv(argv: &[String]) -> String {
    serde_json::to_string(argv).unwrap_or_else(|_| "[]".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_vet_bytes_match_the_eval_snapshot_hash() {
        assert_eq!(
            sha256_hex(b"fixture-vet"),
            "5a802a6af05de813a383a1e66c9d0676903b55f20e3ba20c75ede51d1a0e7add"
        );
    }

    #[test]
    fn json_numbers_keep_integers_bare() {
        let value = serde_json::to_value(JsonNum(10.0)).unwrap();
        assert_eq!(value, serde_json::json!(10));
        let fraction = serde_json::to_value(JsonNum(0.1)).unwrap();
        assert_eq!(fraction, serde_json::json!(0.1));
    }

    #[test]
    fn eval_snapshot_matches_the_schema() {
        let text = include_str!("../../eval/inventory.json");
        let value: Value = serde_json::from_str(text).unwrap();
        validate_value(&value).unwrap();
    }
}
