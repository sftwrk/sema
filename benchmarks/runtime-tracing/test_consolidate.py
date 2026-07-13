#!/usr/bin/env python3
"""Evidence-integrity tests for runtime tracing consolidation."""

import copy
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import lanelib
from consolidate import (
    BUDGET_SCHEMA,
    FIXED_GATE_SPEC_SHA256,
    LEGACY_BUDGET_SHA256,
    PAIR_ARMS,
    PRESERVED_BUDGET_MAXIMA,
    binary_identity_consistent,
    build_markdown,
    budget_compatibility,
    budget_spec_issues,
    current_binary_issues,
    evaluate_budgets,
    evaluate_gates,
    evaluate_manifest,
    lane_evidence_issues,
    lane_binary_hashes,
    load_budget_spec,
    load_gate_spec,
    load_lane_records,
    suite_identity,
    threshold_status,
)


def artifact(events: int, kind_digest: str) -> dict:
    return {
        "events": events,
        "bytes": events * 10,
        "kind_sequence_sha256": kind_digest,
        "kind_counts": {} if events == 0 else {"effect": events},
        "effect_op_counts": {},
    }


def valid_lane(samples: int = 2) -> dict:
    lane = "event_dense_audit"
    workload = {"main.sema": "abc"}
    protocol = lanelib.protocol_config(
        lane,
        lanelib.MARGINAL_QUANTILE_PROTOCOL,
        "tree-walker",
        1,
        samples,
        {
            "artifact_validation": "every measured pair",
            "interleaving": "off/trace flipped every sample",
            "minimum_trace_events": 1,
            "observation_boundaries_per_run": 1,
            "required_effect_count": None,
            "required_effect_op": None,
            "trace_level": "audit",
        },
    )
    pairs = [
        {
            "index": index,
            "off": artifact(0, lanelib.digest_text("")),
            "trace": artifact(1, "trace-digest"),
        }
        for index in range(samples)
    ]
    journal_off_ms = [100.0] * samples
    trace_ms = [105.0] * samples
    journal_off = lanelib.distribution(journal_off_ms)
    trace = lanelib.distribution(trace_ms)
    return {
        "schema": lanelib.LANE_SCHEMA,
        "evidence_generation": "post-repair/v2",
        "lane": lane,
        "samples": samples,
        "warmups": 1,
        "trace_level": "audit",
        "machine": {"system": "test"},
        "toolchain": {"binary": "/tmp/sema-test", "binary_sha256": "binary"},
        "source": {
            "revision": "rev",
            "identity_sha256": "source",
            "content_identity": {"complete": True},
        },
        "measurement_harness": lanelib.measurement_harness_identity(),
        "evidence_snapshot": {
            "schema": lanelib.EVIDENCE_SNAPSHOT_SCHEMA,
            "phase": "pre-execution",
            "source_identity_sha256": "source",
            "measurement_harness_sha256": lanelib.measurement_harness_identity()[
                "fingerprint_sha256"
            ],
            "binary_sha256": {"/tmp/sema-test": "binary"},
            "binary_guards": {"/tmp/sema-test": {"inode": 1}},
            "execution_snapshot": {
                "identity_sha256": "snapshot",
                "harness_root": "/tmp/snapshot/sema",
                "manifest_path": "/tmp/snapshot/sema/snapshot.json",
                "source_root": "/tmp/source",
            },
        },
        "host_health": {
            "recorded_at_epoch_s": 1.0,
            "logical_cpus": 2,
            "load_average_1m": 1.0,
            "load_average_5m": 1.0,
            "load_average_15m": 1.0,
            "load_per_logical_cpu_1m": 0.5,
        },
        "workload_files": workload,
        "workload_fingerprint_sha256": lanelib.digest_json(workload),
        "protocol_config": protocol,
        "overhead": {
            "protocol": lanelib.MARGINAL_QUANTILE_PROTOCOL,
            "median_ratio": 1.05,
            "median_overhead_pct": 5.0,
            "p95_ratio": 1.05,
            "p95_overhead_pct": 5.0,
        },
        "measurements": {
            "journal_off": {"wall": journal_off},
            "trace": {"wall": trace},
        },
        "identity_checks": {
            "artifact_pairs": pairs,
            "artifact_pairs_sha256": lanelib.digest_json(pairs),
            "artifact_pairs_validated": samples,
        },
    }


