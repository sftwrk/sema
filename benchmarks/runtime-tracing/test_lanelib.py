import errno
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import bootstrap_snapshot
import lanelib


def fake_snapshot(source: dict, *binaries: Path) -> dict:
    return {
        "identity_sha256": "snapshot",
        "harness_root": str(lanelib.HARNESS_ROOT),
        "source_root": str(lanelib.SEMA_ROOT),
        "source": source.copy(),
        "binary_paths": {
            name: str(binary.resolve())
            for name, binary in zip(("baseline", "nojournal"), binaries, strict=False)
        },
    }


class Wait4ReapTests(unittest.TestCase):
    def test_reaps_exact_exit_status_without_starting_a_watchdog(self) -> None:
        child = subprocess.Popen([sys.executable, "-c", "raise SystemExit(7)"])
        with mock.patch.object(lanelib.threading, "Timer", side_effect=AssertionError):
            returncode, rusage = lanelib._wait4_reap(child.pid)
        child.returncode = returncode

        self.assertEqual(returncode, 7)
        self.assertGreaterEqual(rusage.ru_utime, 0)

    def test_deadline_wrapper_still_kills_and_reaps_a_stalled_child(self) -> None:
        child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(10)"])
        with self.assertRaisesRegex(lanelib.LaneError, "exceeded"):
            lanelib._wait4_with_deadline(child.pid, 0.05, "stalled child")
        child.returncode = -9


class EvidenceFreezeTests(unittest.TestCase):
    def setUp(self) -> None:
        lanelib._FROZEN_EVIDENCE = None

    def tearDown(self) -> None:
        lanelib._FROZEN_EVIDENCE = None

    def test_source_or_harness_mutation_fails_revalidation(self) -> None:
        source = {"identity_sha256": "source-a", "content_identity": {"complete": True}}
        harness = {"fingerprint_sha256": "harness-a", "complete": True}
        with (
            mock.patch.object(
                lanelib,
                "execution_snapshot",
                side_effect=lambda: fake_snapshot(source, Path(sys.executable)),
            ),
            mock.patch.object(
                lanelib,
                "measurement_harness_identity",
                side_effect=lambda: harness.copy(),
            ),
        ):
            binary = lanelib.require_binary(Path(sys.executable))
            source["identity_sha256"] = "source-b"
            with self.assertRaisesRegex(lanelib.LaneError, "source tree changed"):
                lanelib.revalidate_frozen_evidence(binary)

            source["identity_sha256"] = "source-a"
            harness["fingerprint_sha256"] = "harness-b"
            with self.assertRaisesRegex(lanelib.LaneError, "harness changed"):
                lanelib.revalidate_frozen_evidence(binary)

    def test_binary_mutation_fails_revalidation(self) -> None:
        source = {"identity_sha256": "source", "content_identity": {"complete": True}}
        harness = {"fingerprint_sha256": "harness", "complete": True}
        with tempfile.TemporaryDirectory() as temporary:
            binary = Path(temporary) / "sema"
            binary.write_text("#!/bin/sh\necho sema-test\n")
            binary.chmod(0o700)
            with (
                mock.patch.object(
                    lanelib,
                    "execution_snapshot",
                    return_value=fake_snapshot(source, binary),
                ),
                mock.patch.object(lanelib, "measurement_harness_identity", return_value=harness),
            ):
                binary = lanelib.require_binary(binary)
                binary.write_text("#!/bin/sh\necho changed\n")
                with self.assertRaisesRegex(lanelib.LaneError, "binary changed"):
                    lanelib.revalidate_frozen_evidence(binary)

    def test_lane_result_binds_the_frozen_snapshot(self) -> None:
        source = {"identity_sha256": "source", "content_identity": {"complete": True}}
        harness = {
            "fingerprint_sha256": "harness",
            "complete": True,
            "files": {},
        }
        with (
            mock.patch.object(
                lanelib,
                "execution_snapshot",
                return_value=fake_snapshot(source, Path(sys.executable)),
            ),
            mock.patch.object(lanelib, "measurement_harness_identity", return_value=harness),
        ):
            binary = lanelib.require_binary(Path(sys.executable))
            protocol = lanelib.protocol_config("test", "metric/v1", "test", 0, 1, {})
            result = lanelib.lane_result(
                "test",
                binary,
                sys.executable,
                sys.executable,
                [lanelib.SEMA_ROOT / "benchmarks/runtime-tracing/workloads/dap/src/main.sema"],
                {"protocol_config": protocol},
            )

        self.assertEqual(result["source"], source)
        self.assertEqual(result["measurement_harness"], harness)
        self.assertEqual(result["evidence_snapshot"]["phase"], "pre-execution")
        self.assertEqual(
            result["evidence_snapshot"]["binary_sha256"][str(binary)],
            result["toolchain"]["binary_sha256"],
        )


class ExecutionSnapshotTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.base = Path(self.temporary.name).resolve()
        self.source = self.base / "source"
        self.source.mkdir()
        tracked = self.source / "program.sema"
        tracked.write_text("show 1\n")
        subprocess.run(["git", "init", "-q", str(self.source)], check=True)
        subprocess.run(["git", "-C", str(self.source), "add", "."], check=True)
        subprocess.run(
            [
                "git",
                "-C",
                str(self.source),
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "fixture",
            ],
            check=True,
        )
        source_identity = lanelib.repository_execution_identity(self.source)
        file_payloads = {
            relative: f"producer:{relative}\n".encode()
            for relative in set(lanelib.HARNESS_IDENTITY_FILES) | lanelib.EXECUTABLE_PRODUCERS
        }
        files = {
            relative: {
                "sha256": lanelib.digest_bytes(payload),
                "mode": ("executable" if relative in lanelib.EXECUTABLE_PRODUCERS else "data"),
            }
            for relative, payload in file_payloads.items()
        }
        binary_payloads = {"baseline": b"baseline\n", "nojournal": b"nojournal\n"}
        binaries = {}
        for name, payload in binary_payloads.items():
            sha256 = lanelib.digest_bytes(payload)
            binaries[name] = {
                "sha256": sha256,
                "mode": "executable",
                "relative_path": f"bin/sema-{sha256}",
            }
        document = {
            "schema": lanelib.EXECUTION_SNAPSHOT_SCHEMA,
            "runner": "benchmarks/runtime-tracing/run-all.sh",
            "files": files,
            "binaries": binaries,
            "evidence": {},
        }
        identity = lanelib.digest_json(document)
        self.root = self.base / f"snapshot-{identity}" / "sema"
        for relative, payload in file_payloads.items():
            path = self.root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(payload)
            path.chmod(0o500 if relative in lanelib.EXECUTABLE_PRODUCERS else 0o400)
        binary_paths = {}
        for name, payload in binary_payloads.items():
            path = self.root / binaries[name]["relative_path"]
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(payload)
            path.chmod(0o500)
            binary_paths[name] = str(path)
        guards = {
            "files": {relative: lanelib.file_guard(self.root / relative) for relative in files},
            "binaries": {
                name: lanelib.file_guard(Path(path)) for name, path in binary_paths.items()
            },
            "evidence": {},
        }
        manifest = {
            **document,
            "identity_sha256": identity,
            "harness_root": str(self.root),
            "source_root": str(self.source),
            "source": source_identity,
            "guards": guards,
            "binary_paths": binary_paths,
            "evidence_paths": {},
        }
        (self.root / "snapshot.json").write_text(json.dumps(manifest))
        (self.root / "snapshot.owner").write_text(str(self.root.parent.parent))
        for directory in (
            self.root.parent,
            self.root,
            *(path for path in self.root.rglob("*") if path.is_dir()),
        ):
            directory.chmod(0o500)
        self.patches = (
            mock.patch.object(lanelib, "SEMA_ROOT", self.source),
            mock.patch.object(lanelib, "HARNESS_ROOT", self.root),
            mock.patch.object(lanelib, "EXECUTION_ROOT", self.root),
            mock.patch.dict(
                os.environ,
                {"SEMA_BENCH_SNAPSHOT_MANIFEST": str(self.root / "snapshot.json")},
            ),
        )
        for patcher in self.patches:
            patcher.start()

    def tearDown(self) -> None:
        for patcher in reversed(self.patches):
            patcher.stop()
        for directory in (
            self.root.parent,
            *(path for path in self.root.parent.rglob("*") if path.is_dir()),
        ):
            directory.chmod(0o700)
        self.temporary.cleanup()

    def test_snapshot_validates_and_direct_execution_fails_closed(self) -> None:
        self.assertEqual(lanelib.execution_snapshot()["harness_root"], str(self.root))
        with mock.patch.dict(os.environ, {}, clear=True):
            with self.assertRaisesRegex(lanelib.LaneError, "private execution snapshot"):
                lanelib.require_binary(Path(sys.executable))

    def test_source_aba_is_detected_without_changing_private_copy(self) -> None:
        snapshot_file = self.root / next(iter(lanelib.EXECUTABLE_PRODUCERS))
        snapshot_bytes = snapshot_file.read_bytes()
        source_file = self.source / "program.sema"
        original = source_file.read_bytes()
        source_file.write_bytes(b"show 2\n")
        source_file.write_bytes(original)
        with self.assertRaisesRegex(lanelib.LaneError, "source changed"):
            lanelib.execution_snapshot()
        self.assertEqual(snapshot_file.read_bytes(), snapshot_bytes)

    def test_missing_binary_copy_is_rejected(self) -> None:
        manifest = json.loads((self.root / "snapshot.json").read_text())
        binary = Path(manifest["binary_paths"]["nojournal"])
        binary.parent.chmod(0o700)
        binary.unlink()
        with self.assertRaisesRegex(lanelib.LaneError, "missing or unexpected"):
            lanelib.execution_snapshot()

    def test_selected_runner_mismatch_is_rejected(self) -> None:
        with mock.patch.dict(
            os.environ,
            {"SEMA_BENCH_RUNNER": "benchmarks/runtime-tracing/run-all-v3.sh"},
        ):
            with self.assertRaisesRegex(lanelib.LaneError, "selected runner mismatch"):
                lanelib.execution_snapshot()

    def test_non_utf8_source_names_have_identical_bounded_identity(self) -> None:
        raw_path = os.fsencode(self.source) + b"/source-\xff.sema"
        try:
            descriptor = os.open(raw_path, os.O_CREAT | os.O_WRONLY, 0o600)
        except OSError as error:
            if error.errno not in (errno.EACCES, errno.EILSEQ, errno.EINVAL, errno.EPERM):
                raise
            self.skipTest("filesystem rejects non-UTF-8 names")
        try:
            os.write(descriptor, b"show 2\n")
        finally:
            os.close(descriptor)
        self.assertEqual(
            lanelib.repository_execution_identity(self.source),
            bootstrap_snapshot.source_identity(self.source),
        )


