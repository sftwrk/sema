---
name: sema-language
description: "Use when reading, writing, reviewing, or running Sema code (.sema files) or working on the Sema compiler/toolchain under sema/. Sema is Cortex's AI-native, neurosymbolic programming language (Rust reference implementation, Python-shaped syntax). Covers the toolchain (sema check/run/assure/doc/parse/repl + cargo for the compiler), the core + neurosymbolic constructs, the mandatory edit→check→assure workflow, and the no-silent-no-ops ethos. Trigger phrases: sema, .sema file, sema check, sema assure, simulate def, semantic.*, policy, loop until, with meter, neurosymbolic, write this in Sema, the language, LANGUAGE.md."
---

# Sema Language

Sema is Cortex's **AI-native, neurosymbolic programming language** — a first-class
Cortex language on par with Python and TypeScript. It has a real Rust reference
implementation (interpreter + opt-in bytecode VM) in the `sema/` submodule. Syntax
is Python-shaped (indentation, `def`, `struct`), but the semantics are new: models,
contracts, effects, and semantics are language constructs, not library calls.

Treat this skill as the operational guide. The **normative reference** is
`sema/docs/LANGUAGE.md` (sections are cited as §N below); design rationale is in
`sema/docs/*.md`; the doc website is generated under `sema/docs-site/`.

## Where things live

- `sema/crates/` — the compiler/runtime (Rust). `sema-core` (lexer/parser/AST),
  `sema-runtime` (tree-walker + VM + prelude + stdlib injection), `sema-cli`,
  `sema-lsp`, `sema-math`, `sema-model` (candle backends, `--features real-model`).
- `sema/stdlib/sema/*.sema` — the **standard library written in Sema**, embedded in
  the compiler and importable everywhere as `from std.<module> import …`.
- `sema/examples/<project>/src/*.sema` — the worked corpus (each is a runnable project).
- `sema/grammar/` — `sema.ebnf` (must stay in sync with LANGUAGE.md §6, checked by
  `grammar/check-drift.sh`) and `tree-sitter-sema/`.
- `sema/docs/LANGUAGE.md` — the language spec + the D-numbered decision log.

## The toolchain (this is how you verify Sema)

