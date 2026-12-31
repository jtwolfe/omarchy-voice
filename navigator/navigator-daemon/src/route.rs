//! Deterministic routes for phrases whose words name one inventory action.
//! Laya is only asked when this returns nothing.
//!
//! The seed idioms (volume, brightness, playback, lock) are an optional
//! overlay. The daemon leaves them off unless `--seed` is passed. The same
//! phrases live in `data/seed-phrases.json` with provenance `user`, and they
//! win over a generated phrase for the same wording. New phrases are not
//! added here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use navigator_extract::Action;

static SKIP_USER_SEED: AtomicBool = AtomicBool::new(false);
static WORD_LIST: Mutex<Vec<navigator_graph::Word>> = Mutex::new(Vec::new());

/// The daemon turns this on unless `--seed` is passed. Unit tests leave it
/// off so the overlay can be checked directly.
pub fn set_skip_user_seed(skip: bool) {
    SKIP_USER_SEED.store(skip, Ordering::Relaxed);
}

/// Phrases Laya accepted, or paraphrases generated from the inventory.
/// Empty unless the daemon was given a word list. The user seed still wins
/// when it is enabled.
pub fn set_word_list(words: Vec<navigator_graph::Word>) {
    if let Ok(mut guard) = WORD_LIST.lock() {
        *guard = words;
    }
}

pub fn refusal(transcript: &str, actions: &[Action]) -> Option<&'static str> {
    if unsupported_absolute(transcript, actions) {
        return Some("unsupported");
    }
    if unknown_focus(transcript, actions) || unknown_open(transcript, actions) {
        return Some("abstain");
    }
    None
}

fn unknown_focus(transcript: &str, actions: &[Action]) -> bool {
    let text = transcript.to_ascii_lowercase();
    let words = words(&text);
    if !words.iter().any(|word| *word == "focus") {
        return false;
    }
    !actions.iter().any(|action| {
        action.label == "focus"
            || action
                .argv_view()
                .iter()
                .any(|part| part == "focus" || part.contains("{window}"))
    })
}

fn unknown_open(transcript: &str, actions: &[Action]) -> bool {
    let text = transcript.to_ascii_lowercase();
    let words = words(&text);
    if !words
        .iter()
        .any(|word| matches!(*word, "open" | "launch" | "start"))
    {
        return false;
    }
    let generic = [
        "open",
        "launch",
        "start",
        "the",
        "a",
        "an",
        "app",
        "application",
        "please",
        "my",
    ];
    let content: Vec<_> = words
        .iter()
        .copied()
        .filter(|word| word.len() >= 3 && !generic.contains(word))
        .collect();
    if content.is_empty() {
        return false;
    }
    let known = actions.iter().any(|action| {
        content.iter().any(|word| {
            *word == action.label.as_str()
                || action.label.split('-').any(|part| part == *word)
                || phrase_words(action).any(|part| part == *word)
        })
    });
    !known
}

pub fn unsupported_absolute(transcript: &str, actions: &[Action]) -> bool {
    wants_absolute(transcript)
        && !actions
            .iter()
            .any(|action| action.score.as_deref() == Some("seek_absolute"))
}

pub fn prefer<'a>(transcript: &str, actions: &'a [Action]) -> Option<&'a Action> {
    let text = transcript.to_ascii_lowercase();
    let words = words(&text);
    if !SKIP_USER_SEED.load(Ordering::Relaxed) {
        if let Some(action) = seed_idiom(&text, &words, actions) {
            return Some(action);
        }
    }
    if temporary_pause(&words) {
        if let Some(action) = pause_leaf(&words, actions) {
            return Some(action);
        }
    }
    // Brightness and playback are properties of the inventory, not of the
    // optional seed overlay. With the seed off they still have to be decided
    // here, or the graph guesses a neighbouring key.
    if is_brighter(&words) && !is_dimmer(&words) {
        if let Some(action) = find_score(actions, "brightness_nudge_up") {
            return Some(action);
        }
    }
    if is_dimmer(&words) && !is_brighter(&words) {
        if let Some(action) = find_score(actions, "brightness_nudge_down") {
            return Some(action);
        }
    }
    if volume_noun(&words) {
        if let Some(action) = volume_action(&text, &words, actions) {
            return Some(action);
        }
    }
    // Bare "mute" stays unbound. A microphone word is what selects input mute.
    if words
        .iter()
        .any(|word| *word == "mute" || *word == "unmute")
    {
        if let Some(action) = volume_action(&text, &words, actions) {
            return Some(action);
        }
    }
    // Moving a window onto a workspace is not switching to that workspace.
    // It has to beat a learned "workspace N" phrase.
    if workspace_number(&words).is_some() {
        if let Some(action) = window_move(&words, actions) {
            return Some(action);
        }
    }
    if let Some(action) = learned(transcript, actions) {
        if usable_learned(transcript, &words, action, actions) {
            return Some(action);
        }
    }
    if let Some(number) = workspace_number(&words) {
        if generated_move(&words, actions).is_none() {
            let mut hits: Vec<_> = actions
                .iter()
                .filter(|action| workspace_id(action) == Some(number))
                .collect();
            if !hits.is_empty() {
                hits.sort_by(|left, right| {
                    let rank = |action: &Action| {
                        let token = navigator_extract::workspace_token(action.argv_view())
                            .unwrap_or_default();
                        (token != number.to_string(), action.id.clone())
                    };
                    rank(left).cmp(&rank(right))
                });
                return Some(hits[0]);
            }
        }
    }
    if words.iter().any(|word| *word == "lock") {
        let hits: Vec<_> = actions
            .iter()
            .filter(|action| action.label == "lock")
            .collect();
        if hits.len() == 1 {
            return Some(hits[0]);
        }
    }
    if let Some(action) = absolute_volume(&text, &words, actions) {
        return Some(action);
    }
    // Playback verbs are decided before a direction word can be read as a seek,
    // and before a one-word inventory label such as "toggle" can claim them.
    if words.iter().any(|word| *word == "netflix") {
        if let Some(action) = netflix_action(&words, actions) {
            return Some(action);
        }
    }
    if let Some(action) = media_action(&words, actions) {
        return Some(action);
    }
    if let Some(action) = seek_action(&text, &words, actions) {
        return Some(action);
    }
    if let Some(action) = generated_match(&words, actions, "window") {
        return Some(action);
    }
    if !controls_without_launch(&words) {
        if let Some(action) = generated_match(&words, actions, "applications") {
            return Some(action);
        }
    }
    entity_action(&words, actions)
}

