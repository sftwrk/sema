import json
import threading
import time
import unittest
from unittest import mock

import lane_debug_web


class DebugWebEvidenceTests(unittest.TestCase):
    def test_reader_barrier_retains_classified_samples_and_overlap(self) -> None:
        targets = [
            ("health", "health"),
            ("manifest", "manifest"),
            ("sources", "sources"),
            ("cold_first_page", "events-first"),
            ("warm_event_pages", "events"),
        ]
        latencies: list[float] = []
        classes = {name: [] for name, _ in targets}
        digests: dict[str, set[str]] = {}
        ready = threading.Event()
        first_completed = threading.Event()
        child_launch = threading.Event()
        timing: dict[str, int] = {}

        def fake_get(url: str) -> tuple[float, bytes]:
            return float(len(latencies) + 1), url.encode()

        with mock.patch.object(lane_debug_web, "http_get", side_effect=fake_get):
            reader = threading.Thread(
                target=lane_debug_web._scripted_reads,
                args=(
                    targets,
                    5,
                    latencies,
                    classes,
                    digests,
                    ready,
                    first_completed,
                    child_launch,
                    timing,
                ),
            )
            reader.start()
            self.assertTrue(ready.wait(1))
            self.assertTrue(first_completed.wait(1))
            self.assertTrue(reader.is_alive())
            child_started_ns = time.perf_counter_ns()
            child_launch.set()
            reader.join(1)
            child_finished_ns = time.perf_counter_ns()

        self.assertFalse(reader.is_alive())
        self.assertEqual(latencies, [1.0, 2.0, 3.0, 4.0, 5.0])
        self.assertEqual(
            {name: values for name, values in classes.items()},
            {
                "health": [1.0],
                "manifest": [2.0],
                "sources": [3.0],
                "cold_first_page": [4.0],
                "warm_event_pages": [5.0],
            },
        )
        self.assertEqual(set(digests), {url for _, url in targets})
        evidence = lane_debug_web._overlap_evidence(
            timing, child_started_ns, child_finished_ns, len(latencies)
        )
        self.assertTrue(evidence["first_read_measured_before_child"])
        self.assertTrue(evidence["reader_active_at_child_start"])
        self.assertTrue(evidence["measured_read_started_during_child"])
        self.assertGreater(evidence["overlap_ms"], 0)

    def test_overlap_rejects_load_that_did_not_span_child_launch(self) -> None:
        timing = {
            "reader_ready_ns": 1,
            "load_started_ns": 2,
            "first_read_completed_ns": 3,
            "overlap_read_started_ns": 6,
            "overlap_read_completed_ns": 7,
            "reader_finished_ns": 4,
        }
        with self.assertRaisesRegex(lane_debug_web.LaneError, "overlap"):
            lane_debug_web._overlap_evidence(timing, 5, 6, 4)

    def test_signed_pair_and_http_class_summaries_retain_raw_samples(self) -> None:
        paired = lane_debug_web._paired_delta_summary([10.0, 20.0, 30.0], [11.0, 18.0, 34.0])
        self.assertEqual(paired["samples_ms"], [1.0, -2.0, 4.0])
        self.assertEqual(paired["median_ms"], 1.0)
        self.assertEqual(paired["p95_ms"], 4.0)

        classes = {
            name: [float(index), float(index + 1)]
            for index, name in enumerate(lane_debug_web.HTTP_CLASSES)
        }
        summaries = lane_debug_web._http_class_summaries(classes)
        self.assertEqual(set(summaries), set(lane_debug_web.HTTP_CLASSES))
        self.assertEqual(summaries["health"]["samples_ms"], [0.0, 1.0])
        self.assertEqual(summaries["health"]["p95_ms"], 1.0)

    def test_pagination_retains_the_genuinely_first_page_latency(self) -> None:
        page = json.dumps({"events": [{"kind": "run.start"}]}).encode()
        with mock.patch.object(lane_debug_web, "http_get", return_value=(7.5, page)):
            digest, count, first_digest, latency = lane_debug_web.paginate_events(
                "http://debug/", 1
            )

        self.assertEqual(count, 1)
        self.assertEqual(latency, 7.5)
        self.assertEqual(digest, lane_debug_web.lanelib.digest_text("run.start"))
        self.assertEqual(
            first_digest,
            lane_debug_web.lanelib.digest_text(page.decode()),
        )


if __name__ == "__main__":
    unittest.main()
