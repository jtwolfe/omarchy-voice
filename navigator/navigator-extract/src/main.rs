use std::path::PathBuf;
use std::process::ExitCode;

use navigator_extract::{
    default_inventory_path, extract, FixtureMachine, LiveMachine, Machine, PythonVet, Vet,
};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("navigator-extract: {err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    let mut fixture: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut vet_module: Option<PathBuf> = None;
    let mut stdout = false;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = |index: usize, flag: &str| -> Result<String, String> {
            args.get(index + 1)
                .cloned()
                .filter(|item| !item.starts_with("--"))
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag {
            "--fixture" => {
                fixture = Some(PathBuf::from(value(index, flag)?));
                index += 1;
            }
            "--out" => {
                out = Some(PathBuf::from(value(index, flag)?));
                index += 1;
            }
            "--vet-module" => {
                vet_module = Some(PathBuf::from(value(index, flag)?));
                index += 1;
            }
            "--stdout" => stdout = true,
            other => return Err(format!("unknown argument {other}")),
        }
        index += 1;
    }

    let text = if let Some(root) = fixture {
        let (machine, vet) = FixtureMachine::open(root)?;
        let inventory = extract(&machine as &dyn Machine, &vet as &dyn Vet)?;
        navigator_extract::canonical_json(&inventory)?
    } else {
        let vet = PythonVet::discover(vet_module.as_deref())?;
        let inventory = extract(&LiveMachine, &vet as &dyn Vet)?;
        navigator_extract::canonical_json(&inventory)?
    };

    if stdout {
        print!("{text}");
    }
    if let Ok(inventory) = navigator_extract::parse_inventory(&text) {
        for line in navigator_extract::recommendation_lines(&inventory) {
            eprintln!("{line}");
        }
    }
    if let Some(path) = out.as_ref() {
        write_text(path, &text)?;
    } else if !stdout {
        let path = default_inventory_path();
        write_text(&path, &text)?;
        println!("{}", path.display());
    }
    Ok(())
}

fn write_text(path: &std::path::Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
    }
    std::fs::write(path, text).map_err(|err| err.to_string())
}

fn print_help() {
    println!(
        "\
Usage: navigator-extract [--fixture DIR] [--out PATH] [--stdout] [--vet-module PATH]

Reads desktop files, omarchy commands, Hyprland dispatchers, and media controls.
Writes the canonical inventory JSON from docs/INVENTORY.md.
Without --fixture, candidates are checked with the installed omarchy_voice_vet module.
--fixture reads a placeholder directory and does not touch a live session.
The default output path is $XDG_DATA_HOME/omarchy-voice-navigator/inventory.json."
    );
}
