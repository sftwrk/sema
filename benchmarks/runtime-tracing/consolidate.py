#!/usr/bin/env python3
"""Consolidate lane JSONs into one report and grade the contract gates.

Contract gates and preserved historical ceilings are immutable inputs. The
candidate run can never create, loosen, or rewrite its own budgets.
"""

import argparse
import json
import math
import time
from pathlib import Path

import lanelib

BLOCKING = ("FAIL", "NOT_COMPARABLE", "NOT_MEASURABLE")
BUDGET_SCHEMA = "sema.runtime-tracing-budgets/v2"
LEGACY_BUDGET_SHA256 = "e7c5ce7414c94673e926603a16ed3020d96093ef019e54d6bc9675a8adce2f53"
FIXED_GATE_SPEC_SHA256 = "f6c7faefba942046f8ca5bab9984a159253bc06764e5e8390af8ed03d54868b7"
REVIEWED_MEASUREMENT_HARNESS_SHA256 = (
    "6f0edfd67e3ecc99d278b2a4020dd4127431144007e7dae28a9995428bbd9fb6"
)
PRESERVED_BUDGET_MAXIMA = {
    ("dap_attached", "median_overhead_pct"): 1.0,
    ("dap_attached", "p95_overhead_pct"): 1.7,
    ("debug_web_serving", "median_overhead_pct"): 6.2,
    ("debug_web_serving", "p95_overhead_pct"): 1.8,
    ("event_dense_audit", "median_overhead_pct"): 97.2,
    ("event_dense_audit", "p95_overhead_pct"): 102.3,
    ("event_dense_standard", "median_overhead_pct"): 105.0,
    ("event_dense_standard", "p95_overhead_pct"): 91.7,
    ("kernel_dominant_audit", "median_overhead_pct"): 2.9,
    ("kernel_dominant_audit", "p95_overhead_pct"): 9.3,
    ("model_seam_audit", "median_overhead_pct"): 10.0,
    ("model_seam_audit", "p95_overhead_pct"): 13.3,
    ("replay_verification", "median_overhead_pct"): 114.8,
    ("replay_verification", "p95_overhead_pct"): 83.1,
}
CANONICAL_BUDGET_BINDINGS = {
    "dap_attached": (
        lanelib.MARGINAL_QUANTILE_PROTOCOL,
        "6f57a07b2773c81b622ba968bd52eb79efedd3b6b86436040d4420a32ad6933c",
        "41e4c33712b7a6ee2e04ef1c66bae50be9b41702fb14ee310495afd1cb9533a1",
    ),
    "debug_web_serving": (
        lanelib.MARGINAL_QUANTILE_PROTOCOL,
        "18351c0cb0e1e17dd39b1db7282195b7caefd51f5b2e9f5042500ceb31020aa3",
        "25852a0ade464532b1b2ac19f143616ba9157788ea7cb2d88a7e152fecdae744",
    ),
    "event_dense_audit": (
        lanelib.MARGINAL_QUANTILE_PROTOCOL,
        "6cba5099cdc4bee2530fa8e8490b2cf8d00f0e6acbf2c7d20c3cc5867a8503e4",
        "25852a0ade464532b1b2ac19f143616ba9157788ea7cb2d88a7e152fecdae744",
    ),
    "event_dense_standard": (
        lanelib.MARGINAL_QUANTILE_PROTOCOL,
        "c1699012aa2d88a1d8f8ab8ad67e25daf5a0c53875bb448fba2ad49bb144640e",
        "25852a0ade464532b1b2ac19f143616ba9157788ea7cb2d88a7e152fecdae744",
    ),
    "kernel_dominant_audit": (
        lanelib.PAIRED_RATIO_PROTOCOL,
        "26cd0b33b676c05888f438f8f543bf00b1a3d72fb28f034ed675559360504a6e",
        "ba9193d7a0a6029ff1dd1adc37c341ae476a40ccd5b9bb7ba47aa1557e394236",
    ),
    "model_seam_audit": (
        lanelib.PAIRED_RATIO_PROTOCOL,
        "20de180d5904fdc71c818977499cad8a246a6e450add4d439774c3a9fc31e7f2",
        "b1deb5ec8f4ed1fb9c223051a8f4ce01764a3eda53dff82cee093437d3cbe669",
    ),
    "replay_verification": (
        lanelib.MARGINAL_QUANTILE_PROTOCOL,
        "fc808c4c83f97671f3b4aba49d2e23d7a3cc829cfdb4016581e0a8fe0c6f2e80",
        "41e4c33712b7a6ee2e04ef1c66bae50be9b41702fb14ee310495afd1cb9533a1",
    ),
}


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results-dir", type=Path, required=True)
    parser.add_argument("--gates", type=Path, required=True)
    parser.add_argument("--budgets", type=Path, required=True)
    parser.add_argument("--out-json", type=Path, required=True)
    parser.add_argument("--out-md", type=Path, required=True)
    return parser.parse_args()


def load_lanes(results_dir: Path) -> dict[str, dict]:
    lanes, _ = load_lane_records(results_dir)
    return lanes


def load_lane_records(results_dir: Path) -> tuple[dict[str, dict], list[str]]:
    lanes: dict[str, dict] = {}
    errors = []
    for path in sorted(results_dir.glob("lane-*.json")):
        try:
            record = json.loads(path.read_text())
        except (OSError, json.JSONDecodeError) as error:
            errors.append(f"{path.name}: invalid JSON ({error})")
            continue
        name = record.get("lane")
        if not isinstance(name, str) or not name:
            errors.append(f"{path.name}: missing lane name")
            continue
        if name in lanes:
            errors.append(f"{path.name}: duplicate lane name {name}")
            continue
        lanes[name] = record
    return lanes, errors


def load_gate_spec(path: Path) -> tuple[dict, list[str], str | None]:
    try:
        raw = path.read_bytes()
        gate_spec = json.loads(raw)
    except OSError as error:
        return {}, [f"fixed gate file unavailable ({error})"], None
    except json.JSONDecodeError as error:
        return {}, [f"fixed gate file is invalid JSON ({error})"], lanelib.digest_file(path)
    digest = lanelib.digest_file(path)
    issues = []
    if digest != FIXED_GATE_SPEC_SHA256:
        issues.append("fixed gate policy digest mismatch")
    if not isinstance(gate_spec, dict):
        issues.append("fixed gate document must be an object")
        return {}, issues, digest
    if gate_spec.get("schema") != "sema.runtime-tracing-gates/v2":
        issues.append("fixed gate schema mismatch")
    if not isinstance(gate_spec.get("required_lanes"), list):
        issues.append("fixed required-lane manifest is missing")
    if not isinstance(gate_spec.get("gates"), list):
        issues.append("fixed gate rules are missing")
    return gate_spec, issues, digest


