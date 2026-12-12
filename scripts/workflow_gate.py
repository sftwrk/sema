#!/usr/bin/env python3
"""Source-bound local workflow phases. External publication is never implicit.

Use an isolated checkout at WORK/source (recursive submodules), then invoke this
script with --source WORK/source --work WORK. Tools are explicit NAME=PATH
selections or resolved once from PATH; their bytes and version outputs are kept.
Receipts are evidence indexes, not signatures or substitutes for native proof.
"""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import time

SCHEMA = 'sema.workflow-phase/v1'
EVIDENCE = 'domain_ops.construct_modular-machine-evidence-v3.json'
CORPUS_SCHEMA = 'sema.examples-gate-evidence/v2'
SOFTWARE_EVIDENCE = 'examples-software-qualification.json'
TARGETS = {'aarch64-apple-darwin': 'macos-arm64', 'x86_64-unknown-linux-gnu': 'linux-x86_64', 'x86_64-pc-windows-msvc': 'windows-x86_64'}
ANALYSIS_LANGUAGES = ('rust', 'javascript-typescript', 'python', 'actions')
PHASES = ('plan', 'security', 'verify', 'tooling', 'windows-installers', 'native-artifacts', 'scientific-merge', 'global-artifacts', 'prehost-assembly', 'security-analysis', 'final-software-qualification', 'full')
QUARKS_SHA = '6ee2b2c9745e44a5fd3fdeb5209fea87561ba457'
DENTATE_SHA = '2084188481321255ba417ddb1852a961f5342760'
# run_scientific_release_gates.sh runs these packages' test targets with the Python-parity,
# science-oracle and W2 lanes required. The workspace run skips them: it would run the same
# test binaries a second time with those lanes optional (about an hour on the CI runner).
SCIENTIFIC_PACKAGES = ('sema-math', 'sema-runtime')


def workspace_test_args():
    excluded = [arg for package in SCIENTIFIC_PACKAGES for arg in ('--exclude', package)]
    return ['test', '--locked', '--workspace', *excluded, '--all-targets', '--no-fail-fast']

class Incomplete(RuntimeError):
    pass

def require(condition, message):
    if not condition:
        raise Incomplete(message)

