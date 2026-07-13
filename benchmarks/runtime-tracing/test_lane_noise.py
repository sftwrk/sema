import argparse
import math
from pathlib import Path
import sys
import unittest
from unittest import mock

import lane_noise


class NoiseMetricTests(unittest.TestCase):
    def test_retains_signed_and_absolute_samples_with_nearest_rank_p95(self) -> None:
        arm_a = [10.0] * lane_noise.SAMPLES
        arm_b = [12.0] * lane_noise.SAMPLES
        metrics = lane_noise.noise_metrics(arm_a, arm_b)
        self.assertEqual(metrics["signed_delta_samples_ms"], [2.0] * 60)
        self.assertEqual(metrics["absolute_delta_samples_ms"], [2.0] * 60)
        self.assertEqual(metrics["median_signed_delta_ms"], 2.0)
        self.assertEqual(metrics["p95_absolute_delta_ms"], 2.0)
        self.assertEqual(metrics["baseline_first_vs_last_drift_pct"], 0.0)

    def test_first_half_vs_last_half_baseline_drift_is_absolute(self) -> None:
        arm_a = [10.0] * 30 + [9.0] * 30
        metrics = lane_noise.noise_metrics(arm_a, arm_a.copy())
        self.assertAlmostEqual(metrics["baseline_first_vs_last_drift_pct"], 10.0)
        passed, issues = lane_noise.grade_noise(metrics)
        self.assertFalse(passed)
        self.assertIn("baseline drift exceeds 2.0%", issues)

    def test_thresholds_are_inclusive_and_cannot_be_overridden(self) -> None:
        exact = {
            "p95_absolute_delta_ms": 2.0,
            "baseline_first_vs_last_drift_pct": 2.0,
        }
        self.assertEqual(lane_noise.grade_noise(exact), (True, []))
        over = {
            "p95_absolute_delta_ms": math.nextafter(2.0, math.inf),
            "baseline_first_vs_last_drift_pct": math.nextafter(2.0, math.inf),
        }
        passed, issues = lane_noise.grade_noise(over)
        self.assertFalse(passed)
        self.assertEqual(len(issues), 2)

    def test_requires_exact_sample_count_and_finite_positive_pairs(self) -> None:
        invalid = (
            ([1.0] * 59, [1.0] * 59),
            ([1.0] * 60, [1.0] * 59 + [0.0]),
            ([1.0] * 60, [1.0] * 59 + [math.inf]),
        )
        for arm_a, arm_b in invalid:
            with self.subTest(length=len(arm_b), tail=arm_b[-1]):
                with self.assertRaises(lane_noise.LaneError):
                    lane_noise.noise_metrics(arm_a, arm_b)

    def test_measured_order_is_exactly_balanced(self) -> None:
        orders = [lane_noise.lanelib.alternation_order(index) for index in range(60)]
        self.assertEqual(orders.count(True), 30)
        self.assertEqual(orders.count(False), 30)


class NoiseLaneContractTests(unittest.TestCase):
    def test_cli_rejects_any_protocol_other_than_exact_60_3(self) -> None:
        for option, value in (("--samples", "59"), ("--warmups", "2")):
            argv = [
                "lane_noise.py",
                "--sema",
                "/sema",
                "--workload",
                "/workload",
                option,
                value,
            ]
            with mock.patch.object(sys, "argv", argv), self.assertRaises(SystemExit):
                lane_noise.parse_args()

    def test_main_requires_private_snapshot_before_preparing_arms(self) -> None:
        args = argparse.Namespace(
            sema=Path("/sema"),
            rustc="rustc",
            cargo="cargo",
            workload=Path("/workload"),
            journal_level="standard",
            warmups=3,
            samples=60,
            json_out=None,
        )
        with (
            mock.patch.object(lane_noise, "parse_args", return_value=args),
            mock.patch.object(
                lane_noise.lanelib,
                "require_binary",
                side_effect=lane_noise.LaneError("private execution snapshot required"),
            ) as require,
            mock.patch.object(lane_noise.lanelib, "prepare_project") as prepare,
            self.assertRaisesRegex(lane_noise.LaneError, "private execution snapshot"),
        ):
            lane_noise.main()
        require.assert_called_once_with(args.sema)
        prepare.assert_not_called()


if __name__ == "__main__":
    unittest.main()
