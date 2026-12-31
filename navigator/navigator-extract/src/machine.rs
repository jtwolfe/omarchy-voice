//! Live session and fixture hosts. Fixture mode never reads the real desktop.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::dispatch::{decide_dialect, Dialect, DispatchReport, ProbeSignals};
use crate::vet::{load_accept_file, AcceptVet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopRecord {
    pub file_name: String,
    pub text: String,
    /// True for `$XDG_DATA_HOME/applications` (or `~/.local/share/applications`).
    /// Web apps are discovered only from that directory.
    pub user: bool,
}

/// Default browser and terminal desktop ids, when the session knows them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DesktopDefaults {
    pub browser: Option<String>,
    pub terminal: Option<String>,
}

pub trait Machine {
    fn desktop_files(&self) -> Result<Vec<DesktopRecord>, String>;
    /// `Ok(None)` when `omarchy` is not installed. An error aborts the inventory.
    fn omarchy_commands(&self) -> Result<Option<String>, String>;
    fn tool(&self, name: &str) -> bool;
    fn hyprctl_workspaces(&self) -> Result<Option<String>, String>;
    fn hyprctl_binds(&self) -> Result<Option<String>, String>;
    fn playerctl_list(&self) -> Result<Option<String>, String>;
    /// True when `TryExec` names a program that exists. An absolute path is a file.
    fn command_exists(&self, name: &str) -> bool {
        if name.contains('/') {
            Path::new(name).is_file()
        } else {
            self.tool(name)
        }
    }
    /// `xdg-settings` / `xdg-mime` on a live session. Fixtures may supply `defaults.json`.
    fn desktop_defaults(&self) -> Result<DesktopDefaults, String> {
        Ok(DesktopDefaults::default())
    }
    /// Which `hyprctl dispatch` spelling this host accepts.
    fn dispatch_probe(&self) -> Result<DispatchReport, String> {
        Ok(DispatchReport {
            dialect: Dialect::Classic,
            detail: "classic; hyprctl absent".into(),
        })
    }
}

pub struct LiveMachine;

impl Machine for LiveMachine {
    fn desktop_files(&self) -> Result<Vec<DesktopRecord>, String> {
        let mut out = Vec::new();
        let dirs = desktop_dirs();
        for (index, dir) in dirs.iter().enumerate() {
            append_desktop_dir(dir, index == 0, &mut out)?;
        }
        Ok(out)
    }

    fn omarchy_commands(&self) -> Result<Option<String>, String> {
        if !self.tool("omarchy") {
            return Ok(None);
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let output = Command::new("omarchy")
            .args(["commands", "--all", "--json"])
            .env_clear()
            .env("PATH", path)
            .output()
            .map_err(|err| format!("omarchy commands: {err}"))?;
        if !output.status.success() {
            return Err(format!("omarchy commands exited {}", output.status));
        }
        String::from_utf8(output.stdout).map(Some).map_err(|_| {
            "omarchy commands returned text that is not utf-8; inventory not written".into()
        })
    }

    fn tool(&self, name: &str) -> bool {
        tool_on_path(name)
    }

    fn hyprctl_workspaces(&self) -> Result<Option<String>, String> {
        optional_output(self.tool("hyprctl"), "hyprctl", &["workspaces", "-j"])
    }

    fn hyprctl_binds(&self) -> Result<Option<String>, String> {
        optional_output(self.tool("hyprctl"), "hyprctl", &["binds", "-j"])
    }

    fn playerctl_list(&self) -> Result<Option<String>, String> {
        optional_output(self.tool("playerctl"), "playerctl", &["-l"])
    }

    fn command_exists(&self, name: &str) -> bool {
        if name.contains('/') {
            Path::new(name).is_file()
        } else {
            tool_on_path(name)
        }
    }

    fn desktop_defaults(&self) -> Result<DesktopDefaults, String> {
        Ok(DesktopDefaults {
            browser: xdg_line("xdg-settings", &["get", "default-web-browser"]),
            terminal: live_terminal_token(),
        })
    }

    fn dispatch_probe(&self) -> Result<DispatchReport, String> {
        Ok(decide_dialect(&live_probe_signals()))
    }
}

fn live_terminal_token() -> Option<String> {
    if let Some(token) = command_token("omarchy-default-terminal", &[]) {
        return Some(token);
    }
    if let Some(token) = env_terminal() {
        return Some(token);
    }
    terminal_list_entry()
}

fn command_token(cmd: &str, args: &[&str]) -> Option<String> {
    if !tool_on_path(cmd) {
        return None;
    }
    let output = Command::new(cmd).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    first_token(&String::from_utf8(output.stdout).ok()?)
}

fn env_terminal() -> Option<String> {
    let value = std::env::var("TERMINAL").ok()?;
    if value.split_whitespace().next() == Some("xdg-terminal-exec") {
        return None;
    }
    first_token(&value)
}

fn terminal_list_entry() -> Option<String> {
    let mut paths = Vec::new();
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    if let Some(home) = config_home {
        paths.push(home.join("xdg-terminals.list"));
    }
    let dirs = std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".into());
    for dir in dirs.split(':') {
        if !dir.is_empty() {
            paths.push(PathBuf::from(dir).join("xdg-terminals.list"));
        }
    }
    if let Ok(read) = fs::read_dir("/usr/share/xdg-terminal-exec") {
        let mut lists: Vec<_> = read
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "list"))
            .collect();
        lists.sort();
        paths.extend(lists);
    }
    for path in paths {
        if let Ok(text) = fs::read_to_string(&path) {
            if let Some(token) = first_token(&text) {
                return Some(token);
            }
        }
    }
    None
}

