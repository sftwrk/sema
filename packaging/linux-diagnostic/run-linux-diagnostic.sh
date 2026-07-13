#!/usr/bin/env bash
# Sema Linux container diagnostic driver (host side).
#
# Produces honestly-labeled `sema.linux-container-diagnostic/v1` evidence that
# DE-RISKS the hosted Linux release lane. It is NOT hosted-runner evidence and
# never claims a runner identity: the required macos-arm64 / linux-x86_64 /
# windows-x86_64 matrix can only be filled by real hosted runners.
#
# Phases:
#   P0 preflight (typed, fail-closed)   P4 native lane: fetch (networked, recorded)
#   P1 clean source copy (never mounts  P5 native lane: gates (--network none)
#      the live tree; copy is ro)       P6 emulated lane (best effort, time-bound)
#   P2 docker/base-image pinning        P7 assemble + validate reports
#   P3 native image build (bounded)     P8 cleanup (ephemeral containers/images)
#
# Usage:
#   packaging/linux-diagnostic/run-linux-diagnostic.sh
#     [--lane both|native|emulated] [--time-bound-seconds N]
#     [--build-bound-seconds N] [--keep-image] [--skip-copy]
#
# Typed exit codes:
#   0 success (native lane complete, all gates PASS; emulated outcome recorded)
#  10 docker unavailable          15 in-container cargo fetch failed
#  11 daemon not linux/arm64      16 native image build failed/timed out
#  12 host tool missing           17 native gates container failed to report
#  13 source copy ceiling hit     18 report assembly/validation failed
#  14 host disk preflight failed  19 cleanup left containers behind
#   2 usage error                 20 native lane recorded FAIL gates
#                                 22 native lane partial (time bound hit)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
OUT_ROOT="$ROOT/target/tmp/linux-diagnostic"
SRC="$OUT_ROOT/src"
CARGO_CACHE="$OUT_ROOT/cargo-home"
IMAGE_NATIVE="sema-linux-diagnostic:native-arm64"
IMAGE_AMD64="sema-linux-diagnostic:cpu-emulated-amd64"
CONTAINER_PREFIX="sema-linux-diag"

LANE_MODE="both"
TIME_BOUND=5400
BUILD_BOUND=3600
KEEP_IMAGE=0
SKIP_COPY=0

while [ $# -gt 0 ]; do
  case "$1" in
    --lane)
      [ $# -ge 2 ] || { echo "--lane requires a value" >&2; exit 2; }
      LANE_MODE="$2"; shift 2 ;;
    --time-bound-seconds)
      [ $# -ge 2 ] || { echo "--time-bound-seconds requires a value" >&2; exit 2; }
      TIME_BOUND="$2"; shift 2 ;;
    --build-bound-seconds)
      [ $# -ge 2 ] || { echo "--build-bound-seconds requires a value" >&2; exit 2; }
      BUILD_BOUND="$2"; shift 2 ;;
    --keep-image) KEEP_IMAGE=1; shift ;;
    --skip-copy) SKIP_COPY=1; shift ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
case "$LANE_MODE" in both|native|emulated) ;; *)
  echo "--lane must be both|native|emulated" >&2; exit 2 ;;
esac
case "$TIME_BOUND$BUILD_BOUND" in *[!0-9]*)
  echo "time bounds must be positive integers" >&2; exit 2 ;;
esac

die() { # code message...
  local code="$1"; shift
  echo "linux-diagnostic[exit $code]: $*" >&2
  exit "$code"
}

log() { echo "linux-diagnostic: $*"; }

# ---------------------------------------------------------------- P0 preflight
command -v docker >/dev/null 2>&1 || die 10 "docker CLI not found"
SERVER_OS="$(docker version --format '{{.Server.Os}}' 2>/dev/null)" \
  || die 10 "docker daemon unreachable"
