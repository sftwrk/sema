#!/usr/bin/env python3
"""Fail-closed validator for the active runtime performance policy v3."""

import argparse
from datetime import datetime
import hashlib
import json
import math
import os
from pathlib import Path
import stat
import sys


SCHEMA = "sema.runtime-tracing-performance-policy/v3"
EXPECTED_POLICY_ID = "sha256:d60c66a32a9f9a57228bd456c7a274b7e3705fc053ae1fdd0649c1f13707f0dc"
V2_GATES_SHA256 = "f6c7faefba942046f8ca5bab9984a159253bc06764e5e8390af8ed03d54868b7"
V2_BUDGETS_SHA256 = "d2ad1a2397259d1b4631d9f3243863ea659884a73a11efa728da0ff171b456e8"
MAX_POLICY_BYTES = 256 * 1024
MAX_INPUT_BYTES = 1024 * 1024
MAX_DEPTH = 16
MAX_NODES = 5_000
MAX_MEMBERS = 128
MAX_STRING_BYTES = 4_096
REQUIRED_LANES = (
    "noise_control",
    "event_dense_audit",
    "event_dense_standard",
    "kernel_standard_release",
    "kernel_dominant_audit",
    "model_seam_audit",
    "dap_attached",
    "debug_web_serving",
    "replay_verification",
    "nojournal_binary_baseline",
)
EXPECTED_RULES = {
    "noise-p95-absolute-delta": (
        "noise_control",
        "p95_absolute_delta_ms",
        "lte",
        2.0,
        "ms",
    ),
    "noise-baseline-drift": (
        "noise_control",
        "baseline_first_vs_last_drift_pct",
        "lte",
        2.0,
        "percent",
    ),
    "kernel-standard-median": (
        "kernel_standard_release",
        "median_overhead_pct",
        "lte",
        2.0,
        "percent",
    ),
    "kernel-standard-p95": ("kernel_standard_release", "p95_overhead_pct", "lt", 5.0, "percent"),
    "dense-standard-wall": (
        "event_dense_standard",
        "median_wall_delta_ns_per_observation",
        "lte",
        500,
        "ns/observation",
    ),
    "dense-standard-cpu-median": (
        "event_dense_standard",
        "median_cpu_delta_ns_per_public_effect_record",
        "lte",
        500,
        "ns/public-effect-record",
    ),
    "dense-standard-cpu-p95": (
        "event_dense_standard",
        "p95_cpu_delta_ns_per_public_effect_record",
        "lte",
        600,
        "ns/public-effect-record",
    ),
    "dense-audit-median": ("event_dense_audit", "median_overhead_pct", "lte", 350.0, "percent"),
    "dap-median-delta": ("dap_attached", "median_signed_delta_ms", "lte", 2.0, "ms"),
    "dap-p95-delta": ("dap_attached", "p95_signed_delta_ms", "lte", 5.0, "ms"),
    "debug-web-median-delta": ("debug_web_serving", "median_signed_delta_ms", "lte", 2.0, "ms"),
    "debug-web-p95-delta": ("debug_web_serving", "p95_signed_delta_ms", "lte", 7.5, "ms"),
    "debug-health-p95": (
        "debug_web_serving",
        "http_read_classes.health.p95_ms",
        "lte",
        2.0,
        "ms",
    ),
    "debug-manifest-p95": (
        "debug_web_serving",
        "http_read_classes.manifest.p95_ms",
        "lte",
        5.0,
        "ms",
    ),
    "debug-sources-p95": (
        "debug_web_serving",
        "http_read_classes.sources.p95_ms",
        "lte",
        5.0,
        "ms",
    ),
    "debug-cold-first-page-p95": (
        "debug_web_serving",
        "http_read_classes.cold_first_page.p95_ms",
        "lte",
        25.0,
        "ms",
    ),
    "debug-warm-event-pages-p95": (
        "debug_web_serving",
        "http_read_classes.warm_event_pages.p95_ms",
        "lte",
        10.0,
        "ms",
    ),
    "model-seam-median-delta": ("model_seam_audit", "median_signed_delta_ms", "lte", 2.0, "ms"),
    "model-seam-p95-delta": ("model_seam_audit", "p95_signed_delta_ms", "lte", 6.0, "ms"),
    "replay-median-delta": ("replay_verification", "median_signed_delta_ms", "lte", 28.0, "ms"),
    "replay-p95-delta": ("replay_verification", "p95_signed_delta_ms", "lte", 35.0, "ms"),
    "kernel-audit-median": ("kernel_dominant_audit", "median_overhead_pct", "lte", 2.9, "percent"),
    "kernel-audit-p95": ("kernel_dominant_audit", "p95_overhead_pct", "lte", 9.3, "percent"),
    "nojournal-median": ("nojournal_binary_baseline", "median_overhead_pct", "lt", 1.0, "percent"),
    "nojournal-p95": ("nojournal_binary_baseline", "p95_overhead_pct", "lt", 1.0, "percent"),
}
MINIMUM_RETAINED_SAMPLES = {
    "debug-health-p95": 120,
    "debug-manifest-p95": 120,
    "debug-sources-p95": 120,
    "debug-cold-first-page-p95": 121,
    "debug-warm-event-pages-p95": 1920,
}
SCOPE_EXTRA_KEYS = {
    "noise_control": set(),
    "event_dense_audit": {
        "required_observations",
        "required_public_events",
        "required_public_bytes",
    },
    "event_dense_standard": {
        "required_observations",
        "required_public_effect_records",
        "required_public_events",
        "required_public_bytes",
        "durability",
    },
    "kernel_standard_release": {"required_observations"},
    "kernel_dominant_audit": {"required_observations"},
    "model_seam_audit": set(),
    "dap_attached": set(),
    "debug_web_serving": {"required_http_reads"},
    "replay_verification": set(),
    "nojournal_binary_baseline": {"required_public_events"},
}


