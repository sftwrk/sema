# Sema Production-Readiness Program

> **Status (2026-07-10): ACTIVE — NOT SHIP-READY.**
>
> This document is the executable release contract for taking the current Sema
> reference implementation from a broad prototype to a production language. It
> supersedes any older roadmap wording that describes an implemented surface as
> complete merely because it parses or has a happy-path test. The normative
> syntax remains [LANGUAGE.md](./LANGUAGE.md); implementation truth remains
> [impl/STATUS.md](../impl/STATUS.md).

## 1. Objective and release contract

Sema must become a compact, high-performance language for deterministic
programming, exact and approximate mathematics, proof-carrying reasoning,
governed agents, durable orchestration, and simulations. Its differentiator is
not syntax alone: meaning, authority, evidence, uncertainty, cost, and replay
must remain visible to the compiler and runtime.

`production-ready` means all of the following are true at the same tagged
revision:

1. Every documented construct has a machine-readable status of `implemented`,
   `unsupported(code)`, or `reserved`; no syntax silently does nothing.
2. Supported deterministic computations match pinned reference oracles, with
   typed failures and provenance for approximations.
3. A claim is `proved` only after a small trusted checker accepts replayable
   evidence. Model judgment, CAS rewriting, finite search, and test success do
   not independently constitute proof.
4. Agent and simulation runs are bounded, resumable, policy-confined, and fully
   represented in one non-racing trace graph.
5. The compiler, runtime, VM, grammar, editor, debugger, package, security, and
   performance gates pass on the supported platform matrix.
6. The release publishes limitations and benchmark evidence, not only feature
   counts.

### Non-goals

- Reimplement every Python package in Sema. Bind mature ecosystems where their
  semantics are suitable; port only when Sema can remove material orchestration
  or verification boilerplate without losing behavior.
- Treat natural-language plausibility as formal truth.
- Claim general solutions for undecidable or incomplete fragments.
- Add a keyword for a single port. New syntax must encode a recurring semantic,
  safety, performance, or debugging invariant that cannot be expressed cleanly
  with existing constructs or the standard library.
- Put a polished debugger UI over an incomplete or racing event substrate.

## 2. Current evidence and stop-ship gaps

The current implementation is substantial, but breadth is ahead of release
evidence.