fn first_token(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))?;
    let line = line.split(':').next()?.trim();
    let token = line.split_whitespace().next()?;
    let token = token.rsplit('/').next().unwrap_or(token);
    if token.is_empty() || token == "xdg-terminal-exec" {
        None
    } else {
        Some(token.to_string())
    }
}

fn live_probe_signals() -> ProbeSignals {
    if !tool_on_path("hyprctl") {
        return ProbeSignals {
            hyprctl: false,
            version_ok: false,
            version: String::new(),
            lua_config: false,
            config_provider: String::new(),
            noop_exit: None,
        };
    }
    let version_out = Command::new("hyprctl").args(["version", "-j"]).output();
    let version_ok = version_out
        .as_ref()
        .is_ok_and(|output| output.status.success());
    let version = version_out
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|text| version_string(&text))
        .unwrap_or_default();
    let info = Command::new("hyprctl")
        .arg("systeminfo")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_default();
    let noop = Command::new("hyprctl")
        .args(["dispatch", "hl.dsp.no_op()"])
        .output();
    let noop_exit = match noop {
        Ok(output) => Some(output.status.code().unwrap_or(1)),
        Err(_) => None,
    };
    ProbeSignals {
        hyprctl: true,
        version_ok,
        version,
        lua_config: lua_config_present(),
        config_provider: config_provider(&info),
        noop_exit,
    }
}

fn version_string(text: &str) -> Option<String> {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
        for key in ["version", "tag"] {
            if let Some(found) = value.get(key).and_then(|item| item.as_str()) {
                let found = found.trim().trim_start_matches('v');
                if !found.is_empty() {
                    return Some(cut_probe(found));
                }
            }
        }
    }
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    Some(cut_probe(line.trim()))
}

fn config_provider(text: &str) -> String {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(at) = lower.find("configprovider") else {
            continue;
        };
        let rest = line[at + "configprovider".len()..].trim();
        let rest = rest.trim_start_matches([':', '=', ' ']);
        let token = rest
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(',');
        if !token.is_empty() {
            return cut_probe(token);
        }
    }
    String::new()
}

fn lua_config_present() -> bool {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("hypr");
    if dir.join("hyprland.lua").is_file() {
        return true;
    }
    let Ok(read) = fs::read_dir(&dir) else {
        return false;
    };
    read.filter_map(|entry| entry.ok())
        .any(|entry| entry.path().extension().is_some_and(|ext| ext == "lua"))
}

fn cut_probe(text: &str) -> String {
    text.chars().take(40).collect()
}

fn xdg_line(cmd: &str, args: &[&str]) -> Option<String> {
    if !tool_on_path(cmd) {
        return None;
    }
    let output = Command::new(cmd).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    if text.is_empty() || text.contains([' ', '\n']) {
        return None;
    }
    Some(text.to_string())
}

fn optional_output(present: bool, cmd: &str, args: &[&str]) -> Result<Option<String>, String> {
    if !present {
        return Ok(None);
    }
    let output = Command::new(cmd)
        .args(args)
        .output()
        .map_err(|err| format!("{cmd}: {err}"))?;
    if !output.status.success() {
        return Err(format!("{cmd} exited {}", output.status));
    }
    String::from_utf8(output.stdout)
        .map(Some)
        .map_err(|_| format!("{cmd} returned text that is not utf-8; inventory not written"))
}

