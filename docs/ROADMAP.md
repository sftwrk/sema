# Sema — Phased Roadmap

> **Status (2026-07-10): historical design-phase roadmap.** Substantial language,
> runtime, tooling, governance, agent/circuit, math, and interop implementation now
> exists; this document no longer describes current implementation status. The
> active ship contract and evidence gates are
> [PRODUCTION-READINESS.md](./PRODUCTION-READINESS.md); implementation truth is
> [impl/STATUS.md](../impl/STATUS.md). This roadmap remains the BRIEF §8.3 design deliverable:
> *"what feature-completeness means per phase, how the runtime itself is tested, minimal requirements vs. future improvements, negatives/risks of each choice."*
> Requirements baseline: [BRIEF.md](./BRIEF.md). Normative amendments are tracked in [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md).
> This document consolidates and rules on the phase material scattered across the design set:
> [INTEROP §10](./INTEROP.md)'s Phase 0–3 rollout, [RUNTIME §8](./RUNTIME.md)'s target ladder (RT-15),
> [VISION §7](./VISION.md)'s success criteria and [§9](./VISION.md)'s preconditions,
> [TOOLCHAIN §9](./TOOLCHAIN.md)'s performance budgets, and the per-doc open questions, which become phase gates here (§9).
> Phases are **criteria-gated, not calendar-gated**: no dates appear in this document, deliberately —
> a phase ends when its exit criteria hold, and claiming otherwise would violate the guarantee-map posture (BRIEF §7).

---

## 0. How to read this roadmap

Every phase section answers the same four questions, in the same order, per BRIEF §8.3:

1. **Feature-complete means** — the falsifiable exit criteria of the phase.
2. **How the runtime itself is tested** — the phase's slice of the self-testing program (§8 holds the cross-phase plan).
3. **Minimal vs. future** — what the phase *must* contain versus what is deliberately deferred, with the deferral named.
4. **Negatives/risks of each choice** — what each phase decision costs, lifted from the sibling docs' decision records
   (their "rejected alternatives" columns are the negatives of the chosen path made explicit) and from
   [VISION §9](./VISION.md)'s tracked preconditions.

### 0.1 Reconciliation rule

Three partial phase ladders already exist and each answers only its own slice:

| Source | Slice it covers |
|---|---|
| [INTEROP §10](./INTEROP.md) (decision D13) | interop artifacts: Phase 0 libraries → Phase 1 bridges → Phase 2 isolation/`ported` → Phase 3 embedded |
| [RUNTIME §8](./RUNTIME.md) (decision RT-15) | deployment targets: Linux → macOS dev → Sema-Linux → embedded profile |
| [VISION §7](./VISION.md) | vision-level success tests, phase-agnostic |

**This document is the union and the arbiter.** INTEROP's Phase 0–3 numbering is adopted as the spine (R-3, §10)
because it is the only ladder already stated as a rollout sequence; RUNTIME's target ladder maps onto it
(Linux+macOS → Phase 1, embedded → Phase 3, Sema-Linux → Phase 4, which this document adds); VISION's success
criteria are assigned as phase exit gates in §7. Where a sibling doc's phase label and this document disagree,
this document wins and the sibling doc should be amended.

---

## 1. The spine: five phases

| Phase | Name | Headline deliverable | Target-ladder rungs ([RUNTIME §8](./RUNTIME.md)) | VISION §7 tests gated on it |
|---|---|---|---|---|
| **0** | The wedge (pre-language) | `sema-rt` pip/npm libraries + static `sema` binary; C ABI and data plane validated | none (library-only) | §7.6 (interop is not a tax) — first measurement |
| **1** | Language v0.1 | compiler + runtime + `bin`/`dylib`/`py-wheel`/`npm` targets; **milestone M1.0 = governance core** (§4.1) | 1 (generic Linux), 2 (macOS dev) | §7.2 (confinement theorem, static half), §7.4 (guarantee map), §7.5 (LLM fluency), §7.7 (drift-warning metric, first reading) |
| **2** | Governed generation at scale, v0.2 | `wasm-component` tier, `python.isolated`, `ported` gauntlet, full healing loop, L2/L3 verification — executed as sub-phases 2A/2B (§5) | 1–2 hardened | §7.1 (subtraction test), §7.2 (AgentDojo half) |
| **3** | The edge, v0.3+ | embedded/robotics profile; the forcing-function demo | 4 (embedded) | §7.3 (edge demo) |
| **4** | Substrate | Sema-Linux derivative; Sema modules as AION Context Apps | 3 (Sema-Linux, kernel-adjacent) | — (beyond the vision-level tests; [research/02 §7.1](./research/02-aion-os.md)) |

Note the deliberate inversion between RUNTIME's ladder ordering and phase ordering: the **embedded profile (Phase 3)
ships before the Sema-Linux derivative (Phase 4)**, because the embedded profile is the forcing function
(BRIEF §1) and needs no new privilege model, while Sema-Linux is "packaging plus privilege" on an already-complete
runtime ([RUNTIME §8.3](./RUNTIME.md)) and depends on the unresolved double-enforcement question
([RUNTIME open Q7](./RUNTIME.md), [GOVERNANCE open Q7](./GOVERNANCE.md)).

---

## 2. Sequencing rules that bind every phase

These are constraints, not preferences; each has a decision-record entry in §10.

