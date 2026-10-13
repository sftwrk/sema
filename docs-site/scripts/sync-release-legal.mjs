import { readFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname } from 'node:path';

// Run from the repository checkout before committing/staging site inputs.
// The docs-only Docker context consumes these checked-in, byte-identical copies.
const files = [
  ['LICENSE', 'sema-license-2026-10-12.txt'],
  ['TERMS.txt', 'sema-terms-2026-10-12.txt'],
  ['NOTICE', 'sema-notice-2026-10-12.txt'],
  ['editors/vscode/LICENSE', 'vscode-license-2026-10-12.txt'],
  ['editors/vscode/NOTICE', 'vscode-notice-2026-10-12.txt'],
  ['editors/vscode/THIRD-PARTY-NOTICES.txt', 'vscode-third-party-notices.txt'],
  ['crates/sema-math/THIRD-PARTY-NOTICES.txt', 'sema-math-notices.txt'],
  ['security/site-runtime-notices-subset.txt', 'site-runtime-notices-subset.txt'],
];
const args = process.argv.slice(2);
if (args.length > 1 || (args.length === 1 && args[0] !== '--check')) {
  throw new Error('Usage: node scripts/sync-release-legal.mjs [--check]');
}
for (const [source, name] of files) {
  const bytes = readFileSync(new URL(`../../${source}`, import.meta.url));
  const destination = new URL(`../public/legal/${name}`, import.meta.url);
  if (args[0] === '--check') {
    if (!bytes.equals(readFileSync(destination))) throw new Error(`Legal asset differs: ${name}`);
  } else {
    mkdirSync(dirname(fileURLToPath(destination)), { recursive: true });
    writeFileSync(destination, bytes);
  }
}
