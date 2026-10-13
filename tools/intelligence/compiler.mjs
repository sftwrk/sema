import { execFile } from 'node:child_process';
import { realpath } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { isAbsolute, relative, resolve, sep } from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);
// The exercised complete repository snapshot is 54.6 MB; retain a finite 64 MiB ceiling.
const MAX_OUTPUT_BYTES = 64 * 1024 * 1024;

export async function projectRoot(workspace, project = '.') {
  const root = await realpath(workspace);
  if (typeof project !== 'string' || !project || project.length > 2048 || isAbsolute(project)) {
    throw new TypeError('project must be a bounded nonempty relative workspace path');
  }
  const selected = await realpath(resolve(root, project));
  const within = relative(root, selected);
  if (within === '..' || within.startsWith(`..${sep}`) || isAbsolute(within)) {
    throw new RangeError('project resolves outside the configured workspace');
  }
  return selected;
}

/**
 * Only callers choose the fixed compiler verbs; MCP users never supply argv.
 * Callers pass the project root as an argument. On Windows a bare `sema`
 * resolves against the child's working directory first, and the server is
 * often launched inside the analyzed workspace, so the child runs from the
 * OS temporary directory instead of any project-controlled directory. A
 * configured path containing a separator is resolved against the server's
 * own directory first so relative SEMA_BIN overrides keep their meaning.
 */
export async function compilerJson(args, binary = process.env.SEMA_BIN ?? 'sema', signal) {
  const command = /[\\/]/.test(binary) ? resolve(binary) : binary;
  let stdout;
  try {
    ({ stdout } = await execFileAsync(command, args, {
      cwd: tmpdir(), timeout: 30000, maxBuffer: MAX_OUTPUT_BYTES, encoding: 'utf8', windowsHide: true, signal,
    }));
  } catch (error) {
    // Diagnostic exit 1 preserves a valid structured report, never a fallback value.
    if (error.code === 1 && typeof error.stdout === 'string' && error.stdout.length > 0) stdout = error.stdout;
    else if (error.killed && !signal?.aborted) throw new Error('SEMA analysis exceeded its 30-second deadline; inspect the selected project and compiler diagnostics.', { cause: error });
    else throw new Error(`SEMA compiler query failed: ${error.message}`, { cause: error });
  }
  try { return JSON.parse(stdout); }
  catch (error) { throw new Error('SEMA compiler returned malformed JSON; raw output is not echoed.', { cause: error }); }
}