SERVER_ARCH="$(docker version --format '{{.Server.Arch}}')"
SERVER_VERSION="$(docker version --format '{{.Server.Version}}')"
DAEMON_OS_NAME="$(docker info --format '{{.OperatingSystem}}')"
[ "$SERVER_OS" = "linux" ] && [ "$SERVER_ARCH" = "arm64" ] \
  || die 11 "daemon must be linux/arm64 (got $SERVER_OS/$SERVER_ARCH); the native lane depends on it"

PYTHON="${SEMA_DIAG_PYTHON:-/opt/homebrew/opt/python@3.12/bin/python3.12}"
if [ ! -x "$PYTHON" ]; then
  PYTHON="$(command -v python3.12 || true)"
fi
[ -n "$PYTHON" ] && [ -x "$PYTHON" ] \
  || die 12 "python3.12 not found (set SEMA_DIAG_PYTHON)"
command -v rsync >/dev/null 2>&1 || die 12 "rsync not found"
command -v git >/dev/null 2>&1 || die 12 "git not found"
command -v shasum >/dev/null 2>&1 || die 12 "shasum not found"

# Two disk arenas, preflighted separately: the workspace volume only receives
# the source copy, cargo registry cache, logs, and artifacts (~a few GiB);
# the heavy build I/O (image layers + container /work targets) lands inside
# the Docker Desktop VM disk, so probe THAT with a throwaway container.
AVAIL_GB="$(df -g "$ROOT" | awk 'NR==2 {print $4}')"
[ "$AVAIL_GB" -ge 8 ] 2>/dev/null \
  || die 14 "need >= 8 GiB free on the workspace volume (have ${AVAIL_GB:-?} GiB)"
VM_AVAIL_GB="$(docker run --rm --name "$CONTAINER_PREFIX-dfprobe" ubuntu:22.04 \
  df -BG --output=avail / 2>/dev/null | awk 'NR==2 {gsub(/G/, ""); print $1}')"
if [ -z "$VM_AVAIL_GB" ]; then
  # First run may not have the base image yet; pull happens later. Probe only
  # when the image is already local, otherwise defer to the build-time errors.
  log "VM disk probe skipped (ubuntu:22.04 not local yet)"
elif ! [ "$VM_AVAIL_GB" -ge 12 ] 2>/dev/null; then
  die 14 "need >= 12 GiB free inside the Docker VM disk for container builds (have ${VM_AVAIL_GB:-?} GiB; prune dangling build cache or grow the VM disk)"
fi

mkdir -p "$OUT_ROOT" "$CARGO_CACHE" \
  "$OUT_ROOT/out/native-arm64" "$OUT_ROOT/out/cpu-emulated-amd64"

# ------------------------------------------------------------------- cleanup
cleanup() {
  local leftover
  docker ps -aq --filter "name=^${CONTAINER_PREFIX}-" 2>/dev/null \
    | while read -r leftover; do
        [ -n "$leftover" ] && docker rm -f "$leftover" >/dev/null 2>&1 || true
      done
  if [ "$KEEP_IMAGE" != 1 ]; then
    docker rmi -f "$IMAGE_NATIVE" >/dev/null 2>&1 || true
    docker rmi -f "$IMAGE_AMD64" >/dev/null 2>&1 || true
  fi
  local remaining
  remaining="$(docker ps -q --filter "name=^${CONTAINER_PREFIX}-" 2>/dev/null)"
  if [ -n "$remaining" ]; then
    echo "linux-diagnostic[exit 19]: containers still running: $remaining" >&2
  fi
}
trap cleanup EXIT

# bounded LIMIT LOG cmd... -> rc (124 on timeout). Never touches other
# processes: only the started command (and, for docker run, its named
# container via kill_container).
bounded() {
  local limit="$1" boundlog="$2"; shift 2
  "$@" >>"$boundlog" 2>&1 &
  local pid=$! start=$SECONDS rc=0
  while kill -0 "$pid" 2>/dev/null; do
    if [ $((SECONDS - start)) -ge "$limit" ]; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
      return 124
    fi
    sleep 5
  done
  wait "$pid" || rc=$?
  return "$rc"
}

