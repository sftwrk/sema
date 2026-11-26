#!/usr/bin/env bash
# Install the currently qualified immutable native-core model generation.
set -euo pipefail
cd "$(dirname "$0")/.."
# Python runs only from a venv: PYTHON, else the checkout's .venv.
PYTHON="${PYTHON:-.venv/bin/python}"
if [ ! -x "$PYTHON" ]; then
  echo "get-models: no venv Python at $PYTHON; create .venv (python3 -m venv .venv) or set PYTHON" >&2
  exit 2
fi
exec "$PYTHON" scripts/install_models.py --write-config "$@"
