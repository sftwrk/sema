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
import selectors
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from collections import Counter
from pathlib import Path

BENCHMARK_DIR = Path(__file__).resolve().parent
EXECUTION_ROOT = BENCHMARK_DIR.parents[1]
SEMA_ROOT = Path(os.environ.get("SEMA_BENCH_SOURCE_ROOT", EXECUTION_ROOT)).resolve()
HARNESS_ROOT = Path(os.environ.get("SEMA_BENCH_HARNESS_ROOT", EXECUTION_ROOT)).resolve()
COMMAND_TIMEOUT_S = 120
MAX_ARTIFACT_BYTES = 64 * 1024 * 1024
MAX_SOURCE_IDENTITY_BYTES = 64 * 1024 * 1024
MAX_SOURCE_FILES = 20_000
MAX_SOURCE_FILE_BYTES = 16 * 1024 * 1024
MAX_SNAPSHOT_FILE_BYTES = 128 * 1024 * 1024
MAX_SNAPSHOT_TOTAL_BYTES = 256 * 1024 * 1024
SCHEMA_PREFIX = "sema.runtime-benchmark-lane"
LANE_SCHEMA = f"{SCHEMA_PREFIX}/v2"
PROTOCOL_CONFIG_SCHEMA = "sema.runtime-benchmark-protocol/v1"
EVIDENCE_SNAPSHOT_SCHEMA = "sema.runtime-benchmark-evidence-snapshot/v1"
EXECUTION_SNAPSHOT_SCHEMA = "sema.runtime-benchmark-execution-snapshot/v2"
MAX_EXECUTION_SNAPSHOT_BYTES = 32 * 1024 * 1024
MARGINAL_QUANTILE_PROTOCOL = "arm-summary-quantile-ratio/v1"
PAIRED_RATIO_PROTOCOL = "interleaved-paired-ratio-quantiles/v1"
HARNESS_IDENTITY_FILES = (
    "benchmarks/runtime-tracing/benchmark.py",
    "benchmarks/runtime-tracing/attempt_v3.py",
    "benchmarks/runtime-tracing/bootstrap_snapshot.py",
    "benchmarks/runtime-tracing/budgets.json",
    "benchmarks/runtime-tracing/consolidate.py",
    "benchmarks/runtime-tracing/consolidate_v3.py",
    "benchmarks/runtime-tracing/gates.json",
    "benchmarks/runtime-tracing/host_preflight_v3.py",
    "benchmarks/runtime-tracing/lane_dap.py",
    "benchmarks/runtime-tracing/lane_debug_web.py",
    "benchmarks/runtime-tracing/lane_nojournal.py",
    "benchmarks/runtime-tracing/lane_noise.py",
    "benchmarks/runtime-tracing/lane_replay.py",
    "benchmarks/runtime-tracing/lane_runtime.py",
    "benchmarks/runtime-tracing/lanelib.py",
    "benchmarks/runtime-tracing/performance-policy-v3.json",
    "benchmarks/runtime-tracing/run-all.sh",
    "benchmarks/runtime-tracing/run-all-v3.sh",
    "benchmarks/runtime-tracing/test_consolidate_v3.py",
    "benchmarks/runtime-tracing/test_host_preflight_v3.py",
    "benchmarks/runtime-tracing/test_lane_noise.py",
    "benchmarks/runtime-tracing/test_lanelib.py",
    "benchmarks/runtime-tracing/test_run_all_v3.py",
    "benchmarks/runtime-tracing/test_validate_policy_v3.py",
    "benchmarks/runtime-tracing/validate_policy_v3.py",
)
NON_MEASUREMENT_HARNESS_FILES = {
    "benchmarks/runtime-tracing/attempt_v3.py",
    "benchmarks/runtime-tracing/budgets.json",
    "benchmarks/runtime-tracing/consolidate.py",
    "benchmarks/runtime-tracing/consolidate_v3.py",
    "benchmarks/runtime-tracing/gates.json",
    "benchmarks/runtime-tracing/performance-policy-v3.json",
    "benchmarks/runtime-tracing/test_consolidate_v3.py",
    "benchmarks/runtime-tracing/test_host_preflight_v3.py",
    "benchmarks/runtime-tracing/test_lane_noise.py",
    "benchmarks/runtime-tracing/test_lanelib.py",
    "benchmarks/runtime-tracing/test_run_all_v3.py",
    "benchmarks/runtime-tracing/test_validate_policy_v3.py",
    "benchmarks/runtime-tracing/validate_policy_v3.py",
}
MEASUREMENT_HARNESS_FILES = tuple(
    name for name in HARNESS_IDENTITY_FILES if name not in NON_MEASUREMENT_HARNESS_FILES
)
EXECUTABLE_PRODUCERS = {
    "benchmarks/runtime-tracing/benchmark.py",
    "benchmarks/runtime-tracing/consolidate.py",
    "benchmarks/runtime-tracing/lane_dap.py",
    "benchmarks/runtime-tracing/lane_debug_web.py",
    "benchmarks/runtime-tracing/lane_replay.py",
    "benchmarks/runtime-tracing/lane_runtime.py",
    "benchmarks/runtime-tracing/run-all.sh",
    "benchmarks/runtime-tracing/run-all-v3.sh",
}
RESULT_IDENTITY_EXCLUSIONS = (
    ":(exclude)benchmarks/runtime-tracing/results/**",
    ":(exclude)benchmarks/runtime-tracing/results-v3/**",
)
GENERATED_RESULT_PREFIXES = (
    "benchmarks/runtime-tracing/results/",
    "benchmarks/runtime-tracing/results-v3/",
)
_FROZEN_EVIDENCE = None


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


