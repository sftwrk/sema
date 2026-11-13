# Sema Production-Readiness Program

> **Status (2026-07-13): ACTIVE — NOT SHIP-READY.** The locked current-source
> workspace/all-target suite is green with 310 runtime units; strict pinned
> scientific oracles, 35 packaged example projects, the local security gate,
> Tree-sitter 83/83, debugger UI 18/18 plus browser 3/3, runtime assets 14/14,
> and a drift-free 109-page docs build pass. This does not change the verdict:
> 273/275 proposed-profile rows, performance qualification, production Lean
> confinement, model completion, publication/signing, and hosted platforms are
> still blocked.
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
| Conformance ledger | Schema-v1 `impl/conformance.json` maps 59 feature families across lexer/parser/AST/runtime/checker/grammar/tree-sitter/TextMate/LSP/tests/release evidence; the fail-closed validator and 11 focused negative/positive tests pass | **Truth baseline** — 2 rows are implemented/shipping and 57 are partial; every family has a bounded executable profile, while catalog growth is review-enforced and every incomplete row remains a release blocker |
| Scientific operation matrix | Schema-v1 `impl/scientific-conformance.json` expands 483 canonical required operations and 530 total operation rows into 718 public-spelling rows across 33 families and all 15 required domains; the fail-closed validator and 29 adversarial tests pass. Shipping benchmark/platform anchors require exact bounded `sema.scientific-machine-evidence/v2` artifacts bound to operation, source/tree/commit/protocol/test, replayed raw report, package archive, and exact runner/target/binary identities | **Target baseline only** — 381 rows are partial, 337 are planned, and zero are shipping. Established rounding, dense-real SVD solvers, sparse/complex linear algebra, number theory, statistics/distributions, bounded optimization, differential equations, geometry/manifold, simplicial topology, discrete mathematics, finite category/STLC, simply typed lambda calculus, SI units, pure finite table constraints, and bounded QF_LIA/QF_LRA decisions retain focused runtime/static and pinned external evidence where named; none has complete operation-exclusive benchmark and multi-platform qualification. The native macOS-arm64 qualifying shard and packaged-binary evidence tooling are green locally; hosted macOS/Linux/Windows shards, exact final-v2 evidence, Linux/Windows benchmark shards, and a green enclosing runtime performance suite remain open. |
| Documentation site | Astro 7 + Starlight 0.41 migration, new sidebar schema, `npm audit` 0, native-arm64 build and Pagefind green | **Current dependency slice green** — this closes the known high-severity docs dependency finding, not the full package/install/upgrade/rollback or multi-platform gate |
| Release/package lifecycle | The package-manager lifecycle passes 9/9, including hash-locked exact PyPI state, native add/upgrade/remove/rollback, and rejection of `.sema`/`.sema/packages` symlink-root escapes. The three proprietary candidates (`sema-lang`, `sema-lang-sdk`, `sema-lang-native`) pass local sdist safe-extraction/rebuild parity and isolated-install smoke tests on macOS arm64 with CPython 3.12.12; the native extension is CPython-3.12-only and GIL-bound. The Unix source installer passes atomic install/replace/rollback/recovery fault injection; the packaged validator passes 4/4 process-tree tests and a real strict-run/sealed-replay smoke. Windows PowerShell 5.1/7 lifecycle and validator jobs are wired on `windows-2025` but unexecuted | **Release blocker** — none of the three PyPI names is reserved or published; owner reservation, Trusted Publisher, publish/fetch-by-digest, hosted CI/tag release, signing/notarization/Authenticode, hosted PowerShell, Linux/Windows, and Intel-macOS lifecycle evidence remain missing. GitHub attestations are unavailable for this private personal repository |
| Ordinary arithmetic | Public `int`/`Int`/`ZZ` uses an `i64` fast path with bounded arbitrary-precision promotion; exact arithmetic, signed `//`/`%`, `divmod`, shifts/bitwise/powers, exact mixed comparison/hash, exact-ratio true division, equation BigInt/exact-decimal/QQ paths, 50,000 Python differential cases, and 100k-key identity evidence are green | **Bounded W2 contract green** — broader scientific-domain operations and fixed-width type identities remain separate W3-W4 work |
| Equation engine | Exact/approx symbolic values, iterative `Approx`, scientific unary + forward AD/JVP, bounded rounding/CAS/calculus/RK45/statistics/Normal kernels, dense real/complex linear algebra, and first-class CSR construction/product/transpose/LU/solve/least-squares/dominant-eigen operations | **Partial** — focused tree/VM and pinned external gates cover the established kernels; reverse/complex AD, distributions/inference, wider ODE/CAS/linalg, operation-exclusive benchmarks, and platforms remain open |
| Scientific stdlib | Ordinary `math` has shape-aware dense-real/complex tensor math and reductions; runtime/equation APIs share immutable CSR storage with sparse product, transpose, pivoted LU, solve, least squares, eigensolver evidence, inspectable fields, and stable JSON; the native registry drives checking/docs/LSP | **Partial** — alternate sparse formats, complex/symbolic/unit sparse domains, batching/acceleration, wider complex decompositions/AD, distributions, transforms, benchmarks, and platforms remain open |
| Finite sets / logic | Explicit immutable `FiniteSet`, bounded exact algebra/quantifiers, and reason-carrying strong-Kleene `Truth` shared by ordinary/equation evaluation | **Partial bounded slice** — coercions and Unknown fail closed with explicit resource ceilings and focused oracle/example evidence; tensor/symbolic/infinite sets, tagged interchange, complement/quotient/partition/suprema/infima, benchmarks, and platforms remain open |
| Symbolic algebra | `Sym` separates exact rationals from approximate floats; bounded exact polynomial expand/substitute/differentiate/factor, solve, perfect rational powers, conditional cancellation/integration, rational-function limits, and order-12 Taylor series are implemented. A required SymPy 1.14.0 gate passes 11,000 exact cases, including 2,500 factor-structure, 500 limit, and 500 series comparisons | **Strong exact bounded conditional slice** — general assumptions, elementary/multivariate integration, transcendental/algebraic/complex limits, Laurent/Big-O series, higher-degree factorization, rewrite certificates, benchmarks, and platforms remain open |
| Numerical calculus / ODE | Adaptive Simpson carries residual/convergence evidence; public equation `ode(rhs, t0, y0, t1, rtol, atol, max_steps, params, method)` selects its bounded solver by a final method id. The supported `"rk45"` method runs explicit non-stiff Dormand–Prince 5(4) through pure equation callbacks and returns accepted/rejected/error evidence. Required SciPy 1.17.1 parity passes 250 integrals and 60 ODE systems through the public boundary | **Public bounded slice** — additional methods, ordinary-runtime callbacks, stiffness diagnosis, dense output/events, implicit methods, spline/interpolation, batching/GPU, DAE/PDE, benchmarks, and platforms remain open |
| Number theory | Public exact equations expose `is_prime`, `factorint`, `next_prime`, `prev_prime`, `totient`, ascending `divisors`, `divisor_count`, and `mobius` through $2^{32}-1$, `prime_nth`/`prime` through index 100,000, `prime_count`/`primepi` through 2,000,000, plus 16,384-bit bounded `mod_inverse` and generalized consistent non-coprime `crt`/`chinese_remainder`; tree/VM/static metadata agree and one pinned SymPy 1.14.0 process checks 1,152 inputs / 4,864 exact outcomes with zero divergence | **Public bounded slice** — larger/sublinear prime algorithms, gcdex certificates, symbolic/tensor dispatch, Diophantine solvers, calibrated benchmarks, and platforms remain open |
| Dense and sparse linear algebra | Bounded dense-real decompositions/SVD solvers and dense real/complex products/solve share typed shape/work/nonfinite/residual gates. D130 adds first-class immutable CSR across runtime/equation/VM, CSR×CSR preservation, transpose, pivoted sparse LU/solve without densification, sparse normal-equation least squares, and bounded dominant-eigen iteration with residual/convergence evidence. Established D103/D121/D125/D124 pinned gates remain green; focused sparse kernel/runtime/registry tests cover the new routes | **Strong bounded slices, not broad completion** — alternate sparse formats, wider complex/sparse decompositions and matrix functions, multiple right-hand sides, symbolic/unit domains, batching/devices, calibrated performance, and multi-platform qualification remain open |
| Dense-real linear programming | Public equation `linear_program`/`lp` solves only max $c\cdot x$ subject to $Ax\le b$, $x\ge0$ with bounded deterministic two-phase simplex and five explicit statuses; the independent pinned SciPy 1.17.1/NumPy 2.4.6 gate passes 500 classifications (420 optimal, 40 infeasible, 40 unbounded) with objective/residual replay | **Partial/non-shipping** — modeling, minimization, general bounds/equalities, certificates/sensitivity, exact and wider domains, sparse/tensor/interior-point/adapters, benchmarks, and platforms remain open |
| Constraint solving | Deterministic finite-domain enumeration plus a Z3 4.15.4 QF_LIA/QF_LRA adapter whose negation-`unsat` reports are explicit `UnverifiedUnsat` with integrity-bound solver evidence; exact counterexamples are independently replayed; 500 seeded CSP comparisons exercise bounded behavior | **Partial bounded adapter** — solver identity is not authenticated, no Z3 proof object is checked, resource/process-tree containment is incomplete, and quantified/nonlinear theories, optimization, general SMT, and wider corpora remain open |
| Theorem proving | Bounded `ProofResult` (`Proved`/`Disproved`/`Unknown`) integer-polynomial kernel and independently replayed Bézout certificates; Z3 `unsat` is explicitly non-proof `UnverifiedUnsat`; exact-version development `lean.check` covers a narrow named-theorem-only untrusted fragment | **Sound bounded native kernels; external proving remains unavailable** — neither Z3 reports nor current Lean PATH checks can produce an accepted proof. Lean startup selection is I/O-free, governance precedes toolchain work, producer status cannot promote provenance, and the private macOS prototype now transports exact source through bounded stdin → `/dev/fd/0`, closing the former pathname race. Validated pins still return `Unavailable` before execution until a qualified worker supplies deny-default isolation, full OS quotas, immutable toolchain/checker/auditor closure, sealed artifact replay, transitive axiom audit, authenticated evidence, and platforms. Lean 4.10 `lean4checker --fresh` would establish only same-kernel replay; implementation-independent `Verified` needs a comparator/external checker, and the official comparator does not support 4.10. Signed evidence, general tactics/types, nonlinear/quantified fragments, broader corpora, and platforms remain open |
| Verification | Authored tests, bounded fuzzing, mutation pass; every discovered `ensure` property is reported, and unsupported generated domains, typed runtime errors, or escaped control flow fail closed | **Partial** — equation-AST proof evidence, counterexample shrinking, and amber/unknown classification remain incomplete |
| DAP/debugging | Framed control starts before project load; request-driven launch handshake, strict bounded UTF-8/JSON, canonical-source breakpoints, stepping, stack/locals, pure evaluation, routed bounded output, pause/continue/terminate/disconnect during top-level effects, nonzero cancellation, and malformed/oversized failure tests are green. A bounded atomic pending-control signal lets passive statement hooks avoid empty channel polls while preserving queued control, EOF/error, pause, and disconnect behavior. DAP `attach` fails closed without loading, running, or creating evidence rather than dishonestly aliasing launch | **Focused DAP release gate green (19 runtime units and 7/7 protocol tests)** — genuine governed attach and richer source/AST/evidence presentation remain part of the wider debugger/observation program |
| Journal/replay | Exclusive `.sema/runs/<run-id>/` directories and manifests; bounded events/journals, typed gaps, explicit close/sync, and private Unix permissions. After the sole writer is joined, the verifier first joins any Apple drive-cache checkpoint and then performs authoritative journal `fsync` -> retained-descriptor identity -> bounded digest readback while the main branch stages and ordinarily flushes the hidden completion. Only after successful verifier readback is the staged completion `F_FULLFSYNC`ed; atomic rename remains behind that physical barrier and is followed by directory `F_FULLFSYNC`. Adjacent observation boundaries with the same producer millisecond are run-length encoded only inside the bounded internal batch and expand to identical public timestamps/order/sequence/hash bytes. Manifest and replay reads are no-follow and identity/length checked; failed commits suppress or roll back the seal and perform a direct journal full-sync fallback. Completion cleanup errors compound and every successful temp removal is directory-synced. Single-pass sealed replay validation/projection reuses bounded line and chain-hash scratch; top-level events remain ordered maps instead of constructing runtime dictionaries, while nested codec envelopes keep the exact generic decoder and limits. Typed-map-v2 replay keys, source-snapshot v4, and provenance v4 bind nested values and AST identities. Exact depth/member/string, malformed/schema error typing, seal bytes/hash/count/final-chain, node-link, retained-file, and post-scan completion checks remain mandatory. A compile-time `no-journal` profile uses zero-sized journal/context state, reports availability truthfully, creates no `.sema` artifacts, and denies run-identity-dependent work before evaluating effectful inputs | **Partial** — final independent review found no P0/P1/P2 on supported Unix/Apple. Windows lacks Unix-equivalent owner-only ACL verification and intentionally has weaker namespace durability, so it remains unqualified. Captured `check`, `check.failed`, and `semantics` events carry paired canonical source/expression IDs only on a unique match; mutable healing modes stay conservatively unlinked, capture-off preserves prior bytes, and ambiguous spans never guess. Repeatable performance, broader producer correlation, genuine governed attach, broader replay/time travel, an external immutable/signing anchor, and other platforms remain open |
| Debug web/UI | `sema debug serve` exposes a token-protected loopback API and bounded TypeScript graph/timeline/statistics/source viewer; source-snapshot v4/execution-provenance v4 pin parser build/source/origin identity plus bounded preorder statement/expression/equation/math nodes. Exact-schema `sema.observation/v1` records cross the authoritative chained journal for isolated-agent fan-out/merge, circuit `require` gates, and executed `if`/`match` decisions, with producer-order cursors independent of raw journal sequence and bounded `/api/observations` raw-cursor pagination. Every bounded producer batch is one chained event, so an interrupted sink cannot expose a valid topology prefix; immediate sink failures propagate to the producer. The compatibility path for earlier single-record journals retains only one exact decision prefix outside graph state. Lifecycle is refreshed before observations, and terminal presentation waits for pagination exhaustion with no pending tail. Completed and memoized isolated agents publish terminal status before content-bound artifact records; memo hits skip transport encoding and uncached fan-out transport retention is capped at 32 MiB. Each UI candidate validates topology, spans, circuit/ownership/outcome/payload/source and artifact coupling, run identity, contiguous typed cursors, and cap before state mutation. Thirty-five agent-circuit integrations, 18/18 UI unit/integrity tests, and a 3/3 real-Chrome E2E gate are green; the embedded bundle is byte-synchronized | **First truthful typed-topology, circuit-require gate, ordinary if/match decision, isolated-agent artifact, and browser E2E slices accepted** — ordinary dependencies, decision kinds beyond `if`/`match`, non-`require` gates, non-agent artifact producers, gaps/retries, other producers, cross-process correlation, controlled performance, governed attach, external signing, broader time travel, and platforms remain open |
| Runtime values/interchange | Aggregate mutation rejects cycles; diagnostic rendering, semantic text, and JSON are separate bounded APIs; Python/JavaScript workers enforce explicit aggregate limits, tagged BigInts round-trip through JSON/Python/JavaScript up to the coherent runtime/wire ceiling, and supported structural annotations now fail closed while preserving mutable identity | **Current boundary slice green** — core typed dictionary keys, canonical key identity/hash, Tensor/list coercion, and ordinary structural annotation evidence are green; public `QQ` codecs, domain-specific effect limits, release-scale key evidence, and secure foreign-process isolation remain open |
| Native C bridge | Declaration-derived supported ABI shapes; descriptor-bound source/header snapshots; discovery → preparation → execution approvals; direct macOS CLT compiler/linker/SDK/resource identities; bounded compiler process groups; private Unix artifacts with immediate unlink and interpreter-local reuse; signed Unix prebuilt snapshots; governed/DAP preflight rejection | **Partial** — the declaration remains the ABI authority. macOS source compilation is the only qualified source path; signed Unix prebuilt dependencies retain the host-loader/system-runtime TCB. Linux source and all Windows C execution fail closed before discovery/loading. An isolated governed/debug-safe worker, same-UID/process isolation, transitive dependency binding, Linux `memfd`/`noexec` portability, hosted Linux/Windows gates, and controlled performance remain open |
| Agent/circuit runtime | Typed agents, bounded durable circuits, isolated parallel sessions, pinned LangGraph 1.2.9 parity for fanout/retry/checkpoint/interrupt/replay/fork, pinned Quarks `RunService` snapshot/restart/rehydrate parity, and pinned AutoGen 0.7.5 arithmetic-team parity for signed floor division, typed zero-division failure, bounded termination, midpoint save/load, and reset | **Strong bounded ports** — durable typed signals, in-process fork/replay, live-provider behavior, calibrated performance, and broader applications remain open |
| Real-model boundary | Explicit text, streaming, batch, embedding, vision/caption, VQA, OCR, STT, tools, healing, and simulation backends propagate typed load/inference/resource failures; the deterministic engine, including `simulate` schema-fill, runs only under explicit `[engine] deterministic = true` / `SEMA_DETERMINISTIC=1`, never as an unavailable/failed-backend fallback, and selected providers are definitive. Without a real/provider backend or that opt-in, model-backed operations fail typed. The v1 native-core manifest pins the proven TinyLlama GGUF/tokenizer bytes, full revisions, serialization, and license claims; its full SHA-256 binds installer generation, runtime cache, and journal identity. Unix installation is descriptor-relative and root/parent substitution tested. The current offline E2E installs the canonical bundle into a temporary project, matches two deterministic CLI inferences against strict manifest-bound runtime output, and exercises typed missing/corrupt/resource/bundle failures. Empty Metal enumeration falls back to CPU before Candle's panic-prone constructor. Fourteen installer, 18 loader, 7 provider, 3+3 bundle-config, and 15 real-model-config tests pass, with default and real-model all-target checks green | **Bounded native-text host and installer subset** — schema v1 is explicitly incomplete. Non-generation repository IDs fail typed rather than selecting mutable cache state, but Python adapters remain unrevisioned/online and unconfined, several advertised artifact sets are incomplete or pickle-only, BLIP-large/Moondream tokenizer provenance is incomplete, TrOCR/EasyOCR weight licensing is unresolved, and TTS retains a random-speaker fallback. Windows installation intentionally refuses before mutation pending handle/reparse-point/ACL/durability parity. Crash-residue recovery, cache retention/rollback, clean-machine offline execution for every enabled backend, performance, redistribution approval, CPU/device breadth, and multi-platform evidence remain release blockers |
| Simulation/world models | Deterministic fail-closed shell convergence fixture plus a bounded Dentate M6 materializer whose 96 episodes exactly match one real pinned upstream invocation in tree/VM, including logical-clock and 20-risk-probe evidence | **Two strong bounded fixtures** — pinned entropy/digest tables are explicit and honest, but hidden state, branching/shrinking, debugger projection, interactive environment APIs, and a general world-model contract remain open |
| Security | The parent Cortex audit is green at 0 critical, 1 warning, and 1 informational finding. Independent review approved the current sensitive source inventory. The complete local gate passes cargo-deny on all 3 Rust graphs, OSV with no unignored finding across 11 locks, and the 597-row non-Rust audit with zero review debt and zero blockers. Wheel/sdist evidence is hash/reviewer/expiry bound, and SentencePiece 0.2.1 uses exact official-release sdist evidence while notice-free wheel redistribution remains fail-closed. The cargo-dist surface separately enforces exact prehost/hosted sets, safe normalized manifests, bounded tar.xz/zip members, Mach-O/ELF/PE identities, archive/installer checksums, and symlink/traversal rejection | **Local release-security gate accepted; production security still incomplete** — authorized proprietary-redistribution sign-off, unsupported launchers, ungoverned development execution, the missing isolated governed native worker, external anchoring, signing/notarization/Authenticode, and hosted multi-platform evidence remain open |
| Performance | The recorder retains an 8 MiB pipeline-wide owned-body ceiling, compact mixed static/dynamic FIFO batches, per-event producer timestamps, exact chained records, live barriers, deterministic joins, adjacent-identical observation timestamp runs, checkpoint/completion finalization overlap, bounded replay hash scratch/map parsing, and a bounded DAP pending-control fast path. Repeated semantic-operation text is interned only inside one 256-event batch and expands through the unchanged public encoder; oversized text and rounds fall back exactly. Sealed debugger pages retain one full semantic validation, then revalidate every bounded page read by exact Ring SHA-256, byte/event counts, opened/named identity, metadata, and completion pins. On Apple, one joined background raw `fsync` may checkpoint a 3 MiB prefix; finalization joins it inside the authoritative verifier while hidden-completion staging proceeds independently, then physically syncs and publishes the completion only after verified journal readback. The v2 harness builds, creates a sealed content-addressed private copy of every reviewed producer/workload and both binaries, re-executes all lanes plus consolidation from that copy, and revalidates the frozen original source and private guards afterward; it then binds the nine-lane manifest, toolchain/protocol/workload identity, raw timings, recomputed metrics, host health, and every expected event/kind/effect/output. All lanes require exactly 60 retained pairs after three warmups; the 14 historical numeric ceilings and complete fixed-gate policy are immutable digest-pinned inputs that candidate runs cannot create, loosen, or repoint. The ninth lane compares same-source default journal-off and compile-time no-journal releases with distinct artifacts/equal stdout/zero journal and strict `<1%` median/p95; 59 adversarial tests pass | **Release blocker** — `benchmarks/runtime-tracing/results/summary.md` is the sole complete-suite verdict. The fourth complete repaired-source matrix (`1296e936…`) passes all 5 fixed gates but only 11/14 preserved budgets: DAP p95 is +7.93% against 1.7%, debug-web +4.24% against 1.8%, and model-seam +17.59% against 13.3%. Candidate repairs remove a redundant DAP-only watchdog, bound its transcript and exactly-once cleanup, execute from the private evidence snapshot, reduce sealed-page validation from repeated JSON/chain parsing to exact bounded digest verification, and intern bounded semantic-operation batch strings while preserving bytes, timestamps, FIFO, chain, quota, and fallback behavior. Focused 38/38 journal, 9/9 audit, 5/5 no-journal, 37/37 debug-web, 19/19 runtime DAP, and 7/7 DAP protocol gates pass with independent no-P0/P1/P2 runtime review; one new complete exact-source matrix remains required. Controlled-host repeatability and multi-platform matrices remain open |

