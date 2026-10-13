# Compiler lint and execution guidance

SEMA's correctness checker, semantic graph and lint engine have different jobs:

- **Correctness** checks names/imports, types, effects and language contracts.
- **Lint** checks structural documentation and maintainability rules and offers explicitly heuristic design/performance advice.
- **Runtime guidance** reports dispatch-frequency facts from an explicitly executed program. It does not estimate latency, cost or speedups.

The same lint registry and source analysis serve the CLI, LSP diagnostics/actions, MCP and coding skills. Source analysis never executes project code, installs packages, evaluates model providers or fetches resources.

## Commands

```sh
sema check path/to/project
sema lint path/to/project
sema lint path/to/project --json
sema lint path/to/project --deny-warnings
sema lint path/to/project --fix
sema lint --rules --json
```

`--select DOC001,CPL001,FMT001` and `--ignore DOC003` override the corresponding manifest lists. Omission preserves project configuration; an explicitly empty list clears that override. Unknown codes/options are errors, not ignored settings. Explicit `sema lint` runs even if automatic lint guidance is disabled for the project.

Warnings fail `sema check` when project enforcement is enabled, and fail explicit lint when configured or when `--deny-warnings` is used. Heuristic **Advice** does not become a correctness failure. Compiler errors remain errors regardless of lint selection. Reports distinguish index completeness, validity, warning/advice counts and dynamic rules not evaluated by static analysis.

## Project policy

```toml
[lint]
enabled = true
enforce = true
preset = "strict"
documentation_profile = "strict"
max_complexity = 10
max_function_lines = 60
max_parameters = 6
repeated_strings = 3
runtime_call_threshold = 100
ignore = []
```

Presets are `standard`, `strict` and `minimal`. Standard provides guidance without forcing documentation on a single trivial declaration. Strict requires documentation headers on nonempty modules and documentation for public callables. Minimal selects only safe whitespace guidance, plus invalid-suppression diagnostics. A `select` list replaces the preset selection; `ignore` wins. All thresholds are validated and bounded.

The standard documentation profile treats a public callable as nontrivial when its complexity exceeds one, its token-start code lines exceed five, or it declares more than three parameters. Any callable exceeding a configured maintainability threshold needs documentation and an explanatory body comment. Nested callables are measured separately: an outer function's comment does not document a nested declaration, and a nested body comment does not explain its enclosing function.

SEMA `sem` descriptors and signature-preamble docstrings count as callable documentation. Abstract trait/suite signatures have no executable body and are exempt from body-documentation checks; executable transition/suite headers retain their actual name, span, parameters and body. Expression lambdas measure the expression after the arrow/colon, not parameter syntax. Initial substantive comments, docstrings or module `sem` descriptions count as headers. Shebangs, tool directives and empty comments do not. These checks establish **structural presence**, not truth, completeness or the quality of prose. Do not insert filler to silence them; explain purpose, assumptions, units, invariants and non-obvious design choices.

## Rule families

Use `sema lint --rules` or MCP `sema_rules` for the authoritative registry and explanations.

| Codes | Guidance | Automatic edits |
|---|---|---|
| `DOC001`–`DOC003` | Module headers, public/complex callable documentation, explanatory comments | None; no invented documentation |
| `CPL001`–`CPL003` | Measured complexity, code-line count, parameter count | None; decomposition needs review |
| `DES001` | Recurring comparison/match strings may deserve named immutable bindings or enums | None; equal text need not mean the same domain |
| `DES002` | A manual observer-style callback broadcast may fit `event`/`subscriber`/`emit` | None; ordering, authority and event semantics must be reviewed |
| `PERF001` | List/string reconstruction inside loops; consider append/join when semantics permit | None; mutation can change alias behavior |
| `EFF001` | Review wildcard authority on application callables; generic combinators are distinct | None; never remove required authority blindly |
| `UNU001`–`UNU002` | Canonically resolved unused imports/local bindings in complete scopes | None; imports/initializers can have effects |
| `FMT001` | Trailing layout whitespace outside literals/comments/foreign source | Token-equivalent whitespace deletion only |
| `LINT001` | Invalid configuration or malformed/reasonless suppression | Cannot be ignored or suppressed |
| `RUN001`–`RUN003` | Actual interpreted/model-backed/foreign callable dispatch frequency | Advice only, based on explicit execution |

