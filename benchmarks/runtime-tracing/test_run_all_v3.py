import unittest
from pathlib import Path

import lanelib
import validate_policy_v3


ROOT = Path(__file__).resolve().parent
RUNNER = ROOT / "run-all-v3.sh"


class RunAllV3ContractTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.source = RUNNER.read_text()

    def test_runner_has_exact_policy_lane_order(self) -> None:
        names = [
            line.strip().split()[1]
            for line in self.source.splitlines()
            if line.strip().startswith("run_lane ")
        ]
        self.assertEqual(tuple(names), validate_policy_v3.REQUIRED_LANES)

    def test_outputs_and_raw_attempts_are_isolated(self) -> None:
        self.assertIn('ATTEMPT_ROOT="${OUTPUT_BENCH_DIR}/.sema/raw-v3"', self.source)
        self.assertIn('RESULTS="${RAW}/results"', self.source)
        self.assertIn('STABLE_RESULTS="${OUTPUT_BENCH_DIR}/results-v3"', self.source)
        self.assertIn('"${BENCH_DIR}/attempt_v3.py" initialize', self.source)
        self.assertIn('"${BENCH_DIR}/attempt_v3.py" finalize', self.source)
        self.assertNotIn('RESULTS="${OUTPUT_BENCH_DIR}/results"', self.source)

    def test_attempt_finalization_covers_early_failure_and_snapshot_cleanup(self) -> None:
        self.assertLess(self.source.index("trap finish_attempt EXIT"), self.source.index("== toolchain"))
        self.assertNotIn("trap cleanup_snapshot EXIT", self.source)
        self.assertIn("cleanup_snapshot", self.source[self.source.index("finish_attempt()") :])

    def test_dense_standard_omits_retired_percentage_gate(self) -> None:
        start = self.source.index("run_lane event_dense_standard")
        end = self.source.index("run_lane kernel_standard_release", start)
        self.assertNotIn("--max-p95-overhead-pct", self.source[start:end])

    def test_preflight_fail_closed_and_consolidator_contract(self) -> None:
        preflight = self.source.index("host_preflight_v3.py")
        first_lane = self.source.index("run_lane noise_control")
        self.assertLess(preflight, first_lane)
        self.assertIn('if [ "${PREFLIGHT_EXIT}" -eq 0 ]', self.source)
        self.assertIn('FAILED_LANES=" host_preflight"', self.source)
        for option in (
            "--results-dir",
            "--policy",
            "--legacy-v2-results",
            "--json-out",
            "--summary-out",
        ):
            self.assertIn(option, self.source)

    def test_selected_runner_and_legacy_evidence_are_frozen(self) -> None:
        self.assertIn("--runner run-all-v3.sh", self.source)
        self.assertIn('--legacy-v2-results "${LEGACY_V2_RESULTS}"', self.source)
        self.assertIn('--legacy-v2-results "${SNAPSHOT_LEGACY_V2_RESULTS}"', self.source)
        self.assertIn('SEMA_BENCH_RUNNER="benchmarks/runtime-tracing/run-all-v3.sh"', self.source)

    def test_v3_self_grading_files_are_not_measurement_harness_inputs(self) -> None:
        excluded = {
            "benchmarks/runtime-tracing/attempt_v3.py",
            "benchmarks/runtime-tracing/consolidate_v3.py",
            "benchmarks/runtime-tracing/performance-policy-v3.json",
            "benchmarks/runtime-tracing/validate_policy_v3.py",
            "benchmarks/runtime-tracing/test_consolidate_v3.py",
            "benchmarks/runtime-tracing/test_validate_policy_v3.py",
        }
        self.assertTrue(excluded.isdisjoint(lanelib.MEASUREMENT_HARNESS_FILES))
        self.assertTrue(excluded.issubset(lanelib.HARNESS_IDENTITY_FILES))


if __name__ == "__main__":
    unittest.main()
