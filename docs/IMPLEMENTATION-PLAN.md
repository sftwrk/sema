# Sema Implementation Plan

> Status: original build program derived from [ROADMAP.md](./ROADMAP.md) and the
> review-gate rulings in [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md), 2026-07-07.
> It is criteria-gated, not calendar-gated.
> Substantial implementation now exists. Current productionization work and
> release gates are governed by
> [PRODUCTION-READINESS.md](./PRODUCTION-READINESS.md); this file remains the
> detailed historical build sequence.
> Recorded design-phase deviations from ROADMAP: none — [ROADMAP §0.1](./ROADMAP.md) is the
> arbiter for phase placement, and any future divergence between this plan and
> ROADMAP must be recorded here and reconciled in ROADMAP's favor.

## 1. Goal

Build the smallest Sema stack that proves the thesis:

1. The language can express semantic operators, contracts, policy, monitors,
   model values, and supervised healing as syntax and types.
2. The compiler/runtime can enforce those constructs at boundaries where a
   Python or TypeScript library cannot.
3. The wedge is useful before the full language exists, without lying about
   guarantees.
4. A real validation backend can be written in Sema and delete most of the
   harness code it would otherwise need.

## 2. Scope and Boundaries

Sema owns:

- Compiler, language runtime, policy ABI, effect vocabulary, semantic memory
  graph, execution journal, diagnostics, transactional edits, and docs-as-spec.
- Package/model registry contracts for Sema artifacts.
- Adapter contracts that let Cortex and OpenClaw consume Sema diagnostics,
  journals, policy manifests, and context packs.

Cortex owns:

- Workspace lifecycle, deployment, access gateway, observability integration,
  feedback bundles, governed app rollout, and runtime inventory.

OpenClaw owns:

- Channels, sessions, queues, media, Codex harness execution, and provider
  dispatch. Sema must not reimplement those surfaces; it should expose native
  primitives that OpenClaw/Cortex can call through adapters.

## 3. Workstreams

| Workstream | Owns | First hard artifact |
|---|---|---|
| W0 Spec-as-data | Decision registry, grammar source, docs projections, phase-gate status | `sema spec check` validates docs, decisions, and open-question links |
| W1 Runtime core | Rust runtime, C ABI, event journal, scheduler, embedding cache, model-engine trait | `libsema` + `sema top` over a toy pipeline |
| W2 Compiler core | Parser, typed AST, effects, semantic graph, MLIR `sema` dialect, Cranelift/LLVM path | Parse/type/effect-check a minimal module and emit runnable native code |
| W3 Governance core | `policy`, canonical effects, capabilities, taint lattice, package/model trust, OS sandbox profiles | Prompt-injected `simulate` under no-exec cannot reach `code.exec` or `proc.spawn` |
| W4 Verification engine | `assure`, property synthesis, mutation adequacy, concolic pass, amber/green verdicts | A function with weak tests becomes amber, not green |
| W5 Semantic operators | `sem`, `~=`/`Sim`, `semantics(...)`, pinned judges, calibration artifacts | Calibrated `~=` with replayable evidence and monitor decay |
| W6 Interop | C ABI, Python wheels, npm addon, embedded CPython, Node/WASM tiers, `native`/`ported` | Python and Node call `libsema` without data-copy tax for embeddings |
| W7 Tooling | CLI, LSP, VS Code extension, DAP, diagnostics, doctested examples, agent skill | Edit/diagnose/repair loop over a small Sema project |
| W8 Healing | Supervision tree, replay, patch overlays, canary rollout, policy-bound healer | Restart/degrade in Phase 1; synthesis gated in Phase 2 |
| W9 Validation apps | Signal-news-style backend, robotics/dynamics demo, harness-deletion benchmark | One nontrivial backend written mostly in Sema |

## 4. Phase 0 - Honest Wedge

Phase 0 is pre-language. It validates the runtime substrate and adoption path
without claiming language-level enforcement.

### P0.1 Repository and Spec Harness

Deliver:

- Rust workspace skeleton with `crates/sema-core`, `crates/sema-runtime`,
  `crates/sema-cli`, `crates/sema-ffi`.
