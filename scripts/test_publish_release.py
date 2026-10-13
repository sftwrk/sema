#!/usr/bin/env python3
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock
import publish_release as release

class PublicationStateTests(unittest.TestCase):
    def setUp(self):
        self.expected = {'tag_name':'v0.1.0', 'name':'Sema 0.1.0', 'body':'Exact notes\n', 'prerelease':False, 'draft':False}
        self.assets = {'sema.tar.xz':{'sha256':'a' * 64, 'size':512}, 'evidence.json':{'sha256':'b' * 64, 'size':42}}

    def test_existing_exact_state_is_equivalent(self):
        release.compare_metadata(self.expected | {'id':42, 'target_commitish':'main'}, self.expected)
        release.compare_assets(self.assets, dict(self.assets))

    def test_announcement_notes_preserve_existing_file_semantics(self):
        manifest = {'announcement_tag':'v0.1.0', 'announcement_title':'Sema 0.1.0', 'announcement_github_body':'Exact notes', 'announcement_is_prerelease':False}
        self.assertEqual(release.expected_metadata(manifest, 'v0.1.0'), self.expected)

    def test_unqualified_publication_never_reaches_github_api(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            args = SimpleNamespace(repository='Xpitfire/sema', source=directory, commit='f'*40, qualification_receipt=directory / 'absent.json')
            with mock.patch.object(release, 'identity', return_value={'commit':args.commit}), mock.patch.object(release, 'api') as api:
                with self.assertRaises(FileNotFoundError):
                    release.publication(args)
                api.assert_not_called()

    def test_every_announcement_field_is_immutable(self):
        for field, changed in [('tag_name','v9.9.9'), ('name','new title'), ('body','Exact notes'), ('prerelease',True), ('draft',True)]:
            with self.subTest(field=field), self.assertRaisesRegex(release.PublicationError, 'metadata'):
                release.compare_metadata(self.expected | {field:changed}, self.expected)

    def test_filename_equality_does_not_imply_subject_identity(self):
        altered = dict(self.assets)
        altered['sema.tar.xz'] = {'sha256':'c' * 64, 'size':512}
        with self.assertRaisesRegex(release.PublicationError, 'digest'):
            release.compare_assets(self.assets, altered)

    def test_unowned_partial_and_extra_assets_fail(self):
        for actual in ({'sema.tar.xz':self.assets['sema.tar.xz']}, self.assets | {'unexpected':{'sha256':'d' * 64,'size':1}}):
            with self.assertRaisesRegex(release.PublicationError, 'partial'):
                release.compare_assets(self.assets, actual)

    def test_annotated_tag_peels_to_exact_commit(self):
        replies = [{'object':{'type':'tag','sha':'1' * 40}}, {'object':{'type':'commit','sha':'2' * 40}}]
        with mock.patch.object(release, 'api', side_effect=replies) as api:
            self.assertEqual(release.tag_commit('gh','Xpitfire/sema','v0.1.0'), '2' * 40)
            self.assertEqual(api.call_count, 2)

    def test_missing_tag_and_tag_object_cycle_fail(self):
        for replies in ([None], [{'object':{'type':'tag','sha':'1' * 40}}, {'object':{'type':'tag','sha':'1' * 40}}]):
            with mock.patch.object(release, 'api', side_effect=replies), self.assertRaises(release.PublicationError):
                release.tag_commit('gh','Xpitfire/sema','v0.1.0')

    def test_validation_requires_both_real_cryptographic_predicates_per_subject(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            subject = directory / 'subject.tar.xz'
            subject.write_bytes(b'exact artifact bytes')
            (directory / 'sema-release-subjects.sha256').write_text(release.digest(subject) + ' *subject.tar.xz\n')
            args = SimpleNamespace(source=directory, gh='selected-gh', repository='Xpitfire/sema', commit='f'*40, tag='v0.1.0')
            with mock.patch.object(release, 'run', return_value=b'') as run:
                release.validate(args, directory)
            calls = [call.args[0] for call in run.call_args_list]
            self.assertEqual(len(calls), 4)
            self.assertIn('--artifact-phase', calls[0])
            self.assertIn('verify-release', calls[1])
            for command, predicate in zip(calls[2:], ('https://slsa.dev/provenance/v1','https://spdx.dev/Document/v2.3')):
                self.assertEqual(command[:3], ['selected-gh','attestation','verify'])
                self.assertEqual(command[command.index('--source-digest')+1], 'f'*40)
                self.assertEqual(command[command.index('--source-ref')+1], 'refs/tags/v0.1.0')
                self.assertEqual(command[command.index('--predicate-type')+1], predicate)
                self.assertIn('--signer-workflow', command)
            subject.write_bytes(b'stale bytes')
            with mock.patch.object(release, 'run', return_value=b'') as run, self.assertRaisesRegex(release.PublicationError, 'subject changed'):
                release.validate(args, directory)
            self.assertEqual(run.call_count, 2)

    def test_gh_auth_error_is_not_absent_release(self):
        result = SimpleNamespace(returncode=4, stdout=b'', stderr=b'authentication required')
        with mock.patch.object(release.subprocess, 'run', return_value=result), self.assertRaisesRegex(release.PublicationError, 'authentication'):
            release.api('gh','repos/Xpitfire/sema/releases/tags/v0.1.0')

if __name__ == '__main__':
    unittest.main()
