import copy
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

import consolidate_v3 as v3
import lane_noise
import lanelib
import validate_policy_v3


ROOT = Path(__file__).resolve().parent


def measurement(wall: list[float], cpu: list[float]) -> dict[str, object]:
    return {"wall": lanelib.distribution(wall), "cpu": lanelib.distribution(cpu)}


def metric_record(
    policy: dict[str, object],
    name: str,
    left_wall: list[float],
    right_wall: list[float],
    left_cpu: list[float],
    right_cpu: list[float],
    protocol: str,
) -> dict[str, object]:
    left_label, right_label = v3.ARMS[name]
    if protocol == lanelib.PAIRED_RATIO_PROTOCOL:
        percentages = [
            (right / left - 1.0) * 100.0 for left, right in zip(left_wall, right_wall, strict=True)
        ]
        percent_summary = lanelib.distribution(percentages)
        median_pct = percent_summary["median_ms"]
        p95_pct = percent_summary["p95_ms"]
    else:
        percentages = None
        left_summary = lanelib.distribution(left_wall)
        right_summary = lanelib.distribution(right_wall)
        median_pct = (right_summary["median_ms"] / left_summary["median_ms"] - 1) * 100
        p95_pct = (right_summary["p95_ms"] / left_summary["p95_ms"] - 1) * 100
    deltas = [right - left for left, right in zip(left_wall, right_wall, strict=True)]
    delta_summary = lanelib.distribution(deltas)
    overhead = {
        "protocol": protocol,
        "median_overhead_pct": median_pct,
        "p95_overhead_pct": p95_pct,
    }
    if percentages is not None:
        overhead["paired_samples_pct"] = percentages
    if name in v3.SIGNED_LANES:
        overhead.update(
            {
                "paired_samples_delta_ms": deltas,
                "median_signed_delta_ms": delta_summary["median_ms"],
                "p95_signed_delta_ms": delta_summary["p95_ms"],
            }
        )
    scope = policy["workload_scopes"][name]
    return {
        "schema": lanelib.LANE_SCHEMA,
        "evidence_generation": "post-repair/v2",
        "lane": name,
        "samples": 60,
        "warmups": 3,
        "journal_level": scope["trace_level"],
        "workload_fingerprint_sha256": scope["workload_fingerprint_sha256"],
        "protocol_config": {
            "lane": name,
            "samples": 60,
            "warmups": 3,
            "config": {"trace_level": scope["trace_level"]},
        },
        "measurements": {
            left_label: measurement(left_wall, left_cpu),
            right_label: measurement(right_wall, right_cpu),
        },
        "overhead": overhead,
    }


class MetricDerivationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.policy = validate_policy_v3.load_policy(ROOT / "performance-policy-v3.json")

    def test_dense_metrics_are_derived_from_paired_wall_and_cpu_samples(self) -> None:
        record = metric_record(
            self.policy,
            "event_dense_standard",
            [10.0] * 60,
            [16.0] * 60,
            [5.0] * 60,
            [17.001] * 60,
            lanelib.MARGINAL_QUANTILE_PROTOCOL,
        )
        with (
            mock.patch.object(v3, "_protocol_scope_issues", return_value=[]),
            mock.patch.object(v3, "_identity_issues", return_value=[]),
            mock.patch.object(v3, "_artifact_issues", return_value=[]),
        ):
            metrics, issues = v3._lane_metrics(
                "event_dense_standard",
                record,
                self.policy["workload_scopes"]["event_dense_standard"],
                self.policy,
            )
        self.assertEqual(issues, [])
        self.assertEqual(metrics["median_wall_delta_ns_per_observation"], 500.0)
        self.assertAlmostEqual(metrics["median_cpu_delta_ns_per_public_effect_record"], 500.0)
        self.assertAlmostEqual(metrics["p95_cpu_delta_ns_per_public_effect_record"], 500.0)

    def test_short_lane_signed_delta_is_recomputed_and_tamper_rejected(self) -> None:
        record = metric_record(
            self.policy,
            "model_seam_audit",
            [50.0] * 60,
            [56.0] * 60,
            [10.0] * 60,
            [11.0] * 60,
            lanelib.PAIRED_RATIO_PROTOCOL,
        )
        with (
            mock.patch.object(v3, "_protocol_scope_issues", return_value=[]),
            mock.patch.object(v3, "_identity_issues", return_value=[]),
            mock.patch.object(v3, "_artifact_issues", return_value=[]),
        ):
            metrics, issues = v3._lane_metrics(
                "model_seam_audit",
                record,
                self.policy["workload_scopes"]["model_seam_audit"],
                self.policy,
            )
            record["overhead"]["p95_signed_delta_ms"] = 0.0
            _, tampered = v3._lane_metrics(
                "model_seam_audit",
                record,
                self.policy["workload_scopes"]["model_seam_audit"],
                self.policy,
            )
        self.assertEqual(metrics["p95_signed_delta_ms"], 6.0)
        self.assertEqual(issues, [])
        self.assertIn("signed wall-delta evidence mismatch", tampered)


