//! Download the fused Laya ONNX tree, check it, and smoke-test it.
//!
//! `laya-onnx` 0.1.0 reads `model.onnx` plus `model.onnx.data`. It does not
//! read `model.safetensors`. The bytes below are the fused export already
//! published at a pinned Hugging Face commit (the upstream
//! `export_onnx.py --verify` layout). A machine the operator controls can replace
//! the base URL; the sha256 stays the check.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

pub const ONNX_BASE: &str =
    "https://huggingface.co/gueyenono/laya-onnx/resolve/b8c5eef549fd86632a7d5bee21b528958ae2c81f";

const MARGIN: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct FilePin {
    pub remote: &'static str,
    pub local: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

const ENGLISH: &[FilePin] = &[
    FilePin {
        remote: "model.onnx",
        local: "model.onnx",
        sha256: "3f46b73df0a05c94d4a0ac16281a817b224295719ddf83e0460dec992b278737",
        bytes: 2_788_111,
    },
    FilePin {
        remote: "model.onnx.data",
        local: "model.onnx.data",
        sha256: "afcc11e72b59193fbec6e5dc8b693c9baa81cf66bec53279cefd687b318c3199",
        bytes: 1_685_175_296,
    },
    FilePin {
        remote: "rl_agent_config.json",
        local: "rl_agent_config.json",
        sha256: "ae287b56bbcf5f8c4f4541ae9dfd00c914c4c48b940b8398c3058af37ba92bbd",
        bytes: 745,
    },
    FilePin {
        remote: "tokenizer/tokenizer.json",
        local: "tokenizer/tokenizer.json",
        sha256: "6c8aaa9a542084f2457eab775d4eeb51f92a70c0fd9de28d5edb0ddec3c08d30",
        bytes: 3_583_228,
    },
    FilePin {
        remote: "tokenizer/tokenizer_config.json",
        local: "tokenizer/tokenizer_config.json",
        sha256: "50044de60daaa73df97d262e15a40d4faf0160e7d742df64b377877a1320dd12",
        bytes: 308,
    },
];

const MULTILINGUAL: &[FilePin] = &[
    FilePin {
        remote: "model.onnx",
        local: "model.onnx",
        sha256: "1e0a2aa1264f7ad3d6e83546563eb2be29b020facc4cada8b36221a79ef57bf2",
        bytes: 2_235_491,
    },
    FilePin {
        remote: "model.onnx.data",
        local: "model.onnx.data",
        sha256: "f01238e183ace77661282e4eb2dd9b872c7044cb9678f904cf409e6cc1146d09",
        bytes: 1_287_635_968,
    },
    FilePin {
        remote: "rl_agent_config.json",
        local: "rl_agent_config.json",
        sha256: "25061739243b617ad88d1219ba6f8a9c86c5881ca28df024fa2d9b3b2fcc30c6",
        bytes: 472,
    },
    FilePin {
        remote: "tokenizer/tokenizer.json",
        local: "tokenizer/tokenizer.json",
        sha256: "609d8f4c067cd3950f88594c5a802616cea245823836ef5848ee4fc40aab5b6f",
        bytes: 34_363_188,
    },
    FilePin {
        remote: "tokenizer/tokenizer_config.json",
        local: "tokenizer/tokenizer_config.json",
        sha256: "6c6b2d8e3c84ce0e671c129cd6b374b235d6f9863042a5836358d00a89bbb5a1",
        bytes: 524,
    },
];

pub fn pins(checkpoint: &str) -> Option<&'static [FilePin]> {
    match checkpoint {
        "english" => Some(ENGLISH),
        "multilingual" => Some(MULTILINGUAL),
        _ => None,
    }
}

pub fn file_url(base: &str, checkpoint: &str, remote: &str) -> String {
    let base = base.trim_end_matches('/');
    if checkpoint == "english" {
        format!("{base}/{remote}")
    } else {
        format!("{base}/{checkpoint}/{remote}")
    }
}

#[derive(Debug)]
pub enum ProvisionError {
    Offline(String),
    Disk(String),
    Checksum(String),
    Missing(String),
    Smoke(String),
    Other(String),
}

impl ProvisionError {
    pub fn offline(&self) -> bool {
        matches!(self, Self::Offline(_))
    }
}

