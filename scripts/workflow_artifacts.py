#!/usr/bin/env python3
"""Read-only same-run artifact transport, not a qualification/attestation engine.

Select each producer (including each matrix cell) independently. Never infer a
producer attempt from the consumer attempt, merge wildcard artifacts, or fall
back behind a newer failed producer. Existing identical files are reusable;
conflicting files are never overwritten. Canonical consumers validate evidence.
"""
from __future__ import annotations
import argparse
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import zipfile

TARGETS = ('aarch64-apple-darwin', 'x86_64-unknown-linux-gnu', 'x86_64-pc-windows-msvc')
LANGUAGES = ('rust', 'javascript-typescript', 'python', 'actions')
# family -> (exact job-name suffix, extraction prefix relative to --work)
PRODUCERS = {
    'artifacts-plan-dist-manifest': ('plan', 'source/target/distrib'),
    'qualification-plan': ('plan', 'evidence/plan'),
    'qualification-security': ('security', 'evidence/security'),
    'qualification-verify': ('verify', 'evidence/verify'),
    'sema-release-gate-cli': ('verify', 'source/target'),
    'sema-corpus-evidence': ('verify', 'source/target'),
    'qualification-tooling': ('tooling', 'evidence/tooling'),
    'qualified-docs': ('tooling', 'source/docs-site/dist'),
    'qualification-windows-installers': ('windows-installer', 'evidence/windows-installers'),
    'artifacts-scientific-machine-evidence': ('scientific-machine-evidence', 'source/target/distrib'),
    'qualification-scientific-merge': ('scientific-machine-evidence', 'evidence/scientific-merge'),
    'artifacts-build-global': ('build-global-artifacts', 'source/target/distrib'),
    'qualification-global-artifacts': ('build-global-artifacts', 'evidence/global-artifacts'),
    'prehost-release': ('prehost', 'artifacts'),
    'qualification-prehost-assembly': ('prehost', 'evidence/prehost-assembly'),
    'qualification-final-software': ('final-software-qualification', 'evidence/final-software-qualification'),
    'software-qualification-report': ('final-software-qualification', 'source/target'),
    'qualification-full': ('qualification', 'evidence/full'),
}
VERIFY_JOB = 'Rust/scientific/formal implementation proof (not final software qualification)'
for family in ('qualification-verify', 'sema-release-gate-cli', 'sema-corpus-evidence'):
    PRODUCERS[family] = (VERIFY_JOB, PRODUCERS[family][1])
for target in TARGETS:
    job = 'build-local-artifacts (' + target + ')'
    PRODUCERS['artifacts-build-local-' + target] = (job, 'source/target/distrib')
    PRODUCERS['scientific-platform-evidence-' + target] = (job, 'source/target/scientific-evidence')
    PRODUCERS['qualification-native-' + target] = (job, 'evidence/native-artifacts-' + target)
for language in LANGUAGES:
    PRODUCERS['qualification-security-analysis-' + language] = ('analyze (' + language + ')', 'evidence/security-analysis-' + language)
GROUPS = {
    'plan': ['artifacts-plan-dist-manifest'],
    'native': ['artifacts-build-local-' + target for target in TARGETS],
    'scientific': ['scientific-platform-evidence-' + target for target in TARGETS],
    'dist': ['artifacts-plan-dist-manifest', *['artifacts-build-local-' + target for target in TARGETS], 'artifacts-build-global', 'artifacts-scientific-machine-evidence'],
    'receipts': [name for name in PRODUCERS if name.startswith('qualification-') and name != 'qualification-full'],
    'verify': ['sema-release-gate-cli', 'sema-corpus-evidence', 'qualification-verify'],
    'full': ['qualification-full', 'prehost-release', 'qualification-prehost-assembly'],
}

def need(condition, message):
    if not condition:
        raise ValueError(message)

def api(repository, suffix):
    return subprocess.check_output(['gh', 'api', '--method', 'GET', 'repos/' + repository + '/' + suffix])

def pages(repository, suffix, key):
    result = []
    for page in range(1, 1001):
        separator = '&' if '?' in suffix else '?'
        rows = json.loads(api(repository, suffix + separator + 'per_page=100&page=' + str(page)))[key]
        result.extend(rows)
        if len(rows) < 100:
            return result
    raise ValueError('artifact/job pagination exceeds bound')

def select(artifacts, jobs, families, run_id, commit, consumer_attempt):
    selected = []
    for family in families:
        need(family in PRODUCERS, 'unknown exact artifact family: ' + family)
        producer, prefix = PRODUCERS[family]
        candidates = [job for job in jobs if job['name'].split(' / ')[-1] == producer and int(job['run_attempt']) <= consumer_attempt]
        need(candidates, 'missing producing job: ' + producer)
        attempt = max(int(job['run_attempt']) for job in candidates)
        current = [job for job in candidates if int(job['run_attempt']) == attempt]
        need(len(current) == 1, 'ambiguous producing matrix cell: ' + producer)
        job = current[0]
        need(job['status'] == 'completed' and job['conclusion'] == 'success', 'latest producer did not succeed: ' + producer)
        name = family + '-' + str(attempt)
        matches = [row for row in artifacts if row['name'] == name]
        need(len(matches) == 1, 'missing/ambiguous exact producing artifact: ' + name)
        row = matches[0]
        need(not row['expired'], 'expired producing artifact: ' + name)
        workflow = row['workflow_run']
        need(int(workflow['id']) == run_id and workflow['head_sha'] == commit, 'artifact run/source mismatch')
        need(job['started_at'] <= row['created_at'] <= job['completed_at'], 'artifact is outside its producing job execution')
        need(re.fullmatch(r'sha256:[0-9a-f]{64}', row.get('digest') or '') is not None, 'artifact archive digest is absent')
        selected.append({'id': row['id'], 'name': name, 'attempt': attempt, 'job_id': job['id'], 'prefix': prefix, 'digest': row['digest']})
    need(len({row['id'] for row in selected}) == len(selected), 'duplicate artifact selection')
    return selected