def bounded_digest_file(path: Path, max_bytes: int) -> tuple[str, int]:
    value = hashlib.sha256()
    size = 0
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            size += len(block)
            if size > max_bytes:
                raise LaneError(f"identity input exceeds {max_bytes} bytes: {path}")
            value.update(block)
    return value.hexdigest(), size


def file_guard(path: Path) -> dict[str, int]:
    stat = path.lstat()
    return {
        "device": stat.st_dev,
        "inode": stat.st_ino,
        "mode": stat.st_mode,
        "mtime_ns": stat.st_mtime_ns,
        "size": stat.st_size,
    }


def digest_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8", "replace")).hexdigest()


def digest_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def canonical_json(value: object) -> str:
    return json.dumps(value, ensure_ascii=True, separators=(",", ":"), sort_keys=True)


def measurement_harness_identity(tree: Path | None = None) -> dict[str, object]:
    """Bind every executable timing producer without creating a policy cycle."""
    root = tree or HARNESS_ROOT
    files = {
        name: digest_file(root / name) if (root / name).is_file() else None
        for name in MEASUREMENT_HARNESS_FILES
    }
    document = {"files": files, "complete": all(files.values())}
    return {**document, "fingerprint_sha256": digest_json(document)}


def digest_json(value: object) -> str:
    return digest_text(canonical_json(value))


