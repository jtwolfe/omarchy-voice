use serde_json::{json, Value};

use crate::cases::{latency_questions, worked_traversal, QKind, StateSpec};
use crate::stats::LatencyStats;
use crate::{MEDIAN_BAR_MS, P95_BAR_MS, PERCENTILE_METHOD, RSS_BAR_BYTES, VEGA_RUST_RUNTIME};

#[derive(Debug, Clone)]
pub struct Sample {
    pub label: String,
    pub answer_confidence: f64,
    pub abstention: Option<String>,
    pub act_probability: f64,
    pub score: Option<f64>,
    pub probability: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct QuestionRow {
    pub question_id: String,
    pub stats: LatencyStats,
    pub sample: Sample,
    pub counts_toward_bar: bool,
}

#[derive(Debug, Clone)]
pub struct HopRow {
    pub index: usize,
    pub qtype: String,
    pub label: String,
    pub ms: f64,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub bench_version: String,
    pub laya_onnx: String,
    pub ort: String,
    pub onnxruntime: String,
    pub laya_model: String,
    pub checkpoint: String,
    pub checkpoint_dir: String,
    pub onnx_layout: String,
    pub intra_op_threads: u32,
    pub inter_op_threads: u32,
    pub warmup: u32,
    pub runs: u32,
    pub cold_load_ms: f64,
    pub peak_rss_bytes: u64,
    pub rss_after_load_bytes: u64,
    pub rss_after_warmup_bytes: u64,
    pub questions: Vec<QuestionRow>,
    pub traversal_utterance: String,
    pub hops: Vec<HopRow>,
    pub output_path: String,
}

pub fn meets_latency_bar(stats: &LatencyStats) -> bool {
    stats.p50_ms <= MEDIAN_BAR_MS && stats.p95_ms <= P95_BAR_MS
}

pub fn meets_rss_bar(peak_rss_bytes: u64) -> bool {
    peak_rss_bytes <= RSS_BAR_BYTES
}

pub fn bar_met(report: &Report) -> bool {
    let mut saw = false;
    for question in &report.questions {
        if question.counts_toward_bar {
            saw = true;
            if !meets_latency_bar(&question.stats) {
                return false;
            }
        }
    }
    saw && meets_rss_bar(report.peak_rss_bytes)
}

pub fn report_json(report: &Report) -> Value {
    let questions: Vec<Value> = report
        .questions
        .iter()
        .map(|row| {
            let mut value = json!({
                "id": row.question_id,
                "p50_ms": round_ms(row.stats.p50_ms),
                "p95_ms": round_ms(row.stats.p95_ms),
                "mean_ms": round_ms(row.stats.mean_ms),
                "max_ms": round_ms(row.stats.max_ms),
                "min_ms": round_ms(row.stats.min_ms),
                "n": row.stats.n,
                "counts_toward_bar": row.counts_toward_bar,
                "meets_latency_bar": meets_latency_bar(&row.stats),
                "sample": sample_json(&row.sample),
            });
            if let Some(spec) = find_question(&row.question_id) {
                if let Some(object) = value.as_object_mut() {
                    object.insert("qtype".to_string(), json!(spec.kind.as_str()));
                    object.insert("instructions".to_string(), json!(spec.instructions));
                    object.insert("source".to_string(), json!(spec.source));
                    object.insert("state".to_string(), state_json(&spec.state));
                    object.insert(
                        "option_count".to_string(),
                        json!(match spec.kind {
                            QKind::Choice => spec.options.len(),
                            QKind::Score => spec.levels.len(),
                            QKind::Noul => 2,
                        }),
                    );
                }
            }
            value
        })
        .collect();
    let hops: Vec<Value> = report
        .hops
        .iter()
        .map(|hop| {
            json!({
                "index": hop.index,
                "qtype": hop.qtype,
                "label": hop.label,
                "ms": round_ms(hop.ms),
            })
        })
        .collect();
    let total_ms: f64 = report.hops.iter().map(|hop| hop.ms).sum();
    let bar_ids: Vec<&str> = report
        .questions
        .iter()
        .filter(|row| row.counts_toward_bar)
        .map(|row| row.question_id.as_str())
        .collect();
    json!({
        "bench": "navigator-bench",
        "bench_version": report.bench_version,
        "laya_onnx": report.laya_onnx,
        "ort": report.ort,
        "onnxruntime": report.onnxruntime,
        "laya_model": report.laya_model,
        "checkpoint": report.checkpoint,
        "checkpoint_dir": report.checkpoint_dir,
        "onnx_layout": report.onnx_layout,
        "execution_provider": "cpu",
        "intra_op_threads": report.intra_op_threads,
        "inter_op_threads": report.inter_op_threads,
        "warmup": report.warmup,
        "runs": report.runs,
        "batch_size": 1,
        "percentile": PERCENTILE_METHOD,
        "vega_rust_runtime": VEGA_RUST_RUNTIME,
        "cold_load_ms": round_ms(report.cold_load_ms),
        "peak_rss_bytes": report.peak_rss_bytes,
        "rss_after_load_bytes": report.rss_after_load_bytes,
        "rss_after_warmup_bytes": report.rss_after_warmup_bytes,
        "bar": {
            "median_ms_max": MEDIAN_BAR_MS,
            "p95_ms_max": P95_BAR_MS,
            "rss_bytes_max": RSS_BAR_BYTES,
            "questions": bar_ids,
            "met": bar_met(report),
        },
        "questions": questions,
        "traversal": {
            "utterance": report.traversal_utterance,
            "source": worked_traversal().source,
            "hops": hops,
            "total_ms": round_ms(total_ms),
        },
        "output": report.output_path,
    })
}

pub fn human_summary(report: &Report) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "navigator-bench {}  laya-onnx {}  ort {}  onnxruntime {}  {}  {}  threads {}/{}",
        report.bench_version,
        report.laya_onnx,
        report.ort,
        report.onnxruntime,
        report.checkpoint,
        report.onnx_layout,
        report.intra_op_threads,
        report.inter_op_threads
    ));
    lines.push(format!(
        "cold load {:.1} ms   peak rss {}   rss after warmup {}",
        report.cold_load_ms,
        format_bytes(report.peak_rss_bytes),
        format_bytes(report.rss_after_warmup_bytes)
    ));
    lines.push(format!(
        "vega rust runtime: {}",
        if VEGA_RUST_RUNTIME { "yes" } else { "no" }
    ));
    lines.push(format!(
        "warmup {}   runs {}   batch size 1",
        report.warmup, report.runs
    ));
    for question in &report.questions {
        lines.push(format!(
            "{:<12} p50 {:7.1} ms  p95 {:7.1} ms  mean {:7.1} ms  max {:7.1} ms  label {}",
            question.question_id,
            question.stats.p50_ms,
            question.stats.p95_ms,
            question.stats.mean_ms,
            question.stats.max_ms,
            question.sample.label
        ));
    }
    lines.push(format!(
        "bar p50 <= {MEDIAN_BAR_MS:.0} ms, p95 <= {P95_BAR_MS:.0} ms, rss <= 2 GiB: {}",
        if bar_met(report) { "met" } else { "missed" }
    ));
    lines.push(format!("traversal: {}", report.traversal_utterance));
    for hop in &report.hops {
        lines.push(format!(
            "  {} {} {} {:.1} ms",
            hop.index, hop.qtype, hop.label, hop.ms
        ));
    }
    let total: f64 = report.hops.iter().map(|hop| hop.ms).sum();
    lines.push(format!("  total {total:.1} ms"));
    lines.push(format!("json: {}", report.output_path));
    lines.join("\n")
}

fn find_question(id: &str) -> Option<crate::cases::BenchQuestion> {
    latency_questions()
        .into_iter()
        .chain(worked_traversal().hops)
        .find(|question| question.id == id)
}

fn state_json(state: &StateSpec) -> Value {
    match state {
        StateSpec::Transcript(text) => json!({ "transcript": text }),
        StateSpec::Branch { item, previous } => json!({ "item": item, "previous": previous }),
    }
}

fn sample_json(sample: &Sample) -> Value {
    json!({
        "label": sample.label,
        "answer_confidence": round_ms(sample.answer_confidence),
        "abstention": sample.abstention,
        "act_probability": round_ms(sample.act_probability),
        "score": sample.score.map(round_ms),
        "probability": sample.probability.map(round_ms),
    })
}

fn round_ms(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

fn format_bytes(bytes: u64) -> String {
    let gib = bytes as f64 / 1024.0 / 1024.0 / 1024.0;
    if gib >= 1.0 {
        format!("{gib:.2} GiB")
    } else {
        let mib = bytes as f64 / 1024.0 / 1024.0;
        format!("{mib:.1} MiB")
    }
}