fn seed_idiom<'a>(text: &str, words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    if words.iter().any(|word| *word == "netflix") {
        if let Some(action) = netflix_action(words, actions) {
            return Some(action);
        }
    }
    if is_brighter(words) && !is_dimmer(words) {
        if let Some(action) = find_score(actions, "brightness_nudge_up") {
            return Some(action);
        }
    }
    if is_dimmer(words) && !is_brighter(words) {
        if let Some(action) = find_score(actions, "brightness_nudge_down") {
            return Some(action);
        }
    }
    if volume_context(words) {
        if let Some(action) = volume_action(text, words, actions) {
            return Some(action);
        }
    }
    transport_action(words, actions)
}

fn learned<'a>(transcript: &str, actions: &'a [Action]) -> Option<&'a Action> {
    let words = WORD_LIST.lock().ok()?;
    let hit = navigator_graph::best_match(transcript, &words)?;
    actions.iter().find(|action| action.id == hit.action_id)
}

/// A one-word hit does not cover a sentence that still names something else,
/// and a graded amount ("a little", "much") has to land on a scored action.
fn usable_learned(transcript: &str, words: &[&str], action: &Action, actions: &[Action]) -> bool {
    if controls_without_launch(words) && is_launch(action) {
        return false;
    }
    let spoken = transcript_words(transcript);
    if let Some(list) = WORD_LIST.lock().ok() {
        if let Some(hit) = navigator_graph::best_match(transcript, &list) {
            let one_word = hit.phrase.split_whitespace().count() == 1;
            if one_word && extra_content(&spoken, &hit.phrase) {
                return false;
            }
            // A longer phrase that ignores a named target ("close the window"
            // inside "close the spotify window") is not specific enough.
            if !one_word
                && extra_content(&spoken, &hit.phrase)
                && !covers(action, &spoken, &hit.phrase)
            {
                return false;
            }
        }
    }
    if graded_amount(words) && action.score.is_none() {
        return false;
    }
    if names_other_app(words, action, actions) {
        return false;
    }
    true
}

/// "close the spotify window" must not take a generic close that never
/// mentions Spotify.
fn names_other_app(words: &[&str], action: &Action, actions: &[Action]) -> bool {
    let blob = format!(
        "{} {} {}",
        action.label,
        action.summary,
        action.argv_view().join(" ")
    )
    .to_ascii_lowercase();
    let mentioned: Vec<&str> = blob
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    actions.iter().any(|other| {
        let label = other.label.to_ascii_lowercase();
        other.group == "applications"
            && label.len() >= 3
            && words.iter().any(|word| *word == label.as_str())
            && !mentioned.contains(&label.as_str())
    })
}

fn transcript_words(transcript: &str) -> Vec<String> {
    transcript
        .to_ascii_lowercase()
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

fn extra_content(spoken: &[String], phrase: &str) -> bool {
    let used: Vec<&str> = phrase.split_whitespace().collect();
    spoken.iter().any(|word| {
        !used.contains(&word.as_str())
            && !matches!(
                word.as_str(),
                "the"
                    | "a"
                    | "an"
                    | "it"
                    | "this"
                    | "that"
                    | "my"
                    | "your"
                    | "please"
                    | "to"
                    | "for"
                    | "of"
                    | "me"
                    | "you"
                    | "can"
                    | "on"
                    | "and"
                    | "or"
                    | "just"
                    | "so"
            )
    })
}

fn covers(action: &Action, spoken: &[String], phrase: &str) -> bool {
    let blob = format!(
        "{} {} {}",
        action.label,
        action.summary,
        action.argv_view().join(" ")
    )
    .to_ascii_lowercase();
    let used: Vec<&str> = phrase.split_whitespace().collect();
    spoken
        .iter()
        .filter(|word| !used.contains(&word.as_str()))
        .all(|word| {
            matches!(
                word.as_str(),
                "the"
                    | "a"
                    | "an"
                    | "it"
                    | "this"
                    | "that"
                    | "my"
                    | "your"
                    | "please"
                    | "to"
                    | "for"
                    | "of"
                    | "me"
                    | "you"
                    | "can"
                    | "on"
                    | "and"
                    | "or"
                    | "just"
                    | "so"
            ) || blob
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|part| part == word)
        })
}

fn graded_amount(words: &[&str]) -> bool {
    words
        .windows(2)
        .any(|pair| pair == ["a", "bit"] || pair == ["a", "little"] || pair == ["a", "lot"])
        || words
            .iter()
            .any(|word| matches!(*word, "much" | "some" | "lot" | "bit" | "little"))
}

