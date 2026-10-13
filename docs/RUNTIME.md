# Sema Runtime Architecture

> Design doc for the Sema runtime: substrate, model subsystem, scheduler/resource governor,
> concurrency, semantic memory, execution journal, self-healing placement, deployment targets.
> Requirements baseline: [./BRIEF.md](./BRIEF.md) (§3.8, §3.9, §3.11, §4). Normative amendments are tracked in [OPEN-QUESTIONS.md](./OPEN-QUESTIONS.md).
> Primary research inputs: [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md),
> [./research/02-aion-os.md](./research/02-aion-os.md),
> [./research/10-self-healing-drift.md](./research/10-self-healing-drift.md),
> [./research/11-semantic-memory.md](./research/11-semantic-memory.md).
> Sibling docs referenced (may be in flight): LANGUAGE.md, THEORY.md, GOVERNANCE.md, INTEROP.md, TOOLCHAIN.md.
> Status: decided design, pre-implementation. Code samples use **canonical syntax per LANGUAGE.md**.

---

## 0. Architecture in one page

The Sema runtime is a single persistent process (per deployment unit) composed of seven subsystems
around one spine:

```
                       ┌───────────────────────────────────────────────────┐
                       │              Execution Journal (§6)               │
                       │   hash-chained, seed-carrying, append-only spine  │
                       └───────────────────────────────────────────────────┘
        writes/reads ▲          ▲            ▲            ▲           ▲
 ┌──────────────┐ ┌──┴───────┐ ┌┴──────────┐ ┌┴──────────┐ ┌┴─────────┐ ┌───────────────┐
 │ Compiled     │ │ Scheduler │ │ Model     │ │ Semantic  │ │ Healing  │ │ Observability │
 │ user code    │ │ + resource│ │ subsystem │ │ Memory    │ │ runtime  │ │ (`sema top`)  │
 │ (Cranelift/  │ │ governor  │ │ (engines, │ │ Graph     │ │ (§7)     │ │ (§4.4)        │
 │  LLVM tiers) │ │ (§4)      │ │ residency,│ │ (SMG, §5) │ │          │ │               │
 │ (§1)         │ │           │ │ batching, │ │           │ │          │ │               │
 │              │ │           │ │ embed §2-3│ │           │ │          │ │               │
 └──────────────┘ └───────────┘ └───────────┘ └───────────┘ └──────────┘ └───────────────┘
        all running inside supervision trees / structured concurrency (§4.5), under
        policy capability envelopes (GOVERNANCE.md), on Linux / macOS / Sema-Linux (§8)
```

Three invariants govern everything below:

- **I1 — Models are components, never the core.** Every model call crosses one typed boundary
  (the Semantic Operator interface, §2.3) that records `(result, confidence, provenance, cost)`
  to the journal. No subsystem's *correctness* depends on a generative model
  ([./research/02-aion-os.md](./research/02-aion-os.md) §2.4 "models propose, the TCB authorizes";
  [./research/11-semantic-memory.md](./research/11-semantic-memory.md) hot-path contract).
- **I2 — The journal is the execution semantics, not a logging feature.** Replay determinism over
  the journal defines correctness for the verification engine (`assure`, default-on — LANGUAGE.md §5.7),
  feeds `monitor`, and is the healer's forensic input
  ([./research/02-aion-os.md](./research/02-aion-os.md) §7.3).
- **I3 — Hot paths are O(1) and model-free.** Per-event runtime work is bounded to appends,
  content-hash interning, sketch updates, and precomputed policy-bit checks
  ([./research/11-semantic-memory.md](./research/11-semantic-memory.md) §6.3).

---

## 1. Substrate: implementation language, IR, codegen

### 1.1 Host language: Rust

**Decision (RT-1).** The compiler frontend, runtime, scheduler, semantic memory graph, and all
governance-critical code are written in **Rust**. C++ appears only as vendored dependencies
(LLVM/MLIR, llama.cpp) behind narrow FFI boundaries.

