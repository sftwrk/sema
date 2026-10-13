#!/usr/bin/env python3
"""One explicit GitHub publication boundary; inspection and validation are default.

No tag creation, deletion, asset replacement, or partial-release takeover exists.
Existing immutable releases must match all metadata and every asset byte. On a
rerun, inspect reuses the release's real bundles before deciding equivalence.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from urllib.parse import quote
from validate_non_rust_licenses import MAX_ATTESTATION_BYTES
from workflow_gate import Incomplete, identity, required_phases, validate_receipt

BUNDLES = ('sema-build-provenance.sigstore.json', 'sema-release-sbom.sigstore.json')
EVIDENCE = 'domain_ops.construct_modular-machine-evidence-v3.json'

class PublicationError(RuntimeError):
    pass

def require(condition, message):
    if not condition:
        raise PublicationError(message)

def digest(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()

def run(argv, *, cwd=None):
    output = subprocess.check_output([str(x) for x in argv], cwd=cwd)
    if output:
        sys.stdout.buffer.write(output)
        sys.stdout.buffer.flush()
    return output

def api(gh, endpoint, *, binary=False):
    command = [gh, 'api', endpoint]
    if binary:
        command += ['-H', 'Accept: application/octet-stream']
    result = subprocess.run(command, capture_output=True, check=False)
    if result.returncode:
        # Only a documented HTTP 404 means absence; auth/rate/transport errors fail.
        if b'(HTTP 404)' in result.stderr:
            return None
        raise PublicationError(result.stderr.decode('utf-8', errors='replace'))
    return result.stdout if binary else json.loads(result.stdout)

def tag_commit(gh, repository, tag):
    value = api(gh, f'repos/{repository}/git/ref/tags/{quote(tag, safe="")}')
    require(value is not None, 'existing remote tag is required; never create/retag')
    obj = value['object']
    seen = set()
    while obj['type'] == 'tag':
        require(obj['sha'] not in seen, 'tag object cycle')
        seen.add(obj['sha'])
        obj = api(gh, f'repos/{repository}/git/tags/{obj["sha"]}')['object']
    require(obj['type'] == 'commit', 'tag does not resolve to a commit')
    return obj['sha']

def expected_metadata(manifest, tag):
    require(manifest.get('announcement_tag') == tag, 'manifest announcement tag mismatch')
    # Preserve the original workflow's printf '%s\\n' notes-file semantics.
    return {'tag_name': tag, 'name': manifest['announcement_title'], 'body': manifest['announcement_github_body'] + '\n', 'prerelease': manifest['announcement_is_prerelease'], 'draft': False}

def compare_metadata(release, expected):
    for field, value in expected.items():
        require(release.get(field) == value, 'conflicting release metadata: ' + field)

def compare_assets(expected, actual):
    require(set(expected) == set(actual), 'conflicting/unowned partial release asset inventory')
    require(expected == actual, 'conflicting published asset digest or size')

def assets(gh, repository, release_id):
    result = []
    page = 1
    while True:
        rows = api(gh, f'repos/{repository}/releases/{release_id}/assets?per_page=100&page={page}')
        require(isinstance(rows, list), 'release asset enumeration failed')
        result.extend(rows)
        if len(rows) < 100:
            return result
        page += 1

def validate(args, directory):
    run([sys.executable, 'scripts/validate_non_rust_licenses.py', '--surface', 'github-cargo-dist', '--dist-manifest', directory / 'dist-manifest.json', '--artifacts-dir', directory, '--artifact-phase', 'hosted'], cwd=args.source)
    run([sys.executable, 'scripts/scientific_machine_evidence.py', 'verify-release', '--root', args.source, '--evidence', directory / EVIDENCE, '--artifacts-dir', directory], cwd=args.source)
    ledger = directory / 'sema-release-subjects.sha256'
    for line in ledger.read_text(encoding='utf-8').splitlines():
        expected, name = line.split(maxsplit=1)
        name = name.lstrip('*')
        require(Path(name).name == name, 'unsafe subject ledger path')
        subject = directory / name
        require(digest(subject) == expected, 'subject changed before cryptographic verification')
        for bundle, predicate in zip(BUNDLES, ('https://slsa.dev/provenance/v1', 'https://spdx.dev/Document/v2.3')):
            run([args.gh, 'attestation', 'verify', subject, '--bundle', directory / bundle, '--repo', args.repository, '--signer-workflow', args.repository + '/.github/workflows/release.yml', '--source-digest', args.commit, '--source-ref', 'refs/tags/' + args.tag, '--predicate-type', predicate, '--format', 'json'])

def existing_equivalent(args, release, expected):
    compare_metadata(release, expected)
    listed = assets(args.gh, args.repository, release['id'])
    names = [row['name'] for row in listed]
    require(len(names) == len(set(names)) and all(Path(name).name == name for name in names), 'duplicate/unsafe remote asset name')
    local_names = {p.name for p in args.artifacts.iterdir()}
    require(set(names) == local_names | set(BUNDLES), 'conflicting/unowned partial release asset inventory')
    with tempfile.TemporaryDirectory(prefix='sema-published-') as temporary:
        directory = Path(temporary)
        expected_digests, actual_digests = {}, {}
        for row in listed:
            require(row['state'] == 'uploaded', 'unowned incomplete release upload')
            local = args.artifacts / row['name']
            require(row['size'] == local.stat().st_size if local.exists() else row['name'] in BUNDLES and 0 < row['size'] <= MAX_ATTESTATION_BYTES, 'published asset size conflicts with expected subject')
            content = api(args.gh, f'repos/{args.repository}/releases/assets/{row["id"]}', binary=True)
            require(content is not None, 'published asset disappeared')
            require(len(content) == row['size'], 'published asset download is incomplete')
            path = directory / row['name']
            path.write_bytes(content)
            actual_digests[path.name] = {'sha256': digest(path), 'size': len(content)}
            local = args.artifacts / path.name
            if local.exists():
                expected_digests[path.name] = {'sha256': digest(local), 'size': local.stat().st_size}
            else:
                require(path.name in BUNDLES, 'non-bundle local subject is absent')
                # Genuine existing signature bundles are reusable only after validation below.
                expected_digests[path.name] = actual_digests[path.name]
        compare_assets(expected_digests, actual_digests)
        validate(args, directory)
    require(tag_commit(args.gh, args.repository, args.tag) == args.commit, 'remote tag changed during inspection')
    return 'already-published'

def qualified_payload(args):
    source = identity(args.source)
    require(source['commit'] == args.commit, 'qualified source commit mismatch')
    qualification = validate_receipt(args.qualification_receipt, source)
    require(qualification['phase'] == 'full', 'publication requires complete software qualification')
    require(qualification['tag'] == args.tag, 'publication tag differs from qualified tag')
    reports = [args.qualification_receipt.parent / row['path'] for row in qualification['outputs'] if Path(row['path']).name == 'qualification.json']
    require(len(reports) == 1, 'full qualification summary missing')
    summary = json.loads(reports[0].read_text())
    require(summary['scope'] == 'software-release' and set(summary['phases']) == required_phases(), 'publication qualification omitted a required phase')
    prehost = validate_receipt(args.prehost_receipt, source)
    require(prehost['phase'] == 'prehost-assembly' and summary['phases']['prehost-assembly'] == digest(args.prehost_receipt), 'prehost subjects are not the qualified subject set')
    require(prehost['tag'] == args.tag, 'prehost tag differs from publication tag')
    expected = {Path(row['path']).name: row['sha256'] for row in prehost['outputs']}
    require(len(expected) == len(prehost['outputs']), 'ambiguous qualified payload names')
    actual = {path.name: digest(path) for path in args.artifacts.iterdir() if path.name not in BUNDLES}
    require(actual == expected, 'publication artifacts differ from fully qualified subjects')

def publication(args):
    require(args.repository == 'Xpitfire/sema', 'publication repository is not the reviewed release surface')
    qualified_payload(args)
    require(run(['git', 'rev-parse', 'HEAD'], cwd=args.source).decode().strip() == args.commit, 'candidate HEAD mismatch')
    require(not run(['git', 'status', '--porcelain', '--untracked-files=no'], cwd=args.source).strip(), 'tracked source is dirty')
    run(['git', 'check-ref-format', 'refs/tags/' + args.tag], cwd=args.source)
    require(tag_commit(args.gh, args.repository, args.tag) == args.commit, 'remote tag/commit conflict')
    manifest = json.loads((args.artifacts / 'dist-manifest.json').read_text())
    expected = expected_metadata(manifest, args.tag)
    endpoint = f'repos/{args.repository}/releases/tags/{quote(args.tag, safe="")}'
    release = api(args.gh, endpoint)
    if release is not None:
        return existing_equivalent(args, release, expected)
    if not args.publish:
        return 'publication-prerequisite: genuine GitHub signing bundles and explicit --publish'
    validate(args, args.artifacts)
    require(tag_commit(args.gh, args.repository, args.tag) == args.commit, 'remote tag changed before publication')
    with tempfile.TemporaryDirectory(prefix='sema-release-notes-') as temporary:
        notes = Path(temporary) / 'notes.txt'
        notes.write_text(expected['body'], encoding='utf-8')
        command = [args.gh, 'release', 'create', '--repo', args.repository, '--verify-tag', '--target', args.commit, '--title', expected['name'], '--notes-file', str(notes)]
        if expected['prerelease']:
            command.append('--prerelease')
        command += ['--', args.tag, *[str(p) for p in sorted(args.artifacts.iterdir())]]
        result = subprocess.run(command, check=False)
    # A simultaneous publisher is accepted only if its final state is identical.
    # A partial state is never clobbered/resumed/deleted, even after our own failure.
    release = api(args.gh, endpoint)
    require(release is not None, f'publication failed ({result.returncode}); no complete release exists')
    existing_equivalent(args, release, expected)
    return 'published' if result.returncode == 0 else 'already-published'

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--source', type=Path, required=True)
    parser.add_argument('--artifacts', type=Path, required=True)
    parser.add_argument('--qualification-receipt', type=Path, required=True)
    parser.add_argument('--prehost-receipt', type=Path, required=True)
    parser.add_argument('--repository', default='Xpitfire/sema')
    parser.add_argument('--tag', required=True)
    parser.add_argument('--commit', required=True)
    parser.add_argument('--gh', default='gh')
    parser.add_argument('--publish', action='store_true', help='explicit external mutation authorization, never inferred from environment')
    args = parser.parse_args()
    args.source = args.source.resolve()
    args.artifacts = args.artifacts.resolve()
    args.qualification_receipt = args.qualification_receipt.resolve()
    args.prehost_receipt = args.prehost_receipt.resolve()
    try:
        status = publication(args)
        print(status)
        if os.environ.get('GITHUB_OUTPUT'):
            with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as stream:
                stream.write('already_published=' + str(status == 'already-published').lower() + '\n')
        return 0
    except (PublicationError, Incomplete, OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print('INCOMPLETE: ' + str(error), file=sys.stderr)
        return 2

if __name__ == '__main__':
    raise SystemExit(main())
