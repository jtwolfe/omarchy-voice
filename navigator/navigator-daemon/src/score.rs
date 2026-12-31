//! Snap a score onto the inventory buckets and format the token.

pub fn snap_bucket(score: f64, buckets: &[f64]) -> f64 {
    if buckets.is_empty() || !score.is_finite() {
        return buckets.first().copied().unwrap_or(0.0);
    }
    if buckets.len() == 1 {
        return buckets[0];
    }
    let last = (buckets.len() - 1) as f64;
    let clamped = score.clamp(0.0, last);
    let raw = buckets[0] + (clamped / last) * (buckets[buckets.len() - 1] - buckets[0]);
    let mut best = 0usize;
    let mut best_distance = f64::MAX;
    for (index, bucket) in buckets.iter().enumerate() {
        let distance = (bucket - raw).abs();
        if distance < best_distance {
            best_distance = distance;
            best = index;
        }
    }
    buckets[best]
}

pub fn format_amount(format: &str, value: f64) -> String {
    let whole = value.round() as i64;
    match format {
        "seconds_plus" => format!("{whole}+"),
        "seconds_minus" => format!("{whole}-"),
        "seconds_abs" | "fraction_of_duration" => whole.to_string(),
        "percent" => format!("{whole}%"),
        "signed_plus" => format!("+{whole}"),
        "signed_minus" => format!("-{whole}"),
        "brightness_plus" => format!("{whole}%+"),
        "brightness_minus" => format!("{whole}%-"),
        "player_volume_plus" => format!("{value:.2}+"),
        "one_decimal" => format!("{value:.1}"),
        _ => whole.to_string(),
    }
}

pub fn format_fraction(bucket: f64, duration_seconds: f64) -> String {
    format_amount("seconds_abs", bucket * duration_seconds)
}

/// A choice passes when the top probability clears this floor and leads the
/// runner-up by [`CHOICE_MARGIN`]. Calibrated on `eval/utterances.jsonl` plus
/// the reference host phrases: below the floor the mass is too thin to act, and a
/// smaller margin means two options are still in play.
pub const CHOICE_FLOOR: f64 = 0.40;
pub const CHOICE_MARGIN: f64 = 0.10;
pub const SCORE_FLOOR: f64 = 0.55;

/// Act only when the top choice is at least this confident and this far ahead
/// of the runner-up. Chosen on `eval/heldout` (seed off): a lower bar still
/// acted on the wrong leaf. See `docs/OUTSIDE-MODEL.md`.
pub const ACT_FLOOR: f64 = 0.55;
pub const ACT_MARGIN: f64 = 0.15;

/// Offer "Did you mean X or Y?" when the top two real options are both at
/// least this confident and closer than [`ACT_MARGIN`]. Below the floor the
/// utterance is not a clarification, it is a miss.
pub const CLARIFY_FLOOR: f64 = 0.32;
pub const CLARIFY_SECOND: f64 = 0.24;

pub fn choice_gate(probabilities: &[f64]) -> (f64, f64, bool) {
    let mut top = 0.0;
    let mut second = 0.0;
    for value in probabilities {
        let value = if value.is_finite() { *value } else { 0.0 };
        if value >= top {
            second = top;
            top = value;
        } else if value > second {
            second = value;
        }
    }
    let confidence = round4(top);
    let margin = round4((top - second).max(0.0));
    let passed = confidence >= CHOICE_FLOOR && margin + f64::EPSILON >= CHOICE_MARGIN;
    (confidence, margin, passed)
}

/// `a bit` and `a little` name the smallest volume or brightness step. Seek keeps
/// its own `a bit` level, which is not the lowest bucket, so this does not apply there.
pub fn binds_smallest_step(slot: &str, transcript: &str) -> bool {
    let nudge = matches!(
        slot,
        "volume_nudge_up"
            | "volume_nudge_down"
            | "brightness_nudge_up"
            | "brightness_nudge_down"
            | "player_volume_nudge_up"
    );
    nudge && small_amount(transcript)
}

fn small_amount(transcript: &str) -> bool {
    let words = transcript_words(transcript);
    words
        .windows(2)
        .any(|window| window[0] == "a" && matches!(window[1].as_str(), "bit" | "little"))
}

/// Qualitative amount words are the only reason to ask Laya for a score.
/// A transcript without them uses the slot default.
pub fn has_amount_words(transcript: &str) -> bool {
    let words = transcript_words(transcript);
    words
        .iter()
        .any(|word| matches!(word.as_str(), "much" | "little" | "lot" | "some" | "bit"))
}

pub fn match_level(transcript: &str, levels: &[String]) -> Option<usize> {
    let words = transcript_words(transcript);
    let mut best: Option<(usize, usize)> = None;
    for (index, level) in levels.iter().enumerate() {
        let level_words = transcript_words(level);
        if level_words.is_empty() {
            continue;
        }
        if vague_level(&level_words) {
            continue;
        }
        if words
            .windows(level_words.len())
            .any(|window| window == level_words.as_slice())
        {
            let len = level_words.len();
            if best.map(|(have, _)| len > have).unwrap_or(true) {
                best = Some((len, index));
            }
        }
    }
    best.map(|(_, index)| index)
}

fn vague_level(words: &[String]) -> bool {
    match words {
        [one] => matches!(one.as_str(), "some" | "bit"),
        // `a lot` is a real level (the 20 bucket). `a bit` and `a little` are
        // the smallest step and are bound before this lookup.
        [first, second] => first == "a" && matches!(second.as_str(), "bit" | "little"),
        _ => false,
    }
}

/// Wording that names an amount without being a level string. Laya is asked
/// which level it means. The words are not a synonym table: they only decide
/// that the slot must be judged instead of ignored.
pub fn needs_meaning_choice(transcript: &str) -> bool {
    let words = transcript_words(transcript);
    words.iter().any(|word| {
        matches!(
            word.as_str(),
            "whisper" | "quite" | "fair" | "tad" | "hair" | "barely" | "slightly" | "way"
        )
    })
}

fn transcript_words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zero_score_snaps_to_the_lowest_bucket() {
        assert_eq!(snap_bucket(0.0, &[10.0, 30.0, 60.0, 180.0, 600.0]), 10.0);
        assert_eq!(format_amount("seconds_plus", 10.0), "10+");
    }

    #[test]
    fn near_the_end_of_a_200_second_track_is_180() {
        let bucket = snap_bucket(5.0, &[0.0, 0.10, 0.33, 0.50, 0.67, 0.90]);
        assert!((bucket - 0.90).abs() < 1e-9);
        assert_eq!(format_fraction(bucket, 200.0), "180");
    }

    #[test]
    fn an_equal_distance_keeps_the_lower_bucket() {
        assert_eq!(snap_bucket(0.5, &[0.0, 10.0]), 0.0);
    }

    #[test]
    fn a_lot_is_the_level_and_a_whisper_still_needs_a_judgment() {
        let levels = ["a little", "some", "a lot", "much louder"]
            .map(str::to_string)
            .to_vec();
        assert_eq!(
            match_level("make the speakers a lot louder", &levels),
            Some(2)
        );
        assert!(needs_meaning_choice("drop the volume to a whisper"));
        assert!(needs_meaning_choice("make the speakers quite a bit louder"));
        assert!(needs_meaning_choice("lift the speakers a fair bit"));
        assert!(!needs_meaning_choice("make the sound much louder"));
        assert!(!needs_meaning_choice("skip ahead a bit"));
    }
}