A Sema **project** is a directory with `src/*.sema` (entry: `main.sema`'s `main()`).
Run from `sema/` (the CLI is `./target/release/sema` after a build). The real
subcommands are `tokens parse check run infer doc assure repl dap add remove list
lsp` (there is **no** `fmt` and **no** `test` subcommand):

- `sema run <project>` — execute `main()`. `SEMA_STRICT=1` turns recoverable
  degradations into hard errors — use it when verifying.
- `sema check <project>` — static checks: parse, arity, struct fields, effect-row
  discipline, **unrecognized-directive warnings** (the silent-no-op guard, §5.9),
  policy-example verification (§5.8). Run this after every `.sema` edit.
- `sema assure <project> [--grade bronze|silver|gold]` — the verification engine
  (§5.7); default grade is `silver`. Runs the `test "…":` blocks, fuzzes `ensure`
  properties (counterexamples), and at `gold` mutation-tests. `silver`+ requires
  explicit effect rows. (There is no separate `sema test` command — tests run
  inside `assure`.)
- `sema doc <project>` — reflected documentation (docstrings + signatures), written
  to `<project>/docs/api` or `--out DIR` (`--html`, `--skills`). Drives the docs site.
- `sema parse <project> [--ast]` / `sema tokens` / `sema infer` — inspect the parse
  tree / token stream / inferred types.
- `sema add <pkg>` / `sema remove` / `sema list` — the package manager (§5.45).
- `sema repl` — interactive console (`:doc NAME`, `:trace`); `sema dap` / `sema lsp`
  are the debug-adapter / language-server entry points.

**Compiler work (editing `sema/crates/` or `sema/grammar/`)** is verified with the
Rust toolchain, not the Sema CLI:

- `cargo build -q` (expect **0 warnings**) and `cargo build -q --features real-model`.
- `cargo test -q` (all suites green).
- `./grammar/check-drift.sh` (grammar EBNF ↔ LANGUAGE.md §6 must stay in sync).
- After adding a language keyword: update the lexer/parser, `exec_stmt`/dispatch,
  the typechecker + `assure` walkers, the tree-sitter grammar, the LSP keyword list,
  and the VS Code extension (`sema/editors/vscode`).

## Cortex governance (posture-gated runs)

In a Cortex runtime, `sema run` is **policy-governed**: the harness seeds a sealed,
program-immutable root policy before `main()` runs, so a program can only *shrink*
authority, never widen past the Cortex posture. Design + acceptance:
`agent-harness/sema-governance-integration.md` and `agent-harness/acceptance-tests.md`
→ "Sema Governance Validation".

- **Flags / env.** `sema run <proj> --posture <id> [--policy-snapshot <file>]
  [--policy-endpoint <sock>]`, or the launcher-set env `SEMA_POSTURE` /
  `SEMA_POLICY_SNAPSHOT` / `SEMA_POLICY_ENDPOINT`. Unset ⇒ ungoverned (unchanged dev
  behavior). Implementation: `sema/crates/sema-runtime/src/governor.rs` + `sandbox.rs`.
- **Built-in postures.** `sema-sandbox` (least authority — pure compute + workspace
  `fs.read`; no net/exec/ffi/write) is the default; `sema-agent` (workspace fs r/w +
  db, approval-gated net/ffi/model, no raw exec); `admin` (unrestricted, but the
  danger floor + command denylist still apply). These mirror the `sema.effect.*`
  capabilities + postures in `control/plane/src/server/services/policies.ts`.
- **What a governed run enforces.** Each effect is checked against the posture's
  allow-set (`Denied: policy cortex:<posture> denies effect <e> … not in the policy
  allow set`), plus: `!{*}` refused under any restricting posture; `net.connect`
  endpoint scoping; approval-required effects fail closed when headless; a posture
  command denylist on `proc`/`code.exec`; a bounded taint watermark (model/net/ffi
  output can't reach an exec sink); and, when exec *is* granted, an OS sandbox (macOS
  `sandbox-exec` / Linux `bwrap`) confines the child. Missing/stale snapshot ⇒ deny-all.
- **A `Denied` under governance is expected, not a bug.** Do **not** route around it by
  widening the program's own `policy`/effect row — you cannot widen past the sealed
  root. Use a more capable operator-assigned posture, or narrow the code's effects.
- **Verify governance** with `make sema-govern-audit` (runtime gauntlet
  `sema/crates/sema-cli/tests/governance.rs` + control-plane `test/sema-policy.test.mjs`
  + `tests/test_sema_govern.py`); it is wired into `make agentic-security-test`.

## Writing Sema — the constructs you will use

Core (Python-shaped): `def f(x: T) -> R !{effects}:`, `mut`, `struct`, `enum`,
`trait`/`impl`, `match`/`case`, `for`/`while`, `with`, `expect`/`except`, lambdas
(`lambda x: e` / `x => e`), generics `[T]`, f-strings, `list`/`dict`/`tuple`.
**No classes/inheritance** — traits + ADTs only.

Neurosymbolic + governance (what makes Sema Sema):

- **Effects** `!{fs.read, model.invoke, net.connect}` — typed capability rows on
  every function; the deterministic core is `!{}` (§3.6). Calling an unknown op on
  a known namespace errors; declaring a capability stays open.
- **`simulate def … by <model>:`** — a model implements the body; `sem "…"`
  descriptors (triple-quoted for multi-line), `budget tokens=…, time=…`,
  `ensure`/`check semantics(…)` contracts, `use template/context/protocol` (§5.5).
- **Semantic verbs** `semantic.filter/rank/map/classify/extract/summarize/`
  `translate/cluster/dedup/…` and the `~=` calibrated-similarity operator (§5.30/§5.1).
- **Contracts** `require`/`ensure`/`invariant` (hard, raise `ContractViolation`) and
  `check` / `check semantics(…, alpha=…)` (soft, monitored) (§5.4).
- **`policy`** — capability governance with `allow:`/`forbid:`/`examples:` (examples
  are verified at load) + `@Policy` decorators; `with policy(...)` scopes (§5.8).
- **`loop … until <cond> [max_iters N]:`** — declarative do-until agent loop (§5.29);
  the functional form is `std.agent_loop.loop_until`.
- **`with meter as u:` / `with budget(tokens=…, calls=…) as b:`** — ambient usage
  metering + hard spend caps (§3.6); no `(result, usage)` tuples.
- **`monitor`** (conformal-martingale drift + `on drifted:`, §5.9), **`protocol`**
  (session-type transitions, §5.12), **`collector`**/`|>` tap (retention + export,
  §5.16), **`supervise`/`heal`** (governed self-healing, §5.11), **`solve`**
  (constraint solving, §5.51), **`monitor`/`assure`/`test`** (verification).
- **Decorators** — any function is a decorator (`@name`); `call(fn, args)` proceeds
  (§5.53). **Capability providers** `@provides("embed"|"generate"|"db"|…)` swap a
  backend in Sema (§5.52).
- **Standard library**: `from std.belief import Belief`, `from std.cache import
  memoize`, `from std.document import Report, render`, `from std.agent_loop import
  loop_until`, `std.usage`, `std.provenance`, `std.collections`.

## Mandatory workflow

1. **Before writing**, skim the relevant `sema/docs/LANGUAGE.md` § and a matching
   `sema/examples/*` project — the syntax is new; do not guess it.
2. **Edit** `.sema` files. Prefer the stdlib and the neurosymbolic constructs over
   hand-rolled loops (e.g. `semantic.dedup`, `loop until`, `with meter`).
3. **`sema check <project>`** — must be clean (fix every warning; an unrecognized
   directive means a typo/misplaced clause that does nothing at runtime).
4. **`SEMA_STRICT=1 sema run <project>`** and **`sema assure <project> --grade silver`**.
5. For **compiler** changes: `cargo build -q` (0 warnings), `cargo test -q` (green),
   `./grammar/check-drift.sh`, and update `impl/STATUS.md`.

## Ethos (enforced by the sema-quality rule)

- **No silent no-ops.** Syntax that parses must have an effect or fail loudly. If a
  construct can't be implemented, make it error or document it — never let it
  silently do nothing. `sema check` flags unrecognized directives for this reason.
- **Never fake.** Don't stub a feature to look done. Real models run via
  `--features real-model` (download outside the sandbox with the sandbox disabled).
- **Keep it compact + honest.** Use the new constructs to shrink code; state what is
  verified vs partial. Update `impl/STATUS.md` and LANGUAGE decisions (D-log) for
  language changes; keep the grammar and tree-sitter/LSP/VS-Code surfaces in sync.