kill_container() { # name
  local name="$1" tries=0
  docker kill -s TERM "$name" >/dev/null 2>&1 || true
  while [ "$tries" -lt 18 ]; do
    [ -z "$(docker ps -q --filter "name=^${name}$")" ] && return 0
    sleep 5; tries=$((tries + 1))
  done
  docker kill "$name" >/dev/null 2>&1 || true
}

# ------------------------------------------------------------ P1 source copy
EXCLUDES=(
  "/target/" "/.git/" "/models/" ".sema/" "node_modules/" "__pycache__/"
  ".venv/" ".ruff_cache/" ".astro/" ".DS_Store" "*.pyc"
)
SOURCE_FACTS="$OUT_ROOT/source-facts.json"
FRESH_COPY=1
if [ "$SKIP_COPY" = 1 ] && [ -f "$SRC/Cargo.lock" ]; then
  # Reuse both the copy AND the facts recorded when that copy was taken: the
  # live tree may have moved since, so recomputing commit/dirty/copied_at now
  # would break the binding between the report and the mounted snapshot.
  [ -f "$SOURCE_FACTS" ] \
    || die 13 "--skip-copy: $SOURCE_FACTS missing; rerun without --skip-copy"
  FRESH_COPY=0
  log "reusing existing source copy at $SRC and its recorded facts (--skip-copy)"
else
  log "copying locked source tree (minus target/ and runtime state) -> $SRC"
  RSYNC_ARGS=(-a --delete)
  for pattern in "${EXCLUDES[@]}"; do
    RSYNC_ARGS+=("--exclude=$pattern")
  done
  rsync "${RSYNC_ARGS[@]}" "$ROOT/" "$SRC/" \
    || die 13 "rsync copy failed"
fi
[ -f "$SRC/Cargo.lock" ] && [ -f "$SRC/scripts/install.sh" ] \
  || die 13 "source copy incomplete (Cargo.lock or scripts/install.sh missing)"

FILE_COUNT="$(find "$SRC" -type f | wc -l | tr -d ' ')"
TOTAL_BYTES="$(du -sk "$SRC" | awk '{print $1 * 1024}')"
[ "$FILE_COUNT" -le 250000 ] || die 13 "copy ceiling: $FILE_COUNT files > 250000"
[ "$TOTAL_BYTES" -le 2147483648 ] || die 13 "copy ceiling: $TOTAL_BYTES bytes > 2 GiB"

if [ "$FRESH_COPY" = 0 ]; then
  # Fail closed if the recorded facts describe a different snapshot than the
  # copy actually mounted (stale source-facts.json).
  RECORDED_LOCK="$("$PYTHON" -c 'import json,sys; print(json.load(open(sys.argv[1]))["cargo_lock_sha256"])' "$SOURCE_FACTS")"
  RECORDED_FILES="$("$PYTHON" -c 'import json,sys; print(json.load(open(sys.argv[1]))["file_count"])' "$SOURCE_FACTS")"
  RECORDED_BYTES="$("$PYTHON" -c 'import json,sys; print(json.load(open(sys.argv[1]))["total_bytes"])' "$SOURCE_FACTS")"
  ACTUAL_LOCK="$(shasum -a 256 "$SRC/Cargo.lock" | awk '{print $1}')"
  [ "$RECORDED_LOCK" = "$ACTUAL_LOCK" ] \
    && [ "$RECORDED_FILES" = "$FILE_COUNT" ] \
    && [ "$RECORDED_BYTES" = "$TOTAL_BYTES" ] \
    || die 13 "--skip-copy: source-facts.json does not bind the mounted copy (lock ${RECORDED_LOCK:0:12} vs ${ACTUAL_LOCK:0:12}, files $RECORDED_FILES vs $FILE_COUNT, bytes $RECORDED_BYTES vs $TOTAL_BYTES); rerun without --skip-copy"
fi

if [ "$FRESH_COPY" = 1 ]; then