class DebugAndNoiseEvidenceTests(unittest.TestCase):
    def test_debug_classes_and_overlap_are_recomputed_fail_closed(self) -> None:
        classes = {name: lanelib.distribution([1.0, 2.0]) for name in v3.HTTP_CLASSES}
        pairs = [
            {
                "index": index,
                "reader_ready_before_child": True,
                "load_started_before_child": True,
                "first_read_measured_before_child": True,
                "reader_active_at_child_start": True,
                "measured_read_started_during_child": True,
                "first_read_lead_ms": 0.1,
                "overlap_ms": 0.5,
            }
            for index in range(60)
        ]
        record = {
            "measurements": {"http_read_classes": classes},
            "http_class_sample_counts": {name: 2 for name in v3.HTTP_CLASSES},
            "http_reads_completed": 9,
            "reader_child_overlap": {
                "pairs": pairs,
                "pairs_validated": 60,
                "pairs_sha256": lanelib.digest_json(pairs),
            },
        }
        self.assertEqual(v3._debug_issues(record, 60, 9), [])
        pairs[0]["measured_read_started_during_child"] = False
        record["reader_child_overlap"]["pairs_sha256"] = lanelib.digest_json(pairs)
        self.assertIn("debug overlap pair 0 is invalid", v3._debug_issues(record, 60, 9))

    def test_noise_raw_samples_thresholds_and_artifacts_are_verified(self) -> None:
        policy = copy.deepcopy(validate_policy_v3.load_policy(ROOT / "performance-policy-v3.json"))
        workload_fingerprint = lanelib.digest_json({})
        policy["workload_scopes"]["noise_control"]["workload_fingerprint_sha256"] = (
            workload_fingerprint
        )
        arm_a = [50.0] * 60
        arm_b = [51.0] * 60
        metrics = lane_noise.noise_metrics(arm_a, arm_b)
        artifact = {"events": 1, "bytes": 1}
        pairs = [{"index": index, "arm_a": artifact, "arm_b": artifact} for index in range(60)]
        record = {
            "schema": lanelib.LANE_SCHEMA,
            "evidence_generation": "post-repair/v2",
            "lane": "noise_control",
            "samples": 60,
            "warmups": 3,
            "protocol_config": lanelib.protocol_config(
                "noise_control",
                "balanced-aa-signed-delta/v1",
                "tree-walker-aa",
                3,
                60,
                {"journal_level": "standard"},
            ),
            "workload_files": {},
            "workload_fingerprint_sha256": workload_fingerprint,
            "measurements": {
                "arm_a": measurement(arm_a, [5.0] * 60),
                "arm_b": measurement(arm_b, [5.0] * 60),
            },
            "noise_control": metrics,
            "thresholds": {
                "p95_absolute_delta_ms_lte": 2.0,
                "baseline_first_vs_last_drift_pct_lte": 2.0,
            },
            "identity_checks": {
                "artifact_pairs": pairs,
                "artifact_pairs_validated": 60,
                "artifact_pairs_sha256": lanelib.digest_json(pairs),
            },
            "gate_passed": True,
        }
        with mock.patch.object(v3, "_identity_issues", return_value=[]):
            self.assertEqual(v3._noise_issues(record, policy), [])
            record["noise_control"]["p95_absolute_delta_ms"] = 0.0
            issues = v3._noise_issues(record, policy)
        self.assertIn("noise metric mismatch: p95_absolute_delta_ms", issues)


class ConsolidatedVerdictTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.policy = validate_policy_v3.load_policy(ROOT / "performance-policy-v3.json")

    def legacy(self, overall: str = "FAIL") -> dict[str, object]:
        return {
            "schema": "sema.runtime-tracing-consolidated/v1",
            "overall": overall,
            "recorded_at_utc": "2026-01-01T00:00:00Z",
            "gate_spec": {"sha256": self.policy["supersedes"]["gates"]["sha256"]},
            "budgets": {"sha256": self.policy["supersedes"]["budgets"]["sha256"]},
        }

    def test_exact_manifest_rules_and_nonblocking_v2_appendix(self) -> None:
        lanes = {
            name: {"lane": name}
            for name in self.policy["required_lanes"]
            if name != "noise_control"
        }

        def passing(name, _record, _scope, _policy):
            metrics = {rule["metric"]: 0.0 for rule in self.policy["rules"] if rule["lane"] == name}
            return metrics, []

        with (
            mock.patch.object(v3, "_lane_metrics", side_effect=passing),
            mock.patch.object(v3, "_noise_issues", return_value=[]),
            mock.patch.object(v3, "_suite_identity_issues", return_value=[]),
            mock.patch.object(v3, "_preflight_issues", return_value=[]),
        ):
            report = v3.consolidate(
                self.policy,
                "a" * 64,
                lanes,
                {
                    "lane": "noise_control",
                    "noise_control": {
                        "p95_absolute_delta_ms": 0.0,
                        "baseline_first_vs_last_drift_pct": 0.0,
                    },
                },
                self.legacy("FAIL"),
                "b" * 64,
                Path("legacy.json"),
                {},
                "c" * 64,
            )
            missing = copy.deepcopy(lanes)
            missing.pop("debug_web_serving")
            failed = v3.consolidate(
                self.policy,
                "a" * 64,
                missing,
                {
                    "lane": "noise_control",
                    "noise_control": {
                        "p95_absolute_delta_ms": 0.0,
                        "baseline_first_vs_last_drift_pct": 0.0,
                    },
                },
                self.legacy("PASS"),
                "b" * 64,
                Path("legacy.json"),
                {},
                "c" * 64,
            )
        self.assertEqual(report["v3_verdict"], "PASS")
        self.assertEqual(report["legacy_v2"]["reported_overall"], "FAIL")
        self.assertFalse(report["legacy_v2"]["regraded"])
        self.assertEqual(failed["v3_verdict"], "FAIL")
        self.assertEqual(failed["manifest"]["missing"], ["debug_web_serving"])

    def test_runner_cli_contract_is_fixed(self) -> None:
        argv = [
            "consolidate_v3.py",
            "--results-dir",
            "results",
            "--policy",
            "policy.json",
            "--legacy-v2-results",
            "legacy.json",
            "--json-out",
            "v3.json",
            "--summary-out",
            "v3.md",
        ]
        with mock.patch.object(sys, "argv", argv):
            args = v3.parse_args()
        self.assertEqual(args.legacy_v2_results, Path("legacy.json"))
        self.assertEqual(args.json_out, Path("v3.json"))
        self.assertEqual(args.summary_out, Path("v3.md"))

    def test_malformed_lane_still_emits_failure_artifacts(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            results = root / "results"
            results.mkdir()
            (results / "lane-bad.json").write_text("{")
            legacy = root / "legacy.json"
            legacy.write_text("{}")
            json_out = root / "v3.json"
            summary_out = root / "v3.md"
            argv = [
                "consolidate_v3.py",
                "--results-dir",
                str(results),
                "--policy",
                str(ROOT / "performance-policy-v3.json"),
                "--legacy-v2-results",
                str(legacy),
                "--json-out",
                str(json_out),
                "--summary-out",
                str(summary_out),
            ]
            with mock.patch.object(sys, "argv", argv):
                status = v3.main()
            report = v3.json.loads(json_out.read_text())
            summary = summary_out.read_text()

        self.assertEqual(status, 1)
        self.assertEqual(report["v3_verdict"], "FAIL")
        self.assertTrue(report["fatal_errors"])
        self.assertIn("Fatal evidence errors", summary)

    def test_invalid_preflight_without_lanes_emits_structured_failure(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            results = root / "results"
            results.mkdir()
            (results / "host-preflight.json").write_text(
                v3.json.dumps({"status": "INVALID", "issues": ["host busy"]})
            )
            legacy = root / "legacy.json"
            legacy.write_text(v3.json.dumps(self.legacy()))
            json_out = root / "v3.json"
            summary_out = root / "v3.md"
            argv = [
                "consolidate_v3.py",
                "--results-dir",
                str(results),
                "--policy",
                str(ROOT / "performance-policy-v3.json"),
                "--legacy-v2-results",
                str(legacy),
                "--json-out",
                str(json_out),
                "--summary-out",
                str(summary_out),
            ]
            with (
                mock.patch.object(sys, "argv", argv),
                mock.patch.object(v3.lanelib, "execution_snapshot", return_value={}),
                mock.patch.object(v3, "_current_snapshot_issues", return_value=[]),
            ):
                status = v3.main()
            report = v3.json.loads(json_out.read_text())

        self.assertEqual(status, 1)
        self.assertEqual(report["host_preflight"]["status"], "INVALID")
        self.assertEqual(report["manifest"]["missing"], sorted(self.policy["required_lanes"]))
        self.assertEqual(report["noise_control"]["issues"], ["noise-control lane is missing"])
        self.assertNotIn("fatal_errors", report)

    def test_host_preflight_is_bound_to_policy_and_recomputed(self) -> None:
        commands = {
            name: {"returncode": 0, "output": "", "error": None}
            for name in (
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
            )
        }
        evidence = {
            "schema": v3.host_preflight_v3.SCHEMA,
            "status": "PASS",
            "policy_sha256": "a" * 64,
            "issues": [],
            "host": {
                "recorded_at_epoch_s": 1.0,
                "system": "Darwin",
                "architecture": "arm64",
                "hardware_model": "Mac14,6",
                "os_product_version": "15.5",
                "os_build_version": "24F74",
                "identity_sha256": "",
                "logical_cpus": 16,
                "load_average_1m": 0.1,
                "load_per_logical_cpu_1m": 0.01,
                "commands": commands,
            },
        }
        identity = {
            key: evidence["host"][key]
            for key in (
                "system",
                "architecture",
                "hardware_model",
                "os_product_version",
                "os_build_version",
            )
        }
        evidence["host"]["identity_sha256"] = v3.hashlib.sha256(
            v3.host_preflight_v3.canonical_json(identity).encode()
        ).hexdigest()
        with mock.patch.object(v3.host_preflight_v3, "evaluate_host", return_value=[]):
            self.assertEqual(v3._preflight_issues(evidence, self.policy, "a" * 64), [])
            evidence["status"] = "INVALID"
            self.assertIn(
                "host preflight is INVALID",
                v3._preflight_issues(evidence, self.policy, "a" * 64),
            )

    def test_unreviewed_measurement_harness_is_rejected(self) -> None:
        harness = {"files": {"producer.py": "a" * 64}, "complete": True}
        harness["fingerprint_sha256"] = lanelib.digest_json(harness)
        record = {
            "machine": {
                "system": "Darwin",
                "uname_machine": "arm64",
                "driver_architecture": "arm64",
            },
            "source": {
                "identity_sha256": "b" * 64,
                "content_identity": {"complete": True},
            },
            "measurement_harness": harness,
            "evidence_snapshot": {},
        }
        self.assertIn(
            "measurement harness is not the reviewed v3 producer set",
            v3._identity_issues(record),
        )

    def test_wrong_typed_toolchain_is_rejected_without_exception(self) -> None:
        records = {
            "first": {"toolchain": None, "evidence_snapshot": None},
            "second": {"toolchain": [], "evidence_snapshot": {}},
        }

        issues = v3._suite_identity_issues(records)

        self.assertIn("cross-lane toolchain identity is missing", issues)
        self.assertIn("cross-lane toolchain identity is missing: second", issues)
        self.assertIn("cross-lane private snapshot identity mismatch", issues)


if __name__ == "__main__":
    unittest.main()
