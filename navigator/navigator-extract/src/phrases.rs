//! Spoken phrases generated from inventory text.
//!
//! Nothing in here is a hand-written route. Callers store the items on the
//! action with `generated: true` so a later builder can replace them.

const STOP: &[&str] = &[
    "the",
    "a",
    "an",
    "to",
    "for",
    "and",
    "or",
    "of",
    "on",
    "in",
    "with",
    "by",
    "window",
    "focused",
    "active",
    "dispatch",
    "toggle",
    "workspace",
    "app",
    "application",
    "please",
    "hyprland",
    "from",
    "into",
    "this",
    "that",
];

const DIRECTION: &[&str] = &["left", "right", "up", "down"];

pub fn phrase_items(text: &str) -> Vec<String> {
    let words = content_words(text);
    if words.is_empty() {
        return Vec::new();
    }
    if words.len() == 1 {
        return nonempty(vec![clip(&words[0])]);
    }
    let full = clip(&words.join(" "));
    let directional = words.iter().any(|word| DIRECTION.contains(&word.as_str()));
    if words.len() == 2 && directional {
        return nonempty(vec![full]);
    }
    if words.len() == 2 {
        let mut items = vec![full, clip(&words[0]), clip(&words[1])];
        items.sort();
        items.dedup();
        return nonempty(items);
    }
    nonempty(vec![full])
}

/// One phrase that requires every content word, without the single-word pieces
/// a long generic name would steal (`text editor` must not also match `editor`).
pub fn phrase_whole(text: &str) -> Option<String> {
    let words = content_words(text);
    if words.is_empty() {
        return None;
    }
    let full = clip(&words.join(" "));
    if full.is_empty() {
        None
    } else {
        Some(full)
    }
}

pub fn content_words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty() && !STOP.contains(word))
        .map(str::to_string)
        .collect()
}

fn clip(text: &str) -> String {
    text.chars().take(40).collect()
}

fn nonempty(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .filter(|item| !item.is_empty())
        .take(12)
        .collect()
}

/// Freedesktop `Categories` to the apps sub-taxonomy. First match wins.
/// An entry with no recognized category lands in `tools`.
pub fn app_category(categories: &[String]) -> &'static str {
    let has = |name: &str| {
        categories
            .iter()
            .any(|item| item.eq_ignore_ascii_case(name))
    };
    if has("Game") {
        return "games";
    }
    if has("AudioVideo") || has("Video") || has("Audio") || has("Player") {
        return "watch";
    }
    if has("Graphics") || has("Photography") {
        return "graphics";
    }
    if has("Office") {
        return "office";
    }
    if has("Development") || has("TerminalEmulator") {
        return "dev";
    }
    if has("WebBrowser") || has("InstantMessaging") || has("Chat") || has("Network") {
        return "chat";
    }
    "tools"
}

/// The spoken role a category implies, when the desktop file says so.
pub fn role_name(categories: &[String]) -> Option<&'static str> {
    let has = |name: &str| {
        categories
            .iter()
            .any(|item| item.eq_ignore_ascii_case(name))
    };
    if has("WebBrowser") {
        return Some("browser");
    }
    if has("TerminalEmulator") {
        return Some("terminal");
    }
    if has("FileManager") {
        return Some("files");
    }
    if has("TextEditor") {
        return Some("text editor");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directional_summaries_stay_bigrams() {
        assert_eq!(phrase_items("Focus left"), vec!["focus left".to_string()]);
        assert_eq!(phrase_items("Move right"), vec!["move right".to_string()]);
    }

    #[test]
    fn window_summaries_keep_the_verb() {
        assert_eq!(phrase_items("Close the window"), vec!["close".to_string()]);
        assert_eq!(
            phrase_items("Fullscreen the window"),
            vec!["fullscreen".to_string()]
        );
        assert_eq!(phrase_items("Float the window"), vec!["float".to_string()]);
        assert_eq!(phrase_items("Move to workspace"), vec!["move".to_string()]);
        assert_eq!(phrase_items("Send to workspace"), vec!["send".to_string()]);
        assert_eq!(
            phrase_items("Switch to a window"),
            vec!["switch".to_string()]
        );
        assert_eq!(phrase_items("Focus a window"), vec!["focus".to_string()]);
    }

    #[test]
    fn app_names_keep_both_words() {
        let mut items = phrase_items("LibreOffice Writer");
        items.sort();
        assert_eq!(
            items,
            vec![
                "libreoffice".to_string(),
                "libreoffice writer".to_string(),
                "writer".to_string()
            ]
        );
        assert_eq!(phrase_whole("Text Editor").as_deref(), Some("text editor"));
    }

    #[test]
    fn categories_map_without_app_names() {
        assert_eq!(
            app_category(&["AudioVideo".into(), "Player".into()]),
            "watch"
        );
        assert_eq!(
            app_category(&["Network".into(), "WebBrowser".into()]),
            "chat"
        );
        assert_eq!(app_category(&["Office".into()]), "office");
        assert_eq!(app_category(&["Graphics".into()]), "graphics");
        assert_eq!(
            app_category(&["System".into(), "TerminalEmulator".into()]),
            "dev"
        );
        assert_eq!(app_category(&["Game".into()]), "games");
        assert_eq!(app_category(&["Utility".into()]), "tools");
        assert_eq!(app_category(&[]), "tools");
        assert_eq!(role_name(&["WebBrowser".into()]), Some("browser"));
        assert_eq!(role_name(&["FileManager".into()]), Some("files"));
        assert_eq!(role_name(&["TextEditor".into()]), Some("text editor"));
        assert_eq!(role_name(&["Office".into()]), None);
    }
}