- `sema spec check` that validates decision IDs, local links, phase gates, and
  generated grammar/projection freshness.
- Machine-readable decision registry generated from the docs.

Exit:

- All docs in this corpus are link-clean.
- Every open question has a status in [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md).
- The implementation can fail closed when a decision is missing.

### P0.2 `libsema` Runtime Wedge

Deliver:

- `libsema` C ABI with stable handles for text, embeddings, models, and event
  spans.
- Static embedding fast path, content-hash interner, and vector cache.
- `Sim` result type with score, threshold, model id, calibration id, and
  evidence pointer.

Exit:

- Python and Node wrappers can compute exact equality, semantic similarity, and
  diagnostics over shared runtime handles.
- No contract or policy API claims non-bypassable enforcement in the wrappers.

### P0.3 Scheduler and Journal

Deliver:

- Actor-lane scheduler with bounded queues and explicit CPU/RAM/model budgets.
- Append-only event journal for model calls, semantic checks, policy decisions,
  and replay seeds.
- `sema top` for lanes, queues, model residency, and budget pressure.

Exit:

- Replaying a recorded toy pipeline reproduces semantic operator results.
- Over-subscription produces typed `BudgetExceeded` or queued work, not OOM.

### P0.4 Adoption Bridges

Deliver:

- `pip install sema` wheel via PyO3/maturin over the C ABI.
- `npm i @sema/core` via napi-rs over the C ABI.
- Arrow/DLPack path for embeddings/tensors.

Exit:

- Python and TypeScript examples use Sema runtime features inside existing
  applications.
- The docs state the wedge is advisory where language enforcement is absent.

### P0.5 Prototype Spikes That Close Phase-1 Gates

Mandatory spikes:

1. Cranelift and LLVM from one lowered `sema` IR subset.
2. Static embedder vs small-transformer equality calibration.
3. Mutation threshold and compile-latency sampling for `assure`.
4. Python inline confinement benchmark vs isolated worker overhead.
5. Keyword user test for `simulate`, `monitor`, and `ported`/`absorb`.
6. Grammar-constrained emission benchmark with 2026 model basket.
7. Semantic-hash normalization on refactor-heavy examples.
8. Monitor compiled-prior and production-burn-in protocol.
9. Registry trust skeleton: ownership, revocation, threshold metadata, model
   artifact rollback.
10. Operator syntax and field-contract spike: existing-token overloads,
    custom-token grammar, inline field descriptors, boundary normalizers, and
    constrained-emission reliability over `examples/semantic-library`.
11. Bridge authoring and holistic-`sem` spike: `bridge` declarations over
    Python/TypeScript/C files, inline `begin`/`end` foreign blocks, hybrid
    double-extension files, struct/function/operator descriptors, and
    re-validation behavior over `examples/hybrid-interop`.
12. Interpolation, pattern, and SQL spike: `f"..."`, `re"..."`, `sql"..."`,
    `match` cases, typed captures, `validate` boundaries, database effect
    inference, and constrained-emission reliability over `examples/finops-ledger`.
13. Template/context spike: `template`, role blocks, `Prompt[T]`, `context`
    state machines, `use template`/`use context`, token-budget diagnostics,
    slot diffs, role-injection policy, and constrained-emission reliability over
    `examples/semantic-library`.
14. Compact syntax spike: policy `allow:` / `forbid cap:` / `examples:` blocks
    and bridge `expose:` groups desugar to the repeated canonical AST, preserve
    per-item diagnostics/comments, round-trip through the formatter, and remain
    reliable under constrained emission over every example policy file.
15. Config/DI spike: `args`, `config`, `container`, `component`, `provide`, and
    `inject` parse into a typed wiring graph; validate YAML/env/CLI precedence,
    redacted provenance, model sampling config injection, missing/ambiguous
    providers, and lifetime errors over `examples/finops-ledger/src/config.sema`.
16. Tap collector spike: `collector` declarations and reserved `|>` tap
    expressions parse into non-interfering `observe.record` events; validate
    type preservation, retention bounds, stack shape checks, exporter policy
    denial, replay/export behavior, and constrained-emission reliability over
    `examples/finops-ledger/src/metrics.sema` and `src/reconcile.sema`.
