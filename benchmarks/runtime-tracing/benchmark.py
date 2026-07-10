#!/usr/bin/env python3
"""Whole-process Sema compiler/runtime tracing overhead benchmark."""

import argparse
import hashlib
import json
import math
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


BENCHMARK_DIR = Path(__file__).resolve().parent
WORKLOAD_DIR = BENCHMARK_DIR / "workload"
WORKLOAD_ITERATIONS = 12_000
SEMA_ROOT = BENCHMARK_DIR.parents[1]
COMMAND_TIMEOUT_S = 60
MAX_ARTIFACT_BYTES = 64 * 1024 * 1024


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sema", type=Path, default=SEMA_ROOT / "target/release/sema")
    parser.add_argument("--rustc", default=os.environ.get("RUSTC", "rustc"))
    parser.add_argument("--cargo", default=os.environ.get("CARGO", "cargo"))
    parser.add_argument("--warmups", type=int, default=3)
    parser.add_argument("--samples", type=int, default=20)
    parser.add_argument(
        "--trace-level",
        choices=("minimal", "standard", "audit"),
        default="audit",
    )
    parser.add_argument(
        "--max-overhead-pct",
        type=float,
        help="fail when trace median overhead relative to journal-off exceeds this percent",
    )
    parser.add_argument(
        "--require-binary-arch",
        help="fail unless the file(1) description contains this token, for example arm64",
    )
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.warmups < 0 or args.samples < 3:
        parser.error("--warmups must be non-negative and --samples must be at least 3")
    if args.warmups > 100 or args.samples > 1_000:
        parser.error("--warmups must not exceed 100 and --samples must not exceed 1000")
    if args.max_overhead_pct is not None and args.max_overhead_pct < 0:
        parser.error("--max-overhead-pct must be non-negative")
    return args


def digest(path: Path) -> str:
    value = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def command_output(command: list[str]) -> str:
    try:
        completed = subprocess.run(command, capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"unavailable ({error})"
    output = completed.stdout.strip() or completed.stderr.strip()
    return output if completed.returncode == 0 else f"unavailable ({output})"


def binary_description(binary: Path) -> str:
    return command_output(["file", str(binary)])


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


def prepare_project(root: Path, name: str, journal_level: str) -> Path:
    project = root / name
    (project / "src").mkdir(parents=True)
    shutil.copy2(WORKLOAD_DIR / "src/main.sema", project / "src/main.sema")
    config = (WORKLOAD_DIR / "sema.toml").read_text()
    marker = 'level = "off"'
    assert config.count(marker) == 1
    (project / "sema.toml").write_text(config.replace(marker, f'level = "{journal_level}"'))
    return project


def run_dirs(project: Path) -> set[Path]:
    root = project / ".sema/runs"
    return set(root.iterdir()) if root.exists() else set()


def journal_stats(run_dir: Path) -> dict[str, int]:
    journal = run_dir / "journal.jsonl"
    if journal.stat().st_size > MAX_ARTIFACT_BYTES:
        raise RuntimeError(f"benchmark journal exceeds {MAX_ARTIFACT_BYTES} bytes")
    data = journal.read_bytes()
    return {"bytes": len(data), "events": data.count(b"\n")}


def invoke(command: list[str], environment: dict[str, str]) -> tuple[float, str, str]:
    started_ns = time.perf_counter_ns()
    try:
        completed = subprocess.run(
            command,
            capture_output=True,
            text=True,
            env=environment,
            timeout=COMMAND_TIMEOUT_S,
        )
    except subprocess.TimeoutExpired as error:
        raise RuntimeError(f"command exceeded {COMMAND_TIMEOUT_S}s: {' '.join(command)}") from error
    elapsed_ms = (time.perf_counter_ns() - started_ns) / 1_000_000
    if completed.returncode != 0:
        detail = (completed.stderr or completed.stdout).strip()
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(command)}\n{detail}"
        )
    return elapsed_ms, completed.stdout, completed.stderr


def measure_check(binary: Path, project: Path, environment: dict[str, str]) -> float:
    elapsed_ms, _, _ = invoke([str(binary), "check", str(project)], environment)
    return elapsed_ms


def measure_run(
    binary: Path,
    project: Path,
    environment: dict[str, str],
) -> tuple[float, Path]:
    before = run_dirs(project)
    elapsed_ms, _, _ = invoke([str(binary), "run", str(project)], environment)
    created = run_dirs(project) - before
    if len(created) != 1:
        raise RuntimeError(f"expected one run artifact, found {len(created)}")
    return elapsed_ms, created.pop()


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


def one_line(value: str) -> str:
    return "; ".join(line.strip() for line in value.splitlines() if line.strip())