PAIR_ARMS = {
    "event_dense_audit": ("off", "trace"),
    "event_dense_standard": ("off", "trace"),
    "kernel_dominant_audit": ("off", "trace"),
    "kernel_standard_release": ("off", "trace"),
    "model_seam_audit": ("off", "trace"),
    "dap_attached": ("direct", "attached"),
    "debug_web_serving": ("quiet", "serving"),
    "replay_verification": ("fresh",),
    "nojournal_binary_baseline": ("baseline", "nojournal"),
}

ARM_LABELS = {
    "event_dense_audit": ("journal_off", "trace"),
    "event_dense_standard": ("journal_off", "trace"),
    "kernel_dominant_audit": ("journal_off", "trace"),
    "kernel_standard_release": ("journal_off", "trace"),
    "model_seam_audit": ("journal_off", "trace"),
    "dap_attached": ("direct_run", "dap_attached"),
    "debug_web_serving": ("fresh_run_quiet", "fresh_run_while_serving"),
    "replay_verification": ("fresh_run", "replay_verify"),
    "nojournal_binary_baseline": ("baseline_binary", "nojournal_binary"),
}

BINARY_PAIR_FIELDS = {
    "binary",
    "binary_file",
    "binary_sha256",
    "build_profile",
    "cargo",
    "cargo_features",
    "rustc",
    "sema_version",
}


def finite_number(value, *, positive: bool = False) -> bool:
    return (
        not isinstance(value, bool)
        and isinstance(value, (int, float))
        and math.isfinite(value)
        and (value > 0 if positive else True)
    )


def numbers_match(left, right) -> bool:
    return (
        finite_number(left)
        and finite_number(right)
        and math.isclose(left, right, rel_tol=1e-12, abs_tol=1e-9)
    )


def timing_evidence_issues(name: str, record: dict) -> list[str]:
    issues = []
    samples = record.get("samples")
    arms = ARM_LABELS.get(name)
    measurements = record.get("measurements")
    overhead = record.get("overhead")
    if not isinstance(samples, int) or samples < 1 or arms is None:
        return ["timing evidence has no valid sample/arm manifest"]
    if not isinstance(measurements, dict):
        return ["raw timing measurements are missing"]
    if not isinstance(overhead, dict):
        return ["claimed overhead metrics are missing"]
    raw = {}
    summaries = {}
    for arm in arms:
        summary = measurements.get(arm)
        wall = summary.get("wall") if isinstance(summary, dict) else None
        values = wall.get("samples_ms") if isinstance(wall, dict) else None
        if not isinstance(values, list) or len(values) != samples:
            issues.append(f"{arm} raw timing sample count mismatch")
            continue
        if not all(finite_number(value, positive=True) for value in values):
            issues.append(f"{arm} raw timings must be finite and positive")
            continue
        expected = lanelib.distribution(values)
        for metric in ("median_ms", "p95_ms", "min_ms", "max_ms"):
            if not numbers_match(wall.get(metric), expected[metric]):
                issues.append(f"{arm} {metric} does not match raw timings")
        raw[arm] = values
        summaries[arm] = expected
    if len(raw) != 2:
        return issues
    metric_protocol = overhead.get("protocol")
    left, right = arms
    if metric_protocol == lanelib.MARGINAL_QUANTILE_PROTOCOL:
        median_ratio = summaries[right]["median_ms"] / summaries[left]["median_ms"]
        p95_ratio = summaries[right]["p95_ms"] / summaries[left]["p95_ms"]
    elif metric_protocol == lanelib.PAIRED_RATIO_PROTOCOL:
        paired = [
            (right_ms / left_ms - 1.0) * 100.0
            for left_ms, right_ms in zip(raw[left], raw[right], strict=True)
        ]
        paired_deltas = [
            right_ms - left_ms for left_ms, right_ms in zip(raw[left], raw[right], strict=True)
        ]
        claimed = overhead.get("paired_samples_pct")
        if (
            not isinstance(claimed, list)
            or len(claimed) != samples
            or any(
                not numbers_match(actual, expected)
                for actual, expected in zip(claimed or [], paired, strict=True)
            )
        ):
            issues.append("paired overhead samples do not match raw timing pairs")
        claimed_deltas = overhead.get("paired_samples_delta_ms")
        if (
            not isinstance(claimed_deltas, list)
            or len(claimed_deltas) != samples
            or any(
                not numbers_match(actual, expected)
                for actual, expected in zip(claimed_deltas or [], paired_deltas, strict=True)
            )
        ):
            issues.append("paired wall-delta samples do not match raw timing pairs")
        paired_summary = lanelib.distribution(paired)
        paired_delta_summary = lanelib.distribution(paired_deltas)
        median_ratio = 1.0 + paired_summary["median_ms"] / 100.0
        p95_ratio = 1.0 + paired_summary["p95_ms"] / 100.0
    else:
        return [*issues, "unknown metric protocol for raw timing verification"]
    expected_metrics = {
        "median_ratio": median_ratio,
        "median_overhead_pct": (median_ratio - 1.0) * 100.0,
        "p95_ratio": p95_ratio,
        "p95_overhead_pct": (p95_ratio - 1.0) * 100.0,
    }
    if metric_protocol == lanelib.PAIRED_RATIO_PROTOCOL:
        expected_metrics.update(
            {
                "median_signed_delta_ms": paired_delta_summary["median_ms"],
                "p95_signed_delta_ms": paired_delta_summary["p95_ms"],
            }
        )
    for metric, expected in expected_metrics.items():
        if not numbers_match(overhead.get(metric), expected):
            issues.append(f"claimed {metric} does not match raw timings")
    return issues


def host_health_issues(record: dict) -> list[str]:
    host = record.get("host_health")
    if not isinstance(host, dict):
        return ["host-health snapshot is missing"]
    issues = []
    cpus = host.get("logical_cpus")
    if isinstance(cpus, bool) or not isinstance(cpus, int) or cpus < 1:
        issues.append("host-health logical CPU count is invalid")
    for key in (
        "recorded_at_epoch_s",
        "load_average_1m",
        "load_average_5m",
        "load_average_15m",
        "load_per_logical_cpu_1m",
    ):
        if not finite_number(host.get(key)) or host[key] < 0:
            issues.append(f"host-health {key} is invalid")
    if not issues and not numbers_match(
        host["load_per_logical_cpu_1m"], host["load_average_1m"] / cpus
    ):
        issues.append("host-health per-CPU load is inconsistent")
    return issues


