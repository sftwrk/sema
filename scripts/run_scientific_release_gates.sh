#!/bin/bash
# Fail-closed external scientific oracle gate for release/CI evidence.

set -euo pipefail

SEMA_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export CARGO="${CARGO:-/opt/homebrew/bin/cargo}"
export RUSTC="${RUSTC:-/opt/homebrew/bin/rustc}"
export RUSTDOC="${RUSTDOC:-/opt/homebrew/bin/rustdoc}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/sema-target-scientific-release}"
export SEMA_REQUIRE_PYTHON_PARITY=1
: "${SEMA_PYTHON:?SEMA_PYTHON must name the pinned CPython 3.12.12 scientific oracle}"

cd "${SEMA_ROOT}"
"${CARGO}" test --offline -p sema-math \
  --test cas_oracle --test ad_oracle --test jvp_oracle --test convolution_oracle --test cross_correlation_oracle \
  --test numerics_oracle --test lp_oracle --test number_theory_oracle --test statistics_oracle --test normal_distribution_oracle --test bezout_oracle \
  --test equation_rounding_numpy_oracle --test prime_interpolation_oracle \
  --test sparse_complex_oracle --test linalg --test svd_oracle --test kernels \
  -- --nocapture

# Keep the advertised million-sample statistics boundary release-blocking. The
# external oracle intentionally uses smaller corpora and cannot cover this cap.
"${CARGO}" test --offline -p sema-math --lib statistics::tests -- --nocapture

"${CARGO}" test --offline -p sema-runtime \
  --test equation_ad --test equation_calculus --test equation_number_theory --test equation_statistics --test equation_normal_distribution \
  --test equation_convolution --test equation_cross_correlation \
  --test equation_bezout --test equation_ode --test equation_lp --test equation_linalg \
  --test equation_rounding --test equation_interpolation --test equation_sparse_complex --test complex_tensor \
  -- --nocapture

"${CARGO}" test --offline -p sema-runtime \
  --test scientific_domains modint_ \
  -- --nocapture

"${CARGO}" test --offline -p sema-runtime \
  --test examples_run scientific_domains_runs_and_passes_silver_assurance \
  -- --nocapture

# First-axis Tensor indexing is the public integration boundary for equation
# vector results; exercise its zero-tail and bounded-copy invariants explicitly.
"${CARGO}" test --offline -p sema-runtime --lib tensor_first_axis -- --nocapture
