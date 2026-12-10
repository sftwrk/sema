#!/usr/bin/env python3
"""Validate security boundaries of thin adapters, not copied shell recipes.

PyYAML 6.0.3 is supplied by the locked framework-oracles environment. Remote
Action identities remain exact, while canonical phase implementations own their
commands and their adversarial tests.
"""
from pathlib import Path
import re
import sys
import yaml

PIN = re.compile(r'^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40}$')
ATTEST = 'actions/attest@c32b4b8b198b65d0bd9d63490e847ff7b53989d4'
LANGUAGES = {'rust', 'javascript-typescript', 'python', 'actions'}
# Branch verify runs may reuse the compiled dependencies of the test builds, nothing else:
# a tag, the only ref that publishes, and the shipped subjects always build from scratch.
CACHE_GUARD = "!startsWith(github.ref, 'refs/tags/')"
CACHE_PATHS = ''.join(line + '\n' for line in (
    'qualification/source/target/debug', '!qualification/source/target/debug/incremental',
    'qualification/scientific-target', '!qualification/scientific-target/debug/incremental',
    'qualification/cargo-home/registry/index', 'qualification/cargo-home/registry/cache'))
# The minimal-coding-harness workflow is generated, not a qualification adapter. Its checkout
# initializes only the private .harness submodule, over a read-only deploy key whose ssh URL
# rewrite it sets and unsets on the ephemeral runner. That checkout and that one rewrite are its
# only exemptions; pins, credentials, permissions and every other mutation rule still apply.
HARNESS_WORKFLOW = 'harness.yml'
HARNESS_SSH_REWRITE = re.compile(r'git config --global (?:--unset-all )?url\."git@github\.com:"\.insteadOf(?=\s)')
# Runner labels are an exact reviewed set, not a pattern. A job may read its label from the
# organization variable only through VARIABLE_RUNNER: a tag ref, the only ref a publishing run can
# have, stays on the pinned GitHub-hosted image, so nothing a release signs is planned, built or
# qualified on a runner that also runs pull-request code. The native build matrix takes its runner
# from the dist plan; the generated harness workflow has no release path and keeps its own labels.
VARIABLE_RUNNER = "${{ startsWith(github.ref, 'refs/tags/') && 'ubuntu-22.04' || vars.CI_RUNNER || 'ubuntu-22.04' }}"
HOSTED_RUNNERS = {'ubuntu-22.04', 'windows-2025'}
HARNESS_RUNNERS = {'ubuntu-latest', "${{ vars.CI_RUNNER || 'ubuntu-latest' }}"}
PLAN_MATRIX_RUNNER = ('release.yml', 'build-local-artifacts', '${{ matrix.runner }}')
# A qualification checkout carries no credential of its own and initializes no submodule: the
# step right after it runs scripts/ci-submodules.sh, which reads every private gitlink over that
# repository's own read-only deploy key and fails unless all gitlinks, nested ones included, sit
# at their recorded commits. The keys reach that one step only, and only from these secrets.
SUBMODULE_STEP_RUN = 'bash scripts/ci-submodules.sh'
SUBMODULE_STEP_ENV = {
    'SEMA_SUBMODULE_KEY_HARNESS': '${{ secrets.HARNESS_SUBMODULE_SSH_KEY }}',
    'SEMA_SUBMODULE_KEY_BIOLOGICAL_COMPUTER': '${{ secrets.SEMA_SUBMODULE_KEY_BIOLOGICAL_COMPUTER }}',
    'SEMA_SUBMODULE_KEY_MAGNA_EV': '${{ secrets.SEMA_SUBMODULE_KEY_MAGNA_EV }}',
    'SEMA_SUBMODULE_KEY_FLYMATTER': '${{ secrets.SEMA_SUBMODULE_KEY_FLYMATTER }}',
}

# The verify phase reads two private oracle sources, the pinned Dentate and the pinned Quarks
# upstream. Their read-only deploy keys reach one step only: scripts/ci-oracle-sources.sh, right
# before the verify phase of release-gate.yml's verify job, which fetches exactly the commits the
# gate pins; the gate then checks them out offline.
ORACLE_STEP_RUN = 'bash scripts/ci-oracle-sources.sh "$GITHUB_WORKSPACE/qualification"'
ORACLE_STEP_ENV = {
    'SEMA_ORACLE_KEY_DENTATE': '${{ secrets.SEMA_ORACLE_KEY_DENTATE }}',
    'SEMA_ORACLE_KEY_QUARKS': '${{ secrets.SEMA_ORACLE_KEY_QUARKS }}',
}

