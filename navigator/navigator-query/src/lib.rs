//! One request, one decision, on the navigator socket.
//! A progress line is not the decision. Its prompt is printed and reading continues.

#![forbid(unsafe_code)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use serde_json::Value;

pub fn ask(socket: &Path, request: &str) -> Result<String, String> {
    let mut stream = UnixStream::connect(socket)
        .map_err(|err| format!("connecting to {}: {err}", socket.display()))?;
    let mut line = request.trim().to_string();
    if line.is_empty() {
        return Err("request is empty".into());
    }
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .map_err(|err| format!("writing the request: {err}"))?;
    stream
        .flush()
        .map_err(|err| format!("writing the request: {err}"))?;
    let mut reader = BufReader::new(stream);
    loop {
        let mut response = String::new();
        let read = reader
            .read_line(&mut response)
            .map_err(|err| format!("reading the response: {err}"))?;
        if read == 0 {
            return Err("the daemon closed the socket without a response".into());
        }
        if let Some(prompt) = progress_prompt(response.trim()) {
            if !prompt.is_empty() {
                eprintln!("{prompt}");
            }
            continue;
        }
        return Ok(response);
    }
}

/// `Some` when this line is progress and not a decision. The string is the prompt.
fn progress_prompt(line: &str) -> Option<String> {
    let value: Value = serde_json::from_str(line).ok()?;
    if value.get("disposition").is_some() {
        return None;
    }
    if value.get("event").and_then(Value::as_str) != Some("progress") {
        return None;
    }
    Some(
        value
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    )
}

pub fn default_socket() -> Result<std::path::PathBuf, String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    Ok(std::path::PathBuf::from(runtime).join("omarchy-voice-navigator/nav.sock"))
}
