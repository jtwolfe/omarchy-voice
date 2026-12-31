use std::path::PathBuf;

use crate::{DEFAULT_INTER_THREADS, DEFAULT_RUNS, DEFAULT_WARMUP};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checkpoint {
    English,
    Multilingual,
}

impl Checkpoint {
    pub fn as_str(self) -> &'static str {
        match self {
            Checkpoint::English => "english",
            Checkpoint::Multilingual => "multilingual",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub model: Checkpoint,
    pub threads: Option<u32>,
    pub inter_threads: u32,
    pub runs: u32,
    pub warmup: u32,
    pub model_dir: Option<PathBuf>,
    pub output: PathBuf,
    pub list_cases: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    Message(String),
}

pub fn parse_args(argv: &[String]) -> Result<Args, CliError> {
    let mut args = Args {
        model: Checkpoint::English,
        threads: None,
        inter_threads: DEFAULT_INTER_THREADS,
        runs: DEFAULT_RUNS,
        warmup: DEFAULT_WARMUP,
        model_dir: None,
        output: PathBuf::from("navigator-bench.json"),
        list_cases: false,
    };
    let mut index = 0;
    while index < argv.len() {
        let flag = argv[index].as_str();
        let value = |index: usize, flag: &str| -> Result<String, CliError> {
            argv.get(index + 1)
                .cloned()
                .filter(|v| !v.starts_with("--"))
                .ok_or_else(|| CliError::Message(format!("{flag} needs a value")))
        };
        match flag {
            "--list-cases" => args.list_cases = true,
            "--model" => {
                let raw = value(index, flag)?;
                args.model = match raw.as_str() {
                    "english" => Checkpoint::English,
                    "multilingual" => Checkpoint::Multilingual,
                    other => {
                        return Err(CliError::Message(format!(
                            "unknown model {other}; expected english or multilingual"
                        )));
                    }
                };
                index += 1;
            }
            "--threads" => {
                let raw = value(index, flag)?;
                let n = parse_positive(&raw, flag)?;
                args.threads = Some(n);
                index += 1;
            }
            "--inter-threads" => {
                let raw = value(index, flag)?;
                args.inter_threads = parse_positive(&raw, flag)?;
                index += 1;
            }
            "--runs" => {
                let raw = value(index, flag)?;
                args.runs = parse_positive(&raw, flag)?;
                index += 1;
            }
            "--warmup" => {
                let raw = value(index, flag)?;
                args.warmup = parse_u32(&raw, flag)?;
                index += 1;
            }
            "--model-dir" => {
                let raw = value(index, flag)?;
                args.model_dir = Some(PathBuf::from(raw));
                index += 1;
            }
            "--output" => {
                let raw = value(index, flag)?;
                args.output = PathBuf::from(raw);
                index += 1;
            }
            other => {
                return Err(CliError::Message(format!("unknown argument {other}")));
            }
        }
        index += 1;
    }
    Ok(args)
}

pub fn resolve_threads(requested: Option<u32>, available: u32) -> u32 {
    requested.unwrap_or(available.max(1))
}

fn parse_u32(raw: &str, flag: &str) -> Result<u32, CliError> {
    raw.parse::<u32>()
        .map_err(|_| CliError::Message(format!("{flag} expects an integer, got {raw}")))
}

fn parse_positive(raw: &str, flag: &str) -> Result<u32, CliError> {
    let n = parse_u32(raw, flag)?;
    if n == 0 {
        return Err(CliError::Message(format!("{flag} must be at least 1")));
    }
    Ok(n)
}
