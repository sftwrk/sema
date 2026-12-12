#!/usr/bin/env python3
import json
import re
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
import workflow_gate as gate

class PhaseEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.subject = self.root / 'subject.bin'
        self.subject.write_bytes(b'source-bound native subject\0')
        self.log = self.root / 'command.stdout'
        self.log.write_bytes(b'actual retained command output\n')
        self.identity = {'commit':'1' * 40, 'tree':'2' * 40, 'submodules':'', 'dispatcher_sha256':'3' * 64}
        self.receipt = self.root / 'receipt.json'
        self.row = {'schema':gate.SCHEMA, 'phase':'security', 'status':'PASS', 'source':self.identity, 'commands':[{'name':'security', 'exit':0, 'stdout':{'path':self.log.name, 'sha256':gate.digest(self.log)}, 'stderr':{'path':self.log.name, 'sha256':gate.digest(self.log)}}], 'outputs':[{'path':self.subject.name, 'sha256':gate.digest(self.subject)}]}
        self.row['commands'] = [self.row['commands'][0] | {'name':name} for name in sorted(gate.required_commands('security'))]
        gate.save(self.receipt, self.row)

    def test_exact_subject_can_be_reused_without_reexecution(self):
        original = self.subject.read_bytes()
        self.assertEqual(gate.validate_receipt(self.receipt, self.identity)['phase'], 'security')
        self.assertEqual(gate.validate_receipt(self.receipt, self.identity), self.row)
        self.assertEqual(self.subject.read_bytes(), original)

    def test_same_filename_changed_bytes_is_stale(self):
        self.subject.write_bytes(b'different candidate')
        with self.assertRaisesRegex(gate.Incomplete, 'stale phase output'):
            gate.validate_receipt(self.receipt, self.identity)

    def test_source_change_cannot_reuse_success(self):
        with self.assertRaisesRegex(gate.Incomplete, 'stale or mixed source'):
            gate.validate_receipt(self.receipt, self.identity | {'tree':'4' * 40})

    def test_command_deletion_cannot_shorten_phase(self):
        self.row['commands'][0]['name'] = 'tool-python'
        gate.save(self.receipt, self.row)
        with self.assertRaisesRegex(gate.Incomplete, 'omitted phase command'):
            gate.validate_receipt(self.receipt, self.identity)

    def test_tampered_command_log_cannot_reuse_success(self):
        self.log.write_bytes(b'forged diagnostics')
        with self.assertRaisesRegex(gate.Incomplete, 'stale command log'):
            gate.validate_receipt(self.receipt, self.identity)

    def test_failed_command_and_incomplete_phase_are_not_evidence(self):
        for mutation in ({'status':'INCOMPLETE'}, {'commands':[self.row['commands'][0] | {'exit':2}]}):
            gate.save(self.receipt, self.row | mutation)
            with self.assertRaises(gate.Incomplete):
                gate.validate_receipt(self.receipt, self.identity)

    def test_full_requires_every_phase_target_and_language(self):
        required = gate.required_phases()
        self.assertEqual(len([p for p in required if p.startswith('native-artifacts:')]), 3)
        self.assertEqual(len([p for p in required if p.startswith('security-analysis:')]), 4)
        self.assertIn('windows-installers', required)
        self.assertIn('final-software-qualification', required)
        with self.assertRaisesRegex(gate.Incomplete, 'omitted/extra phases'):
            gate.Gate.full(SimpleNamespace(a=SimpleNamespace(receipt=[self.receipt]), before=self.identity, work=self.root))

    def test_software_pass_preserves_unqualified_operational_status(self):
        report = {'software_status':'PASS', 'operational_status':'UNQUALIFIED', 'full_status':'INCOMPLETE', 'portable_status':'PASS'}
        self.assertEqual(gate.software_qualification(report), {key:report[key] for key in ('software_status','operational_status','full_status')})
        self.assertEqual(report['full_status'], 'INCOMPLETE')

    def test_portable_pass_and_generic_pass_do_not_qualify_software(self):
        for report in ({'software_status':'INCOMPLETE','operational_status':'UNQUALIFIED','full_status':'INCOMPLETE','portable_status':'PASS'}, {'status':'PASS'}):
            with self.assertRaises((gate.Incomplete, KeyError)):
                gate.software_qualification(report)

    def test_named_lane_inputs_are_explicit_absolute_and_unique(self):
        value = 'lean-development=' + str(self.receipt)
        self.assertEqual(gate.lane_paths([value]), [self.receipt])
        for values in ([value, value], ['lean-development=receipt.json'], ['missing=' + str(self.root / 'missing.json')]):
            with self.assertRaises(gate.Incomplete):
                gate.lane_paths(values)

    def test_implementation_completion_is_never_release_pass(self):
        report = {'portable_status':'PASS', 'software_status':'INCOMPLETE', 'operational_status':'UNQUALIFIED', 'full_status':'INCOMPLETE'}
        self.assertEqual(gate.completion_status('verify'), 'IMPLEMENTATION_PASS')
        self.assertEqual(gate.implementation_qualification(report)['software_status'], 'INCOMPLETE')
        with self.assertRaises(gate.Incomplete):
            gate.implementation_qualification(report | {'software_status':'PASS'})

    def test_relocated_inputs_use_bound_relative_bytes_not_historical_paths(self):
        record = {'path':'/historical/host/subject.bin', 'work_relative':'subject.bin', 'sha256':gate.digest(self.subject)}
        self.assertTrue(gate.relocated_input(self.root, record).samefile(self.subject))
        self.subject.write_bytes(b'changed')
        with self.assertRaisesRegex(gate.Incomplete, 'stale'):
            gate.relocated_input(self.root, record)
        with self.assertRaisesRegex(gate.Incomplete, 'reference'):
            gate.relocated_input(self.root, record | {'work_relative':'../outside'})

    def test_publish_intent_without_tag_fails_before_execution(self):
        result = gate.main(['plan', '--source', str(self.root / 'source'), '--work', str(self.root), '--publish-intent'])
        self.assertEqual(result, 2)

    def test_actual_process_failure_is_recorded_with_both_streams(self):
        instance = object.__new__(gate.Gate)
        instance.out = self.root
        instance.source = self.root
        instance.env = {}
        instance.commands = []
        with self.assertRaisesRegex(gate.Incomplete, 'exited 7'):
            instance.run('failure', [sys.executable, '-c', 'import sys; sys.stdout.write("diagnostic-out"); sys.stderr.write("diagnostic-error"); raise SystemExit(7)'])
        record = instance.commands[0]
        self.assertEqual(record['exit'], 7)
        self.assertEqual((self.root / record['stdout']['path']).read_text(), 'diagnostic-out')
        self.assertEqual((self.root / record['stderr']['path']).read_text(), 'diagnostic-error')
        self.assertEqual(gate.digest(self.root / record['stderr']['path']), record['stderr']['sha256'])