Rationale (full evidence in [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §1):

- The 2024–2026 on-device ML ecosystem is Rust-centric: [candle](https://github.com/huggingface/candle),
  [mistral.rs](https://github.com/EricLBuehler/mistral.rs), [ort](https://github.com/pykeio/ort),
  [tokenizers](https://github.com/huggingface/tokenizers), [Cranelift](https://cranelift.dev/),
  [Wasmtime](https://github.com/bytecodealliance/wasmtime).
- The only production-grade interop tooling for BRIEF §5 (Python/TS both directions) is Rust:
  [PyO3](https://github.com/pyo3/pyo3)/maturin (Polars, pydantic-core, Ruff) and [napi-rs](https://napi.rs/).
- Sema's runtime is a *persistent concurrent server that executes adversarial generated code* —
  precisely the program shape where Rust's compile-time elimination of UAF/data-race classes pays,
  and where Zig's manual discipline is riskiest.
- The AION Rust POC independently validates the choice at code level: in-process llama.cpp FFI with
  Metal offload, speculative decoding, deterministic seeding, single-binary daemon
  ([./research/02-aion-os.md](./research/02-aion-os.md) §4, `aion-llm-llamacpp`, 2.2k lines, reusable).

**Rejected alternatives.** *Zig*: the Roc compiler's Feb-2025 Rust→Zig rewrite is the strongest
counter-datum, but Roc is a batch compiler with simple lifetimes; Sema is a long-lived concurrent
runtime. Zig is pre-1.0, has no PyO3/napi-rs equivalent, and no Zig-native inference stack exists.
*C++*: buys nothing over its C APIs that a Rust host doesn't already get, while importing the whole
memory-unsafety liability into a runtime hosting LLM-generated code. *BEAM/Erlang as substrate*:
adopted architecturally (§4.5) but rejected as implementation — no native performance, no GPU story,
per-process GC tuned for message passing not tensors.

Mitigation for Rust's compile-time cost: aggressive crate partitioning + sccache for toolchain
contributors; *Sema users* never pay LLVM latency because their dev tier is Cranelift (§1.3).

### 1.2 IR: MLIR with a first-class `sema` dialect

**Decision (RT-2).** The compiler is built on **MLIR** with a `sema` dialect whose ops carry the
language's semantic constructs into the IR: `sema.embed`, `sema.sim_eq` (`~=`), `sema.contract_check`,
`sema.policy_region`, `sema.simulate_call`, `sema.monitor_point`, `sema.journal_event`.
Compile-time machinery (`assure` suite synthesis, `native` translation, semantic checks) runs as
**comptime effects executed by a Mojo-style IR interpreter**, content-hash-cached and reproducible —
no AI knowledge in the compiler core, per Lattner's Mojo doctrine
([LLVM DevMtg 2025 slides](https://llvm.org/devmtg/2025-10/slides/technical_talks/lattner_zhu.pdf),
verified in [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §2.1).

Why semantic ops must survive lowering — this is a core argument for building a *language* at all
([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §4.3, §7.6):

1. **Hoisting**: `~=` inside a loop with a loop-invariant operand → embedding computation hoisted
   like any loop invariant. Illegal for a library; a legal, analyzable transform for the compiler.
2. **Batching**: cold-miss embedding storms in a basic block are fused into one batched engine call.
3. **Pre-embedding**: string literals get their vectors computed at compile time and placed in the
   binary — zero cold cost at runtime.
4. **Policy regions are verifiable IR structure**: capability confinement is checkable on the IR,
   not just brokered at runtime (GOVERNANCE.md owns the policy semantics; the runtime enforces).
5. The SMG (§5) L0/L1 layers are **generated from IR + debug info**, not reconstructed by string
   heuristics the way every harness rebuilds them today.

**Rejected alternatives.** *LLVM-direct* (Rust/Swift style): flattening to LLVM IR erases exactly
the structure BRIEF §3.9 requires the runtime to keep. *Custom bytecode VM*: forfeits GPU dialects
(NVVM/ROCDL/SPIR-V), "close to metal" (BRIEF §4), and the Mojo-proven comptime architecture, and
doubles the interop surface.

Risk: MLIR's C++ API is unstable across LLVM releases. Mitigation: vendor-pin LLVM/MLIR behind a
thin wrapper crate; treat the wrapper as the only crate allowed to `use` MLIR types
([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §7.10).

### 1.3 Codegen: tiered — Cranelift dev/heal, LLVM release

**Decision (RT-3).** Two backends from the same mid-level IR:

| Tier | Backend | Used for | Why |
|---|---|---|---|
| Dev/JIT/**heal** | Cranelift (or LLVM -O0 fallback where Cranelift's type restrictions bite) | REPL, incremental check, **self-healing patch compilation** | order-of-magnitude faster codegen than LLVM, at a generated-code cost ([Xu & Kjolstad 2020, arXiv:2011.13127](https://arxiv.org/abs/2011.13127) — the measurement behind [LWN's cg_clif coverage](https://lwn.net/Articles/964735/); architectural trade-offs, no numbers, in [compare-llvm.md](https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/docs/compare-llvm.md)); repair-loop compile latency directly bounds healing responsiveness |
| Release/embedded | LLVM AOT -O2/-O3 | Production and robotics binaries | Deterministic startup, no in-process compiler on target, auditable binaries, policy checks compiled in |

Cranelift's generated-code deficit is real and benchmark-dependent: roughly **1.1×–2× slower than
LLVM-grade code**, spanning Wasmtime's reported ~2%-vs-V8 / ~14%-vs-WAVM results at the flattering
end and "approximately twice as slow on some benchmarks" in the 2020 evaluation
([arXiv:2011.13127](https://arxiv.org/abs/2011.13127), via [LWN](https://lwn.net/Articles/964735/)).
The earlier point figure of ~14% (echoed in
[./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §2.3) overstated the
precision of this citation chain, so **RT-3 is argued against the 2× worst case**: even 2×-slower
scalar code is noise against model-call latency (one small-LLM decode step costs tens of ms; a
`semantics()` check 40µs–30ms — [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §2.3),
and the dev/heal tier optimizes for the repair loop, not peak throughput.
The embedding/similarity kernels do NOT go through user-code codegen: they live in the inference
stack (llama.cpp/candle kernels) or as AOT-compiled MLIR `linalg`/`gpu` kernels, so the dev tier
never sacrifices semantic-op throughput.

**Tier-0 interpreter (staged code).** Below Cranelift sits a fuel-metered IR interpreter for
runtime-staged `Code[T]` values (LANGUAGE §5.23) and cold heal candidates: zero codegen
latency for one-shot execution, per-operation effect-handler enforcement (an op outside the
value's declared row is a typed `EffectViolation`), fuel charged against the enclosing
`budget`. Hot staged code escalates to Cranelift; the tier choice is a scheduler decision
with no observable semantic difference, and tier equivalence (interpreter vs Cranelift vs
LLVM on the same IR) is a differential-testing CI obligation. Admission for staged code is
not a backend at all — it is the resident P1 query engine doing its normal incremental
check on the candidate.

**Native equation kernels (implemented, LANGUAGE §5.28 "Native kernels", D159).** The first
Cranelift tier that ships: `crates/sema-kernel` lowers kernel-able f64-lane equations to a typed
straight-line IR and JIT-compiles them (Cranelift 0.136; one process-wide `JITModule`, code cached
by IR semantic hash, never freed). Tier selection is `SEMA_KERNEL_BACKEND` = `auto` | `jit` |
`interp` (the IR interpreter is an explicit backend or the unsupported-ISA backend, never a
fallback for a failed compile). The tier is unobservable: compiled, IR-interpreted, and
equation-interpreted results are bit-identical by construction (same IEEE operations and order,
same literal reading, same Rust function pointers for library calls) and by differential test.
Sema equation calls and `ode`/`dae`/`orbit`/`Fix`/`nonlinear_program` callbacks use the kernel
transparently; native engines (`sema-physics`) call `Kernel::scalar_fn`/`rhs_fn` from rayon
threads.

**Rejected alternatives.** LLVM-only (order-of-magnitude slower repair/REPL loop, violating the
uv-lesson "compile speed is existential" — [./research/12-syntax-dx.md](./research/12-syntax-dx.md));
Cranelift-only (no mid-level opts, restricted types, fewer targets — fails BRIEF §4 "close to metal");
interpreter-only for staged code (hot synthesized inner loops, e.g. generated scorers over large
candidate sets, need the JIT escalation path).

---

## 2. The model subsystem

### 2.1 Model identity and lifecycle: AION's artifact discipline, verbatim

**Decision (RT-4).** Every model reference in a Sema program resolves to
`model_id = {backend_id, artifact_id, runtime_config}` — content-addressed weights, lockfile-pinned
revisions, offline conversion/quantization, replay+latency **admission gates**, mandatory rollback,
load-time SLOs ("interactive ready" vs "fully ready"), and mandatory `warmup()` hooks. No floating
"latest" refs, ever. This adopts AION's spec-v0.1 model pipeline wholesale
([./research/02-aion-os.md](./research/02-aion-os.md) §3, R-A) because a Sema program's *semantic
behavior is only reproducible if every model reference is pinned, hashed, and admission-gated* —
model identity is part of program identity, and (per THEORY.md's judge-pinning requirement) part of
the *type* of `semantics()`/`~=` sites.

Model weights are packages in the governed package manager (GOVERNANCE.md): signed, content-addressed,
capability-manifested. Swapping a model is a semver-relevant change with an admission gate replaying
stored traces, exactly as AION gates system updates on trajectory-level regression
([./research/02-aion-os.md](./research/02-aion-os.md) §2.5).

### 2.2 Engine layer: one trait, swappable engines

**Decision (RT-5).** All model execution goes through one Rust trait (working name `ModelEngine`),
shaped like AION's proven `LlmEngine` (streaming callback + `prefill()` KV warming + explicit seeds +
stats + stop reasons — it transparently hosted llama.cpp, OpenAI, and a mock,
[./research/02-aion-os.md](./research/02-aion-os.md) §6.2):

| Engine | Role | Status |
|---|---|---|
| **llama.cpp/GGML** (C API) | Default decoder engine: broadest backends (CUDA/HIP/Metal/Vulkan/SYCL), GGUF ecosystem, mmap loading | Adopt; seed from AION's 2.2k-line adapter (Metal, KV reuse, draft-model + prompt-lookup speculative decoding) |
| **mistral.rs/candle** | Rust-native engine: PagedAttention + continuous batching **default on CUDA and Metal**, ISQ, vision/audio | First-class alternative |
| **ONNX Runtime via `ort`** (minimal build) | Tier-M encoders: embedders, classifiers, NLI/MiniCheck-class verifiers (INT8 CPU path) | Adopt |
| **Native static embedder** | Tier-S: Model2Vec-style lookup+mean, ~200 LoC, no framework | Built into the runtime (§3) |
| **ExecuTorch** | Embedded/robotics profile (Cortex-M-class, NPU delegates) | Later profile, not default |
| **MLX** | macOS-native option (unified memory, M-series accelerators) | Optional engine |
| **Remote engines** (OpenAI-class) | **A first-class engine class, but policy-gated**: using one requires an explicit grant of the parameterized effect instance `net.connect("model-egress")` — a named egress scope policies match on (LANGUAGE.md §3.6); no ambient cloud | Resolves the AION open question about `aion-llm-openai` — the local-first posture stays, the pragmatism is governed instead of denied ([./research/02-aion-os.md](./research/02-aion-os.md) open questions) |

**Rejected alternatives.** vLLM (server-scale Python/CUDA, not embeddable); engine-exclusive design
(the inference layer churns every ~18 months; the language must not).

### 2.3 The Semantic Operator interface — the language↔engine ABI

Every semantic construct lowers to a typed operator returning the AION quadruple
**`(result, confidence, provenance, cost)`** ([./research/02-aion-os.md](./research/02-aion-os.md) R-F):
`~=` → `EMBED` + measure; `simulate` → schema-constrained generation + contract check; object
flattening → canonical `EMBED` of descriptors; `semantics()` → verifier dispatch. Provenance is
**defined as journal event CIDs** (this closes the AION open question about provenance schemas: the
provenance field of every operator result is the CID of its journal event, §6). This ABI means the
same compiled program runs on plain Linux today and on an AION/STE-accelerated substrate later
without user-code recompilation.

### 2.4 Residency: the brief's "thousands of always-resident models" — corrected

**The brief conflicts with the arithmetic, and we say so.** BRIEF §3.11 asks for "hundreds to
thousands of quantized, **always-resident** models." 200 × 1B-Q4 models ≈ 140 GB of weights —
impossible in RAM/VRAM on any target device
([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §3). The evidence-backed
reframing, which preserves the *capability* (thousands of instantly-available behaviors):

**Decision (RT-6).** Residency is a three-tier scheme managed by a first-party **residency manager**:

```
disk (GGUF, content-addressed, mmapped)          — "resident" = page-cache-backed; 7B Q4 "loads" <2s from NVMe
   → host RAM (page-cache hot set + pinned staging)
      → VRAM (active weights + paged KV cache + paged LoRA adapters)
```

- **Many behaviors ≠ many base models**: one/few shared quantized bases + thousands of LoRA adapters,
  served via S-LoRA-style **unified paging** of adapter weights and KV blocks in one memory pool
  ([arXiv:2311.03285](https://arxiv.org/abs/2311.03285)). Adapters live in host RAM, faulted to VRAM
  on demand. A `simulate` interface binds to *(base, adapter, runtime_config)* — thousands of these
  are cheap.
- Residency classes are declared per model binding: `always-resident` (Tier-S embedder, safety
  verifiers), `pageable`, `lazy` — with cold-start metrics surfaced in `sema top` (§4.4), matching
  AION's residency-class requirement ([./research/02-aion-os.md](./research/02-aion-os.md) R-A).
- Eviction: LRU weighted by policy priority and by observed call rate (from `monitor`/journal stats).
- KV cache: PagedAttention block tables ([arXiv:2309.06180](https://arxiv.org/abs/2309.06180))
  generalized AION-style from requests to **contexts**: each actor group (≈ Context App) owns a
  bounded KV budget with hot/warm/cold hints and checkpoint/restore
  ([./research/02-aion-os.md](./research/02-aion-os.md) §2.3).

**Rejected alternative.** Per-model static VRAM allocation: fragmentation + OOM; the whole point of
paged residency is that over-subscription queues instead of crashing (§4.2).

### 2.5 Batching and queueing

Continuous batching (admit/retire per decode step, [Orca OSDI 2022](https://www.usenix.org/conference/osdi22/presentation/yu))
and PagedAttention are **delegated to the engine** (mistral.rs ships both by default on CUDA and
Metal — verified). What Sema owns is **the queue in front of the engines**: admission, priority
(lane class, §4.1), batch formation for embedding calls (compiler-marked cold-miss groups, §1.2),
deadline propagation, and budget accounting. AION's CPL pattern (tick-budgeted incremental prefill +
recall prefetch + draft-model speculation, keyed off stability events) is adopted as the runtime's
**latency-hiding scheduler behavior** for non-blocking model calls: prefill begins speculatively
while the caller's continuation is still executing
([./research/02-aion-os.md](./research/02-aion-os.md) §6.4).

### 2.6 Kernels

Embedding/similarity kernels ship for **CUDA, Metal, Vulkan, and CPU-SIMD**: cosine/dot over int8
and Hamming over b1 packed vectors are the hot operations (§3), implemented as AOT-compiled MLIR
`linalg`/`gpu` kernels with hand-tuned CPU fallbacks (AVX-512/NEON popcount). Decode kernels belong
to the engines. GPU has no cgroup equivalent, so **VRAM governance is Sema's own scheduler's job on
all APIs** — this is a load-bearing reason the residency manager is first-party, not engine-default
([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §5.4).

### 2.7 Physics engines (`import physics`, D160)

Native simulation engines (`crates/sema-physics`; normative reference `docs/PHYSICS.md`) run
beside the interpreter. A Sema handle owns a `Runner`: the `Send` engine behind a mutex, a
command queue, a journal, and a double-buffered published state. The interpreter thread
validates every mutation and queues it; the engine applies it between steps and journals
the simulated time and step. `run(rate)` starts one driver thread per engine that advances
whole steps to track `rate × wall time` in ~4 ms chunks and republishes at most every 10 ms;
`snapshot` and the other readers clone the published `Arc` and never wait for the step in
flight. Network sweeps run on a process-wide persistent lock-step pool
(`SEMA_PHYSICS_THREADS`, default min(available parallelism, 8)) whose workers spin ~200 µs
between sweeps and then park; field sweeps use rayon. Partitions are fixed and write
disjoint data and every reduction is sequential, so engine results do not depend on the
thread count. Dropping a handle stops its driver thread.

---

## 3. The embedding engine: always-on service with a static fast path

**Decision (RT-7).** The runtime embeds a **~30 MB Model2Vec/potion-class static embedding model as
a permanently resident Tier-S service** — it is a token-lookup + weighted mean pool, ~200 LoC
implemented natively, no framework ([Model2Vec](https://github.com/MinishLab/model2vec), verified).
Semantic equality is **tiered in the language semantics**, not the library:

| Tier | Engine | Cost (verified/derived numbers) | Use |
|---|---|---|---|
| S (default `~=`) | static embedder, always resident | ~40 µs/string cold (1 CPU core, ~25k sentences/s), ~0.1 µs warm | hot-loop-viable default |
| M (escalation) | MiniLM/bge-class via ort, batched | ~10–30 ms CPU, ~1–3 ms/string GPU batch-64 | higher-fidelity comparisons, `semantics()` support |
| L (verifier) | 0.5–3B judge/NLI models | tens–hundreds of ms | `semantics()` predicates embeddings can't decide |

Quality caveat, surfaced honestly: Tier S is ~8% below MiniLM on MTEB (51.66 vs 56.09), so **`~=`
thresholds are calibrated per tier** and the tier answering a comparison is recorded in provenance;
`monitor` watches tier-level agreement distributions
([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §4.1, §7.4).

**Decision (RT-8).** **The string interner and the embedding cache are one structure.** Strings are
immutable; the unit of embedding is the *interned semantic value* (content hash of the canonical
flattening), never the occurrence — occurrences are graph edges. Storage is a tiered representation
of one logical embedding (Matryoshka-trained model required):

```
b1×256 prefix (32 B, RAM, SIMD popcount Hamming)      — T0
  → int8×256 (256 B, mmap, rescoring)                 — T1
    → f32 full-dim (recomputable ⇒ deletable)         — T2
```

Binary quantization retains ~96% retrieval quality when paired with int8 rescoring
([HF embedding-quantization](https://huggingface.co/blog/embedding-quantization)); Matryoshka
truncation composes multiplicatively ([arXiv:2205.13147](https://arxiv.org/abs/2205.13147)).
`~=` is specified as an **evaluation funnel** — Hamming prefix → int8 rescore → full precision —
and implementations may legally answer from any tier that meets the requested confidence
([./research/11-semantic-memory.md](./research/11-semantic-memory.md) §3.2, Implication 5).

Budget: 1M live semantic values ≈ 16 MB (T0 b1) + 128 MB (T1 int8 on mmap) — budgeted like a GC
heap and shown in `sema top`. Vector search: usearch (b1/i8 native, mmap `view` mode) for the ANN
tier; brute force over filtered candidate sets where the SMG can pre-filter by module/scope
([./research/11-semantic-memory.md](./research/11-semantic-memory.md) §3.1).

The compiler-visible fast path (§1.2: hoist/batch/pre-embed) plus this cache is the answer to
"embeddings on every string": **lazy + cached + tiered + batched, all four mandatory**
([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §4.3).

Canonical syntax per LANGUAGE.md:

```sema
# Tier-S default; hot-loop viable because 'target' is hoisted & both sides cached
def route(msg: str, target: str) -> bool !{model.embed}:
    return msg ~= target        # calibrated boolean coercion (LANGUAGE §3.3): statistical(α)

# Explicit escalation with a strict alpha demand -> Tier M/L, scheduler-batched
if semantics("this output describes a valid SQL migration", out, alpha=0.01):
    apply(out)
```

---

## 4. Scheduler and resource governor

### 4.1 Lanes and budgets — declared in the language, enforced by the runtime

**Decision (RT-9).** Work is pipelines of actor stages connected by **bounded queues** in three
declared lane classes — identifiers `rt`, `near_rt`, `best_effort` — adopted from AION Core
([./research/02-aion-os.md](./research/02-aion-os.md) §2.3, R-G):

| Lane | Discipline | Examples |
|---|---|---|
| **`rt`** | **bounded-tail-latency best-effort on stock Linux/macOS; hard jitter bounds only under the embedded-profile RT preconditions (below)**; no dynamic allocation on hot paths, O(1) monitors only | sensor/actuator loops (robotics forcing function), Copilot-class RV monitors |
| **`near_rt`** | bounded P95/P99, deadline-aware | `~=` Tier-S, interactive `simulate`, recall |
| **`best_effort`** | throttled by PSI/queue-depth signals | embedding backfill, SMG folding, test synthesis, healing synthesis, journal compaction |

**RT-lane honesty.** The default substrate — stock Linux, a work-stealing Tokio-family scheduler
(§4.5), and mmap page-cache-backed model weights (RT-6) — **cannot deliver hard real-time bounds**:
one major page fault on an mmapped weight or one work-stealing migration blows a control-loop
deadline. On the default profiles the RT lane therefore promises *bounded tail latency*
(engineered-for, measured, surfaced in `sema top` §4.4), not hard guarantees. Hard bounds require
the **embedded-profile RT preconditions**: PREEMPT_RT or isolated cores, `mlock`ed memory for
everything reachable from an RT path (no mmap-faultable data — which excludes RT-6's pageable
weight tiers from RT paths entirely), and dedicated pinned threads outside the work-stealing pool.
Designing that profile is owned by §8.4 and tracked as an open question (§10).

Scheduler objective: minimize weighted deadline overrun of interactive stages; inputs are queue
depth/age, PSI, memory-bandwidth counters (AION's "MemScheduler" insight: decode time
≳ (W_eff / B_mem) · N_tok, so background compaction is throttled when it steals bandwidth from an
interactive decode), and per-context declared budgets.

Budgets are **declarable on constructs/blocks and typed on failure**: the keys are the one
vocabulary `model_calls`, `tokens`, `agent_calls`, `spawn_depth`, `time` (LANGUAGE.md §5.54
Budgets), durations are quantity literals (`50ms`, §5.55), and exhausting a budget yields a typed
`BudgetExceeded{dimension, limit, spent}` failure value, raised before the operation —
Sema has no raise; it is handled with `expect`/`?` like any typed failure (LANGUAGE.md §5.20) —
mirroring AION's typed denials. Concurrency is not declared in source: there are no `worker`
profiles and no `parallel … by <profile>` (D153); the agent fan-out is sized by the
`[scheduler]` table of `sema.toml` (`max_agent_parallel`). Illustrative:

```sema
simulate def summarize(doc: Document) -> Summary by models.writer:
    sem "Concise factual summary; no speculation"    # descriptor conditions the distribution
    budget tokens=512, model_calls=3, time=50ms

summaries = parallel docs map d => summarize(d)
```

### 4.2 Over-subscription behavior

**Queues, never crashes** (BRIEF §4). Over-subscription is handled by the PagedAttention preemption
discipline generalized: requests queue with deadlines; KV blocks and adapters are evicted/compressed/
checkpointed under pressure; a **deterministic degradation ladder** is declared per lane (e.g.
Tier-M `~=` degrades to Tier-S with a provenance note; a `simulate` call degrades to its
contract-declared fallback) before any request is rejected with a typed error. OOM-kill is a
design bug, not a behavior.

### 4.3 OS integration

On Linux, policy-confined actor groups map to **cgroups v2 subtrees** (`cpu.max`, `memory.high/max`,
`io`) so CPU/RAM budgets have OS-enforced teeth ([kernel docs](https://docs.kernel.org/admin-guide/cgroup-v2.html));
this same mapping is what makes the kernel-adjacent target (§8) a configuration change. **VRAM has
no cgroup equivalent** — the residency manager (§2.4) is the VRAM governor on all platforms, which
is why it must be first-party and policy-aware.

### 4.4 Observability: `sema top`

The BRIEF §4 "htop-class tool that understands model workloads" is a thin client over runtime
tables the scheduler already maintains (no separate instrumentation system):

- per-model: residency tier, VRAM/RAM bytes, KV blocks, adapters loaded, queue depth, batch
  occupancy, tokens/s, warmup state, admission-gate version;
- per-lane: deadline overrun histograms, queue age, degradation-ladder activations;
- embedding service: interner size, tier hit rates (b1/int8/f32), cold-miss batch sizes, per-tier
  agreement stats;
- SMG: node/edge counts per layer, ring-buffer occupancy, folder lag, sketch memory;
- collectors: tap append rate, dropped samples, retention pressure, exporter backlog;
- workers: active `parallel` expressions, worker profiles, chunk sizes, merge mode, queue age,
  cancellation count, and `on_error` mode;
- healing: active episodes, budgets remaining, ledger tail;
- journal: append rate, segment sizes, replay-bundle exports.

Everything answers the AION debuggability requirement "why was this slow?" as a first-class query
([./research/02-aion-os.md](./research/02-aion-os.md) §2.3). Export: OTel metrics/spans as a lossy
projection; internal model keys on symbol IDs + value hashes that join the SMG
([./research/11-semantic-memory.md](./research/11-semantic-memory.md) §4).

### 4.5 Concurrency model

**Decision (RT-10).** Three commitments:

1. **No GIL, ever.** The runtime is natively parallel (Rust, work-stealing multithreaded scheduler
   in the Tokio family). Blocking inference runs on dedicated compute pools, never on the async
   reactor. Foreign GILs (legacy CPython interop) are modeled as *schedulable resources* owned by
   the governor and visible in `sema top` (INTEROP.md owns the details).
2. **Structured concurrency + supervision trees as language semantics.** Sema owns its
   actor/supervision semantics (they are language constructs, not an exposed library): OTP's
   restart strategies, permanent/transient/temporary child taxonomy, and restart-intensity
   escalation transfer directly ([Armstrong 2003](https://erlang.org/download/armstrong_thesis_2003.pdf);
   [Erlang sup_princ](https://www.erlang.org/doc/system/sup_princ.html);
   [./research/10-self-healing-drift.md](./research/10-self-healing-drift.md) §2). Implemented on
   the async runtime (ractor/kameo-style), not on BEAM.
3. **Parallel-by-default circuits.** Independent branches of a computational circuit execute in
   parallel by default; the compiler proves independence from the IR (effects +
   data deps are visible in the `sema` dialect), and the scheduler fuses parallel semantic ops into
   batches (§2.5). Sequential execution is what requires annotation, not parallelism.

Author-visible data parallelism still uses explicit syntax: `parallel` for transforms, searches,
reductions, streams, and compact ordered `parallel [...]` comprehensions; `worker` profiles for
lane, batching, queue, merge, deadline, and error knobs. Omitting a profile selects the container's
runtime default (`workers auto`, bounded queue, deterministic merge). Child tasks inherit the
parent policy meet, trust labels, container bindings, tap collectors, budget, and cancellation
token. CPU-bound work uses work stealing; model-heavy work is coalesced into runtime batches when
model identity, prompt shape, and policy permit it; blocking foreign calls run on foreign worker
pools so a legacy runtime's lock becomes a visible resource, not a global Sema bottleneck.

**The actor boundary is one mechanism serving three requirements**: fault boundary (supervision,
self-healing scope), policy/capability boundary (capabilities attach to actors; a `simulate` actor
under "no exec" owns no exec capability), and resource boundary (cgroup subtree + lane budgets) —
BRIEF §3.5, §3.8, §4 with one construct
([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §7.8).

---

## 5. The semantic memory subsystem (SMG)

Full schema rationale in [./research/11-semantic-memory.md](./research/11-semantic-memory.md) §6;
this section fixes the decisions.

### 5.1 Shape: one node space, layered edge overlays, always rebuildable

**Decision (RT-11).** The SMG adopts the **code-property-graph shape** (one node identity, typed
edge overlays — AST/call/dependence/semantics/provenance — Joern lineage,
[IEEE S&P 2014](https://ieeexplore.ieee.org/document/6956589)) with **Glean's durability posture**:
the graph is an immutable-facts cache the compiler + journal can always regenerate; deleting it is
never data loss. Four layers, one identity space:

| Layer | Producer | Contents |
|---|---|---|
| **L0** static code | compiler queries | modules, decls (incl. `simulate` interfaces, model bindings), params/fields, syntax anchors (AST stays in the parser's structure-shared trees — not duplicated), foreign bindings |
| **L1** semantics & governance | compiler + annotations | descriptors (+embedding refs), contract clauses, `semantics` predicates (+ pinned verifier refs), policies, synthesized `TestCase`s, `DistBaseline` **sketches** for `monitor` |
| **L2** runtime provenance | journal folder | `Activation` (PROV Activity), interned `Value` (PROV Entity), `Agent` (human/model/healer), error/violation/drift events, `RepairAction` episodes |
| **L3** derived views | incremental Datalog | reachability closures, **policy-downstream sets**, similarity clusters — rebuildable, never authored |

Node identity: **SCIP-style stable, content-derived string symbol IDs, part of the language ABI** —
traces recorded against binary N join the graph of binary N+1, and Python/TS interop callers appear
in the graph natively ([./research/11-semantic-memory.md](./research/11-semantic-memory.md) §1.3,
Implication 4). L2 vocabulary is **W3C PROV-DM** (`used`/`wasGeneratedBy`/`wasAttributedTo`), which
makes "never silent" *checkable*: a repair without a complete PROV chain is a policy violation the
runtime rejects ([W3C PROV-DM](https://www.w3.org/TR/prov-dm/)).

### 5.2 Incremental maintenance: the compiler is a query engine

**Decision (RT-12).** The compiler is a **Salsa-style incremental query engine from day one** —
red-green revalidation, backdating, durability classes (stdlib high / locked deps medium /
workspace low / open file lowest) — because "always current" memory, incremental `assure`
verification, and cheap re-verification all reduce to this one discipline, and it cannot be retrofitted
([Salsa red-green](https://salsa-rs.github.io/salsa/reference/algorithm.html);
[./research/11-semantic-memory.md](./research/11-semantic-memory.md) §2.1, Implication 2). The
compiler, LSP, `assure` verification cache, and SMG static layers are **one query database**, not four systems.

Update rules:
- **Edit time**: tree-sitter-grade incremental reparse → per-unit L0/L1 subgraph replacement, with
  cross-unit edges as lazily-saturated partial paths (the stack-graphs invariant — no pass writes
  edges outside its unit; [arXiv:2211.01224](https://arxiv.org/abs/2211.01224)) → dirty-lazy
  (Adapton-style) invalidation of embeddings/tests/baselines: nothing expensive recomputes until
  demanded. Backdating stops reformat-avalanches from re-embedding unchanged descriptors.
- **Run time**: hot path limited by invariant I3 — ring-buffer appends (fixed-size events),
  lock-free content-hash interning, O(1) sketch updates, precomputed policy-bit checks. A
  background **folder** samples rings into L2 nodes/edges; anomalies (error, violation, drift
  alarm) flip the surrounding window to full retention — record cheap, derive rich, escalate on
  anomaly (Pernosco/rr posture, [./research/11-semantic-memory.md](./research/11-semantic-memory.md) §4).
- **L3**: a small semi-naive Datalog evaluator with retractions — *not* full differential dataflow
  until a 1 MLOC benchmark demands it. Policy reachability as a materialized view is what makes
  enforcement a bit-check at call time.

### 5.3 Storage tiers and budgets

Targets for a 1 MLOC program (~200k L0/L1 nodes, ~1M edges, ~500k distinct semantic values),
derived in [./research/11-semantic-memory.md](./research/11-semantic-memory.md) §6.4:

| Tier | Medium | Contents | Budget |
|---|---|---|---|
| T0 | RAM | syntax trees, symbol tables, ring buffers (≈16 MB), sketches, b1×256 vectors + ANN links | **~100–150 MB** |
| T1 | mmap/disk | full graph (SQLite/RocksDB immutable facts), int8×256 vectors, usearch `view` index | ~0.5–1 GB disk, RAM = page cache |
| T2 | disk/object | f32 embeddings (recomputable ⇒ default deleted), historic trace epochs, healed-code lineage | opt-in |

At 100 kLOC (embedded profile) the same scheme is ~10× smaller: T0 ≈ 10–20 MB — the number that has
to hold for the robotics forcing function, flagged for validation (§10).

**Context assembly is a language-level primitive**: budgeted personalized PageRank from seed nodes
over the typed graph (aider/HippoRAG pattern, LLM-free at query time,
[arXiv:2502.14802](https://arxiv.org/abs/2502.14802)), exposed to healing, semantic debugging, and
external agents via the toolchain. The negative space is equally decided: **no LLM extraction of
the graph (GraphRAG), no LLM-managed writes (MemGPT)** — the compiler and runtime are the
extractors; the graph is true by construction
([./research/11-semantic-memory.md](./research/11-semantic-memory.md) §5, Implication 12).

---

## 6. The execution journal (AION lineage)

**Decision (RT-13).** Every nondeterministic boundary event — model call, `simulate` I/O, semantic
predicate evaluation, tap collector record, event emission (§6.1), policy decision, contract check, healing act, foreign call at the FFI seam —
is a **hash-chained, content-addressed, seed-carrying event** appended to the journal
([Haber & Stornetta 1991](https://doi.org/10.1007/BF00196791); hash trees per [Merkle, CRYPTO 1989](https://doi.org/10.1007/0-387-34805-0_21)). Schema v0 is
AION's `aion-eventlog` schema adopted verbatim (event = timestamp, principal, capability scope,
kind, `model_id`, payload CID, prev-CID chain per session; 375 lines, tested, tamper-evident —
[./research/02-aion-os.md](./research/02-aion-os.md) §4, §6.1), hardened with segmenting, fsync
policy, and streaming reads. The journal format is a **public artifact of the language**, like the AST.

The journal is not observability; it is semantics (invariant I2). Consumers:

1. **Replay determinism** = the definition of correctness for the verification engine (`assure`) over generative code:
   record `(call site, model_id, seed, inputs, outputs)` at the narrow boundary (rr's lesson at
   language granularity, [arXiv:1705.05937](https://arxiv.org/abs/1705.05937)); any failing
   execution is replayable and any candidate patch re-runnable against the *actual* failing trace.
2. **`monitor`** computes drift windows over the journal's event stream (sketches live in SMG L1;
   raw events feed them).
3. **Healing forensics**: the healer's context is journal + SMG joins, never file scraping (§7).
4. **Audit**: every privileged decision returns allow/deny with a reason and a trace ID appended —
   prompt injection becomes "a denied request with an audit trail"
   ([./research/02-aion-os.md](./research/02-aion-os.md) §2.4).
5. **Admission gates**: model/system updates replay stored traces before promotion (§2.1).
6. **Training export**: the trace→GRPO exporter pattern (rewards from contract checks) is kept as a
   governed, opt-in consumer — a language whose journal is RLVR-ready lets deployed programs improve
   their own models under policy ([./research/02-aion-os.md](./research/02-aion-os.md) §6.6).
7. **Tap collectors**: `|>` samples are replayable journal events or sketch updates; plotting and
   external experiment trackers consume them asynchronously under `observe.export`, never on the
   hot path.

Retention is policy-governed (a `no-PII` policy confines what the folder may persist — memory
retention itself is a policy surface,
[./research/11-semantic-memory.md](./research/11-semantic-memory.md) §6.5). Deletion is cryptographic
where required: per-segment keys, key destruction + auditable deletion record (AION-V's forgetting
discipline, [./research/02-aion-os.md](./research/02-aion-os.md) §2.2).

**Rejected alternative.** OTel-native internal representation: spans carry string attributes, not
graph references. OTel is the *export* projection; the internal model keys on symbol IDs and value
hashes that join the SMG.

### 6.1 Event bus

The `event` / `emit` / `subscriber` construct (LANGUAGE.md §5.19) is journaled work, not a side
channel. `emit` appends an `EventEmitted` record to the same hash-chained journal as model calls
and contract verdicts, so replay reproduces delivery order and handler effect traces exactly.
Each subscriber owns a **bounded queue** (`on_full` ∈ block | drop_oldest | fail); drops are
journaled `EventDropped` records, never silent. Delivery is per-emitter FIFO per subscriber — per
`key` value when the event declares one, cross-key deliveries concurrent. Handlers run as
structured children of the scope that owns the subscriber (the module's container scope, or the
enclosing `supervise` — §4.5): no orphan tasks, and a handler failure is a typed
`SubscriberFailure` routed to that supervision scope. Shutdown drains queues under the container
deadline and journals undelivered events as `EventUndelivered`. The prelude's runtime lifecycle
events — `Alert`, `MonitorVerdictChanged`, `HealEvent`, `ContainerStarted`, `PolicyDenied`,
`RepairExhausted` (§6.2), and `log.Record` (§6.5) — ride
this same bus, so operational reactions to scheduler, monitor, and healer state are ordinary
subscribers (§7.2), not runtime hooks.

### 6.2 Decode and repair engine

The decode-and-repair protocol (LANGUAGE.md §5.22) is a runtime service sitting between the
engine layer (§2.2) and the contract machinery, and it journals like everything else.

**Layer selection.** When Sema's own engine serves the call, the wire-schema artifact compiles
to a decoding grammar and R0 (syntax) defects are impossible by construction — token masks
enforce the shape while the reference validator remains the decider (same
overapproximation rule as the Sema grammar itself, LANGUAGE.md §6). For unowned/API models the
engine runs schema-aligned parsing: local recovery (quote/bracket repair, case folding,
tolerated trailing text) is attempted first and surfaced as scored coercion flags in `check`
metadata; only unrecoverable residue starts a repair round.

**Round execution.** A repair round is an ordinary model call on the **same lane, budget
account, and policy envelope** as the originating call — repair can starve nothing it could
not already consume, and `sema top` shows rounds under the originating call's span. The
repair prompt is assembled from the defect list (field paths, descriptors, raw/normalized
values, parser diagnostics, judge evidence), a digest of accepted fields, and the original
call's meaning IR; under `patch=fields` the model emits only the failing paths and the
runtime merges before re-validating the full ladder. Candidate values are content-hashed
per loop; a repeat hash terminates the loop as oscillation.

**Journal records.** `DecodeAttempted` (target type hash, wire format, layer),
`RepairRound` (defect list, patch, merged-value hash, per-round token/time cost), and
terminal `DecodeCompleted` | `RepairExhausted` (the latter also emitted as the prelude
event on the §6.1 bus). Replay re-derives every round exactly: same defects, same prompts,
same merges — a repaired value is as replayable as a first-try value.

**Serialization.** The outbound direction uses the same wire mapping (LANGUAGE §5.22
`serialize`): journal payloads, `state` checkpoint records, event payloads on the §6.1 bus,
and bridge-membrane lowering all share the one byte-stable rendering, so a value round-trips
identically wherever it crosses a boundary and the round-trip law is checkable by the verify
engine. There is no second serializer anywhere in the runtime.

### 6.3 Streams in the journal (LANGUAGE §5.25)

A stream is journaled at *stage* granularity, not element granularity, or the journal
would be the materialization streams exist to avoid. `StreamOpened` records the pipeline's
stage table (stage ids, labels, source spans) and correlation id; per stage, bounded
counters — in, out, dropped, latency — update at tap cost, always on; `StreamBatch`
records batch counts and **content-addressed digests** (payloads above a size threshold
journal as digests with a pinned source, never inline); `StreamClosed` records the
terminal status — ended, cancelled, or the terminal `Err` the terminator law requires.
Under the debug profile, dropped elements additionally journal sampled digests, which is
what `sema debug why <digest>` joins against (§6.4). Replay re-issues pulls in journal
order against pinned sources or recorded digests. These are stream-transport design rules;
the reference executor explicitly rejects `parallel stream` at admission and evaluation.
Its finite parallel implementation does not claim pull-driven streaming/backpressure.

### 6.4 Debug plane (LANGUAGE §5.26)

Debugging is a read-side consumer of the journal plus a scheduler capability, not a
subsystem. **Attach** (`sema debug`, DAP in front — TOOLCHAIN §6.1) opens a session under
a session policy; attaching to a production lane needs an explicit grant and appends its
own journal record. **Pause** is lane-level suspension at a `breakpoint` anchor or a
session-set stage/predicate breakpoint; RT lanes refuse interactive pause — their
debugging story is post-mortem replay, which is just a journal cursor. **Snapshots** are
assembled from the paused frames joined with the journal tail into the typed
`DebugSnapshot`, redacting by trust label unless the session policy grants disclosure;
the same value feeds DAP clients, healing context (§7), and template splices. Semantic
breakpoints run their judge on the session's budget account, never the program's.
**State edits** fork the journal into a branch flagged debug-tainted; the verify engine,
monitor baselines, and the training exporter (§6 consumer 6) refuse tainted branches.
The `why` query resolves a digest to its lineage — producer stage, window origin, decode
attempt, repair rounds — by joining §6.3 records with §6.2's.

**Current native-boundary constraint.** DAP rejects in-process `c.abi` calls with
`DebugUnsupported`: native stdout cannot share the framed debug stream safely.
Governed execution rejects the same path because an in-process library cannot be
policy-confined. The ungoverned, non-DAP slice uses a declaration-derived supported
signature, a private verified artifact that is unlinked immediately after load, and an
interpreter-local handle. An isolated native worker is required before either rejection
can be lifted.

### 6.5 Log pipeline (LANGUAGE §5.27)

`log.*`/`print` records are §6.1 bus events; **sinks are asynchronous projections of the
journal**, never the record of truth — the journal was always recording, so "where logs
go" is pure configuration. Sink workers run under `observe.export` with the same
non-interference rules as collector exporters (§6 consumer 7): outage → bounded
buffer-then-drop with a journaled `LogDropped`, `strict` opt-in for typed failure.
**Rendering — including both masking tiers — happens at the sink boundary**: the sound
tier consults trust labels (a secret-labeled value never reaches an exporter's memory
unredacted), the scrubber tier runs on rendered strings, and per-sink disclosure grants
are checked here, so one record can render redacted to OTel and disclosed to a
policy-granted local audit sink. Default sinks per deployment profile (dev console;
server rotated JSONL under the run directory), rotation and rate budgets enforced by the
scheduler's per-namespace accounting. Bridge stdout/stderr and foreign logging APIs
(Python `logging`, JS `console`) are captured into the same bus as `untrusted`-labeled
records under the bridge's namespace — one narrative stream, no side channel. The OTel
exporter projects records and `@trace` spans onto OTLP with correlation ids preserved;
OTel stays the export projection (§6's rejected alternative stands).

### 6.6 Audit levels and record-keeping (EU AI Act Art. 12)

The journal is graded so the common path stays cheap and full regulatory compliance is
opt-in — `[journal] level = "..."` in `sema.toml` (default `standard`). Overhead is a
function of the preset, so the *decision* to record more is itself a performance knob:

| Level | Records | Overhead | Use |
| --- | --- | --- | --- |
| `off` | nothing | none | throwaway runs |
| `minimal` | base event trail (effects, errors, logs) + monotonic `seq` + epoch `ts` | lowest (hot-path only) | perf-critical / dev |
| `standard` *(default)* | + **decision** records (model calls, policy verdicts, degrade, supervision/heal) with ISO-8601 UTC time; + run-boundary records (period of use) | low — decisions are infrequent vs. effects | the level at which an AI-assisted decision is reconstructable |
| `audit` | + tamper-evident **hash chain** over every record; + full input/output values; + a compliance header (run id, level, retention, toolchain version) | higher (hashes the hot path) | high-risk / regulated deployments |

Every record carries a monotonic `seq`; decision/lifecycle records carry an ISO-8601 `time`;
`audit` adds `{prev, hash}` where `hash = FNV-1a(prev_hash, line)` — any edit or deletion
breaks the chain from that point on. A **decision** record names the choice (`model.invoke`
with model id + seed, `policy` allow/deny with the reason, `degrade`, `restart`/`fallback`,
`heal`) plus the fields that make the outcome reconstructable; an accepted self-`heal` patch
is logged as a **`modification`** record — a *substantial modification* in the regulation's
sense.

This maps directly onto the EU AI Act's record-keeping obligations for high-risk systems:

| EU AI Act (Reg. 2024/1689) | Sema journal mechanism |
| --- | --- |
| **Art. 12(1)** — automatic logging of events over the system lifetime | the journal is always recording (I2); sinks are projections (§6.5) |
| **Art. 12(2)(a)** — identify risk situations and **substantial modifications** | `decision`/`degrade`/`supervise.failure` records; accepted `heal` patches → `modification` records with the acceptance-gate trail |
| **Art. 12(2)(b)/(c)** — post-market + operational monitoring | `monitor` verdicts + decision records exported via §6.5 sinks |
| period of use (start/end date-time) | `run.start` / `run.end` records with ISO-8601 UTC time |
| reconstruct an individual AI-assisted decision | `decision` records (input preview, model id, seed, policy reason, gate results) |
| log reliability / integrity | `audit` hash chain + monotonic `seq` |
| **Art. 26(6)** — retain logs ≥ 6 months | `retention_days` (default 186) in the run header; retention is an operator/sink concern (§6.5), the runtime records the target |

The runtime provides the *technical capability* to record and reconstruct; retention,
export, and access control are deployment concerns (§6.5 sinks, §8). Compliance is a
configuration (`level = "audit"`), not a rewrite.

The local Unix journal-lifecycle operations hold an exclusive run-store lock only
for their operation scope. Scope exit explicitly unlocks the shared open-file
description before closing its descriptor, so a descriptor briefly inherited by a
concurrent child launch cannot prolong ownership and spuriously block the next
retention or recovery operation. A live owner still rejects competing operations.

### 6.7 Durable circuit owner (LANGUAGE §5.54)

One local interpreter owns each outer `circuit` run. It creates
`.sema/runs/<run-id>/state.json` atomically, appends lifecycle/work records to
segmented JSONL, stores completed leaf results by content key, and writes every
completed leaf value to the content-addressed artifact directory. Nested
circuits share the outer owner; `@provides("agent.execute")` adapters execute
leaves but never acquire the run lease.

The work aggregate follows ordinary value dependencies. An agent call is a durable leaf.
`spawn` creates a callable/scope-owned deferred task; ownership exists before defaults
or injection can create children. Explicit join or successful owner exit executes children
in creation order. Handled ordinary join errors remain observed; raised or propagated
owner failure cancels pending children without starting new mutations. Captured
policy/row/budget/trust authority meets current authority, including the joiner's taint.
`join()` returns `Result[T, TaskError]` with the original typed cause. Suspension is
unsuppressible even when carried by task/parallel wrappers; supervision cannot restart,
heal or fall back successfully through `NeedsReconciliation`.
Counters remain shared with enclosing budgets. Replay **V4** retains uncertain starts
and completed artifacts across local supervision rollback; external effects are not
EnvSnapshot state. Failed resume re-enters the entrypoint with restored spend and
completed memo reuse, not a restored program counter. Semantic edits and V3/legacy
schemas fail before top-level effects.

The optimized `parallel [agent(x) for x in xs]` path dispatches dependency-ready,
read-only/disjoint static leaves to bounded OS threads. Each thread constructs an
independent child SEMA session from a serialized context packet; the reference
interpreter's `Rc<Value>` graph is never shared across threads. Typed durable results
and usage counters return to the owner on both success and failure. All launched usage
is settled before result/observation handling can propagate an error; failed work does
not acquire a second allowance. The owner updates frontier, memos, artifacts, contracts
and enclosing budgets. Dynamic agents, defaults, nonprimitive admission, local policy
scopes and unknown/mutating rows remain on ordinary serialized durable admission.

Leaf identity is the hash of circuit symbol, callsite, agent semantic source,
serialized inputs, parent path, and dynamic ordinal. A completed memo is replayed
without another model/tool turn. A started-but-incomplete read-only leaf may be
retried; one whose derived row contains an external mutation suspends with
`NeedsReconciliation`. This is the local-first recovery contract behind
`sema circuit run|resume|list|show|cancel`; distributed leases remain a service
boundary concern.

Fingerprints, memo artifacts and child transport share the existing JSON encoder's
private, versioned durable mode. It preserves recursive type identity, exact float
and Sim bit patterns, struct/enum identity, embedding kind, typed error evidence and
fields, quantity SI/display metadata and validated canonical CSR arrays. Bounds and
cycle rejection remain mandatory. Internal runtime-type tags are not admitted by
ordinary external JSON; no scientific sparse value is silently converted into a dict.
Public `Session.call_json` retains the ordinary JSON wire boundary and reports
`JsonError` for unsupported JSON outputs. Internal durable worker output failures
remain `TransportError`, independently of the usage already consumed.
Existing non-wire capability, bytes, Tensor, set and truth values still require a
faithful explicit transport rather than diagnostic `repr` or a fake fallback.

Native argument admission (D169) precedes the callee effect/observation/provider
boundary for direct and first-class calls. One registry supplies keyword policy,
logical slots and arity to runtime, checker, docs and editor. `log.*` unique fields
remain actual log payload; foreign Python keywords remain explicit forwarding.

#### Circuit observation ABI

The journal is also the single source for live topology views; no viewer owns or
reconstructs scheduling state independently. The first bounded implementation
slice now emits exact-schema `sema.observation/v1` records through the main
per-run SHA-256 chain for an outer circuit and isolated parallel-agent fan-out,
merge, spans, statuses, and agent-budget usage. A dedicated producer-order
observation cursor avoids transferring the asynchronous writer while the debug
API resumes by its bounded raw-journal cursor. Each sparse checkpoint also pins
the preceding typed cursor and every scan requires exact +1 continuity, schema,
and run identity across page boundaries. Journal-off avoids observation ID and
record construction; no-journal circuits fail before private run storage is
created. Parallel setup is preflighted before topology publication, and all
published statuses/spans close on semantic failure. Occurrence-scoped
fork/merge/agent IDs and attempts keep repeated callsites unique without
changing memo identity and stay deterministic across separate resume streams.
Executed circuit `require` statements emit declared ownership gates with strict
terminal `passed`/`failed`/`error` outcomes and canonical source links, never
predicate/value/error payloads. Each gate batch pre-serializes into one bounded
chained event carrying ordered per-record cursors and uses one live barrier;
an interrupted sink cannot expose a valid topology prefix.
Executed ordinary `if` and `match` statements under a circuit reserve one
occurrence-scoped decision ID and span start before predicate/scrutinee/guard
evaluation, then emit its ownership edge, terminal status, paired span,
and canonical selected-arm/else/no-match/error outcome. The six-record batch is
atomic, links only to the statement AST, and never retains predicate,
scrutinee, guard, or runtime values. The bytecode VM keeps an active decision
until terminalization, so condition truth errors produce the same redacted
`if.error` record as the tree walker; journal-off returns before outcome or ID
construction.
Current producers store all six records in one bounded chained event, while the
UI retains the older single-record stream's exact decision prefix outside
accepted graph state for replay compatibility. That tail is bounded to five
records and charged to the global cap; malformed continuations and incomplete
terminal pages fail closed. Lifecycle is refreshed before observations, and
terminal presentation is withheld until pagination reports no more raw records
and no pending typed tail remains.

The complete ABI extends this landed slice with a monotonically ordered,
redaction-safe projection containing:

- work identity, parent, dependencies, kind (`agent`, `task`, `fork`, `merge`,
  `decision`, `gate`, or `artifact`), derived title, role, status, and attempt;
- `parallel` fork membership and merge target, `spawn` ownership, and ordinary
  value-dependency edges;
- selected `if`/`match` arm and contract/policy/human/completion gate state,
  recording predicate and payload digests by default rather than sensitive raw
  values;
- budget usage, timing, stall reason, artifact references, and an event cursor
  that lets a consumer resume without rereading every journal segment.

Fork, merge, decision, and gate nodes are synthesized from ordinary SEMA; they
are not new declarations. A display title defaults to the agent symbol, its
`sem` purpose, and the dynamic ordinal, so the core does not gain a `title`
keyword. `state.json` remains the atomic current snapshot and segmented JSONL
remains the replay source. Both expose a versioned neutral schema so a terminal,
Cortex Control, OMP hook, or another harness can render the same run without
becoming its scheduler.

Completed isolated fan-out members and memoized resume paths publish
content-bound artifacts only after terminal completion. The artifact filename,
record digest, and coupled payload use the SHA-256 of the exact stored bytes;
byte-identical legacy FNV-64 names migrate fail-closed.

The current producer slice does not yet emit ordinary value-dependency edges,
decision kinds beyond executed `if`/`match`, non-`require` gate outcomes, typed
gaps, retries, or cross-process correlation through this ABI. Their exact v1
record shapes and payload policies are reserved and fail-closed, but
uninstrumented producers are not represented as if they had emitted evidence.

---

## 7. Self-healing loop placement

The healing design (triggers, statistics, gauntlet) is specified in
[./research/10-self-healing-drift.md](./research/10-self-healing-drift.md) §7; this section fixes
*where it lives in the runtime* and the non-negotiables.

### 7.1 Placement: healing is the supervision tree

**Decision (RT-14).** There is no separate "healing service." The healing runtime **is the
supervision tree** (§4.5) with a repair-capable supervisor: healing scopes follow the call/ownership
hierarchy (function → module/circuit → human escalation); per-site heal policies mirror OTP's
permanent/transient/temporary; and a **restart-intensity-style repair budget (≤ K attempts / T
window / site) with mandatory escalation** is language semantics, not a library default
([./research/10-self-healing-drift.md](./research/10-self-healing-drift.md) §2.2, §8.1). The
compiler proves every `heal`-annotated region has a monitor, a policy, a budget, and an escalation
target — the MAPE-K loop is total by construction.

### 7.2 The loop, mapped to subsystems

```
(1) TRIGGER    deterministic only: uncaught error + contract violation, LTL₃ ⊥ verdict,
               monitor drift alarm (conformal martingale > 1/α), policy denial.
               Never a model's opinion.                       [journal + RV monitors]
(2) TRIAGE     clean-state retry (OTP) → contract-declared fallback → only then synthesis.
                                                              [supervisor]
(3) CONTEXT    semantic stack trace: join live frames against SMG (decl, descriptors,
               contracts, policies, argument Value provenance, DistBaseline deviations),
               then budgeted PPR ranking. Deterministic, LLM-free, milliseconds.
                                                              [SMG §5.3]
(4) SYNTHESIS  fixed Agentless-style localize→propose pipeline; N candidate patches under
               the SITE'S policy capability envelope; on-device models first; Cranelift
               compiles candidates (bounds repair latency).   [model subsystem §2, dev tier §1.3]
(5) GAUNTLET   deterministic judges only, against a FROZEN oracle: replay of failing trace
               passes ∧ contracts hold ∧ PRE-PATCH assure suite + counterexample store
               pass ∧ no new monitor drift vs the PRE-PATCH baseline ∧ policy/type/
               completeness checks. Model ranking allowed; model ACCEPTANCE banned.
                                                              [journal replay + verification stack]
(6) ROLLOUT    patch = versioned overlay in the code graph (never in-place file mutation);
               shadow → canary → full, each watched by monitors, one-step rollback;
               every step a PROV-chained ledger event.        [SMG L2 + journal]
```

**The acceptance oracle is frozen at trigger time.** For functions whose only behavioral spec is
synthesized properties (the common case under default-on verification), regenerating the `assure`
suite from the *patched* code would validate the patch against an oracle partly derived from itself —
a behavior-changing patch shifts the synthesized properties, which then pass. So the gauntlet's
oracle is exclusively pre-patch artifacts: the pre-patch suite, the accumulated counterexample
store, human-authored contracts, and the replayed failing trace. A regenerated suite may only **add**
obligations to this set, never replace or relax any. The same rule governs heal-on-drift for
`simulate` descriptors (§7.3): a heal is judged against the **pre-patch** `DistBaseline`; recapturing
a baseline from the patched descriptor and then requiring `monitors.conforming` would let the healer
rewrite the spec until the alarm stops (specification-drift laundering). Post-heal baseline recapture
is a distinct, escalated, human-visible ledger event and is **never part of the gauntlet's own pass
condition**; descriptor-patch heals draw from a stricter repair budget than code-patch heals (§7.1).
ClearView's red-team survival — the precedent we cite — depended on exactly this property: fixed
detectors that the repair mechanism could not modify.

Load-bearing evidence for the shape: intrinsic LLM self-repair without external grounded feedback
is unreliable and can degrade results ([Olausson, ICLR 2024](https://arxiv.org/abs/2306.09896);
[Huang, ICLR 2024](https://arxiv.org/abs/2310.01798)) — so **the model proposes, the gauntlet
disposes**; a fixed pipeline beats an autonomous agent at lower cost
([Agentless, arXiv:2407.01489](https://arxiv.org/abs/2407.01489)); staged empirical patch
evaluation with automatic discard survived a DARPA red team in 2009
([ClearView, SOSP 2009](https://people.csail.mit.edu/rinard/paper/sosp09.pdf)) — Sema, holding
typed AST + contracts + semantics, must clear that bar decisively.

Every heal attempt terminates in exactly one typed, journaled outcome —
`HEALED / MITIGATED / REJECTED / ROLLED_BACK / ESCALATED / ABORTED` — and each outcome is emitted
as `HealEvent`, a prelude event on the journaled event bus (LANGUAGE.md §5.19; §6.1 here): callers
observe healing with an ordinary `subscriber ... on HealEvent:` declaration, never a runtime hook;
nothing is ambient or invisible (BRIEF §3.8 "never silent"; totality per
Erlang's lesson, [./research/10-self-healing-drift.md](./research/10-self-healing-drift.md) §7.3).

### 7.3 Runtime obligations this imposes elsewhere

- **`monitor` runtime half**: compile-time reference profiles are versioned artifacts (sketches in
  SMG L1, produced by the verification harness, `assure`) — but they are captured from **synthesized inputs**,
  which are not exchangeable with production inputs *by construction*. THEORY.md §4.3's
  anytime-valid claim (false-alarm ≤ α) holds only against a null the deployment data could
  actually satisfy; run the e-process directly against the compiled sketch and at t=0 the monitor
  either alarms on benign input-distribution mismatch or its tolerances must be widened until the
  α certificate is vacuous. The compiled sketch is therefore a **prior, not the armed null**. The
  deployment protocol is a mandatory **burn-in**: the runtime recaptures a production reference
  window (a versioned, journaled artifact, PROV-chained to the compiled prior it supersedes) before
  `heal`/`degrade` actions arm; until burn-in completes, drift verdicts are advisory (`warn` only)
  and gross deviations from the compiled prior surface as *deployment-mismatch* diagnostics, not
  drift alarms. The e-process then runs against the production-anchored null. Where feasible,
  baselines are **input-conditional** (residual/output-given-input scores) rather than marginal,
  which shrinks the synthesized-vs-production gap at the source. This obligation must land in
  THEORY.md (Q3) and TOOLCHAIN.md's distribution-capture open question; tracked here in §10.
  Runtime comparison = effect-size test (PSI/MMD/domain classifier) wrapped in a **conformal test
  martingale** for anytime-valid false-alarm control (alarm at wealth > 1/α,
  [arXiv:1706.03415](https://arxiv.org/abs/1706.03415)); verdicts are three-valued
  `{conforming, drifted, undecided}` — `undecided` is never coerced to OK. Monitors are O(1)
  time/memory (Copilot precedent) so they run in RT lanes on robotics targets
  ([./research/10-self-healing-drift.md](./research/10-self-healing-drift.md) §6, §8.7–8.8).
  Default drift action is `warn`/`degrade`; `heal` on drift is reserved for `simulate` functions
  whose descriptors are the patchable surface — judged against pre-patch baselines per §7.2's
  frozen-oracle rule.
- **Governor interaction**: synthesis and gauntlet runs execute in the **`best_effort` lane** under
  the site's budgets — the healer competes for model compute like any workload and yields to
  `rt`/`near_rt` lanes; a resource denial is an `ABORTED` outcome, not a stall (§10 keeps the precise
  yield policy open).
- **Policy interaction**: heal actions inherit the repaired site's capability envelope and have
  zero endorsement power — prompt-injection-driven "healing" is an escalation-proof dead end
  (GOVERNANCE.md; [./research/10-self-healing-drift.md](./research/10-self-healing-drift.md) §8.11).
- **Chaos testing**: the runtime's own test suite injects faults and drifts and asserts the loop's
  outcome distribution (heal/reject/escalate rates, time-to-recover) —
  [arXiv:2208.13227](https://arxiv.org/abs/2208.13227) — answering BRIEF §8.3 "how the runtime
  itself is tested."

---

## 8. Deployment targets

**Decision (RT-15).** Four profiles from one runtime, in delivery order:

1. **Generic Linux (servers) — first.** Full runtime: all engines, cgroups v2 enforcement,
   Landlock/seccomp backstops (GOVERNANCE.md), OTel export. This is the profile that must be
   complete for v1.
2. **macOS — development.** Full toolchain + runtime; Metal via llama.cpp/mistral.rs, MLX optional
   engine. Known enforcement gap: no cgroups, Seatbelt deprecated — macOS is a *development* trust
   profile; strong isolation cells on macOS use Wasm components (GOVERNANCE.md owns this).
3. **Sema Linux derivative — kernel-adjacent, later.** Because the runtime already (a) maps actor
   groups to cgroup subtrees, (b) owns VRAM/queue governance in userspace, and (c) speaks the
   Semantic Operator ABI, the dedicated image is **packaging plus privilege, not a rewrite**:
   runtime as PID-1-adjacent daemon, models as signed OS artifacts in the TCB (AION's model
   lifecycle, [./research/02-aion-os.md](./research/02-aion-os.md) §3), eBPF/LSM enforcement of
   policy manifests, journal as the system event log. On this target a compiled Sema module *is*
   an AION Context App: the compiler emits its capability manifest from `policy` declarations,
   its contracts from `semantics`/types, and its trace instrumentation — Sema is AION's
   Context-App language ([./research/02-aion-os.md](./research/02-aion-os.md) §7.1). Where both
   Sema's static confinement and AION's dynamic broker are active, the compiler **emits the
   manifest and the broker enforces it** (double enforcement accepted; cheaper than trusting
   either alone — noting this composition is listed open in 02 and is co-owned with GOVERNANCE.md).
4. **Embedded/robotics profile — the forcing function's endpoint.** LLVM AOT static binaries, no
   in-process compiler (healing degrades to triage + escalate, or ships with a Cranelift tier where
   flash/RAM allow), ExecuTorch/GGML engine profile, SMG T0 ≈ 10–20 MB, RT lanes with Copilot-class
   O(1) monitors. This is the profile that must design the **real hard-real-time story** — the RT
   preconditions of §4.1 (PREEMPT_RT/isolated cores, mlocked RT-path memory, pinned threads outside
   the work-stealing pool); until it does, the RT lane's promise everywhere is bounded-tail-latency
   best-effort. ExecuTorch-vs-GGML for Cortex-M-class stays open (§10).

**Rejected alternative.** Cloud-first serving runtime: explicitly a non-goal (BRIEF §9); remote
models exist only as the policy-gated engine class of §2.2.

### 8.1 Service transport (LANGUAGE §5.24)

The `service` construct declares interfaces; this runtime owns everything under them.
Transport is a **negotiated profile per endpoint pair**, pinned at handshake alongside the
wire-schema hashes: HTTP/JSON is the floor (any peer, any language), Sema-to-Sema peers
upgrade to a binary framing with Arrow payloads for bulk data (INTEROP §6's data plane —
same regimes, recorded). Hosting an `impl` is deployment wiring, not language surface:
the manifest's serve map (or `sema run --serve Ranker=:8443`) binds interfaces to
listeners, and the deployment map decides which `service` seams of one program run in
which process, container, or machine — the multi-GPU/multi-tenant split is this map plus
§2.4 residency, nothing in user code. Incoming requests are admitted under the transmitted
remaining deadline into §4.1 lanes; correlation ids stitch per-process journals for the
semantic debugger. Retry/backoff, `@idempotent` gating, and defect-list round-trips are
runtime obligations with their budgets charged to the calling site.

### 8.2 Stream transport and flow control (LANGUAGE §5.25)

Wire streams ride the §8.1 negotiated profile with **credit-based flow control**: the
consumer side extends credits sized by its queue bound, the producer suspends when they
run out — backpressure crosses the wire by construction, and the bounded-memory law holds
end to end. The transport owns the unit of carriage, invisibly to types: oversized single
elements (a `Bytes` blob, a large struct) are chunked and reassembled; small elements
coalesce into frames; Sema-to-Sema bulk data upgrades to Arrow record batches (INTEROP
§6's data-plane regimes). Element encoding is the §5.22 wire mapping per element, hashes
covered by the same handshake as unary calls — `VersionSkew` applies to streams
identically. The **terminator law is a transport obligation**: heartbeat/credit timeout,
peer death, or connection loss must surface as the single terminal
`Err(ServiceError.Interrupted)` — a wire stream never just stops. A streaming method's
`budget deadline` bounds inter-element gaps and is enforced by both sides' schedulers;
lifetime caps are lane budgets. Cancellation propagates by correlation id in both
directions (consumer drop cancels the remote producer; producer death terminates the
consumer). Mutual-streaming credit deadlock (two peers streaming to each other, both
queues full) is detected as a credit-wait cycle and broken with terminal `Err` on both
sides — surfaced, never hung.

---

## 9. Decision record

| # | Decision | Rationale anchor | Rejected |
|---|---|---|---|
| RT-1 | Rust host; C++ only vendored behind FFI | [06 §1](./research/06-runtime-substrate.md): ecosystem + safety for a runtime executing generated code | Zig (pre-1.0, no interop tooling; Roc precedent distinguished), C++ (safety), BEAM (perf/GPU) |
| RT-2 | MLIR + first-class `sema` dialect; comptime effects, content-hash cached; no AI in the compiler core | [06 §2](./research/06-runtime-substrate.md): Mojo-verified architecture; semantic ops must survive lowering | LLVM-direct, custom VM |
| RT-3 | Tiered codegen: Cranelift dev/heal + LLVM AOT release | [06 §2.3](./research/06-runtime-substrate.md) + [arXiv:2011.13127](https://arxiv.org/abs/2011.13127): order-of-magnitude codegen speed bounds repair latency; ~1.1–2× scalar-code gap is noise vs model calls | single-backend |
| RT-4 | Model identity `{backend, artifact, runtime_config}`; lockfiles, admission gates, rollback, warmup SLOs | [02 §3, R-A](./research/02-aion-os.md): reproducible semantics requires pinned models | floating "latest" refs |
| RT-5 | One `ModelEngine` trait; llama.cpp default, mistral.rs/ort/ExecuTorch/MLX profiles; **remote = policy-gated engine class** | [02 §6.2](./research/02-aion-os.md) proven trait shape; [06 §6](./research/06-runtime-substrate.md) | vLLM, engine lock-in, ambient cloud |
| RT-6 | Residency = mmap-tier + shared bases + paged LoRA adapters; **corrects BRIEF §3.11 "always-resident thousands"** | [06 §3](./research/06-runtime-substrate.md): 200×1B-Q4 ≈ 140 GB; S-LoRA unified paging | all-in-VRAM residency |
| RT-7 | Always-resident ~30 MB static embedder; `~=` tiered S/M/L with per-tier calibration | [06 §4](./research/06-runtime-substrate.md): 40 µs cold / 0.1 µs warm makes semantic equality hot-loop-viable | transformer-only embedding path |
| RT-8 | Interner = embedding cache; tiered b1→int8→f32 Matryoshka representation; `~=` = evaluation funnel | [11 §3](./research/11-semantic-memory.md): 32× reduction at ~96% quality; intern-first is MB-vs-TB | per-occurrence eager embedding |
| RT-9 | `rt`/`near_rt`/`best_effort` lanes; declared budgets; typed `BudgetExceeded` failure values; over-subscription queues + degradation ladders | [02 §2.3, R-G](./research/02-aion-os.md) | unbounded queues, OOM-crash semantics |
| RT-10 | No GIL; structured concurrency + OTP supervision as language semantics on a work-stealing runtime; parallel-by-default circuits; actor = fault+policy+resource boundary | [06 §5](./research/06-runtime-substrate.md), [10 §2](./research/10-self-healing-drift.md) | exposing Tokio, BEAM substrate, GIL-style global lock |
| RT-11 | SMG: CPG shape, 4 layers, SCIP symbol IDs in the ABI, PROV-DM runtime vocabulary, rebuildable-cache posture | [11 §1, §6](./research/11-semantic-memory.md) | separate AST/callgraph/semantics stores; LLM-maintained graph |
| RT-12 | Compiler = Salsa-style query engine (one DB for compiler/LSP/`assure`/SMG); dirty-lazy embeddings; Datalog-lite for L3 | [11 §2](./research/11-semantic-memory.md): cannot be retrofitted | pass-pipeline compiler, full differential dataflow now |
| RT-13 | Journal = execution semantics; AION eventlog schema v0; public artifact; policy-governed retention + crypto-forgetting | [02 §2.1, §7.3](./research/02-aion-os.md) | logging-as-afterthought, OTel-internal model |
| RT-14 | Healing = supervision tree + fixed 6-stage pipeline; deterministic gauntlet against a frozen pre-patch oracle; versioned overlays; typed total outcomes; repair budgets | [10 §4.4, §7](./research/10-self-healing-drift.md): self-feedback unreliable; ClearView/Agentless patterns | healing agent, in-place file mutation, model self-acceptance |
| RT-15 | Target ladder: Linux → macOS dev → Sema-Linux (kernel-adjacent = packaging + privilege) → embedded profile; Sema module compiles to an AION Context App | [02 §7.1](./research/02-aion-os.md); §4.3 cgroup mapping | cloud-first runtime |
| RT-16 | Native `agent` leaves inside one durable `circuit` owner; ordinary control/value flow is the graph; isolated-session read-only fan-out, content-keyed resume, content-addressed outputs, and conservative mutation reconciliation | LANGUAGE §5.54; centralized ownership contains error amplification while retaining bounded worker fan-out | second graph DSL; shared-`Rc` threads; immortal agents; distributed scheduler in v1 |
| RT-17 | One versioned circuit observation ABI derives fork/merge/decision/gate topology from ordinary execution and feeds every viewer | The durable owner already has the authoritative dependency graph and journal; projecting it prevents Cortex, OMP, and terminal views from inventing incompatible state | display keywords; a second workflow DSL; viewer-owned scheduling; OMP fork |

### Where the brief is explicitly corrected

1. **BRIEF §3.11 "hundreds to thousands of quantized, always-resident models"** → physically
   infeasible as stated (~140 GB for 200×1B-Q4); delivered instead as mmap-tiered weights + shared
   bases + thousands of paged LoRA adapters, preserving the observable capability (RT-6).
2. **BRIEF §4 "over-subscription queues rather than crashes"** is strengthened: queues *plus*
   declared deterministic degradation ladders *plus* typed budget errors — silent queuing alone
   hides starvation (RT-9).
3. **BRIEF §9 "no cloud"** is refined to "no *ambient* cloud": remote engines exist as a
   policy-gated engine class, because AION's own POC shows the local-only posture breaks under
   development pragmatics unless the escape hatch is governed rather than forbidden (RT-5).

---

## 10. Open questions

1. **Cranelift dev-tier viability for the `sema` dialect.** Cranelift's restricted type system
   (i8–i64, no aggregates) may force the dev tier through a more lowered IR than desired; a
   prototype must confirm dual-backend from one mid-level IR before the compiler design freezes
   ([06 §7.10](./research/06-runtime-substrate.md)).
2. **Tier-S/Tier-M agreement calibration.** No published head-to-head of static-embedding vs
   small-transformer agreement on *equality-style* judgments (MTEB measures retrieval); an in-house
   eval must set the default `~=` thresholds and escalation triggers per tier.
3. **VRAM governance depth on Metal/Vulkan.** No cgroup equivalent and no CUDA-grade residency
   APIs — how far the userspace VRAM governor can go on these APIs needs a spike.
4. **Healer-vs-workload compute contention.** The repair budget interacts with the resource
   governor: when synthesis competes with RT lanes on-device, the precise yield/priority policy
   (and whether healing may ever borrow from a reserved lane) is undesigned
   ([10 open questions](./research/10-self-healing-drift.md)).
5. **On-device canary semantics.** Shadow/canary rollout assumes divisible traffic; the analog for
   stateful/effectful functions on a single embedded device (shadow-on-mirrored-inputs? time-sliced
   canary?) needs design ([10 open questions](./research/10-self-healing-drift.md)).
6. **SMG budgets on embedded targets.** The ~10–20 MB T0 estimate at 100 kLOC must be validated
   against real quantized-encoder residency costs; interned-value admission/eviction policy under
   adversarial unique-string workloads is TBD ([11 §6.5](./research/11-semantic-memory.md)).
7. **Static-confinement × dynamic-broker composition on Sema-Linux.** We commit to
   compiler-emits-manifest + broker-enforces (double enforcement), but the failure-attribution and
   performance story when both layers disagree is undesigned; co-owned with GOVERNANCE.md
   ([02 open questions](./research/02-aion-os.md)).
8. **ExecuTorch vs GGML for the Cortex-M/robotics profile** — ExecuTorch 1.0 targets
   microcontrollers first-class, but its AOT delegate flow may conflict with runtime model-swapping
   semantics ([06 open questions](./research/06-runtime-substrate.md)).
9. **L3 engine sizing.** Semi-naive Datalog with retractions is the bet; benchmark at ~1 MLOC
   before ruling differential dataflow in or out
   ([11 §6.5](./research/11-semantic-memory.md)).
10. **Nonconformity score for `monitor` over embedding space** — the compile-time distribution
    capture of structured/generative outputs has no settled score; owned jointly with THEORY.md.
11. **Burn-in protocol parameters.** §7.3 mandates production recalibration before heal/degrade
    arms, but window sizing, the promotion test from compiled prior to production null, multi-tenant
    /multi-deployment baseline identity, and re-burn-in after healing events (each heal is itself a
    changepoint) are undesigned; the corresponding claim-side obligations are reflected in
    THEORY.md Q3, TOOLCHAIN.md's distribution-capture open question, and OPEN-QUESTIONS.md OQ-01/OQ-04.
12. **Hard-real-time preconditions for the RT lane.** §4.1 downgrades the default-profile promise to
    bounded-tail-latency best-effort; the embedded profile (§8.4) must specify the actual mechanism
    set (PREEMPT_RT vs isolcpus, mlock budget for RT-reachable data, priority inheritance across the
    actor runtime, RT-path validation tooling) and how `sema top` proves an RT lane's preconditions
    hold on a given deployment.