| Surface | Current evidence | Release status |
|---|---|---|
| Parser/runtime/toolchain | Rust reference parser, tree-walker, opt-in VM, LSP, tree-sitter, VS Code, `check`/`run`/`assure` | **Partial** — status/spec/tooling drift exists |
| Conformance ledger | Schema-v1 `impl/conformance.json` maps 58 feature families across lexer/parser/AST/runtime/checker/grammar/tree-sitter/TextMate/LSP/tests/release evidence; the fail-closed validator and nine focused negative/positive tests pass | **Truth baseline** — 1 row is implemented/shipping, 52 are partial, and 5 are planned; catalog growth is review-enforced and every incomplete row remains a release blocker |
| Scientific operation matrix | Schema-v1 `impl/scientific-conformance.json` expands 461 required operations into 614 public-spelling rows across 30 families and all 15 required domains; the fail-closed validator and 22 adversarial tests pass | **Target baseline only** — 98 operation-evidenced rows are partial, 516 are planned, and zero are shipping; shipping requires exclusive per-operation evidence for runtime/VM/checker/docs/LSP/tests, oracle/comparator, benchmark, and platform cells |
| Documentation site | Astro 7 + Starlight 0.41 migration, new sidebar schema, `npm audit` 0, native-arm64 build and Pagefind green | **Current dependency slice green** — this closes the known high-severity docs dependency finding, not the full package/install/upgrade/rollback or multi-platform gate |
| Ordinary arithmetic | Public `int`/`Int`/`ZZ` uses an `i64` fast path with bounded arbitrary-precision promotion; exact arithmetic, signed `//`/`%`, shifts/bitwise/powers, exact mixed comparison/hash, and exact-ratio true division agree across tree-walker/VM, with 17 Python boundary expressions | **Partial** — equation `MathKind::Int`, scientific integer kernels, fixed-width runtime identity, exact `QQ`, and the 50,000-case release gate remain open |
| Equation engine | Exact/approx symbolic values, first-class iterative `Approx`, and a canonical scientific-unary scalar/vector/matrix table with formal-symbolic and forward-AD parity | **Partial** — exact QQ and scientific-unary/AD slices landed; equation rounding/`fract`, gamma/lgamma derivatives, complex/dtype/device, wider AD, and the full oracle matrix remain open |
| Scientific stdlib | Ordinary `math` covers shape-aware unary/binary families, checked integer helpers/rounding; equations cover the canonical unary families with indexed domains and forward AD | **Partial** — no compiler/typechecker native-signature registry yet; complex/bool-tensor/reduction/dtype/device/NumPy-broadcast, equation rounding/`fract`, wider AD, and generated-matrix rows remain open |
| Symbolic algebra | `Sym` separates arbitrary-precision exact rationals from approximate floats; bounded exact polynomial normalize/expand/substitute/differentiate, linear/quadratic solve, rational factorization, formal irrational roots, and Python `Fraction` parity are implemented | **Exact bounded slice** — public `QQ` syntax, equation-BigInt, assumptions/domain conditions, integration/series, multivariate or higher-degree factorization, complex/interval domains, rewrite certificates, and external CAS adapters remain open |
| Constraint solving | Deterministic finite-domain enumeration | **Narrowly implemented** — no certificate, global bound, or theorem semantics |
| Theorem proving | Bounded `ProofResult` (`Proved`/`Disproved`/`Unknown`) slice for checked integer-polynomial identities; producer/checker separation, certificate replay, corrupt-certificate rejection, and checked counterexamples | **Narrow slice** — not a general proof system; no SMT-LIB/Z3 path, CSP certificates, assumptions, tactics, proposition type, or 1,000-obligation corpus |
| Verification | Authored tests, bounded fuzzing, mutation pass | **Partial** — equations, shrinking, proof, amber/unknown, and non-contract errors are incomplete |
| DAP/debugging | Framed control starts before project load; request-driven handshake, strict bounded UTF-8/JSON, canonical-source breakpoints, stepping, stack/locals, pure evaluation, routed bounded output, pause/continue/terminate/disconnect during top-level effects, nonzero cancellation, and malformed/oversized failure tests are green | **Focused DAP release gate green** — governed remote attach and richer source/AST/evidence presentation remain part of the wider debugger/observation program, not gaps hidden in DAP framing |
| Journal/replay | Exclusive `.sema/runs/<run-id>/` directories and manifests; bounded events/journals, typed gaps, explicit close/sync, private Unix permissions, and finalization-time SHA-256 verification of the exact bytes appended by this process | **Partial** — schemas/replay/source identity remain fragmented, and durable post-process tamper evidence still needs an external immutable/signing anchor |
| Debug web/UI | `sema debug serve` exposes a token-protected loopback post-mortem API and bounded TypeScript graph/timeline/statistics viewer; the new source/declaration browser validates manifest/index/content digests and content-derived IDs, renders via text nodes, maps UTF-8 byte spans, and passes 9/9 tests | **Client MVP green; backend no-credit** — explicit unavailable states are honest, but independent review rejected unconditional/non-transactional/incomplete source capture; capture-policy hardening, effective-AST lineage, `debug run`, replay/time travel, governed attach, visual QA, and overhead gates remain open |
| Runtime values/interchange | Aggregate mutation rejects cycles; diagnostic rendering, semantic text, and JSON are separate bounded APIs; Python/JavaScript workers enforce explicit aggregate limits, tagged BigInts round-trip through JSON/Python/JavaScript up to the coherent runtime/wire ceiling, and supported structural annotations now fail closed while preserving mutable identity | **Current boundary slice green** — core typed dictionary keys, canonical key identity/hash, Tensor/list coercion, and ordinary structural annotation evidence are green; public `QQ` codecs, domain-specific effect limits, release-scale key evidence, and secure foreign-process isolation remain open |
| Native C bridge | Declaration-derived supported ABI shapes; private unique compile artifacts, verified source/prebuilt bytes, immediate unlink after load, and interpreter-local reuse; governed in-process C calls are rejected | **Partial** — the declaration remains the ABI authority; an isolated governed native worker, same-UID/process isolation, compiler/include-tree trust, and Windows support remain open |
| Agent/circuit runtime | Typed agents, bounded durable circuits, isolated parallel sessions, and a LangGraph-shaped orchestrator/worker fixture with a standalone Python behavioral model | **Partial** — the reference does not execute LangGraph; pinned upstream checkpoint/interrupt/retry/time-travel parity, real-provider behavior, performance, research/report, and Quarks ports are still required |
| Simulation/world models | Deterministic six-state/five-transition fail-closed shell model with bounded convergence, absorbing fixed point, exact Python/tree-walker/VM parity, invariants, assurance, and unique journals | **First vertical slice** — one fixture is not a general simulation contract; hidden-state, branching/shrinking, debugger projection, Dentate, and Quarks coverage remain open |
| Performance | Reproducible native release tracing harness records tool/binary/workload identity, medians/p95, events, and bytes; bounded buffering cut the SHA-256 audit hot path by 65.97% | **Partial baseline** — the formal event-dense audit lane passes its calibrated 350% gate at +132.37% (2.324×), but wider RSS/kernel/model/DAP/UI/replay lanes and tighter historical gates remain open |

Known contradictions are release blockers, not documentation polish:

- equation `MathKind::Int` is still `i64` even though ordinary runtime `int` is
  now arbitrary precision under a resource ceiling;
- decimal source literals are not exact rationals;
- `assure` does not yet verify the equation AST or produce proof evidence;
- the conformance inventory exists and validates, but its explicit catalog
  cannot yet detect a newly documented feature automatically, and only 1 of 58
  rows currently satisfies the shipping profile;
- debugger and post-mortem features described in LANGUAGE §5.26 still exceed
  the implemented post-mortem MVP;
- live journals detect same-length in-place mutation by comparing an in-memory
  SHA-256 of exact appended bytes with a final re-read, but the per-record audit
  SHA-256 chain is self-contained after process exit and can be rewritten
  together with the file; durable post-process tamper evidence still needs an
  external immutable/signing anchor;
- governed subprocesses now fail closed when no supported OS sandbox launcher
  exists, but ungoverned development execution remains explicitly journaled
  best-effort;
- supported-target, package lifecycle, security, and performance matrices are
  not complete.

### 2026-07-10 implementation evidence (not a release waiver)

