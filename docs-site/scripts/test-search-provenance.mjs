import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtemp, mkdir, readFile, writeFile, rm } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { parse } from 'parse5';
import { hidden } from './search-index.mjs';
import { publicModuleId, validPublicModuleId, captureBundle, provenancePlugin, generatedAssetRules, browserAssetProvenance } from './search-provenance.mjs';
import MiniSearch from 'minisearch';
import { INDEX_OPTIONS } from '../src/search/contract.mjs';

const sha256 = (value) => createHash('sha256').update(value).digest('hex');
const chunk = (code, modules = { '/checkout/docs/src/pages/playground.astro?astro&type=script&index=0&lang.ts': {} }) => ({ type: 'chunk', code, fileName: '_astro/playground.js', modules });

test('trailing root separator never exposes checkout paths; external absolute IDs fail', () => {
  assert.equal(publicModuleId('/checkout/docs/src/search/search.worker.ts', '/checkout/docs/'), 'src/search/search.worker.ts');
  assert.equal(publicModuleId('/private/tooling/node_modules/minisearch/dist/es/index.js', '/checkout/docs/'), 'node_modules/minisearch/dist/es/index.js');
  assert.equal(publicModuleId('\0virtual:astro:adapter-config/client', '/checkout/docs/'), 'virtual:astro:adapter-config/client');
  for (const value of ['/outside/source.js', 'file:///home/user/source.js', 'C:/Users/private/source.js', '../source.js']) {
    assert.equal(validPublicModuleId(value), false);
    assert.throws(() => publicModuleId(value, '/checkout/docs/'), /Unrepresentable/);
  }
});

test('post-write provenance follows actual transformed chunk bytes, not the early digest', () => {
  const records = new Map();
  const plugin = provenancePlugin(() => '/checkout/docs/', records);
  const output = { '_astro/playground.js': chunk('const preload = "pending";') };
  const context = { environment: { config: { consumer: 'client', build: { ssr: true } } } };
  plugin.generateBundle.handler.call(context, {}, output);
  output['_astro/playground.js'].code = 'const preload = ["./github-dark.js"];';
  assert.throws(() => browserAssetProvenance(Buffer.from(output['_astro/playground.js'].code), '_astro/playground.js', records, []), /Unexplained/);
  plugin.writeBundle.handler.call(context, {}, output);
  const mapped = browserAssetProvenance(Buffer.from(output['_astro/playground.js'].code), '_astro/playground.js', records, []);
  assert.equal(mapped.provenance.phase, 'write-bundle-final');
  assert.deepEqual(mapped.modules, ['src/pages/playground.astro?astro&type=script&index=0&lang.ts']);
  assert.equal(mapped.sha256, sha256(output['_astro/playground.js'].code));
  assert.throws(() => browserAssetProvenance(Buffer.from('const preload = "pending";'), '_astro/playground.js', records, []), /Unexplained/);
  assert.throws(() => browserAssetProvenance(Buffer.from(output['_astro/playground.js'].code), '_astro/unrelated.js', records, []), /Unexplained/);
});

test('empty module inventories and unknown emitted assets are rejected', () => {
  assert.throws(() => captureBundle({ chunk: chunk('void 0;', {}) }, '/checkout/docs', new Map(), 'write-bundle-final'), /No source modules/);
  const content = Buffer.from('void 0;');
  const legacy = new Map([[sha256(content), { kind: 'bundle-chunk', file: '_astro/unknown.js', modules: [] }]]);
  assert.throws(() => browserAssetProvenance(content, '_astro/unknown.js', legacy, []), /Unexplained/);
});

test('generated assets require exact bytes and locked primary source members', async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), 'sema-search-provenance-'));
  try {
    await mkdir(path.join(root, 'scripts'));
    await mkdir(path.join(root, 'node_modules/fixture'), { recursive: true });
    const source = 'export const generated = "console.log(1)";';
    const content = Buffer.from('console.log(1)');
    const rule = { kind: 'generated-js', sha256: sha256(content), bytes: content.length, recipe: 'literal emission fixture', modules: ['node_modules/fixture/source.js'], sources: [{ path: 'node_modules/fixture/source.js', sha256: sha256(source), packageKey: 'node_modules/fixture', version: '1.0.0', integrity: 'sha512-fixture' }] };
    await writeFile(path.join(root, 'node_modules/fixture/source.js'), source);
    await writeFile(path.join(root, 'package-lock.json'), JSON.stringify({ packages: { 'node_modules/fixture': { version: '1.0.0', integrity: 'sha512-fixture' } } }));
    await writeFile(path.join(root, 'scripts/search-generated-assets.json'), JSON.stringify({ schema: 'sema.generated-browser-assets/v1', assets: [rule] }));
    const rules = await generatedAssetRules(root);
    assert.equal(browserAssetProvenance(content, '_astro/generated.js', new Map(), rules).provenance.kind, 'generated-js');
    assert.throws(() => browserAssetProvenance(Buffer.from('console.log(2)'), '_astro/generated.js', new Map(), rules), /Unexplained/);
    await writeFile(path.join(root, 'node_modules/fixture/source.js'), source + '\nchanged');
    await assert.rejects(generatedAssetRules(root), /primary source changed/);
    await writeFile(path.join(root, 'node_modules/fixture/source.js'), source);
    await writeFile(path.join(root, 'package-lock.json'), JSON.stringify({ packages: { 'node_modules/fixture': { version: '2.0.0', integrity: 'sha512-other' } } }));
    await assert.rejects(generatedAssetRules(root), /package identity changed/);
  } finally { await rm(root, { recursive: true, force: true }); }
});

test('inactive Starlight documentation tabs are searchable, true hidden content is not', () => {
  const tree = parse('<starlight-tabs><div role="tablist">Navigation labels</div><div role="tabpanel">Claude</div><div role="tabpanel" hidden>AGENTS.md .agents/skills</div><div hidden>Private draft</div><div role="tabpanel" aria-hidden="true">Excluded</div></starlight-tabs><div role="tabpanel" hidden>Not a Starlight tab</div>');
  const collect = (node) => hidden(node) ? '' : node.nodeName === '#text' ? node.value : (node.childNodes ?? []).map(collect).join(' ');
  const content = collect(tree);
  assert.match(content, /AGENTS\.md \.agents\/skills/);
  assert.match(content, /Claude/);
  assert.doesNotMatch(content, /Navigation labels|Private draft|Excluded|Not a Starlight tab/);
});

test('actual built index retrieves instructions from the inactive Codex documentation tab', async () => {
  const payload = JSON.parse(await readFile(new URL('../dist/search/index.json', import.meta.url), 'utf8'));
  const index = MiniSearch.loadJS(payload.index, INDEX_OPTIONS);
  const results = index.search('AGENTS.md');
  assert.ok(results.some((result) => result.url.startsWith('/install-skill/') && result.text.includes('AGENTS.md')), 'The real install-skill Codex instructions must be retrievable');
  assert.ok(index.search('agents skills').some((result) => result.url.startsWith('/install-skill/') && result.text.includes('.agents/skills')), 'The inactive tab skill path must not disappear');
});
