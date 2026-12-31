//! Load an inventory and a graph. A file that claims to be the reference must match it byte for byte.

use navigator_extract::{canonical_sha256, parse_inventory, Inventory};
use navigator_graph::{rules_sha256, validate, Mode, RULES};
use serde_json::Value;

pub fn load_inventory(text: &str) -> Result<Inventory, String> {
    let inventory = parse_inventory(text)?;
    navigator_extract::validate_schema(&inventory)?;
    Ok(inventory)
}

pub fn load_graph(inventory: &Inventory, text: &str) -> Result<Value, String> {
    load_graph_mode(inventory, text, false)
}

/// `structural_only` skips the strict rebuild. The default load still runs
/// strict mode when the file's hashes match the rulebook and the inventory.
/// The flag exists so an evaluation can serve a graph that is not the
/// keyword reference. It does not change that default.
pub fn load_graph_mode(
    inventory: &Inventory,
    text: &str,
    structural_only: bool,
) -> Result<Value, String> {
    validate(inventory, text, RULES.as_bytes(), Mode::Structural)?;
    let value: Value = serde_json::from_str(text).map_err(|err| err.to_string())?;
    let rules = value
        .get("rules_sha256")
        .and_then(Value::as_str)
        .unwrap_or("");
    let inventory_hash = value
        .get("inventory_sha256")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !structural_only && rules == rules_sha256() && inventory_hash == canonical_sha256(inventory)?
    {
        validate(inventory, text, RULES.as_bytes(), Mode::Strict)?;
    }
    Ok(value)
}