- **Observation spine:** each interpreter owns a private run directory and
  manifest. Event bodies are capped at 256 KiB and a journal at 512 MiB with a
  4 KiB terminal reserve; overflow becomes `journal.gap` and fails loudly.
  The journal hashes every exact appended byte with SHA-256 in memory and
  re-reads the file at check/finalization, detecting same-length in-place
  mutation while the process retains that trusted digest. Audit records also
  form a SHA-256 chain (`sha256(previous_hash || record_prefix)`), but the
  self-contained chain is not durable authenticity by itself; an external
  immutable/signing anchor is still required after process exit.
  Ordinary records batch in a bounded 64 KiB buffer; lifecycle, decision, and
  error records flush immediately, and check/end flush and sync the remainder.
  DAP framed control starts before project loading, so pause/continue/
  terminate/disconnect can govern decorator arguments and top-level effects;
  bootstrap output is bounded/framed, cancellation exits 130, and breakpoints
  accept only loader-canonical sources. Protocol tests are 6/6 and DAP units
  14/14 green. `sema debug serve
  <run-dir|project-dir> [--latest] [--port N]` serves only loopback, puts a fresh
  256-bit attach token in the URL path, enforces Host/Origin/path and payload
  limits, and feeds a read-only TypeScript graph/timeline/statistics MVP. The UI
  now derives policy/budget evidence, integrity/gap health, event-rate/p95-gap/
  max-duration statistics, and traversal counts from retained events. Its
  source/AST pane explicitly reports fields absent from `journal-event/v0` and
  never reads changing project files as if they were immutable run evidence.
- **Runtime boundary hardening:** source loading is byte/module/depth bounded and
  installed packages are parsed/executed only when transitively import-
  reachable. Parser recursion and token ceilings reject adversarial nesting;
  direct and indirect aggregate cycles raise `CycleError`, while shared DAGs
  remain valid. Value rendering has explicit byte/depth/node limits, exact
  string semantics no longer reuse the 64 KiB diagnostic renderer, and semantic
  operations use an explicit 1 MiB/depth-128/100,000-node input profile with
  typed rejection. Bounded JSON is cycle-aware and rejects unsupported runtime
  objects rather than stringifying them. Embedded Python and JavaScript workers
  enforce 8 MiB/depth-128/100,000-member/1 MiB-string limits on both decode and
  encode; over-limit/cycle failures cannot fall back to opaque handles. Long
  ASCII/Unicode strings have regressions across `str`, joins, sorting, f-strings,
  JSON, semantics, model metering, tools, streams, and filesystem round trips.
- **Structural annotation and tensor boundary hardening:** ordinary functions,
  decorated calls, and bridge/session boundaries now enforce supported
  structural annotations instead of treating them as comments. Exact-rational
  aliases keep their QQ diagnostic contract; `dict[K,V]`, `list[T]`, tuples,
  `Option`, structs/enums, and `Tensor` fail closed when the runtime can prove
  the codec, while erased generics such as `T` and `list[T]` stay runtime-erased
  rather than becoming false foreign-codec errors. Coercion preserves mutable
  list/dict/struct identity when validation does not change representation, so
  typed helper functions can still mutate caller-owned accumulators. `Tensor`
  annotations accept tensors and numeric list/tuple values, and public
  `list[f64]` contracts can materialize rank-positive tensor results into
  nested lists. Focused regressions cover typed dictionaries, QQ errors,
  Tensor/list conversion, list-of-struct sort/take, external Tensor JSON, and
  mutable argument identity; the GraphRAG example gate caught and now covers the
  identity issue. This is runtime evidence, not the generated static native-
  signature registry or release-scale key/QQ matrix.
- **Numerical truth:** one checked quotient/remainder primitive now covers
  ordinary code, VM fallback, and equations, including `i64::MIN % -1 == 0` and
  explicit fixed-width equation overflow; ordinary runtime `i64::MIN // -1`
  promotes exactly to BigInt. `Approx` retains value, residual, convergence,
  method, and iteration count. Non-finite JSON values use explicit tagged
  encodings rather than becoming `null`; fixed-point, limit, integration, and
  continuous-optimization acceptance checks reject several prior false
  convergence cases.
- **Scientific ordinary-math slices:** unary dispatch adds `sinh`/`cosh`/`asinh`/
  `acosh`/`atanh`, `exp2`/`expm1`/`log1p`, `cbrt`, `trunc`/`fract`, `degrees`/
  `rad2deg`, `radians`/`deg2rad`, `recip`, and `erf`/`erfc`/`gamma`/`lgamma`
  through libm. At runtime each accepts exactly one argument and dispatches
  elementwise over scalars, Tensor, and Embedding while preserving shape. A
  finite input producing a non-finite result raises typed `DomainError`; tensor
  failures identify the element index.
  Python-math oracle, nested-parentheses/constants, shape, domain, and arity
  tests passed. Shape-aware binary dispatch adds `atan2`/`hypot`/`copysign`/
  `pow`/`fmod`/IEEE `remainder`/`nextafter`/`log(x, base)`, with scalar-only
  broadcast, exact tensor-shape checks, keyword/arity rejection, and typed
  `ShapeError`/`DomainError`/`DivisionByZero`. Checked-i64 `factorial`/`comb`/
  `perm`/`gcd`/`lcm`/`isqrt` fail loudly on overflow; scalar `floor`/`ceil`/
  `trunc`/ties-even `round` return checked integers while tensor forms remain
  `f64`. Python scalar/tensor oracle coverage is 11/11. The compiler/typechecker
  still lacks a generated native-module signature registry, so static arity/
  domain/return/shape checking, reflected docs, and LSP completion are release
  blockers. These ordinary-runtime slices do not by themselves establish
  complex, bool-tensor, reduction, dtype/device, NumPy-broadcast, equation, or
  AD completeness.
