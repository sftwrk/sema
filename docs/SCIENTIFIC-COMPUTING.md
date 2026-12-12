# Sema Scientific Computing and Symbolic Mathematics Contract

Status: **active design and implementation contract; not release evidence**
Last reconciled: 2026-07-11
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
| Decimal | Explicit context, precision, rounding, traps, exact decimal parsing | Partial public exact-input domain: `decimal(str|int, precision=1..4933, rounding="half_even"|"half_up")`, strict same-context `+ - * /`, bounded integer powers, negation/abs, context attributes, annotations, and canonical tagged JSON. A 240-case Python 3.12.12 `decimal` gate across precisions 7/28/50 and both rounding modes passes exactly in tree+VM; trailing-zero significance, traps/status flags, ordering/conversions, sqrt/elementary functions, tensors/symbolics, benchmarks, and platforms remain open |
| Algebraic numbers | Exact roots/minimal polynomials and certified comparisons | Missing |
| Binary real | `f16`/`bf16`/`f32`/`f64`, signed zero, subnormal, NaN/inf policy, reproducibility | Partial |
| Arbitrary-precision real | Precision-controlled evaluation and certified error bounds | Missing |
| Complex | Real/imaginary constructors, branch cuts, polar form, elementary/special functions | Partial public finite-f64 scalar and dense-CPU tensor domain: scalar construction/arithmetic/attributes plus bounded complex tensors with trailing-axis complex↔real `+ - * /`, negation/`abs`, checked elementwise sqrt/exp/log/sin/cos/tan, deterministic signed-axis `sum`/`mean`/`prod`, boolean-mask `where`, and equation `matmul`/`matvec`/`solve`. Scalar tree/VM parity has 320 Python `cmath` cases; tensor elementwise/reduction/selection parity has 241 NumPy 2.4.6/PyTorch 2.12.1 cases; the dense-complex linalg oracle adds 360 NumPy 2.4.6 cases. Powers, inverse/hyperbolic/special functions, ordered reductions, wider complex decompositions/AD, sparse-complex/device, benchmarks, and platforms remain open |
| Interval/ball | Directed rounding and containment-preserving arithmetic/functions | Partial public finite-closed interval domain: `interval(point)`/`interval(lo, hi)`, mixed-real outward-rounded `+ - * /`, exact-integer powers, negation/absolute value, containment, `.lo/.hi/.mid/.width`, certified sqrt/exp/log, annotations, and tagged JSON are public. A 1,216-case Python containment oracle passes with bit-identical tree/VM bounds. Empty/unbounded/disconnected/ball intervals, trig, tensor/symbolic dispatch, benchmarks, and platform evidence remain missing |
| Dual/hyper-dual | Forward AD values with domain and nondifferentiability rules | Partial: internal forward duals exist |
| Quaternion | Hamilton algebra, conjugate/norm/inverse, rotations, interpolation, tensor dispatch | Partial public finite-f64 domain: `quaternion()` through four components, same-domain `+ - * /`, negation, norm/conjugate/inverse/normalization, `rotate`, `slerp`, annotations, tagged JSON, and registry metadata. A 320-case SymPy 1.14.0 algebra/rotation gate passes with bit-identical tree/VM values; scalar multiplication, powers, axis-angle construction, tensors/symbolics/AD, benchmarks, and platforms remain open |
| Modular/finite fields | Exact modular arithmetic, inverses, polynomial domains | Partial public bounded `modint(value, modulus)` / `Modular(value, modulus)` residue class for `2 <= modulus <= 2^63`: canonical reduction, same-modulus `+ - * /`, signed-i64 powers, inverse, negation, annotations, tagged JSON, registry-backed checking, and LSP completion. A pinned CPython 3.12.12 structural oracle passes 320 arithmetic cases plus 102 adversarial constructor cases per spelling in tree and VM. The immutable operation-exclusive 30-sample/3-warmup native macOS-arm64 qualifying shard binds its raw report and passes parse/check, exact tree/VM values, every off/standard trace artifact, RSS/page-fault, serialization, and tensor-rank1/tensor-rank2/bridge rejection gates; hosted native three-platform shards, archive/report-bound final-v2 aggregation, Linux/Windows benchmarks, general finite fields, polynomial rings, and tensor/symbolic dispatch remain open |
| Symbolic expression | Typed AST, assumptions, canonical domains, safe rewrites | Partial: bounded CAS exists; domain-aware completion is open |
| Dense tensor/matrix | Shape, dtype, device, elementwise/reduction/linalg semantics | Partial dense CPU `f64`/`bool`/`complex`: NumPy trailing-axis real/complex arithmetic, real/bool comparisons, same-dtype boolean-mask `where`, real and complex numeric signed-axis reductions, boolean reductions, explicit dtype introspection/validation, and bounded equation `matmul`/`matvec`/`solve` with exact real-to-complex promotion. Integer/device tensors, ordered complex reductions, complex inverse/decompositions, reshaping/indexing breadth, batched linalg, benchmarks, and platforms remain open |
| Sparse/structured tensor | Sparse formats, structure preservation, sparse solvers | First-class bounded CPU-f64 CSR: validated COO canonicalization, immutable runtime/equation/VM re-entry, stable JSON and inspectable fields, CSR×dense and CSR×CSR products, transpose, pivoted sparse LU/solve without densification, normal-equation least squares, and dominant-eigen iteration with residual/convergence evidence. Established SciPy construction/product/solve parity remains green; focused tests cover the added kernels. Alternate formats, complex/symbolic/unit domains, batching/acceleration, benchmarks, and platforms remain open |
| Units/dimensions | Quantity types, conversion, dimensional checking | Partial public native domain (LANGUAGE §5.55, D154–D158): the full SI base/derived table plus `L M Da eV cal bar min h day angstrom atm` with the 2022 SI prefixes and a documented exact-symbol-first disambiguation; prefixed literals (`2.5nm`, `310K`, `5mM`, `1.2kDa`, `2m^2`); unit-expression constructor/conversion (`Quantity(1e8, "M^-1*s^-1")`, `.to`, `.value_in`); dimension-checked arithmetic with integral rational powers, `sqrt`, reductions, and dimensionless collapse; `Quantity[<unit expr>]` types checked statically (where inferable) and at call boundaries; CODATA 2018 constants in `std.units`; lossless `{value, unit}` JSON. Kelvin only (Celsius via explicit `celsius()`/`.to_celsius()`); equations and the equation engine take plain numbers (`.value_in(u)` at the boundary, D157); unit-aware tensors, uncertainty propagation, and logarithmic units remain open |

