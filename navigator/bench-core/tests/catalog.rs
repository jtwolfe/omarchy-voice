use bench_core::{
    earliest_max_label, expected_download_lines, fused_artifact_files, hugging_face_url,
    human_summary, latency_questions, meets_latency_bar, meets_rss_bar, parse_args,
    parse_proc_status, report_json, resolve_threads, serving_thresholds, snap_level, summarize,
    worked_traversal, Checkpoint, CliError, HopRow, LatencyStats, QuestionRow, Report, Sample,
    DEFAULT_INTER_THREADS, DEFAULT_RUNS, DEFAULT_WARMUP, MEDIAN_BAR_MS, P95_BAR_MS,
    PERCENTILE_METHOD, RSS_BAR_BYTES, VEGA_RUST_RUNTIME,
};

#[test]
fn nearest_rank_percentiles_match_a_known_sample() {
    let stats = summarize(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0]).unwrap();
    assert_eq!(stats.n, 10);
    assert_eq!(stats.p50_ms, 5.0);
    assert_eq!(stats.p95_ms, 10.0);
    assert_eq!(stats.mean_ms, 5.5);
    assert_eq!(stats.min_ms, 1.0);
    assert_eq!(stats.max_ms, 10.0);
}

#[test]
fn a_single_sample_is_every_percentile() {
    let stats = summarize(&[42.5]).unwrap();
    assert_eq!(stats.p50_ms, 42.5);
    assert_eq!(stats.p95_ms, 42.5);
    assert_eq!(stats.mean_ms, 42.5);
}

#[test]
fn empty_samples_are_rejected() {
    assert!(summarize(&[]).is_err());
}

#[test]
fn unsorted_input_is_ordered_before_the_percentile() {
    let stats = summarize(&[30.0, 10.0, 20.0]).unwrap();
    assert_eq!(stats.p50_ms, 20.0);
    assert_eq!(stats.max_ms, 30.0);
}

#[test]
fn proc_status_rss_is_kibibytes_converted_to_bytes() {
    let text = "Name:\tnavigator-bench\nVmRSS:\t  2048 kB\nVmHWM:\t  4096 kB\n";
    let rss = parse_proc_status(text).unwrap();
    assert_eq!(rss.current_bytes, 2048 * 1024);
    assert_eq!(rss.peak_bytes, 4096 * 1024);
}

#[test]
fn proc_status_without_both_fields_is_absent() {
    assert!(parse_proc_status("VmRSS:\t  1 kB\n").is_none());
}

#[test]
fn defaults_match_the_roadmap_protocol() {
    let args = parse_args(&[]).unwrap();
    assert_eq!(args.model, Checkpoint::English);
    assert_eq!(args.runs, DEFAULT_RUNS);
    assert_eq!(DEFAULT_RUNS, 50);
    assert_eq!(args.warmup, DEFAULT_WARMUP);
    assert_eq!(DEFAULT_WARMUP, 3);
    assert_eq!(args.inter_threads, DEFAULT_INTER_THREADS);
    assert_eq!(args.inter_threads, 1);
    assert_eq!(args.threads, None);
    assert_eq!(
        args.output,
        std::path::PathBuf::from("navigator-bench.json")
    );
    assert!(!args.list_cases);
    assert!(args.model_dir.is_none());
}

#[test]
fn flags_select_multilingual_threads_and_paths() {
    let args = parse_args(&[
        "--model".into(),
        "multilingual".into(),
        "--threads".into(),
        "4".into(),
        "--inter-threads".into(),
        "2".into(),
        "--runs".into(),
        "10".into(),
        "--warmup".into(),
        "1".into(),
        "--model-dir".into(),
        "/models/multilingual".into(),
        "--output".into(),
        "out.json".into(),
        "--list-cases".into(),
    ])
    .unwrap();
    assert_eq!(args.model, Checkpoint::Multilingual);
    assert_eq!(args.model.as_str(), "multilingual");
    assert_eq!(args.threads, Some(4));
    assert_eq!(args.inter_threads, 2);
    assert_eq!(args.runs, 10);
    assert_eq!(args.warmup, 1);
    assert_eq!(args.model_dir.unwrap().as_os_str(), "/models/multilingual");
    assert_eq!(args.output.as_os_str(), "out.json");
    assert!(args.list_cases);
}

