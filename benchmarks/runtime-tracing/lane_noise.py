#!/usr/bin/env python3
"""Balanced A/A process-noise control for short runtime benchmark lanes."""

import argparse
import math
import statistics
import sys
import tempfile
from pathlib import Path

import lanelib
from lanelib import LaneError


SAMPLES = 60
WARMUPS = 3
P95_ABSOLUTE_DELTA_LIMIT_MS = 2.0
BASELINE_DRIFT_LIMIT_PCT = 2.0
METRIC_PROTOCOL = "balanced-aa-signed-delta/v1"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sema", type=Path, required=True)
    parser.add_argument("--rustc", default="/opt/homebrew/bin/rustc")
    parser.add_argument("--cargo", default="/opt/homebrew/bin/cargo")
    parser.add_argument("--workload", type=Path, required=True)
    parser.add_argument("--journal-level", default="standard")
    parser.add_argument("--warmups", type=int, default=WARMUPS)
    parser.add_argument("--samples", type=int, default=SAMPLES)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.warmups != WARMUPS or args.samples != SAMPLES:
        parser.error(f"noise control requires exactly {SAMPLES} samples/{WARMUPS} warmups")
    return args


def noise_metrics(arm_a_ms: list[float], arm_b_ms: list[float]) -> dict[str, object]:
    if (
        len(arm_a_ms) != SAMPLES
        or len(arm_b_ms) != SAMPLES
        or any(
            isinstance(value, bool) or not math.isfinite(value) or value <= 0
            for value in arm_a_ms + arm_b_ms
        )
    ):
        raise LaneError(f"noise control requires {SAMPLES} aligned positive timing pairs")
    signed = [right - left for left, right in zip(arm_a_ms, arm_b_ms, strict=True)]
    absolute = [abs(value) for value in signed]
    signed_summary = lanelib.distribution(signed)
    absolute_summary = lanelib.distribution(absolute)
    half = SAMPLES // 2
    first_median = statistics.median(arm_a_ms[:half])
    last_median = statistics.median(arm_a_ms[half:])
    drift_pct = abs(last_median / first_median - 1.0) * 100.0
    return {
        "protocol": METRIC_PROTOCOL,
        "signed_delta_definition": "arm_b - arm_a",
        "signed_delta_samples_ms": signed,
        "absolute_delta_samples_ms": absolute,
        "median_signed_delta_ms": signed_summary["median_ms"],
        "p95_signed_delta_ms": signed_summary["p95_ms"],
        "median_absolute_delta_ms": absolute_summary["median_ms"],
        "p95_absolute_delta_ms": absolute_summary["p95_ms"],
        "baseline_first_half_median_ms": first_median,
        "baseline_last_half_median_ms": last_median,
        "baseline_first_vs_last_drift_pct": drift_pct,
    }


def grade_noise(metrics: dict[str, object]) -> tuple[bool, list[str]]:
    issues = []
    if metrics.get("p95_absolute_delta_ms", math.inf) > P95_ABSOLUTE_DELTA_LIMIT_MS:
        issues.append(f"p95 absolute delta exceeds {P95_ABSOLUTE_DELTA_LIMIT_MS:.1f} ms")
    if metrics.get("baseline_first_vs_last_drift_pct", math.inf) > BASELINE_DRIFT_LIMIT_PCT:
        issues.append(f"baseline drift exceeds {BASELINE_DRIFT_LIMIT_PCT:.1f}%")
    return not issues, issues


