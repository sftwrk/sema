#!/usr/bin/env bash
# Install the currently qualified immutable native-core model generation.
set -euo pipefail
cd "$(dirname "$0")/.."
exec "${PYTHON:-python3}" scripts/install_models.py --write-config "$@"
