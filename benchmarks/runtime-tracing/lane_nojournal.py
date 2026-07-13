#!/usr/bin/env python3
"""Compare identical default and compile-time no-journal release binaries."""

import argparse
import os
import tempfile
from pathlib import Path

import lanelib
from lanelib import LaneError

ROOT = Path(__file__).resolve().parent
WORKLOAD = ROOT / "workloads/kernel"
LANE = "nojournal_binary_baseline"
TRACE_LEVEL = "compile-time-no-journal"
MIN_ALTERNATIONS = 5


def args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline-sema", type=Path, required=True)
    parser.add_argument("--nojournal-sema", type=Path, required=True)
    parser.add_argument("--rustc", default=os.environ.get("RUSTC", "rustc"))
    parser.add_argument("--cargo", default=os.environ.get("CARGO", "cargo"))
    parser.add_argument("--warmups", type=int, default=3)
    parser.add_argument("--samples", type=int, default=60)
    parser.add_argument("--max-median-overhead-pct", type=float, default=1.0)
    parser.add_argument("--max-p95-overhead-pct", type=float, default=1.0)
    parser.add_argument("--require-binary-arch")
    parser.add_argument("--json-out", type=Path)
    parsed = parser.parse_args()
    if parsed.warmups < 0 or not MIN_ALTERNATIONS <= parsed.samples <= 1_000:
        parser.error("--warmups must be non-negative and --samples must be 5..1000")
    if parsed.warmups > 100:
        parser.error("--warmups must not exceed 100")
    return parsed


def empty_artifact() -> dict[str, object]:
    return {
        "events": 0,
        "bytes": 0,
        "kind_sequence_sha256": lanelib.digest_text(""),
        "kind_counts": {},
        "effect_op_counts": {},
    }


def run(binary: Path, project: Path, environment: dict[str, str], expect_artifact: bool):
    before = lanelib.run_dirs(project)
    measured = lanelib.run_measured([str(binary), "run", str(project)], environment)
    created = lanelib.run_dirs(project) - before
    if expect_artifact:
        if len(created) != 1:
            raise LaneError(f"default binary created {len(created)} run artifacts")
        artifact = lanelib.artifact_identity(created.pop())
    else:
        if created:
            raise LaneError("no-journal binary created a run artifact")
        artifact = empty_artifact()
    if artifact["events"] != 0 or artifact["bytes"] != 0:
        raise LaneError("journal-disabled arm emitted evidence")
    return measured, artifact


