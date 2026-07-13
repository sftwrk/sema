from __future__ import annotations

import copy
import json
import tempfile
import unittest
from pathlib import Path

from validate_conformance import LAYERS, load_and_validate, validate_inventory


SEMA_ROOT = Path(__file__).resolve().parents[1]


def valid_inventory() -> dict:
    coverage = {layer: "implemented" for layer in LAYERS}
    evidence = {layer: ["proof"] for layer in LAYERS}
    evidence["documentation"] = ["proof"]
    return {
        "schema_version": 1,
        "scope": "test fixture",
        "coverage_profiles": {"shipped": coverage},
        "anchors": {"proof": {"path": "proof.txt", "contains": "implemented"}},
        "catalog": ["operator.example"],
        "rows": [
            {
                "id": "operator.example",
                "kind": "operator",
                "surface": ["@@"],
                "status": "implemented",
                "shipping": True,
                "runtime_disposition": "executes",
                "unknown_behavior": "typed_error",
                "coverage_profile": "shipped",
                "contract": "Returns the example result or a typed error.",
                "gaps": [],
                "evidence": evidence,
            }
        ],
    }


class ConformanceValidatorTest(unittest.TestCase):
    def test_repository_inventory_is_valid(self) -> None:
        errors = load_and_validate(SEMA_ROOT / "impl/conformance.json", SEMA_ROOT)
        self.assertEqual(errors, [])

    def test_repository_function_row_is_shipping_with_cross_engine_evidence(self) -> None:
        inventory = json.loads((SEMA_ROOT / "impl/conformance.json").read_text())
        row = next(row for row in inventory["rows"] if row["id"] == "construct.function")
        self.assertEqual((row["status"], row["shipping"]), ("implemented", True))
        self.assertEqual(row["unknown_behavior"], "typed_error")
        self.assertEqual(row["gaps"], [])
        for group in ("runtime", "tests", "evidence"):
            self.assertIn("function.vm", row["evidence"][group])

    def test_repository_math_rows_record_executable_bounded_slices(self) -> None:
        inventory = json.loads((SEMA_ROOT / "impl/conformance.json").read_text())
        rows = {row["id"]: row for row in inventory["rows"]}
        statistics = rows["math.probability_statistics"]
        transforms = rows["math.transforms"]
        self.assertEqual(
            (statistics["status"], statistics["runtime_disposition"]),
            ("partial", "executes"),
        )
        self.assertEqual(
            statistics["evidence"]["tests"],
            [
                "actual.statistics",
                "actual.normal_distribution",
                "actual.normal_distribution_oracle",
            ],
        )
        self.assertEqual(
            (transforms["status"], transforms["runtime_disposition"]),
            ("partial", "executes"),
        )
        self.assertEqual(
            transforms["evidence"]["tests"],
            [
                "actual.convolution",
                "actual.cross_correlation",
                "actual.convolution_oracle",
                "actual.cross_correlation_oracle",
            ],
        )

    def test_valid_minimal_inventory(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "proof.txt").write_text("implemented", encoding="utf-8")
            self.assertEqual(validate_inventory(valid_inventory(), root), [])

    def test_shipped_inert_or_generic_undefined_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "proof.txt").write_text("implemented", encoding="utf-8")
            for behavior in ("inert", "generic_undefined", "unchecked"):
                inventory = valid_inventory()
                inventory["rows"][0]["unknown_behavior"] = behavior
                with self.subTest(behavior=behavior):
                    errors = validate_inventory(inventory, root)
                    self.assertTrue(any("must fail with a typed error" in e for e in errors))

    def test_shipped_missing_layer_or_evidence_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "proof.txt").write_text("implemented", encoding="utf-8")
            inventory = valid_inventory()
            inventory["coverage_profiles"]["shipped"]["checker"] = "partial"
            del inventory["rows"][0]["evidence"]["tests"]
            errors = validate_inventory(inventory, root)
            self.assertTrue(any("incomplete layers" in e for e in errors))
            self.assertTrue(any("lacks tests evidence" in e for e in errors))

    def test_stale_anchor_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "proof.txt").write_text("changed", encoding="utf-8")
            errors = validate_inventory(valid_inventory(), root)
            self.assertTrue(any("marker not found" in e for e in errors))

    def test_unknown_schema_field_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "proof.txt").write_text("implemented", encoding="utf-8")
            inventory = valid_inventory()
            inventory["surprise"] = True
            self.assertTrue(
                any("unknown inventory fields" in e for e in validate_inventory(inventory, root))
            )

    def test_partial_row_requires_named_gap_but_may_be_incomplete(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "proof.txt").write_text("implemented", encoding="utf-8")
            inventory = copy.deepcopy(valid_inventory())
            inventory["coverage_profiles"]["partial"] = {layer: "partial" for layer in LAYERS}
            row = inventory["rows"][0]
            row.update(
                status="partial",
                shipping=False,
                coverage_profile="partial",
                gaps=["checker coverage is incomplete"],
            )
            self.assertEqual(validate_inventory(inventory, root), [])
            row["gaps"] = []
            self.assertTrue(
                any("must name at least one gap" in e for e in validate_inventory(inventory, root))
            )

    def test_cli_loader_rejects_invalid_json(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            path = root / "inventory.json"
            path.write_text("{", encoding="utf-8")
            self.assertTrue(load_and_validate(path, root)[0].startswith("invalid JSON"))

    def test_fixture_is_json_serializable(self) -> None:
        json.dumps(valid_inventory())


if __name__ == "__main__":
    unittest.main()
