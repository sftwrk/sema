# SciDomains — Wave 2 handoff (public scientific domains)

Lane: complex / quaternion / interval / decimal / modint as PUBLIC Sema domains.
Status after continuation: **all five scoped public scalar-domain slices landed
and are integration-gate verified; broader tensor/symbolic/performance work remains.**

## CONTINUATION DONE (2026-07-11)

- Public finite `complex` value, constructor, mixed-real checked arithmetic,
  unary negation, attributes, magnitude, and checked math dispatch.
- Structural annotations, deterministic tagged JSON/session round trips,
  native registry checker/docs/LSP metadata, and explicit Python/JavaScript and
  unaware-protocol rejection.
- Evidence: 320 seeded Python 3.12.12 `cmath` cases at `1e-13` relative/absolute
  scale tolerance, exact tree/VM bit parity,
  signed-zero branch cuts, typed failures, focused registry/interop tests, full
  `sema-runtime`, full `sema-math`, full workspace tests, real-model build,
  tree-sitter example parse, grammar drift, 21/21 release-binary
  check/strict-run/silver-assure, and the scientific ledger validator green.
- Honest gaps: no complex tensors, powers, string construction,
  inverse/hyperbolic/special functions, symbolic complex algebra/AD,
  performance, or multi-platform evidence.
- Public finite closed `interval` value with point/two-bound construction,
  mixed-real outward-rounded `+ - * /`, exact-i32 powers, negation, `abs`,
  scalar/subinterval membership, `.lo/.hi/.mid/.width`, and certified
  `math.sqrt/exp/log/ln`.
- Interval structural annotations, strict tagged JSON/session transport,
  registry checker/docs/LSP metadata, and existing explicit domain-boundary
  rejection are green. The focused gate encloses 1,216 seeded Python 3.12.12
  results and requires bit-identical tree/VM endpoints; 8/8 combined public
  domain tests and 7/7 registry tests pass.
- Honest interval gaps: finite connected closed scalar intervals only; no
  empty/unbounded/disconnected/ball forms, trig, tensor/symbolic dispatch,
  benchmark, or multi-platform evidence.
- Public finite `quaternion` now covers zero-to-four-component construction,
  same-domain Hamilton `+ - * /`, negation, norm/conjugate/inverse/normalization,
  vector rotation, shortest slerp, annotations, strict tagged JSON, boundary
  rejection, and registry metadata. The gate matches 320 seeded SymPy 1.14.0
  algebra/rotation cases with exact tree/VM bits; scalar multiplication, powers,
  axis-angle construction, tensor/symbolic/AD, benchmark, and platform rows stay
  explicit gaps.
- Public exact bounded `modint` now covers canonical reduction through modulus
  `2^63`, same-modulus arithmetic/division, signed powers, inverse/negation,
  annotations, strict canonical JSON, boundary rejection, and registry metadata.
  The gate matches 320 seeded Python exact cases in both engines. General finite
  fields/polynomial rings/CRT, tensor/symbolic dispatch, benchmarks, and
  platforms remain open.
- Public exact-input `decimal` now carries precision `1..=4933` plus half-even
  or half-up rounding, with strict same-context arithmetic/division, bounded
  integer powers, negation/abs, annotations, canonical JSON, boundary rejection,
  and registry metadata. The gate matches 240 seeded Python `decimal` cases
  exactly across precisions 7/28/50 and both modes. Trailing-zero significance,
  traps/status, ordering/conversions, sqrt/functions, tensors/symbolics,
  benchmarks, and platforms remain explicit gaps.

## HISTORICAL RECON (completed; retained for provenance)

- No source edits (deliberate: wrap-up directive arrived at end of recon, before first edit).
- Coordination: agreed with `TensorLinalg` (IRC, delivered) that they edit `value.rs` `TensorVal` block + its display fn; this lane's plan adds a single new `Value::Domain(Rc<DomainVal>)` variant + arms, no TensorVal overlap. Re-read `value.rs` fresh before editing — their change may land first.
- Complete recon of every integration point, with anchors (line numbers valid as of this session):

