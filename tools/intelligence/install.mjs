import { chmod, lstat, mkdir, readFile, realpath, writeFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
if (args.length !== 0 && (args.length !== 2 || args[0] !== '--prefix')) {
  throw new Error('Usage: node install.mjs [--prefix BIN_DIRECTORY]');
}
if (process.platform === 'win32') throw new Error('On Windows configure the MCP client with node and the absolute cli.mjs path; this launcher installer is POSIX-only.');
const prefix = resolve(args[1] ?? join(homedir(), '.local', 'bin'));
const destination = join(prefix, 'sema-intelligence');
const entry = await realpath(join(dirname(fileURLToPath(import.meta.url)), 'cli.mjs'));
const quote = value => `'${value.split("'").join("'\"'\"'")}'`;
const marker = '# SEMA project-intelligence managed launcher';
const content = `#!/bin/sh\n${marker}\nexec ${quote(process.execPath)} ${quote(entry)} "$@"\n`;
await mkdir(prefix, { recursive: true });
let exists = false;
try {
  const metadata = await lstat(destination);
  if (!metadata.isFile() || metadata.isSymbolicLink()) throw new Error(`Refusing to replace a non-regular launcher: ${destination}`);
  exists = true;
} catch (error) {
  if (error.code !== 'ENOENT') throw error;
}
if (exists) {
  const prior = await readFile(destination, 'utf8');
  if (!prior.startsWith(`#!/bin/sh\n${marker}\n`)) throw new Error(`Refusing to replace an unmanaged executable: ${destination}`);
}
await writeFile(destination, content, { mode: 0o755 });
await chmod(destination, 0o755);
console.log(`Installed ${destination}\nCompiler: sema on PATH (or explicit SEMA_BIN). MCP command: sema-intelligence mcp --root <workspace>.`);
