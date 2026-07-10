# Sema Open Questions and Review-Gate Rulings

> Status: review-gate recovery artifact, 2026-07-07.
> Scope: consolidates the open questions scattered across the Sema corpus into
> one gate record. The source design docs remain authoritative for their local
> mechanics; this file is authoritative for ruling status, phase ownership, and
> weakened-claim policy.

## 1. Ruling Vocabulary

| Status | Meaning |
|---|---|
| Decided | The corpus has enough evidence to choose a default. Implementation may proceed, and rejected alternatives stay documented. |
| Prototype-gated | The direction is chosen, but a small empirical spike must set thresholds or prove feasibility before the dependent phase freezes. |
| Research-gated | The claim is not solved science. Shipping is allowed only with a weaker guarantee label or explicit deferral. |
| Deferred | Not required for the next phase. Keep the question visible, but do not let it block earlier work. |

## 2. Executive Rulings

1. **Keep the Sema bet, but weaken all statistical language unless a calibration
   certificate and active monitor exist.** `statistical(alpha)` is a typed
   obligation, not a proof. Without an active input-stream monitor it decays to
   `best_effort`. This follows the guarantee-map rule in
   [THEORY.md](./THEORY.md) and the monitor evidence in
   [research/05](./research/05-pl-theory-guarantees.md).
2. **Threshold-at-decision is the v0.1 semantics for graded truth.** `~=` and
   `semantics(...)` produce scores/verdicts. Branching requires an explicit
   threshold or named judge policy. Scallop-style provenance semirings are
   deferred behind a `graded`-region research track.
3. **Governance ships before agency.** `policy`, taint, the execution journal,
   and contract gates form M1.0. `simulate` and self-healing synthesis cannot
   ship first, because that repeats the harness-gravity failure called out in
   [VISION.md](./VISION.md).
4. **The Phase-0 wedge must stay honest.** Python/npm libraries may expose
   embeddings, graded similarity, resident-model scheduling, journaling, and
   diagnostics. They must not advertise non-bypassable contracts or policies.
5. **Self-healing is supervision-scoped and restart/degrade-first.** Patch
   synthesis is Phase 2, behind replay, deterministic verification, policy, and
   canary rollout. Heal-on-drift remains research-gated because feedback loops
   shift the calibrated distribution.
6. **Interop uses coarse effects plus hard isolation at the boundary.** Inline
   Python/JS is for trusted dependencies only. Generated or untrusted foreign
   code runs in an isolated worker or component tier, not inside the main
   process.
7. **Open questions are not a parking lot.** Each unresolved item below either
   blocks a phase freeze, causes a weakened claim, or is explicitly deferred.

## 3. Consolidated Inventory