def protocol_fingerprint(record: dict) -> str | None:
    protocol = record.get("protocol_config")
    if not isinstance(protocol, dict):
        return None
    document = {key: value for key, value in protocol.items() if key != "fingerprint_sha256"}
    return lanelib.digest_json(document)


def binary_pair_issues(record: dict) -> list[str]:
    pair = record.get("binary_pair")
    if not isinstance(pair, dict) or set(pair) != {"baseline", "nojournal"}:
        return ["binary-pair arm manifest must be exactly baseline and nojournal"]
    issues = []
    for arm in ("baseline", "nojournal"):
        identity = pair.get(arm)
        if not isinstance(identity, dict) or set(identity) != BINARY_PAIR_FIELDS:
            issues.append(f"{arm} binary identity field manifest mismatch")
        elif not all(isinstance(value, str) and value for value in identity.values()):
            issues.append(f"{arm} binary identity values must be non-empty strings")
    if issues:
        return issues
    baseline, nojournal = pair["baseline"], pair["nojournal"]
    if baseline["binary_sha256"] != record.get("toolchain", {}).get("binary_sha256"):
        issues.append("baseline binary identity differs from lane toolchain")
    if baseline["binary_sha256"] == nojournal["binary_sha256"]:
        issues.append("default and no-journal binary SHA-256 values must differ")
    for key in ("build_profile", "cargo", "rustc", "sema_version"):
        if baseline[key] != nojournal[key]:
            issues.append(f"binary-pair {key} identity differs")
    if baseline["build_profile"] != "release":
        issues.append("binary pair is not a release build")
    if baseline["cargo_features"] != "default":
        issues.append("baseline binary feature identity is not default")
    if nojournal["cargo_features"] != "sema-runtime/no-journal":
        issues.append("no-journal binary feature identity is invalid")
    checks = record.get("identity_checks", {})
    stdout = checks.get("stdout_digests") if isinstance(checks, dict) else None
    samples = record.get("samples")
    if not isinstance(stdout, dict) or set(stdout) != {"baseline", "nojournal"}:
        issues.append("stdout-digest arm manifest must be exactly baseline and nojournal")
    elif any(not isinstance(stdout[arm], list) or len(stdout[arm]) != samples for arm in stdout):
        issues.append("stdout-digest evidence does not cover every measured pair")
    elif any(
        not isinstance(digest, str) or not digest
        for digests in stdout.values()
        for digest in digests
    ):
        issues.append("stdout-digest evidence contains an invalid digest")
    elif stdout["baseline"] != stdout["nojournal"] or len(set(stdout["baseline"])) != 1:
        issues.append("binary-pair stdout identity differs or is nondeterministic")
    elif checks.get("stdout_digests_sha256") != lanelib.digest_json(stdout):
        issues.append("stdout-digest evidence fingerprint mismatch")
    return issues


