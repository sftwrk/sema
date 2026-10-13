#!/usr/bin/env node
/**
 * generate-reference.mjs — the Sema docs reference pipeline.
 *
 * Produces the *generated* half of the site (the hand-authored guides live
 * beside it and are never touched here). Authoritative inputs and outputs:
 *
 *   1. docs/LANGUAGE.md   → reference/language-spec/NN-<slug>.md   (the normative spec, per §)
 *   2. `sema doc` (stdlib)→ reference/stdlib-api/<module>.md        (reflected stdlib API)
 *   3. `sema doc` (registry) → reference/native-api/<module>.md      (native API)
 *   4. `sema doc` (examples) + source → reference/examples-api/<name>.md (worked corpus)
 *   5. grammar/sema.ebnf  → reference/grammar.md                    (the grammar, in sync)
 *   6. editors/vscode/syntaxes/sema.tmLanguage.json → src/grammars/sema.tmLanguage.json
 *
 * Run it wherever the Sema toolchain + repo exist (`npm run generate`, or the
 * `sema-docs-generate` make target). Output is committed so the deploy image is a
 * pure `astro build` with no toolchain dependency. Re-run after any language or
 * stdlib change — this is the "docs stay in sync with the compiler" guarantee.
 *
 * `--check` verifies the committed output is up to date (for CI) without writing.
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { verifiedCompiler } from './compiler-identity.mjs';

const HERE = path.dirname(fileURLToPath(import.meta.url)); // docs-site/scripts
const SITE = path.resolve(HERE, '..'); // docs-site
const SEMA = path.resolve(SITE, '..'); // sema/
const REPO_ROOT = path.resolve(SEMA, '..'); // cortex repo root (holds .agents)
const DOCS = path.join(SITE, 'src/content/docs');
// The stdlib is authored inside the runtime crate — that is the tree
// `crates/sema-runtime/src/stdlib.rs` embeds via `include_str!`, so it is the only
// copy that ships. The former repo-root `stdlib/sema/` duplicate was stale and is gone.
const STDLIB_REL = 'crates/sema-runtime/assets/stdlib/sema';
const STDLIB_DIR = path.join(SEMA, STDLIB_REL);
const CHECK = process.argv.includes('--check');

const written = new Map(); // relpath -> content (for --check)
const checkedDirs = new Set();

const NATIVE_API = new Map([
  ['native-builtins', ['Builtins', 'Ambient constructors, tensor operations, and numeric builtins.']],
  ['native-cas', ['cas', 'Pinned bounded external symbolic-computation operations.']],
  ['native-equation', ['Equation operators', 'Differential and symbolic operators available inside equation blocks.']],
  ['native-latex', ['latex', 'Native bounded LaTeX rendering operations.']],
  ['native-lean', ['lean', 'Native bounded Lean theorem-prover adapter operations.']],
  ['native-math', ['math', 'Native scalar and tensor scientific-math operations.']],
  ['native-python', ['python', 'Governed persistent Python bridge operations.']],
  ['native-smt', ['smt', 'Native bounded QF_LIA/QF_LRA decision operations.']],
]);

const CLI = verifiedCompiler(SEMA);
const REPOSITORY = 'https://github.com/Xpitfire/sema/blob/main';
const SKILL_SOURCE = path.join(SEMA, 'docs/skills/sema-language/SKILL.md');
const PYTHON = process.env.SEMA_EXAMPLES_PYTHON;
if (!PYTHON || !path.isAbsolute(PYTHON)) throw new Error('Set SEMA_EXAMPLES_PYTHON to the pinned managed Python 3.12.12 executable.');

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

function slugify(s) {
  return s
    .toLowerCase()
    .replace(/[`'".,()/]/g, '')
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
}

/** Heading anchor as Starlight renders it (github-slugger): drop punctuation, keep letters/digits. */
function headingAnchor(text) {
  // Remove every character that is not a letter, mark, digit, space, `_` or `-`;
  // then each single space becomes one hyphen (so ` / ` yields `--`).
  return text.toLowerCase().replace(/[^\p{L}\p{M}\p{N}\s_-]/gu, '').replace(/ /g, '-');
}