## 3. Scientific operation inventory

The generated conformance matrix derived from this inventory must add one row
per public spelling with: syntax/Unicode alias, input domains, shape rule,
evidence class, error/nonfinite behavior, runtime and VM implementation, oracle,
static signature/docs/LSP metadata, tolerance or exact comparator, benchmark,
and implementation status. Runtime-only member discovery is not complete stdlib
support.

The fail-closed source is `impl/scientific-conformance.json`; run
`python3 scripts/validate_scientific_conformance.py` to validate and expand it.
The 2026-07-13 baseline has 33 required families, 483 canonical required
operations, 530 total operation rows, and 718 per-spelling rows across all 15
required domains: 381 rows are partial, 337 are planned, and none is
implemented/shipping. It explicitly includes domain construction/conversion/
predicates/interchange, core tensor semantics, number theory, distributions,
geometry, manifolds, topology, bounded discrete algorithms, units, sets/logic,
and interpolation/approximation.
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
| Complex/quaternion functions | branch-aware elementary functions; quaternion rotation algebra | Partial public finite-f64 scalar domains / 320 Python `cmath` cases and 320 SymPy quaternion algebra/rotation cases; tensor/symbolic/AD and wider functions remain missing |
| Symbolic algebra | normalize, simplify, expand, collect, factor, cancel, substitute, assumptions | Partial / SymPy canonical domains |
| Symbolic calculus | derivatives, definite/indefinite integrals, limits, series, transforms | Partial: bounded exact polynomial/formal differentiation, conditional QQ polynomial/rational-power integration, rational-function `limit`, and order-12 Taylor `series`; required SymPy 1.14.0 gate covers 11,000 exact cases; transcendental/algebraic/complex/multivariate limits, Laurent/Big-O, general integration/transforms, certificates, benchmarks, and platforms remain open |
| Automatic differentiation | JVP/VJP, grad, Jacobian, Hessian, higher order, nondifferentiable verdicts | Partial forward scientific-unary formulas incl. erf/erfc plus public scalar/flat-vector `jvp(target, tangent)`; required PyTorch 2.12.1 gates cover 900 derivative classifications and 256 JVP cases; reverse/VJP, batching, matrix/vector-variable/device/dtype/higher-JVP contracts remain open |
| Numerical calculus | quadrature, limits, differentiation, root finding with error evidence | Partial bounded kernels; required SciPy gate covers 250 integrals / general limits/interpolation remain open |
| Interpolation/approximation | interpolation, splines, rational/orthogonal approximation, fitting, resampling | Partial public equation `interpolate(xs, ys, x)` and `polynomial_interpolate(xs, ys)` over 1..=64 distinct knots: the all-exact lane keeps QQ coefficients/values exact under the 16,384-bit ceiling and any float input selects a strict finite-real Newton lane; duplicate knots, shape mismatches, the point ceiling, and nonfinite values fail typed before work. A pinned single-process gate matches 520 seeded cases (260 exact SymPy 1.14.0 comparisons bit-for-bit, 260 finite-real cases against SciPy 1.17.1 barycentric evaluation, NumPy 2.4.6 polyfit, and correctly rounded exact references under forward-error bounds) with zero divergence; tree/VM/checker/docs/LSP are green. Piecewise/spline/rational modes, extrapolation policies, wider domains, benchmarks, and platforms remain open |
| Number theory | primality, factorization, modular arithmetic, CRT, Diophantine solving, certificates | Partial public exact `is_prime`/`factorint`/`next_prime`/`prev_prime`/`totient`/`divisors`/`divisor_count`/`mobius` through $2^{32}-1$, one-based `prime_nth`/`prime` through index 100,000, inclusive `prime_count`/`primepi` through 2,000,000, plus 16,384-bit bounded `mod_inverse` and generalized non-coprime `crt`/`chinese_remainder`; tree/VM/checker/docs/LSP and 1,152-input / 4,864-check pinned SymPy evidence are green. Larger/faster prime algorithms, gcdex certificates, symbolic/tensor dispatch, Diophantine APIs, benchmarks, and platforms remain open |
| Linear algebra | dense/sparse solves, decompositions, eigen/SVD, matrix functions, conditioning | Strong bounded dense-real and dense-complex slices plus first-class CSR product/transpose/pivoted-LU/solve/least-squares/dominant-eigen routes. D103 covers 1,500 dense-real cases, D121/D125 covers 1,000 rectangular solver cases, D124 covers 1,060 sparse/complex cases, and focused tests cover D130's sparse expansion / wider dense and batched operations, complex decompositions, multiple right-hand sides, alternate sparse formats and condition norms, devices, matrix functions, benchmarks, and platforms remain open |
| Optimization | LP, QP, convex NLP, local/global NLP, least squares, MIP, multi-objective | Partial local/discrete kernels / SciPy plus dedicated solver adapters |
| Constraint solving | CSP, SAT, SMT, quantified theories, optimization modulo theories | Partial Z3 4.15.4 QF_LIA/QF_LRA adapter: negation-`unsat` is explicit `UnverifiedUnsat` integrity evidence, exact counterexamples replay locally, and 500 CSP comparisons pass; authenticated solver identity, checked proof objects, quantified/nonlinear/general SMT remain open |
| Probability/statistics | distributions, moments, inference, tests, regression, uncertainty | Partial equation-only finite-real population `expectation`/`mean`/`variance`/`std`/`covariance`/`correlation`, strict-simplex entropy/cross-entropy/KL/JS in nats, and scalar Normal PDF/log-PDF/CDF/survival/log-CDF/log-survival/PPF/log-PPF evaluation. Separate kernel oracles match 960 statistics outcomes and 8,198 Normal outcomes against pinned NumPy 2.4.6/SciPy 1.17.1; focused smoke corpora cover tree/VM/checker/docs/LSP and typed finite/resource boundaries. Axes, weights, missing data, sample estimators, distribution objects/defaults/sampling/fitting/inference/regression, tensors/devices, benchmarks, and platforms remain open |
| Transforms/signals | FFT, convolution, correlation, Laplace/Z transforms, filtering, spectral analysis | Partial equation-only finite-real rank-1 full `convolution`/`convolve` and full ascending-lag `cross_correlation`/`correlate`; separate kernel oracles match 512 NumPy 2.4.6 pairs per operation (32,768 convolution and 32,552 correlation coefficients) under coefficient-wise forward-error bounds, while focused smoke corpora cross tree/VM. Empty/nonfinite/oversized/overflow inputs fail typed; Unicode, modes/axes/batches, normalization, complex/symbolic/sparse/device semantics, FFT/filtering, benchmarks, and platforms remain open |
| Differential equations | ODE, stiff ODE, DAE, PDE, events, sensitivity, residuals | Partial public equation `ode(rhs,t0,y0,t1,rtol,atol,max_steps,params,method)` over pure equation callbacks, with the solver method deliberately last. `"rk45"` has tree/VM/checker/docs/LSP coverage and 60-system SciPy parity; additional methods, ordinary callbacks, stiffness diagnosis, events/dense trajectories, batching/GPU, DAE/PDE remain open |
| Geometry | vectors, rotations, quaternions, manifolds, coordinate transforms | Minimal vector kernels / domain-specific references |
| Discrete mathematics | combinatorics, graph algorithms, recurrences, finite sums/products, discrete dynamics | Partial bounded exact-integer/dense-real slice: 14 canonical equation spellings cover finite differences, constant-coefficient recurrences, finite enumeration, Stirling numbers, divisor-poset inversion, Dijkstra paths, weak components, Edmonds–Karp flow, bipartite matching, greedy proper coloring, unnormalized graph Laplacians, and callback orbits. Tree/VM/checker/docs/LSP and pinned NumPy 2.4.6/SciPy 1.17.1 evidence are green; generating functions, symbolic/general graph domains, stronger algorithms, benchmarks, and platforms remain open |
| Category/type theory | finite categories, functors, natural transformations, typed lambda terms, normalization/equality | Partial bounded exact slice: explicit finite categories validate composition, identities, associativity, functors, naturality, hom-sets, and isomorphisms; tagged de Bruijn STLC terms support Unit/Bool/Nat, functions, products, sums, inference/checking, closed normalization, and definitional equality. Tree/VM/checker/docs/LSP evidence is green. General/universal/higher categories, monads, polymorphic/dependent/recursive types, proof terms, independent mechanized comparison, benchmarks, and platforms remain open |
| Formal mathematics | propositions, quantifiers, proof terms/certificates, trusted checker boundary | Bounded independently checked `ZZ` polynomial/Bézout kernels; Z3 QF_LIA/QF_LRA reports remain explicitly unverified and Lean 4.10.0 checking remains development-only/untrusted. Checked external proof objects, dependent types as Sema types, quantified/nonlinear native fragments, benchmarks, and platforms remain open |
| Sets and logic | exact finite sets, membership/algebra, bounded quantifiers, explicit Unknown | Partial bounded `FiniteSet`/strong-Kleene `Truth` slice with tree/VM-safe evidence and pinned Python/SymPy/PyTorch comparisons; tensor/symbolic/infinite sets, interchange, complements/quotients/partitions/suprema/infima, benchmarks, and platforms remain open |

