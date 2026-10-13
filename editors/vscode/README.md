# Sema for Visual Studio Code

Project-aware language intelligence, source navigation, syntax highlighting and
debugging for Sema (`.sema` files).

## Features

- TextMate highlighting: hard + soft declaration keywords, effect rows
  `!{...}`, contract clauses (`require` / `ensure` / `check` / `invariant` /
  `sem` / `budget` / `use`), decorators, `f"..."` interpolation,
  `sql"..."` templates (single and triple-quoted), `re"..."` regex strings,
  equation math words, PascalCase types, snake_case function defs/calls,
  `~=` and `|>` operators, augmented assignments (`+=`, `-=`, `*=`, `/=`,
  `//=`, `%=`), quantity literals (`250ms`, `1nmol`, `0mol`, `0s`, `2.5nm`),
  the bridge `timeout 5s` directive, and `begin <lang> ... end <lang>` foreign blocks.
- `#` line comments, bracket/quote auto-closing, and `:`-driven indentation.
- Language server: auto-starts `sema lsp --stdio` when the `sema` CLI is on
  PATH (or wherever `sema.lsp.path` points). Compiler diagnostics, resolved
  signatures/effects, native/unit/budget hover and completion.
  Configure via `sema.lsp.path` / `sema.lsp.enabled`; the status item exposes the
  actual server capabilities and startup failures.
- Debugging: full DAP support via `sema dap`. Press `F5` with a launch
  config like `{ "type": "sema", "request": "launch", "program":
  "${workspaceFolder}" }` to get line breakpoints, step in/over/out, call
  stack, Locals, pure-expression evaluate, and `stopOnEntry`.
- Standard workbench navigation: **Go to Definition**, **Find All References**,
  **Go to Type Definition**, **Go to Implementations**, workspace symbols,
  incoming/outgoing call hierarchy and signature help.
- **Sema: Show Project Links** opens a native Explorer tree of discovered
  projects/modules, imports/importers, calls/callers and resource references.
  Every link opens actual source, including read-only embedded standard-library
  and native declarations. Partial-index and unresolved-link states are visible.
- Safe lexical/private-binding rename uses compiler-resolved occurrences and
  rejects uncertain/colliding edits instead of guessing. Public exports,
  external sources and dynamic member dispatch require impact review.
- Compiler-owned lint codes for module/callable documentation, complexity,
  maintainability and explicitly heuristic design/performance advice. Safe
  whitespace quick fixes use document versions; no prose or architecture is
  invented. `sema.lint.enabled=false` hides nonfatal guidance, not project-enforced
  errors. Configure shared policy in `[lint]` in `sema.toml`; see
  [compiler lint and execution guidance](../../docs/LINT.md).

Highlighting works standalone: if the `sema` binary is not installed, the
extension logs a note to the "Sema Language Server" output channel and
LSP/debug features are simply unavailable.

## Development

```sh
cd editors/vscode
npm ci
npm run compile
```

Then open this folder in VS Code and press `F5` (Run Extension) to launch an
Extension Development Host; open any `examples/*/src/*.sema` file from the
repo to see the highlighting.

## Optional: package a VSIX

```sh
npm run package                # runs @vscode/vsce via npx
code --install-extension sema-language-0.3.0.vsix --force
```

The extension is a client; installing a VSIX does **not** update the external
`sema` executable. Upgrade the CLI from the same checkout before restarting the
language server. Augmented assignment updates an existing mutable binding;
dimensional literals such as `1nmol`, `0mol` and `0s` use the current unit parser.

Check **Sema: Show Language Server Output** and `sema.lsp.path` when valid syntax
is red or navigation is absent. **Sema: Restart Language Server** reloads an
updated executable; changing LSP configuration also restarts it. Use the actual
Visual Studio Code CLI when `code` on PATH points to Cursor or another editor.
Updating highlighting alone cannot repair an old server's parser or capabilities.

## Shared static context

Open documents overlay disk source; closing them restores the on-disk view.
Project discovery includes nested project roots, source/test modules, installed
packages and embedded imports without running project code. Source changes
invalidate linked navigation, rather than searching only currently open tabs.
Locations use LSP UTF-16 columns and percent-encoded URIs.
Literal file-resource creation/deletion refreshes diagnostics without executing
the program. Watcher delivery is asynchronous; use **Refresh Project Links**
for an explicit fresh snapshot when an external change has not yet appeared.

The same `sema.project-graph/v1` data is available outside VSCode:

```sh
sema check path/to/project
sema lsp index path/to/workspace
sema-intelligence symbols --root path/to/workspace --query transition
```

See [`tools/intelligence`](../../tools/intelligence/) for MCP, CodeGraph queries,
package/resource discovery and bounded change-impact context for coding agents.
CLI/MCP queries read disk; they do not claim to see unsaved editor buffers.
Effects describe static capability requirements, not observed I/O. Dynamic calls,
optional/generated resources and external backend availability remain explicit
unknowns; a graph is not runtime or scientific validation.

## License and release notices

The extension client, syntax grammar, language configuration and associated
documentation are MIT-licensed under [LICENSE](LICENSE); see [NOTICE](NOTICE)
for scope. This does not relicense the separate proprietary `sema`/`sema-lsp`
executables, native bindings or SDK. Existing upstream and contributor rights
remain intact. A published VSIX must include the actual bundled dependencies’
full required notices, including JavaScript embedded by esbuild. Keep those
notices in `THIRD-PARTY-NOTICES.txt` inside the VSIX; package metadata is not a
substitute. Website acknowledgement does not restrict the MIT grant.
