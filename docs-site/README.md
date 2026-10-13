# Sema documentation site

The documentation website for the [Sema](../) language — built with
[Astro](https://astro.build) + [Starlight](https://starlight.astro.build), in
TypeScript. Authored guides and executable examples complement compiler-generated
reference pages; generation drift checks do not by themselves validate narrative code.

## How it's put together

- **Hand-authored guides** (`src/content/docs/{start,language,neurosymbolic,governance,stdlib,guides,examples}/`)
  teach the language — the novel, neurosymbolic parts in depth.
- **Generated reference** (`reference/language-spec`, `stdlib-api`, `native-api`,
  `examples-api`, `grammar.md`, and `citations.md`) is produced from
  authoritative language/compiler sources by `scripts/generate-reference.mjs`
  and **committed**:
  - `../docs/LANGUAGE.md` → `reference/language-spec/` (the normative spec, per §)
  - `sema doc` over the embedded stdlib → `reference/stdlib-api/`
  - `sema doc` over the compiler registry → `reference/native-api/`
  - shared `../scripts/examples-manifest.json` inventory/isolation + `sema doc`
    → bounded `reference/examples-api/` previews and source/prerequisite links
  - `../grammar/sema.ebnf` → `reference/grammar.md`
- **Sema syntax highlighting** reuses the very TextMate grammar the VS Code
  extension ships (`src/grammars/sema.tmLanguage.json`), registered with Shiki in
  `astro.config.mjs`.

## Develop

Use Node **24.21.0 LTS** and npm **11.13.0**, matching the immutable container
runtime, CI tooling job and `packageManager`. The current transitive dependency
graph requires at least Node 22.19.0; the former 22.14.0 pin is not supported.

```bash
npm ci
uv python install 3.12.12
export SEMA_EXAMPLES_PYTHON="$(uv python find --managed-python 3.12.12)"
node scripts/build-docs-cli.mjs --real-model
npm run generate
npm run dev         # generate + astro dev at http://localhost:4321
```

The lock retains optional native bindings for supported platforms. A narrow
`@expressive-code/core` override selects `postcss-nested` 7.0.2 and patched
`postcss-selector-parser` 7.1.6 for
[GHSA-rj75-hqrm-r3gf](https://github.com/advisories/GHSA-rj75-hqrm-r3gf).
Current Expressive Code still requests the vulnerable older nested-parser
range. Remove the override when upstream supports the patched dependency;
do not use an audit-force downgrade. Clean Darwin arm64 and Linux x64/musl
installs and actual nested-CSS/renderer smokes have been exercised; full site
generation/build and browser checks remain separate acceptance gates.

## Build

```bash
npm run build       # generate + astro build → ./dist
npm run generate -- --check   # CI: verify the committed reference is up to date
```

`generate` requires a source/binary-matched receipt made by
`build-docs-cli.mjs`, not a guessed release/debug executable. The wrapper records
the actual Cargo executable and compiler-source SHA-256; generation rejects stale
source or binary bytes. `--real-model` is required for the genuine model snippet
profiles (assets are still separate prerequisites); omit it only for a deliberately
model-free build. `SEMA_BIN` may select a binary only if it matches the receipt.
`SEMA_DOCS_BUILD_RECEIPT` can select the recorded receipt path.

The shared example manifest owns discovery, source/data admission and package
bootstrap. `SEMA_EXAMPLES_PYTHON` must be an absolute managed Python **3.12.12**
path in local/CI generation. Missing grammar, canonical skill, compiler, inventory
or reflected modules fail the generation; no stale debug/partial-API fallback is
permitted. Generated API output goes only to fresh temporary directories and never
deletes maintained project documentation.

## Skill source and mirrors

`../docs/skills/sema-language/SKILL.md` is the canonical authored skill in this
standalone repository. The public download is generated from it. Inside Cortex,
`.agents/skills/sema-language/SKILL.md` and `.claude/skills/sema-language/SKILL.md`
are generated mirrors: run `npm run generate -- --sync-cortex-skills` after editing
the canonical source. Ordinary generation checks existing parent mirrors for drift;
`--check` never writes them. Missing canonical source is always an error.
Paths in the skill are relative to the SEMA checkout; add `sema/` only from Cortex.

## Authored snippets and playground acceptance

Every authored fence in the site and canonical LANGUAGE/SYNTAX documents has an
explicit execution boundary in `snippets/fences.json`. Actual finite projects,
source contexts, assertions and external prerequisites live in
`snippets/fixtures.json`. Generated mirrors are not independently authored or
per-fence executable projects; their source owners and the shared corpus gate
remain authoritative. Non-runnable sketches/signatures and foreign commands are
visibly distinguished from complete programs. Do not relabel a failing runnable
demo as a sketch or replace an external backend with a hidden mock.

After integration, from the SEMA checkout root:

```bash
export SEMA_EXAMPLES_EVIDENCE="$PWD/target/examples-gate-evidence.json"  # actual retained canonical corpus report
node docs-site/scripts/validate-snippets.mjs /tmp/sema-docs-snippets.json --install-external
"$SEMA_EXAMPLES_PYTHON" docs-site/scripts/validate-site.py --dist docs-site/dist --evidence /tmp/sema-docs-links.json
```

Named source excerpts consume the actual canonical corpus gate report rather
than duplicating its source inventory, profiles or execution. Both tree/VM
source admissions, CLI-owned artifacts, typed results, required tiers and current
binary identity must match. The report's global external `full_status` remains
visible even when the selected documented consumer profiles pass.

The snippet gate uses project-mode clean check, strict real execution and hard
assertions/exact rejection diagnostics in fresh private roots. It imports the
actual TypeScript playground list (Node 24), calls the runner with its sealed
manifest/policy, and exercises all examples plus rejection, denied-write and
owned timeout cases. For actual HTTP acceptance, start an isolated runner you own after the full
snippet gate, then export the actual TypeScript module to the dedicated helper:

```bash
node --input-type=module -e 'import { PLAYGROUND_EXAMPLES } from "./docs-site/src/playground/examples.ts"; process.stdout.write(JSON.stringify(PLAYGROUND_EXAMPLES));' | SEMA_PLAYGROUND_URL=http://127.0.0.1:8080 "$SEMA_EXAMPLES_PYTHON" docs-site/scripts/validate-playground.py
```

The helper uses `SEMA_PLAYGROUND_URL`; the all-snippets gate uses direct `execute`
so its separate HTTP-health fixture can own port 8080 without collision. Native
Python snippets require an explicitly selected `SEMA_PYTHON`; model snippets
require actual `SEMA_DOCS_GGUF` and `SEMA_DOCS_TOKENIZER` files. Unavailable real
prerequisites are INCOMPLETE, never a portable PASS promoted to full acceptance.
`--install-external` permits the fixture's pinned `sema add` commands; it does not
waive missing dependencies. Retain evidence and the named private work directory.

`validate-site.py` checks the built same-origin href/src paths, anchors and raw/LLM
actions. `/index.md` and `/install-skill.md` intentionally flatten the authored MDX
components; `/llms.txt` includes the complete page index, while `/llms-full.txt`
contains the authored guides and links to generated reference, bounded at 2 MB.
They do not claim to validate scientific citations embedded inside producer code.

Before release, also use `npm run preview -- --host 127.0.0.1 --port 4321` and inspect
375px/1440px, light/dark, keyboard focus and reduced motion. Exercise the actual
playground action and raw/copy/LLM links; a static link gate is not browser evidence.

## Source-bound documentation search

The custom `Search.astro` preserves Starlight's header and uses a native dialog,
contextual section results and plain-text snippets. MiniSearch **7.2.0** is the
MIT-licensed browser engine, has no runtime dependencies, and carries its complete
upstream notice at `/search/NOTICE.txt`. Search loads a separate worker only after
the first nonempty query; fetching, parsing, index loading and ranking stay off the
main thread. There is no remote service, telemetry or raw-HTML snippet insertion.

`pagefind: false` is Starlight's supported build-hook opt-out; the custom component
also removes its default UI import. Starlight **still installs and statically
imports** the Pagefind Node package in the private builder. This does not remove
that transitive package or qualify its native binary for redistribution. The
runtime Nginx image copies only `dist`, not `node_modules`. Pagefind 1.5.2's browser
WASM contains a GPL-3.0-only constituent and is not an MIT-only website asset;
no Pagefind JS, index, loader or WASM may be emitted by this replacement.

`scripts/search-index.mjs` runs after Starlight in Astro's `astro:build:done`.
It consumes the **actual current rendered canonical documents and heading IDs**:
the existing content/Markdown/MDX/Starlight machinery owns routes and anchors,
not a second slugger or copied page list. The explicit build-only HTML parser is
parse5 **8.0.0** (MIT), with entities **6.0.1** (BSD-2-Clause) pinned by an override.
These packages never enter the search worker. Legal-document bulk, error/noindex
pages, navigation, truly hidden content, scripts and presentation controls are omitted.
Inactive Starlight documentation tabpanels remain indexed: alternate Cortex/Codex
instructions such as `AGENTS.md` and `.agents/skills` are real documentation, not
hidden boilerplate.
Visible prose and code are partitioned into section passages without dropping
long sections; results retain topic, page title, section and the real anchor.

The build writes `/search/index.json` and `/search/manifest.json`, binding source
file hashes, package/lock/config inputs, rendered HTML hashes, index bytes and
actual emitted JS/module provenance. More than 12,000 section passages or 16 MiB
of serialized index fails the build, rather than silently truncating the corpus.
Passages are at most 2,400 characters. Queries are at most 160 characters/eight
terms; results are capped at 12 unique destinations with 240-character snippets.
Terms are combined with AND, with prefix matching only for the final term of
three or more characters. Pending queries are debounced and versioned; stale
responses cannot replace a newer query or a closed dialog.

Both `npm run build` (including canonical source generation) and Docker's direct
`astro build` use this same integration. No copied index is committed or served
from `public`. Development mode explains that search requires a production
build/preview, as Starlight's original search did; it does not show fake results.
The Nginx search route revalidates instead of caching an old index across deploys.

`validate-site.py` requires the emitted source-bound search manifest and complete
notice, checks all result destinations/anchors and public JS identities, and
rejects retired Pagefind paths/code or public WASM. Retain the resulting report
alongside the build's manifest; static evidence is not browser acceptance.

JavaScript provenance is fail-closed per asset, not merely a list of matching
filenames. Final post-generation/post-write bundle hooks bind transformed chunk
bytes to portable project/package module IDs. Expressive Code emits its browser
helper outside that chunk pipeline; `scripts/search-generated-assets.json` binds
its exact output bytes to the authenticated locked generator/core/frames source
members and explicit string-composition recipe. Changed output, changed primary
members, empty/missing module lists and absolute checkout paths are rejected.
After rebuilding, run both behavioral provenance and actual-output rejection
checks (the latter mutates private copies, never the source or public build):

```sh
node --test docs-site/scripts/test-search-provenance.mjs
"$SEMA_EXAMPLES_PYTHON" docs-site/scripts/test-search-build.py --dist docs-site/dist --evidence /tmp/sema-search-provenance-negatives.json
```

The behavioral suite also requires the actual built index to retrieve `AGENTS.md`
and `.agents/skills` from the inactive install-skill tabs. In browser acceptance,
search for `AGENTS.md`, follow the install-skill result and choose its Codex tab
to inspect the matching instructions. Starlight does not automatically activate
a different tab merely because a page's outer section anchor was followed.

Before release, test meaningful queries such as `semantic values`, `assure`,
`std.belief` and `sema debug`; activate both page and section results and confirm
the visible heading. Also cover empty/no-match input, blocked index/worker
requests and recovery, rapid edits, close/reopen during loading, Ctrl/Command-K,
arrows/Enter/Escape, Tab trapping and focus restoration. Inspect 375px/1440px,
light/dark and reduced-motion modes; inspect the Network panel for the lazy
same-origin worker/index and the absence of Pagefind/WASM requests. Review the
actual browser asset module map and shipped notices, not just the root package's
license field. Previous Pagefind build results are historical, not a current gate.

## Deploy

Production deploy is driven by the Cortex parent repo's
`.cortex/sema-docs.app.yml`, which checks out this repository and builds
`docker-compose.docs.yml`. The docs container serves the static site and proxies
the single playground endpoint to a separate, network-isolated Sema runner:

```bash
# From the Cortex repository:
cortex deploy --manifest .cortex/sema-docs.app.yml --dry-run
cortex deploy --manifest .cortex/sema-docs.app.yml
```

The site host is overridable via the `SEMA_DOCS_SITE` env var at build time
(default `https://sema.cortex.a2olabs.com`).

## Qualified downloads and versioned legal assets

`/downloads/` is the ordinary release-download entry point. It reads
`src/data/downloads.json` at build time; an empty list offers no downloads.
Missing files, invalid versions, unqualified targets, changed bytes, incomplete
gate records or absent notices stop the build rather than generating fake links.
The user must select an initially unchecked agreement on each visit. Consent
is not stored and does not change upstream/MIT permissions or technical gates.
This is a static UI gate, not authentication, server enforcement of assent, or
protection against direct archive URLs. No accounts or telemetry are introduced.

The root `LICENSE`, `TERMS.txt`, `NOTICE` and extension `LICENSE`/`NOTICE` are
the legal sources. Synchronize their versioned public copies before staging the
docs-only Docker build context, then retain the check in release evidence:

```sh
node docs-site/scripts/sync-release-legal.mjs
node docs-site/scripts/sync-release-legal.mjs --check
```

A qualified release report uses schema 1, `approved: true`, actual reviewer and
source commit, the release version, terms version `2026-10-12`, and exact artifact
subjects. Each subject binds filename, id, label, kind, supported target, bytes,
SHA-256, the five passed gates (`security`, `licenses`, `platform`, `packaging`,
`provenance`), real retained `evidenceRefs`, embedded `legalMembers`
(`license`, `terms`, `notice`), nonempty `notices`, a `members` object mapping
**every** regular archive member path to its exact SHA-256, and a `directories`
array naming every explicit directory entry (empty for archives without any).
The staging helper rejects extra, missing, duplicated, unsafe or altered members;
this inventory must come from independent review of actual final archive bytes,
not be generated and labeled approved without that review. References bind local public
paths and SHA-256; archive entries also name their exact `member`. At least one
notice must be named `THIRD-PARTY-NOTICES.txt`. Evidence approval must describe
actual completed qualification, not be invented to satisfy this shape. The
helper checks bytes and consistency; it does not perform or replace those gates.

VSIX legal members are `extension/LICENSE`, `extension/TERMS.txt`,
`extension/NOTICE` and `extension/THIRD-PARTY-NOTICES.txt`; the upstream file must
byte-match the admitted eight-package notice corpus. Native archives additionally
carry exact current `sema-math-NOTICES.txt` and a separately reviewed complete
`THIRD-PARTY-NOTICES.txt`. Its authoritative source is
`security/native-notices/THIRD-PARTY-NOTICES.txt`; do not fill it with an SPDX list,
the math subset alone, or unreviewed cross-platform notice copies. Missing full
native notice closure is a blocking prerequisite, not an optional include.

After actual qualification, stage logs at their report-defined
`public/downloads/evidence/` paths and run `scripts/stage_release_downloads.py`
with `--evidence` pointing to that reviewed report and `--artifacts-dir` pointing
to the actual release bundle directory. It reads archives without executing or
extracting their contents, checks legal bytes, copies real notices/bundles and
adds the checksum-bound entry to the manifest. Existing asset URLs and versions
are immutable. CLI/LSP targets are Darwin arm64, Linux x86-64 GNU and Windows
x86-64 MSVC only; a VSIX is a distinct `vscode` target requiring its own gates.
Python/model/installer distributions are not silently enabled by this interface.

The site build rechecks the staged files and report. Include full upstream
notices in each actual artifact, notably both Michael Ma MIT and John Maddock
Boost Software License 1.0 texts for the statrs inverse-normal implementation.
Cargo MIT metadata alone does not discharge those obligations. Containers,
browser bundles, wheels and VSIX retain their separate actual-content review.

Before publication, exercise the actual browser with real qualified artifacts:
unchecked/checked/unselected/reloaded/back-forward/no-JavaScript states; keyboard
operation; light/dark and 375px/1440px layouts; legal/notice links and a real
checksum-verified download. Direct archive fetch is expected to remain possible
on this static host. Verify playground policies and resource rejections remain
unchanged. A rendered screenshot or accepted checkbox is not a release-gate pass.