### Kernels (sema-math) — already complete, extend only if needed
- `sema/crates/sema-math/src/approx_domains.rs`
  - `Complex64` (L52): `new/from_real/real/imag/checked_add/sub/mul/checked_div(ZeroDenominator)/conjugate/abs/arg(atan2 signed-zero)/from_polar/to_polar/sqrt(C99 branch)/exp/log(ZeroMagnitude on 0)/sin/cos/tan`. All finite-checked; errors = `ApproxDomainError{NonFiniteInput,NonFiniteOutput,ZeroDenominator,ZeroMagnitude,InvalidRadius,InterpolationOutOfRange}`.
  - `Quaternion64` (L265): `new/w/x/y/z/hamilton_product/conjugate/norm/normalized/inverse/from_axis_angle/rotate_vector/slerp_shortest(t∈[0,1])`.
- `sema/crates/sema-math/src/interval.rs`
  - `Interval64` (L112): `new/point/hull/intersection/lower/upper/width/midpoint/contains/contains_interval/is_subset_of/checked_add/sub/mul/div(ZeroInDenominator)/reciprocal/square/powi/abs/checked_sqrt/checked_exp/checked_log`. Endpoint ops exact-rational then outward-rounded (`enclose_rational_bounds`); transcendentals use rational remainder bounds (certified, no libm faith). Errors = `IntervalError{NonFiniteInput,InvalidBounds,ZeroInDenominator,Domain,Overflow,EnclosureFailure}`.
  - NOTHING is missing from the kernels for contract items 1–3. No kernel edits required except optional interval `checked_neg` (can be done as `Interval64::new(-hi,-lo)` at the runtime layer).

### Runtime integration points
- `sema-runtime/src/value.rs`: `Value` enum L20-79. Add ONE variant `Domain(Rc<DomainVal>)` (keeps Value at 16 bytes; Quaternion inline would bloat to 40).
  - Arms needed: `type_name` (L702), `truthy` (L737, has `_ => true` fallback — add explicit arms only if nonzero-semantics wanted), `eq_val` (L843, `_ => false` fallback — add `(Domain,Domain)` + mixed complex↔real / decimal↔numeric arms), Renderer `value` (~L1070 area, exhaustive — compiler will flag), Renderer `flat_value` (~L1268), `reject_rational_boundary` (L1378 — ADD Domain rejection here; it guards HTTP/MCP/tool-protocol boundaries at native_ops.rs L744/L814, skills.rs L290/354/463, tools.rs L125/284).
  - `numeric_cmp`/`is_numeric_scalar`/`as_f64`: do NOT touch — domains are not ordered scalars; `<` then yields the existing "cannot compare" TypeError (interp.rs L762), which is the intended Python-parity behavior for complex.
- `sema-runtime/src/interp.rs`: `binary_values` L697. Insert early dispatch (after the Tensor block L708-712 and BEFORE the `match op` at L713 — Eq must be intercepted for Domain before L726 `eq_val`? No: eq_val handles Domain fine; intercept only arithmetic): recommended pattern = after L784 (struct operators), add `if either side is Domain → domains::binary(op, &l, &r)` returning `Option<Result<Value, DomainOpError>>`, mapping errors via `err_at` kinds (below). `In` op: add interval-containment arm inside the `In|NotIn` r-match (L729-738): `Value::Domain(d) if d is Interval => contains(l.as_f64())`.
  - Mixed coercion (advisory-confirmed): complex⊕real coerces finite Int/BigInt/Rational/Float via `Complex64::from_real(as_f64)`; non-finite/overflow → DomainError. Same for quaternion⊗scalar? NOT in contract — reject with TypeError (honest). Decimal⊕decimal requires equal contexts (typed DomainError "decimal context mismatch"); decimal⊕int/rational allowed? NO — keep strict same-domain (+ document); modint⊕modint same modulus else typed error; modint**int allowed (Pow arm, negative exp → inverse via egcd, gcd≠1 → typed DomainError).