| ID | Sources | Question | Ruling | Action |
|---|---|---|---|---|
| OQ-01 | VISION Q1, THEORY Q3, RUNTIME Q10-Q11, TOOLCHAIN Q4 | What is `monitor`'s quantitative design? | Prototype-gated. Default to sketch-based profiles plus anytime-valid e-process/martingale alarms and three-valued verdicts. | Phase 0 spike defines score functions, sketches, burn-in protocol, and artifact format. Phase 1 may ship warn/degrade only. |
| OQ-02 | VISION Q2, LANGUAGE Q2, INTEROP Q6 | How does graded truth enter control flow? | Decided for v0.1: threshold-at-decision. | `Sim`/verdict values refuse implicit boolification. Foreign SDKs should expose `Graded.at_threshold(...)`, not raw bool conversion. |
| OQ-03 | LANGUAGE Q3, THEORY Q1 | What is the metatheory for `statistical(alpha)` in gradual verification? | Research-gated. | Do not strengthen statistical claims in Phase 2 unless a paper-grade soundness/blame argument exists. Until then, labels are calibrated empirical obligations. |
| OQ-04 | LANGUAGE Q4, THEORY Q2, RUNTIME Q4-Q5 | Are conformal guarantees valid under self-healing feedback? | Research-gated. | Every heal/degrade is a changepoint that invalidates affected calibration until burn-in passes. Heal-on-drift beyond warn/degrade is Phase 2+ only. |
| OQ-05 | VISION Q3, research/01, TOOLCHAIN Q4 | How do reference distributions exist without hand-authored ground truth? | Prototype-gated. | Use a layered source: deterministic contracts first, generated properties second, VERTEX-style teacher-forced channel scoring third, statistical baselines last. Missing reference data yields amber, never green. |
| OQ-06 | VISION Q4, GOVERNANCE Q6, INTEROP Q2 | How precise can FFI effects be? | Prototype-gated with a conservative default. | v0.1 uses declared coarse foreign capabilities plus worker-level sandboxing. Fine-grained inferred effects are optional future metadata, not a guarantee. |
| OQ-07 | VISION Q5, LANGUAGE Q5, RUNTIME Q2 | Which embedding/judge models define `~=` and `monitor`? | Prototype-gated. | Phase 0 runs static-embedder vs small-transformer equality evals. Artifacts pin model id, calibration set, threshold, and kernel. |
| OQ-08 | VISION Q6, LANGUAGE Q1, TOOLCHAIN Q7 | What is the keyword budget? | Prototype-gated, with a strict default. | Reserve only soft keywords needed for non-bypassable semantics. SymbolicAI's large verb catalog stays stdlib. `simulate`, `monitor`, and `ported`/`absorb` require target-user testing before freeze. |
| OQ-09 | VISION Q7, ROADMAP Q4, TOOLCHAIN D12 | What launch fluency target is enough? | Prototype-gated, target selected now. | Phase 1 entry target: 99% parse-valid under grammar-constrained emission, at least 70% pass@1 on deterministic tutorial tasks, at least 80% pass@5 after compiler-guided repair. The model basket refreshes at each phase gate. |
| OQ-10 | VISION Q8, RUNTIME Q7, GOVERNANCE Q7 | How does Sema static confinement compose with AION's dynamic broker? | Deferred to Phase 4, direction chosen. | Compiler emits signed manifests; AION broker enforces at runtime. Double checks are diagnostic/audit, not independent policy languages. |
| OQ-11 | VISION Q9 | Does Sema need UI/interaction constructs? | Deferred, current answer no. | GenUI and context apps stay substrate/tooling territory unless a Phase 4 AION use case proves a language-level need. |
| OQ-12 | RUNTIME Q1 | Is Cranelift viable for the `sema` dialect dev tier? | Prototype-gated. | Phase 0 lower a representative `sema` dialect subset to Cranelift and LLVM from one mid-level IR. If not viable, use LLVM -O0 for dev/heal. |
| OQ-13 | RUNTIME Q3 | How deep can VRAM governance go on Metal/Vulkan? | Deferred for v0.1, prototype-gated for embedded. | Linux/CUDA-style governance is the strong profile. Metal/Vulkan are best-effort residency profiles until measured. |
| OQ-14 | RUNTIME Q6/Q9, research/11 Q1-Q4 | What are SMG memory, privacy, and L3 engine limits? | Prototype-gated. | Admission policy embeds only values that flow through semantic operators/contracts/monitors; all deeper embeddings are evictable caches; retention is policy-governed. Benchmark semi-naive Datalog before adopting differential dataflow. |
| OQ-15 | RUNTIME Q8 | ExecuTorch or GGML for the smallest profile? | Deferred to Phase 3 entry. | Keep the engine trait neutral. Choose after a Cortex-M/robotics spike that measures model-swapping and AOT delegate friction. |
| OQ-16 | RUNTIME Q12 | What makes a hard-real-time lane honest? | Deferred to embedded profile. | Default runtime only claims bounded-tail best effort. Phase 3 must specify PREEMPT_RT/isolcpus/mlock/priority-inheritance checks before "hard RT" appears in docs. |
| OQ-17 | LANGUAGE Q6, THEORY Q7, TOOLCHAIN Q1, INTEROP Q4 | What mutation thresholds gate green? | Prototype-gated. | Start with assurance grades `bronze/silver/gold` as policy names, not fixed percentages. Phase 0 measures mutant cost and kill density; Phase 1 freezes thresholds. |
| OQ-18 | LANGUAGE Q7-Q8, THEORY Q4, INTEROP Q5 | How much constrained decoding should Sema use? | Prototype-gated. | Two-phase generation remains default: unconstrained reasoning, constrained emission. Type/contract-constrained decoding is allowed only if the benchmark shows lower rejection without reasoning loss. |
| OQ-19 | LANGUAGE Q9, THEORY Q6 | What is the effect-operation vocabulary? | Prototype-gated. | Freeze after reading the missing LMPL/SPLASH algebraic-effects-for-LLMs source and cross-checking against `policy`, interop, and runtime lanes. |
| OQ-20 | GOVERNANCE Q1 | Can closure authority sets be carried cheaply? | Prototype-gated. | Microbenchmark value layout and escape analysis before v0.1. If expensive, authority sets attach to callable objects only at policy boundaries. |
| OQ-21 | GOVERNANCE Q2, TOOLCHAIN Q3 | What endorses `untrusted` into `validated` or `trusted`? | Prototype-gated. | Define sink classes and verifier calibration artifacts together. Default: only deterministic contracts or human/package trust can produce `trusted`; L2 verifiers produce `validated` with error bounds. |
| OQ-22 | GOVERNANCE Q3 | What is macOS's strong confinement story? | Deferred with weakened claim. | macOS dev profile is not a strong cell unless a viable sandbox replacement exists. Generated foreign code defaults to WASM/component isolation. |
| OQ-23 | GOVERNANCE Q4 | Are policy queries with taint and budgets still decidable? | Prototype-gated. | Keep Cedar-shaped policy total and recursion-free; model consumable budgets in a bounded fragment. SMT use is advisory unless the fragment is proven. |
| OQ-24 | GOVERNANCE Q5, INTEROP Q8 | Who owns registry trust, revocation, and foreign-payload verification? | Prototype-gated before Phase 1 package surfaces; ecosystem economics deferred. | Phase 1 must define registry ownership, compromised-signer/OIDC recovery, malicious-operator threat model, revocation, model-registry poisoning response, and TUF-style threshold metadata plus Sigstore transparency. Ecosystem funding remains a Phase 2 exit review. |
| OQ-25 | INTEROP Q1/Q7/Q9, ROADMAP Q5 | How fast do Python free-threading, Bun FFI, and bridge maintenance costs move? | Prototype-gated by telemetry-free measurements. | Track wheel download splits, CI wall-clock/cost, and maintainer lanes. Do not green-light v0.2 bridge surfaces without the staffing model. |
| OQ-26 | TOOLCHAIN Q2/Q5/Q6 | Semantic-hash normalization, concolic scalability, grammar single-sourcing. | Prototype-gated. | Phase 0 owns semantic-hash spec and grammar generator decision. Phase 1 concolic budgets freeze only after representative circuit benchmarks. |
| OQ-27 | ROADMAP Q1/Q3 | How is Phase 2 scope cut, and how much Phase 1 design overlaps Phase 0? | Decided as process. | Subtraction test outranks all Phase 2 features. Phase 1 design work may run during Phase 0, but implementation cannot claim Phase 1 completion until P0 spikes close. |
| OQ-28 | ROADMAP Q2 | How is the drift-warning meta-metric measured? | Prototype-gated. | Count external reliability machinery by capability inventory, not raw LoC alone: hooks/gates/context builders/repair loops outside Sema vs native constructs inside Sema. |
| OQ-29 | LANGUAGE D17, SYNTAX §4 | How far should custom operator tokens go? | Split ruling. Existing-token overloads are accepted now; arbitrary custom tokens are prototype-gated. | Phase 0 grammar/user-test spike validates precedence classes, Unicode/operator-token policy, formatter behavior, and LLM constrained-emission reliability before freezing custom-token syntax. |
| OQ-30 | INTEROP D16, LANGUAGE D18, SYNTAX §7 | What is the final bridge authoring surface for Python/TS/C? | Prototype-gated. Default now: normal native files plus Sema `bridge` declarations; inline `begin`/`end` blocks are small glue; double-extension bridge files are allowed but secondary. | Phase 0 user testing and parser spike validate `bridge <mode> <name> from <path>`, inline raw-block termination, source maps, stack traces, and host-tooling behavior over `examples/hybrid-interop`. |
| OQ-31 | LANGUAGE §3.4, SYNTAX §2 | How broad should holistic `sem` descriptors be? | Split ruling. Field/struct/function/operator/bridge descriptors are accepted; protected-class or sensitive demographic inference is policy-gated and cannot be an ambient validator. | Phase 0 spec-harness fixtures must test descriptor propagation into canonical flattening, diagnostics, repair context, and sensitive-inference policy denial. |
| OQ-32 | LANGUAGE D19, LANGUAGE §5.13, SYNTAX §12 | What exact pattern and interpolation grammar should freeze for v0.1? | Prototype-gated. Direction accepted: `f"..."`, `re"..."`, `sql"..."`, `match`, typed captures, and `validate` boundaries; exact regex capture type syntax, SQL dialect typing, formatter behavior, and LLM emission reliability need a spike. | Phase 0 grammar/spec fixtures validate multiline interpolation, brace escaping, typed regex captures, wildcard-case diagnostics, SQL parameter binding, SQL AST normalization, and `db.read`/`db.write`/`db.schema` effect inference. |
| OQ-33 | LANGUAGE D20, LANGUAGE §5.14, SYNTAX §13 | What template/context grammar should freeze for v0.1? | Prototype-gated. Direction accepted: `template`, role blocks, `text`, `Prompt[T]`, `context`, slots, and state transitions. Exact raw-text delimiters, token accounting, provider role lowering, retained-context policy, and LLM constrained-emission reliability need a spike. | Phase 0 grammar/spec fixtures validate role ordering, placeholder typing, untrusted role-injection denial, token-budget diagnostics, slot replace/append/drop diffs, context transition errors, and `use template`/`use context` cache keys over `examples/semantic-library`. |
| OQ-34 | LANGUAGE D21, SYNTAX §6/§7/§17 | Which compact group forms should freeze for v0.1? | Prototype-gated. Direction accepted: policy `allow:` / `forbid cap:` blocks, grouped `examples:`, and bridge `expose:` blocks. They must desugar to the same canonical AST as repeated one-line declarations. | Phase 0 grammar/spec fixtures validate formatter round trips, per-item diagnostics, canonical AST equality, comments inside groups, `except` rows, and LLM constrained-emission reliability over all `examples/*/src/policies.sema` plus `examples/hybrid-interop/src/bridges.sema`. |
| OQ-35 | LANGUAGE D22, LANGUAGE §5.15, SYNTAX §14 | What exact config/DI surface should freeze for v0.1? | Prototype-gated. Direction accepted: native `args`, `config`, `container`, `component`, `provide`, and `inject`; typed config sources; source provenance; lifetimes; and model-parameter injection. Exact nested config grammar, override path syntax, secret handling, lifecycle names, plugin loading, and config reload semantics need a spike. | Phase 0 grammar/spec fixtures validate CLI parsing/help generation, YAML/env/CLI precedence, validation provenance, redaction, missing/ambiguous provider diagnostics, singleton-to-scoped lifetime rejection, model sampling config injection, and constrained-emission reliability over `examples/finops-ledger/src/config.sema`. |
| OQ-36 | LANGUAGE D23, LANGUAGE §5.16, SYNTAX §15 | What exact tap collector surface should freeze for v0.1? | Prototype-gated. Direction accepted: native `collector` declarations, reserved `|>` tap pipe, bounded modes (`series`, `histogram`, `stack`, `set`, `counts`, `bag`, `last`), and policy-visible `observe.record`/`observe.export`. Exact label syntax, shape typing, retention defaults, strict failure behavior, exporter interface, and LLM constrained-emission reliability need a spike. | Phase 0 grammar/spec fixtures validate left-value type preservation, collector type mismatch diagnostics, non-overloadability of `|>`, bounded retention, dropped-sample events, stack shape checks, exporter policy denial, and replay/export behavior over `examples/finops-ledger/src/metrics.sema` and `src/reconcile.sema`. |
| OQ-37 | LANGUAGE D24, LANGUAGE §5.17, SYNTAX §16 | What exact native parallelism surface should freeze for v0.1? | Resolved: one contextual `parallel` construct covers comprehensions, map/filter/find/any/all/reduce/stream operations, typed `=>` lambdas, worker profiles, deterministic merge defaults, and structured cancellation. The redundant `par` alias is removed. Reducer-law proofs and model-batching refinements remain implementation work, not syntax questions. | Grammar/spec fixtures validate type/effect union, immutable capture rejection, deterministic ordered merge, unordered constraints, `on_error` modes, worker auto defaults, cancellation inheritance, collector propagation, model batching, and constrained-emission reliability over the finops, crisis, and trial examples. |
| OQ-38 | LANGUAGE Q10, LANGUAGE §3.1 | Do generators/`yield` earn a construct? | **Resolved by D39 (LANGUAGE §5.25).** `stream def` + `yield` are grammar; the deferral's objections are answered structurally — stream values are affine scoped resources (no frame outlives its scope) and pulls are data-ordered under structured concurrency (effects journal in pull order, replay deterministic; RUNTIME §6.3). | Residual topology/event-time questions moved to OQ-42. |
| OQ-39 | LANGUAGE Q11, LANGUAGE §5.18 | What is the stable module ABI across editions and compiler versions? | Deferred; gates any pre-compiled package registry. LANGUAGE §5.18 fixes surface and resolution only. | Specify cross-edition linkage, `pub` contract hashing across compiler versions, and lockfile interaction before pre-compiled artifacts ship; until then the registry distributes source artifacts only. |
| OQ-40 | LANGUAGE Q12, LANGUAGE §5.17/§5.19 | Do dynamic subscription (`event.subscribe`) or typed `Channel[T]` earn a surface? | Deferred with reserved names. Both hide dataflow from the compiler, so v0.1 ships static `subscriber` declarations only. | Keep `event.subscribe` reserved and `Channel[T]` deliberately absent; revisit only on evidence that static subscribers are insufficient for real workloads. |
| OQ-41 | LANGUAGE Q13, LANGUAGE §5.22/§5.25 | Does structured decode need a streaming form (partial typed objects, repair mid-stream)? | **Partially resolved by D39.** `decode[Stream[U]]` (LANGUAGE §5.25) is the element-granular form: each element runs the full ladder independently as it completes; contract atomicity holds at element granularity. Still deferred: intra-element streaming (field-by-field partial objects — invariants cannot be checked on half-built values). | Revisit intra-element decode when the owned-engine constrained-decoding path is real. |
| OQ-42 | LANGUAGE Q16, LANGUAGE §5.25 | Do streams need event-time semantics, cross-stream joins, or fan-in/fan-out topology? | Deferred. §5.25 fixes one producer, one consumer, wall-clock pull order; grouping/sorting are bounded-scope by type rule. Watermarks/late-data policy (the Flink/Beam space), joins, and topology wait for real workloads; composition today is explicit services + events. Long-horizon replay retention for unbounded streams (pinned-source durability) is also unwritten. | Revisit with Phase-2 wire streaming; collect workload evidence from the example suite first. |
| OQ-43 | LANGUAGE Q17, LANGUAGE §5.26 | How deep does the debugging surface go? | Direction fixed by D40 (markers-not-effects, prompt-ready `DebugSnapshot`, taint-forked edits, pipeline drop provenance). Deferred: live interactive stepping across `service` boundaries (distributed-snapshot problem; post-mortem stitching via correlation ids already works), effectful watch expressions, and per-scope debug-taint granularity. | DAP v1 + replay cursors are the M1.2 deliverable (TOOLCHAIN §6.1); revisit the deferred items with v2 semantic stepping. |
| OQ-45 | LANGUAGE Q19, LANGUAGE §5.28 | How deep does symbolic mathematics go? | Direction fixed by D42 (numeric-with-provenance; `Approx[T]` honesty; one `equation` construct; atlas-normed notation with typed NotImplemented for kernel-less operators). Deferred: CAS simplification/exact rationals, SMT discharge of quantifiers over unbounded domains (would join the §5.7 evidence engine), units/dimensional analysis, further kernels (eigen/SVD/FFT/transforms/sparse). | Collect demand from the robotics/dynamics validation apps; revisit post-v1. |
| OQ-44 | LANGUAGE Q18, LANGUAGE §5.27 | How deep do `Secret[T]` and masking go? | Direction fixed by D41 (two-tier default-on masking; disabling = journaled policy grant; sinks = journal projections, RUNTIME §6.5). Deferred: secret-taint propagation through derived values (does `f"{token}"` stay secret? — joins §3.5 lattice + GOVERNANCE declassification), per-sink disclosure granularity, scrubber pattern-set versioning, and sampling strategy under rate budgets (head vs tail changes surviving evidence). | Sound tier + defaults are M1.1; revisit propagation depth with the GOVERNANCE declassification work; keep deterministic per-namespace budgets until sampling evidence exists. |