class BootstrapCleanupTests(unittest.TestCase):
    def test_failure_after_snapshot_seal_removes_private_tree(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            source = base / "source"
            bench = source / "benchmarks/runtime-tracing"
            bench.mkdir(parents=True)
            (bench / "run-all.sh").write_text("#!/bin/sh\n")
            (bench / "run-all.sh").chmod(0o700)
            baseline = base / "baseline"
            nojournal = base / "nojournal"
            baseline.write_bytes(b"baseline")
            nojournal.write_bytes(b"nojournal")
            baseline.chmod(0o700)
            nojournal.chmod(0o700)
            subprocess.run(["git", "init", "-q", str(source)], check=True)
            subprocess.run(["git", "-C", str(source), "add", "."], check=True)
            subprocess.run(
                [
                    "git",
                    "-C",
                    str(source),
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-qm",
                    "fixture",
                ],
                check=True,
            )
            output = base / "output"
            output.mkdir()
            argv = [
                "bootstrap_snapshot.py",
                "--source-root",
                str(source),
                "--baseline",
                str(baseline),
                "--nojournal",
                str(nojournal),
                "--output-parent",
                str(output),
            ]
            with (
                mock.patch.object(sys, "argv", argv),
                mock.patch("builtins.print", side_effect=RuntimeError("abort")),
                self.assertRaisesRegex(RuntimeError, "abort"),
            ):
                bootstrap_snapshot.main()
            self.assertEqual(list(output.iterdir()), [])


class ExecutableProducerTests(unittest.TestCase):
    def test_manifest_matches_the_executable_bits_a_snapshot_copies(self) -> None:
        # bootstrap_snapshot copies each file's executable bit; a mismatch with
        # EXECUTABLE_PRODUCERS would fail every real snapshot validation.
        listing = subprocess.run(
            ["git", "-C", str(lanelib.EXECUTION_ROOT), "ls-files", "-z", "--", "benchmarks/runtime-tracing"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        executable = {
            name
            for name in listing.split("\0")
            if name and os.access(lanelib.EXECUTION_ROOT / name, os.X_OK)
        }
        self.assertEqual(executable, lanelib.EXECUTABLE_PRODUCERS)


if __name__ == "__main__":
    unittest.main()