class PolicyError(ValueError):
    pass


def _unique_object(pairs: list[tuple[str, object]]) -> dict[str, object]:
    value = {}
    for key, item in pairs:
        if key in value:
            raise PolicyError(f"duplicate JSON field: {key}")
        value[key] = item
    return value


def _reject_constant(value: str) -> None:
    raise PolicyError(f"non-finite JSON number: {value}")


def _read_bounded(path: Path, max_bytes: int) -> bytes:
    before = path.lstat()
    if stat.S_ISLNK(before.st_mode) or not stat.S_ISREG(before.st_mode):
        raise PolicyError(f"input must be a regular non-symlink file: {path}")
    if before.st_size > max_bytes:
        raise PolicyError(f"input exceeds {max_bytes} bytes: {path}")
    with path.open("rb") as source:
        opened = os.fstat(source.fileno())
        if (before.st_dev, before.st_ino) != (opened.st_dev, opened.st_ino):
            raise PolicyError(f"input changed while opening: {path}")
        data = source.read(max_bytes + 1)
    if len(data) > max_bytes:
        raise PolicyError(f"input grew beyond {max_bytes} bytes: {path}")
    after = path.lstat()
    if (
        stat.S_ISLNK(after.st_mode)
        or (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns)
        != (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns)
        or len(data) != opened.st_size
    ):
        raise PolicyError(f"input changed while reading: {path}")
    return data


def load_policy(path: Path) -> dict[str, object]:
    raw = _read_bounded(path, MAX_POLICY_BYTES)
    try:
        value = json.loads(
            raw.decode("utf-8"),
            object_pairs_hook=_unique_object,
            parse_constant=_reject_constant,
        )
    except (UnicodeDecodeError, json.JSONDecodeError, RecursionError, PolicyError) as error:
        raise PolicyError(f"invalid policy JSON: {error}") from error
    if not isinstance(value, dict):
        raise PolicyError("policy root must be an object")
    return value


def canonical_policy_id(policy: dict[str, object]) -> str:
    document = {key: value for key, value in policy.items() if key != "policy_id"}
    encoded = json.dumps(
        document, ensure_ascii=True, separators=(",", ":"), sort_keys=True
    ).encode()
    return f"sha256:{hashlib.sha256(encoded).hexdigest()}"