1. **Governance before agency (VISION V10, encoded here as milestone M1.0).**
   `policy`, gating contracts, and the execution journal land in the *first milestone of Phase 1*, before any
   Sema agent tooling — the harness kit ([TOOLCHAIN §8.3](./TOOLCHAIN.md)), healing synthesis, `sema.context`
   consumers — exists to absorb the machinery. AION's POC demonstrates harness re-accretion within a single
   project lifetime ([research/02 §7.9](./research/02-aion-os.md)); [VISION §9.7](./VISION.md) states this as a
   sequencing precondition, and this document is where it binds. This ordering is checkable: M1.0's exit review
   verifies that no repository under the project's control contains agent-facing tooling that predates the
   journal and policy engine.
2. **The drift-warning metric is measured at every milestone (VISION §7.7).** The fraction of reliability
   machinery living in Sema-external tooling *around Sema itself* must shrink milestone-over-milestone. A rising
   reading is a stop-the-line event for the phase, not a dashboard curiosity.
3. **Toolchain budgets are CI-enforced from Phase 1 onward.** The [TOOLCHAIN §9](./TOOLCHAIN.md) budget table
   (<100 ms no-op check, <150 ms p95 keystroke-to-diagnostics, <1 s repair-loop recompile, replay-only frozen CI)
   is a regression suite on the toolchain itself; a budget regression blocks the milestone that introduced it.
4. **Competitive re-check before each design freeze (VISION §9.6).** The "empty intersection" claim
   ([VISION §5](./VISION.md)) is re-verified against BAML's and Apple's trajectories at the Phase 1 and Phase 2
   entry gates; the whitespace is not assumed to stay open.
5. **No phase claims a guarantee its theory does not yet license.** Constructs whose metatheory is open
   ([THEORY §9 Q1–Q2](./THEORY.md)) ship with `statistical(α)`/best-effort labels until the corresponding
   phase gate (§9) closes; weakening a label is always legal, strengthening one requires the gate.

---

## 3. Phase 0 — the wedge (pre-language)

Scope adopted from [INTEROP §10](./INTEROP.md), as rescoped by its §10.1/D14 honesty ruling: `sema-rt` Python and
npm libraries exposing **runtime-bound value only** — semantic equality on the tiered embedder (`~=` with runtime
batching), the resident-model scheduler, journaled replay, and structured diagnostics. Contracts and `policy` are
**explicitly excluded from the wedge**: shipped at library level they would be advisory by construction — the
library-level failure mode the language exists to kill ([VISION §1.3, V1](./VISION.md)) — and enforcement arrives
only with the language, at M1.0 (§4.1). The phase also ships the single static `sema` binary and validates the
`libsema` C ABI and Arrow/DLPack data plane — **zero language surface, zero language risk, zero
advisory-guarantee risk**. Phase 0 also hosts the design-phase prototype spikes that later freezes depend on (§9).

**Feature-complete means:**

- `pip install sema-rt` / `npm i @sema/rt` work on the INTEROP §4.1/§5.1 platform matrix; import starts the
  scheduler in-process with zero interpreter warmup (the anti-Julia requirement, [research/07 §4.2](./research/07-interop.md)).
- The C ABI round-trips the [INTEROP §7](./INTEROP.md) type-mapping tables for the types that exist pre-language
  (scalars, `Str`+embedding, `Tensor`, `Table`, graded verdicts), zero-copy where the tables say zero-copy.
- The Tier-S/M/L embedding funnel ([RUNTIME §3](./RUNTIME.md)) meets its published cost numbers on at least
  Linux/x86-64 and macOS/arm64.
- VISION §7.6's first reading exists: an external-user report that the library "feels like installing a fast
  native library," measured however crudely — the point is that the measurement channel exists before v0.1.

**How the runtime is tested in this phase:** conventional library test suites, C-ABI conformance tests generated
from the signature IR ([INTEROP §3](./INTEROP.md)), and the *benchmark spikes* — the `python.inline` confinement
ceiling and Arrow-IPC overhead measurement ([INTEROP open Q2](./INTEROP.md)), the Cranelift dual-backend
prototype ([RUNTIME open Q1](./RUNTIME.md)), and the Tier-S/Tier-M agreement calibration eval
([RUNTIME open Q2](./RUNTIME.md), [LANGUAGE Q5](./LANGUAGE.md)). Phase 0 is where the self-testing *substrate*
is built: the journal schema and replay harness are prototyped here against the scheduler, because replay
determinism becomes the definition of correctness in Phase 1 (invariant I2, [RUNTIME §6](./RUNTIME.md)).

**Minimal vs. future:** minimal is the Tier-S embedder + interner, the batching queue, the journal/replay
prototype, and the structured-diagnostics surface. Contracts and `policy` are not deferred but excluded
([INTEROP §10.1](./INTEROP.md), D14); if a validation helper ships at all it is named and documented as
*advisory* — a linter-grade aid, never a guarantee. The full lane/budget scheduler (RT/Near-RT/best-effort,
typed `BudgetExceeded`) and `sema top` are Phase 1 — shipping them library-side first would freeze scheduler
surface before the language's effect system exists to type it.

**Negatives/risks:**

- *The wedge is absorbable by construction.* Everything Phase 0 ships is precisely what Python can imitate — the
  CoffeeScript lesson ([research digest/12](./research/12-syntax-dx.md)). Accepted because the case studies say
  libraries-first is how ecosystems are entered (uv/Ruff, [INTEROP §10](./INTEROP.md)); mitigated by making the
  libraries funnel toward the four unabsorbable capabilities (confinement, compile-time synthesis, parallel
  resident-model scheduling, distribution capture). The residual risk — Phase 0 succeeds *as a library* and
  removes the perceived need for the language — is tracked as VISION §9.4.
- *Phase 0 defers all language validation.* Syntax, keyword ergonomics, and LLM fluency get no signal until
  Phase 1; the keyword user-testing gate ([LANGUAGE Q1](./LANGUAGE.md)) therefore cannot start until the Phase 1
  design freeze approaches, compressing it.