def unpack(raw, destination, expected_digest):
    need('sha256:' + hashlib.sha256(raw).hexdigest() == expected_digest, 'downloaded artifact archive digest mismatch')
    destination = destination.resolve()
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        members, seen = [], set()
        for entry in archive.infolist():
            name = PurePosixPath(entry.filename)
            need(not name.is_absolute() and '..' not in name.parts and '\\' not in entry.filename and name.as_posix().rstrip('/') == entry.filename.rstrip('/'), 'unsafe artifact member')
            need(entry.filename not in seen, 'duplicate artifact member')
            seen.add(entry.filename)
            mode = entry.external_attr >> 16
            need(stat.S_IFMT(mode) in (0, stat.S_IFREG, stat.S_IFDIR), 'nonregular artifact member')
            path = destination.joinpath(*name.parts)
            need(not path.is_symlink() and path.resolve().is_relative_to(destination), 'artifact escapes destination')
            for parent in path.parents:
                if parent == destination.parent:
                    break
                need(not parent.is_symlink(), 'artifact destination contains symlink')
            if entry.is_dir():
                continue
            data = archive.read(entry)
            if path.exists():
                need(path.is_file() and path.read_bytes() == data, 'conflicting retained artifact; refusing overwrite: ' + str(path))
            members.append((path, data))
        for path, data in members:
            path.parent.mkdir(parents=True, exist_ok=True)
            if not path.exists():
                with path.open('xb') as stream:
                    stream.write(data)

def commit_parents(sha, root=Path(__file__).resolve().parents[1]):
    """Parents from the raw commit object (a shallow checkout grafts them away from rev-list)."""
    need(re.fullmatch(r'[0-9a-f]{40}', sha), 'invalid source commit')
    raw = subprocess.run(['git', '-C', str(root), 'cat-file', 'commit', sha], check=True, capture_output=True, text=True).stdout
    return [line.split(' ', 1)[1] for line in raw.split('\n\n', 1)[0].splitlines() if line.startswith('parent ')]

def source_context(run, source_sha, event=None, parents=None):
    # PR artifacts identify the run's head commit; checkout uses GitHub's test
    # merge of it (GITHUB_SHA). Neither is substituted for canonical receipt
    # source validation. After a push the event's merge_commit_sha can still
    # name the previous test merge, so the checked-out merge commit's own
    # parents prove that it merges the run's head commit.
    if run['head_sha'] == source_sha:
        return
    pull = (event or {}).get('pull_request', {})
    need(run.get('event') == 'pull_request' and pull.get('head', {}).get('sha') == run['head_sha'], 'current run source context mismatch')
    parents = commit_parents(source_sha) if parents is None else parents
    need(len(parents) == 2 and parents[1] == run['head_sha'], 'current run source context mismatch')

def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--work', required=True, type=Path)
    parser.add_argument('--group', action='append', choices=sorted(GROUPS), default=[])
    parser.add_argument('--family', action='append', choices=sorted(PRODUCERS), default=[])
    parser.add_argument('--scientific-input', action='store_true')
    args = parser.parse_args(argv)
    try:
        repository = os.environ['GITHUB_REPOSITORY']
        need(re.fullmatch(r'[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+', repository), 'invalid repository')
        run_id, attempt = int(os.environ['GITHUB_RUN_ID']), int(os.environ['GITHUB_RUN_ATTEMPT'])
        run = json.loads(api(repository, 'actions/runs/' + str(run_id)))
        event = json.loads(Path(os.environ['GITHUB_EVENT_PATH']).read_text()) if run.get('event') == 'pull_request' else None
        source_context(run, os.environ['GITHUB_SHA'], event)
        families = list(dict.fromkeys([*args.family, *[name for group in args.group for name in GROUPS[group]]]))
        need(families, 'explicit artifact selection required')
        artifacts = pages(repository, 'actions/runs/' + str(run_id) + '/artifacts', 'artifacts')
        jobs = pages(repository, 'actions/runs/' + str(run_id) + '/jobs?filter=all', 'jobs')
        selected = select(artifacts, jobs, families, run_id, run['head_sha'], attempt)
        for row in selected:
            prefix = row['prefix']
            if args.scientific_input and row['name'].startswith('scientific-platform-evidence-'):
                prefix = 'source/target/scientific-input'
            raw = api(repository, 'actions/artifacts/' + str(row['id']) + '/zip')
            unpack(raw, args.work / prefix, row['digest'])
        print(json.dumps({'schema': 'sema.workflow-artifact-transport/v1', 'run_id': run_id, 'run_head_commit': run['head_sha'], 'source_commit': os.environ['GITHUB_SHA'], 'artifacts': selected}, sort_keys=True))
        return 0
    except (KeyError, ValueError, OSError, subprocess.SubprocessError, zipfile.BadZipFile) as error:
        print('INCOMPLETE: ' + str(error))
        return 2

if __name__ == '__main__':
    raise SystemExit(main())