def valid_nojournal_lane(samples: int = 2) -> dict:
    lane = valid_lane(samples)
    lane["lane"] = "nojournal_binary_baseline"
    lane["trace_level"] = "compile-time-no-journal"
    lane["protocol_config"] = lanelib.protocol_config(
        lane["lane"],
        lanelib.PAIRED_RATIO_PROTOCOL,
        "tree-walker",
        lane["warmups"],
        samples,
        {
            "artifact_validation": "every measured pair",
            "binary_arms": ["default", "sema-runtime/no-journal"],
            "interleaving": "baseline/nojournal flipped every sample",
            "minimum_trace_events": 0,
            "required_effect_count": None,
            "required_effect_op": None,
            "trace_level": "compile-time-no-journal",
        },
    )
    baseline_ms = [100.0] * samples
    nojournal_ms = [99.5] * samples
    paired_pct = [-0.5] * samples
    paired_deltas_ms = [-0.5] * samples
    paired = lanelib.distribution(paired_pct)
    paired_deltas = lanelib.distribution(paired_deltas_ms)
    pairs = [
        {
            "index": index,
            "baseline": artifact(0, lanelib.digest_text("")),
            "nojournal": artifact(0, lanelib.digest_text("")),
        }
        for index in range(samples)
    ]
    identity = {
        "binary": "/tmp/sema-default",
        "binary_file": "Mach-O 64-bit executable arm64",
        "binary_sha256": "default-sha",
        "build_profile": "release",
        "cargo": "cargo 1.0",
        "cargo_features": "default",
        "rustc": "rustc 1.0",
        "sema_version": "sema 1.0",
    }
    nojournal_identity = {
        **identity,
        "binary": "/tmp/sema-nojournal",
        "binary_sha256": "nojournal-sha",
        "cargo_features": "sema-runtime/no-journal",
    }
    lane["toolchain"] = identity
    lane["binary_pair"] = {
        "baseline": identity,
        "nojournal": nojournal_identity,
    }
    lane["evidence_snapshot"]["binary_sha256"] = {
        identity["binary"]: identity["binary_sha256"],
        nojournal_identity["binary"]: nojournal_identity["binary_sha256"],
    }
    lane["evidence_snapshot"]["binary_guards"] = {
        identity["binary"]: {"inode": 1},
        nojournal_identity["binary"]: {"inode": 2},
    }
    lane["measurements"] = {
        "baseline_binary": {"wall": lanelib.distribution(baseline_ms)},
        "nojournal_binary": {"wall": lanelib.distribution(nojournal_ms)},
    }
    lane["overhead"] = {
        "protocol": lanelib.PAIRED_RATIO_PROTOCOL,
        "median_ratio": 1.0 + paired["median_ms"] / 100.0,
        "median_overhead_pct": paired["median_ms"],
        "p95_ratio": 1.0 + paired["p95_ms"] / 100.0,
        "p95_overhead_pct": paired["p95_ms"],
        "paired_samples_pct": paired_pct,
        "paired_samples_delta_ms": paired_deltas_ms,
        "median_signed_delta_ms": paired_deltas["median_ms"],
        "p95_signed_delta_ms": paired_deltas["p95_ms"],
    }
    lane["identity_checks"] = {
        "artifact_pairs": pairs,
        "artifact_pairs_sha256": lanelib.digest_json(pairs),
        "artifact_pairs_validated": samples,
        "stdout_digests": {
            "baseline": ["stdout"] * samples,
            "nojournal": ["stdout"] * samples,
        },
    }
    lane["identity_checks"]["stdout_digests_sha256"] = lanelib.digest_json(
        lane["identity_checks"]["stdout_digests"]
    )
    return lane


def binding_for(lane: dict) -> dict:
    protocol = lane["protocol_config"]
    config = protocol["config"]
    return {
        "lane_schema": lane["schema"],
        "protocol_schema": protocol["schema"],
        "protocol_config_sha256": protocol["fingerprint_sha256"],
        "workload_fingerprint_sha256": lane["workload_fingerprint_sha256"],
        "samples": lane["samples"],
        "warmups": lane["warmups"],
        "trace_level": lane["trace_level"],
        "metric_protocol": lane["overhead"]["protocol"],
        "runtime_engine": protocol["runtime_engine"],
        "artifact_validation": config["artifact_validation"],
        "minimum_trace_events": config["minimum_trace_events"],
        "required_effect_op": config["required_effect_op"],
        "required_effect_count": config["required_effect_count"],
    }


class LaneBinaryIdentityTests(unittest.TestCase):
    def test_extracts_sorted_lane_hashes(self) -> None:
        lanes = {
            "z": {"toolchain": {"binary_sha256": "bbb"}},
            "a": {"toolchain": {"binary_sha256": "aaa"}},
        }
        self.assertEqual(lane_binary_hashes(lanes), {"a": "aaa", "z": "bbb"})

    def test_missing_hash_remains_explicit(self) -> None:
        self.assertEqual(lane_binary_hashes({"lane": {}}), {"lane": None})

    def test_identity_requires_one_present_hash(self) -> None:
        self.assertTrue(binary_identity_consistent({"a": "same", "b": "same"}))
        self.assertFalse(binary_identity_consistent({"a": "one", "b": "two"}))
        self.assertFalse(binary_identity_consistent({"a": None}))
        self.assertFalse(binary_identity_consistent({}))


