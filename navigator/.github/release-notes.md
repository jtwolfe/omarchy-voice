> Historical release template only. No release was published.

Portable x86_64 CPU build of navigator-bench for the classic Laya checkpoints (laya-onnx 0.1.0, ort 2.0.0-rc.15, ONNX Runtime 1.31.0 linked into the binary).

Assets are the binary, run-bench.sh, and SHA256SUMS. ONNX Runtime is linked in, so the release has no separate runtime library. The binary still needs glibc (2.38 or newer) and libstdc++ (GLIBCXX_3.4.31 or newer) from the host. If a future build needs another shared library, that file is in this release and the runner script puts the download directory on LD_LIBRARY_PATH.


The script writes only under ~/.cache/omarchy-voice-navigator/. It downloads this release, then the fused checkpoint files model.onnx, model.onnx.data, rl_agent_config.json, tokenizer/tokenizer.json, and tokenizer/tokenizer_config.json from https://huggingface.co/gueyenono/laya-onnx/resolve/b8c5eef549fd86632a7d5bee21b528958ae2c81f (english at that commit, multilingual under multilingual/). Each file is checked against the sha256 table in the script. convaiinnovations/laya publishes model.safetensors and is not the source.

Documented fused-export sizes: english model.onnx 2788111 bytes and model.onnx.data 1685175296 bytes (1.69 GB); multilingual model.onnx 2235491 bytes and model.onnx.data 1287635968 bytes. Tokenizer files are 3583228 bytes (english) and 34363188 bytes (multilingual).

laya-onnx does not load Vega. The JSON report sets vega_rust_runtime to false.
