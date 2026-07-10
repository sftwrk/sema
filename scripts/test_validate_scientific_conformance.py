from __future__ import annotations

import copy
import json
import tempfile
import unittest
from collections import Counter
from pathlib import Path

from validate_scientific_conformance import (
    DOMAINS,
    EVIDENCE_CLASSES,
    EVIDENCE_FIELDS,
    LAYERS,
    REQUIRED_CATALOG,
    load_and_validate,
    validate_inventory,
)


SEMA_ROOT = Path(__file__).resolve().parents[1]
INVENTORY_PATH = SEMA_ROOT / "impl/scientific-conformance.json"


class ScientificConformanceValidatorTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.inventory = json.loads(INVENTORY_PATH.read_text(encoding="utf-8"))

    def validate(self, inventory: dict) -> tuple[list[str], list[dict]]:
        return validate_inventory(inventory, SEMA_ROOT)

    def test_repository_matrix_expands_every_spelling_conservatively(self) -> None:
        errors, rows = load_and_validate(INVENTORY_PATH, SEMA_ROOT)
        self.assertEqual(errors, [])
        self.assertEqual(len(REQUIRED_CATALOG), 30)
        self.assertEqual(sum(map(len, REQUIRED_CATALOG.values())), 461)
        self.assertEqual(len(rows), 614)
        self.assertEqual({domain for row in rows for domain in row["domains"]}, set(DOMAINS))
        self.assertEqual({row["status"] for row in rows}, {"partial", "planned"})
        self.assertEqual(Counter(row["status"] for row in rows), {"partial": 98, "planned": 516})
        self.assertFalse(any(row["shipping"] for row in rows))
        for row in rows:
            self.assertEqual(set(row["evidence_class"]), set(row["domains"]))
            self.assertTrue(set(row["evidence_class"].values()).issubset(EVIDENCE_CLASSES))
            self.assertEqual(set(row["implementation"]), set(LAYERS))
            self.assertTrue(row["gaps"])

    def test_required_catalog_names_every_reviewed_breadth_area(self) -> None:
        required = {
            "domain_ops": {"construct_complex", "to_interval", "is_quantity", "serialize"},
            "tensor_core": {"broadcast_to", "index", "reduce_sum", "einsum"},
            "number_theory": {"factorint", "totient", "crt", "diophantine"},
            "interpolation": {"spline", "polynomial_interpolate", "curve_fit"},
            "distributions": {"normal", "poisson", "cdf", "sample"},
            "units": {"quantity", "convert_unit", "dimension_check"},
            "sets_logic": {"membership", "union", "forall", "equality"},
        }
        for family, operations in required.items():
            self.assertTrue(operations.issubset(REQUIRED_CATALOG[family]))

    def test_spelling_profiles_distinguish_exercised_and_future_aliases(self) -> None:
        errors, rows = load_and_validate(INVENTORY_PATH, SEMA_ROOT)
        self.assertEqual(errors, [])
        pi_rows = {
            row["spelling"]: row["status"] for row in rows if row["operation_id"] == "constants.pi"
        }
        self.assertEqual(pi_rows, {"pi": "partial", "π": "planned"})

    def test_internal_or_unimplemented_public_surfaces_remain_planned(self) -> None:
        errors, rows = load_and_validate(INVENTORY_PATH, SEMA_ROOT)
        self.assertEqual(errors, [])
        planned_operations = {
            "arithmetic.interval_construct",
            "arithmetic.interval_hull",
            "constants.imaginary_unit",
            "domain_ops.construct_complex",
            "domain_ops.construct_interval",
            "domain_ops.construct_quaternion",
            "geometry.quaternion_product",
            "geometry.quaternion_slerp",
            "lp.linear_program",
            "qp.quadratic_program",
        }
        for row in rows:
            if row["operation_id"] in planned_operations:
                self.assertEqual(row["status"], "planned", row["id"])

    def test_exact_root_family_and_operation_schemas_are_enforced(self) -> None:
        mutations = []
        root = copy.deepcopy(self.inventory)
        root["unexpected"] = True
        mutations.append(root)
        family = copy.deepcopy(self.inventory)
        family["families"][0]["unexpected"] = True
        mutations.append(family)
        operation = copy.deepcopy(self.inventory)
        operation["families"][0]["operations"][0]["unexpected"] = True
        mutations.append(operation)
        for inventory in mutations:
            with self.subTest():
                errors, _ = self.validate(inventory)
                self.assertTrue(
                    any("exactly" in error or "only allows" in error for error in errors)
                )

    def test_malformed_registry_or_anchor_fails_closed_without_expansion(self) -> None:
        profile = copy.deepcopy(self.inventory)
        profile["status_profiles"]["planned"] = None
        errors, rows = self.validate(profile)
        self.assertTrue(
            any("status profile planned: must be an object" in error for error in errors)
        )
        self.assertEqual(rows, [])

        anchor = copy.deepcopy(self.inventory)
        del anchor["anchors"]["doc.science"]["kinds"]
        errors, rows = self.validate(anchor)
        self.assertTrue(
            any("anchor doc.science: fields must be exactly" in error for error in errors)
        )
        self.assertEqual(rows, [])

    def test_broad_catalog_operation_cannot_be_deleted_coherently(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        formal = next(family for family in inventory["families"] if family["id"] == "formal")
        formal["operations"] = [
            operation for operation in formal["operations"] if operation["id"] != "lean_check"
        ]
        errors, _ = self.validate(inventory)
        self.assertIn(
            "broad_cas catalog is missing required operation formal.lean_check",
            errors,
        )

    def test_domain_catalog_cannot_be_narrowed_in_both_declared_places(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["domains"].remove("quaternion")
        inventory["release_profile"]["required_domains"].remove("quaternion")
        errors, _ = self.validate(inventory)
        self.assertTrue(any("broad-CAS domain catalog" in error for error in errors))
        self.assertTrue(any("required_domains" in error for error in errors))

    def test_unknown_registry_reference_and_unused_entry_are_rejected(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["families"][0]["defaults"]["arity"] = "unknown"
        inventory["arities"]["unused"] = {"min": 0, "max": 0}
        errors, _ = self.validate(inventory)
        self.assertTrue(any("unknown arities reference" in error for error in errors))
        self.assertTrue(any("unused arities" in error for error in errors))

    def test_invalid_arity_is_rejected(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["arities"]["binary"] = {"min": 2, "max": 1}
        errors, _ = self.validate(inventory)
        self.assertTrue(any("max must be null or an integer >= min" in error for error in errors))

    def test_duplicate_spelling_requires_an_exact_overload_declaration(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        elementary = next(
            family for family in inventory["families"] if family["id"] == "elementary"
        )
        cosine = next(
            operation for operation in elementary["operations"] if operation["id"] == "cos"
        )
        cosine["spellings"] = ["sin"]
        errors, _ = self.validate(inventory)
        self.assertTrue(any("declared_overloads must exactly match" in error for error in errors))

    def test_stale_or_fabricated_overload_declaration_is_rejected(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["declared_overloads"]["sin"] = ["elementary.cos", "elementary.sin"]
        errors, _ = self.validate(inventory)
        self.assertTrue(any("declared_overloads must exactly match" in error for error in errors))

    def test_evidence_rule_must_resolve_a_known_class_for_every_domain(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["evidence_rules"]["mixed_numeric"]["default"] = "guess"
        errors, _ = self.validate(inventory)
        self.assertTrue(any("invalid default" in error for error in errors))

    def test_partial_and_planned_operations_require_named_gaps(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["families"][0]["defaults"]["gaps"] = []
        errors, _ = self.validate(inventory)
        self.assertTrue(any("spelling must name a gap" in error for error in errors))

    def test_partial_layer_without_evidence_is_rejected(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["status_profiles"]["partial_kernel"]["evidence"]["tests"] = []
        errors, _ = self.validate(inventory)
        self.assertTrue(any("partial tests lacks evidence" in error for error in errors))

    def test_shipping_requires_green_layers_and_cannot_retain_gaps(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        profile = inventory["status_profiles"]["partial_scalar"]
        profile["status"] = "implemented"
        profile["shipping"] = True
        errors, _ = self.validate(inventory)
        self.assertTrue(any("shipping has incomplete layers" in error for error in errors))
        self.assertTrue(any("implemented spelling cannot retain gaps" in error for error in errors))

    def test_shipping_requires_oracle_comparator_benchmark_and_platform_evidence(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        profile = inventory["status_profiles"]["planned"]
        profile["status"] = "implemented"
        profile["shipping"] = True
        profile["implementation"] = {layer: "implemented" for layer in LAYERS}
        profile["evidence"] = {field: ["doc.science"] for field in profile["evidence"]}
        inventory["anchors"]["doc.science"]["kinds"] = list(EVIDENCE_FIELDS)
        errors, _ = self.validate(inventory)
        for cell in ("oracle", "comparator", "benchmark", "platform"):
            self.assertTrue(any(f"shipping {cell} is not implemented" in error for error in errors))
        self.assertTrue(any("platform matrix is incomplete" in error for error in errors))
        self.assertTrue(any("exclusive operation-bound evidence" in error for error in errors))

    def test_stale_and_unused_anchors_are_rejected(self) -> None:
        stale = copy.deepcopy(self.inventory)
        stale["anchors"]["doc.science"]["contains"] = "fabricated marker"
        errors, _ = self.validate(stale)
        self.assertTrue(any("marker not found" in error for error in errors))

        unused = copy.deepcopy(self.inventory)
        unused["anchors"]["unused"] = {
            "path": "docs/SCIENTIFIC-COMPUTING.md",
            "contains": "Broad-CAS production profile",
            "kinds": ["docs"],
            "operations": ["*"],
        }
        errors, _ = self.validate(unused)
        self.assertTrue(any("unused anchors" in error for error in errors))

    def test_evidence_anchor_kind_cannot_be_reused_for_another_gate(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["status_profiles"]["partial_kernel"]["evidence"]["runtime"] = ["doc.science"]
        errors, _ = self.validate(inventory)
        self.assertTrue(any("cannot evidence runtime" in error for error in errors))

    def test_related_subsystem_evidence_cannot_promote_an_unbound_operation(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        lp = next(family for family in inventory["families"] if family["id"] == "lp")
        lp["operations"][0]["spellings"][0] = {
            "text": "linear_program",
            "profile": "partial_solver",
        }
        errors, _ = self.validate(inventory)
        self.assertTrue(any("lp.linear_program#0" in error for error in errors))
        self.assertTrue(any("lacks operation-bound evidence" in error for error in errors))

    def test_anchor_operation_binding_must_name_a_catalog_operation(self) -> None:
        inventory = copy.deepcopy(self.inventory)
        inventory["anchors"]["test.bigint"]["operations"].append("fictional.operation")
        errors, _ = self.validate(inventory)
        self.assertTrue(any("unknown operation bindings" in error for error in errors))

    def test_invalid_json_is_rejected_by_loader(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "matrix.json"
            path.write_text("{", encoding="utf-8")
            errors, rows = load_and_validate(path, SEMA_ROOT)
        self.assertEqual(rows, [])
        self.assertTrue(errors[0].startswith("invalid JSON"))


if __name__ == "__main__":
    unittest.main()
