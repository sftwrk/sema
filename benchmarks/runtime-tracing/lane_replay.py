#!/usr/bin/env python3
"""Replay-verification lane for `sema debug replay <project> --against <run>`.

The replay verifier is being landed in this wave (DbgSource). This lane
probes for the subcommand first: when it is absent the lane records an
honest `blocked` result (exit 0, nothing measured, nothing faked); when
present it interleaves fresh runs against replay verifications of a fixed
golden run and reports replay cost relative to the original execution.
"""

import argparse
import math
import sys
import tempfile
from pathlib import Path

import lanelib
from lanelib import LaneError

MIN_ALTERNATIONS = 5


def paired_wall_metrics(left_ms: list[float], right_ms: list[float]) -> dict[str, object]:
    if (
        not left_ms
        or len(left_ms) != len(right_ms)
        or any(not math.isfinite(value) or value <= 0 for value in left_ms + right_ms)
    ):
        raise LaneError("paired wall timings must be non-empty, aligned, and positive")
    paired_pct = [
        (right / left - 1.0) * 100.0 for left, right in zip(left_ms, right_ms, strict=True)
    ]
    paired_deltas_ms = [right - left for left, right in zip(left_ms, right_ms, strict=True)]
    ratios = lanelib.distribution(paired_pct)
    deltas = lanelib.distribution(paired_deltas_ms)
    return {
        "median_ratio": 1.0 + ratios["median_ms"] / 100.0,
        "median_overhead_pct": ratios["median_ms"],
        "p95_ratio": 1.0 + ratios["p95_ms"] / 100.0,
        "p95_overhead_pct": ratios["p95_ms"],
        "paired_samples_pct": paired_pct,
        "paired_samples_delta_ms": paired_deltas_ms,
        "median_signed_delta_ms": deltas["median_ms"],
        "p95_signed_delta_ms": deltas["p95_ms"],
        "protocol": lanelib.PAIRED_RATIO_PROTOCOL,
        "protocol_note": "per-pair replay/fresh ratios and signed wall deltas",
    }


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sema", type=Path, required=True)
    parser.add_argument("--rustc", default="/opt/homebrew/bin/rustc")
    parser.add_argument("--cargo", default="/opt/homebrew/bin/cargo")
    parser.add_argument("--workload", type=Path, required=True)
    parser.add_argument("--journal-level", default="audit")
    parser.add_argument("--warmups", type=int, default=3)
    parser.add_argument("--samples", type=int, default=60)
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()
    if args.warmups < 0 or not (MIN_ALTERNATIONS <= args.samples <= 1000):
        parser.error(f"--samples must be between {MIN_ALTERNATIONS} (>=5 alternations) and 1000")
    return args


def probe_replay_subcommand(binary: Path, environment: dict[str, str]) -> tuple[bool, str]:
    """True when `sema debug replay` exists. The pre-landing binary answers
    `sema debug replay` with `usage: sema debug serve <run-dir|project-dir>
    [--latest] [--port N]` (exit 2) and never says "replay"; a landed verb
    either runs (exit 0) or mentions replay in its usage/argument errors."""
    probe = lanelib.run_measured(
        [str(binary), "debug", "replay"], environment, check=False, timeout_s=30
    )
    text = (probe.stderr + probe.stdout).lower()
    landed = probe.returncode == 0 or "replay" in text
    return landed, text.strip()