- **Equation scientific-unary/AD slice:** one exact-arity canonical table now
  covers trig/inverse/hyperbolic, exp/log, sqrt/cbrt, abs/sign/recip/angles, and
  erf/erfc/gamma/lgamma. Numeric calls map across scalar, vector, and matrix
  values with shape preservation and indexed finite-to-non-finite
  `DomainError`; symbolic calls remain formal/exact. Forward AD implements the
  corresponding formulas including erf/erfc and matches symbolic behavior;
  gamma/lgamma return typed `NotDifferentiable`. `sema-math` is 76 tests green,
  the new scientific suite is 7 tests green, and runtime equation integration
  passes. Equation rounding/`fract`, complex/dtype/device, wider tensor/AD, and
  release-scale oracle rows remain open.
- **Approximate domain groundwork:** checked finite `Complex64` kernels cover
  arithmetic, polar/conjugate, principal sqrt/exp/log/sin/cos/tan, signed-zero
  branch cuts, and non-finite errors; `Quaternion64` covers Hamilton products,
  conjugate/norm/inverse, axis-angle rotation, vector rotation, and shortest
  slerp. Eight focused tests are green. A separate finite closed `Interval64`
  kernel proves outward arithmetic endpoints with exact rationals, certifies
  sqrt bounds by exact squaring, and bounds exp/log with rational series; its 9
  focused tests and the full 76-test math suite are green. These are internal
  `sema-math` kernels, not public language values, tensor dispatch, symbolic
  domains, a general interval/ball system, or performance qualification.
- **Exact symbolic slice:** `Sym::Exact(BigRational)` is distinct from
  `Sym::Approx(f64)`, so exact rational arithmetic (including `1/3 + 1/6`) and
  integers above $2^{53}$ survive symbolic promotion. Bounded exact polynomial
  expansion/substitution/differentiation, linear/quadratic solve, and rational
  factorization preserve coefficients; irrational roots stay formal `sqrt`
  expressions, `x/x` is not unsafely reduced to `1`, and unsupported
  derivatives or domains fail loudly. Python `Fraction` and equation-level QQ
  tests passed.
  Exact rational/large-integer equality and set membership no longer coerce
  through `f64` and membership is order-independent; singular `0/x` and
  `0*ln(x)` retain their undefined factors. Ordinary runtime `Int` now promotes
  exactly, but equation `MathKind::Int` is still `i64`; exact
  rational source syntax currently requires promotion such as `sym(1) / 3`;
  ordinary elementary functions and `min`/`max` still have floating paths;
  assumptions, formal integration, complex/interval domains, higher-degree/
  multivariate factorization, and external CAS adapters remain open.
- **Proof slice:** `prove_identity(lhs, rhs)` normalizes the original equation
  AST into bounded checked-`i128` integer polynomials (degree 32, 10,000 nodes,
  4,096 terms, eight variables). An independent checker replays the full
  certificate; false claims return a checked bounded counterexample when found,
  and unsupported division/functions return `Unknown`. This is deliberately
  not arbitrary-precision algebra or SMT proving.
- **Agentic behavioral slice:** `examples/langgraph-orchestrator-worker` matches
  a standalone Python model for ordered fan-out/merge, child manifests,
  unchanged resume hits, and selective invalidation. The reference does not
  import LangGraph, so upstream parity remains unproved; pinned checkpoint,
  retry, interrupt/approval, replay/fork, event, performance, and real-provider
  evidence is required.
- **Simulation parity slice:** `examples/os-simulator-world-model` defines a
  deterministic six-state/five-transition shell system. Unknown and high-risk
  actions fail closed, an eight-step bound converges to a five-step absorbing
  fixed point, and canonical outputs match the Python oracle, tree-walker, and
  VM exactly with unique run journals. `check`, strict run, silver assurance
  (2/2 tests and 1/1 property), and the native arm64 parity test passed. This is
  one world-model fixture, not completion of the Dentate/Quarks or general
  simulation workstreams.
- **Native boundary:** the C bridge no longer trusts a persistent
  `.sema/native` cache. Supported declaration-derived signatures compile one
  verified preprocessed snapshot through a private 0700 directory, load and
  unlink the artifact, and reuse the handle only within that interpreter;
  prebuilt libraries require SHA-256. Mixed/defaulted/variadic or unsupported
  signatures fail before `unsafe` dispatch. Governed execution rejects the
  in-process C ABI entirely until an isolated native worker can enforce the
  policy boundary.
- **Subprocess boundary:** protected paths are applied through the OS launcher
  even for admin/ungoverned children when that launcher exists. A governed run
  fails closed when the platform has no supported launcher; ungoverned
  development mode retains a journaled best-effort escape hatch. Unsupported
  platforms and the unisolated development path remain release stop-ships.
- **Documentation security slice:** the site moved from Astro 5 to 7 and
  Starlight 0.36 to 0.41 to remove the high-severity dependency finding. The
  sidebar was migrated to the new schema; `npm audit` reports zero findings,
  and the native-arm64 production build including Pagefind is green. This is
  current docs-site evidence, not the full supported-platform/package-lifecycle
  release gate.
