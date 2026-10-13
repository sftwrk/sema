'use strict';
// Requires a genuinely built addon; never builds or substitutes a mock.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
assert.equal(process.versions.node, '22.14.0', 'managed Node22.14.0 required');
if (!process.argv[2]) throw new Error('usage: node host-lifecycle.cjs ABSOLUTE_ADDON.node');
const addon = require(path.resolve(process.argv[2]));
const evidence = process.argv[3] ? path.resolve(process.argv[3]) : null;
const observations = {};
function observe(label, fn) { const value = fn(); observations[label] = value; return value; }
function reject(label, fn, pattern) {
  let captured;
  assert.throws(() => { try { fn(); } catch (error) { captured = {type:error.name,message:error.message}; throw error; } }, pattern);
  observations[label] = captured;
}
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'sema-node-host-'));
const sessions = [];
function load() {
  const project = new addon.SemaProject(root);
  sessions.push(project);
  return project;
}
function journals() {
  const runs = path.join(root, '.sema/runs');
  return Object.fromEntries(fs.readdirSync(runs).sort().map(name => {
    const file = path.join(runs, name, 'journal.jsonl');
    return [file, fs.readFileSync(file, 'utf8')];
  }));
}
try {
  fs.mkdirSync(path.join(root, 'src'));
  fs.writeFileSync(path.join(root, 'sema.toml'), '[package]\nname="host_smoke"\n[journal]\nlevel="audit"\n');
  fs.writeFileSync(path.join(root, 'src/main.sema'), `pub def echo(value: str) -> str !{}:
    return value
pub def typed(value: dict[str, any]) -> dict[str, any] !{}:
    return {"n": value["n"] + 1, "items": value["items"], "ok": true}
pub def identity(value: any) -> any !{}:
    return value
pub def guarded(value: str) -> str !{}:
    require value != "reject"
    return value
`);
  fs.writeFileSync(path.join(root, 'src/other.sema'), `pub def echo(value: str) -> str !{}:
    return "other:" + value
pub def identity(value: any) -> any !{}:
    return {"module": "other", "value": value}
`);
  const project = load();
  assert.equal(observe('string', () => project.call('echo', 'payload')), 'payload');
  assert.equal(observe('string-default', () => project.call('echo')), '');
  assert.equal(observe('string-module', () => project.call('echo', 'payload', 'other')), 'other:payload');
  assert.deepEqual(observe('json', () => JSON.parse(project.callJson('typed', JSON.stringify({n:4,items:[1,'x']})))), {n:5,items:[1,'x'],ok:true});
  assert.equal(observe('json-default', () => JSON.parse(project.callJson('identity'))), null);
  assert.deepEqual(observe('json-module', () => JSON.parse(project.callJson('identity', '[1,"x"]', 'other'))), {module:'other',value:[1,'x']});
  project.close();
  const sealed = journals();
  project.close();
  reject('string use after close', () => project.call('echo', 'late'), /closed/);
  reject('JSON use after close', () => project.callJson('identity', 'null'), /closed/);
  assert.deepEqual(journals(), sealed);
  const failing = load();
  reject('missing string export', () => failing.call('absent', 'payload'), /no function/);
  reject('missing string module', () => failing.call('echo', 'payload', 'absent'), /no module/);
  reject('missing JSON export', () => failing.callJson('absent', 'null'), /no function/);
  reject('missing JSON module', () => failing.callJson('identity', 'null', 'absent'), /no module/);
  reject('contract error', () => failing.call('guarded', 'reject'), /ContractViolation/);
  failing.close(); failing.close();
  const unused = load();
  reject('malformed public JSON', () => unused.callJson('identity', '{'));
  unused.close(); unused.close();
  const snapshots = journals();
  assert.equal(Object.keys(snapshots).length, 3);
  const outcomes = Object.values(snapshots).map(contents => {
    const rows = contents.trim().split('\n').map(JSON.parse);
    const terminal = rows.filter(row => row.kind === 'run.end');
    assert.equal(terminal.length, 1);
    assert.equal(rows.at(-1).kind, 'run.end');
    return terminal[0].outcome;
  });
  assert.deepEqual(outcomes.sort(), ['error', 'ok', 'session.unused']);
  for (const session of sessions) session.close();
  assert.deepEqual(journals(), snapshots);
  if (evidence) {
    fs.mkdirSync(evidence, {recursive:false});
    fs.cpSync(root, path.join(evidence, 'project'), {recursive:true});
    observations['terminal-outcomes'] = outcomes.sort();
    observations['closed-journal-sha256'] = Object.fromEntries(Object.entries(snapshots).map(([file, text]) => [path.relative(root,file).split(path.sep).join('/'),require('node:crypto').createHash('sha256').update(text).digest('hex')]));
    fs.writeFileSync(path.join(evidence,'observations.json'), JSON.stringify(observations) + '\n');
  }
  console.log(JSON.stringify({profile:'installed-node-host',sessions:3,outcomes:outcomes.sort()}));
} finally {
  try { for (const session of sessions) session.close(); }
  finally { fs.rmSync(root, {recursive:true,force:true}); }
}
