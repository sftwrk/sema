from __future__ import annotations

import copy
import json
import tempfile
import unittest
from pathlib import Path

from validate_advertised_profile import (
    LANGUAGE_LEDGER,
    PROFILE_SCHEMA,
    PROFILE_VERSION,
    SCIENTIFIC_LEDGER,
    build_proposal,
    language_missing_evidence,
    load_and_validate,
    load_strict_json,
    scientific_missing_evidence,
    summarize,
    validate_profile,
)
from validate_scientific_conformance import load_and_validate as load_scientific

SEMA_ROOT = Path(__file__).resolve().parents[1]
PROFILE_PATH = SEMA_ROOT / "impl/advertised-profile-v0.1.json"


class AdvertisedProfileValidatorTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        language = json.loads((SEMA_ROOT / LANGUAGE_LEDGER).read_text(encoding="utf-8"))
        cls.language_profiles = language["coverage_profiles"]
        cls.language_rows = {row["id"]: row for row in language["rows"]}
        errors, resolved = load_scientific(SEMA_ROOT / SCIENTIFIC_LEDGER, SEMA_ROOT)
        assert not errors, errors
        cls.resolved = {row["id"]: row for row in resolved}
        scientific = json.loads((SEMA_ROOT / SCIENTIFIC_LEDGER).read_text(encoding="utf-8"))
        cls.anchors = scientific["anchors"]
        cls.planned_language_id = min(
            (
                row_id
                for row_id, row in cls.language_rows.items()
                if row["status"] == "planned"
            ),
            default=None,
        )
        cls.planned_scientific_id = min(
            row_id for row_id, row in cls.resolved.items() if row["status"] == "planned"
        )

    def language_entry(self, row_id: str) -> dict:
        row = self.language_rows[row_id]
        return {
            "id": row_id,
            "status": row["status"],
            "missing_evidence": language_missing_evidence(row, self.language_profiles),
        }

    def scientific_entry(self, row_id: str) -> dict:
        row = self.resolved[row_id]
        return {
            "id": row_id,
            "spelling": row["spelling"],
            "status": row["status"],
            "missing_evidence": scientific_missing_evidence(self.anchors, row),
        }

    def profile(self, language_rows: list[dict], scientific_rows: list[dict]) -> dict:
        return {
            "schema": PROFILE_SCHEMA,
            "profile_version": PROFILE_VERSION,
            "metadata": {
                "status": "proposed",
                "proposer": "fixture",
                "date": "2026-07-12",
                "review_required": True,
                "reviewers": [],
                "rationale": "fixture boundary",
            },
            "ledgers": {"language": LANGUAGE_LEDGER, "scientific": SCIENTIFIC_LEDGER},
            "language_rows": language_rows,
            "scientific_rows": scientific_rows,
        }

    def minimal_profile(self) -> dict:
        return self.profile(
            [self.language_entry("operator.floor_division")],
            [self.scientific_entry("domain_ops.construct_modular#0")],
        )

    def test_repository_proposal_is_valid_and_summary_is_deterministic(self) -> None:
        errors, summary = load_and_validate(PROFILE_PATH, SEMA_ROOT)
        self.assertEqual(errors, [])
        text = summarize(summary)
        self.assertEqual(text, summarize(summary))
        lines = text.splitlines()
        self.assertEqual(len(lines), 6)
        self.assertTrue(lines[0].startswith("profile: version=0.1 status=proposed"))
        self.assertTrue(lines[3].startswith("language-gaps: lexer="))
        self.assertTrue(lines[4].startswith("scientific-gaps: runtime="))
        self.assertTrue(lines[5].startswith("remaining-to-ship: language rows blocked"))
        committed = json.loads(PROFILE_PATH.read_text(encoding="utf-8"))
        statuses = {entry["status"] for entry in committed["language_rows"]}
        statuses |= {entry["status"] for entry in committed["scientific_rows"]}
        self.assertLessEqual(statuses, {"implemented", "partial"})
        function = next(
            entry for entry in committed["language_rows"]
            if entry["id"] == "construct.function"
        )
        self.assertEqual(function, {
            "id": "construct.function",
            "status": "implemented",
            "missing_evidence": [],
        })

    def test_minimal_subset_profile_is_valid(self) -> None:
        errors, summary = validate_profile(self.minimal_profile(), SEMA_ROOT)
        self.assertEqual(errors, [])
        self.assertEqual(len(summary["language"]["in"]), 1)
        self.assertEqual(len(summary["scientific"]["in_rows"]), 1)

    def test_unknown_row_ids_are_rejected(self) -> None:
        profile = self.minimal_profile()
        profile["language_rows"][0]["id"] = "construct.nonexistent"
        profile["scientific_rows"][0]["id"] = "arithmetic.nonexistent#0"
        errors, summary = validate_profile(profile, SEMA_ROOT)
        self.assertIsNone(summary)
        self.assertIn("construct.nonexistent: unknown language-ledger row id", errors)
        self.assertIn(
            "arithmetic.nonexistent#0: unknown scientific-ledger spelling row id", errors
        )

    def test_in_profile_planned_rows_are_rejected(self) -> None:
        planned_language_rows = [self.language_entry(min(self.language_rows))]
        rejected_ids = [self.planned_scientific_id]
        if self.planned_language_id is not None:
            planned_language_rows = [self.language_entry(self.planned_language_id)]
            rejected_ids.append(self.planned_language_id)
        planned_scientific = self.scientific_entry(self.planned_scientific_id)
        profile = self.profile(planned_language_rows, [planned_scientific])
        errors, summary = validate_profile(profile, SEMA_ROOT)
        self.assertIsNone(summary)
        for row_id in rejected_ids:
            self.assertTrue(
                any(
                    error.startswith(f"{row_id}: in-profile rows must be implemented or partial")
                    for error in errors
                ),
                errors,
            )

    def test_status_drift_is_rejected(self) -> None:
        profile = self.minimal_profile()
        profile["language_rows"][0]["status"] = "partial"
        errors, summary = validate_profile(profile, SEMA_ROOT)
        self.assertIsNone(summary)
        self.assertTrue(
            any("profile status 'partial' drifted from ledger status" in error for error in errors),
            errors,
        )

    def test_spelling_drift_is_rejected(self) -> None:
        profile = self.minimal_profile()
        profile["scientific_rows"][0]["spelling"] = "Modular"
        errors, summary = validate_profile(profile, SEMA_ROOT)
        self.assertIsNone(summary)
        self.assertTrue(
            any("spelling 'Modular' drifted from ledger spelling 'modint'" in e for e in errors),
            errors,
        )

    def test_missing_evidence_drift_is_rejected(self) -> None:
        profile = self.minimal_profile()
        profile["scientific_rows"][0]["missing_evidence"] = ["benchmark", "platform"]
        errors, summary = validate_profile(profile, SEMA_ROOT)
        self.assertIsNone(summary)
        self.assertTrue(
            any(
                error.startswith(
                    "domain_ops.construct_modular#0: missing_evidence drifted from the ledger"
                )
                for error in errors
            ),
            errors,
        )

    def test_duplicate_and_unsorted_entries_are_rejected(self) -> None:
        duplicated = self.minimal_profile()
        duplicated["scientific_rows"] = duplicated["scientific_rows"] * 2
        errors, _ = validate_profile(duplicated, SEMA_ROOT)
        self.assertIn("scientific_rows: duplicate row ids", errors)
        unsorted = self.minimal_profile()
        unsorted["scientific_rows"] = [
            self.scientific_entry("domain_ops.construct_modular#1"),
            self.scientific_entry("domain_ops.construct_modular#0"),
        ]
        errors, _ = validate_profile(unsorted, SEMA_ROOT)
        self.assertIn("scientific_rows: row ids must be sorted ascending", errors)

    def test_unknown_fields_schema_and_classes_are_rejected(self) -> None:
        profile = self.minimal_profile()
        profile["surprise"] = True
        errors, _ = validate_profile(profile, SEMA_ROOT)
        self.assertTrue(any("profile fields must be exactly" in error for error in errors))
        profile = self.minimal_profile()
        profile["schema"] = "sema.advertised-profile/v2"
        profile["language_rows"][0]["shipping"] = True
        profile["scientific_rows"][0]["missing_evidence"] = ["warp_drive"]
        errors, _ = validate_profile(profile, SEMA_ROOT)
        self.assertIn("schema must be exactly 'sema.advertised-profile/v1'", errors)
        self.assertTrue(any("fields must be exactly" in error for error in errors))
        self.assertIn(
            "domain_ops.construct_modular#0: unknown evidence classes ['warp_drive']", errors
        )

    def test_metadata_discipline_is_enforced(self) -> None:
        for mutate, expected in (
            (lambda m: m.update(status="shipping"), "metadata.status must be one of"),
            (lambda m: m.update(review_required=False), "review_required must be exactly true"),
            (lambda m: m.update(date="2026-13-40"), "not a valid ISO date"),
            (lambda m: m.update(proposer=""), "proposer must be a nonempty string"),
            (
                lambda m: m.update(status="approved"),
                "approved profile must name at least one reviewer",
            ),
        ):
            profile = self.minimal_profile()
            mutate(profile["metadata"])
            errors, summary = validate_profile(profile, SEMA_ROOT)
            self.assertIsNone(summary)
            self.assertTrue(any(expected in error for error in errors), (expected, errors))

    def test_wrong_ledger_binding_is_rejected(self) -> None:
        profile = self.minimal_profile()
        profile["ledgers"]["language"] = "impl/other.json"
        errors, summary = validate_profile(profile, SEMA_ROOT)
        self.assertIsNone(summary)
        self.assertTrue(any("ledgers must bind exactly" in error for error in errors))

    def test_duplicate_json_keys_are_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "profile.json"
            path.write_text('{"schema": "a", "schema": "b"}', encoding="utf-8")
            errors, data = load_strict_json(path)
            self.assertEqual(errors, ["duplicate JSON object key 'schema'"])
            self.assertIsNone(data)

    def test_missing_ledgers_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            errors, summary = validate_profile(self.minimal_profile(), Path(temp))
            self.assertIsNone(summary)
            self.assertTrue(any(error.startswith("language ledger:") for error in errors))
            self.assertTrue(any(error.startswith("scientific ledger:") for error in errors))

    def test_empty_sections_are_rejected(self) -> None:
        profile = self.minimal_profile()
        profile["scientific_rows"] = []
        errors, summary = validate_profile(profile, SEMA_ROOT)
        self.assertIsNone(summary)
        self.assertIn("scientific_rows must be a nonempty array", errors)

    def test_build_proposal_is_conservative_and_self_valid(self) -> None:
        errors, proposal = build_proposal(SEMA_ROOT, "fixture", "2026-07-12", "fixture")
        self.assertEqual(errors, [])
        statuses = {entry["status"] for entry in proposal["language_rows"]}
        statuses |= {entry["status"] for entry in proposal["scientific_rows"]}
        self.assertLessEqual(statuses, {"implemented", "partial"})
        if self.planned_language_id is None:
            self.assertEqual(len(proposal["language_rows"]), len(self.language_rows))
        else:
            self.assertNotIn(
                self.planned_language_id,
                {entry["id"] for entry in proposal["language_rows"]},
            )
        self.assertNotIn(
            self.planned_scientific_id, {entry["id"] for entry in proposal["scientific_rows"]}
        )
        check_errors, summary = validate_profile(copy.deepcopy(proposal), SEMA_ROOT)
        self.assertEqual(check_errors, [])
        self.assertIsNotNone(summary)


if __name__ == "__main__":
    unittest.main()
