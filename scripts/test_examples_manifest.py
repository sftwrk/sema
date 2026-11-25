#!/usr/bin/env python3
"""Behavioral contracts for admitted corpus discovery, isolation and evidence."""
import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest

spec=importlib.util.spec_from_file_location("examples_manifest", Path(__file__).with_name("examples_manifest.py"))
gate=importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)

class ManifestContracts(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root=Path(self.temp.name)
        self.project=self.root/"examples/sample"
        (self.project/"src").mkdir(parents=True)
        (self.project/"src/main.sema").write_text("def main():\n    return 3\n")
        (self.project/"state").mkdir()
        (self.project/"state/input.json").write_text('[1,2]')
        self.row={"id":"sample","kind":"example","project":"examples/sample","namespace":"sample","entry":"src/main.sema","grade":"silver","source":["src/main.sema"],"metadata":[],"data":["state/input.json"],"profiles":[{"id":"native","lane":"portable","args":[],"env":{},"expected":"success","assure":True,"validators":[{"source":"result","assertions":[{"path":"","op":"eq","value":3}]}]}]}
        self.manifest={"schema":gate.SCHEMA,"discovery_roots":["examples"],"entries":[self.row],"packages":[],"external_lanes":[]}

    def test_exact_inventory_returns_admitted_source(self):
        self.assertEqual(gate.inventory(self.root,self.manifest),["examples/sample/src/main.sema"])

    def test_unknown_nested_entry_fails(self):
        extra=self.root/"examples/nested/unknown/src"
        extra.mkdir(parents=True)
        (extra/"main.sema").write_text("def main():\n    return 9\n")
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)

    def test_incorrect_project_namespace_fails_before_isolation(self):
        self.row["namespace"] = "unrelated_project"
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root, self.manifest)

    def test_unknown_selected_entry_does_not_create_execution_artifacts(self):
        destination = self.root / "execution"
        with self.assertRaises(gate.GateError):
            gate.run(
                self.root, self.manifest, self.root / "missing-cli",
                self.root / "missing-probe", destination, entry_id="unknown",
            )
        self.assertFalse(destination.exists())

    def test_missing_stale_duplicate_unclassified_sources_fail(self):
        (self.project/"src/extra.sema").write_text("def extra():\n    return 9\n")
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        (self.project/"src/extra.sema").unlink()
        self.manifest["entries"].append(dict(self.row))
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        self.manifest["entries"].pop()
        self.row["kind"]="unknown"
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        self.row["kind"]="example"
        (self.project/"src/main.sema").unlink()
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)

    def test_copy_admits_input_state_not_cache_output_or_environment(self):
        for unwanted in [".sema/runs/journal.jsonl",".venv/lib/cache.bin","node_modules/pkg/src/main.sema","src/__pycache__/cache.bin","state/last-run.json","out/result.json"]:
            path=self.project/unwanted
            path.parent.mkdir(parents=True,exist_ok=True)
            path.write_text("generated")
        gate.inventory(self.root,self.manifest)
        isolated=gate.isolate(self.root,self.manifest,self.row,self.root/"private")
        self.assertEqual((isolated/"state/input.json").read_text(),'[1,2]')
        self.assertEqual(sorted(p.relative_to(isolated).as_posix() for p in isolated.rglob('*') if p.is_file()),["src/main.sema","state/input.json"])
        other=gate.isolate(self.root,self.manifest,self.row,self.root/"other-engine")
        (isolated/"state/input.json").write_text('[]')
        self.assertEqual((other/"state/input.json").read_text(),'[1,2]')

    def test_none_and_journal_only_are_not_behavior(self):
        with self.assertRaises(gate.GateError):
            gate.validate(self.row,self.row["profiles"][0],self.project,{"result":None},"run.end ok")
        gate.validate(self.row,self.row["profiles"][0],self.project,{"result":3},"")

    def test_unknown_operation_and_wrong_actual_result_fail(self):
        with self.assertRaises(gate.GateError):
            gate.assert_value(3,{"op":"magic-pass","path":""})
        with self.assertRaises(gate.GateError):
            gate.assert_value(4,{"op":"eq","path":"","value":3})

    def test_empty_assurance_and_incomplete_do_not_pass(self):
        for text in ["  tests: 0/0 passed\n[sema assure] PASS (silver)","  tests: 1/1 passed\n[sema assure] INCOMPLETE (silver)"]:
            with self.assertRaises(gate.GateError):
                gate.assert_assure(text,"silver")
        gate.assert_assure("  tests: 1/1 passed\n[sema assure] PASS (silver)","silver")

    def test_data_parent_symlink_is_rejected_before_inventory_or_copy(self):
        outside=self.root/"external-data"
        outside.mkdir()
        (outside/"input.json").write_text('[7]')
        (self.project/"state/input.json").unlink()
        (self.project/"state").rmdir()
        (self.project/"state").symlink_to(outside,target_is_directory=True)
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        with self.assertRaises(gate.GateError):
            gate.isolate(self.root,self.manifest,self.row,self.root/"private")

    def test_dot_backslash_and_duplicate_alias_paths_fail(self):
        for name in ["state/./input.json","state//input.json",r"state\input.json"]:
            with self.assertRaises(gate.GateError):
                gate.relative(name)
        self.row["data"].append("state/./input.json")
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)

    def test_new_assurance_source_must_be_admitted(self):
        (self.project/"tests").mkdir()
        (self.project/"tests/extra.sema").write_text('test "actual arithmetic":\n    ensure 2 + 3 == 5\n')
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        self.row["source"].append("tests/extra.sema")
        self.assertEqual(gate.inventory(self.root,self.manifest),["examples/sample/src/main.sema","examples/sample/tests/extra.sema"])

    def test_unknown_lane_or_package_reference_fails(self):
        self.row["profiles"][0]["lane"]="unclassified"
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        self.row["profiles"][0]["lane"]="portable"
        self.row["packages"]=["not-installed-or-declared"]
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)

    def test_package_identity_metadata_and_source_inventory_reconcile(self):
        package=self.root/"sdk/sample"
        (package/"src").mkdir(parents=True)
        (package/"src/api.sema").write_text("pub def add(a: int):\n    return a + 1\n")
        (package/"sema-pkg.toml").write_text('[package]\nname = "sample_sdk"\nversion = "0.1.0"\n')
        descriptor={"id":"sample-sdk","project":"sdk/sample","namespace":"sample_sdk","version":"0.1.0","source":["src/api.sema"],"metadata":["sema-pkg.toml"]}
        self.manifest["packages"]=[descriptor]
        self.row["packages"]=["sample-sdk"]
        self.assertIn("sdk/sample/src/api.sema",gate.inventory(self.root,self.manifest))
        descriptor["version"]="0.2.0"
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        descriptor["version"]="0.1.0"
        self.manifest["packages"].append(dict(descriptor))
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        self.manifest["packages"].pop()
        (package/"src/unclassified.sema").write_text("def hidden():\n    return 0\n")
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)

    def test_external_lane_needs_unique_id_real_prerequisites_and_lifecycle(self):
        lane={"id":"real-driver","lane":"external","prerequisites":["Commissioned real driver/controller"],"lifecycle":{"kind":"owned-process","acceptance":["Actual command/fault/stop evidence and joined process termination"]}}
        self.manifest["external_lanes"]=[lane,dict(lane)]
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        self.manifest["external_lanes"].pop()
        lane["prerequisites"]=[]
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)
        lane["prerequisites"]=["Commissioned real driver/controller"]
        lane["lifecycle"]={}
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root,self.manifest)

    def test_valid_ten_hundred_and_thousand_property_cases_are_not_zero(self):
        for count in [10,100,1000]:
            gate.assert_assure(f"  tests: 1/1 passed\n    ✓ actual_property: {count} cases\n[sema assure] PASS (silver)","silver")
        with self.assertRaises(gate.GateError):
            gate.assert_assure("  tests: 1/1 passed\n    ✓ actual_property: 0 cases\n[sema assure] PASS (silver)","silver")

    def test_absence_and_nonempty_only_cannot_establish_positive_behavior(self):
        for validator in [{"source":"artifacts-absent","files":["out/accepted.json"]},{"source":"result","assertions":[{"path":"","op":"nonempty"}]}]:
            profile={**self.row["profiles"][0],"validators":[validator]}
            with self.assertRaises(gate.GateError):
                gate.validate(self.row,profile,self.project,{"result":"unmeasured narrative"},"")

    def test_consumer_mutations_are_bounded_to_declared_input_data(self):
        case={"id":"changed-input","expected":"success","mutations":[{"kind":"json-set","file":"state/input.json","path":"/0","value":9}],"validators":[{"source":"result","assertions":[{"path":"","op":"eq","value":9}]}]}
        gate.apply_case(self.project,self.row,case)
        self.assertEqual(json.loads((self.project/"state/input.json").read_text()),[9,2])
        case["mutations"][0]["file"]="src/main.sema"
        with self.assertRaises(gate.GateError):
            gate.validate_cases(self.row,{"cases":[case]})

    def portable_fixture(self):
        work = self.root / "retained"
        work.mkdir()
        subject = self.root / "subject.fixture"
        subject.write_bytes(b"identity fixture; never executed or claimed as a SEMA build")
        (work / "measurement.txt").write_text("retained measurement")
        report = {
            "schema": gate.EVIDENCE_SCHEMA, "portable_status": "PASS",
            "identity": {
                "artifact_directory": str(work), "scope": "full-manifest",
                "selected_entry": None, "runtime_only": False, "paired": True,
                "manifest_sha256": hashlib.sha256(json.dumps(self.manifest, sort_keys=True).encode()).hexdigest(),
                "binary_sha256": gate.software.sha(subject), "runtime_probe_sha256": gate.software.sha(subject),
            },
            "artifacts": gate.software.inventory(work),
        }
        return work, subject, report

    def test_selected_runtime_only_and_switched_subjects_cannot_qualify(self):
        work, subject, report = self.portable_fixture()
        for changed in [
            {"scope": "selected-entry", "selected_entry": "sample"},
            {"runtime_only": True}, {"paired": False},
            {"binary_sha256": "0" * 64}, {"manifest_sha256": "0" * 64},
        ]:
            candidate = copy.deepcopy(report)
            candidate["identity"].update(changed)
            with self.subTest(changed=changed), self.assertRaises(gate.GateError):
                gate.PortableReplay(self.root, self.manifest, candidate, work, subject, subject)
        (work / "measurement.txt").write_text("different retained bytes")
        with self.assertRaises(gate.software.Incomplete):
            gate.PortableReplay(self.root, self.manifest, report, work, subject, subject)

    def test_command_relocation_preserves_history_and_rejects_rehashed_invocation_changes(self):
        work, subject, report = self.portable_fixture()
        log = work / "probe.log"
        argv = [sys.executable, "-I", "-B", "-c", "print(7)"]
        gate.execute(argv, work, gate.environment({"env": {}}), log)
        report["artifacts"] = gate.software.inventory(work)
        relocated = self.root / "relocated"
        shutil.copytree(work, relocated)
        replay = gate.PortableReplay(self.root, self.manifest, report, relocated, subject, subject)
        actual = replay.command(log, argv, work, {"env": {}})
        self.assertEqual(actual.stdout, "7\n")
        self.assertEqual((work / "probe.log.command.json").read_bytes(), (relocated / "probe.log.command.json").read_bytes())
        command = json.loads((relocated / "probe.log.command.json").read_text())
        command["argv"][0] = "/unadmitted/program"
        (relocated / "probe.log.command.json").write_text(json.dumps(command))
        envelope = json.loads((relocated / "probe.log.execution.json").read_text())
        envelope["command"] = command
        (relocated / "probe.log.execution.json").write_text(json.dumps(envelope))
        report["artifacts"] = gate.software.inventory(relocated)
        replay = gate.PortableReplay(self.root, self.manifest, report, relocated, subject, subject)
        with self.assertRaises(gate.software.Incomplete):
            replay.command(log, argv, work, {"env": {}})

    def test_software_lane_inventory_cannot_be_replaced_by_operational_approval(self):
        manifest = {"external_lanes": [{"id": name} for name in sorted(gate.software.LANES | gate.OPERATIONAL_LANES)]}
        receipts = [f"{name}={self.root / (name + '.json')}" for name in sorted(gate.software.LANES)]
        self.assertEqual(set(gate.lane_receipts(receipts, manifest)), gate.software.LANES)
        for candidate in [receipts[:-1], receipts + [receipts[0]], receipts + [f"lean-production={self.root / 'approval.json'}"]]:
            with self.assertRaises(gate.GateError):
                gate.lane_receipts(candidate, manifest)

    def test_workload_deadlines_are_bounded_and_require_a_measured_basis(self):
        profile = self.row["profiles"][0]
        for value in (0, 3601, True, 1.5):
            profile["timeouts_seconds"] = {"run": value}
            profile["timeout_basis"] = "Measured unchanged workload."
            with self.assertRaises(gate.GateError):
                gate.inventory(self.root, self.manifest)
        profile["timeouts_seconds"] = {"run": 960}
        del profile["timeout_basis"]
        with self.assertRaises(gate.GateError):
            gate.inventory(self.root, self.manifest)


if __name__=="__main__":
    unittest.main()