COMMIT="$(git -C "$ROOT" rev-parse HEAD)"
DIRTY_FILES="$(git -C "$ROOT" status --porcelain | wc -l | tr -d ' ')"
CARGO_LOCK_SHA="$(shasum -a 256 "$SRC/Cargo.lock" | awk '{print $1}')"
COPIED_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
EXCLUDES_CSV="$(IFS=,; echo "${EXCLUDES[*]}")"

SEMA_FACT_repo_root="sema" \
SEMA_FACT_commit="$COMMIT" \
SEMA_FACT_dirty="$DIRTY_FILES" \
SEMA_FACT_lock="$CARGO_LOCK_SHA" \
SEMA_FACT_copy_path="target/tmp/linux-diagnostic/src" \
SEMA_FACT_files="$FILE_COUNT" \
SEMA_FACT_bytes="$TOTAL_BYTES" \
SEMA_FACT_exclusions="$EXCLUDES_CSV" \
SEMA_FACT_copied_at="$COPIED_AT" \
"$PYTHON" -c 'import json, os, sys
json.dump({
    "repo_root": os.environ["SEMA_FACT_repo_root"],
    "commit": os.environ["SEMA_FACT_commit"],
    "dirty_files": int(os.environ["SEMA_FACT_dirty"]),
    "cargo_lock_sha256": os.environ["SEMA_FACT_lock"],
    "copy_path": os.environ["SEMA_FACT_copy_path"],
    "file_count": int(os.environ["SEMA_FACT_files"]),
    "total_bytes": int(os.environ["SEMA_FACT_bytes"]),
    "exclusions": os.environ["SEMA_FACT_exclusions"].split(","),
    "copied_at": os.environ["SEMA_FACT_copied_at"],
}, open(sys.argv[1], "w"), indent=2, sort_keys=True)' "$SOURCE_FACTS"
fi

DRIVER_FACTS="$OUT_ROOT/driver-facts.json"
SEMA_FACT_script="packaging/linux-diagnostic/run-linux-diagnostic.sh" \
SEMA_FACT_host_os="$(uname -s)" \
SEMA_FACT_host_arch="$(uname -m)" \
"$PYTHON" -c 'import json, os, sys
json.dump({
    "script": os.environ["SEMA_FACT_script"],
    "host_os": os.environ["SEMA_FACT_host_os"],
    "host_arch": os.environ["SEMA_FACT_host_arch"],
}, open(sys.argv[1], "w"), indent=2, sort_keys=True)' "$DRIVER_FACTS"

if [ "$FRESH_COPY" = 0 ]; then
  COMMIT="$("$PYTHON" -c 'import json,sys; print(json.load(open(sys.argv[1]))["commit"])' "$SOURCE_FACTS")"
  DIRTY_FILES="$("$PYTHON" -c 'import json,sys; print(json.load(open(sys.argv[1]))["dirty_files"])' "$SOURCE_FACTS")"
fi
log "source copy: $FILE_COUNT files, $TOTAL_BYTES bytes, commit $COMMIT (dirty files at copy time: $DIRTY_FILES)"

# ----------------------------------------------------- P2 base image pinning
log "pulling ubuntu:22.04 (native arm64) and resolving its digest"
bounded 900 "$OUT_ROOT/pull-native.log" \
  docker pull --platform linux/arm64 ubuntu:22.04 \
  || die 16 "ubuntu:22.04 pull failed (see $OUT_ROOT/pull-native.log)"
BASE_REPO_DIGEST="$(docker image inspect ubuntu:22.04 \
  --format '{{index .RepoDigests 0}}')"
[ -n "$BASE_REPO_DIGEST" ] || die 16 "could not resolve ubuntu:22.04 digest"
BASE_PINNED="ubuntu:22.04@${BASE_REPO_DIGEST#*@}"
log "base image pinned: $BASE_PINNED"

