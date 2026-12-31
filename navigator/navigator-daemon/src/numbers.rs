//! Explicit numbers, scanned once before the walk. Vague words are not numbers.

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub grammar: &'static str,
    pub seconds: Option<f64>,
    pub number: f64,
}

pub fn scan(transcript: &str) -> Vec<Hit> {
    let lower = transcript.to_ascii_lowercase();
    let words = tokenize(&lower);
    let mut hits = Vec::new();
    let mut index = 0;
    while index < words.len() {
        if let Some((hit, used)) = phrase_at(&words, index) {
            hits.extend(hit);
            index += used;
        } else {
            index += 1;
        }
    }
    hits
}

pub fn take(hits: &mut Vec<Hit>, grammar: &str) -> Option<Hit> {
    let index = hits.iter().position(|hit| hit.grammar == grammar)?;
    Some(hits.remove(index))
}

struct Word {
    text: String,
}

fn tokenize(text: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == ':' || ch == '.' || ch == '%' {
            current.push(ch);
        } else if !current.is_empty() {
            words.push(Word { text: current });
            current = String::new();
        }
    }
    if !current.is_empty() {
        words.push(Word { text: current });
    }
    words
}

fn phrase_at(words: &[Word], index: usize) -> Option<(Vec<Hit>, usize)> {
    let joined = words[index..]
        .iter()
        .take(3)
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    if joined.starts_with("half an hour") {
        return Some((duration_and_position(1800.0), 3));
    }
    if words[index].text == "a" {
        if words.get(index + 1).map(|word| word.text.as_str()) == Some("minute") {
            return Some((duration_and_position(60.0), 2));
        }
        if words.get(index + 1).map(|word| word.text.as_str()) == Some("second") {
            return Some((duration_and_position(1.0), 2));
        }
        return None;
    }
    if let Some(seconds) = clock(&words[index].text) {
        return Some((
            vec![Hit {
                grammar: "position",
                seconds: Some(seconds),
                number: seconds,
            }],
            1,
        ));
    }
    if let Some((value, suffix)) = attached(&words[index].text) {
        return Some((unit_hits(value, suffix)?, 1));
    }
    if let Some(value) = bare_decimal(&words[index].text) {
        let next = words.get(index + 1).map(|word| word.text.as_str());
        if next.is_none_or(|unit| unit_hits(1.0, unit).is_none()) {
            return Some((
                vec![Hit {
                    grammar: "unit_interval",
                    seconds: None,
                    number: value,
                }],
                1,
            ));
        }
    }
    let (value, used) = number_at(words, index)?;
    if let Some(unit) = words.get(index + used) {
        if let Some(hits) = unit_hits(value, &unit.text) {
            return Some((hits, used + 1));
        }
    }
    if value.fract() == 0.0 && (0.0..=10000.0).contains(&value) {
        let mut hits = vec![Hit {
            grammar: "bare",
            seconds: None,
            number: value,
        }];
        let before = index > 0 && words[index - 1].text == "workspace";
        let after = words
            .get(index + used)
            .is_some_and(|word| word.text == "workspace");
        if before || after {
            hits.push(Hit {
                grammar: "workspace",
                seconds: None,
                number: value,
            });
        }
        return Some((hits, used));
    }
    None
}

fn attached(text: &str) -> Option<(f64, &'static str)> {
    let (head, suffix) = match (text.strip_suffix('%'), text.strip_suffix('x')) {
        (Some(head), _) => (head, "%"),
        (_, Some(head)) => (head, "x"),
        (None, None) => return None,
    };
    if head.parse::<f64>().is_ok() && head.chars().any(|ch| ch.is_ascii_digit()) {
        Some((head.parse().ok()?, suffix))
    } else {
        None
    }
}