fn volume_noun(words: &[&str]) -> bool {
    words.iter().any(|word| {
        matches!(
            *word,
            "volume"
                | "sound"
                | "loudness"
                | "audio"
                | "louder"
                | "quieter"
                | "crank"
                | "speaker"
                | "speakers"
                | "output"
        )
    })
}

fn window_move<'a>(words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    let moving = words
        .iter()
        .any(|word| matches!(*word, "move" | "slide" | "send" | "put"));
    if !moving {
        return None;
    }
    let dispatch = if words.iter().any(|word| *word == "send") {
        "movetoworkspacesilent"
    } else {
        "movetoworkspace"
    };
    actions
        .iter()
        .find(|action| action.argv_view().get(2).map(String::as_str) == Some(dispatch))
}

pub(crate) fn blocks_launch(transcript: &str) -> bool {
    let text = transcript.to_ascii_lowercase();
    controls_without_launch(&words(&text))
}

fn controls_without_launch(words: &[&str]) -> bool {
    let launch = words
        .iter()
        .any(|word| matches!(*word, "open" | "launch" | "start" | "run"));
    let control = words.iter().any(|word| {
        matches!(
            *word,
            "pause"
                | "play"
                | "stop"
                | "skip"
                | "mute"
                | "unmute"
                | "seek"
                | "rewind"
                | "louder"
                | "quieter"
                | "volume"
                | "brightness"
                | "lock"
                | "fullscreen"
                | "focus"
                | "close"
                | "float"
                | "dim"
                | "brighten"
                | "crank"
                | "darker"
                | "brighter"
                | "workspace"
        )
    });
    control && !launch
}

fn is_launch(action: &Action) -> bool {
    action.group == "applications"
}

fn playback_conflict(words: &[&str], action: &Action) -> bool {
    let about_playback = words.iter().any(|word| {
        matches!(
            *word,
            "play" | "playing" | "pause" | "resume" | "track" | "song" | "tune" | "music"
        )
    });
    if !about_playback {
        return false;
    }
    !(action.group == "playback" || action.label.starts_with("netflix-"))
}

fn absolute_volume<'a>(text: &str, words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    let setting = words.iter().any(|word| matches!(*word, "percent" | "set")) || text.contains('%');
    let nudge = words
        .iter()
        .any(|word| matches!(*word, "louder" | "quieter" | "bit" | "little" | "crank"));
    let brightness = words.iter().any(|word| {
        matches!(
            *word,
            "brightness" | "screen" | "brighter" | "dimmer" | "dim" | "darker"
        )
    });
    if !setting || nudge || brightness {
        return None;
    }
    let hits: Vec<_> = actions
        .iter()
        .filter(|action| action.score.as_deref() == Some("volume_absolute"))
        .collect();
    if hits.len() == 1 {
        Some(hits[0])
    } else {
        None
    }
}

fn seek_key<'a>(actions: &'a [Action], key: &str) -> Option<&'a Action> {
    actions.iter().find(|action| {
        let argv = action.argv_view();
        argv.first().map(String::as_str) == Some("wtype")
            && argv.iter().any(|part| part == key)
            && {
                let summary = action.summary.to_ascii_lowercase();
                summary.contains("seek") || summary.contains("forward") || summary.contains("back")
            }
    })
}

fn wants_absolute(transcript: &str) -> bool {
    let text = transcript.to_ascii_lowercase();
    if text.contains("workspace") {
        return false;
    }
    text.contains("near the end")
        || text.contains("jump to")
        || text.contains("go to the start")
        || text.contains("beginning")
}

fn words(text: &str) -> Vec<&str> {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect()
}

pub(crate) fn spoken_workspace(transcript: &str) -> Option<u32> {
    let text = transcript.to_ascii_lowercase();
    let words = words(&text);
    workspace_number(&words)
}

fn workspace_number(words: &[&str]) -> Option<u32> {
    words.iter().enumerate().find_map(|(index, word)| {
        if *word != "workspace" && *word != "desktop" {
            return None;
        }
        let next = words
            .get(index + 1)
            .copied()
            .and_then(crate::numbers::small_integer);
        let previous = index
            .checked_sub(1)
            .and_then(|at| words.get(at))
            .copied()
            .and_then(crate::numbers::small_integer);
        next.or(previous)
    })
}

fn workspace_id(action: &Action) -> Option<u32> {
    if action.group != "workspace" {
        return None;
    }
    navigator_extract::workspace_token(action.argv_view())?
        .parse()
        .ok()
}

fn netflix_action<'a>(words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    let play = words.iter().any(|word| matches!(*word, "pause" | "play"))
        || temporary_pause(words)
        || words.iter().any(|word| *word == "stop");
    let seek_forward = words
        .iter()
        .any(|word| matches!(*word, "skip" | "forward" | "ahead"));
    let seek_back = words
        .iter()
        .any(|word| matches!(*word, "rewind" | "back" | "backward"));
    let mute = words
        .iter()
        .any(|word| *word == "mute" || *word == "unmute");
    let label = if play && !seek_forward && !seek_back {
        "netflix-play"
    } else if seek_forward && !seek_back {
        "netflix-forward"
    } else if seek_back && !seek_forward {
        "netflix-back"
    } else if mute {
        "netflix-mute"
    } else {
        return None;
    };
    actions.iter().find(|action| action.label == label)
}

fn is_brighter(words: &[&str]) -> bool {
    words
        .iter()
        .any(|word| matches!(*word, "brighter" | "brighten"))
}

fn is_dimmer(words: &[&str]) -> bool {
    words
        .windows(2)
        .any(|pair| pair == ["screen", "darker"] || pair == ["brightness", "down"])
        || words
            .iter()
            .any(|word| matches!(*word, "dim" | "dimmer" | "darker"))
}