#[test]
fn unknown_model_and_zero_threads_fail() {
    assert!(matches!(
        parse_args(&["--model".into(), "vega".into()]),
        Err(CliError::Message(_))
    ));
    assert!(parse_args(&["--threads".into(), "0".into()]).is_err());
    assert!(parse_args(&["--runs".into(), "0".into()]).is_err());
}

#[test]
fn thread_default_is_the_available_core_count() {
    assert_eq!(resolve_threads(None, 4), 4);
    assert_eq!(resolve_threads(Some(2), 4), 2);
}

#[test]
fn latency_suite_covers_the_design_question_shapes() {
    let questions = latency_questions();
    let ids: Vec<_> = questions.iter().map(|q| q.id).collect();
    assert!(ids.contains(&"noul"));
    assert!(ids.contains(&"choice-2"));
    assert!(ids.contains(&"choice-4"));
    assert!(ids.contains(&"choice-5"));
    assert!(ids.contains(&"choice-6"));
    assert!(ids.contains(&"score"));

    let noul = questions.iter().find(|q| q.id == "noul").unwrap();
    assert_eq!(
        noul.instructions,
        "Does `item` belong on the same branch as `previous`?"
    );
    assert_eq!(
        noul.state,
        bench_core::StateSpec::Branch {
            item: "playback.playerctl.position.seconds.plus.seek-forward",
            previous: "playback.playerctl.position.seconds.minus.seek-back",
        }
    );
    assert!(noul.counts_toward_bar);

    let choice4 = questions.iter().find(|q| q.id == "choice-4").unwrap();
    assert_eq!(
        choice4.instructions,
        "Which volume does `transcript` ask for?"
    );
    assert_eq!(
        choice4.options.iter().map(|o| o.label).collect::<Vec<_>>(),
        vec!["raise", "lower", "mute", "none"]
    );
    assert_eq!(
        choice4.state,
        bench_core::StateSpec::Transcript("turn the volume up")
    );
    assert!(choice4.options.iter().all(|o| o.description.is_none()));
    assert!(choice4.counts_toward_bar);

    let score = questions.iter().find(|q| q.id == "score").unwrap();
    assert_eq!(
        score.instructions,
        "How much volume does `transcript` ask for?"
    );
    assert_eq!(
        score.levels,
        vec!["a little", "some", "a lot", "much louder"]
    );
    assert_eq!(
        score.state,
        bench_core::StateSpec::Transcript("turn the volume up")
    );
    assert!(score.counts_toward_bar);

    for q in &questions {
        assert!(q.instructions.ends_with('?'), "{}", q.id);
        assert!(q.instructions.len() <= 80, "{}", q.id);
        match q.kind {
            bench_core::QKind::Choice => {
                assert!(q.instructions.contains("`transcript`"));
                let n = q.options.len();
                let expected: usize = q.id.trim_start_matches("choice-").parse().unwrap();
                assert_eq!(n, expected, "{}", q.id);
                assert_eq!(q.options.last().unwrap().label, "none");
            }
            bench_core::QKind::Score => assert!(q.instructions.contains("`transcript`")),
            bench_core::QKind::Noul => {
                assert!(q.instructions.contains("`item`"));
                assert!(q.instructions.contains("`previous`"));
            }
        }
    }
}

#[test]
fn worked_example_transcripts_come_from_the_utterance_file() {
    let file = include_str!("../../eval/utterances.jsonl");
    let worked: Vec<String> = file
        .lines()
        .filter(|line| line.contains("\"split\": \"worked\""))
        .map(|line| {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            v["utterance"].as_str().unwrap().to_string()
        })
        .collect();

    let questions = latency_questions();
    for id in ["choice-2", "choice-5", "choice-6"] {
        let q = questions.iter().find(|q| q.id == id).unwrap();
        match q.state {
            bench_core::StateSpec::Transcript(text) => {
                assert!(worked.iter().any(|u| u == text), "{id}: {text}");
            }
            _ => panic!("{id} should carry a transcript"),
        }
    }

    let traversal = worked_traversal();
    assert!(worked.iter().any(|u| u == traversal.utterance));
    assert!((3..=4).contains(&traversal.hops.len()));
    assert_eq!(traversal.utterance, "skip ahead a bit");
    assert_eq!(
        traversal.hops[0].instructions,
        "Which area does `transcript` ask for?"
    );
    assert_eq!(
        traversal.hops.last().unwrap().instructions,
        "How much seek does `transcript` ask for?"
    );
    assert_eq!(
        traversal.hops.last().unwrap().levels,
        vec![
            "a little",
            "a bit",
            "a while",
            "a long way",
            "a very long way"
        ]
    );
}