def main() -> int:
    args = parse_args()
    binary = lanelib.require_binary(args.sema)
    workload = args.workload.resolve()
    environment = lanelib.controlled_environment()
    with tempfile.TemporaryDirectory(prefix="sema-lane-noise-") as temporary:
        root = Path(temporary)
        projects = {
            arm: lanelib.prepare_project(root, workload, arm, args.journal_level)
            for arm in ("arm_a", "arm_b")
        }

        def run(arm: str):
            project = projects[arm]
            before = lanelib.run_dirs(project)
            measured = lanelib.run_measured([str(binary), "run", str(project)], environment)
            return measured, lanelib.artifact_identity(lanelib.new_run_dir(project, before))

        for index in range(WARMUPS):
            order = (
                ("arm_a", "arm_b")
                if lanelib.alternation_order(index)
                else (
                    "arm_b",
                    "arm_a",
                )
            )
            for arm in order:
                run(arm)

        samples = {arm: lanelib.SampleSet() for arm in projects}
        stdout_digests = {arm: set() for arm in projects}
        artifact_pairs = []
        for index in range(SAMPLES):
            order = (
                ("arm_a", "arm_b")
                if lanelib.alternation_order(index)
                else (
                    "arm_b",
                    "arm_a",
                )
            )
            pair = {"index": index, "order": list(order)}
            pair_stdout = {}
            for arm in order:
                measured, artifact = run(arm)
                samples[arm].add(measured)
                pair_stdout[arm] = lanelib.digest_text(measured.stdout)
                stdout_digests[arm].add(pair_stdout[arm])
                pair[arm] = artifact
            if pair_stdout["arm_a"] != pair_stdout["arm_b"]:
                raise LaneError(f"pair {index} A/A stdout identity differs")
            if pair["arm_a"] != pair["arm_b"]:
                raise LaneError(f"pair {index} A/A artifact identity differs")
            artifact_pairs.append(pair)

    if any(len(values) != 1 for values in stdout_digests.values()):
        raise LaneError("A/A stdout identity changes across measured pairs")
    artifacts = {
        lanelib.digest_json(pair[arm]) for pair in artifact_pairs for arm in ("arm_a", "arm_b")
    }
    if len(artifacts) != 1:
        raise LaneError("A/A artifact identity changes across measured pairs")
    arm_a_summary = samples["arm_a"].summary()
    arm_b_summary = samples["arm_b"].summary()
    metrics = noise_metrics(
        arm_a_summary["wall"]["samples_ms"], arm_b_summary["wall"]["samples_ms"]
    )
    gate_passed, gate_issues = grade_noise(metrics)
    protocol = lanelib.protocol_config(
        "noise_control",
        METRIC_PROTOCOL,
        "tree-walker-aa",
        WARMUPS,
        SAMPLES,
        {
            "artifact_validation": "every measured pair",
            "arms": "same binary and independently prepared identical projects",
            "interleaving": "arm_a/arm_b flipped every sample",
            "journal_level": args.journal_level,
            "p95_absolute_delta_limit_ms": P95_ABSOLUTE_DELTA_LIMIT_MS,
            "baseline_drift_limit_pct": BASELINE_DRIFT_LIMIT_PCT,
        },
    )
    result = lanelib.lane_result(
        "noise_control",
        binary,
        args.rustc,
        args.cargo,
        [workload / "src/main.sema", workload / "sema.toml"],
        {
            "workload": {
                "path": str(workload / "src/main.sema"),
                "runtime": "tree-walker direct run A/A",
            },
            "protocol_config": protocol,
            "warmups": WARMUPS,
            "samples": SAMPLES,
            "journal_level": args.journal_level,
            "measurements": {
                "arm_a": arm_a_summary,
                "arm_b": arm_b_summary,
            },
            "noise_control": metrics,
            "identity_checks": {
                "same_binary": True,
                "stdout_digest": next(iter(stdout_digests["arm_a"])),
                "stdout_match": stdout_digests["arm_a"] == stdout_digests["arm_b"],
                "artifact_identity_sha256": next(iter(artifacts)),
                "artifact_pairs": artifact_pairs,
                "artifact_pairs_sha256": lanelib.digest_json(artifact_pairs),
                "artifact_pairs_validated": len(artifact_pairs),
                "measured_order_counts": {"AB": 30, "BA": 30},
            },
            "thresholds": {
                "p95_absolute_delta_ms_lte": P95_ABSOLUTE_DELTA_LIMIT_MS,
                "baseline_first_vs_last_drift_pct_lte": BASELINE_DRIFT_LIMIT_PCT,
            },
            "gate_issues": gate_issues,
            "gate_passed": gate_passed,
        },
    )
    print("lane      : noise_control")
    print(
        f"noise     : p95 |B-A|={metrics['p95_absolute_delta_ms']:.3f} ms, "
        f"baseline drift={metrics['baseline_first_vs_last_drift_pct']:.2f}%"
    )
    print(f"gate      : {'PASS' if gate_passed else 'FAIL'}")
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
