// harness:generated - omp adapter for the harness guards (decision D22).
// Materialized into projects by .agents/scripts/install.mjs with HARNESS set
// to the harness submodule path, EXCLUDE to the project's guards.exclude and EVAL to its omp.eval;
// overwritten on update - edit it in the harness repository. The logic lives in .agents/hooks/omp-bridge.mjs.
import { existsSync, realpathSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HARNESS = '.harness';
// Guards the project's committed .harness-config.json leaves out (guards.exclude).
const EXCLUDE = [];
// omp's eval tool, opened by the project's committed .harness-config.json (omp.eval).
const EVAL = false;
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const harness = path.join(root, HARNESS);
const bridge = path.join(harness, '.agents/hooks/omp-bridge.mjs');
// A bridge that is missing or fails to load must not drop the extension (omp
// would then run bash unguarded): keep the reason and block instead.
const REPAIR = 'git submodule update --init';
const repairs = [REPAIR, `${REPAIR} ${HARNESS}`, `${REPAIR} -- ${HARNESS}`];
const missing = `harness: submodule uninitialized - run: ${REPAIR}`;
let register;
let reason = missing;
async function load() {
  if (!existsSync(bridge)) return;
  try {
    ({ register } = await import(pathToFileURL(bridge).href));
  } catch (error) {
    reason = `harness: omp-bridge.mjs failed to load (${error?.message ?? error}) - bash blocked (fail closed); restart the session once the harness is whole`;
  }
}
await load();

// One folder may have two names (macOS: /var and /private/var).
function real(dir) {
  try { return realpathSync(dir); } catch { return dir; }
}

// The repair as written, run where the submodule is: an environment or another
// folder could make the same words run something else.
function isRepair({ command, cwd, env } = {}) {
  return repairs.includes(String(command ?? '').trim()) && !Object.keys(env ?? {}).length
    && (!cwd || real(path.resolve(root, String(cwd))) === real(root));
}

// The bridge's handlers, once it is there: collected here and called from the
// fallback's own, so nothing depends on omp taking a handler after load.
let late;
function registerLate() {
  const handlers = {};
  try {
    register({ on: (event, fn) => { handlers[event] = fn; } }, { root, harness, exclude: EXCLUDE, evalTool: EVAL });
    late = handlers;
  } catch (error) {
    reason = `harness: omp-bridge.mjs failed to register (${error?.message ?? error}) - bash blocked (fail closed)`;
  }
}

export default function harnessGuards(pi) {
  if (typeof register === 'function') {
    try { return register(pi, { root, harness, exclude: EXCLUDE, evalTool: EVAL }); } catch (error) {
      reason = `harness: omp-bridge.mjs failed to register (${error?.message ?? error}) - bash blocked (fail closed)`;
    }
  }
  // Fail closed like the Claude/Codex PreToolUse wrapper: no guard, no bash and
  // no eval tool. A missing submodule lets exactly its own repair through, alone
  // on its line; every later call looks again and runs guarded once it is there.
  pi.on('tool_call', async (event, ctx) => {
    if (!late && reason === missing) {
      await load();
      if (typeof register === 'function') registerLate();
    }
    if (late) return late.tool_call(event, ctx);
    if (!existsSync(ctx?.cwd || root)) {
      if (!['bash', 'eval'].includes(event?.toolName)) return undefined;
      return { block: true, reason: 'harness: the folder this session runs in was removed: nothing runs from here' };
    }
    if (event?.toolName === 'eval') return EVAL ? undefined : { block: true, reason };
    if (event?.toolName !== 'bash') return undefined;
    if (reason === missing && isRepair(event.input)) return undefined;
    return { block: true, reason };
  });
  for (const name of ['session_stop', 'session_shutdown']) pi.on(name, (event, ctx) => late?.[name]?.(event, ctx));
  return undefined;
}