**D147 Unix journal-lifecycle addendum (bounded, not a release waiver).**
`sema debug anchor` now revalidates a terminal run and publishes a deterministic,
create-only HMAC-SHA-256 identity into an owner-only directory outside the
project. `sema debug lifecycle` previews by default and, only with `--apply`,
uses an exclusive store lock plus per-run writer leases to move expired anchored
runs and aged unanchored orphans into an authenticated recoverable quarantine;
`sema debug recover` verifies before restoration, and purge waits for a bounded
grace. Descriptor-relative no-follow deletion is entry/depth bounded, rejects
cross-device or changed directory identities, and does not follow leaf symlinks.
Six focused lifecycle/security tests and a real CLI anchor/preview smoke are
green on native macOS arm64. This is symmetric authentication, not an
asymmetric signature, trusted timestamp, non-repudiation, WORM storage,
automatic scheduler, key-custody qualification, Windows ACL evidence, or
multi-platform release evidence.

Current evidence overrides the historical table details where they conflict: the
fifth v2 matrix is retained `FAIL` at 4/5 fixed gates and 12/14 budgets; active
v3 is integrated but has no qualifying matrix because its first controlled-host
preflight was `INVALID`. The final-source modular scientific shard passes 7/7
harness tests; its exact non-self-referential identities live in the retained
result and raw report rather than being copied into source documentation. Hosted
three-platform final-v2 evidence is still absent.

