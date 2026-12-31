#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QKind {
    Noul,
    Choice,
    Score,
}

impl QKind {
    pub fn as_str(self) -> &'static str {
        match self {
            QKind::Noul => "noul",
            QKind::Choice => "choice",
            QKind::Score => "score",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChoiceOpt {
    pub label: &'static str,
    pub description: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateSpec {
    Transcript(&'static str),
    Branch {
        item: &'static str,
        previous: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchQuestion {
    pub id: &'static str,
    pub kind: QKind,
    pub instructions: &'static str,
    pub state: StateSpec,
    pub options: Vec<ChoiceOpt>,
    pub levels: Vec<&'static str>,
    pub counts_toward_bar: bool,
    pub source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Traversal {
    pub utterance: &'static str,
    pub source: &'static str,
    pub hops: Vec<BenchQuestion>,
}

pub fn latency_questions() -> Vec<BenchQuestion> {
    vec![
        BenchQuestion {
            id: "noul",
            kind: QKind::Noul,
            instructions: "Does `item` belong on the same branch as `previous`?",
            state: StateSpec::Branch {
                item: "playback.playerctl.position.seconds.plus.seek-forward",
                previous: "playback.playerctl.position.seconds.minus.seek-back",
            },
            options: Vec::new(),
            levels: Vec::new(),
            counts_toward_bar: true,
            source: "docs/ROADMAP.md; docs/GRAPH-BUILD-EVAL.md shared-branch noul; action ids are the worked seek examples",
        },
        choice(
            "choice-2",
            "Which applications does `transcript` ask for?",
            "open the browser",
            &[
                ("browser", Some("Open the browser")),
                ("none", Some("none of these")),
            ],
            false,
            "docs/LAYA-TRAVERSAL.md worked example open the browser; choice:2 is that label plus none",
        ),
        choice(
            "choice-4",
            "Which volume does `transcript` ask for?",
            "turn the volume up",
            &[
                ("raise", None),
                ("lower", None),
                ("mute", None),
                ("none", None),
            ],
            true,
            "docs/ROADMAP.md choice of four labels",
        ),
        choice(
            "choice-5",
            "Which area does `transcript` ask for?",
            "volume up",
            &[
                ("apps", Some("Open an application")),
                ("media", Some("Control playback")),
                ("volume", Some("Change the volume")),
                ("windows", Some("Focus or close an open window")),
                ("none", Some("none of these")),
            ],
            false,
            "docs/GRAPH-RULES.md area template; groups named by the worked examples, plus none",
        ),
        choice(
            "choice-6",
            "Which area does `transcript` ask for?",
            "skip ahead a bit",
            &root_groups(),
            false,
            "docs/GRAPH-RULES.md root taxonomy; utterance is the worked example skip ahead a bit",
        ),
        BenchQuestion {
            id: "score",
            kind: QKind::Score,
            instructions: "How much volume does `transcript` ask for?",
            state: StateSpec::Transcript("turn the volume up"),
            options: Vec::new(),
            levels: vec!["a little", "some", "a lot", "much louder"],
            counts_toward_bar: true,
            source: "docs/ROADMAP.md volume_nudge_up levels; the same instructions are the worked example a bit louder",
        },
    ]
}

pub fn worked_traversal() -> Traversal {
    let utterance = "skip ahead a bit";
    Traversal {
        utterance,
        source: "docs/LAYA-TRAVERSAL.md worked example skip ahead a bit, walked with the docs/GRAPH-RULES.md tree for this inventory",
        hops: vec![
            choice(
                "hop-1",
                "Which area does `transcript` ask for?",
                utterance,
                &root_groups(),
                false,
                "root taxonomy choice, topic area",
            ),
            choice(
                "hop-2",
                "Which media does `transcript` ask for?",
                utterance,
                &[
                    ("seek-back", Some("Seek backward")),
                    ("seek-forward", Some("Seek forward")),
                    ("jump", Some("Jump to a position")),
                    ("none", Some("none of these")),
                ],
                false,
                "playback entity choice",
            ),
            BenchQuestion {
                id: "hop-3",
                kind: QKind::Score,
                instructions: "How much seek does `transcript` ask for?",
                state: StateSpec::Transcript(utterance),
                options: Vec::new(),
                levels: vec![
                    "a little",
                    "a bit",
                    "a while",
                    "a long way",
                    "a very long way",
                ],
                counts_toward_bar: false,
                source: "seek_forward levels from the inventory",
            },
        ],
    }
}

pub fn serving_thresholds() -> Vec<(&'static str, f64)> {
    vec![
        ("choice:2", 0.80),
        ("choice:3-5", 0.75),
        ("choice:6-10", 0.85),
        ("choice:11+", 0.95),
        ("score:2", 0.80),
        ("score:3-5", 0.75),
        ("score:6-10", 0.85),
        ("score:11+", 0.95),
        ("noul:2", 0.80),
        ("default", 0.85),
    ]
}

/// Earliest label among those that share the maximum probability after rounding to 4 decimals.
pub fn earliest_max_label(labels: &[&str], probabilities: &[f64]) -> Option<String> {
    if labels.is_empty() || labels.len() != probabilities.len() {
        return None;
    }
    let mut best = f64::NEG_INFINITY;
    let mut winner = None;
    for (label, probability) in labels.iter().zip(probabilities.iter()) {
        let rounded = (probability * 10_000.0).round() / 10_000.0;
        if rounded > best {
            best = rounded;
            winner = Some((*label).to_string());
        }
    }
    winner
}

/// Nearest level index. An equal distance snaps to the lower index. Out of range clamps.
pub fn snap_level(score: f64, level_count: usize) -> usize {
    if level_count == 0 || !score.is_finite() {
        return 0;
    }
    let last = (level_count - 1) as f64;
    let clamped = score.clamp(0.0, last);
    let lower = clamped.floor() as usize;
    let upper = clamped.ceil() as usize;
    if (upper as f64 - clamped) < (clamped - lower as f64) {
        upper.min(level_count - 1)
    } else {
        lower.min(level_count - 1)
    }
}

fn root_groups() -> [(&'static str, Option<&'static str>); 6] {
    [
        ("apps", Some("Open an application")),
        ("display", Some("Change the display")),
        ("media", Some("Control playback")),
        ("volume", Some("Change the volume")),
        ("windows", Some("Focus or close an open window")),
        ("none", Some("none of these")),
    ]
}

fn choice(
    id: &'static str,
    instructions: &'static str,
    transcript: &'static str,
    options: &[(&'static str, Option<&'static str>)],
    counts_toward_bar: bool,
    source: &'static str,
) -> BenchQuestion {
    BenchQuestion {
        id,
        kind: QKind::Choice,
        instructions,
        state: StateSpec::Transcript(transcript),
        options: options
            .iter()
            .map(|(label, description)| ChoiceOpt {
                label,
                description: *description,
            })
            .collect(),
        levels: Vec::new(),
        counts_toward_bar,
        source,
    }
}
