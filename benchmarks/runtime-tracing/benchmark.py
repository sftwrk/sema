#!/usr/bin/env python3
"""Whole-process Sema compiler/runtime tracing overhead benchmark.

The event-dense release lane: 12,000 observation boundaries per run,
interleaved journal-off vs trace samples, whole-process wall time plus
peak-RSS/CPU/page-fault recording (v2), stdout result-line identity, and
optional median/p95 overhead gates.
"""

import argparse
import os
from pathlib import Path

import lanelib
from lanelib import LaneError

BENCHMARK_DIR = Path(__file__).resolve().parent
WORKLOAD_DIR = BENCHMARK_DIR / "workload"
WORKLOAD_ITERATIONS = 12_000
SEMA_ROOT = BENCHMARK_DIR.parents[1]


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
        "--max-p95-overhead-pct",
        type=float,
        help="fail when trace p95 overhead relative to journal-off exceeds this percent",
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
    for name in ("max_overhead_pct", "max_p95_overhead_pct"):
        value = getattr(args, name)
        if value is not None and value < 0:
            parser.error(f"--{name.replace('_', '-')} must be non-negative")
    return args


def measure_check(binary: Path, project: Path, environment: dict[str, str]) -> float:
    return lanelib.run_measured(
        [str(binary), "check", str(project)], environment
    ).elapsed_ms


def measure_run(binary: Path, project: Path, environment: dict[str, str]):
    before = lanelib.run_dirs(project)
    reaped = lanelib.run_measured([str(binary), "run", str(project)], environment)
    return reaped, lanelib.new_run_dir(project, before)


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
    check = measurements["check"]
    print(f"{'check':11}: median={check['median_ms']:9.3f} ms  p95={check['p95_ms']:9.3f} ms")
    for label in ("journal_off", "trace"):
        row = measurements[label]
        wall = row["wall"]
        rss = row["peak_rss"]
        print(
            f"{label:11}: median={wall['median_ms']:9.3f} ms  p95={wall['p95_ms']:9.3f} ms  "
            f"rss={rss['median_bytes'] / 1e6:7.2f} MB"
        )
    print(
        f"overhead  : {result['trace_overhead_pct']:+.2f}% median "
        f"({result['trace_ratio']:.3f}x trace/off), "
        f"{result['overhead']['p95_overhead_pct']:+.2f}% p95"
    )
    artifacts = result["artifacts"]
    print(
        f"artifacts : off={artifacts['off']['events']} events/{artifacts['off']['bytes']} bytes; "
        f"trace={artifacts['trace']['events']} events/{artifacts['trace']['bytes']} bytes"
    )
    if result["threshold_pct"] is not None:
        verdict = "PASS" if result["median_gate_passed"] else "FAIL"
        print(f"gate      : {verdict} (maximum {result['threshold_pct']:.2f}% median overhead)")
    if result["threshold_p95_pct"] is not None:
        verdict = "PASS" if result["p95_gate_passed"] else "FAIL"
        print(f"gate      : {verdict} (maximum {result['threshold_p95_pct']:.2f}% p95 overhead)")


