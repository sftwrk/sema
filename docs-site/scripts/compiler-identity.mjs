import fs from 'node:fs';
import path from 'node:path';
import { createHash } from 'node:crypto';

export function fileDigest(file) {
  const hash = createHash('sha256');
  const buffer = Buffer.allocUnsafe(64 * 1024);
  const descriptor = fs.openSync(file, 'r');
  try {
    for (;;) {
      const count = fs.readSync(descriptor, buffer, 0, buffer.length, null);
      if (count === 0) break;
      hash.update(buffer.subarray(0, count));
    }
  } finally {
    fs.closeSync(descriptor);
  }
  return hash.digest('hex');
}

// Cargo inputs, including embedded assets and build scripts; not the target tree.
export function compilerDigest(root) {
  const files = ['Cargo.toml', 'Cargo.lock'];
  const pruned = new Set(['target', 'node_modules', '.git', '.sema', '.venv', 'venv', '__pycache__', '.pytest_cache', '.mypy_cache']);
  const pending = [{ relative: 'crates', depth: 0 }, { relative: 'vendor', depth: 0 }];
  let visited = 0;
  while (pending.length) {
    const { relative, depth } = pending.pop();
    if (depth > 64) throw new Error('Compiler source discovery exceeds its depth bound');
    for (const entry of fs.readdirSync(path.join(root, relative), { withFileTypes: true })) {
      if (++visited > 100_000) throw new Error('Compiler source discovery exceeds its entry bound');
      if (entry.isDirectory() && pruned.has(entry.name)) continue;
      const child = `${relative}/${entry.name}`;
      if (entry.isSymbolicLink()) throw new Error(`Unattestable compiler input symlink: ${child}`);
      if (entry.isDirectory()) pending.push({ relative: child, depth: depth + 1 });
      else if (entry.isFile()) files.push(child);
      else throw new Error(`Nonregular compiler input: ${child}`);
    }
  }
  const hash = createHash('sha256');
  for (const file of files.sort()) hash.update(file).update('\0').update(fileDigest(path.join(root, file))).update('\n');
  return hash.digest('hex');
}

export function verifiedCompiler(root) {
  const receiptPath = process.env.SEMA_DOCS_BUILD_RECEIPT ?? path.join(root, 'target/sema-docs-cli.json');
  const receipt = JSON.parse(fs.readFileSync(receiptPath, 'utf8'));
  const binary = path.resolve(root, process.env.SEMA_BIN ?? receipt.binary);
  if (receipt.schema !== 'sema.docs-compiler/v1' || receipt.source_sha256 !== compilerDigest(root) || receipt.binary_sha256 !== fileDigest(binary)) {
    throw new Error('Stale or mismatched documentation compiler. Run node docs-site/scripts/build-docs-cli.mjs after source integration.');
  }
  fs.accessSync(binary, fs.constants.X_OK);
  return binary;
}
