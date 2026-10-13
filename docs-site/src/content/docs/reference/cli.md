---
title: CLI Reference
description: Source-aligned command reference for the Sema dispatcher, execution, assurance, lint, VM coverage, Lean manifest inspection, packages, and editor integration.
---

The `sema` command is the toolchain entry point. This authored reference follows
`crates/sema-cli/src/main.rs` and the lint frontend; it is not a transcript of a
fresh binary verification. Command templates below name required projects,
artifacts or external tools rather than creating them. For a task-oriented tour see
[Toolchain](/start/toolchain/); for the verification model behind `assure` see
[Verification](/neurosymbolic/verification/).

Running `sema` with no arguments prints the command list:

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
usage: sema <tokens|parse|check|lint|run|vm|circuit|debug|lean|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>
```

Most commands take a **project directory** — the folder that contains `src/`.
`sema check`, `sema parse`, and `sema tokens` also accept individual files.

:::note[No `sema test` or `sema fmt`]
There is **no separate `test` subcommand**: authored `test "…":` blocks run
through [`sema assure`](#sema-assure), which is the verification entry point.
There is no `sema fmt` command. `sema lint --fix` is limited to safe token-equivalent
fixes; it is not a general formatter. [`sema parse --ast`](#sema-parse--sema-tokens)
inspects structure but does not format source.
:::

## Summary

| Command | Synopsis | What it does |
|---|---|---|
| `check` | `sema check <project \| files…>` | Static checks: parse, arity, struct fields, effect-row discipline, unrecognized-directive and policy-example warnings. |
| `run` | `sema run <project>` | Execute `main()`. Honors `SEMA_STRICT=1` and `SEMA_VM=1`. |
| `circuit` | `sema circuit <run\|resume\|signal\|checkpoints\|fork\|list\|show\|cancel>` | Execute and administer durable runs under `.sema/runs/`. |
| `debug` | `sema debug <serve\|run\|replay\|anchor\|lifecycle\|recover>` | Inspect/replay runs and manage authenticated anchors, retention and recovery. |
| `assure` | `sema assure <project> [--grade bronze\|silver\|gold]` | Verification engine: `test` blocks, fuzzed `ensure` properties, mutation testing at `gold`. |
| `doc` | `sema doc <project> [--out DIR] [--skills] [--html]` | Reflected documentation from signatures + docstrings. |
| `parse` | `sema parse <files…> [--ast]` | Parse; `--ast` dumps the parse tree. |
| `tokens` | `sema tokens <files…> [--quiet]` | Dump the lexer token stream. |
| `repl` | `sema repl [project]` | Interactive console (`:doc`, `:trace`, `:q`). |
| `infer` | `sema infer --gguf … --tokenizer … [--prompt …]` | Real local GGUF inference (needs the `real-model` build). |
| `add` / `remove` / `list` | `sema add <pkg \| path \| git+url>` | Package management (PyPI + native Sema packages). |
| `lsp` / `dap` | `sema lsp` · `sema dap` | Language server and debug adapter for editors. |
| `vm` | `sema vm coverage` | Print construct coverage, not a measured execution result. |
| `lean` | `sema lean manifest <canonical-toolchain-bin/lean>` | Inspect and hash a local Lean toolchain. |
| `lint` | `sema lint <project-or-workspace> [options]` | Compiler-owned structural and documentation guidance. |
| `lsp index` | `sema lsp index <workspace-or-project>` | Emit a non-executing project-graph snapshot. |
| `lsp source` | `sema lsp source <workspace-or-project> <source-uri>` | Resolve an indexed source URI through the compiler. |
| `--version` | `sema --version` | Print the version. |

## `sema check`

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema check <project-dir | files...>
```

The fast, run-after-every-edit command. It parses the target and runs the static
checks without executing anything: parse errors, function arity, struct fields,
literal and return-type mismatches (both sides certain), the effect-row
discipline, **unrecognized-directive warnings** (a directive in a `def` body that
no runtime handler recognizes — the guard against silent no-ops), and
**policy-example verification** (a policy whose `examples:` contradict its rules).