### 3.1 Implemented scientific slices (2026-07-11)

- **Physics engines (2026-10-10, D160; `docs/PHYSICS.md`).** `import physics`:
  `physics.network` integrates N cells of one kernel-able right-hand side (Heun/RK4, per-cell
  parameters, exact per-stage gap-junction coupling, integrated output kernels) and
  `physics.field` runs flux-form FTCS diffusion (closed walls, `StabilityError` above
  `dx²/(6D)`, Dirichlet voxels, sources/sinks, trilinear `sample`, `slice`). Background
  stepping, non-blocking binary snapshots (`bytes` frames + bundle container + reference
  decoder), journaled commands; bit-identical for any thread count. Evidence:
  `crates/sema-physics/tests` — IOM2 + CWS08 as Sema equations matches science-spec §4.6
  (period 387 s, spike interval 257 ms, peak −20.9 mV, Ca²⁺ 0.060–0.198 µM); 1200 coupled
  cells at 4.5× real time (8 workers); FTCS mass change 2.8×10⁻¹⁵, Gaussian variance 2Dt to
  6.9×10⁻⁹; frame round trip; `crates/sema-runtime/tests/physics_module.rs` (tree/VM fixture,
  typed boundary errors, `sema check` kernel report, HTTP bytes).

- **Particles (2026-10-10, D161; `docs/PHYSICS.md` §5).** `physics.particles`: periodic,
  sphere and slab (membrane) boxes with reflecting or energy walls; Brownian Euler–Maruyama,
  Langevin BAOAB and NVE velocity Verlet; pair energies `U(r, …)` (forces from the symbolic
  `dU/dr`, engine cutoff/shift, WCA from species radii), external fields (`−∇U`), drift;
  Doi `fuse`/`split`/`convert` with `physics.doi_rate` (Erban–Chapman Eq. 31 solved for λ)
  and uniform-ball fission placement (detailed balance for non-interacting products);
  per-particle Markov states with input/position-dependent rates, membrane/site guards and
  zero-order supply; motor tracks; seeded random sequential addition; binary frames with
  reaction/transition/motor events and keyframe strides. Counter-based random streams make
  trajectories bit-identical for any thread count. Evidence: `crates/sema-physics/tests/
  particles.rs` — free-diffusion MSD = 6Dt (+1.6 %), BAOAB ⟨T⟩/T = 0.989, Verlet LJ
  |ΔE|/N = 1.5×10⁻⁴ ε over 2000 steps, Doi rate vs k_on +0.8 % (2637 events), reversible
  dimerisation vs K_d −1.0 %, Markov decay within 1σ of e^{−kt}, exact motor speed,
  determinism across 1/3/8 partitions and background run; 3×10⁴ WCA BD particles at
  503–562 steps/s (target ≥ 300), 10⁴ granules with tracks + Markov at 15× real time;
  `crates/sema-runtime/tests/physics_particles.rs` (tree/VM fixture, typed errors, `sema check`
  of `.pair` energies). Open: iPRD-DB energy correction for interacting products, Markov
  sub-stepping, orientations.

