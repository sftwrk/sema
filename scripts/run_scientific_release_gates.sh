#!/bin/bash
# Fail-closed external scientific oracle gate for release/CI evidence.

set -euo pipefail

SEMA_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export CARGO="${CARGO:-/opt/homebrew/bin/cargo}"
export RUSTC="${RUSTC:-/opt/homebrew/bin/rustc}"
export RUSTDOC="${RUSTDOC:-/opt/homebrew/bin/rustdoc}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/sema-target-scientific-release}"
export SEMA_REQUIRE_PYTHON_PARITY=1
export SEMA_REQUIRE_SCIENCE_ORACLES=1
: "${SEMA_PYTHON:?SEMA_PYTHON must name the pinned CPython 3.12.12 scientific oracle}"
# The numeric W2 differential lane names its interpreter explicitly and has no
# fallback; the release gate supplies the same pinned oracle unless overridden.
export SEMA_W2_PYTHON="${SEMA_W2_PYTHON:-${SEMA_PYTHON}}"

cd "${SEMA_ROOT}"

# Run complete crate targets instead of an allowlist of historical suites. New
# kernels, oracle comparisons, VM integrations, and boundary tests must enter
# release evidence automatically rather than waiting for this script to change.
"${CARGO}" test --offline -p sema-math --all-targets -- --nocapture
"${CARGO}" test --offline -p sema-runtime --all-targets -- --nocapture
