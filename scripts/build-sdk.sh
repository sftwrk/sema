#!/usr/bin/env bash
# Build the SDK Python environment for the multimodal capabilities (vision/OCR/
# STT/TTS). Creates sdk/python/.venv and installs the small-model backends.
# The models themselves download on first use. Usage: scripts/build-sdk.sh
set -euo pipefail
cd "$(dirname "$0")/.."

PY="${SEMA_BOOTSTRAP_PYTHON:-python3}"
if [ ! -x sdk/python/.venv/bin/python3 ]; then
  "$PY" -m venv sdk/python/.venv
fi
VENV=sdk/python/.venv/bin/python3
"$VENV" -m pip install -q --upgrade pip
echo "installing SDK model backends (transformers[torch], easyocr, ...) — this is a few GB"
"$VENV" -m pip install -e "sdk/python[models]"

echo "verifying:"
"$VENV" -c "import torch,transformers,easyocr; print('torch',torch.__version__,'transformers',transformers.__version__,'mps',torch.backends.mps.is_available())"
cat <<MSG

SDK ready. Point a project's sema.toml at this interpreter:
  [python]
  bin = "<repo>/sdk/python/.venv/bin/python3"
Then:  sema run examples/sdk-multimodal
MSG
