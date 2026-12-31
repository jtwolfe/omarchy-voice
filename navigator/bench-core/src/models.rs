/// One file of the fused ONNX layout `laya-onnx` 0.1.0 downloads.
/// Remote paths match `FUSED_ARTIFACT_FILES` in `laya-rust` `model_artifacts.rs`.
/// English is the Hugging Face bundle root. Every other checkpoint is a subfolder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub remote: &'static str,
    pub local: &'static str,
}

pub fn fused_artifact_files() -> &'static [ModelFile] {
    &[
        ModelFile {
            remote: "model.onnx",
            local: "model.onnx",
        },
        ModelFile {
            remote: "model.onnx.data",
            local: "model.onnx.data",
        },
        ModelFile {
            remote: "rl_agent_config.json",
            local: "rl_agent_config.json",
        },
        ModelFile {
            remote: "tokenizer/tokenizer.json",
            local: "tokenizer/tokenizer.json",
        },
        ModelFile {
            remote: "tokenizer/tokenizer_config.json",
            local: "tokenizer/tokenizer_config.json",
        },
    ]
}

pub fn hugging_face_repo() -> &'static str {
    "gueyenono/laya-onnx"
}

/// Pinned fused ONNX export. `convaiinnovations/laya` publishes safetensors only.
pub fn onnx_base() -> &'static str {
    "https://huggingface.co/gueyenono/laya-onnx/resolve/b8c5eef549fd86632a7d5bee21b528958ae2c81f"
}

pub fn hugging_face_url(checkpoint: &str, remote: &str) -> String {
    let root = onnx_base();
    if checkpoint == "english" {
        format!("{root}/{remote}")
    } else {
        format!("{root}/{checkpoint}/{remote}")
    }
}

/// Sizes documented in laya-rust `MODELS.md` for the fused export.
/// `model.onnx.data` is the weight sidecar. Tokenizer sizes are the files in the
/// same Hugging Face repository the exporter reads.
pub fn expected_download_lines() -> Vec<String> {
    vec![
        "english model.onnx 2788111 bytes; model.onnx.data 1685175296 bytes (1.69 GB); tokenizer.json 3583228 bytes".to_string(),
        "multilingual model.onnx 2235491 bytes; model.onnx.data 1287635968 bytes; tokenizer.json 34363188 bytes".to_string(),
        "release: navigator-bench with ONNX Runtime 1.31 linked in, run-bench.sh, SHA256SUMS (tag bench-v0.1.0)".to_string(),
    ]
}
