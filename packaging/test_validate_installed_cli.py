from __future__ import annotations

import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import validate_installed_cli as validator


class PackagedCliValidatorTests(unittest.TestCase):
    def test_run_captures_bounded_utf8_streams(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            # Raw byte writes: Python's text-mode print emits "\r\n" on Windows, while run()
            # must return exactly the bytes the child wrote (the sema CLI writes "\n").
            output = validator.run(
                [
                    sys.executable,
                    "-c",
                    "import sys; sys.stdout.buffer.write(b'out\\n'); sys.stderr.buffer.write(b'err\\n')",
                ],
                Path(temporary),
                os.environ.copy(),
                "fixture",
            )
        self.assertEqual(output, ("out\n", "err\n"))

    def test_run_rejects_combined_output_over_the_cap_while_streaming(self) -> None:
        size = validator.MAX_OUTPUT_BYTES + 1
        with tempfile.TemporaryDirectory() as temporary:
            with self.assertRaises(SystemExit) as caught:
                validator.run(
                    [sys.executable, "-c", f"import os; os.write(1, b'x' * {size})"],
                    Path(temporary),
                    os.environ.copy(),
                    "oversized fixture",
                )
        self.assertIn("output exceeded", str(caught.exception))

    def test_run_timeout_terminates_descendants_holding_output_streams(self) -> None:
        child = "import time; time.sleep(60)"
        parent = (
            "import subprocess,sys,time; "
            f"subprocess.Popen([sys.executable, '-c', {child!r}]); time.sleep(60)"
        )
        started = time.monotonic()
        with tempfile.TemporaryDirectory() as temporary, patch.object(
            validator, "TIMEOUT_SECONDS", 0.1
        ):
            with self.assertRaises(SystemExit) as caught:
                validator.run(
                    [sys.executable, "-c", parent],
                    Path(temporary),
                    os.environ.copy(),
                    "timeout fixture",
                )
        self.assertIn("exceeded 0.1 seconds", str(caught.exception))
        self.assertLess(time.monotonic() - started, 8)

    def test_run_terminates_descendant_after_parent_exits(self) -> None:
        child = "import time; time.sleep(60)"
        parent = f"import subprocess,sys; subprocess.Popen([sys.executable, '-c', {child!r}])"
        started = time.monotonic()
        with tempfile.TemporaryDirectory() as temporary:
            output = validator.run(
                [sys.executable, "-c", parent],
                Path(temporary),
                os.environ.copy(),
                "detached fixture",
            )
        self.assertEqual(output, ("", ""))
        self.assertLess(time.monotonic() - started, 8)


if __name__ == "__main__":
    unittest.main()