def command_output(command: list[str]) -> str:
    try:
        completed = subprocess.run(command, capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"unavailable ({error})"
    output = completed.stdout.strip() or completed.stderr.strip()
    return output if completed.returncode == 0 else f"unavailable ({output})"


def command_output_preserve(command: list[str]) -> str:
    try:
        completed = subprocess.run(command, capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"unavailable ({error})"
    output = completed.stdout.rstrip("\r\n") or completed.stderr.rstrip("\r\n")
    return output if completed.returncode == 0 else f"unavailable ({output})"


def binary_description(binary: Path) -> str:
    return command_output(["file", str(binary)])


def _bounded_command_bytes(command: list[str]) -> tuple[bytes, str | None]:
    try:
        process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except OSError as error:
        return b"", str(error)
    assert process.stdout is not None
    output = bytearray()
    deadline = time.monotonic() + 20
    selector = selectors.DefaultSelector()
    selector.register(process.stdout, selectors.EVENT_READ)
    try:
        while selector.get_map():
            remaining_s = deadline - time.monotonic()
            if remaining_s <= 0:
                process.kill()
                process.wait()
                return b"", "command exceeded 20 seconds"
            events = selector.select(remaining_s)
            if not events:
                process.kill()
                process.wait()
                return b"", "command exceeded 20 seconds"
            for key, _ in events:
                chunk = os.read(key.fileobj.fileno(), 1024 * 1024)
                if not chunk:
                    selector.unregister(key.fileobj)
                    continue
                output.extend(chunk)
                if len(output) > MAX_SOURCE_IDENTITY_BYTES:
                    process.kill()
                    process.wait()
                    return b"", f"output exceeds {MAX_SOURCE_IDENTITY_BYTES} bytes"
    finally:
        selector.close()
        process.stdout.close()
    try:
        returncode = process.wait(timeout=max(0.1, deadline - time.monotonic()))
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()
        return b"", "command exceeded 20 seconds"
    return (bytes(output), None) if returncode == 0 else (b"", f"command failed ({returncode})")


def source_content_identity(tree: Path) -> dict[str, object]:
    diff, diff_error = _bounded_command_bytes(
        [
            "git",
            "-C",
            str(tree),
            "diff",
            "--binary",
            "HEAD",
            "--",
            ".",
            *RESULT_IDENTITY_EXCLUSIONS,
        ]
    )
    names, names_error = _bounded_command_bytes(
        [
            "git",
            "-C",
            str(tree),
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
            *RESULT_IDENTITY_EXCLUSIONS,
        ]
    )
    tracked, tracked_error = _bounded_command_bytes(
        [
            "git",
            "-C",
            str(tree),
            "ls-files",
            "-z",
            "--",
            ".",
            *RESULT_IDENTITY_EXCLUSIONS,
        ]
    )
    errors = [error for error in (diff_error, names_error, tracked_error) if error]
    untracked = hashlib.sha256()
    untracked_count = 0
    untracked_bytes = 0
    if not errors:
        for raw_name in sorted(name for name in names.split(b"\0") if name):
            path = tree / raw_name.decode("utf-8", "surrogateescape")
            try:
                if path.is_symlink():
                    data = os.readlink(path).encode("utf-8", "surrogateescape")
                else:
                    data = path.read_bytes()
            except OSError as error:
                errors.append(f"untracked content unavailable: {error}")
                break
            untracked_bytes += len(data)
            if untracked_bytes > MAX_SOURCE_IDENTITY_BYTES:
                errors.append(f"untracked content exceeds {MAX_SOURCE_IDENTITY_BYTES} bytes")
                break
            untracked.update(raw_name)
            untracked.update(b"\0")
            untracked.update(data)
            untracked.update(b"\0")
            untracked_count += 1
    worktree_guard = hashlib.sha256()
    if not errors:
        paths = set(name for name in tracked.split(b"\0") if name)
        paths.update(name for name in names.split(b"\0") if name)
        for raw_name in sorted(paths):
            path = tree / raw_name.decode("utf-8", "surrogateescape")
            try:
                guard = file_guard(path)
            except FileNotFoundError:
                guard = {"missing": 1}
            worktree_guard.update(raw_name)
            worktree_guard.update(b"\0")
            worktree_guard.update(canonical_json(guard).encode())
            worktree_guard.update(b"\0")
    harness_files = {
        name: digest_file(tree / name) if (tree / name).is_file() else None
        for name in HARNESS_IDENTITY_FILES
    }
    document = {
        "tracked_diff_sha256": hashlib.sha256(diff).hexdigest() if not diff_error else None,
        "tracked_diff_bytes": len(diff),
        "untracked_sha256": untracked.hexdigest() if not errors else None,
        "untracked_files": untracked_count,
        "untracked_bytes": untracked_bytes,
        "worktree_guard_sha256": worktree_guard.hexdigest() if not errors else None,
        "harness_files": harness_files,
        "complete": not errors and all(harness_files.values()),
        "errors": errors,
    }
    return {**document, "identity_sha256": digest_json(document)}


def source_revision() -> dict[str, object]:
    """Describe the tree the benchmarked binary was built from.
    `SEMA_BENCH_BUILD_TREE` points at that tree when it is not `SEMA_ROOT`."""
    tree = os.environ.get("SEMA_BENCH_BUILD_TREE", str(SEMA_ROOT))
    revision = command_output(["git", "-C", tree, "rev-parse", "HEAD"])
    status = command_output_preserve(["git", "-C", tree, "status", "--porcelain"])
    unavailable = status.startswith("unavailable")
    porcelain = status.splitlines() if status and not unavailable else []
    identity_porcelain = [
        line for line in porcelain if not line[3:].startswith(GENERATED_RESULT_PREFIXES)
    ]
    dirty = bool(identity_porcelain)
    content_identity = source_content_identity(Path(tree))
    identity_document = {
        "revision": revision,
        "porcelain_status": identity_porcelain,
        "content_identity_sha256": content_identity["identity_sha256"],
    }
    return {
        "revision": revision,
        "dirty": dirty,
        "dirty_paths": sorted(line[3:] for line in identity_porcelain if len(line) > 3)[:200],
        "porcelain_status": porcelain[:200],
        "identity_porcelain_status": identity_porcelain[:200],
        "content_identity": content_identity,
        "identity_sha256": digest_json(identity_document),
        "generated_status_entries_excluded": len(porcelain) - len(identity_porcelain),
        "note": (
            "Leading porcelain status bytes are preserved. Generated benchmark "
            "results are excluded only from source identity; the binary sha256 "
            "remains the authoritative built-artifact identity."
        ),
    }


def repository_execution_identity(root: Path) -> dict[str, object]:
    names, error = _bounded_command_bytes(
        [
            "git",
            "-C",
            str(root),
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
            *RESULT_IDENTITY_EXCLUSIONS,
        ]
    )
    if error:
        raise LaneError(f"cannot capture benchmark source identity: {error}")
    raw_names = sorted(name for name in names.split(b"\0") if name)
    if len(raw_names) > MAX_SOURCE_FILES:
        raise LaneError(f"benchmark source file count exceeds {MAX_SOURCE_FILES}")
    files = {}
    guards = {}
    total_bytes = 0
    for raw_name in raw_names:
        relative = raw_name.decode("utf-8", "surrogateescape")
        path = root / relative
        if path.is_symlink():
            data = os.readlink(path).encode("utf-8", "surrogateescape")
            sha256 = digest_bytes(data)
            size = len(data)
            mode = "symlink"
        elif path.is_file():
            sha256, size = bounded_digest_file(path, MAX_SOURCE_FILE_BYTES)
            mode = "executable" if os.access(path, os.X_OK) else "data"
        else:
            sha256 = digest_bytes(b"")
            size = 0
            mode = "missing"
        total_bytes += size
        if total_bytes > MAX_SOURCE_IDENTITY_BYTES:
            raise LaneError(f"benchmark source bytes exceed {MAX_SOURCE_IDENTITY_BYTES}")
        files[relative] = {"sha256": sha256, "mode": mode}
        guards[relative] = (
            file_guard(path) if path.exists() or path.is_symlink() else {"missing": 1}
        )
    revision_bytes, revision_error = _bounded_command_bytes(
        ["git", "-C", str(root), "rev-parse", "HEAD"]
    )
    if revision_error:
        raise LaneError(f"cannot capture benchmark source revision: {revision_error}")
    try:
        dirty_result = subprocess.run(
            [
                "git",
                "-C",
                str(root),
                "diff",
                "--quiet",
                "HEAD",
                "--",
                ".",
                *RESULT_IDENTITY_EXCLUSIONS,
            ],
            timeout=20,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        raise LaneError(f"cannot determine benchmark source state: {error}") from error
    if dirty_result.returncode not in (0, 1):
        raise LaneError("cannot determine benchmark source state")
    untracked, untracked_error = _bounded_command_bytes(
        [
            "git",
            "-C",
            str(root),
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
            *RESULT_IDENTITY_EXCLUSIONS,
        ]
    )
    if untracked_error:
        raise LaneError(f"cannot determine benchmark source state: {untracked_error}")
    revision = revision_bytes.decode().strip()
    document = {
        "revision": revision,
        "files_sha256": digest_json(files),
        "guards_sha256": digest_json(guards),
        "file_count": len(files),
    }
    return {
        "revision": revision,
        "dirty": dirty_result.returncode == 1 or bool(untracked),
        "content_identity": {"complete": True, **document},
        "identity_sha256": digest_json(document),
    }


def execution_snapshot() -> dict[str, object]:
    """Validate the private harness tree and copied executables exactly.

    The evidence threat model covers ordinary source/snapshot mutation and ABA.
    A malicious same-UID process is outside it: that principal can also alter the
    running harness process. Private copies, sealed directories, hashes, and file
    guards keep origin-path changes from changing executed bytes and fail closed.
    """
    manifest_value = os.environ.get("SEMA_BENCH_SNAPSHOT_MANIFEST")
    if not manifest_value:
        raise LaneError("qualifying benchmark requires a private execution snapshot")
    manifest_path = Path(manifest_value).resolve()
    if HARNESS_ROOT != EXECUTION_ROOT or manifest_path != HARNESS_ROOT / "snapshot.json":
        raise LaneError("execution snapshot root does not match the imported harness")
    if manifest_path.is_symlink() or not manifest_path.is_file():
        raise LaneError("execution snapshot manifest is unavailable")
    if manifest_path.stat().st_size > MAX_EXECUTION_SNAPSHOT_BYTES:
        raise LaneError("execution snapshot manifest exceeds its byte limit")
    try:
        manifest = json.loads(manifest_path.read_text())
    except (OSError, json.JSONDecodeError) as error:
        raise LaneError(f"execution snapshot manifest is invalid: {error}") from error
    expected_keys = {
        "schema",
        "runner",
        "files",
        "binaries",
        "evidence",
        "identity_sha256",
        "harness_root",
        "source_root",
        "source",
        "guards",
        "binary_paths",
        "evidence_paths",
    }
    if not isinstance(manifest, dict) or set(manifest) != expected_keys:
        raise LaneError("execution snapshot field manifest is invalid")
    document = {key: manifest[key] for key in ("schema", "runner", "files", "binaries", "evidence")}
    if document["schema"] != EXECUTION_SNAPSHOT_SCHEMA:
        raise LaneError("execution snapshot schema mismatch")
    identity = digest_json(document)
    if manifest["identity_sha256"] != identity:
        raise LaneError("execution snapshot identity mismatch")
    if HARNESS_ROOT.parent.name != f"snapshot-{identity}":
        raise LaneError("execution snapshot path is not content-addressed")
    expected_runner = os.environ.get("SEMA_BENCH_RUNNER", "benchmarks/runtime-tracing/run-all.sh")
    if document["runner"] != expected_runner:
        raise LaneError("execution snapshot selected runner mismatch")
    if (
        not isinstance(manifest["harness_root"], str)
        or Path(manifest["harness_root"]).resolve() != HARNESS_ROOT
    ):
        raise LaneError("execution snapshot manifest binds a different harness root")
    if (
        not isinstance(manifest["source_root"], str)
        or Path(manifest["source_root"]).resolve() != SEMA_ROOT
    ):
        raise LaneError("execution snapshot source root differs from benchmark source")
    if manifest["source"] != repository_execution_identity(SEMA_ROOT):
        raise LaneError("benchmark source changed after snapshot bootstrap")
    files = document["files"]
    guards = manifest["guards"]
    if not isinstance(files, dict) or not files or not isinstance(guards, dict):
        raise LaneError("execution snapshot file manifest is missing")
    if (
        set(guards) != {"files", "binaries", "evidence"}
        or not isinstance(guards["files"], dict)
        or not isinstance(guards["binaries"], dict)
        or not isinstance(guards["evidence"], dict)
        or set(guards["files"]) != set(files)
    ):
        raise LaneError("execution snapshot guard manifest is invalid")
    executable_producers = {
        relative
        for relative, expected in files.items()
        if isinstance(expected, dict) and expected.get("mode") == "executable"
    }
    if executable_producers != EXECUTABLE_PRODUCERS:
        raise LaneError("execution snapshot executable producer manifest is invalid")
    if not set(HARNESS_IDENTITY_FILES).issubset(files):
        raise LaneError("execution snapshot reviewed producer manifest is incomplete")
    total_bytes = 0
    for relative, expected in files.items():
        if not isinstance(relative, str) or not isinstance(expected, dict):
            raise LaneError("execution snapshot file entry is invalid")
        path = (HARNESS_ROOT / relative).resolve()
        if HARNESS_ROOT not in path.parents or path.is_symlink() or not path.is_file():
            raise LaneError(f"execution snapshot file is unavailable: {relative}")
        mode = "executable" if os.access(path, os.X_OK) else "data"
        sha256, size = bounded_digest_file(path, MAX_SNAPSHOT_FILE_BYTES)
        total_bytes += size
        if total_bytes > MAX_SNAPSHOT_TOTAL_BYTES:
            raise LaneError("execution snapshot exceeds its aggregate byte limit")
        if expected != {"sha256": sha256, "mode": mode}:
            raise LaneError(f"execution snapshot file changed: {relative}")
        if guards["files"][relative] != file_guard(path):
            raise LaneError(f"execution snapshot file guard changed: {relative}")
    binaries = document["binaries"]
    binary_paths = manifest["binary_paths"]
    if not isinstance(binaries, dict) or set(binaries) != {"baseline", "nojournal"}:
        raise LaneError("execution snapshot binary manifest is invalid")
    if (
        not isinstance(binary_paths, dict)
        or set(binary_paths) != set(binaries)
        or set(guards["binaries"]) != set(binaries)
    ):
        raise LaneError("execution snapshot binary paths or guards are invalid")
    if not all(
        isinstance(entry, dict)
        and set(entry) == {"sha256", "mode", "relative_path"}
        and entry.get("mode") == "executable"
        and isinstance(entry.get("relative_path"), str)
        and isinstance(entry.get("sha256"), str)
        for entry in binaries.values()
    ):
        raise LaneError("execution snapshot binary entries are invalid")
    evidence = document["evidence"]
    evidence_paths = manifest["evidence_paths"]
    expected_evidence = {"legacy_v2"} if expected_runner.endswith("run-all-v3.sh") else set()
    if (
        not isinstance(evidence, dict)
        or set(evidence) != expected_evidence
        or not isinstance(evidence_paths, dict)
        or set(evidence_paths) != expected_evidence
        or set(guards["evidence"]) != expected_evidence
    ):
        raise LaneError("execution snapshot evidence manifest is invalid")
    for name, expected in evidence.items():
        if (
            not isinstance(expected, dict)
            or set(expected) != {"sha256", "mode", "relative_path"}
            or expected.get("mode") != "data"
            or not isinstance(expected.get("sha256"), str)
            or not isinstance(expected.get("relative_path"), str)
            or not isinstance(evidence_paths[name], str)
        ):
            raise LaneError(f"execution snapshot {name} evidence entry is invalid")
        path = Path(evidence_paths[name]).resolve()
        if path != HARNESS_ROOT / expected["relative_path"]:
            raise LaneError(f"execution snapshot {name} evidence path is invalid")
        if path.is_symlink() or not path.is_file() or os.access(path, os.X_OK):
            raise LaneError(f"execution snapshot {name} evidence is unavailable")
        sha256, size = bounded_digest_file(path, MAX_SNAPSHOT_FILE_BYTES)
        total_bytes += size
        if total_bytes > MAX_SNAPSHOT_TOTAL_BYTES:
            raise LaneError("execution snapshot exceeds its aggregate byte limit")
        if expected != {
            "sha256": sha256,
            "mode": "data",
            "relative_path": expected["relative_path"],
        } or guards["evidence"][name] != file_guard(path):
            raise LaneError(f"execution snapshot {name} evidence changed")
    expected_files = (
        set(files)
        | {entry["relative_path"] for entry in binaries.values()}
        | {entry["relative_path"] for entry in evidence.values()}
    )
    actual_files = {
        str(path.relative_to(HARNESS_ROOT))
        for path in HARNESS_ROOT.rglob("*")
        if not path.is_dir() and path.name not in {"snapshot.json", "snapshot.owner"}
    }
    if actual_files != expected_files:
        raise LaneError("execution snapshot contains missing or unexpected producers")
    for name, expected in binaries.items():
        if not isinstance(binary_paths[name], str):
            raise LaneError(f"execution snapshot {name} binary path is invalid")
        path = Path(binary_paths[name]).resolve()
        if path != HARNESS_ROOT / expected["relative_path"]:
            raise LaneError(f"execution snapshot {name} binary path is invalid")
        if path.name != f"sema-{expected['sha256']}":
            raise LaneError(f"execution snapshot {name} binary is not digest-named")
        if path.is_symlink() or not path.is_file() or not os.access(path, os.X_OK):
            raise LaneError(f"execution snapshot {name} binary is unavailable")
        sha256, size = bounded_digest_file(path, MAX_SNAPSHOT_FILE_BYTES)
        total_bytes += size
        if total_bytes > MAX_SNAPSHOT_TOTAL_BYTES:
            raise LaneError("execution snapshot exceeds its aggregate byte limit")
        actual = {
            "sha256": sha256,
            "mode": "executable",
            "relative_path": expected["relative_path"],
        }
        if expected != actual or guards["binaries"][name] != file_guard(path):
            raise LaneError(f"execution snapshot {name} binary changed")
    directories = [
        HARNESS_ROOT.parent,
        HARNESS_ROOT,
        *(path for path in HARNESS_ROOT.rglob("*") if path.is_dir()),
    ]
    for directory in directories:
        if directory.stat().st_mode & 0o222:
            raise LaneError("execution snapshot directory is writable")
    return manifest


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


def host_health_snapshot() -> dict[str, object]:
    """Best-effort contention evidence captured outside the timed path."""
    load_1m, load_5m, load_15m = os.getloadavg()
    logical_cpus = os.cpu_count() or 1
    return {
        "recorded_at_epoch_s": time.time(),
        "logical_cpus": logical_cpus,
        "load_average_1m": load_1m,
        "load_average_5m": load_5m,
        "load_average_15m": load_15m,
        "load_per_logical_cpu_1m": load_1m / logical_cpus,
        "note": (
            "Point-in-time host snapshot captured after the lane; background CPU, "
            "thermal, Gatekeeper, and scheduler activity remain uncontrolled."
        ),
    }


def protocol_config(
    lane: str,
    metric_protocol: str,
    runtime_engine: str,
    warmups: int,
    samples: int,
    config: dict[str, object],
) -> dict[str, object]:
    document = {
        "schema": PROTOCOL_CONFIG_SCHEMA,
        "lane": lane,
        "metric_protocol": metric_protocol,
        "runtime_engine": runtime_engine,
        "warmups": warmups,
        "samples": samples,
        "config": config,
    }
    return {**document, "fingerprint_sha256": digest_json(document)}


def binary_identity(binary: Path) -> dict[str, object]:
    return {
        "sema_version": command_output([str(binary), "--version"]),
        "binary": str(binary),
        "binary_file": binary_description(binary),
        "binary_sha256": digest_file(binary),
    }


def toolchain_identity(
    binary: Path,
    rustc: str,
    cargo: str,
    frozen_binary: dict[str, object] | None = None,
) -> dict[str, object]:
    return {
        **(frozen_binary or binary_identity(binary)),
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
    freeze_evidence(binary)
    return binary


def freeze_evidence(binary: Path) -> None:
    """Freeze source, harness, and binary bytes before any lane execution."""
    global _FROZEN_EVIDENCE
    snapshot = execution_snapshot()
    source = snapshot["source"]
    harness = measurement_harness_identity()
    if not source.get("content_identity", {}).get("complete") or not harness["complete"]:
        raise LaneError("execution snapshot source or reviewed harness is incomplete")
    binary_paths = {str(Path(path).resolve()) for path in snapshot["binary_paths"].values()}
    if str(binary) not in binary_paths:
        raise LaneError("benchmark binary is not an execution-snapshot copy")
    if _FROZEN_EVIDENCE is None:
        _FROZEN_EVIDENCE = {
            "source": source,
            "measurement_harness": harness,
            "execution_snapshot": snapshot,
            "binaries": {},
            "binary_guards": {},
        }
    else:
        if source["identity_sha256"] != _FROZEN_EVIDENCE["source"]["identity_sha256"]:
            raise LaneError("source tree changed while freezing benchmark evidence")
        if (
            harness["fingerprint_sha256"]
            != _FROZEN_EVIDENCE["measurement_harness"]["fingerprint_sha256"]
        ):
            raise LaneError("measurement harness changed while freezing benchmark evidence")
        if snapshot != _FROZEN_EVIDENCE["execution_snapshot"]:
            raise LaneError("execution snapshot changed while freezing benchmark evidence")
    identity = binary_identity(binary)
    prior = _FROZEN_EVIDENCE["binaries"].get(str(binary))
    if prior is not None and prior != identity:
        raise LaneError(f"Sema binary changed while freezing benchmark evidence: {binary}")
    _FROZEN_EVIDENCE["binaries"][str(binary)] = identity
    _FROZEN_EVIDENCE["binary_guards"][str(binary)] = file_guard(binary)


def revalidate_frozen_evidence(binary: Path) -> dict[str, object]:
    """Fail if any execution input changed after the pre-sampling freeze."""
    if _FROZEN_EVIDENCE is None:
        raise LaneError("benchmark evidence was not frozen before execution")
    snapshot = execution_snapshot()
    source = snapshot["source"]
    harness = measurement_harness_identity()
    if source["identity_sha256"] != _FROZEN_EVIDENCE["source"]["identity_sha256"]:
        raise LaneError("source tree changed during benchmark execution")
    if (
        harness["fingerprint_sha256"]
        != _FROZEN_EVIDENCE["measurement_harness"]["fingerprint_sha256"]
    ):
        raise LaneError("measurement harness changed during benchmark execution")
    if snapshot != _FROZEN_EVIDENCE["execution_snapshot"]:
        raise LaneError("execution snapshot changed during benchmark execution")
    for path, frozen in _FROZEN_EVIDENCE["binaries"].items():
        binary_path = Path(path)
        current = binary_identity(binary_path)
        if current != frozen or file_guard(binary_path) != _FROZEN_EVIDENCE["binary_guards"][path]:
            raise LaneError(f"Sema binary changed during benchmark execution: {path}")
    frozen_binary = _FROZEN_EVIDENCE["binaries"].get(str(binary))
    if frozen_binary is None:
        raise LaneError(f"Sema binary was not frozen before execution: {binary}")
    return _FROZEN_EVIDENCE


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


def _wait4_reap(pid: int):
    """Reap one child exactly once and normalize its process return code."""
    while True:
        try:
            _, status, rusage = os.wait4(pid, 0)
            break
        except InterruptedError:
            continue
    return (
        -os.WTERMSIG(status) if os.WIFSIGNALED(status) else os.WEXITSTATUS(status),
        rusage,
    )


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
        returncode, rusage = _wait4_reap(pid)
    finally:
        watchdog.cancel()
    if timed_out.is_set():
        raise LaneError(f"command exceeded {timeout_s:.0f}s and was killed: {describe}")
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
        returncode, rusage = _wait4_with_deadline(child.pid, timeout_s, " ".join(command))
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
    effect_ops: Counter[str] = Counter()
    with journal.open("r", encoding="utf-8", errors="replace") as source:
        for line in source:
            line = line.strip()
            if not line:
                continue
            try:
                record = json.loads(line)
            except json.JSONDecodeError as error:
                raise LaneError(f"journal line is not JSON ({error}): {line[:120]}")
            kind = str(record.get("kind", "?"))
            kinds.append(kind)
            if kind == "effect" and isinstance(record.get("op"), str):
                effect_ops[record["op"]] += 1
    return {
        "events": len(kinds),
        "kind_sequence_sha256": digest_text("\n".join(kinds)),
        "kind_counts": dict(sorted(Counter(kinds).items())),
        "effect_op_counts": dict(sorted(effect_ops.items())),
    }


def artifact_identity(run_dir: Path) -> dict[str, object]:
    return {**journal_stats(run_dir), **journal_kind_digest(run_dir)}


def artifact_semantic_identity(artifact: dict[str, object]) -> str:
    return digest_json(
        {
            "events": artifact.get("events"),
            "kind_sequence_sha256": artifact.get("kind_sequence_sha256"),
            "kind_counts": artifact.get("kind_counts"),
            "effect_op_counts": artifact.get("effect_op_counts"),
        }
    )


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
    rss_ratio = b_summary["peak_rss"]["median_bytes"] / a_summary["peak_rss"]["median_bytes"]
    return {
        "median_ratio": median_ratio,
        "median_overhead_pct": (median_ratio - 1) * 100,
        "p95_ratio": p95_ratio,
        "p95_overhead_pct": (p95_ratio - 1) * 100,
        "peak_rss_median_ratio": rss_ratio,
        "protocol": MARGINAL_QUANTILE_PROTOCOL,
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
    protocol = payload.get("protocol_config")
    if not isinstance(protocol, dict) or not protocol.get("fingerprint_sha256"):
        raise LaneError("lane result requires canonical protocol_config evidence")
    overhead_record = payload.get("overhead")
    if isinstance(overhead_record, dict) and (
        overhead_record.get("protocol") != protocol.get("metric_protocol")
    ):
        raise LaneError("overhead metric protocol differs from protocol_config")
    workload_map = {
        str(path.relative_to(EXECUTION_ROOT)): digest_file(path) for path in workload_files
    }
    if _FROZEN_EVIDENCE is None:
        raise LaneError("benchmark evidence was not frozen before execution")
    frozen_binary = _FROZEN_EVIDENCE["binaries"].get(str(binary))
    if frozen_binary is None:
        raise LaneError(f"Sema binary was not frozen before execution: {binary}")
    machine = machine_identity()
    host_health = host_health_snapshot()
    toolchain = toolchain_identity(binary, rustc, cargo, frozen_binary)
    frozen = revalidate_frozen_evidence(binary)
    snapshot = {
        "schema": EVIDENCE_SNAPSHOT_SCHEMA,
        "phase": "pre-execution",
        "source_identity_sha256": frozen["source"]["identity_sha256"],
        "measurement_harness_sha256": frozen["measurement_harness"]["fingerprint_sha256"],
        "binary_sha256": {
            path: identity["binary_sha256"] for path, identity in sorted(frozen["binaries"].items())
        },
        "binary_guards": frozen["binary_guards"],
        "execution_snapshot": {
            "identity_sha256": frozen["execution_snapshot"]["identity_sha256"],
            "harness_root": frozen["execution_snapshot"]["harness_root"],
            "manifest_path": str(HARNESS_ROOT / "snapshot.json"),
            "source_root": frozen["execution_snapshot"]["source_root"],
        },
    }
    result = {
        "schema": LANE_SCHEMA,
        "evidence_generation": "post-repair/v2",
        "lane": lane,
        "run_id": str(uuid.uuid4()),
        "recorded_at_epoch_s": time.time(),
        "machine": machine,
        "host_health": host_health,
        "toolchain": toolchain,
        "source": frozen["source"],
        "measurement_harness": frozen["measurement_harness"],
        "evidence_snapshot": snapshot,
        "workload_files": workload_map,
        "workload_fingerprint_sha256": digest_json(workload_map),
    }
    result.update(payload)
    return result


def write_json(path: Path, result: dict[str, object]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")


def alternation_order(index: int) -> bool:
    """True when arm A runs first in this sample (order flips every sample)."""
    return index % 2 == 0
