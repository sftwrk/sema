# EqBigInt — Wave 1 Lane Report

Equation `MathKind::Int` arbitrary precision + exact decimal literals + exact rounding (PRODUCTION-READINESS §2 stop-ship contradictions 1 & 2).

## Toolchain evidence
cargo 1.92.0 (Homebrew), rustc 1.92.0 (ded5c06cf 2025-12-08, arm64), RUSTC/RUSTDOC pinned to /opt/homebrew/bin, CARGO_TARGET_DIR=/tmp/sema-target-eqbigint. Python oracle: /Users/xpitfire/workspace/cortex/.venv/bin/python3 = 3.12.12 (stdlib `int`/`fractions.Fraction`; env carries sympy 1.14.0, unused by this gate). No pip installs.

## What landed

### Design
- AST (`sema-core`, zero new deps): `MathKind::Int(i64)` fast path unchanged; new `MathKind::BigInt(String)` (canonical decimal text, lexer-bounded 4,300 digits) and `MathKind::Decimal(String)` (canonical decimal/scientific text). `MathKind::Num(f64)` REMOVED — equation ASTs have no float literals by construction; ordinary floats stay IEEE f64.
- Lexer/token: `Tok::Float(f64, String)` now carries canonical source text (underscores stripped) so exactness is never lost at lex time; ordinary parser consumes the f64, equation parser the text.
- Values (`sema-math`): new `MathValue::Exact(BigRational)` — numeric exact lane, canonical (coprime, positive denom, never i64-fitting integer; single constructor `MathValue::exact`). `Sym` remains the symbolic lane; `sin(sym(1))` stays formal (pinned test), `sin(0.1)` computes numerically.
- Literal lowering (single text→number constructors, total): `exact_integer_literal`, `exact_decimal_literal` in value.rs — 4,300 significant-digit bound, scale bounds +4,932 / −9,233 (both derived and commented), final 16,384-bit `validate_exact`; typed `ResourceLimit`/`DomainError`, never a rounded float. `0.1`→1/10, `1.5e3`→1500, `1e300`→exact 10^300, `1e5000`→typed ResourceLimit.
- Arithmetic (`eval.rs::numeric_binop`): i64 checked fast path (add/sub/mul + python_i64_divmod floordiv/mod, `i64::MIN//-1` promotes exactly) → exact BigRational lane for all Int/Exact pairs over `+ - * / // % **` via shared `checked_exact_*` kernels → Sym lane unchanged → f64 lane only when a float operand is present. Int/Int true division → exact rational. `int ** negative` → exact rational (ordinary-runtime rational-lane parity). Non-integer exact exponents fall to the explicit f64 boundary.
- Pow policy unified with ordinary runtime (`symbolic.rs::checked_exact_pow`): any u32-magnitude exponent admitted under per-component minimum-bits preflight against the 16,384-bit ceiling (replaces the old 1,024 exponent bound; `MAX_EXACT_POWER`/`checked_component_pow` deleted). Mirrors `interp.rs::checked_rational_pow` exactly (preflight only, no post-check — runtime parity by design).
- Rounding (`floor/ceil/round/trunc/fract` builtins): exact semantics on the exact lane (BigRational floor/ceil/trunc/fract; hand-rolled banker's `round_half_even` matching Python), Python-parity f64 lane (`round_ties_even`, integral results exact past 2^53, non-finite → typed DomainError). `trunc`/`fract` are new equation builtins.
- Other exact integer kernels: factorial (`!`) exact BigInt under per-step bit ceiling (~1,754 steps max); `C(n,k)` exact with monotone prefix ceiling check (old silently-wrapping i128→i64 binomial deleted); unary neg checked (`-i64::MIN` promotes); `abs`/`sign` exact for Int/Exact; Σ/Π accumulate exactly until the first approximate term (explicit switch, no per-element rounding); `eval_int` (indices/ranges) rejects non-i64 exact values typed instead of truncating through f64.
- Forward AD (`diff.rs`): BigInt/Decimal constants enter duals through one checked exact→f64 boundary (`exact_safe_f64`); seeds, list constants, const-folded subexpressions, and pow exponents all guarded — an exact value beyond f64 fails typed instead of seeding ±inf partials. Symbolic differentiation of exact constants was already exact (`Sym::Exact`), preserved.
- Runtime bridge (`math_bridge.rs`): entry `Value::BigInt`/`Value::Rational` → `MathValue::exact` (numeric lane, arithmetic computes); exit integral exacts → `Value::integer` (Int/BigInt canonical, QQ slots widen losslessly via `coerce_exact_rational`), non-integral → canonical `Value::Rational`; applies to both `Exact` and `Sym::Exact` results.

### Files touched
sema-core: `src/token.rs`, `src/lexer.rs` (+test), `src/math_ast.rs`, `src/parser/math.rs`, `src/parser/expr.rs`, `src/parser/mod.rs`, `tests/equations.rs` (+shape test).
sema-math: `src/value.rs`, `src/symbolic.rs`, `src/eval.rs`, `src/diff.rs`, `tests/equation_exact.rs` (NEW), `tests/symbolic.rs` (decimal-QQ pin updated to contract).
sema-runtime: `src/math_bridge.rs`, `tests/rational_parity.rs` (pin: `return 0.5 -> QQ` now legitimately "1/2"; owner W2Gate notified, no gate collision — their gate is ordinary-runtime only), `tests/fixtures/equations/src/main.sema` (exact lines: `big := 2^100`, `third := 1/3 + 1/6`).
Coordination: Z3Smt landed the mechanical `proof.rs` BigInt/Decimal arms (via my value.rs helpers) and `solvers.rs` `Exact(_) => true` finiteness arm.

## Acceptance evidence (explicit exit codes)
| Command (env: pinned RUSTC/RUSTDOC, isolated target dir) | Result |
|---|---|
| `cargo build -q -p sema-core; echo exit=$?` | exit=0, no output (0 warnings) |
| `cargo build -q -p sema-math; echo exit=$?` | exit=0, no output |
| `cargo test -q -p sema-math` | exit=0 — all suites green incl. NEW `equation_exact` (7 tests: 2^100 eval/expand/subst, i64 boundary promotion, no-f64-roundtrip, rational+decimal identities incl. `0.1+0.2==3/10` and `==0.3`, Python rounding table incl. negative halves/big values/banker's ties, typed resource ceilings, 240-case oracle) |
| Python oracle (inside `equation_exact::python_fraction_oracle_parity`) | 240 seeded int/rational cases over `+ - * / // % ** < <=` vs CPython 3.12.12 `fractions.Fraction`, ONE batch subprocess, version header asserted (`PYTHON 3.12.12`); interpreter-missing ⇒ hard test failure (skip is not green) |
| `cargo test -q -p sema-core --test equations` | exit=0 (12 passed) |
| `cargo test -q -p sema-core` (all) | exit=0 (all suites ok) |
| `cargo test -q -p sema-runtime --test equations_run --test rational_parity --test bigint_parity` | exit=0 (1 + 16 + 1 … all ok) |
| `cargo build -q` (workspace); `echo exit=$?` | exit=0, ZERO warnings |

## Behavior changes (intended, contract-mandated)
- Equation decimal literals are exact: `0.1+0.2 == 0.3` is now TRUE in equations; representation of whole decimals is Int (`4.0`→4). Numeric kernels (`sin(0.5)`) unchanged via the explicit exact→f64 kernel boundary.
- `x^1024`-style pins still ResourceLimit via bit preflight; exponent bound is now resource-derived, not the arbitrary 1,024 (e.g. `10^4000` now computes exactly, as in ordinary runtime).
- Equation results exit canonically: integral → Int/BigInt, non-integral → QQ (previously integer Sym results exited as denom-1 QQ).
- `abs`/`sign` of Int return Int (Python parity; previously Num).
- `2 ^ -3` → exact 1/8 (previously f64 0.125) — matches ordinary-runtime rational lane and Python Fraction domain.

## Honest gaps / not in scope
- Equation `min`/`max` and vector/matrix lanes remain floating (documented open in the contract; non-goal here).
- `solvers.rs::compare` (discrete argmin objective ordering) still compares non-Int pairs via f64 — pre-existing; deferred under the token-budget directive after Z3Smt took the file's compile arms. Exact big-int objectives beyond 2^53 could mis-order; flagged for a follow-up lane.
- `sqrt` of exact values uses the f64 kernel (only abs/sign/recip are exact in the scientific table); exact perfect-square sqrt exists only in the Sym lane (`sqrt(sym(4))`→2, pinned).
- Pow preflight (runtime parity) admits results marginally past the ceiling in a corner (`10^5000` ≈16,610 bits computes; caught typed at the next checked op or runtime exit) — identical to ordinary runtime by design.
- No AD-specific new test; AD exactness is evidenced by green kernels/scientific_unary AD suites exercising Decimal literals through the dual path plus the typed beyond-f64 guards.