def digest(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()

def load(path):
    return json.loads(Path(path).read_text(encoding='utf-8'))

def save(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + '.tmp')
    temporary.write_text(json.dumps(value, sort_keys=True, indent=2) + '\n', encoding='utf-8')
    temporary.replace(path)

def git(source, *args):
    return subprocess.check_output(['git', '-C', str(source), *args], text=True).strip()

def identity(source):
    require(not git(source, 'status', '--porcelain', '--untracked-files=all', '--ignore-submodules=none'), 'source checkout has tracked drift or untracked inputs')
    submodules = git(source, 'submodule', 'status', '--recursive')
    require(not any(line.startswith(('-', '+', 'U')) for line in submodules.splitlines()), 'required recursive submodule is absent or mismatched')
    # Ref/describe labels depend on clone depth; only actual recursive gitlink
    # materialization is semantic source identity.
    records = subprocess.check_output(['git', '-C', str(source), 'submodule', 'foreach', '--quiet', '--recursive', 'printf "%s\\0%s\\0" "$displaypath" "$(git rev-parse HEAD)"']).decode().split('\0')
    require(records[-1] == '' and len(records[:-1]) % 2 == 0, 'malformed recursive submodule identity')
    submodules = [list(record) for record in sorted(zip(records[:-1:2], records[1:-1:2]))]
    return {'commit': git(source, 'rev-parse', 'HEAD'), 'tree': git(source, 'rev-parse', 'HEAD^{tree}'), 'submodules': submodules, 'dispatcher_sha256': digest(source / 'scripts/workflow_gate.py')}

def required_phases():
    return {'plan', 'security', 'verify', 'tooling', 'windows-installers', 'scientific-merge', 'global-artifacts', 'prehost-assembly', 'final-software-qualification'} | {'native-artifacts:' + t for t in TARGETS} | {'security-analysis:' + language for language in ANALYSIS_LANGUAGES}

def required_commands(key):
    phase = key.split(':', 1)[0]
    fixed = {
        'plan': {'dist-plan'},
        'security': {'security', 'python-framework-oracles', 'sync-framework-oracles', 'framework-oracles-python-version', 'security-tool-cargo-deny', 'security-tool-osv-scanner'},
        'verify': {'runtime-assets', 'python-packages', 'build-cache', 'cli-build', 'docs-cli', 'examples-probe-build', 'workspace', 'corpus', 'scientific', 'rustfmt', 'grammar', 'debug-cli', 'installed-validator-tests', 'posix-installers', 'science-versions', 'framework-versions', 'z3', 'quarks-checkout', 'quarks-submodules'},
        'tooling': {'docs-cli-identity', 'debug-ui-ci', 'debug-ui-0', 'grammar-tree-sitter-sema-ci', 'grammar-tree-sitter-sema-0', 'editors-vscode-ci', 'editors-vscode-0', 'tools-intelligence-ci', 'tools-intelligence-0', 'docs-site-ci', 'docs-site-0', 'docs-site-1', 'docs-site-2', 'generated-drift', 'site-validation'},
        'windows-installers': {'installed-validator-tests', 'powershell.exe-lifecycle', 'pwsh.exe-lifecycle'},
        'native-artifacts': {'dist-native', 'extract', 'packaged-install', 'native-shard', 'dist-upload-paths'},
        'scientific-merge': {'scientific-merge'},
        'global-artifacts': {'dist-global'},
        'prehost-assembly': {'prehost-surface', 'prehost-native', 'release-sbom'},
        'security-analysis': {'security-analysis', 'security-analysis-validate'},
        'final-software-qualification': {'final-software-qualification'},
        'full': {'qualified-native', 'revalidate-software', *{'validate-security-analysis-' + language for language in ANALYSIS_LANGUAGES}},
    }
    require(phase in fixed, 'unknown phase identity')
    if phase == 'verify':
        fixed[phase] |= {'validate_conformance', 'test_validate_conformance', 'validate_scientific_conformance', 'test_validate_scientific_conformance', 'test_scientific_machine_evidence', 'test_workflow_gate', 'test_workflow_artifacts', 'test_publish_release', 'test_workflow_structure', 'test_run_local_sast', 'test_install_cargo_dist'}
        for project in ('science-oracles', 'framework-oracles', 'quarks-oracle'):
            fixed[phase] |= {'python-' + project, 'sync-' + project, project + '-python-version'}
    if key == 'security-analysis:actions':
        fixed[phase].add('security-analysis-fixtures')
    return fixed[phase]

def lane_paths(values):
    paths, names = [], set()
    for value in values:
        lane, separator, path = value.partition('=')
        require(separator and lane and lane not in names, 'lane evidence must have a unique LANE=PATH selection')
        selected = Path(path)
        require(selected.is_absolute() and selected.is_file(), 'lane evidence requires an existing absolute path')
        names.add(lane)
        paths.append(selected)
    return paths

def input_identities(args):
    selections = []
    for path in args.receipt:
        selections.append(('phase:' + load(path)['phase'], path))
    for value in args.lane_evidence:
        lane, _, path = value.partition('=')
        selections.append(('lane:' + lane, Path(path)))
    if args.executor_provenance:
        selections.append(('executor-provenance', args.executor_provenance))
    if args.phase == 'tooling':
        docs = args.source / 'target/sema-docs-cli.json'
        binary = (args.source / load(docs)['binary']).resolve()
        require(binary.is_relative_to(args.source.resolve()) and digest(binary) == load(docs)['binary_sha256'], 'tooling compiled subject is absent or changed')
        selections += [('docs-receipt', docs), ('docs-binary', binary)]
        selections.append(('docs-build-receipt', args.binary_build_receipt or args.work / 'evidence/verify/cli-build.json'))
    if args.phase in ('final-software-qualification', 'full'):
        for field in ('verification_tools', 'lane_subjects', 'binary_build_receipt', 'runtime_probe_build_receipt'):
            path = getattr(args, field)
            require(path is not None, 'qualification requires explicit --' + field.replace('_', '-'))
            selections.append((field.replace('_', '-'), path))
    if args.phase == 'final-software-qualification':
        metadata_path = args.subjects or args.work / 'evidence/verify/subjects.json'
        selections += [('portable-evidence', args.portable_evidence or args.source / 'target/examples-gate-evidence.json'), ('subjects', metadata_path)]
        selections += [('subject:' + name, path) for name, path in subject_paths(args.source.resolve(), load(metadata_path)).items()]
    work = args.work.resolve()
    result = {}
    for name, selected in selections:
        path = selected.resolve()
        require(name not in result, 'duplicate semantic input identity: ' + name)
        result[name] = {'path':str(path), 'work_relative':path.relative_to(work).as_posix() if path.is_relative_to(work) else None, 'sha256':digest(path)}
    return result

def software_qualification(report):
    status = {key: report[key] for key in ('software_status', 'operational_status', 'full_status')}
    require(status['software_status'] == 'PASS', 'required software corpus is incomplete; portable-only or operational omission cannot substitute')
    return status


def implementation_qualification(report):
    status = {key: report[key] for key in ('software_status', 'operational_status', 'full_status')}
    require(report['portable_status'] == 'PASS' and status['software_status'] == 'INCOMPLETE' and status['full_status'] == 'INCOMPLETE', 'implementation evidence must remain explicitly partial')
    return status

def completion_status(phase):
    return 'IMPLEMENTATION_PASS' if phase == 'verify' else 'PASS'

def subject_paths(source, metadata):
    require(metadata['schema'] == 'sema.workflow-subjects/v1', 'unknown compiled subject receipt')
    result = {}
    for name in ('binary', 'runtime_probe', 'docs_receipt'):
        record = metadata[name]
        relative = Path(record['path'])
        require(not relative.is_absolute() and '..' not in relative.parts and '\\' not in record['path'], 'compiled subject path must be bounded and relative')
        path = (source / relative).resolve()
        require(path.is_relative_to(source) and path.is_file() and digest(path) == record['sha256'], 'compiled subject bytes changed: ' + name)
        result[name] = path
    return result

def qualification_arguments(args, result, expected_source):
    source = args.source.resolve()
    metadata = load(args.subjects or args.work / 'evidence/verify/subjects.json')
    require(metadata['source'] == expected_source, 'compiled subjects belong to another source')
    subjects = subject_paths(source, metadata)
    portable = (args.portable_evidence or source / 'target/examples-gate-evidence.json').resolve()
    arguments = ['qualify', '--root', source, '--binary', subjects['binary'], '--runtime-probe', subjects['runtime_probe'], '--portable-evidence', portable, '--evidence', result]
    for field in ('verification_tools', 'lane_subjects', 'binary_build_receipt', 'runtime_probe_build_receipt'):
        path = getattr(args, field)
        require(path is not None and path.is_file(), 'qualification requires --' + field.replace('_', '-'))
        arguments += ['--' + field.replace('_', '-'), path]
    if args.portable_artifacts:
        arguments += ['--portable-artifacts', args.portable_artifacts]
    for value in args.lane_evidence:
        arguments += ['--lane-evidence', value]
    return arguments

def relocated_input(work, record):
    work = work.resolve(strict=True)
    if record['work_relative'] is not None:
        relative = Path(record['work_relative'])
        require(not relative.is_absolute() and '..' not in relative.parts and '\\' not in record['work_relative'], 'invalid retained input reference')
        path = (work / relative).resolve()
        require(path.is_relative_to(work), 'retained input escapes owned work root')
    else:
        path = Path(record['path'])
    require(path.is_file() and digest(path) == record['sha256'], 'retained input is absent or stale: ' + str(path))
    return path

def validate_receipt(path, expected_source):
    receipt = load(path)
    require(receipt.get('schema') == SCHEMA and receipt.get('status') == completion_status(receipt.get('phase')), f'incomplete phase receipt: {path}')
    require(receipt.get('source') == expected_source, f'stale or mixed source: {path}')
    require(receipt.get('commands') and all(c.get('exit') == 0 for c in receipt['commands']), f'missing/failed command evidence: {path}')
    require(required_commands(receipt['phase']) <= {row['name'] for row in receipt['commands']}, f'omitted phase command: {path}')
    for row in receipt['commands']:
        for field in ('stdout', 'stderr'):
            record = row[field]
            require(digest(Path(path).parent / record['path']) == record['sha256'], f'stale command log: {path}')
    for record in receipt['outputs']:
        require(digest(Path(path).parent / record['path']) == record['sha256'], f'stale phase output: {record["path"]}')
    require(receipt['outputs'], f'phase has no retained output evidence: {path}')
    if receipt['phase'] in ('verify', 'final-software-qualification', 'full'):
        basename = {'verify':'examples-gate-evidence.json', 'final-software-qualification':SOFTWARE_EVIDENCE, 'full':'qualification.json'}[receipt['phase']]
        reports = [Path(path).parent / row['path'] for row in receipt['outputs'] if Path(row['path']).name == basename]
        require(len(reports) == 1, 'receipt does not retain its qualification report')
        report = load(reports[0])
        if receipt['phase'] != 'full':
            require(report['schema'] == CORPUS_SCHEMA, 'old or unknown corpus evidence is not admitted')
        qualification = implementation_qualification(report) if receipt['phase'] == 'verify' else software_qualification(report)
        require(receipt.get('qualification') == qualification, 'receipt changed or omitted raw qualification statuses')
    return receipt

def validate_receipt_graph(path, expected_source, work, stack=()):
    path = Path(path).resolve()
    require(path not in stack and len(stack) < 32, 'cyclic or excessively nested phase receipt graph')
    receipt = validate_receipt(path, expected_source)
    for name, record in receipt.get('inputs', {}).items():
        selected = relocated_input(work, record)
        if name.startswith('phase:'):
            child = validate_receipt_graph(selected, expected_source, work, (*stack, path))
            require(name == 'phase:' + child['phase'], 'prerequisite phase identity mismatch')
    return receipt

def revalidate_full(args, receipt):
    # The same canonical path as fresh full, with a new temporary output root.
    # No prior receipt/log/report is rewritten; this never rebuilds a subject.
    with tempfile.TemporaryDirectory(prefix='full-reuse-', dir=args.work) as temporary:
        gate = object.__new__(Gate)
        gate.a, gate.source, gate.work = args, args.source.resolve(), args.work.resolve()
        gate.before, gate.out = receipt['source'], Path(temporary)
        gate.commands, gate.outputs = [], set()
        gate.env = dict(os.environ)
        gate.python = dict(item.split('=', 1) for item in args.tool).get('python', sys.executable)
        gate.full()
        require(gate.qualification == receipt['qualification'], 'revalidated full statuses changed')
        require(identity(gate.source) == gate.before, 'source changed during full reuse')

class Gate:
    def __init__(self, args):
        self.a = args
        self.source = args.source.resolve()
        self.work = args.work.resolve()
        require(self.source == self.work / 'source', 'use isolated WORK/source checkout; shared developer source/target is not admitted')
        self.key = args.phase + (':' + args.target if args.phase == 'native-artifacts' else ':' + args.language if args.phase == 'security-analysis' else '')
        self.out = self.work / 'evidence' / self.key.replace(':', '-')
        require(self.out.resolve().is_relative_to(self.work), 'phase evidence root escapes owned work directory')
        require(not (self.out / 'receipt.json').exists(), 'phase evidence exists; use --reuse or a new isolated work root')
        self.out.mkdir(parents=True, exist_ok=True)
        self.env = dict(os.environ)
        self.base_path = self.env.get('PATH', '')
        require(self.env.get('SEMA_QUARKS_PARITY_ALLOW_MISSING_UPSTREAM') != '1', 'allow-missing Quarks is not qualification')
        for key, relative in {'TMPDIR': 'tmp', 'TMP': 'tmp', 'TEMP': 'tmp', 'RUNNER_TEMP': 'tmp', 'UV_CACHE_DIR': 'uv-cache', 'UV_PYTHON_INSTALL_DIR': 'uv-python', 'npm_config_cache': 'npm-cache', 'CARGO_HOME': 'cargo-home'}.items():
            directory = self.work / relative
            require(directory.resolve().is_relative_to(self.work), 'private cache/temp root escapes owned work directory')
            directory.mkdir(exist_ok=True)
            self.env[key] = str(directory)
        for directory in (self.source / 'target', self.work / 'scientific-target', self.work / 'environments'):
            require(directory.resolve().is_relative_to(self.work), 'private build/environment root escapes owned work directory')
        self.env.update(CARGO_TARGET_DIR=str(self.source / 'target'), PYTHONNOUSERSITE='1', UV_NO_PROGRESS='1')
        self.selected = dict(item.split('=', 1) for item in args.tool)
        self.tools = {}
        self.commands = []
        self.outputs = set()
        self.qualification = {}
        self.before = identity(self.source)
        self.inputs = input_identities(args)
        if args.executor_provenance:
            snapshot = self.out / 'executor-provenance.json'
            shutil.copyfile(args.executor_provenance, snapshot)
            self.retain(snapshot)
            self.inputs['executor-provenance'].update(path=str(snapshot), work_relative=snapshot.relative_to(self.work).as_posix())
        for index, path in enumerate(lane_paths(args.lane_evidence)):
            snapshot = self.out / f'lane-input-{index:03d}.json'
            shutil.copyfile(path, snapshot)
            self.retain(snapshot)

    def run(self, name, argv, *, cwd=None, env=None):
        index = len(self.commands)
        stdout = self.out / f'{index:03d}-{name}.stdout'
        stderr = self.out / f'{index:03d}-{name}.stderr'
        command = [str(x) for x in argv]
        actual_env = self.env | (env or {})
        start = time.time()
        with stdout.open('wb') as out, stderr.open('wb') as err:
            result = subprocess.run(command, cwd=cwd or self.source, env=actual_env, stdout=out, stderr=err, check=False)
        row = {'name': name, 'argv': command, 'cwd': str(cwd or self.source), 'exit': result.returncode, 'started': start, 'elapsed_seconds': time.time() - start}
        public_keys = {'PATH', 'CARGO', 'RUSTC', 'RUSTDOC', 'CARGO_TARGET_DIR', 'CARGO_HOME', 'RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'RUSTUP_TOOLCHAIN', 'PYTHON', 'UV', 'UV_PROJECT_ENVIRONMENT', 'UV_CACHE_DIR', 'UV_PYTHON_INSTALL_DIR', 'npm_config_cache', 'SEMA_ORACLE_PYTHON', 'SEMA_PYTHON', 'SEMA_EXAMPLES_PYTHON', 'SEMA_LEAN_TEST_BINARY', 'SEMA_AUTOGEN_PYTHON', 'SEMA_LANGGRAPH_PYTHON', 'SEMA_Z3', 'SEMA_RELEASE_BINARY', 'SEMA_EXAMPLES_RUNTIME_PROBE', 'SEMA_INSTALL_TEST_BINARY', 'QUARKS_UPSTREAM_DIR', 'QUARKS_ORACLE_PYTHON', 'DENTATE_M6_ROOT'}
        row['environment'] = {key: actual_env[key] for key in sorted(public_keys) if key in actual_env}
        for key, path in [('stdout', stdout), ('stderr', stderr)]:
            row[key] = {'path': path.name, 'sha256': digest(path)}
        self.commands.append(row)
        require(result.returncode == 0, f'{name} exited {result.returncode}; retained {stderr}')
        return stdout

    def refresh_path(self):
        # Keep the selected Node/Python/Rust ahead of broad cc/uv directories,
        # which may contain unrelated globally installed versions.
        interpreter = getattr(self, 'python', self.tools.get('python', {}).get('path'))
        ordered = ([interpreter] if interpreter else []) + [self.tools[name]['path'] for name in ('node', 'rustc', 'cargo', 'rustdoc', 'lean', 'cc') if name in self.tools]
        ordered += [row['path'] for name, row in self.tools.items() if name != 'npm' and name != 'python' and not name.endswith('-python')]
        directories = list(dict.fromkeys(str(Path(path).parent) for path in ordered))
        self.env['PATH'] = os.pathsep.join([*directories, self.base_path])
        for name in ('node', 'rustc', 'cargo', 'rustdoc', 'lean', 'cc'):
            if name in self.tools:
                actual = shutil.which(name, path=self.env['PATH'])
                require(actual is not None and Path(actual).resolve() == Path(self.tools[name]['path']).resolve(), 'selected tool directories conflict for ' + name + '; select compatible isolated tool directories')

    def tool(self, name, version_args=('--version',), expected=None, default=None):
        if name in self.tools:
            return self.tools[name]['path']
        requested = self.selected.get(name, default or name)
        found = shutil.which(requested)
        require(found, f'required selected executable unavailable: {name}={requested}')
        # Preserve launcher/venv identity: resolving a rustup shim changes argv[0],
        # and resolving a venv Python loses its environment.
        path = str(Path(found).absolute())
        command = [self.tools['node']['path'], path] if name == 'npm' and 'node' in self.tools else [path]
        output = self.run('tool-' + name, [*command, *version_args]).read_text(encoding='utf-8').strip()
        require(expected is None or output == expected or output.startswith(expected + ' '), f'{name} version mismatch: {output!r}; required {expected}')
        self.tools[name] = {'path': path, 'sha256': digest(path), 'version': output}
        self.refresh_path()
        return path

    def rust(self):
        for name in ('rustc', 'cargo', 'rustdoc'):
            path = self.tool(name, ('--version',), name + ' 1.98.0')
            self.env[name.upper()] = path
        return self.tools['cargo']['path']

    def py(self, name, script, *args):
        return self.run(name, [self.python, script, *args])

    def retain(self, *paths):
        for path in paths:
            path = Path(path)
            require(path.is_file() and not path.is_symlink(), f'missing/nonregular evidence: {path}')
            self.outputs.add(path.resolve())

    def tree(self, directory):
        require(directory.is_dir(), f'missing evidence directory: {directory}')
        for path in directory.rglob('*'):
            if path.is_file():
                self.retain(path)

    def artifact_paths(self, paths):
        paths = [Path(path).resolve() for path in paths]
        root = (self.source / 'target/distrib').resolve()
        require(all(path.is_relative_to(root) and '\n' not in str(path) and '\r' not in str(path) for path in paths), 'dist selected an unsafe upload path')
        self.retain(*paths)
        if os.environ.get('GITHUB_OUTPUT'):
            delimiter = 'SEMA_PATHS_' + os.urandom(16).hex()
            with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as stream:
                stream.write('paths<<' + delimiter + '\n' + '\n'.join(map(str, paths)) + '\n' + delimiter + '\n')

    def dist(self):
        return self.tool('dist', ('--version',), 'cargo-dist 0.32.0')

    def tag_args(self):
        if not self.a.tag:
            return []
        self.run('tag-syntax', ['git', 'check-ref-format', 'refs/tags/' + self.a.tag])
        require(git(self.source, 'rev-parse', '--verify', 'refs/tags/' + self.a.tag + '^{commit}') == self.before['commit'], 'tag must already name exact candidate commit')
        return ['--tag=' + self.a.tag]

    def plan(self):
        require(not self.a.publish_intent or self.a.tag, 'publish intent requires an existing candidate tag')
        output = self.run('dist-plan', [self.dist(), 'plan', *self.tag_args(), '--output-format=json', '--no-local-paths'])
        manifest = load(output)
        cells = manifest['ci']['github']['artifacts_matrix']['include']
        require(manifest['ci']['github']['pr_run_mode'] == 'upload', 'PR software qualification requires the complete native artifact matrix')
        require(sorted(t for cell in cells for t in cell['targets']) == sorted(TARGETS), 'cargo-dist target matrix changed')
        destination = self.source / 'target/distrib/plan-dist-manifest.json'
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(output, destination)
        self.retain(destination)
        if os.environ.get('GITHUB_OUTPUT'):
            with open(os.environ['GITHUB_OUTPUT'], 'a', encoding='utf-8') as stream:
                stream.write('manifest=' + json.dumps(manifest, separators=(',', ':')) + '\n')

    def security(self):
        self.rust()
        interpreter = self.sync_oracle('framework-oracles', '3.12.12')
        self.python = str(interpreter)
        self.refresh_path()
        self.env['PYTHON'] = self.python
        self.run('security', ['bash', 'scripts/security-release-gate.sh', '--surface', 'github-cargo-dist'])
        self.retain(self.out / self.commands[-1]['stdout']['path'])
        for name in ('cargo-deny', 'osv-scanner'):
            executable = self.work / 'tmp/sema-security-tools/bin' / name
            version = self.run('security-tool-' + name, [executable, '--version']).read_text().strip()
            self.tools[name] = {'path':str(executable), 'sha256':digest(executable), 'version':version}

    def sync_oracle(self, project, version):
        uv = self.tool('uv', ('--version',), 'uv 0.9.17')
        self.env['UV'] = uv
        destination = self.work / 'environments' / project
        configured = self.selected.get('python-' + version)
        if configured:
            selected = shutil.which(configured)
            require(selected, 'caller-selected oracle interpreter is absent')
            selector = str(Path(selected).absolute())
            actual = self.run('python-' + project, [selector, '--version']).read_text().strip()
            require(actual == 'Python ' + version, 'caller-selected oracle interpreter version mismatch')
            self.tools['python-' + version] = {'path':selector, 'sha256':digest(selector), 'version':actual}
        else:
            self.run('python-' + project, [uv, 'python', 'install', version])
            selector = version
        self.run('sync-' + project, [uv, 'sync', '--locked', '--no-dev', '--no-install-project', '--project', '.github/' + project, '--python', selector], env={'UV_PROJECT_ENVIRONMENT': str(destination)})
        interpreter = destination / ('Scripts/python.exe' if os.name == 'nt' else 'bin/python')
        actual = self.run(project + '-python-version', [interpreter, '--version']).read_text().strip()
        require(actual == 'Python ' + version, 'managed oracle interpreter version mismatch')
        self.tools[project + '-python'] = {'path': str(interpreter), 'sha256': digest(interpreter), 'version': actual}
        return interpreter

    def oracles(self):
        interpreters = {}
        for project, version in [('science-oracles', '3.12.12'), ('framework-oracles', '3.12.12'), ('quarks-oracle', '3.14.7')]:
            interpreters[project] = self.sync_oracle(project, version)
        science = str(interpreters['science-oracles'])
        self.run('science-versions', [science, '-c', 'import numpy,scipy,sympy,torch; assert (numpy.__version__,scipy.__version__,sympy.__version__,torch.__version__.split("+")[0]) == ("2.4.6","1.17.1","1.14.0","2.14.1"); assert not torch.version.cuda'])
        framework = str(interpreters['framework-oracles'])
        self.run('framework-versions', [framework, '-c', 'import importlib.metadata as m; assert all(m.version(p)==v for p,v in {"autogen-agentchat":"0.7.5","autogen-core":"0.7.5","autogen-ext":"0.7.5","langgraph":"1.2.14","langchain-core":"1.4.9"}.items())'])
        self.python = science
        self.env.update(SEMA_ORACLE_PYTHON=science, SEMA_PYTHON=science, SEMA_EXAMPLES_PYTHON=science, PYTHON=science, SEMA_AUTOGEN_PYTHON=framework, SEMA_LANGGRAPH_PYTHON=framework)
        self.refresh_path()
        z3 = interpreters['science-oracles'].parent / ('z3.exe' if os.name == 'nt' else 'z3')
        self.env['SEMA_Z3'] = str(z3)
        require(self.run('z3', [z3, '--version']).read_text().strip() == 'Z3 version 4.15.4 - 64 bit', 'Z3 pin mismatch')
        # Existing configured read authentication is inherited; no token is read or embedded.
        dentate = self.work / 'dentate-source'
        if not dentate.exists():
            self.run('dentate-clone', ['git', 'clone', '--no-checkout', 'https://github.com/sftwrk/dentate.git', dentate])
        self.run('dentate-checkout', ['git', '-C', dentate, 'checkout', '--detach', DENTATE_SHA])
        require(git(dentate, 'rev-parse', 'HEAD') == DENTATE_SHA and not git(dentate, 'status', '--porcelain'), 'Dentate immutable checkout is not clean')
        self.env['DENTATE_M6_ROOT'] = str(dentate)
        upstream = self.work / 'quarks-source'
        if not upstream.exists():
            self.run('quarks-clone', ['git', 'clone', '--no-checkout', 'https://github.com/sftwrk/omegaXiv-v3.git', upstream])
        self.run('quarks-checkout', ['git', '-C', upstream, 'checkout', '--detach', QUARKS_SHA])
        self.run('quarks-submodules', ['git', '-C', upstream, 'submodule', 'update', '--init', '--recursive'])
        require(git(upstream, 'rev-parse', 'HEAD') == QUARKS_SHA and not git(upstream, 'status', '--porcelain'), 'Quarks immutable checkout is not clean')
        self.env.update(QUARKS_UPSTREAM_DIR=str(upstream / 'quarks'), QUARKS_ORACLE_PYTHON=str(interpreters['quarks-oracle']))
        self.retain(self.source / '.github/science-oracles/uv.lock', self.source / '.github/framework-oracles/uv.lock', self.source / '.github/quarks-oracle/uv.lock')

    def compiled_subject(self, kind, label, destination, features=()):
        # Only the common canonical producer originates build receipts. Keep
        # its complete retained closure and logs, not ephemeral homes/caches.
        tools = {name: self.tool(name) for name in ('node', 'git', 'cargo', 'rustc', 'cc', 'ar')}
        tools_path = self.out / (kind + '-build-tools.json')
        save(tools_path, tools)
        receipt = self.out / (kind + '-build.json')
        work = self.out / (kind + '-build-work')
        target = self.work / 'build-targets' / kind
        work.mkdir()
        target.mkdir(parents=True)
        arguments = ['build', '--root', self.source, '--kind', kind, '--work', work, '--receipt', receipt, '--tools', tools_path, '--target-dir', target, '--cargo-home', self.work / 'cargo-home']
        if features:
            arguments += ['--features', ','.join(features)]
        self.py(label, 'scripts/software_lane_evidence.py', *arguments)
        built = load(receipt)
        require(built['schema'] == 'sema.software-build/v1' and built['kind'] == kind and len(built['subjects']) == 1, 'canonical build omitted the exact compiled subject')
        subject = built['subjects'][0]
        require(digest(subject['path']) == subject['sha256'], 'canonical compiled subject changed')
        destination.parent.mkdir(parents=True, exist_ok=True)
        require(not destination.exists(), 'refusing to replace prior compiled subject')
        shutil.copyfile(subject['path'], destination)
        destination.chmod(0o755)
        self.retain(receipt, tools_path, destination)
        for row in built['artifacts']:
            self.retain(work / row['path'])
        return destination

    def verify(self):
        cargo = self.rust()
        node = self.tool('node', ('--version',), 'v22.14.0')
        self.env['SEMA_LEAN_TEST_BINARY'] = self.tool('lean', ('--version',), 'Lean (version 4.10.0,')
        self.tool('cc')
        self.oracles()
        self.py('runtime-assets', 'packaging/pypi/sync_runtime_assets.py', '--check')
        self.run('python-packages', ['bash', 'packaging/pypi/validate_packages.sh'])
        self.run('build-cache', [cargo, 'fetch', '--locked'])
        cli = self.compiled_subject('cli', 'cli-build', self.source / 'target/workflow-subjects/sema', ('real-model',))
        receipt = self.source / 'target/sema-docs-cli.json'
        # This docs compatibility receipt does not issue build evidence. Its
        # subject is copied from the genuine canonical build above, never rebuilt.
        self.run('docs-cli', [node, '--input-type=module', '-e',
            'import fs from "node:fs"; import path from "node:path"; import {execFileSync} from "node:child_process"; import {compilerDigest,fileDigest} from "./docs-site/scripts/compiler-identity.mjs"; const root=process.cwd(), binary=process.env.SEMA_RELEASE_BINARY; fs.writeFileSync("target/sema-docs-cli.json", JSON.stringify({schema:"sema.docs-compiler/v1",binary:path.relative(root,binary),version:execFileSync(binary,["--version"],{encoding:"utf8"}).trim(),features:["real-model"],source_sha256:compilerDigest(root),binary_sha256:fileDigest(binary)},null,2)+"\\n");'],
            env={'SEMA_RELEASE_BINARY': str(cli)})
        self.env['SEMA_RELEASE_BINARY'] = str(cli)
        probe = self.compiled_subject('examples_run', 'examples-probe-build', self.source / 'target/workflow-subjects/examples_run', ('real-model',))
        self.env['SEMA_EXAMPLES_RUNTIME_PROBE'] = str(probe)
        subjects = self.out / 'subjects.json'
        save(subjects, {'schema':'sema.workflow-subjects/v1', 'source':self.before, **{name:{'path':Path(path).resolve().relative_to(self.source).as_posix(), 'sha256':digest(path)} for name, path in (('binary',cli), ('runtime_probe',probe), ('docs_receipt',receipt))}})
        self.retain(subjects)
        # Every failing test target in one run, not only the first (the run still fails).
        self.run('workspace', [cargo, *workspace_test_args()])
        # This implementation phase can unblock real downstream producers, but
        # it can never constitute final software qualification.
        self.env['SEMA_EXAMPLES_EVIDENCE'] = str(self.source / 'target/examples-gate-evidence.json')
        self.run('corpus', ['bash', 'scripts/test-release-examples.sh', '--portable-only'])
        portable_report = load(self.source / 'target/examples-gate-evidence.json')
        require(portable_report['schema'] == CORPUS_SCHEMA, 'implementation producer requires current corpus schema')
        self.qualification = implementation_qualification(portable_report)
        self.run('scientific', ['bash', 'scripts/run_scientific_release_gates.sh'], env={'CARGO_TARGET_DIR': str(self.work / 'scientific-target')})
        for name in ('validate_conformance', 'test_validate_conformance', 'validate_scientific_conformance', 'test_validate_scientific_conformance', 'test_scientific_machine_evidence', 'test_workflow_gate', 'test_workflow_artifacts', 'test_publish_release', 'test_workflow_structure', 'test_run_local_sast', 'test_install_cargo_dist'):
            interpreter = self.env['SEMA_AUTOGEN_PYTHON'] if name == 'test_workflow_structure' else self.python
            self.run(name, [interpreter, 'scripts/' + name + '.py'])
        self.run('rustfmt', [cargo, 'fmt', '--all', '--', '--check'])
        self.run('grammar', ['bash', 'grammar/check-drift.sh'])
        build = self.run('debug-cli', [cargo, 'build', '--locked', '-p', 'sema-cli', '--message-format=json'])
        executables = [row['executable'] for row in map(json.loads, build.read_text().splitlines()) if row.get('reason') == 'compiler-artifact' and row.get('target', {}).get('name') == 'sema' and row.get('executable')]
        require(len(executables) == 1, 'Cargo must identify exactly one debug executable')
        self.run('installed-validator-tests', [self.python, '-W', 'error::ResourceWarning', '-m', 'unittest', 'discover', '-s', 'packaging', '-p', 'test_validate_installed_cli.py'])
        self.run('posix-installers', ['bash', 'scripts/test_install.sh'], env={'SEMA_INSTALL_TEST_BINARY': executables[0]})
        self.retain(cli, receipt, Path(probe), self.source / 'target/examples-gate-evidence.json')
        self.tree(self.source / 'target/examples-gate-evidence-artifacts')

    def tooling(self):
        node = self.tool('node', ('--version',), 'v24.21.0')
        npm = self.tool('npm', ('--version',), '11.13.0')
        receipt = self.source / 'target/sema-docs-cli.json'
        cli = (self.source / load(receipt)['binary']).resolve()
        require(digest(cli) == load(receipt)['binary_sha256'], 'docs CLI bytes do not match source-bound receipt')
        cli.chmod(0o755)
        self.env['SEMA_BIN'] = str(cli)
        self.env['SEMA_RELEASE_BINARY'] = str(cli)
        self.env['SEMA_DOCS_BUILD_RECEIPT'] = str(receipt)
        self.run('docs-cli-identity', [node, '--input-type=module', '-e', 'import { verifiedCompiler } from \"./docs-site/scripts/compiler-identity.mjs\"; console.log(verifiedCompiler(process.cwd()));'])
        for package, commands in [('debug-ui', [('test',)]), ('grammar/tree-sitter-sema', [('test',)]), ('editors/vscode', [('run', 'compile')]), ('tools/intelligence', [('test',)]), ('docs-site', [('audit',), ('run', 'generate', '--', '--check'), ('run', 'build')])]:
            label = package.replace('/', '-')
            self.run(label + '-ci', [node, npm, '--prefix', package, 'ci'])
            for index, command in enumerate(commands):
                self.run(label + '-' + str(index), [node, npm, '--prefix', package, *command])
        self.run('generated-drift', ['git', 'diff', '--exit-code', '--', 'debug-ui/dist/app.js', 'grammar/tree-sitter-sema/src/grammar.json', 'grammar/tree-sitter-sema/src/node-types.json', 'grammar/tree-sitter-sema/src/parser.c', 'docs-site/src/content/docs/reference'])
        site_evidence = self.out / 'site-validation.json'
        self.py('site-validation', 'docs-site/scripts/validate-site.py', '--dist', self.source / 'docs-site/dist', '--evidence', site_evidence)
        self.retain(site_evidence)
        self.tree(self.source / 'docs-site/dist')

    def windows_installers(self):
        require(platform.system() == 'Windows' and platform.machine().lower() in ('amd64', 'x86_64'), 'native Windows x86_64 required; Wine/emulation is not admitted')
        require(self.a.executor_provenance is not None, 'reviewed native executor provenance required for Windows lifecycle')
        executor = load(self.a.executor_provenance)
        require(executor['environment'] in ('physical', 'native-vm') and executor['physical_architecture'] == 'x86_64' and executor['basis'], 'native Windows provenance missing')
        self.rust()
        self.run('installed-validator-tests', [self.python, '-W', 'error::ResourceWarning', '-m', 'unittest', 'discover', '-s', 'packaging', '-p', 'test_validate_installed_cli.py'])
        for shell, major in [('powershell.exe', '5'), ('pwsh.exe', '7')]:
            executable = self.tool(shell, ('-NoProfile', '-NonInteractive', '-Command', '$PSVersionTable.PSVersion.Major'), major)
            self.run(shell + '-lifecycle', [executable, '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', 'scripts/test_install_windows.ps1'])
        self.retain(self.out / self.commands[-1]['stdout']['path'])

    def native_artifacts(self):
        cargo = self.rust()
        require(self.a.executor_provenance, 'native-artifacts requires --executor-provenance from the actual administrator/platform')
        platform_name = TARGETS[self.a.target]
        output = self.run('dist-native', [self.dist(), 'build', *self.tag_args(), '--print=linkage', '--output-format=json', '--artifacts=local', '--target', self.a.target])
        manifest = self.source / 'target/distrib' / (self.a.target + '-dist-manifest.json')
        shutil.copyfile(output, manifest)
        evidence = self.source / 'target/scientific-evidence' / platform_name
        evidence.mkdir(parents=True, exist_ok=True)
        binary = evidence / ('sema.exe' if platform_name.startswith('windows') else 'sema')
        archive = evidence / 'archive.json'
        self.py('extract', 'scripts/scientific_machine_evidence.py', 'extract', '--manifest', manifest, '--target-triple', self.a.target, '--out', binary, '--metadata', archive, '--distrib-dir', self.source / 'target/distrib')
        self.py('packaged-install', 'packaging/validate_installed_cli.py', '--root', '.', '--binary', binary, '--expected-sha256', load(archive)['binary_sha256'])
        self.py('native-shard', 'scripts/scientific_machine_evidence.py', 'shard', '--root', '.', '--binary', binary, '--python', self.python, '--platform', platform_name, '--target-triple', self.a.target, '--executor-provenance', self.a.executor_provenance, '--rustc', self.tools['rustc']['path'], '--cargo', cargo, '--out', evidence / 'shard.json', '--report', evidence / 'report.json', '--archive-metadata', archive)
        uploads = self.run('dist-upload-paths', [self.dist(), 'print-upload-files-from-manifest', '--manifest', manifest])
        self.artifact_paths([manifest, *[self.source / line for line in uploads.read_text().splitlines()]])
        self.tree(evidence)

    def scientific_merge(self):
        args = []
        for platform_name in TARGETS.values():
            directory = self.source / 'target/scientific-input' / platform_name
            binary = directory / ('sema.exe' if platform_name.startswith('windows') else 'sema')
            if not platform_name.startswith('windows'):
                binary.chmod(0o755)
            args += ['--shard', directory / 'shard.json', '--binary', platform_name + '=' + str(binary)]
        destination = self.source / 'target/distrib' / EVIDENCE
        self.py('scientific-merge', 'scripts/scientific_machine_evidence.py', 'merge', '--root', '.', *args, '--out', destination)
        self.retain(destination, *destination.parent.glob(destination.stem + '.*.report.json'))

    def global_artifacts(self):
        output = self.run('dist-global', [self.dist(), 'build', *self.tag_args(), '--output-format=json', '--artifacts=global'])
        directory = self.source / 'target/distrib'
        manifest = directory / 'global-dist-manifest.json'
        shutil.copyfile(output, manifest)
        checksums = directory / 'sema-installers.sha256'
        names = [p + '-installer.' + suffix for p in ('sema-cli', 'sema-lsp') for suffix in ('ps1', 'sh')]
        checksums.write_text(''.join(digest(directory / name) + ' *' + name + '\n' for name in names), encoding='utf-8')
        self.artifact_paths([manifest, checksums, *[self.source / p for p in load(output)['upload_files']]])

    def prehost_assembly(self):
        require(self.a.tag, 'prehost SBOM requires exact existing release tag')
        self.tag_args()
        original = self.source / 'target/distrib'
        staging = self.work / 'prehost-input'
        require(not staging.exists(), 'prehost staging already exists; preserve prior evidence and select a new work root')
        staging.mkdir()
        for path in original.iterdir():
            require(path.is_file() and not path.is_symlink(), 'nonregular prehost input')
            shutil.copyfile(path, staging / path.name)
        # prepare-host normalizes manifests. Never mutate the immutable
        # plan/global/native phase outputs whose receipts full qualification reads.
        self.py('prehost-surface', 'scripts/validate_non_rust_licenses.py', '--surface', 'github-cargo-dist', '--dist-manifest', staging / 'plan-dist-manifest.json', '--artifacts-dir', staging, '--artifact-phase', 'prehost', '--prepare-host')
        self.py('prehost-native', 'scripts/scientific_machine_evidence.py', 'verify-release', '--root', '.', '--evidence', staging / EVIDENCE, '--artifacts-dir', staging)
        artifacts = self.work / 'artifacts'
        require(not artifacts.exists(), 'prehost output already exists; use validated receipt reuse, not overwrite')
        artifacts.mkdir()
        for path in staging.iterdir():
            if path.name.endswith('-dist-manifest.json'):
                continue
            require(path.is_file() and not path.is_symlink(), 'invalid staging entry')
            shutil.copyfile(path, artifacts / path.name)
        shutil.copyfile(staging / 'plan-dist-manifest.json', artifacts / 'dist-manifest.json')
        epoch = git(self.source, 'show', '-s', '--format=%ct', self.before['commit'])
        self.py('release-sbom', 'scripts/release_sbom.py', '--root', '.', '--artifacts-dir', artifacts, '--sbom', artifacts / 'sema-release.spdx.json', '--subjects', artifacts / 'sema-release-subjects.sha256', '--tag', self.a.tag, '--commit', self.before['commit'], '--epoch', epoch)
        self.tree(artifacts)


    def security_analysis(self):
        tools = (self.a.sast_tools_dir or self.work / 'sast-tools').resolve()
        if not tools.exists():
            setup = ['setup', '--root', self.source, '--tools-dir', tools]
            if self.a.sast_asset_dir:
                setup += ['--asset-dir', self.a.sast_asset_dir]
            if self.a.allow_tool_download:
                setup.append('--allow-download')
            self.py('security-analysis-setup', 'scripts/run_local_sast.py', *setup)
        setup_manifest = tools / 'setup.json'
        snapshot = self.out / 'sast-setup.json'
        shutil.copyfile(setup_manifest, snapshot)
        self.retain(snapshot)
        for name, executable_name in (('opengrep', 'opengrep'), ('semgrep', 'osemgrep'), ('zizmor', 'zizmor')):
            executable = tools / 'bin' / executable_name
            self.tools[name] = {'path':str(executable), 'sha256':digest(executable), 'identity_manifest_sha256':digest(setup_manifest)}
        analysis = self.out / 'analysis'
        self.py('security-analysis', 'scripts/run_local_sast.py', 'scan', '--root', self.source, '--tools-dir', tools, '--work', analysis, '--language', self.a.language)
        self.py('security-analysis-validate', 'scripts/run_local_sast.py', 'validate', '--root', self.source, '--work', analysis)
        self.retain(analysis / 'evidence.json', analysis / 'inventory.json', analysis / 'findings.json')
        self.tree(analysis)
        if self.a.language == 'actions':
            fixtures = self.out / 'engine-fixtures'
            self.py('security-analysis-fixtures', 'scripts/test_local_sast_engines.py', '--tools-dir', tools, '--work', fixtures)
            self.tree(fixtures)

    def final_software_qualification(self):
        result = self.source / 'target' / SOFTWARE_EVIDENCE
        require(not result.exists(), 'final report already exists; use --reuse or a new owned work root')
        arguments = qualification_arguments(self.a, result, self.before)
        self.py('final-software-qualification', 'scripts/examples_manifest.py', *arguments)
        report = load(result)
        require(report['schema'] == CORPUS_SCHEMA, 'final software qualification requires current corpus schema')
        self.qualification = software_qualification(report)
        self.retain(result)

    def full(self):
        receipts = [validate_receipt_graph(path, self.before, self.work) for path in self.a.receipt]
        keys = [receipt['phase'] for receipt in receipts]
        require(len(keys) == len(set(keys)), 'duplicate phase receipt')
        require(set(keys) == required_phases(), 'omitted/extra phases: missing=' + repr(sorted(required_phases() - set(keys))) + '; extra=' + repr(sorted(set(keys) - required_phases())))
        require(self.a.tag, 'complete release qualification requires an explicit existing tag')
        for receipt in receipts:
            if receipt['phase'].split(':', 1)[0] in ('plan', 'native-artifacts', 'global-artifacts', 'prehost-assembly'):
                require(receipt['tag'] == self.a.tag, 'mixed release tags in phase evidence')
        verify_path = next(path for path, receipt in zip(self.a.receipt, receipts) if receipt['phase'] == 'verify')
        verify_outputs = {str((Path(verify_path).parent / row['path']).resolve()): row['sha256'] for row in next(r for r in receipts if r['phase'] == 'verify')['outputs']}
        tooling = next(receipt for receipt in receipts if receipt['phase'] == 'tooling')
        for name in ('docs-receipt', 'docs-binary', 'docs-build-receipt'):
            record = tooling['inputs'][name]
            selected = relocated_input(self.work, record)
            require(verify_outputs.get(str(selected)) == record['sha256'], 'tooling did not validate the selected verify compiled subjects')
        for path, receipt in zip(self.a.receipt, receipts):
            if receipt['phase'].startswith('security-analysis:'):
                language = receipt['phase'].split(':', 1)[1]
                self.py('validate-security-analysis-' + language, 'scripts/run_local_sast.py', 'validate', '--root', self.source, '--work', Path(path).parent / 'analysis')
        final_path, final = next((path, receipt) for path, receipt in zip(self.a.receipt, receipts) if receipt['phase'] == 'final-software-qualification')
        corpus_paths = [(Path(final_path).parent / row['path']).resolve() for row in final['outputs'] if Path(row['path']).name == SOFTWARE_EVIDENCE]
        require(len(corpus_paths) == 1, 'final receipt must retain exactly one complete software report')
        self.qualification = software_qualification(load(corpus_paths[0]))
        replay = argparse.Namespace(**vars(self.a))
        replay.phase = 'final-software-qualification'
        for field in ('verification_tools', 'lane_subjects', 'binary_build_receipt', 'runtime_probe_build_receipt'):
            record = final['inputs'][field.replace('_', '-')]
            selected = getattr(self.a, field)
            require(selected is not None and digest(selected) == record['sha256'], 'full qualification changed explicit ' + field)
            relocated_input(self.work, record)
            if field in ('binary_build_receipt', 'runtime_probe_build_receipt'):
                require(verify_outputs.get(str(selected.resolve())) == record['sha256'], 'final build receipt differs from the selected verify producer')
        replay.portable_evidence = relocated_input(self.work, final['inputs']['portable-evidence'])
        replay.subjects = relocated_input(self.work, final['inputs']['subjects'])
        replay.lane_evidence = [name.split(':', 1)[1] + '=' + str(relocated_input(self.work, record)) for name, record in final['inputs'].items() if name.startswith('lane:')]
        if replay.portable_artifacts is None and final.get('portable_artifacts_root'):
            root = final['portable_artifacts_root']
            replay.portable_artifacts = self.work / root['work_relative'] if root['work_relative'] is not None else Path(root['path'])
        revalidated = self.out / 'revalidated-software.json'
        self.py('revalidate-software', 'scripts/examples_manifest.py', *qualification_arguments(replay, revalidated, self.before))
        require(load(revalidated)['schema'] == CORPUS_SCHEMA and software_qualification(load(revalidated)) == self.qualification, 'transferred software evidence failed revalidation')
        self.retain(revalidated)
        # Re-run the final canonical native/package proof; receipts are not a validator bypass.
        evidence_receipt = next(path for path, receipt in zip(self.a.receipt, receipts) if receipt['phase'] == 'prehost-assembly')
        artifact_records = next(receipt for receipt in receipts if receipt['phase'] == 'prehost-assembly')['outputs']
        artifact = next((Path(evidence_receipt).parent / row['path']).resolve().parent for row in artifact_records if Path(row['path']).name == EVIDENCE)
        for row in artifact_records:
            path = (Path(evidence_receipt).parent / row['path']).resolve()
            distributed = self.source / 'target/distrib' / path.name
            if distributed.is_file() and not path.name.endswith('-dist-manifest.json'):
                require(digest(distributed) == row['sha256'], 'prehost payload differs from selected producing artifacts: ' + path.name)
        self.py('qualified-native', 'scripts/scientific_machine_evidence.py', 'verify-release', '--root', '.', '--evidence', artifact / EVIDENCE, '--artifacts-dir', artifact)
        for path in self.a.receipt:
            validate_receipt_graph(path, self.before, self.work)
        summary = self.out / 'qualification.json'
        save(summary, {'source': self.before, 'tag': self.a.tag, 'scope': 'software-release', **self.qualification, 'phases': {r['phase']: digest(p) for p, r in zip(self.a.receipt, receipts)}, 'publication': 'NOT_REQUESTED'})
        self.retain(summary)

    def execute(self):
        receipt_path = self.out / 'receipt.json'
        require(not receipt_path.exists(), 'phase evidence exists; use --reuse or a new isolated work root')
        status = 'INCOMPLETE'
        failure = None
        try:
            self.python = self.tool('python', ('--version',), 'Python 3.12.12', default=sys.executable)
            self.env['SEMA_EXAMPLES_PYTHON'] = self.python
            self.env['PYTHON'] = self.python
            getattr(self, self.a.phase.replace('-', '_'))()
            require(identity(self.source) == self.before, 'source changed during qualification')
            require(all(digest(record['path']) == record['sha256'] for record in self.inputs.values()), 'phase inputs changed during qualification')
            require(required_commands(self.key) <= {row['name'] for row in self.commands}, 'phase implementation omitted a required command')
            require(self.outputs, 'phase implementation retained no output evidence')
            status = completion_status(self.a.phase)
        except (Incomplete, OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
            failure = str(error)
        finally:
            if self.a.phase == 'final-software-qualification':
                final_report = self.source / 'target' / SOFTWARE_EVIDENCE
                if final_report.is_file():
                    self.retain(final_report)
                    report = load(final_report)
                    self.qualification = {key:report[key] for key in ('software_status', 'operational_status', 'full_status') if key in report}
            if self.a.phase == 'verify':
                corpus = self.source / 'target/examples-gate-evidence.json'
                if corpus.is_file():
                    self.retain(corpus)
                    report = load(corpus)
                    self.qualification = {key: report[key] for key in ('software_status', 'operational_status', 'full_status') if key in report}
                corpus_artifacts = self.source / 'target/examples-gate-evidence-artifacts'
                if corpus_artifacts.is_dir():
                    self.tree(corpus_artifacts)
            portable_root = self.a.portable_artifacts.resolve() if self.a.portable_artifacts else None
            root_record = None if portable_root is None else {'path':str(portable_root), 'work_relative':portable_root.relative_to(self.work).as_posix() if portable_root.is_relative_to(self.work) else None}
            save(receipt_path, {'schema': SCHEMA, 'phase': self.key, 'scope':'implementation-partial' if self.a.phase == 'verify' else 'workflow-phase', 'status': status, 'failure': failure, 'source': self.before, 'tools': self.tools, 'inputs': self.inputs, 'portable_artifacts_root':root_record, 'tag': self.a.tag, 'qualification': self.qualification, 'commands': self.commands, 'outputs': [{'path': Path(os.path.relpath(p, self.out)).as_posix(), 'sha256': digest(p)} for p in sorted(self.outputs)]})
        require(status == completion_status(self.a.phase), failure or 'phase incomplete')
        print(receipt_path)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('phase', choices=PHASES)
    parser.add_argument('--source', type=Path, required=True)
    parser.add_argument('--work', type=Path, required=True)
    parser.add_argument('--tool', action='append', default=[], metavar='NAME=PATH')
    parser.add_argument('--target', choices=TARGETS, default='')
    parser.add_argument('--language', choices=ANALYSIS_LANGUAGES, default='')
    parser.add_argument('--tag', default='')
    parser.add_argument('--executor-provenance', type=Path)
    parser.add_argument('--portable-evidence', type=Path)
    parser.add_argument('--portable-artifacts', type=Path)
    parser.add_argument('--subjects', type=Path, help='relocatable identities of the actual Cargo-reported CLI/probe and build receipt')
    parser.add_argument('--verification-tools', type=Path, help='explicit caller-authorized corpus verification tools JSON')
    parser.add_argument('--lane-subjects', type=Path, help='explicit all-lane actual CLI selections JSON; portable subjects remain separate')
    parser.add_argument('--binary-build-receipt', type=Path, help='canonical sema.software-build/v1 CLI receipt')
    parser.add_argument('--runtime-probe-build-receipt', type=Path, help='canonical sema.software-build/v1 examples_run receipt')
    parser.add_argument('--sast-tools-dir', type=Path)
    parser.add_argument('--sast-asset-dir', type=Path)
    parser.add_argument('--allow-tool-download', action='store_true')
    parser.add_argument('--lane-evidence', action='append', default=[], metavar='LANE=ABSOLUTE_PATH')
    parser.add_argument('--lane-evidence-dir', type=Path, help='transport adapter: one canonical lane receipt JSON per file')
    parser.add_argument('--receipt', type=Path, action='append', default=[])
    parser.add_argument('--receipt-dir', type=Path)
    parser.add_argument('--reuse', type=Path)
    parser.add_argument('--publish-intent', action='store_true', help='plan validation only; never performs publication')
    args = parser.parse_args(argv)
    for field in ('source', 'work', 'executor_provenance', 'portable_evidence', 'portable_artifacts', 'subjects', 'verification_tools', 'lane_subjects', 'binary_build_receipt', 'runtime_probe_build_receipt', 'sast_tools_dir', 'sast_asset_dir', 'lane_evidence_dir', 'receipt_dir', 'reuse'):
        value = getattr(args, field)
        if value is not None:
            setattr(args, field, value.resolve())
    args.receipt = [path.resolve() for path in args.receipt]
    if args.receipt_dir:
        args.receipt.extend(sorted(path for path in args.receipt_dir.glob('*/receipt.json') if path.parent.name != 'full'))
    try:
        if args.lane_evidence_dir:
            require(args.lane_evidence_dir.is_dir(), 'explicit lane evidence directory is absent')
            for path in sorted(args.lane_evidence_dir.glob('*.json')):
                args.lane_evidence.append(str(load(path)['lane']) + '=' + str(path.resolve()))
        lane_paths(args.lane_evidence)
        require(not args.lane_evidence or args.phase == 'final-software-qualification', 'lane evidence is consumed only by final software qualification')
        require(args.phase != 'native-artifacts' or args.target, 'native-artifacts requires one --target')
        require(args.phase != 'security-analysis' or args.language, 'security-analysis requires one --language')
        require(not args.publish_intent or args.phase == 'plan' and args.tag, 'publish intent requires the plan phase and an explicit existing tag')
        if args.reuse:
            receipt = validate_receipt_graph(args.reuse, identity(args.source.resolve()), args.work)
            key = args.phase + (':' + args.target if args.phase == 'native-artifacts' else ':' + args.language if args.phase == 'security-analysis' else '')
            require(receipt['phase'] == key and receipt['tag'] == args.tag, 'reuse phase/tag mismatch')
            requested_inputs = input_identities(args)
            require({name:record['sha256'] for name, record in receipt['inputs'].items()} == {name:record['sha256'] for name, record in requested_inputs.items()}, 'reuse semantic input identity changed')
            for name, tool in receipt['tools'].items():
                selected = dict(item.split('=', 1) for item in args.tool).get(name, tool['path'])
                require(digest(selected) == tool['sha256'], 'reuse tool changed: ' + name)
            if args.phase == 'security-analysis':
                subprocess.run([dict(item.split('=', 1) for item in args.tool).get('python', sys.executable), str(args.source / 'scripts/run_local_sast.py'), 'validate', '--root', str(args.source), '--work', str(args.reuse.parent / 'analysis')], check=True)
            if args.phase == 'final-software-qualification':
                with tempfile.TemporaryDirectory(prefix='qualification-reuse-', dir=args.source / 'target') as temporary:
                    result = Path(temporary) / SOFTWARE_EVIDENCE
                    arguments = qualification_arguments(args, result, receipt['source'])
                    subprocess.run([dict(item.split('=', 1) for item in args.tool).get('python', sys.executable), str(args.source / 'scripts/examples_manifest.py'), *map(str, arguments)], check=True)
                    require(load(result)['schema'] == CORPUS_SCHEMA, 'old corpus evidence cannot be reused')
                    require(software_qualification(load(result)) == receipt['qualification'], 'revalidated qualification statuses changed')
            if args.phase == 'full':
                revalidate_full(args, receipt)
            print(args.reuse)
            return 0
        Gate(args).execute()
        return 0
    except (Incomplete, OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        print('INCOMPLETE: ' + str(error), file=sys.stderr)
        return 2

if __name__ == '__main__':
    raise SystemExit(main())
