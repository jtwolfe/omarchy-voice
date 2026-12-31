//! Unix socket at `$XDG_RUNTIME_DIR/omarchy-voice-navigator/nav.sock`.
//! The directory is not created here. systemd's RuntimeDirectory creates it mode 0700.

use std::cell::RefCell;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub fn socket_path() -> Result<PathBuf, String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    Ok(PathBuf::from(runtime).join("omarchy-voice-navigator/nav.sock"))
}

pub fn bind_listener(directory: &Path) -> Result<UnixListener, String> {
    check_runtime_dir(directory)?;
    let path = directory.join("nav.sock");
    if path.exists() {
        let meta = fs::symlink_metadata(&path)
            .map_err(|err| format!("reading {}: {err}", path.display()))?;
        if !meta.file_type().is_socket() {
            return Err(format!("{} is not a socket", path.display()));
        }
        fs::remove_file(&path).map_err(|err| format!("removing {}: {err}", path.display()))?;
    }
    let listener =
        UnixListener::bind(&path).map_err(|err| format!("binding {}: {err}", path.display()))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
        .map_err(|err| format!("chmod {}: {err}", path.display()))?;
    listener
        .set_nonblocking(true)
        .map_err(|err| format!("socket: {err}"))?;
    Ok(listener)
}

pub fn check_runtime_dir(directory: &Path) -> Result<(), String> {
    let meta = fs::metadata(directory)
        .map_err(|_| format!("runtime directory does not exist: {}", directory.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", directory.display()));
    }
    let owner = std::os::unix::fs::MetadataExt::uid(&meta);
    if owner != current_uid()? {
        return Err(format!(
            "runtime directory is not owned by this user: {}",
            directory.display()
        ));
    }
    let mode = std::os::unix::fs::MetadataExt::mode(&meta);
    if mode & 0o077 != 0 {
        return Err(format!(
            "runtime directory is group or world accessible: {}",
            directory.display()
        ));
    }
    Ok(())
}

thread_local! {
    static PROGRESS: RefCell<Option<UnixStream>> = const { RefCell::new(None) };
}

/// A line the hook can speak before the final decision. Not a disposition.
/// The hook keeps reading until a line carries `disposition`.
pub fn emit_progress(prompt: &str, timeout_ms: u64) {
    let line = serde_json::json!({
        "v": 1,
        "event": "progress",
        "reason": "outside",
        "prompt": prompt,
        "expect_ms": 12_000,
        "timeout_ms": timeout_ms,
    });
    let text = format!("{line}\n");
    PROGRESS.with(|slot| {
        if let Some(stream) = slot.borrow_mut().as_mut() {
            let _ = stream.write_all(text.as_bytes());
            let _ = stream.flush();
        }
    });
}

pub fn serve_until(listener: UnixListener, running: &AtomicBool, handler: impl Fn(&str) -> String) {
    while running.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = answer_one(stream, &handler);
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => break,
        }
    }
}

fn answer_one(mut stream: UnixStream, handler: &impl Fn(&str) -> String) -> std::io::Result<()> {
    let _ = stream.set_nonblocking(false);
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(());
    }
    PROGRESS.with(|slot| *slot.borrow_mut() = stream.try_clone().ok());
    let response = handler(line.trim_end_matches(['\n', '\r']));
    PROGRESS.with(|slot| *slot.borrow_mut() = None);
    stream.write_all(response.as_bytes())?;
    let _ = stream.flush();
    Ok(())
}

fn current_uid() -> Result<u32, String> {
    let text = fs::read_to_string("/proc/self/status").map_err(|err| err.to_string())?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            let uid = rest
                .split_whitespace()
                .next()
                .ok_or("could not read the process uid")?;
            return uid
                .parse()
                .map_err(|_| "could not read the process uid".into());
        }
    }
    Err("could not read the process uid".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn a_group_accessible_directory_is_refused_and_a_private_one_serves() {
        let root = std::env::temp_dir().join(format!("navigator-runtime-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(check_runtime_dir(&root).is_err());
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let listener = bind_listener(&root).unwrap();
        let running = Arc::new(AtomicBool::new(true));
        let flag = Arc::clone(&running);
        let handle = thread::spawn(move || {
            serve_until(listener, &flag, |line| format!("echo:{line}\n"));
        });
        let mut client = UnixStream::connect(root.join("nav.sock")).unwrap();
        client.write_all(b"{\"v\":1}\n").unwrap();
        let mut reader = BufReader::new(client);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, "echo:{\"v\":1}\n");
        running.store(false, Ordering::Relaxed);
        handle.join().unwrap();
        let _ = fs::remove_dir_all(&root);
    }
}
