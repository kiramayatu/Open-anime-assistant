#!/usr/bin/env bash
# Dual-GPU llama.cpp (llama-server) launcher for Open Anime Assistant homelab
# Default target hardware:
#   GPU 0 (RTX 5060 Ti 16 GB) -> Port 8081: Main Brain + Vision / Multimodal
#   GPU 1 (RTX 3060 12 GB)    -> Port 8082: 14B Coding / Translation Specialist
#
# Usage:
#   GPU0_MODEL=/models/qwen2.5-vl-7b-q4_k_m.gguf \
#   GPU0_MMPROJ=/models/mmproj-qwen2.5-vl-7b-f16.gguf \
#   GPU1_MODEL=/models/qwen2.5-coder-14b-instruct-q4_k_m.gguf \
#   ./scripts/start_homelab_llama.sh
#
# Then in Web Studio -> Settings -> LLM Providers, add two OpenAI-Compatible providers:
#   - Main + Vision: http://127.0.0.1:8081/v1
#   - Coding:        http://127.0.0.1:8082/v1
#   - Reviewer:      (Optional) your 1 Cloud provider (Claude / Gemini / OpenAI)

set -euo pipefail

LLAMA_SERVER_BIN="${LLAMA_SERVER_BIN:-llama-server}"
BIND_HOST="${LLAMA_BIND_HOST:-127.0.0.1}"

GPU0_INDEX="${GPU0_INDEX:-0}"
GPU0_PORT="${GPU0_PORT:-8081}"
GPU0_MODEL="${GPU0_MODEL:-}"
GPU0_MMPROJ="${GPU0_MMPROJ:-}"
GPU0_CTX="${GPU0_CTX:-16384}"
GPU0_ALIAS="${GPU0_ALIAS:-main-vision}"

GPU1_INDEX="${GPU1_INDEX:-1}"
GPU1_PORT="${GPU1_PORT:-8082}"
GPU1_MODEL="${GPU1_MODEL:-}"
GPU1_CTX="${GPU1_CTX:-12288}"
GPU1_ALIAS="${GPU1_ALIAS:-coder-14b}"

if ! command -v "${LLAMA_SERVER_BIN}" >/dev/null 2>&1; then
  echo "Error: '${LLAMA_SERVER_BIN}' not found in PATH. Install llama.cpp or set LLAMA_SERVER_BIN." >&2
  exit 1
fi

if [[ -z "${GPU0_MODEL}" && -z "${GPU1_MODEL}" ]]; then
  echo "Set at least one of GPU0_MODEL or GPU1_MODEL (path to .gguf file)." >&2
  exit 1
fi

PIDS=()
cleanup() {
  echo ""
  echo "Stopping llama-server instances..."
  for pid in "${PIDS[@]:-}"; do
    if kill -0 "${pid}" 2>/dev/null; then
      kill "${pid}" 2>/dev/null || true
    fi
  done
  wait || true
}
trap cleanup INT TERM EXIT

if [[ -n "${GPU0_MODEL}" ]]; then
  GPU0_ARGS=(
    --model "${GPU0_MODEL}"
    --alias "${GPU0_ALIAS}"
    --host "${BIND_HOST}"
    --port "${GPU0_PORT}"
    --ctx-size "${GPU0_CTX}"
    --n-gpu-layers 99
    --flash-attn on
    --metrics
  )
  if [[ -n "${GPU0_MMPROJ}" ]]; then
    GPU0_ARGS+=(--mmproj "${GPU0_MMPROJ}")
  fi
  echo "[GPU ${GPU0_INDEX}] Starting ${GPU0_ALIAS} on http://${BIND_HOST}:${GPU0_PORT}/v1 ..."
  CUDA_VISIBLE_DEVICES="${GPU0_INDEX}" "${LLAMA_SERVER_BIN}" "${GPU0_ARGS[@]}" &
  PIDS+=("$!")
fi

if [[ -n "${GPU1_MODEL}" ]]; then
  GPU1_ARGS=(
    --model "${GPU1_MODEL}"
    --alias "${GPU1_ALIAS}"
    --host "${BIND_HOST}"
    --port "${GPU1_PORT}"
    --ctx-size "${GPU1_CTX}"
    --n-gpu-layers 99
    --flash-attn on
    --metrics
  )
  echo "[GPU ${GPU1_INDEX}] Starting ${GPU1_ALIAS} on http://${BIND_HOST}:${GPU1_PORT}/v1 ..."
  CUDA_VISIBLE_DEVICES="${GPU1_INDEX}" "${LLAMA_SERVER_BIN}" "${GPU1_ARGS[@]}" &
  PIDS+=("$!")
fi

echo "Dual-GPU llama-server running. Press Ctrl+C to stop."
wait

