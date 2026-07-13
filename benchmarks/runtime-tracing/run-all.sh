#!/bin/bash
# Run every Sema runtime benchmark lane with the pinned toolchain and emit
# one consolidated report under results/. Large raw logs go to .sema/raw/.
#
# Usage: run-all.sh [--sema <binary>] [--nojournal-sema <binary>]
#                   [--build-tree <dir>] [--skip-build]
# Environment (pinned defaults for the wave-1.5 runner):
#   CARGO=/opt/homebrew/bin/cargo  RUSTC=/opt/homebrew/bin/rustc
#   RUSTDOC=/opt/homebrew/bin/rustdoc  CARGO_TARGET_DIR=/tmp/sema-target-perflanes

set -u -o pipefail

BENCH_DIR="$(cd "$(dirname "$0")" && pwd)"
SEMA_ROOT="$(cd "${BENCH_DIR}/../.." && pwd)"
OUTPUT_BENCH_DIR="${SEMA_BENCH_OUTPUT_DIR:-${BENCH_DIR}}"
export CARGO="${CARGO:-/opt/homebrew/bin/cargo}"
export RUSTC="${RUSTC:-/opt/homebrew/bin/rustc}"
export RUSTDOC="${RUSTDOC:-/opt/homebrew/bin/rustdoc}"
export PYTHON="${PYTHON:-/opt/homebrew/bin/python3}"
export PATH="/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR="$(mktemp -d "${TMPDIR:-/tmp}/sema-target-perflanes.XXXXXX")"
fi
export CARGO_TARGET_DIR

BUILD_TREE="${SEMA_BENCH_BUILD_TREE:-${SEMA_ROOT}}"
SEMA_BIN=""
NOJOURNAL_BIN=""
NOJOURNAL_TARGET_DIR="${CARGO_TARGET_DIR}-nojournal"
SKIP_BUILD=0
while [ $# -gt 0 ]; do
  case "$1" in
    --sema) SEMA_BIN="$2"; shift 2 ;;
    --nojournal-sema) NOJOURNAL_BIN="$2"; shift 2 ;;
    --build-tree) BUILD_TREE="$2"; shift 2 ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
export SEMA_BENCH_BUILD_TREE="${BUILD_TREE}"

STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
RESULTS="${OUTPUT_BENCH_DIR}/results"
RAW="${OUTPUT_BENCH_DIR}/.sema/raw/${STAMP}"
mkdir -p "${RESULTS}" "${RAW}"
# Stable result paths describe this suite only. Timestamped raw logs retain
# history; stale lane JSON must never make a failed current lane look green.
for stale_result in "${RESULTS}"/lane-*.json; do
  if [ -e "${stale_result}" ]; then
    rm -f -- "${stale_result}"
  fi
done

BUDGETS="${BENCH_DIR}/budgets.json"

echo "== toolchain =="
"${CARGO}" --version
"${RUSTC}" --version
"${PYTHON}" --version
if [ "$(uname -m)" != "arm64" ] \
  || [ "$("${PYTHON}" -c 'import platform; print(platform.machine())')" != "arm64" ] \
  || ! file "${PYTHON}" | grep -q 'arm64'; then
  echo "performance release matrix requires a native arm64 host and Python" >&2
  exit 1
fi

if [ ${SKIP_BUILD} -eq 0 ]; then
  echo "== build (release, pinned toolchain, tree: ${BUILD_TREE}) =="
  ( cd "${BUILD_TREE}" && "${CARGO}" build -q --locked --offline --release -p sema-cli )
  BUILD_EXIT=$?
  echo "build exit: ${BUILD_EXIT}"
  if [ ${BUILD_EXIT} -ne 0 ]; then
    echo "release build failed; aborting" >&2
    exit 1
  fi
  echo "== build (release, sema-runtime/no-journal, same tree) =="
  ( cd "${BUILD_TREE}" && CARGO_TARGET_DIR="${NOJOURNAL_TARGET_DIR}" \
      "${CARGO}" build -q --locked --offline --release -p sema-cli --features no-journal )
  BUILD_EXIT=$?
  echo "no-journal build exit: ${BUILD_EXIT}"
  if [ ${BUILD_EXIT} -ne 0 ]; then
    echo "no-journal release build failed; aborting" >&2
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
if [ -z "${NOJOURNAL_BIN}" ]; then
  NOJOURNAL_BIN="${NOJOURNAL_TARGET_DIR}/release/sema"
