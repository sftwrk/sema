#!/bin/bash
# Run the isolated ten-lane active v3 matrix. Authoritative attempt evidence lives
# in .sema/raw-v3/<attempt>/; results-v3/ is only the replaceable latest view.

set -u -o pipefail

BENCH_DIR="$(cd "$(dirname "$0")" && pwd)"
SEMA_ROOT="$(cd "${BENCH_DIR}/../.." && pwd)"
OUTPUT_BENCH_DIR="${SEMA_BENCH_OUTPUT_DIR:-${BENCH_DIR}}"
export CARGO="${CARGO:-/opt/homebrew/bin/cargo}"
export RUSTC="${RUSTC:-/opt/homebrew/bin/rustc}"
export RUSTDOC="${RUSTDOC:-/opt/homebrew/bin/rustdoc}"
export PYTHON="${PYTHON:-/opt/homebrew/opt/python@3.12/bin/python3.12}"
export PATH="/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
  CARGO_TARGET_DIR="$(mktemp -d "${TMPDIR:-/tmp}/sema-target-perflanes-v3.XXXXXX")"
fi
export CARGO_TARGET_DIR

BUILD_TREE="${SEMA_BENCH_BUILD_TREE:-${SEMA_ROOT}}"
SEMA_BIN=""
NOJOURNAL_BIN=""
NOJOURNAL_TARGET_DIR="${CARGO_TARGET_DIR}-nojournal"
LEGACY_V2_RESULTS="${SEMA_BENCH_LEGACY_V2_RESULTS:-${OUTPUT_BENCH_DIR}/results/consolidated.json}"
SKIP_BUILD=0
RETAIN_SNAPSHOT="${SEMA_BENCH_RETAIN_SNAPSHOT:-0}"
while [ $# -gt 0 ]; do
  case "$1" in
    --sema) SEMA_BIN="$2"; shift 2 ;;
    --nojournal-sema) NOJOURNAL_BIN="$2"; shift 2 ;;
    --build-tree) BUILD_TREE="$2"; shift 2 ;;
    --legacy-v2-results) LEGACY_V2_RESULTS="$2"; shift 2 ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    --retain-snapshot) RETAIN_SNAPSHOT=1; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
export SEMA_BENCH_BUILD_TREE="${BUILD_TREE}"
export SEMA_BENCH_LEGACY_V2_RESULTS="${LEGACY_V2_RESULTS}"
export SEMA_BENCH_RETAIN_SNAPSHOT="${RETAIN_SNAPSHOT}"

POLICY="${BENCH_DIR}/performance-policy-v3.json"
ATTEMPT_ROOT="${OUTPUT_BENCH_DIR}/.sema/raw-v3"
STABLE_RESULTS="${OUTPUT_BENCH_DIR}/results-v3"
mkdir -p "${ATTEMPT_ROOT}"
if [ -z "${SEMA_BENCH_ATTEMPT_DIR:-}" ]; then
  RAW="$(mktemp -d "${ATTEMPT_ROOT}/$(date -u +%Y%m%dT%H%M%SZ).XXXXXX")"
  export SEMA_BENCH_ATTEMPT_DIR="${RAW}"
  export SEMA_BENCH_ATTEMPT_ID="$(basename "${RAW}")"
  export SEMA_BENCH_COLD_START_ID="${SEMA_BENCH_ATTEMPT_ID}"