A directory is checked as a project; a non-directory argument is checked as a file,
so you can point it at one module.

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema check myproject
sema check src/main.sema src/domain.sema
```

Ordinary warnings alone do not fail the check, but project-enforced lint policy
can promote warnings to errors. Any **error** returns a non-zero exit code. A clean run prints
`[sema] check: no problems found`.

## `sema run`

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema run <project-dir> [--vm] [--execution-report] [--guidance]
    [--posture <id>] [--policy-snapshot <file>] [--policy-endpoint <sock>]
    [-- <program-args...>]
```

Executes the project's `main()` on the tree-walking interpreter — the reference
semantics — and writes a run journal (its path is printed on completion).

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema run myproject
```

`--vm` requests VM execution. `--execution-report` reports actual dispatch and
fallback coverage; `--guidance` reports observed dispatch-based advice for this
run, not measured latency, cost or completed provider requests. Governance flags
select an operator-approved posture/snapshot/endpoint; program arguments follow
`--` and are not runner options.

Two environment variables also change its behavior:

- **`SEMA_STRICT=1`** turns recoverable degradations into hard, typed errors. With
  it off, the runtime self-heals a mis-estimate or a failed step, logs it to the
  journal and to stderr (`[sema:warn] … (recovered; set SEMA_STRICT=1 to fail
  hard)`), and keeps going. With it on, each such degradation aborts loudly — use it
  when verifying, in tests, and in CI.

  **Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

  ```bash
  SEMA_STRICT=1 sema run myproject
  ```

- **`SEMA_VM=1`** runs compilable function bodies on the opt-in **bytecode VM**
  instead of the tree-walker. The VM compiles a function only if every construct in
  its body is supported, and otherwise falls back transparently; value operations
  delegate to the same runtime helpers. Consult `sema vm coverage` for supported
  constructs and the execution report for the path actually taken; requesting
  the VM does not prove that every function executed there.

  **Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

  ```bash
  SEMA_VM=1 sema run myproject
  ```

## `sema circuit`

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema circuit run <project-dir>
sema circuit resume <project-dir> <run-id>
sema circuit signal <project-dir> <run-id> <signal-id> <json-value> [--schema-sha256 <digest>]
sema circuit checkpoints <project-dir> <run-id>
sema circuit fork <project-dir> <run-id> <checkpoint-key>
sema circuit list <project-dir>
sema circuit show <project-dir> <run-id>
sema circuit cancel <project-dir> <run-id>
```

Durable, resumable runs. `sema circuit run <project>` executes the project like
`sema run` while recording a durable run under `.sema/runs/`; `resume` picks a
recorded run back up, and `list` / `show` / `cancel` manage the recorded runs.
`signal` supplies a JSON value to a waiting run; `checkpoints` lists saved
checkpoints and `fork` branches from a selected checkpoint. Run ids, signal ids
and checkpoint keys must come from the actual project, not fabricated examples.

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema circuit run myproject
sema circuit list myproject
```

## `sema debug`

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema debug serve <run-dir | project-dir> [--latest] [--port N]
sema debug run <project-dir> [--port N]
sema debug replay <project-dir> --against <run-dir>
sema debug anchor <run-dir|project-dir> [--latest] --anchor-dir PATH --key-file PATH
sema debug lifecycle <project-dir> --anchor-dir PATH --key-file PATH [--apply]
    [--orphan-grace-seconds N] [--recovery-grace-seconds N]
sema debug recover <project-dir> <run-id> --key-file PATH
```

