//! `navigator-query` sends one utterance to the daemon and prints the response line.

use std::path::PathBuf;
use std::process::ExitCode;

use navigator_query::{ask, default_socket};
use serde_json::{json, Value};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("navigator-query: {err}");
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
    let mut socket = None;
    let mut raw = None;
    let mut duration = None;
    let mut json_line = None;
    let mut windows = Vec::new();
    let mut players = Vec::new();
    let mut utterance = None;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        if flag == "--window" || flag == "--player" || flag.starts_with("--") {
            let value = args
                .get(index + 1)
                .cloned()
                .filter(|item| !item.starts_with("--"))
                .ok_or_else(|| format!("{flag} needs a value"))?;
            match flag {
                "--socket" => socket = Some(PathBuf::from(value)),
                "--raw" => raw = Some(value),
                "--duration" => duration = Some(value),
                "--json" => json_line = Some(value),
                "--window" => windows.push(value),
                "--player" => players.push(value),
                other => return Err(format!("unknown argument {other}")),
            }
            index += 2;
        } else if utterance.is_some() {
            return Err("only one utterance is accepted".into());
        } else {
            utterance = Some(flag.to_string());
            index += 1;
        }
    }
    let request = if let Some(line) = json_line {
        line
    } else {
        let normalized = utterance.ok_or("an utterance or --json is required")?;
        let mut body = json!({ "v": 1, "normalized": normalized });
        if let Some(raw) = raw {
            body["raw"] = Value::String(raw);
        }
        if let Some(duration) = duration {
            let seconds: f64 = duration
                .parse()
                .map_err(|_| format!("duration is not a number: {duration}"))?;
            body["duration_seconds"] = json!(seconds);
        }
        if !windows.is_empty() {
            body["windows"] = json!(windows);
        }
        if !players.is_empty() {
            body["players"] = json!(players);
        }
        body.to_string()
    };
    let path = match socket {
        Some(path) => path,
        None => default_socket()?,
    };
    let response = ask(&path, &request)?;
    print!("{response}");
    Ok(())
}

fn print_help() {
    println!(
        "\
navigator-query [--socket PATH] [--raw TEXT] [--duration SECONDS]
                [--window LINE]... [--player NAME]... UTTERANCE
navigator-query [--socket PATH] --json JSON

Sends one request to the daemon socket and prints the decision line.
A progress line is not the decision: its prompt is printed to stderr and
reading continues until a line has disposition.
The default socket is $XDG_RUNTIME_DIR/omarchy-voice-navigator/nav.sock."
    );
}
