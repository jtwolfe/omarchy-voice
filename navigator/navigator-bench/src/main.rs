use std::path::Path;
use std::time::Instant;

use bench_core::{
    earliest_max_label, human_summary, latency_questions, parse_args, read_resident_set,
    report_json, resolve_threads, serving_thresholds, snap_level, worked_traversal, BenchQuestion,
    Checkpoint, HopRow, QKind, QuestionRow, Report, ResidentSet, Sample, StateSpec,
};
use laya::{
    Answer, LayaCheckpoint, LayaEngine, LayaExecutionProvider, LayaOptions, LayaResult,
    MinConfidence, ModelLayout, PredictOptions, Question, QuestionSet,
};
use serde_json::{json, Value};

const LAYA_ONNX_VERSION: &str = "0.1.0";
const ORT_VERSION: &str = "2.0.0-rc.15";
const ONNXRUNTIME_VERSION: &str = "1.31.0";

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return;
    }
    if let Err(err) = run(&argv) {
        eprintln!("navigator-bench: {err}");
        std::process::exit(1);
    }
}

fn run(argv: &[String]) -> Result<(), String> {
    let args = parse_args(argv).map_err(|err| match err {
        bench_core::CliError::Message(message) => message,
    })?;
    if args.list_cases {
        print_cases();
        return Ok(());
    }

    let available = std::thread::available_parallelism()
        .map(|count| u32::try_from(count.get()).unwrap_or(1))
        .unwrap_or(1);
    let intra = resolve_threads(args.threads, available);
    let checkpoint = match args.model {
        Checkpoint::English => LayaCheckpoint::English,
        Checkpoint::Multilingual => LayaCheckpoint::Multilingual,
    };
    eprintln!(
        "loading {} on cpu, intra-op threads {intra}, inter-op threads {}",
        args.model.as_str(),
        args.inter_threads
    );

    let options = LayaOptions {
        model_directory: args.model_dir.clone(),
        checkpoint,
        execution_provider: LayaExecutionProvider::Cpu,
        intra_op_threads: Some(intra),
        inter_op_threads: Some(args.inter_threads),
        allow_download: false,
        ..LayaOptions::default()
    };
    let gate = MinConfidence::map(serving_thresholds()).map_err(|err| err.to_string())?;

    let load_started = Instant::now();
    let engine = LayaEngine::create(options).map_err(|err| err.to_string())?;
    let cold_load_ms = elapsed_ms(load_started);
    let rss_after_load = resident()?;

    let layout = match engine.artifacts().layout() {
        ModelLayout::Fused => "fused",
        ModelLayout::Split => "split",
    };
    let checkpoint_dir = directory_name(&engine.artifacts().directory);

    let mut rows = Vec::new();
    let mut laya_model = String::new();
    let mut rss_after_warmup = rss_after_load;
    for (index, question) in latency_questions().into_iter().enumerate() {
        let measured = measure(&engine, &question, &gate, args.warmup, args.runs)?;
        if index == 0 {
            rss_after_warmup = measured.rss_after_warmup;
        }
        if laya_model.is_empty() {
            laya_model.clone_from(&measured.model);
        }
        rows.push(QuestionRow {
            question_id: question.id.to_string(),
            stats: measured.stats,
            sample: measured.sample,
            counts_toward_bar: question.counts_toward_bar,
        });
    }

    let traversal = worked_traversal();
    let mut hops = Vec::new();
    for (index, hop) in traversal.hops.iter().enumerate() {
        let started = Instant::now();
        let result = predict(&engine, hop, &gate)?;
        let ms = elapsed_ms(started);
        if laya_model.is_empty() {
            laya_model = result.model().to_string();
        }
        let sample = sample_of(hop, &result)?;
        hops.push(HopRow {
            index: index + 1,
            qtype: hop.kind.as_str().to_string(),
            label: sample.label,
            ms,
        });
    }

    let peak = resident()?;
    let report = Report {
        bench_version: env!("CARGO_PKG_VERSION").to_string(),
        laya_onnx: LAYA_ONNX_VERSION.to_string(),
        ort: ORT_VERSION.to_string(),
        onnxruntime: ONNXRUNTIME_VERSION.to_string(),
        laya_model,
        checkpoint: args.model.as_str().to_string(),
        checkpoint_dir,
        onnx_layout: layout.to_string(),
        intra_op_threads: intra,
        inter_op_threads: args.inter_threads,
        warmup: args.warmup,
        runs: args.runs,
        cold_load_ms,
        peak_rss_bytes: peak.peak_bytes,
        rss_after_load_bytes: rss_after_load.current_bytes,
        rss_after_warmup_bytes: rss_after_warmup.current_bytes,
        questions: rows,
        traversal_utterance: traversal.utterance.to_string(),
        hops,
        output_path: args.output.display().to_string(),
    };
    write_report(&args.output, &report)?;
    println!("{}", human_summary(&report));
    Ok(())
}

struct Measured {
    stats: bench_core::LatencyStats,
    sample: Sample,
    model: String,
    rss_after_warmup: ResidentSet,
}

fn measure(
    engine: &LayaEngine,
    question: &BenchQuestion,
    gate: &MinConfidence,
    warmup: u32,
    runs: u32,
) -> Result<Measured, String> {
    for _ in 0..warmup {
        predict(engine, question, gate)?;
    }
    let rss_after_warmup = resident()?;
    let mut samples = Vec::with_capacity(runs as usize);
    let mut last = None;
    for _ in 0..runs {
        let started = Instant::now();
        let result = predict(engine, question, gate)?;
        samples.push(elapsed_ms(started));
        last = Some(result);
    }
    let result = last.ok_or_else(|| format!("{}: no measured calls", question.id))?;
    let sample = sample_of(question, &result)?;
    let stats = bench_core::summarize(&samples)
        .map_err(|_| format!("{}: no measured calls", question.id))?;
    Ok(Measured {
        stats,
        sample,
        model: result.model().to_string(),
        rss_after_warmup,
    })
}