- **Native verification checkpoint:** the earlier full offline Rust workspace
  suite passed with `/opt/homebrew/bin/cargo`, `RUSTC=/opt/homebrew/bin/rustc`,
  `RUSTDOC=/opt/homebrew/bin/rustdoc`, and an isolated target directory; the
  resulting Sema executable was independently identified as Mach-O arm64.
  After the boundary-hardening delta, the complete `sema-runtime` target matrix
  passed again on that native toolchain: 110 library tests, 19 bridge tests, 23
  loader tests, every runtime integration target, all examples, and doc tests.
  This checkpoint does not cover the remaining
  real-model, cross-platform, package/install/upgrade/rollback, wider benchmark,
  fuzz, or release-candidate gates beyond the separate tracing baseline below.
- **Tracing performance baseline:** with SHA-256 chain/readback but before the
  hot-path repair, the direct native release lane measured 209.453 ms audit
  versus 29.593 ms off (+607.78%, 7.078×). Bounded 64 KiB batching and faster
  hash formatting retained exactly 24,004 events / 5,294,088 bytes and reduced
  direct audit to 71.278 ms (+138.37%, -65.97%). The formal interleaved gate then
  measured 73.178 ms audit versus 31.492 ms off (+132.37%, 2.324×), passing its
  calibrated 350% ceiling with an identical workload result. This is material
  optimization evidence, not general performance completion: tighter historical
  gates plus RSS, kernel, model, DAP, debug-web, replay, and long-retention lanes
  remain open.

## 3. Invariants

### 3.1 Exact, approximate, statistical, and proved are different types of evidence

- `exact`: computed in a declared exact domain (`Int`, `Rational`, finite field,
  exact polynomial ring) with no hidden float conversion.
- `approx`: carries method, tolerance, residual/error estimate, iterations,
  convergence, backend, and precision across the public runtime boundary.
- `statistical(alpha)`: carries the pinned judge/calibration identity and active
  monitor evidence already required by the language.
- `proved`: carries a proof/certificate reference accepted by the trusted
  checker. It is never emitted by a model, heuristic CAS pass, or incomplete
  solver alone.

Natural language may propose a formal statement and proof. A separate semantic
alignment check records whether the formalization matches the human claim. Only
the formal kernel decides the formal theorem.

### 3.2 No silent fallback

Unsupported syntax or domains return a stable typed code. An incomplete solver
returns `Unknown(reason)`. An unavailable oracle skips the differential lane
with an explicit cause. A failed debugger/exporter records loss. No path
silently substitutes a mock, a weaker algorithm, a bare value for an
approximation, or success for `unknown`.

### 3.3 One observation substrate

DAP, the web debugger, `trace`, replay, assurance evidence, monitors, circuit
inspection, and performance reports project from one versioned event model.
They may retain different payload detail, but must not invent independent event
semantics.

### 3.4 Bounded execution

Search nodes, solver time, proof size, recursion, model calls/tokens, parallel
lanes, trace volume, retained values, UI queries, and exported data all have
explicit limits and visible truncation/loss records.

## 4. Workstreams and acceptance gates

### W0 — Truth map and conformance inventory

Maintain and close the inventory in `impl/conformance.json`. Its initial 58-row
snapshot maps lexer/parser/AST/runtime/checker/editor surfaces and validates
live evidence anchors; 1 row is implemented/shipping, 52 are partial, and 5 are
planned. Each syntax item, builtin, effect operation, math operator, and CLI
command must map to implementation symbols, tests, examples, docs, and a
status. The validator fails on internal catalog drift, stale evidence, an inert
shipping path, or a generic `Undefined` for documented behavior. Review must
still add a catalog row when normative prose introduces a new feature.

Exit gates:

- zero undocumented live keywords and zero documented silent/inert constructs;
- every documentation example parses; executable examples pass strict run and
  silver assurance;
- EBNF, math EBNF, tree-sitter, TextMate, LSP, and VS Code surfaces agree;
- `ROADMAP`, `STATUS`, and package/version metadata describe the same release.

### W1 — Trace ABI, debugger, and observability UI

The trace foundation lands before the rich UI.

#### Event/run model

Every run receives a unique directory and immutable `run_id`. Child agents and
circuits receive parent-assigned child IDs and append to their own bounded stream
or a serialized parent sink; they never truncate a shared file. A versioned
record minimally contains:

`schema`, `run_id`, `event_id`, `parent_event_id`, `seq`, `wall_time`,
`monotonic_ns`, `kind`, `phase`, `node_id`, `source_span`, `duration_ns`,
`outcome`, `policy_ref`, `trust`, `budget_delta`, `metrics`, and a redacted or
content-addressed payload reference.

Event kinds cover run/module/function/expression/agent/circuit/tool/model,
contracts, proof/solver steps, effects/policy, monitor/collector/log, scheduler,
errors, dropped data, and artifacts. AST node IDs are stable for one source
digest. Standard mode stores bounded summaries; debug/audit mode may retain
values under policy and quotas.

#### Local debug service

`sema debug run <project> [--port 0]` launches the program and a loopback-only
service. `sema debug serve <run-dir>` serves post-mortem data without executing
code. The service exposes versioned read-only run metadata, graph, events with a
cursor/live stream, source/AST, metrics, and artifacts. It uses a random session
token, origin checks, path confinement, payload caps, and trust-aware redaction.
Remote binding is a separate governed capability, never an accidental flag.