else
  RAW="${SEMA_BENCH_ATTEMPT_DIR}"
  case "${RAW}" in
    "${ATTEMPT_ROOT}"/*) ;;
    *) echo "invalid v3 attempt directory" >&2; exit 1 ;;
  esac
  if [ -L "${RAW}" ] || [ ! -d "${RAW}" ] \
    || [ -z "${SEMA_BENCH_ATTEMPT_ID:-}" ] \
    || [ -z "${SEMA_BENCH_COLD_START_ID:-}" ]; then
    echo "invalid v3 attempt identity" >&2
    exit 1
  fi
fi
RESULTS="${RAW}/results"
mkdir -p "${RESULTS}"
if ! "${PYTHON}" "${BENCH_DIR}/attempt_v3.py" initialize \
  --attempt-root "${ATTEMPT_ROOT}" --attempt-dir "${RAW}" \
  --attempt-id "${SEMA_BENCH_ATTEMPT_ID}" \
  --cold-start-id "${SEMA_BENCH_COLD_START_ID}" \
  --policy "${POLICY}" --runner "${BENCH_DIR}/run-all-v3.sh"; then
  echo "v3 attempt initialization failed" >&2
  exit 1
fi

finish_attempt() {
  local runner_exit=$?
  local finalize_exit=0
  trap - EXIT
  "${PYTHON}" "${BENCH_DIR}/attempt_v3.py" finalize \
    --attempt-root "${ATTEMPT_ROOT}" --attempt-dir "${RAW}" \
    --stable-results "${STABLE_RESULTS}" --policy "${POLICY}" \
    --runner "${BENCH_DIR}/run-all-v3.sh" \
    --snapshot-manifest "${SEMA_BENCH_SNAPSHOT_MANIFEST:-}" \
    --runner-exit-code "${runner_exit}" || finalize_exit=$?
  if declare -f cleanup_snapshot >/dev/null; then
    cleanup_snapshot
  fi
  if [ "${finalize_exit}" -ne 0 ]; then
    echo "v3 attempt finalization failed" >&2
    exit 1
  fi
  exit "${runner_exit}"
}
trap finish_attempt EXIT

echo "== toolchain =="
"${CARGO}" --version
"${RUSTC}" --version
"${PYTHON}" --version
if [ "$(uname -s)" != "Darwin" ] \
  || [ "$(uname -m)" != "arm64" ] \
  || [ "$("${PYTHON}" -c 'import platform; print(platform.machine())')" != "arm64" ] \
  || ! file "${PYTHON}" | grep -q 'arm64'; then
  echo "v3 matrix requires a native Darwin arm64 host and Python" >&2
  exit 1
fi

if [ "${SKIP_BUILD}" -eq 0 ]; then
  echo "== build (release, pinned toolchain, tree: ${BUILD_TREE}) =="
  ( cd "${BUILD_TREE}" && "${CARGO}" build -q --locked --offline --release -p sema-cli )
  BUILD_EXIT=$?
  if [ "${BUILD_EXIT}" -ne 0 ]; then
    echo "release build failed; aborting" >&2
    exit 1
  fi
  echo "== build (release, sema-runtime/no-journal, same tree) =="
  ( cd "${BUILD_TREE}" && CARGO_TARGET_DIR="${NOJOURNAL_TARGET_DIR}" \
      "${CARGO}" build -q --locked --offline --release -p sema-cli --features no-journal )
  BUILD_EXIT=$?
  if [ "${BUILD_EXIT}" -ne 0 ]; then
    echo "no-journal release build failed; aborting" >&2
    exit 1
  fi
fi
if [ -z "${SEMA_BIN}" ]; then
  SEMA_BIN="${CARGO_TARGET_DIR}/release/sema"
fi
if [ -z "${NOJOURNAL_BIN}" ]; then
  NOJOURNAL_BIN="${NOJOURNAL_TARGET_DIR}/release/sema"
fi
if [ ! -x "${SEMA_BIN}" ] || [ ! -x "${NOJOURNAL_BIN}" ]; then
  echo "both baseline and no-journal Sema binaries must be executable" >&2
  exit 1
fi
if [ -L "${LEGACY_V2_RESULTS}" ] || [ ! -f "${LEGACY_V2_RESULTS}" ]; then
  echo "legacy v2 consolidated evidence must be a regular file: ${LEGACY_V2_RESULTS}" >&2
  exit 1
fi

if [ "${SEMA_BENCH_SNAPSHOT_ACTIVE:-0}" != "1" ]; then
  SNAPSHOT_PARENT="$(mktemp -d "${TMPDIR:-/tmp}/sema-runtime-snapshot-v3.XXXXXX")"
  if ! SNAPSHOT_OUTPUT=$("${PYTHON}" "${BENCH_DIR}/bootstrap_snapshot.py" \
      --source-root "${BUILD_TREE}" --baseline "${SEMA_BIN}" \
      --nojournal "${NOJOURNAL_BIN}" --output-parent "${SNAPSHOT_PARENT}" \
      --legacy-v2-results "${LEGACY_V2_RESULTS}" \
      --runner run-all-v3.sh); then
    rm -rf -- "${SNAPSHOT_PARENT}"
    echo "v3 runtime benchmark snapshot bootstrap failed" >&2
    exit 1
  fi
  IFS=$'\t' read -r SNAPSHOT_ROOT SNAPSHOT_SEMA_BIN SNAPSHOT_NOJOURNAL_BIN \
    SNAPSHOT_LEGACY_V2_RESULTS \
    <<< "${SNAPSHOT_OUTPUT}"
  export SEMA_BENCH_SNAPSHOT_ACTIVE=1
  export SEMA_BENCH_SNAPSHOT_PARENT="${SNAPSHOT_PARENT}"
  export SEMA_BENCH_SOURCE_ROOT="${BUILD_TREE}"
  export SEMA_BENCH_HARNESS_ROOT="${SNAPSHOT_ROOT}"
  export SEMA_BENCH_SNAPSHOT_MANIFEST="${SNAPSHOT_ROOT}/snapshot.json"
  export SEMA_BENCH_RUNNER="benchmarks/runtime-tracing/run-all-v3.sh"
  export SEMA_BENCH_OUTPUT_DIR="${OUTPUT_BENCH_DIR}"
  exec "${SNAPSHOT_ROOT}/benchmarks/runtime-tracing/run-all-v3.sh" \
    --sema "${SNAPSHOT_SEMA_BIN}" --nojournal-sema "${SNAPSHOT_NOJOURNAL_BIN}" \
    --build-tree "${BUILD_TREE}" \
    --legacy-v2-results "${SNAPSHOT_LEGACY_V2_RESULTS}" \
    --skip-build
fi

TMP_BASE="$(cd "${TMPDIR:-/tmp}" && pwd -P)"
SNAPSHOT_PARENT_REAL="$(cd "${SEMA_BENCH_SNAPSHOT_PARENT}" 2>/dev/null && pwd -P)"
SNAPSHOT_ROOT_REAL="$(cd "${SEMA_BENCH_HARNESS_ROOT}" 2>/dev/null && pwd -P)"
case "${SNAPSHOT_PARENT_REAL}" in
  "${TMP_BASE}"/sema-runtime-snapshot-v3.*) ;;
  *) echo "invalid v3 snapshot parent" >&2; exit 1 ;;
esac
case "${SNAPSHOT_ROOT_REAL}" in
  "${SNAPSHOT_PARENT_REAL}"/snapshot-*/sema) ;;
  *) echo "invalid v3 snapshot root" >&2; exit 1 ;;
