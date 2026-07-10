# Sema Scientific Computing and Symbolic Mathematics Contract

Status: **active design and implementation contract; not release evidence**
Last reconciled: 2026-07-10
Parent gate: [PRODUCTION-READINESS.md](./PRODUCTION-READINESS.md), W3/W4

This contract prevents “math support” from collapsing into a list of scalar
wrappers. Sema's scientific pillar must combine compact mathematical notation,
explicit numeric domains, symbolic manipulation, checked approximation,
shape-aware native execution, and replayable formal evidence. An adapter may
reuse a mature engine; Sema must still type, bound, record, and validate the
crossing. Unsupported work returns a typed verdict and is never synthesized.

## 1. Evidence classes

Every public operation declares exactly one result class:

| Class | Required representation |
|---|---|
| Exact | Canonical value in a declared domain; equality is mathematical equality in that domain |
| Symbolic | Canonical expression plus assumptions and optional replayable rewrite evidence |
| Approximate | `Approx[T]` with value, residual/error estimate, convergence, method, iterations, precision |
| Proved | Certificate/proof term accepted by a named checker and versioned trust policy |
| Disproved | Checked counterexample in the claim's declared domain |
| Statistical | Estimate plus sampling design, uncertainty, seed/provenance, and stopping rule |
| Unknown/unsupported | Typed status with domain, operation, reason, and exhausted bound; never a guessed value |

Conversion between classes is explicit. In particular, a float is not a proof,
a converged local optimizer is not a global optimum, and an external CAS answer
is not trusted until its applicable result contract or certificate is checked.

## 2. Numeric and algebraic domains

The status column is deliberately release-blocking. `Partial` means useful code
exists but the domain is not yet complete enough to claim compatibility.

| Domain | Required semantics | Current status |
|---|---|---|
| Checked machine integers | Signed/unsigned widths, overflow, shifts, Python-compatible `//` and `%` | Partial: core `i64` arithmetic is checked; the full width/conversion matrix is open |
| Arbitrary integers `BigInt` / `ZZ` | Unbounded exact arithmetic, gcd/lcm, powers, serialization, FFI | Public bounded-arbitrary-precision runtime slice: 16,384-bit governed domain, exact core arithmetic/comparison/hash, tagged JSON and Python/JS bridges; equation literals, wider scientific kernels, typed keys, and release-scale oracle/performance rows remain open |
| Rational `QQ` | Canonical coprime numerator/positive denominator, exact arithmetic/order/powers | In progress; not yet a public language domain |
| Decimal | Explicit context, precision, rounding, traps, exact decimal parsing | Missing |
| Algebraic numbers | Exact roots/minimal polynomials and certified comparisons | Missing |
| Binary real | `f16`/`bf16`/`f32`/`f64`, signed zero, subnormal, NaN/inf policy, reproducibility | Partial |
| Arbitrary-precision real | Precision-controlled evaluation and certified error bounds | Missing |
| Complex | Real/imaginary constructors, branch cuts, polar form, elementary/special functions | Internal foundation: checked finite `Complex64` arithmetic plus principal sqrt/exp/log/sin/cos/tan with signed-zero branch tests; no public Sema value/tensor/symbolic domain yet |
| Interval/ball | Directed rounding and containment-preserving arithmetic/functions | Internal foundation: finite closed `Interval64` arithmetic uses exact-rational endpoint proofs; sqrt/exp/log return certified enclosures or typed failures. Empty/unbounded/disconnected/ball intervals, trig, public values, tensor/symbolic dispatch, and performance evidence remain missing |
| Dual/hyper-dual | Forward AD values with domain and nondifferentiability rules | Partial: internal forward duals exist |
| Quaternion | Hamilton algebra, conjugate/norm/inverse, rotations, interpolation, tensor dispatch | Internal foundation: checked finite `Quaternion64` Hamilton/rotation/slerp kernels; no public Sema value/tensor/symbolic domain yet |
| Modular/finite fields | Exact modular arithmetic, inverses, polynomial domains | Missing |
| Symbolic expression | Typed AST, assumptions, canonical domains, safe rewrites | Partial: bounded CAS exists; domain-aware completion is open |
| Dense tensor/matrix | Shape, dtype, device, elementwise/reduction/linalg semantics | Partial: dense CPU `f64` tensor and equation matrices exist |
| Sparse/structured tensor | Sparse formats, structure preservation, sparse solvers | Missing |
| Units/dimensions | Quantity types, conversion, dimensional checking | Missing |

## 3. Scientific operation inventory

