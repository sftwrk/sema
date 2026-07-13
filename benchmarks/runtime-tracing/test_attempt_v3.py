import argparse
import json
from pathlib import Path
import tempfile
import unittest

import attempt_v3


class AttemptV3Tests(unittest.TestCase):
    def setUp(self) -> None:
        self.temporary = tempfile.TemporaryDirectory()
        self.output = Path(self.temporary.name)
        self.root = self.output / ".sema" / "raw-v3"
        self.root.mkdir(parents=True)
        self.policy = self.output / "policy.json"
        self.runner = self.output / "run-all-v3.sh"
        self.snapshot = self.output / "snapshot.json"
        self.policy.write_text("{}")
        self.runner.write_text("runner")
        self.snapshot.write_text("{}")

    def tearDown(self) -> None:
        self.temporary.cleanup()

    def create_attempt(self, name: str, verdict: str | None, preflight: str = "PASS") -> Path:
        directory = self.root / name
        results = directory / "results"
        results.mkdir(parents=True)
        initialize = argparse.Namespace(
            attempt_root=self.root,
            attempt_dir=directory,
            attempt_id=name,
            cold_start_id=name,
            policy=self.policy,
            runner=self.runner,
        )
        self.assertEqual(attempt_v3.initialize(initialize), 0)
        if verdict is not None:
            (results / "host-preflight.json").write_text(json.dumps({"status": preflight}))
            lanes = {f"lane-{index}": {} for index in range(10)}
            report = {
                "schema": attempt_v3.CONSOLIDATED_SCHEMA,
                "manifest": {"missing": [], "unexpected": [], "issues": []},
                "lanes": lanes,
                "v3_verdict": verdict,
            }
            (results / "consolidated-v3.json").write_text(json.dumps(report))
        return directory

    def finalize(self, directory: Path, runner_exit_code: int | None = None) -> dict[str, object]:
        preflight = json.loads((directory / "results" / "host-preflight.json").read_text())
        report = json.loads((directory / "results" / "consolidated-v3.json").read_text())
        expected_exit = 0 if preflight["status"] == "PASS" and report["v3_verdict"] == "PASS" else 1
        args = argparse.Namespace(
            attempt_root=self.root,
            attempt_dir=directory,
            stable_results=self.output / "results-v3",
            policy=self.policy,
            runner=self.runner,
            snapshot_manifest=self.snapshot,
            runner_exit_code=expected_exit if runner_exit_code is None else runner_exit_code,
        )
        self.assertEqual(attempt_v3.finalize(args), 0)
        return json.loads((self.output / "results-v3" / "qualification-v3.json").read_text())

    def test_invalid_preflight_is_retained_but_not_a_complete_matrix(self) -> None:
        directory = self.create_attempt("a", "FAIL", "INVALID")
        qualification = self.finalize(directory)
        manifest = json.loads((directory / "attempt.json").read_text())

        self.assertEqual(manifest["status"], "INVALID")
        self.assertFalse(manifest["complete_matrix"])
        self.assertIn("results/host-preflight.json", manifest["artifacts"])
        self.assertEqual(qualification["status"], "PENDING")
        self.assertEqual(qualification["complete_matrices_observed"], 0)

    def test_first_two_complete_matrices_are_never_best_of_n(self) -> None:
        first = self.create_attempt("a", "FAIL")
        self.finalize(first)
        second = self.create_attempt("b", "PASS")
        qualification = self.finalize(second)
        third = self.create_attempt("c", "PASS")
        qualification = self.finalize(third)

        self.assertEqual(qualification["status"], "FAIL")
        self.assertEqual(qualification["selected_first_complete_matrices"], ["a", "b"])
        self.assertEqual(qualification["complete_matrices_observed"], 3)

    def test_two_first_passes_with_distinct_cold_starts_qualify(self) -> None:
        self.finalize(self.create_attempt("a", "PASS"))
        qualification = self.finalize(self.create_attempt("b", "PASS"))

        self.assertEqual(qualification["status"], "PASS")
        self.assertTrue(qualification["all_epoch_attempts_retained"])
        self.assertTrue(qualification["distinct_cold_starts"])

    def test_corrupt_retained_artifact_fails_qualification(self) -> None:
        first = self.create_attempt("a", "PASS")
        self.finalize(first)
        (first / "results" / "host-preflight.json").write_text("{}")
        qualification = self.finalize(self.create_attempt("b", "PASS"))

        self.assertEqual(qualification["status"], "FAIL")
        self.assertFalse(qualification["all_epoch_attempts_retained"])
        self.assertTrue(qualification["retention_issues"])

    def test_nonzero_runner_exit_cannot_publish_a_pass(self) -> None:
        directory = self.create_attempt("a", "PASS")
        qualification = self.finalize(directory, 1)
        manifest = json.loads((directory / "attempt.json").read_text())

        self.assertEqual(manifest["status"], "FAIL")
        self.assertFalse(manifest["complete_matrix"])
        self.assertTrue(manifest["evidence_issues"])
        self.assertEqual(qualification["status"], "FAIL")


if __name__ == "__main__":
    unittest.main()
