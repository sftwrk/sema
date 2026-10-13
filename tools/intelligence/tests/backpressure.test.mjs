import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { access, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const toolRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');

test('unread validation responses cannot accumulate unbounded MCP requests', { timeout: 15000 }, async t => {
  const root = await mkdtemp(join(tmpdir(), 'sema-mcp-pressure-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  await writeFile(join(root, 'lint'), 'require("node:fs").writeFileSync("UNEXPECTED_COMPILER", "called"); process.exitCode = 99;\n');
  const child = spawn(process.execPath, [join(toolRoot, 'cli.mjs'), 'mcp', '--root', root], {
    env: { PATH: process.env.PATH ?? '', HOME: process.env.HOME ?? tmpdir(), SEMA_BIN: process.execPath },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  t.after(() => { if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL'); });
  const exited = once(child, 'exit');
  let stderr = '';
  child.stderr.on('data', chunk => { stderr += chunk.toString(); });
  child.stdin.on('error', error => { if (error.code !== 'EPIPE' && error.code !== 'ERR_STREAM_DESTROYED') throw error; });
  const initialized = Promise.withResolvers();
  let buffered = '';
  const receive = chunk => {
    buffered += chunk.toString();
    if (Buffer.byteLength(buffered) > 65536) { initialized.reject(new Error('Oversized initialization response')); return; }
    const end = buffered.indexOf('\n');
    if (end < 0) return;
    try {
      const response = JSON.parse(buffered.slice(0, end));
      assert.equal(response.id, 0);
      assert.ok(response.result?.capabilities);
      child.stdout.off('data', receive);
      child.stdout.pause();
      initialized.resolve();
    } catch (error) { initialized.reject(error); }
  };
  child.stdout.on('data', receive);
  child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: 0, method: 'initialize', params: { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'bounded-response-consumer', version: '1.0.0' } } }) + '\n');
  await initialized.promise;
  child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
  const requests = Array.from({ length: 80 }, (_, index) => JSON.stringify({ jsonrpc: '2.0', id: index + 1, method: 'tools/call', params: { name: 'sema_lint', arguments: { limit: 0 } } })).join('\n') + '\n';
  assert.ok(Buffer.byteLength(requests) < 65536);
  // Keep stdin open and intentionally do not consume stdout: EOF is not the trigger.
  child.stdin.write(requests);
  await exited;
  assert.ok(stderr.includes('SEMA_MCP_CAPACITY'), stderr);
  await assert.rejects(access(join(root, 'UNEXPECTED_COMPILER')), { code: 'ENOENT' });
});
