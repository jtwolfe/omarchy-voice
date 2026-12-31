//! Paths the rebuild watches, and the inotify loop used when user systemd
//! is not running.

use std::collections::HashSet;
use std::ffi::CString;
use std::os::unix::io::RawFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::debounce::Debounce;

pub fn watch_paths(config_home: &Path, data_home: &Path, data_dirs: &str) -> Vec<PathBuf> {
    let mut paths = vec![
        data_home.join("applications"),
        config_home.join("hypr/hyprland.conf"),
        PathBuf::from("/usr/share/omarchy/version"),
    ];
    let dirs = if data_dirs.is_empty() {
        "/usr/local/share:/usr/share".to_string()
    } else {
        data_dirs.to_string()
    };
    for dir in std::env::split_paths(&dirs) {
        paths.push(dir.join("applications"));
    }
    paths
}

pub fn watch_loop(
    paths: &[PathBuf],
    window: Duration,
    mut rebuild: impl FnMut(),
) -> Result<(), String> {
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        return Err("inotify_init1 failed".into());
    }
    let mut watched = HashSet::new();
    let mut debounce = Debounce::new(window);
    loop {
        ensure_watches(fd, paths, &mut watched);
        if poll_readable(fd, Duration::from_millis(200)) {
            drain(fd);
            debounce.push(std::time::Instant::now());
        }
        if debounce.due(std::time::Instant::now()) {
            loop {
                rebuild();
                if !debounce.finish() {
                    break;
                }
            }
        }
    }
}

fn ensure_watches(fd: RawFd, paths: &[PathBuf], watched: &mut HashSet<PathBuf>) {
    for path in paths {
        if watched.contains(path) || !path.exists() {
            continue;
        }
        let Ok(text) = CString::new(path.as_os_str().as_encoded_bytes()) else {
            continue;
        };
        let mask = libc::IN_CREATE
            | libc::IN_DELETE
            | libc::IN_MODIFY
            | libc::IN_MOVED_TO
            | libc::IN_CLOSE_WRITE
            | libc::IN_ATTRIB;
        let watch = unsafe { libc::inotify_add_watch(fd, text.as_ptr(), mask) };
        if watch >= 0 {
            watched.insert(path.clone());
        }
    }
}

fn poll_readable(fd: RawFd, timeout: Duration) -> bool {
    let mut pollfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let millis = timeout.as_millis().min(i32::MAX as u128) as i32;
    let ready = unsafe { libc::poll(&mut pollfd, 1, millis) };
    ready > 0
}

fn drain(fd: RawFd) {
    let mut buf = [0u8; 4096];
    loop {
        let read = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if read <= 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_dirs_cover_applications_omarchy_and_hyprland() {
        let paths = watch_paths(
            Path::new("/home/user/.config"),
            Path::new("/home/user/.local/share"),
            "",
        );
        let text: Vec<String> = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        assert!(text
            .iter()
            .any(|path| path.ends_with("/.local/share/applications")));
        assert!(text
            .iter()
            .any(|path| path.ends_with("/hypr/hyprland.conf")));
        assert!(text.iter().any(|path| path == "/usr/share/omarchy/version"));
        assert!(text.iter().any(|path| path == "/usr/share/applications"));
        assert!(text
            .iter()
            .any(|path| path == "/usr/local/share/applications"));
    }
}
