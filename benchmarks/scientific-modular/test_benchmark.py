#!/usr/bin/env python3
"""Adversarial qualification tests for the modular scientific harness."""

from __future__ import annotations

import copy
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

import benchmark


class ModularEvidenceTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.manifest = json.loads(benchmark.MANIFEST_PATH.read_text(encoding="utf-8"))
        cls.protocol = json.loads(benchmark.PROTOCOL_PATH.read_text(encoding="utf-8"))

    def test_scientific_binary_preflight_is_independent_and_fail_closed(self) -> None:
        self.assertEqual(
            benchmark.require_scientific_binary(Path(sys.executable)),
            Path(sys.executable).resolve(),
        )
        with tempfile.TemporaryDirectory() as temporary:
            candidate = Path(temporary) / "sema"
            candidate.write_text("not executable", encoding="utf-8")
            candidate.chmod(0o600)
            with self.assertRaisesRegex(benchmark.EvidenceError, "not executable"):
                benchmark.require_scientific_binary(candidate)
            candidate.chmod(0o700)
            self.assertEqual(benchmark.require_scientific_binary(candidate), candidate.resolve())
            os.unlink(candidate)
            with self.assertRaisesRegex(benchmark.EvidenceError, "not executable"):
                benchmark.require_scientific_binary(candidate)

    def platform(self, platform_id: str = "macos-arm64", digit: str = "6") -> dict:
        mapping = self.manifest["platforms"][platform_id]
        return {
            "platform": platform_id,
            **mapping,
            "binary_sha256": digit * 64,
            "result": "PASS",
        }

    def identity(self, platform_id: str = "macos-arm64", digit: str = "6") -> dict:
        return {
            "source_sha256": "1" * 64,
            "tree_sha256": "2" * 64,
            "commit_sha": "3" * 40,
            "protocol_sha256": self.manifest["protocol_sha256"],
            "test_sha256": "5" * 64,
            "manifest_sha256": benchmark.lanelib.digest_file(benchmark.MANIFEST_PATH),
            "platform": self.platform(platform_id, digit),
        }

    def measurements(self) -> dict:
        artifact_runs = {}
        for arm in benchmark.ARMS:
            level = "standard" if arm.endswith("standard") else "off"
            artifact = copy.deepcopy(self.manifest["artifacts"][level])
            if level == "standard":
                artifact["bytes"] = 1
            semantic = benchmark.validate_artifact(artifact, level, self.manifest)
            artifact_runs[arm] = [
                {"run": f"run-{index}", "artifact": artifact, "semantic_sha256": semantic}
                for index in range(34)
            ]
        rejections = {}
        for name, expected in self.manifest["rejections"].items():
            rejections[name] = {
                engine: {
                    **expected,
                    "returncode": 1,
                    "output_sha256": "9" * 64,
                    "panic": False,
                }
                for engine in ("tree", "vm")
            }
        return {
            "check": {"samples_ms": [1.0] * 30},
            "first_run": {arm: {} for arm in benchmark.ARMS},
            "warm": {arm: {} for arm in benchmark.ARMS},
            "trace_overhead": {"tree": {}, "vm": {}},
            "tagged_output_sha256": "8" * 64,
            "artifact_runs": artifact_runs,
            "rejections": rejections,
        }

    def bundle(self, platform_id: str = "macos-arm64", digit: str = "6") -> tuple[dict, bytes]:
        identity = self.identity(platform_id, digit)
        report = {
            "schema": benchmark.QUALIFYING_REPORT_SCHEMA,
            "operation_id": benchmark.OPERATION_ID,
            "result": "PASS",
            "qualifying": True,
            "manifest_sha256": identity["manifest_sha256"],
            "manifest": self.manifest,
            "protocol_sha256": identity["protocol_sha256"],
            "protocol": self.protocol,
            "identity": identity,
            "machine": {"platform": platform_id},
            "toolchain": {"binary": digit * 64},
            "measurements": self.measurements(),
            "phase_results": {phase: "PASS" for phase in self.manifest["phases"]},
            "failures": [],
        }
        raw = benchmark.canonical_bytes(report)
        shard = {
            "schema": benchmark.SHARD_SCHEMA,
            "operation_id": benchmark.OPERATION_ID,
            "result": "PASS",
            "source_sha256": identity["source_sha256"],
            "tree_sha256": identity["tree_sha256"],
            "commit_sha": identity["commit_sha"],
            "protocol_sha256": identity["protocol_sha256"],
            "test_sha256": identity["test_sha256"],
            "manifest_sha256": identity["manifest_sha256"],
            "report_sha256": benchmark.raw_sha256(raw),
            "platform": identity["platform"],
        }
        return shard, raw

    def current(self, bundles: list[tuple[dict, bytes]]) -> dict:
        first = bundles[0][0]
        return {
            field: first[field]
            for field in (
                "source_sha256",
                "tree_sha256",
                "commit_sha",
                "protocol_sha256",
                "test_sha256",
                "manifest_sha256",
            )
        } | {"platforms": {shard["platform"]["platform"]: shard["platform"] for shard, _ in bundles}}

    def test_defaults_qualify_but_any_override_is_diagnostic(self) -> None:
        protocol, _, qualifying = benchmark.load_configuration(None, None)
        self.assertTrue(qualifying)
        self.assertEqual((protocol["warmups"], protocol["samples"]), (3, 30))
        diagnostic, _, qualifying = benchmark.load_configuration(0, 3)
        self.assertFalse(qualifying)
        self.assertEqual((diagnostic["warmups"], diagnostic["samples"]), (0, 3))
        shard, raw = self.bundle()
        self.assertEqual(
            benchmark.validate_shard(shard, raw, self.manifest, self.identity()), []
        )
        report = json.loads(raw)
        report["schema"] = benchmark.DIAGNOSTIC_REPORT_SCHEMA
        report["qualifying"] = False
        report["result"] = "DIAGNOSTIC_PASS"
        diagnostic_raw = benchmark.canonical_bytes(report)
        shard["report_sha256"] = benchmark.raw_sha256(diagnostic_raw)
        self.assertIn(
            "report is not qualifying",
            benchmark.validate_shard(shard, diagnostic_raw, self.manifest, self.identity()),
        )
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "evidence.json"
            output.write_text('{"result":"PASS"}', encoding="utf-8")
            benchmark.tombstone(output)
            self.assertFalse(output.exists())
            self.assertEqual(output.with_name("evidence.json.stale").read_text(), '{"result":"PASS"}')

    def test_binary_formats_bind_the_claimed_architecture(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            binary = Path(temporary) / "binary"
            binary.write_bytes(b"\xcf\xfa\xed\xfe" + (0x0100000C).to_bytes(4, "little"))
            self.assertEqual(benchmark.native_binary_format(binary, "aarch64-apple-darwin"), "mach-o-arm64")
            binary.write_bytes(b"\xcf\xfa\xed\xfe" + (0x01000007).to_bytes(4, "little"))
            with self.assertRaisesRegex(benchmark.EvidenceError, "does not match"):
                benchmark.native_binary_format(binary, "aarch64-apple-darwin")

            elf = bytearray(20)
            elf[:6] = b"\x7fELF\x02\x01"
            elf[18:20] = (62).to_bytes(2, "little")
            binary.write_bytes(elf)
            self.assertEqual(benchmark.native_binary_format(binary, "x86_64-unknown-linux-gnu"), "elf-x86_64")
            elf[18:20] = (183).to_bytes(2, "little")
            binary.write_bytes(elf)
            with self.assertRaisesRegex(benchmark.EvidenceError, "does not match"):
                benchmark.native_binary_format(binary, "x86_64-unknown-linux-gnu")

            pe = bytearray(70)
            pe[:2] = b"MZ"
            pe[60:64] = (64).to_bytes(4, "little")
            pe[64:68] = b"PE\0\0"
            pe[68:70] = (0x8664).to_bytes(2, "little")
            binary.write_bytes(pe)
            self.assertEqual(benchmark.native_binary_format(binary, "x86_64-pc-windows-msvc"), "pe-x86_64")
            pe[68:70] = (0xAA64).to_bytes(2, "little")
            binary.write_bytes(pe)
            with self.assertRaisesRegex(benchmark.EvidenceError, "does not match"):
                benchmark.native_binary_format(binary, "x86_64-pc-windows-msvc")

    def test_output_artifact_and_structured_rejection_contracts_fail_closed(self) -> None:
        expected = benchmark.expected_tagged_values(self.manifest)
        stdout = json.dumps(expected, separators=(",", ":"), sort_keys=True) + "\n"
        benchmark.parse_tagged_stdout(stdout, self.manifest)
        for bad in (
            stdout + "extra\n",
            json.dumps(expected[:-1]) + "\n",
            json.dumps(list(reversed(expected))) + "\n",
            json.dumps([{**expected[0], "$sema.codec": 2}, *expected[1:]]) + "\n",
        ):
            with self.assertRaises(benchmark.EvidenceError):
                benchmark.parse_tagged_stdout(bad, self.manifest)
        benchmark.validate_artifact(copy.deepcopy(self.manifest["artifacts"]["off"]), "off", self.manifest)
        standard = {**self.manifest["artifacts"]["standard"], "bytes": 1}
        benchmark.validate_artifact(standard, "standard", self.manifest)
        with self.assertRaises(benchmark.EvidenceError):
            benchmark.validate_artifact({**standard, "events": 3}, "standard", self.manifest)
        error = "[sema] uncaught error — self-repair packet:\n\n## Error\n\n**TypeError** — modint value must be an exact integer [main.sema:2:12]\n"
        parsed_error = benchmark.parse_structured_error(error)
        self.assertEqual(parsed_error["kind"], "TypeError")
        self.assertEqual(parsed_error["stage"], "runtime-self-repair")
        expected_error = self.manifest["rejections"]["tensor"]
        self.assertTrue(benchmark.rejection_matches({**parsed_error, "message": "additional diagnostic context"}, expected_error))
        self.assertFalse(benchmark.rejection_matches({**parsed_error, "kind": "ShapeError"}, expected_error))
        self.assertFalse(benchmark.rejection_matches({**parsed_error, "stage": "static-check"}, expected_error))
        self.assertFalse(benchmark.rejection_matches(parsed_error, {}))
        with self.assertRaises(benchmark.EvidenceError):
            benchmark.parse_structured_error(error + "panic: bad")

    def test_missing_failing_stale_and_report_digest_evidence_is_rejected(self) -> None:
        shard, raw = self.bundle()
        missing = copy.deepcopy(shard)
        del missing["test_sha256"]
        self.assertTrue(benchmark.validate_shard(missing, raw, self.manifest, self.identity()))
        failing = json.loads(raw)
        failing["result"] = "FAIL"
        failing["failures"] = ["budget"]
        failing_raw = benchmark.canonical_bytes(failing)
        shard["report_sha256"] = benchmark.raw_sha256(failing_raw)
        self.assertIn(
            "report must be a failure-free PASS",
            benchmark.validate_shard(shard, failing_raw, self.manifest, self.identity()),
        )
        shard, raw = self.bundle()
        shard["report_sha256"] = "9" * 64
        self.assertIn(
            "report digest mismatch",
            benchmark.validate_shard(shard, raw, self.manifest, self.identity()),
        )
        for field in ("source_sha256", "tree_sha256", "protocol_sha256", "test_sha256"):
            stale, raw = self.bundle()
            stale[field] = "9" * 64
            self.assertIn(
                f"stale {field}",
                benchmark.validate_shard(stale, raw, self.manifest, self.identity()),
            )

    def test_real_reports_aggregate_to_exact_internal_three_platform_matrix(self) -> None:
        ids = list(self.manifest["platforms"])
        bundles = [self.bundle(platform_id, str(index + 6)) for index, platform_id in enumerate(ids)]
        document = benchmark.aggregate_shards(bundles, self.manifest, self.current(bundles))
        self.assertEqual(document["schema"], benchmark.FINAL_SCHEMA)
        self.assertEqual(document["operation_id"], benchmark.OPERATION_ID)
        self.assertEqual(document["result"], "PASS")
        self.assertEqual(
            [platform["platform"] for platform in document["platforms"]], sorted(ids)
        )

    def test_aggregator_rejects_missing_duplicate_mixed_mapping_and_stale_current(self) -> None:
        ids = list(self.manifest["platforms"])
        bundles = [self.bundle(platform_id, str(index + 6)) for index, platform_id in enumerate(ids)]
        current = self.current(bundles)
        with self.assertRaisesRegex(benchmark.EvidenceError, "exactly once"):
            benchmark.aggregate_shards(bundles[:-1], self.manifest, current)
        duplicate = [bundles[0], bundles[1], copy.deepcopy(bundles[1])]
        with self.assertRaises(benchmark.EvidenceError):
            benchmark.aggregate_shards(duplicate, self.manifest, current)
        mixed = copy.deepcopy(bundles)
        mixed[-1][0]["source_sha256"] = "9" * 64
        with self.assertRaises(benchmark.EvidenceError):
            benchmark.aggregate_shards(mixed, self.manifest, current)
        wrong_mapping = copy.deepcopy(bundles)
        wrong_mapping[0][0]["platform"]["runner"] = "synthetic"
        with self.assertRaisesRegex(benchmark.EvidenceError, "mapping"):
            benchmark.aggregate_shards(wrong_mapping, self.manifest, current)
        stale = copy.deepcopy(current)
        stale["tree_sha256"] = "9" * 64
        with self.assertRaisesRegex(benchmark.EvidenceError, "stale tree_sha256"):
            benchmark.aggregate_shards(bundles, self.manifest, stale)


if __name__ == "__main__":
    unittest.main()
