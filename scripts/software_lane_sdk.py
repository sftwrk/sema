#!/usr/bin/env python3
"""Concrete installed SDK/model software evidence; never operational qualification.

Public interface: input_files(), produce(), validate(). The common receipt layer
binds source/manifest/tool/build-subject identities. This module additionally
checks installed bytes, real consumer outputs, terminal journals, bounded-model
turns, media samples, causal frames and an owned Rerun viewer/recording lifecycle.
Missing prerequisites raise EvidenceError; there are no skip/pass fallbacks.
"""
from __future__ import annotations

import hashlib
import json
import math
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import signal
import subprocess
import time
import tomllib
import wave

LANES = frozenset({'python-host-sdk', 'node-host-sdk', 'pilot-showcase', 'real-sdk', 'library-model'})
SCHEMA = 'sema.sdk-lane-proof/v1'
COMMON = {'execution_config'}
REQUIRED = {
    'python-host-sdk': {'python', 'native_wheel', 'native_build_receipt'},
    'node-host-sdk': {'node', 'addon', 'addon_build_receipt'},
    'pilot-showcase': {'python', 'native_wheel', 'native_build_receipt', 'chromium', 'viewer_config'},
    'real-sdk': {'python', 'native_wheel', 'native_build_receipt', 'sdk_wheel', 'model_config_root', 'hf_home', 'easyocr_home', 'ffmpeg'},
    'library-model': {'python', 'native_wheel', 'native_build_receipt', 'model_config_root', 'library_book', 'library_paper', 'model_identity'},
}
WORKER = 'scripts/software_lane_sdk_worker.py'
SOURCE = {
    'python-host-sdk': ['packaging/pypi/validate_packages.py', 'packaging/pypi/sync_runtime_assets.py'],
    'node-host-sdk': ['crates/sema-node/tests/host-lifecycle.cjs'],
    'pilot-showcase': ['pilot/showcase/validate_host.py', 'pilot/showcase/sema_runtime.py', 'pilot/showcase/visualization.py', 'pilot/showcase/embodiment.py', 'pilot/showcase/pyproject.toml', 'pilot/showcase/uv.lock'],
    'real-sdk': ['scripts/software_lane_sdk_text.sema', 'scripts/software_lane_real_providers.sema', 'scripts/software_lane_real_backend.py', 'sdk/python/pyproject.toml', 'sdk/python/uv.lock', 'sdk/python/sema_lang_sdk/__init__.py', 'sdk/python/sema_lang_sdk/vision.py', 'sdk/python/sema_lang_sdk/ocr.py', 'sdk/python/sema_lang_sdk/stt.py', 'sdk/python/sema_lang_sdk/tts.py', 'sdk/sema/sema-pkg.toml', 'sdk/sema/src/ai.sema'],
    'library-model': ['scripts/software_lane_library_meter.sema', 'scripts/software_lane_library_verifier.sema'],
}
HOST_VALUES = {'string': 'payload', 'string-default': '', 'string-module': 'other:payload',
               'json': {'n': 5, 'items': [1, 'x'], 'ok': True}, 'json-default': None,
               'json-module': {'module': 'other', 'value': [1, 'x']}}
HOST_ERRORS = {'string use after close': 'closed', 'JSON use after close': 'closed',
               'missing string export': 'no function', 'missing string module': 'no module',
               'missing JSON export': 'no function', 'missing JSON module': 'no module',
               'contract error': 'ContractViolation', 'malformed public JSON': None}


class EvidenceError(RuntimeError):
    pass


def need(condition, message):
    if not condition:
        raise EvidenceError(message)