def main() -> int:
    args = parse_args()
    binary = lanelib.require_binary(args.sema)
    file_description = lanelib.binary_description(binary)
    if (
        args.require_binary_arch
        and args.require_binary_arch.lower() not in file_description.lower()
    ):
        raise SystemExit(
            f"Sema binary does not contain architecture token {args.require_binary_arch!r}: "
            f"{file_description}"
        )

    environment = lanelib.controlled_environment()
    import tempfile

    with tempfile.TemporaryDirectory(prefix="sema-runtime-tracing-") as temporary:
        root = Path(temporary)
        off_project = lanelib.prepare_project(root, WORKLOAD_DIR, "journal-off", "off")
        trace_project = lanelib.prepare_project(root, WORKLOAD_DIR, "trace", args.trace_level)
        for index in range(args.warmups):
            measure_check(binary, off_project, environment)
            projects = (
                (off_project, trace_project) if index % 2 == 0 else (trace_project, off_project)
            )
            for project in projects:
                measure_run(binary, project, environment)

        check_times: list[float] = []
        off_samples = lanelib.SampleSet()
        trace_samples = lanelib.SampleSet()
        off_stdout: set[str] = set()
        trace_stdout: set[str] = set()
        last_runs: dict[str, Path] = {}
        for index in range(args.samples):
            check_times.append(measure_check(binary, off_project, environment))
            projects = (
                (off_project, trace_project) if index % 2 == 0 else (trace_project, off_project)
            )
            for project in projects:
                reaped, run_dir = measure_run(binary, project, environment)
                if project is off_project:
                    off_samples.add(reaped)
                    off_stdout.add(lanelib.digest_text(reaped.stdout))
                    last_runs["off"] = run_dir
                else:
                    trace_samples.add(reaped)
                    trace_stdout.add(lanelib.digest_text(reaped.stdout))
                    last_runs["trace"] = run_dir
        artifacts = {name: lanelib.journal_stats(path) for name, path in last_runs.items()}

    if artifacts["off"]["events"] != 0:
        raise SystemExit("journal-off control emitted events; the comparison is invalid")
    if artifacts["trace"]["events"] < WORKLOAD_ITERATIONS:
        raise SystemExit("trace run emitted fewer events than workload iterations")
    if len(off_stdout) != 1 or off_stdout != trace_stdout:
        raise SystemExit(
            f"result identity violated: stdout digests off={sorted(off_stdout)} "
            f"trace={sorted(trace_stdout)}"
        )

    off_summary = off_samples.summary()
    trace_summary = trace_samples.summary()
    lane_overhead = lanelib.overhead(off_summary, trace_summary)
    ratio = lane_overhead["median_ratio"]
    overhead_pct = lane_overhead["median_overhead_pct"]
    median_gate_passed = (
        args.max_overhead_pct is None or overhead_pct <= args.max_overhead_pct
    )
    p95_gate_passed = (
        args.max_p95_overhead_pct is None
        or lane_overhead["p95_overhead_pct"] <= args.max_p95_overhead_pct
    )
    gate_passed = median_gate_passed and p95_gate_passed
    result = {
        "schema": "sema.runtime-tracing-benchmark/v2",
        "lane": f"event_dense_{args.trace_level}",
        "machine": lanelib.machine_identity(),
        "toolchain": lanelib.toolchain_identity(binary, args.rustc, args.cargo),
        "source": lanelib.source_revision(),
        "workload": {
            "path": str(WORKLOAD_DIR / "src/main.sema"),
            "sha256": lanelib.digest_file(WORKLOAD_DIR / "src/main.sema"),
            "iterations": WORKLOAD_ITERATIONS,
            "observation_boundaries_per_run": WORKLOAD_ITERATIONS,
            "runtime": "tree-walker",
        },
        "protocol": {
            "interleaved": True,
            "alternations": args.samples,
            "order": "off/trace flipped every sample",
        },
        "warmups": args.warmups,
        "samples": args.samples,
        "trace_level": args.trace_level,
        "measurements": {
            "check": lanelib.distribution(check_times),
            "journal_off": off_summary,
            "trace": trace_summary,
        },
        "artifacts": artifacts,
        "overhead": lane_overhead,
        "identity_checks": {
            "stdout_digest": next(iter(off_stdout)),
            "stdout_match": True,
        },
        "trace_ratio": ratio,
        "trace_overhead_pct": overhead_pct,
        "threshold_pct": args.max_overhead_pct,
        "threshold_p95_pct": args.max_p95_overhead_pct,
        "median_gate_passed": median_gate_passed,
        "p95_gate_passed": p95_gate_passed,
        "gate_passed": gate_passed,
    }
    report_text(result)
    if args.json_out:
        lanelib.write_json(args.json_out, result)
    return 0 if gate_passed else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except LaneError as error:
        raise SystemExit(f"lane failed: {error}")
    except KeyboardInterrupt:
        raise SystemExit(130) from None