Known contradictions are release blockers, not documentation polish:

- `assure` now fails closed on errors and escaped control flow in tests and
  generated property cases, and reports unsupported generated parameter domains
  as zero-case failures instead of omitting them; it still does not verify the
  equation AST, shrink counterexamples, or produce proof evidence;
- the conformance inventory exists and validates, but its explicit catalog
  cannot yet detect a newly documented feature automatically, and only 2 of 59
  rows currently satisfies the shipping profile;
- debugger and post-mortem features described in LANGUAGE §5.26 still exceed
  the implemented post-mortem MVP;
- live journals detect same-length in-place mutation by comparing an in-memory
  SHA-256 of exact appended bytes with a final re-read. The self-contained
  per-record chain now has an explicit external HMAC anchor and recoverable
  retention lifecycle on supported Unix, but durable production authenticity
  still requires qualified key custody plus an immutable/independently
  witnessed store or asymmetric signature/trusted timestamp;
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
  identity issue. The native signature registry now drives static checking,
  reflected docs, and LSP completion; broader per-domain rows and a release-scale
  key/QQ matrix remain open.
- **Numerical truth:** one checked quotient/remainder primitive now covers
  ordinary code, VM fallback, and equations, including `i64::MIN % -1 == 0`;
  ordinary and equation integer arithmetic promote within the bounded exact
  domain, while explicitly fixed-width APIs retain overflow. `Approx` retains value, residual, convergence,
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
  `pow`/`fmod`/IEEE `remainder`/`nextafter`/`log(x, base)`, with scalar and
  trailing-axis NumPy-style broadcast, keyword/arity rejection, and typed
  `ShapeError`/`DomainError`/`DivisionByZero`. Checked-i64 `factorial`/`comb`/
  `perm`/`gcd`/`lcm`/`isqrt` fail loudly on overflow; scalar `floor`/`ceil`/
  `trunc`/ties-even `round` return checked integers while tensor forms remain
  `f64`. Python scalar/tensor oracle coverage is 12/12. The native-module
  signature registry drives static arity/domain/return/shape checking, reflected
  docs, and LSP completion. D99 broadcasting, D100–D101 reductions, and D102
  bool and complex tensors are landed, with bounded equation complex
  products/solve and an equation-only CSR slice; integer/device dtypes, runtime
  sparse storage, wider equation coverage, and reverse/tensor AD remain open.
