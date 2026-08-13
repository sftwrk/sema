#!/usr/bin/env bash
# Regenerate the golden vectors from the Python reference oracles.
#
# Each reference is a stdlib-only implementation of one deterministic core that a
# `std.*` module replaces (belief, usage, provenance, budget, cache, loop,
# document, purify). Running them produces the golden `key=value` files that the
# Sema ports must reproduce (asserted by
# crates/sema-runtime/tests/equiv_neurosymbolic.rs).
#
# The interpreter is named by the operator through SEMA_PYTHON. There is no
# compiled-in default: these references are stdlib-only, so any CPython works,
# but a golden must be attributable to the exact interpreter that produced it.
set -euo pipefail
cd "$(dirname "$0")"

PY="${SEMA_PYTHON:?set SEMA_PYTHON to the python3 that should regenerate the goldens}"

mkdir -p golden
for name in belief usage provenance budget cache loop document purify; do
    "$PY" "${name}_ref.py" > "golden/${name}.txt"
    echo "regenerated golden/${name}.txt"
done
