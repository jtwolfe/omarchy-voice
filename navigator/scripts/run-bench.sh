#!/usr/bin/env bash
# Download the navigator-bench release and the classic Laya ONNX checkpoints
# into the user cache, then run english and multilingual.
# Writes only under ${XDG_CACHE_HOME:-$HOME/.cache}/omarchy-voice-navigator.
# No root, no package manager, no files outside that cache.
set -euo pipefail

TAG="bench-v0.1.0"
REPO="${NAVIGATOR_BENCH_REPO:?Historical helper requires a separately published benchmark release}"
# Pinned fused export (export_onnx.py --verify). convaiinnovations/laya has no model.onnx.
HF_ROOT="https://huggingface.co/gueyenono/laya-onnx/resolve/b8c5eef549fd86632a7d5bee21b528958ae2c81f"
ONNX_BASE="${LAYA_ONNX_BASE:-}"
declare -A SHA=(
  ["english/model.onnx"]="3f46b73df0a05c94d4a0ac16281a817b224295719ddf83e0460dec992b278737"
  ["english/model.onnx.data"]="afcc11e72b59193fbec6e5dc8b693c9baa81cf66bec53279cefd687b318c3199"
  ["english/rl_agent_config.json"]="ae287b56bbcf5f8c4f4541ae9dfd00c914c4c48b940b8398c3058af37ba92bbd"
  ["english/tokenizer/tokenizer.json"]="6c8aaa9a542084f2457eab775d4eeb51f92a70c0fd9de28d5edb0ddec3c08d30"
  ["english/tokenizer/tokenizer_config.json"]="50044de60daaa73df97d262e15a40d4faf0160e7d742df64b377877a1320dd12"
  ["multilingual/model.onnx"]="1e0a2aa1264f7ad3d6e83546563eb2be29b020facc4cada8b36221a79ef57bf2"
  ["multilingual/model.onnx.data"]="f01238e183ace77661282e4eb2dd9b872c7044cb9678f904cf409e6cc1146d09"
  ["multilingual/rl_agent_config.json"]="25061739243b617ad88d1219ba6f8a9c86c5881ca28df024fa2d9b3b2fcc30c6"
  ["multilingual/tokenizer/tokenizer.json"]="609d8f4c067cd3950f88594c5a802616cea245823836ef5848ee4fc40aab5b6f"
  ["multilingual/tokenizer/tokenizer_config.json"]="6c6b2d8e3c84ce0e671c129cd6b374b235d6f9863042a5836358d00a89bbb5a1"
)
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/omarchy-voice-navigator"
RELEASE="https://github.com/${REPO}/releases/download/${TAG}"

# Fused layout from laya-onnx 0.1.0 (FUSED_ARTIFACT_FILES in model_artifacts.rs).
# English lives at the bundle root. Multilingual lives in the multilingual/ folder.
FILES=(
  model.onnx
  model.onnx.data
  rl_agent_config.json
  tokenizer/tokenizer.json
  tokenizer/tokenizer_config.json
)

dry=0
extra=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run)
      dry=1
      shift
      ;;
    --cache)
      CACHE="${2:?--cache needs a directory}"
      shift 2
      ;;
    --onnx-base)
      ONNX_BASE="${2:?--onnx-base needs a URL}"
      shift 2
      ;;
    --help|-h)
      cat <<EOF
Usage: run-bench.sh [--dry-run] [--cache DIR] [--onnx-base URL] [-- extra navigator-bench args]

Downloads ${RELEASE} and the fused ONNX files into the cache, then runs both checkpoints.
The default URL is ${HF_ROOT}. Files are checked against the sha256 table in this
script. Pass --onnx-base (or set LAYA_ONNX_BASE) only for a tree with those same
bytes: english at the base, multilingual in multilingual/. See docs/MODEL-PROVISIONING.md.

Expected downloads:
  navigator-bench about 40 MB (ONNX Runtime 1.31 is linked in), plus run-bench.sh and SHA256SUMS
  english model.onnx 2788111 bytes; model.onnx.data 1685175296 bytes (1.69 GB)
  multilingual model.onnx 2235491 bytes; model.onnx.data 1287635968 bytes
  english tokenizer.json 3583228 bytes
  multilingual tokenizer.json 34363188 bytes

Arguments after -- are passed to both navigator-bench runs
(for example: run-bench.sh -- --runs 10 --threads 4).
EOF
      exit 0
      ;;
    --)
      shift
      extra=("$@")
      break
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

BIN="${CACHE}/bin"
MODELS="${CACHE}/models"
RESULTS="${CACHE}/results"

model_prefix() {
  local model="$1"
  local root="${HF_ROOT}"
  if [[ -n "${ONNX_BASE}" ]]; then
    root="${ONNX_BASE%/}"
  fi
  if [[ "${model}" == "english" ]]; then
    printf '%s\n' "${root}"
  else
    printf '%s\n' "${root}/${model}"
  fi
}

