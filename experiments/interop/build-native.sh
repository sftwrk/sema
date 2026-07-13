#!/usr/bin/env bash
# Build + install the in-process Sema Python extension into a venv (INTEROP §4.1).
# Usage: experiments/interop/build-native.sh [path/to/venv/bin/python3]
set -euo pipefail
cd "$(dirname "$0")/../.."
PY="${1:-experiments/graphrag/python/.venv/bin/python3}"

"$PY" -m pip install -q maturin
"$PY" -m maturin build --release -m crates/sema-py/Cargo.toml -i "$PY"
WHEEL=$(ls -t crates/sema-py/target/wheels/sema-*.whl | head -1)
"$PY" -m pip install -q --force-reinstall "$WHEEL"
echo "installed $WHEEL"
"$PY" -c "import sema_lang_native; p = sema_lang_native.SemaProject('examples/graphrag'); print('in-process OK:', p.call('api_search', 'cosine'))"