write_docker_facts() { # facts_path platform network run_name image_ref image_id build_secs gates_secs
  SEMA_FACT_server_version="$SERVER_VERSION" \
  SEMA_FACT_os_name="$DAEMON_OS_NAME" \
  SEMA_FACT_platform="$2" \
  SEMA_FACT_network="$3" \
  SEMA_FACT_run_name="$4" \
  SEMA_FACT_image_ref="$5" \
  SEMA_FACT_image_id="$6" \
  SEMA_FACT_base_ref="ubuntu:22.04" \
  SEMA_FACT_base_digest="$BASE_REPO_DIGEST" \
  SEMA_FACT_build_secs="$7" \
  SEMA_FACT_gates_secs="$8" \
  "$PYTHON" -c 'import json, os, sys
image = None
if os.environ["SEMA_FACT_image_id"]:
    image = {
        "reference": os.environ["SEMA_FACT_image_ref"],
        "id": os.environ["SEMA_FACT_image_id"],
        "base_reference": os.environ["SEMA_FACT_base_ref"],
        "base_digest": os.environ["SEMA_FACT_base_digest"],
    }
json.dump({
    "server_version": os.environ["SEMA_FACT_server_version"],
    "server_os": "linux",
    "server_arch": "arm64",
    "operating_system": os.environ["SEMA_FACT_os_name"],
    "platform_requested": os.environ["SEMA_FACT_platform"],
    "network": os.environ["SEMA_FACT_network"],
    "run_name": os.environ["SEMA_FACT_run_name"],
    "image": image,
    "image_build_seconds": int(os.environ["SEMA_FACT_build_secs"]),
    "gates_seconds": int(os.environ["SEMA_FACT_gates_secs"]),
}, open(sys.argv[1], "w"), indent=2, sort_keys=True)' "$1"
}

assemble_and_validate() { # lane out_dir docker_facts missing_cause -> rc
  local lane="$1" out_dir="$2" docker_facts="$3" missing_cause="$4"
  "$PYTHON" "$SCRIPT_DIR/assemble_report.py" \
    --lane "$lane" \
    --out-dir "$out_dir" \
    --report "$out_dir/report.json" \
    --docker-facts "$docker_facts" \
    --source-facts "$SOURCE_FACTS" \
    --driver-facts "$DRIVER_FACTS" \
    --time-bound "$TIME_BOUND" \
    --missing-cause "$missing_cause" \
    || return 1
  "$PYTHON" "$SCRIPT_DIR/validate_report.py" "$out_dir/report.json" --table
}

# ------------------------------------------------------------- native lane
NATIVE_RC=-1
# The native image and the recorded cargo fetch step always run: the shared
# registry cache they populate is required by both lanes (including an
# emulated-only invocation).
{
  log "building native diagnostic image ($IMAGE_NATIVE, bounded ${BUILD_BOUND}s)"
  BUILD_START=$SECONDS
  bounded "$BUILD_BOUND" "$OUT_ROOT/build-native.log" \
    docker build --platform linux/arm64 \
      --build-arg BASE="$BASE_PINNED" \
      -t "$IMAGE_NATIVE" -f "$SCRIPT_DIR/Dockerfile" "$SCRIPT_DIR" \
    || die 16 "native image build failed (see $OUT_ROOT/build-native.log)"
  NATIVE_BUILD_SECS=$((SECONDS - BUILD_START))
  NATIVE_IMAGE_ID="$(docker image inspect "$IMAGE_NATIVE" --format '{{.Id}}')"

  log "running recorded networked cargo fetch (shared registry cache)"
  FETCH_LOG="$OUT_ROOT/out/native-arm64/fetch-run.log"
  bounded 2400 "$FETCH_LOG" \
    docker run --rm --name "$CONTAINER_PREFIX-fetch" \
      -v "$SRC":/src:ro \
      -v "$CARGO_CACHE":/cargo-home \
      -v "$OUT_ROOT/out/native-arm64":/out \
      -e CARGO_HOME=/cargo-home \
      -e SEMA_DIAG_SRC=/src -e SEMA_DIAG_OUT=/out \
      -e SEMA_DIAG_LANE=native-arm64 \
      "$IMAGE_NATIVE" \
      python3.12 /src/packaging/linux-diagnostic/container_gates.py --fetch-only \
    || { kill_container "$CONTAINER_PREFIX-fetch"; \
         die 15 "in-container cargo fetch failed (see $FETCH_LOG)"; }
}