echo "cache: ${CACHE}"
echo "release: ${RELEASE}"
echo "expected model sizes: english model.onnx.data 1685175296 bytes (1.69 GB); multilingual model.onnx.data 1287635968 bytes"

if [[ "$dry" -eq 1 ]]; then
  echo "would download ${RELEASE}/SHA256SUMS and the files it lists into ${BIN}"
  for model in english multilingual; do
    prefix="$(model_prefix "${model}")"
    for file in "${FILES[@]}"; do
      echo "would download ${prefix}/${file}"
    done
    echo "would run: ${BIN}/navigator-bench --model ${model} --model-dir ${MODELS}/${model} --output ${RESULTS}/${model}.json ${extra[*]:-}"
  done
  exit 0
fi

if ! command -v curl >/dev/null 2>&1; then
  echo "curl is required to download the release and the models" >&2
  exit 1
fi

mkdir -p "${BIN}" "${RESULTS}" "${MODELS}/english" "${MODELS}/multilingual"

fetch() {
  local url="$1"
  local dest="$2"
  if [[ -s "${dest}" ]]; then
    return 0
  fi
  mkdir -p "$(dirname "${dest}")"
  echo "download ${url}" >&2
  curl -fL --retry 5 --retry-delay 2 -C - -o "${dest}.part" "${url}"
  mv "${dest}.part" "${dest}"
}

fetch "${RELEASE}/SHA256SUMS" "${BIN}/SHA256SUMS"
while read -r _sum name; do
  [[ -n "${name}" ]] || continue
  fetch "${RELEASE}/${name}" "${BIN}/${name}"
done < "${BIN}/SHA256SUMS"
(
  cd "${BIN}"
  sha256sum -c SHA256SUMS
)
chmod +x "${BIN}/navigator-bench"

# A response code is not proof of an ONNX graph. convaiinnovations/laya publishes
# safetensors. A prepared tree is --onnx-base / LAYA_ONNX_BASE, or an export from
# laya-rust/tools/export_onnx.py. See docs/MODEL-PROVISIONING.md.
probe_onnx() {
  local url="$1"
  local code
  code="$(curl -sI -L -o /dev/null -w '%{http_code}' "${url}" || true)"
  if [[ "${code}" != "200" ]]; then
    echo "ONNX file is not at ${url} (HTTP ${code})." >&2
    echo "HTTP status is not a verdict that the file was never uploaded." >&2
    echo "The pinned ONNX export was not at that URL. convaiinnovations/laya publishes model.safetensors, not ONNX." >&2
    echo "Pass --onnx-base URL (or LAYA_ONNX_BASE) for the same sha256, or see docs/MODEL-PROVISIONING.md." >&2
    echo "See docs/MODEL-PROVISIONING.md." >&2
    exit 1
  fi
}

verify_downloaded() {
  local path="$1"
  local min="$2"
  local size
  size="$(wc -c < "${path}")"
  if [[ "${size}" -lt "${min}" ]]; then
    echo "Downloaded ${path} is ${size} bytes. HTTP 200 only means the URL answered, not that it is ONNX." >&2
    echo "Export with laya-rust/tools/export_onnx.py or pass --onnx-base. See docs/MODEL-PROVISIONING.md." >&2
    exit 1
  fi
}

download_model() {
  local model="$1"
  local prefix
  prefix="$(model_prefix "${model}")"
  local dest="${MODELS}/${model}"
  local complete=1
  for file in "${FILES[@]}"; do
    if [[ ! -s "${dest}/${file}" ]]; then
      complete=0
    fi
  done
  if [[ "${complete}" -eq 1 ]]; then
    return 0
  fi
  probe_onnx "${prefix}/model.onnx"
  for file in "${FILES[@]}"; do
    fetch "${prefix}/${file}" "${dest}/${file}"
  done
  verify_downloaded "${dest}/model.onnx" 100000
  verify_downloaded "${dest}/model.onnx.data" 1000000
  for file in "${FILES[@]}"; do
    local expect="${SHA[${model}/${file}]}"
    local got
    got="$(sha256sum "${dest}/${file}" | awk '{print $1}')"
    if [[ "${got}" != "${expect}" ]]; then
      echo "checksum mismatch for ${dest}/${file}: expected ${expect}, got ${got}. The file was removed." >&2
      rm -f "${dest}/${file}"
      exit 1
    fi
  done
}

download_model english
download_model multilingual

export LD_LIBRARY_PATH="${BIN}${LD_LIBRARY_PATH:+:${LD_LIBRARY_PATH}}"

run_model() {
  local model="$1"
  "${BIN}/navigator-bench" \
    --model "${model}" \
    --model-dir "${MODELS}/${model}" \
    --output "${RESULTS}/${model}.json" \
    "${extra[@]}"
}

run_model english
run_model multilingual