def lane_evidence_issues(name: str, record: dict) -> list[str]:
    issues = []
    if record.get("schema") != lanelib.LANE_SCHEMA:
        issues.append(f"lane schema must be {lanelib.LANE_SCHEMA}")
    if record.get("evidence_generation") != "post-repair/v2":
        issues.append("evidence generation is not post-repair/v2")
    issues.extend(host_health_issues(record))
    source = record.get("source")
    content_identity = source.get("content_identity") if isinstance(source, dict) else None
    if not isinstance(content_identity, dict) or not content_identity.get("complete"):
        issues.append("source content identity is missing or incomplete")
    harness = record.get("measurement_harness")
    if not isinstance(harness, dict) or not harness.get("complete"):
        issues.append("measurement harness identity is missing or incomplete")
    else:
        document = {"files": harness.get("files"), "complete": harness.get("complete")}
        fingerprint = harness.get("fingerprint_sha256")
        if fingerprint != lanelib.digest_json(document):
            issues.append("measurement harness fingerprint mismatch")
        if fingerprint != REVIEWED_MEASUREMENT_HARNESS_SHA256:
            issues.append("measurement harness is not the reviewed release harness")
    snapshot = record.get("evidence_snapshot")
    if not isinstance(snapshot, dict):
        issues.append("pre-execution evidence snapshot is missing")
    else:
        if snapshot.get("schema") != lanelib.EVIDENCE_SNAPSHOT_SCHEMA:
            issues.append("pre-execution evidence snapshot schema mismatch")
        if snapshot.get("phase") != "pre-execution":
            issues.append("benchmark evidence was not frozen before execution")
        if snapshot.get("source_identity_sha256") != (
            source.get("identity_sha256") if isinstance(source, dict) else None
        ):
            issues.append("frozen source identity differs from lane source evidence")
        if snapshot.get("measurement_harness_sha256") != (
            harness.get("fingerprint_sha256") if isinstance(harness, dict) else None
        ):
            issues.append("frozen harness identity differs from lane harness evidence")
        frozen_binaries = snapshot.get("binary_sha256")
        frozen_guards = snapshot.get("binary_guards")
        execution = snapshot.get("execution_snapshot")
        toolchain = record.get("toolchain")
        if not isinstance(frozen_binaries, dict) or not frozen_binaries:
            issues.append("frozen binary identities are missing")
        if not isinstance(frozen_guards, dict) or set(frozen_guards) != set(frozen_binaries or {}):
            issues.append("frozen binary guards are missing")
        if not isinstance(execution, dict) or set(execution) != {
            "identity_sha256",
            "harness_root",
            "manifest_path",
            "source_root",
        }:
            issues.append("execution snapshot binding is missing")
        if (
            not isinstance(toolchain, dict)
            or not isinstance(frozen_binaries, dict)
            or frozen_binaries.get(toolchain.get("binary")) != toolchain.get("binary_sha256")
        ):
            issues.append("frozen primary binary differs from toolchain evidence")
        pair = record.get("binary_pair")
        if isinstance(frozen_binaries, dict) and isinstance(pair, dict):
            for identity in pair.values():
                if not isinstance(identity, dict) or frozen_binaries.get(
                    identity.get("binary")
                ) != identity.get("binary_sha256"):
                    issues.append("frozen binary pair differs from lane evidence")
                    break
    protocol = record.get("protocol_config")
    if not isinstance(protocol, dict):
        issues.append("canonical protocol_config is missing")
    else:
        if protocol.get("schema") != lanelib.PROTOCOL_CONFIG_SCHEMA:
            issues.append("protocol-config schema mismatch")
        if protocol.get("lane") != name:
            issues.append("protocol-config lane mismatch")
        if protocol.get("fingerprint_sha256") != protocol_fingerprint(record):
            issues.append("protocol-config fingerprint mismatch")
        if protocol.get("samples") != record.get("samples"):
            issues.append("protocol-config sample count mismatch")
        if protocol.get("warmups") != record.get("warmups"):
            issues.append("protocol-config warmup count mismatch")
        overhead = record.get("overhead")
        if isinstance(overhead, dict) and (
            overhead.get("protocol") != protocol.get("metric_protocol")
        ):
            issues.append("overhead metric protocol mismatch")
    workload = record.get("workload_files")
    if not isinstance(workload, dict) or not workload:
        issues.append("workload fingerprints are missing")
    elif record.get("workload_fingerprint_sha256") != lanelib.digest_json(workload):
        issues.append("workload fingerprint mismatch")
    if record.get("status") == "blocked":
        issues.append("required lane is blocked")
        return issues
    if name == "nojournal_binary_baseline":
        issues.extend(binary_pair_issues(record))
    samples = record.get("samples")
    checks = record.get("identity_checks")
    pairs = checks.get("artifact_pairs") if isinstance(checks, dict) else None
    if not isinstance(samples, int) or samples < 1:
        issues.append("positive sample count is missing")
        return issues
    if not isinstance(pairs, list):
        issues.append("per-pair artifact evidence is missing")
        return issues
    if len(pairs) != samples or checks.get("artifact_pairs_validated") != samples:
        issues.append("artifact evidence does not cover every measured pair")
    if checks.get("artifact_pairs_sha256") != lanelib.digest_json(pairs):
        issues.append("artifact-pair evidence fingerprint mismatch")
    if [pair.get("index") for pair in pairs] != list(range(samples)):
        issues.append("artifact-pair indices are incomplete or reordered")
    arms = PAIR_ARMS.get(name)
    if arms is None:
        issues.append("lane has no artifact-arm manifest")
        return issues
    for pair in pairs:
        for arm in arms:
            artifact = pair.get(arm)
            required = (
                "events",
                "bytes",
                "kind_sequence_sha256",
                "kind_counts",
                "effect_op_counts",
            )
            if not isinstance(artifact, dict) or any(key not in artifact for key in required):
                issues.append(f"pair {pair.get('index')} arm {arm} artifact is incomplete")
                break
    for arm in arms:
        identities = {
            lanelib.artifact_semantic_identity(pair[arm])
            for pair in pairs
            if isinstance(pair.get(arm), dict)
        }
        if len(identities) != 1:
            issues.append(f"{arm} event/op identity changes across measured pairs")
    config = protocol.get("config", {}) if isinstance(protocol, dict) else {}
    if arms == ("off", "trace") and isinstance(pairs, list):
        minimum = config.get("minimum_trace_events")
        required_op = config.get("required_effect_op")
        required_count = config.get("required_effect_count")
        for pair in pairs:
            off, trace = pair.get("off", {}), pair.get("trace", {})
            if off.get("events") != 0:
                issues.append(f"pair {pair.get('index')} journal-off emitted events")
            if not isinstance(minimum, int) or trace.get("events", -1) < minimum:
                issues.append(f"pair {pair.get('index')} trace event minimum failed")
            if required_op is not None and (
                trace.get("effect_op_counts", {}).get(required_op, 0) != required_count
            ):
                issues.append(f"pair {pair.get('index')} required effect count failed")
    elif arms in (("direct", "attached"), ("quiet", "serving")):
        for pair in pairs:
            left, right = (pair.get(arm, {}) for arm in arms)
            if (
                left.get("events") != right.get("events")
                or left.get("kind_sequence_sha256") != right.get("kind_sequence_sha256")
                or left.get("effect_op_counts") != right.get("effect_op_counts")
            ):
                issues.append(f"pair {pair.get('index')} arm artifact identities differ")
    elif arms == ("fresh",):
        golden = checks.get("golden_artifact", {}) if isinstance(checks, dict) else {}
        for pair in pairs:
            fresh = pair.get("fresh", {})
            if (
                fresh.get("events") != golden.get("events")
                or fresh.get("kind_sequence_sha256") != golden.get("kind_sequence_sha256")
                or fresh.get("effect_op_counts") != golden.get("effect_op_counts")
            ):
                issues.append(f"pair {pair.get('index')} fresh artifact differs from golden")
    elif arms == ("baseline", "nojournal"):
        for pair in pairs:
            if set(pair) != {"index", "baseline", "nojournal"}:
                issues.append(f"pair {pair.get('index')} binary artifact arm manifest mismatch")
            baseline = pair.get("baseline", {})
            nojournal = pair.get("nojournal", {})
            if any(
                artifact.get("events") != 0 or artifact.get("bytes") != 0
                for artifact in (baseline, nojournal)
            ):
                issues.append(f"pair {pair.get('index')} journal-disabled binary emitted evidence")
            if lanelib.artifact_semantic_identity(baseline) != lanelib.artifact_semantic_identity(
                nojournal
            ):
                issues.append(f"pair {pair.get('index')} binary artifact identities differ")
    issues.extend(timing_evidence_issues(name, record))
    return list(dict.fromkeys(issues))


def evaluate_manifest(
    required: list[str],
    lanes: dict[str, dict],
    load_errors: list[str],
) -> dict[str, object]:
    required_set = set(required)
    present_set = set(lanes)
    missing = sorted(required_set - present_set)
    unexpected = sorted(present_set - required_set)
    lane_issues = {
        name: lane_evidence_issues(name, lanes[name]) for name in sorted(required_set & present_set)
    }
    lane_issues = {name: issues for name, issues in lane_issues.items() if issues}
    passed = not load_errors and not missing and not unexpected and not lane_issues
    return {
        "required": required,
        "present": sorted(present_set),
        "missing": missing,
        "unexpected": unexpected,
        "load_errors": load_errors,
        "lane_issues": lane_issues,
        "status": "PASS" if passed else "FAIL",
    }


def lane_binary_hashes(lanes: dict[str, dict]) -> dict[str, str | None]:
    return {
        name: record.get("toolchain", {}).get("binary_sha256")
        for name, record in sorted(lanes.items())
    }