esac
if [ "${SNAPSHOT_ROOT_REAL}" != "${SEMA_ROOT}" ] \
  || [ ! -O "${SNAPSHOT_PARENT_REAL}" ] \
  || [ -L "${SNAPSHOT_ROOT_REAL}/snapshot.owner" ] \
  || [ ! -f "${SNAPSHOT_ROOT_REAL}/snapshot.owner" ] \
  || [ "$(cat "${SNAPSHOT_ROOT_REAL}/snapshot.owner" 2>/dev/null)" != "${SNAPSHOT_PARENT_REAL}" ]; then
  echo "v3 snapshot ownership validation failed" >&2
  exit 1
fi
cleanup_snapshot() {
  if [ "${RETAIN_SNAPSHOT}" = "1" ]; then
    echo "retained private snapshot: ${SNAPSHOT_PARENT_REAL}"
    return
  fi
  chmod -R u+w -- "${SNAPSHOT_PARENT_REAL}" 2>/dev/null
  rm -rf -- "${SNAPSHOT_PARENT_REAL}"
}
if [ -L "${SNAPSHOT_ROOT_REAL}/snapshot.json" ] \
  || [ ! -f "${SNAPSHOT_ROOT_REAL}/snapshot.json" ]; then
  echo "v3 snapshot manifest validation failed" >&2
  exit 1
fi

echo "== validate v3 policy =="
if ! "${PYTHON}" "${BENCH_DIR}/validate_policy_v3.py" --policy "${POLICY}" \
    --gates "${BENCH_DIR}/gates.json" --budgets "${BENCH_DIR}/budgets.json" \
    2>&1 | tee "${RAW}/validate_policy_v3.log"; then
  echo "v3 policy validation failed" >&2
  exit 1
fi

echo "== controlled-host preflight =="
"${PYTHON}" "${BENCH_DIR}/host_preflight_v3.py" --policy "${POLICY}" \
  --json-out "${RESULTS}/host-preflight.json" 2>&1 | tee "${RAW}/host_preflight_v3.log"
PREFLIGHT_EXIT=${PIPESTATUS[0]}

FAILED_LANES=""
run_lane() {
  local name="$1"
  shift
  echo ""
  echo "== lane: ${name} =="
  "$@" 2>&1 | tee "${RAW}/${name}.log"
  local status=${PIPESTATUS[0]}
  if [ "${status}" -ne 0 ]; then
    FAILED_LANES="${FAILED_LANES} ${name}"
  fi
  return 0
}

