# Cortex SEMA

### A general-purpose neurosymbolic programming language under active development.

*Statistical inference and formal reasoning as native peers* — "ask a model" and "prove a property" are equally first-class. Cortex SEMA (Semantic Execution & Model Assurance) is a language, compiler, and runtime in which the machinery that today makes LLM-driven software barely reliable (grammars, AST context, type checkers, linters, validators, hooks, policies, repair loops) is **native to the language**, not a post-hoc harness bolted around a stochastic model. The source language, CLI, packages, imports, and file extension keep the short technical name `sema`. Unlike neurosymbolic logic DSLs (Scallop, DeepProbLog) where neural nets are predicates in a reasoner, Sema is a general-purpose language where neural inference (`~=`, semantic operators, models) and symbolic machinery (effect types, contracts, grammar-constrained decoding, a CAS) are co-native. See [`docs/NEUROSYMBOLIC.md`](docs/NEUROSYMBOLIC.md).

> **Status:** working reference implementation (Rust) + design corpus. Lexer/parser/AST, tree-walking runtime, opt-in bytecode VM, CLI, LSP, math/CAS engine, native tensors, real local GGUF inference on the GPU, and editor tooling have implemented bounded slices. See [`impl/STATUS.md`](impl/STATUS.md) for current evidence and [`docs/PRODUCTION-READINESS.md`](docs/PRODUCTION-READINESS.md) for the explicit no-ship gaps.
>
> **Try it:** build from source with `scripts/install.sh`, then run `sema run examples/graphrag` (add `SEMA_VM=1` for the bytecode VM) and `sema add numpy==2.4.6` to resolve an exact PyPI version into a hash-locked project environment. The `sema-lang` CLI wheel, `sema-lang-sdk`, and `sema-lang-native` are local no-ship candidates; none is reserved or published. Highlights: [`docs/VERDICT.md`](docs/VERDICT.md), [`docs/NEUROSYMBOLIC.md`](docs/NEUROSYMBOLIC.md), [`docs/INSTALL.md`](docs/INSTALL.md), [`sdk/`](sdk/) (the multimodal SDK), [`experiments/graphrag/`](experiments/graphrag/) (Python-vs-Sema bit-exact parity).
> **Name:** The product name is **Cortex SEMA**, expanded as **Semantic Execution & Model Assurance**. `Sema` remains the deliberately short technical alias used by the `sema` CLI, `.sema` files, packages, imports, and code examples.
> **Lineage:** [SymbolicAI](https://github.com/ExtensityAI/symbolicai) ([arXiv:2402.00854](https://arxiv.org/abs/2402.00854)) → Cortex/Synapse (governed harness) → [AION](https://github.com/Xpitfire/aion) (AI-native OS) → **Sema**.

## Why

Coding agents work because of their harness, not despite it: constrained decoding rescues syntax, repo maps and AST context rescue relevance, linters/type checkers/hooks rescue correctness, repair loops rescue completeness. That machinery is essential — and it lives in the wrong place: outside the language, reimplemented per-harness, bypassable by construction, and unusable on-device. Sema moves it into the syntax, the compiler, and the runtime, targeting governed, verified-at-generation, self-healing software — down to embedded/robotics systems that synthesize and adapt code at runtime.

## Reading order

1. [`docs/BRIEF.md`](docs/BRIEF.md) — founder requirements baseline plus accepted amendments.
2. [`docs/OPEN-QUESTIONS.md`](docs/OPEN-QUESTIONS.md) — consolidated review-gate rulings and phase ownership for unresolved questions.
3. [`docs/VISION.md`](docs/VISION.md) — thesis, evidence, differentiators, killer apps, success criteria, honest preconditions.
4. [`docs/LANGUAGE.md`](docs/LANGUAGE.md) — **flagship**: surface syntax, full construct catalog, type system, grammar sketch, worked example.
5. [`docs/SYNTAX.md`](docs/SYNTAX.md) — authoring reference for concrete syntax, semantic descriptors, operator definitions, bridge declarations, interpolation, matching, SQL templates, native prompt templates, config/dependency injection, tap collectors, and native parallelism.
6. [`docs/THEORY.md`](docs/THEORY.md) — formal foundations and the guarantee map.
7. [`docs/RUNTIME.md`](docs/RUNTIME.md) — substrate, model subsystem, scheduler/resource governor, semantic memory, execution journal, healing.
8. [`docs/INTEROP.md`](docs/INTEROP.md) — Python/TypeScript bridges both directions, C ABI, data plane, `native`/`port` pipeline, packaging.
9. [`docs/GOVERNANCE.md`](docs/GOVERNANCE.md) — `policy` semantics, capabilities, enforcement stack, injection containment, governed package manager.
10. [`docs/TOOLCHAIN.md`](docs/TOOLCHAIN.md) — compiler pipeline, verification engine, LSP/VS Code/DAP, semantic debugging, docs-as-spec.
11. [`docs/ROADMAP.md`](docs/ROADMAP.md) — criteria-gated phases P0–P4, feature-completeness definitions, self-testing program, risks.
12. [`docs/IMPLEMENTATION-PLAN.md`](docs/IMPLEMENTATION-PLAN.md) — build program, workstreams, acceptance gates, first implementation slice.
13. [`docs/REVIEW-2026-07-07.md`](docs/REVIEW-2026-07-07.md) — recovered review-gate record.
14. [`examples/README.md`](examples/README.md) — substantial non-runnable source examples for syntax, policy, monitor, healing, and interop review.

## Research corpus (`docs/research/`)

Twelve cited research documents ground every design decision:

| Doc | Topic |
|---|---|
| [01-symbolicai](docs/research/01-symbolicai.md) | SymbolicAI deep-dive — the direct ancestor: primitives, contracts, engines, Python-hosting limits |
| [02-aion-os](docs/research/02-aion-os.md) | AION AI-native OS — paper + Rust POC as substrate vision |
| [03-harness-archaeology](docs/research/03-harness-archaeology.md) | Evidence that reliability lives in the harness; mechanism → native-construct map |
| [04-ai-native-languages](docs/research/04-ai-native-languages.md) | SOTA: LMQL, DSPy, BAML, SGLang, Jac/MTP, AICI, LOTUS … and the gap matrix |
| [05-pl-theory-guarantees](docs/research/05-pl-theory-guarantees.md) | Oracle semantics, effects, refinement/gradual typing, conformal calibration |
| [06-runtime-substrate](docs/research/06-runtime-substrate.md) | Rust/MLIR vs alternatives; llama.cpp/MLX/ONNX; embeddings-on-every-string feasibility numbers |
| [07-interop](docs/research/07-interop.md) | PyO3/free-threading, napi-rs/WASM, Arrow; Mojo/Julia/Gleam case studies |
| [08-policy-governance](docs/research/08-policy-governance.md) | Object capabilities, Landlock/seccomp/eBPF, IFC, CaMeL, Cedar, supply-chain vetting |
| [09-verification-testing](docs/research/09-verification-testing.md) | Property testing, fuzzing, mutation adequacy, LLM test-gen, incremental verification, blame |
| [10-self-healing-drift](docs/research/10-self-healing-drift.md) | OTP supervision, MAPE-K, program repair evidence, runtime verification, drift detection |
| [11-semantic-memory](docs/research/11-semantic-memory.md) | Code property graphs, stack-graphs, Salsa incrementality, embedded vector search, provenance |
| [12-syntax-dx](docs/research/12-syntax-dx.md) | Syntax-family evidence, error-message design, LSP/tree-sitter/DAP, adoption empirics |

## Boldest design rulings (see decision records in each doc)

- **A standalone compiled language, not a framework/DSL** — library-level enforcement is bypassable by construction; every surveyed DSL either died or stopped at the schema boundary (VISION V1).
- **Pythonic indentation surface, explicitly *not* a Python superset** (LANGUAGE, per Mojo/Codon evidence).
- **Polymorphism is trait-based, not class-based** — there are no classes and no implementation inheritance. Reuse and interface polymorphism come from `trait`s with **default (provided) methods**, **supertraits** (`trait Ord (Eq):`), **bounded generics** (`def f[T: Ord](...)`), and **trait objects** (`list[Shape]` — a heterogeneous collection dispatched by runtime type, with `value is Trait` for narrowing), over `struct`/`enum` + composition. Conformance is *checked*: a declared trait with an unimplemented required method (its own or a supertrait's, uncovered by a default) is a `sema check` error. The modern answer to inheritance — shared behavior and open-world dispatch without a class hierarchy (LANGUAGE §3.9, `examples/polymorphism`).
- **`~=` returns a graded `Sim` value, never a bool**; branching on it requires a calibrated judge and types the region `statistical(α)` — statistical obligations decay to `best_effort` at the type level without an active monitor (LANGUAGE/THEORY).
- **User-defined semantic operators are typed declarations**, not runtime mixins: `operator` / `simulate operator` carry effects, policies, contracts, and semantic postconditions (LANGUAGE/SYNTAX).
- **Semantic descriptors are native at multiple levels**: fields, structs, functions, operators, and bridge exports can declare meaning, refinements, and validation context in one place (LANGUAGE/SYNTAX).
- **Pattern and query composition are typed**, not stringly: `f"..."`, `re"..."`, `sql"..."`, `match`, typed captures, and `validate` boundaries preserve provenance and expose SQL effects to policy (LANGUAGE/SYNTAX).
- **Prompt templates and contexts are typed runtime values**: `template` builds role-aware `Prompt[T]` values and `context` models dynamic model state with replayable slot transitions. A composed `Prompt` is *debuggable* — `.roles`/`.tokens`/`.warnings`/`.debug` catch duplicated/split/misordered roles before the model ever sees them (LANGUAGE §5.14/SYNTAX).
- **AI I/O is native and managed under the hood**: multimodal messages (`image`/`audio`/`attachment` + `compose`) let a plain text model still "see" and "hear" — the runtime resolves modalities it wasn't trained on via small on-device models. **Every text/vision/speech-in modality runs natively via candle, zero Python**: generation (GGUF), embeddings (BERT), STT (Whisper), captioning (BLIP), OCR (TrOCR), and VQA (moondream) — only TTS remains on the Python bridge. **Any backend is overridable in Sema** — a `@provides("embed")`/`@provides("generate")`/… function becomes the capability's implementation (wrapping Python, a native binding, or an HTTP API), resolved provider → configured native → grounded default. Model-backed generation, judging, and simulation fail typed when no real/provider backend exists; deterministic generation/schema-fill is available only through explicit `[engine] deterministic = true` / `SEMA_DETERMINISTIC=1`, never as failure recovery (§5.52). LLM output and speech-to-text **stream** (`generate_stream`, windowed `transcribe_stream`); `generate_batch` **distributes** requests across a warm local instance and concurrent remote API resources automatically; and reduced-precision numeric widths (`f16`/`bf16`/`f8`, `i8`/`u8`) round through the real format (LANGUAGE §5.25/§5.43/§5.49/§5.50/§3.1, `examples/ai-console`).
- **Config and dependency injection are native**: `args`, `config`, `container`, `component`, `provide`, and `inject` make CLI flags, YAML/env overlays, model sampling parameters, object lifetimes, and wiring compile-visible instead of framework glue (LANGUAGE/SYNTAX).
- **Instrumentation can be non-interfering**: `collector` declarations plus the reserved `|>` tap pipe record typed values for plots, tracing, and experiment trackers while returning the original value unchanged (LANGUAGE/SYNTAX/GOVERNANCE).
- **Concurrency is structured syntax, not thread-pool glue**: contextual `parallel`, typed `=>` lambdas, deterministic merge modes, and `worker` profiles cover comprehensions, transforms, searches, reductions, streams, model batching, cancellation, and race diagnostics (LANGUAGE/SYNTAX/RUNTIME).
- **Interop keeps host-language tooling without inventing results**: normal Python/TypeScript/C files are wrapped by typed Sema `bridge` membranes, with inline foreign blocks reserved for small adapter glue. Real adapters execute; unsupported/unavailable adapters and plain ports without an admitted translation fail typed. The C slice uses private verified/unlinked artifacts and is denied under governance or DAP pending an isolated worker (INTEROP/SYNTAX).
- **Generative outputs are typed candidates**: a value failing its contract is typed as failed and cannot flow onward — inverting SymbolicAI's advise-only contracts (VISION V5).
- **`testable` retired as a keyword**: verification is default-on with `assure` bronze/silver/gold grades and mutation-adequacy-gated verdicts (LANGUAGE, evidence-driven brief amendment).
- **`native` split into `native` (C-ABI bind) and `ported` (toolchain-deterministic LLM translation gated by differential testing + type-constrained decoding)**; only an admitted port executes, and failed/missing admission never silently switches to a binding (INTEROP).
- **Self-healing is supervision-scoped (`supervise`/`heal` blocks), restart-first, never a global mode**, behind a deterministic acceptance gauntlet (RUNTIME, per OTP + self-repair evidence).
- **Effects-and-handlers spine**: canonical effect rows such as `model.invoke`, `model.embed`, `code.exec`, `proc.spawn`, `fs.read`, `net.connect`, and `code.gen`; `policy` = capability restriction + Cedar-shaped decisions with compile-verified allow/deny examples; untrusted < validated < trusted lattice on all values (LANGUAGE/GOVERNANCE). An **omitted row is inferred (fail-closed), never a wildcard** — and at `assure silver`+ it must be written down exactly where the omission would hide something: a non-empty inferred row, a public-surface callable, or a row inference cannot determine; a module-private callable proved pure needs no annotation. `!{*}` is the loud, `bronze`-only all-effects escape hatch (not a default), and effect polymorphism uses a reserved row variable `!e` (LANGUAGE §3.6).
- **Models are pinned first-class values** with roles (generator/embedder/verifier/judge) and calibrations — no floating model references, ever (LANGUAGE).
- **Governance before agency**: `policy`, gating contracts, and the execution journal land in milestone one, before any Sema agent tooling exists — the anti-harness-gravity rule (VISION V10, ROADMAP R-2).

## Guarantee boundaries

- **BRIEF is not the final spec.** It records founder intent and accepted amendments; ROADMAP, OPEN-QUESTIONS, and per-doc decision records arbitrate conflicts.
- **FFI weakens guarantees.** Inline Python/JS is trusted-only and best-effort confined; generated or untrusted foreign code uses isolated worker/component tiers. In-process C is ungoverned-only and unavailable under DAP until the isolated native worker exists.
- **Runtime profiles differ.** Stock Linux/macOS can claim bounded-tail best effort; hard-real-time claims require the embedded profile's precondition checks.
- **Monitor starts as a prior.** Compile-time distribution capture is not the armed runtime null until production burn-in establishes it.

## Provenance

Corpus produced 2026-07-07 by a governed multi-agent research workflow (33 agents: 12 parallel deep researchers → 7 design-doc synthesizers → roadmap → completeness/citation/adversarial verification → per-doc fix pass). Claims aim to cite primary sources; `[verified]` marks source-read findings, `[verified-search]` marks search-confirmed findings, and `[inference]` marks reasoning. A citation/provenance manifest remains a Phase-0 spec-harness task. Where the founder's brief conflicted with published evidence, the conflict is stated and the evidence-backed alternative proposed (BRIEF §0 and §8.4).

## Relationship to Cortex

This repo is a submodule of [Cortex](https://github.com/Xpitfire/cortex). Cortex's governance layer (policies, hooks, verification gates, governed package/deploy flows) is prior art that Sema natively embeds — see [`docs/GOVERNANCE.md`](docs/GOVERNANCE.md).
