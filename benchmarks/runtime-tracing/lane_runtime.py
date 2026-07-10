#!/usr/bin/env python3
"""Interleaved journal-off vs trace lane for one Sema workload project.

Drives whole `sema run` processes exactly like benchmark.py, but for the
sibling workloads (kernel-dominant tensor compute, model-seam semantic
ops) and with peak-RSS/CPU/fault recording per sample. Off/trace samples
alternate order every round (>= 5 alternations enforced), stdout result
lines must be byte-identical across arms, and the trace journal's event
kind sequence must be stable across samples.
"""

import argparse
import sys
import tempfile
from pathlib import Path

import lanelib
from lanelib import LaneError

MIN_ALTERNATIONS = 5


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sema", type=Path, required=True)
    parser.add_argument("--rustc", default="/opt/homebrew/bin/rustc")
    parser.add_argument("--cargo", default="/opt/homebrew/bin/cargo")
    parser.add_argument("--lane", required=True, help="lane name for the report")
    parser.add_argument("--workload", type=Path, required=True)
    parser.add_argument("--warmups", type=int, default=2)
    parser.add_argument("--samples", type=int, default=12)
    parser.add_argument(
        "--trace-level", choices=("minimal", "standard", "audit"), default="audit"
    )
    parser.add_argument("--min-trace-events", type=int, default=1)
    parser.add_argument(
        "--max-median-overhead-pct",
        type=float,
        help="optional gate: fail when trace median overhead exceeds this percent",
    )
    parser.add_argument(
        "--max-p95-overhead-pct",
        type=float,
        help="optional gate: fail when trace p95 overhead exceeds this percent",
    )
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.warmups < 0 or not (MIN_ALTERNATIONS <= args.samples <= 1000):
        parser.error(
            f"--samples must be between {MIN_ALTERNATIONS} (>=5 alternations) and 1000"
        )
    return args


def measure_run(binary: Path, project: Path, environment: dict[str, str]):
    before = lanelib.run_dirs(project)
    reaped = lanelib.run_measured([str(binary), "run", str(project)], environment)
    return reaped, lanelib.new_run_dir(project, before)


def main() -> int:
    args = parse_args()
    binary = lanelib.require_binary(args.sema)
    workload = args.workload.resolve()
    environment = lanelib.controlled_environment()

    with tempfile.TemporaryDirectory(prefix=f"sema-lane-{args.lane}-") as temporary:
        root = Path(temporary)
        off_project = lanelib.prepare_project(root, workload, "journal-off", "off")
        trace_project = lanelib.prepare_project(root, workload, "trace", args.trace_level)

        for index in range(args.warmups):
            lanelib.run_measured(
                [str(binary), "check", str(off_project)], environment
            )
            projects = (
                (off_project, trace_project)
                if lanelib.alternation_order(index)
                else (trace_project, off_project)
            )
            for project in projects:
                measure_run(binary, project, environment)

        check_times: list[float] = []
        off_samples = lanelib.SampleSet()
        trace_samples = lanelib.SampleSet()
        off_stdout: set[str] = set()
        trace_stdout: set[str] = set()
        trace_kind_digests: set[str] = set()
        last_runs: dict[str, Path] = {}
        for index in range(args.samples):
            check = lanelib.run_measured(
                [str(binary), "check", str(off_project)], environment
            )
            check_times.append(check.elapsed_ms)
            projects = (
                (off_project, trace_project)
                if lanelib.alternation_order(index)
                else (trace_project, off_project)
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
                    trace_kind_digests.add(
                        lanelib.journal_kind_digest(run_dir)["kind_sequence_sha256"]
                    )
                    last_runs["trace"] = run_dir

        artifacts = {
            name: lanelib.journal_stats(path) for name, path in last_runs.items()
        }
        trace_kinds = lanelib.journal_kind_digest(last_runs["trace"])

    if artifacts["off"]["events"] != 0:
        raise LaneError("journal-off control emitted events; the comparison is invalid")
    if artifacts["trace"]["events"] < args.min_trace_events:
        raise LaneError(
            f"trace run emitted {artifacts['trace']['events']} events, "
            f"expected at least {args.min_trace_events}"
        )
    if len(off_stdout) != 1 or off_stdout != trace_stdout:
        raise LaneError(
            f"result identity violated: stdout digests off={sorted(off_stdout)} "
            f"trace={sorted(trace_stdout)}"
        )
    if len(trace_kind_digests) != 1:
        raise LaneError(
            f"trace journal kind sequence was not stable across samples: "
            f"{sorted(trace_kind_digests)}"
        )

    off_summary = off_samples.summary()
    trace_summary = trace_samples.summary()
    lane_overhead = lanelib.overhead(off_summary, trace_summary)
    median_gate_ok = (
        args.max_median_overhead_pct is None
        or lane_overhead["median_overhead_pct"] <= args.max_median_overhead_pct
    )
    p95_gate_ok = (
        args.max_p95_overhead_pct is None
        or lane_overhead["p95_overhead_pct"] <= args.max_p95_overhead_pct
    )
    gate_passed = median_gate_ok and p95_gate_ok
    result = lanelib.lane_result(
        args.lane,
        binary,
        args.rustc,
        args.cargo,
        [workload / "src/main.sema", workload / "sema.toml"],
        {
            "workload": {
                "path": str(workload / "src/main.sema"),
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
                "trace_kind_sequence_sha256": trace_kinds["kind_sequence_sha256"],
                "trace_kind_sequence_stable": True,
            },
            "threshold_median_pct": args.max_median_overhead_pct,
            "threshold_p95_pct": args.max_p95_overhead_pct,
            "gate_passed": gate_passed,
        },
    )
    print(f"lane      : {args.lane} (trace={args.trace_level})")
    for label, summary in (("journal_off", off_summary), ("trace", trace_summary)):
        wall = summary["wall"]
        rss = summary["peak_rss"]
        print(
            f"{label:11}: median={wall['median_ms']:9.3f} ms  "
            f"p95={wall['p95_ms']:9.3f} ms  rss={rss['median_bytes'] / 1e6:7.2f} MB"
        )
    print(
        f"overhead  : {lane_overhead['median_overhead_pct']:+.2f}% median, "
        f"{lane_overhead['p95_overhead_pct']:+.2f}% p95 "
        f"({lane_overhead['median_ratio']:.3f}x trace/off)"
    )
    if args.max_median_overhead_pct is not None:
        print(
            f"gate      : {'PASS' if median_gate_ok else 'FAIL'} "
            f"(maximum {args.max_median_overhead_pct:.2f}% median overhead)"
        )
    if args.max_p95_overhead_pct is not None:
        print(
            f"gate      : {'PASS' if p95_gate_ok else 'FAIL'} "
            f"(maximum {args.max_p95_overhead_pct:.2f}% p95 overhead)"
        )
    if args.json_out:
        lanelib.write_json(args.json_out, result)
    return 0 if gate_passed else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except LaneError as error:
        print(f"lane failed: {error}", file=sys.stderr)
        raise SystemExit(1)
    except KeyboardInterrupt:
        raise SystemExit(130) from None
