import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import path from 'node:path';

const digest = (bytes) => createHash('sha256').update(bytes).digest('hex');
const virtualId = /^(?:[a-z][a-z0-9-]*:)+[A-Za-z0-9_.-]+(?:\/[A-Za-z0-9_.-]+)*$/;
const relativeId = /^(?:[A-Za-z0-9_@.-]+\/)*[A-Za-z0-9_@.-]+(?:\?[A-Za-z0-9_=&.:%-]+)?$/;

export function publicModuleId(id, root) {
  let normalized = id.replaceAll('\\', '/').replaceAll('\0', '');
  const project = path.resolve(root).replaceAll('\\', '/').replace(/\/$/, '');
  if (normalized.startsWith('/@fs/')) normalized = normalized.slice(4);
  const dependency = normalized.lastIndexOf('/node_modules/');
  if (dependency >= 0) normalized = normalized.slice(dependency + 1);
  else if (normalized.startsWith(project + '/')) normalized = normalized.slice(project.length + 1);
  if (!validPublicModuleId(normalized)) throw new Error(`Unrepresentable browser module ID: ${id}`);
  return normalized;
}

export function validPublicModuleId(id) {
  return typeof id === 'string' && (virtualId.test(id)
    || (relativeId.test(id) && !id.split(/[/?]/).some((part) => part === '.' || part === '..')));
}

export function captureBundle(bundle, root, records, phase) {
  for (const chunk of Object.values(bundle)) {
    if (chunk.type !== 'chunk') continue; // Emitted assets require their own authenticated recipe.
    const modules = Object.keys(chunk.modules).map((id) => publicModuleId(id, root)).sort();
    if (!modules.length) throw new Error(`No source modules for JavaScript chunk: ${chunk.fileName}`);
    records.set(chunk.fileName, { kind: 'bundle-chunk', phase, file: chunk.fileName, sha256: digest(chunk.code), modules });
  }
}

export function provenancePlugin(root, records) {
  return {
    name: 'sema-search-module-provenance',
    apply: 'build',
    enforce: 'post',
    generateBundle: {
      order: 'post',
      handler(_options, bundle) {
        // Astro's client environment can inherit build.ssr=true; consumer is
        // the actual environment boundary, including separately built workers.
        if (this.environment?.config.consumer === 'client') captureBundle(bundle, root(), records, 'generate-bundle-final');
      },
    },
    writeBundle: {
      order: 'post',
      sequential: true,
      handler(_options, bundle) {
        // Vite import analysis / Astro chunk rewrites can modify code after ordinary
        // generateBundle hooks. Bind the bytes actually handed to the final writer.
        if (this.environment?.config.consumer === 'client') captureBundle(bundle, root(), records, 'write-bundle-final');
      },
    },
  };
}

export async function generatedAssetRules(root) {
  const document = JSON.parse(await readFile(path.join(root, 'scripts/search-generated-assets.json'), 'utf8'));
  const lock = JSON.parse(await readFile(path.join(root, 'package-lock.json'), 'utf8'));
  if (document.schema !== 'sema.generated-browser-assets/v1' || !Array.isArray(document.assets)) throw new Error('Invalid generated browser asset recipes');
  const hashes = new Set();
  for (const rule of document.assets) {
    if (rule.kind !== 'generated-js' || !/^[a-f0-9]{64}$/.test(rule.sha256) || hashes.has(rule.sha256)
      || !Number.isSafeInteger(rule.bytes) || rule.bytes < 1 || !rule.recipe
      || !Array.isArray(rule.modules) || !rule.modules.length || !rule.modules.every(validPublicModuleId)
      || !Array.isArray(rule.sources) || !rule.sources.length) throw new Error('Incomplete generated browser asset recipe');
    hashes.add(rule.sha256);
    for (const source of rule.sources) {
      if (!validPublicModuleId(source.path) || !source.path.startsWith(source.packageKey + '/')) throw new Error('Invalid generated asset source path');
      const installed = lock.packages[source.packageKey];
      if (!installed || installed.version !== source.version || installed.integrity !== source.integrity) throw new Error(`Generated asset package identity changed: ${source.packageKey}`);
      if (digest(await readFile(path.join(root, source.path))) !== source.sha256) throw new Error(`Generated asset primary source changed: ${source.path}`);
    }
    if (rule.modules.some((module) => !rule.sources.some((source) => source.path === module))) throw new Error('Generated asset module lacks authenticated source');
  }
  return document.assets;
}

export function browserAssetProvenance(content, file, bundled, generated) {
  const sha256 = digest(content);
  const chunk = bundled.get(file);
  if (chunk && chunk.sha256 === sha256 && chunk.modules.length) {
    return { file, sha256, modules: chunk.modules, provenance: { kind: chunk.kind, phase: chunk.phase, file: chunk.file } };
  }
  const rule = generated.find((entry) => entry.sha256 === sha256 && entry.bytes === content.byteLength);
  if (rule) {
    return { file, sha256, modules: rule.modules, provenance: { kind: rule.kind, recipe: rule.recipe, sources: rule.sources } };
  }
  throw new Error(`Unexplained emitted JavaScript: ${file}; final chunk provenance or authenticated generated-asset recipe required`);
}
