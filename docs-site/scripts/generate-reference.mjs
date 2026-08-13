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

function findCli() {
  for (const rel of ['target/release/sema', 'target/debug/sema']) {
    const p = path.join(SEMA, rel);
    if (fs.existsSync(p)) return p;
  }
  return null;
}
const CLI = findCli();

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
  return execFileSync(CLI, args, { encoding: 'utf-8', ...opts });
}

// ---------------------------------------------------------------------------
// citation plumbing
// ---------------------------------------------------------------------------

const CITATIONS_PAGE = '/reference/citations/';

/**
 * The design docs cite sibling repo files (`./research/05-*.md`, `./BRIEF.md`).
 * Those paths do not exist on the published site, so copying a spec section
 * verbatim would ship dead links. Repoint every repo-relative Markdown link at
 * the generated Citations & Sources page, which explains what each cited
 * document is: research digests get a per-digest anchor, sibling design docs
 * land on the design-documents section. External links are left untouched.
 */
function rewriteRepoLinks(md) {
  return md
    .replace(/\]\(\.\/research\/(\d\d)-[^)]*\)/g, (_m, num) => `](${CITATIONS_PAGE}#digest-${num})`)
    .replace(/\]\(\.\/[A-Za-z0-9_.-]+\.md(?:#[^)]*)?\)/g, `](${CITATIONS_PAGE}#design-documents)`);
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
  for (const s of sections) {
    const slug = `${String(s.num).padStart(2, '0')}-${slugify(s.title)}`;
    const body = rewriteRepoLinks(
      sanitizeProse(demoteHeadings(s.body.join('\n').trim())),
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
  } catch (e) {
    // Fall back to default location <project>/docs/api if --out is unsupported.
    const fallback = path.join(projectDir, 'docs/api');
    if (fs.existsSync(fallback)) return readDocDir(fallback, projectDir);
    throw e;
  }
  return readDocDir(outDir, projectDir);
}

function readDocDir(dir, projectDir) {
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.md') && f !== 'index.md');
  const result = {};
  for (const f of files) {
    result[f.replace(/\.md$/, '')] = fs.readFileSync(path.join(dir, f), 'utf-8');
  }
  // best-effort cleanup of any in-tree docs the CLI wrote
  const inTree = path.join(projectDir, 'docs');
  if (fs.existsSync(inTree)) fs.rmSync(inTree, { recursive: true, force: true });
  return result;
}

function genStdlibApi() {
  cleanDir('reference/stdlib-api');
  cleanDir('reference/native-api');
  if (!CLI) {
    console.warn('  stdlib-api: SKIPPED (sema CLI not built)');
    return;
  }
  const modules = fs
    .readdirSync(STDLIB_DIR)
    .filter((f) => f.endsWith('.sema'))
    .map((f) => f.replace(/\.sema$/, ''));
  // Build a temp project with the stdlib files as its src.
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'sema-stdlib-'));
  const tmpSrc = path.join(tmp, 'src');
  fs.mkdirSync(tmpSrc, { recursive: true });
  for (const m of modules) fs.copyFileSync(path.join(STDLIB_DIR, `${m}.sema`), path.join(tmpSrc, `${m}.sema`));
  fs.writeFileSync(path.join(tmpSrc, 'main.sema'), 'def main() -> int !{}:\n    return 0\n');
  let docs = {};
  try {
    docs = docProjectToMarkdownFiles(tmp);
  } catch (e) {
    console.warn(`  stdlib-api: doc failed (${String(e).split('\n')[0]})`);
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
    // Only 7 of the 21 modules have a hand-written narrative guide; linking the rest at
    // /stdlib/<m>/ shipped 14 dead links, so the pointer is emitted only when the page exists.
    const guide = fs.existsSync(path.join(DOCS, `stdlib/${m}.md`))
      ? ` For a narrative introduction see [std.${m}](/stdlib/${m}/).`
      : '';
    write(
      `reference/stdlib-api/${m}.md`,
      `${fm}> Generated by \`sema doc\` from \`${STDLIB_REL}/${m}.sema\`. Import with \`from std.${m} import …\`.` +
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
  fs.rmSync(tmp, { recursive: true, force: true });
  console.log(`  stdlib-api: ${count} modules`);
  console.log(`  native-api: ${nativeCount} modules`);
}

// ---------------------------------------------------------------------------
// 3. Examples  (source + sema doc per example project)
// ---------------------------------------------------------------------------

const EXAMPLE_BLURB = {
  'ai-console': 'An interactive AI console — simulate, semantic ops, and streaming in a REPL-shaped app.',
  'crisis-logistics': 'Constraint-solving under pressure: solve, policy, and budgeted planning for relief routing.',
  'finops-ledger': 'A governed financial reconciliation ledger — contracts, policy, supervision, and provenance.',
  'graphrag': 'Graph-structured retrieval-augmented generation with semantic operations over a knowledge graph.',
  'hybrid-interop': 'Sema ↔ Python interop: reuse the Python ecosystem, classes and all.',
  'neurosymbolic-port': 'A neurosymbolic reasoning pipeline ported to Sema idioms end to end.',
  polymorphism: 'Traits, enums, and generics — Sema polymorphism without classes or inheritance.',
  'research-agent': 'A bounded research agent: loop … until, budgets, monitors, and tool calling.',
  'robotics-cell': 'A robotics work-cell controller with protocols, supervision, and self-healing.',
  'sdk-demo': 'Embedding Sema via the SDK — driving the runtime from a host program.',
  'sdk-multimodal': 'Multimodal messages through the SDK — images and text as first-class content.',
  'semantic-library': 'A semantic library/catalog built on ~=, semantic.rank, and belief tracking.',
  'trial-safety': 'Clinical-trial safety triage — contracts + semantics() guards over sensitive decisions.',
};

function genExamples() {
  cleanDir('reference/examples-api');
  const exDir = path.join(SEMA, 'examples');
  const names = fs
    .readdirSync(exDir)
    .filter((n) => fs.existsSync(path.join(exDir, n, 'src')))
    .sort();
  let count = 0;
  for (const name of names) {
    const projectDir = path.join(exDir, name);
    const srcDir = path.join(projectDir, 'src');
    const srcFiles = fs.readdirSync(srcDir).filter((f) => f.endsWith('.sema')).sort(
      // main.sema first
      (a, b) => (a === 'main.sema' ? -1 : b === 'main.sema' ? 1 : a.localeCompare(b)),
    );
    const blurb = EXAMPLE_BLURB[name] ?? `The ${name} worked example.`;
    let api = {};
    if (CLI) {
      try {
        api = docProjectToMarkdownFiles(projectDir);
      } catch {
        /* keep going without API for this example */
      }
    }
    const parts = [];
    parts.push(frontmatter({
      title: name,
      description: blurb,
      sidebar: { order: 10 + count },
    }));
    parts.push(`> ${blurb}\n`);
    parts.push(`Run it from \`sema/\`:\n\n\`\`\`bash\nsema check examples/${name}\nSEMA_STRICT=1 sema run examples/${name}\nsema assure examples/${name} --grade silver\n\`\`\`\n`);

    parts.push('## Source\n');
    for (const f of srcFiles) {
      const code = fs.readFileSync(path.join(srcDir, f), 'utf-8').trimEnd();
      parts.push(`### \`src/${f}\`\n`);
      parts.push('```sema\n' + code + '\n```\n');
    }

    // `sema doc` emits native-registry pages for every project. Publish those
    // once under native-api instead of duplicating the full registry in every
    // worked example.
    const apiModules = Object.keys(api).filter((m) => !NATIVE_API.has(m)).sort();
    if (apiModules.length) {
      parts.push('## Reflected API\n');
      for (const m of apiModules) {
        parts.push(sanitizeProse(demoteHeadings(api[m])) + '\n');
      }
    }
    write(`reference/examples-api/${name}.md`, parts.join('\n'));
    count++;
  }
  console.log(`  examples-api: ${count} examples`);
}

// ---------------------------------------------------------------------------
// 4. Grammar  (grammar/sema.ebnf → reference/grammar.md)
// ---------------------------------------------------------------------------

function genGrammar() {
  const ebnfPath = path.join(SEMA, 'grammar/sema.ebnf');
  if (!fs.existsSync(ebnfPath)) {
    console.warn('  grammar: SKIPPED (grammar/sema.ebnf not found)');
    return;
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
    'The specification cites two kinds of source, and this page resolves both.',
    '',
    '**External publications.** The originating work for a pattern Sema makes native, plus the',
    'empirical studies behind individual design decisions. Each is linked inline in the spec and',
    'listed again here, by DOI or publisher/preprint page.',
    '',
    '**Design digest keys.** Citations shaped like `05 §4.4` or `12 §2.3` point at the research',
    'digests written during the design phase. Those digests are repo-only working documents and',
    'are not published, so the spec links them here instead of at a dead path; the section below',
    'says what each digest covers.',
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
    'repository beside the spec and are **not published**; the site pages below are the closest',
    'published reading for each.',
    '',
    '| Repo document (not published) | Related site reading |',
    '|---|---|',
    '| `BRIEF.md` — the requirements the spec implements | the normative rules throughout the [Language Spec](/reference/language-spec/01-design-principles/) |',
    '| `ROADMAP.md` — phase gates and sequencing | [Decision Log](/reference/decision-log/) |',
    '| `SCIENTIFIC-COMPUTING.md` — the release-blocking matrix for number domains, solvers, and formal adapters | [Equations & Math](/language/equations/) |',
    '| `FUNDAMENTAL_MATHEMATICAL_OPERATORS.md` — the operator inventory behind `equation` | [Native API: math](/reference/native-api/native-math/) |',
    '',
  );

  write('reference/citations.md', `${fm}${out.join('\n')}`);
  console.log(`  citations: ${origins.length} origins, ${biblio.length} external works, ${digests.length} digests`);
}

// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 5. Skill  (the harness SKILL.md → public/skills, served for one-click install)
// ---------------------------------------------------------------------------

function genSkill() {
  const src = path.join(REPO_ROOT, '.agents/skills/sema-language/SKILL.md');
  const destDir = path.join(SITE, 'public/skills/sema-language');
  const dest = path.join(destDir, 'SKILL.md');
  if (!fs.existsSync(src)) {
    console.warn('  skill: SKIPPED (source .agents/skills/sema-language/SKILL.md not found)');
    return;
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
    console.warn('  highlighting: SKIPPED (editors/vscode/syntaxes/sema.tmLanguage.json not found)');
    return;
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
  console.log(`  sema CLI: ${CLI ?? '(not built)'}`);
  if (!CLI) {
    console.error('Generated reference requires a built Sema CLI (target/release/sema or target/debug/sema).');
    process.exitCode = 2;
    return;
  }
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
