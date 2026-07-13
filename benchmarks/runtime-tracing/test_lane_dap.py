import io
import os
import subprocess
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

import lane_dap


def frame(payload: bytes = b"{}") -> bytes:
    return b"Content-Length: %d\r\n\r\n" % len(payload) + payload


class DapPairedEvidenceTests(unittest.TestCase):
    def test_signed_pair_deltas_and_ratio_quantiles_are_retained(self) -> None:
        metrics = lane_dap.paired_wall_metrics([100.0, 200.0, 50.0], [110.0, 180.0, 75.0])
        self.assertEqual(metrics["paired_samples_delta_ms"], [10.0, -20.0, 25.0])
        self.assertEqual(metrics["median_signed_delta_ms"], 10.0)
        self.assertEqual(metrics["p95_signed_delta_ms"], 25.0)
        for actual, expected in zip(
            metrics["paired_samples_pct"], [10.0, -10.0, 50.0], strict=True
        ):
            self.assertAlmostEqual(actual, expected)
        self.assertAlmostEqual(metrics["median_overhead_pct"], 10.0)
        self.assertAlmostEqual(metrics["p95_overhead_pct"], 50.0)
        self.assertEqual(metrics["protocol"], lane_dap.lanelib.PAIRED_RATIO_PROTOCOL)

    def test_invalid_pairs_fail_closed(self) -> None:
        invalid = [([], []), ([1.0], []), ([0.0], [1.0]), ([1.0], [float("nan")])]
        for left, right in invalid:
            with self.subTest(left=left, right=right), self.assertRaises(lane_dap.LaneError):
                lane_dap.paired_wall_metrics(left, right)


class DapBoundsTests(unittest.TestCase):
    def test_frame_count_and_aggregate_transcript_are_bounded(self) -> None:
        client = lane_dap.DapClient(io.BytesIO(), io.BytesIO(frame()))
        client.frames = lane_dap.DAP_SESSION_FRAME_LIMIT
        with self.assertRaisesRegex(lane_dap.LaneError, "frames"):
            client.read_frame()

        client = lane_dap.DapClient(io.BytesIO(), io.BytesIO(frame()))
        client.transcript_bytes = lane_dap.DAP_TRANSCRIPT_LIMIT - 1
        with self.assertRaisesRegex(lane_dap.LaneError, "transcript"):
            client.read_frame()

    def test_header_requires_newline_and_bounded_lines(self) -> None:
        for raw in (
            b"Content-Length: 2",
            b"X" * (lane_dap.DAP_HEADER_LINE_LIMIT + 1) + b"\n",
        ):
            with self.subTest(size=len(raw)):
                client = lane_dap.DapClient(io.BytesIO(), io.BytesIO(raw))
                with self.assertRaisesRegex(lane_dap.LaneError, "header line"):
                    client.read_frame()

    def test_header_count_and_aggregate_bytes_are_bounded(self) -> None:
        many = b"X: y\r\n" * lane_dap.DAP_HEADER_COUNT_LIMIT + b"\r\n"
        client = lane_dap.DapClient(io.BytesIO(), io.BytesIO(many))
        with self.assertRaisesRegex(lane_dap.LaneError, "lines"):
            client.read_frame()

        line = b"X: " + b"y" * 6000 + b"\r\n"
        client = lane_dap.DapClient(io.BytesIO(), io.BytesIO(line * 3))
        with self.assertRaisesRegex(lane_dap.LaneError, "bytes"):
            client.read_frame()

    def test_content_length_must_be_unsigned_decimal(self) -> None:
        client = lane_dap.DapClient(io.BytesIO(), io.BytesIO(b"Content-Length: +2\r\n\r\n{}"))
        with self.assertRaisesRegex(lane_dap.LaneError, "Content-Length"):
            client.read_frame()


class DapCleanupTests(unittest.TestCase):
    def test_already_exited_child_is_reaped_once_without_popen_poll(self) -> None:
        child = subprocess.Popen(
            [sys.executable, "-c", "raise SystemExit(3)"], stdout=subprocess.PIPE
        )
        child.stdout.read()
        child.stdout.close()
        with mock.patch.object(
            lane_dap.lanelib,
            "_wait4_reap",
            wraps=lane_dap.lanelib._wait4_reap,
        ) as reap:
            lane_dap._terminate_and_reap(child)
        self.assertEqual(reap.call_count, 1)
        self.assertEqual(child.returncode, 3)
        with self.assertRaises(ChildProcessError):
            os.waitpid(child.pid, os.WNOHANG)

    def test_abort_during_final_wait_kills_and_attempts_reap_again(self) -> None:
        class Abort(BaseException):
            pass

        class CompletingClient:
            frames = iter(
                (
                    {"type": "event", "event": "terminated"},
                    {
                        "type": "response",
                        "command": "disconnect",
                        "success": True,
                    },
                )
            )

            def __init__(self, _stdin, _stdout):
                pass

            def send(self, _command, _arguments=None):
                return 1

            def read_frame(self):
                return next(self.frames)

        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(10)"])
        fake = SimpleNamespace(
            pid=child.pid,
            stdin=io.BytesIO(),
            stdout=io.BytesIO(),
            returncode=None,
        )
        real_reap = lane_dap.lanelib._wait4_reap
        calls = 0

        def abort_then_reap(pid):
            nonlocal calls
            calls += 1
            if calls == 1:
                raise Abort
            return real_reap(pid)

        with (
            mock.patch.object(subprocess, "Popen", return_value=fake),
            mock.patch.object(lane_dap, "DapClient", CompletingClient),
            mock.patch.object(lane_dap.lanelib, "_wait4_reap", abort_then_reap),
            self.assertRaises(Abort),
        ):
            lane_dap.run_dap_session(lane_dap.Path("/sema"), lane_dap.Path("/project"), {})
        child.returncode = fake.returncode
        self.assertEqual(calls, 2)
        self.assertLess(fake.returncode, 0)
        with self.assertRaises(ChildProcessError):
            os.waitpid(child.pid, os.WNOHANG)

    def test_base_exception_cleans_and_reaps_the_adapter(self) -> None:
        class Abort(BaseException):
            pass

        class InterruptingClient:
            def __init__(self, _stdin, _stdout):
                pass

            def send(self, _command, _arguments=None):
                return 1

            def read_frame(self):
                raise Abort

        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(10)"])
        fake = SimpleNamespace(
            pid=child.pid,
            stdin=io.BytesIO(),
            stdout=io.BytesIO(),
            returncode=None,
        )
        with (
            mock.patch.object(subprocess, "Popen", return_value=fake),
            mock.patch.object(lane_dap, "DapClient", InterruptingClient),
            mock.patch.object(
                lane_dap.lanelib,
                "_wait4_reap",
                wraps=lane_dap.lanelib._wait4_reap,
            ) as reap,
            self.assertRaises(Abort),
        ):
            lane_dap.run_dap_session(lane_dap.Path("/sema"), lane_dap.Path("/project"), {})
        child.returncode = fake.returncode
        self.assertEqual(reap.call_count, 1)
        self.assertLess(fake.returncode, 0)
        with self.assertRaises(ChildProcessError):
            os.waitpid(child.pid, os.WNOHANG)


if __name__ == "__main__":
    unittest.main()
