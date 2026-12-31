//! Fast word list. Provenance is `user`, `laya`, `external`, or `generated`.

use std::collections::BTreeSet;

use navigator_extract::Inventory;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub phrase: String,
    pub action_id: String,
    pub kind: String,
    pub provenance: String,
}

/// Handwritten paraphrases used to live here. Laya does not write phrases, and
/// this crate does not mix its own phrasing with the outside model's. The
/// outside model authors phrases at build time (`ai::authored_words`). The
/// inventory's own phrases stay, with collisions removed.

fn dedup_words(words: &mut Vec<Word>) {
    words.sort_by(|left, right| {
        (&left.phrase, &left.action_id).cmp(&(&right.phrase, &right.action_id))
    });
    words.dedup_by(|left, right| left.phrase == right.phrase && left.action_id == right.action_id);
}

/// Inventory phrases only. A phrase that names two actions is removed.
/// The outside model adds its own phrases on top of this list at build time.
pub fn runtime_words(inventory: &Inventory) -> Vec<Word> {
    let mut words = words_from_inventory(inventory);
    let mut owners: std::collections::BTreeMap<String, BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for word in &words {
        owners
            .entry(word.phrase.clone())
            .or_default()
            .insert(word.action_id.clone());
    }
    words.retain(|word| owners.get(&word.phrase).is_some_and(|ids| ids.len() == 1));
    dedup_words(&mut words);
    words
}

pub fn words_from_inventory(inventory: &Inventory) -> Vec<Word> {
    let mut out = Vec::new();
    for action in &inventory.actions {
        let Some(phrases) = &action.phrases else {
            continue;
        };
        for item in &phrases.items {
            let phrase = item.trim().to_ascii_lowercase();
            if phrase.is_empty() {
                continue;
            }
            out.push(Word {
                phrase,
                action_id: action.id.clone(),
                kind: if item.split_whitespace().count() == 1 {
                    "keyword".into()
                } else {
                    "trigger".into()
                },
                provenance: "generated".into(),
            });
        }
        if action
            .argv_view()
            .iter()
            .any(|part| part.contains("{workspace}"))
        {
            out.push(Word {
                phrase: "workspace".into(),
                action_id: action.id.clone(),
                kind: "number".into(),
                provenance: "generated".into(),
            });
        }
    }
    out.sort_by(|left, right| {
        (&left.phrase, &left.action_id, &left.provenance).cmp(&(
            &right.phrase,
            &right.action_id,
            &right.provenance,
        ))
    });
    out.dedup();
    out
}

/// `accepted` is the set of `(phrase, action id)` a Laya `noul` answered yes.
/// Those entries become provenance `laya`. A no drops the generated candidate.
/// `None` in the set means Laya was not asked, and the generated entry stays.
pub fn apply_laya(
    words: Vec<Word>,
    asked: &BTreeSet<(String, String)>,
    accepted: &BTreeSet<(String, String)>,
) -> Vec<Word> {
    words
        .into_iter()
        .filter_map(|mut word| {
            let key = (word.phrase.clone(), word.action_id.clone());
            if !asked.contains(&key) {
                return Some(word);
            }
            if accepted.contains(&key) {
                word.provenance = "laya".into();
                Some(word)
            } else {
                None
            }
        })
        .collect()
}

/// The user seed wins when it names a different action for the same phrase.
pub fn merge_words(mut generated: Vec<Word>, seed: Vec<Word>) -> Vec<Word> {
    let seed_keys: Vec<(String, String)> = seed
        .iter()
        .map(|word| (word.phrase.clone(), word.action_id.clone()))
        .collect();
    generated.retain(|word| {
        if word.provenance == "user" {
            return true;
        }
        !seed_keys
            .iter()
            .any(|(phrase, action)| phrase == &word.phrase && action != &word.action_id)
    });
    generated.extend(seed);
    generated.sort_by(|left, right| {
        (&left.phrase, &left.provenance, &left.action_id).cmp(&(
            &right.phrase,
            &right.provenance,
            &right.action_id,
        ))
    });
    generated.dedup();
    generated
}

