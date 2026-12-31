//! Fixed group table, score catalog, confirm phrases, and the keyword table.

use crate::model::{cut_chars, first_words, Group, JsonNum, ScoreSlot};

pub fn groups() -> Vec<Group> {
    let mut groups = vec![
        group("applications", "applications", "Open an application"),
        group("window", "window", "Focus or close an open window"),
        group("workspace", "workspace", "Switch workspace"),
        group("volume", "volume", "Change the volume"),
        group("playback", "playback", "Control playback"),
        group("display", "display", "Change the display"),
        group("network", "network", "Change the network"),
        group("session", "session", "Lock or leave the session"),
    ];
    groups.sort_by(|left, right| left.id.cmp(&right.id));
    groups
}

fn group(id: &str, topic: &str, blurb: &str) -> Group {
    Group {
        id: id.to_string(),
        topic: topic.to_string(),
        blurb: blurb.to_string(),
    }
}

pub fn score_slots() -> Vec<ScoreSlot> {
    let mut slots = vec![
        slot(
            "seek_forward",
            "seek",
            "seconds",
            &[
                "a little",
                "a bit",
                "a while",
                "a long way",
                "a very long way",
            ],
            &[10.0, 30.0, 60.0, 180.0, 600.0],
            "seconds_plus",
            "duration",
            1.0,
            36000.0,
            Some(10.0),
            true,
        ),
        slot(
            "seek_back",
            "seek",
            "seconds",
            &[
                "a little",
                "a bit",
                "a while",
                "a long way",
                "a very long way",
            ],
            &[10.0, 30.0, 60.0, 180.0, 600.0],
            "seconds_minus",
            "duration",
            1.0,
            36000.0,
            Some(10.0),
            true,
        ),
        slot(
            "seek_absolute",
            "seek",
            "fraction of the track",
            &[
                "the start",
                "a little in",
                "about a third",
                "halfway",
                "about two thirds",
                "near the end",
            ],
            &[0.0, 0.10, 0.33, 0.50, 0.67, 0.90],
            "fraction_of_duration",
            "position",
            0.0,
            86400.0,
            None,
            true,
        ),
        slot(
            "volume_absolute",
            "volume",
            "percent",
            &["quiet", "medium", "loud", "full"],
            &[15.0, 40.0, 70.0, 100.0],
            "percent",
            "percent",
            0.0,
            100.0,
            None,
            true,
        ),
        slot(
            "volume_nudge_up",
            "volume",
            "percent",
            &["a little", "some", "a lot", "much louder"],
            &[5.0, 10.0, 20.0, 50.0],
            "signed_plus",
            "percent",
            1.0,
            100.0,
            Some(5.0),
            true,
        ),
        slot(
            "volume_nudge_down",
            "volume",
            "percent",
            &["a little", "some", "a lot", "much quieter"],
            &[5.0, 10.0, 20.0, 50.0],
            "signed_minus",
            "percent",
            1.0,
            100.0,
            Some(5.0),
            true,
        ),
        slot(
            "player_volume_nudge_up",
            "volume",
            "fraction of full",
            &["a little", "some", "a lot", "much louder"],
            &[0.05, 0.10, 0.20, 0.40],
            "player_volume_plus",
            "unit_interval",
            0.01,
            1.0,
            Some(0.05),
            true,
        ),
        slot(
            "brightness_absolute",
            "brightness",
            "percent",
            &["dark", "dim", "medium", "bright"],
            &[15.0, 40.0, 70.0, 100.0],
            "percent",
            "percent",
            0.0,
            100.0,
            None,
            true,
        ),
        slot(
            "brightness_nudge_up",
            "brightness",
            "percent",
            &["a little", "some", "a lot", "much brighter"],
            &[5.0, 10.0, 20.0, 40.0],
            "brightness_plus",
            "percent",
            1.0,
            100.0,
            Some(5.0),
            true,
        ),
        slot(
            "brightness_nudge_down",
            "brightness",
            "percent",
            &["a little", "some", "a lot", "much dimmer"],
            &[5.0, 10.0, 20.0, 40.0],
            "brightness_minus",
            "percent",
            1.0,
            100.0,
            Some(5.0),
            true,
        ),
        slot(
            "playback_speed",
            "speed",
            "multiplier",
            &[
                "much slower",
                "a bit slower",
                "normal",
                "a bit faster",
                "fast",
                "much faster",
            ],
            &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0],
            "one_decimal",
            "multiplier",
            0.5,
            2.0,
            None,
            false,
        ),
    ];
    slots.sort_by(|left, right| left.name.cmp(&right.name));
    slots
}

