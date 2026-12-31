//! `navigator-daemon` loads classic Laya once and serves `$XDG_RUNTIME_DIR/omarchy-voice-navigator/nav.sock`.

#[cfg(feature = "onnx")]
use std::fs;
#[cfg(feature = "onnx")]
use std::path::PathBuf;
use std::process::ExitCode;
#[cfg(feature = "onnx")]
use std::sync::atomic::AtomicBool;
#[cfg(feature = "onnx")]
use std::time::{Duration, Instant};

#[cfg(feature = "onnx")]
use laya::{
    Answer, LayaCheckpoint, LayaEngine, LayaExecutionProvider, LayaOptions, MinConfidence,
    PredictOptions, Question, QuestionSet,
};
#[cfg(feature = "onnx")]
use navigator_daemon::config::{require_model, Config};
#[cfg(feature = "onnx")]
use navigator_daemon::engine::{ChoiceAnswer, ChoiceOption, Fault, NavigatorEngine, ScoreAnswer};
#[cfg(feature = "onnx")]
use navigator_daemon::focus::FocusPolicy;
#[cfg(feature = "onnx")]
use navigator_daemon::{
    answer_line_with, bind_listener, load_graph_mode, load_inventory, serve_until,
    set_skip_user_seed, set_word_list, socket_path,
};
#[cfg(feature = "onnx")]
use navigator_extract::{PythonVet, Vet};
#[cfg(feature = "onnx")]
use serde_json::{json, Value};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("answer") {
        return match navigator_daemon::answer::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("navigator-daemon: {err}");
                ExitCode::from(1)
            }
        };
    }
    #[cfg(not(feature = "onnx"))]
    {
        eprintln!(
            "navigator-daemon: built without the onnx feature, so the Laya runtime is not linked."
        );
        eprintln!(
            "navigator-daemon: onnx is the default feature. Rebuild with `cargo build -p navigator-daemon`."
        );
        return ExitCode::from(2);
    }
    #[cfg(feature = "onnx")]
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            if err.starts_with("invalid graph:") {
                eprintln!("navigator-daemon: {err}");
                eprintln!(
                    "navigator-daemon: exiting 2 so systemd does not restart a graph that cannot load"
                );
                ExitCode::from(2)
            } else if err == "vega is not available in the rust runtime" {
                eprintln!("{err}");
                ExitCode::from(1)
            } else {
                eprintln!("navigator-daemon: {err}");
                ExitCode::from(1)
            }
        }
    }
}