def sha(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def read_json(path):
    def pairs(items):
        result = {}
        for key, value in items:
            need(key not in result, f'duplicate JSON key: {key}')
            result[key] = value
        return result
    need(Path(path).stat().st_size <= 64 * 1024 * 1024, f'JSON evidence too large: {path}')
    return json.loads(Path(path).read_text(), object_pairs_hook=pairs,
                      parse_constant=lambda value: (_ for _ in ()).throw(EvidenceError(f'nonfinite JSON: {value}')))


def save(path, data):
    Path(path).write_text(json.dumps(data, sort_keys=True, allow_nan=False) + '\n')


def equal(actual, expected, label):
    # Python's bool == int and int == float cannot satisfy a typed evidence claim.
    need(type(actual) is type(expected), f'{label}: type differs')
    if isinstance(expected, dict):
        need(set(actual) == set(expected), f'{label}: fields differ')
        for key in expected:
            equal(actual[key], expected[key], f'{label}/{key}')
    elif isinstance(expected, list):
        need(len(actual) == len(expected), f'{label}: length differs')
        for i, value in enumerate(expected):
            equal(actual[i], value, f'{label}/{i}')
    else:
        need(actual == expected, f'{label}: value differs')


def safe_file(root, name):
    relative = PurePosixPath(name)
    need(not relative.is_absolute() and relative.parts and '..' not in relative.parts and str(relative) == name,
         f'noncanonical artifact path: {name}')
    path = root
    for part in relative.parts:
        path = path / part
        need(not path.is_symlink(), f'symlink artifact: {name}')
    need(path.is_file(), f'required artifact missing: {name}')
    return path


def _settings(lane, settings):
    need(lane in LANES, f'unsupported SDK software lane: {lane}')
    need(type(settings) is dict and set(settings) <= REQUIRED[lane] | COMMON, 'unknown SDK setting')
    need(REQUIRED[lane] <= set(settings), f'{lane}: missing settings {sorted(REQUIRED[lane] - set(settings))}')
    for key in settings:
        need(type(settings[key]) is str and Path(settings[key]).is_absolute(), f'{key}: absolute nonsecret path required')
    _timeout(settings)
    return settings


def _timeout(settings):
    config = read_json(settings['execution_config']) if 'execution_config' in settings else {'timeout_seconds': 900}
    need(set(config) == {'timeout_seconds'}, 'unknown execution configuration')
    timeout = config['timeout_seconds']
    need(type(timeout) in (int, float) and math.isfinite(timeout) and 1 <= timeout <= 3600, 'invalid bounded command timeout')
    return timeout


def _row(root, lane):
    manifest = read_json(root / 'scripts/examples-manifest.json')
    project = {'pilot-showcase': 'pilot', 'real-sdk': 'examples/sdk-multimodal', 'library-model': 'examples/semantic-library'}[lane]
    rows = [row for row in manifest['entries'] if row['project'] == project]
    need(len(rows) == 1, f'canonical manifest does not uniquely admit {project}')
    return rows[0]


def input_files(lane, root: Path, settings: dict) -> list[dict]:
    """Required path/role inventory; identities are computed by the common runner.

    Directory inputs enumerate every regular byte under the explicitly admitted
    offline cache/config root. Symlink targets must remain in that root. These
    paths are *inputs*, never a claim that a model/build command was executed.
    Compiled-subject-build-provenance must be validated by the common source-bound
    receipt layer, not replaced with a contemporaneous checkout hash.
    """
    _settings(lane, settings)
    paths = {}
    def add(path, role):
        path = Path(path)
        paths[(str(path), role)] = {'path': str(path), 'role': role, 'required': True}
    for name in ['scripts/software_lane_sdk.py', WORKER, 'scripts/examples-manifest.json', *SOURCE[lane]]:
        add(root / name, 'source')
    if lane in {'pilot-showcase', 'real-sdk', 'library-model'}:
        row = _row(root, lane)
        for name in row['source'] + row['metadata'] + row['data']:
            add(root / row['project'] / name, 'consumer-input')
    for key in sorted(settings):
        path = Path(settings[key])
        if key in {'model_config_root', 'hf_home', 'easyocr_home'}:
            need(path.is_dir(), f'missing offline asset directory: {key}')
            for candidate in sorted(path.rglob('*')):
                if candidate.is_file():
                    need(candidate.name not in {'token', 'stored_tokens', 'credentials', 'credentials.json', '.env', 'id_rsa', 'id_ed25519'}
                         and candidate.suffix not in {'.pem', '.key'}, f'{key}: provision a credential-free asset cache')
                    resolved = candidate.resolve(strict=True)
                    need(resolved.is_relative_to(path.resolve()), f'{key}: asset escapes declared root')
                    # A cache path and its dereferenced bytes both belong in source/input identity.
                    add(candidate, 'offline-model-asset')
            need(any(Path(item['path']).is_relative_to(path) for item in paths.values()), f'empty assets: {key}')
        else:
            role = ('compiled-subject-build-provenance' if key.endswith('_build_receipt') else
                    'compiled-subject' if key in {'native_wheel', 'addon'} else
                    'tool' if key in {'python', 'node', 'chromium', 'ffmpeg'} else 'asset')
            add(path, role)
    return list(paths.values())


def _env(work, settings):
    # Never inherit SEMA_DETERMINISTIC, script providers, credentials, PYTHONPATH,
    # user HF tokens or ambient model config. Genuine offline prerequisites only.
    env = {key: os.environ[key] for key in ('PATH', 'SYSTEMROOT', 'WINDIR', 'LANG', 'LC_ALL') if key in os.environ}
    home = work / 'home'
    home.mkdir(exist_ok=True)
    env.update(HOME=str(home), TMPDIR=str(work / 'tmp'), PYTHONDONTWRITEBYTECODE='1', PYTHONNOUSERSITE='1',
               SEMA_DETERMINISTIC='0', SEMA_STRICT='1', SEMA_DEBUG_SOURCE='1',
               HF_HUB_OFFLINE='1', HF_DATASETS_OFFLINE='1', TRANSFORMERS_OFFLINE='1',
               HF_HUB_DISABLE_TELEMETRY='1', SEMA_SDK_MULTIMODAL_BACKEND='real', SEMA_LIBRARY_PROFILE='model')
    (work / 'tmp').mkdir(exist_ok=True)
    if 'python' in settings:
        env['SEMA_PYTHON'] = settings['python']
    if 'hf_home' in settings:
        env['HF_HOME'] = settings['hf_home']
    if 'easyocr_home' in settings:
        env['EASYOCR_MODULE_PATH'] = settings['easyocr_home']
    if 'ffmpeg' in settings:
        ffmpeg = Path(settings['ffmpeg'])
        need(ffmpeg.name == 'ffmpeg' and ffmpeg.is_file(), 'explicit supported ffmpeg executable required')
        env['PATH'] = str(ffmpeg.parent) + os.pathsep + env.get('PATH', '')
    return env


def _run(work, label, argv, cwd, env, timeout, commands):
    need(os.name == 'posix', 'SDK subprocess ownership requires the POSIX process-group runner on this platform')
    stdout = work / (label + '.stdout')
    stderr = work / (label + '.stderr')
    process = None
    started = time.monotonic()
    failure = None
    with stdout.open('xb') as out, stderr.open('xb') as err:
        try:
            process = subprocess.Popen([str(value) for value in argv], cwd=cwd, env=env,
                                       stdin=subprocess.DEVNULL, stdout=out, stderr=err, start_new_session=True)
            while process.poll() is None:
                if time.monotonic() - started > timeout:
                    failure = 'timeout'
                    break
                if stdout.stat().st_size + stderr.stat().st_size > 32 * 1024 * 1024:
                    failure = 'output bound exceeded'
                    break
                time.sleep(0.05)
        finally:
            if process is not None:
                # Kill only this child's newly-owned group, even when the leader
                # exited normally. No web server/browser/model worker is adopted.
                try:
                    os.killpg(process.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    pass
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait()
    if stdout.stat().st_size + stderr.stat().st_size > 32 * 1024 * 1024:
        failure = 'output bound exceeded'
    command = {'id': label, 'argv': [str(value) for value in argv], 'cwd': str(cwd),
               'returncode': process.returncode, 'stdout': stdout.name, 'stderr': stderr.name,
               'failure': failure, 'owned_group_reaped': True}
    commands.append(command)
    save(work / 'commands.json', commands)
    need(failure is None and process.returncode == 0, f'{label}: incomplete ({failure or process.returncode}); retained {stderr}')


def _stage(root, work, lane, destination):
    row = _row(root, lane)
    destination.mkdir(parents=True, exist_ok=False)
    for name in row['source'] + row['metadata'] + row['data']:
        source = safe_file(root / row['project'], name)
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
    config = destination / 'sema.toml'
    content = config.read_text()
    if 'package' not in tomllib.loads(content):
        # Isolation must not rename an implicit package to the directory
        # label "project"; use its exact canonical manifest namespace.
        config.write_text(content + '\n[package]\nname=' + json.dumps(row['namespace']) + '\n')
    return destination


def _model_config(project, settings):
    config_root = Path(settings['model_config_root'])
    config = safe_file(config_root, 'sema.toml').read_text()
    parsed = tomllib.loads(config)
    need(set(parsed) == {'models'}, 'model_config_root/sema.toml may contain only [models], not policy/provider overrides')
    models = parsed['models']
    need(('bundle' in models) != ('generate' in models or 'tokenizer' in models), 'explicit native bundle or paired generation/tokenizer required')
    need(set(models) <= {'bundle', 'generate', 'tokenizer', 'embed'}, 'disabled native repository-ID media loading is not a supported backend')
    if 'library_book' in settings:
        need(models.get('embed') == 'builtin-hash-embed', 'library soft monitor must explicitly select its nonsemantic hash diagnostic')
    else:
        need('embed' not in models, 'real embeddings are selected by the genuine source-bound Python provider, not native config')
    for key in ('bundle', 'generate', 'tokenizer'):
        if key in models:
            value = models[key]
            need(type(value) is str and value.startswith('library/models/'), 'model assets must retain LibrarySynthesis library/** confinement')
            safe_file(config_root, value)
    for file in sorted(config_root.rglob('*')):
        if file.is_file() and file.name != 'sema.toml':
            relative = file.relative_to(config_root).as_posix()
            need(relative.startswith('library/models/'), 'undeclared model config payload')
            safe_file(config_root, relative)
            destination = project / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(file, destination)
    original = (project / 'sema.toml').read_text()
    need('models' not in tomllib.loads(original), 'consumer already has model configuration; refuse ambiguous overlay')
    original = re.sub(r'(?m)^deterministic\s*=\s*true\s*$', 'deterministic = false', original)
    need('journal' not in tomllib.loads(original), 'consumer journal setting requires explicit reconciliation')
    (project / 'sema.toml').write_text(original + '\n' + config + '\n[journal]\nlevel="audit"\n')
    return models


def _journal(project, expected):
    paths = sorted(project.glob('.sema/runs/*/journal.jsonl'))
    need(len(paths) == len(expected), f'{project.name}: terminal session count differs')
    outcomes, events = [], []
    for path in paths:
        raw_lines = path.read_bytes().splitlines()
        rows = [json.loads(line) for line in raw_lines]
        previous = hashlib.sha256(b'sema.journal-chain/v1').digest()
        for raw, row in zip(raw_lines, rows):
            suffix = re.search(rb',"prev":"([0-9a-f]{64})","hash":"([0-9a-f]{64})"}$', raw)
            need(suffix is not None, 'journal lacks mandatory integrity suffix')
            need(suffix[1].decode() == previous.hex(), 'broken journal predecessor')
            current = hashlib.sha256(previous + raw[:suffix.start()]).digest()
            need(suffix[2].decode() == current.hex(), 'broken journal content hash')
            previous = current
            need(row.get('kind') != 'journal.gap', 'truncated journal cannot qualify')
        terminal = [row for row in rows if row.get('kind') == 'run.end']
        need(rows and len(terminal) == 1 and rows[-1] == terminal[0], 'missing unique last run.end')
        need([row['seq'] for row in rows] == list(range(1, len(rows) + 1)), 'nonsequential journal')
        completion = read_json(path.parent / 'completion.json')
        equal(completion['schema'], 'sema.run-completion/v1', 'completion schema')
        equal(completion['run_id'], path.parent.name, 'completion run identity')
        equal(completion['journal_level'], 'audit', 'durable journal level')
        equal(completion['journal']['events'], len(rows), 'completion event count')
        equal(completion['journal']['final_hash'], previous.hex(), 'completion chain anchor')
        need(completion['journal']['sha256'] == sha(path), 'terminal completion journal hash differs')
        need(completion['journal']['bytes'] == path.stat().st_size, 'terminal completion journal length differs')
        need(completion['manifest']['sha256'] == sha(path.parent / 'manifest.json'), 'terminal manifest hash differs')
        need(completion['outcome'] == terminal[0]['outcome'], 'completion outcome differs')
        outcomes.append(terminal[0]['outcome'])
        events.extend(rows)
    equal(sorted(outcomes), sorted(expected), 'terminal-outcomes')
    return events


def _host_observations(work, python):
    record = read_json(work / 'host/observations.json')
    values = dict(HOST_VALUES)
    errors = dict(HOST_ERRORS)
    if python:
        values['context'] = 'scope'
        values['context-exception'] = {'type': 'ValueError', 'message': 'host sentinel'}
        errors.update({'context use after close': 'closed', 'exceptional context did not close': 'closed'})
    expected_outcomes = ['error', 'ok', 'ok', 'session.unused', 'session.unused'] if python else ['error', 'ok', 'session.unused']
    need(set(record) == set(values) | set(errors) | {'terminal-outcomes', 'closed-journal-sha256'}, 'unknown/missing host observations')
    for key, value in values.items():
        equal(record[key], value, key)
    for key, fragment in errors.items():
        error = record[key]
        need(set(error) == {'type', 'message'} and error['type'] == ('RuntimeError' if python else 'Error') and
             type(error['message']) is str and bool(error['message']) and (fragment is None or fragment in error['message']),
             f'{key}: real SDK rejection missing')
    _journal(work / 'host/project', expected_outcomes)
    actual = {p.relative_to(work / 'host/project').as_posix(): sha(p) for p in (work / 'host/project').glob('.sema/runs/*/journal.jsonl')}
    equal(record['closed-journal-sha256'], actual, 'closed-journals')
    equal(record['terminal-outcomes'], sorted(expected_outcomes), 'closed-outcomes')
    return record


def _pilot_observations(work, *, recorded_work=None):
    frames = read_json(work / 'host/frames.json')
    config = read_json(work / 'host/config.json')
    equal(config, {'steps': 40, 'shift_step': 18, 'calibration_count': 8, 'dt': 0.02, 'forcing': 8.0, 'error_limit': 0.05, 'playback_hz': 4.0}, 'pilot-config')
    need(len(frames) == 41, 'pilot causal frame count')
    for step, frame in enumerate(frames):
        equal(frame['schema'], 'sema.adaptive-showcase/frame-v1', 'frame-schema')
        for actual in (frame['step'], frame['truth']['step'], frame['observation']['step']):
            equal(actual, step, 'frame-step')
        equal(frame['semantics']['causal_prefix_samples'], step + 1, 'causal-prefix')
        for section in ('truth', 'observation'):
            need(all(type(frame[section][axis]) in (int, float) and math.isfinite(frame[section][axis]) for axis in ('x', 'y', 'z')), 'nonfinite pilot position')
    final = frames[-1]
    detected, adapted, recovered = final['detector']['detected_step'], final['candidates']['adaptation_step'], final['horizon']['recovery_step']
    need(all(type(value) is int for value in (detected, adapted, recovered)) and 18 <= detected < adapted < recovered <= 40, 'pilot ordered recovery')
    equal(final['horizon']['restored'], True, 'restored horizon')
    _journal(work / 'project', ['error', 'ok'])
    closed = {p.relative_to(work / 'project').as_posix(): sha(p) for p in (work / 'project').glob('.sema/runs/*/journal.jsonl')}
    equal(read_json(work / 'host/closed-journals.json'), closed, 'pilot closed journals')
    recording = read_json(work / 'recording.json')
    rows = sorted(recording['rows'], key=lambda row: row['step'])
    need(len(rows) == len(frames), 'recording lacks all causal frames')
    for row, frame in zip(rows, frames):
        equal(row['step'], frame['step'], 'recording timeline')
        for model in ('static_model', 'adaptive_runtime'):
            samples = row[f'/metrics/residual/{model}:Scalars:scalars']
            need(type(samples) is list and len(samples) == 1 and math.isclose(samples[0], frame['residuals'][model], rel_tol=1e-5, abs_tol=1e-7), 'recorded residual differs from genuine frame')
        text = row['/status/current:TextDocument:text']
        need(type(text) is list and len(text) == 1 and type(text[0]) is str and
             'SEMA // EPISTEMIC FLIGHT LAB' in text[0] and
             f'step **{frame["step"]:02d}**' in text[0] and
             f'causal samples **{frame["semantics"]["causal_prefix_samples"]}**' in text[0],
             'recording status is not bound to the actual causal frame')
    viewer = read_json(work / 'viewer.json')
    need(viewer['http_status'] == 200 and viewer['page_errors'] == [] and max(viewer['channel_stddev']) > 2 and
         viewer['canvas']['width'] >= 640 and viewer['canvas']['height'] >= 400 and viewer['rerun_version'] == '0.34.1', 'viewer lifecycle evidence incomplete')
    from urllib.parse import urlsplit
    settings = read_json(work / 'settings.json')
    viewer_config = read_json(settings['viewer_config'])
    need(set(viewer_config) == {'grpc_port', 'web_port'}, 'unknown viewer configuration')
    need(type(viewer['data_transfers']) is list and viewer['data_transfers'], 'viewer did not retain actual Rerun transport observations')
    for transfer in viewer['data_transfers']:
        need(set(transfer) == {'url', 'status', 'mime_type', 'received_bytes'}, 'unknown viewer transport record')
        url = urlsplit(transfer['url'])
        need(url.hostname in {'127.0.0.1', 'localhost'} and url.port == viewer_config['grpc_port'], 'viewer connected to unowned data endpoint')
        need(type(transfer['received_bytes']) is int and transfer['received_bytes'] >= 0, 'viewer byte count invalid')
    need(any(transfer['status'] == 200 and transfer['received_bytes'] >= 4096 for transfer in viewer['data_transfers']),
         'viewer shell-only evidence cannot satisfy actual owned data transport')
    need((work / 'showcase.rrd').stat().st_size > 0 and (work / 'viewer.png').read_bytes().startswith(b'\x89PNG\r\n\x1a\n'), 'real RRD/PNG artifacts missing')
    browser = read_json(work / 'browser-command.json')
    need(set(browser) == {'argv', 'pid', 'returncode', 'log', 'ownership'} and type(browser['pid']) is int and browser['pid'] > 0 and
         browser['returncode'] in (0, -15) and browser['log'] == 'browser.log' and browser['ownership'] == 'inherited-parent-process-group',
         'owned browser did not complete a bounded joined shutdown')
    equal(browser['argv'], [settings['chromium'], '--headless=new', '--no-first-run', '--no-default-browser-check',
          '--disable-background-networking', '--enable-unsafe-swiftshader', '--remote-debugging-address=127.0.0.1',
          '--remote-debugging-port=0', '--user-data-dir=' + str((work if recorded_work is None else recorded_work) / 'home/browser-profile'), 'about:blank'],
          'actual owned browser argv')
    return {'frames': 41, 'detection_step': detected, 'adaptation_step': adapted, 'recovery_step': recovered,
            'recording_metric_rows': len(rows), 'viewer': viewer, 'browser_process': browser,
            'scope': 'causal host + decoded Rerun recording + rendered owned web viewer; not hardware/visual correctness approval'}


def _wav(path):
    with wave.open(str(path), 'rb') as audio:
        channels, width, rate, count = audio.getnchannels(), audio.getsampwidth(), audio.getframerate(), audio.getnframes()
        need(channels == 1 and width == 2 and rate == 16000 and 1600 <= count <= 16000 * 300, 'real speech WAV contract differs')
        raw = audio.readframes(count)
        need(len(raw) == count * 2, 'truncated real WAV frames')
    import array
    samples = array.array('h', raw)
    if __import__('sys').byteorder != 'little':
        samples.byteswap()
    energy = sum(sample * sample for sample in samples) / len(samples)
    need(energy > 1 and len(set(samples)) > 16 and max(samples) != min(samples), 'silent/trivial WAV signal')
    return {'channels': channels, 'sample_width': width, 'sample_rate': rate, 'frames': count,
            'rms': math.sqrt(energy), 'min': min(samples), 'max': max(samples), 'sha256': sha(path)}


def _real_observations(work):
    result = read_json(work / 'result.json')
    need(result['profile'] == 'real-sdk' and result['backend'] == 'real', 'fixture SDK result cannot qualify real invocation')
    need(set(result) == {'profile', 'backend', 'image_path', 'audio_path', 'caption', 'ocr', 'vqa', 'transcript',
         'stream_segments', 'stream_audio', 'native_transcript_segments', 'native_transcripts', 'multimodal_reply',
         'voice_reply', 'reply_path', 'reply_audio', 'audio'}, 'unknown/missing actual SDK result fields')
    for key in ('caption', 'ocr', 'vqa', 'transcript', 'multimodal_reply', 'voice_reply'):
        need(type(result[key]) is str and bool(result[key].strip()), f'real {key} invocation empty')
    need(result['stream_segments'] == 2 and len(result['stream_audio']) == 2, 'real speech segment count')
    need(type(result['native_transcripts']) is list and result['native_transcript_segments'] == len(result['native_transcripts']) > 0 and
         all(type(value) is str and value.strip() for value in result['native_transcripts']), 'native Whisper invocation incomplete')
    audio_paths = [result['audio_path'], result['reply_path']] + [item['path'].removeprefix('./') for item in result['stream_audio']]
    need(audio_paths == ['spoken.wav', 'reply.wav', 'seg_0.wav', 'seg_1.wav'], 'unexpected real SDK audio inventory')
    audio = {path: _wav(safe_file(work / 'project', path)) for path in audio_paths}
    for claimed, path in [(result['audio'], 'spoken.wav'), (result['reply_audio'], 'reply.wav')] + [(entry['audio'], entry['path'].removeprefix('./')) for entry in result['stream_audio']]:
        for field in ('channels', 'sample_width', 'sample_rate', 'frames'):
            equal(claimed[field], audio[path][field], 'WAV metadata/' + field)
    frame = read_json(work / 'frame.json')
    need(set(frame) == {'format', 'width', 'height', 'mode', 'pixel_sha256'}, 'unknown decoded image record')
    need(frame['width'] > 1 and frame['height'] > 1 and frame['format'] == 'PNG' and re.fullmatch('[0-9a-f]{64}', frame['pixel_sha256']), 'decoded real image frame missing')
    # Re-decode the retained image, independently of the producer's frame.json.
    # Pillow is a required tool dependency of the real-SDK validator as well as
    # its managed producer; no model/backend is invoked by this check.
    from PIL import Image
    equal(result['image_path'], 'text.png', 'published SDK image input')
    image_path = safe_file(work / 'project', 'text.png')
    with Image.open(image_path) as image:
        need(image.format == 'PNG', 'retained SDK input is not PNG')
        image.verify()
    with Image.open(image_path) as image:
        image.load()
        decoded = {'format': image.format, 'width': image.width, 'height': image.height,
                   'mode': image.mode, 'pixel_sha256': hashlib.sha256(image.convert('RGB').tobytes()).hexdigest()}
    equal(frame, decoded, 'independently decoded retained PNG')
    errors = read_json(work / 'input-rejections.json')
    expected = {kind + '/' + name for kind in ('missing-image', 'changed-image') for name in ('caption', 'vqa', 'ocr')} | {kind + '/transcribe' for kind in ('missing-audio', 'changed-audio')}
    expected |= {kind + '/composed-caption-provider' for kind in ('missing-image', 'changed-image')}
    expected |= {kind + '/stream-transcribe-provider' for kind in ('missing-audio', 'changed-audio')}
    need(set(errors) == expected and all(set(e) == {'type', 'message'} and type(e['message']) is str and e['message'] and e['type'] not in {'ImportError', 'ModuleNotFoundError'} for e in errors.values()), 'missing actual backend invalid-input rejection')
    for name, error in errors.items():
        if name.endswith('-provider'):
            need(error['type'] == 'RuntimeError' and not any(fragment in error['message'] for fragment in
                 ('no function', 'no module', 'ModelUnavailable', 'ModelConfigError', 'ModelLoadError', 'PolicyDenied')),
                 'published SDK provider-dispatch failure cannot stand in for invalid media rejection')
    text = read_json(work / 'text-embedding.json')
    need(set(text) == {'completion', 'first', 'second'}, 'unknown real text/embedding record')
    need(type(text['completion']) is str and text['completion'].strip(), 'real native text completion absent')
    vectors = [text['first'], text['second']]
    need(all(type(v) is list and len(v) == 384 and all(type(x) in (int, float) and math.isfinite(x) for x in v) for v in vectors), 'actual MiniLM embedding dimensions/finite content')
    need(len(vectors[0]) == len(vectors[1]) and vectors[0] != vectors[1], 'changed embedding input has no observed response')
    for vector in vectors:
        need(math.isclose(sum(x*x for x in vector), 1.0, rel_tol=1e-4, abs_tol=1e-4), 'real provider BERT embedding not L2-normalized')
    events = _journal(work / 'project', ['error', 'ok'])
    generation = [row for row in events if row.get('kind') == 'decision' and row.get('decision') == 'model.invoke']
    need(len(generation) == 3 and all(row.get('backend') == 'candle-quantized-llama' and row.get('verdict') == 'ok'
         and row.get('model_identity') != 'builtin-mock' for row in generation), 'three genuine native generation calls missing')
    providers = read_json(work / 'providers.json')
    need(set(providers) == {'python_models', 'native_models', 'composition_providers', 'resolved_revisions',
         'speaker_dataset', 'speaker_split', 'speaker_row'}, 'unknown provider identity record')
    native_models = tomllib.loads((work / 'project/sema.toml').read_text())['models']
    equal(providers['native_models'], native_models, 'actual native model selection')
    equal(providers['python_models'], {'caption': 'Salesforce/blip-image-captioning-base', 'vqa': 'Salesforce/blip-vqa-base',
          'stt': 'openai/whisper-tiny', 'tts': 'microsoft/speecht5_tts', 'vocoder': 'microsoft/speecht5_hifigan',
          'embed': 'sentence-transformers/all-MiniLM-L6-v2'}, 'actual Python adapters')
    equal(providers['composition_providers'], {'caption': 'sema_lang_sdk.vision.caption', 'transcribe': 'sema_lang_sdk.stt.transcribe',
          'embed': 'software_lane_real_backend.embed'}, 'supported real provider identities')
    repos = set(providers['python_models'].values())
    need(set(providers['resolved_revisions']) == repos and all(type(rev) is str and re.fullmatch('[0-9a-f]{40}', rev)
         for rev in providers['resolved_revisions'].values()), 'selected HF snapshot revisions missing')
    need(providers['speaker_dataset'] == 'Matthijs/cmu-arctic-xvectors' and providers['speaker_split'] == 'validation' and
         providers['speaker_row'] == 7306, 'genuine speaker dataset identity missing')
    return {'media': audio, 'decoded_image': frame, 'input_rejections': errors, 'embedding_dimensions': len(vectors[0]),
            'model_outputs': result, 'text_embedding': text, 'providers': providers, 'native_generation': generation,
            'scope': 'native GGUF generation + genuine Python media/embedding providers through published SDK seams; not native Candle media qualification; semantic/OCR/STT accuracy uncalibrated'}


def _book(value):
    need(type(value) is dict and set(value) == {'title', 'audience', 'chapters', 'bibliography'}, 'Book structural fields differ')
    need(type(value['title']) is str and value['title'] and value['audience'] in {'general', 'technical', 'legal', 'scientific'}, 'Book identity invalid')
    need(type(value['chapters']) is list and len(value['chapters']) >= 1 and type(value['bibliography']) is list, 'Book collections invalid')
    def citation(c):
        need(type(c) is dict and set(c) == {'title', 'authors', 'year', 'uri'}, 'citation fields differ')
        need(type(c['year']) is int and 1400 <= c['year'] <= 2200 and type(c['authors']) is list and c['authors'] and
             all(type(x) is str and x for x in c['authors']) and all(type(c[k]) is str and c[k] for k in ('title', 'uri')), 'citation provenance invalid')
    for c in value['bibliography']:
        citation(c)
    for chapter in value['chapters']:
        need(type(chapter) is dict and set(chapter) == {'title', 'body', 'claims'} and
             all(type(chapter[k]) is str and chapter[k] for k in ('title', 'body')) and type(chapter['claims']) is list, 'chapter structure invalid')
        for claim in chapter['claims']:
            need(type(claim) is dict and set(claim) == {'id', 'text', 'citation', 'status'} and
                 all(type(claim[k]) is str and claim[k] for k in ('id', 'text')) and claim['status'] in {'asserted', 'supported', 'contradicted', 'removed'}, 'claim structure invalid')
            citation(claim['citation'])
    return value


def _claims(book):
    return [claim for chapter in book['chapters'] for claim in chapter['claims']]


def _owns(claim, paper):
    return any(claim['id'] == other['id'] and claim['citation']['uri'] == other['citation']['uri'] for other in paper['claims'])


def _library_observations(work):
    accepted = read_json(work / 'accepted.json')
    equal(accepted['error'], None, 'accepted model error')
    envelope = accepted['result']
    result = envelope['result']
    equal(result['profile'], 'model', 'library-profile')
    original = _book(read_json(work / 'accepted/library/books/runtime-systems.json'))
    paper = read_json(work / 'accepted/library/papers/new-scheduler-design.json')
    integrated, redacted = _book(result['integrated']), _book(result['redacted'])
    for book in (integrated, redacted):
        equal(book['title'], original['title'], 'book title')
        equal(book['audience'], original['audience'], 'book audience')
    need(len(integrated['chapters']) >= len(original['chapters']), 'integration dropped chapters')
    equal([c['title'] for c in integrated['chapters'][:len(original['chapters'])]], [c['title'] for c in original['chapters']], 'integrated chapter order')
    for claim in _claims(original):
        need(_claims(integrated).count(claim) >= _claims(original).count(claim), 'integration dropped exact independently sourced claim')
    for claim in paper['claims']:
        need(claim in _claims(integrated) and claim['citation'] in integrated['bibliography'] and
             any(claim['text'] in chapter['body'] for chapter in integrated['chapters']), 'incoming claim/provenance/body missing')
    need(all(c in integrated['bibliography'] for c in original['bibliography']), 'integration lost bibliography')
    need(not any(_owns(claim, paper) for claim in _claims(redacted)), 'redaction retained paper-owned claim')
    survivors = []
    for chapter in integrated['chapters']:
        remaining = [c for c in chapter['claims'] if not _owns(c, paper)]
        affected = len(remaining) != len(chapter['claims'])
        if not affected or remaining:
            survivors.append((chapter, remaining, affected))
    if survivors:
        need(len(redacted['chapters']) == len(survivors), 'redaction chapter count/order')
        for final, (old, remaining, affected) in zip(redacted['chapters'], survivors):
            equal(final['title'], old['title'], 'surviving chapter title')
            equal(final['claims'], remaining, 'surviving exact claim order')
            if not affected:
                equal(final, old, 'unaffected chapter preservation')
    else:
        need(len(redacted['chapters']) == 1 and redacted['chapters'][0]['title'] == integrated['chapters'][0]['title'] and redacted['chapters'][0]['claims'] == [], 'all-owned redaction shape')
    paper_sources = {c['citation']['uri'] for c in paper['claims']}
    used = {c['citation']['uri'] for c in _claims(redacted)}
    for c in integrated['bibliography']:
        if c['uri'] not in paper_sources or c['uri'] in used:
            need(c in redacted['bibliography'], 'redaction lost independent bibliography')
    need(all(c in integrated['bibliography'] and (c['uri'] not in paper_sources or c['uri'] in used) for c in redacted['bibliography']), 'redaction retained unsupported/owned-only citation')
    # Persisted output is compared as full typed content, not a boolean receipt.
    draft_files = sorted((work / 'accepted/out/library').glob('*.json'))
    need(len(draft_files) == 2, 'unexpected draft artifact inventory')
    written = [read_json(path) for path in draft_files]
    need(integrated in written and redacted in written, 'persisted complete draft differs')
    events = _journal(work / 'accepted', ['ok'])
    turns = [row for row in events if row.get('kind') == 'decision' and row.get('decision') in {'complete.generate', 'complete.verifier'}]
    # Native journal decision payload fields are canonical strings, not JSON
    # numeric fields. Decode their types independently; never accept bool/int
    # aliases or the explicit 'unavailable' failure sentinel.
    expected_order = ['complete.verifier', 'complete.verifier', 'complete.generate', 'complete.verifier', 'complete.verifier'] * 2
    equal([turn['decision'] for turn in turns], expected_order, 'bounded edit turn order/count')
    typed_turns = []
    for turn in turns:
        need(turn['outcome'] == 'returned' and turn['error_kind'] == '' and turn['model_calls'] == '1', 'actual bounded protocol did not return successfully')
        counts = {}
        for key in ('prompt_tokens', 'completion_tokens', 'max_tokens'):
            need(type(turn[key]) is str and re.fullmatch(r'0|[1-9][0-9]*', turn[key]), 'noncanonical bounded token count')
            counts[key] = int(turn[key])
        need(counts['prompt_tokens'] > 0 and 0 < counts['completion_tokens'] <= counts['max_tokens'], 'complete response exceeded actual cap')
        need(all(type(turn[name]) is str and re.fullmatch('[0-9a-f]{64}', turn[name]) for name in ('request_sha256', 'response_sha256')), 'bounded request/response binding missing')
        need(type(turn['tokenizer_identity']) is str and turn['tokenizer_identity'] and
             not any(token in turn['tokenizer_identity'].lower() for token in ('deterministic', 'estimate', 'mock')),
             'genuine canonical tokenizer identity missing')
        need(type(turn['backend_identity']) is str and turn['backend_identity'] and
             not any(token in turn['backend_identity'].lower() for token in ('deterministic', 'mock')),
             'genuine bounded backend identity missing')
        if turn['decision'] == 'complete.verifier':
            need(counts['max_tokens'] == 16 and turn['delegated'] == 'true' and turn['verdict'] == 'true', 'bounded verifier cap/delegation/verdict differs')
            score = json.loads(turn['score'])
            need(type(score) in (int, float) and math.isfinite(score) and 0 <= score <= 1, 'verifier score invalid')
            declared = json.loads(turn['model_identity'])
            need(type(declared['request_tokens']) is int and declared['request_tokens'] in (512, 768) and
                 type(declared['max_tokens']) is int and declared['max_tokens'] == 16,
                 'bounded verifier source envelope threshold drifted')
            need(counts['prompt_tokens'] <= declared['request_tokens'], 'actual verifier request exceeded declared envelope')
        else:
            need(counts['max_tokens'] == 512, 'complete editor source ceiling drifted')
        typed_turns.append({'decision': turn['decision'], **counts, 'request_sha256': turn['request_sha256'],
                            'response_sha256': turn['response_sha256'], 'tokenizer_identity': turn['tokenizer_identity'],
                            'backend_identity': turn['backend_identity']})
    for start in (0, 5):
        need(sum(t['prompt_tokens'] + t['completion_tokens'] for t in typed_turns[start:start + 5]) <= 4096,
             'complete edit exceeded unchanged aggregate token budget')
    meter = envelope['meter']
    equal(meter, {'total_calls': 10, 'prompt_tokens': sum(t['prompt_tokens'] for t in typed_turns),
                  'completion_tokens': sum(t['completion_tokens'] for t in typed_turns),
                  'total_tokens': sum(t['prompt_tokens'] + t['completion_tokens'] for t in typed_turns)},
          'meter reconciled with independently decoded native turns')
    refusal = read_json(work / 'refused.json')
    equal(refusal['error'], None, 'resource receipt caught rejection')
    receipt = refusal['result']
    expected = {'integration': 'ResourceAdmissionRejected', 'redaction': 'ResourceAdmissionRejected',
                'integration_operation': 'operator+', 'redaction_operation': 'operator-', 'input_preserved': True,
                'codepoints': 16384, 'model_calls': 0, 'tokens': 0}
    equal(receipt, expected, 'actual operator admission receipt')
    rejected_events = _journal(work / 'refused', ['ok'])
    need(not list((work / 'refused/out').rglob('*.json')), 'refused edit wrote draft')
    # A row carrying fn is declared authority, not a performed operation.
    forbidden = [row for row in rejected_events if (row.get('kind') == 'effect' and 'fn' not in row and
                 (row.get('path') in {'model.invoke', 'model.load'} or row.get('op') in {'model.invoke', 'model.load'})) or
                 (row.get('kind') == 'decision' and row.get('decision') in {'complete.generate', 'complete.verifier'}) or
                 row.get('kind') in {'template', 'context.transition'}]
    need(not forbidden, 'refused actual operator entered model/provider/weights work')
    return {'integrated': integrated, 'redacted': redacted, 'meter': meter, 'bounded_turns': turns, 'refusal': receipt,
            'scope': 'actual complete generation, metered verification, hard provenance/redaction contracts; semantic calibration UNESTABLISHED',
            'soft_monitor_embeddings': 'explicit builtin-hash-embed diagnostics, not real embeddings or calibration',
            'semantic_calibration_established': False}


def _inventory(work, lane):
    allowed = {'commands.json', 'settings.json', 'consumer.stdout', 'consumer.stderr', 'home', 'tmp'}
    if lane != 'node-host-sdk':
        allowed |= {'installed.json', 'python-runtime.json'}
    allowed |= {
        'python-host-sdk': {'host'},
        'node-host-sdk': {'host'},
        'pilot-showcase': {'project', 'host', 'showcase.rrd', 'recording.json', 'viewer.png', 'viewer.json', 'browser.log', 'browser-command.json'},
        'real-sdk': {'project', 'sdk-package.stdout', 'sdk-package.stderr', 'result.json', 'text-embedding.json',
                     'frame.json', 'providers.json', 'input-rejections.json'},
        'library-model': {'accepted', 'refused', 'accepted.json', 'refused.json'},
    }[lane]
    # Owned disposable caches are deliberately outside the evidence inventory;
    # relocating only bound artifacts need not preserve these directories.
    need({path.name for path in work.iterdir()} - {'home', 'tmp'} == allowed - {'home', 'tmp'},
         'unknown/missing top-level evidence artifact')
    records = []
    for path in sorted(work.rglob('*')):
        relative = path.relative_to(work).as_posix()
        # Chromium uses profile lock symlinks inside its owned disposable home;
        # those runtime caches are never admitted as evidence artifacts.
        if relative.split('/')[0] in {'home', 'tmp'}:
            continue
        need(not path.is_symlink(), f'symlink in owned evidence: {path}')
        if path.is_file():
            records.append({'path': relative, 'bytes': path.stat().st_size, 'sha256': sha(path)})
    return records


def _observations(lane, work, *, recorded_work=None):
    if lane in {'python-host-sdk', 'node-host-sdk'}:
        return _host_observations(work, lane == 'python-host-sdk')
    if lane == 'pilot-showcase':
        return _pilot_observations(work, recorded_work=recorded_work)
    if lane == 'real-sdk':
        return _real_observations(work)
    return _library_observations(work)


def _installed(lane, root, work, settings):
    if lane == 'node-host-sdk':
        need(Path(settings['addon']).suffix == '.node', 'genuinely built N-API addon required')
        return
    import zipfile
    runtime = read_json(work / 'python-runtime.json')
    need(runtime['implementation'] == 'CPython' and runtime['version'] == '3.12.12' and
         runtime['executable_sha256'] == sha(settings['python']), 'managed interpreter identity differs')
    names = {'sema-lang-native'}
    if lane == 'pilot-showcase':
        names |= {'rerun-sdk', 'datafusion', 'playwright', 'Pillow'}
    if lane == 'real-sdk':
        names |= {'sema-lang-sdk', 'transformers', 'torch', 'datasets', 'soundfile', 'easyocr', 'torchvision', 'sacremoses', 'Pillow'}
    need(set(runtime['packages']) == names, 'installed dependency identity inventory differs')
    for metadata in runtime['packages'].values():
        need(set(metadata) == {'version', 'metadata_sha256'} and type(metadata['version']) is str and metadata['version'] and
             re.fullmatch('[0-9a-f]{64}', metadata['metadata_sha256']), 'installed dependency identity missing')
    if lane in {'pilot-showcase', 'real-sdk'}:
        lock_path = root / ('pilot/showcase/uv.lock' if lane == 'pilot-showcase' else 'sdk/python/uv.lock')
        locked = {}
        for package in tomllib.loads(lock_path.read_text())['package']:
            locked.setdefault(package['name'].lower().replace('_', '-'), set()).add(package.get('version'))
        for name, package in runtime['packages'].items():
            canonical = name.lower().replace('_', '-')
            if canonical in locked:
                need(package['version'] in locked[canonical], f'installed {name} differs from admitted lock')
    record = read_json(work / 'installed.json')
    packages = [(record, 'native_wheel', True)] if lane != 'real-sdk' else [
        (record['native'], 'native_wheel', True), (record['sdk'], 'sdk_wheel', False)]
    for installed, key, native in packages:
        need(installed['wheel_sha256'] == sha(settings[key]), 'installed package not bound to supplied wheel')
        payloads = {}
        with zipfile.ZipFile(settings[key]) as archive:
            from email.parser import BytesParser
            metadata_names = [name for name in archive.namelist() if name.endswith('.dist-info/METADATA')]
            need(len(metadata_names) == 1, 'wheel metadata inventory differs')
            metadata = BytesParser().parsebytes(archive.read(metadata_names[0]))
            need(installed['distribution'] == metadata['Name'] and installed['version'] == metadata['Version'],
                 'installed artifact metadata identity differs')
            for name in archive.namelist():
                if not name.endswith('/') and '.dist-info/' not in name:
                    payloads[name] = hashlib.sha256(archive.read(name)).hexdigest()
        need(set(installed['files']) == set(payloads), 'installed wheel payload inventory differs')
        for name, digest in payloads.items():
            item = installed['files'][name]
            need(set(item) == {'path', 'sha256'} and item['sha256'] == digest and sha(item['path']) == digest,
                 'loaded installed payload differs from actual built wheel')
            if not native and name.startswith('sema_lang_sdk/') and name.endswith('.py'):
                need(sha(root / 'sdk/python' / name) == digest, 'installed SDK Python source differs from qualified source')
        compiled = sorted(name for name in payloads if name.endswith(('.so', '.pyd', '.dylib')))
        equal(installed['compiled'], compiled, 'compiled payload inventory')
        need(bool(compiled) or not native, 'wheel does not carry a native extension')


def _expected_commands(lane, root, work, binary, settings):
    if lane == 'node-host-sdk':
        return [('consumer', [settings['node'], root / 'crates/sema-node/tests/host-lifecycle.cjs', settings['addon'], work / 'host'], work)]
    mode = {'python-host-sdk': 'host', 'pilot-showcase': 'pilot', 'real-sdk': 'real-sdk', 'library-model': 'library-model'}[lane]
    result = [('sdk-package', [binary, 'add', root / 'sdk/sema'], work / 'project')] if lane == 'real-sdk' else []
    result.append(('consumer', [settings['python'], '-I', '-B', root / WORKER, mode, '--root', root, '--work', work,
                               '--settings', work / 'settings.json'], work))
    return result


def produce(lane, root: Path, work: Path, binary: Path, settings: dict) -> dict:
    _settings(lane, settings)
    root, work, binary = root.resolve(), work.resolve(), binary.resolve()
    need(work.is_dir() and not any(work.iterdir()), 'lane work must be a fresh owned empty directory')
    inputs = input_files(lane, root, settings)
    before = {item['path']: sha(item['path']) for item in inputs}
    save(work / 'settings.json', settings)
    commands = []
    env = _env(work, settings)
    timeout = _timeout(settings)
    if lane == 'node-host-sdk':
        _run(work, 'consumer', [settings['node'], root / 'crates/sema-node/tests/host-lifecycle.cjs', settings['addon'], work / 'host'], work, env, timeout, commands)
    else:
        if lane == 'pilot-showcase':
            project = _stage(root, work, lane, work / 'project')
            config = (project / 'sema.toml').read_text()
            need('journal' not in tomllib.loads(config), 'pilot journal config needs reconciliation')
            (project / 'sema.toml').write_text(config + '\n[journal]\nlevel="audit"\n')
        elif lane == 'real-sdk':
            project = _stage(root, work, lane, work / 'project')
            models = _model_config(project, settings)
            _run(work, 'sdk-package', [binary, 'add', root / 'sdk/sema'], project, env, timeout, commands)
            for relative in ('src/ai.sema', 'sema-pkg.toml'):
                need(sha(project / '.sema/packages/sema_sdk' / relative) == sha(root / 'sdk/sema' / relative), 'installed canonical Sema SDK bytes differ')
            shutil.copyfile(root / 'scripts/software_lane_sdk_text.sema', project / 'src/lane_evidence.sema')
            shutil.copyfile(root / 'scripts/software_lane_real_providers.sema', project / 'src/lane_real_providers.sema')
            shutil.copyfile(root / 'scripts/software_lane_real_backend.py', project / 'software_lane_real_backend.py')
        elif lane == 'library-model':
            for name in ('accepted', 'refused'):
                project = _stage(root, work, lane, work / name)
                _model_config(project, settings)
                for key, relative in [('library_book', 'library/books/runtime-systems.json'), ('library_paper', 'library/papers/new-scheduler-design.json')]:
                    shutil.copyfile(settings[key], project / relative)
                _bind_library_models(root, project, settings)
                shutil.copyfile(root / 'scripts/software_lane_library_meter.sema', project / 'src/lane_evidence.sema')
        mode = {'python-host-sdk': 'host', 'pilot-showcase': 'pilot', 'real-sdk': 'real-sdk', 'library-model': 'library-model'}[lane]
        _run(work, 'consumer', [settings['python'], '-I', '-B', root / WORKER, mode, '--root', root, '--work', work,
                              '--settings', work / 'settings.json'], work, env, timeout, commands)
    need(before == {item['path']: sha(item['path']) for item in inputs}, 'required input/model/package bytes changed during execution')
    _installed(lane, root, work, settings)
    proof = {'schema': SCHEMA, 'lane': lane, 'commands': commands, 'artifacts': _inventory(work, lane),
             'observations': _observations(lane, work), 'operational_approval': False}
    return proof


def validate(lane, root: Path, work: Path, binary: Path, settings: dict, proof: dict, *, recorded_work: Path | None = None) -> dict:
    """Read relocated artifacts without rewriting original argv/cwd records.

    recorded_work is the producer's original absolute working directory. It is
    used only to reconstruct expected command strings, never to read artifacts.
    """
    _settings(lane, settings)
    root, work, binary = root.resolve(), work.resolve(), binary.resolve()
    command_work = work if recorded_work is None else Path(recorded_work)
    need(command_work.is_absolute(), 'recorded_work must be the original absolute producer work path')
    need(set(proof) == {'schema', 'lane', 'commands', 'artifacts', 'observations', 'operational_approval'}, 'unknown/missing SDK proof fields')
    equal(proof['schema'], SCHEMA, 'SDK proof schema')
    equal(proof['lane'], lane, 'SDK proof lane')
    equal(proof['operational_approval'], False, 'operational approval')
    equal(read_json(work / 'settings.json'), settings, 'bound settings')
    equal(proof['artifacts'], _inventory(work, lane), 'exact owned artifact inventory')
    commands = read_json(work / 'commands.json')
    equal(proof['commands'], commands, 'actual command history')
    expected = _expected_commands(lane, root, command_work, binary, settings)
    equal([c['id'] for c in commands], [c[0] for c in expected], 'required command inventory')
    for command, (label, argv, cwd) in zip(commands, expected):
        equal(command, {'id': label, 'argv': [str(value) for value in argv], 'cwd': str(cwd),
                        'returncode': 0, 'stdout': label + '.stdout', 'stderr': label + '.stderr',
                        'failure': None, 'owned_group_reaped': True}, 'source-bound command')
        safe_file(work, command['stdout'])
        safe_file(work, command['stderr'])
    _installed(lane, root, work, settings)
    actual = _observations(lane, work, recorded_work=command_work)
    equal(proof['observations'], actual, 'independently decoded SDK observations')
    return actual


def _bind_library_models(root, project, settings):
    identity = read_json(settings['model_identity'])
    need(set(identity) == {'name', 'sha256', 'semantic_calibration_established'} and
         type(identity['name']) is str and re.fullmatch(r'[A-Za-z0-9_./-]+', identity['name']) and
         re.fullmatch('[0-9a-f]{64}', identity['sha256']) and identity['semantic_calibration_established'] is False,
         'honest local model identity with unestablished calibration required')
    config = tomllib.loads((project / 'sema.toml').read_text())['models']
    if 'bundle' in config:
        manifest = read_json(project / config['bundle'])
        generators = [a for a in manifest['artifacts'] if a.get('config_key') == 'generate']
        need(len(generators) == 1 and generators[0]['sha256'] == identity['sha256'], 'library generator identity does not match actual configured bundle')
        need(identity['name'] == generators[0]['id'], 'declared name differs from actual bundle generator artifact id')
    else:
        need(sha(project / config['generate']) == identity['sha256'], 'library generator artifact differs')
        need(identity['name'] == 'gguf-' + identity['sha256'][:16], 'legacy model identity must be content-addressed, not an unsupported verifier name')
    # Preserve actual source-declared caps/roles. Only explicit model identity fields
    # change in the isolated configured consumer; no policy/threshold relaxation.
    source = (project / 'src/models.sema').read_text()
    for name in ('library_editor', 'claim_judge', 'coherence_judge'):
        pattern = rf'(pub model {name} = model\(\s*)"[^"]+"(,\s*rev=)"[^"]+"'
        source, count = re.subn(pattern, lambda match: match[1] + json.dumps(identity['name']) + match[2] + json.dumps('sha256:' + identity['sha256']), source)
        need(count == 1, f'model declaration missing: {name}')
    source = re.sub(r'calibration="[^"]+"', 'calibration="unestablished-contract-only"', source)
    # Do not carry the example's placeholder quantization label onto arbitrary
    # supplied native weights. Actual GGUF identity remains content-addressed.
    source = re.sub(r'(?m)^[ \t]*quant="[^"]+",\n', '', source)
    (project / 'src/models.sema').write_text(source)
    shutil.copyfile(root / 'scripts/software_lane_library_verifier.sema', project / 'src/lane_verifier.sema')