fn find_score<'a>(actions: &'a [Action], name: &str) -> Option<&'a Action> {
    actions
        .iter()
        .find(|action| action.score.as_deref() == Some(name))
}

fn find_label<'a>(actions: &'a [Action], label: &str) -> Option<&'a Action> {
    actions.iter().find(|action| action.label == label)
}

fn volume_context(words: &[&str]) -> bool {
    let named = words.iter().any(|word| {
        matches!(
            *word,
            "volume"
                | "louder"
                | "quieter"
                | "mute"
                | "unmute"
                | "softer"
                | "higher"
                | "lower"
                | "crank"
        )
    });
    named
        || volume_particle(words)
        || words
            .iter()
            .any(|word| matches!(*word, "sound" | "loudness" | "audio"))
}

/// Bare `up` / `down` is a volume command only when the rest of the utterance
/// is the volume idiom itself. "spin up a terminal" and "bring up chromium"
/// are not.
fn volume_particle(words: &[&str]) -> bool {
    const ALLOW: &[&str] = &[
        "up", "down", "it", "the", "a", "an", "turn", "volume", "sound", "please", "bit", "little",
        "lot", "much", "some", "way", "crank", "louder", "quieter", "higher", "lower", "softer",
        "just", "can", "you", "could", "would", "to", "by", "of",
    ];
    let direction = words.iter().any(|word| matches!(*word, "up" | "down"));
    let screen = words.iter().any(|word| {
        matches!(
            *word,
            "screen" | "brightness" | "brighter" | "dimmer" | "display"
        )
    });
    direction && !screen && words.iter().all(|word| ALLOW.contains(word))
}

fn volume_action<'a>(text: &str, words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    if text.contains("workspace") {
        return None;
    }
    let up = words.iter().any(|word| {
        matches!(
            *word,
            "louder" | "up" | "raise" | "higher" | "crank" | "lift"
        )
    });
    let down = words
        .iter()
        .any(|word| matches!(*word, "quieter" | "down" | "lower" | "softer" | "decrease"));
    let magnitude = words
        .windows(2)
        .any(|pair| pair == ["a", "bit"] || pair == ["a", "little"] || pair == ["a", "lot"])
        || words
            .iter()
            .any(|word| matches!(*word, "much" | "some" | "lot" | "bit"));
    let setting = words
        .iter()
        .any(|word| *word == "set" || *word == "percent")
        || text.contains(" to ");
    let mute = words
        .iter()
        .any(|word| *word == "mute" || *word == "unmute");
    if mute && !up && !down && !setting {
        let mic = words
            .iter()
            .any(|word| matches!(*word, "mic" | "microphone" | "input"));
        // Bare "mute" used to pre-empt routing and toggle the mixer, including
        // "tap mute on the film". Only a microphone request still binds here.
        if !mic {
            return None;
        }
        let hits: Vec<_> = actions
            .iter()
            .filter(|action| {
                let argv = action.argv_view();
                let last = argv.last().map(String::as_str).unwrap_or("");
                if mic {
                    argv.iter().any(|part| part == "input") && last == "mute"
                } else {
                    last == "mute-toggle"
                }
            })
            .collect();
        return hits.first().copied().filter(|_| hits.len() == 1);
    }
    if setting && !mute {
        return find_score(actions, "volume_absolute");
    }
    // "loud" and "quiet" name an absolute level. "louder" and "quieter" do not:
    // those already set `up` or `down` and take a nudge.
    let named_level = words
        .iter()
        .any(|word| matches!(*word, "quiet" | "medium" | "loud" | "full"));
    if named_level && !up && !down && !mute {
        return find_score(actions, "volume_absolute");
    }
    if magnitude && up && !down {
        return find_score(actions, "volume_nudge_up");
    }
    if magnitude && down && !up {
        return find_score(actions, "volume_nudge_down");
    }
    if up && !down {
        return find_label(actions, "raise");
    }
    if down && !up {
        return find_label(actions, "lower");
    }
    None
}

fn names_track(words: &[&str]) -> bool {
    words
        .iter()
        .any(|word| matches!(*word, "track" | "song" | "tune" | "title"))
}

fn has_time_unit(words: &[&str]) -> bool {
    words.iter().any(|word| {
        matches!(
            *word,
            "second" | "seconds" | "sec" | "minute" | "minutes" | "hour" | "hours"
        )
    })
}

/// A relative seek needs a duration, an explicit seek verb, or "ahead".
/// "back", "skip", and "forward" by themselves are not a seek. A track or
/// song named without a duration is a track change, which `media_action`
/// owns, so it is not a seek either.
pub(crate) fn seek_authorized(transcript: &str) -> bool {
    let text = transcript.to_ascii_lowercase();
    let words = words(&text);
    if wants_absolute(&text) || has_time_unit(&words) {
        return true;
    }
    if words
        .iter()
        .any(|word| matches!(*word, "ahead" | "seek" | "rewind"))
    {
        return true;
    }
    let direction = words
        .iter()
        .any(|word| matches!(*word, "forward" | "back" | "backward" | "skip" | "ahead"));
    words.iter().any(|word| *word == "netflix") && direction && !names_track(&words)
}

pub(crate) fn relative_seek(argv: &[String]) -> bool {
    if argv.first().map(String::as_str) == Some("wtype")
        && argv.iter().any(|part| part == "Left" || part == "Right")
    {
        return true;
    }
    argv.iter().any(|part| part == "position")
        && argv.last().is_some_and(|last| {
            let last = last.as_str();
            last.ends_with('+') || last.ends_with('-')
        })
}

