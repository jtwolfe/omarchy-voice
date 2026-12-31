//! One request walks one graph. Explicit numbers are applied before a score call.

use std::process::Command;

use navigator_extract::{Action, Inventory, ScoreSlot, Vet};
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::engine::{ChoiceOption, Fault, NavigatorEngine};
use crate::focus::{self, ActiveWindow, FocusPolicy};
use crate::live::{self, Candidate};
use crate::numbers::{self, Hit};
use crate::score::{format_amount, format_fraction, round4, snap_bucket};

#[derive(Debug, Deserialize)]
struct RequestLine {
    v: u32,
    normalized: String,
    #[serde(default)]
    raw: Option<String>,
    #[serde(default)]
    windows: Option<Vec<String>>,
    #[serde(default)]
    players: Option<Vec<String>>,
    #[serde(default)]
    duration_seconds: Option<f64>,
    #[serde(default)]
    active_window: Option<ActiveWindow>,
    #[serde(default)]
    pending: Option<Pending>,
}

#[derive(Debug, Deserialize, Clone)]
struct Pending {
    kind: String,
    #[serde(default)]
    options: Vec<Offer>,
}

struct Request {
    normalized: String,
    windows: Option<Vec<String>>,
    players: Option<Vec<String>>,
    duration_seconds: Option<f64>,
    active_window: Option<ActiveWindow>,
    pending: Option<Pending>,
}

#[derive(Serialize)]
struct Response {
    v: u32,
    disposition: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    argv: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirm: Option<String>,
    /// `navigator` when the argv comes from the navigator action table.
    /// The voice hook spawns it without the omarchy vet allowlist.
    #[serde(skip_serializing_if = "Option::is_none")]
    table: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<Vec<Offer>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outside: Option<bool>,
    trace: Vec<Trace>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Offer {
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    argv: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirm: Option<String>,
}

#[derive(Serialize)]
struct Trace {
    node: String,
    qtype: &'static str,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer_confidence: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    abstention: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    abstention_threshold: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    act_probability: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    margin: Option<f64>,
}

pub fn answer_line(
    inventory: &Inventory,
    graph: &Value,
    engine: &dyn NavigatorEngine,
    vet: &dyn Vet,
    line: &str,
) -> String {
    answer_line_with(inventory, graph, engine, vet, line, &FocusPolicy::default())
}

pub fn answer_line_with(
    inventory: &Inventory,
    graph: &Value,
    engine: &dyn NavigatorEngine,
    vet: &dyn Vet,
    line: &str,
    policy: &FocusPolicy,
) -> String {
    let request = match parse_request(line) {
        Ok(request) => request,
        Err(reason) => return line_of(handoff(reason, None, Vec::new())),
    };
    if let Some(pending) = &request.pending {
        return line_of(resolve_pending(
            inventory, graph, engine, vet, &request, policy, pending,
        ));
    }
    if let Some(reason) = crate::route::refusal(&request.normalized, &inventory.actions) {
        return line_of(handoff(reason, None, Vec::new()));
    }
    if let Some(hit) = switch_hit(&request, &inventory.actions) {
        return line_of(Response {
            v: 1,
            disposition: "act",
            reason: None,
            action_id: Some(hit.id),
            argv: Some(hit.argv),
            confirm: Some(hit.confirm),
            table: hit.table,
            prompt: None,
            options: None,
            outside: None,
            trace: vec![Trace {
                node: "switch".into(),
                qtype: "choice",
                label: hit.label,
                source: Some("transcript".into()),
                answer_confidence: None,
                abstention: None,
                abstention_threshold: None,
                act_probability: None,
                margin: None,
            }],
        });
    }
    let mut hits = numbers::scan(&request.normalized);
    let mut walk = Walk {
        inventory,
        graph,
        engine,
        vet,
        request: &request,
        policy,
        hits: &mut hits,
        window: None,
        player: None,
        amount: None,
        trace: Vec::new(),
        seen: 0,
        sliced: false,
    };
    let response = match graph
        .get("root")
        .and_then(Value::as_str)
        .unwrap_or("abstain")
    {
        "abstain" => handoff("abstain", None, Vec::new()),
        root => match walk.step(root) {
            Stop::Act(action)
                if crate::route::relative_seek(&action.argv)
                    && !crate::route::seek_authorized(&request.normalized) =>
            {
                finish_unsure(inventory, &request, policy, walk.trace)
            }
            Stop::Act(action) => present_act(action, walk.trace),
            Stop::Clarify { left, right } => clarify_response(left, right, walk.trace),
            Stop::Handoff { reason, argv } => {
                if reason == "low_confidence" || reason == "abstain" {
                    finish_unsure(inventory, &request, policy, walk.trace)
                } else {
                    handoff(reason, argv, walk.trace)
                }
            }
        },
    };
    line_of(response)
}

fn parse_request(line: &str) -> Result<Request, &'static str> {
    let parsed: RequestLine = serde_json::from_str(line.trim()).map_err(|_| "engine")?;
    if parsed.v != 1 {
        return Err("engine");
    }
    let chars = parsed.normalized.chars().count();
    if !(1..=500).contains(&chars) {
        return Err("engine");
    }
    if parsed
        .raw
        .as_ref()
        .is_some_and(|raw| raw.chars().count() > 500)
    {
        return Err("engine");
    }
    Ok(Request {
        normalized: parsed.normalized,
        windows: parsed.windows,
        players: parsed.players,
        duration_seconds: parsed.duration_seconds,
        active_window: parsed.active_window,
        pending: parsed.pending,
    })
}

struct Walk<'a> {
    inventory: &'a Inventory,
    graph: &'a Value,
    engine: &'a dyn NavigatorEngine,
    vet: &'a dyn Vet,
    request: &'a Request,
    policy: &'a FocusPolicy,
    hits: &'a mut Vec<Hit>,
    window: Option<String>,
    player: Option<String>,
    amount: Option<String>,
    trace: Vec<Trace>,
    seen: usize,
    sliced: bool,
}

struct Acted {
    id: String,
    argv: Vec<String>,
    confirm: String,
    table: Option<String>,
}

enum Stop {
    Act(Acted),
    Clarify {
        left: Offer,
        right: Offer,
    },
    Handoff {
        reason: &'static str,
        argv: Option<Vec<String>>,
    },
}