class BudgetCompatibilityTests(unittest.TestCase):
    def setUp(self) -> None:
        self.lane = valid_lane()
        self.rule = {
            "lane": self.lane["lane"],
            "metric": "p95_overhead_pct",
            "max": 10.0,
            "comparison": "lte",
            "metric_protocol": self.lane["overhead"]["protocol"],
            "protocol_config_sha256": self.lane["protocol_config"]["fingerprint_sha256"],
            "workload_files": self.lane["workload_files"],
            "workload_fingerprint_sha256": self.lane["workload_fingerprint_sha256"],
            "samples": self.lane["samples"],
            "warmups": self.lane["warmups"],
        }

    def test_compatible_budget_grades(self) -> None:
        self.assertIsNone(budget_compatibility(self.rule, self.lane))
        verdict = evaluate_budgets({"rules": [self.rule]}, {self.rule["lane"]: self.lane})[0]
        self.assertEqual(verdict["status"], "PASS")

    def test_missing_or_invalid_budget_lane_is_not_comparable(self) -> None:
        missing = evaluate_budgets(
            {"rules": [{"lane": "missing", "metric": "p95_overhead_pct"}]}, {}
        )[0]
        invalid = evaluate_budgets({"rules": [{"metric": "p95_overhead_pct"}]}, {})[0]
        self.assertEqual(missing["status"], "NOT_COMPARABLE")
        self.assertEqual(invalid["status"], "NOT_COMPARABLE")

    def test_missing_legacy_metadata_is_not_comparable(self) -> None:
        rule = {
            "lane": self.lane["lane"],
            "metric": "p95_overhead_pct",
            "max": 10.0,
        }
        verdict = evaluate_budgets({"rules": [rule]}, {self.lane["lane"]: self.lane})[0]
        self.assertEqual(verdict["status"], "NOT_COMPARABLE")
        self.assertIn("protocol", verdict["reason"])

    def test_protocol_change_is_not_comparable(self) -> None:
        lane = copy.deepcopy(self.lane)
        lane["overhead"]["protocol"] = "changed/v1"
        self.assertIn("protocol changed", budget_compatibility(self.rule, lane))

    def test_workload_change_is_not_comparable(self) -> None:
        lane = {**self.lane, "workload_files": {"main.sema": "different"}}
        self.assertEqual(budget_compatibility(self.rule, lane), "workload fingerprints differ")

    def test_any_sample_or_warmup_change_is_not_comparable(self) -> None:
        fewer = {**self.lane, "samples": 1}
        more = {**self.lane, "samples": 3}
        warmups = {**self.lane, "warmups": 2}
        self.assertIn("sample count differs", budget_compatibility(self.rule, fewer))
        self.assertIn("sample count differs", budget_compatibility(self.rule, more))
        self.assertIn("warmup count differs", budget_compatibility(self.rule, warmups))