fn seek_action<'a>(text: &str, words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    if wants_absolute(text) {
        return find_score(actions, "seek_absolute");
    }
    if !seek_authorized(text) || (names_track(words) && !has_time_unit(words)) {
        return None;
    }
    let forward = words
        .iter()
        .any(|word| matches!(*word, "skip" | "forward" | "ahead"));
    let back = words
        .iter()
        .any(|word| matches!(*word, "rewind" | "backward" | "back"));
    if forward && !back {
        return find_score(actions, "seek_forward").or_else(|| seek_key(actions, "Right"));
    }
    if back && !forward {
        return find_score(actions, "seek_back").or_else(|| seek_key(actions, "Left"));
    }
    None
}

/// Play, pause, next, and previous. This runs with the seed off. A track
/// word without a duration is a track change. A bare direction is neither.
fn media_action<'a>(words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    if words
        .iter()
        .any(|word| matches!(*word, "open" | "launch" | "start" | "run"))
    {
        return None;
    }
    let track = names_track(words);
    let time = has_time_unit(words);
    let playish = temporary_pause(words)
        || words
            .iter()
            .any(|word| matches!(*word, "pause" | "play" | "playing" | "resume" | "unpause"))
        || (words.contains(&"halt") && words.contains(&"netflix"));
    let nextish = words
        .iter()
        .any(|word| matches!(*word, "next" | "following"))
        || (words.contains(&"after") && track)
        || (words.contains(&"skip") && track && !time);
    let prevish = words
        .iter()
        .any(|word| matches!(*word, "previous" | "prev" | "prior" | "earlier"))
        || (words
            .iter()
            .any(|word| matches!(*word, "back" | "backward"))
            && track
            && !time);
    let stopish = words.contains(&"stop")
        || (words.contains(&"end")
            && words
                .iter()
                .any(|word| matches!(*word, "music" | "song" | "playback" | "player" | "tune")));
    if playish && !nextish && !prevish {
        return pause_leaf(words, actions);
    }
    if nextish && !time {
        return find_label(actions, "next");
    }
    if prevish && !time {
        return find_label(actions, "previous");
    }
    if stopish {
        if show_words(words) {
            return pause_leaf(words, actions);
        }
        return find_label(actions, "stop");
    }
    None
}

fn temporary_pause(words: &[&str]) -> bool {
    if words.iter().any(|word| *word == "wait") {
        return true;
    }
    if words.windows(2).any(|pair| pair == ["hold", "on"]) {
        return true;
    }
    words.windows(3).any(|window| {
        window[0] == "for" && window[1] == "a" && matches!(window[2], "sec" | "second" | "moment")
    })
}

fn show_words(words: &[&str]) -> bool {
    words.iter().any(|word| matches!(*word, "netflix" | "show"))
}

fn pause_leaf<'a>(words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    if show_words(words) {
        if let Some(action) = find_label(actions, "netflix-play") {
            return Some(action);
        }
    }
    if let Some(action) = actions.iter().find(|action| {
        action.label == "play-pause"
            && action.argv_view().first().map(String::as_str) == Some("playerctl")
    }) {
        return Some(action);
    }
    find_label(actions, "play-pause").or_else(|| find_label(actions, "netflix-play"))
}

fn transport_action<'a>(words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    if words.iter().any(|word| *word == "next") {
        return find_label(actions, "next");
    }
    if words
        .iter()
        .any(|word| *word == "previous" || *word == "prev")
    {
        return find_label(actions, "previous");
    }
    if temporary_pause(words) || words.iter().any(|word| matches!(*word, "pause" | "play")) {
        return pause_leaf(words, actions);
    }
    if words.iter().any(|word| *word == "stop") {
        if show_words(words) {
            return pause_leaf(words, actions);
        }
        return find_label(actions, "stop");
    }
    None
}

fn phrase_words(action: &Action) -> impl Iterator<Item = &str> {
    action
        .phrases
        .iter()
        .filter(|phrases| phrases.generated)
        .flat_map(|phrases| phrases.items.iter())
        .flat_map(|item| item.split_whitespace())
}

fn generated_move<'a>(words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    generated_match(words, actions, "window").filter(|action| {
        matches!(
            navigator_extract::dispatch_verb(action.argv_view()).as_deref(),
            Some("movetoworkspace") | Some("movetoworkspacesilent")
        )
    })
}

/// Match phrases stored on the action. A longer phrase wins. A tie between a
/// focused-window action and a by-name action follows whether the transcript
/// names something else.
fn generated_match<'a>(words: &[&str], actions: &'a [Action], group: &str) -> Option<&'a Action> {
    let mut best: Vec<(&Action, usize, Vec<&str>)> = Vec::new();
    for action in actions {
        if action.group != group {
            continue;
        }
        let Some(phrases) = action.phrases.as_ref() else {
            continue;
        };
        if !phrases.generated {
            continue;
        }
        let mut score = 0usize;
        let mut matched = Vec::new();
        for item in &phrases.items {
            let parts: Vec<&str> = item.split_whitespace().collect();
            if parts.is_empty() || !parts.iter().all(|part| words.contains(part)) {
                continue;
            }
            if parts.len() > score {
                score = parts.len();
                matched = parts;
            }
        }
        if score > 0 {
            best.push((action, score, matched));
        }
    }
    let max = best.iter().map(|(_, score, _)| *score).max()?;
    let top: Vec<_> = best
        .into_iter()
        .filter(|(_, score, _)| *score == max)
        .collect();
    if top.len() == 1 {
        return Some(top[0].0);
    }
    if group == "applications" {
        let tied: Vec<&Action> = top.iter().map(|(action, _, _)| *action).collect();
        if let Some(action) = same_label_pick(&tied) {
            return Some(action);
        }
    }
    if group != "window" {
        return None;
    }
    let matched: Vec<&str> = top
        .iter()
        .flat_map(|(_, _, parts)| parts.iter().copied())
        .collect();
    let named = words.iter().any(|word| extra_name(word, &matched));
    let slotted = |action: &Action| {
        action
            .argv_view()
            .iter()
            .any(|part| part.contains("{window}"))
    };
    let picked: Vec<&Action> = if named {
        top.iter()
            .map(|(action, _, _)| *action)
            .filter(|action| slotted(action))
            .collect()
    } else {
        top.iter()
            .map(|(action, _, _)| *action)
            .filter(|action| !slotted(action))
            .collect()
    };
    if picked.len() == 1 {
        Some(picked[0])
    } else {
        None
    }
}