def _exact_keys(
    value: object, expected: set[str], path: str, issues: list[str]
) -> dict[str, object]:
    if not isinstance(value, dict):
        issues.append(f"{path} must be an object")
        return {}
    if set(value) != expected:
        issues.append(f"{path} fields must be exactly {sorted(expected)}")
    return value


def _is_number(value: object) -> bool:
    return not isinstance(value, bool) and isinstance(value, (int, float)) and math.isfinite(value)


def _is_sha256(value: object) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 64
        and all(character in "0123456789abcdef" for character in value)
    )


def _bounded_tree(value: object) -> list[str]:
    issues = []
    nodes = 0
    stack = [(value, 0, "policy")]
    while stack:
        item, depth, path = stack.pop()
        nodes += 1
        if nodes > MAX_NODES:
            return [f"policy exceeds {MAX_NODES} JSON nodes"]
        if depth > MAX_DEPTH:
            issues.append(f"{path} exceeds depth {MAX_DEPTH}")
            continue
        if isinstance(item, str):
            if len(item.encode("utf-8")) > MAX_STRING_BYTES:
                issues.append(f"{path} string exceeds {MAX_STRING_BYTES} bytes")
        elif isinstance(item, dict):
            if len(item) > MAX_MEMBERS:
                issues.append(f"{path} exceeds {MAX_MEMBERS} members")
            stack.extend((child, depth + 1, f"{path}.{key}") for key, child in item.items())
        elif isinstance(item, list):
            if len(item) > MAX_MEMBERS:
                issues.append(f"{path} exceeds {MAX_MEMBERS} items")
            stack.extend((child, depth + 1, f"{path}[{index}]") for index, child in enumerate(item))
        elif item is not None and not isinstance(item, (bool, int, float)):
            issues.append(f"{path} contains an unsupported value")
        elif isinstance(item, float) and not math.isfinite(item):
            issues.append(f"{path} contains a non-finite number")
    return issues


def _file_sha256(path: Path) -> str:
    return hashlib.sha256(_read_bounded(path, MAX_INPUT_BYTES)).hexdigest()