- **Equation scientific-unary/AD slice:** one exact-arity canonical table now
  covers trig/inverse/hyperbolic, exp/log, sqrt/cbrt, abs/sign/recip/angles, and
  erf/erfc/gamma/lgamma. Numeric calls map across scalar, vector, and matrix
  values with shape preservation and indexed finite-to-non-finite
  `DomainError`; symbolic calls remain formal/exact. Forward AD implements the
  corresponding formulas including erf/erfc and matches symbolic behavior;
  gamma/lgamma return typed `NotDifferentiable`. The complete `sema-math`
  package and runtime equation integration pass; the required PyTorch 2.12.1
  gate classifies all 900 candidates and compares 744 value/first-derivative
  and 142 second-derivative cases with zero divergence. Public
  `jvp(target, tangent)` additionally matches 256 PyTorch float64 scalar/vector
  cases through one bounded forward lane. D120 adds bounded exact/f64/symbolic/
  container/rank-1/rank-2 rounding with conservative nondifferentiability for
  all five variable-dependent operations. Unicode/ndigits/wider rounding
  domains, VJP/reverse mode, batching, matrix/vector-variable and wider
  dtype/device coverage remain open.
- **Public finite complex, certified interval, and quaternion slices:** `complex` is a runtime value with mixed-real
  checked arithmetic, attributes, principal sqrt/exp/log/sin/cos/tan, signed-zero
  branch cuts, annotations, tagged JSON, and explicit unsupported bridge errors.
  Tree/VM parity and 320 seeded Python `cmath` cases are green. Public
  `quaternion` covers same-domain Hamilton arithmetic, conjugate/norm/inverse,
  normalization, vector rotation, and shortest slerp with annotations, codecs,
  registry metadata, and 320 seeded SymPy algebra/rotation cases. `Interval64`
  kernel proves outward arithmetic endpoints with exact rationals, certifies
  sqrt bounds by exact squaring, and bounds exp/log with rational series. It is
  now public as `interval(point)`/`interval(lo, hi)` with mixed-real arithmetic,
  exact-i32 powers, containment, annotations, tagged JSON/session transport,
  and registry metadata; 1,216 seeded Python results are enclosed with exact
  tree/VM endpoint parity. Quaternion scalar multiplication/powers/axis-angle
  construction, complex/interval/quaternion tensor-symbolic dispatch, a general
  interval/ball system, performance, and multi-platform qualification remain open.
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
  `0*ln(x)` retain their undefined factors. Ordinary and equation
  `Int`/BigInt/Decimal/QQ paths now use bounded exact arithmetic; exact
  rational source syntax currently requires promotion such as `sym(1) / 3`;
  ordinary elementary functions and `min`/`max` still have floating paths;
  bounded conditional QQ polynomial/rational-power integration, exact finite-point
  rational-function limits, and order-12 rational Taylor series are landed. The
  11,000-case SymPy gate has zero divergences. General assumptions,
  elementary/multivariate integration, transcendental/algebraic/complex/path limits,
  Laurent/Big-O series, complex/interval domains, and wider factorization remain open.
