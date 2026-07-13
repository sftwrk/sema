# Sema for Visual Studio Code

Syntax highlighting, a language-server client, and a debugger for the Sema
programming language (`.sema` files).

## Features

- TextMate highlighting: hard + soft declaration keywords, effect rows
  `!{...}`, contract clauses (`require` / `ensure` / `check` / `invariant` /
  `sem` / `budget` / `repair`), decorators, `f"..."` interpolation,
  `sql"..."` templates (single and triple-quoted), `re"..."` regex strings,
  equation math words, PascalCase types, snake_case function defs/calls,
  `~=` and `|>` operators, `semantics(...)` guards, and
  `begin <lang> ... end <lang>` foreign blocks.
- `#` line comments, bracket/quote auto-closing, and `:`-driven indentation.
- Language server: auto-starts `sema lsp --stdio` when the `sema` CLI is on
  PATH (or wherever `sema.lsp.path` points). Diagnostics, hover, completion.
  Configure via `sema.lsp.path` / `sema.lsp.enabled`.
- Debugging: full DAP support via `sema dap`. Press `F5` with a launch
  config like `{ "type": "sema", "request": "launch", "program":
  "${workspaceFolder}" }` to get line breakpoints, step in/over/out, call
  stack, Locals, pure-expression evaluate, and `stopOnEntry`.

Highlighting works standalone: if the `sema` binary is not installed, the
extension logs a note to the "Sema Language Server" output channel and
LSP/debug features are simply unavailable.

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