| OQ-46 | LANGUAGE §5.54, RUNTIME RT-16, GOVERNANCE G-15 | Does multi-agent orchestration need its own graph/role/mailbox language? | **Resolved.** Add only soft `agent` and `circuit`; ordinary SEMA value/control flow defines topology, typed values/artifacts/events define handoff, and agents are circuit-scoped. | Keep `role`, `handoff`, `node`, `team`, general channels, and mailboxes out of v1. |
| OQ-47 | LANGUAGE §5.23/§5.54, GOVERNANCE G-15 | When may generated executable agents run? | **Resolved.** General `Code[T]` admission validates a fully typed declaration and explicit effect ceiling; `Code[Agent[I,O]]` additionally requires an `AgentEnvelope`, pins `agent-sandbox`, and needs both `code.exec` and `agent.spawn` at execution. Admission reaches at most `validated`. | Keep the envelope monotonic, preserve the sealed-root meet, and retain fail-closed denial for wildcard rows, unknown models/tools, missing bounds, or either missing execution grant. |
| OQ-48 | LANGUAGE §5.54, RUNTIME §6.7/RT-17, TOOLCHAIN §9 | Does circuit topology need visualization syntax or a separate CLI? | **Resolved.** No. The runtime derives fork/merge/decision/gate nodes from ordinary SEMA and emits one neutral observation ABI. Existing Cortex task-watch/Control surfaces render it; OMP may consume it through a thin hook adapter. | Keep viewers read-only, redaction-safe, and versioned; never let a viewer or OMP plugin become a scheduler or authority source. |