impl std::fmt::Display for ProvisionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Offline(text)
            | Self::Disk(text)
            | Self::Checksum(text)
            | Self::Missing(text)
            | Self::Smoke(text)
            | Self::Other(text) => f.write_str(text),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub status: u16,
    pub wrote: u64,
}

pub trait Downloader {
    fn download(&self, url: &str, range_from: Option<u64>, dest: &Path)
        -> Result<Download, String>;
}

#[derive(Debug)]
pub struct EnsureReport {
    pub directory: PathBuf,
    pub smoked: bool,
    pub lines: Vec<String>,
}

pub struct EnsureInput<'a> {
    pub directory: &'a Path,
    pub checkpoint: &'a str,
    pub base: &'a str,
    pub files: &'a [FilePin],
    pub free_bytes: &'a dyn Fn(&Path) -> u64,
    pub download: &'a dyn Downloader,
    pub smoke: &'a dyn Fn(&Path) -> Result<(), String>,
    pub export: Option<&'a dyn Fn(&Path) -> Result<(), String>>,
}

pub fn ensure(input: &EnsureInput<'_>) -> Result<EnsureReport, ProvisionError> {
    let files = input.files;
    fs::create_dir_all(input.directory).map_err(|err| {
        ProvisionError::Other(format!("creating {}: {err}", input.directory.display()))
    })?;
    let mut lines = Vec::new();
    if pinned_ok(input.directory, files)? {
        let smoked = smoke_if_needed(input, &mut lines)?;
        lines.insert(
            0,
            format!(
                "model {}: checksums match in {}",
                input.checkpoint,
                input.directory.display()
            ),
        );
        return Ok(EnsureReport {
            directory: input.directory.to_path_buf(),
            smoked,
            lines,
        });
    }
    let missing = missing_bytes(input.directory, files);
    let free = (input.free_bytes)(input.directory);
    if missing > 0 && free < missing.saturating_add(MARGIN) {
        return Err(ProvisionError::Disk(format!(
            "not enough disk space for the Laya model: need {} bytes free under {}, have {free}. Free space and run `navigator setup` again.",
            missing.saturating_add(MARGIN),
            input.directory.display()
        )));
    }
    for pin in files {
        fetch_pin(input, pin, &mut lines)?;
    }
    if !pinned_ok(input.directory, files)? {
        return Err(ProvisionError::Other(
            "model files are still missing after download".into(),
        ));
    }
    let smoked = smoke_if_needed(input, &mut lines)?;
    Ok(EnsureReport {
        directory: input.directory.to_path_buf(),
        smoked,
        lines,
    })
}

fn fetch_pin(
    input: &EnsureInput<'_>,
    pin: &FilePin,
    lines: &mut Vec<String>,
) -> Result<(), ProvisionError> {
    let dest = input.directory.join(pin.local);
    if file_matches(&dest, pin.sha256)? {
        return Ok(());
    }
    if dest.is_file() {
        let _ = fs::remove_file(&dest);
    }
    let part = part_path(&dest);
    if let Some(parent) = part.parent() {
        fs::create_dir_all(parent).map_err(|err| ProvisionError::Other(err.to_string()))?;
    }
    if part.is_file() {
        let len = part.metadata().map(|meta| meta.len()).unwrap_or(0);
        if len > pin.bytes {
            let _ = fs::remove_file(&part);
        }
    }
    let url = file_url(input.base, input.checkpoint, pin.remote);
    let mut attempt = 0;
    loop {
        attempt += 1;
        let have = part.metadata().map(|meta| meta.len()).unwrap_or(0);
        let range = if have > 0 && have < pin.bytes {
            Some(have)
        } else {
            None
        };
        if range.is_none() && part.is_file() {
            let _ = fs::remove_file(&part);
        }
        lines.push(format!("download {url}"));
        match input.download.download(&url, range, &part) {
            Ok(download) if download.status == 404 => {
                let _ = fs::remove_file(&part);
                return export_or_missing(input, &url, 404);
            }
            Ok(download) if download.status == 416 => {
                let _ = fs::remove_file(&part);
                if attempt < 3 {
                    continue;
                }
                return Err(ProvisionError::Other(format!(
                    "range was refused for {url}"
                )));
            }
            Ok(download) if download.status == 200 || download.status == 206 => {
                let hash = sha256_file(&part)?;
                if hash != pin.sha256 {
                    let _ = fs::remove_file(&part);
                    return Err(ProvisionError::Checksum(format!(
                        "checksum mismatch for {}: expected {}, got {hash}. The file was removed. Run `navigator setup` again.",
                        pin.local, pin.sha256
                    )));
                }
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|err| ProvisionError::Other(err.to_string()))?;
                }
                fs::rename(&part, &dest).map_err(|err| {
                    ProvisionError::Other(format!("placing {}: {err}", dest.display()))
                })?;
                return Ok(());
            }
            Ok(download) => {
                return Err(ProvisionError::Other(format!(
                    "HTTP {} for {url}",
                    download.status
                )));
            }
            Err(err) if err.starts_with("transport:") => {
                if attempt < 3 {
                    continue;
                }
                return Err(ProvisionError::Offline(format!(
                    "no network: could not download the Laya ONNX model ({err}). Connect and run `navigator setup` again. Nothing was installed."
                )));
            }
            Err(err) => return Err(ProvisionError::Other(err)),
        }
    }
}