- *The rescoped wedge is deliberately thinner than an earlier draft promised.* Cutting contracts/`policy` from
  the Phase-0 libraries ([INTEROP §10.1](./INTEROP.md), D14) costs the wedge its most demo-friendly features;
  accepted because advisory contracts as Sema's first brand contact would demonstrate the exact failure mode the
  language exists to kill (VISION V1), and a library version good enough to rely on would itself prove Python can
  absorb the feature — the *absence* of enforcement in the library is part of the pitch for the language.

---

## 4. Phase 1 — language v0.1

Scope: the compiler pipeline ([TOOLCHAIN §1](./TOOLCHAIN.md)), the runtime on generic Linux (complete profile,
[RUNTIME §8.1](./RUNTIME.md)) and macOS as a development trust profile, the four v0.1 targets
(`bin`, `dylib`, `py-wheel`, `npm` — first-class per INTEROP D2), the `native` bind path, the governed registry
MVP (no install scripts, checksums, content-addressing — [INTEROP §9.2](./INTEROP.md)), and the docs-as-spec /
fluency apparatus ([TOOLCHAIN §8](./TOOLCHAIN.md)).

### 4.1 Milestone M1.0 — the governance core (the V10 gate)

The first milestone of the language contains, in this order of proof obligation:

1. **`policy`** — capability confinement with typed effects, deny-algebra composition, compile-verified
   allow/deny examples ([GOVERNANCE §3–4](./GOVERNANCE.md));
