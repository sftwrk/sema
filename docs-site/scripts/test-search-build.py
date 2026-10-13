#!/usr/bin/env python3
"""Exercise the actual static validator against a built site and mutated private copies."""
import argparse
import copy
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

parser = argparse.ArgumentParser()
parser.add_argument('--dist', type=Path, default=Path(__file__).resolve().parent.parent / 'dist')
parser.add_argument('--evidence', type=Path, required=True)
args = parser.parse_args()
validator = Path(__file__).with_name('validate-site.py')
results = []

with tempfile.TemporaryDirectory(prefix='sema-search-negative-') as temporary:
    work = Path(temporary)
    site = work / 'dist'
    shutil.copytree(args.dist, site)
    manifest_file = site / 'search/manifest.json'
    original = json.loads(manifest_file.read_bytes())
    bundle_index = next(i for i, asset in enumerate(original['assets']) if asset['provenance']['kind'] == 'bundle-chunk')
    generated_index = next(i for i, asset in enumerate(original['assets']) if asset['provenance']['kind'] == 'generated-js')

    def check(name, expected_error=None):
        evidence = work / (name + '.json')
        process = subprocess.run([sys.executable, str(validator), '--dist', str(site), '--evidence', str(evidence)], capture_output=True, text=True)
        report = json.loads(evidence.read_bytes())
        if expected_error is None:
            assert process.returncode == 0 and report['status'] == 'PASS', process.stdout + process.stderr
        else:
            assert process.returncode != 0 and report['status'] == 'FAIL', f'{name}: malformed provenance was accepted'
            assert any(expected_error in message for message in report['errors']), report['errors']
        results.append({'case': name, 'expected': 'PASS' if expected_error is None else 'FAIL', 'exit_code': process.returncode, 'errors': report['errors']})

    check('actual-current-build')
    cases = [
        ('empty-modules', bundle_index, 'modules', [], 'Missing or nonportable browser module provenance'),
        ('absolute-checkout-path', bundle_index, 'modules', ['/Users/build/private/src/Search.astro'], 'Missing or nonportable browser module provenance'),
        ('absolute-windows-path', bundle_index, 'modules', ['C:/Users/build/private/src/Search.astro'], 'Missing or nonportable browser module provenance'),
        ('absent-provenance', bundle_index, 'provenance', None, 'Missing browser asset provenance kind'),
        ('invented-provenance-kind', bundle_index, 'provenance', {'kind': 'trust-filename'}, 'Unknown browser asset provenance kind'),
        ('generated-module-guess', generated_index, 'modules', ['node_modules/minisearch/dist/es/index.js'], 'Generated browser asset lacks its exact authenticated recipe'),
        ('generated-source-omission', generated_index, 'provenance', {'kind': 'generated-js', 'recipe': original['assets'][generated_index]['provenance']['recipe'], 'sources': []}, 'Generated browser asset lacks its exact authenticated recipe'),
    ]
    for name, index, key, value, error in cases:
        changed = copy.deepcopy(original)
        changed['assets'][index][key] = value
        manifest_file.write_text(json.dumps(changed))
        check(name, error)
    changed = copy.deepcopy(original)
    changed['assets'].append(copy.deepcopy(changed['assets'][bundle_index]))
    manifest_file.write_text(json.dumps(changed))
    check('duplicate-asset-record', 'Duplicate public JavaScript asset provenance')

    changed = copy.deepcopy(original)
    generated_file = site / changed['assets'][generated_index]['file']
    original_bytes = generated_file.read_bytes()
    generated_file.write_bytes(original_bytes + b'\nconsole.log("unreviewed mutation");\n')
    changed['assets'][generated_index]['sha256'] = hashlib.sha256(generated_file.read_bytes()).hexdigest()
    manifest_file.write_text(json.dumps(changed))
    check('generated-output-forgery-with-updated-hash', 'Generated browser asset lacks its exact authenticated recipe')
    generated_file.write_bytes(original_bytes)

    manifest_file.write_text(json.dumps(original))
    (site / '_astro/unexplained.js').write_text('console.log("unmapped");\n')
    check('unexplained-public-javascript', 'Unmapped or changed browser asset')

args.evidence.parent.mkdir(parents=True, exist_ok=True)
args.evidence.write_text(json.dumps({'schema': 'sema.search-provenance-negative-evidence/v1', 'status': 'PASS', 'cases': results}, indent=2) + '\n')
print(json.dumps({'status': 'PASS', 'cases': len(results)}))
