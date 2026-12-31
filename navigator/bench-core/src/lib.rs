//! Pure benchmark catalog and reporting. Model execution lives in the `navigator-bench` binary.

#![forbid(unsafe_code)]

pub mod cases;
pub mod cli;
pub mod models;
pub mod report;
pub mod rss;
pub mod stats;

pub use cases::{
    earliest_max_label, latency_questions, serving_thresholds, snap_level, worked_traversal,
    BenchQuestion, ChoiceOpt, QKind, StateSpec, Traversal,
};
pub use cli::{parse_args, resolve_threads, Args, Checkpoint, CliError};
pub use models::{expected_download_lines, fused_artifact_files, hugging_face_url, ModelFile};
pub use report::{
    human_summary, meets_latency_bar, meets_rss_bar, report_json, HopRow, QuestionRow, Report,
    Sample,
};
pub use rss::{parse_proc_status, read_resident_set, ResidentSet};
pub use stats::{summarize, LatencyStats, StatsError};

/// `laya-rust` has no `LayaCheckpoint` for Vega. The benchmark records that and does not add one.
pub const VEGA_RUST_RUNTIME: bool = false;

/// Roadmap bar: median and p95 per measured question, and resident set size.
pub const MEDIAN_BAR_MS: f64 = 300.0;
pub const P95_BAR_MS: f64 = 800.0;
pub const RSS_BAR_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub const DEFAULT_RUNS: u32 = 50;
pub const DEFAULT_WARMUP: u32 = 3;
pub const DEFAULT_INTER_THREADS: u32 = 1;
pub const PERCENTILE_METHOD: &str = "nearest-rank";
