//! Desktop Entry parsing. Exec field codes listed in `docs/INVENTORY.md` are removed.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopAction {
    pub name: String,
    pub exec: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopFile {
    pub id: String,
    pub name: String,
    pub generic_name: String,
    pub keywords: Vec<String>,
    pub categories: Vec<String>,
    pub try_exec: String,
    pub exec: Vec<String>,
    pub hidden: bool,
    pub no_display: bool,
    pub is_application: bool,
    pub actions: Vec<DesktopAction>,
}

pub fn parse_desktop(file_name: &str, text: &str) -> DesktopFile {
    let mut section = String::new();
    let mut entry_type = String::new();
    let mut hidden = false;
    let mut no_display = false;
    let mut name = String::new();
    let mut generic_name = String::new();
    let mut keywords = String::new();
    let mut categories = String::new();
    let mut try_exec = String::new();
    let mut exec = String::new();
    let mut actions: Vec<DesktopAction> = Vec::new();
    let mut action_name = String::new();
    let mut action_exec = String::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if section.starts_with("Desktop Action ") {
                actions.push(DesktopAction {
                    name: action_name.clone(),
                    exec: parse_exec(&action_exec),
                });
            }
            section = line[1..line.len() - 1].to_string();
            action_name.clear();
            action_exec.clear();
            if let Some(rest) = section.strip_prefix("Desktop Action ") {
                action_name = rest.trim().to_string();
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = unescape_value(value.trim());
        if section == "Desktop Entry" {
            match key {
                "Type" => entry_type = value,
                "Hidden" => hidden = is_true(&value),
                "NoDisplay" => no_display = is_true(&value),
                "Name" if name.is_empty() => name = value,
                "GenericName" if generic_name.is_empty() => generic_name = value,
                "Keywords" if keywords.is_empty() => keywords = value,
                "Categories" if categories.is_empty() => categories = value,
                "TryExec" if try_exec.is_empty() => try_exec = value,
                "Exec" if exec.is_empty() => exec = value,
                _ => {}
            }
        } else if section.starts_with("Desktop Action ") {
            match key {
                "Name" => action_name = value,
                "Exec" => action_exec = value,
                _ => {}
            }
        }
    }
    if section.starts_with("Desktop Action ") {
        actions.push(DesktopAction {
            name: action_name,
            exec: parse_exec(&action_exec),
        });
    }

    let id = file_name
        .strip_suffix(".desktop")
        .unwrap_or(file_name)
        .to_string();
    DesktopFile {
        id,
        name,
        generic_name,
        keywords: split_list(&keywords),
        categories: split_list(&categories),
        try_exec,
        exec: parse_exec(&exec),
        hidden,
        no_display,
        is_application: entry_type == "Application",
        actions,
    }
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// Why a desktop file is not a voice-launchable app. `try_exec_ok` is false
/// when `TryExec` names a program that is not installed.
pub fn exclude_reason(file: &DesktopFile, try_exec_ok: bool) -> Option<&'static str> {
    if !file.is_application {
        return Some("not-application");
    }
    if file.hidden {
        return Some("hidden");
    }
    if file.no_display {
        return Some("nodisplay");
    }
    if !file.try_exec.is_empty() && !try_exec_ok {
        return Some("tryexec-missing");
    }
    if is_url_handler(file) {
        return Some("url-handler");
    }
    if is_helper(file) {
        return Some("helper");
    }
    if is_privileged(file) {
        return Some("privileged");
    }
    None
}

fn is_url_handler(file: &DesktopFile) -> bool {
    let id = file.id.to_ascii_lowercase();
    file.categories
        .iter()
        .any(|item| item.eq_ignore_ascii_case("URLHandler"))
        || id.ends_with("-url-handler")
        || id.contains("url-handler")
}

/// Stem left after a client or server suffix, when that suffix is its own word.
/// `footclient` and `foot-server` both yield `foot`. A bare `server` does not.
pub fn companion_base(file_name: &str) -> Option<String> {
    let stem = file_name
        .rsplit('/')
        .next()
        .unwrap_or(file_name)
        .trim_end_matches(".desktop")
        .to_ascii_lowercase();
    for suffix in [
        "-client", "-server", "_client", "_server", "client", "server",
    ] {
        if let Some(base) = stem.strip_suffix(suffix) {
            let base = base.trim_end_matches(['-', '_']);
            if !base.is_empty() {
                return Some(base.to_string());
            }
        }
    }
    None
}

fn is_helper(file: &DesktopFile) -> bool {
    let id = file.id.to_ascii_lowercase();
    id.starts_with("gcr-")
        || id.starts_with("fcitx5-")
        || id.contains("xsltfilter")
        || id.contains("startcenter")
}

fn is_privileged(file: &DesktopFile) -> bool {
    file.exec.iter().any(|token| {
        let token = token.to_ascii_lowercase();
        token == "sudo"
            || token == "pkexec"
            || token.ends_with("/sudo")
            || token.ends_with("/pkexec")
    })
}

fn is_true(value: &str) -> bool {
    value.eq_ignore_ascii_case("true")
}