- `sema-runtime/src/calls.rs`: `eval_attr` L1674, has `other =>` AttributeError fallback L1872 — append ONE `Value::Domain(d)` arm before it. Attribute surface (paren-free, per advisory): complex `.re .im .conj .abs .arg`; quaternion `.w .x .y .z .conj .norm .inverse .normalized`; interval `.lo .hi .mid .width`; decimal `.precision .rounding`; modint `.value .modulus .inverse`.
- `sema-runtime/src/prelude.rs`:
  - BUILTINS list L66-170: append `"complex","quaternion","interval","decimal","modint","rotate","slerp"` (required for `is_prelude_name` → registry Builtin-row test native_registry.rs `every_builtin_row_names_a_registered_prelude_builtin`).
  - `call_builtin` match (L207…): add constructor arms + `rotate(q,[x,y,z])`, `slerp(a,b,t)`. `decimal` accepts kwargs `precision`(default 28, cap ≤4933)/`rounding`("half_even"|"half_up" only, typed ValueError otherwise); all others `kwargs.is_empty()` enforced.
  - `abs` builtin (L226): optional Domain arm (complex→Float magnitude, quaternion→norm, interval→checked_abs, decimal→context-rounded abs).
  - math dispatch `("math", func)` L1141: inside the `math_fn(func)` branch, BEFORE `v.is_numeric_scalar()` (L1191), add: Complex → {sqrt,exp,log/ln,sin,cos,tan} via kernel, other unary names → DomainError "not defined for complex"; Interval → {sqrt,exp,log/ln} certified kernels, others → DomainError. Do NOT add new math NAMES (registry direction-2 test enumerates UNARY_MATH_KERNELS etc. — dispatching existing names on new operand types is invisible to it and safe).
- `sema-runtime/src/bytecode.rs`: nothing to do — `fast_bin` (L805) misses Domain → defers to `binary_values` (L656); attr/calls route through the same interp paths. VM parity is free.
- `sema-runtime/src/native_registry.rs`: append-only lane section `// ---- SciDomains: public scientific domain constructors ----` at end of `NATIVE_SIGNATURES` (before L902 `];`). Rows ONLY for shipped-and-dispatching names (Availability has no "planned" state; each `example` is EXECUTED by tests/native_registry.rs): `complex(1.5, -2.0)`, `quaternion(1.0, 0.0, 0.0, 0.0)`, `interval(1.0, 2.0)`, `decimal("1.23")`, `modint(3, 7)`, `rotate(quaternion(1.0,0.0,0.0,0.0), [1.0,2.0,3.0])`, `slerp(quaternion(1.0,0.0,0.0,0.0), quaternion(0.0,0.0,1.0,0.0), 0.5)`. family="domain", ShapeBehavior::Constructor, KeywordPolicy::Only(&["precision","rounding"]) for decimal else Rejected. `ReturnKind`: add ONE payload variant `Domain(&'static str)` whose `display()` returns the payload — sole consumers are `display()` (registry L154, doc.rs L468); typecheck.rs never matches ReturnKind (verified by grep).
- `sema-runtime/src/json.rs`: envelope pattern at L937 (int) / L945 (rational); decoder dispatch `decode_object` L508-518 — add `(SEMA_CODEC_VERSION, "complex"|"quaternion"|"interval"|"decimal"|"modint")` arms + encoder arms for `Value::Domain`. Payload shapes (design-final):
  - complex `{"re":<f64>,"im":<f64>}`, quaternion `{"w":..,"x":..,"y":..,"z":..}`, interval `{"lo":..,"hi":..}` — finite by construction, plain JSON numbers (Rust shortest-roundtrip Display; "-0" round-trips).
  - decimal `{"value":"<canonical decimal string>","precision":N,"rounding":"half_even"}` (invariant: denominator is always 2^a·5^b ⇒ exact decimal string exists).
  - modint `{"value":"<dec-string>","modulus":"<dec-string>"}` — STRINGS because modulus may be 2^63 > i64 JSON int range. Decode validates 2 ≤ m ≤ 2^63, 0 ≤ v < m.
- Bridges (item 6 decision = EXPLICIT TYPED REJECTION, not record form): `pybridge.rs` `marshal` L384 — pre-check walk rejecting Domain before `try_to_json_with` (worker would otherwise raise "unknown Sema JSON codec type" from Python — loud but wrong side); jsbridge equivalent (find its marshal — not yet located, grep `try_to_json` in jsbridge.rs). HTTP/MCP/tools covered by extending `reject_rational_boundary`.