Complexity counts control-flow decisions, guarded/non-default match alternatives, exception handlers, comprehensions, conditional expressions and short-circuit operators. Code length counts distinct lexer-token start lines, not quoted foreign code or the interior lines of literals. Mathematical/proof languages are not reinterpreted as ordinary SEMA control flow.

## Narrow exceptions

A justified exception names exact codes and applies only to the same physical line, or to the immediately following code line when the directive is standalone:

```sema
# sema: ignore[DOC002] -- signature documentation is maintained by the external protocol
pub def protocol_identity(value: int) -> int !{}:
    return value
```

A reason is required. Unknown/duplicate codes, missing reasons, attempts to suppress `LINT001`, and directives without an immediate target produce `LINT001`. A blank line is not skipped. Suppression-looking text inside literals or foreign source has no effect. Runtime-rule selection belongs in project configuration, not line comments.

## Fix and refactoring safety

`sema lint --fix` changes only admitted project/test source files. It does not edit installed packages, embedded/native declarations or resource data. `FMT001` edits must match current source, preserve UTF-8 boundaries, avoid overlap and preserve the complete lexer token stream—including layout. Raw/triple strings, SQL, regex content, foreign bodies and comment formatting are protected. Changed source is reanalyzed after writing.

Before `--fix` writes anything, every discovered project's configuration and source-admission prerequisites must pass. Invalid or incomplete workspaces return `fixRefused: true` without source edits; checking a single file still honors its enclosing project's lint policy.

CLI publication is directory-descriptor-relative and exclusive: a concurrent replacement is not overwritten, and changing a parent pathname cannot redirect the write into another directory. The original inode is retained under the project's private `.sema/lint-recovery/` directory, including writes made through an already-open original file descriptor. JSON `recoveryFiles` and human output identify those originals. Compare them before recovery; never blindly restore over a newer editor save. Retained originals are not automatically deleted.

Unsupported platforms/filesystems fail with `FixUnsupported` rather than falling back to an unsafe replacement; use versioned LSP edits there. A workspace fix is not a multi-file transaction: a later I/O or concurrent-edit failure reports already-updated files and retained originals instead of claiming rollback.

LSP quick fixes carry current document versions and source identity. Design suggestions are not automatic transformations. Use definitions/references and change impact before moving responsibilities, replacing strings with enums, introducing `emit`, batching calls or changing mutation. Dynamic/generated consumers are explicitly outside a complete static refactoring proof.

## Runtime evidence, not speculative profiling

```sh
sema run path/to/project --vm --execution-report --guidance
```

`--guidance` is a runner option before `--`; after `--` it remains a program argument. The flag analyzes the actual returned `ExecutionCoverage` and emits a structured `sema.runtime-guidance/v1` record to stderr, without changing application stdout or implicitly enabling VM/source capture. It uses the same selected `RUN` codes and `runtime_call_threshold`.

- `RUN001` requires VM requested and enough dispatches that actually fell back from that requested VM with an interpreter-only reason. Module-initialization tree-walker calls before VM activation do not inflate the fallback counter, even when the same function is called afterward. Do not remove contracts or authority checks to force bytecode; profile before isolating a pure hot computation into a native kernel.
- `RUN002` reports model-backed **callable dispatch attempts**. These are not provider-request counts, retries, tokens, duplicate work, latency or cost.
- `RUN003` reports foreign callable dispatch attempts, not subprocess launches or measured bridge overhead.

Counts can include failures handled by a successful enclosing run. Direct builtins and separately hosted child sessions are not established coverage. Counts are emitted as exact decimal strings. Module/function labels do not provide a source span or content digest; no current-source location is fabricated. Empty advice does not prove good performance. Failed runs without returned typed coverage report guidance unavailable rather than zero observations.

## Human and agent workflows

VSCode shows compiler-owned lint codes and offers safe quick fixes. `sema.lint.enabled=false` hides nonfatal guidance; project-enforced errors remain visible. The rule policy and thresholds live in `sema.toml`, not an editor-only convention.

MCP `sema_lint` is read-only: it rejects fix/execute requests. `sema_rules` explains codes, phase and fixability. Pair them with `sema_analyze`, `sema_context`, `sema_references`, `sema_impact`, `sema_packages` and `sema_source`; treat partial/dynamic coverage as a limit, not a clean result. The canonical SEMA skill follows this sequence before editing and requires owning runtime/tests afterward. See [`tools/intelligence`](../tools/intelligence/README.md) and the [VSCode guide](../editors/vscode/README.md).