function sectionAnchors(section) {
  const anchors = new Set([headingAnchor(`${section.num}. ${section.title}`)]);
  let inFence = false;
  for (const line of section.body) {
    if (/^(```+|~~~+)/.test(line.trim())) inFence = !inFence;
    // A Markdown ATX heading line (`##`…`######` followed by its text).
    const heading = !inFence && line.match(/^#{2,6}\s+(.*?)\s*$/);
    if (heading) anchors.add(headingAnchor(heading[1]));
  }
  return anchors;
}

/**
 * LANGUAGE.md is one document, so it links between sections with bare `#anchor`
 * fragments. Once split into pages, a fragment owned by another section must
 * name that section's page; fragments on the same page stay unchanged.
 */
function rewriteSectionAnchors(md, ownAnchors, anchorPages) {
  // `](#fragment)` — a Markdown link whose target is a same-document fragment.
  return md.replace(/\]\(#([^)\s]+)\)/g, (match, anchor) => {
    const page = anchorPages.get(anchor);
    return ownAnchors.has(anchor) || !page ? match : `](/reference/language-spec/${page}/#${anchor})`;
  });
}

function frontmatter(fields) {
  const lines = ['---'];
  for (const [k, v] of Object.entries(fields)) {
    if (v === undefined || v === null) continue;
    if (typeof v === 'object') {
      lines.push(`${k}:`);
      for (const [sk, sv] of Object.entries(v)) lines.push(`  ${sk}: ${sv}`);
    } else {
      lines.push(`${k}: ${JSON.stringify(v)}`);
    }
  }
  lines.push('---', '');
  return lines.join('\n');
}

/**
 * Make a Markdown body safe for Astro's `.md` (CommonMark) pipeline: raw `<...>`
 * that looks like an HTML/JSX tag is silently dropped by the renderer, so escape
 * angle brackets *outside* code fences and inline code, while preserving genuine
 * autolinks (`<https://…>`, `<mailto:…>`).
 */
function sanitizeProse(md) {
  const lines = md.split('\n');
  let inFence = false;
  let fenceMarker = '';
  const out = [];
  for (const line of lines) {
    const fenceMatch = line.match(/^(\s*)(```+|~~~+)/);
    if (fenceMatch) {
      const marker = fenceMatch[2];
      if (!inFence) {
        inFence = true;
        fenceMarker = marker[0];
      } else if (marker[0] === fenceMarker) {
        inFence = false;
      }
      out.push(line);
      continue;
    }
    if (inFence) {
      out.push(line);
      continue;
    }
    out.push(escapeInline(line));
  }
  return out.join('\n');
}

function escapeInline(line) {
  // Split on inline code spans (backticks); only escape the non-code segments.
  const parts = line.split(/(`[^`]*`)/g);
  return parts
    .map((part) => {
      if (part.startsWith('`') && part.endsWith('`')) return part; // inline code
      // preserve autolinks <http…> / <mailto:…>
      const tokens = part.split(/(<(?:https?:\/\/|mailto:)[^>]+>)/g);
      return tokens
        .map((t) =>
          t.startsWith('<') && t.endsWith('>') && /^(https?:\/\/|mailto:)/.test(t.slice(1))
            ? t
            : t.replace(/</g, '&lt;').replace(/>/g, '&gt;'),
        )
        .join('');
    })
    .join('');
}

function demoteHeadings(md) {
  // Reduce every heading one level (the section's own `##` becomes the page title).
  return md
    .split('\n')
    .map((line) => {
      const m = line.match(/^(#{2,6})\s+(.*)$/);
      if (!m) return line;
      return '#'.repeat(m[1].length - 1) + ' ' + m[2];
    })
    .join('\n');
}

function write(relPath, content) {
  written.set(relPath, content);
  if (CHECK) {
    const abs = path.join(DOCS, relPath);
    const existing = fs.existsSync(abs) ? fs.readFileSync(abs, 'utf-8') : null;
    if (existing !== content) {
      console.error(`[out-of-date] ${relPath}`);
      process.exitCode = 3;
    }
    return;
  }
  const abs = path.join(DOCS, relPath);
  fs.mkdirSync(path.dirname(abs), { recursive: true });
  fs.writeFileSync(abs, content);
}

function cleanDir(rel) {
  if (CHECK) {
    checkedDirs.add(rel);
    return;
  }
  const abs = path.join(DOCS, rel);
  if (fs.existsSync(abs)) fs.rmSync(abs, { recursive: true, force: true });
  fs.mkdirSync(abs, { recursive: true });
}

function checkStaleGeneratedFiles() {
  for (const relDir of checkedDirs) {
    const absDir = path.join(DOCS, relDir);
    if (!fs.existsSync(absDir)) continue;
    for (const file of fs.readdirSync(absDir)) {
      const rel = path.join(relDir, file);
      if (fs.statSync(path.join(DOCS, rel)).isFile() && !written.has(rel)) {
        console.error(`[stale] ${rel}`);
        process.exitCode = 3;
      }
    }
  }
}

function sema(args, opts = {}) {
  try {
    return execFileSync(CLI, args, { encoding: 'utf-8', timeout: 120_000, maxBuffer: 64 * 1024 * 1024, ...opts });
  } catch (error) {
    throw new Error(`sema ${args.join(' ')} failed: ${error.stderr?.toString() ?? error.message}`, { cause: error });
  }
}

// ---------------------------------------------------------------------------
// citation plumbing
// ---------------------------------------------------------------------------

const CITATIONS_PAGE = '/reference/citations/';

/**
 * The design docs cite sibling repo files (`./research/05-*.md`, `./BRIEF.md`).
 * Preserve each document and section anchor at its actual repository route.
 * Related-reading pages are not interchangeable with the cited evidence.
 */
function rewriteRepoLinks(md) {
  return md
    .replace(/\]\(\.\/([^\s)]+\.md(?:#[^)]*)?)\)/g, (_match, target) => `](${REPOSITORY}/docs/${target})`);
}

function citedDigests(specSrc) {
  const nums = new Set();
  for (const m of specSrc.matchAll(/\.\/research\/(\d\d)-/g)) nums.add(m[1]);
  return [...nums].sort();
}

// ---------------------------------------------------------------------------
// 1. Language spec  (docs/LANGUAGE.md → reference/language-spec/*)
// ---------------------------------------------------------------------------

function genLanguageSpec() {
  const src = fs.readFileSync(path.join(SEMA, 'docs/LANGUAGE.md'), 'utf-8');
  const lines = src.split('\n');
  // Split into top-level `## N. Title` sections.
  const sections = [];
  let current = null;
  let inFence = false;
  for (const line of lines) {
    if (/^(```+|~~~+)/.test(line.trim())) inFence = !inFence;
    const m = !inFence && line.match(/^##\s+(\d+)\.\s+(.*)$/);
    if (m) {
      current = { num: Number(m[1]), title: m[2].trim(), body: [] };
      sections.push(current);
    } else if (current) {
      current.body.push(line);
    }
  }
  cleanDir('reference/language-spec');
  const order = new Map([
    [1, 10], [2, 20], [3, 30], [4, 40], [5, 50],
    [6, 60], [7, 70], [8, 80], [9, 90],
  ]);
  const pageSlug = (s) => `${String(s.num).padStart(2, '0')}-${slugify(s.title)}`;
  const anchorsBySection = new Map(sections.map((s) => [s, sectionAnchors(s)]));
  const anchorPages = new Map();
  for (const [s, anchors] of anchorsBySection) {
    for (const anchor of anchors) if (!anchorPages.has(anchor)) anchorPages.set(anchor, pageSlug(s));
  }
  for (const s of sections) {
    const slug = pageSlug(s);
    const body = rewriteSectionAnchors(
      rewriteRepoLinks(sanitizeProse(demoteHeadings(s.body.join('\n').trim()))),
      anchorsBySection.get(s),
      anchorPages,
    ).replaceAll('```ebnf', '```text');
    const fm = frontmatter({
      title: `§${s.num}. ${s.title}`,
      description: `Sema language specification — §${s.num} ${s.title}.`,
      sidebar: { order: order.get(s.num) ?? s.num * 10 },
    });
    write(
      `reference/language-spec/${slug}.md`,
      `${fm}> Generated from \`docs/LANGUAGE.md\` §${s.num}. This is the normative specification; ` +
        `for a guided tour see the Language and Neurosymbolic sections. Citation keys like ` +
        `\`05 §4.4\` resolve on [Citations & Sources](${CITATIONS_PAGE}).\n\n${body}\n`,
    );
  }
  console.log(`  language-spec: ${sections.length} sections`);
}

// ---------------------------------------------------------------------------
// 2. Stdlib API  (sema doc over a temp project of the stdlib sources)
// ---------------------------------------------------------------------------

function docProjectToMarkdownFiles(projectDir) {
  // Run `sema doc <project> --out <tmp>` and return {module: markdown}.
  const outDir = fs.mkdtempSync(path.join(os.tmpdir(), 'sema-doc-'));
  try {
    sema(['doc', projectDir, '--out', outDir], { stdio: ['ignore', 'pipe', 'pipe'] });
    return readDocDir(outDir);
  } finally {
    // Only remove the temporary output this invocation created; project
    // documentation can contain maintained source, not just generated files.
    fs.rmSync(outDir, { recursive: true, force: true });
  }
}

function readDocDir(dir) {
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.md') && f !== 'index.md');
  const result = {};
  for (const f of files) {
    result[f.replace(/\.md$/, '')] = fs.readFileSync(path.join(dir, f), 'utf-8');
  }
  return result;
}

function genStdlibApi() {
  cleanDir('reference/stdlib-api');
  cleanDir('reference/native-api');
  const modules = fs
    .readdirSync(STDLIB_DIR)
    .filter((f) => f.endsWith('.sema'))
    .map((f) => f.replace(/\.sema$/, ''));
  // Ask the runtime for its actual embedded import surface, not a project copy.
  const docs = docProjectToMarkdownFiles('--stdlib');
  for (const module of [...modules, ...NATIVE_API.keys()]) {
    if (!docs[module]?.trim()) throw new Error(`Missing required reflected module: ${module}`);
  }
  let count = 0;
  for (const m of modules) {
    const body = docs[m];
    if (!body) continue;
    const order = 10 + count;
    const fm = frontmatter({
      title: `std.${m}`,
      description: `Reflected API reference for the Sema standard-library module std.${m}.`,
      sidebar: { order },
    });
    // Narrative guides are curated; only link one when it actually exists.
    const guide = fs.existsSync(path.join(DOCS, `stdlib/${m}.md`))
      ? ` For a narrative introduction see [std.${m}](/stdlib/${m}/).`
      : '';
    write(
      `reference/stdlib-api/${m}.md`,
      `${fm}> Generated by \`sema doc\` from \`${STDLIB_REL}/${m}.sema\` and the implemented native export registry. Import with \`from std.${m} import …\`.` +
        `${guide}\n\n${sanitizeProse(demoteHeadings(body)).trimEnd()}\n`,
    );
    count++;
  }
  let nativeCount = 0;
  for (const [module, [title, description]] of NATIVE_API) {
    const body = docs[module];
    if (!body) continue;
    const fm = frontmatter({
      title,
      description,
      sidebar: { order: 10 + nativeCount },
    });
    write(
      `reference/native-api/${module}.md`,
      `${fm}> Generated by \`sema doc\` from the compiler's authoritative native-signature registry.\n\n` +
        `${sanitizeProse(demoteHeadings(body))}\n`,
    );
    nativeCount++;
  }
  console.log(`  stdlib-api: ${count} modules`);
  console.log(`  native-api: ${nativeCount} modules`);
}

// ---------------------------------------------------------------------------
// 3. Examples  (source + sema doc per example project)
// ---------------------------------------------------------------------------

function genExamples() {
  const manifest = JSON.parse(fs.readFileSync(path.join(SEMA, 'scripts/examples-manifest.json'), 'utf8'));
  const invokeInventory = (args) => JSON.parse(execFileSync(PYTHON, [
    path.join(SEMA, 'scripts/examples_manifest.py'), ...args, '--root', SEMA,
  ], { encoding: 'utf8', timeout: 120_000, maxBuffer: 16 * 1024 * 1024 }));
  const reconciled = invokeInventory(['inventory']);
  if (JSON.stringify(reconciled.entries) !== JSON.stringify(manifest.entries.map(row => row.id))) {
    throw new Error('Documentation inventory differs from canonical release inventory');
  }
  cleanDir('reference/examples-api');
  let count = 0;
  for (const row of manifest.entries) {
    const projectDir = path.join(SEMA, row.project);
    const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'sema-doc-example-'));
    let api;
    try {
      const admitted = invokeInventory(['isolate', '--id', row.id, '--work', scratch, '--binary', CLI]);
      api = docProjectToMarkdownFiles(admitted.project);
    } finally {
      fs.rmSync(scratch, { recursive: true, force: true });
    }
    const modules = Object.keys(api).filter(module => !NATIVE_API.has(module)).sort();
    if (!modules.length) throw new Error(`No reflected project modules: ${row.id}`);
    const source = fs.readFileSync(path.join(projectDir, row.entry), 'utf8').trimEnd().split('\n');
    const parts = [frontmatter({ title: row.id, description: row.description, sidebar: { order: 10 + count } })];
    parts.push(`> ${row.description}\n`);
    parts.push(`Classification: **${row.kind}**. Required assurance: **${row.grade ?? 'not applicable (intentional rejection)'}**. These are requirements, not a claim of passing evidence.\n`);
    parts.push(`The [canonical release manifest](${REPOSITORY}/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.\n`);
    const readme = path.join(projectDir, 'README.md');
    if (fs.existsSync(readme)) parts.push(`Read the maintained [project README and prerequisites](${REPOSITORY}/${row.project}/README.md) before running.\n`);
    else parts.push('This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.\n');
    parts.push('## Profiles and prerequisites\n');
    for (const profile of row.profiles) {
      parts.push(`- **${profile.id}**: lane \`${profile.lane}\`, expected \`${profile.expected}\`; program arguments \`${JSON.stringify(profile.args)}\`.`);
      if (profile.prerequisites?.length) parts.push(`  Prerequisites: ${profile.prerequisites.join('; ')}.`);
      parts.push(`  Explicit profile environment: \`${JSON.stringify(profile.env ?? {})}\`.`);
    }
    parts.push('\n## Source preview\n');
    parts.push(`Named real-context fragment: [\`${row.project}/${row.entry}\`](${REPOSITORY}/${row.project}/${row.entry}), lines 1–${Math.min(source.length, 80)} of ${source.length}. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.\n`);
    parts.push('```text\n' + source.slice(0, 80).join('\n') + '\n```\n');
    parts.push(`The complete [source tree](https://github.com/Xpitfire/sema/tree/main/${row.project}) contains ${row.source.length} admitted source files and ${row.data.length} admitted data files. No source or data is silently treated as optional.\n`);
    parts.push('## Reflected module inventory\n');
    parts.push('Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).\n');
    parts.push(modules.map(module => `- \`${module}\``).join('\n'));
    write(`reference/examples-api/${row.id}.md`, parts.join('\n') + '\n');
    count++;
  }
  const inventory = [frontmatter({ title: 'Example release inventory', description: 'Canonical example, pilot, benchmark and SDK consumer lanes.' }),
    'Generated from `scripts/examples-manifest.json`; a portable PASS is not full-release qualification. Required grade/lane values below are acceptance contracts, not fresh results.\n',
    '| Entry | Classification | Required grade | Profile | Lane |', '|---|---|---|---|---|'];
  for (const row of manifest.entries) for (const profile of row.profiles) {
    inventory.push(`| [${row.id}](/reference/examples-api/${row.id}/) | ${row.kind} | ${row.grade ?? 'n/a'} | ${profile.id} | ${profile.lane} |`);
  }
  inventory.push('\n## Canonical SDK packages\n');
  for (const pkg of manifest.packages) inventory.push(`- \`${pkg.namespace}\` ${pkg.version}: [\`${pkg.project}\`](https://github.com/Xpitfire/sema/tree/main/${pkg.project}); install with the real \`sema add\` command in each fresh consumer root. Installer does not supply a version/hash lock; the gate compares installed bytes.`);
  inventory.push('\n## External and lifecycle lanes\n');
  for (const lane of manifest.external_lanes) inventory.push(`- **${lane.id}**: ${lane.prerequisites.join('; ')}. Missing/unexercised prerequisites remain BLOCKED/INCOMPLETE, not PASS.`);
  write('reference/examples-api/inventory.md', inventory.join('\n') + '\n');
  console.log(`  examples-api: ${count} bounded galleries plus canonical consumer inventory`);
}

// ---------------------------------------------------------------------------
// 4. Grammar  (grammar/sema.ebnf → reference/grammar.md)
// ---------------------------------------------------------------------------

function genGrammar() {
  const ebnfPath = path.join(SEMA, 'grammar/sema.ebnf');
  if (!fs.existsSync(ebnfPath)) {
    throw new Error('Required input missing: grammar/sema.ebnf');
  }
  const ebnf = fs.readFileSync(ebnfPath, 'utf-8').trimEnd();
  const fm = frontmatter({
    title: 'Grammar (EBNF)',
    description: 'The complete Sema grammar in EBNF, generated from grammar/sema.ebnf.',
  });
  write(
    'reference/grammar.md',
    `${fm}> Generated from \`grammar/sema.ebnf\`, the single source of truth kept in sync with the ` +
      `spec by \`grammar/check-drift.sh\`.\n\n\`\`\`text\n${ebnf}\n\`\`\`\n`,
  );
  console.log('  grammar: 1 file');
}

// ---------------------------------------------------------------------------
// 4b. Citations & sources  (BRIEF §1.1 + LANGUAGE.md links → reference/citations.md)
// ---------------------------------------------------------------------------

/** The pattern-origin table in BRIEF.md §1.1 is the single source of truth for provenance. */
function parseOriginsTable() {
  const brief = fs.readFileSync(path.join(SEMA, 'docs/BRIEF.md'), 'utf-8');
  const marker = '### 1.1 Where the patterns come from';
  const idx = brief.indexOf(marker);
  if (idx < 0) throw new Error(`BRIEF.md: "${marker}" not found — citations page cannot be built`);
  // Bound the scan to the FIRST contiguous run of table rows after the marker: slicing to the
  // next `## ` would swallow a later `### 1.x` table and emit its header as two data rows.
  const after = brief.slice(idx + marker.length).split('\n');
  const start = after.findIndex((l) => l.startsWith('|'));
  if (start < 0) throw new Error('BRIEF.md §1.1: origins table not found after the heading');
  const rows = [];
  for (let i = start; i < after.length && after[i].startsWith('|'); i++) rows.push(after[i].trim());
  if (rows.length < 3) throw new Error('BRIEF.md §1.1: origins table has no rows');
  return rows.slice(2); // drop the header and the |---|---| separator
}

/**
 * Every external work the spec links, deduplicated by URL and tagged with the spec sections that
 * cite it. Link labels wrap across source lines in the design docs, so fenced code is masked to
 * blank lines (preserving line numbers) and the scan runs over the whole document; the richest
 * label seen for a URL wins, because the same work is often cited once by name and once by bare
 * arXiv id. Everything is derived locally, keeping generation hermetic.
 */
function parseSpecBibliography(specSrc) {
  const lines = specSrc.split('\n');
  const masked = [];
  const sectionOf = [];
  let inFence = false;
  let section = null;
  for (const line of lines) {
    if (/^(```+|~~~+)/.test(line.trim())) inFence = !inFence;
    const head = !inFence && line.match(/^##\s+(\d+)\./);
    if (head) section = head[1];
    sectionOf.push(section);
    masked.push(inFence || /^(```+|~~~+)/.test(line.trim()) ? '' : line);
  }
  // line-start offsets into the joined masked text, for match-index → line lookup
  const starts = [];
  let acc = 0;
  for (const l of masked) {
    starts.push(acc);
    acc += l.length + 1;
  }
  const text = masked.join('\n');
  const seen = new Map(); // url -> { label, sections:Set }
  let cursor = 0;
  for (const m of text.matchAll(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g)) {
    while (cursor + 1 < starts.length && starts[cursor + 1] <= m.index) cursor++;
    const label = m[1].replace(/\s+/g, ' ').trim();
    const entry = seen.get(m[2]) ?? { label, sections: new Set() };
    if (label.length > entry.label.length) entry.label = label; // richest label wins
    if (sectionOf[cursor]) entry.sections.add(sectionOf[cursor]);
    seen.set(m[2], entry);
  }
  return [...seen.entries()]
    .map(([url, { label, sections }]) => ({
      url,
      label,
      sections: [...sections].sort((a, b) => Number(a) - Number(b)),
    }))
    .sort((a, b) => a.label.localeCompare(b.label, 'en'));
}

function digestTitle(num) {
  const dir = path.join(SEMA, 'docs/research');
  const file = fs.existsSync(dir) ? fs.readdirSync(dir).find((f) => f.startsWith(`${num}-`)) : null;
  if (!file) return null;
  const head = fs.readFileSync(path.join(dir, file), 'utf-8').split('\n').find((l) => l.startsWith('# '));
  return (head ?? '')
    .replace(/^#\s*/, '')
    .replace(/^\d\d\s*[—–-]\s*/, '')
    .replace(/\s*[—–-]\s*research for.*$/i, '')
    .trim();
}

function genCitations() {
  const specSrc = fs.readFileSync(path.join(SEMA, 'docs/LANGUAGE.md'), 'utf-8');
  const origins = parseOriginsTable();
  const biblio = parseSpecBibliography(specSrc);
  const digests = citedDigests(specSrc);

  const fm = frontmatter({
    title: 'Citations & Sources',
    description:
      'Where every Sema construct comes from: the originating publication behind each language ' +
      'pattern, every external work the specification cites, and what the internal design ' +
      'digest keys refer to.',
    sidebar: { order: 45 },
  });

  const out = [];
  out.push(
    'This index covers Markdown publication links in docs/LANGUAGE.md, not every URL embedded in source code. Producer source ledgers remain separate scientific evidence.',
    '',
    '**External publications.** The originating work for a pattern Sema makes native, plus the',
    'empirical studies behind individual design decisions. Each is linked inline in the spec and',
    'listed again here, by DOI or publisher/preprint page.',
    '',
    '**Design digest keys.** Citations shaped like `05 §4.4` or `12 §2.3` point at the research',
    'digests written during the design phase. Exact source links retain their document and',
    'section anchors in the repository; the digest summaries below provide orientation,',
    'not substitute evidence.',
    '',
    '## Origins of the patterns',
    '',
    'Sema does not invent the mechanisms it makes native — it moves published, well-understood',
    'patterns from libraries and harnesses into language semantics, and makes them enforceable at',
    'compile time. This table is generated from the canonical list in `docs/BRIEF.md` §1.1.',
    '',
    '| Pattern Sema makes native | Origin |',
    '|---|---|',
    ...origins,
    '',
    '## External works cited in the specification',
    '',
    `Every external work \`docs/LANGUAGE.md\` links, deduplicated — ${biblio.length} in total. Entry text is`,
    'the label the spec uses at the citation site, so some are bare preprint ids; the section list says',
    'where each one is used.',
    '',
    ...biblio.map((b) => {
      const where = b.sections.length ? ` — cited in ${b.sections.map((s) => `§${s}`).join(', ')}` : '';
      return `- [${b.label}](${b.url})${where}`;
    }),
    '',
    '## Design digests',
    '',
    'Repo-internal research digests from the design phase — evidence and option analysis behind',
    'the decision records. They are not part of the published documentation; the spec cites them',
    'so each decision is traceable to the analysis that produced it.',
    '',
  );
  for (const num of digests) {
    const title = digestTitle(num);
    out.push(`### Digest ${num}`, '', title ? `${title} — repo-internal (\`docs/research/\`).` : 'Repo-internal (`docs/research/`).', '');
  }
  out.push(
    '## Design documents',
    '',
    'The spec also cross-references its sibling design documents. Like the digests, these live in the',
    'repository beside the spec. Exact source links preserve the intended document and anchor;',
    'related reading is not a substitute for a release matrix or producer evidence ledger.',
    '',
    '| Repo document (not published) | Related site reading |',
    '|---|---|',
    '| `BRIEF.md` — the requirements the spec implements | the normative rules throughout the [Language Spec](/reference/language-spec/01-design-principles/) |',
    '| `ROADMAP.md` — phase gates and sequencing | [Decision Log](/reference/decision-log/) |',
    `| [SCIENTIFIC-COMPUTING.md](${REPOSITORY}/docs/SCIENTIFIC-COMPUTING.md) — release matrix | [Equations & Math](/language/equations/) |`,
    `| [PHYSICS.md](${REPOSITORY}/docs/PHYSICS.md) — physical engines and limitations | [Physics Engines](/guides/physics/) |`,
    `| [RUNTIME.md](${REPOSITORY}/docs/RUNTIME.md) — execution boundaries | [Toolchain](/start/toolchain/) |`,
    `| [DEBUGGING.md](${REPOSITORY}/docs/DEBUGGING.md) — journal and debugging contract | [CLI debugging](/reference/cli/#sema-debug) |`,
    `| [INTEROP.md](${REPOSITORY}/docs/INTEROP.md) — bridge/foreign authority | [Python Interop](/guides/python-interop/) |`,
    '| `FUNDAMENTAL_MATHEMATICAL_OPERATORS.md` — the operator inventory behind `equation` | [Native API: math](/reference/native-api/native-math/) |',
    '',
  );

  write('reference/citations.md', `${fm}${out.join('\n')}`);
  console.log(`  citations: ${origins.length} origins, ${biblio.length} external works, ${digests.length} digests`);
}

// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 5. Skill  (canonical docs/skills/sema-language/SKILL.md → public/skills)
// ---------------------------------------------------------------------------

function genSkill() {
  const src = SKILL_SOURCE;
  const destDir = path.join(SITE, 'public/skills/sema-language');
  const dest = path.join(destDir, 'SKILL.md');
  if (!fs.existsSync(src)) {
    throw new Error('Required canonical skill missing: docs/skills/sema-language/SKILL.md');
  }
  const content = fs.readFileSync(src, 'utf-8');
  if (CHECK) {
    const existing = fs.existsSync(dest) ? fs.readFileSync(dest, 'utf-8') : null;
    if (existing !== content) {
      console.error('[out-of-date] public/skills/sema-language/SKILL.md');
      process.exitCode = 3;
    }
    return;
  }
  fs.mkdirSync(destDir, { recursive: true });
  fs.writeFileSync(dest, content);
  console.log('  skill: public/skills/sema-language/SKILL.md');
}

// ---------------------------------------------------------------------------
// 6. Syntax highlighting  (the VS Code TextMate grammar → src/grammars)
// ---------------------------------------------------------------------------

/**
 * `editors/vscode/syntaxes/sema.tmLanguage.json` is the ONE authored TextMate
 * grammar; `astro.config.mjs` and the playground read the staged copy under
 * `src/grammars/`. Two hand-maintained copies of an 850-line file silently
 * diverged (the docs copy had lost `＋`, `÷` and `∛`), so the copy is generated
 * here and `--check` fails CI the moment it drifts again.
 */
function genHighlightGrammar() {
  const src = path.join(SEMA, 'editors/vscode/syntaxes/sema.tmLanguage.json');
  const dest = path.join(SITE, 'src/grammars/sema.tmLanguage.json');
  if (!fs.existsSync(src)) {
    throw new Error('Required highlighting grammar missing: editors/vscode/syntaxes/sema.tmLanguage.json');
  }
  const content = fs.readFileSync(src, 'utf-8');
  if (CHECK) {
    const existing = fs.existsSync(dest) ? fs.readFileSync(dest, 'utf-8') : null;
    if (existing !== content) {
      console.error('[out-of-date] src/grammars/sema.tmLanguage.json');
      process.exitCode = 3;
    }
    return;
  }
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  fs.writeFileSync(dest, content);
  console.log('  highlighting: src/grammars/sema.tmLanguage.json');
}

function main() {
  console.log(`[generate] ${CHECK ? 'checking' : 'writing'} generated reference…`);
  console.log(`  source-matched sema CLI: ${CLI}`);
  for (const input of ['docs/LANGUAGE.md', 'docs/BRIEF.md', 'grammar/sema.ebnf', 'editors/vscode/syntaxes/sema.tmLanguage.json', 'scripts/examples-manifest.json', 'scripts/examples_manifest.py', 'docs/skills/sema-language/SKILL.md']) {
    fs.accessSync(path.join(SEMA, input), fs.constants.R_OK);
  }
  const syncMirrors = process.argv.includes('--sync-cortex-skills');
  if (CHECK && syncMirrors) throw new Error('--check cannot write Cortex skill mirrors');
  if (syncMirrors && !fs.existsSync(path.join(REPO_ROOT, '.cortex/sema-docs.app.yml'))) throw new Error('Cortex mirror synchronization requires the Cortex parent checkout');
  for (const relative of ['.agents/skills/sema-language/SKILL.md', '.claude/skills/sema-language/SKILL.md']) {
    const mirror = path.join(REPO_ROOT, relative);
    const canonical = fs.readFileSync(SKILL_SOURCE, 'utf8');
    if (syncMirrors) {
      fs.mkdirSync(path.dirname(mirror), { recursive: true });
      fs.writeFileSync(mirror, canonical);
    } else if (fs.existsSync(mirror) && fs.readFileSync(mirror, 'utf8') !== canonical) {
      throw new Error(`${relative} differs from canonical docs/skills/sema-language/SKILL.md; use --sync-cortex-skills before publication.`);
    }
  }
  const pythonVersion = execFileSync(PYTHON, ['--version'], { encoding: 'utf8', timeout: 10_000 }).trim();
  if (pythonVersion !== 'Python 3.12.12') throw new Error(`Expected managed Python 3.12.12, got ${pythonVersion}`);
  genLanguageSpec();
  genCitations();
  genGrammar();
  genStdlibApi();
  genExamples();
  genSkill();
  genHighlightGrammar();
  if (CHECK) checkStaleGeneratedFiles();
  if (CHECK && process.exitCode === 3) {
    console.error('\nGenerated docs are out of date. Run `npm run generate` and commit the result.');
  } else {
    console.log('[generate] done.');
  }
}

main();