impl Walk<'_> {
    fn step(&mut self, id: &str) -> Stop {
        self.seen += 1;
        if self.seen > 4 {
            return Stop::Handoff {
                reason: "engine",
                argv: None,
            };
        }
        let Some(node) = self.graph.get("nodes").and_then(|nodes| nodes.get(id)) else {
            return Stop::Handoff {
                reason: "engine",
                argv: None,
            };
        };
        match node.get("type").and_then(Value::as_str) {
            Some("choice") if node.get("catalog").is_some() => self.catalog_choice(id, node),
            Some("choice") if node.get("options").is_some() => self.list_choice(id, node),
            Some("choice") => self.live_choice(id, node),
            Some("score") => self.score_node(id, node),
            Some("leaf") => self.leaf(node),
            _ => Stop::Handoff {
                reason: "engine",
                argv: None,
            },
        }
    }

    fn list_choice(&mut self, id: &str, node: &Value) -> Stop {
        let options = list_options(node);
        if let Some(label) = self.transcript_label(&options) {
            self.trace.push(Trace {
                node: id.to_string(),
                qtype: "choice",
                label: label.clone(),
                source: Some("transcript".into()),
                answer_confidence: None,
                abstention: None,
                abstention_threshold: None,
                act_probability: None,
                margin: None,
            });
            let target = options
                .iter()
                .find(|option| option.label == label)
                .map(|option| option.target.clone())
                .unwrap_or_default();
            return self.follow(&label, &target);
        }
        self.choose(id, node_question(node), &options, false)
    }

    fn transcript_label(&self, options: &[Offered]) -> Option<String> {
        let mut groups = Vec::new();
        for option in options {
            if option.label == "none" || option.target.is_empty() || option.target == "abstain" {
                continue;
            }
            let ids = descendant_ids(self.graph, &option.target);
            let matched: Vec<Action> = self
                .inventory
                .actions
                .iter()
                .filter(|action| ids.iter().any(|id| id == &action.id))
                .cloned()
                .collect();
            groups.push((option.label.clone(), matched));
        }
        let all: Vec<Action> = groups
            .iter()
            .flat_map(|(_, actions)| actions.clone())
            .collect();
        if let Some(preferred) = crate::route::prefer(&self.request.normalized, &all) {
            let hits: Vec<&str> = groups
                .iter()
                .filter(|(_, actions)| actions.iter().any(|action| action.id == preferred.id))
                .map(|(label, _)| label.as_str())
                .collect();
            if hits.len() == 1 {
                return Some(hits[0].to_string());
            }
        }
        if let Some(label) = level_option(&self.request.normalized, self.inventory, &groups) {
            return Some(label);
        }
        if let Some(label) = bare_direction(&self.request.normalized, &groups) {
            return Some(label);
        }
        named_option(&self.request.normalized, &groups)
    }

    fn choose(
        &mut self,
        node: &str,
        question: &str,
        options: &[Offered],
        live_slice: bool,
    ) -> Stop {
        let asked: Vec<ChoiceOption> = options
            .iter()
            .map(|option| ChoiceOption {
                label: option.label.clone(),
                description: option.description.clone(),
            })
            .collect();
        let answer = match self
            .engine
            .choice(question, &asked, &self.request.normalized)
        {
            Ok(answer) => answer,
            Err(Fault::Timeout) => {
                return Stop::Handoff {
                    reason: "timeout",
                    argv: None,
                }
            }
            Err(Fault::Engine(_)) => {
                return Stop::Handoff {
                    reason: "engine",
                    argv: None,
                }
            }
        };
        let label = match earliest(options, &answer.probabilities) {
            Some(label) => label,
            None => {
                return Stop::Handoff {
                    reason: "engine",
                    argv: None,
                }
            }
        };
        let values: Vec<f64> = answer
            .probabilities
            .iter()
            .map(|(_, probability)| *probability)
            .collect();
        let (confidence, margin, gate) = crate::score::choice_gate(&values);
        let abstention = if gate { "passed" } else { "abstained" };
        let model_yes = answer.act_probability.is_finite() && answer.act_probability >= 0.5;
        let strong = confidence >= crate::score::ACT_FLOOR
            && margin + f64::EPSILON >= crate::score::ACT_MARGIN;
        let passed = gate && model_yes && strong;
        self.trace.push(Trace {
            node: node.to_string(),
            qtype: "choice",
            label: label.clone(),
            source: None,
            answer_confidence: finite_some(confidence),
            abstention: Some(abstention.to_string()),
            abstention_threshold: Some(crate::score::CHOICE_FLOOR),
            act_probability: finite_some(answer.act_probability),
            margin: Some(margin),
        });
        if !passed {
            if !live_slice {
                if let Some((left, right)) = close_pair(options, &answer.probabilities) {
                    return Stop::Clarify { left, right };
                }
            }
            return Stop::Handoff {
                reason: if live_slice {
                    "unbound_slot"
                } else {
                    "low_confidence"
                },
                argv: None,
            };
        }
        if live_slice {
            return Stop::Act(Acted {
                id: label,
                argv: Vec::new(),
                confirm: String::new(),
                table: None,
            });
        }
        let target = options
            .iter()
            .find(|option| option.label == label)
            .map(|option| option.target.clone())
            .unwrap_or_default();
        if crate::route::blocks_launch(&self.request.normalized)
            && option_is_launch(self.graph, self.inventory, &target)
        {
            return Stop::Handoff {
                reason: "abstain",
                argv: None,
            };
        }
        self.follow(&label, &target)
    }

    fn follow(&mut self, label: &str, target: &str) -> Stop {
        if label == "none" || target == "abstain" {
            return Stop::Handoff {
                reason: "abstain",
                argv: None,
            };
        }
        if target.is_empty() {
            return Stop::Handoff {
                reason: "engine",
                argv: None,
            };
        }
        self.step(target)
    }

    fn live_choice(&mut self, id: &str, node: &Value) -> Stop {
        let from = node
            .get("options_from")
            .and_then(Value::as_str)
            .unwrap_or("");
        let candidates = match from {
            "open_windows" => {
                let lines = self.request.windows.clone().unwrap_or_else(host_windows);
                live::windows(&lines)
            }
            "mpris_players" => {
                let names = self.request.players.clone().unwrap_or_else(host_players);
                live::players(&names)
            }
            _ => {
                return Stop::Handoff {
                    reason: "engine",
                    argv: None,
                }
            }
        };
        if candidates.is_empty() {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        }
        let matched: Vec<&Candidate> = candidates
            .iter()
            .filter(|candidate| live::whole_word(&self.request.normalized, &candidate.token))
            .collect();
        if matched.is_empty() && from == "open_windows" && names_a_window(&self.request.normalized)
        {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        }
        if matched.len() == 1 {
            let candidate = matched[0];
            self.bind(from, &candidate.token);
            self.trace.push(Trace {
                node: id.to_string(),
                qtype: "choice",
                label: candidate.token.clone(),
                source: Some("transcript".into()),
                answer_confidence: None,
                abstention: None,
                abstention_threshold: None,
                act_probability: None,
                margin: None,
            });
            let target = node
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("abstain");
            return self.step(target);
        }
        let chosen = if candidates.len() > 5 {
            if self.sliced {
                return Stop::Handoff {
                    reason: "engine",
                    argv: None,
                };
            }
            self.sliced = true;
            let slices: Vec<Vec<Candidate>> = candidates
                .chunks(5)
                .take(5)
                .map(|chunk| chunk.to_vec())
                .collect();
            let slice_options: Vec<Offered> = slices
                .iter()
                .map(|chunk| {
                    let label = live_slice_label(chunk);
                    Offered {
                        description: chunk
                            .iter()
                            .map(|candidate| candidate.label.clone())
                            .collect::<Vec<_>>()
                            .join("; "),
                        target: label.clone(),
                        label,
                    }
                })
                .chain(std::iter::once(none_option()))
                .collect();
            let picked = self.choose(
                &format!("live/{from}"),
                node_question(node),
                &slice_options,
                true,
            );
            let label = match picked {
                Stop::Act(acted) => acted.id,
                other => return other,
            };
            if label == "none" {
                return Stop::Handoff {
                    reason: "unbound_slot",
                    argv: None,
                };
            }
            let Some(chunk) = slices.iter().find(|chunk| live_slice_label(chunk) == label) else {
                return Stop::Handoff {
                    reason: "engine",
                    argv: None,
                };
            };
            let entity: Vec<Offered> = chunk
                .iter()
                .map(|candidate| Offered {
                    label: candidate.label.clone(),
                    description: candidate.label.clone(),
                    target: candidate.label.clone(),
                })
                .chain(std::iter::once(none_option()))
                .collect();
            let picked = self.choose(
                &format!("live/{from}/{label}"),
                node_question(node),
                &entity,
                true,
            );
            match picked {
                Stop::Act(acted) => acted.id,
                other => return other,
            }
        } else {
            let options: Vec<Offered> = candidates
                .iter()
                .map(|candidate| Offered {
                    label: candidate.label.clone(),
                    description: candidate.label.clone(),
                    target: candidate.token.clone(),
                })
                .chain(std::iter::once(none_option()))
                .collect();
            match self.choose(id, node_question(node), &options, true) {
                Stop::Act(acted) => acted.id,
                other => return other,
            }
        };
        if chosen == "none" {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        }
        let Some(candidate) = candidates
            .iter()
            .find(|candidate| candidate.label == chosen)
        else {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        };
        self.bind(from, &candidate.token);
        let target = node
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("abstain");
        self.step(target)
    }

    fn bind(&mut self, from: &str, token: &str) {
        if from == "open_windows" {
            self.window = Some(token.to_string());
        } else {
            self.player = Some(token.to_string());
        }
    }

    fn score_node(&mut self, id: &str, node: &Value) -> Stop {
        let slot_name = node.get("slot").and_then(Value::as_str).unwrap_or("");
        let Some(slot) = self
            .inventory
            .score_slots
            .iter()
            .find(|slot| slot.name == slot_name)
        else {
            return Stop::Handoff {
                reason: "engine",
                argv: None,
            };
        };
        if let Some(hit) = take_explicit(self.hits, slot, &self.request.normalized) {
            match explicit_token(slot, &hit, self.duration()) {
                Some(token) => {
                    self.amount = Some(token.clone());
                    self.trace.push(Trace {
                        node: id.to_string(),
                        qtype: "score",
                        label: token,
                        source: Some("transcript".into()),
                        answer_confidence: None,
                        abstention: None,
                        abstention_threshold: None,
                        act_probability: None,
                        margin: None,
                    });
                    let target = node.get("target").and_then(Value::as_str).unwrap_or("");
                    return self.step(target);
                }
                None => {
                    return Stop::Handoff {
                        reason: "unbound_slot",
                        argv: None,
                    }
                }
            }
        }
        if crate::score::needs_meaning_choice(&self.request.normalized) {
            return self.meaning_level(id, node, slot);
        }
        if crate::score::binds_smallest_step(slot_name, &self.request.normalized) {
            let buckets: Vec<f64> = slot.buckets.iter().map(|bucket| bucket.0).collect();
            if let Some(bucket) = buckets.first().copied() {
                let token = bucket_token(slot, bucket, self.duration());
                if !token.is_empty() {
                    self.amount = Some(token.clone());
                    self.trace.push(Trace {
                        node: id.to_string(),
                        qtype: "score",
                        label: token,
                        source: Some("transcript".into()),
                        answer_confidence: None,
                        abstention: None,
                        abstention_threshold: None,
                        act_probability: None,
                        margin: None,
                    });
                    let target = node.get("target").and_then(Value::as_str).unwrap_or("");
                    return self.step(target);
                }
            }
        }
        let levels = slot.levels.clone();
        if let Some(index) = crate::score::match_level(&self.request.normalized, &levels) {
            let buckets: Vec<f64> = slot.buckets.iter().map(|bucket| bucket.0).collect();
            if let Some(bucket) = buckets.get(index).copied() {
                let token = bucket_token(slot, bucket, self.duration());
                if token.is_empty() {
                    return Stop::Handoff {
                        reason: "unbound_slot",
                        argv: None,
                    };
                }
                self.amount = Some(token.clone());
                self.trace.push(Trace {
                    node: id.to_string(),
                    qtype: "score",
                    label: token,
                    source: Some("transcript".into()),
                    answer_confidence: None,
                    abstention: None,
                    abstention_threshold: None,
                    act_probability: None,
                    margin: None,
                });
                let target = node.get("target").and_then(Value::as_str).unwrap_or("");
                return self.step(target);
            }
        }
        if !crate::score::has_amount_words(&self.request.normalized) {
            return self.default_amount(id, node, slot);
        }
        let answer = match self
            .engine
            .score(node_question(node), &levels, &self.request.normalized)
        {
            Ok(answer) => answer,
            Err(Fault::Timeout) => {
                return Stop::Handoff {
                    reason: "timeout",
                    argv: None,
                }
            }
            Err(Fault::Engine(_)) => {
                return Stop::Handoff {
                    reason: "engine",
                    argv: None,
                }
            }
        };
        let limit = crate::score::SCORE_FLOOR;
        let confidence = round4(answer.answer_confidence);
        let abstention = passed_gate(confidence, limit);
        let passed = abstention == "passed"
            && answer.act_probability.is_finite()
            && answer.act_probability >= 0.5;
        let buckets: Vec<f64> = slot.buckets.iter().map(|bucket| bucket.0).collect();
        // An amount was spoken. A weak score must not fall back to the 5% step.
        let token = if passed {
            Some(bucket_token(
                slot,
                snap_bucket(answer.score, &buckets),
                self.duration(),
            ))
        } else {
            None
        };
        let source = if passed { "model" } else { "abstained" };
        if let Some(token) = token.clone() {
            self.trace.push(Trace {
                node: id.to_string(),
                qtype: "score",
                label: token,
                source: Some(source.into()),
                answer_confidence: finite_some(confidence),
                abstention: Some(abstention.to_string()),
                abstention_threshold: Some(limit),
                act_probability: finite_some(answer.act_probability),
                margin: None,
            });
        }
        let Some(token) = token else {
            return Stop::Handoff {
                reason: "low_confidence",
                argv: None,
            };
        };
        if token.is_empty() {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        }
        self.amount = Some(token);
        let target = node.get("target").and_then(Value::as_str).unwrap_or("");
        self.step(target)
    }

    /// Ask Laya which size the wording means. The labels are positions on the
    /// scale. The inventory level strings are not shown: a louder phrase shares
    /// the word "louder" with the largest level, and that overlap was picking it.
    /// A weak answer does not pick a bucket.
    fn meaning_level(&mut self, id: &str, node: &Value, slot: &ScoreSlot) -> Stop {
        let places = scale_places(slot.levels.len());
        let mut asked: Vec<ChoiceOption> = places
            .iter()
            .map(|place| ChoiceOption {
                label: place.clone(),
                description: place.clone(),
            })
            .collect();
        asked.push(ChoiceOption {
            label: "none".into(),
            description: "none of these amounts".into(),
        });
        let answer = match self.engine.choice(
            "How large is the change? The direction is already decided, so choose only the size.",
            &asked,
            &self.request.normalized,
        ) {
            Ok(answer) => answer,
            Err(Fault::Timeout) => {
                return Stop::Handoff {
                    reason: "timeout",
                    argv: None,
                }
            }
            Err(Fault::Engine(_)) => {
                return Stop::Handoff {
                    reason: "engine",
                    argv: None,
                }
            }
        };
        let options: Vec<Offered> = asked
            .iter()
            .map(|option| Offered {
                label: option.label.clone(),
                description: option.description.clone(),
                target: String::new(),
            })
            .collect();
        let Some(label) = earliest(&options, &answer.probabilities) else {
            return Stop::Handoff {
                reason: "engine",
                argv: None,
            };
        };
        let values: Vec<f64> = answer
            .probabilities
            .iter()
            .map(|(_, probability)| *probability)
            .collect();
        let (confidence, margin, gate) = crate::score::choice_gate(&values);
        let strong = confidence >= crate::score::ACT_FLOOR
            && margin + f64::EPSILON >= crate::score::ACT_MARGIN;
        let passed = gate
            && answer.act_probability.is_finite()
            && answer.act_probability >= 0.5
            && strong
            && label != "none";
        self.trace.push(Trace {
            node: id.to_string(),
            qtype: "choice",
            label: label.clone(),
            source: Some("meaning".into()),
            answer_confidence: finite_some(confidence),
            abstention: Some(if passed { "passed" } else { "abstained" }.into()),
            abstention_threshold: Some(crate::score::ACT_FLOOR),
            act_probability: finite_some(answer.act_probability),
            margin: Some(margin),
        });
        if !passed {
            return Stop::Handoff {
                reason: "low_confidence",
                argv: None,
            };
        }
        let Some(index) = places.iter().position(|place| place == &label) else {
            return Stop::Handoff {
                reason: "low_confidence",
                argv: None,
            };
        };
        let buckets: Vec<f64> = slot.buckets.iter().map(|bucket| bucket.0).collect();
        let Some(bucket) = buckets.get(index).copied() else {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        };
        let token = bucket_token(slot, bucket, self.duration());
        if token.is_empty() {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        }
        self.amount = Some(token);
        let target = node.get("target").and_then(Value::as_str).unwrap_or("");
        self.step(target)
    }

    fn default_amount(&mut self, id: &str, node: &Value, slot: &ScoreSlot) -> Stop {
        let token = slot
            .default
            .as_ref()
            .map(|default| bucket_token(slot, default.0, self.duration()));
        let Some(token) = token.filter(|token| !token.is_empty()) else {
            return Stop::Handoff {
                reason: "low_confidence",
                argv: None,
            };
        };
        self.trace.push(Trace {
            node: id.to_string(),
            qtype: "score",
            label: token.clone(),
            source: Some("default".into()),
            answer_confidence: None,
            abstention: None,
            abstention_threshold: None,
            act_probability: None,
            margin: None,
        });
        self.amount = Some(token);
        let target = node.get("target").and_then(Value::as_str).unwrap_or("");
        self.step(target)
    }

    fn duration(&self) -> Option<f64> {
        if let Some(duration) = self.request.duration_seconds {
            return Some(duration);
        }
        host_duration(self.player.as_deref())
    }

    fn catalog_choice(&mut self, id: &str, node: &Value) -> Stop {
        let ids: Vec<&str> = node
            .get("catalog")
            .and_then(Value::as_array)
            .map(|rows| rows.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let actions: Vec<Action> = self
            .inventory
            .actions
            .iter()
            .filter(|action| ids.iter().any(|item| *item == action.id))
            .cloned()
            .collect();
        let Some(chosen) = crate::route::prefer(&self.request.normalized, &actions) else {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        };
        let chosen_id = chosen.id.clone();
        self.trace.push(Trace {
            node: id.to_string(),
            qtype: "choice",
            label: chosen.label.clone(),
            source: Some("transcript".into()),
            answer_confidence: None,
            abstention: None,
            abstention_threshold: None,
            act_probability: None,
            margin: None,
        });
        let Some(action) = self
            .inventory
            .actions
            .iter()
            .find(|action| action.id == chosen_id)
        else {
            return Stop::Handoff {
                reason: "engine",
                argv: None,
            };
        };
        self.act(action)
    }

    fn leaf(&mut self, node: &Value) -> Stop {
        let id = node.get("action_id").and_then(Value::as_str).unwrap_or("");
        let Some(action) = self.inventory.actions.iter().find(|action| action.id == id) else {
            return Stop::Handoff {
                reason: "engine",
                argv: None,
            };
        };
        self.act(action)
    }

    fn act(&mut self, action: &Action) -> Stop {
        let templated = action.argv.is_none();
        let argv = match fill(action) {
            Ok(argv) => self.substitute(&argv),
            Err(()) => {
                return Stop::Handoff {
                    reason: "unbound_slot",
                    argv: None,
                }
            }
        };
        let Some(argv) = argv else {
            return Stop::Handoff {
                reason: "unbound_slot",
                argv: None,
            };
        };
        let seconds = self
            .hits
            .iter()
            .find(|hit| hit.grammar == "duration")
            .map(|hit| hit.number);
        let argv = match self.focused_keys(action, argv, seconds) {
            Ok(argv) => argv,
            Err(reason) => return Stop::Handoff { reason, argv: None },
        };
        let navigator_table = action.table.as_deref() == Some("navigator");
        if templated && !navigator_table {
            match self.vet.check(&argv) {
                Ok(None) => {}
                Ok(Some(_)) => {
                    return Stop::Handoff {
                        reason: "vet",
                        argv: Some(argv),
                    }
                }
                Err(_) => {
                    return Stop::Handoff {
                        reason: "engine",
                        argv: None,
                    }
                }
            }
        }
        Stop::Act(Acted {
            id: action.id.clone(),
            argv,
            confirm: action.confirm.clone(),
            table: action.table.clone(),
        })
    }

    fn substitute(&self, argv: &[String]) -> Option<Vec<String>> {
        let mut out = Vec::new();
        for part in argv {
            let mut text = part.clone();
            if text.contains("{seconds}") || text.contains("{level}") {
                out.push(self.amount.clone()?);
                continue;
            }
            if text.contains("{window}") {
                text = text.replace("{window}", self.window.as_ref()?);
            }
            if text.contains("{workspace}") {
                let number = crate::route::spoken_workspace(&self.request.normalized)?;
                let mut token = number.to_string();
                match self.workspace_class() {
                    Ok(None) => {}
                    Ok(Some(class)) => token = format!("{token},class:{class}"),
                    Err(()) => return None,
                }
                text = text.replace("{workspace}", &token);
            }
            if text.contains("{player}") {
                text = text.replace("{player}", self.player.as_ref()?);
            }
            out.push(text);
        }
        Some(out)
    }

    fn focused_keys(
        &self,
        action: &Action,
        argv: Vec<String>,
        seconds: Option<f64>,
    ) -> Result<Vec<String>, &'static str> {
        if !focus::injects_into_window(&argv) {
            return Ok(argv);
        }
        let window = self
            .request
            .active_window
            .clone()
            .unwrap_or_else(focus::read_active_window);
        if !focus::key_injection_allowed(&argv, &window) {
            return Err("target_not_focused");
        }
        let Some(key) = focus::focused_window_key(action) else {
            return Ok(argv);
        };
        let seek = matches!(key.to_ascii_lowercase().as_str(), "left" | "right");
        let Some(seconds) = seconds.filter(|_| seek) else {
            return Ok(argv);
        };
        let presses = self.policy.presses(seconds).ok_or("too_many_presses")?;
        if presses > self.policy.max_presses {
            return Err("too_many_presses");
        }
        if presses <= 1 {
            return Ok(argv);
        }
        let tool = argv.first().map(String::as_str).unwrap_or("wtype");
        if tool != "wtype" {
            return Ok(argv);
        }
        Ok(focus::repeat_key(&key, presses))
    }

    fn workspace_class(&self) -> Result<Option<String>, ()> {
        let Some(name) = spoken_class(&self.request.normalized)? else {
            return Ok(None);
        };
        let lines = self.request.windows.clone().unwrap_or_else(host_windows);
        let candidates = live::windows(&lines);
        let hits: Vec<_> = candidates
            .iter()
            .filter(|candidate| {
                candidate.token.eq_ignore_ascii_case(&name)
                    || candidate.label.eq_ignore_ascii_case(&name)
            })
            .collect();
        if hits.len() == 1 {
            Ok(Some(hits[0].token.clone()))
        } else {
            Err(())
        }
    }
}

