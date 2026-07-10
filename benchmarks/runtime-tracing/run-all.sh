#!/bin/bash
# Run every Sema runtime benchmark lane with the pinned toolchain and emit
# one consolidated report under results/. Large raw logs go to .sema/raw/.
#
# Usage: run-all.sh [--sema <binary>] [--build-tree <dir>] [--skip-build]
# Environment (pinned defaults for the wave-1.5 runner):
#   CARGO=/opt/homebrew/bin/cargo  RUSTC=/opt/homebrew/bin/rustc
#   RUSTDOC=/opt/homebrew/bin/rustdoc  CARGO_TARGET_DIR=/tmp/sema-target-perflanes

set -u -o pipefail

BENCH_DIR="$(cd "$(dirname "$0")" && pwd)"
SEMA_ROOT="$(cd "${BENCH_DIR}/../.." && pwd)"
export CARGO="${CARGO:-/opt/homebrew/bin/cargo}"
export RUSTC="${RUSTC:-/opt/homebrew/bin/rustc}"
export RUSTDOC="${RUSTDOC:-/opt/homebrew/bin/rustdoc}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/sema-target-perflanes}"

BUILD_TREE="${SEMA_BENCH_BUILD_TREE:-${SEMA_ROOT}}"
SEMA_BIN=""
SKIP_BUILD=0
while [ $# -gt 0 ]; do
  case "$1" in
    --sema) SEMA_BIN="$2"; shift 2 ;;
    --build-tree) BUILD_TREE="$2"; shift 2 ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
export SEMA_BENCH_BUILD_TREE="${BUILD_TREE}"

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
RESULTS="${BENCH_DIR}/results"
RAW="${BENCH_DIR}/.sema/raw/${STAMP}"
mkdir -p "${RESULTS}" "${RAW}"

BUDGETS="${BENCH_DIR}/budgets.json"
GRADE_BUDGETS=""
if [ -f "${BUDGETS}" ]; then
  GRADE_BUDGETS="--grade-budgets"
fi

echo "== toolchain =="
"${CARGO}" --version
"${RUSTC}" --version
python3 --version

if [ ${SKIP_BUILD} -eq 0 ]; then
  echo "== build (release, pinned toolchain, tree: ${BUILD_TREE}) =="
  ( cd "${BUILD_TREE}" && "${CARGO}" build -q --release -p sema-cli )
  BUILD_EXIT=$?
  echo "build exit: ${BUILD_EXIT}"
  if [ ${BUILD_EXIT} -ne 0 ]; then
    echo "release build failed; aborting" >&2
    exit 1
  fi
fi
if [ -z "${SEMA_BIN}" ]; then
  SEMA_BIN="${CARGO_TARGET_DIR}/release/sema"
fi
if [ ! -x "${SEMA_BIN}" ]; then
  echo "sema binary is not executable: ${SEMA_BIN}" >&2
  exit 1
fi
echo "binary: ${SEMA_BIN}"

FAILED_LANES=""

run_lane() {
  # run_lane <name> <command...>
  local name="$1"
  shift
  echo ""
  echo "== lane: ${name} =="
  "$@" 2>&1 | tee "${RAW}/${name}.log"
  local status=${PIPESTATUS[0]}
  echo "exit: ${status}"
  if [ "${status}" -ne 0 ]; then
    FAILED_LANES="${FAILED_LANES} ${name}"
  fi
  return 0
}

run_lane event_dense_audit python3 "${BENCH_DIR}/benchmark.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --warmups 3 --samples 20 --trace-level audit \
  --require-binary-arch arm64 --max-overhead-pct 350 \
  --json-out "${RESULTS}/lane-event_dense_audit.json"

run_lane event_dense_standard python3 "${BENCH_DIR}/benchmark.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --warmups 3 --samples 20 --trace-level standard \
  --require-binary-arch arm64 --max-p95-overhead-pct 5 \
  --json-out "${RESULTS}/lane-event_dense_standard.json"

run_lane kernel_dominant_audit python3 "${BENCH_DIR}/lane_runtime.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --lane kernel_dominant_audit --workload "${BENCH_DIR}/workloads/kernel" \
  --warmups 2 --samples 12 --trace-level audit --min-trace-events 24 \
  --json-out "${RESULTS}/lane-kernel_dominant_audit.json"

run_lane model_seam_audit python3 "${BENCH_DIR}/lane_runtime.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --lane model_seam_audit --workload "${BENCH_DIR}/workloads/model-seam" \
  --warmups 2 --samples 12 --trace-level audit --min-trace-events 1000 \
  --json-out "${RESULTS}/lane-model_seam_audit.json"

run_lane dap_attached python3 "${BENCH_DIR}/lane_dap.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --workload "${BENCH_DIR}/workloads/dap" --journal-level standard \
  --warmups 2 --samples 12 \
  --json-out "${RESULTS}/lane-dap_attached.json"

run_lane debug_web_serving python3 "${BENCH_DIR}/lane_debug_web.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --workload "${BENCH_DIR}/workload" --journal-level audit \
  --warmups 2 --samples 12 --reads-per-sample 40 \
  --json-out "${RESULTS}/lane-debug_web_serving.json"

run_lane replay_verification python3 "${BENCH_DIR}/lane_replay.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --workload "${BENCH_DIR}/workloads/dap" --journal-level audit \
  --warmups 2 --samples 12 \
  --json-out "${RESULTS}/lane-replay_verification.json"

echo ""
echo "== consolidate =="
# shellcheck disable=SC2086
python3 "${BENCH_DIR}/consolidate.py" \
  --results-dir "${RESULTS}" --gates "${BENCH_DIR}/gates.json" \
  --budgets "${BUDGETS}" ${GRADE_BUDGETS} \
  --out-json "${RESULTS}/consolidated.json" \
  --out-md "${RESULTS}/summary.md" | tee "${RAW}/consolidate.log"
CONSOLIDATE_EXIT=${PIPESTATUS[0]}

echo ""
echo "raw logs: ${RAW}"
echo "results : ${RESULTS}/consolidated.json ${RESULTS}/summary.md"
if [ -n "${FAILED_LANES}" ]; then
  echo "FAILED lanes:${FAILED_LANES}" >&2
  exit 1
fi
exit "${CONSOLIDATE_EXIT}"
