//! Live window and player candidates. Titles are not labels.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub label: String,
    pub token: String,
}

#[derive(Debug, Clone)]
struct Window {
    address: String,
    class: String,
    workspace: String,
}

pub fn windows(lines: &[String]) -> Vec<Candidate> {
    let mut rows = Vec::new();
    for line in lines {
        let cleaned: String = line.chars().filter(|ch| !ch.is_control()).collect();
        if let Some(window) = parse_window(&cleaned) {
            rows.push(window);
        }
    }
    rows.sort_by(|left, right| {
        left.class
            .cmp(&right.class)
            .then(left.workspace.cmp(&right.workspace))
            .then(left.address.cmp(&right.address))
    });
    let mut seen = Vec::new();
    let mut tokens = Vec::new();
    for row in rows {
        if seen.iter().any(|class: &String| class == &row.class) {
            continue;
        }
        seen.push(row.class.clone());
        tokens.push(row.class);
    }
    label_tokens(&tokens, false)
}

pub fn players(names: &[String]) -> Vec<Candidate> {
    let mut kept: Vec<String> = names
        .iter()
        .filter(|name| token_ok(name))
        .cloned()
        .collect();
    kept.sort();
    kept.dedup();
    label_tokens(&kept, true)
}

fn parse_window(line: &str) -> Option<Window> {
    let mut parts = line.splitn(4, ' ');
    let address = parts.next()?.to_string();
    let class = parts.next()?.to_string();
    let workspace = parts.next()?.to_string();
    if !address_ok(&address) || !token_ok(&class) || workspace.is_empty() {
        return None;
    }
    Some(Window {
        address,
        class,
        workspace,
    })
}

fn address_ok(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("0x") else {
        return false;
    };
    !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_hexdigit())
}

pub fn token_ok(token: &str) -> bool {
    let mut chars = token.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '-')
}

fn label_tokens(tokens: &[String], force_player_shape: bool) -> Vec<Candidate> {
    let mut labels = Vec::new();
    for token in tokens {
        let mut label = if force_player_shape {
            player_label(token)
        } else {
            window_label(token)
        };
        if labels.iter().any(|existing: &String| existing == &label) {
            let mut suffix = 2;
            loop {
                let next = format!("{label}-{suffix}");
                if !labels.iter().any(|existing| existing == &next) {
                    label = cut_label(&next);
                    break;
                }
                suffix += 1;
            }
        }
        labels.push(label);
    }
    tokens
        .iter()
        .zip(labels)
        .map(|(token, label)| Candidate {
            label,
            token: token.clone(),
        })
        .collect()
}

fn window_label(class: &str) -> String {
    let lower = class.to_ascii_lowercase();
    if lower
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        && !lower.is_empty()
        && lower.chars().next().unwrap().is_ascii_alphanumeric()
    {
        return cut_label(&lower);
    }
    player_label(class)
}

fn player_label(name: &str) -> String {
    let mut label = String::new();
    for ch in name.to_ascii_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            label.push(ch);
        } else {
            label.push('-');
        }
    }
    if label.is_empty() || !label.chars().next().unwrap().is_ascii_alphanumeric() {
        label.insert(0, 'p');
    }
    cut_label(&label)
}

fn cut_label(label: &str) -> String {
    label.chars().take(32).collect()
}

pub fn whole_word(transcript: &str, token: &str) -> bool {
    let needle = token.to_ascii_lowercase();
    transcript.split_whitespace().any(|word| {
        let trimmed = word.trim_matches(|ch: char| {
            !ch.is_ascii_alphanumeric() && ch != '_' && ch != '.' && ch != '-'
        });
        trimmed.eq_ignore_ascii_case(&needle)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_keep_one_class_and_drop_titles() {
        let rows = windows(&[
            "0x10 firefox 2 Browser title".into(),
            "0x11 firefox 1 other title".into(),
            "0x12 -bad 1 title".into(),
            "noise".into(),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].token, "firefox");
        assert_eq!(rows[0].label, "firefox");
        assert!(!rows[0].label.contains("title"));
    }
}