if [ "$LANE_MODE" != "emulated" ]; then
  log "running native-arm64 gates container (--network none, bound ${TIME_BOUND}s)"
  GATES_LOG="$OUT_ROOT/out/native-arm64/gates-run.log"
  GATES_START=$SECONDS
  NATIVE_RC=0
  bounded $((TIME_BOUND + 420)) "$GATES_LOG" \
    docker run --rm --name "$CONTAINER_PREFIX-gates-native" \
      --network none \
      -v "$SRC":/src:ro \
      -v "$CARGO_CACHE":/cargo-home \
      -v "$OUT_ROOT/out/native-arm64":/out \
      -e CARGO_HOME=/cargo-home \
      -e SEMA_DIAG_SRC=/src -e SEMA_DIAG_WORK=/work -e SEMA_DIAG_OUT=/out \
      -e SEMA_DIAG_LANE=native-arm64 \
      -e SEMA_DIAG_TIME_BOUND="$TIME_BOUND" \
      "$IMAGE_NATIVE" \
      python3.12 /src/packaging/linux-diagnostic/container_gates.py \
    || NATIVE_RC=$?
  if [ "$NATIVE_RC" = 124 ]; then
    kill_container "$CONTAINER_PREFIX-gates-native"
  fi
  NATIVE_GATES_SECS=$((SECONDS - GATES_START))

  NATIVE_FACTS="$OUT_ROOT/out/native-arm64/docker-facts.json"
  write_docker_facts "$NATIVE_FACTS" "linux/arm64" \
    "none (dependencies prefetched by the recorded cargo_fetch_locked gate)" \
    "$CONTAINER_PREFIX-gates-native" "$IMAGE_NATIVE" "$NATIVE_IMAGE_ID" \
    "$NATIVE_BUILD_SECS" "$NATIVE_GATES_SECS"
  assemble_and_validate "native-arm64" "$OUT_ROOT/out/native-arm64" \
    "$NATIVE_FACTS" \
    "gates container terminated by the host watchdog before finalizing" \
    || die 18 "native lane report assembly/validation failed"
  if [ ! -f "$OUT_ROOT/out/native-arm64/container-report.json" ]; then
    die 17 "native gates container produced no fragment (rc=$NATIVE_RC)"
  fi
fi