if [ "${PREFLIGHT_EXIT}" -eq 0 ]; then
  run_lane noise_control "${PYTHON}" "${BENCH_DIR}/lane_noise.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --workload "${BENCH_DIR}/workloads/dap" --journal-level standard \
    --warmups 3 --samples 60 --json-out "${RESULTS}/lane-noise_control.json"

  run_lane event_dense_audit "${PYTHON}" "${BENCH_DIR}/benchmark.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --warmups 3 --samples 60 --trace-level audit --require-binary-arch arm64 \
    --max-overhead-pct 350 --json-out "${RESULTS}/lane-event_dense_audit.json"

  run_lane event_dense_standard "${PYTHON}" "${BENCH_DIR}/benchmark.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --warmups 3 --samples 60 --trace-level standard --require-binary-arch arm64 \
    --json-out "${RESULTS}/lane-event_dense_standard.json"

  run_lane kernel_standard_release "${PYTHON}" "${BENCH_DIR}/lane_runtime.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --lane kernel_standard_release --workload "${BENCH_DIR}/workloads/kernel" \
    --warmups 3 --samples 60 --trace-level standard --min-trace-events 24 \
    --required-effect-op observe.record --required-effect-count 24 \
    --max-p95-overhead-pct 5 --json-out "${RESULTS}/lane-kernel_standard_release.json"

  run_lane kernel_dominant_audit "${PYTHON}" "${BENCH_DIR}/lane_runtime.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --lane kernel_dominant_audit --workload "${BENCH_DIR}/workloads/kernel" \
    --warmups 3 --samples 60 --trace-level audit --min-trace-events 24 \
    --json-out "${RESULTS}/lane-kernel_dominant_audit.json"

  run_lane model_seam_audit "${PYTHON}" "${BENCH_DIR}/lane_runtime.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --lane model_seam_audit --workload "${BENCH_DIR}/workloads/model-seam" \
    --runtime-engine "tree-walker+MockEngine" --warmups 3 --samples 60 \
    --trace-level audit --min-trace-events 1000 \
    --json-out "${RESULTS}/lane-model_seam_audit.json"

  run_lane dap_attached "${PYTHON}" "${BENCH_DIR}/lane_dap.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --workload "${BENCH_DIR}/workloads/dap" --journal-level standard \
    --warmups 3 --samples 60 --json-out "${RESULTS}/lane-dap_attached.json"

  run_lane debug_web_serving "${PYTHON}" "${BENCH_DIR}/lane_debug_web.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --workload "${BENCH_DIR}/workload" --journal-level audit \
    --warmups 3 --samples 60 --reads-per-sample 40 \
    --json-out "${RESULTS}/lane-debug_web_serving.json"

  run_lane replay_verification "${PYTHON}" "${BENCH_DIR}/lane_replay.py" \
    --sema "${SEMA_BIN}" --rustc "${RUSTC}" --cargo "${CARGO}" \
    --workload "${BENCH_DIR}/workloads/dap" --journal-level audit \
    --warmups 3 --samples 60 --json-out "${RESULTS}/lane-replay_verification.json"

  run_lane nojournal_binary_baseline "${PYTHON}" "${BENCH_DIR}/lane_nojournal.py" \
    --baseline-sema "${SEMA_BIN}" --nojournal-sema "${NOJOURNAL_BIN}" \
    --rustc "${RUSTC}" --cargo "${CARGO}" --warmups 3 --samples 60 \
    --require-binary-arch arm64 --max-median-overhead-pct 1 \
    --max-p95-overhead-pct 1 --json-out "${RESULTS}/lane-nojournal_binary_baseline.json"
else
  FAILED_LANES=" host_preflight"
  echo "host preflight is INVALID; timing lanes are skipped" >&2
fi

echo ""
echo "== consolidate v3 =="
"${PYTHON}" "${BENCH_DIR}/consolidate_v3.py" \
  --results-dir "${RESULTS}" --policy "${POLICY}" \
  --legacy-v2-results "${LEGACY_V2_RESULTS}" \
  --json-out "${RESULTS}/consolidated-v3.json" \
  --summary-out "${RESULTS}/summary-v3.md" 2>&1 | tee "${RAW}/consolidate_v3.log"
CONSOLIDATE_EXIT=${PIPESTATUS[0]}

echo "attempt evidence: ${RAW}"
echo "latest view     : ${STABLE_RESULTS}"
if [ -n "${FAILED_LANES}" ]; then
  echo "FAILED lanes:${FAILED_LANES}" >&2
  exit 1
fi
exit "${CONSOLIDATE_EXIT}"