- **Proof slice:** `prove_identity(lhs, rhs)` normalizes the original equation
  AST into bounded checked-`i128` integer polynomials (degree 32, 10,000 nodes,
  4,096 terms, eight variables). An independent checker replays the full
  certificate; false claims return a checked bounded counterexample when found,
  and unsupported division/functions return `Unknown`. This kernel is
  deliberately not arbitrary-precision algebra or general SMT; a separate
  Z3 4.15.4 QF_LIA/QF_LRA adapter records negation-`unsat` only as
  `UnverifiedUnsat` integrity-bound solver evidence and matches 500 bounded
  CSPs. It cannot establish theorem truth without an independently checked
  proof object.
- **Agentic behavioral slice:** `examples/langgraph-orchestrator-worker` executes
  pinned LangGraph 1.2.9/langchain-core 1.4.9 and matches bounded fanout, retry
  rollback, checkpoint recovery, interrupt/resume, replay/fork, canonical
  events, and selective invalidation. The Quarks oracle executes pinned
  `RunService` through snapshot/restart/rehydration. Real providers, durable
  typed signals, calibrated performance, and broader workflows remain open.
- **Simulation parity slices:** `examples/os-simulator-world-model` defines a
  deterministic six-state/five-transition shell system. Unknown and high-risk
  actions fail closed, an eight-step bound converges to a five-step absorbing
  fixed point, and canonical outputs match the Python oracle, tree-walker, and
  VM exactly with unique run journals. `check`, strict run, silver assurance
  (2/2 tests and 1/1 property), and the native arm64 parity test passed.
  `examples/dentate-os-simulator` additionally matches 96/96 bounded M6 episodes
  against one real pinned upstream invocation in tree and VM, including a
  logical clock and 20 risk probes. These are strong fixtures, not a general
  interactive simulation/world-model contract.
