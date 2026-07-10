# Z3Smt lane report — W4 items 3–4 (SMT-LIB/Z3 boundary + CSP certificates)

## Landed

| Deliverable | Where | Status |
|---|---|---|
| SMT-LIB2 emitter, bounded QF fragment | `crates/sema-math/src/smt.rs` (`emit` module) | Done |
| Z3 adapter (pinned binary, bounded, two-phase) | `smt.rs` (`Z3Solver`, `z3run`) | Done |
| Producer/checker separation + certificates | `smt.rs` (`checker` module; only constructor of `Proved`/`Disproved`) | Done |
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
- **Proving**: assert the NEGATION, `(check-sat)`; `unsat` ⇒ `Proved` with a
  certificate binding {canonical decision script, FNV-64 obligation digest,
  logic, `z3 --version` identity}; `verify_smt_certificate` replays by
  re-lowering + re-emitting + digest compare (+ solver identity when live).
  `sat` ⇒ second run with `(get-value …)`; the model is trusted **only after
  exact rational substitution in our own evaluator falsifies the claim**
  (QF_LIA additionally requires integral values). `unknown`/timeouts preserved
  as typed `Unknown`. Two-phase invocation: decision script first; model query
  only after `sat`; any solver stderr/nonzero-exit/extra output is a typed
  failure (sole exception: the hard-timeout `timeout` token).
- **Bounds (all typed)**: 20,000 nodes, depth 256, 64 variables, pow ≤ 32,
  1 MiB script, 1 MiB output, `-t:5000` soft / `-T:30` hard timeouts, CSP ≤ 8
  vars / ≤ 1,000,000 assignments.
- **Z3 resolution**: `SEMA_Z3` override, else pinned
  `/Users/xpitfire/miniforge3/bin/z3`; **no PATH fallback**; absent ⇒
  `Unknown("z3-unavailable…")`, fail closed.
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

- **QF_LIA obligations proved via negation-unsat + independently replayed: 80**
  (20 handcrafted + families A/B/C), each certificate carrying
  `Z3 version 4.15.4 - 64 bit`, digest-replayed via `verify_smt_certificate`.
- **QF_LRA obligations proved + replayed: 50** (midpoint density, exact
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
- **Corrupt-certificate mutations rejected**: SMT {script, digest, version,
  logic, solver identity, foreign claim} and CSP {out-of-domain value,
  unsatisfying assignment, tampered bounds, version, renamed var} — all
  `Err`, tests green.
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
   wiring plan: add an `eval_builtin` arm mirroring `prove_identity` +
   generalize `ProofResult::Proved`'s certificate to an enum + one match arm
   in `math_bridge::proof_value`.
3. Fragment limits (typed, tested): no `iff`/`xor`, no floor-div/mod, no
   nonlinear terms, no bool variables, no `Abs`/functions; QF_LIA division
   must divide its linear form exactly; `unknown` reasons are not enriched
   with `(get-info :reason-unknown)`.
4. `verify_smt_certificate` with `expected_z3_version=None` checks integrity
   (claim binding + digest) but cannot re-derive solver identity offline —
   documented; identity is enforced whenever a live solver is present (and
   any tamper shifts `certificate_ref`).
5. An `unsat` verdict is z3-trusted (recorded provenance, replayable script);
   there is no independent proof-object reconstruction — per contract, the
   certificate binds digest+logic+solver identity instead.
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
