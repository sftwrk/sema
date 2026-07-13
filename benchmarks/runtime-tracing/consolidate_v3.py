#!/usr/bin/env python3
"""Fail-closed consolidation for immutable active performance policy v3."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import stat
import time

import lanelib
import host_preflight_v3
import validate_policy_v3


SCHEMA = "sema.runtime-tracing-consolidated/v3"
REVIEWED_V3_MEASUREMENT_HARNESS_SHA256 = (
    "e97bf5bf1c4a4c696a2dd872a24e407743b60f2ce516a7bb4bba5054e9140ace"
)
MAX_RECORD_BYTES = 4 * 1024 * 1024
MAX_LEGACY_BYTES = 64 * 1024 * 1024
HTTP_CLASSES = {
    "health",
    "manifest",
    "sources",
    "cold_first_page",
    "warm_event_pages",
}
ARMS = {
    "event_dense_audit": ("journal_off", "trace"),
    "event_dense_standard": ("journal_off", "trace"),
    "kernel_standard_release": ("journal_off", "trace"),
    "kernel_dominant_audit": ("journal_off", "trace"),
    "model_seam_audit": ("journal_off", "trace"),
    "dap_attached": ("direct_run", "dap_attached"),
    "debug_web_serving": ("fresh_run_quiet", "fresh_run_while_serving"),
    "replay_verification": ("fresh_run", "replay_verify"),
    "nojournal_binary_baseline": ("baseline_binary", "nojournal_binary"),
}
ARTIFACT_ARMS = {
    "event_dense_audit": ("off", "trace"),
    "event_dense_standard": ("off", "trace"),
    "kernel_standard_release": ("off", "trace"),
    "kernel_dominant_audit": ("off", "trace"),
    "model_seam_audit": ("off", "trace"),
    "dap_attached": ("direct", "attached"),
    "debug_web_serving": ("quiet", "serving"),
    "replay_verification": ("fresh",),
    "nojournal_binary_baseline": ("baseline", "nojournal"),
}
SIGNED_LANES = {
    "dap_attached",
    "debug_web_serving",
    "model_seam_audit",
    "replay_verification",
}


class ConsolidationError(ValueError):
    pass


def _unique_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    value = {}
    for key, item in pairs:
        if key in value:
            raise ConsolidationError(f"duplicate JSON field: {key}")
        value[key] = item
    return value


def _reject_constant(value: str) -> None:
    raise ConsolidationError(f"non-finite JSON number: {value}")


def _read_json(path: Path, max_bytes: int) -> tuple[dict[str, object], str]:
    before = path.lstat()
    if stat.S_ISLNK(before.st_mode) or not stat.S_ISREG(before.st_mode):
        raise ConsolidationError(f"input must be a regular non-symlink file: {path}")
    if before.st_size > max_bytes:
        raise ConsolidationError(f"input exceeds {max_bytes} bytes: {path}")
    with path.open("rb") as source:
        opened = os.fstat(source.fileno())
        if (before.st_dev, before.st_ino) != (opened.st_dev, opened.st_ino):
            raise ConsolidationError(f"input changed while opening: {path}")
        raw = source.read(max_bytes + 1)
    after = path.lstat()
    if (
        len(raw) > max_bytes
        or len(raw) != opened.st_size
        or stat.S_ISLNK(after.st_mode)
        or (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns)
        != (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns)
    ):
        raise ConsolidationError(f"input changed while reading: {path}")
    try:
        value = json.loads(
            raw.decode(),
            object_pairs_hook=_unique_object,
            parse_constant=_reject_constant,
        )
    except (UnicodeDecodeError, json.JSONDecodeError, RecursionError) as error:
        raise ConsolidationError(f"invalid JSON in {path}: {error}") from error
    if not isinstance(value, dict):
        raise ConsolidationError(f"JSON root must be an object: {path}")
    return value, hashlib.sha256(raw).hexdigest()


def _finite(value: object, *, positive: bool = False) -> bool:
    return (
        not isinstance(value, bool)
        and isinstance(value, (int, float))
        and math.isfinite(value)
        and (value > 0 if positive else True)
    )


def _same(left: object, right: object) -> bool:
    return (
        _finite(left)
        and _finite(right)
        and math.isclose(float(left), float(right), rel_tol=1e-12, abs_tol=1e-9)
    )


def _sha(value: object) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 64
        and all(character in "0123456789abcdef" for character in value)
    )


def _distribution(
    summary: object, expected_count: int, path: str, issues: list[str]
) -> list[float]:
    if expected_count < 1:
        issues.append(f"{path} must retain at least one sample")
        return []
    if not isinstance(summary, dict):
        issues.append(f"{path} summary is missing")
        return []
    samples = summary.get("samples_ms")
    if (
        not isinstance(samples, list)
        or len(samples) != expected_count
        or any(not _finite(value, positive=True) for value in samples)
    ):
        issues.append(f"{path} raw samples must contain {expected_count} positive values")
        return []
    expected = lanelib.distribution(samples)
    for metric in ("median_ms", "p95_ms", "min_ms", "max_ms"):
        if not _same(summary.get(metric), expected[metric]):
            issues.append(f"{path}.{metric} does not match retained samples")
    return samples


def _signed_distribution(values: list[float]) -> dict[str, object]:
    return lanelib.distribution(values)


def _identity_issues(record: dict[str, object]) -> list[str]:
    issues = []
    machine = record.get("machine")
    if not isinstance(machine, dict) or (
        machine.get("system"),
        machine.get("uname_machine"),
        machine.get("driver_architecture"),
    ) != ("Darwin", "arm64", "arm64"):
        issues.append("runner is not native Darwin arm64")
    source = record.get("source")
    snapshot = record.get("evidence_snapshot")
    harness = record.get("measurement_harness")
    toolchain = record.get("toolchain")
    source_identity = source.get("identity_sha256") if isinstance(source, dict) else None
    harness_identity = harness.get("fingerprint_sha256") if isinstance(harness, dict) else None
    if not isinstance(source, dict) or not _sha(source_identity):
        issues.append("source identity is missing")
    elif not isinstance(source.get("content_identity"), dict) or not source["content_identity"].get(
        "complete"
    ):
        issues.append("source content identity is incomplete")
    if not isinstance(harness, dict) or not harness.get("complete"):
        issues.append("measurement harness identity is incomplete")
    else:
        if harness_identity != lanelib.digest_json(
            {"files": harness.get("files"), "complete": True}
        ):
            issues.append("measurement harness fingerprint mismatch")
        if harness_identity != REVIEWED_V3_MEASUREMENT_HARNESS_SHA256:
            issues.append("measurement harness is not the reviewed v3 producer set")
    if not isinstance(snapshot, dict):
        return [*issues, "private evidence snapshot is missing"]
    execution = snapshot.get("execution_snapshot")
    binaries = snapshot.get("binary_sha256")
    guards = snapshot.get("binary_guards")
    if (
        snapshot.get("schema") != lanelib.EVIDENCE_SNAPSHOT_SCHEMA
        or snapshot.get("phase") != "pre-execution"
        or not isinstance(execution, dict)
        or not isinstance(binaries, dict)
        or not binaries
        or set(binaries) != set(guards or {})
    ):
        issues.append("private evidence snapshot structure is invalid")
        return issues
    if snapshot.get("source_identity_sha256") != source_identity:
        issues.append("snapshot/source identity mismatch")
    if snapshot.get("measurement_harness_sha256") != harness_identity:
        issues.append("snapshot/harness identity mismatch")
    identity = execution.get("identity_sha256")
    root = Path(str(execution.get("harness_root")))
    if not _sha(identity) or root.name != "sema" or root.parent.name != f"snapshot-{identity}":
        issues.append("private execution snapshot path is not content-addressed")
    if Path(str(execution.get("manifest_path"))) != root / "snapshot.json":
        issues.append("private execution snapshot manifest path mismatch")
    if not isinstance(toolchain, dict):
        issues.append("toolchain identity is missing")
    else:
        binary = toolchain.get("binary")
        digest = toolchain.get("binary_sha256")
        if binaries.get(binary) != digest or Path(str(binary)) != root / "bin" / f"sema-{digest}":
            issues.append("toolchain binary is not bound to the private snapshot")
    if any(not _sha(digest) for digest in binaries.values()):
        issues.append("snapshot binary digest is invalid")
    return issues


def _artifact_issues(
    name: str, record: dict[str, object], scope: dict[str, object], samples: int
) -> list[str]:
    issues = []
    checks = record.get("identity_checks")
    pairs = checks.get("artifact_pairs") if isinstance(checks, dict) else None
    if not isinstance(pairs, list) or len(pairs) != samples:
        return ["artifact pair evidence is incomplete"]
    if checks.get("artifact_pairs_validated") != samples:
        issues.append("artifact validated count mismatch")
    if checks.get("artifact_pairs_sha256") != lanelib.digest_json(pairs):
        issues.append("artifact pair digest mismatch")
    arms = ARTIFACT_ARMS[name]
    for index, pair in enumerate(pairs):
        if not isinstance(pair, dict) or pair.get("index") != index:
            issues.append(f"artifact pair {index} index mismatch")
            continue
        for arm in arms:
            artifact = pair.get(arm)
            if not isinstance(artifact, dict):
                issues.append(f"artifact pair {index} arm {arm} is missing")
                continue
            if any(
                not isinstance(artifact.get(field), int) or artifact[field] < 0
                for field in ("events", "bytes")
            ):
                issues.append(f"artifact pair {index} arm {arm} counts are invalid")
    if issues:
        return issues
    if name.startswith("event_dense"):
        for pair in pairs:
            trace = pair["trace"]
            if (
                pair["off"]["events"] != 0
                or trace["events"] != scope["required_public_events"]
                or trace["bytes"] != scope["required_public_bytes"]
                or trace.get("effect_op_counts", {}).get("observe.record")
                != scope["required_observations"]
            ):
                issues.append("dense artifact scope mismatch")
                break
            required_effects = scope.get("required_public_effect_records")
            if (
                required_effects is not None
                and trace.get("kind_counts", {}).get("effect") != required_effects
            ):
                issues.append("dense public effect-record count mismatch")
                break
    elif name.startswith("kernel"):
        if any(
            pair["trace"].get("effect_op_counts", {}).get("observe.record")
            != scope["required_observations"]
            for pair in pairs
        ):
            issues.append("kernel observation count mismatch")
    elif name == "nojournal_binary_baseline" and any(
        pair[arm]["events"] != scope["required_public_events"] for pair in pairs for arm in arms
    ):
        issues.append("no-journal public event count mismatch")
    return issues


def _debug_issues(record: dict[str, object], samples: int, required_reads: int) -> list[str]:
    issues = []
    measurements = record.get("measurements")
    classes = measurements.get("http_read_classes") if isinstance(measurements, dict) else None
    if not isinstance(classes, dict) or set(classes) != HTTP_CLASSES:
        return ["debug HTTP class manifest mismatch"]
    counts = record.get("http_class_sample_counts")
    total = 0
    for name, summary in classes.items():
        raw = summary.get("samples_ms") if isinstance(summary, dict) else None
        count = len(raw) if isinstance(raw, list) else 0
        total += count
        _distribution(summary, count, f"http_read_classes.{name}", issues)
        if not isinstance(counts, dict) or counts.get(name) != count:
            issues.append(f"debug HTTP class count mismatch: {name}")
    if record.get("http_reads_completed") != required_reads or total != required_reads + 1:
        issues.append("debug HTTP aggregate read count mismatch")
    overlap = record.get("reader_child_overlap")
    pairs = overlap.get("pairs") if isinstance(overlap, dict) else None
    if (
        not isinstance(pairs, list)
        or len(pairs) != samples
        or overlap.get("pairs_validated") != samples
        or overlap.get("pairs_sha256") != lanelib.digest_json(pairs)
    ):
        return [*issues, "debug reader/child overlap evidence is incomplete"]
    flags = (
        "reader_ready_before_child",
        "load_started_before_child",
        "first_read_measured_before_child",
        "reader_active_at_child_start",
        "measured_read_started_during_child",
    )
    for index, pair in enumerate(pairs):
        if (
            not isinstance(pair, dict)
            or pair.get("index") != index
            or any(pair.get(flag) is not True for flag in flags)
            or not _finite(pair.get("overlap_ms"), positive=True)
            or not _finite(pair.get("first_read_lead_ms"))
        ):
            issues.append(f"debug overlap pair {index} is invalid")
    return issues


def _protocol_scope_issues(
    name: str,
    record: dict[str, object],
    scope: dict[str, object],
    policy: dict[str, object],
) -> list[str]:
    issues = []
    samples = policy["sample_protocol"]["pairs"]
    warmups = policy["sample_protocol"]["warmup_pairs"]
    if (
        record.get("schema") != lanelib.LANE_SCHEMA
        or record.get("evidence_generation") != "post-repair/v2"
        or record.get("lane") != name
        or record.get("samples") != samples
        or record.get("warmups") != warmups
    ):
        issues.append("lane schema/sample binding mismatch")
    if (scope.get("left_arm"), scope.get("right_arm")) != ARMS[name]:
        issues.append("policy arm binding mismatch")
    protocol = record.get("protocol_config")
    if not isinstance(protocol, dict):
        issues.append("protocol-config binding mismatch")
    else:
        document = {key: value for key, value in protocol.items() if key != "fingerprint_sha256"}
        if (
            protocol.get("schema") != lanelib.PROTOCOL_CONFIG_SCHEMA
            or (protocol.get("lane"), protocol.get("samples"), protocol.get("warmups"))
            != (name, samples, warmups)
            or protocol.get("fingerprint_sha256") != lanelib.digest_json(document)
        ):
            issues.append("protocol-config binding mismatch")
    config = protocol.get("config", {}) if isinstance(protocol, dict) else {}
    trace_level = config.get("trace_level", record.get("journal_level"))
    if trace_level != scope["trace_level"]:
        issues.append("trace-level scope mismatch")
    workload_files = record.get("workload_files")
    fingerprint = record.get("workload_fingerprint_sha256")
    if (
        not isinstance(workload_files, dict)
        or fingerprint != lanelib.digest_json(workload_files)
        or fingerprint != scope["workload_fingerprint_sha256"]
    ):
        issues.append("workload fingerprint scope mismatch")
    return issues


def _lane_metrics(
    name: str, record: dict[str, object], scope: dict[str, object], policy: dict[str, object]
) -> tuple[dict[str, float], list[str]]:
    issues = _protocol_scope_issues(name, record, scope, policy)
    samples = policy["sample_protocol"]["pairs"]
    measurements = record.get("measurements")
    left_label, right_label = ARMS[name]
    left = measurements.get(left_label) if isinstance(measurements, dict) else None
    right = measurements.get(right_label) if isinstance(measurements, dict) else None
    left_wall = _distribution(
        left.get("wall") if isinstance(left, dict) else None, samples, f"{left_label}.wall", issues
    )
    right_wall = _distribution(
        right.get("wall") if isinstance(right, dict) else None,
        samples,
        f"{right_label}.wall",
        issues,
    )
    left_cpu = _distribution(
        left.get("cpu") if isinstance(left, dict) else None, samples, f"{left_label}.cpu", issues
    )
    right_cpu = _distribution(
        right.get("cpu") if isinstance(right, dict) else None, samples, f"{right_label}.cpu", issues
    )
    issues.extend(_identity_issues(record))
    issues.extend(_artifact_issues(name, record, scope, samples))
    if issues or not all((left_wall, right_wall, left_cpu, right_cpu)):
        return {}, list(dict.fromkeys(issues))
    overhead = record.get("overhead")
    if not isinstance(overhead, dict):
        return {}, ["overhead evidence is missing"]
    protocol_name = overhead.get("protocol")
    if protocol_name == lanelib.PAIRED_RATIO_PROTOCOL:
        percentages = [
            (right_value / left_value - 1.0) * 100.0
            for left_value, right_value in zip(left_wall, right_wall, strict=True)
        ]
        percent_summary = _signed_distribution(percentages)
        median_pct = percent_summary["median_ms"]
        p95_pct = percent_summary["p95_ms"]
        if overhead.get("paired_samples_pct") != percentages:
            issues.append("paired percentage samples mismatch")
    elif protocol_name == lanelib.MARGINAL_QUANTILE_PROTOCOL:
        left_summary = lanelib.distribution(left_wall)
        right_summary = lanelib.distribution(right_wall)
        median_pct = (right_summary["median_ms"] / left_summary["median_ms"] - 1.0) * 100.0
        p95_pct = (right_summary["p95_ms"] / left_summary["p95_ms"] - 1.0) * 100.0
    else:
        return {}, [*issues, "unknown overhead metric protocol"]
    if not _same(overhead.get("median_overhead_pct"), median_pct) or not _same(
        overhead.get("p95_overhead_pct"), p95_pct
    ):
        issues.append("claimed percentage overhead does not match raw samples")
    wall_deltas = [
        right_value - left_value
        for left_value, right_value in zip(left_wall, right_wall, strict=True)
    ]
    signed = _signed_distribution(wall_deltas)
    if (
        str(scope.get("class", "")).startswith("short-")
        and lanelib.distribution(left_wall)["median_ms"]
        >= policy["sample_protocol"]["short_lane_control_median_ms_lt"]
    ):
        issues.append("short-lane control median is outside additive metric scope")
    if name in SIGNED_LANES:
        if (
            overhead.get("paired_samples_delta_ms") != wall_deltas
            or not _same(overhead.get("median_signed_delta_ms"), signed["median_ms"])
            or not _same(overhead.get("p95_signed_delta_ms"), signed["p95_ms"])
        ):
            issues.append("signed wall-delta evidence mismatch")
    metrics = {
        "median_overhead_pct": median_pct,
        "p95_overhead_pct": p95_pct,
        "median_signed_delta_ms": signed["median_ms"],
        "p95_signed_delta_ms": signed["p95_ms"],
    }
    if name == "debug_web_serving":
        issues.extend(_debug_issues(record, samples, scope["required_http_reads"]))
        classes = record["measurements"].get("http_read_classes", {})
        for class_name in HTTP_CLASSES:
            summary = classes.get(class_name, {})
            if _finite(summary.get("p95_ms")):
                metrics_key = f"http_read_classes.{class_name}.p95_ms"
                metrics[metrics_key] = summary["p95_ms"]
    if name == "event_dense_standard":
        observations = scope["required_observations"]
        effects = scope["required_public_effect_records"]
        wall_per_observation = [delta * 1_000_000 / observations for delta in wall_deltas]
        cpu_per_effect = [
            (right_value - left_value) * 1_000_000 / effects
            for left_value, right_value in zip(left_cpu, right_cpu, strict=True)
        ]
        wall_summary = _signed_distribution(wall_per_observation)
        cpu_summary = _signed_distribution(cpu_per_effect)
        metrics.update(
            {
                "median_wall_delta_ns_per_observation": wall_summary["median_ms"],
                "median_cpu_delta_ns_per_public_effect_record": cpu_summary["median_ms"],
                "p95_cpu_delta_ns_per_public_effect_record": cpu_summary["p95_ms"],
            }
        )
    return metrics, list(dict.fromkeys(issues))


def _noise_issues(record: dict[str, object], policy: dict[str, object]) -> list[str]:
    issues = _identity_issues(record)
    sample = policy["sample_protocol"]
    scope = policy["workload_scopes"]["noise_control"]
    samples = sample["pairs"]
    if (
        record.get("schema") != lanelib.LANE_SCHEMA
        or record.get("evidence_generation") != "post-repair/v2"
        or record.get("lane") != "noise_control"
        or record.get("samples") != samples
        or record.get("warmups") != sample["warmup_pairs"]
    ):
        issues.append("noise-control sample binding mismatch")
    protocol = record.get("protocol_config")
    if not isinstance(protocol, dict) or (
        protocol.get("lane"),
        protocol.get("metric_protocol"),
        protocol.get("samples"),
        protocol.get("warmups"),
    ) != (
        "noise_control",
        "balanced-aa-signed-delta/v1",
        samples,
        sample["warmup_pairs"],
    ):
        issues.append("noise-control protocol binding mismatch")
    elif protocol.get("fingerprint_sha256") != lanelib.digest_json(
        {key: value for key, value in protocol.items() if key != "fingerprint_sha256"}
    ):
        issues.append("noise-control protocol fingerprint mismatch")
    config = protocol.get("config", {}) if isinstance(protocol, dict) else {}
    if config.get("journal_level") != scope["trace_level"]:
        issues.append("noise-control trace-level scope mismatch")
    workload_files = record.get("workload_files")
    if (
        not isinstance(workload_files, dict)
        or record.get("workload_fingerprint_sha256") != lanelib.digest_json(workload_files)
        or record.get("workload_fingerprint_sha256") != scope["workload_fingerprint_sha256"]
    ):
        issues.append("noise-control workload fingerprint mismatch")
    measurements = record.get("measurements")
    arm_a = measurements.get("arm_a") if isinstance(measurements, dict) else None
    arm_b = measurements.get("arm_b") if isinstance(measurements, dict) else None
    a = _distribution(
        arm_a.get("wall") if isinstance(arm_a, dict) else None, samples, "noise.arm_a.wall", issues
    )
    b = _distribution(
        arm_b.get("wall") if isinstance(arm_b, dict) else None, samples, "noise.arm_b.wall", issues
    )
    metrics = record.get("noise_control")
    if not a or not b or not isinstance(metrics, dict):
        return [*issues, "noise-control metrics are missing"]
    signed = [right - left for left, right in zip(a, b, strict=True)]
    absolute = [abs(value) for value in signed]
    signed_summary = _signed_distribution(signed)
    absolute_summary = _signed_distribution(absolute)
    half = samples // 2
    first = lanelib.distribution(a[:half])["median_ms"]
    last = lanelib.distribution(a[half:])["median_ms"]
    drift = abs(last / first - 1.0) * 100.0
    expected = {
        "signed_delta_samples_ms": signed,
        "absolute_delta_samples_ms": absolute,
        "median_signed_delta_ms": signed_summary["median_ms"],
        "p95_signed_delta_ms": signed_summary["p95_ms"],
        "median_absolute_delta_ms": absolute_summary["median_ms"],
        "p95_absolute_delta_ms": absolute_summary["p95_ms"],
        "baseline_first_half_median_ms": first,
        "baseline_last_half_median_ms": last,
        "baseline_first_vs_last_drift_pct": drift,
    }
    for key, value in expected.items():
        if isinstance(value, list):
            if metrics.get(key) != value:
                issues.append(f"noise metric mismatch: {key}")
        elif not _same(metrics.get(key), value):
            issues.append(f"noise metric mismatch: {key}")
    if absolute_summary["p95_ms"] > 2.0 or drift > 2.0 or record.get("gate_passed") is not True:
        issues.append("noise-control threshold failed")
    if record.get("thresholds") != {
        "p95_absolute_delta_ms_lte": 2.0,
        "baseline_first_vs_last_drift_pct_lte": 2.0,
    }:
        issues.append("noise-control threshold binding mismatch")
    checks = record.get("identity_checks")
    pairs = checks.get("artifact_pairs") if isinstance(checks, dict) else None
    if (
        not isinstance(pairs, list)
        or len(pairs) != samples
        or checks.get("artifact_pairs_validated") != samples
        or checks.get("artifact_pairs_sha256") != lanelib.digest_json(pairs)
        or any(
            not isinstance(pair, dict)
            or pair.get("index") != index
            or pair.get("arm_a") != pair.get("arm_b")
            for index, pair in enumerate(pairs or [])
        )
    ):
        issues.append("noise-control A/A artifact identity mismatch")
    return list(dict.fromkeys(issues))


def _suite_identity_issues(records: dict[str, dict[str, object]]) -> list[str]:
    issues = []
    if not records or any(not isinstance(record, dict) for record in records.values()):
        return ["cross-lane records must be non-empty JSON objects"]
    fields = ("machine", "source", "measurement_harness")
    first = next(iter(records.values()))
    for field in fields:
        if any(record.get(field) != first.get(field) for record in records.values()):
            issues.append(f"cross-lane {field} identity mismatch")
    toolchain = first.get("toolchain")
    if not isinstance(toolchain, dict):
        issues.append("cross-lane toolchain identity is missing")
        toolchain = {}
    for name, record in records.items():
        current = record.get("toolchain")
        if not isinstance(current, dict):
            issues.append(f"cross-lane toolchain identity is missing: {name}")
            current = {}
        for field in ("cargo", "rustc", "sema_version"):
            if current.get(field) != toolchain.get(field):
                issues.append(f"cross-lane toolchain mismatch: {name}:{field}")
    snapshots = set()
    for record in records.values():
        snapshot = record.get("evidence_snapshot")
        execution = snapshot.get("execution_snapshot") if isinstance(snapshot, dict) else None
        snapshots.add(execution.get("identity_sha256") if isinstance(execution, dict) else None)
    if len(snapshots) != 1 or None in snapshots:
        issues.append("cross-lane private snapshot identity mismatch")
    nojournal = records.get("nojournal_binary_baseline", {}).get("binary_pair")
    if not isinstance(nojournal, dict) or set(nojournal) != {"baseline", "nojournal"}:
        issues.append("no-journal binary pair identity is missing")
    else:
        baseline, disabled = nojournal["baseline"], nojournal["nojournal"]
        if (
            not isinstance(baseline, dict)
            or not isinstance(disabled, dict)
            or baseline.get("binary_sha256") == disabled.get("binary_sha256")
            or baseline.get("cargo_features") != "default"
            or disabled.get("cargo_features") != "sema-runtime/no-journal"
        ):
            issues.append("no-journal binaries are not distinct same-source feature arms")
    return list(dict.fromkeys(issues))


def _current_snapshot_issues(
    records: dict[str, dict[str, object]], current: dict[str, object]
) -> list[str]:
    issues = []
    current_harness = lanelib.measurement_harness_identity()
    binaries = {
        current["binary_paths"][name]: entry["sha256"]
        for name, entry in current["binaries"].items()
    }
    for name, record in records.items():
        snapshot = record.get("evidence_snapshot", {})
        execution = snapshot.get("execution_snapshot", {})
        if execution.get("identity_sha256") != current.get("identity_sha256"):
            issues.append(f"post-run snapshot identity mismatch: {name}")
        if record.get("source") != current.get("source"):
            issues.append(f"post-run source identity mismatch: {name}")
        if record.get("measurement_harness") != current_harness:
            issues.append(f"post-run harness identity mismatch: {name}")
        lane_binaries = snapshot.get("binary_sha256")
        lane_guards = snapshot.get("binary_guards")
        if (
            not isinstance(lane_binaries, dict)
            or not lane_binaries
            or any(binaries.get(path) != digest for path, digest in lane_binaries.items())
        ):
            issues.append(f"post-run binary digest manifest mismatch: {name}")
        current_guards = current.get("guards", {}).get("binaries", {})
        if (
            not isinstance(lane_guards, dict)
            or set(lane_guards) != set(lane_binaries or {})
            or any(current_guards.get(path) != guard for path, guard in lane_guards.items())
        ):
            issues.append(f"post-run binary guard mismatch: {name}")
    return list(dict.fromkeys(issues))


def _preflight_issues(
    evidence: dict[str, object],
    policy: dict[str, object],
    policy_sha256: str,
    lane_machine: dict[str, object] | None = None,
) -> list[str]:
    issues = []
    if set(evidence) != {"schema", "status", "policy_sha256", "host", "issues"}:
        issues.append("host preflight field manifest mismatch")
    if evidence.get("schema") != host_preflight_v3.SCHEMA:
        issues.append("host preflight schema mismatch")
    if evidence.get("policy_sha256") != policy_sha256:
        issues.append("host preflight policy identity mismatch")
    if evidence.get("status") != "PASS" or evidence.get("issues") != []:
        issues.append("host preflight is INVALID")
    host = evidence.get("host")
    expected_host = {
        "recorded_at_epoch_s",
        "system",
        "architecture",
        "hardware_model",
        "os_product_version",
        "os_build_version",
        "identity_sha256",
        "logical_cpus",
        "load_average_1m",
        "load_per_logical_cpu_1m",
        "commands",
    }
    expected_commands = {
        "power",
        "hardware_model",
        "os_product_version",
        "os_build_version",
        "power_mode",
        "thermal",
        "memory_pressure",
        "swap_before",
        "vm_before",
        "cpu_window",
        "swap_after",
        "vm_after",
    }
    if (
        not isinstance(host, dict)
        or set(host) != expected_host
        or not isinstance(host.get("commands"), dict)
        or set(host["commands"]) != expected_commands
    ):
        issues.append("controlled-host evidence fields are incomplete")
    else:
        identity = {
            key: host[key]
            for key in (
                "system",
                "architecture",
                "hardware_model",
                "os_product_version",
                "os_build_version",
            )
        }
        expected_identity = hashlib.sha256(
            host_preflight_v3.canonical_json(identity).encode()
        ).hexdigest()
        if host.get("identity_sha256") != expected_identity:
            issues.append("controlled-host identity digest mismatch")
        if host_preflight_v3.evaluate_host(host, policy["controlled_host_preconditions"]):
            issues.append("controlled-host evidence fails policy recomputation")
        if lane_machine and (
            lane_machine.get("system") != host.get("system")
            or lane_machine.get("driver_architecture") != host.get("architecture")
            or lane_machine.get("uname_machine") != host.get("architecture")
        ):
            issues.append("controlled-host identity differs from lane machine")
    return list(dict.fromkeys(issues))


def _legacy_appendix(
    legacy: dict[str, object], digest: str, path: Path, policy: dict[str, object]
) -> tuple[dict[str, object], list[str]]:
    issues = []
    if legacy.get("schema") != "sema.runtime-tracing-consolidated/v1":
        issues.append("legacy v2 consolidated schema mismatch")
    if legacy.get("gate_spec", {}).get("sha256") != policy["supersedes"]["gates"]["sha256"]:
        issues.append("legacy v2 gate-policy digest mismatch")
    if legacy.get("budgets", {}).get("sha256") != policy["supersedes"]["budgets"]["sha256"]:
        issues.append("legacy v2 budget-policy digest mismatch")
    return {
        "file": str(path),
        "sha256": digest,
        "schema": legacy.get("schema"),
        "recorded_at_utc": legacy.get("recorded_at_utc"),
        "reported_overall": legacy.get("overall"),
        "treatment": "IMMUTABLE_NOT_REGRADED_NONBLOCKING_APPENDIX",
        "regraded": False,
    }, issues


def consolidate(
    policy: dict[str, object],
    policy_sha256: str,
    lanes: dict[str, dict[str, object]],
    noise: dict[str, object],
    legacy: dict[str, object],
    legacy_sha256: str,
    legacy_path: Path,
    preflight: dict[str, object] | None = None,
    preflight_sha256: str | None = None,
    current_snapshot_issues: list[str] | None = None,
) -> dict[str, object]:
    required = policy["required_lanes"]
    timed_required = [name for name in required if name != "noise_control"]
    manifest_issues = []
    actual = set(lanes) | ({"noise_control"} if noise else set())
    missing = sorted(set(required) - actual)
    unexpected = sorted(actual - set(required))
    if missing or unexpected:
        manifest_issues.append("lane manifest differs from policy required lanes")
    lane_results = {}
    for name in timed_required:
        if name not in lanes:
            continue
        metrics, issues = _lane_metrics(name, lanes[name], policy["workload_scopes"][name], policy)
        lane_results[name] = {
            "metrics": metrics,
            "issues": issues,
            "status": "PASS" if not issues else "NOT_COMPARABLE",
        }
    noise_issues = _noise_issues(noise, policy) if noise else ["noise-control lane is missing"]
    noise_values = noise.get("noise_control", {}) if isinstance(noise, dict) else {}
    lane_results["noise_control"] = {
        "metrics": {
            key: noise_values.get(key)
            for key in (
                "p95_absolute_delta_ms",
                "baseline_first_vs_last_drift_pct",
            )
        },
        "issues": noise_issues,
        "status": "PASS" if not noise_issues else "NOT_COMPARABLE",
    }
    identity_records = {**lanes, **({"noise_control": noise} if noise else {})}
    identity_issues = _suite_identity_issues(identity_records)
    identity_issues.extend(current_snapshot_issues or [])
    lane_machine = next(iter(lanes.values()), {}).get("machine", {})
    preflight_issues = _preflight_issues(preflight or {}, policy, policy_sha256, lane_machine)
    rules = []
    for rule in policy["rules"]:
        lane = lane_results.get(rule["lane"], {})
        measured = lane.get("metrics", {}).get(rule["metric"])
        if lane.get("issues") or not _finite(measured):
            status = "NOT_COMPARABLE"
        elif rule["comparison"] == "lt":
            status = "PASS" if measured < rule["max"] else "FAIL"
        else:
            status = "PASS" if measured <= rule["max"] else "FAIL"
        rules.append({**rule, "measured": measured, "status": status})
    legacy_appendix, legacy_issues = _legacy_appendix(legacy, legacy_sha256, legacy_path, policy)
    blocking = (
        manifest_issues
        or noise_issues
        or identity_issues
        or preflight_issues
        or legacy_issues
        or any(lane["issues"] for lane in lane_results.values())
        or any(rule["status"] != "PASS" for rule in rules)
    )
    return {
        "schema": SCHEMA,
        "recorded_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "policy": {
            "id": policy["policy_id"],
            "sha256": policy_sha256,
            "status": policy["status"],
            "qualification_mode": "active-v3",
        },
        "manifest": {
            "required": required,
            "missing": missing,
            "unexpected": unexpected,
            "issues": manifest_issues,
        },
        "identity": {
            "issues": identity_issues,
            "status": "PASS" if not identity_issues else "NOT_COMPARABLE",
        },
        "host_preflight": {
            "sha256": preflight_sha256,
            "evidence": preflight,
            "issues": preflight_issues,
            "status": "PASS" if not preflight_issues else "INVALID",
        },
        "noise_control": {"issues": noise_issues, "status": "PASS" if not noise_issues else "FAIL"},
        "lanes": lane_results,
        "rules": rules,
        "legacy_v2": {**legacy_appendix, "issues": legacy_issues},
        "v3_verdict": "PASS" if not blocking else "FAIL",
    }


def markdown(report: dict[str, object]) -> str:
    if report.get("fatal_errors"):
        return "\n".join(
            [
                "# Sema runtime performance policy v3 — qualification report",
                "",
                "- v3 verdict: **FAIL**",
                "",
                "## Fatal evidence errors",
                "",
                *(f"- {issue}" for issue in report["fatal_errors"]),
                "",
            ]
        )
    lines = [
        "# Sema runtime performance policy v3 — qualification report",
        "",
        f"- policy: `{report['policy']['id']}` ({report['policy']['status']})",
        f"- v3 verdict: **{report['v3_verdict']}**",
        f"- noise control: **{report['noise_control']['status']}**",
        f"- host preflight: **{report['host_preflight']['status']}**",
        "",
        "## Binding v3 rules",
        "",
        "| rule | lane | metric | measured | limit | verdict |",
        "|---|---|---|---:|---:|---|",
    ]
    for rule in report["rules"]:
        measured = "-" if rule["measured"] is None else f"{rule['measured']:.6g}"
        symbol = "<" if rule["comparison"] == "lt" else "≤"
        lines.append(
            f"| {rule['id']} | {rule['lane']} | {rule['metric']} | {measured} "
            f"| {symbol} {rule['max']} {rule['unit']} | {rule['status']} |"
        )
    legacy = report["legacy_v2"]
    lines += [
        "",
        "## Immutable v2 migration appendix",
        "",
        "**NOT REGRADED; NONBLOCKING HISTORICAL EVIDENCE.**",
        "",
        f"- file sha256: `{legacy['sha256']}`",
        f"- v2 reported verdict: **{legacy['reported_overall']}**",
        f"- treatment: `{legacy['treatment']}`",
    ]
    if report["identity"]["issues"] or report["noise_control"]["issues"]:
        lines += ["", "## Evidence issues", ""]
        for issue in report["identity"]["issues"] + report["noise_control"]["issues"]:
            lines.append(f"- {issue}")
    return "\n".join(lines) + "\n"


def parse_args() -> argparse.Namespace:
    root = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results-dir", type=Path, required=True)
    parser.add_argument("--policy", type=Path, default=root / "performance-policy-v3.json")
    parser.add_argument("--legacy-v2-results", type=Path, required=True)
    parser.add_argument("--json-out", type=Path, required=True)
    parser.add_argument("--summary-out", type=Path, required=True)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    report = {
        "schema": SCHEMA,
        "recorded_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "v3_verdict": "FAIL",
        "fatal_errors": [],
    }
    try:
        policy = validate_policy_v3.load_policy(args.policy)
        policy_issues = validate_policy_v3.validate_policy(
            policy, args.policy.parent / "gates.json", args.policy.parent / "budgets.json"
        )
        if policy_issues:
            raise ConsolidationError("; ".join(policy_issues))
        policy_sha256 = hashlib.sha256(
            validate_policy_v3._read_bounded(args.policy, validate_policy_v3.MAX_POLICY_BYTES)
        ).hexdigest()
        records = {}
        for path in sorted(args.results_dir.glob("lane-*.json")):
            record, _ = _read_json(path, MAX_RECORD_BYTES)
            name = record.get("lane")
            if not isinstance(name, str) or name in records:
                raise ConsolidationError(f"missing or duplicate lane name: {path}")
            records[name] = record
        noise = records.pop("noise_control", {})
        legacy_path = args.legacy_v2_results
        legacy, legacy_sha256 = _read_json(legacy_path, MAX_LEGACY_BYTES)
        preflight, preflight_sha256 = _read_json(
            args.results_dir / "host-preflight.json", MAX_RECORD_BYTES
        )
        current = lanelib.execution_snapshot()
        identity_records = {**records, **({"noise_control": noise} if noise else {})}
        snapshot_issues = _current_snapshot_issues(identity_records, current)
        report = consolidate(
            policy,
            policy_sha256,
            records,
            noise,
            legacy,
            legacy_sha256,
            legacy_path,
            preflight,
            preflight_sha256,
            snapshot_issues,
        )
    except (
        OSError,
        ConsolidationError,
        lanelib.LaneError,
        validate_policy_v3.PolicyError,
    ) as error:
        report["fatal_errors"] = [str(error)]
    except (AttributeError, KeyError, TypeError) as error:
        report["fatal_errors"] = [f"malformed evidence structure: {error}"]
    args.json_out.parent.mkdir(parents=True, exist_ok=True)
    args.json_out.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
    rendered = markdown(report)
    args.summary_out.parent.mkdir(parents=True, exist_ok=True)
    args.summary_out.write_text(rendered)
    print(rendered, end="")
    return 0 if report["v3_verdict"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