fn extra_name(word: &str, matched: &[&str]) -> bool {
    const STOP: &[&str] = &[
        "the", "a", "an", "this", "that", "it", "to", "my", "please", "window", "focused",
        "active", "make", "do", "of", "on", "me",
    ];
    word.len() >= 3
        && !STOP.contains(&word)
        && !matched.contains(&word)
        && spoken_number(word).is_none()
}

fn spoken_number(word: &str) -> Option<u32> {
    crate::numbers::small_integer(word)
}

fn entity_action<'a>(words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    let generic = [
        "set", "mute", "play", "stop", "next", "raise", "lower", "lock", "open", "launch", "the",
        "focus", "up", "down", "back",
    ];
    let mut hits: Vec<&Action> = Vec::new();
    for action in actions {
        if action.label.len() < 4 || generic.contains(&action.label.as_str()) {
            continue;
        }
        if words.iter().any(|word| *word == action.label.as_str())
            && !hits.iter().any(|have| have.id == action.id)
        {
            hits.push(action);
        }
    }
    if controls_without_launch(words) {
        hits.retain(|action| !is_launch(action));
    }
    // A one-word label such as "toggle" is the tiled-fullscreen command.
    // It does not cover an utterance whose other words are about playback.
    hits.retain(|action| !playback_conflict(words, action));
    if hits.len() == 1 {
        return Some(hits[0]);
    }
    same_label_pick(&hits)
}

/// Two actions with one normalised name must not both stay eligible.
/// A web launcher wins, then an argv that carries an http URL, then gtk-launch,
/// then the smallest id. Different names stay unresolved.
fn same_label_pick<'a>(hits: &[&'a Action]) -> Option<&'a Action> {
    let name = normalised_name(&hits.first()?.label);
    if name.is_empty()
        || hits
            .iter()
            .any(|action| normalised_name(&action.label) != name)
    {
        return None;
    }
    hits.iter().copied().min_by_key(|action| {
        let argv = action.argv_view();
        let program = argv
            .first()
            .map(|item| item.rsplit('/').next().unwrap_or(item))
            .unwrap_or("");
        let tier = if matches!(
            program,
            "omarchy-launch-webapp" | "omarchy-launch-or-focus-webapp"
        ) {
            0
        } else if argv.iter().any(|part| {
            part.starts_with("http://")
                || part.starts_with("https://")
                || part.contains("https://")
                || part.contains("http://")
        }) {
            1
        } else if program == "gtk-launch" {
            2
        } else {
            3
        };
        (tier, action.id.as_str())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchAct {
    pub id: String,
    pub argv: Vec<String>,
    pub confirm: String,
    pub table: Option<String>,
    pub label: String,
}

/// `switch to X` focuses an open window of that class, and launches otherwise.
pub fn switch_or_launch(
    transcript: &str,
    actions: &[Action],
    classes: &[String],
) -> Option<SwitchAct> {
    let lower = transcript.to_ascii_lowercase();
    let words = words(&lower);
    let app = switch_app(&words, actions)?;
    if let Some(class) = classes.iter().find(|class| class_matches(class, app)) {
        if let Some(hit) = focus_filled(actions, class) {
            return Some(hit);
        }
    }
    let argv = app.argv.clone().or_else(|| app.argv_template.clone())?;
    if argv.iter().any(|part| part.contains('{')) {
        return None;
    }
    Some(SwitchAct {
        id: app.id.clone(),
        label: app.label.clone(),
        confirm: app.confirm.clone(),
        table: app.table.clone(),
        argv,
    })
}

fn switch_app<'a>(words: &[&str], actions: &'a [Action]) -> Option<&'a Action> {
    if !words.iter().any(|word| *word == "switch") {
        return None;
    }
    const SKIP: &[&str] = &[
        "switch",
        "to",
        "the",
        "a",
        "an",
        "app",
        "application",
        "window",
        "please",
        "my",
        "over",
        "into",
    ];
    let content: Vec<&str> = words
        .iter()
        .copied()
        .filter(|word| !SKIP.contains(word))
        .collect();
    if content.is_empty() || content.iter().any(|word| *word == "workspace") {
        return None;
    }
    if let Some(hit) = generated_match(&content, actions, "applications") {
        return Some(hit);
    }
    let labeled: Vec<&Action> = actions
        .iter()
        .filter(|action| {
            action.group == "applications"
                && content
                    .iter()
                    .any(|word| action.label.eq_ignore_ascii_case(word))
        })
        .collect();
    if labeled.len() == 1 {
        Some(labeled[0])
    } else {
        same_label_pick(&labeled)
    }
}