#[cfg(feature = "onnx")]
fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("harness") {
        return laya_harness(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("smoke") {
        return smoke(&args[1..]);
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    let mut config_path = None;
    let mut inventory_path = None;
    let mut graph_path = None;
    let mut structural_only = false;
    let mut use_seed = false;
    let mut words_path = None;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        if flag == "--structural" {
            structural_only = true;
            index += 1;
            continue;
        }
        if flag == "--no-seed" {
            use_seed = false;
            index += 1;
            continue;
        }
        if flag == "--seed" {
            use_seed = true;
            index += 1;
            continue;
        }
        if flag == "--words" {
            let value = args
                .get(index + 1)
                .cloned()
                .filter(|item| !item.starts_with("--"))
                .ok_or("--words needs a value")?;
            words_path = Some(PathBuf::from(value));
            index += 2;
            continue;
        }
        let value = args
            .get(index + 1)
            .cloned()
            .filter(|item| !item.starts_with("--"))
            .ok_or_else(|| format!("{flag} needs a value"))?;
        match flag {
            "--config" => config_path = Some(PathBuf::from(value)),
            "--inventory" => inventory_path = Some(PathBuf::from(value)),
            "--graph" => graph_path = Some(PathBuf::from(value)),
            other => return Err(format!("unknown argument {other}")),
        }
        index += 2;
    }
    let mut config = Config::load(config_path.as_deref())?;
    if let Some(path) = inventory_path {
        config.inventory_path = path;
    }
    if let Some(path) = graph_path {
        config.graph_path = path;
    }
    require_model(&config.model)?;
    let inventory_text = fs::read_to_string(&config.inventory_path)
        .map_err(|err| format!("reading {}: {err}", config.inventory_path.display()))?;
    let graph_text = fs::read_to_string(&config.graph_path)
        .map_err(|err| format!("reading {}: {err}", config.graph_path.display()))?;
    let inventory =
        load_inventory(&inventory_text).map_err(|err| format!("invalid graph: {err}"))?;
    let graph = load_graph_mode(&inventory, &graph_text, structural_only)
        .map_err(|err| format!("invalid graph: {err}"))?;
    set_skip_user_seed(!use_seed);
    let words_file = words_path.clone().unwrap_or(config.words_path.clone());
    if words_file.is_file() {
        let text = fs::read_to_string(&words_file)
            .map_err(|err| format!("reading {}: {err}", words_file.display()))?;
        set_word_list(navigator_graph::parse_words(&text)?);
    } else if words_path.is_some() {
        return Err(format!("reading {}: not a file", words_file.display()));
    } else {
        set_word_list(navigator_graph::runtime_words(&inventory));
    }
    match navigator_graph::discover_ai(config_path.as_deref()) {
        Ok(command) => {
            eprintln!(
                "navigator-daemon: outside model from {} ({})",
                command.source,
                command.argv.join(" ")
            );
            navigator_daemon::outside::install(command);
        }
        Err(err) => eprintln!("navigator-daemon: {err}"),
    }
    let engine = OnnxEngine::load(&config)?;
    let vet = PythonVet::discover(None)?;
    let path = socket_path()?;
    let directory = path
        .parent()
        .ok_or("socket path has no directory")?
        .to_path_buf();
    let listener = bind_listener(&directory)?;
    eprintln!("navigator-daemon listening on {}", path.display());
    let running = AtomicBool::new(true);
    serve_until(listener, &running, |line| {
        answer_line_with(
            &inventory,
            &graph,
            &engine,
            &vet as &dyn Vet,
            line,
            &config.keys,
        )
    });
    Ok(())
}

#[cfg(feature = "onnx")]
fn smoke(args: &[String]) -> Result<(), String> {
    let mut dir = None;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--model-dir" {
            let value = args
                .get(index + 1)
                .cloned()
                .filter(|item| !item.starts_with("--"))
                .ok_or_else(|| "--model-dir needs a value".to_string())?;
            dir = Some(PathBuf::from(value));
            index += 2;
            continue;
        }
        return Err(format!("unknown argument {}", args[index]));
    }
    let dir = dir.ok_or("--model-dir is required")?;
    let config = Config {
        model: "classic".into(),
        checkpoint: "english".into(),
        intra_op_threads: 1,
        inter_op_threads: 1,
        question_timeout_ms: 30_000,
        model_directory: Some(dir),
        inventory_path: PathBuf::new(),
        graph_path: PathBuf::new(),
        words_path: PathBuf::new(),
        keys: FocusPolicy::default(),
    };
    let engine = OnnxEngine::load(&config)?;
    let options = [
        ChoiceOption {
            label: "yes".into(),
            description: "the runtime answered".into(),
        },
        ChoiceOption {
            label: "no".into(),
            description: "the runtime did not answer".into(),
        },
    ];
    let answer = engine
        .choice("Is the runtime loaded?", &options, "smoke")
        .map_err(|err| format!("smoke inference failed: {err:?}"))?;
    if answer.probabilities.is_empty() {
        return Err("smoke inference returned no probabilities".into());
    }
    println!("smoke ok");
    Ok(())
}

#[cfg(feature = "onnx")]
struct OnnxEngine {
    engine: LayaEngine,
    gate: MinConfidence,
    timeout: Duration,
}

#[cfg(feature = "onnx")]
impl OnnxEngine {
    fn load(config: &Config) -> Result<Self, String> {
        let checkpoint = match config.checkpoint.as_str() {
            "english" => LayaCheckpoint::English,
            "multilingual" => LayaCheckpoint::Multilingual,
            other => return Err(format!("unknown checkpoint {other}")),
        };
        let options = LayaOptions {
            model_directory: config.model_directory.clone(),
            checkpoint,
            execution_provider: LayaExecutionProvider::Cpu,
            intra_op_threads: Some(config.intra_op_threads),
            inter_op_threads: Some(config.inter_op_threads),
            allow_download: false,
            ..LayaOptions::default()
        };
        let gate = MinConfidence::map([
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
        ])
        .map_err(|err| err.to_string())?;
        let engine = LayaEngine::create(options).map_err(|err| err.to_string())?;
        Ok(Self {
            engine,
            gate,
            timeout: Duration::from_millis(config.question_timeout_ms),
        })
    }