### Design decisions (final, follow unless contradicted by compile reality)
- `domains.rs` (new, `sema-runtime/src`): `pub enum DomainVal { Complex(Complex64), Quaternion(Quaternion64), Interval(Interval64), Decimal(DecimalVal), ModInt(ModIntVal) }` + pure op functions returning `Result<Value, DomainOpError { kind: &'static str, message: String }>`. Register `mod domains;` in lib.rs.
- Error-kind mapping: ApproxDomainError::{NonFiniteInput,NonFiniteOutput,ZeroMagnitude,InvalidRadius,InterpolationOutOfRange}→"DomainError", ZeroDenominator→"DivisionByZero"; IntervalError::{NonFiniteInput,Domain}→"DomainError", InvalidBounds→"ValueError", ZeroInDenominator→"DivisionByZero", {Overflow,EnclosureFailure}→"OverflowError".
- `DecimalVal { value: BigRational, precision: u32, rounding: HalfEven|HalfUp }`. Constructor stores EXACT parsed value (Python parity: literals unrounded; ops round). Op = exact rational op then round-to-precision significant digits: k with 10^(k-1)≤|v|<10^k via digit-count estimate + ≤2-step correction; quantum 10^(k-prec); half-even/half-up on exact fraction. Bounds: precision ≤ 4933, adjusted exponent |e| ≤ 10_000 (typed OverflowError) — bounded execution, documented deviation from Python Emax=999999. Float input to `decimal()` REJECTED (use str/int). Equality = numeric (context ignored), ordering NOT implemented (honest gap). Display: canonical normalized (trailing-zero significance NOT tracked — documented deviation; oracle must compare numerically, e.g. via Fraction, not strings).
- `ModIntVal { value: u64, modulus: u64 }`, 2 ≤ m ≤ 2^63 (u128 mulmod), constructor reduces any exact int via rem_euclid; inverse via i128 egcd, gcd≠1 → DomainError; `**` int exponent, negative → inverse first.
- Dict keys: Domain values stay non-hashable (existing typed key error path) — do not extend DictKey.
- Unary neg: NOT YET LOCATED in interp.rs (grep `UnOp::Neg|fn unary` matched nothing — spelling differs; find via `grep "Neg" interp.rs`). Add Domain arms: -complex/-quaternion componentwise, -interval=[-hi,-lo], -decimal=neg+round, -modint=(m-v)%m.

### Test harness (design-final)
- New `sema-runtime/tests/scientific_domains.rs` modeled on tests/scientific_stdlib.rs L10-21 project-writer, but `run_both(body)`: `run_project_vm(&dir,false)` vs `(&dir,true)` (see tests/vm_parity.rs L13-14), assert display equality → VM parity for EVERY case for free.
- Python oracle: discovery helper `SEMA_PYTHON` env → repo `.venv/bin/python3` (walk up from CARGO_MANIFEST_DIR) → `python3` (do NOT hardcode /Users path); record `sys.version`, sympy 1.14.0 in test header comment. One batch subprocess per domain; seeded case generation via a ~5-line xorshift64* PRNG written INSIDE the test file (sema-runtime has NO `rand` dev-dep — do not add one); Python prints repr() floats (shortest-roundtrip → exact f64 parse) or Fraction strings for decimal.
- Case contracts: complex ≥200 (branch-cut sides ±0.0 im on negative real axis: assert sign bits exactly; near-overflow exp; tolerance 1e-13 rel elsewhere); quaternion ≥100 vs sympy.algebras.Quaternion incl. rotation-matrix parity (rotate basis vectors); interval 1000 seeded point-containment samples per op (+,-,*,/ with f64 point ops — containment provable; sqrt/exp/log assert kernel point-enclosure ⊆ F(X) isotonicity, libm-point containment secondary); decimal ≥200 across prec∈{7,28,50}×{half_even,half_up}, compare via Fraction; modint ≥200 vs pow(v,-1,m)/(a*b)%m.

## IN-TREE-BUT-UNVERIFIED

- No scoped scalar constructor remains unimplemented; post-D98 broad gates and
  every documented domain-specific gap remain unverified.
- Post-D98 workspace tests, all-target checks, real-model build, grammar drift,
  Tree-sitter 71/71 current example sources plus 5/5 corpus fixtures, and the
  21/21 release-binary check/strict-run/Silver-assure gate pass on native arm64.
  Performance and multi-platform evidence are still not recorded.

## NEXT-ACTIONS (ordered, for successor)
Env for every cargo command: `RUSTC=/opt/homebrew/bin/rustc RUSTDOC=/opt/homebrew/bin/rustdoc CARGO_TARGET_DIR=/tmp/sema-target-scidomains /opt/homebrew/bin/cargo ...` (cwd sema/).
1. Extend the operation ledger so per-domain arithmetic evidence is represented
   without promoting unsupported domains, then add tensor/symbolic dispatch and
   dedicated performance/platform rows.