# ------------------------------------------------------------ emulated lane
EMULATED_OUTCOME="not-requested"
if [ "$LANE_MODE" != "native" ]; then
  EMULATED_OUT="$OUT_ROOT/out/cpu-emulated-amd64"
  EMULATED_FACTS="$EMULATED_OUT/docker-facts.json"
  EMULATED_NETWORK="none (cargo registry reused from the native-arm64 fetch step)"
  AMD64_BUILD_SECS=0
  AMD64_GATES_SECS=0
  AMD64_IMAGE_ID=""
  EMULATED_CAUSE=""

  log "probing linux/amd64 emulation (bounded 900s)"
  if ! bounded 900 "$OUT_ROOT/probe-amd64.log" \
      docker run --rm --name "$CONTAINER_PREFIX-probe-amd64" \
        --platform linux/amd64 ubuntu:22.04 uname -m; then
    kill_container "$CONTAINER_PREFIX-probe-amd64"
    EMULATED_CAUSE="linux/amd64 emulation probe failed or timed out (see probe-amd64.log)"
  elif ! grep -q '^x86_64$' "$OUT_ROOT/probe-amd64.log"; then
    EMULATED_CAUSE="linux/amd64 probe did not report x86_64 (see probe-amd64.log)"
  fi

  if [ -z "$EMULATED_CAUSE" ]; then
    log "building cpu-emulated amd64 image ($IMAGE_AMD64, bounded ${BUILD_BOUND}s)"
    BUILD_START=$SECONDS
    if bounded "$BUILD_BOUND" "$OUT_ROOT/build-amd64.log" \
        docker build --platform linux/amd64 \
          --build-arg BASE="$BASE_PINNED" \
          -t "$IMAGE_AMD64" -f "$SCRIPT_DIR/Dockerfile" "$SCRIPT_DIR"; then
      AMD64_BUILD_SECS=$((SECONDS - BUILD_START))
      AMD64_IMAGE_ID="$(docker image inspect "$IMAGE_AMD64" --format '{{.Id}}')"
    else
      EMULATED_CAUSE="cpu-emulated image build failed or exceeded ${BUILD_BOUND}s (see build-amd64.log)"
    fi
  fi

  if [ -z "$EMULATED_CAUSE" ]; then
    log "running cpu-emulated-amd64 gates container (--network none, bound ${TIME_BOUND}s)"
    GATES_LOG="$EMULATED_OUT/gates-run.log"
    GATES_START=$SECONDS
    AMD64_RC=0
    bounded $((TIME_BOUND + 420)) "$GATES_LOG" \
      docker run --rm --name "$CONTAINER_PREFIX-gates-amd64" \
        --network none --platform linux/amd64 \
        -v "$SRC":/src:ro \
        -v "$CARGO_CACHE":/cargo-home \
        -v "$EMULATED_OUT":/out \
        -e CARGO_HOME=/cargo-home \
        -e SEMA_DIAG_SRC=/src -e SEMA_DIAG_WORK=/work -e SEMA_DIAG_OUT=/out \
        -e SEMA_DIAG_LANE=cpu-emulated-amd64 \
        -e SEMA_DIAG_TIME_BOUND="$TIME_BOUND" \
        "$IMAGE_AMD64" \
        python3.12 /src/packaging/linux-diagnostic/container_gates.py \
      || AMD64_RC=$?
    if [ "$AMD64_RC" = 124 ]; then
      kill_container "$CONTAINER_PREFIX-gates-amd64"
    fi
    AMD64_GATES_SECS=$((SECONDS - GATES_START))
    EMULATED_OUTCOME="gates-rc-$AMD64_RC"
  else
    EMULATED_OUTCOME="skipped"
    log "emulated lane skipped: $EMULATED_CAUSE"
  fi

  write_docker_facts "$EMULATED_FACTS" "linux/amd64" "$EMULATED_NETWORK" \
    "$CONTAINER_PREFIX-gates-amd64" "$IMAGE_AMD64" "$AMD64_IMAGE_ID" \
    "$AMD64_BUILD_SECS" "$AMD64_GATES_SECS"
  assemble_and_validate "cpu-emulated-amd64" "$EMULATED_OUT" \
    "$EMULATED_FACTS" \
    "${EMULATED_CAUSE:-gates container terminated by the host watchdog before finalizing}" \
    || die 18 "emulated lane report assembly/validation failed"
fi

# -------------------------------------------------------------- final verdict
log "reports:"
if [ "$LANE_MODE" != "emulated" ]; then
  log "  native:   $OUT_ROOT/out/native-arm64/report.json"
fi
if [ "$LANE_MODE" != "native" ]; then
  log "  emulated: $OUT_ROOT/out/cpu-emulated-amd64/report.json (outcome: $EMULATED_OUTCOME)"
fi

if [ "$LANE_MODE" != "emulated" ]; then
  case "$NATIVE_RC" in
    0) log "native lane: all gates PASS" ;;
    1) die 20 "native lane recorded FAIL gates (see report table above)" ;;
    3) die 22 "native lane partial: time bound interrupted the run" ;;
    *) die 17 "native gates container rc=$NATIVE_RC" ;;
  esac
fi
log "done"