    fn predict(&self, question: Question, transcript: &str) -> Result<laya::LayaResult, Fault> {
        self.predict_state(question, json!({ "transcript": transcript }))
    }

    fn predict_state(&self, question: Question, state: Value) -> Result<laya::LayaResult, Fault> {
        let set = QuestionSet::new()
            .with("q", question)
            .map_err(|err| Fault::Engine(err.to_string()))?;
        let options = PredictOptions::new().min_confidence(self.gate.clone());
        let started = Instant::now();
        let result = self
            .engine
            .predict_with_options(state, &set, &options)
            .map_err(|err| Fault::Engine(err.to_string()))?;
        if started.elapsed() > self.timeout {
            return Err(Fault::Timeout);
        }
        Ok(result)
    }
}

#[cfg(feature = "onnx")]
impl NavigatorEngine for OnnxEngine {
    fn choice(
        &self,
        question: &str,
        options: &[ChoiceOption],
        transcript: &str,
    ) -> Result<ChoiceAnswer, Fault> {
        let question = Question::choice(
            question,
            options.iter().map(|option| {
                (
                    option.label.as_str(),
                    Value::String(option.description.clone()),
                )
            }),
        )
        .map_err(|err| Fault::Engine(err.to_string()))?;
        let result = self.predict(question, transcript)?;
        let answer = result
            .get("q")
            .ok_or_else(|| Fault::Engine("engine returned no answer".into()))?;
        let Answer::Choice(choice) = answer else {
            return Err(Fault::Engine(
                "engine returned the wrong answer type".into(),
            ));
        };
        let probabilities = options
            .iter()
            .map(|option| {
                (
                    option.label.clone(),
                    choice.probability(&option.label).unwrap_or(0.0),
                )
            })
            .collect();
        Ok(ChoiceAnswer {
            probabilities,
            act_probability: answer.action().act_probability,
        })
    }

    fn score(
        &self,
        question: &str,
        levels: &[String],
        transcript: &str,
    ) -> Result<ScoreAnswer, Fault> {
        let question = Question::score(question, levels.iter().cloned())
            .map_err(|err| Fault::Engine(err.to_string()))?;
        let result = self.predict(question, transcript)?;
        let answer = result
            .get("q")
            .ok_or_else(|| Fault::Engine("engine returned no answer".into()))?;
        let Answer::Score(score) = answer else {
            return Err(Fault::Engine(
                "engine returned the wrong answer type".into(),
            ));
        };
        Ok(ScoreAnswer {
            score: score.score,
            answer_confidence: answer.answer_confidence(),
            act_probability: answer.action().act_probability,
        })
    }
}

#[cfg(feature = "onnx")]
fn effect_of(action: &navigator_extract::Action) -> String {
    let argv = action.argv_view();
    if argv.first().map(String::as_str) == Some("wtype") {
        let key = argv.last().map(String::as_str).unwrap_or("key");
        return format!("sends the {key} key to the program that is already focused");
    }
    if argv.len() >= 3 && argv[0] == "hyprctl" && argv[1] == "dispatch" {
        return format!(
            "Hyprland dispatch {name}. It changes the window's place or state.",
            name = argv[2]
        );
    }
    format!("Command: {}", argv.join(" "))
}

#[cfg(feature = "onnx")]
fn sibling_summaries(
    actions: &[navigator_extract::Action],
    action: &navigator_extract::Action,
) -> String {
    let program = action.argv_view().first().map(String::as_str);
    actions
        .iter()
        .filter(|other| {
            other.id != action.id && other.argv_view().first().map(String::as_str) == program
        })
        .take(6)
        .map(|other| other.summary.as_str())
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(feature = "onnx")]
struct LayaDecider<'a> {
    engine: &'a OnnxEngine,
    actions: &'a [navigator_extract::Action],
}