17. Native parallelism spike: contextual `parallel`, typed `=>` lambdas, and
    `worker` profiles parse into structured concurrency IR; validate
    type/effect union, immutable capture diagnostics, deterministic merge,
    unordered reducer constraints, `on_error` modes, worker auto defaults,
    cancellation inheritance, collector propagation, model-call batching, and
    constrained-emission reliability over `examples/finops-ledger/src/reconcile.sema`.
18. Modules and events spike: per-declaration `pub` visibility and
    package-root import resolution (LANGUAGE §5.18); `event` payload
    declarations, `emit` effect inference, and static `subscriber` blocks with
    bounded queues and delivery-graph warnings (LANGUAGE §5.19); grammar/spec
    fixtures plus constrained-emission reliability over
    `examples/finops-ledger`.

Exit:

- Each spike either closes a gate or records the weakened fallback in
  [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md) and [ROADMAP.md](./ROADMAP.md).

## 5. Phase 1 - Language v0.1

Phase 1 proves non-bypassable enforcement in a small language.

### M1.0 Governance Core

Deliver first:

- `policy` declaration grammar and attachment points.
- Canonical capability/effect rows: `fs.read`, `fs.write`, `net.connect`,
  `net.listen`, `proc.spawn`, `code.exec`, `code.gen`, `code.patch`,
  `model.invoke`, `model.embed`, `model.load`, `db.read`, `db.write`,
  `db.schema`, `ffi.call`, `package.install`, and `policy.change`.
- Taint labels `untrusted < validated < trusted`.
- Policy examples with compile-checked allow/deny cases.
- Execution journal events for every policy decision.
- Registry trust baseline: threshold metadata, Sigstore transparency, signer
  revocation, compromised registry/operator response, and model-poisoning
  rollback story.

Exit:

- A prompt-injected generative call under `policy no_exec` cannot execute
  generated code, spawn children, or widen its authority — proven at M1.0
  against a raw runtime model call through the policy engine, and re-run
  verbatim against the minimal `simulate` deliverable when M1.2 lands it.
- Policy cannot be weakened from below by generated code or healer code.

### M1.1 Compiler Frontend and Type Spine

Deliver:

- PEG parser and lossless AST.
- Public AST/semantic graph API.
- Module system: manifest package roots, `import`/`from ... import`,
  per-declaration `pub` with module-private default, cyclic-import rejection
  (LANGUAGE §5.18).
- Effect rows and capability checking.
- Gradual guarantee lattice with deterministic, statistical, and best-effort
  labels.
- Soft-keyword handling and edition plan.

Exit:

- The compiler rejects implicit boolification of graded semantic values.
- Every effectful construct has a typed effect row.

### M1.2 Deterministic Contracts and Semantic Operators

Deliver:

- `require`, `ensure`, `check`, `invariant`.
- `sem` descriptors and canonical flattening.
- `~=` returning `Sim`, with calibrated branch syntax.
- `semantics(...)` as pinned judge call with evidence.
- Model declarations with pinned ids, roles, and calibration ids.
- Minimal `simulate def` (per ROADMAP §4.2, the arbiter): `by`-bound pinned
  model, two-phase generation (unconstrained reasoning, grammar-constrained
  emission), contract gates on the typed candidate, `untrusted` result
  labeling. SMC steering, remedy loops, and advanced protocols are Phase 2A.
- `monitor` capture, warn/degrade only (OQ-01; ROADMAP §4.2): declared and
  compiler-derived input monitors, compiled baseline priors from verification
  runs, anytime-valid runtime comparison with `warn`/`degrade` actions.
  Without this, monitor-or-decay would decay every calibrated
  `~=`/`semantics(...)` site in this milestone to `best_effort`.
- `event`/`emit`/`subscriber` mechanics (LANGUAGE §5.19): emit-site payload
  contracts, journaled bounded-queue delivery, subscriber policy envelopes,
  and the prelude lifecycle events backing monitor verdict arms and
  `alert(...)`.

Exit:

- A failed contract produces a failed value that cannot flow onward.
- A semantic branch records threshold, model id, calibration id, and monitor
  dependency.
