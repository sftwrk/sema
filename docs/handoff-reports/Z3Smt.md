# Z3Smt lane report — W4 items 3–4 (SMT-LIB/Z3 boundary + CSP certificates)

## Landed

| Deliverable | Where | Status |
|---|---|---|
| SMT-LIB2 emitter, bounded QF fragment | `crates/sema-math/src/smt.rs` (`emit` module) | Done |
| Z3 adapter (pinned binary, bounded, two-phase) | `smt.rs` (`Z3Solver`, `z3run`) | Done |
| Result classification + solver evidence | `smt.rs` (`checker` and `solver_evidence`; Z3 cannot construct `Proved`) | Done |
| Bounded finite-CSP certificates + deterministic order | `smt.rs` (`FiniteCsp`, `CspCertificate`, `solve_finite_csp`, `verify_csp_certificate`) | Done |
| Runtime `solve:` certificate replay + journal | `crates/sema-runtime/src/solver.rs` (`certify_solution`) | Done |
| Gate tests | `crates/sema-math/tests/smt.rs` (12 tests), `crates/sema-runtime/tests/solver.rs` (+2 tests) | Green |
| Exports | `crates/sema-math/src/lib.rs` (`mod smt` + `pub use`) | Done |

## Semantics (as implemented)

- **Fragment**: quantifier-free integer/real **linear** arithmetic — `+`, `-`,
  scalar `*`, division by nonzero constants, comparisons `= != < <= > >=`,
  connectives `and/or/not/implies`. Variables are equation `"x"` strings (and
  `sym("x")`). Everything else ⇒ typed `Unknown(reason)`: nonlinear products,
  `x/0`, variable divisors, `iff`/`xor`, floor-div/mod, functions, quantifiers.
- **Logic selection is explicit** (`SmtLogic::QfLia | QfLra`); the same claim
  can be a theorem in one and not the other (`x < y implies x+1 <= y`).
  QF_LIA stays integral at **every lowering step** (a fractional intermediate
  like `x/2 = x/2` is rejected, never laundered via cross-side cancellation);
  QF_LRA lowers `Decimal` literals to exact rationals via the shared
  `crate::value::exact_decimal_literal` (no f64 detour).
- **External decision evidence**: assert the NEGATION, `(check-sat)`;
  `unsat` ⇒ `UnverifiedUnsat` with `SmtSolverEvidence` binding {canonical
  decision script, SHA-256 obligation digest, logic, reported solver identity}.
  `verify_smt_solver_evidence` re-lowers, re-emits, and compares the digest and
  expected reported identity. This verifies evidence integrity and provenance,
  not theorem truth: an arbitrary configured executable can print `unsat`, so
  this path cannot construct `Proved` without an independently checked proof
  object.
  `sat` ⇒ second run with `(get-value …)`; the model is trusted **only after
  exact rational substitution in our own evaluator falsifies the claim**
  (QF_LIA additionally requires integral values). `unknown`/timeouts preserved
  as typed `Unknown`. Two-phase invocation: decision script first; model query
  only after `sat`; any solver stderr/nonzero-exit/extra output is a typed
  failure (sole exception: the hard-timeout `timeout` token).
- **Bounds (all typed)**: 20,000 nodes, depth 256, 64 variables, pow ≤ 32,
  1 MiB script, 1 MiB output, `-t:5000` soft / `-T:30` hard timeouts, CSP ≤ 8
  vars / ≤ 1,000,000 assignments.
- **Z3 selection**: `SEMA_Z3` override, else pinned
  `/Users/xpitfire/miniforge3/bin/z3`; **no PATH fallback**; absent ⇒
  `Unknown("z3-unavailable…")`, fail closed. Selection is not authentication:
  the override may name an arbitrary executable, and the selected pathname is
  reopened at spawn time.
- **CSP order key (documented contract)**: DFS with variables in DECLARATION
  order, each domain ascending `lo..=hi` ⇒ certificates sorted
  lexicographically by assignment tuple. Same key documented for the runtime
  `solve:`/`solve all` (declaration order × domain iteration order).
- **Runtime `solve:`**: every accepted solution is re-verified by a full
  constraint pass in a fresh scope (assignment overlaid on the enclosing env —
  outer references keep working) before binding/collection; failure ⇒ typed
  `SolveError` (fail closed). Verified certificates are journaled as
  `solve.certificate` records carrying the full evaluated domain list (≤64
  values/var, else explicitly `replayable=false`), the assignment, and
  `verified=true`. Constraints are evaluated a search-dependent number of
  times + once more per accepted solution ⇒ must be deterministic in the
  bound variables (documented; already required by backtracking correctness).

## Evidence (all commands from `sema/`, pinned toolchain: cargo 1.92.0 (Homebrew), rustc 1.92.0 ded5c06cf, `RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc CARGO_TARGET_DIR=/tmp/sema-target-z3smt`)

| Command | Result | Exit |
|---|---|---|
| `z3 --version` (pinned path) | `Z3 version 4.15.4 - 64 bit` | 0 |
| `cargo test -q -p sema-math --test smt` | 12 passed / 0 failed (z3 executed; 15.5–17.1 s) | 0 |
| `cargo test -q -p sema-runtime --test solver` | 6 passed / 0 failed | 0 |
| `cargo build -q` (workspace) | no output ⇒ 0 warnings | 0 |
| `cargo test -q -p sema-math` (full crate, final re-run after EqBigInt landed) | 11 suites all `ok` — 107 tests, 0 failed | 0 |

