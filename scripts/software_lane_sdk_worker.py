#!/usr/bin/env python3
"""Installed consumers for software_lane_sdk; no builds or downloads.

The parent owns this entire process group. All model paths are explicit, offline
and hash-bound by the parent. This worker never declares operational approval.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib
import importlib.metadata
import importlib.util
import json
import math
import os
from pathlib import Path
import socket
import sys
import zipfile
import platform
import tomllib


def require(value, message):
    if not value:
        raise RuntimeError(message)


def digest(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def save(path, value):
    Path(path).write_text(json.dumps(value, sort_keys=True, allow_nan=False) + '\n')


def load_module(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def bind_wheel(wheel, distribution, native=False):
    """Compare actual installed package payload bytes to the supplied built wheel."""
    dist = importlib.metadata.distribution(distribution)
    require(dist.metadata['Name'] == distribution, 'installed distribution identity differs')
    files = {}
    compiled = []
    with zipfile.ZipFile(wheel) as archive:
        names = archive.namelist()
        require(len(names) == len(set(names)), 'duplicate wheel member')
        from email.parser import BytesParser
        metadata_names = [name for name in names if name.endswith('.dist-info/METADATA')]
        require(len(metadata_names) == 1, 'wheel must have one actual distribution metadata record')
        metadata = BytesParser().parsebytes(archive.read(metadata_names[0]))
        require(metadata['Name'] == distribution and metadata['Version'] == dist.version, 'installed/wheel name or version mismatch')
        for name in names:
            parts = Path(name).parts
            require(not Path(name).is_absolute() and '..' not in parts, 'unsafe wheel member')
            if name.endswith('/') or '.dist-info/' in name:
                continue
            require('.data/' not in name, 'relocated wheel payload requires explicit supported mapping')
            path = Path(dist.locate_file(name)).resolve(strict=True)
            sha = digest(path)
            require(sha == hashlib.sha256(archive.read(name)).hexdigest(), f'installed wheel drift: {name}')
            files[name] = {'path': str(path), 'sha256': sha}
            if name.endswith(('.so', '.pyd', '.dylib')):
                compiled.append(name)
    require(files and (compiled or not native), 'actual compiled extension is absent')
    return {'distribution': distribution, 'version': dist.version, 'wheel_sha256': digest(wheel),
            'files': files, 'compiled': sorted(compiled)}


def native_binding(settings):
    binding = bind_wheel(settings['native_wheel'], 'sema-lang-native', native=True)
    module = importlib.import_module('sema_lang_native')
    require(callable(module.SemaProject), 'installed native SemaProject missing')
    loaded = {str(Path(getattr(m, '__file__', '')).resolve()) for name, m in list(sys.modules.items())
              if name.startswith('sema_lang_native') and getattr(m, '__file__', None)}
    require(any(binding['files'][name]['path'] in loaded for name in binding['compiled']),
            'wheel-bound compiled extension was not actually imported')
    return module, binding


def host(root, work, settings):
    module, binding = native_binding(settings)
    sys.path.insert(0, str(root / 'packaging/pypi'))
    validator = load_module('sema_package_validator', root / 'packaging/pypi/validate_packages.py')
    validator.validate_wheel_contents(Path(settings['native_wheel']), 'sema-lang-native')
    validator.smoke_native_lifecycle(module, evidence_dir=work / 'host')
    save(work / 'installed.json', binding)


def pilot(root, work, settings):
    _, binding = native_binding(settings)  # Fail before SemaShowcase's developer auto-build fallback.
    save(work / 'installed.json', binding)
    require(importlib.metadata.version('rerun-sdk') == '0.34.1', 'Rerun must match showcase lock (0.34.1)')
    sys.path.insert(0, str(root / 'pilot/showcase'))
    validator = load_module('sema_pilot_validator', root / 'pilot/showcase/validate_host.py')
    sys.argv = [str(root / 'pilot/showcase/validate_host.py'), '--pilot-root', str(work / 'project'),
                '--showcase-module', str(root / 'pilot/showcase/sema_runtime.py'), '--evidence', str(work / 'host')]
    validator.main()
    frames = json.loads((work / 'host/frames.json').read_text())
    from visualization import RerunShowcase
    recording = work / 'showcase.rrd'
    viewer = None
    try:
        viewer = RerunShowcase(playback_hz=4.0, viewer='none', output=recording, open_browser=False)
        for frame in frames:
            viewer.log_frame(frame)
        viewer.flush()
    finally:
        if viewer is not None:
            viewer.close()
    decode_recording(work)
    # The web viewer is exercised separately from the persisted-recording decoder.
    # Both consume the exact retained frames returned by genuine initialize/advance.
    viewer_config = json.loads(Path(settings['viewer_config']).read_text())
    require(set(viewer_config) == {'grpc_port', 'web_port'}, 'unknown viewer configuration')
    ports = [viewer_config['grpc_port'], viewer_config['web_port']]
    require(len(set(ports)) == 2 and all(type(p) is int and 1024 <= p <= 65535 and p != 8790 for p in ports),
            'explicit distinct unprivileged owned viewer ports required; 8790 forbidden')
    for port in ports:
        with socket.socket() as probe:
            probe.bind(('127.0.0.1', port))  # Never adopt/kill a preexisting listener.
    from playwright.sync_api import sync_playwright
    browser = None
    viewer = None
    chrome = None
    chrome_log = None
    chrome_argv = None
    try:
        viewer = RerunShowcase(playback_hz=4.0, viewer='web', open_browser=False,
                              grpc_port=ports[0], web_port=ports[1])
        for frame in frames:
            viewer.log_frame(frame)
        viewer.flush()
        with sync_playwright() as playwright:
            try:
                import subprocess
                import time
                profile = work / 'home/browser-profile'
                profile.mkdir(exist_ok=False)
                chrome_argv = [settings['chromium'], '--headless=new', '--no-first-run', '--no-default-browser-check',
                               '--disable-background-networking', '--enable-unsafe-swiftshader',
                               '--remote-debugging-address=127.0.0.1', '--remote-debugging-port=0',
                               '--user-data-dir=' + str(profile), 'about:blank']
                chrome_log = (work / 'browser.log').open('xb')
                # Do not use Playwright's detached browser launcher: the real
                # browser must remain inside the parent's owned process group.
                chrome = subprocess.Popen(chrome_argv, stdin=subprocess.DEVNULL, stdout=chrome_log, stderr=chrome_log)
                endpoint_file = profile / 'DevToolsActivePort'
                deadline = time.monotonic() + 60
                while not endpoint_file.is_file():
                    require(chrome.poll() is None, 'owned Chromium exited before readiness')
                    require(time.monotonic() < deadline, 'owned Chromium readiness timeout')
                    time.sleep(0.05)
                debug_port = int(endpoint_file.read_text().splitlines()[0])
                require(0 < debug_port < 65536 and debug_port != 8790, 'invalid owned browser CDP endpoint')
                browser = playwright.chromium.connect_over_cdp(f'http://127.0.0.1:{debug_port}', timeout=60000)
                page = browser.new_page(viewport={'width': 1280, 'height': 800})
                errors = []
                page.on('pageerror', lambda error: errors.append(str(error)))
                from urllib.parse import urlsplit
                connection = page.context.new_cdp_session(page)
                connection.send('Network.enable')
                transfers = {}
                def received(event):
                    payload = event['response']
                    url = urlsplit(payload['url'])
                    if url.hostname in {'127.0.0.1', 'localhost'} and url.port == ports[0]:
                        transfers[event['requestId']] = {'url': payload['url'], 'status': payload['status'],
                            'mime_type': payload['mimeType'], 'received_bytes': 0}
                def data(event):
                    if event['requestId'] in transfers:
                        transfers[event['requestId']]['received_bytes'] += event['dataLength']
                connection.on('Network.responseReceived', received)
                connection.on('Network.dataReceived', data)
                response = page.goto(viewer.web_url, wait_until='domcontentloaded', timeout=60000)
                require(response is not None and response.status == 200, 'owned viewer did not serve HTTP 200')
                canvas = page.locator('canvas').first
                canvas.wait_for(state='visible', timeout=60000)
                # Persistent gRPC streams must not be awaited as network-idle.
                # CDP records actual data received from this worker's owned
                # Rerun data port, not just a successfully loaded viewer shell.
                for _ in range(600):
                    page.wait_for_timeout(100)
                    if any(item['status'] == 200 and item['received_bytes'] >= 4096 for item in transfers.values()):
                        break
                require(any(item['status'] == 200 and item['received_bytes'] >= 4096 for item in transfers.values()),
                        'viewer did not receive actual owned Rerun stream bytes')
                page.wait_for_timeout(1000)
                dimensions = canvas.evaluate('(c) => ({width:c.width,height:c.height})')
                require(dimensions['width'] >= 640 and dimensions['height'] >= 400, 'viewer canvas too small')
                require(not errors, f'viewer JavaScript exception: {errors}')
                canvas.screenshot(path=str(work / 'viewer.png'))
                from PIL import Image, ImageStat
                with Image.open(work / 'viewer.png') as image:
                    image.load()
                    rgb = image.convert('RGB')
                    extrema = ImageStat.Stat(rgb).stddev
                    require(max(extrema) > 2.0, 'viewer canvas blank/uniform')
                save(work / 'viewer.json', {'url': viewer.web_url, 'http_status': response.status,
                     'canvas': dimensions, 'channel_stddev': extrema, 'page_errors': errors,
                     'rerun_version': importlib.metadata.version('rerun-sdk'),
                     'playwright_version': importlib.metadata.version('playwright'),
                     'chromium_version': browser.version,
                     'data_transfers': sorted(transfers.values(), key=lambda item: item['url']),
                     'scope': 'owned web viewer loads and renders; no human visual or hardware approval'})
            finally:
                if browser is not None:
                    browser.close()
    finally:
        try:
            if viewer is not None:
                viewer.close()
        finally:
            try:
                if chrome is not None:
                    try:
                        if chrome.poll() is None:
                            chrome.terminate()
                        try:
                            chrome.wait(timeout=10)
                        except subprocess.TimeoutExpired:
                            chrome.kill()
                            chrome.wait()
                    finally:
                        save(work / 'browser-command.json', {'argv': chrome_argv, 'pid': chrome.pid,
                             'returncode': chrome.returncode, 'log': 'browser.log', 'ownership': 'inherited-parent-process-group'})
            finally:
                if chrome_log is not None:
                    chrome_log.close()
    # Embedded Rerun servers are bounded by this worker's owned process lifetime.


def decode_recording(work):
    import rerun as rr
    require(importlib.metadata.version('rerun-sdk') == '0.34.1', 'unexpected Rerun decoding API')
    # 0.34 removed rerun.recording/load_recording. Use the actual supported catalog API.
    from rerun.server import Server
    columns = ['/metrics/residual/static_model:Scalars:scalars',
               '/metrics/residual/adaptive_runtime:Scalars:scalars',
               '/status/current:TextDocument:text']
    with Server(datasets={'evidence': [str(work / 'showcase.rrd')]}) as server:
        dataset = server.client().get_dataset('evidence')
        names = dataset.schema().column_names()
        require(all(name in names for name in columns), 'recording missing actual metric/status components')
        table = dataset.reader(index='step').select('step', *columns).to_arrow_table()
        rows = table.to_pylist()
    save(work / 'recording.json', {'columns': columns, 'rows': rows, 'decoder': 'rerun-sdk/0.34.1 catalog'})


def caught(label, operation):
    try:
        operation()
    except Exception as error:
        # Import/setup errors are not missing/corrupted-input evidence.
        require(not isinstance(error, (ImportError, ModuleNotFoundError)), f'{label}: backend prerequisite absent')
        return {'type': type(error).__name__, 'message': str(error)}
    raise RuntimeError(f'{label}: invalid input unexpectedly accepted')


def real_sdk(root, work, settings):
    native, binding = native_binding(settings)
    sdk = bind_wheel(settings['sdk_wheel'], 'sema-lang-sdk')
    save(work / 'installed.json', {'native': binding, 'sdk': sdk})
    from sema_lang_sdk import vision, stt, tts
    native_models = tomllib.loads((work / 'project/sema.toml').read_text())['models']
    embedding = load_module('software_lane_real_backend', work / 'project/software_lane_real_backend.py')
    python_models = {'caption': vision._CAPTION_MODEL, 'vqa': vision._VQA_MODEL,
                     'stt': stt._STT_MODEL, 'tts': tts._TTS_MODEL, 'vocoder': tts._VOCODER,
                     'embed': embedding.EMBED_MODEL}
    revisions = {}
    for repo in set(python_models.values()):
        cache = Path(settings['hf_home']) / 'hub' / ('models--' + repo.replace('/', '--'))
        revision = (cache / 'refs/main').read_text().strip()
        require(len(revision) == 40 and all(c in '0123456789abcdef' for c in revision), 'HF snapshot revision not pinned')
        require((cache / 'snapshots' / revision).is_dir(), 'selected real HF snapshot missing')
        revisions[repo] = revision
    save(work / 'providers.json', {'python_models': python_models, 'native_models': native_models,
         'resolved_revisions': revisions, 'speaker_dataset': 'Matthijs/cmu-arctic-xvectors',
         'composition_providers': {'caption': 'sema_lang_sdk.vision.caption', 'transcribe': 'sema_lang_sdk.stt.transcribe',
                                   'embed': 'software_lane_real_backend.embed'},
         'speaker_split': 'validation', 'speaker_row': 7306})
    project = work / 'project'
    session = native.SemaProject(str(project))
    try:
        value = json.loads(session.call_json('real_media', 'null', 'lane_evidence'))
        text = json.loads(session.call_json('text_embedding', 'null', 'lane_evidence'))
    finally:
        session.close()
    session.close()
    save(work / 'result.json', value)
    save(work / 'text-embedding.json', text)
    # Exercise the actual installed Python adapters, not the fixture bridge.
    from sema_lang_sdk import vision, ocr, stt
    from PIL import Image
    image = project / 'text.png'
    with Image.open(image) as opened:
        opened.load()
        require(opened.width > 1 and opened.height > 1, 'degenerate source image')
        frame = {'format': opened.format, 'width': opened.width, 'height': opened.height,
                 'mode': opened.mode, 'pixel_sha256': hashlib.sha256(opened.convert('RGB').tobytes()).hexdigest()}
    save(work / 'frame.json', frame)
    corrupt_image = project / 'corrupt-image.png'
    corrupt_audio = project / 'corrupt-audio.wav'
    corrupt_image.write_bytes(b'not an image\x00')
    corrupt_audio.write_bytes(b'not a wave\x00')
    errors = {}
    for kind, path in [('missing-image', project / 'absent-image.png'), ('changed-image', corrupt_image)]:
        for capability, operation in [('caption', lambda p=path: vision.caption(str(p))),
                                      ('vqa', lambda p=path: vision.vqa(str(p), 'what color is the box?')),
                                      ('ocr', lambda p=path: ocr.read(str(p)))]:
            errors[kind + '/' + capability] = caught(kind + '/' + capability, operation)
    for kind, path in [('missing-audio', project / 'absent-audio.wav'), ('changed-audio', corrupt_audio)]:
        errors[kind + '/transcribe'] = caught(kind, lambda p=path: stt.transcribe(str(p)))
    failing = native.SemaProject(str(project))
    try:
        for kind, filename, capability in [
            ('image', 'absent-image.png', 'missing-image/composed-caption-provider'),
            ('image', 'corrupt-image.png', 'changed-image/composed-caption-provider'),
            ('audio', 'absent-audio.wav', 'missing-audio/stream-transcribe-provider'),
            ('audio', 'corrupt-audio.wav', 'changed-audio/stream-transcribe-provider'),
        ]:
            packet = json.dumps({'kind': kind, 'path': filename})
            errors[capability] = caught(capability, lambda p=packet: failing.call_json('composed_media', p, 'lane_evidence'))
    finally:
        failing.close()
    failing.close()
    save(work / 'input-rejections.json', errors)


def library(root, work, settings):
    native, binding = native_binding(settings)
    save(work / 'installed.json', binding)
    # Fresh sessions for accepted and refused inputs keep operation/journal counts separable.
    for case in ('accepted', 'refused'):
        project = work / case
        session = native.SemaProject(str(project))
        result = None
        error = None
        try:
            if case == 'accepted':
                result = json.loads(session.call_json('metered_library', 'null', 'lane_evidence'))
            else:
                result = json.loads(session.call_json('resource_receipt', '{}', 'lane_evidence'))
        except RuntimeError as failure:
            error = {'type': type(failure).__name__, 'message': str(failure)}
        finally:
            session.close()
        session.close()
        save(work / (case + '.json'), {'result': result, 'error': error})
        require(error is None, f'genuine bounded library {case} incomplete: {error}')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('mode', choices=('host', 'pilot', 'real-sdk', 'library-model'))
    parser.add_argument('--root', type=Path, required=True)
    parser.add_argument('--work', type=Path, required=True)
    parser.add_argument('--settings', type=Path, required=True)
    args = parser.parse_args()
    settings = json.loads(args.settings.read_text())
    require(sys.version_info[:3] == (3, 12, 12), 'managed CPython 3.12.12 is required')
    packages = {}
    names = ['sema-lang-native']
    if args.mode == 'pilot':
        names += ['rerun-sdk', 'datafusion', 'playwright', 'Pillow']
    if args.mode == 'real-sdk':
        names += ['sema-lang-sdk', 'transformers', 'torch', 'datasets', 'soundfile', 'easyocr', 'torchvision', 'sacremoses', 'Pillow']
    for name in names:
        dist = importlib.metadata.distribution(name)
        metadata = dist.read_text('METADATA')
        require(metadata is not None, f'{name}: installed metadata absent')
        packages[name] = {'version': dist.version, 'metadata_sha256': hashlib.sha256(metadata.encode()).hexdigest()}
    save(args.work / 'python-runtime.json', {'implementation': platform.python_implementation(),
         'version': platform.python_version(), 'machine': platform.machine(), 'platform': sys.platform,
         'executable': sys.executable, 'executable_sha256': digest(sys.executable), 'packages': packages})
    {'host': host, 'pilot': pilot, 'real-sdk': real_sdk, 'library-model': library}[args.mode](args.root, args.work, settings)


if __name__ == '__main__':
    main()