- **Native boundary:** the C bridge no longer trusts a persistent
  `.sema/native` cache. Supported declaration-derived signatures compile one
  descriptor-bound source/header snapshot through a private 0700 directory,
  load and unlink the artifact on Unix, and reuse the handle only within that
  interpreter; prebuilt libraries require SHA-256. Discovery approval precedes
  toolchain I/O, preparation binds the direct macOS CLT compiler/linker/SDK/
  resource manifest, and execution binds the exact translation and artifact.
  Compiler children run with a cleared environment and bounded process group,
  CPU, memory, output, file size, and wall time. Mixed/defaulted/variadic or
  unsupported signatures fail before `unsafe` dispatch. Governed and DAP calls
  reject before discovery. Linux source compilation and all Windows C execution
  fail closed; signed Unix prebuilt dependencies remain in the host-loader TCB.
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
- **Native verification checkpoint:** the final-source full locked/offline Rust
  workspace/all-target suite passed with `/opt/homebrew/bin/cargo`,
  `RUSTC=/opt/homebrew/bin/rustc`, `RUSTDOC=/opt/homebrew/bin/rustdoc`, and an
  isolated target directory. It includes 218 runtime library tests, the W2 50k
  gate, the scientific oracles, agent/simulator ports, assurance 8/8, and the
  real Lean 4.10 kernel path. The all-target `real-model` build and focused
  feature tests also pass. A fresh Mach-O arm64 release, SHA-256
  `d1986f161d457da8257afab089b9b0a0f7e1c1480bbc157888647164beb39ebb`,
  passes the conditional TinyLlama Metal gate twice (5.756 s / 5.736 s) when
  host GPU access is allowed. Current source now checks Metal device
  enumeration before calling Candle's panic-prone constructor and falls back
  to CPU when a restricted launcher exposes no devices; a direct restricted
  CLI run and the manifest-bound offline E2E both pass. Cross-platform package
  lifecycle, wider benchmarks, and release publication remain open.
- **Current Linux source checkpoint:** the locked/offline workspace/all-target
  run passed 1,476 tests across 160 suites with strict scientific parity plus
  executable AutoGen 0.7.5 and LangGraph 1.2.9 oracles. Fresh release binary
  SHA-256
  `f8c3cda12551108cc8435c8eef972848ec2954d7d924fdbbb3dbd8eaf4d77094`
  passed all 36 isolated release examples (35 executions and the required
  fail-closed Linux C-source rejection). The strict scientific release gate,
  portable CPU `real-model` build, reviewed cargo-dist security gate, and
  three-target cargo-dist plan also passed. Local Linux x86_64 cargo-dist CLI
  and LSP archives verified their recorded checksums; the packaged CLI passed
  isolated digest/install/version/check/strict-run/replay validation and the
  source installer passed its transactional lifecycle. All three Python
  candidates passed safe source rebuild, direct/rebuilt wheel equivalence, and
  clean CPython 3.12.12 install/import/console validation. The performance v3
  harness passed 114/114 tests but remains correctly at 0/2 controlled matrices.
  The debugger UI integrity suite passed 18/18; the real-browser lane remained
  unavailable in this container. Generated reference freshness passed against
  the packaged CLI, but a full docs-site rebuild remains blocked because
  `package-lock.json` omits peer lock records required by `npm ci`; Cortex
  governance denied an unapproved package-manager lock rewrite.
  Dentate and Quarks upstream parity used explicit developer
  allow-missing overrides because the private pinned checkouts were unavailable;
  they remain open release gates and this checkpoint is not promoted to final
  release evidence. Unsigned publication is restricted to explicit
  `vX.Y.Z-preview.N` tags before upload; the reviewed security gate binds that
  guard. This closes accidental unsigned-stable publication, not signing,
  notarization, or provenance.