### Gate counts (from the green `--test smt` run, `--nocapture`)

- **QF_LIA negation-unsat reports with integrity-replayed evidence: 80**
  (20 handcrafted + families A/B/C), each evidence record carrying
  `Z3 version 4.15.4 - 64 bit`, digest-replayed via
  `verify_smt_solver_evidence`.
- **QF_LRA negation-unsat reports with integrity-replayed evidence: 50**
  (midpoint density, exact
  decimals `0.1+0.2=0.3`, scaling/division families).
- **False claims ⇒ checked counterexamples: 20** (LIA gap claim, LRA
  rational witness in (0,1), closed `1 = 2` with empty model, `x != k`
  family) — every model replayed through `eval_claim_exact` ⇒ `false`;
  LIA models verified integral.
- **500 seeded bounded CSPs** (xorshift64\*, seed `0x5345_4D41_5734_4353`):
  376 sat / 124 unsat, **21,108 total models**, all enumerated certificates
  verified by exact substitution, **all 500 z3 completeness cross-checks
  green** (formula + explicit domain bounds + blocking clauses ⇒ `unsat`),
  **63 literal z3 model-set enumerations compared as exact sets** (stride 6,
  ≤48 models). Upstream executed: `Z3 version 4.15.4 - 64 bit`.
- **Corrupt-evidence mutations rejected**: SMT {script, digest, version,
  logic, reported solver identity, foreign claim} and CSP certificate
  {out-of-domain value,
  unsatisfying assignment, tampered bounds, version, renamed var} — all
  `Err`, tests green.
- **Fake-unsat regression**: an arbitrary executable that reports a compatible
  version and prints `unsat` for the false claim `1 = 2` produces only
  `UnverifiedUnsat`; its evidence reference uses the non-proof
  `sema:evidence:smt-solver:v1:` namespace.
- **Determinism**: CSP enumeration bit-reproducible; documented order key
  asserted on fixed problems (sema-math + runtime `solve all` `12,21,22`).
- Runtime: 3 `solve.certificate` journal records for a 3-solution `solve all`,
  each `verified=true`, `replayable=true`, full domain list `x∈[1 2 3](3)`.

## Coordination

- EqBigInt: converged on their shared `value.rs` exact-literal helpers
  (`exact_integer_literal`/`exact_decimal_literal`) in both `smt.rs` and
  `proof.rs`; took over their migration fallout in `proof.rs` (exact
  `BigInt`/`Decimal` arms, f64 coercion removed) and `solvers.rs`
  (`MathValue::Exact(_) => true` finiteness arm) with their confirmation.
- solver.rs (runtime) brace breakage during editing was fixed within the
  session; runtime lib later confirmed green by DbgSource.

## Honest gaps / limits

1. RESOLVED before yield: the earlier full-crate red
   (`equation_exact::rounding_matches_python_including_negative_halves`,
   EqBigInt's suite, f64 detour on `1e300`) was reported to EqBigInt with
   diagnosis and fixed by them; final re-run:
   `cargo test -q -p sema-math` ⇒ 11 suites all `ok` (107 tests, incl. the
   12-test smt gate with z3 executing), exit=0; workspace `cargo build -q`
   ⇒ no output (0 warnings), exit=0.
2. **Runtime kernel exposure deferred (stated honestly per brief)**:
   `prove_identity` is exposed via `eval.rs` kernel dispatch +
   `MathValue::Proof(ProofResult)` + `math_bridge::proof_value`. Exposing
   `prove_lia`/`prove_lra` the same way requires either generalizing
   `ProofResult` (shared enum consumed by files EqBigInt owns mid-migration)
   or a new `MathValue` variant (also theirs). Riskier than value during the
   BigInt migration ⇒ the adapter is crate-level (`sema_math::prove_claim`);
   wiring plan: add a distinct external-solver result surface rather than
   generalizing `ProofResult::Proved`; only an independently checked proof
   object may enter that variant.
3. Fragment limits (typed, tested): no `iff`/`xor`, no floor-div/mod, no
   nonlinear terms, no bool variables, no `Abs`/functions; QF_LIA division
   must divide its linear form exactly; `unknown` reasons are not enriched
   with `(get-info :reason-unknown)`.
4. `verify_smt_solver_evidence` checks evidence integrity (claim binding,
   script, digest, logic, and optionally expected reported identity); it does
   not authenticate the executable or establish theorem truth. The configured
   path is not held as a verified file descriptor or bound to a trusted binary
   digest, and version output is self-reported.
5. Negation-`unsat` therefore remains `UnverifiedUnsat`. No Z3 proof object is
   requested or independently checked. Complete process-tree containment,
   strict end-to-end deadline enforcement on every cleanup path, output parsing
   quotas, and equivalent non-Unix isolation also remain open.
6. Runtime `solve.certificate` journal records are replayable only up to the
   64-values/var domain bound (larger domains marked `replayable=false`) and
   capture values via bounded display (48 chars/value).
7. CSP domains in `sema-math` are contiguous integer intervals `[lo, hi]`
   (explicit bounds per contract); sparse/typed domains live only in the
   runtime `solve:` path.
8. `smt.rs` `solvers.rs` integration: the brief guessed the finite-domain
   solve lived in `sema-math/src/solvers.rs`; it lives in
   `sema-runtime/src/solver.rs` (extended there). `solvers.rs` only needed
   the `Exact` finiteness arm; no other change was warranted.
