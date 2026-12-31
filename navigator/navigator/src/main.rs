//! `navigator setup` configures one machine. `navigator watch` rebuilds when
//! the installed apps, the Omarchy version, or the Hyprland config change.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use navigator::provision::{
    cache_dir, ensure, file_url, free_bytes, local_export, missing_message, pins,
    threads_for_memory, EnsureInput, ProvisionError, UreqDownloader, ONNX_BASE,
};
use navigator::{setup, watch_paths, SetupRequest};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("navigator: {err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    match args[0].as_str() {
        "setup" => setup_cli(&args[1..]),
        "watch" => watch_cli(&args[1..]),
        other => Err(format!("unknown command {other}")),
    }
}

struct Flags {
    fixture: Option<PathBuf>,
    inventory: Option<PathBuf>,
    config_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    rebuild: bool,
    no_laya: bool,
    no_restart: bool,
    debounce_ms: Option<u64>,
    author_timeout_ms: Option<u64>,
    phrase_batch: Option<usize>,
}

fn flags(args: &[String]) -> Result<Flags, String> {
    let mut flags = Flags {
        fixture: None,
        inventory: None,
        config_dir: None,
        data_dir: None,
        rebuild: false,
        no_laya: false,
        no_restart: false,
        debounce_ms: None,
        author_timeout_ms: None,
        phrase_batch: None,
    };
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = |index: usize, flag: &str| -> Result<String, String> {
            args.get(index + 1)
                .cloned()
                .filter(|item| !item.starts_with("--"))
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag {
            "--fixture" => {
                flags.fixture = Some(PathBuf::from(value(index, flag)?));
                index += 1;
            }
            "--inventory" => {
                flags.inventory = Some(PathBuf::from(value(index, flag)?));
                index += 1;
            }
            "--config-dir" => {
                flags.config_dir = Some(PathBuf::from(value(index, flag)?));
                index += 1;
            }
            "--data-dir" => {
                flags.data_dir = Some(PathBuf::from(value(index, flag)?));
                index += 1;
            }
            "--debounce-ms" => {
                let text = value(index, flag)?;
                flags.debounce_ms =
                    Some(text.parse().map_err(|_| format!("{flag} needs a number"))?);
                index += 1;
            }
            "--ai-timeout-ms" => {
                let text = value(index, flag)?;
                flags.author_timeout_ms =
                    Some(text.parse().map_err(|_| format!("{flag} needs a number"))?);
                index += 1;
            }
            "--phrase-batch" => {
                let text = value(index, flag)?;
                flags.phrase_batch =
                    Some(text.parse().map_err(|_| format!("{flag} needs a number"))?);
                index += 1;
            }
            "--rebuild" => flags.rebuild = true,
            "--no-laya" => flags.no_laya = true,
            "--no-restart" => flags.no_restart = true,
            other => return Err(format!("unknown argument {other}")),
        }
        index += 1;
    }
    Ok(flags)
}

fn setup_cli(args: &[String]) -> Result<(), String> {
    let flags = flags(args)?;
    let debounce = flags
        .debounce_ms
        .unwrap_or(if flags.rebuild { 5000 } else { 0 });
    if debounce > 0 {
        std::thread::sleep(Duration::from_millis(debounce));
    }
    let config_dir = flags.config_dir.unwrap_or_else(default_config_dir);
    let data_dir = flags.data_dir.unwrap_or_else(default_data_dir);
    let prepared = if flags.fixture.is_some() || flags.no_laya {
        Ok(None)
    } else {
        prepare_model(flags.rebuild)
    };
    let model_directory = prepared.as_ref().ok().cloned().flatten();
    if let Some(dir) = &model_directory {
        std::env::set_var("LAYA_ONNX_DIR", dir);
    }
    let daemon = if flags.no_laya || std::env::var_os("LAYA_ONNX_DIR").is_none() {
        None
    } else {
        find_daemon()
    };
    let threads = threads_for_memory(&fs_meminfo());
    let report = setup(&SetupRequest {
        fixture: flags.fixture,
        inventory_file: flags.inventory,
        config_dir,
        data_dir,
        rebuild: flags.rebuild,
        daemon,
        restart: !flags.no_restart,
        model_directory,
        intra_op_threads: Some(threads),
        author_timeout_ms: flags.author_timeout_ms,
        phrase_batch: flags.phrase_batch,
    })?;
    for line in &report.probes {
        println!("{line}");
    }
    for line in &report.recommendations {
        println!("{line}");
    }
    if report.kept {
        println!("kept last graph: {}", report.note);
    } else {
        println!("placed {} unplaced {}", report.placed, report.unplaced);
        println!("validator {}", report.mode);
        println!("source {}", report.source);
    }
    println!(
        "external phrases {} phrases {}",
        report.phrases_external, report.phrase_status
    );
    if !report.phrase_warning.is_empty() {
        eprintln!("warning: {}", report.phrase_warning);
    }
    if report.phrase_status == "failed" {
        return Err(report.phrase_warning);
    }
    println!("enable: systemctl --user enable --now omarchy-voice-navigator-rebuild.path");
    println!("alternative: navigator watch");
    if let Err(err) = prepared {
        return Err(err);
    }
    Ok(())
}