The generated conformance matrix derived from this inventory must add one row
per public spelling with: syntax/Unicode alias, input domains, shape rule,
evidence class, error/nonfinite behavior, runtime and VM implementation, oracle,
static signature/docs/LSP metadata, tolerance or exact comparator, benchmark,
and implementation status. Runtime-only member discovery is not complete stdlib
support.

The fail-closed source is `impl/scientific-conformance.json`; run
`python3 scripts/validate_scientific_conformance.py` to validate and expand it.
The 2026-07-10 baseline has 30 required families, 461 canonical operations, and
614 per-spelling rows across all 15 required domains: 98 rows are partial, 516
are planned, and none is implemented/shipping. It explicitly includes domain
construction/conversion/predicates/interchange, core tensor semantics, number
theory, distributions, units, sets/logic, and interpolation/approximation.
`Partial` runtime/VM/test cells require evidence bound to that canonical
operation; future aliases may remain planned beside an exercised spelling.
Shipping requires exclusive operation-bound evidence for every implementation,
oracle, comparator, benchmark, and platform cell, so one broad anchor cannot
promote unrelated operations. These counts describe the target and its known
gaps, not broad-CAS completion.

| Family | Minimum required surface | Current status / primary oracle |
|---|---|---|
| Constants | `e`, `pi`, `tau`, infinities, NaN; precision/domain variants | Partial / Python `math`, MPFR-class oracle later |
| Arithmetic | powers, roots, quotient/remainder variants, abs/sign, rounding, gcd/lcm, combinatorics | Partial / Python `math`, `fractions`, `decimal` |
| Elementary functions | exp/log variants; circular, inverse, hyperbolic; stable near-zero variants | Partial: ordinary unary/binary plus equation unary scalar/vector/matrix slices / Python `math`; wider NumPy/PyTorch matrix open |
| Special functions | gamma/beta, erf, Bessel, zeta, orthogonal polynomials, distributions | Partial erf/erfc/gamma/lgamma ordinary+equation slice / Python `math`; wider SciPy/mpmath-class oracle open |
| Complex/quaternion functions | branch-aware elementary functions; quaternion rotation algebra | Internal f64 kernels only / Python `cmath` and SymPy quaternion goldens; public dispatch and wider functions remain missing |
| Symbolic algebra | normalize, simplify, expand, collect, factor, cancel, substitute, assumptions | Partial / SymPy canonical domains |
| Symbolic calculus | derivatives, definite/indefinite integrals, limits, series, transforms | Partial: bounded exact polynomial + formal scientific-unary differentiation; integration/series/transforms open / SymPy and Wolfram adapter |
| Automatic differentiation | JVP/VJP, grad, Jacobian, Hessian, higher order, nondifferentiable verdicts | Partial forward scientific-unary formulas incl. erf/erfc; gamma/lgamma typed `NotDifferentiable`; JVP/VJP/higher-order matrix open / PyTorch + finite differences |
| Numerical calculus | quadrature, limits, differentiation, root finding with error evidence | Partial bounded kernels / SciPy |
| Linear algebra | dense/sparse solves, decompositions, eigen/SVD, matrix functions, conditioning | Partial dense basics / NumPy/SciPy/LAPACK-class oracle |
| Optimization | LP, QP, convex NLP, local/global NLP, least squares, MIP, multi-objective | Partial local/discrete kernels / SciPy plus dedicated solver adapters |
| Constraint solving | CSP, SAT, SMT, quantified theories, optimization modulo theories | Missing except bounded polynomial checker / SMT-LIB solvers |
| Probability/statistics | distributions, moments, inference, tests, regression, uncertainty | Minimal descriptive functions / Python statistics, SciPy |
| Transforms/signals | FFT, convolution, Laplace/Z transforms, filtering, spectral analysis | Convolution only / NumPy/SciPy |
| Differential equations | ODE, stiff ODE, DAE, PDE, events, sensitivity, residuals | Missing / SciPy and mature external engines |
| Geometry | vectors, rotations, quaternions, manifolds, coordinate transforms | Minimal vector kernels / domain-specific references |
| Discrete mathematics | combinatorics, graph algorithms, recurrences, finite sums/products | Partial / Python and exact reference algorithms |
| Formal mathematics | propositions, quantifiers, proof terms/certificates, trusted checker boundary | First bounded `ZZ` polynomial identity slice / Lean and SMT adapters |

### 3.1 Implemented scientific slices (2026-07-10)

- Ordinary `math` unary/binary/checked-integer runtime coverage is 11/11; its
  exact behavior and remaining static-signature gap are tracked in LANGUAGE
  D87/D89 and the production contract.
