import { createHash } from 'node:crypto';
import { readdir, readFile, mkdir, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { parse } from 'parse5';
import MiniSearch from 'minisearch';
import { SEARCH_SCHEMA, MAX_INDEX_BYTES, MAX_DOCUMENTS, MAX_SECTION_CHARS, MAX_LABEL_CHARS, MAX_URL_CHARS, INDEX_OPTIONS } from '../src/search/contract.mjs';
import { provenancePlugin, generatedAssetRules, browserAssetProvenance } from './search-provenance.mjs';

const digest = (bytes) => createHash('sha256').update(bytes).digest('hex');
const attrs = (node) => Object.fromEntries((node.attrs ?? []).map(({ name, value }) => [name, value]));
const children = (node) => node.childNodes ?? [];
const hasClass = (node, name) => (attrs(node).class ?? '').split(/\s+/).includes(name);
export const hidden = (node) => {
  const a = attrs(node);
  // Inactive Starlight tabs are alternate documentation, not omitted content.
  const documentationPanel = a.role === 'tabpanel' && node.parentNode?.tagName === 'starlight-tabs';
  return ['script', 'style', 'nav', 'button', 'svg', 'template'].includes(node.tagName)
    || (Object.hasOwn(a, 'hidden') && !documentationPanel) || a['aria-hidden'] === 'true' || a.role === 'tablist'
    || Object.hasOwn(a, 'data-search-ignore') || Object.hasOwn(a, 'data-pagefind-ignore')
    || hasClass(node, 'sr-only') || hasClass(node, 'visually-hidden');
};
function find(node, predicate) {
  if (predicate(node)) return node;
  for (const child of children(node)) { const found = find(child, predicate); if (found) return found; }
}
function text(node) {
  if (hidden(node)) return '';
  if (node.nodeName === '#text') return node.value;
  const value = children(node).map(text).join('');
  return ['p', 'div', 'li', 'tr', 'td', 'th', 'pre', 'br', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6'].includes(node.tagName) ? ` ${value} ` : value;
}
const clean = (value) => value.replace(/\s+/gu, ' ').trim();
async function filesIn(dir) {
  const files = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const file = path.join(dir, entry.name);
    if (entry.isSymbolicLink()) throw new Error(`Search inputs must not be symlinks: ${file}`);
    if (entry.isDirectory()) files.push(...await filesIn(file));
    else if (entry.isFile()) files.push(file);
  }
  return files.sort();
}
function chunks(value) {
  const result = [];
  while (value.length > MAX_SECTION_CHARS) {
    const boundary = value.lastIndexOf(' ', MAX_SECTION_CHARS);
    const end = boundary > MAX_SECTION_CHARS / 2 ? boundary : MAX_SECTION_CHARS;
    result.push(value.slice(0, end));
    value = value.slice(end).trimStart();
  }
  if (value) result.push(value);
  return result;
}

export default function searchIndex() {
  let root;
  let site;
  let base;
  const bundled = new Map();
  const collectModules = () => provenancePlugin(() => root, bundled);
  return {
    name: 'sema-source-bound-search',
    hooks: {
      'astro:config:setup'({ updateConfig }) {
        updateConfig({ vite: { plugins: [collectModules()], worker: { plugins: () => [collectModules()] } } });
      },
      'astro:config:done'({ config }) { root = path.resolve(fileURLToPath(config.root)); site = config.site; base = config.base; },
      async 'astro:build:done'({ dir, logger }) {
        const output = fileURLToPath(dir);
        const generated = await generatedAssetRules(root);
        const documents = [];
        const pages = [];
        const excluded = [];
        const inputs = [];
        const assets = [];
        // Bind the actual source tree and route/heading renderer inputs, not a copied page list.
        for (const folder of ['src', 'scripts']) {
          for (const file of await filesIn(path.join(root, folder))) {
            inputs.push({ path: path.relative(root, file).split(path.sep).join('/'), sha256: digest(await readFile(file)) });
          }
        }
        for (const file of ['astro.config.mjs', 'package.json', 'package-lock.json']) {
          inputs.push({ path: file, sha256: digest(await readFile(path.join(root, file))) });
        }
        inputs.sort((a, b) => a.path.localeCompare(b.path));
        for (const file of await filesIn(output)) {
          const relative = path.relative(output, file).split(path.sep).join('/');
          if (/\.(?:js|mjs)$/.test(relative)) {
            const provenance = browserAssetProvenance(await readFile(file), relative, bundled, generated);
            const { modules } = provenance;
            if (modules.some((id) => /(?:^|\/)(?:@pagefind|pagefind|parse5|entities)(?:\/|$)/i.test(id))) {
              throw new Error(`Forbidden search/browser build-only dependency: ${relative}`);
            }
            assets.push(provenance);
          }
          if (/pagefind/i.test(relative) || /\.wasm(?:\.|$)/i.test(relative)) throw new Error(`Forbidden retired search payload: ${relative}`);
          if (/\.(?:js|mjs|css)$/.test(relative) && /pagefind|pagefind_microjson/i.test(await readFile(file, 'utf8'))) {
            throw new Error(`Retired search implementation in emitted asset: ${relative}`);
          }
          if (!relative.endsWith('.html')) continue;
          const html = await readFile(file);
          const tree = parse(html.toString('utf8'));
          const main = find(tree, (node) => node.tagName === 'main');
          const body = main && find(main, (node) => hasClass(node, 'sl-markdown-content'));
          const titleNode = main && find(main, (node) => node.tagName === 'h1');
          const canonical = find(tree, (node) => node.tagName === 'link' && attrs(node).rel === 'canonical');
          const robots = find(tree, (node) => node.tagName === 'meta' && attrs(node).name === 'robots');
          if (!body || !titleNode || !canonical || /(?:noindex|none)/i.test(attrs(robots ?? {}).content ?? '')) {
            excluded.push({ file: relative, reason: 'Not a canonical, indexable Starlight document' }); continue;
          }
          const url = new URL(attrs(canonical).href, site);
          if (url.origin !== new URL(site).origin) throw new Error(`Off-origin canonical: ${relative}`);
          const route = url.pathname;
          const segments = route.slice(base.length).split('/').filter(Boolean);
          if (segments[0] === 'legal' || segments.at(-1) === '404') {
            excluded.push({ file: relative, reason: 'Legal bulk or error page' }); continue;
          }
          const title = clean(text(titleNode));
          const topic = segments.length > 1 ? segments[0].replaceAll('-', ' ') : 'Start here';
          let section = '';
          let anchor = '';
          let parts = [];
          const firstRecord = documents.length;
          const flush = () => {
            const passage = clean(parts.join(''));
            if (!passage && !section) { parts = []; return; }
            // Keep a real heading-only section navigable, without empty intro duplicates.
            const passages = chunks(passage || section);
            const destination = route + (anchor ? `#${encodeURIComponent(anchor)}` : '');
            if ([title, topic, section].some((label) => label.length > MAX_LABEL_CHARS) || destination.length > MAX_URL_CHARS) {
              throw new Error(`Search label or destination exceeds reviewed bounds: ${route}`);
            }
            for (const part of passages) {
              documents.push({ id: documents.length, title, topic, section, url: destination, text: part });
              if (documents.length > MAX_DOCUMENTS) throw new Error(`Search exceeds ${MAX_DOCUMENTS} records; review corpus bounds`);
            }
            parts = [];
          };
          const visit = (node) => {
            if (hidden(node)) return;
            if (/^h[1-6]$/.test(node.tagName ?? '')) {
              flush(); section = clean(text(node)); anchor = attrs(node).id ?? '';
              if (!anchor) throw new Error(`Rendered heading lacks canonical anchor: ${route}: ${section}`);
              return;
            }
            if (node.nodeName === '#text') { parts.push(node.value); return; }
            if (['p', 'div', 'li', 'tr', 'td', 'th', 'pre', 'br'].includes(node.tagName)) parts.push(' ');
            for (const child of children(node)) visit(child);
            if (['p', 'div', 'li', 'tr', 'td', 'th', 'pre', 'br'].includes(node.tagName)) parts.push(' ');
          };
          visit(body); flush();
          if (documents.length === firstRecord) { parts = [title]; flush(); }
          pages.push({ file: relative, url: route, title, sha256: digest(html) });
        }
        if (!pages.length || !documents.length) throw new Error('No canonical documentation was indexed');
        if (!assets.some((asset) => asset.modules.some((id) => id.includes('node_modules/minisearch/')))) {
          throw new Error('Emitted MiniSearch worker lacks build-module provenance');
        }
        const index = new MiniSearch(INDEX_OPTIONS);
        index.addAll(documents);
        const sourceDigest = digest(JSON.stringify(inputs));
        const payload = JSON.stringify({ schema: SEARCH_SCHEMA, sourceDigest, documentCount: documents.length, index: index.toJSON() });
        const bytes = Buffer.byteLength(payload);
        if (bytes > MAX_INDEX_BYTES) throw new Error(`Search index ${bytes} exceeds ${MAX_INDEX_BYTES} bytes; review corpus bounds`);
        const searchDir = path.join(output, 'search');
        await mkdir(searchDir, { recursive: true });
        await writeFile(path.join(searchDir, 'index.json'), payload);
        await writeFile(path.join(searchDir, 'manifest.json'), JSON.stringify({ schema: SEARCH_SCHEMA, sourceDigest, inputs, pages, excluded, assets, documentCount: documents.length, index: { path: 'search/index.json', sha256: digest(payload), bytes } }, null, 2) + '\n');
        logger.info(`Search: ${pages.length} canonical pages, ${documents.length} section passages, ${bytes} bytes`);
      },
    },
  };
}
