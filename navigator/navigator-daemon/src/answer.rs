//! Offline answers for the routing eval. No ONNX runtime is loaded.
//! Laya is not called; a phrase that still needs the model is `engine`.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use navigator_extract::{dispatch_argv, dispatch_verb, Dialect, Inventory, Vet};
use navigator_graph::build_reference;

use crate::engine::{ChoiceScript, Fault, ScoreScript, ScriptedEngine};
use crate::load::{load_graph, load_inventory};
use crate::route::{set_skip_user_seed, set_word_list};
use crate::walk::answer_line;

pub fn run(args: &[String]) -> Result<(), String> {
    let mut inventory_path = None;
    let mut dialect = Dialect::Classic;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--inventory" => {
                inventory_path = Some(PathBuf::from(value(args, index)?));
                index += 2;
            }
            "--dialect" => {
                dialect = match value(args, index)?.as_str() {
                    "classic" => Dialect::Classic,
                    "lua" => Dialect::Lua,
                    other => return Err(format!("dialect must be classic or lua, got {other}")),
                };
                index += 2;
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let path = inventory_path.ok_or("--inventory is required")?;
    let text = std::fs::read_to_string(&path)
        .map_err(|err| format!("reading {}: {err}", path.display()))?;
    let mut inventory = load_inventory(&text)?;
    if dialect == Dialect::Lua {
        rewrite_lua(&mut inventory);
    }
    let graph_text = build_reference(&inventory, navigator_graph::RULES.as_bytes())?;
    let graph = load_graph(&inventory, &graph_text)?;
    // Match the daemon default: the user seed stays off, and the generated
    // word list is what `prefer` consults.
    set_skip_user_seed(true);
    set_word_list(navigator_graph::runtime_words(&inventory));
    let engine = ScriptedEngine::new(
        Vec::<Result<ChoiceScript, Fault>>::new(),
        Vec::<Result<ScoreScript, Fault>>::new(),
    );
    let vet = AllowAll;
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|err| err.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let response = answer_line(&inventory, &graph, &engine, &vet, &line);
        stdout
            .write_all(response.as_bytes())
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn value(args: &[String], index: usize) -> Result<String, String> {
    args.get(index + 1)
        .cloned()
        .filter(|item| !item.starts_with("--"))
        .ok_or_else(|| format!("{} needs a value", args[index]))
}

fn rewrite_lua(inventory: &mut Inventory) {
    for action in &mut inventory.actions {
        let source = action.argv.clone().or_else(|| action.argv_template.clone());
        let Some(argv) = source else {
            continue;
        };
        if argv.get(2).is_some_and(|token| token.contains("hl.dsp")) {
            continue;
        }
        let Some(verb) = dispatch_verb(&argv) else {
            continue;
        };
        let arg = argv.get(3).map(String::as_str);
        let Some(lua) = dispatch_argv(Dialect::Lua, &verb, arg) else {
            continue;
        };
        if action.argv.is_some() {
            action.argv = Some(lua);
        } else {
            action.argv_template = Some(lua);
        }
        if action.table.is_none() {
            action.table = Some("navigator".into());
        }
    }
}

struct AllowAll;

impl Vet for AllowAll {
    fn check(&self, _argv: &[String]) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn sha256(&self) -> &str {
        "offline"
    }
}