fn class_matches(class: &str, action: &Action) -> bool {
    if action.label.eq_ignore_ascii_case(class) {
        return true;
    }
    let argv = action.argv_view();
    if argv.first().map(String::as_str) == Some("gtk-launch") {
        if argv.get(1).is_some_and(|file| {
            file.trim_end_matches(".desktop")
                .eq_ignore_ascii_case(class)
        }) {
            return true;
        }
    }
    action.phrases.as_ref().is_some_and(|phrases| {
        phrases
            .items
            .iter()
            .any(|item| item.eq_ignore_ascii_case(class))
    })
}

fn focus_filled(actions: &[Action], class: &str) -> Option<SwitchAct> {
    let action = actions.iter().find(|action| {
        navigator_extract::dispatch_verb(action.argv_view()).as_deref() == Some("focuswindow")
            && action
                .argv_view()
                .iter()
                .any(|part| part.contains("{window}"))
    })?;
    let argv = action
        .argv_view()
        .iter()
        .map(|part| part.replace("{window}", class))
        .collect();
    Some(SwitchAct {
        id: action.id.clone(),
        argv,
        confirm: action.confirm.clone(),
        table: action.table.clone(),
        label: class.to_string(),
    })
}

fn normalised_name(label: &str) -> String {
    label
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use navigator_extract::parse_inventory;

    fn actions() -> Vec<Action> {
        parse_inventory(include_str!(
            "../../navigator-graph/tests/fixtures/reference_host.json"
        ))
        .unwrap()
        .actions
    }

    #[test]
    fn spoken_phrases_name_one_leaf() {
        let actions = actions();
        let id = |phrase: &str| prefer(phrase, &actions).map(|action| action.id.clone());
        assert_eq!(
            id("volume up").as_deref(),
            Some("volume.omarchy.audio.output.volume.raise")
        );
        assert_eq!(
            id("set volume to 30").as_deref(),
            Some("volume.omarchy.audio.output.volume.level.volume-absolute")
        );
        assert_eq!(
            id("a bit louder").as_deref(),
            Some("volume.omarchy.audio.output.volume.level.volume-nudge-up")
        );
        assert_eq!(
            id("turn it down a bit").as_deref(),
            Some("volume.omarchy.audio.output.volume.level.volume-nudge-down")
        );
        assert_eq!(
            id("make the screen brighter").as_deref(),
            Some("display.brightnessctl.set.level.brightness-nudge-up")
        );
        assert_eq!(
            id("pause netflix").as_deref(),
            Some("playback.wtype.k.space")
        );
        assert_eq!(
            id("open netflix").as_deref(),
            Some("applications.omarchylaunchwebapp.httpswwwnetflixcom")
        );
        assert_eq!(
            id("open spotify").as_deref(),
            Some("applications.omarchy.launch.spotify")
        );
        assert_eq!(
            id("skip forward 30 seconds").as_deref(),
            Some("playback.wtype.k.right")
        );
        assert_eq!(
            id("go to workspace 5").as_deref(),
            Some("workspace.hyprctl.dispatch.workspace.5")
        );
        assert_eq!(
            id("lock the screen").as_deref(),
            Some("session.omarchy.system.lock")
        );
        assert!(id("open the editor").is_none());
        assert_eq!(refusal("open the editor", &actions), Some("abstain"));
        assert_eq!(
            id("open the browser").as_deref(),
            Some("applications.gtklaunch.chromiumdesktop")
        );
        assert_eq!(
            id("launch the terminal").as_deref(),
            Some("applications.gtklaunch.footdesktop")
        );
        assert_eq!(
            id("open libreoffice writer").as_deref(),
            Some("applications.gtklaunch.libreofficewriterdesktop")
        );
        assert_eq!(
            id("open obsidian").as_deref(),
            Some("applications.gtklaunch.obsidiandesktop")
        );
        assert_eq!(
            id("start btop").as_deref(),
            Some("applications.gtklaunch.btopdesktop")
        );
        assert_eq!(
            id("move this window to workspace 3").as_deref(),
            Some("window.hyprctl.dispatch.movetoworkspace.workspace")
        );
        assert_eq!(
            id("send it to the second workspace").as_deref(),
            Some("window.hyprctl.dispatch.movetoworkspacesilent.workspace")
        );
        assert_eq!(
            id("close this").as_deref(),
            Some("window.hyprctl.dispatch.killactive")
        );
        assert_eq!(
            id("close spotify").as_deref(),
            Some("window.hyprctl.dispatch.closewindow.classwindow")
        );
        assert_eq!(
            id("make it fullscreen").as_deref(),
            Some("display.hyprctl.dispatch.fullscreen")
        );
        assert_eq!(
            id("float this window").as_deref(),
            Some("window.hyprctl.dispatch.togglefloating")
        );
        assert_eq!(
            id("focus left").as_deref(),
            Some("window.hyprctl.dispatch.movefocus.l")
        );
        assert_eq!(
            id("switch to netflix").as_deref(),
            Some("window.hyprctl.dispatch.focuswindow.classwindow")
        );
        let open = switch_or_launch("switch to netflix", &actions, &["netflix".into()]).unwrap();
        assert_eq!(
            open.argv,
            vec![
                "hyprctl".to_string(),
                "dispatch".to_string(),
                "focuswindow".to_string(),
                "class:netflix".to_string(),
            ]
        );
        let closed = switch_or_launch("switch to netflix", &actions, &["spotify".into()]).unwrap();
        assert_eq!(closed.argv[0], "omarchy-launch-webapp");
        let mut lua = actions.clone();
        for action in &mut lua {
            if navigator_extract::dispatch_verb(action.argv_view()).as_deref()
                == Some("focuswindow")
            {
                action.argv = None;
                action.argv_template = Some(vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "hl.dsp.focus({ window = \"class:{window}\" })".into(),
                ]);
            }
        }
        let focused = switch_or_launch("switch to netflix", &lua, &["netflix".into()]).unwrap();
        assert_eq!(
            focused.argv,
            vec![
                "hyprctl".to_string(),
                "dispatch".to_string(),
                "hl.dsp.focus({ window = \"class:netflix\" })".to_string(),
            ]
        );
        assert!(refusal("focus the firefox window", &actions).is_none());
        assert_eq!(refusal("go to near the end", &actions), Some("unsupported"));
        assert!(refusal("open netflix", &actions).is_none());
        assert!(prefer("open the editor", &actions).is_none());
        assert_eq!(
            id("crank it up").as_deref(),
            Some("volume.omarchy.audio.output.volume.raise")
        );
        assert_eq!(
            id("can you put netflix on").as_deref(),
            Some("applications.omarchylaunchwebapp.httpswwwnetflixcom")
        );
        assert_eq!(
            id("stop the show for a sec").as_deref(),
            Some("playback.wtype.k.space")
        );
        assert_eq!(
            id("hold on").as_deref(),
            Some("playback.wtype.k.xf86audioplay")
        );
        assert_eq!(
            id("stop netflix").as_deref(),
            Some("playback.wtype.k.space")
        );
        assert_eq!(
            id("stop").as_deref(),
            Some("playback.wtype.k.xf86audiostop")
        );
        assert_eq!(
            id("dim the screen").as_deref(),
            Some("display.brightnessctl.set.level.brightness-nudge-down")
        );
        assert_eq!(
            id("make the screen darker").as_deref(),
            Some("display.brightnessctl.set.level.brightness-nudge-down")
        );
        assert_eq!(
            id("take me to the fifth workspace").as_deref(),
            Some("workspace.hyprctl.dispatch.workspace.5")
        );
        assert_eq!(
            id("take me to the first workspace").as_deref(),
            Some("workspace.hyprctl.dispatch.workspace.1")
        );
        assert_eq!(
            id("take me to the second workspace").as_deref(),
            Some("workspace.hyprctl.dispatch.workspace.2")
        );
        assert_ne!(
            id("spin up a terminal").as_deref(),
            Some("volume.omarchy.audio.output.volume.raise")
        );
        assert_ne!(
            id("bring up chromium").as_deref(),
            Some("volume.omarchy.audio.output.volume.raise")
        );
        assert!(id("mute").is_none());
        assert!(id("back").is_none());
        assert!(id("go back").is_none());
        assert!(id("skip").is_none());
        assert!(id("forward").is_none());
        assert_eq!(
            id("skip to the following track").as_deref(),
            Some("playback.wtype.k.xf86audionext")
        );
        assert_eq!(
            id("jump back to the prior track").as_deref(),
            Some("playback.wtype.k.xf86audioprev")
        );
        assert_eq!(
            id("mute my mic").as_deref(),
            Some("volume.omarchy.audio.input.mute")
        );
    }

    #[test]
    fn a_playback_sentence_does_not_take_the_toggle_label() {
        let actions = actions();
        let words = ["toggle", "play", "on", "the", "audio"];
        assert!(entity_action(&words, &actions).is_none());
        let played = ["pause", "the", "netflix", "video"];
        assert_eq!(
            media_action(&played, &actions).map(|action| action.label.as_str()),
            Some("netflix-play")
        );
        assert!(!seek_authorized("back"));
        assert!(!seek_authorized("go back"));
        assert!(seek_authorized("skip ahead a bit"));
        assert!(seek_authorized("skip forward 30 seconds"));
        assert!(seek_authorized("inch the netflix film forward"));
    }

    #[test]
    fn a_padded_workspace_name_does_not_hand_the_ordinal_to_laya() {
        let mut actions = actions();
        let mut padded = actions
            .iter()
            .find(|action| action.id == "workspace.hyprctl.dispatch.workspace.1")
            .unwrap()
            .clone();
        padded.id = "workspace.hyprctl.dispatch.workspace.01".into();
        if let Some(argv) = padded.argv.as_mut() {
            *argv.last_mut().unwrap() = "01".into();
        }
        actions.push(padded);
        let picked = prefer("take me to the first workspace", &actions).unwrap();
        assert_eq!(picked.id, "workspace.hyprctl.dispatch.workspace.1");
    }

    #[test]
    fn two_netflix_actions_keep_the_web_launcher() {
        let mut actions = actions();
        let mut gtk = actions
            .iter()
            .find(|action| action.label == "netflix")
            .unwrap()
            .clone();
        gtk.id = "applications.gtklaunch.netflixdesktop".into();
        gtk.argv = Some(vec!["gtk-launch".into(), "Netflix.desktop".into()]);
        gtk.table = None;
        actions.push(gtk);
        let picked = prefer("open netflix", &actions).unwrap();
        assert_eq!(
            picked.argv_view().first().map(String::as_str),
            Some("omarchy-launch-webapp")
        );
    }

    #[test]
    fn the_user_seed_file_matches_the_routes() {
        let actions = actions();
        let words =
            navigator_graph::parse_words(include_str!("../data/seed-phrases.json")).unwrap();
        assert!(words.iter().all(|word| word.provenance == "user"));
        for word in words {
            let id = prefer(&word.phrase, &actions).map(|action| action.id.clone());
            assert_eq!(
                id.as_deref(),
                Some(word.action_id.as_str()),
                "{}",
                word.phrase
            );
        }
    }
}