#[allow(clippy::too_many_arguments)]
fn slot(
    name: &str,
    topic: &str,
    unit: &str,
    levels: &[&str],
    buckets: &[f64],
    format: &str,
    explicit: &str,
    min: f64,
    max: f64,
    default: Option<f64>,
    runnable: bool,
) -> ScoreSlot {
    ScoreSlot {
        name: name.to_string(),
        topic: topic.to_string(),
        unit: unit.to_string(),
        levels: levels.iter().map(|level| (*level).to_string()).collect(),
        buckets: buckets.iter().copied().map(JsonNum).collect(),
        format: format.to_string(),
        explicit: explicit.to_string(),
        min: JsonNum(min),
        max: JsonNum(max),
        default: default.map(JsonNum),
        runnable,
    }
}

pub fn sample_token(score: &str) -> &'static str {
    match score {
        "seek_forward" => "10+",
        "seek_back" => "10-",
        "seek_absolute" => "10",
        "volume_absolute" | "brightness_absolute" => "40%",
        "volume_nudge_up" => "+5",
        "volume_nudge_down" => "-5",
        "brightness_nudge_up" => "5%+",
        "brightness_nudge_down" => "5%-",
        "player_volume_nudge_up" => "0.05+",
        _ => "10",
    }
}

pub fn sample_argv(argv: &[String], score: Option<&str>) -> Vec<String> {
    argv.iter()
        .map(|item| {
            if item.contains("{seconds}") || item.contains("{level}") {
                sample_token(score.unwrap_or("seek_forward")).to_string()
            } else if item.contains("{window}") || item.contains("{player}") {
                "App".to_string()
            } else {
                item.clone()
            }
        })
        .collect()
}

/// Route-prefix and whole-token map. First match wins.
///
/// Tokens are whole argv words and whole summary words. A substring such as
/// `play` inside `display` does not match. Display and session prefixes are
/// checked before `audio` / `volume`, so a screen recording that mentions
/// audio stays on display, and lock stays on session.
pub fn keyword_group(argv: &[String], summary: &str) -> Option<&'static str> {
    let tokens = words(&argv.join(" "));
    let summary_words = words(summary);
    if launch_route(&tokens) || tokens.first().map(String::as_str) == Some("gtk-launch") {
        return Some("applications");
    }
    if has_token(&tokens, &["lock", "systemctl", "loginctl"]) {
        return Some("session");
    }
    if window_dispatch(argv) {
        return Some("window");
    }
    if display_route(&tokens, &summary_words) {
        return Some("display");
    }
    if tokens.first().map(String::as_str) == Some("playerctl")
        || has_token(&tokens, &["wtype", "ydotool", "dotool"])
        || tokens.iter().any(|token| token.starts_with("xf86"))
    {
        return Some("playback");
    }
    if tokens.first().map(String::as_str) == Some("wpctl")
        || tokens.first().map(String::as_str) == Some("pactl")
        || has_token(&tokens, &["volume", "audio"])
    {
        return Some("volume");
    }
    if has_token(
        &tokens,
        &["play", "pause", "play-pause", "seek", "position"],
    ) || has_token(
        &summary_words,
        &["play", "pause", "play-pause", "seek", "position"],
    ) {
        return Some("playback");
    }
    if has_token(&tokens, &["workspace"]) {
        return Some("workspace");
    }
    if has_token(&tokens, &["omarchy-window", "focuswindow", "killactive"]) {
        return Some("window");
    }
    if has_token(&tokens, &["nmcli", "bluetooth", "bluetoothctl"]) {
        return Some("network");
    }
    None
}

fn words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-')
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

