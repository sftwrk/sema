"""Shared helpers for the Sema runtime benchmark lanes.

Every lane records the same identity block (machine, toolchain, source
revision, workload digest), measures whole child processes with wall time
plus rusage (peak RSS, user/system CPU, page-fault allocation proxy), and
reports medians and nearest-rank p95 over interleaved A/B samples.

Timing protocol: `time.perf_counter_ns` around spawn -> reap, identical to
the original benchmark.py. Resource usage comes from `os.wait4`, so the
measured child is reaped directly by the harness with zero added overhead
on the timed path; a watchdog timer enforces the command deadline.
"""

import hashlib
import json
import math
import os
import platform
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path

BENCHMARK_DIR = Path(__file__).resolve().parent
SEMA_ROOT = BENCHMARK_DIR.parents[1]
COMMAND_TIMEOUT_S = 120
MAX_ARTIFACT_BYTES = 64 * 1024 * 1024
SCHEMA_PREFIX = "sema.runtime-benchmark-lane"


class LaneError(RuntimeError):
    """A lane-level failure that must abort the lane loudly."""


# ---------------------------------------------------------------------------
# Identity
# ---------------------------------------------------------------------------


def digest_file(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def digest_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8", "replace")).hexdigest()


def command_output(command: list[str]) -> str:
    try:
        completed = subprocess.run(command, capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"unavailable ({error})"
    output = completed.stdout.strip() or completed.stderr.strip()
    return output if completed.returncode == 0 else f"unavailable ({output})"


def binary_description(binary: Path) -> str:
    return command_output(["file", str(binary)])


def source_revision() -> dict[str, object]:
    """Describe the tree the benchmarked binary was built from.
    `SEMA_BENCH_BUILD_TREE` points at that tree when it is not `SEMA_ROOT`."""
    tree = os.environ.get("SEMA_BENCH_BUILD_TREE", str(SEMA_ROOT))
    revision = command_output(["git", "-C", tree, "rev-parse", "HEAD"])
    status = command_output(["git", "-C", tree, "status", "--porcelain"])
    dirty = bool(status) and not status.startswith("unavailable")
    return {
        "revision": revision,
        "dirty": dirty,
        "dirty_paths": sorted(
            line[3:] for line in status.splitlines() if len(line) > 3
        )[:200]
        if dirty
        else [],
        "note": (
            "concurrent wave lanes edit this tree; the binary sha256 above is "
            "the authoritative artifact identity"
        ),
    }


def machine_identity() -> dict[str, object]:
    return {
        "system": platform.system(),
        "release": platform.release(),
        "version": platform.version(),
        "uname_machine": command_output(["uname", "-m"]),
        "driver_architecture": platform.machine(),
        "processor": platform.processor(),
        "python": platform.python_version(),
        "python_binary_file": binary_description(Path(sys.executable)),
        "rss_units": "bytes (ru_maxrss normalized: raw on Darwin, KiB*1024 on Linux)",
    }


def toolchain_identity(binary: Path, rustc: str, cargo: str) -> dict[str, object]:
    return {
        "sema_version": command_output([str(binary), "--version"]),
        "binary": str(binary),
        "binary_file": binary_description(binary),
        "binary_sha256": digest_file(binary),
        "rustc": command_output([rustc, "--version", "--verbose"]),
        "cargo": command_output([cargo, "--version"]),
    }


def controlled_environment() -> dict[str, str]:
    environment = os.environ.copy()
    for name in (
        "SEMA_VM",
        "SEMA_POSTURE",
        "SEMA_POLICY_SNAPSHOT",
        "SEMA_POLICY_ENDPOINT",
    ):
        environment.pop(name, None)
    environment["LC_ALL"] = "C"
    environment["SEMA_STRICT"] = "1"
    return environment


def require_binary(binary: Path) -> Path:
    binary = binary.expanduser().resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise LaneError(f"Sema binary is not executable: {binary}")
    return binary


# ---------------------------------------------------------------------------
# Measured child processes (wall time + rusage)
# ---------------------------------------------------------------------------


def _normalize_maxrss(ru_maxrss: int) -> int:
    # macOS getrusage reports bytes; Linux reports kilobytes.
    if sys.platform == "darwin":
        return int(ru_maxrss)
    return int(ru_maxrss) * 1024


class ReapedProcess:
    """Result of one measured child: timing, rusage, and captured output."""

    __slots__ = (
        "elapsed_ms",
        "returncode",
        "stdout",
        "stderr",
        "max_rss_bytes",
        "utime_ms",
        "stime_ms",
        "minor_faults",
        "major_faults",
    )

    def __init__(self, elapsed_ms, returncode, stdout, stderr, rusage):
        self.elapsed_ms = elapsed_ms
        self.returncode = returncode
        self.stdout = stdout
        self.stderr = stderr
        self.max_rss_bytes = _normalize_maxrss(rusage.ru_maxrss)
        self.utime_ms = rusage.ru_utime * 1000.0
        self.stime_ms = rusage.ru_stime * 1000.0
        self.minor_faults = int(rusage.ru_minflt)
        self.major_faults = int(rusage.ru_majflt)


def _wait4_with_deadline(pid: int, timeout_s: float, describe: str):
    """Blocking wait4 (precise reap timestamp) + SIGKILL watchdog on timeout."""
    timed_out = threading.Event()

    def _kill() -> None:
        timed_out.set()
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass

    watchdog = threading.Timer(timeout_s, _kill)
    watchdog.daemon = True
    watchdog.start()
    try:
        while True:
            try:
                _, status, rusage = os.wait4(pid, 0)
                break
            except InterruptedError:
                continue
    finally:
        watchdog.cancel()
    if timed_out.is_set():
        raise LaneError(f"command exceeded {timeout_s:.0f}s and was killed: {describe}")
    if os.WIFSIGNALED(status):
        returncode = -os.WTERMSIG(status)
    else:
        returncode = os.WEXITSTATUS(status)
    return returncode, rusage


def run_measured(
    command: list[str],
    environment: dict[str, str],
    cwd: Path | None = None,
    timeout_s: float = COMMAND_TIMEOUT_S,
    check: bool = True,
    stdin_bytes: bytes | None = None,
) -> ReapedProcess:
    """Run one child to completion; wall time, rusage, and text output."""
    with tempfile.TemporaryFile() as out_file, tempfile.TemporaryFile() as err_file:
        started_ns = time.perf_counter_ns()
        child = subprocess.Popen(
            command,
            stdin=subprocess.PIPE if stdin_bytes is not None else subprocess.DEVNULL,
            stdout=out_file,
            stderr=err_file,
            env=environment,
            cwd=str(cwd) if cwd else None,
        )
        if stdin_bytes is not None:
            try:
                child.stdin.write(stdin_bytes)
                child.stdin.close()
            except BrokenPipeError:
                pass
        returncode, rusage = _wait4_with_deadline(
            child.pid, timeout_s, " ".join(command)
        )
        elapsed_ms = (time.perf_counter_ns() - started_ns) / 1_000_000
        child.returncode = returncode  # already reaped via wait4
        out_file.seek(0)
        err_file.seek(0)
        stdout = out_file.read().decode("utf-8", "replace")
        stderr = err_file.read().decode("utf-8", "replace")
    result = ReapedProcess(elapsed_ms, returncode, stdout, stderr, rusage)
    if check and returncode != 0:
        detail = (stderr or stdout).strip()
        raise LaneError(f"command failed ({returncode}): {' '.join(command)}\n{detail}")
    return result


# ---------------------------------------------------------------------------
# Sema project helpers
# ---------------------------------------------------------------------------


def prepare_project(
    root: Path,
    workload_dir: Path,
    name: str,
    journal_level: str,
    journal_extras: tuple[str, ...] = (),
) -> Path:
    """Copy a workload project and pin its journal level. `journal_extras`
    lines (for example `source_capture = true`) are appended to `[journal]`."""
    project = root / name
    (project / "src").mkdir(parents=True)
    shutil.copy2(workload_dir / "src/main.sema", project / "src/main.sema")
    config = (workload_dir / "sema.toml").read_text()
    marker = 'level = "off"'
    if config.count(marker) != 1:
        raise LaneError(f"workload sema.toml must contain exactly one {marker!r}")
    replacement = "\n".join((f'level = "{journal_level}"',) + journal_extras)
    (project / "sema.toml").write_text(config.replace(marker, replacement))
    return project


def run_dirs(project: Path) -> set[Path]:
    root = project / ".sema/runs"
    return set(root.iterdir()) if root.exists() else set()


def new_run_dir(project: Path, before: set[Path]) -> Path:
    created = run_dirs(project) - before
    if len(created) != 1:
        raise LaneError(f"expected one new run artifact, found {len(created)}")
    return created.pop()


def journal_stats(run_dir: Path) -> dict[str, int]:
    journal = run_dir / "journal.jsonl"
    if journal.stat().st_size > MAX_ARTIFACT_BYTES:
        raise LaneError(f"benchmark journal exceeds {MAX_ARTIFACT_BYTES} bytes")
    data = journal.read_bytes()
    return {"bytes": len(data), "events": data.count(b"\n")}


def journal_kind_digest(run_dir: Path) -> dict[str, object]:
    """Digest of the journal's event-kind sequence: stable across timestamps,
    run ids, and hash-chain values, so two runs of the same program at the
    same journal level must match."""
    journal = run_dir / "journal.jsonl"
    kinds: list[str] = []
    with journal.open("r", encoding="utf-8", errors="replace") as source:
        for line in source:
            line = line.strip()
            if not line:
                continue
            try:
                record = json.loads(line)
            except json.JSONDecodeError as error:
                raise LaneError(f"journal line is not JSON ({error}): {line[:120]}")
            kinds.append(str(record.get("kind", "?")))
    return {
        "events": len(kinds),
        "kind_sequence_sha256": digest_text("\n".join(kinds)),
    }


# ---------------------------------------------------------------------------
# Statistics
# ---------------------------------------------------------------------------


def distribution(values: list[float]) -> dict[str, object]:
    ordered = sorted(values)
    p95_index = max(0, math.ceil(0.95 * len(ordered)) - 1)
    return {
        "median_ms": statistics.median(ordered),
        "p95_ms": ordered[p95_index],
        "min_ms": ordered[0],
        "max_ms": ordered[-1],
        "samples_ms": values,
    }


def rss_distribution(values: list[int]) -> dict[str, object]:
    ordered = sorted(values)
    p95_index = max(0, math.ceil(0.95 * len(ordered)) - 1)
    return {
        "median_bytes": statistics.median(ordered),
        "p95_bytes": ordered[p95_index],
        "min_bytes": ordered[0],
        "max_bytes": ordered[-1],
        "samples_bytes": values,
    }


class SampleSet:
    """Wall/rss/cpu/fault samples for one lane arm."""

    def __init__(self) -> None:
        self.wall_ms: list[float] = []
        self.rss_bytes: list[int] = []
        self.cpu_ms: list[float] = []
        self.minor_faults: list[int] = []
        self.major_faults: list[int] = []

    def add(self, reaped: ReapedProcess) -> None:
        self.wall_ms.append(reaped.elapsed_ms)
        self.rss_bytes.append(reaped.max_rss_bytes)
        self.cpu_ms.append(reaped.utime_ms + reaped.stime_ms)
        self.minor_faults.append(reaped.minor_faults)
        self.major_faults.append(reaped.major_faults)

    def summary(self) -> dict[str, object]:
        return {
            "wall": distribution(self.wall_ms),
            "cpu": distribution(self.cpu_ms),
            "peak_rss": rss_distribution(self.rss_bytes),
            "allocation_proxy": {
                "note": "rusage page faults; minor faults track first-touch pages",
                "minor_faults_median": statistics.median(sorted(self.minor_faults)),
                "major_faults_median": statistics.median(sorted(self.major_faults)),
            },
        }


def overhead(a_summary: dict, b_summary: dict) -> dict[str, object]:
    """Overhead of arm B relative to arm A at the median and p95."""
    a_wall, b_wall = a_summary["wall"], b_summary["wall"]
    median_ratio = b_wall["median_ms"] / a_wall["median_ms"]
    p95_ratio = b_wall["p95_ms"] / a_wall["p95_ms"]
    rss_ratio = (
        b_summary["peak_rss"]["median_bytes"] / a_summary["peak_rss"]["median_bytes"]
    )
    return {
        "median_ratio": median_ratio,
        "median_overhead_pct": (median_ratio - 1) * 100,
        "p95_ratio": p95_ratio,
        "p95_overhead_pct": (p95_ratio - 1) * 100,
        "peak_rss_median_ratio": rss_ratio,
    }


# ---------------------------------------------------------------------------
# Lane result assembly
# ---------------------------------------------------------------------------


def lane_result(
    lane: str,
    binary: Path,
    rustc: str,
    cargo: str,
    workload_files: list[Path],
    payload: dict[str, object],
) -> dict[str, object]:
    result = {
        "schema": f"{SCHEMA_PREFIX}/v1",
        "lane": lane,
        "run_id": str(uuid.uuid4()),
        "recorded_at_epoch_s": time.time(),
        "machine": machine_identity(),
        "toolchain": toolchain_identity(binary, rustc, cargo),
        "source": source_revision(),
        "workload_files": {
            str(path.relative_to(SEMA_ROOT)): digest_file(path)
            for path in workload_files
        },
    }
    result.update(payload)
    return result


def write_json(path: Path, result: dict[str, object]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")


def alternation_order(index: int) -> bool:
    """True when arm A runs first in this sample (order flips every sample)."""
    return index % 2 == 0
