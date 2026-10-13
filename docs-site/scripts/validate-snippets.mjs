#!/usr/bin/env node
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import http from 'node:http';
import { createHash } from 'node:crypto';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { spawn, spawnSync } from 'node:child_process';
import { verifiedCompiler, fileDigest } from './compiler-identity.mjs';
import { exerciseServer } from './validate-snippet-server.mjs';
import { requireCorpusEvidence } from './corpus-evidence.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const cli = verifiedCompiler(root);
const fixturePath = path.join(root, 'docs-site/snippets/fixtures.json');
const fencePath = path.join(root, 'docs-site/snippets/fences.json');
const fixtures = JSON.parse(fs.readFileSync(fixturePath, 'utf8')).fixtures;
const manifest = JSON.parse(fs.readFileSync(fencePath, 'utf8'));
const evidencePath = process.argv[2];
if (!evidencePath) throw new Error('Usage: node docs-site/scripts/validate-snippets.mjs <retained-evidence.json>');
const evidence = { schema: 'sema.docs-snippets-evidence/v1', status: 'FAIL', scope: 'Authored snippets and selected documented contexts; not global example or external qualification.', fixtures: [], corpus: [], playground: null };
const corpusContexts = new Map();
const ids = new Set();
for (const fixture of fixtures) {
  if (ids.has(fixture.id)) throw new Error(`Duplicate fixture: ${fixture.id}`);
  ids.add(fixture.id);
}
const paths = [];
function discover(directory) {
  for (const entry of fs.readdirSync(path.join(root, directory), { withFileTypes: true })) {
    const relative = `${directory}/${entry.name}`;
    if (entry.isDirectory()) {
      if (!/\/reference\/(?:language-spec|stdlib-api|native-api|examples-api)$/.test(relative)) discover(relative);
    } else if (/\.mdx?$/.test(relative) && !/\/reference\/(?:grammar|citations)\.md$/.test(relative)) paths.push(relative);
  }
}
discover('docs-site/src/content/docs');
paths.push('docs/LANGUAGE.md', 'docs/SYNTAX.md');
let fenceCount = 0;
for (const relative of paths.sort()) {
  const lines = fs.readFileSync(path.join(root, relative), 'utf8').split('\n');
  let marker = null;
  let body = [];
  let count = 0;
  for (let line = 0; line < lines.length; line++) {
    const opening = lines[line].match(/^\s*(`{3,}|~{3,})(.*)$/);
    if (!marker && opening) { marker = opening[1]; body = []; continue; }
    if (marker && opening && opening[1][0] === marker[0] && opening[1].length >= marker.length && !opening[2].trim()) {
      count++;
      fenceCount++;
      const candidates = manifest.fences.filter(row => row.path === relative && row.fence === count);
      if (candidates.length !== 1) throw new Error(`Unclassified or duplicate fence: ${relative}#${count}`);
      const row = candidates[0];
      const digest = createHash('sha256').update(body.join('\n') + '\n').digest('hex');
      if (row.body_sha256 !== digest) throw new Error(`Stale fence classification: ${relative}#${count}`);
      if (!['complete-executable', 'named-real-context-fragment', 'exact-rejection', 'non-runnable'].includes(row.classification)) throw new Error(`Invalid fence classification: ${relative}#${count}`);
      if (row.source_context) {
        const context = row.context;
        if (!context?.path || path.isAbsolute(context.path) || context.path.split('/').includes('..')) throw new Error(`Invalid named context: ${relative}#${count}`);
        const source = path.join(root, context.path);
        if (fileDigest(source) !== context.sha256) throw new Error(`Stale real source context: ${context.path}`);
        const excerpt = fs.readFileSync(source, 'utf8').split('\n').slice(context.start_line - 1, context.end_line);
        const published = body.filter(line => line.trim()).map(line => line.trimStart());
        if (JSON.stringify(excerpt.filter(line => line.trim()).map(line => line.trimStart())) !== JSON.stringify(published)) throw new Error(`Published fragment differs from its exact named source: ${relative}#${count}`);
        if (row.corpus_id) corpusContexts.set(row.corpus_id, row.corpus_profile);
        else if (!row.fixture_ids?.length) throw new Error(`Named source has no executable consumer fixture: ${relative}#${count}`);
      }
      if (row.classification !== 'non-runnable') {
        if ((!row.fixture_ids?.length && !row.corpus_id) || row.fixture_ids?.some(id => !ids.has(id))) throw new Error(`Missing actual fixture context: ${relative}#${count}`);
        for (const id of row.fixture_ids ?? []) {
          const fixture = fixtures.find(candidate => candidate.id === id);
          const binding = fixture.source_rows?.find(source => source.path === relative && source.fence === count);
          if (!binding || binding.body_sha256 !== digest) throw new Error(`Fixture ${id} is stale against published fence ${relative}#${count}; recompose the actual context, not just its classification`);
          for (const [file, content] of Object.entries(fixture.files ?? {})) {
            const actual = createHash('sha256').update(content).digest('hex');
            if (fixture.file_sha256?.[file] !== actual) throw new Error(`Fixture source identity changed without recomposition: ${id}/${file}`);
          }
        }
      } else if (!row.reason) throw new Error(`Missing explicit non-runnable reason: ${relative}#${count}`);
      marker = null;
    } else if (marker) body.push(lines[line]);
  }
  if (marker) throw new Error(`Unclosed fence: ${relative}`);
}
if (fenceCount !== manifest.fences.length) throw new Error('Stale fence rows remain after source removal');

const work = fs.mkdtempSync(path.join(os.tmpdir(), 'sema-docs-gate-'));
fs.chmodSync(work, 0o700);
evidence.work = work;
const environment = { PATH: process.env.PATH ?? '/usr/bin:/bin', HOME: work, TMPDIR: work, LANG: 'C.UTF-8', NO_COLOR: '1', SEMA_STRICT: '1' };
async function invoke(args, project, env, timeout = 20_000) {
  if (!Number.isInteger(timeout) || timeout < 1 || timeout > 300_000) throw new Error('Fixture timeout must be bounded at 1..300000 milliseconds');
  return await new Promise((resolve, reject) => {
    const child = spawn(cli, args, { cwd: project, env, detached: true, stdio: ['ignore', 'pipe', 'pipe'] });
    child.stdout.setEncoding('utf8');
    child.stderr.setEncoding('utf8');
    let stdout = '';
    let stderr = '';
    let failure;
    const killOwned = (error) => {
      failure ??= error;
      if (child.pid) {
        try { process.kill(-child.pid, 'SIGKILL'); } catch (cause) { if (cause.code !== 'ESRCH') failure = cause; }
      }
    };
    const timer = setTimeout(() => killOwned(new Error(`Owned CLI exceeded ${timeout}ms`)), timeout);
    child.once('error', error => { failure = error; });
    child.stdout.on('data', chunk => {
      stdout += chunk.toString();
      if (stdout.length + stderr.length > 1_000_000) killOwned(new Error('Owned CLI output limit exceeded'));
    });
    child.stderr.on('data', chunk => {
      stderr += chunk.toString();
      if (stdout.length + stderr.length > 1_000_000) killOwned(new Error('Owned CLI output limit exceeded'));
    });
    child.once('close', (exit, signal) => {
      clearTimeout(timer);
      fs.writeFileSync(path.join(project, `${args[0]}-stdout.log`), stdout);
      fs.writeFileSync(path.join(project, `${args[0]}-stderr.log`), stderr);
      if (failure || signal || exit === null) reject(failure ?? new Error(`Owned CLI terminated: ${signal}`));
      else resolve({ exit, stdout, stderr });
    });
  });
}
function requireExpectation(actual, expected, id) {
  if (actual.exit !== expected.exit) throw new Error(`${id}: exit ${actual.exit}, expected ${expected.exit}: ${actual.stderr}`);
  for (const stream of ['stdout', 'stderr']) {
    if (expected[`${stream}_exact`] !== undefined && actual[stream] !== expected[`${stream}_exact`]) throw new Error(`${id}: unexpected ${stream}: ${actual[stream]}`);
    for (const text of expected[`${stream}_contains`] ?? []) if (!actual[stream].includes(text)) throw new Error(`${id}: missing ${stream} assertion ${JSON.stringify(text)}`);
  }
}
try {
  for (const [entry, profile] of corpusContexts) evidence.corpus.push(requireCorpusEvidence(root, cli, entry, profile));
  for (const fixture of fixtures) {
    if (fixture.corpus_id) {
      const admitted = requireCorpusEvidence(root, cli, fixture.corpus_id, fixture.corpus_profile);
      evidence.fixtures.push({ id: fixture.id, corpus: admitted });
      continue;
    }
    const env = { ...environment };
    for (const key of fixture.required_env ?? []) {
      if (!['SEMA_PYTHON', 'SEMA_NODE', 'SEMA_LEAN_BINARY', 'SEMA_LEAN_SHA256', 'SEMA_Z3'].includes(key)) throw new Error(`Unreviewed external environment key: ${key}`);
      if (!process.env[key]) throw new Error(`INCOMPLETE ${fixture.id}: required ${key}; ${fixture.prerequisite ?? ''}`);
      env[key] = process.env[key];
    }
    if (fixture.prerequisite && !fixture.required_env?.length && !fixture.required_assets && !fixture.runtime_acceptance) throw new Error(`INCOMPLETE ${fixture.id}: no machine-readable admission for ${fixture.prerequisite}`);
    const project = path.join(work, fixture.id);
    if (!/^[A-Za-z0-9_-]+$/.test(fixture.id)) throw new Error(`Unsafe fixture id: ${fixture.id}`);
    fs.mkdirSync(project);
    for (const [name, content] of Object.entries(fixture.files)) {
      if (path.isAbsolute(name) || name.split(/[\\/]/).includes('..')) throw new Error(`Unsafe fixture path: ${name}`);
      const destination = path.join(project, name);
      fs.mkdirSync(path.dirname(destination), { recursive: true });
      fs.writeFileSync(destination, content);
    }
    if (!Object.hasOwn(fixture.files, 'sema.toml') || !fixture.files['src/main.sema']) throw new Error(`Incomplete actual project: ${fixture.id}`);
    for (const [destination, key] of Object.entries(fixture.required_assets ?? {})) {
      if (!['SEMA_DOCS_GGUF', 'SEMA_DOCS_TOKENIZER'].includes(key) || path.isAbsolute(destination) || destination.split(/[\\/]/).includes('..')) throw new Error(`Unreviewed model asset admission: ${destination}`);
      const asset = process.env[key];
      if (!asset || !path.isAbsolute(asset) || !fs.statSync(asset).isFile()) throw new Error(`INCOMPLETE ${fixture.id}: provide the actual ${key} asset`);
      const target = path.join(project, destination);
      fs.mkdirSync(path.dirname(target), { recursive: true });
      fs.copyFileSync(asset, target);
    }
    if (fixture.packages?.length) {
      if (!process.argv.includes('--install-external')) throw new Error(`INCOMPLETE ${fixture.id}: --install-external explicitly permits installing ${fixture.packages.join(', ')}`);
      for (const pkg of fixture.packages) {
        const installed = await invoke(['add', pkg], project, env, 120_000);
        if (installed.exit !== 0) throw new Error(`${fixture.id}: real package installation failed: ${installed.stderr}`);
        fs.writeFileSync(path.join(project, 'package-install.log'), installed.stdout + installed.stderr, { flag: 'a' });
      }
    }
    const expected = fixture.expectation;
    if (!expected || !['run', 'check'].includes(expected.phase)) throw new Error(`Missing fixture expectation: ${fixture.id}`);
    if (expected.exit !== 0 && !expected.stderr_contains?.length && !expected.stderr_exact) throw new Error(`Negative fixture lacks exact diagnostic expectation: ${fixture.id}`);
    const checked = await invoke(['check', project], project, env);
    const record = { id: fixture.id, project, checked, runs: [] };
    evidence.fixtures.push(record);
    if (expected.phase === 'check' && expected.exit !== 0) { requireExpectation(checked, expected, fixture.id); continue; }
    requireExpectation(checked, { exit: 0, stdout_exact: '', stderr_exact: '[sema] check: no problems found\n' }, fixture.id);
    if (fixture.runtime_acceptance) {
      record.server = await exerciseServer(cli, project, env, fixture.runtime_acceptance);
      continue;
    }
    if (expected.phase === 'check') { requireExpectation(checked, expected, fixture.id); continue; }
    if (expected.stdout_exact === undefined && !expected.stdout_contains?.length && !fixture.assertions?.length && expected.exit === 0) throw new Error(`Positive fixture needs output assertions or executing hard requirements: ${fixture.id}`);
    let server;
    let origin;
    const requests = {};
    if (fixture.http_fixture) {
      const specification = fixture.http_fixture;
      server = http.createServer((request, response) => {
        requests[request.url] = (requests[request.url] ?? 0) + 1;
        const found = Object.hasOwn(specification.routes, request.url);
        response.writeHead(found ? 200 : 404, { 'Content-Type': 'text/plain; charset=utf-8' });
        response.end(found ? specification.routes[request.url] : 'not found');
      });
      await new Promise((resolve, reject) => {
        server.once('error', reject);
        server.listen(0, '127.0.0.1', resolve);
      });
      origin = `http://127.0.0.1:${server.address().port}`;
    }
    try {
      for (let run = 0; run < (fixture.runs ?? 1); run++) {
        const actual = await invoke(['run', project, ...(origin ? ['--', '--base-url', origin] : [])], project, env, fixture.timeout_ms ?? 20_000);
        record.runs.push(actual);
        requireExpectation(actual, expected, fixture.id);
      }
      if (fixture.http_fixture) {
        const wanted = fixture.http_fixture.expected_requests;
        if (Object.keys(requests).length !== Object.keys(wanted).length || Object.entries(wanted).some(([route, count]) => requests[route] !== count)) throw new Error(`Actual HTTP cache request counts differ: ${JSON.stringify(requests)}`);
        record.http_requests = requests;
      }
    } finally {
      if (server) {
        const closed = new Promise((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
        server.closeAllConnections();
        await closed;
      }
    }
  }
  const { PLAYGROUND_EXAMPLES } = await import(pathToFileURL(path.join(root, 'docs-site/src/playground/examples.ts')).href);
  const python = process.env.SEMA_EXAMPLES_PYTHON;
  if (!python || !path.isAbsolute(python)) throw new Error('Set SEMA_EXAMPLES_PYTHON to managed Python 3.12.12');
  const ran = spawnSync(python, [path.join(root, 'docs-site/scripts/validate-playground.py')], {
    input: JSON.stringify(PLAYGROUND_EXAMPLES), encoding: 'utf8', timeout: 150_000, maxBuffer: 2_000_000,
    env: { ...environment, SEMA_BIN: cli, SEMA_RUNNER_POLICY: path.join(root, 'docs-site/playground/policy.json') },
  });
  if (ran.error || ran.status !== 0) throw new Error(`Playground gate failed: ${ran.stderr ?? ran.error}`);
  evidence.playground = JSON.parse(ran.stdout);
  evidence.status = 'PASS';
} catch (error) {
  evidence.error = String(error);
  process.exitCode = 1;
} finally {
  fs.mkdirSync(path.dirname(path.resolve(evidencePath)), { recursive: true });
  fs.writeFileSync(evidencePath, JSON.stringify(evidence, null, 2) + '\n');
}