def validate_policy(policy: dict[str, object], gates_path: Path, budgets_path: Path) -> list[str]:
    issues = _bounded_tree(policy)
    top = _exact_keys(
        policy,
        {
            "schema",
            "policy_id",
            "adopted_at_utc",
            "status",
            "supersedes",
            "migration",
            "runner_class",
            "controlled_host_preconditions",
            "sample_protocol",
            "required_lanes",
            "workload_scopes",
            "rules",
        },
        "policy",
        issues,
    )
    if top.get("schema") != SCHEMA:
        issues.append("policy schema mismatch")
    if top.get("policy_id") != canonical_policy_id(top):
        issues.append("policy self-digest mismatch")
    if top.get("policy_id") != EXPECTED_POLICY_ID:
        issues.append("policy identity is not the reviewed immutable v3 document")
    try:
        datetime.strptime(str(top.get("adopted_at_utc")), "%Y-%m-%dT%H:%M:%SZ")
    except ValueError:
        issues.append("adopted_at_utc must be canonical UTC")
    if top.get("status") != "active":
        issues.append("policy must be active through the reviewed v3 runner integration")

    supersedes = _exact_keys(top.get("supersedes"), {"gates", "budgets"}, "supersedes", issues)
    for name, schema, expected_sha, path in (
        ("gates", "sema.runtime-tracing-gates/v2", V2_GATES_SHA256, gates_path),
        ("budgets", "sema.runtime-tracing-budgets/v2", V2_BUDGETS_SHA256, budgets_path),
    ):
        binding = _exact_keys(
            supersedes.get(name), {"schema", "sha256"}, f"supersedes.{name}", issues
        )
        if binding != {"schema": schema, "sha256": expected_sha}:
            issues.append(f"superseded {name} binding mismatch")
        try:
            if _file_sha256(path) != expected_sha:
                issues.append(f"superseded {name} file digest mismatch")
        except (OSError, PolicyError) as error:
            issues.append(f"cannot validate superseded {name}: {error}")

    migration = _exact_keys(
        top.get("migration"),
        {
            "policy",
            "v2_verdict_treatment",
            "legacy_reporting",
            "activation",
            "first_qualification",
            "metric_replacements",
        },
        "migration",
        issues,
    )
    expected_migration = {
        "policy": "non-retroactive-versioned-workload-scope-ruling",
        "v2_verdict_treatment": "immutable-not-regraded",
        "legacy_reporting": "legacy-v2-nonblocking-appendix",
        "activation": "integrated-via-digest-pinned-run-all-v3",
    }
    if any(migration.get(key) != value for key, value in expected_migration.items()):
        issues.append("migration contract mismatch")
    qualification = _exact_keys(
        migration.get("first_qualification"),
        {
            "complete_matrices",
            "distinct_cold_starts",
            "all_attempts_retained",
            "best_of_n_forbidden",
        },
        "migration.first_qualification",
        issues,
    )
    if qualification != {
        "complete_matrices": 2,
        "distinct_cold_starts": True,
        "all_attempts_retained": True,
        "best_of_n_forbidden": True,
    }:
        issues.append("first qualification contract mismatch")
    replacements = migration.get("metric_replacements")
    if not isinstance(replacements, list) or len(replacements) != 5:
        issues.append("metric replacement manifest must contain five entries")
    else:
        for index, replacement in enumerate(replacements):
            item = _exact_keys(
                replacement,
                {"v2", "v3", "treatment"},
                f"migration.metric_replacements[{index}]",
                issues,
            )
            if (
                item.get("treatment") != "RETIRED_METRIC_NOT_REGRADED"
                or not isinstance(item.get("v3"), list)
                or not item.get("v3")
            ):
                issues.append(f"metric replacement {index} is invalid")

    runner = _exact_keys(
        top.get("runner_class"),
        {
            "id",
            "system",
            "architecture",
            "native_required",
            "toolchain_binding",
            "other_runner_treatment",
        },
        "runner_class",
        issues,
    )
    if runner != {
        "id": "darwin-arm64-native/v1",
        "system": "Darwin",
        "architecture": "arm64",
        "native_required": True,
        "toolchain_binding": "exact-across-complete-matrix",
        "other_runner_treatment": "NOT_COMPARABLE",
    }:
        issues.append("runner class mismatch")
    host = _exact_keys(
        top.get("controlled_host_preconditions"),
        {
            "host_identity_binding",
            "toolchain_identity_binding",
            "power_source",
            "power_mode",
            "thermal_state",
            "cpu_idle_min_pct",
            "cpu_idle_window_s",
            "load_per_logical_cpu_1m_max",
            "memory_pressure",
            "swap_growth_bytes_max",
            "pageout_growth_pages_max",
            "network_scope",
            "violation_treatment",
        },
        "controlled_host_preconditions",
        issues,
    )
    if host != {
        "host_identity_binding": "exact-pinned-across-complete-matrix",
        "toolchain_identity_binding": "exact-pinned-across-complete-matrix",
        "power_source": "AC",
        "power_mode": "performance",
        "thermal_state": "nominal",
        "cpu_idle_min_pct": 90.0,
        "cpu_idle_window_s": 60,
        "load_per_logical_cpu_1m_max": 0.10,
        "memory_pressure": "normal",
        "swap_growth_bytes_max": 0,
        "pageout_growth_pages_max": 0,
        "network_scope": "loopback-only",
        "violation_treatment": "INVALID",
    }:
        issues.append("controlled host precondition contract mismatch")
    sample = _exact_keys(
        top.get("sample_protocol"),
        {
            "pairs",
            "warmup_pairs",
            "p95",
            "outliers",
            "ordering",
            "raw_samples_required",
            "signed_delta",
            "short_lane_control_median_ms_lt",
            "short_lane_p95_percentage_forbidden",
            "retry_policy",
        },
        "sample_protocol",
        issues,
    )
    expected_sample = {
        "pairs": 60,
        "warmup_pairs": 3,
        "p95": "nearest-rank",
        "outliers": "retain-all",
        "ordering": "arms-flip-every-pair",
        "raw_samples_required": ["wall_ms", "cpu_ms"],
        "signed_delta": "right-minus-left",
        "short_lane_control_median_ms_lt": 100,
        "short_lane_p95_percentage_forbidden": True,
        "retry_policy": "no-early-stop-padding-or-best-of-n",
    }
    if sample != expected_sample:
        issues.append("sample protocol mismatch")
    if top.get("required_lanes") != list(REQUIRED_LANES):
        issues.append("required lane manifest mismatch")

    scopes = _exact_keys(top.get("workload_scopes"), set(REQUIRED_LANES), "workload_scopes", issues)
    common_scope = {"class", "left_arm", "right_arm", "workload_fingerprint_sha256", "trace_level"}
    for lane in REQUIRED_LANES:
        scope = _exact_keys(
            scopes.get(lane),
            common_scope | SCOPE_EXTRA_KEYS[lane],
            f"workload_scopes.{lane}",
            issues,
        )
        if not _is_sha256(scope.get("workload_fingerprint_sha256")):
            issues.append(f"workload_scopes.{lane} fingerprint is invalid")
        if any(
            not isinstance(scope.get(key), str) or not scope.get(key)
            for key in ("class", "left_arm", "right_arm", "trace_level")
        ):
            issues.append(f"workload_scopes.{lane} string binding is invalid")

    rules = top.get("rules")
    seen = set()
    if not isinstance(rules, list) or len(rules) != len(EXPECTED_RULES):
        issues.append("rule manifest length mismatch")
    else:
        for index, rule in enumerate(rules):
            rule_id = rule.get("id") if isinstance(rule, dict) else None
            expected_fields = {
                "id",
                "lane",
                "metric",
                "comparison",
                "max",
                "unit",
                "blocking",
            }
            if rule_id in MINIMUM_RETAINED_SAMPLES:
                expected_fields.add("minimum_retained_samples")
            item = _exact_keys(
                rule,
                expected_fields,
                f"rules[{index}]",
                issues,
            )
            rule_id = item.get("id")
            if not isinstance(rule_id, str) or rule_id in seen or rule_id not in EXPECTED_RULES:
                issues.append(f"rules[{index}] id is missing, duplicate, or unknown")
                continue
            seen.add(rule_id)
            lane, metric, comparison, maximum, unit = EXPECTED_RULES[rule_id]
            if (
                item.get("lane"),
                item.get("metric"),
                item.get("comparison"),
                item.get("max"),
                item.get("unit"),
                item.get("blocking"),
            ) != (lane, metric, comparison, maximum, unit, True):
                issues.append(f"rule {rule_id} differs from the reviewed threshold")
            if not _is_number(item.get("max")):
                issues.append(f"rule {rule_id} threshold must be finite")
            minimum_samples = MINIMUM_RETAINED_SAMPLES.get(rule_id)
            if (
                minimum_samples is not None
                and item.get("minimum_retained_samples") != minimum_samples
            ):
                issues.append(f"rule {rule_id} minimum retained samples mismatch")
        if seen != set(EXPECTED_RULES):
            issues.append("rule id manifest mismatch")
    return list(dict.fromkeys(issues))


def parse_args() -> argparse.Namespace:
    root = Path(__file__).resolve().parent
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--policy", type=Path, default=root / "performance-policy-v3.json")
    parser.add_argument("--gates", type=Path, default=root / "gates.json")
    parser.add_argument("--budgets", type=Path, default=root / "budgets.json")
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    try:
        policy = load_policy(args.policy)
        issues = validate_policy(policy, args.gates, args.budgets)
    except (OSError, PolicyError) as error:
        issues = [str(error)]
    if issues:
        for issue in issues:
            print(f"policy v3: {issue}", file=sys.stderr)
        return 1
    print(f"policy v3: PASS {policy['policy_id']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
