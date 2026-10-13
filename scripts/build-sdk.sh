#!/usr/bin/env bash
# Explicit package-only fixture bootstrap or locked Python model environment.
# This script never builds a CLI and never runs model inference.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO"
SEMA_BINARY="${SEMA_BINARY:-$REPO/target/debug/sema}"
[[ "$SEMA_BINARY" = /* ]] || SEMA_BINARY="$REPO/$SEMA_BINARY"
[[ -x "$SEMA_BINARY" ]] || { echo "Missing existing executable: $SEMA_BINARY" >&2; exit 1; }
mode="${1:---models}"
[[ "$mode" == --models || "$mode" == --package-only ]] || { echo 'usage: scripts/build-sdk.sh [--package-only|--models]' >&2; exit 1; }
for consumer in sdk-demo sdk-multimodal; do
  (cd "$REPO/examples/$consumer" && "$SEMA_BINARY" add "$REPO/sdk/sema")
done
if [[ "$mode" == --package-only ]]; then
  printf '%s\n' 'Canonical sema_sdk installed into both consumer runtime package stores.' 'Portable profiles: scripted text tools and explicitly selected fixture bridge only.' 'Fixture bridge requires an admitted Python interpreter; no real-model inference qualification is implied.'
  exit 0
fi
UV="${SEMA_UV:-uv}"
[[ "$("$UV" --version)" == "uv 0.9.17" ]] || { echo 'requires managed uv 0.9.17' >&2; exit 1; }
"$UV" sync --project sdk/python --locked --extra models --group build --python 3.12.12
sdk/python/.venv/bin/python -c 'import torch, transformers; print("torch", torch.__version__, "transformers", transformers.__version__)'
printf '%s\n' 'Canonical package and locked declared model extras installed; inference was NOT run.' "Set consumer [python] bin to $REPO/sdk/python/.venv/bin/python." 'Real all-capability acceptance additionally requires qualified easyocr/soundfile/torchvision/sacremoses, genuine licensed HF assets including the CMU-Arctic speaker dataset, and a real-model CLI with configured native text/Whisper/image models.' 'Missing prerequisites are BLOCKED, never a fixture fallback.' 'Only after those prerequisites are independently provisioned, explicitly attempt:' "  SEMA_SDK_MULTIMODAL_BACKEND=real \"$SEMA_BINARY\" run \"$REPO/examples/sdk-multimodal\""
