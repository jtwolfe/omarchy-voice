//! The Laya call the walk makes. Tests use [`ScriptedEngine`]. The ONNX engine is the `onnx` feature.

use std::collections::VecDeque;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceOption {
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceAnswer {
    pub probabilities: Vec<(String, f64)>,
    pub act_probability: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScoreAnswer {
    pub score: f64,
    pub answer_confidence: f64,
    pub act_probability: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    Timeout,
    Engine(String),
}

pub trait NavigatorEngine {
    fn choice(
        &self,
        question: &str,
        options: &[ChoiceOption],
        transcript: &str,
    ) -> Result<ChoiceAnswer, Fault>;

    fn score(
        &self,
        question: &str,
        levels: &[String],
        transcript: &str,
    ) -> Result<ScoreAnswer, Fault>;
}

#[derive(Debug, Clone)]
pub struct ChoiceScript {
    pub probabilities: Vec<(String, f64)>,
    pub act_probability: f64,
}

impl ChoiceScript {
    pub fn win(label: &str) -> Self {
        Self {
            probabilities: vec![(label.to_string(), 0.95)],
            act_probability: 0.9,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScoreScript {
    pub score: f64,
    pub answer_confidence: f64,
    pub act_probability: f64,
}

impl ScoreScript {
    pub fn index(score: f64) -> Self {
        Self {
            score,
            answer_confidence: 0.9,
            act_probability: 0.9,
        }
    }
}

pub struct ScriptedEngine {
    choices: Mutex<VecDeque<Result<ChoiceScript, Fault>>>,
    scores: Mutex<VecDeque<Result<ScoreScript, Fault>>>,
}

impl ScriptedEngine {
    pub fn new(
        choices: impl IntoIterator<Item = Result<ChoiceScript, Fault>>,
        scores: impl IntoIterator<Item = Result<ScoreScript, Fault>>,
    ) -> Self {
        Self {
            choices: Mutex::new(choices.into_iter().collect()),
            scores: Mutex::new(scores.into_iter().collect()),
        }
    }
}

impl NavigatorEngine for ScriptedEngine {
    fn choice(
        &self,
        _question: &str,
        _options: &[ChoiceOption],
        _transcript: &str,
    ) -> Result<ChoiceAnswer, Fault> {
        let next = self
            .choices
            .lock()
            .map_err(|_| Fault::Engine("engine lock".into()))?
            .pop_front()
            .ok_or_else(|| Fault::Engine("no scripted choice".into()))?;
        next.map(|script| ChoiceAnswer {
            probabilities: script.probabilities,
            act_probability: script.act_probability,
        })
    }

    fn score(
        &self,
        _question: &str,
        _levels: &[String],
        _transcript: &str,
    ) -> Result<ScoreAnswer, Fault> {
        let next = self
            .scores
            .lock()
            .map_err(|_| Fault::Engine("engine lock".into()))?
            .pop_front()
            .ok_or_else(|| Fault::Engine("no scripted score".into()))?;
        next.map(|script| ScoreAnswer {
            score: script.score,
            answer_confidence: script.answer_confidence,
            act_probability: script.act_probability,
        })
    }
}