fn bare_decimal(text: &str) -> Option<f64> {
    let rest = text.strip_prefix("0.")?;
    if rest.is_empty() || !rest.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn duration_and_position(seconds: f64) -> Vec<Hit> {
    vec![
        Hit {
            grammar: "duration",
            seconds: Some(seconds),
            number: seconds,
        },
        Hit {
            grammar: "position",
            seconds: Some(seconds),
            number: seconds,
        },
    ]
}

fn unit_hits(value: f64, unit: &str) -> Option<Vec<Hit>> {
    let seconds = match unit {
        "second" | "seconds" | "sec" | "secs" => Some(value),
        "minute" | "minutes" | "min" | "mins" => Some(value * 60.0),
        "hour" | "hours" => Some(value * 3600.0),
        _ => None,
    };
    if let Some(seconds) = seconds {
        return Some(duration_and_position(seconds));
    }
    if unit == "percent" || unit == "%" {
        let mut hits = vec![
            Hit {
                grammar: "percent",
                seconds: None,
                number: value,
            },
            Hit {
                grammar: "unit_interval",
                seconds: None,
                number: value / 100.0,
            },
        ];
        if unit == "percent" {
            hits.push(Hit {
                grammar: "position",
                seconds: None,
                number: value / 100.0,
            });
        }
        return Some(hits);
    }
    if unit == "x" {
        return Some(vec![Hit {
            grammar: "multiplier",
            seconds: None,
            number: value,
        }]);
    }
    None
}

fn clock(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() == 3 {
        let hours: f64 = parts[0].parse().ok()?;
        let minutes: f64 = parts[1].parse().ok()?;
        let seconds: f64 = parts[2].parse().ok()?;
        if minutes >= 60.0 || seconds >= 60.0 {
            return None;
        }
        return Some(hours * 3600.0 + minutes * 60.0 + seconds);
    }
    if parts.len() == 2 {
        let minutes: f64 = parts[0].parse().ok()?;
        let seconds: f64 = parts[1].parse().ok()?;
        if seconds >= 60.0 || parts[1].len() != 2 {
            return None;
        }
        return Some(minutes * 60.0 + seconds);
    }
    None
}

fn number_at(words: &[Word], index: usize) -> Option<(f64, usize)> {
    let text = words[index].text.as_str();
    if let Ok(value) = text.parse::<f64>() {
        if text.chars().any(|ch| ch.is_ascii_digit()) {
            return Some((value, 1));
        }
    }
    spoken(words, index)
}

fn spoken(words: &[Word], index: usize) -> Option<(f64, usize)> {
    let first = word_value(&words[index].text)?;
    if (20.0..100.0).contains(&first) && (first as u64).is_multiple_of(10) {
        if let Some(second) = words.get(index + 1).and_then(|word| word_value(&word.text)) {
            if (1.0..10.0).contains(&second) {
                return Some((first + second, 2));
            }
        }
    }
    if let Some(next) = words.get(index + 1) {
        if next.text == "hundred" && (1.0..10.0).contains(&first) {
            return Some((first * 100.0, 2));
        }
    }
    if words[index].text == "hundred" {
        return Some((100.0, 1));
    }
    Some((first, 1))
}

pub fn small_integer(word: &str) -> Option<u32> {
    if word.chars().any(|ch| ch.is_ascii_digit()) {
        if let Ok(value) = word.parse::<u32>() {
            return (1..=10).contains(&value).then_some(value);
        }
    }
    let value = word_value(word)?;
    (value.fract() == 0.0 && (1.0..=10.0).contains(&value)).then_some(value as u32)
}

fn word_value(word: &str) -> Option<f64> {
    Some(match word {
        "zero" => 0.0,
        "one" | "first" => 1.0,
        "two" | "second" => 2.0,
        "three" | "third" => 3.0,
        "four" | "fourth" => 4.0,
        "five" | "fifth" => 5.0,
        "six" | "sixth" => 6.0,
        "seven" | "seventh" => 7.0,
        "eight" | "eighth" => 8.0,
        "nine" | "ninth" => 9.0,
        "ten" | "tenth" => 10.0,
        "eleven" | "eleventh" => 11.0,
        "twelve" => 12.0,
        "thirteen" => 13.0,
        "fourteen" => 14.0,
        "fifteen" => 15.0,
        "sixteen" => 16.0,
        "seventeen" => 17.0,
        "eighteen" => 18.0,
        "nineteen" => 19.0,
        "twenty" => 20.0,
        "thirty" => 30.0,
        "forty" => 40.0,
        "fifty" => 50.0,
        "sixty" => 60.0,
        "seventy" => 70.0,
        "eighty" => 80.0,
        "ninety" => 90.0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(&'static str, f64)> {
        scan(text)
            .into_iter()
            .map(|hit| (hit.grammar, hit.number))
            .collect()
    }

    #[test]
    fn worked_phrases_keep_numbers_and_drop_vague_words() {
        assert!(kinds("skip 30 seconds").contains(&("duration", 30.0)));
        assert!(kinds("rewind 10 seconds").contains(&("duration", 10.0)));
        assert!(kinds("set volume to 40 percent").contains(&("percent", 40.0)));
        assert!(kinds("set volume to 30").contains(&("bare", 30.0)));
        assert!(kinds("go to workspace 5").contains(&("workspace", 5.0)));
        assert!(kinds("take me to the fifth workspace").contains(&("workspace", 5.0)));
        assert!(kinds("take me to the first workspace").contains(&("workspace", 1.0)));
        assert!(kinds("take me to the second workspace").contains(&("workspace", 2.0)));
        assert!(kinds("the second workspace").contains(&("bare", 2.0)));
        assert!(kinds("the second workspace").contains(&("workspace", 2.0)));
        assert!(kinds("a second").contains(&("duration", 1.0)));
        assert!(!kinds("a second").iter().any(|hit| hit.0 == "bare"));
        assert!(kinds("skip 2 minutes").contains(&("duration", 120.0)));
        assert!(kinds("skip ahead a bit").is_empty());
        assert!(kinds("volume up").is_empty());
        assert!(kinds("a bit louder").is_empty());
        assert!(kinds("go to near the end").is_empty());
        assert!(kinds("half an hour").contains(&("duration", 1800.0)));
        assert!(kinds("a minute").contains(&("duration", 60.0)));
        assert!(kinds("a second").contains(&("duration", 1.0)));
        assert_eq!(kinds("1:30"), vec![("position", 90.0)]);
        assert!(kinds("40%").contains(&("percent", 40.0)));
        assert!(!kinds("40%").iter().any(|hit| hit.0 == "position"));
    }
}
