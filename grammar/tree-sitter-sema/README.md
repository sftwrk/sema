# tree-sitter-sema

Tree-sitter grammar for the Sema programming language.

- Grammar source: `grammar.js`, modeled on `docs/LANGUAGE.md` §6 (EBNF sketch)
  and validated against all `examples/*/src/*.sema` files in this repo.
- External scanner: `src/scanner.c` handles Python-style INDENT/DEDENT/NEWLINE
  layout, the string family (`"…"`, `f"…"`, `sql"…"`, `re"…"`, triple-quoted
  variants, `{expr}` interpolation with `{{`/`}}` escapes) and raw
  `begin <lang> … end <lang>` foreign blocks.
- Highlight captures: `queries/highlights.scm`.

## Usage

```sh
npm install            # installs the tree-sitter CLI (devDependency)
npx tree-sitter generate
npx tree-sitter parse ../../examples/crisis-logistics/src/main.sema
```

## Tests

`npm test` regenerates the parser, runs the tree-sitter corpus tests in
`test/corpus/*.txt` (expected trees, including `:error` cases for retired
spellings), then parses every example file, printing a per-file OK/FAIL table;
it fails if any file yields ERROR or MISSING nodes:

```sh
npx tree-sitter generate && npx tree-sitter test && node scripts/parse-examples.js
```