fn level_option(
    transcript: &str,
    inventory: &Inventory,
    groups: &[(String, Vec<Action>)],
) -> Option<String> {
    let mut hits = Vec::new();
    for (label, actions) in groups {
        let matched = actions.iter().any(|action| {
            action.score.as_deref().is_some_and(|name| {
                inventory.score_slots.iter().any(|slot| {
                    slot.name == name
                        && crate::score::match_level(transcript, &slot.levels).is_some()
                })
            })
        });
        if matched {
            hits.push(label.clone());
        }
    }
    if hits.len() == 1 {
        hits.pop()
    } else {
        None
    }
}

fn bare_direction(transcript: &str, groups: &[(String, Vec<Action>)]) -> Option<String> {
    if crate::score::has_amount_words(transcript) {
        return None;
    }
    let text = transcript.to_ascii_lowercase();
    let words: Vec<&str> = text
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    // Bare "up" and "down" are not volume. "spin up a terminal" must not raise it.
    let up = words
        .iter()
        .any(|word| matches!(*word, "louder" | "higher" | "crank" | "raise"));
    let down = words
        .iter()
        .any(|word| matches!(*word, "quieter" | "lower" | "dimmer" | "decrease"));
    if up == down {
        return None;
    }
    let want = if up { "raise" } else { "lower" };
    let mut hits = Vec::new();
    for (label, actions) in groups {
        if actions.iter().any(|action| {
            action.score.is_none() && action.label == want && action.group == "volume"
        }) {
            hits.push(label.clone());
        }
    }
    if hits.len() == 1 {
        hits.pop()
    } else {
        None
    }
}