- **Compile-time journal-free checkpoint:** the profile executes tree/VM
  semantics with truthful CLI reporting and no `.sema` tree. Five focused
  regressions cover debug/replay, load failure, persistent revert, and
  isolated-agent pre-work denial. The retained pre-current-repair same-source
  comparison binds both binaries and passes strict `<1%` gates at -8.70%
  median / -7.79% p95 on native arm64; a current-source complete rerun and
  other supported targets remain open.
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
  The bounded asynchronous writer retains one physical line per event, caps
  pipeline-wide owned bodies at 8 MiB, batches 256 mixed static/dynamic
  non-live events using compact owned-body indices, and uses explicit live
  flush barriers plus deterministic stop/join. Fixed-shape observe/model
  effects and semantic-operation records preserve exact public bytes, order,
  producer timestamps, counts, and hash chains.
  The current harness requires the exact nine-lane manifest, binds binary/
  toolchain/source/protocol/workload/host identities, validates every expected
  event, and recomputes every metric from exact raw timings. All lanes use exact
  60/3 retained sampling; both the 14-rule budget and complete fixed-gate policy
  are immutable inputs. Its same-source default/no-journal lane binds both
  artifact identities and retains strict `<1%` median/p95 gates; 42 adversarial
  tests pass. `benchmarks/runtime-tracing/results/summary.md` is the sole
  complete-suite verdict and carries its own exact binary/source/protocol/
  workload identities. The first fresh current-source matrix (binary
  `df78b964…`, recorded 2026-07-12T02:36:49Z) passed all 5 immutable fixed
  gates and 12/14 historical budgets but failed model-seam p95 at +21.68%
  against 13.3% and replay p95 at +86.69% against 83.1%. The next complete
  repaired-source matrix (binary `9211cf72…`, recorded
  2026-07-12T03:32:32Z) again passed all 5 fixed gates but only 11/14 budgets:
  DAP p95 was +3.28% against 1.7%, model-seam p95 +14.96% against 13.3%, and
  replay p95 +103.37% against 83.1%. Both failures remain retained.
  Subsequent repairs preserve the finalization overlap, parse top-level replay
  events directly into bounded ordered maps, and use a bounded atomic DAP
  pending-control signal so passive statement hooks avoid empty channel polls.
  Independent review found and repaired one malformed-non-object error-
  classification regression and then reported no remaining P0/P1/P2. A fresh
  native-arm64 binary (`7509cb52…`) passed isolated 60/3 diagnostics at DAP
  +0.004%, model +11.03%, and replay +80.33% p95, but those selective lanes are
  attribution only. Only a new complete exact-source matrix can promote the
  repaired source. That next complete matrix (binary `f6adee4d…`, recorded
  2026-07-12T04:14:47Z) closes all 14 preserved budgets and the earlier
  DAP/model/replay failures, but remains `FAIL` at 4/5 fixed gates because
  event-standard p95 is +7.97% against strict `<5%`. Its Standard and Audit
  arms retain the same 24,005-event/5.294 MB chained artifact shape; Audit
  passes while Standard's lower off-arm shoulder exposes the residual Apple
  finalization tail. This third failure is also retained. The subsequent
  repair transfers the optional checkpoint join into the authoritative
  verifier before sync/identity/readback so hidden-completion preparation can
  overlap it, while publication remains behind both. It also run-length encodes
  only adjacent equal observation timestamps inside the existing 256-boundary
  cap and expands them through the same public encoder with cached exact
  timestamp ASCII. The fourth complete matrix (`1296e936…`, recorded
  2026-07-12T05:14:29Z) closes all 5 fixed gates but retains DAP, debug-web, and
  model-seam historical p95 failures at +7.93%, +4.24%, and +17.59%.
  The fifth complete v2 matrix (`888abffa…`, recorded
  2026-07-12T06:33:20Z) remains immutable `FAIL` evidence: fixed gates are 4/5
  because event-dense Standard p95 is +11.98% against `<5%`; historical budgets
  are 12/14 because debug-web p95 is +10.07% against 1.8% and model-seam p95 is
  +14.55% against 13.3%. This is not regraded. Active immutable policy v3
  (`sha256:d60c66a…`) is integrated through a separate ten-lane runner and a
  reviewed producer identity (`e97bf5bf…`) plus runner identity
  (`7afbb508…`). Every attempt is retained under
  `.sema/raw-v3/<attempt>/results` with `attempt.json` binding policy, runner,
  snapshot, artifacts, exit/status, and cold-start identity; the chronological
  first two complete matrices qualify, never a best-of-N selection. All 114
  harness tests pass with one expected filesystem skip; malformed evidence,
  mutable inputs, self-grading files, symlinks, overwritten artifacts, and
  post-run snapshot drift fail closed. Seven historical attempt directories are
  four logs-only and three empty. Both actual preflights are `INVALID`; the
  current host remains in Automatic power mode with load/core above 0.10, so
  timing lanes correctly did not run. Policy v3 remains `PENDING` at 0/2
  complete distinct cold-start matrices. Controlled-host repeatability and
  supported platforms remain stop-ships
  rather than being hidden by selective reruns. Abrupt termination now fails closed:
  only a privately staged,
  synced, atomically published completion seal can promote a run to terminal
  replay evidence. The manifest independently binds the journal level;
  standard/audit outcome, status, and finish time are derived from the sealed
  terminal record, while minimal/off seals explicitly report an unrecorded
  outcome and remain non-replayable. Finalization closes the producer sink,
  rejected late writes become sticky typed errors, and a failed directory sync
  rolls the seal back and syncs that removal. Replay, lifecycle, and every
  sealed event page revalidate the exact sealed length, digest, event count,
  final chain hash, and named-file identity at use time. A sealed page is
  collected directly from that one exact full scan under the retained
  descriptor; it never reopens or rereads a projection that could be swapped
  and restored between validations. Replay-digest v2 encodes nested dictionary
  keys with the public typed-map-v2 key codec, preventing string/integer/boolean
  key collisions; completion root and both pin objects reject unknown fields.
  Unix and Windows use stable file identities (Windows reparse points fail
  closed); other targets reject evidence inspection. `--latest` selects the
  newest claimed-complete run deterministically, fails on corruption there,
  and never lets an older corrupt candidate block a newer valid run. A real
  killed-process integration test proves an unsealed
  valid journal prefix remains directly inspectable but is excluded from
  `--latest` and rejected before replay executes fresh code; corrupt seals are
  typed failures. D147 supplies bounded Unix retention, orphan quarantine,
  recovery, and delayed purge; production scheduling, key custody, WORM/witness
  integration, Windows semantics, and wider platform qualification remain open.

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

