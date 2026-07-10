# Sema — Project Brief

> **Status:** founder requirements baseline, distilled from founder requirements (2026-07-07). It is the source for intent and coverage, while current normative rulings live in [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md), [ROADMAP.md](./ROADMAP.md), and the design-doc decision records.
> **Name:** "Sema" (Greek σῆμα — *sign/mark*, the root of *semantics*) is a **working title**; renaming is trivial at this stage. Alternatives considered: Axon, Noema, Logos.

Sema is a proposed **AI-native programming language**: a language, compiler/interpreter, and runtime in which the machinery that today makes LLM-driven software barely reliable — grammars, AST context, linters, type checkers, hooks, validators, policies, harnesses — is **native to the language itself**, not a post-hoc patchwork bolted around a stochastic model.

## 0. Accepted amendments

The review gate accepts the founder sketch as the baseline, with these evidence-backed amendments:

| Baseline requirement | Current ruling | Authority |
|---|---|---|
| "All objects" carry embeddings | All Sema values that implement `Semantic`; Sema structs derive it by default unless opted out, while FFI values need adapters | [LANGUAGE.md](./LANGUAGE.md), [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md) OQ-14 |
| `semantics` raises catchable violations | Surface syntax may look exception-like, but the core type is a failure summand that cannot flow onward unhandled | [THEORY.md](./THEORY.md), [LANGUAGE.md](./LANGUAGE.md) |
| `testable` keyword | Retired as a required keyword; verification is default-on through `assure` grades, with audited opt-out | [LANGUAGE.md](./LANGUAGE.md), [TOOLCHAIN.md](./TOOLCHAIN.md) |
| Compile/test distribution as runtime baseline | Compiled sketches are priors; production burn-in arms the runtime null before `degrade` or `heal` claims | [RUNTIME.md](./RUNTIME.md), [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md) OQ-01/OQ-04 |
| One `native` construct for bind and translation | Split into `native` bind and `ported` translation with differential gates (keyword fixed as `ported`, LANGUAGE.md D9) | [INTEROP.md](./INTEROP.md) |
| Self-healing means autonomous codebase growth | v0.x supports repair and descriptor-space adaptation; autonomous feature growth is future work behind human/policy widening | [LANGUAGE.md](./LANGUAGE.md), [RUNTIME.md](./RUNTIME.md) |
| SymbolicAI-style overloaded operators | Promoted to typed `operator` / `simulate operator` declarations with effect rows, policies, contracts, and monitor obligations | [LANGUAGE.md](./LANGUAGE.md), [SYNTAX.md](./SYNTAX.md) |
| Pydantic-style field descriptions | Promoted to `sem` descriptors at field, struct, function, operator, and bridge boundaries, with refinements and boundary normalizers where needed | [LANGUAGE.md](./LANGUAGE.md), [SYNTAX.md](./SYNTAX.md) |
| Inline Python/TS/C adoption path | Default to normal native files plus typed Sema `bridge` declarations; inline foreign blocks are small trusted glue, and generated/policy-critical foreign code is isolated | [INTEROP.md](./INTEROP.md), [SYNTAX.md](./SYNTAX.md) |
| String/SQL interpolation and pattern matching | Native `f"..."`, `sql"..."`, `re"..."`, `match` cases, typed captures, and `validate` boundaries with semantic checks and policy-visible database effects | [LANGUAGE.md](./LANGUAGE.md), [SYNTAX.md](./SYNTAX.md) |
| Prompt templating/context management | Native `template` and `context` declarations build role-scoped prompts and stateful model context with typed placeholders, logic, validators, token budgets, and replayable slot diffs | [LANGUAGE.md](./LANGUAGE.md), [SYNTAX.md](./SYNTAX.md) |
| Repetitive policy/bridge syntax | Compact `allow:`, `forbid cap:`, `examples:`, and bridge `expose:` groups desugar to the same canonical AST as repeated declarations | [LANGUAGE.md](./LANGUAGE.md), [SYNTAX.md](./SYNTAX.md) |
| Config and dependency injection | Native `args`, `config`, `container`, `component`, `provide`, and `inject` declarations replace ad hoc argparse/config plumbing with typed source provenance, validation, lifetimes, and compile-checked wiring | [LANGUAGE.md](./LANGUAGE.md), [SYNTAX.md](./SYNTAX.md) |
| Pipe-through data collection | Native `collector` declarations and the reserved `|>` tap pipe record typed values for plots, tracing, and experiment tracking while returning the original value unchanged | [LANGUAGE.md](./LANGUAGE.md), [SYNTAX.md](./SYNTAX.md), [GOVERNANCE.md](./GOVERNANCE.md) |
| Native parallel execution | Contextual `parallel` comprehensions, transforms, searches, reductions, streams, typed `=>` lambdas, and optional `worker` profiles expose safe concurrency without raw thread-pool plumbing | [LANGUAGE.md](./LANGUAGE.md), [SYNTAX.md](./SYNTAX.md), [RUNTIME.md](./RUNTIME.md) |
| Hundreds/thousands of always-resident models | Thousands of named model values, backed by few resident bases, adapters, paging, and pinned artifacts | [RUNTIME.md](./RUNTIME.md) |
| Python/TS feel native | Performance interop is first-class, but guarantee strength degrades at FFI boundaries; generated/untrusted foreign code is isolated | [INTEROP.md](./INTEROP.md), [GOVERNANCE.md](./GOVERNANCE.md) |