fn option_is_launch(graph: &Value, inventory: &Inventory, target: &str) -> bool {
    if target.is_empty() || target == "abstain" {
        return false;
    }
    let ids = descendant_ids(graph, target);
    let actions: Vec<_> = inventory
        .actions
        .iter()
        .filter(|action| ids.iter().any(|id| id == &action.id))
        .collect();
    !actions.is_empty() && actions.iter().all(|action| action.group == "applications")
}

fn named_option(transcript: &str, groups: &[(String, Vec<Action>)]) -> Option<String> {
    let text = transcript.to_ascii_lowercase();
    let words: Vec<&str> = text
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let hits: Vec<&str> = groups
        .iter()
        .filter(|(label, _)| label.len() >= 4 && words.iter().any(|word| *word == label.as_str()))
        .map(|(label, _)| label.as_str())
        .collect();
    if hits.len() == 1 {
        Some(hits[0].to_string())
    } else {
        None
    }
}

fn names_a_window(transcript: &str) -> bool {
    !matches!(spoken_class(transcript), Ok(None))
}

fn spoken_class(transcript: &str) -> Result<Option<String>, ()> {
    const STOP: &[&str] = &[
        "the",
        "a",
        "an",
        "this",
        "that",
        "it",
        "to",
        "my",
        "please",
        "window",
        "focused",
        "active",
        "make",
        "move",
        "send",
        "put",
        "slide",
        "onto",
        "workspace",
        "left",
        "right",
        "up",
        "down",
        "of",
        "on",
        "me",
        "go",
        "take",
    ];
    let text = transcript.to_ascii_lowercase();
    let names: Vec<String> = text
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .filter(|word| word.len() >= 3 && !STOP.contains(word))
        .filter(|word| crate::numbers::small_integer(word).is_none())
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        Ok(None)
    } else if names.len() == 1 {
        Ok(Some(names[0].clone()))
    } else {
        Err(())
    }
}

fn fill(action: &Action) -> Result<Vec<String>, ()> {
    if let Some(argv) = &action.argv {
        return Ok(argv.clone());
    }
    action.argv_template.clone().ok_or(())
}

struct Offered {
    label: String,
    description: String,
    target: String,
}

fn list_options(node: &Value) -> Vec<Offered> {
    node.get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|option| Offered {
            label: option
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            description: option
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            target: option
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
        .collect()
}

fn live_slice_label(chunk: &[Candidate]) -> String {
    let Some(first) = chunk.first() else {
        return "windows".to_string();
    };
    let last = chunk.last().unwrap_or(first);
    let raw = if first.label == last.label {
        first.label.clone()
    } else {
        format!("{}-{}", first.label, last.label)
    };
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "windows".to_string()
    } else {
        trimmed.chars().take(32).collect()
    }
}

fn none_option() -> Offered {
    Offered {
        label: "none".into(),
        description: "none of these".into(),
        target: "abstain".into(),
    }
}

fn node_question(node: &Value) -> &str {
    node.get("question").and_then(Value::as_str).unwrap_or("")
}

fn earliest(options: &[Offered], probabilities: &[(String, f64)]) -> Option<String> {
    let mut best = f64::NEG_INFINITY;
    let mut winner = None;
    for option in options {
        let probability = probabilities
            .iter()
            .find(|(label, _)| label == &option.label)
            .map(|(_, probability)| *probability)
            .unwrap_or(0.0);
        let rounded = round4(probability);
        if rounded > best {
            best = rounded;
            winner = Some(option.label.clone());
        }
    }
    winner
}

