# Sema documentation site

The documentation website for the [Sema](../) language — built with
[Astro](https://astro.build) + [Starlight](https://starlight.astro.build), in
TypeScript. It is comprehensive by design: a guided tour of every construct plus a
reference that is **generated from the compiler itself**, so it never drifts.

## How it's put together

- **Hand-authored guides** (`src/content/docs/{start,language,neurosymbolic,governance,stdlib,guides,examples}/`)
  teach the language — the novel, neurosymbolic parts in depth.
- **Generated reference** (`src/content/docs/reference/`) is produced from
  authoritative language/compiler sources by `scripts/generate-reference.mjs`
  and **committed**:
  - `../docs/LANGUAGE.md` → `reference/language-spec/` (the normative spec, per §)
  - `sema doc` over the embedded stdlib → `reference/stdlib-api/`
  - `sema doc` over the compiler registry → `reference/native-api/`
  - `sema doc` + source over `../examples/*` → `reference/examples-api/`
  - `../grammar/sema.ebnf` → `reference/grammar.md`
- **Sema syntax highlighting** reuses the very TextMate grammar the VS Code
  extension ships (`src/grammars/sema.tmLanguage.json`), registered with Shiki in
  `astro.config.mjs`.

## Develop

```bash
npm install
npm run generate    # regenerate the committed reference (needs ../target/release/sema)
npm run dev         # generate + astro dev at http://localhost:4321
```

## Build

```bash
npm run build       # generate + astro build → ./dist
npm run generate -- --check   # CI: verify the committed reference is up to date
```

`generate` needs the Sema toolchain (`../target/release/sema`, i.e.
`cargo build --release` in the repo root). Re-run it after any language, stdlib, or
example change and commit the result — that is the "docs stay in sync with the
compiler" guarantee.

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
(default `https://sema.49.12.246.95.sslip.io`).
