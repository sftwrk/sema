# SciRegistry — native-module signature registry (wave 1, §W3)

Toolchain: `/opt/homebrew/bin/cargo` 1.92.0, `rustc 1.92.0 (ded5c06cf 2025-12-08) (Homebrew)`, `RUSTDOC=/opt/homebrew/bin/rustdoc`, `CARGO_TARGET_DIR=/tmp/sema-target-sciregistry`, native arm64.

## What landed

One authoritative const-table registry (`sema-runtime/src/native_registry.rs`, `pub mod`) consumed by four surfaces; the runtime `math` dispatch tables in `prelude.rs` were converted to enumerable const slices (same names → same kernels; behavior-preserving) so the registry⇄dispatch consistency is machine-checked in both directions.

| Piece | File(s) |
|---|---|
| Registry (83 rows: name, kind, availability, family, arity+kw policy, per-arg domains, human domain, return kind, shape behavior, effects, canonical example, 1-line doc) | `crates/sema-runtime/src/native_registry.rs` (+5 unit tests) |
| Enumerable dispatch tables + constants (`UNARY_MATH_KERNELS`, `BINARY_MATH_KERNELS`, `INTEGER_MATH_NAMES`, `INTEGER_ROUND_NAMES`, `MATH_TENSOR_FORWARD_NAMES`, `MATH_CONSTANTS`, `RATIONAL_CONSTRUCTOR_NAMES`) | `crates/sema-runtime/src/prelude.rs`, `crates/sema-runtime/src/calls.rs` (constants resolve from table) |
| Static checker: `math.` unknown-member (+Levenshtein≤2 fix-it), arity, keyword policy, constant-called-as-function, equation-only fix-it, literal-domain mismatch; conservative gate = unaliased `import math`, unshadowed module top level, per-function suppression on local rebinding (`Cell<bool>` save/restore) | `crates/sema-runtime/src/typecheck.rs` (+3 unit tests incl. sibling-function scope) |
| Reflected docs: `sema doc` emits `native-math.md` / `native-builtins.md` / `native-equation.md` (+index section, HTML variant) from the registry | `crates/sema-cli/src/doc.rs` |
| LSP: `math.` completions (signature `detail`, doc, Function/Constant kinds) gated on `import math`; QQ constructors in general completions; `sema-lsp` now deps `sema-runtime` | `crates/sema-lsp/src/lib.rs`, `crates/sema-lsp/Cargo.toml` |
| Consistency tests (both directions), constants-read-not-call, fail-loud negatives, equation dispatch | `crates/sema-runtime/tests/native_registry.rs` |
| Typecheck fixtures (positive+negative) | `crates/sema-runtime/tests/typecheck.rs` (via unit tests in `typecheck.rs`; project-level fixture suite re-run) |
| Doc gate | `crates/sema-cli/tests/doc_native.rs` |
| LSP scripted session (spawns `sema-lsp` binary, LSP framing: initialize → didOpen → completion ×2 → shutdown/exit) | `crates/sema-lsp/tests/native_completion.rs` |

## Row counts per family (83 total)

| Namespace | Family | Rows | Names |
|---|---|---|---|
| math (67) | unary | 36 | cos sin tan acos asin atan cosh sinh tanh acosh asinh atanh exp exp2 expm1 ln log(1–2 args) log2 log10 log1p sqrt cbrt abs fabs fract degrees rad2deg radians deg2rad recip sign sgn erf erfc gamma lgamma |
| | binary | 7 | atan2 hypot copysign pow fmod remainder nextafter |
| | integer (checked i64) | 6 | factorial comb perm gcd lcm isqrt |
| | rounding | 4 | floor ceil trunc round |
| | tensor forwards | 7 | tensor matmul dot zeros ones eye arange |
| | reduction | 2 | mean, sum (kw `start` only) |
| | constants | 5 | pi e tau inf nan (attribute reads; calling = static error) |
| builtins (14) | rational ctors | 3 | QQ Rational rational |
| | tensor/embedding | 9 | tensor matmul dot zeros ones eye arange shape embed (`model.embed` effect; returns rank-1 Tensor) |
| | reduction | 2 | mean sum |
| equation (2) | differential | 2 | jacobian hessian (arity exactly 1; EquationOnly) |

## Evidence (exact commands; all from cortex root, cwd `sema`, env `RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc CARGO_TARGET_DIR=/tmp/sema-target-sciregistry`)

| Command | Result | exit |
|---|---|---|
| `cargo test -q -p sema-runtime --test native_registry` | 7 passed | 0 |
| `cargo test -q -p sema-runtime --lib -- native_registry:: typecheck::tests` | 9 passed (148 filtered) | 0 |
| `cargo test -q -p sema-runtime --test typecheck --test typecheck_conformance --test scientific_stdlib --test equations_run --test tensors_run` | 27 passed (5 suites) | 0 |
| `cargo test -q -p sema-lsp --test native_completion` | 1 passed | 0 |
| `cargo test -q -p sema-cli --test doc_native` | 1 passed | 0 |
| `cargo build -q` (workspace) | 0 warnings | 0 |

Consistency directions proven: (1) all 81 Runtime rows dispatch via their canonical example in scratch sessions (math spelling and free-builtin spelling separately; equation rows via an `equation:` block returning shape `[2, 2]`); (2) `runtime_math_dispatch_names()` — enumerated from the same const slices the dispatcher matches on — equals the registry's math rows exactly (set equality, both drift directions fail with named diffs); rational-constructor spellings likewise; every Builtin row is a registered prelude builtin.

## Honest gaps / notes

- Reverse-direction (dispatch→registry) machine enumeration covers the `math` namespace (all six families incl. constants) and the QQ constructor spellings. Free tensor/embedding builtins are forward-verified + prelude-membership-checked; there is no enumerable "all builtins" table, so a hypothetical new free tensor builtin would need a manual registry row (same review gate as before).
- Typecheck literal-domain checks flag only literal-certain bases (checker charter: zero false positives). `ArgDomain::Text` never flags (runtime coerces any value to text at `embed`); integer domains accept `rational` literals (QQ may canonicalize integral).
- LSP/doc/registry treat `jacobian`/`hessian` as equation-namespace rows (never `math.` members, never free builtins); `math.jacobian(...)` gets a targeted equation-block fix-it from `sema check`.
- `sema-lsp` now links `sema-runtime` (registry single-sourcing) — standalone LSP binary grows (rusqlite/ureq). `sema` CLI already linked both; no dependency cycle.
- Aliases are separate public-spelling rows (per scientific-conformance row convention): abs/fabs, degrees/rad2deg, radians/deg2rad, sign/sgn, ln vs log.
- `math.log` is one row (arity 1–2) even though it appears in both unary and binary kernel tables; the set-equality test treats names, not table multiplicity.
- Non-goals respected: zero runtime dispatch behavior changes (match→const-slice lookup only), no new math ops, no grammar/spec edits. Centrally-owned files untouched.
- Transient coordination: mid-run the shared tree was broken twice by sibling lanes (sema-math `MathValue::Exact` cutover; solver.rs/debug_web.rs); built green after their fixes — evidence rows above are post-fix.