fn tool_on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(name).is_file())
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")));
    if let Some(home) = data_home {
        dirs.push(home.join("applications"));
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
    for entry in data_dirs.split(':') {
        if !entry.is_empty() {
            dirs.push(PathBuf::from(entry).join("applications"));
        }
    }
    dirs
}

fn append_desktop_dir(dir: &Path, user: bool, out: &mut Vec<DesktopRecord>) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).map_err(|err| err.to_string())? {
        let entry = entry.map_err(|err| err.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".desktop") {
            names.push(name);
        }
    }
    names.sort();
    for name in names {
        let text = fs::read_to_string(dir.join(&name)).map_err(|err| err.to_string())?;
        out.push(DesktopRecord {
            file_name: name,
            text,
            user,
        });
    }
    Ok(())
}

pub struct FixtureMachine {
    root: PathBuf,
    tools: Vec<String>,
}

impl FixtureMachine {
    pub fn open(root: impl Into<PathBuf>) -> Result<(Self, AcceptVet), String> {
        let root = root.into();
        let tools = read_lines(&root.join("tools.txt"))?;
        let module = fs::read(root.join("vet-module")).map_err(|err| err.to_string())?;
        let accept = load_accept_file(&root.join("vet-accept.json"))?;
        let machine = Self { root, tools };
        Ok((machine, AcceptVet::new(accept, &module)))
    }
}

impl Machine for FixtureMachine {
    fn desktop_files(&self) -> Result<Vec<DesktopRecord>, String> {
        let mut out = Vec::new();
        for (relative, user) in [
            ("applications", true),
            ("data-dirs/usr-local/share/applications", false),
            ("data-dirs/usr/share/applications", false),
        ] {
            append_desktop_dir(&self.root.join(relative), user, &mut out)?;
        }
        Ok(out)
    }

    fn omarchy_commands(&self) -> Result<Option<String>, String> {
        self.optional_text("omarchy", "commands.json")
    }

    fn tool(&self, name: &str) -> bool {
        self.tools.iter().any(|tool| tool == name)
    }

    fn hyprctl_workspaces(&self) -> Result<Option<String>, String> {
        self.optional_text("hyprctl", "workspaces.json")
    }

    fn hyprctl_binds(&self) -> Result<Option<String>, String> {
        self.optional_text("hyprctl", "binds.json")
    }

    fn playerctl_list(&self) -> Result<Option<String>, String> {
        self.optional_text("playerctl", "playerctl-list.txt")
    }

    fn dispatch_probe(&self) -> Result<DispatchReport, String> {
        let path = self.root.join("dispatch-dialect");
        if !path.is_file() {
            return Ok(DispatchReport {
                dialect: Dialect::Classic,
                detail: "classic; fixture".into(),
            });
        }
        let text = fs::read_to_string(&path).map_err(|err| err.to_string())?;
        match text.trim() {
            "lua" => Ok(DispatchReport {
                dialect: Dialect::Lua,
                detail: "lua; fixture".into(),
            }),
            "classic" | "" => Ok(DispatchReport {
                dialect: Dialect::Classic,
                detail: "classic; fixture".into(),
            }),
            other => Err(format!(
                "dispatch-dialect must be classic or lua, got {other}"
            )),
        }
    }

    fn desktop_defaults(&self) -> Result<DesktopDefaults, String> {
        let path = self.root.join("defaults.json");
        if !path.is_file() {
            return Ok(DesktopDefaults::default());
        }
        let text = fs::read_to_string(path).map_err(|err| err.to_string())?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|err| format!("defaults.json: {err}"))?;
        let field = |name: &str| {
            value
                .get(name)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        Ok(DesktopDefaults {
            browser: field("browser"),
            terminal: field("terminal"),
        })
    }
}

impl FixtureMachine {
    fn optional_text(&self, tool: &str, file: &str) -> Result<Option<String>, String> {
        if !self.tool(tool) {
            return Ok(None);
        }
        let path = self.root.join(file);
        fs::read_to_string(&path)
            .map(Some)
            .map_err(|err| format!("{}: {err}", path.display()))
    }
}

fn read_lines(path: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect())
}

pub fn default_inventory_path() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME").unwrap_or_else(|| ".".into());
            PathBuf::from(home).join(".local/share")
        });
    base.join("omarchy-voice-navigator/inventory.json")
}