fn predict(
    engine: &LayaEngine,
    question: &BenchQuestion,
    gate: &MinConfidence,
) -> Result<LayaResult, String> {
    let set = QuestionSet::new()
        .with("q", to_question(question)?)
        .map_err(|err| format!("{}: {err}", question.id))?;
    let options = PredictOptions::new().min_confidence(gate.clone());
    engine
        .predict_with_options(state_value(&question.state), &set, &options)
        .map_err(|err| format!("{}: {err}", question.id))
}

fn to_question(question: &BenchQuestion) -> Result<Question, String> {
    match question.kind {
        QKind::Noul => Ok(Question::noul(
            question.instructions,
            Value::Null,
            Value::Null,
        )),
        QKind::Choice => {
            let bare = question
                .options
                .iter()
                .all(|option| option.description.is_none());
            if bare {
                Question::choice_labels(
                    question.instructions,
                    question.options.iter().map(|option| option.label),
                )
            } else {
                Question::choice(
                    question.instructions,
                    question.options.iter().map(|option| {
                        let description = match option.description {
                            Some(text) => Value::String(text.to_string()),
                            None => Value::Null,
                        };
                        (option.label, description)
                    }),
                )
            }
            .map_err(|err| format!("{}: {err}", question.id))
        }
        QKind::Score => Question::score(question.instructions, question.levels.iter().copied())
            .map_err(|err| format!("{}: {err}", question.id)),
    }
}

fn sample_of(question: &BenchQuestion, result: &LayaResult) -> Result<Sample, String> {
    let answer = result
        .get("q")
        .ok_or_else(|| format!("{}: engine returned no answer", question.id))?;
    let label = match answer {
        Answer::Choice(choice) => {
            let labels: Vec<&str> = question.options.iter().map(|option| option.label).collect();
            let probabilities: Vec<f64> = labels
                .iter()
                .map(|label| choice.probability(label).unwrap_or(0.0))
                .collect();
            earliest_max_label(&labels, &probabilities).unwrap_or_else(|| choice.choice.clone())
        }
        Answer::Score(score) => {
            let index = snap_level(score.score, question.levels.len());
            question
                .levels
                .get(index)
                .copied()
                .unwrap_or("score")
                .to_string()
        }
        Answer::Noul(noul) => {
            if noul.value() {
                "yes".to_string()
            } else {
                "no".to_string()
            }
        }
    };
    Ok(Sample {
        label,
        answer_confidence: finite(answer.answer_confidence()),
        abstention: answer.abstention().map(str::to_string),
        act_probability: finite(answer.action().act_probability),
        score: answer.as_score().map(|score| finite(score.score)),
        probability: answer.as_noul().map(|noul| finite(noul.probability)),
    })
}

fn state_value(state: &StateSpec) -> Value {
    match state {
        StateSpec::Transcript(text) => json!({ "transcript": text }),
        StateSpec::Branch { item, previous } => json!({ "item": item, "previous": previous }),
    }
}

fn write_report(path: &Path, report: &Report) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(format!(
                "output directory does not exist: {}",
                parent.display()
            ));
        }
    }
    let mut body = serde_json::to_vec_pretty(&report_json(report))
        .map_err(|err| format!("could not encode results: {err}"))?;
    body.push(b'\n');
    std::fs::write(path, body).map_err(|err| format!("could not write {}: {err}", path.display()))
}

fn resident() -> Result<ResidentSet, String> {
    read_resident_set().ok_or_else(|| "could not read /proc/self/status".to_string())
}

fn directory_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn finite(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

fn print_cases() {
    for question in latency_questions() {
        println!(
            "{}\t{}\t{}\toptions {}",
            question.id,
            question.kind.as_str(),
            question.instructions,
            match question.kind {
                QKind::Choice => question.options.len(),
                QKind::Score => question.levels.len(),
                QKind::Noul => 2,
            }
        );
    }
    let traversal = worked_traversal();
    println!(
        "traversal\t{}\thops {}",
        traversal.utterance,
        traversal.hops.len()
    );
    for (index, hop) in traversal.hops.iter().enumerate() {
        println!(
            "  {}\t{}\t{}",
            index + 1,
            hop.kind.as_str(),
            hop.instructions
        );
    }
}

fn print_help() {
    println!(
        "\
navigator-bench {version}
Measure classic Laya (laya-onnx {laya}, ort {ort}, ONNX Runtime {runtime} linked in) on CPU.

  --model english|multilingual   checkpoint to load (default english)
  --threads N                    intra-op threads (default: all cores)
  --inter-threads N              inter-op threads (default 1)
  --runs N                       measured calls per question (default 50)
  --warmup N                     unmeasured calls per question (default 3)
  --model-dir PATH               local ONNX checkpoint directory
  --output PATH                  JSON results (default navigator-bench.json)
  --list-cases                   print the questions and exit

One question per call, batch size 1. JSON goes to --output. A short summary goes to stdout.
",
        version = env!("CARGO_PKG_VERSION"),
        laya = LAYA_ONNX_VERSION,
        ort = ORT_VERSION,
        runtime = ONNXRUNTIME_VERSION
    );
}
