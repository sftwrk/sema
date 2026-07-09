#!/usr/bin/env bash
# Regenerate the golden vectors from the faithful Python references.
#
# These references are stdlib-only transcriptions of the deterministic cores of
# SymbolicAI / a deep-research agent (belief, usage, provenance, budget). Running them
# produces the golden `key=value` files that the Sema ports must reproduce
# (asserted by crates/sema-runtime/tests/equiv_neurosymbolic.rs).
#
# Uses the repo virtualenv python so the .agents venv policy is satisfied.
set -euo pipefail
cd "$(dirname "$0")"

PY="../../../../.venv/bin/python3"   # cortex/.venv relative to reference/
[ -x "$PY" ] || PY="python3"

mkdir -p golden
for name in belief usage provenance budget cache loop document purify; do
    "$PY" "${name}_ref.py" > "golden/${name}.txt"
    echo "regenerated golden/${name}.txt"
done