def submodule_step(step):
    return step.get('run', '').strip() == SUBMODULE_STEP_RUN and step.get('shell') == 'bash' and step.get('env') == SUBMODULE_STEP_ENV and 'working-directory' not in step

def oracle_step(step):
    return step.get('run', '').strip() == ORACLE_STEP_RUN and step.get('shell') == 'bash' and step.get('env') == ORACLE_STEP_ENV and 'working-directory' not in step

def require(condition, message):
    if not condition:
        raise ValueError(message)

def publishing_intent(event, ref, requested=False):
    return event == 'workflow_dispatch' and requested is True and ref.startswith('refs/tags/') and len(ref) > len('refs/tags/')

def runner_allowed(name, job_name, job):
    runner = job.get('runs-on')
    if runner is None:
        return isinstance(job.get('uses'), str)  # a reusable-workflow call has no runner of its own
    if not isinstance(runner, str):
        return False
    if name == HARNESS_WORKFLOW:
        return runner in HARNESS_RUNNERS
    return runner in HOSTED_RUNNERS or runner == VARIABLE_RUNNER or (name, job_name, runner) == PLAN_MATRIX_RUNNER

def phase_steps(job):
    # A phase runs from the job venv's interpreter, never the runner's host Python.
    phases = []
    for step in job.get('steps', []):
        command = step.get('run', '')
        phases.extend(re.findall(r'(?<!\S)"\$SEMA_WORKFLOW_PYTHON" scripts/workflow_gate\.py ([a-z-]+)\b', command))
    return phases

