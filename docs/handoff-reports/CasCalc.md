# CasCalc — W3/W5/W6 CAS/AD/numerics lane (handoff report)

Status: **D104 conditional calculus plus bounded public `limit`, `series`,
`jvp`, and generic `ode(..., method)` vertical slices are green across tree/VM and static
metadata. Required SymPy/PyTorch/SciPy volume gates are green; number theory,
interpolation/Lean, wider AD/ODE, and general CAS remain open.** The original design map below is retained as
historical successor context.

## CONTINUATION DONE (2026-07-11)

- Generalized exact symbolic powers to perfect rational roots, including
  negative odd roots, while checked execution propagates domain/resource
  failures under the shared 16,384-bit ceiling.
- Added bounded `CalcError`, `Condition`, and `CondSym` APIs. Opt-in
  `conditional_simplify` performs domain-aware cancellation and identities
  (`x/x`, `sqrt(x)^2`, `sqrt(x^2)`, `exp(ln(x))`, `ln(exp(x))`) while returning
  normalized `NonZero`/`NonNegative`/`Positive` obligations. Additive
  cancellation pre-collects source definedness, zero products collapse only
  for expressible domains, exact condition checks avoid `f64` underflow, and
  every result is revalidated against exact-resource bounds.
- Added exact `integrate`/`integrate_definite` over expanded QQ polynomials and
  rational powers of the integration variable. Hidden negative/fractional
  factors preserve conditions; `x^-1` produces `ln(abs(x))`; definite intervals
  are checked against every condition; unsupported functions fail typed.
- Equation `cancel(expr)` and `integrate(expr, variable[, lo, hi])` return
  `(Sym, list[condition Sym])` in both tree-walker and VM. Native signature rows
  expose arity/domain/result metadata to checker/docs/LSP.
- Evidence: calculus 14/14, symbolic 16/16, equation calculus runtime 4/4,
  equation AD 2/2, equation ODE 3/3, registry 7/7,
  and integrated full `sema-math` green. An independent audit found and drove
  fixes for domain-erasing additive cancellation, swallowed exact-power
  resource errors, zero-product conditions, exact-condition underflow, and
  unchecked simplifier result growth.
- The pinned SymPy 1.14.0 gate executes 11,000 exact cases: 10,000 QQ/ZZ polynomial cases plus 500 finite-point rational limits and 500 order-12 Taylor series in
  one subprocess: 2,500 each expand/differentiate/substitute/factor. All factor
  cases are deliberately split rational quadratics; 1,250 repeat a root, and
  canonical roots/multiplicities must match, so an identity factorer fails.
  Zero divergences; 81.402 s in the final required release run. The corpus found
  and fixed bounded nested-power expansion after substitutions such as
  `p(x^2)`.
- The pinned PyTorch 2.12.1 derivative gate sends a fixed 900-candidate corpus upstream
  before evaluating Sema. Acceptance classification matches all 900; 744 joint
  value/first-derivative and 142 smooth second-derivative comparisons have zero
  divergence. A second public-JVP gate matches 256 scalar/vector float64 cases.
  It found and fixed an unstable `Dual::div` primal calculation.
- The pinned SciPy 1.17.1 / NumPy 2.4.6 gate covers 250 integrations (exactly
  200 tightly converged and 50 honestly non-converged singular cases) plus 60
  non-stiff RK45 systems / 90 components. It found and fixed false Simpson
  convergence caused by oscillatory sample aliasing. Public equation
  `ode(..., "rk45")` now crosses tree/VM/checker/docs/LSP through pure equation callbacks.
- All three workers have hard kill+wait deadlines and exact version headers.
  `scripts/run_scientific_release_gates.sh` forces required mode; its final run
  passes CAS, derivative AD, public JVP, SciPy, dense-linalg, and public
  calculus/AD/ODE runtime targets.

Honest boundary: these are strong bounded scalar-real/exact-rational slices,
not SymPy/Wolfram-class completion. Number theory, interpolation/splines,
multivariate/general integration, transcendental/algebraic/complex/path limits,
Laurent/Big-O series, complex/tensor/reverse AD, ordinary ODE callbacks,
stiff/implicit methods, events/dense trajectories, DAE/PDE, Lean, benchmarks, and
platform evidence remain stop-ship work.