2. **gating contracts** — failed values typed-failed and unable to flow onward (LANGUAGE D4, the inversion of
   advisory library contracts, [04 §5](./research/04-ai-native-languages.md); contracts as originally
   specified do block, [Meyer 1992](https://doi.org/10.1109/2.161279));
3. **the execution journal** — hash-chained, seed-carrying, append-only, the AION eventlog schema v0 (RT-13).

Only after M1.0 exits do `simulate`, the verify engine, and any agent-facing surface land (M1.1+). The static
half of VISION §7.2's confinement theorem — "a prompt-injected `simulate` under a no-exec policy can never cause
execution" as a type-level property with a machine-checked argument — is an M1-series obligation, because it is
cheap to prove while the language is small and prohibitively expensive to retrofit.

### 4.2 The rest of Phase 1 (M1.1+)

`simulate` with two-phase constrained emission (VISION §8.8), default-on verification at levels L0/L1 with
three-valued verdicts and the mutation-adequacy gate (TOOLCHAIN D3/D4), `monitor` **capture** — stage-7
distribution baselines compiled into artifacts, runtime comparison with `warn`/`degrade` actions only
([RUNTIME §7.3](./RUNTIME.md)) — supervision trees with **deterministic healing triage only** (restart /
contract-declared fallback; no synthesis, see §4 "minimal vs. future"), the LSP/DAP-v1 tooling ladder
([TOOLCHAIN §5–6](./TOOLCHAIN.md)), and the fluency dashboard ([TOOLCHAIN §8.4](./TOOLCHAIN.md)).

The Phase-1 language core also carries the constructs consolidated into [LANGUAGE.md](./LANGUAGE.md) in its
completion pass: modules and per-declaration `pub` visibility (LANGUAGE §5.18), the typed error model
(`?` propagation and generalized `expect`, §5.20), scoped resources (`with`, §5.21), and native
collections/traits (§3.1, §3.9) land with the M1.1 language core; `event`/`emit`/`subscriber` mechanics
(§5.19) land M1.1+ alongside `monitor` capture, since the prelude lifecycle events (`Alert`,
`MonitorVerdictChanged`, …) are what monitor verdict arms and operational reactions are defined against.
The schema surface splits the same way: deterministic `parse[T]`, `serialize`, and the wire-schema
artifact (LANGUAGE §5.22) are contract machinery and land M1.1; the model-mediated repair loop
(`decode[T]`, the `repair` clause) lands M1.2 with the minimal `simulate` mechanics it instruments.
Authored `test` declarations (§5.7/D34) land M1.1 with the verify engine they feed.
Read-only reflection (§5.23 `reflect`, ABI-backed) lands M1.1 — it only reads artifacts the
sealed binary already carries; staged code (`Code[T]`, resident-compiler admission, the tier-0
interpreter) is Phase-2 machinery, shipping with the healing-synthesis wave that shares its
interpreter and admission path. `service` declarations (§5.24) type-check from M1.1 (they are
signatures over the M1.1 wire machinery) with in-process `bind` only; the remote transport
profile (RUNTIME §8.1) ships alongside the Phase-2 deployment work — distribution needs the
serve map, and the serve map needs the tenancy/deployment milestones.
Streams (§5.25/D39) split three ways: the `Stream[T]` type, `stream def` generators,
adapters/pipelines, and the affine/terminator rules are M1.1 language core (they are
type-and-scheduler work, no model in the loop); element-granular `decode[Stream[U]]` lands
M1.2 with the repair engine it reuses; wire streaming (credits, chunk/coalesce framing —
RUNTIME §8.2) ships with the Phase-2 service transport it extends. Debugging (§5.26/D40)
follows TOOLCHAIN §6.1's own sequencing: `breakpoint` anchors, stage counters, and journal
records are M1.1 (they are recording-substrate obligations); the `sema debug` session —
DAP v1, replay cursors, `why` queries, snapshots — is the M1.2 debugger deliverable, and
semantic breakpoints ride v2 semantic stepping.
Logging/console (§5.27/D41) is M1.1 core DX — `log.*`/`print`, module namespacing, level
config, default console/JSONL sinks, and the sound masking tier ship with the config
surface they ride on (the examples need them on day one); the OTel exporter, subscriber
interception, `@log`/`@trace` decorators, and the credential scrubber land M1.2 with the
collector-exporter machinery they share.
Equations (§5.28/D42) are M1.1 core: notation parsing, purity checking, and the native
kernel set (autodiff, Σ/Π, quantifiers, numeric ∫/lim/Fix, optimizers, dense linear
algebra) are deterministic machinery with no model in the loop — and the robotics/dynamics
forcing function consumes them first; the symbolic/SMT layer is Q19, post-v1.
Phase 0's grammar and spec-harness fixtures cover all of these surfaces before the Phase-1 freeze.

**Feature-complete means:**

- Every shipped construct has a nonempty deterministic column in the guarantee map, and every statistical
  construct carries a measured, versioned quantity (VISION §7.4; [THEORY §3](./THEORY.md)) — enforced by the
  diagnostics lint of [TOOLCHAIN §7.2](./TOOLCHAIN.md).
- The [TOOLCHAIN §9](./TOOLCHAIN.md) budget table is green in CI on the reference hardware.
- The confinement theorem's static half is machine-checked (VISION §7.2).
- `sema build` is replay-first: CI builds bit-for-bit from the CAS cache with zero model access
  ([TOOLCHAIN §2.3](./TOOLCHAIN.md)).
- The fluency number exists and is tracked (VISION §7.5); the Phase 1 entry target is selected
  ([OPEN-QUESTIONS OQ-09](./OPEN-QUESTIONS.md)): 99% parse-valid under grammar-constrained emission, ≥70%
  pass@1 on deterministic tutorial tasks, ≥80% pass@5 after compiler-guided repair, with the model basket
  refreshed at each phase gate. Missing the target remains a launch-quality signal to weigh, not a hard phase
  blocker (fluency is partly outside the project's control; hard-gating on it would let external model vendors
  gate Sema's schedule).
- Drift-warning metric reading #2 is lower than reading #1 (§2.2).

**How the runtime is tested in this phase:** the self-testing program (§8) stands up in Phase 1 — journal-replay
CI, chaos suite v1 over the supervision/triage loop, scheduler property tests (over-subscription must produce
queues/degradation-ladder activations, never OOM-kill: "OOM-kill is a design bug, not a behavior,"
[RUNTIME §4.2](./RUNTIME.md)), policy example tests as compile-time unit tests (G-4), and monitor false-alarm
calibration harnesses (§8.5).

**Minimal vs. future (the load-bearing deferrals, each named):**

| Deferred from v0.1 | To | Why deferring is safe |
|---|---|---|
| Healing **synthesis** (stages 4–6 of the RT-14 loop) | Phase 2 | V10: synthesis is agent tooling; triage (restart/fallback) covers the OTP-proven majority of recoveries ([research/10 §2](./research/10-self-healing-drift.md)); the gauntlet it needs (replay + L1 verification) must exist and harden first |
| `heal` on drift | Phase 2 | default drift action is `warn`/`degrade` ([RUNTIME §7.3](./RUNTIME.md)); conformal-validity-under-feedback theory is open ([THEORY Q2](./THEORY.md)) |
| L2 (statistical) and L3 (adversarial-generative) verification | Phase 2 | L0/L1 are the deterministic core; L2 calibration governance is an open gate ([TOOLCHAIN Q3](./TOOLCHAIN.md)) |
| `ported` translation pipeline | Phase 2 | needs the full gauntlet incl. mutation adequacy; bind path covers adoption meanwhile ([INTEROP §8](./INTEROP.md)) |
| `python.isolated`, `wasm-component` tier | Phase 2 | inline mode + kernel backstop is honest for *trusted* deps ([INTEROP §4.2](./INTEROP.md)); generated foreign code is simply not runnable in v0.1 |
| Semantic stepping (DAP v2) | Phase 2 | recording substrate ships v0.1; the stepping UI consumes it ([TOOLCHAIN §6.1](./TOOLCHAIN.md)) |

**Negatives/risks:**

- *Governance-first costs demo velocity.* M1.0 produces nothing screenshot-worthy; the rejected alternative —
  tooling-first — "predictably re-accretes the machinery outside the language" (VISION V10's rejected column).
  Accepted; the mitigation is that Phase 0's libraries carry the public story while M1.0 lands.
- *Deferring healing synthesis weakens the v0.1 pitch* ("software that grows" arrives in v0.2). Accepted over the
  alternative — shipping a healer before its gauntlet is hardened — which is the exact failure mode the
  self-repair literature documents ([research/10](./research/10-self-healing-drift.md); RT-14's rejected column:
  "healing agent, model self-acceptance").
- *`monitor` ships capture-only with zero prior art anywhere* ([research/03 §6 row 20](./research/03-harness-archaeology.md));
  its quantitative design is a live research track (VISION §9.5, [THEORY Q3](./THEORY.md)). The risk is a v0.1
  construct whose semantics change in v0.2; mitigated by shipping it `warn`-only and versioning baselines with
  the embedding-model hash ([TOOLCHAIN §1.4](./TOOLCHAIN.md)).
- *Two OS profiles with asymmetric guarantees* — macOS is a development trust profile with a real enforcement gap
  (G-11, [RUNTIME §8.2](./RUNTIME.md)). The negative of *not* pretending platform parity is documented per-platform
  guarantee downgrades in the guarantee map; the rejected alternative (pretending parity) is worse.
- *Default-on verification may price out casual adoption* (compile-time cost). The mutation-threshold-vs-latency
  calibration is an explicit gate ([TOOLCHAIN Q1](./TOOLCHAIN.md)); the rejected alternative — opt-in `testable` —
  demonstrably launders wrong generated code (EvalPlus, TOOLCHAIN D3).

---

## 5. Phase 2 — governed generation at scale (v0.2)

Scope, from [INTEROP §10](./INTEROP.md) Phase 2 plus this document's deferrals: the `wasm-component` target and
governed JS tier (mandatory for generated code), `python.isolated` mode, the `ported` pipeline with its full
gauntlet, capability manifests enforced at resolution time, healing synthesis (the complete RT-14 six-stage loop
with shadow/canary rollout on servers), heal-on-drift for `simulate` sites, L2/L3 verification, and DAP v2
semantic stepping.

Phase 2 executes as two recorded sub-phases, adopted from [IMPLEMENTATION-PLAN §6–§7](./IMPLEMENTATION-PLAN.md)
and arbitrated here per §0.1: **Phase 2A — governed generation substrate** (the `wasm-component` target and
governed JS tier, `python.isolated`, the `ported` gauntlet with fallback-to-bind, capability manifests enforced
at resolution, and the `simulate` extensions beyond the Phase-1 minimal core — SMC-steered contract
conditioning, budgeted remedy loops, advanced generative protocols); **Phase 2B — healing and statistical
scale** (healing synthesis with shadow/canary rollout, heal-on-drift under the interim changepoint rule, L2/L3
verification, DAP v2 semantic stepping). 2A exits before 2B's loops land on its substrate; the subtraction test
and the AgentDojo evaluation remain the exit gates for Phase 2 as a whole.

**Feature-complete means:**

- VISION §7.1, the subtraction test, is measured: a Cortex/Codex-class workflow rewritten in Sema deletes ≥80% of
  its harness code with equal-or-better task success on a SWE-bench-style suite, using the
  [research/03 §2](./research/03-harness-archaeology.md) methodology. This is the phase's headline gate because
  Phase 2 completes exactly the machinery ("your agent harness as a language," [VISION §6.2](./VISION.md)) the
  test exercises.
- VISION §7.2's second half: an AgentDojo-style evaluation confirms confinement without utility collapse
  (the CaMeL precedent, [research digest/08](./research/08-policy-governance.md)).
- Every heal attempt terminates in one of the six typed outcomes, journaled, with the chaos suite (§8.1)
  asserting the outcome *distribution* — heal/reject/escalate rates and time-to-recover within declared bounds.
- The `ported` gauntlet's thresholds are set from the Phase-2-entry prototype ([INTEROP open Q4](./INTEROP.md)),
  and a translation that fails verification demonstrably falls back to bind with a named counterexample.

**How the runtime is tested in this phase:** the chaos program (§8.1) reaches its full form — fault *and* drift
injection against the complete healing loop; adversarial self-tests where the healer itself is the injection
target (G-8: authority fixed pre-crash-read, zero endorsement power); L3 red-team cycles whose finds distill into
permanent L1 regressions (TOOLCHAIN D13). The subtraction-test suite becomes a permanent CI fixture, not a
one-off measurement.

**Minimal vs. future:** minimal is server-side canary semantics (divisible traffic); the single-device canary
analog is explicitly Phase 3 ([RUNTIME open Q5](./RUNTIME.md)). Registry economics beyond "the core team runs it"
(GOVERNANCE Q5) and RLVR/training export ([RUNTIME §6](./RUNTIME.md) consumer 6) remain future work.

**Negatives/risks:**

- *Healing synthesis lands here on purpose and late by design* — the cost is a full phase in which competitors
  can ship flashier self-repair demos un-gauntleted. Accepted per the ClearView/Agentless evidence chain
  ([RUNTIME §7.2](./RUNTIME.md)): the model proposes, the gauntlet disposes.
- *Two-mode Python interop is a permanent ergonomic tax* — `python.isolated`'s process boundary and copies are
  the price of capability-exact confinement; the rejected alternative ("pretending in-process confinement holds,"
  INTEROP D5) is a falsified guarantee. The open question is whether isolated must become the default for *all*
  third-party Python ([INTEROP open Q2](./INTEROP.md)) — a Phase 2 exit decision.
- *Conformal validity under feedback is unsolved theory* ([THEORY Q2](./THEORY.md), [LANGUAGE Q4](./LANGUAGE.md)):
  heal-on-drift ships under the interim rule (healing events are declared changepoints forcing recalibration),
  honestly labeled. If the theory gate never closes, heal-on-drift stays a `statistical(α)`-labeled behavior —
  a weakening this roadmap accepts in advance.
- *The whitespace risk peaks here* (VISION §9.6): Phase 2 is the longest phase and the window in which BAML-class
  incumbents could occupy the "typed generative interfaces + governance" cell. Mitigation is the §2.4 re-check
  at phase entry, with scope-cut authority: the subtraction test outranks every other Phase 2 deliverable.

---

## 6. Phase 3 — the edge (v0.3+)

Scope: the embedded/robotics profile ([RUNTIME §8.4](./RUNTIME.md)) — LLVM AOT static binaries, no in-process
compiler (healing degrades to triage + escalate unless flash/RAM allow a Cranelift tier), ExecuTorch/GGML engine
profile, SMG T0 ≈ 10–20 MB at 100 kLOC, RT lanes with Copilot-class O(1) monitors; plus INTEROP Phase 3
(`embedded` target, abi3t wheel consolidation, `bun:ffi` if stabilized).

**Feature-complete means:** VISION §7.3, the edge demo, verbatim — the [VISION §6.1](./VISION.md) loop
(synthesize dynamics, verify at generation, detect drift, heal under budget) runs on a single embedded-class
device with no network, inside declared latency budgets with measured P95s, AION-style
([research/02 §1.2](./research/02-aion-os.md)). This is the forcing function (BRIEF §1); the phase does not exit
on partial credit.

**How the runtime is tested in this phase:** hardware-in-the-loop chaos — fault/drift injection on the target
device class, RT-lane jitter-bound conformance under adversarial best-effort load, monitor false-alarm rate
measured over long horizons (the anytime-valid α claim of T10 is only credible when tested at unbounded horizon),
and validation of the SMG T0 budget under adversarial unique-string workloads ([RUNTIME open Q6](./RUNTIME.md)).

**Minimal vs. future:** minimal is *one* reference device class and the demo workload; a general
Cortex-M-adjacent support matrix, on-device authoring (`sema synth` on target vs. CAS-sync from a dev machine,
[TOOLCHAIN open Q8](./TOOLCHAIN.md)), and single-device canary semantics beyond the demo's needs are future.

**Negatives/risks:**

- *Healing may be triage-only on the smallest targets* — the "software that grows" pitch degrades exactly where
  the forcing function lives. Stated plainly here because overclaiming it would violate BRIEF §7; the demo's
  heal step runs where a Cranelift tier fits, and the degradation is a documented profile property.
- *ExecuTorch vs. GGML is unresolved* ([RUNTIME open Q8](./RUNTIME.md)); betting wrong costs a profile rework.
  Gate: decide at Phase 3 entry from a spike, not from vendor roadmaps.
- *VISION §9.2 concentrates here*: if small-model calibration proves unstable across domains, the statistical
  half of the guarantee map degrades to best-effort on-device — the roadmap's response is label-weakening
  (per §2.5), not denial.

---

## 7. Phase 4 — the substrate (Sema-Linux / AION)

Scope: [RUNTIME §8.3](./RUNTIME.md) — the dedicated Linux derivative with the runtime kernel-adjacent
(PID-1-adjacent daemon, models as signed OS artifacts in the TCB, eBPF/LSM enforcement of policy manifests,
journal as the system event log), and Sema modules compiling to AION Context Apps
([research/02 §7.1](./research/02-aion-os.md)).

**Feature-complete means:** a compiled Sema module runs unmodified on generic Linux and on the derivative, with
the compiler emitting its capability manifest from `policy` declarations and the broker enforcing it
(double enforcement, [RUNTIME §8.3](./RUNTIME.md)); the failure-attribution story when the two layers disagree —
open on both sides today ([RUNTIME open Q7](./RUNTIME.md), [GOVERNANCE open Q7](./GOVERNANCE.md)) — is designed,
implemented, and chaos-tested.

**How the runtime is tested in this phase:** the full §8 program re-run under the derivative's privilege model,
plus disagreement-injection tests between static confinement and the dynamic broker.

**Minimal vs. future:** minimal is the packaging-plus-privilege image on one server-class reference platform;
STE-class hardware acceleration of the Semantic Operator ISA is future by construction (the ABI was designed so
this is a substrate upgrade, not a language change — [RUNTIME §2.3](./RUNTIME.md)).

**Negatives/risks:** the phase depends on an AION-class substrate existing at all; it is deliberately last and
deliberately optional to the language's success — none of VISION §7's tests require it. The negative of
double enforcement (cost, two sources of denial) was accepted in RT-15 over trusting either layer alone.

---

## 8. How the runtime itself is tested — the cross-phase program

BRIEF §8.3 asks this question of the roadmap directly. [RUNTIME §7.3](./RUNTIME.md) answers one slice (chaos
testing the healing loop); this section is the full program. Each element names the phase it stands up in.

1. **Chaos testing of the recovery machinery** (Phase 1 v1, full form Phase 2, hardware-in-the-loop Phase 3).
   The runtime's own suite injects faults and drifts and asserts the *outcome distribution* of the
   supervision/healing loop — heal/reject/escalate/rollback rates, time-to-recover percentiles — not just
   individual outcomes ([arXiv:2208.13227](https://arxiv.org/abs/2208.13227); [RUNTIME §7.3](./RUNTIME.md)).
   Distribution assertions are themselves three-valued (conforming/drifted/undecided) so the test harness obeys
   the same honesty rules as the language.
2. **Replay determinism as the correctness oracle** (prototyped Phase 0, normative from M1.0). Invariant I2:
   any failing execution is replayable bit-for-bit from the journal; CI replays recorded journals across
   toolchain versions and platforms, and a replay divergence is a correctness bug by definition
   ([RUNTIME §6](./RUNTIME.md)).
3. **Scheduler and resource-governor property tests** (Phase 1). Over-subscription must produce queues,
   degradation-ladder activations, and typed `BudgetExceeded` errors — never OOM-kill ([RUNTIME §4.2](./RUNTIME.md));
   lane deadline-overrun histograms under adversarial load are regression-tracked via the same tables `sema top`
   reads, so observability and self-testing share one substrate.
4. **The toolchain tests itself** (Phase 1): the [TOOLCHAIN §9](./TOOLCHAIN.md) budgets as CI regressions; the
   hermetic-filter prohibition (Bazel cached-wrong-verdict trap, [TOOLCHAIN §2.3.6](./TOOLCHAIN.md)); generated
   test code running under a compiler-owned `policy` envelope — the toolchain eats the language's own governance.
5. **Monitor false-alarm calibration** (Phase 1, long-horizon form Phase 3): synthetic no-drift streams must
   yield alarm rates ≤ α at increasing horizons, exercising the anytime-valid e-process claim (T10) rather than
   assuming it.
6. **Adversarial self-tests of the governance surface** (Phase 1–2): policy `example allow/deny` cases as
   compile-time unit tests (G-4); healer-as-injection-target scenarios (G-8); L3 red-team cycles whose finds become
   permanent deterministic regressions (TOOLCHAIN D13) — the system accretes determinism over time.
7. **Dogfooding with a tracked metric** (every milestone): the drift-warning measurement of VISION §7.7. The
   runtime's ultimate test is sociological — whether its own developers stop building harness around it.

---

## 9. Phase gates — the open questions, assigned

The sibling docs' open questions are not a parking lot; each is a gate on a specific phase transition.
(Questions not listed here are research-track items that do not block a transition.)

| Gate | Question (owner doc) | Blocks |
|---|---|---|
| G-P1-a | Cranelift dev-tier viability for the `sema` dialect ([RUNTIME Q1](./RUNTIME.md)) | Phase 1 compiler design freeze |
| G-P1-b | Tier-S/M agreement calibration → default `~=` thresholds ([RUNTIME Q2](./RUNTIME.md), [LANGUAGE Q5](./LANGUAGE.md)) | Phase 1: `~=` semantics freeze |
| G-P1-c | Keyword user testing — `simulate`, `monitor` retention, `ported` ([LANGUAGE Q1](./LANGUAGE.md)) | Phase 1: 0.1 surface freeze |
| G-P1-d | Mutation-score thresholds vs. compile-latency budgets ([TOOLCHAIN Q1](./TOOLCHAIN.md), [THEORY Q7](./THEORY.md)) | Phase 1: default-on verification ships |
| G-P1-e | Launch fluency target number — selected per [OPEN-QUESTIONS OQ-09](./OPEN-QUESTIONS.md): 99% parse-valid, ≥70% pass@1, ≥80% pass@5 ([VISION Q7](./VISION.md)) | Phase 1 entry (the number, not the score) — satisfied |
| G-P1-f | Effect-operation vocabulary cross-check ([THEORY Q6](./THEORY.md), [LANGUAGE Q9](./LANGUAGE.md)) | Phase 1: effect-system freeze |
| G-P2-a | `ported` gauntlet thresholds ([INTEROP Q4](./INTEROP.md)) | Phase 2: `ported` ships |
| G-P2-b | In-process Python confinement ceiling ([INTEROP Q2](./INTEROP.md)) | Phase 2 exit: default posture for third-party Python |
| G-P2-c | Statistical gradual-verification metatheory ([THEORY Q1](./THEORY.md), [LANGUAGE Q3](./LANGUAGE.md)) | Phase 2: any *strengthening* of statistical-obligation claims |
| G-P2-d | Conformal validity under healing feedback ([THEORY Q2](./THEORY.md)) | Phase 2: heal-on-drift beyond the interim changepoint rule |
| G-P2-e | Calibration governance for L2 verifiers ([TOOLCHAIN Q3](./TOOLCHAIN.md), [THEORY Q8](./THEORY.md)) | Phase 2: L2 verification ships |
| G-P3-a | ExecuTorch vs. GGML for the Cortex-M profile ([RUNTIME Q8](./RUNTIME.md)) | Phase 3 entry |
| G-P3-b | SMG T0 budget at 100 kLOC under adversarial workloads ([RUNTIME Q6](./RUNTIME.md)) | Phase 3: embedded profile freeze |
| G-P3-c | On-device canary semantics ([RUNTIME Q5](./RUNTIME.md)) | Phase 3: edge-demo heal step |
| G-P3-d | WASI 0.3 guest viability on embedded, or rquickjs+Landlock instead ([INTEROP Q3](./INTEROP.md)) | Phase 3: governed JS tier on embedded |
| G-P4-a | Static-confinement × dynamic-broker composition ([RUNTIME Q7](./RUNTIME.md), [GOVERNANCE Q7](./GOVERNANCE.md)) | Phase 4 entry |
| G-P1-g | Registry trust baseline: ownership, revocation, threshold metadata, compromised signer/operator response, model poisoning rollback ([GOVERNANCE Q5](./GOVERNANCE.md), [INTEROP Q8](./INTEROP.md), [OPEN-QUESTIONS OQ-24](./OPEN-QUESTIONS.md)) | Phase 1: package/model surfaces ship |
| G-P4-b | Registry economics at ecosystem scale ([GOVERNANCE Q5](./GOVERNANCE.md), [INTEROP Q8](./INTEROP.md)) | Phase 2 exit review; hard-blocks nothing before Phase 4 |

A gate "blocks" means: the dependent deliverable ships weakened (best-effort label, reduced scope, or deferral)
rather than shipping with an unlicensed claim — per §2.5, weakening is always the sanctioned escape.
Consolidated ruling status for all gates lives in [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md).

---

## 10. Decision record

| # | Decision | Rationale | Rejected alternatives (the negatives of this choice, made explicit) |
|---|---|---|---|
| R-1 | Phases are criteria-gated; no calendar dates in the roadmap | Dated roadmaps for research-heavy programs produce schedule-driven overclaiming — the exact failure BRIEF §2.3 attacks in LLMs; the guarantee-map posture (BRIEF §7) applies to the project's own claims | Dated milestones (predictably slip, then pressure claims); "when it's done" with no criteria (unfalsifiable, unmanageable) |
| R-2 | VISION V10 encoded as milestone M1.0: `policy` + gating contracts + journal before any agent tooling, with a checkable exit review | AION's POC re-accreted 36k harness lines in one project lifetime ([research/02 §7.9](./research/02-aion-os.md)); [VISION §9.7](./VISION.md) names this a sequencing precondition and this doc is its home | Tooling-first (re-accretes the machinery outside the language, per V10's rejected column); governance "in parallel" (in practice governance-later, which never ships) |
| R-3 | INTEROP's Phase 0–3 numbering adopted as the spine; RUNTIME's target ladder mapped onto it; Phase 4 (Sema-Linux) added; this doc arbitrates conflicts | One ladder must win or the docs drift; INTEROP D13's is the only one stated as a rollout sequence with case-study evidence ([research/07 §4](./research/07-interop.md)) | Independent per-doc phase numbering (guaranteed divergence); renumbering INTEROP to match RUNTIME's ladder (churns a decided doc for no evidence gain) |
| R-4 | Embedded profile (Phase 3) ships before Sema-Linux (Phase 4) | The embedded profile is the forcing function (BRIEF §1) and needs no new privilege model; Sema-Linux is packaging-plus-privilege ([RUNTIME §8.3](./RUNTIME.md)) gated on unresolved double-enforcement design | Substrate-first (blocks the killer app on an OS project; inverts BRIEF §9's on-device north star into an infrastructure detour) |
| R-5 | Healing split: deterministic triage in Phase 1, synthesis + rollout in Phase 2, triage-only degradation allowed on smallest Phase 3 targets | V10 sequencing; the gauntlet must harden before the healer exists (self-repair-needs-external-feedback evidence, [research/10](./research/10-self-healing-drift.md); RT-14) | Full healing in v0.1 (ships the language's most injectable subsystem before its gates are proven); healing never degrading on embedded (physically unfundable flash/RAM claim) |
| R-6 | `monitor` lifecycle split: capture + `warn`/`degrade` in Phase 1; heal-on-drift in Phase 2 under the interim changepoint rule | Zero prior art (VISION §9.5) and open feedback-loop theory ([THEORY Q2](./THEORY.md)); shipping capture early grows the baseline corpus the research needs | Full monitor-heal loop at v0.1 (unlicensed statistical claims); deferring monitor entirely (loses the strongest originality claim and the baseline data) |
| R-7 | Open questions are phase gates (§9) with weakening as the sanctioned escape, never claim-strengthening without the gate | Makes BRIEF §7's "as deterministic as possible at the boundary" a process property; matches the amber-verdict philosophy (TOOLCHAIN D4) | Open questions as an unbound backlog (claims drift ahead of evidence); hard-blocking every phase on every question (research risk becomes schedule deadlock) |
| R-8 | Fluency is a published tracked number and a launch-quality signal, not a hard Phase 1 blocker | The target is partly hostage to external model vendors; VISION §7.5 requires the *engineered path and the measurement*, which are in-project | Hard-gating launch on pass@1 (outsources the schedule); not measuring (VISION §9.3 risk goes untracked) |
| R-9 | The self-testing program (§8) is a cross-phase deliverable with per-phase stand-up obligations, sharing substrates with the product (journal, `sema top` tables, policy engine) | BRIEF §8.3 demands the runtime-testing answer at roadmap level; shared substrates mean the tests exercise shipped code paths ([RUNTIME §7.3](./RUNTIME.md), invariant I2) | A separate QA instrumentation stack (drifts from shipped behavior — the OTel-internal rejected alternative of RT-13, generalized) |
| R-10 | Native `agent` and durable `circuit` ship as a governance-first Phase-1 slice after the policy/contract/journal substrate, with staged generated agents dual-gated | Preserves R-2's sequencing while closing the orchestration gap with two soft keywords, ordinary-code topology, bounded isolated workers, and one durable owner (LANGUAGE §5.54, RT-16, G-15) | A second graph DSL; ambient agent toolsets; shared-interpreter threads; generated agents before general staged-code admission |

---

## 11. Open questions (owned by this document)

1. **Phase 2 scope pressure.** Phase 2 carries the subtraction test, the component tier, `ported`, healing
   synthesis, and L2/L3 — the largest phase by far. If the §2.4 competitive re-check shows the window closing,
   which deliverable is cut first? Current ruling: the subtraction test outranks everything (§5); a full
   priority order inside Phase 2 is not yet fixed.
2. **The drift-warning metric's operational definition.** VISION §7.7 names the metric; counting "reliability
   machinery living in Sema-external tooling" needs a measurement protocol (line counts? tool inventory?
   capability inventory?) before the first M1.0 reading. Owner: this doc, with [research/02 §7.9](./research/02-aion-os.md)
   as the archetype measurement.
3. **Phase 0 exit ↔ Phase 1 entry overlap.** The Phase 1 design-freeze gates (G-P1-a…f) need Phase 0's spikes,
   but keyword user testing (G-P1-c) needs near-final surface proposals from LANGUAGE.md. How much Phase 1
   design work runs concurrently with Phase 0 without violating the no-implementation posture of BRIEF §8 is a
   project-management question this document leaves open.
4. **Success-criteria re-baselining.** VISION §7.1's "≥80% harness deletion" and §7.5's fluency threshold were
   set against the 2026 harness/model landscape; the criteria should be re-baselined (and the change journaled)
   at each phase entry rather than treated as immutable constants. Procedure not yet designed.
5. **Bridge/engine maintenance budget and staffing.** [INTEROP §10.2](./INTEROP.md) (D15) fixes a binding v0.1
   cut list for the bridge/engine surface and owes this document a staffing model (maintainers per CI lane) plus
   CI-cost validation before any v0.2 surface — the component tier, the out-of-process Node host — is green-lit
   ([INTEROP Q9](./INTEROP.md)). Not yet incorporated here; until it is, INTEROP §10.2 remains the binding cut
   list, and its validation is a Phase 1 obligation feeding the Phase 2 entry review.