The run inspector — a localhost, token-protected web UI over a run's journal.
`serve` inspects an existing run directory (or a project's runs, `--latest` for
the most recent); `run` executes the project and serves the inspector for the
fresh run; `replay` re-executes the project and verifies determinism against a
previously recorded run.
`anchor` requires an external anchor directory and key file; `lifecycle` plans
retention/recovery work and `--apply` authorizes changes; `recover` requires the
actual run id and key file. These are administration commands, not harmless
inspector-only examples.

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema debug serve myproject --latest
sema debug replay myproject --against myproject/.sema/runs/<run-id>
```

## `sema vm`

`coverage` lists each construct's execution classification and notes from the
runtime coverage table. It does not execute a project or establish parity.

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema vm coverage
```

## `sema lean`

The manifest command requires the canonical executable inside a real installed
Lean toolchain, not a launcher shim. It emits JSON including `SEMA_LEAN_BINARY`,
`SEMA_LEAN_SHA256`, `SEMA_LEAN_TOOLCHAIN_SHA256`, file counts and content sizes.
It inspects toolchain identity; it does not prove a theorem or upgrade the
adapter's trust status. See the installed toolchain's prerequisites before use.

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```text
sema lean manifest <canonical-toolchain-bin/lean>
```

## `sema lint`

Compiler-owned static guidance shares project analysis with the language server.
`[lint]` in `sema.toml` owns policy. `--select` and `--ignore` filter rule
codes; `--deny-warnings` makes warnings fail. `--fix` applies only
compiler-proven token-equivalent edits and preserves recovery originals; it does
not invent prose or perform heuristic architecture rewrites. Dynamic advice
requires the explicit execution command `sema run <project> --guidance`.

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```text
sema lint <project-or-workspace> [--json] [--fix] [--select CODE,...]
    [--ignore CODE,...] [--deny-warnings]
sema lint --rules [--json]
```

## `sema assure`

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema assure <project-dir> [--grade bronze|silver|gold]
```

The verification engine. Verification is default-on in Sema — there is no opt-in
`testable` keyword — and `assure` is where the grades run. `--grade` defaults to
`silver`. It runs three things, gated by grade:

- **Tests** — every `test "name":` block runs; a block that finishes without a
  contract violation or error passes.
- **Properties** — every function with an `ensure` postcondition is *fuzzed*:
  inputs are generated from the parameter types and the function is called many
  times; a violated `ensure` is reported with a concrete counterexample.
- **Mutation adequacy** (grade `gold` only) — the program is systematically
  mutated and the tests and properties re-run against each mutant; the killed/total
  score is reported as a percentage.

Grades set the depth:

| Grade | Runs | Notes |
|---|---|---|
| `bronze` | tests | effect-row inference allowed |
| `silver` | tests + fuzzed properties | **requires an explicit effect row** on every declared function |
| `gold` | + mutation adequacy | the strongest gate |

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema assure myproject                 # defaults to silver
sema assure myproject --grade gold
```

The output lists tests passed, properties held (with any falsifying
counterexample), and, at `gold`, the mutation score; the exit code reflects the
`PASS`/`FAIL` verdict, so `assure` slots straight into CI.

## `sema doc`

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema doc <project> [--out DIR] [--skills] [--html]
```

Generates Markdown documentation by **reflecting over the program** and merging in
the docstrings you write inline. A docstring is a triple-quoted string as the first
statement of a module, `def`, `struct`, or `enum` — no per-line marker. Reflection
contributes the always-accurate part (signatures, typed parameters, return types,
effect rows, decorators, struct fields with their `sem` descriptors, enum
variants); your docstring prose contributes Markdown, LaTeX (`$…$` / `$$…$$`),
GitHub admonitions, and `sema` code examples.

| Flag | Effect |
|---|---|
| `--out DIR` | Write output to `DIR` (default: `<project>/docs/api`). |
| `--html` | Also render a self-contained HTML page per module (KaTeX + marked, no build step). |
| `--skills` | Emit each module's doc with **skill frontmatter**, so generated docs load as model context via `skills.load`. |

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema doc myproject                    # write Markdown to <project>/docs/api
sema doc myproject --out build/docs   # to a chosen directory
sema doc myproject --html             # also render standalone HTML
sema doc myproject --skills           # docs loadable as model context
```

