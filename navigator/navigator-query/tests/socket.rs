use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use navigator_daemon::engine::{ChoiceScript, ScriptedEngine};
use navigator_daemon::{answer_line, bind_listener, load_graph, serve_until};
use navigator_extract::{parse_inventory, AcceptVet};

#[test]
fn the_cli_reads_an_act_from_a_fake_daemon() {
    let inventory = parse_inventory(include_str!("../../eval/inventory.json")).unwrap();
    let graph_text =
        navigator_graph::build_reference(&inventory, navigator_graph::RULES.as_bytes()).unwrap();
    let graph = load_graph(&inventory, &graph_text).unwrap();
    let root = std::env::temp_dir().join(format!(
        "navigator-query-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = bind_listener(&root).unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&running);
    let server = thread::spawn(move || {
        let engine = ScriptedEngine::new(
            [
                Ok(ChoiceScript::win("volume")),
                Ok(ChoiceScript::win("raise")),
            ],
            [],
        );
        let vet = AcceptVet::new(Vec::<Vec<String>>::new(), b"fixture-vet");
        serve_until(listener, &flag, |line| {
            answer_line(&inventory, &graph, &engine, &vet, line)
        });
    });

    let socket = root.join("nav.sock");
    let output = Command::new(env!("CARGO_BIN_EXE_navigator-query"))
        .arg("--socket")
        .arg(&socket)
        .arg("volume up")
        .output()
        .unwrap();
    running.store(false, Ordering::Relaxed);
    server.join().unwrap();
    let _ = fs::remove_dir_all(&root);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("\"disposition\":\"act\""), "{text}");
    assert!(
        text.contains("volume.omarchy.audio.output.volume.raise"),
        "{text}"
    );
    assert!(text.contains("\"confirm\":\"Volume up\""), "{text}");
}

#[test]
fn the_cli_reads_past_a_progress_line() {
    let root = std::env::temp_dir().join(format!(
        "navigator-query-progress-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let listener = bind_listener(&root).unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&running);
    let server = thread::spawn(move || {
        while flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    let _ = reader.read_line(&mut line);
                    let progress = "{\"v\":1,\"event\":\"progress\",\"reason\":\"outside\",\"prompt\":\"One moment\",\"expect_ms\":12000,\"timeout_ms\":60000}\n";
                    let done = "{\"v\":1,\"disposition\":\"handoff\",\"reason\":\"didnt_understand\",\"prompt\":\"I didn't understand that\"}\n";
                    stream.write_all(progress.as_bytes()).unwrap();
                    stream.write_all(done.as_bytes()).unwrap();
                    let _ = stream.flush();
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let output = Command::new(env!("CARGO_BIN_EXE_navigator-query"))
        .arg("--socket")
        .arg(root.join("nav.sock"))
        .arg("close this")
        .output()
        .unwrap();
    running.store(false, Ordering::Relaxed);
    server.join().unwrap();
    let _ = fs::remove_dir_all(&root);
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "stdout={stdout} stderr={stderr}");
    assert!(stdout.contains("\"disposition\":\"handoff\""), "{stdout}");
    assert!(stdout.contains("didnt_understand"), "{stdout}");
    assert!(!stdout.contains("\"event\":\"progress\""), "{stdout}");
    assert!(stderr.contains("One moment"), "{stderr}");
}