- The equation engine now owns one exact-arity canonical unary table spanning
  circular/inverse/hyperbolic functions; exp/log variants; `sqrt`/`cbrt`;
  `abs`/`sign`/`recip`; degree/radian conversions; and
  `erf`/`erfc`/`gamma`/`lgamma`. It maps over scalar, vector, and matrix values,
  preserving shape and reporting the failing flat index when a finite input
  produces a non-finite result. This failure is consistently `DomainError`, not
  the older `ValueError` spelling.
- Symbolic inputs remain formal/exact under the same canonical names. Forward
  AD implements the checked formulas, including `erf`/`erfc`, and matches the
  symbolic surface; `gamma`/`lgamma` return typed `NotDifferentiable` until a
  checked digamma kernel exists.
- ASCII `jacobian(expr)` and `hessian(expr)` now parse directly to the formal
  Jacobian/Hessian diff nodes with exact one-argument arity; extra arguments
  fail loudly.
- Evidence: full `sema-math` 88 tests, `sema-math --test kernels` 27/27,
  `sema-core --test equations` 11/11, and runtime equation integration are
  green. These results do not close the matrix: equation rounding/`fract`,
  complex numbers, bool tensors, reductions, dtype/device policy, broader
  broadcasting, JVP/VJP/higher order, and the external oracle/formal profiles
  remain open.
- Internal approximate-domain evidence adds 8 focused tests for complex
  arithmetic/functions/branch cuts/finite errors and quaternion Hamilton
  algebra/inverse/rotation/slerp. This is kernel groundwork only, not a public
  complex or quaternion conformance claim.
- Internal rigorous-interval evidence adds 9 focused tests for construction,
  set operations, exact outward-rounded arithmetic, division/overflow/domain
  failures, certified square root, and bounded rational-series enclosures for
  exp/log. This is a finite binary64 kernel, not a public interval/ball,
  tensor, symbolic, or performance conformance claim; trigonometry is omitted.

## 4. Shape, dtype, and dispatch law

Every operation must declare behavior for scalar, vector, matrix, and batched
tensor inputs. The rules are semantic, not an implementation accident:

1. Unary elementary functions such as `sin`, `log`, `sqrt`, `erf`, and `sign`
   are elementwise when their domain supports the tensor dtype. Shape is
   preserved. The ordinary strict `math` profile rejects any finite element
   whose result is nonfinite and reports its flat index; other profiles may
   explicitly expose IEEE/PyTorch propagation semantics.
2. Reductions declare axes, axis ordering, `keepdims`, accumulator dtype,
   determinism, and empty-input behavior. A reduction is not pointwise.
3. Binary pointwise functions declare scalar broadcast and any additional
   broadcasting rules. The current native tensor contract permits scalar
   broadcast and otherwise requires exact shape equality; NumPy-style
   broadcasting must be a deliberate, tested language decision.
4. Matrix operations declare rank, square/rectangular requirements, batch
   dimensions, transpose/conjugation behavior, conditioning thresholds, and
   residual checks. Matrix exponential/logarithm are not elementwise exp/log.
5. Boolean predicates require a boolean scalar/tensor representation; encoding
   truth as floating `0/1` is not an acceptable final API.
6. Dtype promotion, precision, device transfer, layout, aliasing, mutability,
   and deterministic-reduction behavior are explicit. Unsupported combinations
   return `DTypeError`, `ShapeError`, or `DeviceError`.
7. Runtime, bytecode VM, constant folding, equation engine, AD, foreign bridge,
   and serialized values must agree on the same dispatch table.
8. The compiler/typechecker consumes generated native-module signatures so
   arity, return/evidence type, domain, and supported shape lanes are visible
   before execution and reusable by documentation and editor completion.

Required fixtures cover scalar, zero-dimensional tensor, vector, rectangular
matrix, batched tensor, empty axes, singleton axes, noncontiguous/future sparse
layouts, signed zero, subnormal, NaN/inf, domain boundary, mismatched shape,
mixed dtype, and unsupported device.

## 5. Syntax and symbolic representation

- Arbitrary nesting and grouping must preserve the documented precedence in
  ordinary expressions and `equation` blocks. Every Unicode spelling has an
  ASCII equivalent and the same AST.
- Parsing a mathematical construct does not imply an implementation. Reserved
  syntax must fail statically or return a typed unsupported result.
- Symbolic expressions retain domains, free variables, assumptions, branch
  conditions, units/shapes where applicable, and source provenance.