fn unescape_value(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Split an Exec value and drop the field codes the inventory contract removes.
pub fn parse_exec(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for ch in exec.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            quoted = !quoted;
            continue;
        }
        if ch.is_whitespace() && !quoted {
            if !current.is_empty() {
                push_arg(&mut args, &current);
                current.clear();
            }
            continue;
        }
        current.push(ch);
    }
    if !current.is_empty() {
        push_arg(&mut args, &current);
    }
    args
}

fn push_arg(args: &mut Vec<String>, raw: &str) {
    let cleaned = strip_field_codes(raw);
    if !cleaned.is_empty() {
        args.push(cleaned);
    }
}

fn strip_field_codes(raw: &str) -> String {
    let codes = ["%%", "%f", "%F", "%u", "%U", "%i", "%c", "%k"];
    let mut text = raw.to_string();
    let mut changed = true;
    while changed {
        changed = false;
        for code in codes {
            if let Some(index) = text.find(code) {
                text.replace_range(index..index + code.len(), "");
                changed = true;
                break;
            }
        }
    }
    text
}

pub fn launch_token(file_id: &str) -> String {
    file_id
        .strip_suffix(".desktop")
        .unwrap_or(file_id)
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_drops_field_codes_and_keeps_quotes() {
        assert_eq!(parse_exec("firefox %u"), vec!["firefox".to_string()]);
        assert_eq!(
            parse_exec("foo \"bar baz\" %f"),
            vec!["foo".to_string(), "bar baz".to_string()]
        );
        assert_eq!(
            parse_exec("omarchy launch browser"),
            vec![
                "omarchy".to_string(),
                "launch".to_string(),
                "browser".to_string()
            ]
        );
        assert_eq!(parse_exec("%u"), Vec::<String>::new());
        assert_eq!(parse_exec("echo %%"), vec!["echo".to_string()]);
    }

    #[test]
    fn hidden_and_nodisplay_and_actions_are_read() {
        let text = "\
[Desktop Entry]
Type=Application
Name=Example Browser
Exec=example-browser %u
NoDisplay=true
Hidden=false

[Desktop Action New]
Name=New
Exec=%u
";
        let file = parse_desktop("example-browser.desktop", text);
        assert!(file.is_application);
        assert!(file.no_display);
        assert!(!file.hidden);
        assert_eq!(file.id, "example-browser");
        assert_eq!(file.exec, vec!["example-browser".to_string()]);
        assert_eq!(file.actions.len(), 1);
        assert!(file.actions[0].exec.is_empty());
        assert_eq!(launch_token(&file.id), "example-browser");
        assert_eq!(exclude_reason(&file, true), Some("nodisplay"));
    }

    #[test]
    fn exclusion_reasons_follow_the_desktop_fields() {
        let app = |text: &str| parse_desktop("sample.desktop", text);
        let shown = app("[Desktop Entry]\nType=Application\nName=Shown\nExec=shown\n");
        assert_eq!(exclude_reason(&shown, true), None);
        let link = app("[Desktop Entry]\nType=Link\nName=Link\nExec=link\n");
        assert_eq!(exclude_reason(&link, true), Some("not-application"));
        let hidden = app("[Desktop Entry]\nType=Application\nName=H\nHidden=true\nExec=h\n");
        assert_eq!(exclude_reason(&hidden, true), Some("hidden"));
        let handler = app(
            "[Desktop Entry]\nType=Application\nName=Handler\nExec=handler\nCategories=Network;URLHandler;\n",
        );
        assert_eq!(exclude_reason(&handler, true), Some("url-handler"));
        let helper = parse_desktop(
            "gcr-prompter.desktop",
            "[Desktop Entry]\nType=Application\nName=Prompter\nExec=gcr-prompter\n",
        );
        assert_eq!(exclude_reason(&helper, true), Some("helper"));
        assert_eq!(
            companion_base("footclient.desktop").as_deref(),
            Some("foot")
        );
        assert_eq!(
            companion_base("foot-server.desktop").as_deref(),
            Some("foot")
        );
        assert_eq!(
            companion_base("org.example.AppClient.desktop").as_deref(),
            Some("org.example.app")
        );
        assert_eq!(companion_base("foot.desktop"), None);
        assert_eq!(companion_base("server.desktop"), None);
        let sudo = app("[Desktop Entry]\nType=Application\nName=Root\nExec=pkexec settings\n");
        assert_eq!(exclude_reason(&sudo, true), Some("privileged"));
        let missing =
            app("[Desktop Entry]\nType=Application\nName=Gone\nTryExec=gone\nExec=gone\n");
        assert_eq!(exclude_reason(&missing, false), Some("tryexec-missing"));
        assert_eq!(exclude_reason(&missing, true), None);
        let office = app(
            "[Desktop Entry]\nType=Application\nName=LibreOffice Writer\nGenericName=Word Processor\nKeywords=writer;\nCategories=Office;\nExec=libreoffice --writer\n",
        );
        assert_eq!(office.generic_name, "Word Processor");
        assert_eq!(office.keywords, vec!["writer".to_string()]);
        assert_eq!(office.categories, vec!["Office".to_string()]);
        assert_eq!(exclude_reason(&office, true), None);
    }
}