fn descendant_ids(graph: &Value, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(graph: &Value, id: &str, out: &mut Vec<String>) {
        let Some(node) = graph.get("nodes").and_then(|nodes| nodes.get(id)) else {
            return;
        };
        if let Some(action) = node.get("action_id").and_then(Value::as_str) {
            out.push(action.to_string());
        }
        if let Some(catalog) = node.get("catalog").and_then(Value::as_array) {
            for action in catalog {
                if let Some(action) = action.as_str() {
                    out.push(action.to_string());
                }
            }
        }
        if let Some(target) = node.get("target").and_then(Value::as_str) {
            if target != "abstain" {
                walk(graph, target, out);
            }
        }
        if let Some(options) = node.get("options").and_then(Value::as_array) {
            for option in options {
                if let Some(target) = option.get("target").and_then(Value::as_str) {
                    if target != "abstain" {
                        walk(graph, target, out);
                    }
                }
            }
        }
    }
    walk(graph, id, &mut out);
    out
}

fn take_explicit(hits: &mut Vec<Hit>, slot: &ScoreSlot, transcript: &str) -> Option<Hit> {
    if let Some(hit) = numbers::take(hits, &slot.explicit) {
        return Some(hit);
    }
    let lower = transcript.to_ascii_lowercase();
    let setting = lower.contains(" to ")
        || lower
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| word == "set" || word == "percent");
    if setting
        && !lower.contains("workspace")
        && matches!(
            slot.name.as_str(),
            "volume_absolute" | "brightness_absolute"
        )
    {
        return numbers::take(hits, "bare");
    }
    None
}

fn passed_gate(confidence: f64, limit: f64) -> &'static str {
    if !confidence.is_finite() {
        "unevaluated"
    } else if confidence >= limit {
        "passed"
    } else {
        "abstained"
    }
}

fn finite_some(value: f64) -> Option<f64> {
    value.is_finite().then_some(round4(value))
}

fn explicit_token(slot: &ScoreSlot, hit: &Hit, duration: Option<f64>) -> Option<String> {
    if slot.format == "fraction_of_duration" {
        let seconds = if let Some(seconds) = hit.seconds {
            seconds
        } else {
            hit.number * duration?
        };
        let clamped = seconds.clamp(slot.min.0, slot.max.0);
        return Some(format_amount("seconds_abs", clamped));
    }
    let value = hit.seconds.unwrap_or(hit.number);
    let clamped = value.clamp(slot.min.0, slot.max.0);
    Some(format_amount(&slot.format, clamped))
}

fn bucket_token(slot: &ScoreSlot, bucket: f64, duration: Option<f64>) -> String {
    if slot.format == "fraction_of_duration" {
        match duration {
            Some(duration) if duration > 0.0 => format_fraction(bucket, duration),
            _ => String::new(),
        }
    } else {
        format_amount(&slot.format, bucket)
    }
}

fn handoff(reason: &str, argv: Option<Vec<String>>, trace: Vec<Trace>) -> Response {
    Response {
        v: 1,
        disposition: "handoff",
        reason: Some(reason.to_string()),
        action_id: None,
        argv,
        confirm: None,
        table: None,
        prompt: None,
        options: None,
        outside: None,
        trace,
    }
}

fn present_act(action: Acted, trace: Vec<Trace>) -> Response {
    if is_destructive(&action.argv) {
        let spoken = action.confirm.trim().trim_end_matches('?');
        Response {
            v: 1,
            disposition: "confirm",
            reason: Some("destructive".into()),
            action_id: Some(action.id.clone()),
            argv: Some(action.argv.clone()),
            confirm: Some(action.confirm.clone()),
            table: action.table,
            prompt: Some(format!("Confirm: {spoken}?")),
            options: Some(vec![Offer {
                label: action.confirm,
                target: None,
                action_id: Some(action.id),
                argv: Some(action.argv),
                confirm: None,
            }]),
            outside: None,
            trace,
        }
    } else {
        act_response(action, trace)
    }
}

fn act_response(action: Acted, trace: Vec<Trace>) -> Response {
    Response {
        v: 1,
        disposition: "act",
        reason: None,
        action_id: Some(action.id),
        argv: Some(action.argv),
        confirm: Some(action.confirm),
        table: action.table,
        prompt: None,
        options: None,
        outside: None,
        trace,
    }
}

fn clarify_response(left: Offer, right: Offer, trace: Vec<Trace>) -> Response {
    let prompt = format!("Did you mean {} or {}?", left.label, right.label);
    Response {
        v: 1,
        disposition: "clarify",
        reason: Some("close".into()),
        action_id: None,
        argv: None,
        confirm: None,
        table: None,
        prompt: Some(prompt),
        options: Some(vec![left, right]),
        outside: None,
        trace,
    }
}

fn finish_unsure(
    inventory: &Inventory,
    request: &Request,
    _policy: &FocusPolicy,
    trace: Vec<Trace>,
) -> Response {
    let Some(outside) = crate::outside::current() else {
        return didnt_understand(trace, false);
    };
    let window = request
        .active_window
        .clone()
        .unwrap_or_else(focus::read_active_window);
    let prompt = navigator_graph::runtime_prompt_where(inventory, &request.normalized, |action| {
        let argv = action.argv_view();
        !focus::injects_into_window(argv) || focus::key_injection_allowed(argv, &window)
    });
    crate::server::emit_progress("One moment", outside.timeout_ms);
    let replied = navigator_graph::run_ai(&outside.argv, &prompt, outside.timeout_ms);
    let Some(text) = replied.ok() else {
        return didnt_understand(trace, true);
    };
    let Some(id) = navigator_graph::parse_runtime_action(&text) else {
        return didnt_understand(trace, true);
    };
    let Some(action) = inventory.actions.iter().find(|action| action.id == id) else {
        return didnt_understand(trace, true);
    };
    let Some(argv) = action.argv.clone() else {
        // A scored action still needs a level. Do not guess one from the model id.
        return didnt_understand(trace, true);
    };
    if focus::injects_into_window(&argv) && !focus::key_injection_allowed(&argv, &window) {
        let mut response = handoff("target_not_focused", None, trace);
        response.outside = Some(true);
        return response;
    }
    present_act(
        Acted {
            id: action.id.clone(),
            argv,
            confirm: action.confirm.clone(),
            table: action.table.clone(),
        },
        trace,
    )
}

fn didnt_understand(trace: Vec<Trace>, outside: bool) -> Response {
    Response {
        v: 1,
        disposition: "handoff",
        reason: Some("didnt_understand".into()),
        action_id: None,
        argv: None,
        confirm: None,
        table: None,
        prompt: Some("I didn't understand that".into()),
        options: None,
        outside: outside.then_some(true),
        trace,
    }
}

/// Closing a window is the dispatcher effect, in either Hyprland dialect.
/// `hl.dsp.window.close()` and `closewindow` are the same kind of action.
/// A process killer is destructive only when that program is the command.
fn is_destructive(argv: &[String]) -> bool {
    match navigator_extract::dispatch_verb(argv).as_deref() {
        Some("killactive" | "closewindow") => return true,
        Some(_) => return false,
        None => {}
    }
    if argv.first().map(String::as_str) == Some("omarchy-window")
        && argv.get(1).map(String::as_str) == Some("close")
    {
        return true;
    }
    let program = argv
        .first()
        .map(|part| part.rsplit('/').next().unwrap_or(part.as_str()))
        .unwrap_or("");
    matches!(program, "kill" | "pkill" | "quit")
}

fn close_pair(options: &[Offered], probabilities: &[(String, f64)]) -> Option<(Offer, Offer)> {
    let mut ranked: Vec<(f64, &Offered)> = options
        .iter()
        .filter(|option| option.label != "none" && option.target != "abstain")
        .map(|option| {
            let probability = probabilities
                .iter()
                .find(|(label, _)| label == &option.label)
                .map(|(_, probability)| *probability)
                .unwrap_or(0.0);
            (round4(probability), option)
        })
        .collect();
    ranked.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if ranked.len() < 2 {
        return None;
    }
    let (top, left) = ranked[0];
    let (second, right) = ranked[1];
    let margin = round4((top - second).max(0.0));
    if top >= crate::score::CLARIFY_FLOOR
        && second >= crate::score::CLARIFY_SECOND
        && margin + f64::EPSILON < crate::score::ACT_MARGIN
    {
        Some((offer_of(left), offer_of(right)))
    } else {
        None
    }
}

fn offer_of(option: &Offered) -> Offer {
    let label = if option.description.trim().is_empty() {
        option.label.clone()
    } else {
        option.description.clone()
    };
    Offer {
        label,
        target: Some(option.target.clone()).filter(|target| !target.is_empty()),
        action_id: None,
        argv: None,
        confirm: None,
    }
}