- Rewrites are bounded. Expansion/factorization/normalization have node, term,
  degree, coefficient, time, and memory limits and return partial/unknown rather
  than exhausting the process.
- Domain-sensitive identities retain side conditions. `x/x = 1` cannot be
  proved without `x != 0`; square roots, logs, inverse trig, complex branch cuts,
  and matrix inverses follow the same rule.
- Complex differentiation states whether a function is holomorphic or uses
  Wirtinger derivatives; quaternion multiplication preserves operand order and
  tensor elementwise dispatch is available only where explicitly declared.

## 6. Solvers and optimization

One `solve` spelling may dispatch internally, but the returned evidence states
the problem class and method. Required classes include exact polynomial/linear
systems, numerical roots, LP, QP, constrained nonlinear optimization, mixed
integer problems, CSP/SAT/SMT, ODE/DAE/PDE, and fixed points.

Each accepted result includes applicable residuals, feasibility, termination,
iteration/evaluation counts, tolerances, conditioning, and local/global scope.
Infeasible, unbounded, divergent, timeout, numerical failure, and unknown are
distinct. Bounds apply to iterations, search nodes, generated terms, memory,
wall time, subprocess output, and certificate size.

## 7. External engine boundary

Sema should reuse mature engines instead of imitating all of them:

| Adapter | Role | Trust rule |
|---|---|---|
| SymPy | Exact-domain CAS oracle and optional symbolic backend | Candidate expression is normalized/replayed or checked by substitution/domain proof |
| NumPy/SciPy | Numerical kernels and differential oracle | Shape/dtype contract plus residual/error/tolerance checks |
| PyTorch | Tensor and AD oracle/backend | Explicit dtype/device/shape; gradcheck-style evidence; no silent detach/copy |
| SMT-LIB solvers | SAT/SMT/CSP/optimization | Prefer proof/model/unsat-core artifacts; models and certificates are checked |
| Lean 4 | Kernel-checked formal theorem boundary | Import a versioned theorem statement and independently kernel-check the proof term |
| Wolfram | Broad symbolic/numeric candidate backend | Treat output as untrusted unless checked; record engine/version/assumptions/query |

Adapters run behind capability policy, sandboxing, resource limits, version
pinning, deterministic request serialization, bounded responses, and journals.
An unavailable engine returns `Unavailable`, not a fabricated native answer.

Pinned semantic references:

- public `QQ` values normalize to coprime numerator/positive denominator, reject
  a zero denominator, and convert binary floats by their exact integer ratio
  rather than their short decimal spelling, following Python `Fraction`
  (<https://docs.python.org/3/library/fractions.html>);
- immutable numeric dictionary keys share one canonical equality/hash slot, so
  equal `int`, `QQ`, and finite binary-float values address the same entry and
  the first inserted key representation is retained, following Python's
  documented numeric-key rule
  (<https://docs.python.org/3/reference/datamodel.html#dictionaries>). Sema
  deliberately keeps `bool` separate instead of inheriting Python's
  `bool <: int` behavior. RFC JSON objects remain string-keyed; typed maps use
  an explicit versioned pair envelope rather than coercing keys to display text
  (<https://docs.python.org/3/library/json.html>);
- complex elementary functions follow Python `cmath`/C99 branch conventions,
  including the sign of zero as the side-of-cut discriminator
  (<https://docs.python.org/3/library/cmath.html>);
- the initial quaternion surface uses Hamilton coordinates and is checked
  against the operation/rotation families documented by SymPy
  (<https://docs.sympy.org/latest/modules/algebras.html>);
- interval results require containment-preserving arithmetic; an approximate
  root inside an interval is not automatically a root enclosure, matching the
  explicit warning in mpmath's interval/root documentation
  (<https://mpmath.org/doc/current/calculus/optimization.html>);
- decimal arithmetic carries an explicit context (precision, rounding,
  exponent bounds, flags, and traps) rather than borrowing process-global
  defaults (<https://docs.python.org/3/library/decimal.html>); and
- a Lean adapter may elaborate candidates, but only output independently
  accepted by Lean's small trusted kernel is proof evidence
  (<https://lean-lang.org/doc/reference/latest/Elaboration-and-Compilation/>).

## 8. Differential and performance gates

- Generated exact cases compare canonical `ZZ`/`QQ` results, not renderings.
- Floating comparisons use operation-specific ULP/relative/absolute contracts;
  branch, signed-zero, NaN, and infinity cases are checked separately.
- Symbolic tests include round trips, assumptions, counterexamples, expression
  swell bounds, and certificate corruption.
- AD tests compare values and first/second derivatives; nonsmooth points require
  an explicit subgradient policy or typed nondifferentiable result.
- Solver tests include well-conditioned, ill-conditioned, infeasible,
  unbounded, divergent, and adversarial cases.
- Benchmarks separate parse/check, dispatch, kernel, allocation, bridge,
  serialization, and tracing costs. They record toolchain/architecture and gate
  relative regressions on pinned runners.

Primary oracle lanes are Python `math`/`cmath`/`fractions`/`decimal`, SymPy,
NumPy/SciPy, and PyTorch, with version-pinned optional lanes for Lean, SMT, and
Wolfram. A release profile names which lanes are mandatory on each platform.

Adapters share four typed, versioned boundaries rather than source strings or
backend-native objects:

- `MathIR`: operation ID, typed domain, assumptions, precision/rounding, branch
  convention, resource limits, and explicit result conditions;
- `TensorWire`: copied immutable dtype/rank/shape/layout/endianness data plus
  device origin and nonfinite policy; DLPack aliasing is opt-in, in-process, and
  lifetime-scoped only;
- `SolveIR`: typed variables/domains, objectives, constraints, derivative
  sparsity, tolerances, seed, and time/iteration limits; and
- `EvidenceIR`: `Exact | Symbolic | Approximate | Proved | Disproved |
  Statistical | Unknown | Unsupported`, never a backend boolean promoted to a
  stronger claim.

Each backend runs in a version-pinned bounded worker with operation/domain/
dtype/device capability negotiation. SymPy receives only the whitelisted AST,
not its eval-backed [`parse_expr`](https://docs.sympy.org/latest/modules/parsing.html);
Lean evidence is replayed by the kernel or
[`lean4checker --fresh`](https://lean-lang.org/doc/reference/latest/ValidatingProofs/);
SMT preserves `sat`, `unsat`, and `unknown` as distinct outcomes; interval
results compare by containment under controlled rounding; and numerical solver
success is independently checked for feasibility, residuals, KKT conditions,
and local/global scope. Wolfram remains an optional CI/developer oracle unless
deployment licensing explicitly permits production use.

### 8.1 Broad-CAS production profile

The product target is a Sema-native scientific surface with practical breadth
comparable to a mature CAS such as SymPy or Wolfram Language; it is not a claim
that Sema must independently reimplement either engine. Native kernels and
governed adapters are interchangeable behind the same typed contract, but an
adapter-only feature still needs deterministic serialization, domain and
assumption preservation, bounded execution, checked or explicitly approximate
evidence, provenance, differential tests, and a useful unavailable verdict.

This profile remains stop-ship until the generated matrix covers, at minimum:

- checked machine, arbitrary integer, rational, decimal, algebraic, real,
  complex, interval/ball, dual, quaternion, modular/finite-field, symbolic,
  dense/sparse tensor, and units-aware domains;
- elementary and special functions; exact and symbolic algebra; differentiation,
  integration, limits, series, transforms, and AD through Hessians;
- dense/sparse linear algebra, numerical calculus, LP/QP/NLP/MIP, constraints,
  probability/statistics, signals, ODE/DAE/PDE, geometry, and discrete math;
- scalar, elementwise tensor, reduction, matrix/operator, dtype, device,
  broadcasting, branch-cut, precision, rounding, and nondifferentiability rules;
- nested/grouped and Unicode/ASCII-equivalent expressions across parser,
  typechecker, runtime, VM, formatter, reflection, debugger, docs, and LSP; and
- exact or tolerance-aware differential oracles, adversarial/certificate tests,
  benchmarks, resource bounds, platform coverage, and explicit unsupported
  cells for every public operation.

No subset of scalar wrappers, successful parsing, or raw foreign-engine call is
accepted as completion of this profile.

## 9. Delivery order and no-ship rule

1. Generate the inventory and freeze domain/error/shape semantics.
2. Close exact integers/rationals and safe symbolic polynomial algebra.
3. Complete scalar/tensor elementary functions and AD parity.
4. Add complex, interval, quaternion, and richer dtype foundations.
5. Add dense/sparse linear algebra and certified numerical calculus.
6. Add LP/QP/NLP/MIP and differential-equation adapters with residual gates.
7. Add Lean/SMT/SymPy/Wolfram adapters and certificate/result checkers.
8. Expand the supported release profile only when its matrix rows are green.

Sema is not “scientifically complete” merely because syntax parses or an
external engine can be called. Before a production claim, every operation in
the advertised profile must have known domain, shape, error, evidence, oracle,
performance, and platform status. Any unknown cell is a stop-ship for that
profile.