fn prepare_model(rebuild: bool) -> Result<Option<std::path::PathBuf>, String> {
    let checkpoint = "english";
    let directory = cache_dir(checkpoint);
    let base = std::env::var("LAYA_ONNX_BASE").unwrap_or_else(|_| ONNX_BASE.to_string());
    let files = pins(checkpoint).ok_or_else(|| format!("unknown checkpoint {checkpoint}"))?;
    let download = UreqDownloader;
    let export = |dir: &std::path::Path| local_export(dir, checkpoint);
    match ensure(&EnsureInput {
        directory: &directory,
        checkpoint,
        base: &base,
        files,
        free_bytes: &free_bytes,
        download: &download,
        smoke: &smoke_model,
        export: Some(&export),
    }) {
        Ok(report) => {
            for line in report.lines {
                eprintln!("{line}");
            }
            eprintln!("model directory {}", report.directory.display());
            std::env::set_var("LAYA_ONNX_DIR", &report.directory);
            Ok(Some(report.directory))
        }
        Err(err) if err.offline() && rebuild => {
            eprintln!("navigator: {err}");
            Ok(None)
        }
        Err(ProvisionError::Missing(text)) => {
            let sample = file_url(&base, checkpoint, "model.onnx");
            if text.contains(&sample) || text.contains("HTTP 404") {
                Err(text)
            } else {
                Err(missing_message(&sample, 404))
            }
        }
        Err(err) => Err(err.to_string()),
    }
}

fn smoke_model(dir: &std::path::Path) -> Result<(), String> {
    let Some(daemon) = find_daemon() else {
        return Err(
            "navigator-daemon is not on PATH, so the model was not smoke-tested. Install the daemon and run `navigator setup` again. Nothing was installed."
                .into(),
        );
    };
    let output = std::process::Command::new(daemon)
        .arg("smoke")
        .arg("--model-dir")
        .arg(dir)
        .output()
        .map_err(|err| format!("smoke: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "smoke inference failed ({}). The files were kept. {stderr}",
            output.status
        ))
    }
}

fn fs_meminfo() -> String {
    std::fs::read_to_string("/proc/meminfo").unwrap_or_default()
}

fn watch_cli(args: &[String]) -> Result<(), String> {
    let flags = flags(args)?;
    let window = Duration::from_millis(flags.debounce_ms.unwrap_or(5000));
    let config_home = config_home();
    let data_home = data_home_parent();
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let paths = watch_paths(&config_home, &data_home, &data_dirs);
    for path in &paths {
        println!("watching {}", path.display());
    }
    let config_dir = flags.config_dir.unwrap_or_else(default_config_dir);
    let data_dir = flags.data_dir.unwrap_or_else(default_data_dir);
    if let Err(err) = prepare_model(true) {
        eprintln!("navigator: {err}");
    }
    let model_directory = {
        let dir = cache_dir("english");
        dir.join("model.onnx").is_file().then_some(dir)
    };
    navigator::watch_loop(&paths, window, || {
        let daemon = if std::env::var_os("LAYA_ONNX_DIR").is_none() {
            None
        } else {
            find_daemon()
        };
        match setup(&SetupRequest {
            fixture: None,
            inventory_file: None,
            config_dir: config_dir.clone(),
            data_dir: data_dir.clone(),
            rebuild: true,
            daemon,
            restart: true,
            model_directory: model_directory.clone(),
            intra_op_threads: None,
            author_timeout_ms: flags.author_timeout_ms,
            phrase_batch: flags.phrase_batch,
        }) {
            Ok(report) => {
                if report.kept {
                    eprintln!("navigator: kept last graph: {}", report.note);
                } else {
                    eprintln!(
                        "navigator: rebuilt source {} validator {}",
                        report.source, report.mode
                    );
                }
                eprintln!(
                    "navigator: external phrases {} phrases {}",
                    report.phrases_external, report.phrase_status
                );
                if !report.phrase_warning.is_empty() {
                    eprintln!("navigator: warning: {}", report.phrase_warning);
                }
            }
            Err(err) => eprintln!("navigator: {err}"),
        }
    })
}

fn find_daemon() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("navigator-daemon");
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        let candidate = dir.join("navigator-daemon");
        candidate.is_file().then_some(candidate)
    })
}

fn default_config_dir() -> PathBuf {
    config_home().join("omarchy-voice-navigator")
}

fn default_data_dir() -> PathBuf {
    data_home_parent().join("omarchy-voice-navigator")
}

fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
}

fn data_home_parent() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from(".local/share"))
}

fn print_help() {
    println!(
        "\
Usage: navigator setup [--fixture DIR] [--inventory PATH] [--config-dir DIR] [--data-dir DIR] [--rebuild] [--debounce-ms N] [--ai-timeout-ms N] [--phrase-batch N] [--no-laya] [--no-restart]
       navigator watch [--debounce-ms N] [--config-dir DIR] [--data-dir DIR]

setup probes the host, downloads the pinned Laya ONNX tree when it is
missing, extracts, builds, validates, and writes the config, inventory, graph,
word list, and key maps. playerctl is recommended. A missing tool is reported
and does not abort the actions that do not need it. Setup does not install
packages. A missing network connection prints a message and can be retried.
--rebuild keeps the checkpoint and the fallback block, debounces for 5 seconds,
and leaves the last graph in place when the new build fails.
--ai-timeout-ms is the per-batch phrase authoring budget (default 180000).
--phrase-batch is how many actions one authoring call covers (default 12).
A runtime handoff is usually 5 to 12 seconds. ai.timeout_ms bounds that wait
(default 60000). When authoring produces no external phrases, setup prints
a warning and exits non-zero. The summary line is `external phrases N`.
watch is the inotify alternative to the systemd path unit. It uses the same
5 second debounce and the same rebuild.

The fallback command in the config is the only external builder. An empty
command and an empty url make no network connection. This binary does not
open a url itself. Point command at a program when the endpoint speaks HTTPS.

enable: systemctl --user enable --now omarchy-voice-navigator-rebuild.path
alternative: navigator watch"
    );
}
