from __future__ import annotations

import copy
import hashlib
import json
import tempfile
import unittest
from pathlib import Path

from test_scientific_machine_evidence import executor_fixture
from scientific_machine_evidence import PLATFORMS

from validate_scientific_conformance import (
    EVIDENCE_FIELDS,
    LAYERS,
    MACHINE_EVIDENCE_SCHEMA,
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

    def shipping_inventory(
        self,
        benchmark_anchor: str = "machine.modular",
        platform_anchor: str = "machine.modular",
    ) -> dict:
        inventory = copy.deepcopy(self.inventory)
        profile = inventory["status_profiles"].pop("partial_modint")
        profile["status"] = "implemented"
        profile["shipping"] = True
        profile["implementation"] = {layer: "implemented" for layer in LAYERS}
        profile["evidence"]["benchmark"] = [benchmark_anchor]
        profile["evidence"]["platform"] = [platform_anchor]
        inventory["status_profiles"]["shipping_modular"] = profile
        domain_ops = next(
            family for family in inventory["families"] if family["id"] == "domain_ops"
        )
        operation = next(
            operation
            for operation in domain_ops["operations"]
            if operation["id"] == "construct_modular"
        )
        operation["spellings"] = [
            {"text": spelling["text"], "profile": "shipping_modular"}
            for spelling in operation["spellings"]
        ]
        operation["gaps"] = []
        inventory["oracles"]["python_numeric"]["status"] = "implemented"
        inventory["comparators"]["exact"]["status"] = "implemented"
        inventory["benchmarks"]["broad"]["status"] = "implemented"
        platform = inventory["platforms"]["broad"]
        platform["status"] = "implemented"
        platform["verified"] = list(platform["required"])
        inventory["anchors"].pop("benchmark.modint_local")
        inventory["anchors"].pop("platform.modint_local")
        for anchor_id in {benchmark_anchor, platform_anchor}:
            kinds = []
            if anchor_id == benchmark_anchor:
                kinds.append("benchmark")
            if anchor_id == platform_anchor:
                kinds.append("platform")
            inventory["anchors"][anchor_id] = {
                "path": f"evidence/{anchor_id}.json",
                "contains": f'"schema": "{MACHINE_EVIDENCE_SCHEMA}"',
                "kinds": kinds,
                "operations": ["domain_ops.construct_modular"],
            }
        return inventory

    def machine_document(self, operation_id: str = "domain_ops.construct_modular") -> dict:
        document = {
            "schema": MACHINE_EVIDENCE_SCHEMA,
            "operation_id": operation_id,
            "result": "PASS",
            "source_sha256": "1" * 64,
            "tree_sha256": "2" * 64,
            "commit_sha": "3" * 40,
            "protocol_sha256": "4" * 64,
            "test_sha256": "5" * 64,
            "platforms": [
                {
                    "platform": "macos-arm64",
                    "executor": executor_fixture(PLATFORMS["macos-arm64"]),
                    "target_triple": "aarch64-apple-darwin",
                    "archive": {
                        "name": "sema-cli-aarch64-apple-darwin.tar.xz",
                        "sha256": "a" * 64,
                        "member": "sema-cli-aarch64-apple-darwin/sema",
                    },
                    "report": "macos-arm64-report.json",
                    "report_sha256": "0" * 64,
                    "binary_sha256": "6" * 64,
                    "result": "PASS",
                },
                {
                    "platform": "linux-x86_64",
                    "executor": executor_fixture(PLATFORMS["linux-x86_64"]),
                    "target_triple": "x86_64-unknown-linux-gnu",
                    "archive": {
                        "name": "sema-cli-x86_64-unknown-linux-gnu.tar.xz",
                        "sha256": "b" * 64,
                        "member": "sema-cli-x86_64-unknown-linux-gnu/sema",
                    },
                    "report": "linux-x86_64-report.json",
                    "report_sha256": "0" * 64,
                    "binary_sha256": "7" * 64,
                    "result": "PASS",
                },
                {
                    "platform": "windows-x86_64",
                    "executor": executor_fixture(PLATFORMS["windows-x86_64"]),
                    "target_triple": "x86_64-pc-windows-msvc",
                    "archive": {
                        "name": "sema-cli-x86_64-pc-windows-msvc.zip",
                        "sha256": "c" * 64,
                        "member": "sema.exe",
                    },
                    "report": "windows-x86_64-report.json",
                    "report_sha256": "0" * 64,
                    "binary_sha256": "8" * 64,
                    "result": "PASS",
                },
            ],
        }
        for platform in document["platforms"]:
            platform["report_sha256"] = hashlib.sha256(
                self.report_bytes(document, platform)
            ).hexdigest()
        return document

    @staticmethod
    def report_bytes(document: dict, platform: dict) -> bytes:
        def case(case_id: str) -> dict:
            if case_id == "version":
                return {
                    "id": case_id,
                    "result": "PASS",
                    "exit_code": 0,
                    "stdout": "sema 0.1.0\n",
                    "stderr": "",
                    "elapsed_ms": 1,
                    "error": None,
                }
            if case_id.startswith("success."):
                return {
                    "id": case_id,
                    "result": "PASS",
                    "exit_code": 0,
                    "stdout": "4\n7\n2\n4\n",
                    "stderr": "",
                    "elapsed_ms": 1,
                    "error": None,
                }
            rejection, engine = case_id.split(".")[1:]
            kind = "BridgeArgumentError" if rejection == "bridge" else "TypeError"
            message = (
                "Python bridge does not understand modint values; convert explicitly to a tagged record or str"
                if rejection == "bridge"
                else "modint value must be an exact integer"
            )
            stderr = (
                "[sema] uncaught error — self-repair packet:\n## Error\n\n"
                f"**{kind}** — {message} [main.sema:1:1]\n"
                f"[sema] run failed: {kind}: {message} [main.sema:1:1]\n"
            )
            return {
                "id": case_id,
                "result": "PASS",
                "exit_code": 1,
                "stdout": "",
                "stderr": stderr,
                "elapsed_ms": 1,
                "error": {
                    "kind": kind,
                    "stage": "runtime-self-repair",
                    "message": message,
                    "output": "stderr",
                },
            }

        report = {
            "schema": "sema.scientific-machine-evidence-report/v3",
            "operation_id": document["operation_id"],
            "result": "PASS",
            "commit_sha": document["commit_sha"],
            "platform": platform["platform"],
            "executor": platform["executor"],
            "target_triple": platform["target_triple"],
            "binary_sha256": platform["binary_sha256"],
            "archive": platform["archive"],
            "python": {
                "implementation": "cpython",
                "version": "3.12.12",
                "machine": "arm64" if platform["platform"] == "macos-arm64" else "x86_64",
                "binary_sha256": "d" * 64,
            },
            "cases": [
                case(case_id)
                for case_id in (
                    "version",
                    "success.tree",
                    "success.vm",
                    "reject.tensor.tree",
                    "reject.tensor.vm",
                    "reject.matrix.tree",
                    "reject.matrix.vm",
                    "reject.bridge.tree",
                    "reject.bridge.vm",
                )
            ],
        }
        return (json.dumps(report, sort_keys=True, separators=(",", ":")) + "\n").encode()

    def validate_materialized(
        self,
        inventory: dict,
        documents: dict[str, dict | str],
        report_overrides: dict[str, bytes] | None = None,
    ) -> tuple[list[str], list[dict]]:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "Cargo.toml").write_text(
                '[workspace]\n[workspace.package]\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            markers = {}
            for anchor in inventory["anchors"].values():
                markers.setdefault(anchor["path"], []).append(anchor["contains"])
            for relative_path, path_markers in markers.items():
                path = root / relative_path
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("\n".join(path_markers), encoding="utf-8")
            for anchor_id, document in documents.items():
                if isinstance(document, dict):
                    for platform in document.get("platforms", []):
                        if isinstance(platform, dict) and isinstance(
                            platform.get("report"), str
                        ):
                            raw_report = (report_overrides or {}).get(platform["report"])
                            if raw_report is None:
                                raw_report = self.report_bytes(document, platform)
                            (root / platform["report"]).write_bytes(raw_report)
                path = root / inventory["anchors"][anchor_id]["path"]
                text = document if isinstance(document, str) else json.dumps(document)
                path.write_text(text, encoding="utf-8")
            return validate_inventory(inventory, root)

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

    def test_shipping_accepts_bound_machine_evidence_for_the_exact_platform_matrix(self) -> None:
        inventory = self.shipping_inventory()
        errors, rows = self.validate_materialized(
            inventory, {"machine.modular": self.machine_document()}
        )
        self.assertEqual(errors, [])
        shipping_rows = [row for row in rows if row["shipping"]]
        self.assertEqual(
            {(row["operation_id"], row["spelling"]) for row in shipping_rows},
            {
                ("domain_ops.construct_modular", "modint"),
                ("domain_ops.construct_modular", "Modular"),
            },
        )

    def test_shipping_rejects_stale_machine_evidence_operation_binding(self) -> None:
        inventory = self.shipping_inventory()
        errors, _ = self.validate_materialized(
            inventory, {"machine.modular": self.machine_document("lp.simplex")}
        )
        self.assertTrue(any("stale operation_id 'lp.simplex'" in error for error in errors))

    def test_shipping_rejects_marker_prose_and_nonpassing_machine_results(self) -> None:
        inventory = self.shipping_inventory()
        marker = inventory["anchors"]["machine.modular"]["contains"]
        errors, _ = self.validate_materialized(
            inventory, {"machine.modular": f"fabricated prose containing {marker}"}
        )
        self.assertTrue(any("invalid machine-evidence JSON" in error for error in errors))

        document = self.machine_document()
        document["result"] = "FAIL"
        errors, _ = self.validate_materialized(inventory, {"machine.modular": document})
        self.assertTrue(any("result must be PASS" in error for error in errors))

        document = self.machine_document()
        document["platforms"][0]["archive"]["member"] = "../sema"
        errors, _ = self.validate_materialized(inventory, {"machine.modular": document})
        self.assertTrue(any("member must be a safe path" in error for error in errors))

        document = self.machine_document()
        document["platforms"][0]["report_sha256"] = "0" * 64
        errors, _ = self.validate_materialized(inventory, {"machine.modular": document})
        self.assertTrue(any("report digest mismatch" in error for error in errors))

    def test_shipping_rejects_missing_or_duplicate_required_platforms(self) -> None:
        inventory = self.shipping_inventory()
        missing = self.machine_document()
        missing["platforms"].pop()
        duplicate = self.machine_document()
        duplicate["platforms"][-1] = copy.deepcopy(duplicate["platforms"][1])
        for document in (missing, duplicate):
            with self.subTest(platforms=document["platforms"]):
                errors, _ = self.validate_materialized(
                    inventory, {"machine.modular": document}
                )
                self.assertTrue(
                    any("each required platform exactly once" in error for error in errors)
                )

    def test_shipping_rejects_wrong_native_host_and_semantically_forged_report(self) -> None:
        inventory = self.shipping_inventory()
        wrong_host = self.machine_document()
        wrong_host["platforms"][0]["executor"]["host"]["machine"] = "x86_64"
        errors, _ = self.validate_materialized(
            inventory, {"machine.modular": wrong_host}
        )
        self.assertTrue(any("native host mismatch" in error for error in errors))

        forged = self.machine_document()
        platform = forged["platforms"][0]
        report = json.loads(self.report_bytes(forged, platform))
        report["cases"][1]["stdout"] = "forged\n"
        raw = (json.dumps(report, sort_keys=True, separators=(",", ":")) + "\n").encode()
        platform["report_sha256"] = hashlib.sha256(raw).hexdigest()
        errors, _ = self.validate_materialized(
            inventory,
            {"machine.modular": forged},
            {platform["report"]: raw},
        )
        self.assertTrue(any("semantic protocol check failed" in error for error in errors))

    def test_shipping_rejects_mixed_source_machine_evidence(self) -> None:
        inventory = self.shipping_inventory(
            "machine.modular.benchmark", "machine.modular.platform"
        )
        benchmark = self.machine_document()
        platform = self.machine_document()
        platform["source_sha256"] = "9" * 64
        errors, _ = self.validate_materialized(
            inventory,
            {
                "machine.modular.benchmark": benchmark,
                "machine.modular.platform": platform,
            },
        )
        self.assertTrue(any("machine evidence is mixed-source" in error for error in errors))

    def test_shipping_rejects_v2_executor_unknown_and_mixed_raw_identity(self) -> None:
        inventory = self.shipping_inventory()
        for mutate in (
            lambda d: d.update(schema="sema.scientific-machine-evidence/v2"),
            lambda d: d["platforms"][1]["executor"]["provenance"].update(environment="emulated"),
            lambda d: d["platforms"][2]["executor"]["provenance"].update(physical_architecture="arm64"),
            lambda d: d["platforms"][0].update(runner="macos-14"),
        ):
            document = self.machine_document()
            mutate(document)
            errors, _ = self.validate_materialized(inventory, {"machine.modular": document})
            self.assertTrue(errors)
        document = self.machine_document()
        platform = document["platforms"][0]
        report = json.loads(self.report_bytes(document, platform))
        report["executor"]["provenance"]["id"] = "a-different-executor"
        raw = (json.dumps(report, sort_keys=True, separators=(",", ":")) + "\n").encode()
        platform["report_sha256"] = hashlib.sha256(raw).hexdigest()
        errors, _ = self.validate_materialized(inventory, {"machine.modular": document}, {platform["report"]: raw})
        self.assertTrue(errors)

    def test_shipping_replays_typed_rejection_without_pinning_diagnostic_wording(self) -> None:
        inventory = self.shipping_inventory()
        document = self.machine_document()
        platform = document["platforms"][0]
        report = json.loads(self.report_bytes(document, platform))
        error_case = report["cases"][-1]
        old_message = error_case["error"]["message"]
        message = "actionable bridge argument diagnostic with new context"
        error_case["stderr"] = error_case["stderr"].replace(old_message, message)
        error_case["error"]["message"] = message
        raw = (json.dumps(report, sort_keys=True, separators=(",", ":")) + "\n").encode()
        platform["report_sha256"] = hashlib.sha256(raw).hexdigest()
        errors, _ = self.validate_materialized(inventory, {"machine.modular": document}, {platform["report"]: raw})
        self.assertEqual(errors, [])
        for field, wrong in (("kind", "JsonError"), ("stage", "static-check")):
            changed = copy.deepcopy(report)
            changed["cases"][-1]["error"][field] = wrong
            raw = (json.dumps(changed, sort_keys=True, separators=(",", ":")) + "\n").encode()
            platform["report_sha256"] = hashlib.sha256(raw).hexdigest()
            errors, _ = self.validate_materialized(inventory, {"machine.modular": document}, {platform["report"]: raw})
            self.assertTrue(errors)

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