- **Native kernels + the f64 lane (2026-10-10, D159).** Equations whose parameters are all
  `f64`/`Vec[f64]` evaluate in IEEE binary64 (nearest-f64 literals, IEEE `/`, NaN/∞-propagating
  library calls). Kernel-able ones compile through `crates/sema-kernel` (Cranelift JIT; explicit
  `SEMA_KERNEL_BACKEND=interp`) bit-identically to interpretation; `ode`/`dae`/`orbit`/`Fix`/
  `nonlinear_program` callbacks and Sema calls use them transparently; `math.kernel(eq)` requires
  one (`sema check` reports `KernelError` statically); `diff(eq, "r")` returns the CAS derivative
  as an equation. Evidence: `crates/sema-kernel/tests/kernels.rs` differential corpus (LJ, WCA,
  Debye–Hückel, Hodgkin–Huxley gating, all-functions, 20-state RHS; edge values incl. ±0,
  subnormals, ±∞, NaN, random bit patterns), derivative-vs-hand/finite-difference checks, rayon
  thread test, cache test; measured ns/call and `ode` speed-ups (16–52×) in the ignored bench.

- Bounded equation discrete mathematics exposes 14 canonical operations over
  exact integers or finite dense-real graph/state values. Enumeration,
  recurrence, graph, and callback routes preflight dimensions, output counts,
  exact-value bit growth, and algorithmic work; invalid shapes/domains,
  unreachable paths, nonfinite arithmetic, and exhausted bounds fail typed.
  Coloring is explicitly deterministic greedy coloring, not an optimal-color
  claim. A three-case cross-engine corpus proves tree/VM result re-entry and
  typed-error parity; registry/checker/reflected-doc/LSP gates are green; 36
  focused kernel cases pass; and one pinned NumPy 2.4.6/SciPy 1.17.1 process
  checks 32 independent outcomes with zero divergence. General generating
  functions, symbolic/sparse/wider graph models, stronger algorithms,
  operation-exclusive benchmarks, and platform qualification remain unclaimed.

- Bounded category/type kernels accept explicit finite categories with at most 64
  objects and 128 morphisms. `category_validate`, `category_compose`,
  `category_hom`, `category_isomorphisms`, `functor_validate`, and
  `natural_transformation_validate` exhaustively enforce endpoint,
  identity, composition, associativity, functor, and naturality laws.
  Tagged de Bruijn STLC terms cover Unit, Bool, Nat, function, product, and
  sum types through `stlc_type`, `stlc_check`, closed `stlc_normalize`, and
  closed same-typed `stlc_definitional_equal`. Term depth, node count,
  context length, reduction steps, and normalized output are bounded;
  malformed, ill-typed, open-normalization, and exhausted-budget cases fail
  typed. Focused kernel and tree/VM tests cover capture avoidance, products,
  sums, invalid laws, and result re-entry. General categories, universal
  constructions, polymorphism, recursion, dependent types, proof terms,
  independent mechanized comparison, operation-exclusive benchmarks, and
  platform qualification remain unclaimed.

- Bounded finite sets retain at most 4,096 canonical finite elements; power-set
  inputs stop at 12, indexed families stop at 4,096 sets plus explicit retained
  and comparison-work ceilings, and empty indexed intersection is
  `UnknownUniverse`. Algebra never scalar/list-coerces and rejects mixed equal
  representations. `Truth` carries deterministic Unknown reasons through
  strong-Kleene operations and bounded quantifiers without implicit bool.
  The focused gate covers both engines, adversarial limits, 128 seeded
  Python/SymPy cases, definite PyTorch boolean parity, registry/checker/LSP,
  and a 3/3 Silver example. Tensor set dispatch and tagged interchange are not
  claimed.
- Bounded equation statistics accept 1..=1,000,000 finite real values in flat
  lists, tuples, or rank-1 vectors. Descriptive functions use population
  denominators (`ddof=0`) and stable compensated/scaled accumulation;
  correlation rejects zero variance. Information functions require explicit
  nonnegative simplexes summing to one within $10^{-12}$, use natural logs,
  and reject infinite-support outcomes. All 17 spellings share tree/VM and
  registry metadata in a focused cross-engine smoke corpus; a separate kernel
  oracle matches 960 numerical outcomes against pinned NumPy/SciPy. This
  does not claim axes, estimators, distributions, inference, or tensor stats.