def main() -> int:
    args = parse_args()
    binary = lanelib.require_binary(args.sema)
    workload = args.workload.resolve()
    environment = lanelib.controlled_environment()
    protocol = lanelib.protocol_config(
        "replay_verification",
        lanelib.PAIRED_RATIO_PROTOCOL,
        "tree-walker+replay-verifier",
        args.warmups,
        args.samples,
        {
            "artifact_validation": "every measured fresh/replay pair",
            "interleaving": "run/replay flipped every sample",
            "journal_level": args.journal_level,
            "replay_command": "sema debug replay <project> --against <run-dir>",
        },
    )

    landed, probe_output = probe_replay_subcommand(binary, environment)
    if not landed:
        result = lanelib.lane_result(
            "replay_verification",
            binary,
            args.rustc,
            args.cargo,
            [workload / "src/main.sema", workload / "sema.toml"],
            {
                "status": "blocked",
                "reason": (
                    "sema debug replay <project> --against <run-dir> has not "
                    "landed in the benchmarked binary; the DbgSource lane owns "
                    "it this wave. Nothing was measured or faked."
                ),
                "probe": {
                    "command": "sema debug replay",
                    "output": probe_output[:2000],
                },
                "protocol_config": protocol,
                "warmups": args.warmups,
                "samples": args.samples,
                "gate_passed": True,
            },
        )
        print("lane      : replay_verification")
        print("status    : BLOCKED (subcommand not landed; recorded honestly)")
        if args.json_out:
            lanelib.write_json(args.json_out, result)
        return 0

    with tempfile.TemporaryDirectory(prefix="sema-lane-replay-") as temporary:
        root = Path(temporary)
        project = lanelib.prepare_project(root, workload, "program", args.journal_level)
        before = lanelib.run_dirs(project)
        lanelib.run_measured([str(binary), "run", str(project)], environment)
        golden_run = lanelib.new_run_dir(project, before)
        golden_artifact = lanelib.artifact_identity(golden_run)

        def run_fresh():
            run_before = lanelib.run_dirs(project)
            reaped = lanelib.run_measured([str(binary), "run", str(project)], environment)
            run_dir = lanelib.new_run_dir(project, run_before)
            return reaped, lanelib.artifact_identity(run_dir)

        def run_replay():
            return lanelib.run_measured(
                [
                    str(binary),
                    "debug",
                    "replay",
                    str(project),
                    "--against",
                    str(golden_run),
                ],
                environment,
            )

        for index in range(args.warmups):
            run_fresh()
            run_replay()

        run_samples = lanelib.SampleSet()
        replay_samples = lanelib.SampleSet()
        run_stdout: set[str] = set()
        replay_stdout: set[str] = set()
        artifact_pairs: list[dict[str, object]] = []
        for index in range(args.samples):
            order = (
                ("run", "replay")
                if lanelib.alternation_order(index)
                else (
                    "replay",
                    "run",
                )
            )
            pair: dict[str, object] = {"index": index}
            pair_stdout: dict[str, str] = {}
            for arm in order:
                if arm == "run":
                    reaped, artifact = run_fresh()
                    run_samples.add(reaped)
                    pair_stdout["run"] = lanelib.digest_text(reaped.stdout)
                    run_stdout.add(pair_stdout["run"])
                    pair["fresh"] = artifact
                else:
                    reaped = run_replay()
                    replay_samples.add(reaped)
                    pair_stdout["replay"] = lanelib.digest_text(reaped.stdout)
                    replay_stdout.add(pair_stdout["replay"])
            if pair_stdout["run"] != pair_stdout["replay"]:
                raise LaneError(f"pair {index} fresh/replay stdout digests differ")
            if pair["fresh"]["kind_sequence_sha256"] != golden_artifact["kind_sequence_sha256"]:
                raise LaneError(f"pair {index} fresh journal differs from golden")
            pair["replay_stdout_sha256"] = pair_stdout["replay"]
            artifact_pairs.append(pair)

    if len(run_stdout) != 1 or len(replay_stdout) != 1:
        raise LaneError(f"replay output was not stable: {sorted(replay_stdout)}")

    run_summary = run_samples.summary()
    replay_summary = replay_samples.summary()
    lane_overhead = lanelib.overhead(run_summary, replay_summary)
    lane_overhead.update(
        paired_wall_metrics(
            run_summary["wall"]["samples_ms"],
            replay_summary["wall"]["samples_ms"],
        )
    )
    result = lanelib.lane_result(
        "replay_verification",
        binary,
        args.rustc,
        args.cargo,
        [workload / "src/main.sema", workload / "sema.toml"],
        {
            "status": "ok",
            "workload": {"path": str(workload / "src/main.sema")},
            "protocol": {
                "interleaved": True,
                "alternations": args.samples,
                "order": "run/replay flipped every sample",
            },
            "protocol_config": protocol,
            "warmups": args.warmups,
            "samples": args.samples,
            "journal_level": args.journal_level,
            "measurements": {
                "fresh_run": run_summary,
                "replay_verify": replay_summary,
            },
            "overhead": lane_overhead,
            "identity_checks": {
                "replay_stdout_digest": next(iter(replay_stdout)),
                "replay_stdout_stable": True,
                "fresh_stdout_digest": next(iter(run_stdout)),
                "fresh_replay_stdout_match": run_stdout == replay_stdout,
                "golden_artifact": golden_artifact,
                "artifact_pairs": artifact_pairs,
                "artifact_pairs_sha256": lanelib.digest_json(artifact_pairs),
                "artifact_pairs_validated": len(artifact_pairs),
            },
            "gate_passed": True,
        },
    )
    print("lane      : replay_verification")
    for label, summary in (("fresh_run", run_summary), ("replay", replay_summary)):
        wall = summary["wall"]
        print(f"{label:11}: median={wall['median_ms']:9.3f} ms  p95={wall['p95_ms']:9.3f} ms")
    print(
        f"replay/run: {lane_overhead['median_ratio']:.3f}x median "
        f"({lane_overhead['median_overhead_pct']:+.2f}%)"
    )
    if args.json_out:
        lanelib.write_json(args.json_out, result)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except LaneError as error:
        print(f"lane failed: {error}", file=sys.stderr)
        raise SystemExit(1)
    except KeyboardInterrupt:
        raise SystemExit(130) from None
