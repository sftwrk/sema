---
title: Examples Overview
description: A bounded tour of worked Sema projects, their per-project prerequisites, scientific sources, and verification limits.
---

Sema ships **worked example projects** under `examples/`, with `src/*.sema`,
project configuration and a `main()` entry point. Run the original project rather
than extracting one module from its generated gallery. Execution depends on that
project's providers, assets and foreign tools; a gallery entry is not a release
qualification. After satisfying its prerequisites, use the project workflow:

**Project workflow (shell) — run from the repository root after this project’s prerequisites are met; these are commands to execute, not retained pass results.**

```bash
sema check examples/finops-ledger              # static checks
SEMA_STRICT=1 sema run examples/finops-ledger  # execute, failing hard on any degradation
sema assure examples/finops-ledger --grade gold  # run tests + fuzz properties + mutation-test
```

Many project manifests explicitly enable `[engine] deterministic = true`. That
is a hermetic **model test engine**, not a blanket offline mode: it does not
replace Python, Node, C compilers, OpenMM, files, downloads, or real network calls.
Pure examples need no model engine. Real generation and judging require a
configured provider/model; missing setup fails rather than silently using a
mock. Hash embeddings are deterministic but still require `model.embed`.

A manifest's requested assurance grade is configuration, not evidence that the
project passed it. No `gold` pass is claimed here without a retained report
binding the source revision, toolchain, command, date and outcome. Contracts on
model output do not establish scientific or clinical validity.

Top-level projects discovered by the reference generator have gallery pages under
[Reference › Examples API](/reference/examples-api/finops-ledger/), reflected
directly from its source — signatures, effect rows, structs, and docstrings.

:::tip
New to the language? Start with [First Program](/start/first-program/) and the
[Mental Model](/start/mental-model/), then read `polymorphism` and `research-agent`
below — the two most self-contained end-to-end programs.
:::

## Per-project prerequisites

Read the selected project's current `sema.toml`, README and source before running.
The source links below identify setup, not retained execution results. A default
`gold` setting does not prove that any tests passed. Real integrations need their
own providers and authorization; the model test engine does not fabricate them.