#[cfg(feature = "onnx")]
impl navigator_graph::Decider for LayaDecider<'_> {
    fn category(&mut self, action: &navigator_extract::Action) -> String {
        let labels = [
            ("applications", "Open an application"),
            ("window", "Focus or close an open window"),
            ("workspace", "Switch workspace"),
            ("volume", "Change the volume"),
            (
                "playback",
                "Play, pause, seek, next or previous track, or a key the player uses to fullscreen or mute",
            ),
            (
                "display",
                "Brightness, screenshots, recording, or text size. A key sent to a player is not a display setting",
            ),
            ("network", "Change the network"),
            ("session", "Lock or leave the session"),
            ("none", "none of these"),
        ];
        let question = Question::choice(
            "Which category does `item` belong to? `siblings` are the other commands of the same program. A keystroke belongs with those siblings. Naming a program in the summary does not mean the command launches it.",
            labels
                .iter()
                .map(|(label, description)| (*label, Value::String((*description).to_string()))),
        );
        let Ok(question) = question else {
            return "unclassified".into();
        };
        let siblings = sibling_summaries(self.actions, action);
        let state = json!({
            "item": action.id,
            "summary": action.summary,
            "argv": action.argv_view().join(" "),
            "siblings": siblings,
        });
        let Ok(result) = self.engine.predict_state(question, state) else {
            return "unclassified".into();
        };
        let Some(answer) = result.get("q") else {
            return "unclassified".into();
        };
        let Answer::Choice(choice) = answer else {
            return "unclassified".into();
        };
        let mut ranked: Vec<(&str, f64)> = labels
            .iter()
            .filter(|(label, _)| *label != "none")
            .map(|(label, _)| (*label, choice.probability(label).unwrap_or(0.0)))
            .collect();
        ranked.sort_by(|left, right| {
            right
                .1
                .partial_cmp(&left.1)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let (top_label, top) = ranked[0];
        let second = ranked[1].1;
        // The nine-way question sits in the 0.85 bucket, so a correct leader
        // often abstains. Place it when one real category leads the next by
        // 0.06 and holds at least 0.22. A flat answer stays unclassified.
        if top < 0.22 || top - second < 0.06 {
            "unclassified".into()
        } else {
            top_label.to_string()
        }
    }

    fn salience(&mut self, action: &navigator_extract::Action) -> f64 {
        let levels = ["rarely", "sometimes", "often"];
        let Ok(question) = Question::score("How often does `item` come up?", levels) else {
            return 0.0;
        };
        let Ok(result) = self
            .engine
            .predict_state(question, json!({ "item": action.id }))
        else {
            return 0.0;
        };
        let Some(answer) = result.get("q") else {
            return 0.0;
        };
        if answer.abstention().is_some_and(|gate| gate != "passed") {
            return 0.0;
        }
        match answer {
            Answer::Score(score) => score.score,
            _ => 0.0,
        }
    }

    fn same_branch(
        &mut self,
        action: &navigator_extract::Action,
        previous: &navigator_extract::Action,
    ) -> bool {
        let question = Question::noul(
            "Does `item` belong on the same branch as `previous`?",
            Value::Null,
            Value::Null,
        );
        let Ok(result) = self.engine.predict_state(
            question,
            json!({ "item": action.id, "previous": previous.id }),
        ) else {
            return false;
        };
        let Some(answer) = result.get("q") else {
            return false;
        };
        if answer.abstention().is_some_and(|gate| gate != "passed") {
            return false;
        }
        match answer {
            Answer::Noul(noul) => noul.value(),
            _ => false,
        }
    }

    fn phrase_names(&mut self, phrase: &str, action: &navigator_extract::Action) -> Option<bool> {
        let question = Question::noul("Does `phrase` name `item`?", Value::Null, Value::Null);
        let Ok(result) = self.engine.predict_state(
            question,
            json!({
                "phrase": phrase,
                "item": format!("{}. {}", action.summary, effect_of(action)),
                "summary": action.summary,
                "effect": effect_of(action),
            }),
        ) else {
            return Some(false);
        };
        let Some(answer) = result.get("q") else {
            return Some(false);
        };
        if answer.abstention().is_some_and(|gate| gate != "passed") {
            return Some(false);
        }
        match answer {
            Answer::Noul(noul) => Some(noul.value()),
            _ => Some(false),
        }
    }
}

#[cfg(feature = "onnx")]
fn laya_harness(args: &[String]) -> Result<(), String> {
    let mut inventory_path = None;
    let mut out = None;
    let mut words = None;
    let mut answers = None;
    let mut seed = None;
    let mut keyword_table = true;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        if flag == "--no-keyword-table" {
            keyword_table = false;
            index += 1;
            continue;
        }
        let value = args
            .get(index + 1)
            .cloned()
            .filter(|item| !item.starts_with("--"))
            .ok_or_else(|| format!("{flag} needs a value"))?;
        match flag {
            "--inventory" => inventory_path = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--words" => words = Some(PathBuf::from(value)),
            "--answers" => answers = Some(PathBuf::from(value)),
            "--seed" => seed = Some(PathBuf::from(value)),
            other => return Err(format!("unknown argument {other}")),
        }
        index += 2;
    }
    let inventory_path = inventory_path.ok_or("harness needs --inventory")?;
    let out = out.ok_or("harness needs --out")?;
    let text = fs::read_to_string(&inventory_path)
        .map_err(|err| format!("reading {}: {err}", inventory_path.display()))?;
    let inventory = navigator_extract::parse_inventory(&text)?;
    let seed_words = if keyword_table {
        match seed {
            Some(path) => {
                let text = fs::read_to_string(&path)
                    .map_err(|err| format!("reading {}: {err}", path.display()))?;
                navigator_graph::parse_words(&text)?
            }
            None => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let config = Config::load(None)?;
    let engine = OnnxEngine::load(&config)?;
    let mut decider = LayaDecider {
        engine: &engine,
        actions: &inventory.actions,
    };
    let built = navigator_graph::run_harness(
        &inventory,
        navigator_graph::RULES.as_bytes(),
        &mut decider,
        seed_words,
        None,
        None,
        keyword_table,
    )?;
    fs::write(&out, &built.graph).map_err(|err| format!("writing {}: {err}", out.display()))?;
    if let Some(path) = words {
        fs::write(&path, navigator_graph::words_json(&built.words))
            .map_err(|err| format!("writing {}: {err}", path.display()))?;
    }
    if let Some(path) = answers {
        let body = serde_json::to_string_pretty(&built.answers)
            .map_err(|err| format!("answers: {err}"))?;
        fs::write(&path, body + "\n")
            .map_err(|err| format!("writing {}: {err}", path.display()))?;
    }
    eprintln!(
        "navigator-daemon: harness source {} fallback {} actions {}",
        built.source,
        built.fallback_used,
        inventory.actions.len()
    );
    Ok(())
}

#[cfg(feature = "onnx")]
fn print_help() {
    println!(
        "\
navigator-daemon [--config PATH] [--inventory PATH] [--graph PATH] [--structural] [--seed] [--no-seed] [--words PATH]
navigator-daemon harness --inventory PATH --out PATH [--words PATH] [--answers PATH] [--seed PATH] [--no-keyword-table]

The router does not use the hand-written user seed unless `--seed` is
passed. `--seed` is an overlay: those phrases win over a cached one.
`--no-seed` is the default and stays available for an evaluation run.
Phrases are authored by the Omarchy default AI at install time and cached
in words.json. Laya does not write them. With no words file, the daemon
uses the inventory's own phrases. An unsure utterance is handed to that
same AI command; if it is missing, the reply says it did not understand.
`--structural` is off unless passed. The default load still checks strict mode.
--no-keyword-table builds from Laya's answers only and does not load the
user seed.

Loads classic Laya once. model vega exits with:
vega is not available in the rust runtime

The socket directory must already exist, owned by this user, and not be
group or world accessible. The socket is nav.sock inside it, mode 0600.

An inventory or graph that fails validation exits 2. systemd should not
restart that status. The binary links Laya only with the onnx feature,
which is the default.
"
    );
}