fn has_token(tokens: &[String], keys: &[&str]) -> bool {
    tokens.iter().any(|token| keys.contains(&token.as_str()))
}

fn window_dispatch(argv: &[String]) -> bool {
    matches!(
        crate::dispatch::dispatch_verb(argv).as_deref(),
        Some(
            "fullscreen"
                | "togglefloating"
                | "movefocus"
                | "movewindow"
                | "movetoworkspace"
                | "movetoworkspacesilent"
                | "focuswindow"
                | "closewindow"
                | "killactive"
        )
    )
}

fn launch_route(tokens: &[String]) -> bool {
    tokens.first().map(String::as_str) == Some("omarchy")
        && tokens.get(1).map(String::as_str) == Some("launch")
}

fn display_route(tokens: &[String], summary: &[String]) -> bool {
    const KEYS: &[&str] = &[
        "screenrecord",
        "screen-record",
        "screenshot",
        "text-size",
        "textsize",
        "font-size",
        "fontsize",
        "font",
        "brightness",
        "brightnessctl",
        "zoom",
        "fullscreen",
        "dpms",
        "capture",
    ];
    if has_token(tokens, KEYS) || has_token(summary, KEYS) {
        return true;
    }
    phrase(summary, &["text", "size"])
        || phrase(summary, &["font", "size"])
        || phrase(summary, &["screen", "recording"])
}

fn phrase(words: &[String], needle: &[&str]) -> bool {
    words.windows(needle.len()).any(|window| {
        window
            .iter()
            .zip(needle.iter())
            .all(|(word, expected)| word == expected)
    })
}

pub fn confirm_for(argv: &[String], score: Option<&str>, summary: &str) -> String {
    if let Some(phrase) = confirm_phrase(argv, score) {
        return cut_chars(&phrase, 40);
    }
    first_words(summary, 4, 40)
}

fn confirm_phrase(argv: &[String], score: Option<&str>) -> Option<String> {
    if ends_with(argv, &["audio", "output", "volume", "raise"]) {
        return Some("Volume up".to_string());
    }
    if ends_with(argv, &["audio", "output", "volume", "lower"]) {
        return Some("Volume down".to_string());
    }
    if ends_with(argv, &["audio", "output", "volume", "mute-toggle"]) {
        return Some("Mute toggled".to_string());
    }
    if ends_with(argv, &["audio", "output", "volume", "{level}"]) {
        return match score {
            Some("volume_absolute") => Some("Volume set".to_string()),
            Some("volume_nudge_up") => Some("Volume up".to_string()),
            Some("volume_nudge_down") => Some("Volume down".to_string()),
            _ => None,
        };
    }
    if let Some(token) = position_token(argv) {
        return if token.ends_with('+') || token == "{seconds}+" {
            Some("Skipped ahead".to_string())
        } else if token.ends_with('-') || token == "{seconds}-" {
            Some("Rewound".to_string())
        } else {
            Some("Position set".to_string())
        };
    }
    if argv.first().map(String::as_str) == Some("playerctl") {
        if let Some(verb) = argv.last().map(String::as_str) {
            if matches!(
                verb,
                "play" | "pause" | "play-pause" | "next" | "previous" | "stop"
            ) {
                return Some("Playback".to_string());
            }
        }
    }
    if argv.first().map(String::as_str) == Some("brightnessctl")
        && argv.get(1).map(String::as_str) == Some("set")
        && argv.last().map(String::as_str) == Some("{level}")
    {
        return Some("Brightness set".to_string());
    }
    if ends_with(argv, &["system", "lock"]) {
        return Some("Locking".to_string());
    }
    if let Some(token) = crate::dispatch::workspace_token(argv) {
        return Some(format!("Workspace {token}"));
    }
    if argv.first().map(String::as_str) == Some("omarchy-window")
        && argv.get(1).map(String::as_str) == Some("focus")
    {
        return Some("Focusing window".to_string());
    }
    if argv.first().map(String::as_str) == Some("omarchy-window")
        && argv.get(1).map(String::as_str) == Some("close")
    {
        return Some("Closing window".to_string());
    }
    None
}

