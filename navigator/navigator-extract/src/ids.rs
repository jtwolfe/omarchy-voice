//! Action ids and choice labels. See `docs/INVENTORY.md` "Action ids".

use crate::model::{canonical_argv, sha256_prefix};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdError;

pub fn pieces_of(item: &str) -> Result<Vec<String>, IdError> {
    let (body, sign) = if let Some(stripped) = item.strip_suffix('+') {
        (stripped, Some("plus"))
    } else if let Some(stripped) = item.strip_suffix('-') {
        (stripped, Some("minus"))
    } else {
        (item, None)
    };
    let mut piece = String::new();
    for ch in body.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            piece.push(ch);
        }
    }
    if piece.is_empty() && sign.is_none() {
        return Err(IdError);
    }
    let mut parts = Vec::new();
    if !piece.is_empty() {
        parts.push(piece);
    }
    if let Some(sign) = sign {
        parts.push(sign.to_string());
    }
    Ok(parts)
}

pub fn action_id(group: &str, argv: &[String], score: Option<&str>) -> Result<String, IdError> {
    let mut pieces = Vec::new();
    pieces.push(group.to_string());
    for item in argv {
        pieces.extend(pieces_of(item)?);
    }
    if let Some(score) = score {
        pieces.push(score.replace('_', "-"));
    }
    let full = pieces.join(".");
    Ok(shorten_id(&full))
}

fn shorten_id(full: &str) -> String {
    if full.chars().count() <= 64 {
        return full.to_string();
    }
    let prefix: String = full.chars().take(55).collect();
    let hex = sha256_prefix(full.as_bytes(), 8);
    format!("{prefix}-{hex}")
}

/// When two different argv arrays still share an id, append the argv hash.
pub fn disambiguate(id: &str, argv: &[String]) -> String {
    let hex = sha256_prefix(canonical_argv(argv).as_bytes(), 8);
    let suffix = format!("-{hex}");
    let room = 64usize.saturating_sub(suffix.len());
    let head: String = id.chars().take(room).collect();
    format!("{head}{suffix}")
}

pub fn label_for(argv: &[String], score: Option<&str>) -> String {
    if let Some(token) = crate::dispatch::workspace_token(argv) {
        return sanitize_label(&token);
    }
    if let Some(verb) = crate::dispatch::dispatch_verb(argv) {
        return sanitize_label(&verb);
    }
    if let Some(score) = score {
        let named = match score {
            "seek_forward" => "seek-forward",
            "seek_back" => "seek-back",
            "seek_absolute" => "jump",
            "volume_absolute" | "brightness_absolute" => "set",
            "volume_nudge_up" | "brightness_nudge_up" | "player_volume_nudge_up" => "nudge-up",
            "volume_nudge_down" | "brightness_nudge_down" => "nudge-down",
            other => other,
        };
        return sanitize_label(named);
    }
    if argv.len() >= 3 && argv[0] == "omarchy" && argv[1] == "launch" {
        return sanitize_label(&argv[2]);
    }
    if argv.len() >= 2 && argv[0] == "omarchy-window" {
        return sanitize_label(&argv[1]);
    }
    if argv.first().map(String::as_str) == Some("playerctl") {
        if let Some(verb) = playerctl_verb(argv) {
            return sanitize_label(verb);
        }
    }
    if argv.last().map(String::as_str) == Some("raise") {
        return "raise".to_string();
    }
    if argv.last().map(String::as_str) == Some("lower") {
        return "lower".to_string();
    }
    if argv.last().map(String::as_str) == Some("mute-toggle") {
        return "mute".to_string();
    }
    if argv.first().map(String::as_str) == Some("brightnessctl") {
        if let Some(last) = argv.last() {
            let parts = pieces_of(last).unwrap_or_default();
            if !parts.is_empty() {
                return sanitize_label(&parts.join("-"));
            }
        }
    }
    sanitize_label(argv.last().map(String::as_str).unwrap_or("item"))
}

fn playerctl_verb(argv: &[String]) -> Option<&str> {
    let mut index = 1;
    if argv.get(1).map(String::as_str) == Some("-p") {
        index = 3;
    }
    argv.get(index)
        .map(String::as_str)
        .filter(|verb| !verb.starts_with('{') && *verb != "position" && *verb != "volume")
}

pub fn sanitize_label(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            out.push(ch);
        }
    }
    let out = out.trim_matches('-').to_string();
    let out = if out.is_empty() {
        "item".to_string()
    } else {
        out
    };
    let mut chars = out.chars();
    let Some(first) = chars.next() else {
        return "item".to_string();
    };
    if !first.is_ascii_alphanumeric() {
        return "item".to_string();
    }
    let mut label = String::new();
    label.push(first);
    for ch in chars.take(31) {
        label.push(ch);
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_forward_id_matches_the_contract_example() {
        let argv = vec![
            "playerctl".to_string(),
            "position".to_string(),
            "{seconds}+".to_string(),
        ];
        let id = action_id("playback", &argv, Some("seek_forward")).unwrap();
        assert_eq!(id, "playback.playerctl.position.seconds.plus.seek-forward");
        assert_eq!(label_for(&argv, Some("seek_forward")), "seek-forward");
    }

    #[test]
    fn volume_window_and_launch_ids() {
        let volume = vec![
            "omarchy".into(),
            "audio".into(),
            "output".into(),
            "volume".into(),
            "{level}".into(),
        ];
        assert_eq!(
            action_id("volume", &volume, Some("volume_absolute")).unwrap(),
            "volume.omarchy.audio.output.volume.level.volume-absolute"
        );
        assert_eq!(label_for(&volume, Some("volume_absolute")), "set");

        let focus = vec!["omarchy-window".into(), "focus".into(), "{window}".into()];
        assert_eq!(
            action_id("window", &focus, None).unwrap(),
            "window.omarchywindow.focus.window"
        );
        assert_eq!(label_for(&focus, None), "focus");

        let launch = vec!["omarchy".into(), "launch".into(), "browser".into()];
        assert_eq!(
            action_id("applications", &launch, None).unwrap(),
            "applications.omarchy.launch.browser"
        );
        assert_eq!(label_for(&launch, None), "browser");
    }

    #[test]
    fn a_long_id_keeps_a_55_character_head_and_eight_hex_digits() {
        let long = "a".repeat(80);
        let short = shorten_id(&long);
        assert_eq!(short.chars().count(), 64);
        assert!(short.starts_with(&"a".repeat(55)));
        assert_eq!(short.chars().nth(55), Some('-'));
    }

    #[test]
    fn an_empty_piece_is_an_error() {
        assert!(pieces_of("@@@").is_err());
        assert!(pieces_of("+").is_ok());
    }

    #[test]
    fn colliding_ids_gain_an_argv_hash_inside_64_characters() {
        let argv = vec!["omarchy".into(), "launch".into(), "browser".into()];
        let id = disambiguate(&"a".repeat(64), &argv);
        assert_eq!(id.chars().count(), 64);
        assert!(id.contains('-'));
        let other = disambiguate(&"a".repeat(64), &["other".into()]);
        assert_ne!(id, other);
    }
}