fn resolve_pending(
    inventory: &Inventory,
    graph: &Value,
    engine: &dyn NavigatorEngine,
    vet: &dyn Vet,
    request: &Request,
    policy: &FocusPolicy,
    pending: &Pending,
) -> Response {
    let words = pending_words(&request.normalized);
    let yes = affirmative(&words);
    let no = negative(&words);
    if pending.kind == "confirm" {
        if yes && !no {
            if let Some(option) = pending.options.first() {
                if let Some(argv) = &option.argv {
                    return act_response(
                        Acted {
                            id: option.action_id.clone().unwrap_or_default(),
                            argv: argv.clone(),
                            confirm: option
                                .confirm
                                .clone()
                                .unwrap_or_else(|| option.label.clone()),
                            table: None,
                        },
                        Vec::new(),
                    );
                }
            }
        }
        if no && !yes {
            return handoff("cancelled", None, Vec::new());
        }
        return didnt_understand(Vec::new(), false);
    }
    if pending.kind == "clarify" {
        let index = clarify_index(&request.normalized, &words, pending);
        if let Some(index) = index {
            if let Some(option) = pending.options.get(index) {
                if let Some(argv) = &option.argv {
                    return present_act(
                        Acted {
                            id: option.action_id.clone().unwrap_or_default(),
                            argv: argv.clone(),
                            confirm: option.label.clone(),
                            table: None,
                        },
                        Vec::new(),
                    );
                }
                if let Some(target) = &option.target {
                    let mut hits = numbers::scan(&request.normalized);
                    let mut walk = Walk {
                        inventory,
                        graph,
                        engine,
                        vet,
                        request,
                        policy,
                        hits: &mut hits,
                        window: None,
                        player: None,
                        amount: None,
                        trace: Vec::new(),
                        seen: 0,
                        sliced: false,
                    };
                    return match walk.step(target) {
                        Stop::Act(action) => present_act(action, walk.trace),
                        Stop::Clarify { left, right } => clarify_response(left, right, walk.trace),
                        Stop::Handoff { reason, argv } => {
                            if reason == "low_confidence" || reason == "abstain" {
                                finish_unsure(inventory, &request, policy, walk.trace)
                            } else {
                                handoff(reason, argv, walk.trace)
                            }
                        }
                    };
                }
            }
        }
        return didnt_understand(Vec::new(), false);
    }
    didnt_understand(Vec::new(), false)
}

fn scale_places(len: usize) -> Vec<String> {
    let raw: Vec<String> = (0..len)
        .map(|index| {
            if len <= 1 {
                "the step".to_string()
            } else if index == 0 {
                "smallest step".to_string()
            } else if index + 1 == len {
                "largest step".to_string()
            } else if index * 2 < len {
                "modest step".to_string()
            } else {
                "large step".to_string()
            }
        })
        .collect();
    let mut counts = std::collections::HashMap::<String, usize>::new();
    for label in &raw {
        *counts.entry(label.clone()).or_insert(0) += 1;
    }
    let mut seen = std::collections::HashMap::<String, usize>::new();
    raw.into_iter()
        .map(|label| {
            if counts.get(&label).copied().unwrap_or(0) <= 1 {
                label
            } else {
                let n = seen.entry(label.clone()).or_insert(0);
                *n += 1;
                format!("{label} {n}")
            }
        })
        .collect()
}

fn pending_words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

fn affirmative(words: &[String]) -> bool {
    words.iter().any(|word| {
        matches!(
            word.as_str(),
            "yes" | "yeah" | "yep" | "y" | "ok" | "okay" | "confirm"
        )
    }) || words
        .windows(2)
        .any(|pair| pair[0] == "do" && pair[1] == "it")
}

fn negative(words: &[String]) -> bool {
    words
        .iter()
        .any(|word| matches!(word.as_str(), "no" | "nope" | "cancel" | "dont"))
        || words.windows(2).any(|pair| {
            (pair[0] == "do" && pair[1] == "not") || (pair[0] == "don" && pair[1] == "t")
        })
}

fn clarify_index(text: &str, words: &[String], pending: &Pending) -> Option<usize> {
    let text = text.to_ascii_lowercase();
    if let Some(index) = pending.options.iter().position(|option| {
        let label = option.label.to_ascii_lowercase();
        !label.is_empty() && (text == label || words.iter().any(|word| word == &label))
    }) {
        return Some(index);
    }
    if words
        .iter()
        .any(|word| matches!(word.as_str(), "first" | "1"))
        || affirmative(words)
    {
        return Some(0);
    }
    if words
        .iter()
        .any(|word| matches!(word.as_str(), "second" | "2"))
    {
        return Some(1);
    }
    None
}

fn line_of(response: Response) -> String {
    let mut text = serde_json::to_string(&response).unwrap_or_else(|_| {
        "{\"v\":1,\"disposition\":\"handoff\",\"reason\":\"engine\",\"trace\":[]}".into()
    });
    text.push('\n');
    text
}

fn switch_hit(request: &Request, actions: &[Action]) -> Option<crate::route::SwitchAct> {
    let text = request.normalized.to_ascii_lowercase();
    let mentions_switch = text
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|word| word == "switch");
    if !mentions_switch {
        return None;
    }
    let lines = request.windows.clone().unwrap_or_else(host_windows);
    let classes: Vec<String> = live::windows(&lines)
        .into_iter()
        .map(|candidate| candidate.token)
        .collect();
    crate::route::switch_or_launch(&request.normalized, actions, &classes)
}

fn host_windows() -> Vec<String> {
    let mut command = Command::new("omarchy-window");
    command.arg("list");
    command_lines(&mut command)
}

fn host_players() -> Vec<String> {
    let mut command = Command::new("playerctl");
    command.arg("-l");
    command_lines(&mut command)
}

fn host_duration(player: Option<&str>) -> Option<f64> {
    let mut command = Command::new("playerctl");
    if let Some(player) = player {
        command.arg("-p").arg(player);
    }
    command.args(["metadata", "mpris:length"]);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let micros: f64 = text.trim().parse().ok()?;
    let seconds = (micros / 1_000_000.0).trunc();
    (seconds > 0.0).then_some(seconds)
}