fn position_token(argv: &[String]) -> Option<&str> {
    if argv.first().map(String::as_str) != Some("playerctl") {
        return None;
    }
    let len = argv.len();
    if len >= 2 && argv.get(len - 2).map(String::as_str) == Some("position") {
        return argv.last().map(String::as_str);
    }
    None
}

fn ends_with(argv: &[String], tail: &[&str]) -> bool {
    if argv.len() < tail.len() {
        return false;
    }
    argv[argv.len() - tail.len()..]
        .iter()
        .zip(tail.iter())
        .all(|(item, expected)| item == expected)
}

pub fn token_ok(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(ch) if ch.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

pub fn summary_text(text: &str, fallback: &str) -> String {
    let trimmed = text.trim();
    let chosen = if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    };
    let cut = cut_chars(chosen, 120);
    if cut.is_empty() {
        "Command".to_string()
    } else {
        cut
    }
}

pub const DISPATCHERS: &[&str] = &[
    "workspace",
    "killactive",
    "fullscreen",
    "togglefloating",
    "focuswindow",
    "movetoworkspace",
    "movetoworkspacesilent",
    "movefocus",
    "cyclenext",
    "togglesplit",
    "pin",
    "centerwindow",
    "focusmonitor",
    "dpms",
];

/// The one zoom argv offered to vet. It is not parsed from hyprctl help.
pub fn zoom_argv() -> Vec<String> {
    vec![
        "hyprctl".to_string(),
        "keyword".to_string(),
        "cursor:zoom_factor".to_string(),
        "1".to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyword_table_is_first_match() {
        let argv = vec!["hyprctl".into(), "dispatch".into(), "fullscreen".into()];
        assert_eq!(keyword_group(&argv, "Toggle fullscreen"), Some("window"));
        let pin = vec!["hyprctl".into(), "dispatch".into(), "pin".into()];
        assert_eq!(keyword_group(&pin, "Pin"), None);
        let lua_full = vec![
            "hyprctl".into(),
            "dispatch".into(),
            "hl.dsp.window.fullscreen()".into(),
        ];
        assert_eq!(
            keyword_group(&lua_full, "Fullscreen the window"),
            Some("window")
        );
        let lua_ws = vec![
            "hyprctl".into(),
            "dispatch".into(),
            "hl.dsp.focus({ workspace = \"2\" })".into(),
        ];
        assert_eq!(
            keyword_group(&lua_ws, "Switch to workspace 2"),
            Some("workspace")
        );
        assert_eq!(confirm_for(&lua_ws, None, "ignored"), "Workspace 2");
        let lock = vec!["omarchy".into(), "lock".into()];
        assert_eq!(keyword_group(&lock, "Lock the display"), Some("session"));
        let text = vec!["omarchy".into(), "font".into(), "text-size".into()];
        assert_eq!(keyword_group(&text, "Change text size"), Some("display"));
        let record = vec!["omarchy".into(), "screenrecord".into()];
        assert_eq!(
            keyword_group(&record, "Record the screen and system audio"),
            Some("display")
        );
        let play_inside_display = vec!["omarchy".into(), "display".into()];
        assert_eq!(
            keyword_group(&play_inside_display, "Show the display"),
            None
        );
        let volume = vec![
            "omarchy".into(),
            "audio".into(),
            "output".into(),
            "volume".into(),
            "raise".into(),
        ];
        assert_eq!(
            keyword_group(&volume, "Raise the output volume"),
            Some("volume")
        );
    }

    #[test]
    fn confirm_table_covers_the_worked_argv() {
        let raise = vec![
            "omarchy".into(),
            "audio".into(),
            "output".into(),
            "volume".into(),
            "raise".into(),
        ];
        assert_eq!(confirm_for(&raise, None, "ignored"), "Volume up");
        let seek = vec!["playerctl".into(), "position".into(), "{seconds}+".into()];
        assert_eq!(
            confirm_for(&seek, Some("seek_forward"), "ignored"),
            "Skipped ahead"
        );
        assert_eq!(
            confirm_for(
                &["omarchy-window".into(), "focus".into(), "{window}".into()],
                None,
                "ignored"
            ),
            "Focusing window"
        );
    }
}