def current_binary_issues(lanes: dict[str, dict]) -> list[str]:
    """Re-hash every recorded executable at consolidation time."""
    issues = []
    for lane, record in sorted(lanes.items()):
        snapshot = record.get("evidence_snapshot", {})
        frozen_guards = snapshot.get("binary_guards", {})
        identities = [record.get("toolchain")]
        pair = record.get("binary_pair")
        if isinstance(pair, dict):
            identities.extend(pair.values())
        seen = set()
        for identity in identities:
            if not isinstance(identity, dict):
                issues.append(f"{lane}: recorded binary identity is missing")
                continue
            path = identity.get("binary")
            expected = identity.get("binary_sha256")
            if not isinstance(path, str) or not isinstance(expected, str):
                issues.append(f"{lane}: recorded binary path or digest is missing")
                continue
            if path in seen:
                continue
            seen.add(path)
            binary = Path(path)
            if not binary.is_file():
                issues.append(f"{lane}: recorded binary is unavailable at consolidation")
            elif lanelib.digest_file(binary) != expected:
                issues.append(f"{lane}: recorded binary changed before consolidation")
            elif frozen_guards.get(path) != lanelib.file_guard(binary):
                issues.append(f"{lane}: recorded binary guard changed before consolidation")
    return issues


def current_execution_snapshot_issues(
    lanes: dict[str, dict], current: dict[str, object]
) -> list[str]:
    expected = {
        "identity_sha256": current.get("identity_sha256"),
        "harness_root": current.get("harness_root"),
        "manifest_path": str(lanelib.HARNESS_ROOT / "snapshot.json"),
        "source_root": current.get("source_root"),
    }
    return [
        f"{lane}: execution snapshot changed before consolidation"
        for lane, record in sorted(lanes.items())
        if record.get("evidence_snapshot", {}).get("execution_snapshot") != expected
    ]


def binary_identity_consistent(hashes: dict[str, str | None]) -> bool:
    return bool(hashes) and all(hashes.values()) and len(set(hashes.values())) == 1


def identity_component(record: dict, component: str):
    value = record.get(component)
    if component == "source" and isinstance(value, dict):
        identity_sha = value.get("identity_sha256")
        return (
            {"revision": value.get("revision"), "identity_sha256": identity_sha}
            if identity_sha
            else None
        )
    return value if isinstance(value, dict) and value else None


def suite_identity(
    lanes: dict[str, dict], current_source: dict[str, object] | None = None
) -> dict[str, object]:
    components = {}
    per_lane = {}
    for name, record in sorted(lanes.items()):
        per_lane[name] = {}
        for component in ("machine", "toolchain", "source"):
            value = identity_component(record, component)
            digest = lanelib.digest_json(value) if value is not None else None
            per_lane[name][component] = {"sha256": digest, "value": value}
    for component in ("machine", "toolchain", "source"):
        digests = {name: values[component]["sha256"] for name, values in per_lane.items()}
        if component == "source" and current_source is not None:
            current = identity_component({"source": current_source}, "source")
            digest = lanelib.digest_json(current) if current is not None else None
            digests["__consolidation__"] = digest
        components[component] = {
            "consistent": bool(digests)
            and all(digests.values())
            and len(set(digests.values())) == 1,
            "lane_sha256": digests,
        }
    return {
        "consistent": bool(components)
        and all(value["consistent"] for value in components.values()),
        "components": components,
        "per_lane": per_lane,
    }


def lane_metric(record: dict, metric: str):
    if metric in record.get("overhead", {}):
        return record["overhead"][metric]
    return record.get(metric)


def arm_rows(name: str, record: dict):
    measurements = record.get("measurements", {})
    a_label, b_label = ARM_LABELS.get(name, (None, None))
    a = measurements.get(a_label) if a_label else None
    b = measurements.get(b_label) if b_label else None
    return a_label, a, b_label, b


def wall(summary) -> tuple[float, float]:
    w = summary["wall"]
    return w["median_ms"], w["p95_ms"]


def rss_mb(summary) -> float:
    return summary["peak_rss"]["median_bytes"] / 1e6


def threshold_status(gate: dict, measured) -> str:
    if measured is None:
        return "FAIL"
    comparison = gate.get("comparison", "lte")
    if comparison == "lt":
        return "PASS" if measured < gate["max"] else "FAIL"
    if comparison == "lte":
        return "PASS" if measured <= gate["max"] else "FAIL"
    return "FAIL"


def gate_binding_issues(gate: dict, lane: dict) -> list[str]:
    binding = gate.get("binding")
    if not isinstance(binding, dict):
        return ["fixed gate binding is missing"]
    protocol = lane.get("protocol_config", {})
    config = protocol.get("config", {}) if isinstance(protocol, dict) else {}
    checks = {
        "lane_schema": lane.get("schema"),
        "protocol_schema": protocol.get("schema"),
        "protocol_config_sha256": protocol.get("fingerprint_sha256"),
        "workload_fingerprint_sha256": lane.get("workload_fingerprint_sha256"),
        "samples": lane.get("samples"),
        "warmups": lane.get("warmups"),
        "trace_level": lane.get("trace_level")
        or lane.get("journal_level")
        or config.get("trace_level"),
        "metric_protocol": lane.get("overhead", {}).get("protocol"),
        "runtime_engine": protocol.get("runtime_engine"),
        "artifact_validation": config.get("artifact_validation"),
        "minimum_trace_events": config.get("minimum_trace_events"),
        "required_effect_op": config.get("required_effect_op"),
        "required_effect_count": config.get("required_effect_count"),
    }
    required_keys = set(checks)
    missing = sorted(required_keys - set(binding))
    unknown = sorted(set(binding) - required_keys)
    issues = [
        f"{key} binding mismatch"
        for key, expected in binding.items()
        if key in checks and checks[key] != expected
    ]
    if missing:
        issues.append(f"binding keys missing: {', '.join(missing)}")
    if unknown:
        issues.append(f"binding keys unknown: {', '.join(unknown)}")
    if lane_evidence_issues(gate["lane"], lane):
        issues.append("lane evidence contract failed")
    return issues


def evaluate_gates(gate_spec: dict, lanes: dict[str, dict]) -> list[dict]:
    verdicts = []
    for gate in gate_spec["gates"]:
        lane = lanes.get(gate["lane"])
        if lane is None:
            verdicts.append({**gate, "measured": None, "status": "FAIL", "reason": "lane missing"})
            continue
        measured = lane_metric(lane, gate["metric"])
        measured_status = threshold_status(gate, measured)
        issues = gate_binding_issues(gate, lane)
        status = "NOT_COMPARABLE" if issues else measured_status
        verdicts.append(
            {
                **gate,
                "measured": measured,
                "threshold_status": measured_status,
                "status": status,
                **({"reason": "; ".join(issues)} if issues else {}),
            }
        )
    return verdicts