def main() -> int:
    parsed = args()
    baseline = lanelib.require_binary(parsed.baseline_sema)
    nojournal = lanelib.require_binary(parsed.nojournal_sema)
    identities = {
        "baseline": lanelib.toolchain_identity(baseline, parsed.rustc, parsed.cargo),
        "nojournal": lanelib.toolchain_identity(nojournal, parsed.rustc, parsed.cargo),
    }
    identities["baseline"].update({"build_profile": "release", "cargo_features": "default"})
    identities["nojournal"].update(
        {"build_profile": "release", "cargo_features": "sema-runtime/no-journal"}
    )
    if identities["baseline"]["binary_sha256"] == identities["nojournal"]["binary_sha256"]:
        raise LaneError("default and no-journal binaries have the same SHA-256")
    for key in ("sema_version", "rustc", "cargo"):
        if identities["baseline"][key] != identities["nojournal"][key]:
            raise LaneError(f"binary pair {key} identity differs")
    if parsed.require_binary_arch:
        for arm, identity in identities.items():
            if parsed.require_binary_arch.lower() not in identity["binary_file"].lower():
                raise LaneError(f"{arm} binary architecture mismatch: {identity['binary_file']}")

    environment = lanelib.controlled_environment()
    with tempfile.TemporaryDirectory(prefix="sema-nojournal-binary-") as temporary:
        root = Path(temporary)
        projects = {
            "baseline": lanelib.prepare_project(root, WORKLOAD, "baseline", "off"),
            "nojournal": lanelib.prepare_project(root, WORKLOAD, "nojournal", "off"),
        }
        binaries = {"baseline": baseline, "nojournal": nojournal}
        for index in range(parsed.warmups):
            order = (
                ("baseline", "nojournal")
                if lanelib.alternation_order(index)
                else ("nojournal", "baseline")
            )
            for arm in order:
                run(binaries[arm], projects[arm], environment, arm == "baseline")

        samples = {arm: lanelib.SampleSet() for arm in binaries}
        stdout = {arm: [] for arm in binaries}
        pairs = []
        paired_pct = []
        paired_deltas_ms = []
        for index in range(parsed.samples):
            order = (
                ("baseline", "nojournal")
                if lanelib.alternation_order(index)
                else ("nojournal", "baseline")
            )
            pair = {"index": index}
            elapsed = {}
            pair_stdout = {}
            for arm in order:
                measured, artifact = run(
                    binaries[arm], projects[arm], environment, arm == "baseline"
                )
                samples[arm].add(measured)
                digest = lanelib.digest_text(measured.stdout)
                stdout[arm].append(digest)
                pair_stdout[arm] = digest
                elapsed[arm] = measured.elapsed_ms
                pair[arm] = artifact
            if pair_stdout["baseline"] != pair_stdout["nojournal"]:
                raise LaneError(f"pair {index} stdout identity differs")
            paired_pct.append((elapsed["nojournal"] / elapsed["baseline"] - 1.0) * 100.0)
            paired_deltas_ms.append(elapsed["nojournal"] - elapsed["baseline"])
            pairs.append(pair)
        if any(len(set(digests)) != 1 for digests in stdout.values()):
            raise LaneError("stdout identity changes across measured pairs")

    summaries = {arm: values.summary() for arm, values in samples.items()}
    paired = lanelib.distribution(paired_pct)
    paired_deltas = lanelib.distribution(paired_deltas_ms)
    overhead = lanelib.overhead(summaries["baseline"], summaries["nojournal"])
    overhead.update(
        {
            "median_ratio": 1.0 + paired["median_ms"] / 100.0,
            "median_overhead_pct": paired["median_ms"],
            "p95_ratio": 1.0 + paired["p95_ms"] / 100.0,
            "p95_overhead_pct": paired["p95_ms"],
            "paired_samples_pct": paired_pct,
            "paired_samples_delta_ms": paired_deltas_ms,
            "median_signed_delta_ms": paired_deltas["median_ms"],
            "p95_signed_delta_ms": paired_deltas["p95_ms"],
            "protocol": lanelib.PAIRED_RATIO_PROTOCOL,
            "protocol_note": "per-pair no-journal/default ratios and signed wall deltas",
        }
    )
    protocol = lanelib.protocol_config(
        LANE,
        lanelib.PAIRED_RATIO_PROTOCOL,
        "tree-walker",
        parsed.warmups,
        parsed.samples,
        {
            "artifact_validation": "every measured pair",
            "binary_arms": ["default", "sema-runtime/no-journal"],
            "interleaving": "baseline/nojournal flipped every sample",
            "minimum_trace_events": 0,
            "required_effect_count": None,
            "required_effect_op": None,
            "trace_level": TRACE_LEVEL,
        },
    )
    result = lanelib.lane_result(
        LANE,
        baseline,
        parsed.rustc,
        parsed.cargo,
        [WORKLOAD / "src/main.sema", WORKLOAD / "sema.toml"],
        {
            "workload": {"path": str(WORKLOAD / "src/main.sema"), "runtime": "tree-walker"},
            "protocol": {
                "interleaved": True,
                "alternations": parsed.samples,
                "order": "baseline/nojournal flipped every sample",
            },
            "protocol_config": protocol,
            "warmups": parsed.warmups,
            "samples": parsed.samples,
            "trace_level": TRACE_LEVEL,
            "binary_pair": identities,
            "measurements": {
                "baseline_binary": summaries["baseline"],
                "nojournal_binary": summaries["nojournal"],
            },
            "artifacts": {
                "baseline": pairs[-1]["baseline"],
                "nojournal": pairs[-1]["nojournal"],
            },
            "overhead": overhead,
            "identity_checks": {
                "stdout_digest": stdout["baseline"][0],
                "stdout_digests": stdout,
                "stdout_digests_sha256": lanelib.digest_json(stdout),
                "stdout_match": True,
                "artifact_pairs": pairs,
                "artifact_pairs_sha256": lanelib.digest_json(pairs),
                "artifact_pairs_validated": len(pairs),
            },
        },
    )
    median_ok = overhead["median_overhead_pct"] < parsed.max_median_overhead_pct
    p95_ok = overhead["p95_overhead_pct"] < parsed.max_p95_overhead_pct
    print(
        f"{LANE}: median={overhead['median_overhead_pct']:+.3f}% "
        f"p95={overhead['p95_overhead_pct']:+.3f}% "
        f"gate={'PASS' if median_ok and p95_ok else 'FAIL'}"
    )
    if parsed.json_out:
        lanelib.write_json(parsed.json_out, result)
    return 0 if median_ok and p95_ok else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except LaneError as error:
        print(f"lane failed: {error}", file=os.sys.stderr)
        raise SystemExit(1)
