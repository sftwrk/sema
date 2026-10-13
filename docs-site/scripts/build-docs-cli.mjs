#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { compilerDigest, fileDigest } from './compiler-identity.mjs';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const source = compilerDigest(root);
const features = process.argv.includes('--real-model') ? ['real-model'] : [];
const target = path.resolve(process.env.CARGO_TARGET_DIR ?? path.join(root, 'target'));
const messages = execFileSync(process.env.CARGO ?? 'cargo', ['build', '--locked', '--release', '-p', 'sema-cli', '--target-dir', target, '--message-format=json-render-diagnostics', ...(features.length ? ['--features', features.join(',')] : [])], { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 64 * 1024 * 1024 });
if (compilerDigest(root) !== source) throw new Error('Compiler sources changed during build; receipt not written.');
const artifacts = messages.trim().split('\n').map(line => JSON.parse(line)).filter(row => row.reason === 'compiler-artifact' && row.target?.name === 'sema' && row.target.kind.includes('bin') && row.executable);
if (artifacts.length !== 1) throw new Error('Cargo did not identify exactly one built sema executable; receipt not written.');
const binary = path.resolve(artifacts[0].executable);
const version = execFileSync(binary, ['--version'], { encoding: 'utf8' }).trim();
fs.mkdirSync(path.join(root, 'target'), { recursive: true });
fs.writeFileSync(path.join(root, 'target/sema-docs-cli.json'), JSON.stringify({
  schema: 'sema.docs-compiler/v1', binary: path.relative(root, binary), version, features,
  source_sha256: source, binary_sha256: fileDigest(binary),
}, null, 2) + '\n');
