# Sema for Visual Studio Code

Syntax highlighting (TextMate grammar) and a language-server client for the
Sema programming language (`.sema` files).

## Features

- TextMate highlighting: hard + soft declaration keywords, effect rows
  `!{...}`, contract clauses (`require` / `ensure` / `check` / `invariant` /
  `sem` / `budget` / `repair`), decorators, `f"..."` interpolation,
  `sql"..."` templates (single and triple-quoted), `re"..."` regex strings,
  PascalCase types, snake_case function defs/calls, `~=` and `|>` operators,
  `semantics(...)` guards, and `begin <lang> ... end <lang>` foreign blocks.
- `#` line comments, bracket/quote auto-closing, and `:`-driven indentation.
- LSP client: activates on Sema files and spawns `sema lsp --stdio`. If the
  `sema` binary is not installed the extension logs a note to the
  "Sema Language Server" output channel and highlighting keeps working
  standalone. Configure via `sema.lsp.path` / `sema.lsp.enabled`.

## Development

```sh
cd editors/vscode
npm install
npm run compile
```

Then open this folder in VS Code and press `F5` (Run Extension) to launch an
Extension Development Host; open any `examples/*/src/*.sema` file from the
repo to see the highlighting.

## Optional: package a VSIX

```sh
npm run package                # runs @vscode/vsce via npx
code --install-extension sema-language-0.1.0.vsix
```

The language server is optional: until the `sema` CLI ships `lsp --stdio`,
the extension is highlight-only.