## 4. Immediate Doc Refinements Accepted

1. Add this consolidated question record to the reading order and point phase
   gates at it.
2. Add an implementation plan that turns [ROADMAP.md](./ROADMAP.md) into a
   build program with workstreams, artifacts, and phase-exit checks.
3. Add a review report for the interrupted review gate.
4. Keep all existing local open-question lists in place, but treat this file as
   the status table for their current rulings.

## 5. Remaining Amber Items

These are the items most likely to change the language shape:

1. `monitor` score and burn-in design (OQ-01/OQ-04/OQ-05).
2. FFI confinement ceiling, especially Python inline vs isolated defaults
   (OQ-06).
3. Default `~=` calibration and model tiers (OQ-07).
4. Keyword outcomes for `simulate`, `monitor`, and `ported`/`absorb`
   (OQ-08).
5. Cranelift/MLIR dual-backend feasibility (OQ-12).
6. Mutation thresholds and verification latency (OQ-17).
7. Bridge raw-block syntax and source-map fidelity (OQ-30).
8. Pattern/interpolation grammar and SQL dialect typing (OQ-32).
9. Prompt-template/context state grammar, token accounting, and role lowering
   (OQ-33).
10. Compact policy/example/bridge group desugaring and formatter behavior
    (OQ-34).
11. Native config/args/container injection graph semantics and source
    provenance (OQ-35).
12. Tap collector syntax, aggregation modes, retention, and exporter behavior
    (OQ-36).
13. Native parallel/lambda/worker syntax, reducer laws, and cancellation/error
    merge semantics (OQ-37).

## 6. Review-Gate Rule

No future doc may convert an amber/research-gated item into a green guarantee
without one of:

1. A checked prototype artifact linked from [IMPLEMENTATION-PLAN.md](./IMPLEMENTATION-PLAN.md).
2. A cited theory result plus a Sema-specific argument in [THEORY.md](./THEORY.md).
3. An explicit scope reduction in [ROADMAP.md](./ROADMAP.md).

Otherwise the construct ships with a weaker guarantee label.
