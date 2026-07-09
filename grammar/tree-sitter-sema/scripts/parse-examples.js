#!/usr/bin/env node
// Parses every examples/*/src/*.sema file in the Sema repo plus the grammar's
// own corpus/*.sema fixtures with the generated tree-sitter parser, and fails
// if any file produces ERROR or MISSING nodes.

'use strict';

const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const grammarDir = path.resolve(__dirname, '..');
const repoRoot = path.resolve(grammarDir, '..', '..');
const examplesDir = path.join(repoRoot, 'examples');
const corpusDir = path.join(grammarDir, 'corpus');

function collectSemaFiles(dir) {
  const out = [];
  if (!fs.existsSync(dir)) {
    return out;
  }
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectSemaFiles(full));
    } else if (entry.name.endsWith('.sema')) {
      out.push(full);
    }
  }
  return out.sort();
}

const exampleFiles = collectSemaFiles(examplesDir);
const corpusFiles = collectSemaFiles(corpusDir);
if (exampleFiles.length === 0) {
  console.error(`No .sema files found under ${examplesDir}`);
  process.exit(2);
}

// Each entry carries its group so the summary can report examples and the
// grammar corpus separately.
const files = [
  ...exampleFiles.map((file) => ({ file, group: 'example' })),
  ...corpusFiles.map((file) => ({ file, group: 'corpus' })),
];

const treeSitterBin = path.join(
  grammarDir, 'node_modules', '.bin',
  process.platform === 'win32' ? 'tree-sitter.cmd' : 'tree-sitter',
);

let failures = 0;
const rows = [];
const stats = {
  example: { ok: 0, total: 0 },
  corpus: { ok: 0, total: 0 },
};
for (const { file, group } of files) {
  const rel = path.relative(repoRoot, file);
  stats[group].total++;
  let output = '';
  let ok = true;
  try {
    output = execFileSync(treeSitterBin, ['parse', file], {
      cwd: grammarDir,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
    });
  } catch (err) {
    // tree-sitter exits non-zero when the tree contains errors; keep stdout.
    output = `${err.stdout || ''}${err.stderr || ''}`;
    ok = false;
  }
  if (/\(ERROR|\(MISSING|MISSING "/.test(output)) {
    ok = false;
  }
  if (!ok) {
    failures++;
    const firstError = output.split('\n').find((l) => /ERROR|MISSING/.test(l)) || '(no detail)';
    rows.push({ rel, status: 'FAIL', detail: firstError.trim() });
  } else {
    stats[group].ok++;
    rows.push({ rel, status: 'OK', detail: '' });
  }
}

const width = Math.max(...rows.map((r) => r.rel.length)) + 2;
for (const row of rows) {
  const line = `${row.status.padEnd(6)}${row.rel.padEnd(width)}${row.detail}`;
  console.log(line.trimEnd());
}
console.log('-'.repeat(width + 6));
console.log(`${stats.example.ok}/${stats.example.total} example files parsed without ERROR/MISSING nodes`);
console.log(`${stats.corpus.ok}/${stats.corpus.total} grammar corpus files parsed without ERROR/MISSING nodes`);
console.log(`${files.length - failures}/${files.length} total files parsed without ERROR/MISSING nodes`);

process.exit(failures === 0 ? 0 : 1);
