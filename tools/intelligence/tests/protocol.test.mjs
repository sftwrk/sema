import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { access, mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { promisify } from 'node:util';
import test from 'node:test';

import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';

import { analyze, SemanticGraph } from '../graph.mjs';
import { queryTool } from '../cli.mjs';

const toolRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const binary = process.env.SEMA_BIN ?? resolve(toolRoot, '../../target/debug/sema');
const execFileAsync = promisify(execFile);
const helperSource = 'pub def increment(value: int) -> int !{}:\n    return value + 1\n';
const mainSource = 'from helper import increment\n\ndef main() -> int !{}:\n    return increment(2)\n';

async function fixture(t) {
  const root = await mkdtemp(join(tmpdir(), 'sema-intelligence-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  await mkdir(join(root, 'src'));
  await writeFile(join(root, 'sema.toml'), '[package]\nname = "intelligence_fixture"\nedition = "2026"\n');
  await writeFile(join(root, 'src/main.sema'), mainSource);
  await writeFile(join(root, 'src/helper.sema'), helperSource);
  return root;
}

async function graphFor(root) {
  const result = await analyze(root, '.', binary);
  return new SemanticGraph(result.root, result.graph);
}

function symbolNamed(index, name, module) {
  const result = index.graph.symbols.filter(symbol => symbol.name === name && (!module || index.modules.get(symbol.module)?.name === module));
  assert.equal(result.length, 1, `expected unambiguous ${module ?? ''}::${name}`);
  return result[0];
}

test('real compiler relationships feed CodeGraph context, impact and fresh deletion queries', async t => {
  const root = await fixture(t);
  let index = await graphFor(root);
  try {
    assert.equal(index.graph.complete, true, JSON.stringify(index.graph.diagnostics));
    const increment = symbolNamed(index, 'increment', 'helper');
    const main = symbolNamed(index, 'main', 'main');
    const context = index.context(increment.id);
    assert.ok(context.incoming.some(edge => edge.kind === 'calls' && edge.symbol.id === main.id));
    assert.ok(index.impact(increment.id).affected.some(item => item.symbol.id === main.id));
    const refs = index.references(increment.id).locations.items;
    assert.ok(refs.some(item => item.uri.endsWith('/main.sema') && item.kinds.includes('calls')));
    assert.equal(index.search('increment').matches.find(item => item.id === increment.id)?.uri, increment.uri);
    assert.equal(index.impact(increment.id, 0).affected.length, 0);
    assert.equal(index.impact(increment.id, 0).truncated, true);
    assert.throws(() => index.impact(increment.id, 11), /depth/);
  } finally { index.close(); }

  await writeFile(join(root, 'src/helper.sema'), 'pub def replacement(value: int) -> int !{}:\n    return value - 1\n');
  index = await graphFor(root);
  try {
    assert.equal(index.graph.symbols.some(symbol => symbol.name === 'increment' && index.modules.get(symbol.module)?.name === 'helper'), false);
    assert.ok(index.graph.unresolved.some(item => item.name.includes('increment')) || index.graph.diagnostics.some(item => item.message.includes('increment')));
  } finally { index.close(); }
  await rm(join(root, 'src/helper.sema'));
  index = await graphFor(root);
  try {
    assert.equal(index.graph.modules.some(module => module.name === 'helper'), false);
    assert.ok(index.graph.unresolved.some(item => item.name.includes('helper')) || index.graph.diagnostics.some(item => item.message.includes('helper')));
  } finally { index.close(); }
});

test('analysis never executes source and classifies missing declared resources', async t => {
  const root = await fixture(t);
  await writeFile(join(root, 'src/unsafe.sema'), 'fs.write("executed.txt", "not permitted during indexing")\n\nconfig Inputs:\n    source json "missing-input.json"\n    value: int = 0\n');
  const result = await queryTool(root, 'sema_analyze', {}, binary);
  await assert.rejects(access(join(root, 'executed.txt')), { code: 'ENOENT' });
  await assert.rejects(access(join(root, '.sema/runs')), { code: 'ENOENT' });
  assert.ok(result.resources.items.some(resource => resource.path?.includes('missing-input.json') && resource.status === 'missing' && resource.required));
  await assert.rejects(queryTool(root, 'sema_analyze', { project: '..' }, binary), { name: 'RangeError' });
  await assert.rejects(queryTool(root, 'sema_analyze', { typo: true }, binary), error => error.issues?.some(issue => issue.code === 'unrecognized_keys') === true);
});

test('real MCP stdio exposes current symbols, usages, effects, packages and missing resources', async t => {
  const root = await fixture(t);
  await writeFile(join(root, 'src/helper.sema'), `${helperSource}\nfrom std.collections import dedup_ints\n`);
  const transport = new StdioClientTransport({
    command: process.execPath,
    args: [join(toolRoot, 'cli.mjs'), 'mcp', '--root', root],
    env: { PATH: process.env.PATH ?? '', HOME: process.env.HOME ?? tmpdir(), SEMA_BIN: binary },
    stderr: 'pipe',
  });
  const client = new Client({ name: 'sema-intelligence-consumer', version: '1.0.0' });
  t.after(() => client.close());
  await client.connect(transport);
  const call = async (name, args = {}) => {
    const response = await client.callTool({ name, arguments: args });
    assert.notEqual(response.isError, true, JSON.stringify(response));
    return response.structuredContent;
  };
  const analyzed = await call('sema_analyze');
  assert.ok(analyzed.modules.items.some(module => module.name === 'helper'));
  const matches = await call('sema_symbols', { query: 'increment' });
  const selected = matches.matches.find(item => item.uri.endsWith('/helper.sema'));
  assert.ok(selected);
  const context = await call('sema_context', { symbol: selected.id });
  assert.ok(context.incoming.some(edge => edge.kind === 'calls' && edge.symbol.name === 'main'));
  assert.equal(context.symbol.effectStatus, 'known');
  const impact = await call('sema_impact', { symbol: selected.id });
  assert.ok(impact.affected.some(item => item.symbol.name === 'main'));
  const references = await call('sema_references', { symbol: selected.id });
  assert.ok(references.locations.items.some(item => item.uri.endsWith('/main.sema')));
  const packages = await call('sema_packages');
  assert.ok(packages.modules.items.some(module => module.sourceKind === 'stdlib'));
  const resources = await call('sema_resources');
  assert.deepEqual(resources.resources.items.filter(item => item.required && item.status === 'missing'), []);
  const invalid = await client.callTool({ name: 'sema_context', arguments: { symbol: selected.id, limit: 0 } });
  assert.equal(invalid.isError, true);
  const escaped = await client.callTool({ name: 'sema_analyze', arguments: { project: '..' } });
  assert.equal(escaped.isError, true);

  await writeFile(join(root, 'src/main.sema'), 'def main() -> int !{}:\n    return 2\n');
  const refreshed = await call('sema_context', { symbol: 'helper::increment' });
  assert.equal(refreshed.incoming.some(edge => edge.kind === 'calls' && edge.symbol.name === 'main'), false);
});

test('nested qualified names and enum kind filters use the real compiler identities', async t => {
  const root = await fixture(t);
  await writeFile(join(root, 'src/nesting.sema'), 'enum Mode:\n    idle\n    active\n\ndef outer() -> int !{}:\n    def inner(value: int) -> int !{}:\n        return value + 1\n    return inner(1)\n');
  const index = await graphFor(root);
  try {
    const inner = index.context('nesting::outer.inner').symbol;
    assert.equal(inner.name, 'inner');
    assert.equal(index.details(inner.container).name, 'outer');
    const idle = index.context('nesting::Mode.idle').symbol;
    assert.equal(idle.kind, 22);
    assert.ok(index.search('kind:enum_member idle').matches.some(symbol => symbol.id === idle.id));
    assert.equal(index.search('kind:variable idle').matches.some(symbol => symbol.id === idle.id), false);
  } finally { index.close(); }
});

test('lint enforcement and safe fixes share the compiler and never execute during analysis', async t => {
  const root = await fixture(t);
  await writeFile(join(root, 'sema.toml'), '[lint]\nselect = ["FMT001"]\nenforce = true\n');
  const source = 'from helper import increment\n\ndef main() -> int !{}:\n    ensure result == 3\n    return increment(2)   \n';
  await writeFile(join(root, 'src/main.sema'), source);
  const before = await queryTool(root, 'sema_lint', {}, binary);
  assert.equal(before.valid, false);
  assert.ok(before.diagnostics.some(diagnostic => diagnostic.code === 'FMT001'));
  assert.equal(await readFile(join(root, 'src/main.sema'), 'utf8'), source);
  await assert.rejects(queryTool(root, 'sema_lint', { fix: true }, binary), error => error.issues?.some(issue => issue.code === 'unrecognized_keys') === true);
  const ignored = await queryTool(root, 'sema_lint', { ignore: ['FMT001'] }, binary);
  assert.equal(ignored.valid, true);
  assert.equal(ignored.diagnostics.some(diagnostic => diagnostic.code === 'FMT001'), false);
  const registry = await queryTool(root, 'sema_rules', {}, binary);
  const format = registry.rules.find(rule => rule.code === before.diagnostics.find(diagnostic => diagnostic.code === 'FMT001').code);
  assert.equal(format.fixable, true);
  assert.equal(format.phase, 'static');
  const { stdout } = await execFileAsync(binary, ['lint', root, '--fix', '--json']);
  const fixed = JSON.parse(stdout);
  assert.equal(fixed.valid, true);
  assert.ok(fixed.fixedFiles.some(path => path.endsWith('/src/main.sema')));
  assert.equal(await readFile(join(root, 'src/main.sema'), 'utf8'), source.replace('increment(2)   ', 'increment(2)'));
  await assert.rejects(access(join(root, '.sema/runs')), { code: 'ENOENT' });
  await execFileAsync(binary, ['run', root], { env: { ...process.env, SEMA_STRICT: '1' } });
});

test('source discovery reads unparsed installed APIs but rejects uncatalogued files', async t => {
  const root = await fixture(t);
  const packageDir = join(root, '.sema/packages/pkg/src');
  await mkdir(packageDir, { recursive: true });
  const availablePath = join(packageDir, 'unreachable.sema');
  await writeFile(availablePath, 'deliberately invalid SEMA\nsecond π line\nthird source line\n');
  const discovered = await queryTool(root, 'sema_packages', {}, binary);
  const available = discovered.modules.items.find(module => module.name === 'pkg.unreachable');
  assert.equal(available?.indexed, false);
  const first = await queryTool(root, 'sema_source', { uri: available.uri, startLine: 1, lineCount: 1 }, binary);
  assert.equal(first.text, 'second π line');
  assert.equal(first.nextLine, 2);
  assert.equal(first.hasMore, true);
  await writeFile(availablePath, 'still invalid SEMA\nchanged λ line\nthird source line\n');
  const updated = await queryTool(root, 'sema_source', { uri: available.uri, startLine: 1, lineCount: 1 }, binary);
  assert.equal(updated.text, 'changed λ line');
  assert.notEqual(updated.sourceSha256, first.sourceSha256);
  const unlisted = join(root, 'private.sema');
  await writeFile(unlisted, 'pub def uncatalogued() -> int !{}:\n    return 17\n');
  await assert.rejects(queryTool(root, 'sema_source', { uri: pathToFileURL(unlisted).href }, binary));
  await assert.rejects(access(join(root, '.sema/runs')), { code: 'ENOENT' });
});