def budget_spec_issues(budgets: dict) -> list[str]:
    issues = []
    if budgets.get("schema") != BUDGET_SCHEMA:
        issues.append(f"budget schema must be {BUDGET_SCHEMA}")
    migration = budgets.get("migration")
    if not isinstance(migration, dict):
        issues.append("budget migration provenance is missing")
    else:
        if migration.get("source_schema") != "sema.runtime-tracing-budgets/v1":
            issues.append("legacy budget source schema mismatch")
        if migration.get("source_sha256") != LEGACY_BUDGET_SHA256:
            issues.append("legacy budget source digest mismatch")
        if migration.get("policy") != (
            "preserve-numeric-maxima-without-claiming-v1-v2-baseline-comparability"
        ):
            issues.append("budget migration policy mismatch")
    sample_protocol = budgets.get("sample_protocol")
    expected_protocol = {
        "pairs": 60,
        "warmup_pairs": 3,
        "p95": "nearest-rank",
        "outliers": "retain-all",
        "ordering": "arms flip every pair",
        "retries": "no early stop or sample padding; a rerun is a new retained suite",
    }
    if sample_protocol != expected_protocol:
        issues.append("budget sample protocol mismatch")
    rules = budgets.get("rules")
    if not isinstance(rules, list):
        return [*issues, "budget rules must be a list"]
    seen = set()
    for index, rule in enumerate(rules):
        if not isinstance(rule, dict):
            issues.append(f"budget rule {index} is not an object")
            continue
        lane, metric = rule.get("lane"), rule.get("metric")
        if not isinstance(lane, str) or not isinstance(metric, str):
            issues.append(f"budget rule {index} lane/metric identity is invalid")
            continue
        key = (lane, metric)
        if key in seen:
            issues.append(f"duplicate budget rule {key[0]}:{key[1]}")
        seen.add(key)
        expected = PRESERVED_BUDGET_MAXIMA.get(key)
        if expected is None:
            issues.append(f"unexpected budget rule {key[0]}:{key[1]}")
        elif not numbers_match(rule.get("max"), expected):
            issues.append(f"preserved maximum changed for {key[0]}:{key[1]}")
        if rule.get("comparison") != "lte":
            issues.append(f"budget rule {key[0]}:{key[1]} must use lte")
        if rule.get("samples") != 60 or rule.get("warmups") != 3:
            issues.append(f"budget rule {key[0]}:{key[1]} must bind exact 60/3")
        binding = CANONICAL_BUDGET_BINDINGS.get(lane)
        if binding is None:
            issues.append(f"budget rule {key[0]}:{key[1]} has no canonical binding")
        else:
            metric_protocol, protocol_sha256, workload_sha256 = binding
            if rule.get("metric_protocol") != metric_protocol:
                issues.append(f"budget rule {key[0]}:{key[1]} metric protocol changed")
            if rule.get("protocol_config_sha256") != protocol_sha256:
                issues.append(f"budget rule {key[0]}:{key[1]} protocol binding changed")
            if rule.get("workload_fingerprint_sha256") != workload_sha256:
                issues.append(f"budget rule {key[0]}:{key[1]} workload binding changed")
        workload = rule.get("workload_files")
        if not isinstance(workload, dict) or not workload:
            issues.append(f"budget rule {key[0]}:{key[1]} workload binding is missing")
        if not finite_number(rule.get("legacy_baseline_measured")):
            issues.append(f"budget rule {key[0]}:{key[1]} legacy measurement is invalid")
    missing = sorted(set(PRESERVED_BUDGET_MAXIMA) - seen)
    issues.extend(f"missing budget rule {lane}:{metric}" for lane, metric in missing)
    expected_manifest = [f"{lane}:{metric}" for lane, metric in sorted(PRESERVED_BUDGET_MAXIMA)]
    if budgets.get("required_rules") != expected_manifest:
        issues.append("required budget-rule manifest mismatch")
    return issues


def load_budget_spec(path: Path) -> tuple[dict, list[str], str | None]:
    try:
        raw = path.read_bytes()
        budgets = json.loads(raw)
    except OSError as error:
        return {}, [f"budget file unavailable ({error})"], None
    except json.JSONDecodeError as error:
        return {}, [f"budget file is invalid JSON ({error})"], None
    if not isinstance(budgets, dict):
        return {}, ["budget document must be an object"], lanelib.digest_file(path)
    return budgets, budget_spec_issues(budgets), lanelib.digest_file(path)


def budget_compatibility(rule: dict, lane: dict) -> str | None:
    baseline_protocol = rule.get("metric_protocol")
    current_protocol = lane.get("overhead", {}).get("protocol")
    if not baseline_protocol or not current_protocol:
        return "budget or current metric protocol metadata is missing"
    if baseline_protocol != current_protocol:
        return f"metric protocol changed: budget={baseline_protocol}, current={current_protocol}"
    baseline_config = rule.get("protocol_config_sha256")
    current_config = lane.get("protocol_config", {}).get("fingerprint_sha256")
    if not baseline_config or not current_config:
        return "budget or current protocol-config fingerprint is missing"
    if baseline_config != current_config:
        return "protocol-config fingerprints differ"
    baseline_workload = rule.get("workload_files")
    current_workload = lane.get("workload_files")
    if not baseline_workload or not current_workload:
        return "budget or current workload fingerprint metadata is missing"
    if baseline_workload != current_workload:
        return "workload fingerprints differ"
    baseline_workload_digest = rule.get("workload_fingerprint_sha256")
    current_workload_digest = lane.get("workload_fingerprint_sha256")
    if not baseline_workload_digest or not current_workload_digest:
        return "budget or current workload aggregate fingerprint is missing"
    if baseline_workload_digest != current_workload_digest:
        return "workload aggregate fingerprints differ"
    baseline_samples = rule.get("samples")
    current_samples = lane.get("samples")
    if not isinstance(baseline_samples, int) or not isinstance(current_samples, int):
        return "budget or current sample-count metadata is missing"
    if current_samples != baseline_samples:
        return f"sample count differs: budget={baseline_samples}, current={current_samples}"
    budget_warmups = rule.get("warmups")
    current_warmups = lane.get("warmups")
    if not isinstance(budget_warmups, int) or not isinstance(current_warmups, int):
        return "budget or current warmup-count metadata is missing"
    if current_warmups != budget_warmups:
        return f"warmup count differs: budget={budget_warmups}, current={current_warmups}"
    evidence = lane_evidence_issues(str(rule.get("lane")), lane)
    if evidence:
        return "lane evidence contract failed"
    return None