def validate(workflows):
    require('codeql.yml' not in workflows, 'retired proprietary workflow must be removed, not retained as an alias')
    for name, workflow in workflows.items():
        expected_permissions = {'contents': 'read', 'actions': 'read'} if name in ('release.yml', 'release-gate.yml') else {'contents': 'read'}
        require(workflow.get('permissions') == expected_permissions, name + ': unsafe default permissions')
        for job_name, job in workflow['jobs'].items():
            require(runner_allowed(name, job_name, job), name + ': ' + job_name + ' runs on a runner outside the reviewed set; tag runs stay on the pinned GitHub-hosted image')
            steps = job.get('steps', [])
            for index, step in enumerate(steps):
                action = step.get('uses')
                if action:
                    require(action.startswith('./') or PIN.fullmatch(action), name + ': unpinned action')
                    if action.startswith('actions/checkout@'):
                        require(step.get('with', {}).get('persist-credentials') is False, name + ': credentials persisted')
                        if name != HARNESS_WORKFLOW:
                            require(not {'submodules', 'token', 'ssh-key'} & set(step['with']), name + ': a qualification checkout carries no credential and no submodule mode; scripts/ci-submodules.sh reads the gitlinks')
                            require(step['with'].get('path') == 'qualification/source', name + ': qualification checkout outside qualification/source')
                            require(index + 1 < len(steps) and submodule_step(steps[index + 1]), name + ': required gitlinks not initialized by scripts/ci-submodules.sh right after the checkout')
                    if action.startswith('actions/cache'):
                        require((name, job_name) == ('release-gate.yml', 'verify') and action.split('@')[0] in ('actions/cache/restore', 'actions/cache/save') and CACHE_GUARD in step.get('if', '') and step.get('with', {}).get('path') == CACHE_PATHS, name + ': a build cache serves only branch verify runs and only the test builds; tags and shipped subjects build from scratch')
                    if action.startswith('actions/download-artifact@'):
                        selection = step.get('with', {})
                        require('github.run_attempt' not in str(selection) and 'pattern' not in selection, name + ': consumer attempt/wildcard is not a producing artifact identity')
                elif name != HARNESS_WORKFLOW and 'ci-submodules.sh' in step.get('run', ''):
                    require(index > 0 and steps[index - 1].get('uses', '').startswith('actions/checkout@') and submodule_step(step), name + ': deploy keys reach only the step right after a qualification checkout')
                if name != HARNESS_WORKFLOW and not submodule_step(step):
                    require(not re.search(r'secrets\.(?:HARNESS_SUBMODULE_SSH_KEY|SEMA_SUBMODULE_KEY_)', str(step)), name + ': a submodule deploy key reaches a step other than scripts/ci-submodules.sh')
                if 'ci-oracle-sources.sh' in step.get('run', '') or re.search(r'secrets\.SEMA_ORACLE_KEY_', str(step)):
                    require((name, job_name) == ('release-gate.yml', 'verify') and oracle_step(step) and index + 1 < len(steps) and phase_steps({'steps': [steps[index + 1]]}) == ['verify'], name + ': oracle deploy keys reach only scripts/ci-oracle-sources.sh, right before the verify phase')
                command = step.get('run', '')
                if name == HARNESS_WORKFLOW:
                    command = HARNESS_SSH_REWRITE.sub('', command)
                # Match whole shell command names: a pinned download followed by
                # `| sha256sum --check` is verification, not `| sh` execution.
                require(not re.search(r'(?:curl[^|]*\|\s*(?:sh|bash)\b|irm[^|]*\|\s*iex\b|git config --global|npm install --global|rustup default|dist host)', command), name + ': external/global mutation inside qualification adapter')
                if job_name != 'host':
                    require('publish_release.py' not in command and re.search(r'--publish(?:\s|$)', command) is None, name + ': premature publication')
    release = workflows['release.yml']
    gate = workflows['release-gate.yml']
    analysis = workflows['security-analysis.yml']
    trigger = release.get('on', release.get(True))
    require(trigger['workflow_dispatch']['inputs']['publish']['default'] is False, 'publication must default off')
    require(release['concurrency']['cancel-in-progress'] is False and 'github.ref' in release['concurrency']['group'], 'per-tag publication concurrency required')
    jobs = release['jobs']
    expected = {'security': 'security', 'verify': 'verify', 'tooling': 'tooling', 'windows-installer': 'windows-installers'}
    for job_name, phase in expected.items():
        require(phase_steps(gate['jobs'][job_name]) == [phase], 'missing or duplicated canonical reusable phase: ' + phase)
    require(gate['jobs']['tooling']['needs'] == 'verify', 'tooling must depend on source-bound verify')
    require(any(oracle_step(step) for step in gate['jobs']['verify']['steps']), 'verify must fetch its private oracle sources over their deploy keys')
    for job_name, phase in {'plan':'plan', 'build-local-artifacts':'native-artifacts', 'scientific-machine-evidence':'scientific-merge', 'build-global-artifacts':'global-artifacts', 'prehost':'prehost-assembly', 'final-software-qualification':'final-software-qualification', 'qualification':'full'}.items():
        require(phase_steps(jobs[job_name]) == [phase], 'missing canonical release phase: ' + phase)
    require(set(jobs['build-local-artifacts']['needs']) == {'plan', 'custom-release-gate'}, 'native builds bypass reusable gates')
    require('build-local-artifacts' in jobs['scientific-machine-evidence']['needs'], 'scientific merge bypasses native shards')
    require({'custom-release-gate', 'custom-security-analysis', 'prehost', 'scientific-machine-evidence', 'final-software-qualification'} <= set(jobs['qualification']['needs']), 'full qualification has missing prerequisites')
    require(jobs['custom-release-gate']['uses'] == '$/.github/workflows/release-gate.yml', 'duplicate reusable implementation')
    require(jobs['custom-security-analysis']['uses'] == '$/.github/workflows/security-analysis.yml', 'all source analyses must be qualification prerequisites')
    final = jobs['final-software-qualification']
    require('if' not in final, 'final software qualification must also run for pull requests')
    require({'custom-release-gate', 'custom-security-analysis', 'build-local-artifacts', 'build-global-artifacts', 'scientific-machine-evidence'} <= set(final['needs']), 'final software qualification must follow its implementation producers')
    require('final-software-qualification' not in jobs['build-local-artifacts']['needs'], 'final qualification cannot form a producer dependency cycle')
    require(any('--publish-intent' in step.get('run', '') for step in jobs['plan']['steps']), 'invalid explicit publish intent must be rejected during planning')
    require(jobs['plan']['outputs']['publishing'] == "${{ github.event_name == 'workflow_dispatch' && inputs.publish && startsWith(github.ref, 'refs/tags/') }}", 'publication intent must be explicit and tag-bound')
    writes = [(name, permissions) for name, job in jobs.items() if (permissions := job.get('permissions', {})).get('contents') == 'write']
    require(writes == [('host', {'contents':'write', 'actions':'read', 'id-token':'write', 'attestations':'write', 'artifact-metadata':'write'})], 'only host may publish/sign')
    host = jobs['host']
    require({'qualification', 'scientific-machine-evidence', 'prehost'} <= set(host['needs']), 'host dependency boundary missing')
    require("needs.plan.outputs.publishing == 'true'" in host['if'] and "needs.qualification.result == 'success'" in host['if'] and "needs.scientific-machine-evidence.result == 'success'" in host['if'], 'host is not fail closed')
    attestations = [step for step in host['steps'] if step.get('uses') == ATTEST]
    require(len(attestations) == 2, 'exactly two real GitHub attestations required')
    require(all(step['with']['subject-checksums'] == 'qualification/artifacts/sema-release-subjects.sha256' for step in attestations), 'attestations do not bind same immutable subjects')
    require(sum('sbom-path' in step['with'] for step in attestations) == 1 and attestations[1]['with']['sbom-path'] == 'qualification/artifacts/sema-release.spdx.json', 'SPDX attestation boundary missing')
    publication = [step for step in host['steps'] if 'scripts/publish_release.py' in step.get('run', '')]
    require(len(publication) == 2 and '--publish' not in publication[0]['run'] and '--publish' in publication[1]['run'], 'single inspect-then-publish seam required')
    require(all('--qualification-receipt' in step['run'] and '--prehost-receipt' in step['run'] for step in publication), 'publication must consume full qualification and its exact prehost subjects')
    require(all('already_published' in step.get('if', '') for step in [*attestations, publication[1]]), 'idempotent reuse must skip new signatures/publication')
    for job in (final, jobs['qualification']):
        command = next(step['run'] for step in job['steps'] if 'scripts/workflow_gate.py' in step.get('run', ''))
        require(all(flag in command for flag in ('--verification-tools', '--lane-subjects', '--binary-build-receipt', '--runtime-probe-build-receipt')), 'explicit canonical qualification authority/build inputs are required')
    for job in (host, jobs['qualification'], final, jobs['prehost'], jobs['build-global-artifacts'], jobs['scientific-machine-evidence'], jobs['build-local-artifacts'], gate['jobs']['tooling']):
        require(any('scripts/workflow_artifacts.py' in step.get('run', '') for step in job['steps']), 'consumer must resolve actual producing artifact identities')
    source_analysis = analysis['jobs']['analyze']
    require(set(source_analysis['strategy']['matrix']['language']) == LANGUAGES and len(source_analysis['strategy']['matrix']['language']) == 4, 'all four source analysis languages required')
    require(phase_steps(source_analysis) == ['security-analysis'], 'source analysis must use the canonical local open SAST phase')
    require(source_analysis.get('permissions', {'contents':'read'}) == {'contents':'read'}, 'local SAST must not acquire Code Scanning write permissions')
    require(not any(step.get('uses', '').startswith('github/codeql-action/') for workflow in workflows.values() for job in workflow['jobs'].values() for step in job.get('steps', [])), 'retired proprietary analysis adapters must not remain')

def read_workflows(root):
    return {path.name: yaml.safe_load(path.read_text()) for path in (root / '.github/workflows').iterdir() if path.suffix in ('.yml', '.yaml')}

def validate_script_boundaries(root):
    remote_exec = re.compile(r'curl[^|]*\|\s*(?:sh|bash)|irm[^|]*\|\s*iex')
    for path in (root / 'scripts').rglob('*'):
        if path.is_file() and path.suffix in ('.py', '.sh', '.ps1'):
            require(not remote_exec.search(path.read_text(encoding='utf-8')), 'remote pipe-to-shell execution is forbidden: ' + str(path))

if __name__ == '__main__':
    try:
        validate(read_workflows(Path(__file__).resolve().parents[1]))
        validate_script_boundaries(Path(__file__).resolve().parents[1])
    except (ValueError, KeyError, TypeError, yaml.YAMLError) as error:
        print('workflow policy: ' + str(error), file=sys.stderr)
        raise SystemExit(1)