#### TypeScript frontend

The frontend is a dedicated application surface, not embedded documentation.
Its first release provides:

- computation graph with critical path, status, retries, fan-out, and fixed
  points;
- synchronized timeline/flame view for functions, agents, tools, models,
  solver/proof steps, waits, and I/O;
- source/AST pane bound to the selected event and current bindings;
- contracts, policies, trust, budgets, assurance, and proof evidence panes;
- latency/calls/tokens/memory/queue depth plus distribution and drift views;
- raw-event/provenance view, filters, search, and shareable local cursor;
- explicit loss/truncation/unknown indicators.

DAP remains the editor-control protocol; the trace API is the observation
protocol. The initial web UI is read-only. State mutation/time-travel forks are
deferred until debug-taint evidence is implemented.

Debugger exit gates:

- program output cannot corrupt DAP framing;
- terminate/disconnect semantics are deterministic; uncaught failures produce a
  nonzero exit and typed event; unsupported requests fail, not succeed;
- inspection is pure by default and redacted; effectful evaluation needs an
  explicit governed debug capability;
- recursive module paths resolve correctly;
- concurrent agent runs produce complete, non-racing parent/child traces;
- deterministic replay reaches the same event digests;
- tracing disabled overhead is below 1%, standard below 5% p95 on the release
  benchmark, and debug overhead is reported rather than hidden.

### W2 — Python-compatible deterministic arithmetic

The public bounded-arbitrary-precision `int`/`Int`/`ZZ` slice is implemented.
Complete exact `Rational` and coherent sized-integer runtime identity. Define
`/`, `//`, `%`, and `divmod` together for every exact domain, including all
sign, zero, overflow/resource, and conversion rules. Remove hidden `f64`
coercions from exact equation paths. Domain failures are typed before a
non-finite result crosses the boundary.

Equality, hashing, dictionary keys, and interchange share one canonical numeric
identity: `Int`, promoted `BigInt`, exact `QQ`, finite `Float`, and `Sim` compare
in an exact rational domain, so equal values have the same stable hash and map
slot; signed zeros collapse, while `Bool` remains a separate Sema domain. NaN
is non-reflexive and therefore unhashable. Dictionaries preserve the first
inserted key representation, reject mutable/opaque keys and bounded recursive
tuple/enum keys, and never derive identity from display text. RFC JSON objects
remain string-keyed; typed maps use a versioned pair envelope with canonical-
duplicate rejection, while existing string-record journal/tool/config bytes
remain stable. Key conversion is bounded by depth, aggregate nodes, string
bytes, exact-integer bits, and dictionary entries.

