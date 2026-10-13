#!/usr/bin/env node
// Parses every examples/*/src/*.sema file in the Sema repo plus the grammar's
// own corpus/*.sema fixtures with the generated tree-sitter parser, and fails
// if any file produces ERROR or MISSING nodes.

'use strict';

const { execFileSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const grammarDir = path.resolve(__dirname, '..');
const repoRoot = path.resolve(grammarDir, '..', '..');
const examplesDir = path.join(repoRoot, 'examples');
const corpusDir = path.join(grammarDir, 'corpus');
const stdlibDir = path.join(repoRoot, 'crates', 'sema-runtime', 'assets', 'stdlib', 'sema');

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

const exampleFiles = fs.readdirSync(examplesDir, { withFileTypes: true })
  .filter((entry) => entry.isDirectory())
  .flatMap((entry) => collectSemaFiles(path.join(examplesDir, entry.name, 'src')))
  .sort();
const corpusFiles = collectSemaFiles(corpusDir);
const stdlibFiles = collectSemaFiles(stdlibDir);
if (stdlibFiles.length === 0) {
  console.error(`No .sema files found under ${stdlibDir}`);
  process.exit(2);
}
if (exampleFiles.length === 0) {
  console.error(`No .sema files found under ${examplesDir}`);
  process.exit(2);
}
if (corpusFiles.length === 0) {
  console.error(`No .sema files found under ${corpusDir}`);
  process.exit(2);
}

// Each entry carries its group so the summary can report examples and the
// grammar corpus separately.
const files = [
  ...exampleFiles.map((file) => ({ file, group: 'example' })),
  ...corpusFiles.map((file) => ({ file, group: 'corpus' })),
  ...stdlibFiles.map((file) => ({ file, group: 'stdlib' })),
];

const treeSitterBin = path.join(
  grammarDir, 'node_modules', '.bin',
  process.platform === 'win32' ? 'tree-sitter.cmd' : 'tree-sitter',
);

function sourceSemaParsers(output) {
  const parsers = [];
  let scope = '';
  let parser = '';
  for (const rawLine of `${output}\n`.split('\n')) {
    const line = rawLine.trim();
    if (line.startsWith('scope: ')) {
      scope = line.slice('scope: '.length);
    } else if (line.startsWith('parser: ')) {
      const rawParser = line.slice('parser: '.length);
      parser = rawParser.startsWith('"') ? JSON.parse(rawParser) : rawParser;
    } else if (line === '') {
      if (scope === 'source.sema') {
        parsers.push(parser);
      }
      scope = '';
      parser = '';
    }
  }
  return parsers;
}

function run(configDir) {
  const configPath = path.join(configDir, 'config.json');
  const cliEnv = {
    ...process.env,
    HOME: configDir,
    TREE_SITTER_LIBDIR: path.join(configDir, 'lib'),
  };
  fs.mkdirSync(cliEnv.TREE_SITTER_LIBDIR);
  fs.writeFileSync(configPath, JSON.stringify({
    'parser-directories': [path.dirname(grammarDir)],
  }));
  const languages = execFileSync(treeSitterBin, ['dump-languages', '--config-path', configPath], {
    encoding: 'utf8',
    env: cliEnv,
  });
  const sourceParsers = sourceSemaParsers(languages);
  if (sourceParsers.length !== 1 || path.resolve(sourceParsers[0]) !== grammarDir) {
    throw new Error(
      `expected exactly one source.sema parser at ${grammarDir}; discovered ${JSON.stringify(sourceParsers)}`,
    );
  }

  let failures = 0;
  const rows = [];
  const stats = {
    example: { ok: 0, total: 0 },
    corpus: { ok: 0, total: 0 },
    stdlib: { ok: 0, total: 0 },
  };
  for (const { file, group } of files) {
    const rel = path.relative(repoRoot, file);
    stats[group].total++;
    let output = '';
    let ok = true;
    try {
      output = execFileSync(treeSitterBin, ['parse', '--config-path', configPath, '--scope', 'source.sema', file], {
        cwd: grammarDir,
        encoding: 'utf8',
        env: cliEnv,
        stdio: ['ignore', 'pipe', 'pipe'],
        // The S-expression dump of a large module runs to megabytes
        // (magna-ev-digital-twin/src/pcb.sema is ~1.6 MB). Node's 1 MB default
        // made `execFileSync` throw ENOBUFS, which this loop reported as a
        // parse failure even though the tree held no ERROR node.
        maxBuffer: 256 * 1024 * 1024,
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
      // Find Tree-sitter's first error or missing-node line instead of the module header.
      const firstError = output.split('\n').find((line) => /\(ERROR|\(MISSING|MISSING "/.test(line))
        || output.split('\n').find((line) => line.trim())
        || '(no detail)';
      rows.push({ rel, status: 'FAIL', detail: firstError.trim() });
    } else {
      stats[group].ok++;
      rows.push({ rel, status: 'OK', detail: '' });
    }
  }

  const width = Math.max(...rows.map((row) => row.rel.length)) + 2;
  for (const row of rows) {
    const line = `${row.status.padEnd(6)}${row.rel.padEnd(width)}${row.detail}`;
    console.log(line.trimEnd());
  }
  console.log('-'.repeat(width + 6));
  console.log(`${stats.example.ok}/${stats.example.total} example files parsed without ERROR/MISSING nodes`);
  console.log(`${stats.corpus.ok}/${stats.corpus.total} grammar corpus files parsed without ERROR/MISSING nodes`);
  console.log(`${stats.stdlib.ok}/${stats.stdlib.total} stdlib files parsed without ERROR/MISSING nodes`);
  console.log(`${files.length - failures}/${files.length} total files parsed without ERROR/MISSING nodes`);

  return failures === 0 ? 0 : 1;
}

const configDir = fs.mkdtempSync(path.join(os.tmpdir(), 'sema-tree-sitter-'));
try {
  process.exitCode = run(configDir);
} finally {
  fs.rmSync(configDir, { recursive: true, force: true });
}