def report_text(result: dict[str, object]) -> None:
    machine = result["machine"]
    toolchain = result["toolchain"]
    workload = result["workload"]
    measurements = result["measurements"]
    print("Sema runtime tracing benchmark")
    print(
        f"machine  : {machine['system']} {machine['release']}, "
        f"uname={machine['uname_machine']}, driver={machine['driver_architecture']}"
    )
    print(f"sema     : {toolchain['sema_version']} | {toolchain['binary_file']}")
    print(f"rustc    : {one_line(toolchain['rustc'])}")
    print(f"cargo    : {one_line(toolchain['cargo'])}")
    print(f"python   : {machine['python']}")
    print(
        f"workload : {workload['iterations']} integer iterations, "
        f"{workload['observation_boundaries_per_run']} observation boundaries/run, "
        f"sha256={workload['sha256'][:16]}"
    )
    print(
        f"sampling : {result['warmups']} warmups, {result['samples']} interleaved samples, "
        f"trace={result['trace_level']}"
    )
    for label in ("check", "journal_off", "trace"):
        row = measurements[label]
        print(f"{label:11}: median={row['median_ms']:9.3f} ms  p95={row['p95_ms']:9.3f} ms")
    print(
        f"overhead  : {result['trace_overhead_pct']:+.2f}% median "
        f"({result['trace_ratio']:.3f}x trace/off)"
    )
    artifacts = result["artifacts"]
    print(
        f"artifacts : off={artifacts['off']['events']} events/{artifacts['off']['bytes']} bytes; "
        f"trace={artifacts['trace']['events']} events/{artifacts['trace']['bytes']} bytes"
    )
    if result["threshold_pct"] is not None:
        verdict = "PASS" if result["gate_passed"] else "FAIL"
        print(f"gate      : {verdict} (maximum {result['threshold_pct']:.2f}% median overhead)")


def main() -> int:
    args = parse_args()
    binary = args.sema.expanduser().resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise SystemExit(f"Sema binary is not executable: {binary}")
    file_description = binary_description(binary)
    if (
        args.require_binary_arch
        and args.require_binary_arch.lower() not in file_description.lower()
    ):
        raise SystemExit(
            f"Sema binary does not contain architecture token {args.require_binary_arch!r}: "
            f"{file_description}"
        )

    environment = controlled_environment()
    with tempfile.TemporaryDirectory(prefix="sema-runtime-tracing-") as temporary:
        root = Path(temporary)
        off_project = prepare_project(root, "journal-off", "off")
        trace_project = prepare_project(root, "trace", args.trace_level)
        for index in range(args.warmups):
            measure_check(binary, off_project, environment)
            projects = (
                (off_project, trace_project) if index % 2 == 0 else (trace_project, off_project)
            )
            for project in projects:
                measure_run(binary, project, environment)

        check_times = []
        off_times = []
        trace_times = []
        last_runs = {}
        for index in range(args.samples):
            check_times.append(measure_check(binary, off_project, environment))
            projects = (
                (off_project, trace_project) if index % 2 == 0 else (trace_project, off_project)
            )
            for project in projects:
                elapsed_ms, run_dir = measure_run(binary, project, environment)
                if project == off_project:
                    off_times.append(elapsed_ms)
                    last_runs["off"] = run_dir
                else:
                    trace_times.append(elapsed_ms)
                    last_runs["trace"] = run_dir
        artifacts = {name: journal_stats(path) for name, path in last_runs.items()}

    if artifacts["off"]["events"] != 0:
        raise SystemExit("journal-off control emitted events; the comparison is invalid")
    if artifacts["trace"]["events"] < WORKLOAD_ITERATIONS:
        raise SystemExit("trace run emitted fewer events than workload iterations")

    off = distribution(off_times)
    trace = distribution(trace_times)
    ratio = trace["median_ms"] / off["median_ms"]
    overhead_pct = (ratio - 1) * 100
    gate_passed = args.max_overhead_pct is None or overhead_pct <= args.max_overhead_pct
    result = {
        "schema": "sema.runtime-tracing-benchmark/v1",
        "machine": {
            "system": platform.system(),
            "release": platform.release(),
            "version": platform.version(),
            "uname_machine": command_output(["uname", "-m"]),
            "driver_architecture": platform.machine(),
            "processor": platform.processor(),
            "python": platform.python_version(),
            "python_binary_file": binary_description(Path(sys.executable)),
        },
        "toolchain": {
            "sema_version": command_output([str(binary), "--version"]),
            "binary": str(binary),
            "binary_file": file_description,
            "binary_sha256": digest(binary),
            "rustc": command_output([args.rustc, "--version", "--verbose"]),
            "cargo": command_output([args.cargo, "--version"]),
        },
        "workload": {
            "path": str(WORKLOAD_DIR / "src/main.sema"),
            "sha256": digest(WORKLOAD_DIR / "src/main.sema"),
            "iterations": WORKLOAD_ITERATIONS,
            "observation_boundaries_per_run": WORKLOAD_ITERATIONS,
            "runtime": "tree-walker",
        },
        "warmups": args.warmups,
        "samples": args.samples,
        "trace_level": args.trace_level,
        "measurements": {
            "check": distribution(check_times),
            "journal_off": off,
            "trace": trace,
        },
        "artifacts": artifacts,
        "trace_ratio": ratio,
        "trace_overhead_pct": overhead_pct,
        "threshold_pct": args.max_overhead_pct,
        "gate_passed": gate_passed,
    }
    report_text(result)
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n")
    return 0 if gate_passed else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except KeyboardInterrupt:
        raise SystemExit(130) from None