Primary oracle: pinned Python stdlib (`int`, `fractions.Fraction`,
`decimal.Decimal`). Required gate: 50,000 seeded cases, including values around
$2^{53}$ and $2^{63}$, with exact result/error parity and
$a=(a//b)b+(a\bmod b)$ for every nonzero divisor.

### W3 — Exact algebra, calculus, numerical truth, and tensor parity

1. Preserve the new exact/approx `Sym` split and expose declared public
   coefficient domains (`ZZ`, `QQ`, then explicitly scoped extensions), removing
   remaining source-literal `f64` coercions.
2. Add assumptions/domain conditions; never simplify `x/x` to `1` without
   retaining `x != 0`.
3. Make normalize/expand/differentiate/factor/substitute return canonical forms
   plus replayable rewrite evidence.
4. Add polynomial integration before general symbolic integration.
5. Preserve approximation metadata for numerical integration, limits,
   optimization, AD, and linear algebra.
6. Add condition/residual checks, domain matrices, and typed unsupported cases.
7. Benchmark dispatch and kernels separately; acceleration swaps behind the
   same semantics.

#### Scientific stdlib and formal-engine matrix

The release-blocking matrix is maintained in
[SCIENTIFIC-COMPUTING.md](./SCIENTIFIC-COMPUTING.md) and the validated
operation source is `impl/scientific-conformance.json`. It is the authoritative
contract for number domains; elementary/special/symbolic functions; calculus,
dense+sparse linear algebra, optimization/constraints, transforms, ODE/PDE,
probability/statistics, and formal adapters; shape/dtype/device dispatch;
domain/error/non-finite behavior; oracle lanes; and performance gates.

The implemented ordinary-`math` and equation-unary/forward-AD slices are listed
in §2. They prove shape-preserving unary dispatch, scalar-only binary broadcast,
exact tensor-shape checks, indexed domain errors, checked-i64 helpers, formal
symbolic mapping, ASCII `jacobian(expr)`/`hessian(expr)` parser lowering, and
bounded forward derivatives for that narrow surface only.
Complex/bool-tensor/reduction/dtype/device/NumPy-broadcast, equation rounding/
`fract`, gamma/lgamma derivatives, wider AD, and the remaining BigInt-scientific/QQ/decimal/
algebraic/interval/dual/quaternion, solver, linalg, numerics, and proof-adapter
profiles remain release-blocking.

Runtime dispatch is not sufficient language support. Generate one native-module
signature registry from the scientific matrix and consume it in the
typechecker, reflected documentation, and LSP so arity, input domains,
return/evidence type, shape behavior, and availability cannot drift from the
runtime.

Gates:

- every row required by the advertised profile in `SCIENTIFIC-COMPUTING.md` is
  green for domain, shape/dtype/device, errors, evidence, oracle, performance,
  platform, and external-adapter trust;
- generated native signatures exactly match runtime dispatch and drive clean
  positive/negative typecheck, reflected-doc, and LSP completion fixtures;
- 10,000 seeded `ZZ`/`QQ` polynomials of degree 0–8 match canonical SymPy
  coefficients; `expand(factor(p)) == p` for the supported domain;
- 500 double-precision PyTorch AD cases pass `gradcheck`/`gradgradcheck`
  tolerances or return a typed unsupported/nondifferentiable verdict;
- 250 integration cases satisfy their declared error bound; exhausting a bound
  reports `converged=false`;
- 1,000 conditioned matrices up to 16×16 satisfy normalized residual ≤ 1e-10
  when accepted; singular/ill-conditioned inputs are classified;
- zero untyped `NaN`/`inf`, panics, or stripped `Approx` records.

### W4 — Trusted theorem/solver boundary

Start with named decidable fragments, not a universal `theorem` keyword.

1. Define `Proved(proof_ref) | Disproved(counterexample) | Unknown(reason)`.
2. Implement a small proof checker for exact polynomial identities and
   arithmetic rewrites. The producer and checker are separate modules.
3. Add bounded finite-CSP certificates and deterministic model ordering.
4. Add an SMT-LIB adapter for selected QF_LIA/QF_LRA obligations. Prove a claim
   by checking that its negation is `unsat`; preserve `unknown`.
5. Only after the evidence ABI and checker stabilize, decide whether a
   fundamental `theorem`/`proof` surface is justified.
6. Keep Lean interoperability as an external high-assurance route rather than
   pretending Sema already has dependent type theory.

Gates:

- 1,000 accepted proof obligations independently replay in the checker;
- every false bounded claim returns a counterexample;
- 500 bounded CSPs match Z3 model sets under explicit bounds;
- corrupt proof/certificate mutations are rejected;
- a model can propose, but cannot mark, a proof as accepted.

### W5 — Agentic framework parity ports

Ports are executable specifications. Each includes the upstream reference,
Sema implementation, shared fixtures, canonical outputs/events, failure and
resume scenarios, effect/policy comparison, LoC comparison, and performance
profile. A smaller Sema implementation wins only when behavior and operational
guarantees remain equivalent.

An upstream parity oracle must import and execute the pinned upstream runtime.
A standalone behavioral model is labeled as such, and deliberate safety
divergences use named profiles. In particular, pinned Quarks settles
best-effort when no usable redrive target remains or the loop budget is
exhausted, while the current Sema-shaped fixture fails closed; checkpoint
failure is also best-effort upstream and must become an explicit observation
gap rather than a silent success.

Initial classes:

- a pinned LangGraph worker oracle that actually uses dynamic worker dispatch,
  reducer-backed state, persistence, one retry whose failed writes roll back,
  typed approval interrupt/resume, replay/fork, and downstream-only
  re-execution; compare canonical state plus events at 1/3/16/64 workers;
- a pinned AutoGen arithmetic-agent microfixture with a scripted selector,
  save/load midway, floor-division semantics, termination reset, and a bounded
  message count;
- typed tool agent with structured output, bounded retries, and provider swap;
- research/report workflow with evidence, experiment/plot artifacts, reviewer
  gate, and conference-level completeness criteria;
- a bounded Quarks vertical slice that executes the pinned 15-phase service,
  checks graph-order redrive/invalidation and iteration context, then snapshots,
  restarts, and rehydrates without duplicating committed phases;
- an OS/shell world simulator with deterministic scenarios, hidden state,
  verifiable trajectories, and replay, derived from Dentate's simulator.

Any missing feature is first classified as language, runtime, stdlib, tooling,
or example debt. Syntax is considered only for recurring language-level debt.
The currently justified cross-workload candidates are functional checked record
update, durable typed `Signal[T]` identity/schema/replay semantics, field/module
opacity, injectable logical-clock and seeded-RNG capabilities, and persisted
callable code/capture identity. Reducers, events, streams, tasks, circuits,
effects, and budgets already cover the remaining concepts; do not add a graph
DSL or simulation keyword without a second independent workload.

### W6 — Simulations and world models

Define simulations as deterministic or seeded transition systems:

- typed `State`, `Action`, `Observation`, `Transition`, `Reward`, and terminal
  condition;
- hidden/private state separated from agent-visible observation;
- bounded steps, resources, branches, and retained trajectories;
- invariant checks before/after transitions;
- scenario fixtures, counterexample shrinking, deterministic replay, and
  differential comparison with a host implementation;
- native trace projection into the debugger graph and UI;
- model calls are policy/budget-governed effects, never implicit transitions.

The next concrete port is Dentate's deterministic M6 materializer: four
scenarios × seeds `0..7` × solve/recovery/negative modes (96 episodes). It must
match initial/final VFS digests, commands, stdout/stderr, checker details,
ChatML roles, reward (`1/1/0`), and stream order
`status? → think? → stdout? → stderr? → fs → prompt → done`. General replay is
not credited until wall-clock reads in VFS/session/history and the `date`
builtin are replaced by an injected logical clock.

Do not add simulation syntax until two independent ports demonstrate repeated
boilerplate that types/traits/functions cannot express clearly.

### W7 — Performance, stability, packaging, and security

The benchmark harness records source revision, Sema/Rust/Python/library
versions, hardware, backend, cold/warm state, input digest, p50/p95, allocations,
peak RSS, iterations/evaluations, trace level, and result digest.

Release blockers:

- >10% p95 regression on a pinned lane without an accepted explanation;
- for operations ≥1 ms, >20% Sema dispatch overhead above the direct Rust
  kernel unless explicitly classified as non-production;
- unbounded memory/search/trace growth;
- sanitizer/fuzz/panic failures;
- no external immutable/signing anchor for durable post-process journal
  authenticity;
- native artifacts reused across incompatible architecture/source identities;
- no isolated worker for governed native code, or a governed platform without a
  supported fail-closed subprocess launcher;
- missing supported-target package/install/upgrade/rollback evidence;
- debugger, FFI, proof, network, package, and remote-observation security gates
  not passing.

## 5. Differential corpus contract

Each reference lane emits canonical JSON with `case_id`, inputs, exact or
approximate result, typed error, evidence/provenance, backend/version, and
elapsed time. Comparisons use structures or canonical coefficients, never
pretty-printed strings when a typed representation exists.

| Lane | Reference | Purpose |
|---|---|---|
| `numeric_semantics` | Python stdlib/Fraction/Decimal | integer/rational/operator/error parity |
| `cas_polynomial` | SymPy | domains, normalize/expand/factor/diff/integrate/solve |
| `autodiff_parity` | PyTorch | value, gradient, Jacobian, Hessian, nonsmooth cases |
| `numerical_methods` | SciPy/NumPy | integration, optimize, fixed point, residual/conditioning |
| `proof_constraint_parity` | Z3/SMT-LIB | finite models, counterexamples, `unsat` proofs, `unknown` |
| `agentic_graph_parity` | pinned upstream program | events, outputs, interrupts, retries, resume, cost |
| `simulation_parity` | Dentate/host fixture | transitions, observations, reward, termination, replay |

Reference dependencies are test/experiment tooling, not runtime dependencies.
They are pinned in a reproducible environment and remain optional for a normal
Sema installation.

## 6. Delivery sequence

1. **P0 — Truth baseline:** freeze this contract, correct status/roadmap drift,
   add the conformance inventory, preserve failing evidence, and establish
   correctness/performance baselines.
2. **P1 — Observation spine:** unique run storage, unified trace ABI, DAP
   hardening, read-only local debug service, TypeScript graph/timeline MVP.
3. **P2 — Exact/scientific computation:** Python arithmetic parity, exact
   integers/rationals/polynomial domains, the shape-aware scientific matrix and
   oracle lanes, approximation provenance, and performance budgets.
4. **P3 — Proof slice:** proof result ADT, polynomial certificate checker,
   QF_LIA/QF_LRA adapter, assurance integration.
5. **P4 — Parity ports:** bounded agent graph, research workflow, Quarks slice,
   Dentate-derived simulator; promote only general gaps.
6. **P5 — Production gate:** fuzz/mutation/security/performance/platform
   matrix, docs/examples/package, independent review and release candidate.

No later phase waives an earlier gate. Small fixes may land early when they are
fully cross-surface and independently verified.

## 7. Review loop and stop conditions

Every work unit has one owner, a bounded scope, required checks, and an
independent reviewer. The loop is implement → verify → review → repair → rerun.
Stop and re-plan on spec ambiguity, a new unsoundness, failing baseline,
performance regression, security expansion, non-progress, or missing external
oracle/toolchain. Commits, releases, pushes, deploys, dependency additions, and
production-impacting actions remain separately gated.

## 8. Primary references

- [Python expression semantics](https://docs.python.org/3/reference/expressions.html#binary-arithmetic-operations)
- [Python mathematical modules](https://docs.python.org/3/library/numeric.html)
- [SymPy polynomial domains](https://docs.sympy.org/latest/modules/polys/domainsintro.html)
- [SymPy domain matrices](https://docs.sympy.org/latest/modules/polys/domainmatrix.html)
- [SymPy quaternion algebra](https://docs.sympy.org/latest/modules/algebras.html)
- [SymPy calculus](https://docs.sympy.org/latest/tutorials/intro-tutorial/calculus.html)
- [PyTorch autograd](https://docs.pytorch.org/docs/stable/autograd)
- [PyTorch complex numbers](https://docs.pytorch.org/docs/stable/complex_numbers.html)
- [PyTorch gradcheck mechanics](https://docs.pytorch.org/docs/stable/notes/gradcheck.html)
- [PyTorch broadcasting semantics](https://docs.pytorch.org/docs/stable/notes/broadcasting.html)
- [NumPy broadcasting](https://numpy.org/doc/stable/user/basics.broadcasting.html)
- [SciPy integration](https://docs.scipy.org/doc/scipy/reference/integrate.html)
- [SciPy optimization and solver status](https://docs.scipy.org/doc/scipy/reference/optimize.html)
- [SciPy special functions](https://docs.scipy.org/doc/scipy/reference/special.html)
- [Z3 arithmetic guide](https://microsoft.github.io/z3guide/docs/theories/Arithmetic/)
- [SMT-LIB logics](https://smt-lib.org/logics.shtml)
- [Lean language reference](https://lean-lang.org/doc/reference/latest/)
- [Wolfram Language reference](https://reference.wolfram.com/language/)
- [Debug Adapter Protocol](https://microsoft.github.io/debug-adapter-protocol/)
- [LangGraph persistence and time travel](https://langchain-ai.github.io/langgraph/concepts/time-travel/)