#[test]
fn serving_map_matches_the_traversal_contract() {
    let map = serving_thresholds();
    let get = |key: &str| map.iter().find(|(k, _)| *k == key).unwrap().1;
    assert_eq!(get("choice:2"), 0.80);
    assert_eq!(get("choice:3-5"), 0.75);
    assert_eq!(get("choice:6-10"), 0.85);
    assert_eq!(get("choice:11+"), 0.95);
    assert_eq!(get("score:2"), 0.80);
    assert_eq!(get("score:3-5"), 0.75);
    assert_eq!(get("score:6-10"), 0.85);
    assert_eq!(get("score:11+"), 0.95);
    assert_eq!(get("noul:2"), 0.80);
    assert_eq!(get("default"), 0.85);
}

#[test]
fn tie_break_keeps_the_earliest_max_after_rounding() {
    let labels = ["raise", "lower", "mute", "none"];
    // 0.33496 and 0.33495 both round to 0.3350; the earlier label wins.
    assert_eq!(
        earliest_max_label(&labels, &[0.33496, 0.33495, 0.1, 0.2]).as_deref(),
        Some("raise")
    );
    assert_eq!(
        earliest_max_label(&labels, &[0.1, 0.9, 0.0, 0.0]).as_deref(),
        Some("lower")
    );
}

#[test]
fn score_snap_uses_the_lower_index_on_a_tie() {
    assert_eq!(snap_level(1.5, 4), 1);
    assert_eq!(snap_level(1.4, 4), 1);
    assert_eq!(snap_level(1.6, 4), 2);
    assert_eq!(snap_level(0.0, 4), 0);
    assert_eq!(snap_level(3.0, 4), 3);
    assert_eq!(snap_level(9.0, 4), 3);
}

#[test]
fn fused_download_list_matches_the_crate() {
    let files = fused_artifact_files();
    let remotes: Vec<_> = files.iter().map(|f| f.remote).collect();
    assert_eq!(
        remotes,
        vec![
            "model.onnx",
            "model.onnx.data",
            "rl_agent_config.json",
            "tokenizer/tokenizer.json",
            "tokenizer/tokenizer_config.json",
        ]
    );
    assert_eq!(
        hugging_face_url("english", "model.onnx"),
        "https://huggingface.co/gueyenono/laya-onnx/resolve/b8c5eef549fd86632a7d5bee21b528958ae2c81f/model.onnx"
    );
    assert_eq!(
        hugging_face_url("multilingual", "model.onnx.data"),
        "https://huggingface.co/gueyenono/laya-onnx/resolve/b8c5eef549fd86632a7d5bee21b528958ae2c81f/multilingual/model.onnx.data"
    );
    let lines = expected_download_lines().join("\n");
    assert!(lines.contains("1685175296"));
    assert!(lines.contains("1.69 GB"));
    assert!(lines.contains("ONNX Runtime 1.31"));
}

#[test]
fn vega_has_no_rust_runtime() {
    assert!(!VEGA_RUST_RUNTIME);
}

#[test]
fn runner_uses_the_crate_urls_and_the_cache_only() {
    let script = include_str!("../../scripts/run-bench.sh");
    assert!(script.contains(
        "https://huggingface.co/gueyenono/laya-onnx/resolve/b8c5eef549fd86632a7d5bee21b528958ae2c81f"
    ));
    assert!(script.contains("afcc11e72b59193fbec6e5dc8b693c9baa81cf66bec53279cefd687b318c3199"));
    let pins = include_str!("../../navigator/src/provision.rs");
    assert!(pins.contains("afcc11e72b59193fbec6e5dc8b693c9baa81cf66bec53279cefd687b318c3199"));
    assert!(script.contains("bench-v0.1.0"));
    assert!(script.contains("omarchy-voice-navigator"));
    assert!(script.contains("navigator-bench"));
    assert!(!script.contains("pacman"));
    assert!(!script.contains("sudo"));
    assert!(!script.contains("apt-get"));
    for file in fused_artifact_files() {
        assert!(script.contains(file.remote), "{}", file.remote);
    }
}