pub fn best_match<'a>(transcript: &str, words: &'a [Word]) -> Option<&'a Word> {
    let text = transcript.to_ascii_lowercase();
    let spoken: Vec<&str> = text
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut hits: Vec<&Word> = words
        .iter()
        .filter(|word| phrase_hit(&spoken, &word.phrase))
        .collect();
    if hits.is_empty() {
        return None;
    }
    let longest = hits
        .iter()
        .map(|word| word.phrase.split_whitespace().count())
        .max()
        .unwrap_or(0);
    hits.retain(|word| word.phrase.split_whitespace().count() == longest);
    hits.sort_by_key(|word| provenance_rank(&word.provenance));
    let best_rank = provenance_rank(&hits[0].provenance);
    hits.retain(|word| provenance_rank(&word.provenance) == best_rank);
    let action = &hits[0].action_id;
    if hits.iter().any(|word| &word.action_id != action) {
        None
    } else {
        Some(hits[0])
    }
}

pub fn words_json(words: &[Word]) -> String {
    let rows: Vec<Value> = words
        .iter()
        .map(|word| {
            json!({
                "phrase": word.phrase,
                "action_id": word.action_id,
                "kind": word.kind,
                "provenance": word.provenance,
            })
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&rows).unwrap_or_else(|_| "[]".into());
    text.push('\n');
    text
}

pub fn parse_words(text: &str) -> Result<Vec<Word>, String> {
    let rows: Vec<Value> = serde_json::from_str(text).map_err(|err| format!("word list: {err}"))?;
    let mut out = Vec::new();
    for row in rows {
        let phrase = row
            .get("phrase")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let action_id = row
            .get("action_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let kind = row
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("trigger")
            .to_string();
        let provenance = row
            .get("provenance")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if phrase.is_empty() || action_id.is_empty() {
            return Err("word list entry needs a phrase and an action_id".into());
        }
        if !matches!(
            provenance.as_str(),
            "laya" | "external" | "generated" | "user"
        ) {
            return Err(format!("unknown provenance {provenance}"));
        }
        out.push(Word {
            phrase,
            action_id,
            kind,
            provenance,
        });
    }
    Ok(out)
}

fn phrase_hit(spoken: &[&str], phrase: &str) -> bool {
    let parts: Vec<&str> = phrase.split_whitespace().collect();
    if parts.is_empty() {
        return false;
    }
    parts
        .iter()
        .all(|part| spoken.iter().any(|word| word == part))
}

fn provenance_rank(provenance: &str) -> u8 {
    match provenance {
        "user" => 0,
        "laya" => 1,
        "external" => 2,
        "generated" => 3,
        _ => 9,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(phrase: &str, action: &str, provenance: &str) -> Word {
        Word {
            phrase: phrase.into(),
            action_id: action.into(),
            kind: "trigger".into(),
            provenance: provenance.into(),
        }
    }

    #[test]
    fn runtime_words_do_not_carry_handwritten_idioms() {
        let inventory =
            navigator_extract::parse_inventory(include_str!("../tests/fixtures/reference_host.json"))
                .unwrap();
        let words = runtime_words(&inventory);
        assert!(words.iter().all(|word| word.phrase != "crank it up"));
        assert!(words.iter().all(|word| word.phrase != "turn it up"));
        assert!(words.iter().all(|word| word.phrase != "volume up"));
        assert!(words.iter().all(|word| word.provenance == "generated"));
    }

    #[test]
    fn the_user_seed_beats_a_conflicting_laya_phrase() {
        let words = vec![
            word("volume up", "mute", "laya"),
            word("volume up", "raise", "user"),
        ];
        let hit = best_match("volume up", &words).unwrap();
        assert_eq!(hit.action_id, "raise");
        assert_eq!(hit.provenance, "user");
    }

    #[test]
    fn a_longer_phrase_beats_a_shorter_one() {
        let words = vec![
            word("focus", "focus-app", "laya"),
            word("focus left", "focus-left", "generated"),
        ];
        let hit = best_match("focus left", &words).unwrap();
        assert_eq!(hit.action_id, "focus-left");
    }

    #[test]
    fn the_same_phrase_for_two_actions_at_one_rank_matches_nothing() {
        let words = vec![
            word("close", "kill", "laya"),
            word("close", "close-app", "laya"),
        ];
        assert!(best_match("close this", &words).is_none());
    }
}