## DONE (with evidence)

1. **Oracle environment verified** (exit 0):
   `/Users/xpitfire/workspace/cortex/.venv/bin/python3 -c "import sympy,torch,scipy,numpy,sys; print(...)"`
   → `3.12.12 1.14.0 2.12.1 1.17.1 2.4.6` (CPython, sympy, torch, scipy, numpy — matches the
   pinned versions the tests must record in headers).
2. **Codebase reconnaissance** (all line refs verified against current tree):
   - `sema-math/src/symbolic.rs`: `Sym` enum (L32-41, public variants), core `simplify` (L237),
     `simplify_mul` L998-1043 — **intentionally refuses to combine negative/fractional exponents**
     (L1020-1022 pushes them to `domain_sensitive`); this is why `x/x` does not cancel today.
     `simplify_pow` L597, `scalar_pow` L614 (exact p/q exponents only handled for q=1 and 1/2),
     `exact_sqrt` L1278 (uses inherent `BigInt::sqrt`), `structural_key` L1370 (private — needs
     `pub(crate)`), `exact_integer` L1288 (private), checked exact ops `checked_exact_add/mul/div/pow`
     (pub(crate), L720-928), `MAX_EXACT_SCALAR_BITS = 16_384` (L25), `MAX_POLY_DEGREE = 64` (L26).
     Symbolic `diff` table L441-522: sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh
     exp exp2 expm1 ln log2 log10 log1p sqrt cbrt recip — **no erf/erfc/gamma/lgamma** (typed error).
   - `sema-math/src/eval.rs`: builtin dispatch `eval_builtin` L766-876; CAS arms at L836-859
     (`sym/simplify/expand/diff/factor/subst/solve`); helpers `as_sym` L1055, `sym_var` L1063,
     `symbolic_result` L1023, `checked_binomial` L1176 (exact, ceiling-bounded — item 7 "binomial
     exact" already exists); `scientific_unary` canonical table L883-917.
   - `sema-math/src/value.rs`: `MathValue` (L15-51; has `Sym(Rc<Sym>)`, `Approx{value,residual,converged,method,iterations}`,
     no string variant), `MathError` L70-79 = {NotDifferentiable, ShapeError, UnboundedDomain,
     Diverged, NotImplemented{atlas,symbol}, Undefined, DomainError, ResourceLimit}.
     **Decision: do NOT add MathError variants** (value.rs is EqBigInt's turf; cross-crate match in
     sema-runtime/src/math_bridge.rs L237-243 has a catch-all so it would compile, but it is not
     needed): map lane errors Unsupported→`NotImplemented{atlas:"§5.31 <op>", symbol:<reason>}`,
     Resource→`ResourceLimit`, Domain→`DomainError`.
   - `sema-math/src/solvers.rs`: numeric Integral = adaptive Simpson tol 1e-9, depth 40, ≤16_384 evals
     (L17-19); `kernel_fix` L220 — surface syntax **`Fix(cos, 1.0)`** (builtin name or user equation as
     first arg); returns `Approx` provenance.
   - Equation surface syntax (verified in tests): `∫_{0.0}^{1.0} f dx`, `lim(x -> a) e`, `d/dx (e)`,
     `∇f`, `argmin_{x ∈ Reals(n)} e`. `d/dx |x|` at 0 already returns typed `NotDifferentiable`
     (tests/kernels.rs L310-313).
   - `lib.rs` exports L24-36; `EvalCtx`, `run_equation`, `Sym`, `MathValue`, `MathError` public.
   - Oracle harness template: `tests/equation_exact.rs` L245-419 — pinned interpreter const,
     fail-closed assert when missing, splitmix64 seeded RNG, ONE batched subprocess over stdin/stdout,
     version header line, per-case verdict compare, count assert + println evidence. Copy this shape.
   - Evidence-line style for gates: see `sema-runtime/tests/numeric_release_gate.rs` (W2Gate lane) —
     `W2-EVIDENCE`-style printlns with counts + wall_ms; use `CASCALC-EVIDENCE gate=<name> cases=N wall_ms=T`.
3. **Design finalized** for all 8 items (below), including resolutions to the two review advisories:
   (a) `x/x` cancellation must NOT be done inside core `simplify_mul` — it stays conservative; a new
   opt-in conditional lane wraps it; (b) all new verdicts are typed public Rust enums asserted by
   tests, never strings; (c) SymPy factor gate covers degree 0-8 via `expand(factor(p))` roundtrip
   coefficient parity (engine `Sym::factor` returns input for non-quadratics — still exercises all 10k).

## REMAINING AFTER VERIFIED VOLUME GATES

- D104 and the three volume gates are verified on native arm64, but have no
  calibrated scientific-kernel benchmark or multi-platform evidence.
- The remaining historical designs below are unimplemented unless a later
  continuation explicitly updates this report.

## NEXT-ACTIONS (exact, ordered; for successor)

Env for every cargo command (run in `sema/`):
```
RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc CARGO_TARGET_DIR=/tmp/sema-target-cascalc /opt/homebrew/bin/cargo <cmd>
```
Oracle: `/Users/xpitfire/workspace/cortex/.venv/bin/python3` (fail closed if absent; record
`3.12.12 / sympy 1.14.0 / torch 2.12.1 / scipy 1.17.1 / numpy 2.4.6` in test headers).
IRC first: tell `SciDomains` + `TensorLinalg` you are appending `mod calculus;` + a `pub use` block
to `sema-math/src/lib.rs` (they also add modules there). No other shared files are touched.

### Step 1 — symbolic.rs micro-extensions (my lane's file)
- Add `fn exact_nth_root(value: &BigRational, degree: u32) -> Option<BigRational>`: degree 0→None,
  1→clone; negative value: odd degree only, recurse on -value; else `numer().nth_root(d)` /
  `denom().nth_root(d)` + verify by powering back (bounded: root>1 ⇒ d ≤ 16_384). Mirror `exact_sqrt` L1278.
- Generalize `scalar_pow` exact/exact branch (L614-632): for exponent p/q (q>1):
  `exact_nth_root(base, q)` then `checked_exact_pow(&root, p)`; subsumes the existing 1/2 case.
  (Needed so Taylor coefficients like `1^(-1/2)` collapse; only ADDS exact evaluations, existing
  formal-power tests keep passing — verify `cargo test -q -p sema-math` after this step alone.)
- Make `structural_key` and `exact_integer` `pub(crate)`.

### Step 2 — new `src/calculus.rs` (one module, sectioned), wire `lib.rs`
`lib.rs`: `mod calculus;` + `pub use calculus::{CalcError, CondSym, Condition, LimitPoint,
LimitVerdict, OdeSolution, LeanVerdict, conditional_simplify, integrate, integrate_definite,
taylor_series, limit_rational, is_prime, factorint, mod_pow, crt, interpolate_poly, eval_poly,
CubicSpline, cubic_spline_not_a_knot, ode_rk45, lean_probe, lean_probe_with};`

Public typed surface (tests assert these SHAPES, never message strings):
```rust
pub enum CalcError { Unsupported { op: &'static str, reason: String },
                     Resource { msg: String }, Domain { msg: String } }  // + Display
pub enum Condition { NonZero(Sym), NonNegative(Sym), Positive(Sym) }    // render() + check(&BTreeMap<String,f64>) -> Option<bool>
pub struct CondSym { pub expr: Sym, pub conditions: Vec<Condition> }    // render() = "expr given x != 0, ..."
pub enum LimitPoint { Finite(BigRational), PosInf, NegInf }
pub enum LimitVerdict { Finite(BigRational), PosInf, NegInf,
                        DoesNotExist { reason: String }, Unknown { reason: String } }
pub struct OdeSolution { pub y: Vec<f64>, pub steps_accepted: u32, pub steps_rejected: u32,
                         pub max_error_estimate: f64 }
pub enum LeanVerdict { Unavailable { reason: String }, Available { version: String } }
```
Bounds: `MAX_CONDITIONS=32`, cond-walk depth 64 + work budget; Taylor order ≤ 12; ratpoly degree ≤ 64
(reuse MAX_POLY_DEGREE); interpolation ≤ 32 points; spline n ≥ 4 (else Unsupported — scipy special-cases
small n) and ≤ 128 points; rho budget ~2e6 iters → Resource; ODE max_steps caller-supplied.

1. **Conditions lane** `conditional_simplify(&Sym) -> Result<CondSym, CalcError>`: recurse children
   first, then per node: Mul → flatten, group ALL exact-exponent powers by `structural_key(base)`
   (including negative/fractional, unlike core), sum exponents via `checked_exact_add`; record
   conditions ONLY for hidden domain shrink: any exp<0 && combined ≥ 0 → NonZero(base);
   any fractional && combined integer → NonNegative(base); normalize NonZero+NonNegative(same key)
   → Positive. Zero-scalar Mul: `0*f` collapses to 0 only when every non-total factor's definedness
   is expressible (Pow neg→NonZero, ln/log2/log10→Positive(arg), sqrt→NonNegative(arg), recip→NonZero),
   else keep product (core behavior). Fun rules: sqrt(u^2)→abs(u) [uncond]; ln(exp(u))→u [uncond, real
   lane — document]; exp(ln(u))→u [Positive(u)]. Pow rule: sqrt(u)^2→u [NonNegative(u)]. Rebuild with
   core simplify at the end. Conditions dedupe by (tag, structural_key), cap → Resource.
2. **Integration** `integrate(&Sym, var) -> Result<CondSym, CalcError>`: `expand()` first (String err
   → Resource); walk Add terms; decompose each Mul into (exact scalar via checked ops, var-free Sym
   factors, Σ exact-rational exponents of `Var(var)`; track any_negative/any_fractional per term —
   x^2*x^-1 in one term needs NonZero(var) by the same hidden-shrink rule). k=-1 → coef·ln(abs(var))
   + NonZero(var); else coef/(k+1)·var^(k+1) (checked_exact_div). Any var-dependent Fun / var in
   exponent / non-Var pow base → `Unsupported{op:"integrate", reason:...}` (no guessing).
   `integrate_definite(expr, var, lo, hi)`: antiderivative, endpoints must simplify to scalars
   (else Unsupported); if any k<0: endpoints same sign & nonzero else Domain("spans the singularity");
   any fractional k: endpoints ≥ 0 (>0 if also negative) else Domain; result = F(hi)-F(lo) via subst
   (stays exact-formal, e.g. `ln(2)`); conditions emptied (interval verified).
3. **Series** `taylor_series(expr, var, at, order)`: order>12 → Resource; `at` must be scalar; pre-scan
   Funs against the diff table above → else Unsupported; loop k: coeff = subst(d_k, var, at) — then
   **validate**: core `Sym::simplify` SWALLOWS domain errors into formal `Fun(name, Exact)` (L240-244),
   so walk the coefficient and re-run `simplify_exact_fun`/`eval_fun` on Fun(_, scalar) nodes and
   Pow(0, neg) → typed Domain (this catches ln@0, sqrt@0 series). Divide by k! (checked), term =
   coeff·(x-at)^k. Return CondSym (empty conditions).
4. **Limits** `limit_rational(expr, var, at)`: internal ratpoly rep (num,den as Vec<BigRational>,
   c0..cn): Exact/Var/Add/Mul/Pow(int exact) → fold with degree cap 64 + work budget; Approx / other
   var / Fun / non-int pow → `Ok(Unknown{reason})` (NOT Err). den≡0 → Domain. At ±Inf: degree compare
   (deg_n<deg_d→Finite(0); ==→lead ratio; >→sign(lead ratio)·parity(deg diff, direction) → ±Inf).
   Finite a: strip common (x-a)^m by synthetic division (multiplicity via repeated exact division);
   den(a)≠0 → Finite; pole order odd → DoesNotExist, even → ±Inf by sign.
5. **Number theory**: `is_prime(&BigInt)`: <2→false; >u64 → Unsupported; deterministic MR witnesses
   {2,3,5,7,11,13,17,19,23,29,31,37} with u128 mulmod. `factorint(&BigInt) -> Vec<(u64,u32)>`:
   require 1 ≤ n ≤ u64::MAX (0→Domain, negative→Domain, >u64→Unsupported); trial division < 1000 then
   Pollard-Brent rho + MR on cofactors, global iteration budget → Resource on exhaustion.
   `mod_pow(b,e,m)`: m ≤ 0 → Domain; e < 0 → own ext-gcd inverse (gcd≠1 → Domain) then
   `BigInt::modpow` (num-integer is NOT a declared dep — write ext-gcd by hand). `crt(&[(r,m)])`:
   pairwise merge, inconsistent → Domain, lcm bits > 16_384 → Resource; return (r mod L, L), empty → (0,1).
6. **Interpolation**: Newton divided differences over BigRational (≤32 pts, dup x → Domain, checked
   ops → Resource), convert to monomial coeffs; `eval_poly` Horner. `cubic_spline_not_a_knot(xs,ys)`:
   strictly increasing xs → else Domain; second-derivative unknowns M_i: interior rows
   h_{i-1}M_{i-1}+2(h_{i-1}+h_i)M_i+h_iM_{i+1}=6(Δ_i-Δ_{i-1}); not-a-knot rows h_1M_0-(h_0+h_1)M_1+h_0M_2=0
   and mirrored at the right end; dense Gaussian solve (n≤128, local 20-line solver — do NOT reach into
   matrix.rs, TensorLinalg lane); coefficients b_i=Δ_i-h_i(2M_i+M_{i+1})/6, c_i=M_i/2, d_i=(M_{i+1}-M_i)/(6h_i);
   eval via binary search, clamp to end intervals (matches scipy extrapolate=True; test inside hull anyway).
7. **ODE** `ode(f, t0, y0, t1, rtol, atol, max_steps, params, method)`: method `"rk45"` selects the Dormand-Prince 5(4) tableau; err norm =
   RMS(e_i/(atol+rtol·max(|y_i|,|y_new_i|))); accept ≤ 1; step factor 0.9·err^(-1/5) clamped [0.2, 5];
   non-finite f output → Domain. **Classification (keep these two verdicts distinct):**
   - `Unsupported{op:"ode", reason:"method=rk45; stiff: …"}` ONLY on a justified stiffness criterion:
     (i) error control forces h to the step floor (h ≤ 4·h_floor with err > 1 for ≥ 25 consecutive
     attempts, h_floor = 16·eps·max(|t|, |span|)), or (ii) after a 200-accepted-step warm-up the
     projected remaining cost `(t1 - t)/h` exceeds 10× the remaining step budget while steps stay
     error-limited (stability-bound proxy). Reason string must carry t reached, current h, and which
     criterion fired.
   - `Resource{msg: …}` for plain max_steps exhaustion WITHOUT the stiffness criterion (long horizon /
     very tight tolerance): honest budget verdict with t reached, steps accepted/rejected, max err.
   Solution carries steps accepted/rejected + max error estimate (the "residual/step evidence").
   Calibrate stiff gate cases against the detector: Robertson [0,100] and vdP μ=1000 [0,3000] trip the
   projection criterion early; λ=-1e6 decay needs a horizon ≥ ~[0,10] with max_steps=100k to project
   ≥ 10× — verify each stiff case actually yields Unsupported (not Resource) before wiring the assert.
8. **Lean**: `lean_probe_with(binary)` → `Command::new(binary).arg("--version")`: spawn NotFound →
   `Unavailable{reason:"lean-not-installed"}` (EXACT string); other failure → Unavailable with detail;
   success → Available{version}. `lean_probe()` = with("lean"). Returns no proof by construction.

### Step 3 — eval.rs builtin arms (append in a clearly-marked lane section inside `eval_builtin`, before the NotImplemented arms)
Mapper `fn calc_err(CalcError) -> MathError` per the DONE-section decision. New arms (equation language
is runtime+VM behavior automatically via math_bridge; native_registry is for prelude natives only —
no registry rows for equation builtins, confirmed by existing sym/diff/solve arms having none):
- `"cancel"(e)` → Tuple(Sym(expr'), List(marker Syms `Fun("nonzero"/"nonneg"/"positive", inner)`)) —
  conditions must surface, never be dropped.
- `"integrate"(e, x)` and `"integrate"(e, x, lo, hi)` → same Tuple shape (definite: empty list).
- `"series"(e, x, at, order)` → Sym.
- `"is_prime"(n)` → Bool; `"factorint"(n)` → List<Tuple(Int p, Int e)>; `"modpow"(b,e,m)` → exact;
  `"crt"(rs, ms)` → Tuple(exact, exact); `"interp"(xs, ys, x)` exact Lists → exact;
  `"spline_at"(xs, ys, x)` → Num. Exact args extracted per `exact_i64_arg`/`as_sym` neighbors.
- NO `limit` builtin (MathValue cannot carry ±inf honestly; Rust API only — documented).

### Step 4 — three test targets (fail-closed on missing pinned python; batched single subprocess each;
splitmix64 seeded; print `CASCALC-EVIDENCE gate=… cases=… wall_ms=…`)
- `tests/cas_oracle.rs`: (a) SymPy gate — 10_000 seeded polys, coeff pools ZZ/QQ, deg 0-8, ops rotated
  expand:(p·q deg≤2) / diff / subst(x:=q deg≤2) / factor-roundtrip; protocol: one line per case
  `op|c0,c1,…|d0,d1,…` with Fraction strings, python answers canonical c0..cn CSV via
  `sympy.Poly(...).all_coeffs()[::-1]`; engine side builds Sym from coeffs, uses
  expand/diff/subst/factor + `exact_poly_coeffs`; assert coefficient-string equality; ALSO in-engine
  `expand(factor(p)) == p` for all cases. (b) conditions tests: x/x→"1"+[NonZero(x)] (assert enum),
  sqrt(x^2)→abs(x)+[], sqrt(x)^2→x+[NonNegative], exp(ln(x))→x+[Positive], ln(exp(x))→x+[] (real-lane,
  documented), condition render + check(env). (c) integrate unit+typed cases: power rule, x^-1→ln|x|
  [NonZero], sin(x) → assert `CalcError::Unsupported` shape, definite exact `∫_1^2 x^-1 = ln(2)` formal,
  span-singularity → Domain. (d) series: sin/exp/ln@1/atan to order ≤ 12, coefficients vs sympy
  `series` in the same batch (send as op rows); ln@0 → typed Domain. (e) limits: deg-compare cases vs
  sympy `limit` (batch), pole odd → DoesNotExist, sin(x)/x → Unknown (out of fragment — assert enum).
  (f) number theory ≥ 200 cases vs sympy isprime/factorint/pow/crt + `math.comb` for existing `C`;
  assert factorint Resource on a hard 63-bit semiprime ONLY if budget genuinely exhausts (pick
  9223372036854775783·… beyond budget — else drop this case). (g) Newton/Lagrange ≤ 32 exact points vs
  `sympy.interpolating_poly` exact parity + P(x_i)==y_i identity. (h) lean probe:
  `lean_probe_with("lean-definitely-absent-xyz")` == Unavailable{"lean-not-installed"} exact; `lean_probe()`
  asserts enum shape only.
- `tests/ad_oracle.rs`: expression IR (depth ≤ 3, seeded) rendered three ways: equation source
  (`d/dx (…)`), Sym tree, python/torch source. 500 accepted cases value+d1: engine value via
  `EvalCtx` eval, d1 via `d/dx` (forward AD); torch float64 `autograd.grad`; rejection-resample on
  domain errors/nonfinite (deterministic, bounded attempts, count reported); rel tol 1e-9 (document
  per-op relaxations only if a family genuinely needs it). 100-case subset d2 via `Sym::diff` twice +
  `.eval` vs torch gradgrad (exclude erf/erfc/gamma/lgamma — not in symbolic diff table; documented).
  Nondifferentiable: `d/dx |x|` at 0, `d/dx sign(x)` at 0 → assert `MathError::NotDifferentiable`;
  gamma/lgamma on any differentiated path → typed error asserted (scientific_derivative has no digamma).
- `tests/numerics_oracle.rs`: (a) 250 integration cases (smooth poly/trig/exp; oscillatory sin(kx),
  k≤40; near-singular bounded sqrt/|x-c|^0.3 …) via `∫_{a}^{b} … dx` source; scipy `quad` reference
  in one batch; assert: converged==true ⇒ |Δ| ≤ max(1e-6·|ref|, 1e-8) AND residual ≤ 1e-9-ish claim
  honored; converged==false accepted as honest (count + report both classes; near-singular family is
  EXPECTED to include converged=false — solver_truthfulness.rs L54-62 precedent). (b) fixed-point:
  ~30 contractive `Fix(cos, 1.0)`-style + user-equation maps vs scipy fixed_point; ~10 divergent maps
  → assert converged=false or `Diverged` (classification counts). (c) ODE gate: ≥50 non-stiff systems
  (linear decay/oscillators, logistic, pendulum, Lotka-Volterra, van der Pol μ≤2, orbit) engine
  rtol 1e-9/atol 1e-12 vs `solve_ivp(..., method="RK45", rtol=1e-9, atol=1e-12)` batch; assert rel ≤ 1e-6
  componentwise (guard tiny components with atol 1e-9); stiff: Robertson & λ=-1e6 decay on [0,10] &
  vdP μ=1000 → assert `CalcError::Unsupported` enum (stiffness criterion, see Step 2.7); PLUS one
  non-stiff budget case (e.g. orbit over a long horizon with small max_steps and tight rtol) → assert
  `CalcError::Resource` shape, proving the two verdicts stay distinct. (d) spline: ≥50 datasets
  (n 4..24, random smooth ys), ≥5 eval
  points each vs `scipy.interpolate.CubicSpline` (not-a-knot default), tol 1e-8·scale.
- Unit tests inside calculus.rs: typed shapes (Unsupported/Resource/Domain/DoesNotExist/Unknown/
  Unavailable), condition normalization (NonZero+NonNegative→Positive), CRT inconsistency, MR edge
  (u64::MAX prime 18446744073709551557), rk45 evidence fields.

### Step 5 — verification + wrap
```
cd sema && RUSTC=… RUSTDOC=… CARGO_TARGET_DIR=/tmp/sema-target-cascalc /opt/homebrew/bin/cargo build -q          # 0 warnings required
… cargo test -q -p sema-math                                                                                      # full crate green
… cargo test -q -p sema-math --test cas_oracle -- --nocapture   # capture CASCALC-EVIDENCE lines
… cargo test -q -p sema-math --test ad_oracle -- --nocapture
… cargo test -q -p sema-math --test numerics_oracle -- --nocapture
```
Explicit exit codes; record per-gate case counts + wall times into this report (replace this section
with per-gate tables + honest fragment limits). No commits. Acceptance = the three targets green with
all gates executed, full `cargo test -q -p sema-math` green, `cargo build -q` warning-free.

### Honest fragment limits to state in the final report
- Conditions: recorded for cancelled base expressions only; argument domains of formal functions are
  not transitively tracked. Real lane: ln(exp(x))=x unconditional; exp(ln(x)) carries x>0.
- Integration: QQ polynomials + rational powers of the integration variable only; everything else
  typed Unsupported. Definite integrals refuse singular/undefined intervals (no principal values).
- Limits: rational functions only; anything else typed Unknown. Series: diff-table functions, order ≤ 12.
- is_prime/factorint: u64 fragment, deterministic; beyond → Unsupported/Resource.
- ODE: explicit non-stiff RK45 only; justified stiffness detection → typed Unsupported; plain step-budget
  exhaustion → typed Resource with step evidence (never conflated). Lean: probe only, no proofs.