- The M1.0 no-exec confinement check passes verbatim against the minimal
  `simulate`.
- A calibrated site without an active monitor decays to `best_effort` with a
  diagnostic; a covered site keeps `statistical(alpha)`.

### M1.3 Verification Engine L0/L1

Deliver:

- `assure bronze|silver|gold`.
- Deterministic property generation from signatures and contracts.
- Mutation adequacy gates and amber/green/red verdicts.
- Counterexample CAS and replay.
- Concolic pass over the Sema IR for deterministic code paths.

Exit:

- Weak evidence cannot yield green.
- Every red verdict has a shrunk, replayable counterexample and blame label.

### M1.4 Tooling and Distribution

Deliver:

- CLI: `sema check`, `sema verify`, `sema run`, `sema top`, `sema doctor`.
- LSP diagnostics with statistical evidence fields.
- Tree-sitter grammar or generated equivalent.
- VS Code extension skeleton.
- `llms.txt`, agent skill, doctested examples, and few-shot corpus generated
  from docs-as-spec.

Exit:

- Current model basket meets the Phase-1 fluency target from
  [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md#3-consolidated-inventory), OQ-09.

## 6. Phase 2A - Governed Generation Substrate

Phase 2A scales generated artifacts only after M1.0-M1.4 make them governable.

Deliver:

- `simulate` extensions over the Phase-1 minimal core (M1.2): SMC-steered
  contract conditioning, budgeted remedy loops, and advanced generative
  protocols (session-typed multi-turn exchanges).
- WASM component tier for generated JS/TS and `python.isolated` for untrusted
  Python.
- Governed package manifests enforced at resolution.
- `ported` gauntlet MVP: grammar-constrained candidate generation, differential
  tests, mutation gate, fallback to `native` bind on failure.

Exit:

- No generated executable artifact can escape its originating policy envelope.
- Foreign generated code never runs inline.
- Registry/package trust gates are live for pure Sema packages and honest for
  foreign payloads.

## 7. Phase 2B - Healing and Statistical Scale

Phase 2B adds the expensive and research-sensitive AI-native loops.

Deliver:

- L2 statistical verifier calibration artifacts.
- L3 adversarial-generative verifier lane that distills findings into L1.
- Supervised healing synthesis: patch overlay, replay, gauntlet, shadow/canary,
  rollback.
- Heal-on-drift only after the burn-in/changepoint theory and monitor protocol
  are implemented.
- Semantic debugging/DAP v2.

Exit:

- A Sema rewrite of a Cortex/Codex-class workflow deletes at least 80% of the
  external harness machinery while preserving task success.
- AgentDojo-style prompt-injection evaluation confirms policy utility does not
  collapse.

## 8. Phase 3 - Edge Profile

Phase 3 proves the forcing function: adaptive on-device systems.

Deliver:

- Embedded runtime profile with static embedding model, bounded SMG T0, and
  no-network default.
- Engine choice for the smallest profile after ExecuTorch/GGML spike.
- Hard-real-time precondition checks where claimed.
- On-device canary analog for stateful/effectful functions.

Exit:

- The edge demo synthesizes dynamics, verifies generation, detects drift, and
  degrades or heals under declared budgets on one embedded-class device.

## 9. Phase 4 - AION / Sema-Linux

Phase 4 makes Sema part of the OS substrate.

Deliver:

- Signed Sema capability manifests consumed by AION.
- Broker-enforced runtime policy with compiler-generated audit context.
- OS-level model artifact management and semantic-memory services.
- eBPF/LSM or equivalent enforcement where the platform supports it.

Exit:

- Static Sema confinement and dynamic AION brokering compose without ambiguous
  failure attribution.

## 10. Validation Backend

Use a signal-news-style backend as the first real product validation target.

Phase ladder:

1. **P0:** existing Python/TS backend calls `sema-rt` for embeddings,
   similarity, scheduler diagnostics, and event journaling.
2. **P1:** rewrite the article ingestion, clustering, and alert-policy core in
   Sema. Use `policy` for network/filesystem boundaries and `assure` for
   deterministic transforms.
3. **P2:** add `simulate` summarization/categorization, monitor drift on output
   distributions, and governed healing for parser/source changes.
4. **P3:** run a reduced no-network edge variant over cached feeds.

Acceptance:

- The Sema version removes external harness hooks for schema validation,
  semantic checks, policy gates, and repair loops.
- Failures produce replayable journals and compiler/tooling diagnostics.
- Runtime resource pressure is visible in `sema top`.

## 11. Deployment and Rollback

Every phase ships non-production first with pinned artifacts:

- Runtime releases: signed binaries, previous version retained, journal replay
  compatibility check before promotion.
- Policy snapshots: signed, monotonic version floor, rollback only to an
  explicitly still-allowed snapshot.
- Registry artifacts: TUF-style threshold metadata, transparency-log inclusion,
  revocation path for signer/OIDC compromise, and quarantine for poisoned model
  artifacts.
- Calibration baselines: versioned, never mutated in place; new model or burn-in
  windows create new calibration ids.
- Bridge packages: py-wheel/npm rollback keeps ABI compatibility matrix and
  disables new surfaces before removing old ones.
- Cortex/OpenClaw adapters: feature flags allow disabling Sema integration
  without touching channel/session execution.

## 12. Risk Burn-Down Order

| Risk | Burn-down path | Stop condition |
|---|---|---|
| Language is absorbable by Python libraries | Keep Phase 0 honest, then prove M1.0 non-bypassable enforcement | If M1.0 cannot enforce policy better than a harness, stop language work |
| Monitor semantics overclaim | Ship warn/degrade first, no green without calibration and active monitor | Any missing monitor downgrades to best_effort |
| Interop becomes the project | One C ABI, py-wheel and npm core first, all other bridges gate on staffing | CI/staffing model fails |
| Registry trust ships too late | Phase 1 package surfaces require ownership, revocation, threshold metadata, and poisoning response | Trust model cannot fail closed |
| Healing is unsafe theater | Restart/degrade first, synthesis behind policy/replay/gauntlet/canary | Any patch without deterministic acceptance stays rejected |
| LLMs cannot write Sema | Docs-as-spec, examples, grammar, few-shot corpus, measured fluency | Phase-1 target missed after repair loop |
| Embedded profile is too heavy | T0 SMG budget, static embedder, evictable caches, no hard-RT claim until proven | P3 device cannot meet declared budgets |

## 13. First Implementation Slice

The first code slice should be deliberately small:

1. Rust workspace and CLI skeleton.
2. `libsema` text/interner/embedding cache with deterministic hash identity.
3. `Sim` result type and exact/semantic equality API.
4. Event journal for equality calls.
5. Python and Node wrappers over the C ABI.
6. `sema top` over a single bounded actor lane.
7. Docs/spec checker to keep this corpus and generated projections aligned.

This slice validates the C ABI, embedding economics, scheduler shape, and wedge
adoption path without touching the hardest unsolved guarantees.

## 14. Native Agent And Circuit Slice

The agent-native slice is implemented behind the existing governance and
contract membranes:

1. Soft `agent`/`circuit` declarations with structured AST nodes, static typed
   I/O/effect/budget assurance, reflection, LSP, tree-sitter, and editor parity.
2. Runtime-owned typed model/tool loops, dynamic `AgentSpec` admission under a
   monotonic `AgentEnvelope`, and pluggable `@provides("agent.execute")` adapters.
3. One durable local `WorkTree` owner with recursive grafting, owned tasks,
   aggregate budgets, segmented journals, memoized leaves, content-addressed
   outputs, conservative reconciliation, and circuit CLI administration.
4. Bounded isolated-session fan-out for read-only/disjoint static agents;
   dynamic, policy-local, or mutating work serializes.
5. General staged-code admission followed by the stricter `Code[Agent]` path;
   execution is dual-gated by `code.exec` and `agent.spawn`.
6. Domain-neutral roles, orchestration/completion combinators, and research,
   software-delivery, and scientific-correction examples.

The acceptance gate is the grammar/editor drift suite, Rust default and
real-model builds, full Rust tests, strict example runs, silver assurance,
governance posture tests, and the Cortex mapping checks.