class BudgetSpecTests(unittest.TestCase):
    def setUp(self) -> None:
        self.root = Path(__file__).resolve().parent
        self.path = self.root / "budgets.json"
        self.budgets = json.loads(self.path.read_text())

    def test_checked_in_v2_budget_is_exact_and_preserves_all_maxima(self) -> None:
        self.assertEqual(budget_spec_issues(self.budgets), [])
        actual = {(rule["lane"], rule["metric"]): rule["max"] for rule in self.budgets["rules"]}
        self.assertEqual(actual, PRESERVED_BUDGET_MAXIMA)
        self.assertEqual(self.budgets["migration"]["source_sha256"], LEGACY_BUDGET_SHA256)

    def test_all_nine_protocols_are_frozen_at_sixty_pairs_three_warmups(self) -> None:
        expected = {
            "dap_attached": "6f57a07b2773c81b622ba968bd52eb79efedd3b6b86436040d4420a32ad6933c",
            "debug_web_serving": "18351c0cb0e1e17dd39b1db7282195b7caefd51f5b2e9f5042500ceb31020aa3",
            "event_dense_audit": "6cba5099cdc4bee2530fa8e8490b2cf8d00f0e6acbf2c7d20c3cc5867a8503e4",
            "event_dense_standard": "c1699012aa2d88a1d8f8ab8ad67e25daf5a0c53875bb448fba2ad49bb144640e",
            "kernel_dominant_audit": "26cd0b33b676c05888f438f8f543bf00b1a3d72fb28f034ed675559360504a6e",
            "kernel_standard_release": "8d1d4aeaa04324cb42bbf81df73c9e72621d21f4ae3d8030b79f553537910fa9",
            "model_seam_audit": "20de180d5904fdc71c818977499cad8a246a6e450add4d439774c3a9fc31e7f2",
            "nojournal_binary_baseline": "6fe39ee069ed11f3b594ef2d079432166f855e2597fb5bccb9fe750e0a921f9f",
            "replay_verification": "fc808c4c83f97671f3b4aba49d2e23d7a3cc829cfdb4016581e0a8fe0c6f2e80",
        }
        gate_spec = json.loads((self.root / "gates.json").read_text())
        bound = {
            gate["lane"]: gate["binding"]["protocol_config_sha256"] for gate in gate_spec["gates"]
        }
        bound.update(
            {rule["lane"]: rule["protocol_config_sha256"] for rule in self.budgets["rules"]}
        )
        self.assertEqual(bound, expected)
        self.assertTrue(
            all(rule["samples"] == 60 and rule["warmups"] == 3 for rule in self.budgets["rules"])
        )
        runner = (self.root / "run-all.sh").read_text()
        self.assertEqual(runner.count("--warmups 3 --samples 60"), 9)

    def test_required_dap_budget_keeps_the_short_dap_workload(self) -> None:
        dap_rules = [rule for rule in self.budgets["rules"] if rule["lane"] == "dap_attached"]
        self.assertEqual(len(dap_rules), 2)
        for rule in dap_rules:
            self.assertEqual(
                rule["workload_fingerprint_sha256"],
                "41e4c33712b7a6ee2e04ef1c66bae50be9b41702fb14ee310495afd1cb9533a1",
            )
            self.assertNotEqual(
                rule["workload_fingerprint_sha256"],
                "25852a0ade464532b1b2ac19f143616ba9157788ea7cb2d88a7e152fecdae744",
            )

    def test_budget_bindings_cannot_be_repointed_to_candidate_protocols(self) -> None:
        for field, value, message in (
            ("protocol_config_sha256", "0" * 64, "protocol binding changed"),
            ("workload_fingerprint_sha256", "1" * 64, "workload binding changed"),
            ("metric_protocol", "convenient/v1", "metric protocol changed"),
        ):
            changed = copy.deepcopy(self.budgets)
            changed["rules"][0][field] = value
            self.assertIn(message, "; ".join(budget_spec_issues(changed)))

    def test_missing_legacy_duplicate_and_nonfinite_budgets_are_blocking(self) -> None:
        legacy = copy.deepcopy(self.budgets)
        legacy["schema"] = "sema.runtime-tracing-budgets/v1"
        self.assertIn("budget schema", "; ".join(budget_spec_issues(legacy)))

        missing = copy.deepcopy(self.budgets)
        missing["rules"].pop()
        self.assertIn("missing budget rule", "; ".join(budget_spec_issues(missing)))

        duplicate = copy.deepcopy(self.budgets)
        duplicate["rules"].append(copy.deepcopy(duplicate["rules"][0]))
        self.assertIn("duplicate budget rule", "; ".join(budget_spec_issues(duplicate)))

        malformed = copy.deepcopy(self.budgets)
        malformed["rules"][0]["lane"] = []
        self.assertIn("lane/metric identity is invalid", "; ".join(budget_spec_issues(malformed)))

        nonfinite = copy.deepcopy(self.budgets)
        nonfinite["rules"][0]["max"] = float("nan")
        self.assertIn("preserved maximum changed", "; ".join(budget_spec_issues(nonfinite)))

    def test_loading_missing_or_invalid_budget_never_creates_or_rewrites_it(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            missing = Path(temporary) / "missing.json"
            _, issues, digest = load_budget_spec(missing)
            self.assertTrue(issues)
            self.assertIsNone(digest)
            self.assertFalse(missing.exists())

            invalid = Path(temporary) / "invalid.json"
            invalid.write_text("not-json")
            before = invalid.read_bytes()
            _, issues, _ = load_budget_spec(invalid)
            self.assertTrue(issues)
            self.assertEqual(invalid.read_bytes(), before)

    def test_fixed_gate_policy_is_digest_pinned_and_cannot_be_loosened(self) -> None:
        gate_path = self.root / "gates.json"
        _, issues, digest = load_gate_spec(gate_path)
        self.assertEqual(issues, [])
        self.assertEqual(digest, FIXED_GATE_SPEC_SHA256)
        with tempfile.TemporaryDirectory() as temporary:
            changed = Path(temporary) / "gates.json"
            policy = json.loads(gate_path.read_text())
            policy["gates"][0]["max"] *= 100
            changed.write_text(json.dumps(policy))
            _, issues, _ = load_gate_spec(changed)
            self.assertIn("fixed gate policy digest mismatch", issues)

    def test_candidate_diagnostics_do_not_change_preserved_verdicts(self) -> None:
        self.assertEqual(threshold_status({"comparison": "lte", "max": 10.0}, 4.54), "PASS")
        self.assertEqual(
            threshold_status({"comparison": "lte", "max": 13.3}, 11.91),
            "PASS",
        )
        self.assertEqual(threshold_status({"comparison": "lte", "max": 1.0}, 2.59), "FAIL")
        self.assertEqual(threshold_status({"comparison": "lte", "max": 1.7}, 1.57), "PASS")

    def test_nearest_rank_p95_has_tail_support_at_sixty_pairs(self) -> None:
        self.assertEqual(lanelib.distribution(list(range(12)))["p95_ms"], 11)
        self.assertEqual(lanelib.distribution(list(range(60)))["p95_ms"], 56)


class EvidenceContractTests(unittest.TestCase):
    def test_fixed_gate_bindings_match_canonical_configs(self) -> None:
        root = Path(__file__).resolve().parent
        spec = json.loads((root / "gates.json").read_text())
        gates = {gate["lane"]: gate for gate in spec["gates"]}
        event_files = [root / "workload/src/main.sema", root / "workload/sema.toml"]
        kernel_files = [
            root / "workloads/kernel/src/main.sema",
            root / "workloads/kernel/sema.toml",
        ]

        def workload_fingerprint(files: list[Path]) -> str:
            mapping = {
                str(path.resolve().relative_to(lanelib.SEMA_ROOT)): lanelib.digest_file(path)
                for path in files
            }
            return lanelib.digest_json(mapping)

        configs = {
            "event_dense_audit": lanelib.protocol_config(
                "event_dense_audit",
                lanelib.MARGINAL_QUANTILE_PROTOCOL,
                "tree-walker",
                3,
                60,
                {
                    "artifact_validation": "every measured pair",
                    "interleaving": "off/trace flipped every sample",
                    "minimum_trace_events": 12_000,
                    "observation_boundaries_per_run": 12_000,
                    "required_effect_count": None,
                    "required_effect_op": None,
                    "trace_level": "audit",
                },
            ),
            "event_dense_standard": lanelib.protocol_config(
                "event_dense_standard",
                lanelib.MARGINAL_QUANTILE_PROTOCOL,
                "tree-walker",
                3,
                60,
                {
                    "artifact_validation": "every measured pair",
                    "interleaving": "off/trace flipped every sample",
                    "minimum_trace_events": 12_000,
                    "observation_boundaries_per_run": 12_000,
                    "required_effect_count": None,
                    "required_effect_op": None,
                    "trace_level": "standard",
                },
            ),
            "kernel_standard_release": lanelib.protocol_config(
                "kernel_standard_release",
                lanelib.PAIRED_RATIO_PROTOCOL,
                "tree-walker",
                3,
                60,
                {
                    "artifact_validation": "every measured pair",
                    "interleaving": "off/trace flipped every sample",
                    "minimum_trace_events": 24,
                    "required_effect_count": 24,
                    "required_effect_op": "observe.record",
                    "trace_level": "standard",
                },
            ),
            "nojournal_binary_baseline": lanelib.protocol_config(
                "nojournal_binary_baseline",
                lanelib.PAIRED_RATIO_PROTOCOL,
                "tree-walker",
                3,
                60,
                {
                    "artifact_validation": "every measured pair",
                    "binary_arms": ["default", "sema-runtime/no-journal"],
                    "interleaving": "baseline/nojournal flipped every sample",
                    "minimum_trace_events": 0,
                    "required_effect_count": None,
                    "required_effect_op": None,
                    "trace_level": "compile-time-no-journal",
                },
            ),
        }
        for lane, protocol in configs.items():
            lane_gates = [gate for gate in spec["gates"] if gate["lane"] == lane]
            self.assertTrue(lane_gates)
            for gate in lane_gates:
                self.assertEqual(
                    gate["binding"]["protocol_config_sha256"],
                    protocol["fingerprint_sha256"],
                )
        self.assertEqual(
            gates["event_dense_audit"]["binding"]["workload_fingerprint_sha256"],
            workload_fingerprint(event_files),
        )
        self.assertEqual(
            gates["kernel_standard_release"]["binding"]["workload_fingerprint_sha256"],
            workload_fingerprint(kernel_files),
        )
        self.assertEqual(len(spec["required_lanes"]), 9)
        self.assertEqual(set(spec["required_lanes"]), set(PAIR_ARMS))
        nojournal_gates = [
            gate for gate in spec["gates"] if gate["lane"] == "nojournal_binary_baseline"
        ]
        self.assertEqual(
            {gate["metric"] for gate in nojournal_gates},
            {"median_overhead_pct", "p95_overhead_pct"},
        )
        for gate in nojournal_gates:
            self.assertEqual(gate["comparison"], "lt")
            self.assertEqual(gate["max"], 1.0)
            self.assertEqual(
                gate["binding"]["workload_fingerprint_sha256"],
                workload_fingerprint(kernel_files),
            )

    def test_duplicate_lane_names_are_reported(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            record = {"lane": "duplicate"}
            (root / "lane-a.json").write_text(json.dumps(record))
            (root / "lane-b.json").write_text(json.dumps(record))
            lanes, errors = load_lane_records(root)
        self.assertEqual(list(lanes), ["duplicate"])
        self.assertIn("duplicate lane name", errors[0])

    def test_valid_lane_and_exact_manifest_pass(self) -> None:
        lane = valid_lane()
        self.assertEqual(lane_evidence_issues(lane["lane"], lane), [])
        manifest = evaluate_manifest([lane["lane"]], {lane["lane"]: lane}, [])
        self.assertEqual(manifest["status"], "PASS")

    def test_missing_unexpected_and_blocked_are_blocking(self) -> None:
        lane = valid_lane()
        blocked = {**lane, "status": "blocked"}
        manifest = evaluate_manifest(
            ["event_dense_audit", "required_missing"],
            {"event_dense_audit": blocked, "unexpected": valid_lane()},
            ["duplicate lane"],
        )
        self.assertEqual(manifest["status"], "FAIL")
        self.assertEqual(manifest["missing"], ["required_missing"])
        self.assertEqual(manifest["unexpected"], ["unexpected"])
        self.assertIn("required lane is blocked", manifest["lane_issues"][lane["lane"]])

    def test_pair_mutation_is_detected(self) -> None:
        lane = valid_lane()
        lane["identity_checks"]["artifact_pairs"][1]["trace"]["events"] = 0
        issues = lane_evidence_issues(lane["lane"], lane)
        self.assertIn("artifact-pair evidence fingerprint mismatch", issues)
        self.assertIn("pair 1 trace event minimum failed", issues)

    def test_claimed_overhead_mutation_is_detected(self) -> None:
        lane = valid_lane()
        lane["overhead"]["p95_overhead_pct"] = 0.0
        self.assertIn(
            "claimed p95_overhead_pct does not match raw timings",
            lane_evidence_issues(lane["lane"], lane),
        )

    def test_missing_or_nonfinite_raw_timing_is_detected(self) -> None:
        missing = valid_lane()
        del missing["measurements"]
        self.assertIn(
            "raw timing measurements are missing",
            lane_evidence_issues(missing["lane"], missing),
        )
        nonfinite = valid_lane()
        nonfinite["measurements"]["trace"]["wall"]["samples_ms"][0] = float("nan")
        self.assertIn(
            "trace raw timings must be finite and positive",
            lane_evidence_issues(nonfinite["lane"], nonfinite),
        )

    def test_paired_overheads_are_recomputed_from_raw_pairs(self) -> None:
        lane = valid_lane()
        lane["lane"] = "kernel_standard_release"
        lane["protocol_config"] = lanelib.protocol_config(
            lane["lane"],
            lanelib.PAIRED_RATIO_PROTOCOL,
            "tree-walker",
            lane["warmups"],
            lane["samples"],
            {
                "artifact_validation": "every measured pair",
                "minimum_trace_events": 1,
                "required_effect_count": None,
                "required_effect_op": None,
            },
        )
        lane["overhead"]["protocol"] = lanelib.PAIRED_RATIO_PROTOCOL
        lane["overhead"]["paired_samples_pct"] = [5.0, 5.0]
        lane["overhead"]["paired_samples_delta_ms"] = [5.0, 5.0]
        lane["overhead"]["median_signed_delta_ms"] = 5.0
        lane["overhead"]["p95_signed_delta_ms"] = 5.0
        self.assertEqual(lane_evidence_issues(lane["lane"], lane), [])
        lane["overhead"]["paired_samples_pct"][1] = 0.0
        self.assertIn(
            "paired overhead samples do not match raw timing pairs",
            lane_evidence_issues(lane["lane"], lane),
        )

    def test_paired_wall_deltas_are_required_and_recomputed(self) -> None:
        lane = valid_nojournal_lane()
        lane["overhead"]["paired_samples_delta_ms"][1] = 0.0
        self.assertIn(
            "paired wall-delta samples do not match raw timing pairs",
            lane_evidence_issues(lane["lane"], lane),
        )
        missing_samples = valid_nojournal_lane()
        del missing_samples["overhead"]["paired_samples_delta_ms"]
        self.assertIn(
            "paired wall-delta samples do not match raw timing pairs",
            lane_evidence_issues(missing_samples["lane"], missing_samples),
        )
        missing = valid_nojournal_lane()
        del missing["overhead"]["median_signed_delta_ms"]
        self.assertIn(
            "claimed median_signed_delta_ms does not match raw timings",
            lane_evidence_issues(missing["lane"], missing),
        )
        mutated = valid_nojournal_lane()
        mutated["overhead"]["p95_signed_delta_ms"] = 0.0
        self.assertIn(
            "claimed p95_signed_delta_ms does not match raw timings",
            lane_evidence_issues(mutated["lane"], mutated),
        )

    def test_valid_nojournal_binary_lane_passes_evidence_contract(self) -> None:
        lane = valid_nojournal_lane()
        self.assertEqual(lane_evidence_issues(lane["lane"], lane), [])

    def test_nojournal_binary_identity_mutations_are_detected(self) -> None:
        same_hash = valid_nojournal_lane()
        same_hash["binary_pair"]["nojournal"]["binary_sha256"] = "default-sha"
        self.assertIn(
            "default and no-journal binary SHA-256 values must differ",
            lane_evidence_issues(same_hash["lane"], same_hash),
        )
        missing_arm = valid_nojournal_lane()
        del missing_arm["binary_pair"]["nojournal"]
        self.assertIn(
            "binary-pair arm manifest must be exactly baseline and nojournal",
            lane_evidence_issues(missing_arm["lane"], missing_arm),
        )
        mismatched_stdout = valid_nojournal_lane()
        mismatched_stdout["identity_checks"]["stdout_digests"]["nojournal"][0] = "different"
        self.assertIn(
            "binary-pair stdout identity differs or is nondeterministic",
            lane_evidence_issues(mismatched_stdout["lane"], mismatched_stdout),
        )

    def test_nojournal_artifact_and_raw_pair_mutations_are_detected(self) -> None:
        evidence = valid_nojournal_lane()
        pairs = evidence["identity_checks"]["artifact_pairs"]
        pairs[0]["nojournal"] = artifact(1, "unexpected")
        evidence["identity_checks"]["artifact_pairs_sha256"] = lanelib.digest_json(pairs)
        self.assertIn(
            "pair 0 journal-disabled binary emitted evidence",
            lane_evidence_issues(evidence["lane"], evidence),
        )
        timings = valid_nojournal_lane()
        timings["measurements"]["nojournal_binary"]["wall"]["samples_ms"][0] = 101.0
        self.assertIn(
            "nojournal_binary median_ms does not match raw timings",
            lane_evidence_issues(timings["lane"], timings),
        )

    def test_missing_nojournal_lane_is_a_hard_gate_failure(self) -> None:
        gate = {
            "name": "required",
            "lane": "nojournal_binary_baseline",
            "metric": "median_overhead_pct",
            "comparison": "lt",
            "max": 1.0,
        }
        verdict = evaluate_gates({"gates": [gate]}, {})[0]
        self.assertEqual(verdict["status"], "FAIL")
        self.assertEqual(verdict["reason"], "lane missing")

    def test_nojournal_gate_accepts_negative_and_rejects_one_percent(self) -> None:
        lane = valid_nojournal_lane()
        gate = {
            "name": "nojournal",
            "lane": lane["lane"],
            "metric": "median_overhead_pct",
            "comparison": "lt",
            "max": 1.0,
            "binding": binding_for(lane),
        }
        verdict = evaluate_gates({"gates": [gate]}, {lane["lane"]: lane})[0]
        self.assertEqual(verdict["status"], "PASS")

        boundary = valid_nojournal_lane()
        samples = [101.0] * boundary["samples"]
        paired_samples = [(value / 100.0 - 1.0) * 100.0 for value in samples]
        paired_deltas_ms = [value - 100.0 for value in samples]
        paired = lanelib.distribution(paired_samples)
        paired_deltas = lanelib.distribution(paired_deltas_ms)
        boundary["measurements"]["nojournal_binary"]["wall"] = lanelib.distribution(samples)
        boundary["overhead"].update(
            {
                "median_ratio": 1.0 + paired["median_ms"] / 100.0,
                "median_overhead_pct": paired["median_ms"],
                "p95_ratio": 1.0 + paired["p95_ms"] / 100.0,
                "p95_overhead_pct": paired["p95_ms"],
                "paired_samples_pct": paired_samples,
                "paired_samples_delta_ms": paired_deltas_ms,
                "median_signed_delta_ms": paired_deltas["median_ms"],
                "p95_signed_delta_ms": paired_deltas["p95_ms"],
            }
        )
        gate["binding"] = binding_for(boundary)
        verdict = evaluate_gates({"gates": [gate]}, {boundary["lane"]: boundary})[0]
        self.assertEqual(verdict["threshold_status"], "FAIL")
        self.assertEqual(verdict["status"], "FAIL")

    def test_generated_report_identifies_both_release_binaries(self) -> None:
        lane = valid_nojournal_lane()
        report = build_markdown(
            {
                "recorded_at_utc": "now",
                "evidence_generation": "POST_REPAIR_V2",
                "identity": {
                    "binary_consistent": False,
                    "lane_binary_sha256": {},
                    "suite": {"components": {}},
                },
                "host_health": {
                    "consolidation_snapshot": {
                        "load_average_1m": 0.0,
                        "load_average_5m": 0.0,
                        "load_average_15m": 0.0,
                        "logical_cpus": 1,
                    }
                },
                "manifest": {
                    "status": "PASS",
                    "missing": [],
                    "unexpected": [],
                    "load_errors": [],
                    "lane_issues": {},
                },
                "lanes": {},
                "lane_records": {lane["lane"]: lane},
                "gates": [],
                "budgets": {
                    "status": "PASS",
                    "schema": BUDGET_SCHEMA,
                    "sha256": "budget",
                    "issues": [],
                    "verdicts": [],
                },
                "overall": "PASS",
            }
        )
        self.assertIn("## No-journal release-binary pair", report)
        self.assertIn("`default`", report)
        self.assertIn("`sema-runtime/no-journal`", report)

    def test_missing_or_inconsistent_host_health_is_detected(self) -> None:
        missing = valid_lane()
        del missing["host_health"]
        self.assertIn(
            "host-health snapshot is missing",
            lane_evidence_issues(missing["lane"], missing),
        )
        inconsistent = valid_lane()
        inconsistent["host_health"]["load_per_logical_cpu_1m"] = 1.0
        self.assertIn(
            "host-health per-CPU load is inconsistent",
            lane_evidence_issues(inconsistent["lane"], inconsistent),
        )

    def test_per_pair_op_identity_change_is_detected(self) -> None:
        lane = valid_lane()
        pairs = lane["identity_checks"]["artifact_pairs"]
        pairs[1]["trace"]["effect_op_counts"] = {"changed.op": 1}
        lane["identity_checks"]["artifact_pairs_sha256"] = lanelib.digest_json(pairs)
        self.assertIn(
            "trace event/op identity changes across measured pairs",
            lane_evidence_issues(lane["lane"], lane),
        )

    def test_protocol_fingerprint_mutation_is_detected(self) -> None:
        lane = valid_lane()
        lane["protocol_config"]["config"]["trace_level"] = "standard"
        self.assertIn(
            "protocol-config fingerprint mismatch",
            lane_evidence_issues(lane["lane"], lane),
        )

    def test_strict_gate_rejects_exact_boundary(self) -> None:
        lane = valid_lane()
        gate = {
            "name": "strict",
            "lane": lane["lane"],
            "metric": "p95_overhead_pct",
            "comparison": "lt",
            "max": 5.0,
            "binding": binding_for(lane),
        }
        verdict = evaluate_gates({"gates": [gate]}, {lane["lane"]: lane})[0]
        self.assertEqual(verdict["threshold_status"], "FAIL")
        self.assertEqual(verdict["status"], "FAIL")

    def test_gate_binding_mutation_is_not_comparable(self) -> None:
        lane = valid_lane()
        binding = binding_for(lane)
        binding["protocol_config_sha256"] = "wrong"
        gate = {
            "name": "bound",
            "lane": lane["lane"],
            "metric": "median_overhead_pct",
            "max": 10.0,
            "binding": binding,
        }
        verdict = evaluate_gates({"gates": [gate]}, {lane["lane"]: lane})[0]
        self.assertEqual(verdict["status"], "NOT_COMPARABLE")

    def test_unreviewed_or_tampered_measurement_harness_is_rejected(self) -> None:
        tampered = valid_lane()
        tampered["measurement_harness"]["files"]["unexpected.py"] = "0" * 64
        self.assertIn(
            "measurement harness fingerprint mismatch",
            lane_evidence_issues(tampered["lane"], tampered),
        )
        unreviewed = valid_lane()
        document = {
            "files": unreviewed["measurement_harness"]["files"],
            "complete": True,
        }
        document["files"]["unexpected.py"] = "0" * 64
        unreviewed["measurement_harness"]["fingerprint_sha256"] = lanelib.digest_json(document)
        self.assertIn(
            "measurement harness is not the reviewed release harness",
            lane_evidence_issues(unreviewed["lane"], unreviewed),
        )

    def test_frozen_snapshot_and_consolidation_reject_mutation(self) -> None:
        lane = valid_lane()
        lane["evidence_snapshot"]["phase"] = "post-execution"
        self.assertIn(
            "benchmark evidence was not frozen before execution",
            lane_evidence_issues(lane["lane"], lane),
        )

        with tempfile.TemporaryDirectory() as temporary:
            binary = Path(temporary) / "sema"
            binary.write_bytes(b"first")
            lane = valid_lane()
            lane["toolchain"] = {
                "binary": str(binary),
                "binary_sha256": lanelib.digest_file(binary),
            }
            lane["evidence_snapshot"]["binary_sha256"] = {str(binary): lanelib.digest_file(binary)}
            lane["evidence_snapshot"]["binary_guards"] = {str(binary): lanelib.file_guard(binary)}
            self.assertEqual(current_binary_issues({lane["lane"]: lane}), [])
            binary.write_bytes(b"changed")
            self.assertIn(
                "changed before consolidation",
                "; ".join(current_binary_issues({lane["lane"]: lane})),
            )

    def test_full_identity_reports_component_mismatch_per_lane(self) -> None:
        first = valid_lane()
        second = copy.deepcopy(first)
        second["toolchain"]["binary_sha256"] = "other"
        identity = suite_identity({"first": first, "second": second})
        self.assertFalse(identity["consistent"])
        self.assertFalse(identity["components"]["toolchain"]["consistent"])
        self.assertIn("first", identity["per_lane"])

    def test_consolidation_source_is_bound_to_suite_identity(self) -> None:
        lane = valid_lane()
        current = {
            "revision": "rev",
            "identity_sha256": "changed-source",
            "content_identity": {"complete": True},
        }
        identity = suite_identity({lane["lane"]: lane}, current)
        self.assertFalse(identity["consistent"])
        self.assertIn("__consolidation__", identity["components"]["source"]["lane_sha256"])

    @patch.object(lanelib, "HARNESS_IDENTITY_FILES", ("harness.py",))
    @patch.object(
        lanelib,
        "_bounded_command_bytes",
        side_effect=[
            (b"tracked diff", None),
            (b"untracked.txt\0", None),
            (b"harness.py\0untracked.txt\0", None),
            (b"tracked diff", None),
            (b"untracked.txt\0", None),
            (b"harness.py\0untracked.txt\0", None),
        ],
    )
    def test_source_content_identity_tracks_untracked_content(self, *_mocks) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "harness.py").write_text("harness")
            untracked = root / "untracked.txt"
            untracked.write_text("before")
            before = lanelib.source_content_identity(root)
            untracked.write_text("after")
            after = lanelib.source_content_identity(root)
        self.assertTrue(before["complete"])
        self.assertNotEqual(before["identity_sha256"], after["identity_sha256"])

    @patch.object(lanelib, "command_output", return_value="revision")
    @patch.object(
        lanelib,
        "command_output_preserve",
        return_value=" M Cargo.lock\n?? new-file",
    )
    @patch.object(
        lanelib,
        "source_content_identity",
        return_value={"complete": True, "identity_sha256": "content"},
    )
    def test_source_porcelain_leading_status_is_preserved(self, *_mocks) -> None:
        source = lanelib.source_revision()
        self.assertEqual(source["porcelain_status"][0], " M Cargo.lock")
        self.assertEqual(source["dirty_paths"], ["Cargo.lock", "new-file"])


if __name__ == "__main__":
    unittest.main()