class ScientificSplitTests(unittest.TestCase):
    def test_workspace_skips_exactly_the_packages_the_scientific_gate_tests(self):
        # The scientific gate runs these packages' test targets with the oracle lanes
        # required. Excluding a package it does not test would drop that package's tests.
        script = (Path(__file__).resolve().parent / 'run_scientific_release_gates.sh').read_text(encoding='utf-8')
        tested = re.findall(r'^"\$\{CARGO\}" test --offline -p (\S+) --all-targets', script, re.M)
        self.assertTrue(tested)
        self.assertEqual(sorted(tested), sorted(gate.SCIENTIFIC_PACKAGES))
        self.assertEqual(gate.workspace_test_args(), ['test', '--locked', '--workspace', '--exclude', 'sema-math', '--exclude', 'sema-runtime', '--all-targets', '--no-fail-fast'])


class RetainedGraphTests(unittest.TestCase):
    setUp = PhaseEvidenceTests.setUp
    def args(self, phase):
        return SimpleNamespace(phase=phase, source=self.root / 'source', work=self.root, receipt=[], lane_evidence=[], executor_provenance=None, subjects=None, portable_evidence=None, portable_artifacts=None, verification_tools=None, lane_subjects=None, binary_build_receipt=None, runtime_probe_build_receipt=None)

    def parent_receipt(self):
        parent = self.root / 'parent.json'
        own_output = self.root / 'parent.stdout'
        own_output.write_bytes(b'unchanged parent evidence')
        record = {'path':own_output.name, 'sha256':gate.digest(own_output)}
        commands = [row | {'stdout':record, 'stderr':record} for row in self.row['commands']]
        gate.save(parent, self.row | {'commands':commands, 'outputs':[record], 'inputs': {'phase:security': {'path':str(self.receipt), 'work_relative':'receipt.json', 'sha256':gate.digest(self.receipt)}}})
        return parent

    def test_unchanged_parent_json_does_not_hide_changed_child_log(self):
        parent = self.parent_receipt()
        before = gate.digest(parent)
        gate.validate_receipt_graph(parent, self.identity, self.root)
        self.log.write_bytes(b'tampered prerequisite command output')
        self.assertEqual(gate.digest(parent), before)
        gate.validate_receipt(parent, self.identity)  # index-only validation misses the defect
        with self.assertRaisesRegex(gate.Incomplete, 'stale command log'):
            gate.validate_receipt_graph(parent, self.identity, self.root)

    def test_missing_prerequisite_archive_rejects_unchanged_indices(self):
        parent = self.parent_receipt()
        before = gate.digest(parent), gate.digest(self.receipt)
        self.subject.unlink()
        self.assertEqual((gate.digest(parent), gate.digest(self.receipt)), before)
        gate.validate_receipt(parent, self.identity)
        with self.assertRaises((gate.Incomplete, OSError)):
            gate.validate_receipt_graph(parent, self.identity, self.root)

    def test_tooling_inputs_bind_docs_and_actual_compiler(self):
        args = self.args('tooling')
        target = args.source / 'target'
        target.mkdir(parents=True)
        binary = target / 'sema'
        binary.write_bytes(b'actual compiler A')
        docs = target / 'sema-docs-cli.json'
        gate.save(docs, {'binary':'target/sema', 'binary_sha256':gate.digest(binary)})
        args.binary_build_receipt = self.root / 'cli-build.json'
        args.binary_build_receipt.write_text('{"schema":"sema.software-build/v1"}')
        original = gate.input_identities(args)
        self.assertEqual(set(original), {'docs-receipt', 'docs-binary', 'docs-build-receipt'})
        binary.write_bytes(b'actual compiler B')
        with self.assertRaisesRegex(gate.Incomplete, 'compiled subject'):
            gate.input_identities(args)
        gate.save(docs, {'binary':'target/sema', 'binary_sha256':gate.digest(binary)})
        self.assertNotEqual(original, gate.input_identities(args))
        current = gate.input_identities(args)
        args.binary_build_receipt.write_text('{"schema":"sema.software-build/v1","different":"build"}')
        self.assertNotEqual(current, gate.input_identities(args))
        docs.unlink()
        with self.assertRaises(OSError):
            gate.input_identities(args)

    def test_full_requires_explicit_build_and_validator_inputs(self):
        args = self.args('full')
        for field in ('verification_tools', 'lane_subjects', 'binary_build_receipt', 'runtime_probe_build_receipt'):
            with self.assertRaisesRegex(gate.Incomplete, 'explicit'):
                gate.input_identities(args)
            path = self.root / (field + '.json')
            path.write_text('{}')
            setattr(args, field, path)
        self.assertEqual(set(gate.input_identities(args)), {'verification-tools', 'lane-subjects', 'binary-build-receipt', 'runtime-probe-build-receipt'})
        original = gate.input_identities(args)
        args.lane_subjects.write_text('{"different":"caller selection"}')
        self.assertNotEqual(original['lane-subjects']['sha256'], gate.input_identities(args)['lane-subjects']['sha256'])
        args.lane_subjects.unlink()
        with self.assertRaises(OSError):
            gate.input_identities(args)


if __name__ == '__main__':
    unittest.main()