- **Language matrix:** schema-v1 `impl/conformance.json` maps 59 required
  families across lexer/parser/AST/runtime/checker/grammar/tree-sitter/TextMate/
  LSP/tests/release evidence; the fail-closed validator and focused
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
- tracing disabled overhead is below 1%; the event-dense standard `<5% p95`
  and kernel-standard `<5% p95` gates remain binding at exact 60/3 sampling,
  with exact observation-count checks; and debug
  overhead is reported rather than hidden.
  The current attribution repair coalesces only the internal producer item for
  an `observe.record` boundary, then expands it to the same two public records
  and hashes each independently. Reused one-shot hash input and a prevalidated
  static writer path retain producer timestamps, quota gaps, live barriers,
  full readback, and durable completion seals. Exact isolated 60/3 diagnostics
  remain attribution only; the retained complete matrix and its successor are
  the only release verdicts.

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
$a=(a//b)b+(a\bmod b)$ for every nonzero divisor. The gate binds the Python
oracle machine architecture to the compiled Sema test architecture before
accepting floating-point evidence; cross-architecture runs fail explicitly
because platform `libm` results may differ by an ULP. Scientific qualifying
evidence separately validates the CPU type in Mach-O, ELF, and PE headers, not
only the container magic or host label.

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

The implemented ordinary-`math`, tensor, linalg, equation-unary, conditional
calculus, and forward-AD slices are listed in §2. They cover shape-preserving
unary dispatch, D99 trailing-axis broadcast, D100–D102 reductions/bool tensors,
indexed domain errors, checked-i64 helpers, formal symbolic mapping, ASCII
`jacobian(expr)`/`hessian(expr)` lowering, D103 dense-real linalg, and bounded
forward derivatives. D120 additionally covers bounded equation rounding across
exact/f64/symbolic/container/rank-1/rank-2 lanes. Complex/integer/sparse/device
tensor dispatch, Unicode/ndigits/wider rounding domains, gamma/lgamma derivatives, reverse/tensor AD, general CAS,
broader linalg/numerics, and wider proof-adapter profiles remain release-blocking.

Runtime dispatch is not sufficient language support. The native-module
signature registry now feeds the typechecker, reflected documentation, and LSP;
broaden its per-domain rows and keep arity, input domains, return/evidence type,
shape behavior, and availability synchronized with runtime dispatch.

Gates:

- every row required by the advertised profile in `SCIENTIFIC-COMPUTING.md` is
  green for domain, shape/dtype/device, errors, evidence, oracle, performance,
  platform, and external-adapter trust;
- generated native signatures exactly match runtime dispatch and drive clean
  positive/negative typecheck, reflected-doc, and LSP completion fixtures;
- 11,000 exact cases match SymPy 1.14.0: the prior 10,000 `ZZ`/`QQ` polynomial
  corpus, including 2,500 factor structures and 1,250 repeated roots, plus 500
  rational-function limits and 500 Taylor series;
- the upstream-first PyTorch 2.12.1 gate classifies all 900 candidates and
  compares 744 value/first-derivative plus 142 second-derivative cases; a second
  public-JVP gate matches 256 scalar/vector cases;
- 250 SciPy integration cases include 200 accepted and 50 honestly
  non-converged cases, and 60 non-stiff RK45 systems match 90 components;
- 1,000 conditioned matrices up to 16×16 satisfy normalized residual ≤ 1e-10
  when accepted; singular/ill-conditioned inputs are classified;
- zero untyped `NaN`/`inf`, panics, or stripped `Approx` records.

### W4 — Trusted theorem/solver boundary

Start with named decidable fragments, not a universal `theorem` keyword.

1. Define `Proved(proof_ref) | Disproved(counterexample) | Unknown(reason)`.
2. Implement a small proof checker for exact polynomial identities and
   arithmetic rewrites. The producer and checker are separate modules.
3. The bounded finite-CSP certificate/model-ordering slice is landed and matches
   500 seeded cases; widen its domains and adversarial corpus.
4. The pinned Z3 4.15.4 adapter reports selected QF_LIA/QF_LRA negations as
   `UnverifiedUnsat`, replays integrity-bound solver evidence, rejects
   corruption, and preserves `unknown`; it must not produce `Proved` until an
   independently checked proof object exists.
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

The bounded AutoGen arithmetic fixture is complete: one Python process imports
and executes official `autogen-agentchat`/`autogen-core`/`autogen-ext` 0.7.5
with real `AssistantAgent` and `SelectorGroupChat` objects, a deterministic
scripted selector/model, and exact `save_state`/`load_state`/`reset` calls. Six
inputs cover every signed floor-division quadrant, zero, and typed division by
zero; Sema's midpoint crosses a validated JSON encode/decode boundary and its
reset transitions from completed used state. Uninterrupted, midpoint-resumed,
and reset transcripts match Sema tree and VM exactly under observed
three-message/two-model-call bounds. This is an executable orchestration/state
parity slice, not live-provider quality evidence.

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

Dentate's deterministic M6 materializer is now the second completed bounded
port: four scenarios × seeds `0..7` × solve/recovery/negative modes produce
96/96 exact tree/VM episodes against one real pinned upstream invocation. The
gate covers VFS digests, commands, stdout/stderr, checker details, ChatML roles,
reward (`1/1/0`), stream order, an injected logical clock, and 20 risk probes.
Hidden/private state, branching/shrinking, debugger projection, and interactive
environment APIs remain open before a general world-model claim.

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
- no qualified immutable/witnessed or asymmetric-signature anchor for durable
  post-process journal authenticity beyond D147's explicit external HMAC record;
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
| `proof_constraint_parity` | Z3/SMT-LIB | finite models, checked counterexamples, unverified `unsat` reports with provenance evidence, `unknown` |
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