def evaluate_budgets(budgets: dict, lanes: dict[str, dict]) -> list[dict]:
    verdicts = []
    for rule in budgets.get("rules", []):
        lane_name = rule.get("lane")
        if not isinstance(lane_name, str) or not lane_name:
            verdicts.append(
                {
                    **rule,
                    "lane": "<missing>",
                    "measured": None,
                    "status": "NOT_COMPARABLE",
                    "reason": "budget rule lane is missing or invalid",
                }
            )
            continue
        lane = lanes.get(lane_name)
        if lane is None or lane.get("status") == "blocked":
            verdicts.append(
                {
                    **rule,
                    "measured": None,
                    "status": "NOT_COMPARABLE",
                    "reason": "budget rule lane is missing or blocked",
                }
            )
            continue
        incompatibility = budget_compatibility(rule, lane)
        if incompatibility:
            verdicts.append(
                {
                    **rule,
                    "measured": lane_metric(lane, rule["metric"]),
                    "status": "NOT_COMPARABLE",
                    "reason": incompatibility,
                }
            )
            continue
        metric = rule.get("metric")
        measured = lane_metric(lane, metric) if isinstance(metric, str) else None
        status = threshold_status(rule, measured)
        verdicts.append({**rule, "measured": measured, "status": status})
    return verdicts


def fmt(value, digits=2) -> str:
    if value is None:
        return "-"
    return f"{value:+.{digits}f}" if isinstance(value, float) else str(value)


