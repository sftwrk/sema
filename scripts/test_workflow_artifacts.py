#!/usr/bin/env python3
"""Consumer-visible retry/transport regressions; no GitHub access."""
import hashlib
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
import zipfile
import workflow_artifacts as transport

class ArtifactTransportTests(unittest.TestCase):
    def job(self, name, attempt, success=True):
        return {'id': 100 + attempt, 'name': name, 'run_attempt': attempt, 'status': 'completed', 'conclusion': 'success' if success else 'failure', 'started_at': f'2026-10-{attempt:02d}T00:00:00Z', 'completed_at': f'2026-10-{attempt:02d}T01:00:00Z'}

    def artifact(self, family, attempt, identifier):
        return {'id': identifier, 'name': family + '-' + str(attempt), 'expired': False, 'workflow_run': {'id': 42, 'head_sha': 'a' * 40}, 'created_at': f'2026-10-{attempt:02d}T00:30:00Z', 'digest': 'sha256:' + 'b' * 64}

    def select(self, artifacts, jobs, families, attempt=2):
        return transport.select(artifacts, jobs, families, 42, 'a' * 40, attempt)

    def test_pull_request_run_head_is_not_confused_with_checked_out_merge(self):
        run = {'event':'pull_request', 'head_sha':'a' * 40}
        # The payload's merge_commit_sha may still name the previous test merge.
        event = {'pull_request': {'head':{'sha':'a' * 40}, 'merge_commit_sha':'d' * 40}}
        transport.source_context(run, 'b' * 40, event, parents=['e' * 40, 'a' * 40])
        transport.source_context(run, 'a' * 40)
        with self.assertRaisesRegex(ValueError, 'source context'):
            transport.source_context(run, 'c' * 40, event, parents=['e' * 40, 'f' * 40])
        with self.assertRaisesRegex(ValueError, 'source context'):
            transport.source_context(run, 'c' * 40, event, parents=['a' * 40])
        with self.assertRaisesRegex(ValueError, 'source context'):
            transport.source_context(run | {'event':'push'}, 'b' * 40, event, parents=['e' * 40, 'a' * 40])
        with self.assertRaisesRegex(ValueError, 'source context'):
            transport.source_context(run, 'b' * 40, {'pull_request': {'head':{'sha':'f' * 40}}}, parents=['e' * 40, 'a' * 40])

    def test_commit_parents_reads_a_real_merge_commit(self):
        with tempfile.TemporaryDirectory() as directory:
            git = ['git', '-C', directory, '-c', 'user.name=t', '-c', 'user.email=t@example.invalid', '-c', 'commit.gpgsign=false']
            run = lambda *arguments: subprocess.run([*git, *arguments], check=True, capture_output=True, text=True).stdout.strip()
            run('init', '-q', '-b', 'base')
            run('commit', '-q', '--allow-empty', '-m', 'base')
            base = run('rev-parse', 'HEAD')
            run('checkout', '-q', '-b', 'head')
            run('commit', '-q', '--allow-empty', '-m', 'head')
            head = run('rev-parse', 'HEAD')
            run('checkout', '-q', 'base')
            run('commit', '-q', '--allow-empty', '-m', 'base 2')
            base2 = run('rev-parse', 'HEAD')
            run('merge', '-q', '--no-ff', '-m', 'merge', 'head')
            merge = run('rev-parse', 'HEAD')
            self.assertEqual(transport.commit_parents(merge, Path(directory)), [base2, head])
            self.assertEqual(transport.commit_parents(base, Path(directory)), [])
            with self.assertRaisesRegex(ValueError, 'invalid source commit'):
                transport.commit_parents('HEAD', Path(directory))

    def test_failed_host_retry_uses_actual_successful_attempt_ids(self):
        families = ['prehost-release', 'qualification-full']
        rows = self.select([self.artifact(f, 1, n) for n, f in enumerate(families, 10)], [self.job('prehost', 1), self.job('qualification', 1), self.job('host', 2, False)], families)
        self.assertEqual([row['id'] for row in rows], [10, 11])
        self.assertEqual([row['attempt'] for row in rows], [1, 1])

    def test_partial_matrix_rerun_selects_each_cell_once(self):
        families = ['artifacts-build-local-' + target for target in transport.TARGETS]
        jobs = [self.job(transport.PRODUCERS[f][0], 1) for f in families]
        artifacts = [self.artifact(f, 1, n) for n, f in enumerate(families, 10)]
        jobs += [self.job(transport.PRODUCERS[families[1]][0], 2)]
        artifacts += [self.artifact(families[1], 2, 20)]
        rows = self.select(artifacts, jobs, families)
        self.assertEqual([row['id'] for row in rows], [10, 20, 12])
        self.assertEqual([row['attempt'] for row in rows], [1, 2, 1])

    def test_newer_failed_producer_cannot_fall_back_to_old_success(self):
        with self.assertRaisesRegex(ValueError, 'latest producer'):
            self.select([self.artifact('prehost-release', 1, 10)], [self.job('prehost', 1), self.job('prehost', 2, False)], ['prehost-release'])

    def test_artifact_must_belong_to_exact_successful_attempt(self):
        with self.assertRaisesRegex(ValueError, 'missing/ambiguous'):
            self.select([self.artifact('prehost-release', 1, 10)], [self.job('prehost', 2)], ['prehost-release'])
        for mutation in ({'expired': True}, {'workflow_run': {'id': 41, 'head_sha': 'a' * 40}}, {'digest': None}, {'created_at': '2026-10-03T00:00:00Z'}):
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                self.select([self.artifact('prehost-release', 1, 10) | mutation], [self.job('prehost', 1)], ['prehost-release'])

    def test_ambiguous_reusable_job_and_duplicate_artifact_rejected(self):
        artifact = self.artifact('prehost-release', 1, 10)
        with self.assertRaisesRegex(ValueError, 'ambiguous producing'):
            self.select([artifact], [self.job('first / prehost', 1), self.job('second / prehost', 1)], ['prehost-release'])
        with self.assertRaisesRegex(ValueError, 'missing/ambiguous'):
            self.select([artifact, artifact | {'id': 11}], [self.job('prehost', 1)], ['prehost-release'])

    def archive(self, name, data):
        stream = io.BytesIO()
        with zipfile.ZipFile(stream, 'w') as archive:
            archive.writestr(name, data)
        raw = stream.getvalue()
        return raw, 'sha256:' + hashlib.sha256(raw).hexdigest()

    def test_identical_payload_reuse_and_conflict_no_overwrite(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            raw, digest = self.archive('release.tar.gz', b'exact')
            transport.unpack(raw, root, digest)
            transport.unpack(raw, root, digest)
            different, changed = self.archive('release.tar.gz', b'different')
            with self.assertRaisesRegex(ValueError, 'refusing overwrite'):
                transport.unpack(different, root, changed)
            self.assertEqual((root / 'release.tar.gz').read_bytes(), b'exact')

    def test_archive_digest_and_traversal_are_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            raw, digest = self.archive('../escape', b'x')
            with self.assertRaisesRegex(ValueError, 'digest mismatch'):
                transport.unpack(raw, Path(temporary), 'sha256:' + '0' * 64)
            with self.assertRaisesRegex(ValueError, 'unsafe artifact'):
                transport.unpack(raw, Path(temporary), digest)

if __name__ == '__main__':
    unittest.main()