- Bounded scalar Normal evaluation follows SciPy's explicit `loc`/`scale`
  convention through `normal_pdf`, `normal_logpdf`, `normal_cdf`, `normal_sf`,
  `normal_logcdf`, and `normal_logsf`. All inputs must be finite real scalars
  and scale must be positive. Direct log-density and direct log-tail formulas
  avoid `ln(pdf)`/`ln(cdf)`/`ln(sf)` underflow; PDF underflow to +0 and CDF/SF
  saturation are valid, while unrepresentable negative log results fail typed.
  Separate tail formulas preserve survival and extreme log-tail precision. The
  contract matches the official
  [SciPy Normal API](https://docs.scipy.org/doc/scipy/reference/generated/scipy.stats.norm.html),
  including the reason to evaluate survival separately. A pinned kernel oracle
  checks 1,024 triples / 6,144 ordinary outcomes plus six stable-overflow
  references, while focused tree/VM/checker/docs/LSP
  and Silver-example lanes cover the public boundary. Objects/defaults,
  sampling/RNG, moments/fitting/inference, tensor/batch/symbolic/AD
  dispatch, benchmarks, and platforms remain unclaimed.
- Bounded scalar Normal inverse-CDF evaluation is exposed only as
  `normal_ppf(p, loc, scale)`. It requires finite `0 < p < 1`, finite `loc`, and
  finite positive `scale`; endpoints fail typed instead of returning infinity.
  A local near-median inverse series or pinned statrs 0.19.1 erfc-inverse seed
  (Boost-derived; see THIRD-PARTY-PROVENANCE.md) plus at most two
  residual-improving direct-log-tail refinements returns a finite
  result or a typed error. The shared pinned oracle adds 1,024 PPF cases for
  7,174 Normal outcomes in the D118 corpus. Distribution objects/defaults,
  sampling/RNG, tensor/batch/symbolic/AD dispatch, benchmarks, and platforms
  remain unclaimed.
- Direct Normal inverse-log-CDF evaluation is exposed as
  `normal_logppf(log_p, loc, scale)` for finite `log_p < 0`, finite `loc`, and
  finite positive `scale`. Reflection through `expm1` preserves probabilities
  near one; an overflow-safe Mills seed, correction, derivative, and two bounded
  residual-improving refinements preserve lower tails after ordinary
  probabilities underflow. A pinned SciPy `ndtri_exp` corpus adds 1,024 cases,
  with three 100-digit mpmath anchors where SciPy loses intermediate-tail
  accuracy, bringing the shared Normal oracle to 8,198 outcomes. Endpoints, non-finite
  inputs, and unrepresentable affine results fail typed. Distribution objects,
  defaults, sampling/RNG, fitting/inference, tensors/batches, symbolic/AD,
  benchmarks, and platforms remain unclaimed.
- Bounded equation convolution accepts two non-empty finite real lists, tuples,
  or rank-1 vectors, returns full linear convolution, caps output at 1,000,000
  elements and direct work at 10,000,000 multiply-adds, and uses compensated
  per-coefficient accumulation. The two ASCII spellings share tree/VM and
  registry metadata in a focused cross-engine smoke corpus; a separate kernel
  oracle matches 512 pairs / 32,768 outputs against NumPy under explicit
  forward-error bounds. Unicode `∗`, modes/axes, wider domains, FFT-based
  algorithms, calibrated performance, and platforms remain unclaimed. The
  integration repair also gives every f64/bool/complex Tensor shared tree/VM
  first-axis integer indexing: rank one yields a scalar, higher rank a
  dtype-preserving subtensor, negative indices normalize against axis zero,
  zero-sized retained axes stay zero, and out-of-range/rank-zero, malformed
  shape/storage, shape-overflow, or copies above 100,000 elements fail typed.
- Bounded equation cross-correlation uses the same finite-real input, output,
  work, accumulation, and failure contract as convolution, but reverses the
  second signal by index and emits lags $-(m-1)..n-1$ in ascending order. This
  is exactly the real one-dimensional full convention documented by
  [SciPy](https://docs.scipy.org/doc/scipy/reference/generated/scipy.signal.correlate.html)
  and used by `numpy.correlate(left, right, mode="full")`. Both ASCII spellings
  share focused tree/VM/checker/docs/LSP/example evidence; a separate kernel
  oracle matches 512 pairs / 32,552 coefficients. Unicode `⋆`, normalized or
  same/valid modes, complex conjugation, axes/batches, FFT, broader domains,
  benchmarks, and platforms remain unclaimed.
- Ordinary `math` unary/binary/checked-integer runtime coverage is 12/12; its
  exact behavior and remaining per-domain signature gaps are tracked in LANGUAGE
  D87/D89 and the production contract.
- The equation engine now owns one exact-arity canonical unary table spanning
  circular/inverse/hyperbolic functions; exp/log variants; `sqrt`/`cbrt`;
  `abs`/`sign`/`recip`; degree/radian conversions; and
  `erf`/`erfc`/`gamma`/`lgamma`. It maps over scalar, vector, and matrix values,
  preserving shape and reporting the failing flat index when a finite input
  produces a non-finite result. This failure is consistently `DomainError`, not
  the older `ValueError` spelling.
- Equation `floor`/`ceil`/`round`/`trunc`/`fract` are a separate bounded
  one-argument slice over exact `QQ`, finite `f64`, symbolic expressions,
  recursive numeric lists/tuples, same-evaluation `Approx` evidence, and
  rank-1/rank-2 dense-real tensors. `round` is half-even; `fract` is
  `x - trunc(x)` and preserves floating signed zero. Containers preserve shape,
  traversal is capped at depth 128 and 1,000,000 visited values, rank zero and
  rank above two are rejected at the equation bridge, and nonfinite lanes carry
  their full index. Arity is checked before arguments evaluate, exact scalars
  retain the 16,384-bit ceiling, symbolic substitution propagates domain errors,
  and transformed approximation evidence records `method->operation` while its
  residual remains the upstream solver diagnostic. Pinned CPython 3.12.12 checks
  640 exact/raw-bit scalar outcomes and pinned NumPy 2.4.6 checks 20,865 tensor
  lanes bit-for-bit; tree and VM boundary results/errors are identical.
- Symbolic inputs remain formal/exact under the same canonical names. Forward
  AD implements the checked formulas, including `erf`/`erfc`, and matches the
  symbolic surface; `gamma`/`lgamma` return typed `NotDifferentiable` until a
  checked digamma kernel exists.
- ASCII `jacobian(expr)` and `hessian(expr)` now parse directly to the formal
  Jacobian/Hessian diff nodes with exact one-argument arity; extra arguments
  fail loudly.
- Evidence: the complete `sema-math` package, equation integration, workspace
  all-target suite, and required SymPy/PyTorch/SciPy/NumPy release script are
  green. Public complex, D99 broadcasting, D100–D101 reductions, D102 bool
  tensors, D103 dense linalg, and D104 conditional calculus are landed. These
  results do not close Unicode floor/ceiling notation, `round(x, ndigits)`,
  decimal/interval/dual rounding, higher-rank/integer/sparse/device tensors,
  reverse/tensor AD, general CAS/numerics, benchmarks, or platforms.
- Public complex evidence adds 320 seeded Python `cmath` cases, exact tree/VM
  parity, signed-zero branch-cut checks, typed failures, annotation enforcement,
  tagged JSON/session round trips, and fail-closed Python/JavaScript bridge
  rejection. Public quaternion evidence adds same-domain Hamilton arithmetic,
  norm/conjugate/inverse/normalization, rotation/slerp, annotations/codecs/
  registry metadata, and 320 seeded SymPy algebra/rotation cases with exact
  tree/VM parity.
- Public rigorous-interval evidence builds on 9 focused kernel tests for construction,
  set operations, exact outward-rounded arithmetic, division/overflow/domain
  failures, certified square root, and bounded rational-series enclosures for
  exp/log, and exposes the finite closed domain with 1,216 Python containment
  cases. This is not a general interval/ball, tensor, symbolic, or performance
  conformance claim; trigonometry is omitted.
- Bounded prime indexing and counting extend the exact number-theory slice:
  `prime_nth(index)`/`prime(index)` return the one-based nth prime through
  index 100,000 and `prime_count(value)`/`primepi(value)` count primes at or
  below an exact non-negative integer through 2,000,000. All four spellings
  share one deterministic Eratosthenes sieve whose Rosser-bounded allocation is
  preflighted against an explicit 2,000,000 ceiling before any flag is written;
  zero/negative indexes, out-of-profile inputs, and non-integer arguments fail
  typed before evaluation. Evidence: 128 seeded/boundary pairs inside the
  pinned SymPy number-theory oracle plus 520 additional seeded cases in the
  combined prime/interpolation oracle, focused tree/VM parity, checker, docs,
  LSP, and a dedicated Silver example. Larger profiles, faster algorithms, and
  symbolic/tensor dispatch remain unclaimed.
- Bounded polynomial interpolation exposes `interpolate(xs, ys, x)` and
  `polynomial_interpolate(xs, ys)` over 1..=64 distinct knots via Newton
  divided differences. When every knot, value, and query is exact the whole
  computation stays in canonical `QQ` under the shared 16,384-bit ceiling and
  coefficients are returned exactly (ascending monomial order, exactly one
  entry per sample point, trailing zeros kept); any float input selects a
  strict finite-real `f64` lane in which non-finite inputs, intermediates, and
  results fail typed. Duplicate knots, length mismatches, empty samples, and
  the 64-point ceiling are rejected before any divided-difference work. One
  pinned subprocess matches 260 exact cases bit-for-bit against SymPy 1.14.0
  and 260 finite-real cases against SciPy 1.17.1 barycentric evaluation, NumPy
  2.4.6 `polyfit`, and correctly rounded exact rational references under
  scaled forward-error bounds — 520 interpolation cases with zero divergence.
  Piecewise/linear/spline/rational modes, extrapolation policy variants,
  decimal/complex/interval/dual/symbolic/tensor/units domains, benchmarks, and
  platforms remain unclaimed.

## 4. Shape, dtype, and dispatch law

Every operation must declare behavior for scalar, vector, matrix, and batched
tensor inputs. The rules are semantic, not an implementation accident:

1. Unary elementary functions such as `sin`, `log`, `sqrt`, `erf`, and `sign`
   are elementwise when their domain supports the tensor dtype. Shape is
   preserved. The ordinary strict `math` profile rejects any finite element
   whose result is nonfinite and reports its flat index; other profiles may
   explicitly expose IEEE/PyTorch propagation semantics.
2. Reductions declare axes, axis ordering, `keepdims`, accumulator dtype,
   determinism, and empty-input behavior. D101 implements this contract for
   strict dense-f64 sum/mean/product/min/max/arg reductions with 360 executed
   NumPy cases. D102 adds real bool storage plus signed-axis `any`/`all`, whose
   empty identities are false/true. Integer result dtype, sparse/device variants,
   and performance/platform evidence remain open.
3. Binary pointwise dense-f64 functions use the D99 NumPy-compatible
   trailing-axis contract: aligned dimensions must be equal or one, rank-zero
   tensors are scalars, zero-sized axes remain empty, and the resolved product
   is resource-checked before allocation. Other domains/dtypes must explicitly
   opt into or reject that rule; contractions never inherit it implicitly.
4. Matrix operations declare rank, square/rectangular requirements, batch
   dimensions, transpose/conjugation behavior, conditioning thresholds, and
   residual checks. D103 implements the bounded dense-real equation slice for
   `det`, `solve`, `inv`, Householder `qr`, and symmetric-only `eigh`. D121 adds
   reduced rectangular `svd` and repairs `rank` with the same relative
   singular-value threshold. D125 derives `pinv`/`pseudoinverse`,
   `lstsq`/`least_squares`, and spectral `cond`/`condition_number` from that
   factorization. Pseudoinverse returns shape `cols × rows`; least squares
   returns `(solution, residual_norm, numerical_rank, singular_values)` and
   checks the normal equations under a backward-error scale; condition number
   returns positive infinity for numerical rank deficiency. Every
   allocation/work estimate and derived value is checked, decompositions carry
   residual/orthogonality/triangularity evidence, all public dense matrices are
   nonempty, and static checking admits computed numeric
   cells while rejecting evident non-real/ragged literals. A pinned NumPy 2.4.6
   gate
   covers 1,000 conditioned matrices (`n=1..16`, κ₂≤10⁶), 200 QR, 200 symmetric
   eigen, 100 singular cases, plus 1,000 rectangular/scaled/rank-deficient
   SVD/rank/pseudoinverse/least-squares/condition cases under scale-, dimension-,
   and conditioning-aware relative bounds plus all four Moore-Penrose
   conditions. The least-squares optimality check evaluates its full
   backward-error scale without overflowing on representable extreme inputs.
   General eig, tensor batching/devices, wider complex decompositions, alternate
   sparse formats and domains, full/batched SVD, multiple least-squares
   right-hand sides, alternate condition norms, Cholesky, matrix functions,
   performance, and platforms remain open. Matrix exponential/logarithm are not
   elementwise exp/log.
5. Boolean predicates use D102's explicit bool tensor payload; numeric and bool
   comparisons produce bool tensors, `where` requires a bool condition and
   same-dtype branches, and numeric tensors are rejected by `any`/`all`.
   Every implicit tensor truth context—including contracts, `if`, boolean
   operators, casts, filters, solver guards, and VM jumps—is a `DTypeError`;
   callers must choose `any(tensor)` or `all(tensor)`. Encoding truth as
   floating `0/1` is forbidden.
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
- D104 makes the first part of that rule executable: equation
  `cancel(expr)` and `integrate(expr, variable[, lower, upper])` return both a
  symbolic result and normalized `nonzero`/`nonnegative`/`positive`
  conditions. The exact bounded fragment covers perfect rational powers, QQ
  polynomials and rational powers of the integration variable; source
  singularities survive additive cancellation/expansion, definite intervals
  are checked against every condition, and exact outputs are revalidated under
  the 16,384-bit ceiling. General elementary/multivariate integration, limits,
  series, complex branches, and rewrite certificates remain open; the required
  SymPy/PyTorch/SciPy volume gates now pass.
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

The first public LP slice is intentionally narrower than that target:
`linear_program(c, A, b[, max_iterations])` and its exact alias `lp` solve

$$
\max_{x \ge 0} c^T x \quad \text{subject to} \quad A x \le b.
$$

Inputs are finite dense-real vectors and one rectangular matrix, with no scalar,
boolean, flat-list-as-matrix, tensor-rank, or symbolic coercion. The profile is
bounded to 64 variables, 128 constraints, 32,768 tableau cells, and 100,000
pivots. A deterministic two-phase simplex uses Bland's first eligible entering
column and a stable basis-index leaving tie-break. Its `LinearProgramResult`
reports `status`, optional `solution` and `objective`, optional
`primal_residual`, `iterations`, and `method`. `Optimal`, `Infeasible`,
`Unbounded`, `IterationLimit`, and `NumericalFailure` are distinct; absent
optima are `None`, never NaN or a fabricated point. An iteration-limit result
may expose an incumbent only after each original constraint passes its own
row-scaled feasibility check; its status still does not claim optimality.

The required SciPy 1.17.1 / NumPy 2.4.6 gate checks 500 seeded cases (420
optimal, 40 infeasible, 40 unbounded), objective agreement and independently
computed feasibility residuals. This remains a non-shipping partial profile:
minimization modeling, arbitrary bounds/equalities, exact/decimal/interval/
symbolic/tensor/sparse/unit domains, dual and infeasibility certificates,
sensitivity/basis evidence, interior-point/external adapters, benchmarks, and
multi-platform evidence are open.

## 7. External engine boundary

Sema should reuse mature engines instead of imitating all of them:

| Adapter | Role | Trust rule |
|---|---|---|
| SymPy | Exact-domain CAS oracle and optional symbolic backend | Candidate expression is normalized/replayed or checked by substitution/domain proof |
| NumPy/SciPy | Numerical kernels and differential oracle | Shape/dtype contract plus residual/error/tolerance checks |
| PyTorch | Tensor and AD oracle/backend | Explicit dtype/device/shape; gradcheck-style evidence; no silent detach/copy |
| SMT-LIB solvers | SAT/SMT/CSP/optimization | Prefer proof/model/unsat-core artifacts; models and certificates are checked |
| Lean 4 | Exact-version development checker with production pins disabled | `import lean; lean.check(source)` checks exact Lean 4.10.0 over a conservative named-theorem fragment; non-persisted `example` declarations are rejected. Startup selection is I/O-free and exact source/pin/policy discovery plus resolved-identity execution approvals precede toolchain and process work. Captured PATH execution is non-proof `CheckedUntrusted`. Optional pins validate a canonical symlink-free root-owned/non-writable toolchain but return `Unavailable` before execution on every platform. The macOS prototype's bounded stdin → `/dev/fd/0` transport closes the source-path race, but allow-default read/process/IPC authority, incomplete quotas and dependency-closure identity, metadata-only replay, absent transitive axiom audit, unsigned evidence, and missing platforms still disqualify it. Authentic results are immutable/no-truth and only `lean.is_verified` consumes their origin; it is currently always false. All public results have `accepted=false` and `execution_confined=false`; `AuthenticatedConfined` and `Verified` are unreachable |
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
NumPy/SciPy, PyTorch, the landed bounded Z3 SMT adapter, and the landed bounded
Lean 4.10.0 source-check adapter, with an optional/future lane for Wolfram. A release profile names which lanes
are mandatory on each platform.

The public bounded SMT slice is `import smt` followed by
`smt.solve(claim, "QF_LIA" | "QF_LRA")` or the equivalent `smt.check`.
Claims are complete equation expressions in the bounded quantifier-free linear
fragment. Both members require `proc.run`. Checked exact-rational models may
emit `Disproved`; solver `unsat` emits only digest-bound `UnverifiedUnsat` with
no accepted/verified/proof claim, and unavailable or unsupported work remains
typed `Unknown`. This is a partial, non-shipping decision adapter—not a public
proof-producing SMT claim. Proof objects/cores, broader theories, independent
unsat replay, qualifying benchmarks, and supported-platform evidence remain
open.
Release and CI evidence must invoke `scripts/run_scientific_release_gates.sh`;
it exports `SEMA_REQUIRE_PYTHON_PARITY=1` and runs the pinned SymPy, PyTorch,
SciPy/NumPy, and dense-linalg targets with visible evidence. Individual tests
may skip with an explicit cause on developer machines lacking the oracle, but
that path cannot satisfy this release gate. The release `verify` phase runs
`sema-math` and `sema-runtime` tests only through this script; its workspace run
excludes them (`SCIENTIFIC_PACKAGES` in `scripts/workflow_gate.py`) so the same
test binaries do not run twice.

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
Lean evidence distinguishes metadata replay, same-kernel replay through
[`lean4checker --fresh`](https://lean-lang.org/doc/reference/latest/ValidatingProofs/),
transitive axiom audit, and implementation-independent verification rather
than collapsing them into one backend boolean;
SMT preserves `sat`, `unsat`, and `unknown` as distinct outcomes; interval
results compare by containment under controlled rounding; and numerical solver
success is independently checked for feasibility, residuals, KKT conditions,
and local/global scope. Wolfram remains an optional CI/developer oracle unless
deployment licensing explicitly permits production use.

Lean source elaboration is treated as untrusted code execution: tactics,
macros, and command elaborators can perform `IO`, so candidate source is never
built in the main Sema process. The D109 adapter bounds source, wall time, and
both output streams, uses private temporary artifacts, and requires
`proc.run`. It captures tool selection without I/O, validates the named-theorem
fragment before governance/toolchain work, and binds discovery/execution
approvals to source, policy, pin, and resolved identity. Pinned checks are
disabled before execution on every platform. The macOS runner prototype
revalidates Seatbelt and candidate source/profile metadata and sends source
once through a bounded stdin pipe to `/dev/fd/0`, so no source pathname can be
swapped. It remains unqualified because reads/process/IPC are allow-default,
full OS-enforced quotas, privilege separation, and immutable toolchain/checker/
auditor closure are absent. Cortex-governed runs therefore cannot execute
pinned Lean; `AuthenticatedConfined` and `Verified` remain unreachable.
`lean4checker --fresh` replays declarations through the same Lean kernel but,
per Lean's own trust documentation, assumes structurally valid `.olean` input.
On Lean 4.10 it can support an honest future `KernelReplayed` claim, not
implementation-independent `Verified`. The official comparator supports newer
Lean versions, not 4.10; broad verification therefore requires a qualified
Lean upgrade or a separately reviewed backport plus independent checker. Until
a deny-default isolated worker and replay pipeline exist, the adapter returns
`Unavailable` for pins and does not issue production-proof evidence. The
current fragment requires named theorems because Lean 4.10 discards `example`
declarations from the environment. It rejects known native-evaluation escape
tokens but does not yet traverse every submitted root's type/value and every
encountered axiom's type under a bounded canonical audit. Parsing the textual
`#print axioms` output is explicitly insufficient. Development executables are
resolved from the host `PATH`, so for `CheckedUntrusted` results host path
integrity and replacement races remain outside this bounded evidence claim;
pinned runs resolve only the operator's digest-pinned canonical path.

### 8.1 Broad-CAS production profile

The product target is a Sema-native scientific surface with practical breadth
comparable to a mature CAS such as SymPy or Wolfram Language; it is not a claim
that Sema must independently reimplement either engine. Native kernels and
governed adapters are interchangeable behind the same typed contract, but an
adapter-only feature still needs deterministic serialization, domain and
assumption preservation, bounded execution, checked or explicitly approximate
evidence, provenance, differential tests, and a useful unavailable verdict.

The D146 proof-of-concept now supplies that producer seam for a bounded subset:
`import cas` routes 19 public operations for algebra/calculus, rational
decomposition, Fourier/Laplace transforms, and finite symbolic folds to a pinned
CPython 3.12.12 / SymPy 1.14.0 worker. The source grammar cannot express
Python execution, the worker and protocol are resource-bounded, and every
immutable `CasResult` is provenance-bound and explicitly unverified. This closes
the missing typed broad-adapter implementation slice, but does not promote any
scientific ledger row: assumption/domain preservation, independent result
checking, operation-bound differential evidence, benchmarks, and platform
qualification still gate the production profile.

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

### 8.2 Advertised v0.1 profile

The broad-CAS matrix above is the long-term target; the *advertised profile*
is the reviewable subset of it that a v0.1 release actually claims.
`impl/advertised-profile-v0.1.json` draws that boundary as a machine-readable
proposal (`metadata.status: "proposed"`, `review_required: true`): the
per-spelling shipping bar applies to advertised rows, while every other
documented spelling stays honestly `planned`/out-of-profile — visible,
typed-failing, and excluded from release claims rather than silently implied.

Scientific entries are keyed by resolved spelling-row id
(`<operation_id>#<spelling_index>`, exactly as
`scripts/validate_scientific_conformance.py` resolves rows) and pin the
spelling text beside the id, so reordering an operation's spellings fails
closed instead of quietly advertising a different public name. Each entry
also lists `missing_evidence`: the evidence classes that still block the
row's shipping flip, mirroring the ledger's shipping bar — the six
implementation layers must be `implemented`, every class (runtime, vm,
checker, docs, lsp, tests, oracle, comparator, benchmark, platform) needs an
anchor bound exclusively to the operation, the oracle/comparator/benchmark/
platform registry cells must be `implemented`, and the platform matrix must
verify every required platform. `scripts/validate_advertised_profile.py`
re-validates both ledgers, recomputes every advertised row's
status/spelling/missing-evidence, fails closed on any drift, and prints the
deterministic in-profile counts, per-class evidence-gap histograms, and
`remaining-to-ship` totals that serve as the program's remaining-work
denominator (the exact computation is specified in
[CONFORMANCE.md](./CONFORMANCE.md)). Histogram zero is necessary but not
sufficient: the shipping flip itself still requires the ledger's exact
`sema.scientific-machine-evidence/v3` artifacts.

At the current proposal baseline (2026-07-13), the conservative boundary
advertises every ledger row with status `implemented` or `partial` backed by
live fail-closed evidence anchors and excludes every `planned` row. The
validator output, rather than a copied count here, is authoritative for the
current proposed-profile numerator and full-ledger denominator.
Review must prune or extend that boundary before approval; the validator
output, not this paragraph, is authoritative for current numbers.

## 9. Delivery order and no-ship rule

1. Generate the inventory and freeze domain/error/shape semantics.
2. Close exact integers/rationals and safe symbolic polynomial algebra.
3. Complete scalar/tensor elementary functions and AD parity.
4. Add complex, interval, quaternion, and richer dtype foundations.
5. Add dense/sparse linear algebra and certified numerical calculus.
6. Add LP/QP/NLP/MIP and differential-equation adapters with residual gates.
7. Harden and widen the landed SMT/SymPy checked slices; add Lean/Wolfram routes.
8. Expand the supported release profile only when its matrix rows are green.

Sema is not “scientifically complete” merely because syntax parses or an
external engine can be called. Before a production claim, every operation in
the advertised profile must have known domain, shape, error, evidence, oracle,
performance, and platform status. Any unknown cell is a stop-ship for that
profile.