fi
if [ ! -x "${NOJOURNAL_BIN}" ]; then
  echo "no-journal sema binary is not executable: ${NOJOURNAL_BIN}" >&2
  exit 1
fi
echo "baseline binary  : ${SEMA_BIN}"
echo "no-journal binary: ${NOJOURNAL_BIN}"

if [ "${SEMA_BENCH_SNAPSHOT_ACTIVE:-0}" != "1" ]; then
  SNAPSHOT_PARENT="$(mktemp -d "${TMPDIR:-/tmp}/sema-runtime-snapshot.XXXXXX")"
  if ! SNAPSHOT_OUTPUT=$("${PYTHON}" "${BENCH_DIR}/bootstrap_snapshot.py" \
      --source-root "${BUILD_TREE}" --baseline "${SEMA_BIN}" \
      --nojournal "${NOJOURNAL_BIN}" --output-parent "${SNAPSHOT_PARENT}"); then
    rm -rf -- "${SNAPSHOT_PARENT}"
    echo "runtime benchmark snapshot bootstrap failed" >&2
    exit 1
  fi
  IFS=$'\t' read -r SNAPSHOT_ROOT SNAPSHOT_SEMA_BIN SNAPSHOT_NOJOURNAL_BIN \
    <<< "${SNAPSHOT_OUTPUT}"
  export SEMA_BENCH_SNAPSHOT_ACTIVE=1
  export SEMA_BENCH_SNAPSHOT_PARENT="${SNAPSHOT_PARENT}"
  export SEMA_BENCH_SOURCE_ROOT="${BUILD_TREE}"
  export SEMA_BENCH_HARNESS_ROOT="${SNAPSHOT_ROOT}"
  export SEMA_BENCH_SNAPSHOT_MANIFEST="${SNAPSHOT_ROOT}/snapshot.json"
  export SEMA_BENCH_OUTPUT_DIR="${OUTPUT_BENCH_DIR}"
  exec "${SNAPSHOT_ROOT}/benchmarks/runtime-tracing/run-all.sh" \
    --sema "${SNAPSHOT_SEMA_BIN}" --nojournal-sema "${SNAPSHOT_NOJOURNAL_BIN}" \
    --build-tree "${BUILD_TREE}" --skip-build
fi
TMP_BASE="$(cd "${TMPDIR:-/tmp}" && pwd -P)"
SNAPSHOT_PARENT_REAL="$(cd "${SEMA_BENCH_SNAPSHOT_PARENT}" 2>/dev/null && pwd -P)"
SNAPSHOT_ROOT_REAL="$(cd "${SEMA_BENCH_HARNESS_ROOT}" 2>/dev/null && pwd -P)"
case "${SNAPSHOT_PARENT_REAL}" in
  "${TMP_BASE}"/sema-runtime-snapshot.*) ;;
  *) echo "invalid runtime benchmark snapshot parent" >&2; exit 1 ;;
esac
case "${SNAPSHOT_ROOT_REAL}" in
  "${SNAPSHOT_PARENT_REAL}"/snapshot-*/sema) ;;
  *) echo "invalid runtime benchmark snapshot root" >&2; exit 1 ;;
esac
if [ "${SNAPSHOT_ROOT_REAL}" != "${SEMA_ROOT}" ] \
  || [ ! -O "${SNAPSHOT_PARENT_REAL}" ] \
  || [ -L "${SNAPSHOT_ROOT_REAL}/snapshot.owner" ] \
  || [ ! -f "${SNAPSHOT_ROOT_REAL}/snapshot.owner" ] \
  || [ "$(cat "${SNAPSHOT_ROOT_REAL}/snapshot.owner" 2>/dev/null)" != "${SNAPSHOT_PARENT_REAL}" ]; then
  echo "runtime benchmark snapshot ownership validation failed" >&2
  exit 1
