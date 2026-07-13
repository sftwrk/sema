#!/usr/bin/env python3
"""Focused evidence tests for the replay-verification lane."""

import unittest

import lane_replay


class ReplayPairedEvidenceTests(unittest.TestCase):
    def test_signed_pair_deltas_and_ratio_quantiles_are_retained(self) -> None:
        metrics = lane_replay.paired_wall_metrics([100.0, 200.0, 50.0], [110.0, 180.0, 75.0])
        self.assertEqual(metrics["paired_samples_delta_ms"], [10.0, -20.0, 25.0])
        self.assertEqual(metrics["median_signed_delta_ms"], 10.0)
        self.assertEqual(metrics["p95_signed_delta_ms"], 25.0)
        for actual, expected in zip(
            metrics["paired_samples_pct"], [10.0, -10.0, 50.0], strict=True
        ):
            self.assertAlmostEqual(actual, expected)
        self.assertAlmostEqual(metrics["median_overhead_pct"], 10.0)
        self.assertAlmostEqual(metrics["p95_overhead_pct"], 50.0)
        self.assertEqual(metrics["protocol"], lane_replay.lanelib.PAIRED_RATIO_PROTOCOL)

    def test_invalid_pairs_fail_closed(self) -> None:
        invalid = [([], []), ([1.0], []), ([0.0], [1.0]), ([1.0], [float("nan")])]
        for left, right in invalid:
            with self.subTest(left=left, right=right), self.assertRaises(lane_replay.LaneError):
                lane_replay.paired_wall_metrics(left, right)


if __name__ == "__main__":
    unittest.main()