fn command_lines(command: &mut Command) -> Vec<String> {
    let Ok(output) = command.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8(output.stdout)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{ChoiceScript, Fault, ScoreScript, ScriptedEngine};
    use crate::load::load_graph;
    use navigator_extract::{parse_inventory, AcceptVet};

    fn fixture() -> (Inventory, Value) {
        let inventory = parse_inventory(include_str!("../../eval/inventory.json")).unwrap();
        let graph = navigator_graph::build_reference(&inventory, navigator_graph::RULES.as_bytes())
            .unwrap();
        let value = load_graph(&inventory, &graph).unwrap();
        (inventory, value)
    }

    fn allow(argv: &[&[&str]]) -> AcceptVet {
        AcceptVet::new(
            argv.iter()
                .map(|item| item.iter().map(|part| (*part).to_string()).collect()),
            b"fixture-vet",
        )
    }

    fn ask(engine: &ScriptedEngine, vet: &AcceptVet, line: &str) -> Value {
        let (inventory, graph) = fixture();
        let text = answer_line(&inventory, &graph, engine, vet, line);
        serde_json::from_str(text.trim()).unwrap()
    }

    #[test]
    fn volume_up_is_the_raise_leaf() {
        let engine = ScriptedEngine::new(
            [
                Ok(ChoiceScript::win("volume")),
                Ok(ChoiceScript::win("raise")),
            ],
            [],
        );
        let value = ask(&engine, &allow(&[]), r#"{"v":1,"normalized":"volume up"}"#);
        assert_eq!(value["disposition"], "act");
        assert_eq!(
            value["argv"],
            serde_json::json!(["omarchy", "audio", "output", "volume", "raise"])
        );
        assert_eq!(value["confirm"], "Volume up");
    }

    #[test]
    fn skip_30_seconds_uses_the_transcript_and_does_not_score() {
        let engine = ScriptedEngine::new(
            [
                Ok(ChoiceScript::win("media")),
                Ok(ChoiceScript::win("seek-forward")),
            ],
            [],
        );
        let vet = allow(&[&["playerctl", "position", "30+"]]);
        let value = ask(&engine, &vet, r#"{"v":1,"normalized":"skip 30 seconds"}"#);
        assert_eq!(value["disposition"], "act");
        assert_eq!(
            value["argv"],
            serde_json::json!(["playerctl", "position", "30+"])
        );
        assert_eq!(value["trace"][2]["source"], "transcript");
        assert_eq!(value["trace"][2]["label"], "30+");
    }

    #[test]
    fn skip_ahead_a_bit_snaps_the_model_to_10_plus() {
        let engine = ScriptedEngine::new(
            [
                Ok(ChoiceScript::win("media")),
                Ok(ChoiceScript::win("seek-forward")),
            ],
            [Ok(ScoreScript::index(0.0))],
        );
        let vet = allow(&[&["playerctl", "position", "10+"]]);
        let value = ask(&engine, &vet, r#"{"v":1,"normalized":"skip ahead a bit"}"#);
        assert_eq!(
            value["argv"],
            serde_json::json!(["playerctl", "position", "10+"])
        );
        assert_eq!(value["trace"][2]["source"], "model");
    }

    #[test]
    fn near_the_end_needs_a_duration() {
        let engine = || {
            ScriptedEngine::new(
                [
                    Ok(ChoiceScript::win("media")),
                    Ok(ChoiceScript::win("jump")),
                ],
                [Ok(ScoreScript::index(5.0))],
            )
        };
        let vet = allow(&[&["playerctl", "position", "180"]]);
        let value = ask(
            &engine(),
            &vet,
            r#"{"v":1,"normalized":"go to near the end","duration_seconds":200}"#,
        );
        assert_eq!(
            value["argv"],
            serde_json::json!(["playerctl", "position", "180"])
        );
        let missing = ask(
            &engine(),
            &vet,
            r#"{"v":1,"normalized":"go to near the end","duration_seconds":0}"#,
        );
        assert_eq!(missing["reason"], "unbound_slot");
    }

    #[test]
    fn a_whole_word_window_binds_without_a_second_call() {
        let engine = ScriptedEngine::new([Ok(ChoiceScript::win("windows"))], []);
        let vet = allow(&[&["omarchy-window", "focus", "firefox"]]);
        let value = ask(
            &engine,
            &vet,
            r#"{"v":1,"normalized":"focus the firefox window","windows":["0x10 firefox 1 Browser"]}"#,
        );
        assert_eq!(
            value["argv"],
            serde_json::json!(["omarchy-window", "focus", "firefox"])
        );
        let bound = value["trace"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["label"] == "firefox")
            .unwrap();
        assert_eq!(bound["source"], "transcript");
    }

    #[test]
    fn a_refused_template_is_a_vet_handoff_that_keeps_the_argv() {
        let engine = ScriptedEngine::new(
            [
                Ok(ChoiceScript::win("volume")),
                Ok(ChoiceScript::win("set")),
            ],
            [],
        );
        let value = ask(
            &engine,
            &allow(&[]),
            r#"{"v":1,"normalized":"set volume to 40 percent"}"#,
        );
        assert_eq!(value["disposition"], "handoff");
        assert_eq!(value["reason"], "vet");
        assert_eq!(
            value["argv"],
            serde_json::json!(["omarchy", "audio", "output", "volume", "40%"])
        );
    }

    #[test]
    fn none_abstains_and_a_low_score_uses_the_default() {
        let abstain = ScriptedEngine::new([Ok(ChoiceScript::win("none"))], []);
        let value = ask(&abstain, &allow(&[]), r#"{"v":1,"normalized":"nothing"}"#);
        assert_eq!(value["reason"], "didnt_understand");
        assert_eq!(value["prompt"], "I didn't understand that");
        let quiet = ScriptedEngine::new(
            [
                Ok(ChoiceScript::win("volume")),
                Ok(ChoiceScript::win("nudge-up")),
            ],
            [Ok(ScoreScript {
                score: 0.0,
                answer_confidence: 0.1,
                act_probability: 0.1,
            })],
        );
        let vet = allow(&[&["omarchy", "audio", "output", "volume", "+5"]]);
        let value = ask(&quiet, &vet, r#"{"v":1,"normalized":"kindly"}"#);
        assert_eq!(
            value["argv"],
            serde_json::json!(["omarchy", "audio", "output", "volume", "+5"])
        );
        assert_eq!(value["trace"][2]["source"], "default");
        let spoken_engine = ScriptedEngine::new(
            [
                Ok(ChoiceScript::win("volume")),
                Ok(ChoiceScript::win("nudge-up")),
            ],
            [],
        );
        let spoken = ask(
            &spoken_engine,
            &vet,
            r#"{"v":1,"normalized":"a bit louder"}"#,
        );
        assert_eq!(
            spoken["argv"],
            serde_json::json!(["omarchy", "audio", "output", "volume", "+5"])
        );
        assert_eq!(spoken["trace"][2]["source"], "transcript");
    }

    #[test]
    fn set_volume_to_30_binds_the_bare_number() {
        let engine = ScriptedEngine::new([], []);
        let vet = allow(&[&["omarchy", "audio", "output", "volume", "30%"]]);
        let value = ask(&engine, &vet, r#"{"v":1,"normalized":"set volume to 30"}"#);
        assert_eq!(value["disposition"], "act");
        assert_eq!(
            value["argv"],
            serde_json::json!(["omarchy", "audio", "output", "volume", "30%"])
        );
        let trace = value["trace"].as_array().unwrap();
        assert_eq!(trace.last().unwrap()["source"], "transcript");
        assert_eq!(trace.last().unwrap()["label"], "30%");
    }

    #[test]
    fn reference_host_routes_the_required_phrases_without_the_model() {
        let inventory = parse_inventory(include_str!(
            "../../navigator-graph/tests/fixtures/reference_host.json"
        ))
        .unwrap();
        let graph = navigator_graph::build_reference(&inventory, navigator_graph::RULES.as_bytes())
            .unwrap();
        let value = load_graph(&inventory, &graph).unwrap();
        let cases = [
            (
                "volume up",
                serde_json::json!(["omarchy", "audio", "output", "volume", "raise"]),
            ),
            (
                "set volume to 30",
                serde_json::json!(["omarchy", "audio", "output", "volume", "30%"]),
            ),
            (
                "set volume to 40 percent",
                serde_json::json!(["omarchy", "audio", "output", "volume", "40%"]),
            ),
            ("pause netflix", serde_json::json!(["wtype", "-k", "space"])),
            (
                "open netflix",
                serde_json::json!(["omarchy-launch-webapp", "https://www.netflix.com"]),
            ),
            (
                "open spotify",
                serde_json::json!(["omarchy", "launch", "spotify"]),
            ),
            (
                "skip forward 30 seconds",
                serde_json::json!(["wtype", "-k", "Right", "-k", "Right", "-k", "Right"]),
            ),
            (
                "skip 30 seconds",
                serde_json::json!(["wtype", "-k", "Right", "-k", "Right", "-k", "Right"]),
            ),
            (
                "rewind 10 seconds",
                serde_json::json!(["wtype", "-k", "Left"]),
            ),
            (
                "go to workspace 5",
                serde_json::json!(["hyprctl", "dispatch", "workspace", "5"]),
            ),
            (
                "lock the screen",
                serde_json::json!(["omarchy", "system", "lock"]),
            ),
            (
                "make the screen brighter",
                serde_json::json!(["brightnessctl", "set", "5%+"]),
            ),
            (
                "turn it down a bit",
                serde_json::json!(["omarchy", "audio", "output", "volume", "-5"]),
            ),
            (
                "a bit louder",
                serde_json::json!(["omarchy", "audio", "output", "volume", "+5"]),
            ),
            (
                "make it much louder",
                serde_json::json!(["omarchy", "audio", "output", "volume", "+50"]),
            ),
            (
                "dim the screen",
                serde_json::json!(["brightnessctl", "set", "5%-"]),
            ),
            (
                "crank it up",
                serde_json::json!(["omarchy", "audio", "output", "volume", "raise"]),
            ),
            (
                "take me to the fifth workspace",
                serde_json::json!(["hyprctl", "dispatch", "workspace", "5"]),
            ),
            (
                "take me to the first workspace",
                serde_json::json!(["hyprctl", "dispatch", "workspace", "1"]),
            ),
            (
                "take me to the second workspace",
                serde_json::json!(["hyprctl", "dispatch", "workspace", "2"]),
            ),
            (
                "stop the show for a sec",
                serde_json::json!(["wtype", "-k", "space"]),
            ),
            (
                "can you put netflix on",
                serde_json::json!(["omarchy-launch-webapp", "https://www.netflix.com"]),
            ),
            (
                "open the browser",
                serde_json::json!(["gtk-launch", "chromium.desktop"]),
            ),
            (
                "launch the terminal",
                serde_json::json!(["gtk-launch", "foot.desktop"]),
            ),
            (
                "open libreoffice writer",
                serde_json::json!(["gtk-launch", "libreoffice-writer.desktop"]),
            ),
            (
                "open obsidian",
                serde_json::json!(["gtk-launch", "obsidian.desktop"]),
            ),
            (
                "start btop",
                serde_json::json!(["gtk-launch", "btop.desktop"]),
            ),
            (
                "move this window to workspace 3",
                serde_json::json!(["hyprctl", "dispatch", "movetoworkspace", "3"]),
            ),
            (
                "send it to the second workspace",
                serde_json::json!(["hyprctl", "dispatch", "movetoworkspacesilent", "2"]),
            ),
            (
                "close this",
                serde_json::json!(["hyprctl", "dispatch", "killactive"]),
            ),
            (
                "make it fullscreen",
                serde_json::json!(["hyprctl", "dispatch", "fullscreen"]),
            ),
            (
                "float this window",
                serde_json::json!(["hyprctl", "dispatch", "togglefloating"]),
            ),
            (
                "focus left",
                serde_json::json!(["hyprctl", "dispatch", "movefocus", "l"]),
            ),
        ];
        for (phrase, argv) in cases {
            let engine = ScriptedEngine::new(
                [],
                [Err(Fault::Engine(
                    "the score model should not be asked".into(),
                ))],
            );
            let vet = allow(&[&argv
                .as_array()
                .unwrap()
                .iter()
                .map(|part| part.as_str().unwrap())
                .collect::<Vec<_>>()]);
            let line = format!(
                r#"{{"v":1,"normalized":"{phrase}","active_window":{{"class":"google-chrome","title":"Netflix"}}}}"#
            );
            let answer = answer_line(&inventory, &value, &engine, &vet, &line);
            let parsed: Value = serde_json::from_str(answer.trim()).unwrap();
            let disposition = if phrase == "close this" {
                "confirm"
            } else {
                "act"
            };
            assert_eq!(parsed["disposition"], disposition, "{phrase}: {answer}");
            assert_eq!(parsed["argv"], argv, "{phrase}");
        }
        let engine = ScriptedEngine::new([], []);
        let missing = answer_line(
            &inventory,
            &value,
            &engine,
            &allow(&[]),
            r#"{"v":1,"normalized":"go to near the end","duration_seconds":200}"#,
        );
        let parsed: Value = serde_json::from_str(missing.trim()).unwrap();
        assert_eq!(parsed["reason"], "unsupported");
    }

    #[test]
    fn a_named_window_focuses_an_open_class_and_switch_launches_when_closed() {
        let inventory = parse_inventory(include_str!(
            "../../navigator-graph/tests/fixtures/reference_host.json"
        ))
        .unwrap();
        let graph = navigator_graph::build_reference(&inventory, navigator_graph::RULES.as_bytes())
            .unwrap();
        let value = load_graph(&inventory, &graph).unwrap();
        let open = r#"{"v":1,"normalized":"close spotify","windows":["0x11 spotify 1 Spotify"]}"#;
        let engine = ScriptedEngine::new(
            [],
            [Err(Fault::Engine(
                "the score model should not be asked".into(),
            ))],
        );
        let answer = answer_line(&inventory, &value, &engine, &allow(&[]), open);
        let parsed: Value = serde_json::from_str(answer.trim()).unwrap();
        assert_eq!(parsed["disposition"], "confirm", "{answer}");
        assert_eq!(
            parsed["argv"],
            serde_json::json!(["hyprctl", "dispatch", "closewindow", "class:spotify"])
        );
        assert!(parsed["prompt"]
            .as_str()
            .unwrap_or("")
            .starts_with("Confirm:"));
        let engine =
            ScriptedEngine::new([Err(Fault::Engine("switch must not ask laya".into()))], []);
        let closed = answer_line(
            &inventory,
            &value,
            &engine,
            &allow(&[]),
            r#"{"v":1,"normalized":"switch to netflix","windows":["0x11 spotify 1 Spotify"]}"#,
        );
        let parsed: Value = serde_json::from_str(closed.trim()).unwrap();
        assert_eq!(parsed["disposition"], "act", "{closed}");
        assert_eq!(parsed["argv"][0], "omarchy-launch-webapp");
        let open = answer_line(
            &inventory,
            &value,
            &ScriptedEngine::new([Err(Fault::Engine("switch must not ask laya".into()))], []),
            &allow(&[]),
            r#"{"v":1,"normalized":"switch to netflix","windows":["0x12 netflix 1 Netflix"]}"#,
        );
        let parsed: Value = serde_json::from_str(open.trim()).unwrap();
        assert_eq!(parsed["disposition"], "act", "{open}");
        assert_eq!(
            parsed["argv"],
            serde_json::json!(["hyprctl", "dispatch", "focuswindow", "class:netflix"])
        );
    }

    #[test]
    fn a_netflix_key_waits_until_netflix_is_focused() {
        let inventory = parse_inventory(include_str!(
            "../../navigator-graph/tests/fixtures/reference_host.json"
        ))
        .unwrap();
        let graph = navigator_graph::build_reference(&inventory, navigator_graph::RULES.as_bytes())
            .unwrap();
        let value = load_graph(&inventory, &graph).unwrap();
        let engine = ScriptedEngine::new([], []);
        let away = answer_line(
            &inventory,
            &value,
            &engine,
            &allow(&[]),
            r#"{"v":1,"normalized":"pause netflix","active_window":{"class":"kitty","title":"shell"}}"#,
        );
        let parsed: Value = serde_json::from_str(away.trim()).unwrap();
        assert_eq!(parsed["reason"], "target_not_focused");
        assert!(parsed.get("argv").is_none());
        let long = answer_line(
            &inventory,
            &value,
            &engine,
            &allow(&[]),
            r#"{"v":1,"normalized":"skip 10 minutes","active_window":{"title":"Netflix"}}"#,
        );
        let parsed: Value = serde_json::from_str(long.trim()).unwrap();
        assert_eq!(parsed["reason"], "too_many_presses");
        let two = answer_line(
            &inventory,
            &value,
            &engine,
            &allow(&[]),
            r#"{"v":1,"normalized":"skip 2 minutes","active_window":{"title":"Netflix"}}"#,
        );
        let parsed: Value = serde_json::from_str(two.trim()).unwrap();
        assert_eq!(parsed["disposition"], "act");
        assert_eq!(parsed["argv"].as_array().unwrap().len(), 1 + 12 * 2);
    }

    #[test]
    fn lua_window_close_confirms() {
        assert!(is_destructive(&[
            "hyprctl".into(),
            "dispatch".into(),
            "hl.dsp.window.close()".into(),
        ]));
        assert!(is_destructive(&[
            "hyprctl".into(),
            "dispatch".into(),
            "hl.dsp.window.close({ window = \"class:firefox\" })".into(),
        ]));
        assert!(is_destructive(&[
            "hyprctl".into(),
            "dispatch".into(),
            "killactive".into()
        ]));
        assert!(is_destructive(&[
            "omarchy-window".into(),
            "close".into(),
            "firefox".into()
        ]));
        assert!(!is_destructive(&[
            "hyprctl".into(),
            "dispatch".into(),
            "hl.dsp.window.fullscreen()".into(),
        ]));
        assert!(!is_destructive(&[
            "omarchy".into(),
            "audio".into(),
            "output".into(),
            "volume".into(),
            "raise".into()
        ]));

        let mut inventory = parse_inventory(include_str!(
            "../../navigator-graph/tests/fixtures/reference_host.json"
        ))
        .unwrap();
        for action in &mut inventory.actions {
            if action.id == "window.hyprctl.dispatch.killactive" {
                action.argv = Some(vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "hl.dsp.window.close()".into(),
                ]);
            }
            if action.id == "window.hyprctl.dispatch.closewindow.classwindow" {
                action.argv_template = Some(vec![
                    "hyprctl".into(),
                    "dispatch".into(),
                    "hl.dsp.window.close({ window = \"class:{window}\" })".into(),
                ]);
            }
        }
        let graph = navigator_graph::build_reference(&inventory, navigator_graph::RULES.as_bytes())
            .unwrap();
        let value = load_graph(&inventory, &graph).unwrap();
        let engine = ScriptedEngine::new([], []);
        for phrase in ["close this", "close it", "close the window"] {
            let line = format!(
                r#"{{"v":1,"normalized":"{phrase}","active_window":{{"class":"foot","title":"shell"}}}}"#
            );
            let answer = answer_line(&inventory, &value, &engine, &allow(&[]), &line);
            let parsed: Value = serde_json::from_str(answer.trim()).unwrap();
            assert_eq!(parsed["disposition"], "confirm", "{phrase}: {answer}");
            assert_eq!(parsed["argv"][2], "hl.dsp.window.close()", "{phrase}");
        }
        let named = answer_line(
            &inventory,
            &value,
            &engine,
            &allow(&[]),
            r#"{"v":1,"normalized":"close the firefox window","windows":["0x10 firefox 1 Firefox"],"active_window":{"class":"foot","title":"shell"}}"#,
        );
        let parsed: Value = serde_json::from_str(named.trim()).unwrap();
        assert_eq!(parsed["disposition"], "confirm", "{named}");
        assert_eq!(
            parsed["argv"][2],
            "hl.dsp.window.close({ window = \"class:firefox\" })"
        );
    }

    #[test]
    fn brightness_without_an_amount_word_skips_the_score_model() {
        let inventory = parse_inventory(include_str!(
            "../../navigator-graph/tests/fixtures/reference_host.json"
        ))
        .unwrap();
        let graph = navigator_graph::build_reference(&inventory, navigator_graph::RULES.as_bytes())
            .unwrap();
        let value = load_graph(&inventory, &graph).unwrap();
        let engine = ScriptedEngine::new([], [Err(Fault::Engine("should not score".into()))]);
        let line = answer_line(
            &inventory,
            &value,
            &engine,
            &allow(&[&["brightnessctl", "set", "5%+"]]),
            r#"{"v":1,"normalized":"make the screen brighter"}"#,
        );
        let parsed: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(parsed["disposition"], "act");
        assert_eq!(parsed["trace"][2]["source"], "default");
        assert!(parsed["trace"][2].get("answer_confidence").is_none());
    }
}