## 1. Lineage & context

The founder's prior work defines the trajectory this language completes:

- **SymbolicAI** ([ExtensityAI/symbolicai](https://github.com/ExtensityAI/symbolicai), paper [arXiv:2402.00854](https://arxiv.org/abs/2402.00854), benchmark [ExtensityAI/benchmark](https://github.com/ExtensityAI/benchmark)) — an early neuro-symbolic / agentic-workflow framework: everything-is-a-Symbol, operator overloading over generative calls, data contracts, templates and few-shot-guided operators, validators (syntactic *and* semantic), plan generation, engine/tool integrations (Wolfram Alpha, calculators, parsers), composition of generative + symbolic computation into long-horizon "computational circuits". Hosted in Python to inherit the ML ecosystem.
- **Cortex** (this workspace) — harness-level governance evolution: policies, hooks, verification gates, semantic validation, package/deploy governance, governed agent runtimes (`cortex code`, claude_govern), `.agents/` rules. Demonstrates that reliability today lives in the harness.
- **Synapse** — agentic planning/validation library: plan → validate → execute → verify loops, adversarial self-verification, multi-phase patterns.
- **AION** (`/Users/xpitfire/workspace/GitHub/aion`) — AI-native OS position paper + Rust reference scaffolding: kernel-adjacent embedding/language engines always resident in memory, semantic memory, event log, policy crate, on-device llama.cpp models, structured/validated LLM tool decisions.
- **Research direction: dynamical/chaotic systems & robotics** — on-device intelligent systems that synthesize and evolve code at runtime (e.g., differential equations generated from sensor/actuator context, revised as the environment shifts), where prediction is only valid to a finite horizon and cloud round-trips are impossible. This is the forcing function: embedded, real-time, adaptive, **verified-at-generation** software.

## 2. Thesis

1. LLMs can now produce plausible code in any language, but raw generations are error-prone; the *harness* (grammar-constrained decoding, AST/repo context, linters, type checkers, self-repair loops, hooks, MCP/skills) is what makes output usable. That is evidence the reliability machinery is essential — and evidence that it is in the wrong place.
2. Today's stack is **post-hoc and LLM-centric**: a stochastic core with deterministic scaffolding attached from outside. It works when compute is cloud-scale and latency doesn't matter. It fails for embedded systems, robotics, and real-time dynamical systems.
3. LLMs are also **lazy and incomplete**: stubs, mocks, `not implemented`, half-executed plans reported green. Current languages cannot express, let alone enforce, "this must be complete, tested, semantically valid, and policy-conformant."
4. Therefore: the next generation of software needs a language that attacks these failures **through the syntax, the compiler, and the runtime** — semantics, verification, governance, monitoring, and self-healing as first-class constructs with defined semantics and (where possible) guarantees.

## 3. Core language requirements

### 3.1 Semantic primitives
- Strings and Sema-defined values that implement `Semantic` carry **native embeddings** alongside their exact representation; embedding computation is lazy/cached but a language-level capability, not a library call. Sema structs derive `Semantic` by default unless explicitly opted out; FFI values need adapters.
- **Semantic equality operators** in addition to exact/hash equality and regex/substring matching: e.g. `~=` / `===`-variant returning graded similarity (cosine/threshold-based), usable directly in control flow ("if object A and object B are semantically equal, then …").
- Arbitrary objects compare semantically via canonical **flattening** (descriptors + field names + values → text) → embedding → similarity, natively defined for every type.
- **Semantic operator definitions**: user-defined `operator` and `simulate operator` declarations bind overloaded symbols such as `+`/`-` to typed operand pairs with contracts, policies, and semantic postconditions.
- **Native text/pattern tooling**: string interpolation, regex literals, typed captures, `match` cases, and validated SQL interpolation are language constructs so pattern extraction, query composition, provenance, and semantic checks are visible to the compiler.
- **Native prompt templates and context state**: prompts are typed `Prompt[T]` values with role blocks, placeholders, loops, conditions, `match`, validators, token budgets, and explicit context state machines for dynamic model behavior.
- **Compact repeated-rule syntax**: policy and bridge blocks support grouped list forms for authoring density, but formatter/debug tooling sees the same canonical rules as the explicit one-line spelling.
- **Native config and dependency injection**: command-line args, config files, environment overlays, model sampling settings, object lifetimes, and dependency wiring are typed declarations with provenance and compile-checked injection instead of parameter plumbing or hidden globals.
- **Native tap collectors**: `collector` declarations and the reserved `|>` tap pipe let values flow into metrics, plotting, tracing, and experiment trackers without changing expression type or control flow.
- **Native parallelism**: contextual `parallel`, typed `=>` lambdas, deterministic merge modes, and `worker` profiles make comprehensions, transforms, searches, reductions, and streams structured, bounded, policy-visible, and race-checked.

### 3.2 `semantics` construct
- Natural-language predicates as first-class guards: `if semantics("…")`, `try/with semantics("…")`-style surface forms produce a typed `SemanticsViolation` failure summand when violated. The surface may be catchable, but the core rule is typed blocking, not advisory exception logging.
- Enforced by compiler + runtime (evaluated by embedded models/verifiers), e.g. "no jailbreak content in this string", "this output describes a valid SQL migration".

### 3.3 `simulate` — generative interfaces
- Contract-defined interfaces where the **structure** (fields, types, descriptors) is declared but the **implementation is generated** by an underlying model (LLM, multimodal, or specialized model); descriptors condition the output distribution. The interface is the contract; the behavior is a governed simulation.

### 3.4 `assure` / verification — compile-time autonomous verification
- Functions are **verified by default** through `assure` grades; the original `testable` sketch is retained as intent, not final syntax. The compiler synthesizes call-stack-aware, edge-case-seeking tests (empty strings, unexpected characters, adversarial inputs), coverage-driven — before the user writes any test.
- **Incremental**: unchanged paths are not re-tested; caching and affected-path analysis make this tractable.

### 3.5 `policy` — native governance
- Policy annotations (decorator-like) that hook natively into the execution cycle: capability confinement of downstream Sema effects — filesystem, network, subprocess/thread spawning, code generation *and* execution. A prompt-injected `simulate` function under a "no code execution" policy can emit text but nothing it produces can ever run inside Sema-governed boundaries. FFI and inline foreign runtimes carry explicit weakened guarantees.
- The **package manager has governance built in**: policies on what may be installed/allowed, secured features by default — the Cortex governance layer natively embedded rather than harness-attached.

### 3.6 `monitor` — distribution tracking
- Functions with statistical output distributions (e.g. a Japanese-name generator) capture a **compiled prior** at compile/test time; production burn-in establishes the armed runtime null before strong drift actions. Pre-burn-in drift can warn about deployment mismatch, but cannot honestly trigger `heal`/`degrade` claims.

### 3.7 `native` — cross-language absorption
- Code imported from other languages is either `native` bound (C ABI / embedded runtime) or `ported` into Sema by the compiler (LLM-assisted, but **toolchain-deterministic** — cached, verified, reproducible; not on-the-fly codegen). Preference: mature bindings for ecosystem code, translation only for self-contained code with differential gates.

### 3.8 Self-healing ("growing software")
- Opt-in (keyword/runtime mode): when an error is thrown, the runtime already holds the stack trace **plus** semantic context — which functions were called, their semantics/descriptors, the AST, the data — and can repair and re-run **without a human copy-pasting stack traces into a chat**. Never silent: full call stack, logging, proper error handling; auto-repair is a governed, visible act. In v0.x, "growing software" means repair overlays and descriptor-space adaptation; autonomous feature growth requires later human-approved policy widening.

### 3.9 Semantic runtime memory
- The runtime maintains an efficient **knowledge graph** linking code, calls, semantics, descriptors, and data: AST + call graph + embeddings + provenance. Not an LLM-powered afterthought — a compact native structure powering self-healing, refactoring, semantic debugging, and context assembly. Must be memory-efficient and always current.

### 3.10 Contracts & validation (SymbolicAI lineage, natively)
- Data contracts, type checks, value-range checks, **and semantic traits** as native declarations; validators run at compile time and runtime; outputs of generative constructs are contract-checked before they flow onward.
- Semantic descriptors are native at multiple levels: field, struct/class, function, operator, and bridge-export meaning can be declared together with ranges/refinements and optional boundary normalizers so interface errors carry enough semantic context for validation and repair.
- Interpolated strings and SQL templates can carry local validators and semantic checks; SQL interpolation binds parameters by default and exposes database read/write/schema effects to policy instead of hiding them as string operations.
- Prompt templates and model contexts are native declarations, not framework strings: system/developer/user/data/tool roles, runtime slot replacement, context transitions, and retained context are visible to the compiler and execution journal.
- **Completeness checking**: no silent stubs, `not implemented` bodies, or half-implemented plans passing as green.

### 3.11 Models as native values
- LLMs, multimodal models, embedding models, and specialized small task models are first-class: bound behind operators/interfaces as pinned values. The programming model supports many named models; physical residency is a few shared bases plus adapters, paging, and caches rather than hundreds of full always-resident weights.

## 4. Runtime requirements

- **Native performance**: compiled down as close to metal as feasible; embedding/similarity kernels on CUDA / Metal (MLX) / OpenCL etc.; memory-compact; quantized model execution.
- **True parallelism**: no GIL-equivalent; parallel-by-default execution of independent circuit branches; non-blocking model calls.
- **Resource manager/scheduler**: queues, semaphores, pools, and **batching** for model workloads; hard awareness of RAM/VRAM/CPU/GPU budgets — over-subscription queues rather than crashes; scheduling works with CPU/GPU cycles and VRAM allocations.
- **Native observability**: an `htop`/`ps`-class tool that understands model workloads — what is queued, stale, batched, overloaded — explaining perceived latency.
- **Targets**: general Linux runtime first (servers; macOS for development); later a dedicated Linux derivative/image with the runtime baked in kernel-adjacent for maximal performance.

## 5. Interop requirements (adoption-critical)

- **Python**: import Sema from Python like a native C-extension library (getting Sema's acceleration for free); use Python libraries from Sema through typed `bridge` declarations with explicit trust modes. No loss of the ML ecosystem, but inline Python is trusted-only and guarantee-degraded.
- **TypeScript/JS**: the same, both directions — Sema as the **bridge language between the Python (ML) and TypeScript (web/services) ecosystems**, first-party citizens on both sides. Generated/untrusted JS belongs in the governed component tier, and TypeScript adapter code stays ordinary `.ts` where possible.
- **C ABI** as the substrate; reuse existing C/C++ implementations via bindings rather than re-translating when they are mature.
- Users must feel **potentiated, not crippled**: existing toolchains, frameworks, visualization/web stacks all remain usable.

## 6. Toolchain requirements

- Compiler with optional **LLM-assisted stages** (translation, test synthesis, semantic checking) but deterministic, cached, reproducible behavior as the default posture.
- **AST as a public first-class artifact**; dependency graphs, stack-trace linkage, native refactoring support.
- **VS Code extension**: syntax highlighting, LSP, DAP debugging; debugging must eventually be *semantic* (step through meanings/contracts, not just frames).
- **LLM-consumable language description**: the language spec/docs authored as markdown/skills so generative models can write correct Sema despite zero training data; the docs are the gold standard and the generator source.
- Sophisticated error messages; semantic diffs; distribution-aware test reports.

## 7. Theory requirements

- Determine the language's **formal class** (Turing completeness, oracle-machine framing for model calls, grammar class), decidability boundaries, and compiler implications.
- Produce a **guarantee map**: which properties are deterministic/verifiable (types, contracts, policies, capability confinement) vs. statistical (semantic predicates, simulations, distributions) — and which constructs convert statistical behavior into bounded/verified behavior.
- Goal: **probabilistic under the hood, as deterministic as possible at the boundary** — verifiable, robust, complete software from generative processes.

## 8. Deliverables of this phase (research & design, no implementation)

1. Cited research corpus (`docs/research/`) — every claim sourced.
2. Design doc set: vision, language design (syntax + full keyword catalog), theory/guarantees, runtime architecture, interop architecture, governance, toolchain.
3. Phased roadmap: what feature-completeness means per phase, how the runtime itself is tested, minimal requirements vs. future improvements, negatives/risks of each choice. **Delivered as [ROADMAP.md](./ROADMAP.md)**, which consolidates and arbitrates the phase ladders scattered across [VISION.md](./VISION.md), [INTEROP.md](./INTEROP.md), [RUNTIME.md](./RUNTIME.md), and [TOOLCHAIN.md](./TOOLCHAIN.md).
4. Open-question rulings and review-gate recovery artifacts: [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md), [IMPLEMENTATION-PLAN.md](./IMPLEMENTATION-PLAN.md), and [REVIEW-2026-07-07.md](./REVIEW-2026-07-07.md).
5. Evidence-driven improvements **beyond** these requirements — where published results suggest better constructs than the ones sketched here, propose them.

## 9. Non-goals (this phase)

- No implementation.
- No cloud-first design: on-device is the north star.
- No LLM-at-the-center architecture: models are components under language governance, not the core the rest patches around.