#[test]
fn binary_manifest_pins_laya_onnx_0_1_0() {
    let manifest = include_str!("../../navigator-bench/Cargo.toml");
    assert!(manifest.contains("laya-onnx"));
    assert!(manifest.contains("version = \"0.1.0\""));
    assert!(manifest.contains("https://github.com/NandhaKishorM/laya"));
}

#[test]
fn report_records_the_bar_and_omits_a_machine_name() {
    let stats = LatencyStats {
        n: 50,
        p50_ms: 210.0,
        p95_ms: 280.0,
        mean_ms: 220.0,
        max_ms: 310.0,
        min_ms: 190.0,
    };
    let report = sample_report(stats, 1_500_000_000);
    let json = report_json(&report);
    assert_eq!(json["checkpoint"], "english");
    assert_eq!(json["laya_onnx"], "0.1.0");
    assert_eq!(json["ort"], "2.0.0-rc.15");
    assert_eq!(json["onnxruntime"], "1.31.0");
    assert_eq!(json["onnx_layout"], "fused");
    assert_eq!(json["batch_size"], 1);
    assert_eq!(json["percentile"], PERCENTILE_METHOD);
    assert_eq!(json["vega_rust_runtime"], false);
    assert_eq!(json["bar"]["median_ms_max"], MEDIAN_BAR_MS);
    assert_eq!(json["bar"]["p95_ms_max"], P95_BAR_MS);
    assert_eq!(json["bar"]["rss_bytes_max"], RSS_BAR_BYTES);
    assert_eq!(json["bar"]["met"], true);
    assert_eq!(json["questions"][0]["id"], "noul");
    assert_eq!(json["questions"][0]["p50_ms"], 210.0);
    assert_eq!(json["traversal"]["utterance"], "skip ahead a bit");
    assert_eq!(json["traversal"]["hops"][0]["label"], "playback");
    let text = human_summary(&report);
    assert!(text.contains("english"));
    assert!(text.contains("p50"));
    assert!(text.contains("skip ahead a bit"));
    assert!(text.contains("met"));
    assert!(!text.to_lowercase().contains("hostname"));
    assert!(!text.contains("Omarchy"));
}

#[test]
fn a_slow_question_misses_the_latency_bar() {
    let slow = LatencyStats {
        n: 50,
        p50_ms: 450.0,
        p95_ms: 900.0,
        mean_ms: 500.0,
        max_ms: 1200.0,
        min_ms: 400.0,
    };
    assert!(!meets_latency_bar(&slow));
    assert!(!meets_rss_bar(RSS_BAR_BYTES + 1));
    let json = report_json(&sample_report(slow, RSS_BAR_BYTES + 1));
    assert_eq!(json["bar"]["met"], false);
}

fn sample_report(stats: LatencyStats, peak: u64) -> Report {
    Report {
        bench_version: "0.1.0".into(),
        laya_onnx: "0.1.0".into(),
        ort: "2.0.0-rc.15".into(),
        onnxruntime: "1.31.0".into(),
        laya_model: "laya-rl-agent".into(),
        checkpoint: "english".into(),
        checkpoint_dir: "english".into(),
        onnx_layout: "fused".into(),
        intra_op_threads: 4,
        inter_op_threads: 1,
        warmup: 3,
        runs: 50,
        cold_load_ms: 812.4,
        peak_rss_bytes: peak,
        rss_after_load_bytes: peak - 1000,
        rss_after_warmup_bytes: peak - 500,
        questions: vec![QuestionRow {
            question_id: "noul".into(),
            stats,
            sample: Sample {
                label: "no".into(),
                answer_confidence: 0.91,
                abstention: Some("passed".into()),
                act_probability: 0.88,
                score: None,
                probability: Some(0.22),
            },
            counts_toward_bar: true,
        }],
        traversal_utterance: "skip ahead a bit".into(),
        hops: vec![HopRow {
            index: 1,
            qtype: "choice".into(),
            label: "playback".into(),
            ms: 120.0,
        }],
        output_path: "navigator-bench.json".into(),
    }
}
