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
    parser.add_argument("--runtime-engine", default="tree-walker")
    parser.add_argument("--warmups", type=int, default=3)
    parser.add_argument("--samples", type=int, default=60)
    parser.add_argument("--trace-level", choices=("minimal", "standard", "audit"), default="audit")
    parser.add_argument("--min-trace-events", type=int, default=1)
    parser.add_argument("--required-effect-op")
    parser.add_argument("--required-effect-count", type=int)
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
        parser.error(f"--samples must be between {MIN_ALTERNATIONS} (>=5 alternations) and 1000")
    if (args.required_effect_op is None) != (args.required_effect_count is None):
        parser.error("--required-effect-op and --required-effect-count must be used together")
    if args.required_effect_count is not None and args.required_effect_count < 1:
        parser.error("--required-effect-count must be positive")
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
            lanelib.run_measured([str(binary), "check", str(off_project)], environment)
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
        paired_overheads: list[float] = []
        paired_deltas_ms: list[float] = []
        artifact_pairs: list[dict[str, object]] = []
        for index in range(args.samples):
            check = lanelib.run_measured([str(binary), "check", str(off_project)], environment)
            check_times.append(check.elapsed_ms)
            projects = (
                (off_project, trace_project)
                if lanelib.alternation_order(index)
                else (trace_project, off_project)
            )
            elapsed: dict[str, float] = {}
            pair: dict[str, object] = {"index": index}
            pair_stdout: dict[str, str] = {}
            for project in projects:
                reaped, run_dir = measure_run(binary, project, environment)
                artifact = lanelib.artifact_identity(run_dir)
                if project is off_project:
                    elapsed["off"] = reaped.elapsed_ms
                    off_samples.add(reaped)
                    pair_stdout["off"] = lanelib.digest_text(reaped.stdout)
                    off_stdout.add(pair_stdout["off"])
                    pair["off"] = artifact
                else:
                    elapsed["trace"] = reaped.elapsed_ms
                    trace_samples.add(reaped)
                    pair_stdout["trace"] = lanelib.digest_text(reaped.stdout)
                    trace_stdout.add(pair_stdout["trace"])
                    trace_kind_digests.add(str(artifact["kind_sequence_sha256"]))
                    pair["trace"] = artifact
            if pair_stdout["off"] != pair_stdout["trace"]:
                raise LaneError(f"pair {index} stdout digests differ")
            if pair["off"]["events"] != 0:
                raise LaneError(f"pair {index} journal-off control emitted events")
            if pair["trace"]["events"] < args.min_trace_events:
                raise LaneError(f"pair {index} trace emitted too few events")
            if args.required_effect_op is not None:
                actual = pair["trace"]["effect_op_counts"].get(args.required_effect_op, 0)
                if actual != args.required_effect_count:
                    raise LaneError(
                        f"pair {index} emitted {actual} {args.required_effect_op} "
                        f"records, expected {args.required_effect_count}"
                    )
            paired_overheads.append((elapsed["trace"] / elapsed["off"] - 1.0) * 100.0)
            paired_deltas_ms.append(elapsed["trace"] - elapsed["off"])
            artifact_pairs.append(pair)
        artifacts = {
            arm: {
                "events": artifact_pairs[-1][arm]["events"],
                "bytes": artifact_pairs[-1][arm]["bytes"],
            }
            for arm in ("off", "trace")
        }
        trace_kinds = artifact_pairs[-1]["trace"]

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
    trace_artifact_identities = {
        lanelib.artifact_semantic_identity(pair["trace"]) for pair in artifact_pairs
    }
    if len(trace_artifact_identities) != 1:
        raise LaneError("trace event/op identity changed across measured pairs")
    if args.required_effect_op is not None:
        actual = trace_kinds["effect_op_counts"].get(args.required_effect_op, 0)
        if actual != args.required_effect_count:
            raise LaneError(
                f"trace emitted {actual} effect records for {args.required_effect_op}, "
                f"expected exactly {args.required_effect_count}"
            )

    off_summary = off_samples.summary()
    trace_summary = trace_samples.summary()
    lane_overhead = lanelib.overhead(off_summary, trace_summary)
    paired = lanelib.distribution(paired_overheads)
    paired_deltas = lanelib.distribution(paired_deltas_ms)
    lane_overhead.update(
        {
            "median_ratio": 1.0 + paired["median_ms"] / 100.0,
            "median_overhead_pct": paired["median_ms"],
            "p95_ratio": 1.0 + paired["p95_ms"] / 100.0,
            "p95_overhead_pct": paired["p95_ms"],
            "paired_samples_pct": paired_overheads,
            "paired_samples_delta_ms": paired_deltas_ms,
            "median_signed_delta_ms": paired_deltas["median_ms"],
            "p95_signed_delta_ms": paired_deltas["p95_ms"],
            "protocol": lanelib.PAIRED_RATIO_PROTOCOL,
            "protocol_note": "per-round trace/off ratios and signed trace-off wall deltas",
        }
    )
    median_gate_ok = (
        args.max_median_overhead_pct is None
        or lane_overhead["median_overhead_pct"] <= args.max_median_overhead_pct
    )
    p95_gate_ok = (
        args.max_p95_overhead_pct is None
        or lane_overhead["p95_overhead_pct"] < args.max_p95_overhead_pct
    )
    gate_passed = median_gate_ok and p95_gate_ok
    protocol = lanelib.protocol_config(
        args.lane,
        lanelib.PAIRED_RATIO_PROTOCOL,
        args.runtime_engine,
        args.warmups,
        args.samples,
        {
            "artifact_validation": "every measured pair",
            "interleaving": "off/trace flipped every sample",
            "minimum_trace_events": args.min_trace_events,
            "required_effect_count": args.required_effect_count,
            "required_effect_op": args.required_effect_op,
            "trace_level": args.trace_level,
        },
    )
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
                "runtime_engine": args.runtime_engine,
            },
            "protocol": {
                "interleaved": True,
                "alternations": args.samples,
                "order": "off/trace flipped every sample",
            },
            "protocol_config": protocol,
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
                "trace_artifact_semantic_sha256": next(iter(trace_artifact_identities)),
                "trace_kind_counts": trace_kinds["kind_counts"],
                "trace_effect_op_counts": trace_kinds["effect_op_counts"],
                "required_effect_op": args.required_effect_op,
                "required_effect_count": args.required_effect_count,
                "artifact_pairs": artifact_pairs,
                "artifact_pairs_sha256": lanelib.digest_json(artifact_pairs),
                "artifact_pairs_validated": len(artifact_pairs),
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
            f"(strictly below {args.max_p95_overhead_pct:.2f}% p95 overhead)"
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
