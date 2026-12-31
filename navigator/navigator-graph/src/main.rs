//! `navigator-graph build` writes the reference graph.
//! `navigator-graph validate` checks strict or structural mode.
//! `navigator-graph prompt` prints the offline prompt and the rulebook.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use navigator_extract::parse_inventory;
use navigator_graph::{build_assigned, build_reference, prompt_text, validate, Mode, RULES};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("navigator-graph: {err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    match args[0].as_str() {
        "build" => build(&args[1..]),
        "assign" => assign(&args[1..]),
        "validate" => check(&args[1..]),
        "harness" => harness(&args[1..]),
        "compare" => compare_cmd(&args[1..]),
        "prompt" => {
            print!("{}", prompt_text());
            Ok(())
        }
        other => Err(format!("unknown command {other}")),
    }
}

fn build(args: &[String]) -> Result<(), String> {
    let flags = flags(args)?;
    let inventory = read_inventory(
        flags
            .inventory
            .as_deref()
            .ok_or("build needs --inventory")?,
    )?;
    let rules = read_rules(flags.rules.as_deref())?;
    let text = build_reference(&inventory, &rules)?;
    if flags.stdout {
        print!("{text}");
    }
    if let Some(path) = flags.out.as_ref() {
        write_text(path, &text)?;
    } else if !flags.stdout {
        return Err("build needs --out or --stdout".into());
    }
    Ok(())
}

fn assign(args: &[String]) -> Result<(), String> {
    let flags = flags(args)?;
    let inventory = read_inventory(
        flags
            .inventory
            .as_deref()
            .ok_or("assign needs --inventory")?,
    )?;
    let path = flags
        .assignments
        .as_deref()
        .ok_or("assign needs --assignments")?;
    let text =
        fs::read_to_string(path).map_err(|err| format!("reading {}: {err}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| format!("assignments: {err}"))?;
    let object = value
        .as_object()
        .ok_or("assignments must be an object of action id to group")?;
    let mut assigned = std::collections::BTreeMap::new();
    for (id, group) in object {
        let group = group
            .as_str()
            .ok_or_else(|| format!("{id} needs a group string"))?;
        assigned.insert(id.clone(), group.to_string());
    }
    let rules = read_rules(flags.rules.as_deref())?;
    let text = build_assigned(&inventory, &rules, &[], &assigned)?;
    let out = flags.out.as_ref().ok_or("assign needs --out")?;
    write_text(out, &text)
}

fn harness(args: &[String]) -> Result<(), String> {
    let flags = flags(args)?;
    let inventory = read_inventory(
        flags
            .inventory
            .as_deref()
            .ok_or("harness needs --inventory")?,
    )?;
    let rules = read_rules(flags.rules.as_deref())?;
    let seed = match flags.seed.as_deref() {
        Some(path) => {
            let text = fs::read_to_string(path)
                .map_err(|err| format!("reading {}: {err}", path.display()))?;
            navigator_graph::parse_words(&text)?
        }
        None => Vec::new(),
    };
    let built = navigator_graph::keyword_harness(&inventory, &rules, seed)?;
    if let Some(path) = flags.out.as_ref() {
        write_text(path, &built.graph)?;
    }
    if let Some(path) = flags.words.as_ref() {
        write_text(path, &navigator_graph::words_json(&built.words))?;
    }
    eprintln!("navigator-graph: harness source {}", built.source);
    Ok(())
}

fn compare_cmd(args: &[String]) -> Result<(), String> {
    let flags = flags(args)?;
    let inventory = read_inventory(
        flags
            .inventory
            .as_deref()
            .ok_or("compare needs --inventory")?,
    )?;
    let reference = fs::read_to_string(
        flags
            .reference
            .as_deref()
            .ok_or("compare needs --reference")?,
    )
    .map_err(|err| format!("reading reference: {err}"))?;
    let candidate = fs::read_to_string(
        flags
            .candidate
            .as_deref()
            .ok_or("compare needs --candidate")?,
    )
    .map_err(|err| format!("reading candidate: {err}"))?;
    let words = match flags.words.as_deref() {
        Some(path) => {
            let text = fs::read_to_string(path)
                .map_err(|err| format!("reading {}: {err}", path.display()))?;
            navigator_graph::parse_words(&text)?
        }
        None => Vec::new(),
    };
    let utterances = match flags.utterances.as_deref() {
        Some(path) => read_utterances(path)?,
        None => Vec::new(),
    };
    let metrics =
        navigator_graph::compare(&inventory, &reference, &candidate, &words, &utterances)?;
    let text = navigator_graph::metrics_json(
        &metrics,
        &navigator_graph::rules_sha256(),
        &navigator_extract::canonical_sha256(&inventory)?,
        "english",
    );
    if let Some(path) = flags.out.as_ref() {
        write_text(path, &text)?;
    } else {
        print!("{text}");
    }
    Ok(())
}

fn read_utterances(path: &Path) -> Result<Vec<navigator_graph::Utterance>, String> {
    let text =
        fs::read_to_string(path).map_err(|err| format!("reading {}: {err}", path.display()))?;
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: serde_json::Value =
            serde_json::from_str(line).map_err(|err| format!("utterance: {err}"))?;
        rows.push(navigator_graph::Utterance {
            id: value
                .get("id")
                .and_then(|item| item.as_str())
                .unwrap_or("")
                .into(),
            split: value
                .get("split")
                .and_then(|item| item.as_str())
                .unwrap_or("")
                .into(),
            utterance: value
                .get("utterance")
                .and_then(|item| item.as_str())
                .unwrap_or("")
                .into(),
            gold_disposition: value
                .get("gold_disposition")
                .and_then(|item| item.as_str())
                .unwrap_or("")
                .into(),
            gold_argv: value.get("gold_argv").and_then(|item| {
                item.as_array().map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| part.as_str().map(str::to_string))
                        .collect()
                })
            }),
            gold_reason: value
                .get("gold_reason")
                .and_then(|item| item.as_str())
                .map(str::to_string),
        });
    }
    Ok(rows)
}

