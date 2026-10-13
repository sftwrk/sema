import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { isDeepStrictEqual } from 'node:util';

export async function exerciseServer(cli, project, env, cases) {
  if (!cases.length) throw new Error('Server fixture has no request assertions');
  const address = new URL(cases[0].url);
  if (address.hostname !== '127.0.0.1' || address.protocol !== 'http:' || cases.some(row => new URL(row.url).origin !== address.origin)) throw new Error('Server fixtures must stay on one explicit loopback origin');
  // Refuse an existing listener: responses from someone else's server are not evidence.
  await new Promise((resolve, reject) => {
    const socket = net.createConnection({ host: '127.0.0.1', port: Number(address.port || 80) });
    socket.once('connect', () => { socket.destroy(); reject(new Error(`Fixture port already in use: ${address.origin}`)); });
    socket.once('error', error => { socket.destroy(); error.code === 'ECONNREFUSED' ? resolve() : reject(error); });
    socket.setTimeout(1000, () => { socket.destroy(); reject(new Error('Fixture port admission timed out')); });
  });
  const child = spawn(cli, ['run', project], { cwd: project, env, detached: true, stdio: ['ignore', 'pipe', 'pipe'] });
  const closed = new Promise(resolve => child.once('close', (code, signal) => resolve({ code, signal })));
  let failure;
  child.once('error', error => { failure = error; });
  let stdout = '';
  let stderr = '';
  const consume = (stream, chunk) => {
    if (stream === 'stdout') stdout += chunk.toString();
    else stderr += chunk.toString();
    if (stdout.length + stderr.length > 1_000_000) {
      failure = new Error('Server fixture exceeded its output bound');
      if (child.pid) process.kill(-child.pid, 'SIGKILL');
    }
  };
  child.stdout.on('data', chunk => consume('stdout', chunk));
  child.stderr.on('data', chunk => consume('stderr', chunk));
  const responses = [];
  try {
    const deadline = Date.now() + 5000;
    let ready = false;
    while (Date.now() < deadline) {
      if (failure || child.exitCode !== null) throw failure ?? new Error(`Owned server exited: ${stderr}`);
      try {
        const response = await fetch(cases[0].url, { signal: AbortSignal.timeout(500), redirect: 'error' });
        await response.arrayBuffer();
        ready = true;
        break;
      } catch { await delay(50); }
    }
    if (!ready) throw new Error('Owned server did not become ready in 5 seconds');
    for (const expected of cases) {
      if (failure || child.exitCode !== null) throw failure ?? new Error('Owned server exited before request acceptance');
      const response = await fetch(expected.url, { method: expected.method, signal: AbortSignal.timeout(2000), redirect: 'error' });
      const body = await response.text();
      if (body.length > 65_536) throw new Error('Server response exceeded its bound');
      if (response.status !== expected.status || (expected.body !== undefined && body !== expected.body) || (expected.json !== undefined && !isDeepStrictEqual(JSON.parse(body), expected.json))) throw new Error(`Unexpected server response: ${expected.url} ${response.status} ${body}`);
      responses.push({ url: expected.url, status: response.status, body });
    }
    return { status: 'PASS', responses };
  } finally {
    if (child.pid && child.exitCode === null) {
      try { process.kill(-child.pid, 'SIGTERM'); } catch (error) { if (error.code !== 'ESRCH') throw error; }
      const stopped = await Promise.race([closed, delay(1000).then(() => null)]);
      if (stopped === null) { try { process.kill(-child.pid, 'SIGKILL'); } catch (error) { if (error.code !== 'ESRCH') throw error; } await closed; }
    }
    fs.writeFileSync(path.join(project, 'server-stdout.log'), stdout);
    fs.writeFileSync(path.join(project, 'server-stderr.log'), stderr);
  }
}