fi
cleanup_snapshot() {
  chmod -R u+w -- "${SNAPSHOT_PARENT_REAL}" 2>/dev/null
  rm -rf -- "${SNAPSHOT_PARENT_REAL}"
}
trap cleanup_snapshot EXIT
if [ -L "${SNAPSHOT_ROOT_REAL}/snapshot.json" ] \
  || [ ! -f "${SNAPSHOT_ROOT_REAL}/snapshot.json" ]; then
  echo "runtime benchmark snapshot manifest validation failed" >&2
  exit 1
fi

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

run_lane event_dense_audit "${PYTHON}" "${BENCH_DIR}/benchmark.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --warmups 3 --samples 60 --trace-level audit \
  --require-binary-arch arm64 --max-overhead-pct 350 \
  --json-out "${RESULTS}/lane-event_dense_audit.json"

run_lane event_dense_standard "${PYTHON}" "${BENCH_DIR}/benchmark.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --warmups 3 --samples 60 --trace-level standard \
  --require-binary-arch arm64 --max-p95-overhead-pct 5 \
  --json-out "${RESULTS}/lane-event_dense_standard.json"

run_lane kernel_standard_release "${PYTHON}" "${BENCH_DIR}/lane_runtime.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --lane kernel_standard_release --workload "${BENCH_DIR}/workloads/kernel" \
  --warmups 3 --samples 60 --trace-level standard --min-trace-events 24 \
  --required-effect-op observe.record --required-effect-count 24 \
  --max-p95-overhead-pct 5 \
  --json-out "${RESULTS}/lane-kernel_standard_release.json"

run_lane kernel_dominant_audit "${PYTHON}" "${BENCH_DIR}/lane_runtime.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --lane kernel_dominant_audit --workload "${BENCH_DIR}/workloads/kernel" \
  --warmups 3 --samples 60 --trace-level audit --min-trace-events 24 \
  --json-out "${RESULTS}/lane-kernel_dominant_audit.json"

run_lane model_seam_audit "${PYTHON}" "${BENCH_DIR}/lane_runtime.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --lane model_seam_audit --workload "${BENCH_DIR}/workloads/model-seam" \
  --runtime-engine "tree-walker+MockEngine" \
  --warmups 3 --samples 60 --trace-level audit --min-trace-events 1000 \
  --json-out "${RESULTS}/lane-model_seam_audit.json"

run_lane dap_attached "${PYTHON}" "${BENCH_DIR}/lane_dap.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --workload "${BENCH_DIR}/workloads/dap" --journal-level standard \
  --warmups 3 --samples 60 \
  --json-out "${RESULTS}/lane-dap_attached.json"

run_lane debug_web_serving "${PYTHON}" "${BENCH_DIR}/lane_debug_web.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --workload "${BENCH_DIR}/workload" --journal-level audit \
  --warmups 3 --samples 60 --reads-per-sample 40 \
  --json-out "${RESULTS}/lane-debug_web_serving.json"

run_lane replay_verification "${PYTHON}" "${BENCH_DIR}/lane_replay.py" \
  --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
  --workload "${BENCH_DIR}/workloads/dap" --journal-level audit \
  --warmups 3 --samples 60 \
  --json-out "${RESULTS}/lane-replay_verification.json"

run_lane nojournal_binary_baseline "${PYTHON}" "${BENCH_DIR}/lane_nojournal.py" \
  --baseline-sema "${SEMA_BIN}" --nojournal-sema "${NOJOURNAL_BIN}" \
  --rustc "${RUSTC}" --cargo "${CARGO}" --warmups 3 --samples 60 \
  --require-binary-arch arm64 --max-median-overhead-pct 1 \
  --max-p95-overhead-pct 1 \
  --json-out "${RESULTS}/lane-nojournal_binary_baseline.json"

echo ""
echo "== consolidate =="
"${PYTHON}" "${BENCH_DIR}/consolidate.py" \
  --results-dir "${RESULTS}" --gates "${BENCH_DIR}/gates.json" \
  --budgets "${BUDGETS}" \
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