fn check(args: &[String]) -> Result<(), String> {
    let flags = flags(args)?;
    let inventory = read_inventory(
        flags
            .inventory
            .as_deref()
            .ok_or("validate needs --inventory")?,
    )?;
    let graph_path = flags.graph.as_deref().ok_or("validate needs --graph")?;
    let graph = fs::read_to_string(graph_path)
        .map_err(|err| format!("reading {}: {err}", graph_path.display()))?;
    let rules = read_rules(flags.rules.as_deref())?;
    let mode = match flags.mode.as_deref() {
        None | Some("strict") => Mode::Strict,
        Some("structural") => Mode::Structural,
        Some(other) => return Err(format!("unknown mode {other}")),
    };
    validate(&inventory, &graph, &rules, mode)
}

struct Flags {
    inventory: Option<PathBuf>,
    out: Option<PathBuf>,
    graph: Option<PathBuf>,
    rules: Option<PathBuf>,
    mode: Option<String>,
    stdout: bool,
    words: Option<PathBuf>,
    seed: Option<PathBuf>,
    reference: Option<PathBuf>,
    candidate: Option<PathBuf>,
    utterances: Option<PathBuf>,
    assignments: Option<PathBuf>,
}

fn flags(args: &[String]) -> Result<Flags, String> {
    let mut parsed = Flags {
        inventory: None,
        out: None,
        graph: None,
        rules: None,
        mode: None,
        stdout: false,
        words: None,
        seed: None,
        reference: None,
        candidate: None,
        utterances: None,
        assignments: None,
    };
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = |flag: &str| -> Result<String, String> {
            args.get(index + 1)
                .cloned()
                .filter(|item| !item.starts_with("--"))
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag {
            "--inventory" => {
                parsed.inventory = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--out" => {
                parsed.out = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--graph" => {
                parsed.graph = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--rules" => {
                parsed.rules = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--assignments" => {
                parsed.assignments = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--mode" => {
                parsed.mode = Some(value(flag)?);
                index += 1;
            }
            "--stdout" => parsed.stdout = true,
            "--words" => {
                parsed.words = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--seed" => {
                parsed.seed = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--reference" => {
                parsed.reference = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--candidate" => {
                parsed.candidate = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            "--utterances" => {
                parsed.utterances = Some(PathBuf::from(value(flag)?));
                index += 1;
            }
            other => return Err(format!("unknown argument {other}")),
        }
        index += 1;
    }
    Ok(parsed)
}

fn read_inventory(path: &Path) -> Result<navigator_extract::Inventory, String> {
    let text =
        fs::read_to_string(path).map_err(|err| format!("reading {}: {err}", path.display()))?;
    parse_inventory(&text)
}

fn read_rules(path: Option<&Path>) -> Result<Vec<u8>, String> {
    match path {
        Some(path) => fs::read(path).map_err(|err| format!("reading {}: {err}", path.display())),
        None => Ok(RULES.as_bytes().to_vec()),
    }
}

fn write_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("creating {}: {err}", parent.display()))?;
        }
    }
    fs::write(path, text).map_err(|err| format!("writing {}: {err}", path.display()))
}

fn print_help() {
    println!(
        "\
navigator-graph build --inventory PATH (--out PATH | --stdout) [--rules PATH]
navigator-graph harness --inventory PATH --out PATH [--words PATH] [--seed PATH]
navigator-graph compare --inventory PATH --reference PATH --candidate PATH [--words PATH] [--utterances PATH] [--out PATH]
navigator-graph validate --inventory PATH --graph PATH [--mode strict|structural] [--rules PATH]
navigator-graph prompt

strict rebuilds the reference tree and requires the same bytes.
structural checks the schema, the tree, the hashes, and the depth, and allows any group for a classify action."
    );
}