| Project | Checked-in setup and external boundary |
|---|---|
| [finops-ledger](https://github.com/Xpitfire/sema/tree/main/examples/finops-ledger) | Explicit deterministic engine and `LedgerOps` policy; bounded local ledger workflow, not a qualified payment integration. |
| [trial-safety](https://github.com/Xpitfire/sema/tree/main/examples/trial-safety) | Explicit deterministic engine, `TrialSafetyOps` and audit journal configuration; clinical/human workflows are not medical validation. Review the current source status before execution. |
| [crisis-logistics](https://github.com/Xpitfire/sema/tree/main/examples/crisis-logistics) | Explicit deterministic engine and `CrisisService`; real agency/network integrations require providers. |
| [robotics-cell](https://github.com/Xpitfire/sema/tree/main/examples/robotics-cell) | Explicit deterministic engine and `CellRuntime`; live hardware requires authorized device providers, not a test-engine switch. |
| [agent-research](https://github.com/Xpitfire/sema/tree/main/examples/agent-research) | Explicit deterministic model fixture; real research requires configured model/tool providers. |
| [agent-software](https://github.com/Xpitfire/sema/tree/main/examples/agent-software) | Explicit deterministic model fixture; review patch authority before a real tool-backed run. |
| [agent-scientific](https://github.com/Xpitfire/sema/tree/main/examples/agent-scientific) | Explicit deterministic agent fixture; auditor output is not external theorem or experiment validation. |
| [research-agent](https://github.com/Xpitfire/sema/tree/main/examples/research-agent) | Explicit deterministic engine and embedded stdlib; real model quality is not tested by this profile. |
| [semantic-library](https://github.com/Xpitfire/sema/tree/main/examples/semantic-library) | Explicit deterministic engine and `LibrarySynthesis`; inspect the current project status and source contracts before execution. |
| [hybrid-interop](https://github.com/Xpitfire/sema/tree/main/examples/hybrid-interop) | Actual Python interpreter, Node and C compiler; foreign sources run in real workers/shared libraries even with deterministic model calls. |
| [graphrag](https://github.com/Xpitfire/sema/tree/main/examples/graphrag) | Explicit deterministic engine and local corpus; external host integration has separate bridge requirements. |
| [sdk-demo](https://github.com/Xpitfire/sema/tree/main/examples/sdk-demo) | Explicit deterministic text/agent profile and its checked-in SDK module; real model execution requires the corresponding configured backend. |
| [sdk-multimodal](https://github.com/Xpitfire/sema/tree/main/examples/sdk-multimodal) | Python and checked-in fixture assets for the default bridge profile; development-only real adapters require `scripts/build-sdk.sh`, its managed interpreter, `SEMA_SDK_MULTIMODAL_BACKEND=real` and model artifacts. |
| [polymorphism](https://github.com/Xpitfire/sema/tree/main/examples/polymorphism) | Pure language example; no model opt-in. The manifest carries its larger assurance execution bound. |
| [ai-console](https://github.com/Xpitfire/sema/tree/main/examples/ai-console) | Explicit deterministic AI fixture; model-backed production behavior needs configured providers/artifacts. |
| [biological-computer](https://github.com/Xpitfire/sema/tree/main/examples/biological-computer) | Native physics plus calibration assets; atomic focus requires project `uv sync`, the managed Python/OpenMM environment and public structure downloads. A requested unavailable MD platform fails. |

## Governance & finance

Regulated, high-stakes workflows: policy-confined capabilities, adversarial
inputs, trust labeling, audit trails, and monitored public output.

- **[finops-ledger](/reference/examples-api/finops-ledger/)** — Regulated payment
  reconciliation and anomaly review. Adversarial documents, taint/endorsement,
  typed SQL, tap collectors, native config/DI, and native parallel map/search.
- **[trial-safety](/reference/examples-api/trial-safety/)** — Clinical-trial
  adverse-event review. PII policy, human adjudication, calibrated extraction, and
  a deliberate no-autonomous-medical-action stance.
- **[crisis-logistics](/reference/examples-api/crisis-logistics/)** — Multi-agency
  disaster-response dispatch. Cross-agency policy, semantic deduplication, route
  planning, and monitored public briefings.
- **[robotics-cell](/reference/examples-api/robotics-cell/)** — Warehouse robotics
  recovery and maintenance. Physical monitors, session-typed protocols, structured
  concurrency, and patch-scoped `supervise`/`heal`.

## Agents & reasoning

Native typed agents, durable circuits, and the lower-level neurosymbolic pieces
for building custom reasoning loops. Start with the
[Native Agents and Durable Circuits guide](/guides/agents-and-circuits/).

- **[agent-research](/reference/examples-api/agent-research/)** — Native
  research fan-out/fan-in with `parallel [agent(x) for x in xs]`, bounded model
  calls, ordered evidence, and typed synthesis.
- **[agent-software](/reference/examples-api/agent-software/)** — An
  explorer→engineer→hardener circuit with an owned spawned task and typed patch
  handoff.
- **[agent-scientific](/reference/examples-api/agent-scientific/)** — A failed
  theorem/experiment path dynamically admits a bounded proof auditor under an
  `AgentEnvelope`; deterministic verification gates publication.

- **[research-agent](/reference/examples-api/research-agent/)** — A compact
  search-then-write pipeline built entirely on the Sema standard library:
  provenance citation ids, `semantic.dedup`, a belief-driven `loop_until`, ambient
  `with meter`, and typed-report rendering (`std.document`).
- **[semantic-library](/reference/examples-api/semantic-library/)** — Book and
  paper knowledge operations. User-defined semantic operators, native prompt
  templates, and role-aware `context` state machines.

## Interop & SDK

Reusing existing ecosystems and driving real models through native Sema surfaces.

- **[hybrid-interop](/reference/examples-api/hybrid-interop/)** — Existing
  Python/TypeScript/C code wrapped by Sema. Typed `bridge` membranes, inline
  foreign glue, holistic `sem` descriptors, and re-validation at the boundary.
- **[graphrag](/reference/examples-api/graphrag/)** — A GraphRAG backend in Sema,
  with a deterministic local-corpus reference. Compare only the fields and
  tolerances covered by the retained reference harness, not all model behavior. Module/namespace
  layout and in-process host entry points for a Python/TS bridge.
- **[sdk-demo](/reference/examples-api/sdk-demo/)** — Using the Sema SDK
  (`ai.sema`): text generation, embedding similarity, and a tool-using agent where
  your Sema functions *are* the tools.
- **[sdk-multimodal](/reference/examples-api/sdk-multimodal/)** — End-to-end
  multimodal via the SDK: captioning, OCR, VQA, and a TTS→STT speech round-trip
  behind native Sema functions. The checked-in `fixture` profile executes a real
  Python bridge and validates assets/WAV structure; it is not ML-quality evidence.
  The explicit development-only `real` profile requires the SDK environment and
  model artifacts and never falls back to fixture results.

## Language features

Focused tours of the surface syntax and the native AI capabilities.

- **[polymorphism](/reference/examples-api/polymorphism/)** — The whole trait trio
  in one runnable program: header conformance, out-of-line `impl`, enum
  conformance, bounded generics, default methods, supertraits, and trait objects —
  in a functional style. No classes; traits and ADTs only.
- **[ai-console](/reference/examples-api/ai-console/)** — A deterministic tour of
  the native AI surface: prompt templates and composition debugging, multimodal
  messages, token streaming, batched/distributed generation, reduced-precision
  numeric widths, and operator overloading.

## Scientific showcase: a bounded multiscale model

[biological-computer source and setup](https://github.com/Xpitfire/sema/tree/main/examples/biological-computer)
models glucose-stimulated insulin secretion, not a clinically validated digital
patient. The [source registry](https://github.com/Xpitfire/sema/blob/main/examples/biological-computer/src/units_and_sources.sema)
distinguishes literature inputs, derived quantities and engineering choices;
the [fidelity ledger](https://github.com/Xpitfire/sema/blob/main/examples/biological-computer/src/ledger.sema)
records approximations by stable A-number. These are source links, not fresh
external-link checks or a substitute for a run's artifact hashes.

| Level | Real producer | Bound on the interpretation |
|---|---|---|
| Organism | Native `physics.network`, Topp βIG model | Organism focus uses the Φ(G) closure over 2–25 mM (A11), not live islet pulsatility. |
| Islet | Native network plus diffusion field | Live coupled secretion at the shared clock; α/δ geometry is passive (A1), packed geometry is then static (A2), vessels are procedural (A3). |
| Cell | Native Brownian/motor particles and multi-jump Gillespie | Conditional selected-cell calcium/time while coarser clocks are held (A19); not simultaneous fine/coarse electrical dynamics. |
| Molecular | One-to-one Brownian/WCA/Doi particles | Prescribed neutral 1 mM dilution assay in a 120 nm periodic cube with 10% mobile crowders (A8), not acidic granule lumen or resolved pore transport. |
| Atomic | Actual background OpenMM, ff14SB/TIP3P/PME and ions | Selected insulin structure; Zn removal and 10 ps initial relaxation are explicit approximations (A9), not equilibrium, NVE or PMF evidence. |

The molecular assay reports concentration from actual particle count/volume
(about 0.9994 mM after integer sampling), with outside condensed/released
inventory accounted separately. There are no packet weights or chemistry-rate
rescaling. The 0.01 ns Brownian step and equal-duration 0.005 ns comparisons
address numerical stability, not exact crowded kinetics. Rejected overlapping
reaction placements, unresolved orientation and interacting Kd/rates remain
explicit limitations. Ideal noninteracting calibration is not experimental
validation of the crowded assay.

Frames use stream ids 1/2/3/4/5/40 for atomic/molecular/cell/islet/organism/field,
with entity, generation and topology identity. Focus changes hold or synchronize
clocks rather than inventing a continuously live trajectory at every level;
atomic samples are stroboscopic, not interpolated vibrations (A10). Producer
availability is separate from viewer acceptance; this page makes no lower-scale
UI acceptance claim. Historical calibration, recomputed startup checks and
unmeasured live science bands are distinct evidence classes in the project.

Primary sources retained by their source keys include
[Topp-CellML](https://models.cellml.org/exposure/a7154c15fe077d01f7bab9363c78e297/topp_promislow_devries_miura_finegood_2000.cellml/view),
[IOM2-paper](https://www.frontiersin.org/journals/physiology/articles/10.3389/fphys.2021.781581/full),
[CWS08](https://pmc.ncbi.nlm.nih.gov/articles/PMC2517041/),
[EC09](https://doi.org/10.1088/1478-3975/6/4/046001), and
[ff14SB](https://doi.org/10.1021/acs.jctc.5b00255).
Atomic preparation fingerprints downloaded
[3W7Y](https://www.rcsb.org/structure/3W7Y),
[6S34](https://www.rcsb.org/structure/6S34) and
[1MSO](https://www.rcsb.org/structure/1MSO) artifacts; retain the actual run's
digests rather than copying invented hashes into prose. Consult the
[physics contract](https://github.com/Xpitfire/sema/blob/main/docs/PHYSICS.md) and
[scientific conformance ledger](https://github.com/Xpitfire/sema/blob/main/impl/scientific-conformance.json)
for per-operation limits: a contract or citation alone is not release evidence.

## The neurosymbolic port

`examples/neurosymbolic-port/` is a special corpus: it reproduces in Sema the
behaviour of hand-rolled Python patterns through bounded deterministic
comparisons. Each pattern lives in its own subproject with a `src/main.sema` whose
`main()` returns a vector compared against a golden emitted by the Python
reference (`reference/<name>_ref.py`), asserted in
`crates/sema-runtime/tests/equiv_neurosymbolic.rs` — with no Python or network
needed at test time.

The subprojects (`belief/`, `provenance/`, `usage/`, `budget/`, `cache/`,
`loop/`, `document/`, `meter/`, `dedup/`, `purify/`) each replace a chunk of
hand-threaded Python — a Beta-Bernoulli confidence tracker, a heavyweight usage
tracker, `(result, usage)` tuples, a long agentic search loop — with a Sema
standard-library construct or a native scope. Because the ports now `import` from
`std.*`, these fixtures exercise selected standard-library paths, not all 22
modules or all possible inputs. Numeric golden fields use a `1e-6` tolerance,
other fields exact comparison; embedding deduplication and metering have
separate behavioral assertions. Live LLM quality is outside this equivalence
claim. Each subproject is a Sema project:

**Project commands (shell) — operate on the complete checked-in fixtures from the repository root; not standalone Sema snippets.**

```bash
sema run examples/neurosymbolic-port/loop
sema check examples/neurosymbolic-port/dedup
```

:::note
The `neurosymbolic-port` subprojects are equivalence-test fixtures and do not have
individual gallery pages under Reference › Examples API. Read them directly under
`examples/neurosymbolic-port/`, or see the worked application built on the same
standard library in [research-agent](/reference/examples-api/research-agent/).
:::

## Next

- [Reference › Examples API](/reference/examples-api/ai-console/) — the generated,
  reflected page for each project.
- [CLI reference](/reference/cli/) — every `sema` command and flag.
- [Verification](/neurosymbolic/verification/) — the model behind `sema assure`.