fn export_or_missing(
    input: &EnsureInput<'_>,
    url: &str,
    status: u16,
) -> Result<(), ProvisionError> {
    if let Some(export) = input.export {
        export(input.directory).map_err(|err| {
            if err.contains("no local exporter") {
                ProvisionError::Missing(missing_message(url, status))
            } else {
                ProvisionError::Other(err)
            }
        })?;
        if pinned_ok(input.directory, input.files)? || exported_layout(input.directory) {
            return Ok(());
        }
        return Err(ProvisionError::Other(
            "the local export did not write a fused ONNX tree".into(),
        ));
    }
    Err(ProvisionError::Missing(missing_message(url, status)))
}

fn exported_layout(dir: &Path) -> bool {
    let onnx = dir.join("model.onnx");
    let data = dir.join("model.onnx.data");
    let config = dir.join("rl_agent_config.json");
    let tokenizer = dir.join("tokenizer/tokenizer.json");
    file_len(&onnx) >= 100_000
        && file_len(&data) >= 1_000_000
        && config.is_file()
        && tokenizer.is_file()
}

fn file_len(path: &Path) -> u64 {
    path.metadata().map(|meta| meta.len()).unwrap_or(0)
}

pub fn missing_message(url: &str, status: u16) -> String {
    format!(
        "pinned ONNX file is not at {url} (HTTP {status}). convaiinnovations/laya publishes model.safetensors, which the Rust runtime does not load. Setup did not install Python or any package. If python3 and laya-rust/tools/export_onnx.py are already installed, set LAYA_EXPORT_SCRIPT to that script and rerun `navigator setup`. To host the same bytes, upload the files in docs/MODEL-PROVISIONING.md and set LAYA_ONNX_BASE. Then run `navigator setup` again."
    )
}

fn smoke_if_needed(
    input: &EnsureInput<'_>,
    lines: &mut Vec<String>,
) -> Result<bool, ProvisionError> {
    let stamp = input.directory.join(".smoke-ok");
    let stamp_file = if input.directory.join("model.onnx.data").is_file() {
        input.directory.join("model.onnx.data")
    } else {
        input.directory.join("model.onnx")
    };
    let data_hash = sha256_file(&stamp_file)?;
    if fs::read_to_string(&stamp).ok().as_deref() == Some(data_hash.as_str()) {
        lines.push("smoke already passed".into());
        return Ok(false);
    }
    (input.smoke)(input.directory).map_err(ProvisionError::Smoke)?;
    fs::write(&stamp, &data_hash).map_err(|err| ProvisionError::Other(err.to_string()))?;
    lines.push("smoke ok".into());
    Ok(true)
}