A standard project keeps its modules in `src/`; if there is no `src/`, `doc`
documents the directory itself (so it also works on an SDK's flat `sema/` folder).

## `sema parse` / `sema tokens`

Low-level tools for understanding how Sema reads your source. Both accept one or
more files.

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema parse <files...> [--ast]
sema tokens <files...> [--quiet]
```

`sema parse` reports parse success (`OK (N decls)`) or a located parse error;
`--ast` prints the full parse tree instead. `sema tokens` dumps the lexer's token
stream, or with `--quiet` just the token count.

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema parse src/main.sema --ast
sema tokens src/main.sema --quiet
```

## `sema repl`

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema repl [project]
```

An interactive console: expressions print their value, definitions persist across
lines, and a line ending in `:` reads a block until a blank line. Passing a project
directory loads its modules first, so its functions and types are in scope.

Meta-commands (prefixed with `:`):

| Command | Effect |
|---|---|
| `:doc NAME` | Reflect a function's signature + docstring. |
| `:trace` | Show the last error's self-repair packet. |
| `:help` | List the meta-commands. |
| `:q` (`:quit` / `:exit`) | Quit (or press Ctrl-D). |

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema repl                # a bare session
sema repl myproject      # with the project's definitions in scope
```

## `sema infer`

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema infer --gguf <path> --tokenizer <path> --prompt "..." [--max N] [--temp T] [--seed N]
```

Runs a real local model directly — GGUF generation on GPU (Apple Metal) or CPU via
the pure-Rust candle backend. It requires the **`real-model` build**; a default
build prints how to enable it:

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
cargo build --release -p sema-cli --features real-model
sema infer --gguf model.gguf --tokenizer tokenizer.json --prompt "Hello" --max 64
```

`--max` bounds the generated tokens (default 64), `--temp` sets sampling
temperature (default `0.0`, i.e. greedy), and `--seed` fixes the RNG (default 42).

## Package commands

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema add <pypi-name | path | git+url>
sema remove <name>
sema list
```

`sema add` installs both **PyPI packages** (into the project-local `.sema/venv`,
usable immediately via `python.import`) and **native Sema packages** (from a local
path or `git+<url>`, installed into `.sema/packages/` and resolved by the import
loader). `sema remove` uninstalls; `sema list` shows what is installed.

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema add numpy
sema add ./greetings
sema add git+<repository-url>
sema list
sema remove numpy
```

## Editor integration

**CLI synopsis — reference text, not a standalone executable script; angle brackets identify required arguments.**

```
sema lsp [--stdio]
sema lsp index <workspace-or-project>
sema lsp source <workspace-or-project> <source-uri>
sema dap      # the debug adapter (semad) over stdio
```

`sema lsp` runs the language server that editors talk to for diagnostics, hovers,
and completion. `sema dap` runs the debug adapter so any DAP-speaking editor can
drive a Sema debug session (breakpoints, stepping, call stack, per-frame locals),
sharing the evaluator with `run`.

`lsp index` emits a non-executing `sema.project-graph/v1` snapshot of modules,
packages, symbols/usages, imports/calls/types/effects, diagnostics and declared
resources, with explicit dynamic limits. Its exit status is successful only for
a complete graph without error-severity compiler or lint diagnostics. A partial
index is not clean verification. `lsp source` resolves a source URI from that
workspace; obtain the URI from the graph rather than guessing one.

## The everyday loop

**Shell command template — requires an installed `sema` and the named project, toolchain or artifacts; replace illustrative paths before execution.**

```bash
sema check myproject                    # run after every edit
SEMA_STRICT=1 sema run myproject        # prove it does not quietly degrade
sema assure myproject --grade silver    # grade the contracts and properties
```

## See also

- [Toolchain](/start/toolchain/) — the task-oriented walkthrough.
- [Verification](/neurosymbolic/verification/) — the full model behind `assure`.
- [Effects catalog](/reference/effects-catalog/) — the capability rows the checker enforces.