def build_markdown(consolidated: dict) -> str:
    lines = ["# Sema runtime benchmark lanes — consolidated report", ""]
    identity = consolidated["identity"]
    lines.append(f"- recorded: {consolidated['recorded_at_utc']}")
    lines.append(f"- evidence: **{consolidated['evidence_generation']}**")
    if identity["binary_consistent"]:
        lines += [
            f"- binary: `{identity['binary']}` sha256 `{identity['binary_sha256'][:16]}…`",
            f"- sema: {identity['sema_version']}; rustc: {identity['rustc']}; "
            f"cargo: {identity['cargo']}; python: {identity['python']}",
            f"- build tree: `{identity['revision']}` dirty={identity['dirty']}",
            f"- machine: {identity['machine']}",
        ]
    else:
        hashes = ", ".join(
            f"{name}={(digest or 'MISSING')[:16]}"
            for name, digest in identity["lane_binary_sha256"].items()
        )
        lines += [
            "- binary: **MIXED/UNVERIFIED** — lanes do not share one binary SHA-256",
            f"- lane binary hashes: {hashes}",
        ]
    health = consolidated["host_health"]["consolidation_snapshot"]
    lines.append(
        f"- host load snapshot: {health['load_average_1m']:.2f}/"
        f"{health['load_average_5m']:.2f}/{health['load_average_15m']:.2f} "
        f"(1m/5m/15m; {health['logical_cpus']} logical CPUs)"
    )
    component_status = ", ".join(
        f"{name}={'PASS' if value['consistent'] else 'FAIL'}"
        for name, value in identity["suite"]["components"].items()
    )
    lines.append(f"- suite identity: {component_status}")
    for component, value in identity["suite"]["components"].items():
        if not value["consistent"]:
            hashes = ", ".join(
                f"{lane}={(digest or 'MISSING')[:16]}"
                for lane, digest in value["lane_sha256"].items()
            )
            lines.append(f"- {component} per lane: {hashes}")
    binary_lane = consolidated["lane_records"].get("nojournal_binary_baseline", {})
    binary_pair = binary_lane.get("binary_pair", {})
    if set(binary_pair) == {"baseline", "nojournal"}:
        lines += ["", "## No-journal release-binary pair", ""]
        for arm in ("baseline", "nojournal"):
            pair_identity = binary_pair[arm]
            if not isinstance(pair_identity, dict):
                lines.append(f"- {arm}: **INVALID IDENTITY**")
                continue
            digest = str(pair_identity.get("binary_sha256") or "MISSING")
            lines.append(
                f"- {arm}: `{pair_identity.get('binary') or 'MISSING'}` sha256 "
                f"`{digest[:16]}…`; profile "
                f"`{pair_identity.get('build_profile') or 'MISSING'}`; features "
                f"`{pair_identity.get('cargo_features') or 'MISSING'}`"
            )
    manifest = consolidated["manifest"]
    lines += [
        "",
        "## Required-lane manifest",
        "",
        f"- verdict: **{manifest['status']}**",
        f"- missing: {', '.join(manifest['missing']) or 'none'}",
        f"- unexpected: {', '.join(manifest['unexpected']) or 'none'}",
        f"- load errors: {'; '.join(manifest['load_errors']) or 'none'}",
    ]
    if manifest["lane_issues"]:
        for name, issues in manifest["lane_issues"].items():
            lines.append(f"- {name}: {'; '.join(issues)}")
    lines += [
        "",
        "## Lanes",
        "",
        "| lane | arm A | median A (ms) | arm B | median B (ms) | overhead med | overhead p95 | RSS A/B (MB) | status |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for name, row in consolidated["lanes"].items():
        lines.append(
            f"| {name} | {row['arm_a'] or '-'} | {fmt(row['median_a_ms'], 3) if row['median_a_ms'] is not None else '-'} "
            f"| {row['arm_b'] or '-'} | {fmt(row['median_b_ms'], 3) if row['median_b_ms'] is not None else '-'} "
            f"| {fmt(row['median_overhead_pct'])}% | {fmt(row['p95_overhead_pct'])}% "
            f"| {row['rss_a_mb'] or '-'}/{row['rss_b_mb'] or '-'} | {row['status']} |"
        )
    lines += [
        "",
        "## Contract gates",
        "",
        f"- policy: **{consolidated.get('gate_spec', {}).get('status', 'UNKNOWN')}**",
        f"- file sha256: `{consolidated.get('gate_spec', {}).get('sha256') or 'MISSING'}`",
        "| gate | lane | metric | comparison | measured | threshold | evidence verdict |",
        "|---|---|---|---|---|---|---|",
    ]
    for gate in consolidated["gates"]:
        symbol = "<" if gate.get("comparison") == "lt" else "<="
        lines.append(
            f"| {gate['name']} | {gate['lane']} | {gate['metric']} "
            f"| {symbol} {gate['max']} | {fmt(gate['measured'])} "
            f"| {gate.get('threshold_status', '-')} | {gate['status']} |"
        )
        if gate.get("reason"):
            lines.append(f"|  |  |  |  |  |  | {gate['reason']} |")
    budgets = consolidated["budgets"]
    lines += [
        "",
        "## Preserved historical budgets",
        "",
        f"- manifest: **{budgets['status']}**",
        f"- schema: `{budgets.get('schema') or 'MISSING'}`",
        f"- file sha256: `{budgets.get('sha256') or 'MISSING'}`",
    ]
    if budgets["issues"]:
        lines.append(f"- issues: {'; '.join(budgets['issues'])}")
    if budgets["verdicts"]:
        lines += ["| lane | metric | max | measured | verdict |", "|---|---|---|---|---|"]
        for rule in budgets["verdicts"]:
            lines.append(
                f"| {rule['lane']} | {rule['metric']} | {rule['max']} "
                f"| {fmt(rule['measured'])} | {rule['status']} |"
            )
            if rule.get("reason"):
                lines.append(f"|  |  |  |  | {rule['reason']} |")
    lines += ["", f"**Overall: {consolidated['overall']}**", ""]
    return "\n".join(lines)


def main() -> int:
    args = parse_args()
    lanes, load_errors = load_lane_records(args.results_dir)
    gate_spec, gate_issues, gate_sha256 = load_gate_spec(args.gates)
    required_lanes = gate_spec.get("required_lanes", [])
    manifest = evaluate_manifest(required_lanes, lanes, load_errors)
    gate_verdicts = evaluate_gates(gate_spec, lanes) if not gate_issues else []

    budgets_doc, budget_issues, budget_sha256 = load_budget_spec(args.budgets)
    budget_verdicts = evaluate_budgets(budgets_doc, lanes) if not budget_issues else []
    budgets = {
        "file": str(args.budgets),
        "schema": budgets_doc.get("schema"),
        "sha256": budget_sha256,
        "migration": budgets_doc.get("migration"),
        "issues": budget_issues,
        "status": "PASS" if not budget_issues else "NOT_COMPARABLE",
        "verdicts": budget_verdicts,
    }

    lane_rows = {}
    for name, record in sorted(lanes.items()):
        if record.get("status") == "blocked":
            lane_rows[name] = {
                "arm_a": None,
                "arm_b": None,
                "median_a_ms": None,
                "median_b_ms": None,
                "median_overhead_pct": None,
                "p95_overhead_pct": None,
                "rss_a_mb": None,
                "rss_b_mb": None,
                "status": "BLOCKED (honest): " + record.get("reason", "")[:120],
            }
            continue
        a_label, a, b_label, b = arm_rows(name, record)
        overhead = record.get("overhead", {})
        row_status = "ok" if record.get("gate_passed", True) else "GATE FAIL"
        if lane_evidence_issues(name, record):
            row_status += "; PRE-REPAIR/INVALID EVIDENCE"
        lane_rows[name] = {
            "arm_a": a_label,
            "arm_b": b_label,
            "median_a_ms": wall(a)[0] if a else None,
            "median_b_ms": wall(b)[0] if b else None,
            "median_overhead_pct": overhead.get("median_overhead_pct"),
            "p95_overhead_pct": overhead.get("p95_overhead_pct"),
            "rss_a_mb": round(rss_mb(a), 2) if a else None,
            "rss_b_mb": round(rss_mb(b), 2) if b else None,
            "status": row_status,
        }

    sample = next(iter(lanes.values()), {})
    toolchain = sample.get("toolchain", {})
    machine = sample.get("machine", {})
    source = sample.get("source", {})
    lane_hashes = lane_binary_hashes(lanes)
    binary_consistent = binary_identity_consistent(lane_hashes)
    current_snapshot = lanelib.execution_snapshot()
    binary_file_issues = current_binary_issues(lanes)
    snapshot_issues = current_execution_snapshot_issues(lanes, current_snapshot)
    identity_suite = suite_identity(lanes, current_snapshot["source"])
    failed_gates = [g for g in gate_verdicts if g["status"] in BLOCKING]
    failed_budgets = [b for b in budget_verdicts if b["status"] in BLOCKING]
    failed_lanes = [
        name for name, row in lane_rows.items() if row["status"].startswith("GATE FAIL")
    ]
    overall = (
        "PASS"
        if manifest["status"] == "PASS"
        and identity_suite["consistent"]
        and binary_consistent
        and not binary_file_issues
        and not snapshot_issues
        and not gate_issues
        and not failed_gates
        and not budget_issues
        and not failed_budgets
        and not failed_lanes
        else "FAIL"
    )
    consolidated = {
        "schema": "sema.runtime-tracing-consolidated/v1",
        "recorded_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "evidence_generation": (
            "POST_REPAIR_V2"
            if lanes
            and all(
                record.get("schema") == lanelib.LANE_SCHEMA
                and record.get("evidence_generation") == "post-repair/v2"
                for record in lanes.values()
            )
            else "PRE_REPAIR_NOT_COMPARABLE"
        ),
        "manifest": manifest,
        "gate_spec": {
            "file": str(args.gates),
            "sha256": gate_sha256,
            "issues": gate_issues,
            "status": "PASS" if not gate_issues else "NOT_COMPARABLE",
        },
        "identity": {
            "consistent": identity_suite["consistent"]
            and binary_consistent
            and not binary_file_issues
            and not snapshot_issues,
            "binary_consistent": binary_consistent,
            "binary_file_issues": binary_file_issues,
            "execution_snapshot_issues": snapshot_issues,
            "lane_binary_sha256": lane_hashes,
            "binary": toolchain.get("binary") if binary_consistent else None,
            "binary_sha256": toolchain.get("binary_sha256", "") if binary_consistent else "",
            "binary_file": toolchain.get("binary_file"),
            "sema_version": toolchain.get("sema_version"),
            "rustc": (toolchain.get("rustc") or "").splitlines()[0]
            if toolchain.get("rustc")
            else None,
            "cargo": toolchain.get("cargo"),
            "python": machine.get("python"),
            "machine": f"{machine.get('system')} {machine.get('release')} {machine.get('uname_machine')}",
            "revision": source.get("revision"),
            "dirty": source.get("dirty"),
            "dirty_paths": source.get("dirty_paths", []),
            "suite": identity_suite,
        },
        "host_health": {
            "consolidation_snapshot": lanelib.host_health_snapshot(),
            "lane_end_snapshots": {
                name: record.get("host_health") for name, record in sorted(lanes.items())
            },
            "note": (
                "Point snapshots are evidence, not noise correction; a contaminated "
                "run remains a failure rather than being normalized into a pass."
            ),
        },
        "lanes": lane_rows,
        "lane_records": lanes,
        "gates": gate_verdicts,
        "budgets": budgets,
        "overall": overall,
    }
    args.out_json.parent.mkdir(parents=True, exist_ok=True)
    args.out_json.write_text(json.dumps(consolidated, indent=2, sort_keys=True) + "\n")
    markdown = build_markdown(consolidated)
    args.out_md.parent.mkdir(parents=True, exist_ok=True)
    args.out_md.write_text(markdown + "\n")
    print(markdown)
    return 0 if overall == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