fn pinned_ok(dir: &Path, files: &[FilePin]) -> Result<bool, ProvisionError> {
    for pin in files {
        if !file_matches(&dir.join(pin.local), pin.sha256)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn missing_bytes(dir: &Path, files: &[FilePin]) -> u64 {
    files
        .iter()
        .map(|pin| {
            let dest = dir.join(pin.local);
            if dest.is_file() {
                return 0;
            }
            let part = part_path(&dest);
            let have = part.metadata().map(|meta| meta.len()).unwrap_or(0);
            pin.bytes.saturating_sub(have)
        })
        .fold(0, u64::saturating_add)
}

fn file_matches(path: &Path, sha256: &str) -> Result<bool, ProvisionError> {
    if !path.is_file() {
        return Ok(false);
    }
    Ok(sha256_file(path)? == sha256)
}

fn part_path(dest: &Path) -> PathBuf {
    let name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("download");
    dest.with_file_name(format!("{name}.part"))
}

pub fn sha256_file(path: &Path) -> Result<String, ProvisionError> {
    let mut file = File::open(path)
        .map_err(|err| ProvisionError::Other(format!("reading {}: {err}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buf)
            .map_err(|err| ProvisionError::Other(err.to_string()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn threads_for_memory(meminfo: &str) -> u32 {
    let total_kb = meminfo.lines().find_map(|line| {
        let rest = line.strip_prefix("MemTotal:")?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    });
    match total_kb {
        Some(kb) if kb < 9 * 1024 * 1024 => 1,
        _ => 3,
    }
}

pub fn proxy_url(target: &str, env: &[(&str, &str)]) -> Option<String> {
    let host = host_of(target);
    if no_proxy(host, env) {
        return None;
    }
    let get = |name: &str| {
        env.iter().find_map(|(key, value)| {
            if key.eq_ignore_ascii_case(name) && !value.is_empty() {
                Some((*value).to_string())
            } else {
                None
            }
        })
    };
    let all = get("all_proxy");
    if target.starts_with("https://") {
        get("https_proxy").or(all)
    } else if target.starts_with("http://") {
        get("http_proxy").or(all)
    } else {
        None
    }
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let host = rest.split('/').next().unwrap_or(rest);
    host.split('@')
        .next_back()
        .unwrap_or(host)
        .split(':')
        .next()
        .unwrap_or(host)
}

fn no_proxy(host: &str, env: &[(&str, &str)]) -> bool {
    let list = env.iter().find_map(|(key, value)| {
        if key.eq_ignore_ascii_case("no_proxy") {
            Some(*value)
        } else {
            None
        }
    });
    let Some(list) = list else {
        return false;
    };
    list.split(',').any(|item| {
        let item = item.trim();
        item == "*" || item.eq_ignore_ascii_case(host)
    })
}

pub fn cache_dir(checkpoint: &str) -> PathBuf {
    let root = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(|| PathBuf::from(".cache"));
    root.join("omarchy-voice-navigator")
        .join("models")
        .join(checkpoint)
}

pub fn free_bytes(path: &Path) -> u64 {
    let probe = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(path).to_path_buf()
    };
    let Ok(text) = std::ffi::CString::new(probe.to_string_lossy().as_bytes()) else {
        return u64::MAX;
    };
    unsafe {
        let mut stat: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(text.as_ptr(), &mut stat) != 0 {
            return u64::MAX;
        }
        (stat.f_bavail as u64).saturating_mul(stat.f_frsize.max(stat.f_bsize) as u64)
    }
}

pub struct UreqDownloader;

impl Downloader for UreqDownloader {
    fn download(
        &self,
        url: &str,
        range_from: Option<u64>,
        dest: &Path,
    ) -> Result<Download, String> {
        let env: Vec<(String, String)> = std::env::vars().collect();
        let pairs: Vec<(&str, &str)> = env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        let mut builder = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(3600))
            .timeout_connect(Duration::from_secs(30));
        if let Some(proxy) = proxy_url(url, &pairs) {
            let proxy = ureq::Proxy::new(&proxy).map_err(|err| format!("proxy: {err}"))?;
            builder = builder.proxy(proxy);
        }
        let agent = builder.build();
        let mut request = agent.get(url).set("User-Agent", "omarchy-voice-navigator");
        if let Some(start) = range_from {
            request = request.set("Range", &format!("bytes={start}-"));
        }
        let response = match request.call() {
            Ok(response) => response,
            Err(ureq::Error::Status(code, _)) => {
                return Ok(Download {
                    status: code,
                    wrote: 0,
                });
            }
            Err(ureq::Error::Transport(err)) => return Err(format!("transport: {err}")),
        };
        let status = response.status();
        if status != 200 && status != 206 {
            return Ok(Download { status, wrote: 0 });
        }
        let mut file = if status == 206 {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(dest)
                .map_err(|err| err.to_string())?
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(dest)
                .map_err(|err| err.to_string())?
        };
        let mut reader = response.into_reader();
        let mut buf = [0u8; 1024 * 1024];
        let mut wrote = 0u64;
        loop {
            let read = reader
                .read(&mut buf)
                .map_err(|err| format!("transport: {err}"))?;
            if read == 0 {
                break;
            }
            file.write_all(&buf[..read])
                .map_err(|err| err.to_string())?;
            wrote += read as u64;
        }
        file.sync_all().map_err(|err| err.to_string())?;
        Ok(Download { status, wrote })
    }
}

/// Run an exporter that is already on the machine. Never installs one.
pub fn local_export(directory: &Path, checkpoint: &str) -> Result<(), String> {
    let script = export_script().ok_or_else(|| "no local exporter".to_string())?;
    let python = std::env::var_os("LAYA_PYTHON").unwrap_or_else(|| "python3".into());
    let parent = directory
        .parent()
        .ok_or_else(|| "model directory has no parent".to_string())?;
    eprintln!(
        "navigator: pinned ONNX download failed; running the existing exporter {}. This fallback can use several GB of RAM. Setup will not install Python.",
        script.display()
    );
    let status = std::process::Command::new(python)
        .arg(&script)
        .arg("--model")
        .arg(checkpoint)
        .arg("--out")
        .arg(parent)
        .status()
        .map_err(|err| format!("export: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("export exited {status}"))
    }
}

fn export_script() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("LAYA_EXPORT_SCRIPT") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let home = std::env::var_os("HOME")?;
    let path = PathBuf::from(home).join("src/laya/laya-rust/tools/export_onnx.py");
    path.is_file().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    struct MapFetch {
        files: Mutex<HashMap<String, Vec<u8>>>,
        calls: AtomicUsize,
        ranges: Mutex<Vec<Option<u64>>>,
        fail: bool,
    }

    impl Downloader for MapFetch {
        fn download(
            &self,
            url: &str,
            range_from: Option<u64>,
            dest: &Path,
        ) -> Result<Download, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.ranges.lock().unwrap().push(range_from);
            if self.fail {
                return Err("transport: connection refused".into());
            }
            let files = self.files.lock().unwrap();
            let Some(bytes) = files.get(url) else {
                return Ok(Download {
                    status: 404,
                    wrote: 0,
                });
            };
            let start = range_from.unwrap_or(0) as usize;
            if start > bytes.len() {
                return Ok(Download {
                    status: 416,
                    wrote: 0,
                });
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            let mut file = if range_from.is_some() {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dest)
                    .unwrap()
            } else {
                File::create(dest).unwrap()
            };
            file.write_all(&bytes[start..]).unwrap();
            Ok(Download {
                status: if range_from.is_some() { 206 } else { 200 },
                wrote: (bytes.len() - start) as u64,
            })
        }
    }

    fn leak(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    fn pin_for(remote: &'static str, local: &'static str, body: &[u8]) -> FilePin {
        FilePin {
            remote,
            local,
            sha256: leak(format!("{:x}", Sha256::digest(body))),
            bytes: body.len() as u64,
        }
    }

    fn run(
        dir: &Path,
        files: &[FilePin],
        fetch: &MapFetch,
        free: u64,
        smoke_ok: bool,
    ) -> Result<EnsureReport, ProvisionError> {
        let smoked = AtomicUsize::new(0);
        let smoke = |_: &Path| {
            smoked.fetch_add(1, Ordering::SeqCst);
            if smoke_ok {
                Ok(())
            } else {
                Err("smoke failed".into())
            }
        };
        let free_fn = move |_: &Path| free;
        let _ = smoked;
        ensure(&EnsureInput {
            directory: dir,
            checkpoint: "english",
            base: "https://models.example",
            files,
            free_bytes: &free_fn,
            download: fetch,
            smoke: &smoke,
            export: None,
        })
    }

    #[test]
    fn a_mocked_download_is_checked_resumed_and_idempotent() {
        let dir = std::env::temp_dir().join(format!("nav-provision-{}-ok", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let model = b"hello-laya-model";
        let side = b"{}";
        let files = [
            pin_for("model.onnx", "model.onnx", model),
            pin_for("rl_agent_config.json", "rl_agent_config.json", side),
        ];
        let fetch = MapFetch {
            files: Mutex::new(HashMap::from([
                (
                    file_url("https://models.example", "english", "model.onnx"),
                    model.to_vec(),
                ),
                (
                    file_url("https://models.example", "english", "rl_agent_config.json"),
                    side.to_vec(),
                ),
            ])),
            calls: AtomicUsize::new(0),
            ranges: Mutex::new(Vec::new()),
            fail: false,
        };
        let part = dir.join("model.onnx.part");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&part, &model[..5]).unwrap();
        let report = run(&dir, &files, &fetch, u64::MAX, true).unwrap();
        assert!(report.smoked);
        assert_eq!(fs::read(dir.join("model.onnx")).unwrap(), model);
        assert!(fetch.ranges.lock().unwrap().contains(&Some(5)));
        let calls = fetch.calls.load(Ordering::SeqCst);
        let again = run(&dir, &files, &fetch, u64::MAX, true).unwrap();
        assert!(!again.smoked);
        assert_eq!(fetch.calls.load(Ordering::SeqCst), calls);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_checksum_mismatch_removes_the_partial_file() {
        let dir = std::env::temp_dir().join(format!("nav-provision-{}-bad", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let files = [FilePin {
            remote: "model.onnx",
            local: "model.onnx",
            sha256: leak(format!("{:x}", Sha256::digest(b"expected"))),
            bytes: 8,
        }];
        let fetch = MapFetch {
            files: Mutex::new(HashMap::from([(
                file_url("https://models.example", "english", "model.onnx"),
                b"not-the-model".to_vec(),
            )])),
            calls: AtomicUsize::new(0),
            ranges: Mutex::new(Vec::new()),
            fail: false,
        };
        let err = run(&dir, &files, &fetch, u64::MAX, true).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("checksum mismatch"), "{text}");
        assert!(!dir.join("model.onnx").exists());
        assert!(!dir.join("model.onnx.part").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_network_and_low_disk_are_distinct() {
        let dir = std::env::temp_dir().join(format!("nav-provision-{}-net", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let files = [pin_for("model.onnx", "model.onnx", b"abc")];
        let fetch = MapFetch {
            files: Mutex::new(HashMap::new()),
            calls: AtomicUsize::new(0),
            ranges: Mutex::new(Vec::new()),
            fail: true,
        };
        let err = run(&dir, &files, &fetch, u64::MAX, true).unwrap_err();
        assert!(err.offline(), "{err}");
        assert!(err.to_string().contains("no network"), "{err}");
        assert!(err.to_string().contains("navigator setup"), "{err}");
        let fetch = MapFetch {
            files: Mutex::new(HashMap::new()),
            calls: AtomicUsize::new(0),
            ranges: Mutex::new(Vec::new()),
            fail: false,
        };
        let err = run(&dir, &files, &fetch, 10, true).unwrap_err();
        assert!(err.to_string().contains("not enough disk"), "{err}");
        assert_eq!(fetch.calls.load(Ordering::SeqCst), 0);
        let err = run(&dir, &files, &fetch, u64::MAX, true).unwrap_err();
        assert!(err.to_string().contains("HTTP 404"), "{err}");
        assert!(err.to_string().contains("did not install Python"), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn proxy_and_low_ram_follow_the_environment_text() {
        assert_eq!(
            proxy_url(
                "https://huggingface.co/gueyenono/laya-onnx/resolve/main/model.onnx",
                &[("https_proxy", "http://proxy.example:8080")]
            )
            .as_deref(),
            Some("http://proxy.example:8080")
        );
        assert_eq!(
            proxy_url(
                "https://huggingface.co/file",
                &[
                    ("https_proxy", "http://proxy.example:8080"),
                    ("no_proxy", "huggingface.co")
                ]
            ),
            None
        );
        let small = "MemTotal:        7600000 kB\nMemAvailable:  4000000 kB\n";
        assert_eq!(threads_for_memory(small), 1);
        let large = "MemTotal:       16000000 kB\n";
        assert_eq!(threads_for_memory(large), 3);
    }
}
