# 06 — Implementation Substrate & Model-Execution Stack for the Sema Runtime

> Research input for the Sema design phase. Requirements source of truth: [./../BRIEF.md](../BRIEF.md).
> Date: 2026-07-07. Scope: compiler/runtime implementation language, IR strategy, AOT/JIT,
> on-device inference stacks, feasibility of embeddings-on-every-string, concurrency + resource
> governance, and a recommended substrate stack.
>
> Tagging convention: **[verified]** = I read the primary source (fetched page/PDF/repo).
> **[reported]** = claim from a cited secondary source or search result I did not independently reproduce.
> **[inference]** = my reasoning from verified/reported facts.

---

## 1. Compiler & runtime implementation language: Rust vs Zig vs C++

### 1.1 The evidence

**Rust**
- The 2024–2026 ML-systems ecosystem Sema needs is disproportionately Rust: [candle](https://github.com/huggingface/candle) (Hugging Face's minimalist inference framework), [mistral.rs](https://github.com/EricLBuehler/mistral.rs) (full-featured inference engine built on candle — 7.4k stars, 70 releases, active as of v0.8.x), [burn](https://github.com/tracel-ai/burn) (backend-agnostic DL framework), [ort](https://github.com/pykeio/ort) (ONNX Runtime bindings), [tokenizers](https://github.com/huggingface/tokenizers), [Cranelift](https://cranelift.dev/) (pure-Rust codegen), [Wasmtime](https://github.com/bytecodealliance/wasmtime). **[verified]** for mistral.rs/candle/Cranelift (read repos/docs); rest **[reported]**.
- Interop leverage is decisive for Sema's adoption-critical Python/TS story (BRIEF §5): [PyO3](https://github.com/pyo3/pyo3) powers Polars, Pydantic v2 (`pydantic-core`), Ruff, orjson, cryptography, and HF tokenizers in production, with [maturin](https://github.com/PyO3/maturin) as a mature wheel-building pipeline; [napi-rs](https://napi.rs/) is the equivalent for Node.js (Polars ships Rust/Python/Node from one core). **[reported]** — production-user list from the PyO3 README/ecosystem pages.
- Memory safety without GC: Sema's runtime is long-lived, concurrent (actors + model scheduler + knowledge graph), and hosts adversarial generated code. Rust eliminates the UAF/data-race bug classes at compile time. **[inference]** from Rust's well-documented ownership model ([ziglang.org's own comparison](https://ziglang.org/learn/why_zig_rust_d_cpp/) concedes Rust enforces correctness at compile time while Zig "provides freedom at the cost of responsibility").

**Zig**
- Genuinely attractive properties: dramatically faster compile times, allocator-passing style, easy static linking, best-in-class C interop, direct LLVM bitcode emission. The **Roc language rewrote its compiler from Rust to Zig (Feb 2025)** citing exactly these: Rust compile times slowed the team, Roc's compiler lifetimes were simple enough that the borrow checker paid rent it didn't earn, and Zig emitted LLVM bitcode in the shape they needed for whole-program optimization ([Lobsters thread](https://lobste.rs/s/0jknbl/roc_rewrites_compiler_zig), [HN](https://news.ycombinator.com/item?id=42935516)). **[reported]** — this is the strongest pro-Zig data point and should be taken seriously.
- Counterweights: Zig is pre-1.0 with breaking changes ongoing ([Wikipedia](https://en.wikipedia.org/wiki/Zig_(programming_language))), its library ecosystem is small, there is no PyO3/napi-rs equivalent of comparable maturity, and none of the inference stacks above are Zig-native. **[reported]**
- **[inference]** Roc's situation differs from Sema's in the decisive way: Roc's compiler is a *batch text-to-binary program* with simple internal lifetimes. Sema's runtime is a *persistent concurrent server* — actor scheduler, VRAM manager, embedding cache, live knowledge graph, self-healing loops — precisely the shape of program where Rust's guarantees matter most and Zig's manual discipline is riskiest.

**C++**
- Still the substrate of the two most important dependencies: LLVM/MLIR and llama.cpp/GGML are C++ ([llama.cpp](https://github.com/ggml-org/llama.cpp) exposes a C-style API in `include/llama.h`). ONNX Runtime is C++ with a stable C API ([onnxruntime.ai](https://onnxruntime.ai/)). **[reported]**
- **[inference]** But choosing C++ as the *host* language buys nothing those C APIs don't already give a Rust host, while importing the entire memory-unsafety liability into a runtime that executes LLM-generated code. Industry direction (CISA/NSA memory-safety guidance, new-language activity) is against greenfield C++ system cores.

### 1.2 Verdict

**Rust for the compiler frontend, runtime, scheduler, and all governance-critical code; C++ confined to vendored dependencies (MLIR/LLVM, llama.cpp) behind narrow FFI boundaries.** Zig rejected on ecosystem + pre-1.0 + no-interop-tooling grounds despite superior compile times; C++ rejected as host on safety grounds. The Roc precedent is acknowledged but distinguished: Sema's core is a concurrent long-lived system, not a batch compiler. **[inference]**

Mitigation for Rust's known cost (compile times, iteration speed): keep the workspace aggressively crate-partitioned; use Cranelift for debug-mode codegen of Sema programs (see §3) so *Sema users* never pay LLVM latency even though the toolchain itself is built with it.

---

## 2. IR strategy: MLIR vs LLVM-direct vs Cranelift vs custom VM

### 2.1 The Mojo/MLIR precedent (primary-source study)

I read Modular's LLVM Dev Meeting 2025 slides, *"Building Modern Language Frontends with MLIR — Lessons from Mojo's Compile-Time Meta-Programming"* (Lattner & Zhu, Oct 28 2025, [PDF](https://llvm.org/devmtg/2025-10/slides/technical_talks/lattner_zhu.pdf)). **[verified]** Key findings:

- Mojo exists because Modular "needed a portable systems programming language for heterogeneous compute"; it is "a real language, not a Python eDSL."
- The compiler is deliberately "predictable": it "does not embed AI or HW knowledge into the compiler itself" and "eschews compiler magic" — power comes from **user-level metaprogramming** (specialization, codegen, autotuning), not built-in heuristics.
- Comptime (`alias` = guaranteed compile-time eval; `var` = runtime) is executed by an **IR interpreter** at compile time that "supports ~arbitrary logic, including malloc," and can "materialize finished values to runtime." Types are comptime values → dependent types.
- The novel part: **parametric IR inside MLIR**. Generic declarations are type-checked *without instantiating* ("type checking is symbolic instead of concrete") to get good error messages, fast compiles, and no source shipping. A parameterized "base IR" (parameterized types + ops with typed attribute "holes") is manipulated by a "meta IR" (`kgen.param.if`, `kgen.param.for` for conditional/repeated instantiation). Mojo "uses MLIR to express manipulation of MLIR itself"; the KGEN dialect is the backbone.
- Their explicit critique of C++ templates: duck-typing instantiation errors, separate comptime/runtime languages, slow compiles, no debugger on comptime code.
- Modular's stack (MAX) reports 104–171% of vLLM throughput on B200/MI355X in their own benchmarks — evidence the MLIR route reaches SOTA kernel performance across NVIDIA/AMD/Apple targets from one codebase. **[verified]** (their slides; vendor-benchmarks caveat applies).

Corroborating: Mojo is described as the first language built entirely on MLIR, with a Dec 2025 roadmap to 1.0 ([Wikipedia](https://en.wikipedia.org/wiki/Mojo_(programming_language)), [Modular vision doc](https://docs.modular.com/mojo/vision/)); an SC'25 workshop paper demonstrates MLIR-based performance-portable HPC kernels from Mojo on GPUs ([arXiv:2509.21039](https://arxiv.org/abs/2509.21039)). **[reported]**

### 2.2 Why this matters for Sema specifically

**[inference]** Sema's headline constructs are *compile-time semantic machinery*: `testable` (compile-time test synthesis), `monitor` (distribution capture at compile time), `native` (toolchain-deterministic translation), contracts/completeness checks. Mojo proves the architecture Sema needs: a comptime IR interpreter running arbitrary logic during compilation is exactly the hook where Sema's LLM-assisted-but-cached stages (BRIEF §6) plug in — as *comptime effects with cache keys*, not compiler magic. The Lattner lesson "no AI knowledge in the compiler itself" maps directly onto BRIEF §6's "deterministic, cached, reproducible behavior as the default posture."

MLIR also gives Sema for free what a custom IR would cost person-decades to rebuild: dialect infrastructure to define a `sema` dialect (semantic ops: `sema.embed`, `sema.sim_eq`, `sema.contract_check`, `sema.policy_region`, `sema.simulate_call`) that lowers progressively to `llvm`/`gpu`/`linalg` dialects; GPU targeting (NVVM/ROCDL/SPIR-V); and a shared ecosystem (IREE, torch-mlir, Triton's MLIR use). **[inference]** grounded in MLIR's documented dialect design ([mlir.llvm.org](https://mlir.llvm.org/)).

### 2.3 Cranelift and the tiered answer

Cranelift's own comparison doc ([compare-llvm.md](https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/docs/compare-llvm.md), **[verified]**): single IR throughout (vs LLVM's four), "fast compilation when mid-level optimization is not needed," currently *no* mid-level optimizations, restricted type system (i8–i64, no aggregates), fewer targets. Measurements: roughly an order of magnitude faster codegen than LLVM in Wasmtime's context, with generated code ~2% slower than V8/TurboFan and ~14% slower than LLVM-based WAVM ([LWN on cg_clif](https://lwn.net/Articles/964735/), Cranelift README). **[reported]**

**[inference]** For a language that hosts models, the 14% scalar-code gap is noise: a single 4-bit 1B-parameter LLM decode step costs tens of milliseconds; a `semantics()` check costs 40µs–30ms (§4). The latency budget is dominated by model execution, so *compile latency* (REPL, self-healing recompiles, `testable` iteration) is worth more than peak scalar codegen — except in the embedding/similarity kernels, which live in the inference stack (llama.cpp/candle kernels), not in user-code codegen.

### 2.4 Verdict

**MLIR-based compiler with a `sema` dialect; two backends from the same mid-level IR: Cranelift (or LLVM -O0) for dev/JIT/self-healing tier, LLVM AOT -O2/-O3 for release tier.** Custom bytecode VM rejected: it forfeits GPU dialects, C-ABI-grade native performance (BRIEF §4 "close to metal"), and the Mojo-proven comptime architecture; it also doubles the interop surface. LLVM-direct (Rust/Swift/Clang style, no MLIR) rejected: Sema needs high-level semantic ops to survive into the IR for policy regions, provenance, and the runtime knowledge graph — flattening straight to LLVM IR erases exactly the structure BRIEF §3.9 requires the runtime to keep. **[inference]**

### 2.5 AOT vs JIT for a model-hosting language

**[inference]**, from the verified pieces above:
- **AOT (LLVM) for release**: embedded/robotics targets (BRIEF §1 forcing function) need deterministic startup, no in-process compiler, auditable binaries — and policy/capability checks compiled in, not patched at runtime.
- **JIT/fast-AOT (Cranelift) for development and self-healing**: self-healing (BRIEF §3.8) regenerates and re-runs code at runtime; an order-of-magnitude-faster backend directly bounds repair latency. Wasmtime demonstrates the same engine serving JIT and AOT-from-the-same-IR.
- **The models themselves are neither AOT nor JIT in the host sense**: they execute in the inference stack's kernels. The compiler's job is *orchestration codegen* + embedding/similarity kernels; the latter can be AOT-compiled MLIR `linalg`/`gpu` kernels or delegated to GGML/candle ops.

---

## 3. On-device inference stacks (2025–2026 SOTA)

| Stack | Language / embed story | Quantization | GPU coverage | Maturity signal |
|---|---|---|---|---|
| [llama.cpp / GGML](https://github.com/ggml-org/llama.cpp) | C/C++, stable C API (`llama.h`), designed as a library | GGUF 1.5–8 bit (K-quants, i-quants) | CUDA, HIP, **Metal (default on macOS)**, **Vulkan**, SYCL; multiple backends in one build | De-facto standard; Dec 2025 added full Android/ChromeOS acceleration ([repo](https://github.com/ggml-org/llama.cpp), [build docs](https://github.com/ggml-org/llama.cpp/blob/master/docs/build.md)) **[reported]** |
| [mistral.rs](https://github.com/EricLBuehler/mistral.rs) | Pure Rust crate (`mistralrs`), PyO3 bindings | GGUF 2–8 bit, GPTQ, AWQ, HQQ, FP8, **ISQ** (quantize any HF model in-situ), UQFF | CUDA (FlashAttention V2/V3), Metal, CPU; multi-GPU | **PagedAttention + continuous batching by default across devices**; text/vision/audio/speech/image-gen/embeddings in one engine, 45+ architectures; MCP client built in **[verified]** (README) |
| [candle](https://github.com/huggingface/candle) | Pure Rust, minimal deps | GGUF-compatible quantized inference | CUDA, Metal, CPU | HF-backed; the base layer of mistral.rs **[reported]** |
| [burn](https://github.com/tracel-ai/burn) | Pure Rust, CubeCL backends | training-oriented | CPU/GPU/WASM | Better for training than deployment; consolidation analyses put inference on candle+mistral.rs, training on burn ([comparison](https://dasroot.net/posts/2026/04/rust-machine-learning-burn-vs-candle-framework-comparison/)) **[reported]** |
| [ONNX Runtime](https://onnxruntime.ai/) (+ [ort](https://github.com/pykeio/ort) crate) | C++ w/ C API; `ort` Rust crate; `minimal-build` strips RTTI/optimizers for size-constrained targets; ORT format for mobile | INT8/INT4 via ORT quantization | CUDA, DirectML, CoreML, NNAPI, XNNPACK EPs | The workhorse for **small encoder models** (embedders, classifiers, rerankers); this is what fastembed-style libraries wrap **[reported]** |
| [ExecuTorch](https://github.com/pytorch/executorch) | C++ runtime, tiny footprint, Cortex-M as first-class target | PyTorch quant flows | XNNPACK, Metal, Vulkan, Qualcomm/Arm/Apple NPU delegates | **1.0 GA at PyTorch Conf 2025**, v1.2 current; powers Meta's on-device AI (Instagram, Quest 3, Ray-Ban Meta) ([arXiv:2605.08195](https://arxiv.org/abs/2605.08195), [docs](https://docs.pytorch.org/executorch/stable/index.html)) **[reported]** |
| [MLX](https://github.com/ml-explore/mlx) | C++/Python/Swift, Apple-first | 4-bit/8-bit | Metal + unified memory; **CUDA backend added 2025** (lazily copies when no HW unified memory); M5 neural accelerators | Ollama now builds on MLX on Apple Silicon ([Ollama blog](https://ollama.com/blog/mlx), [MLX unified memory docs](https://ml-explore.github.io/mlx/build/html/usage/unified_memory.html)) **[reported]** |

Memory-footprint anchors **[reported]**: Q4_K_M ≈ 4× smaller than F16 with negligible quality loss for most uses (8B F16 ≈ 16 GB → ≈ 4.9 GB Q4_K_M); rule of thumb VRAM ≈ weights × 1.25 for KV-cache/overhead; llama.cpp `mmap` makes weights page-cache-backed — a 7B Q4 model "loads" in <2 s from NVMe because nothing is copied until touched ([llama.cpp discussion](https://github.com/ggml-org/llama.cpp/discussions/9784), [quantization eval arXiv:2601.14277](https://arxiv.org/html/2601.14277v1)). So a 1B model at Q4 ≈ 0.6–0.8 GB, a 3B ≈ 1.8–2.2 GB resident **[inference]** (linear scaling from the 8B anchor).

**[inference]** Consequence for "hundreds to thousands of always-resident models" (BRIEF §3.11): *resident* must mean **mmap-resident (page cache) + LRU-materialized**, not all-in-VRAM. Even 200 × 1B-Q4 models = ~140 GB of weights — feasible on NVMe page cache, impossible in RAM/VRAM. The honest architecture is: weights on disk, mmapped; a residency manager pins the hot set; and wherever many *behaviors* (not many *base models*) are needed, use **one shared base + thousands of LoRA adapters**, which S-LoRA showed can be served concurrently on a single GPU via unified paging of adapter weights + KV cache ([arXiv:2311.03285](https://arxiv.org/abs/2311.03285), [MLSys 2024](https://proceedings.mlsys.org/paper_files/paper/2024/file/906419cd502575b617cc489a1a696a67-Paper-Conference.pdf)). This reframes AION's "thousands of models" into something shippable.

---

## 4. Embeddings-on-every-string: the load-bearing feasibility numbers

### 4.1 Model tiers and measured costs

**Tier S — static embeddings (Model2Vec / potion).** **[verified]** (read [MinishLab/model2vec README](https://github.com/MinishLab/model2vec)):
- Distills any sentence transformer into **static per-token embeddings** (vocabulary forward-passed once; ~30 s on CPU, no data needed). Inference = tokenlookup + weighted mean pooling: no transformer, no attention, CPU-only.
- **Up to 500× faster than the source sentence transformer on CPU; up to 50× smaller. Smallest model ~8 MB, best ~30 MB on disk.**
- Models: potion-base-2M/4M/8M/32M, potion-retrieval-32M, potion-multilingual-128M (101 languages).
- Quality: potion-base-32M averages **51.66 MTEB vs 56.09 for all-MiniLM-L6-v2** — within ~8% ([Model2Vec announcement](https://dev.to/pringled/model2vec-making-sentence-transformers-500x-faster-on-cpu-and-15x-smaller-4k2b)) **[reported]**.
- Throughput arithmetic **[inference]**: MiniLM ≈ 50 sentences/s on one CPU core → Model2Vec ≈ **25,000 sentences/s/core ≈ 40 µs/sentence**.

**Tier M — small transformer embedders (MiniLM / bge-small / GTE-small).** **[reported]**:
- all-MiniLM-L6-v2 (22 M params, 384-dim): ≈ **14.7 ms per 1 K tokens embedding time, ~68 ms end-to-end** in one JVM/ONNX benchmark; ≈ 50 sentences/s single-thread ≈ **20 ms/sentence** ([benchmark](https://medium.com/@lopezstevie/minilm-l6-v2-on-the-jvm-a7d14c40d362), [model survey](https://aimultiple.com/open-source-embedding-models)). ONNX Runtime with INT8 typically buys 2–4× on CPU **[inference]**.
- bge-small-en-v1.5 (33 M, 384-dim) similar class, higher MTEB.

**Tier L — LLM-as-judge / NLI verifiers**: 0.5B–3B models, tens to hundreds of ms per check on-device. Reserved for `semantics()` predicates that embedding similarity cannot decide **[inference]**.

**Matryoshka truncation** ([arXiv:2205.13147](https://arxiv.org/abs/2205.13147)): MRL-trained embeddings keep semantic mass in leading dimensions; at 256 dims retention stays ≈ 89–90% across benchmarked models, and truncated MRL vectors can beat full non-MRL vectors ([SMEC survey](https://arxiv.org/pdf/2510.12474), [overview](https://medium.com/@zilliz_learn/matryoshka-representation-learning-explained-the-method-behind-openais-efficient-text-embeddings-a600dfe85ff8)) **[reported]**. Cache the full vector once; compare on a 64–256-dim prefix.

### 4.2 The budget math [inference]

Per-string storage (cache entry = embedding + hash key):

| Layout | Bytes/string | 1 M live strings |
|---|---|---|
| 384-dim f32 (MiniLM native) | 1,536 | 1.5 GB |
| 256-dim f16 (matryoshka) | 512 | 512 MB |
| 256-dim int8 | 256 | 256 MB |
| 64-dim int8 (coarse prefix) | 64 | 64 MB |

Per-comparison cost: cosine over 256 int8 dims ≈ one dot product ≈ **<100 ns** with SIMD. The *comparison* is never the problem; **embedding computation is**, hence:

| Operation | Tier S (static) | Tier M (MiniLM-class) |
|---|---|---|
| embed 1 short string | ~40 µs (1 core) | ~10–30 ms (CPU) / ~1–3 ms (GPU batch) |
| `a ~= b`, both cached | ~0.1 µs | ~0.1 µs |
| `a ~= b`, both cold | ~80 µs | ~20–60 ms |
| 10 k-iteration hot loop, all cold | ~0.8 s | 3–10 min |
| 10 k-iteration hot loop, cached | ~1 ms | ~1 ms |

### 4.3 Verdict: affordable — with a mandatory architecture

**[inference]** "Embeddings on every string" is feasible **iff** the language commits to all four of:
1. **Lazy**: no embedding at construction; computed on first semantic use (BRIEF §3.1 already says lazy/cached — the numbers confirm it is *mandatory*, not an optimization).
2. **Cached & interned**: content-hash → embedding table (the string interner and the embedding cache are the same structure); immutable strings make this sound.
3. **Tiered**: default `~=` runs Tier S (40 µs cold, 0.1 µs warm — usable in warm hot loops); an escalation form (`~=` with confidence demand, or `semantics()`) runs Tier M/L, ideally batched. A 30 MB potion model resident in every Sema process costs less RAM than a JVM hello-world.
4. **Batched by the scheduler**: cold-miss storms (e.g. embedding a parsed file) go through the model queue as one batch; Tier M on GPU at batch 64 amortizes to ~1–3 ms/string.

Semantic equality in a *tight* hot loop over cold strings is affordable only at Tier S; the compiler should hoist/prefetch embeddings out of loops the way compilers hoist loop invariants — the AST-visible `~=` operator makes this a legal, analyzable transform. This is a genuine language-level advantage over library calls: **the compiler can see and schedule semantic operations.**

---

## 5. Concurrency, supervision, and resource governance

### 5.1 The BEAM/OTP precedent (self-healing's substrate)

Erlang/OTP supervision trees are the 40-year evidence base for BRIEF §3.8: isolate error-prone work in leaf processes, **let them crash**, and let a supervisor apply a restart strategy or escalate ([OTP design principles](https://www.erlang.org/doc/system/design_principles.html), [actor-model survey](https://berb.github.io/diploma-thesis/original/054_actors.html), [antifragile-serverless paper](https://arxiv.org/pdf/2306.14738)) **[reported]**. Isolation as a *foundational* property — not bolted onto shared memory — is the repeatedly-cited design lesson ([analysis](https://variantsystems.io/blog/beam-otp-process-concurrency/)); one practitioner analysis reports supervision-tree recovery of ~0.1–0.5 s per failed process vs seconds-to-a-minute for exception-handling/circuit-breaker retrofits ([supervision patterns](https://medium.com/@kanishks772/the-supervision-tree-patterns-that-make-systems-bulletproof-356199f178bb)) **[reported]** (blog-grade numbers; direction is what matters).

**[inference]** Sema's self-healing is OTP supervision *plus a smarter supervisor*: where OTP restarts with the same code, a Sema supervisor holds the stack trace + semantics + AST + data (BRIEF §3.8/§3.9) and may restart with *repaired* code — a governed, logged act. The actor boundary is also the natural **policy confinement boundary** (BRIEF §3.5): capabilities attach to actors; a `simulate` actor under "no code execution" simply owns no exec capability. BEAM itself is rejected as the substrate (no native performance, no GPU story, GC per process tuned for message-passing not tensors), but its *architecture* is adopted.

### 5.2 Rust concurrency layer

[Tokio](https://tokio.rs/) is the production-standard Rust async runtime (work-stealing multi-threaded scheduler, no GIL-equivalent — BRIEF §4 "true parallelism" is native); `JoinSet`/scoped tasks give structured-concurrency shape; actor frameworks ([ractor](https://github.com/slawlor/ractor), [kameo](https://github.com/tqwewe/kameo)) implement OTP-style supervision on Tokio **[reported]**. **[inference]** Sema should own its actor/supervision semantics (they are language constructs) and implement them *on* Tokio rather than exposing Tokio; blocking model inference runs on dedicated compute pools, never on the async reactor.

### 5.3 GPU scheduling & VRAM management — vLLM techniques scaled down

- **PagedAttention** ([SOSP 2023, arXiv:2309.06180](https://arxiv.org/abs/2309.06180)) **[reported]**: KV cache in fixed-size non-contiguous blocks via a per-sequence block table — OS virtual memory applied to VRAM — eliminating the fragmentation that otherwise wastes 60–80% of reserved KV memory; with **continuous batching** (admit/retire requests per decode step, from [Orca, OSDI 2022](https://www.usenix.org/conference/osdi22/presentation/yu)) it yields 2–4× throughput at equal latency.
- These techniques are **already scaled down**: mistral.rs ships PagedAttention + continuous batching by default on CUDA *and* Metal **[verified]** (README). Sema does not need to reinvent them — it needs to *own the queue in front of them*.
- **S-LoRA unified paging** ([arXiv:2311.03285](https://arxiv.org/abs/2311.03285)) **[reported]**: one memory pool pages both KV blocks and heterogeneous LoRA adapter weights; adapters live in host RAM and are faulted to VRAM on demand — the direct blueprint for Sema's many-resident-behaviors requirement.
- **Residency manager [inference]**: three tiers — disk (GGUF, mmapped) → host RAM (page-cache hot set + pinned staging) → VRAM (weights of the active set + paged KV + paged adapters). Eviction is LRU weighted by policy priority and by `monitor`-observed call-rate; over-subscription queues requests (BRIEF §4) instead of OOM-crashing, which is exactly the PagedAttention preemption discipline generalized.

### 5.4 OS-level QoS

cgroups v2 provides `cpu.max`, `memory.high`/`memory.max`, and `io` controllers for hierarchical resource capping on Linux ([kernel docs](https://docs.kernel.org/admin-guide/cgroup-v2.html)) **[reported]**. **[inference]** Sema's runtime should place policy-confined actor groups into cgroup subtrees (server targets), giving `policy` real OS-enforced teeth for CPU/RAM — and making the later "runtime baked kernel-adjacent" Linux-derivative target (BRIEF §4) a configuration change, not a rewrite. GPU has no cgroup equivalent; VRAM governance must live in Sema's own scheduler (§5.3), which is why it must be first-party.

---

## 6. Recommended substrate stack

| Layer | Choice | Rejected alternatives (why) |
|---|---|---|
| Host language | **Rust** (compiler, runtime, scheduler, knowledge graph, governance) | Zig (pre-1.0, no PyO3/napi-rs-class interop, ecosystem gap; Roc precedent distinguished §1.1); C++ (safety liability in a runtime executing generated code); OCaml/Haskell (no story for the ML-systems ecosystem or embeddability) |
| IR | **MLIR** with a first-class `sema` dialect (semantic ops, policy regions, contract ops survive into IR) + Mojo-style parametric comptime IR | LLVM-direct (erases semantic structure the runtime needs); custom bytecode VM (forfeits GPU dialects + native perf; doubles interop work) |
| Codegen | **Tiered: Cranelift (dev/JIT/self-healing) + LLVM AOT (release)**, same mid-level IR | LLVM-only (order-of-magnitude slower repair/REPL loop); Cranelift-only (no mid-level opts, restricted types, fewer targets — fails "close to metal") |
| LLM/decoder execution | **llama.cpp/GGML via C API** as the default engine (broadest backends incl. Vulkan; GGUF ecosystem) with **mistral.rs/candle as the Rust-native engine** (PagedAttention, continuous batching, ISQ, vision) behind one `ModelEngine` trait — swappable per BRIEF §3.11 | vLLM (server-scale Python/CUDA, not embeddable on-device); ExecuTorch (excellent for NPU/micro targets — adopt later as the embedded-profile engine, not the default); MLX (Apple-only center of gravity; use as macOS-native engine option) |
| Encoder/embedder execution | **ONNX Runtime via `ort`** (minimal build) for Tier M embedders/classifiers/NLI; **Model2Vec-style static embeddings implemented natively in the runtime** (it is a lookup+mean — ~200 LoC, no framework needed) for Tier S | candle-only (fine, but ORT's INT8 CPU path and EP breadth for small encoders is the proven route) |
| Concurrency | **OTP-style actors + supervision as language semantics, implemented on Tokio**; dedicated compute pools for inference | BEAM/Erlang runtime (no native perf/GPU); raw threads (no supervision substrate for self-healing) |
| GPU/VRAM governance | **First-party residency manager + queue**: mmap-tiered weights, S-LoRA-style unified paging, continuous batching delegated to the engine; cgroups v2 for CPU/RAM policy enforcement | Per-model static allocation (fragmentation, OOM); relying on engine defaults (governance must be language-owned to be policy-enforceable) |
| Interop | **PyO3/maturin** (Python), **napi-rs** (Node/TS), **C ABI** exported from the runtime core | Custom FFI (why); gRPC/IPC-first (loses the "import like a C extension" requirement) |

---

## 7. Implications for Sema

1. **Rust + MLIR is the only combination that satisfies all of BRIEF §4–§6 simultaneously.** Safety for a self-modifying runtime, the Rust inference/interop ecosystem, and Mojo-proven comptime architecture. Accept the compile-time cost; give *users* the fast tier via Cranelift.
2. **Adopt Mojo's discipline: no AI in the compiler core.** LLM-assisted stages (`testable` synthesis, `native` translation, semantic checks) are *comptime effects* executed by the IR interpreter, content-hash-cached, reproducible — the compiler consumes their cached, verified outputs. This makes BRIEF §6's determinism posture an architectural property, not a policy.
3. **Design the `sema` MLIR dialect so semantics survive lowering.** `sema.embed`, `sema.sim_eq`, `sema.contract`, `sema.policy_region`, `sema.simulate` as ops means: the optimizer can hoist/batch embedding work, policy regions are verifiable IR structure (capability confinement checkable at compile time), and the knowledge graph (BRIEF §3.9) is generated *from* IR + debug info rather than reconstructed.
4. **Semantic equality must be tiered in the language, not the library.** Default `~=` = static-embedding fast path (~40 µs cold / ~0.1 µs cached — hot-loop-viable); escalation to transformer embedder or verifier model is explicit or scheduler-driven. Ship a ~30 MB potion-class model *inside the runtime* as the always-on Tier S; embed it natively (it is a lookup table, not a neural net at inference time).
5. **The string interner and the embedding cache are one structure.** Immutable strings, content-hash keys, matryoshka-truncated int8 vectors (64–256 dims): 1 M live semantic strings ≈ 64–256 MB. Budget it like a GC budgets the heap; expose it in the `htop`-class observability tool.
6. **Compiler-visible semantic ops enable a new optimization class**: hoisting embeddings out of loops, batching cold misses across a basic block, pre-embedding literals at compile time (string constants get their vectors in the binary — zero cold cost at runtime). No library-based system (SymbolicAI included) can do this; it is a core argument *for* the language.
7. **Reframe "thousands of resident models" as "one/few bases + thousands of adapters + mmap-tiered specialists."** S-LoRA-style unified paging + GGUF mmap makes the AION vision shippable on one box; all-in-VRAM does not survive the arithmetic (§3).
8. **Self-healing = supervision tree + repair-capable supervisor.** Actor isolation is simultaneously the fault boundary, the policy/capability boundary, and (via cgroups) the resource boundary. One mechanism, three BRIEF requirements (§3.5, §3.8, §4).
9. **Engine-agnosticism behind one trait from day one** (llama.cpp default, mistral.rs Rust-native, ExecuTorch embedded-profile, MLX macOS) — the inference layer churns every 18 months; the language must not.
10. **Risk register [inference]:** MLIR API instability (mitigate: vendored pin + thin wrapper crate); Cranelift's restricted types force the dev tier through a slightly lowered IR (acceptable); static-embedding quality (~8% below MiniLM) means `~=` thresholds must be calibrated per tier and surfaced in `monitor` distributions; Rust compile times will hurt toolchain contributors (crate partitioning, sccache).

---

## Sources

- Lattner & Zhu, *Building Modern Language Frontends with MLIR — Lessons from Mojo's Compile-Time Meta-Programming*, LLVM Dev Mtg Oct 2025 — https://llvm.org/devmtg/2025-10/slides/technical_talks/lattner_zhu.pdf **[verified]**
- Mojo vision (Modular) — https://docs.modular.com/mojo/vision/ ; Mojo (Wikipedia) — https://en.wikipedia.org/wiki/Mojo_(programming_language)
- Mojo MLIR HPC kernels — https://arxiv.org/abs/2509.21039
- MLIR — https://mlir.llvm.org/
- Cranelift vs LLVM (official) — https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/docs/compare-llvm.md **[verified]** ; Cranelift — https://cranelift.dev/ ; LWN on cg_clif — https://lwn.net/Articles/964735/
- Roc's Rust→Zig rewrite — https://lobste.rs/s/0jknbl/roc_rewrites_compiler_zig ; https://news.ycombinator.com/item?id=42935516
- Zig comparison (official) — https://ziglang.org/learn/why_zig_rust_d_cpp/ ; Zig (Wikipedia) — https://en.wikipedia.org/wiki/Zig_(programming_language)
- llama.cpp — https://github.com/ggml-org/llama.cpp ; build/backends — https://github.com/ggml-org/llama.cpp/blob/master/docs/build.md ; memory discussion — https://github.com/ggml-org/llama.cpp/discussions/9784
- GGUF quantization evaluation — https://arxiv.org/html/2601.14277v1
- mistral.rs — https://github.com/EricLBuehler/mistral.rs **[verified]**
- candle — https://github.com/huggingface/candle ; burn — https://github.com/tracel-ai/burn ; burn-vs-candle — https://dasroot.net/posts/2026/04/rust-machine-learning-burn-vs-candle-framework-comparison/
- ONNX Runtime — https://onnxruntime.ai/ ; ORT format/mobile — https://onnxruntime.ai/docs/performance/model-optimizations/ort-format-models.html ; ort crate — https://github.com/pykeio/ort
- ExecuTorch — https://github.com/pytorch/executorch ; paper — https://arxiv.org/abs/2605.08195 ; docs — https://docs.pytorch.org/executorch/stable/index.html
- MLX — https://github.com/ml-explore/mlx ; unified memory — https://ml-explore.github.io/mlx/build/html/usage/unified_memory.html ; Ollama-on-MLX — https://ollama.com/blog/mlx ; M5 accelerators — https://machinelearning.apple.com/research/exploring-llms-mlx-m5
- Model2Vec — https://github.com/MinishLab/model2vec **[verified]** ; announcement — https://dev.to/pringled/model2vec-making-sentence-transformers-500x-faster-on-cpu-and-15x-smaller-4k2b ; potion-base-32M — https://huggingface.co/minishlab/potion-base-32M
- MiniLM CPU latency — https://medium.com/@lopezstevie/minilm-l6-v2-on-the-jvm-a7d14c40d362 ; embedding-model survey — https://aimultiple.com/open-source-embedding-models
- Matryoshka Representation Learning — https://arxiv.org/abs/2205.13147 ; SMEC — https://arxiv.org/pdf/2510.12474 ; explainer — https://medium.com/@zilliz_learn/matryoshka-representation-learning-explained-the-method-behind-openais-efficient-text-embeddings-a600dfe85ff8
- vLLM PagedAttention — https://arxiv.org/abs/2309.06180 ; Orca continuous batching — https://www.usenix.org/conference/osdi22/presentation/yu ; overview — https://insujang.github.io/2024-01-07/llm-inference-continuous-batching-and-pagedattention/
- S-LoRA — https://arxiv.org/abs/2311.03285 ; MLSys'24 — https://proceedings.mlsys.org/paper_files/paper/2024/file/906419cd502575b617cc489a1a696a67-Paper-Conference.pdf ; repo — https://github.com/S-LoRA/S-LoRA
- OTP design principles — https://www.erlang.org/doc/system/design_principles.html ; actor concurrency survey — https://berb.github.io/diploma-thesis/original/054_actors.html ; antifragile actors — https://arxiv.org/pdf/2306.14738 ; BEAM/OTP analysis — https://variantsystems.io/blog/beam-otp-process-concurrency/ ; supervision patterns — https://medium.com/@kanishks772/the-supervision-tree-patterns-that-make-systems-bulletproof-356199f178bb
- Tokio — https://tokio.rs/ ; ractor — https://github.com/slawlor/ractor ; kameo — https://github.com/tqwewe/kameo
- PyO3 — https://github.com/pyo3/pyo3 ; maturin — https://github.com/PyO3/maturin ; napi-rs — https://napi.rs/
- cgroups v2 — https://docs.kernel.org/admin-guide/cgroup-v2.html
