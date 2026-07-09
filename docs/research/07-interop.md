# 07 — Two-Way Python & TypeScript Interop: The Adoption-Critical Bridge

> Research input for the Sema design phase. Requirements source: [../BRIEF.md](../BRIEF.md) §5 (interop), §3.7 (`native`), §9 (on-device north star).
> Date: 2026-07-07. Evidence tagging: **[verified]** = source read directly (WebFetch/quoted search result); **[inference]** = reasoned synthesis or training-knowledge with a supporting link.

The brief's §5 makes interop existential: "Users must feel potentiated, not crippled." History agrees — languages with brilliant semantics but a bolted-on bridge (Julia) stall; unremarkable-but-embedded tools (uv, Rust NIFs) conquer ecosystems from inside. This document surveys the 2024–2026 state of the art on both bridges plus data interchange, extracts lessons from six case studies, and ends with a concrete recommended architecture for the five required paths: (a) `import sema` from Python, (b) `import sema` from Node/Bun, (c) Python libs from Sema, (d) JS/TS from Sema, (e) C ABI substrate + the `native` decision tree.

---

## 1. The Python bridge

### 1.1 CPython concurrency reality check, mid-2026

This matters because Sema's runtime is parallel-by-default (brief §4 "no GIL-equivalent") and must not be strangled at the Python boundary.

- **[verified]** Free-threaded CPython is **no longer experimental**: [PEP 779](https://peps.python.org/pep-0779/) was accepted and Python 3.14 (Oct 2025) promoted the free-threaded build to *officially supported* — but it is **still an opt-in separate binary** (`python3.14t`), not the default ([free-threading HOWTO](https://docs.python.org/3/howto/free-threading-python.html)). Single-threaded overhead of the free-threaded build is now ~5–10% ([py-free-threading.github.io](https://py-free-threading.github.io/)).
- **[verified]** The long tail is C extensions: mainstream scientific stack work is led by Quansight Labs and Meta, but "niche C extensions — custom Cython modules or anything with hand-written CPython API calls" remain the compatibility risk ([2026 status overview](https://www.nandann.com/blog/python-free-threading-2026)).
- **[verified]** **Sub-interpreters** shipped in the stdlib as `concurrent.interpreters` in 3.14 ([PEP 734](https://peps.python.org/pep-0734/), [docs](https://docs.python.org/3/library/concurrent.interpreters.html)). Interpreters are *best-effort* isolated — they share a process, never share objects (except immortal immutables), and the docs explicitly warn: extension modules can violate isolation, so **do not use sub-interpreters as a security boundary**. That kills the tempting idea of using one sub-interpreter per Sema `policy` domain for *confinement*; they remain useful for *parallelism* and module-state isolation only.
- **[inference]** Consequence for Sema: assume a **mixed world for 3–5 years** — most users on GIL builds, a growing minority on `t` builds. The bridge must be correct and fast on both, and must treat "the GIL" as a *schedulable resource* inside Sema's own resource manager (brief §4) rather than a global poison.

### 1.2 PyO3 + maturin: the proven "Rust→Python native extension" path

- **[verified]** [PyO3](https://github.com/PyO3/pyo3) (Rust bindings for CPython) powers the most successful native-extension wave in Python history. Its README lists as users: **Polars, pydantic-core, tokenizers (Hugging Face), cryptography, orjson, tiktoken, connector-x, Delta Lake and DataFusion bindings**. Requirements: Rust ≥1.83; CPython ≥3.9, **PyPy 7.3+ and GraalPy 25+ also supported**.
- **[verified]** PyO3 supports free-threaded Python since v0.23: modules opt in with `#[pymodule(gil_used = false)]` ("only do this if you know that your extension is thread-safe"); `Python::with_gil` became `Python::attach`; mutable `#[pyclass]` state uses RefCell-style runtime borrow checking that raises instead of deadlocking; `MutexExt::lock_py_attached` exists because holding a lock while attached can deadlock against global sync events (GC, `os.fork`) ([PyO3 free-threading guide](https://pyo3.rs/v0.27.2/free-threading)).
- **[verified]** [maturin](https://github.com/PyO3/maturin) is PyO3's build/publish tool; the modern packaging flow is "maturin builds the wheel, uv manages the project" — by 2026 this is the golden path for Rust-backed Python packages ([PyO3 building & distribution](https://pyo3.rs/main/building-and-distribution)).
- **[inference]** Adoption lesson: none of Polars/pydantic-core/tokenizers asked users to leave Python. They *are* pip packages. Sema-from-Python must be `pip install sema` / `uv add sema` — a wheel, not a runtime install.

### 1.3 Stable ABI: abi3 today, abi3t tomorrow

- **[verified]** Classic **abi3** (limited API) lets one wheel serve all CPython ≥ target version — but **free-threaded builds cannot load abi3 wheels** ([PyO3 free-threading guide](https://pyo3.rs/v0.27.2/free-threading)).
- **[verified]** [PEP 803](https://peps.python.org/pep-0803/) ("abi3t") was approved by the Steering Council in 2026: a stable ABI **usable on both GIL-enabled and free-threaded builds, from CPython 3.15 onward**. PyO3 ships `abi3t` / `abi3t-py315` features already ([PyO3 releases](https://github.com/pyo3/pyo3/releases)).
- **[verified]** PyO3's recommended wheel matrix per OS/arch: one **abi3** wheel (minimum supported version, GIL builds), one **3.14t version-specific** wheel, and one **abi3t** wheel for 3.15+ both builds ([PyO3 multiple-versions guide](https://pyo3.rs/main/building-and-distribution/multiple-python-versions)). Note also the papercut that PyO3 < 0.26 packages fail to build on new Pythons without `PYO3_USE_ABI3_FORWARD_COMPATIBILITY` ([PyO3 #5505](https://github.com/PyO3/pyo3/issues/5505)) — stable-ABI discipline saves downstreams from exactly this.
- **[inference]** For Sema this is a 3-wheel CI matrix now converging to *one abi3t wheel per platform* by ~2027–2028. Design the Python-facing surface against the limited API from day one; never reach into CPython internals from the Sema bridge.

### 1.4 Calling Python FROM Sema: embedding CPython — costs and hazards

Sema needs the inverse direction: NumPy/PyTorch/pandas callable "as if native" (brief §5). The only realistic route is **embedding libpython** — every attempt to *reimplement* Python (GraalPy §4.4, HPy §1.5) has hit the C-extension wall.

- **[verified]** PyO3 supports embedding: a Rust binary links/loads libpython and uses `Python::attach` to run Python code ([PyO3 README](https://github.com/PyO3/pyo3)). The `auto-initialize` feature makes `Python::attach` initialize the interpreter on demand ([PR #1347](https://github.com/PyO3/pyo3/pull/1347)).
- **[verified]** Documented hazards ([pyo3::marker::Python docs](https://docs.rs/pyo3/latest/pyo3/marker/struct.Python.html), [PyO3 FAQ](https://pyo3.rs/main/faq)):
  - Auto-initialization **disables Python signal handling** (no `KeyboardInterrupt`); calling `Python::check_signals()` runs *arbitrary user-defined Python signal handlers* — an embedder must decide who owns SIGINT.
  - **Static embedding is not first-class**: "Static linking has a lot of complications. For these reasons PyO3 does not yet have first-class support for this embedding mode" ([building & distribution](https://pyo3.rs/main/building-and-distribution)). Embedding means a runtime dependency on a *shared* libpython found on the user's machine.
  - One CPython runtime per process; `os.fork` and GC are process-global synchronization events.
- **[inference]** Additional embedder hazards from the field: libpython discovery/version skew (solved by asking `uv` — see §1.6 — to provision a known interpreter), thread-state discipline (every Sema worker thread that touches Python must attach/detach), and the GIL turning Sema's parallel circuit branches into a convoy on GIL builds. Mitigation: route *all* Python calls through a dedicated executor pool in Sema's scheduler, so at most N OS threads ever contend for the GIL and Python-bound work is visible in Sema's observability tool (brief §4) as a queue like any model workload.
- **[verified]** Sub-interpreters don't rescue parallel Python-calling either: "for concurrency, interpreters themselves don't provide much more than isolation, which on its own isn't useful" ([PEP 734](https://peps.python.org/pep-0734/)) — and many C extensions (NumPy historically) don't support multiple interpreters. **[inference]** Free-threaded 3.14t+ is the real unlock: Sema should detect it and lift the executor-pool serialization automatically.

### 1.5 The HPy cautionary tale

- **[verified]** [HPy](https://github.com/hpyproject/hpy) — the "better, universal C API" that would have made one binary run on CPython/PyPy/GraalPy — produced strong technical results (NumPy port near test-suite-passing, near-CPython performance on GraalPy) and then **stalled for lack of corporate/community backing** ([hpyproject.org](https://hpyproject.org/), [python.org C-API WG discussion](https://discuss.python.org/t/c-api-working-group-and-plan-to-get-a-python-c-api-compatible-with-alternative-python-implementations/89477/19)).
- **[inference]** Lesson: do not bet Sema's bridge on a *proposed* ABI, however elegant. Bet on the ABIs with shipped wheels behind them (abi3, abi3t, Node-API) and treat anything else as watch-list.

### 1.6 uv as the distribution channel — the Rust-conquers-Python precedent

- **[verified]** [uv](https://github.com/astral-sh/uv) (Astral, Rust) is 10–100× faster than pip and by 2026 serves **>10% of all PyPI requests**; tens of millions of downloads/month across open source and enterprise ([astral.sh](https://astral.sh/blog/uv), [GitHub](https://github.com/astral-sh/uv)). It absorbed its predecessor Rye and has consolidated the toolchain (venv/pip/pipx/pyenv/poetry replacement) — and it can **provision Python interpreters themselves** ([docs](https://docs.astral.sh/uv/)).
- **[inference]** Two takeaways. (1) *Distribution*: Sema's toolchain should ship exactly like uv — a static Rust binary, installable via `curl | sh`, `pip install`, `npm i -g`, brew — so it parasitizes every ecosystem's package manager. (2) *Interpreter provisioning*: when Sema embeds CPython (§1.4), it should shell out to (or link the logic of) uv to fetch a pinned, known-good interpreter + resolve the user's Python deps into an isolated environment, rather than reinventing Python env management. Julia's CondaPkg (§4.2) validated this pattern; uv is its industrial-strength version.

---

## 2. The TypeScript/JS bridge

### 2.1 napi-rs: the Node-API workhorse

- **[verified]** [napi-rs](https://github.com/napi-rs/napi-rs) builds compiled Node.js addons in Rust against **Node-API** — Node's stable, versioned C ABI, so one binary works across Node major versions. v3 (2025) added: compile-to-**WebAssembly** with "almost no code changes" (`wasm32-wasip1-threads` even supports `std::thread`/tokio in the browser), used as *fallback packages for platforms lacking prebuilt binaries* and for StackBlitz-style playgrounds; overhauled cross-compilation (no more giant Docker images); safer lifetime-checked APIs ([Announcing NAPI-RS v3](https://napi.rs/blog/announce-v3)).
- **[verified]** **TypeScript definitions are generated from the Rust types at compile time** (napi-derive `type-def` feature; the CLI assembles `.d.ts`), including correct types for `ThreadsafeFunction` and the new `Function` API ([napi.rs](https://napi.rs/), [types-overwrite docs](https://napi.rs/docs/concepts/types-overwrite)). This is the exact mechanism Sema needs for "TS types generated from Sema types."
- **[verified]** **Bun implements Node-API** and runs Node's own js-native-api/node-api test suites in CI, so Node-API addons work in Bun without recompilation ([oven-sh/bun #158](https://github.com/oven-sh/bun/issues/158)). **[inference]** Deno ≥1.25/2.x also loads Node-API addons via npm compatibility ([Deno docs](https://docs.deno.com/runtime/fundamentals/node/)), making Node-API the *single* binary interface covering all three server-side JS runtimes.
- **[verified]** [Bun FFI](https://bun.com/docs/runtime/ffi) (`bun:ffi`, dlopen + C ABI) is 2–6× faster than Node-API in microbenchmarks but Bun's own docs call it "experimental… known bugs and limitations — the most stable way to interact with native code from Bun is to write a Node-API module". **[inference]** Sema can *optionally* ship a `bun:ffi` fast path over its C ABI later; the default should be Node-API.
- **[inference]** Distribution pattern (proven by esbuild/swc/Rolldown/Prisma): per-platform npm packages (`@sema/core-darwin-arm64`, …) selected via `optionalDependencies`, plus the napi-rs WASM package as universal fallback. napi-rs v3's CLI automates this matrix.

### 2.2 WASM + the Component Model: the universal, *governable* target

- **[verified]** The WASM **Component Model** with **WASI 0.3** was ratified in 2026 with **native async** (futures/streams in the ABI): Wasmtime ships it (46+ enables it by default), and `jco` transpiles any component to an ES module runnable in Node/browsers today, with generated TypeScript typings (`jco types`) ([Bytecode Alliance: WASI 0.3 launched](https://bytecodealliance.org/articles/WASI-0.3), [Road to Component Model 1.0](https://bytecodealliance.org/articles/the-road-to-component-model-1-0), [component-model book](https://component-model.bytecodealliance.org/running-components/wasmtime.html)).
- **[verified]** [wit-bindgen](https://github.com/bytecodealliance/wit-bindgen) generates guest bindings from WIT interface definitions for Rust/C/Go and more; async exports surface as promises in JS and `async fn` in Rust ([jsmanifest 2026 overview](https://jsmanifest.com/wasm-component-model-wasi-javascript-developers)).
- **[verified]** JS/TS itself can be *compiled into* a component: [ComponentizeJS](https://github.com/bytecodealliance/ComponentizeJS) embeds the **StarlingMonkey** engine (SpiderMonkey-on-WASM), pre-initialized with Wizer so only precompiled bytecode runs at startup; TS is supported via `tsc`-first transpilation.
- **[inference]** Strategic reading for Sema: the Component Model is the only interop substrate whose *type system* (WIT) and *capability model* (WASI imports are explicit, deniable) align with Sema's `policy` construct — a component literally cannot reach the filesystem unless the host wires it. It is slower to mature and slower at runtime than native Node-API (JS engine inside a WASM inside a host), so it should be Sema's **sandboxed/portable tier**, not the primary Node bridge.

### 2.3 Calling JS/TS FROM Sema: engine embedding options

- **[verified]** [deno_core](https://docs.rs/deno_core/latest/deno_core/) is the purpose-built Rust crate for embedding V8: `JsRuntime` wraps isolate+context; capabilities are exposed only through registered Rust "ops" in extensions; V8 snapshots give fast startup ([deno_core ARCHITECTURE.md](https://github.com/denoland/deno_core/blob/main/ARCHITECTURE.md), [Roll your own JS runtime](https://deno.com/blog/roll-your-own-javascript-runtime-pt2)). Cost: V8 adds tens of MB and a heavyweight build; but ops-only capability exposure matches Sema's policy model.
- **[inference]** Lighter alternatives: [rquickjs](https://github.com/DelSkayn/rquickjs) (QuickJS bindings — small, embeddable, slower, no JIT) and [Boa](https://github.com/boa-dev/boa) (pure-Rust engine, still incomplete vs test262). A fourth option avoids embedding entirely: run user JS **as a WASM component** via ComponentizeJS under Wasmtime (§2.2) — strongest confinement, highest overhead. TypeScript is *not* an engine feature anywhere; Sema must bundle a TS→JS transpile step (swc/oxc as library) whichever engine is chosen.

---

## 3. Data interchange: Arrow, buffer protocols, serde

- **[verified]** The **Arrow C Data Interface** (three C structs: `ArrowSchema`/`ArrowArray`/`ArrowArrayStream`) is the lingua franca for zero-copy columnar data across runtimes; in Python it's standardized as the **PyCapsule Interface** (`__arrow_c_schema__/__arrow_c_array__/__arrow_c_stream__` dunders), adopted so libraries interchange without importing each other ([Arrow PyCapsule spec](https://arrow.apache.org/docs/format/CDataInterface/PyCapsuleInterface.html)).
- **[verified]** [nanoarrow](https://github.com/apache/arrow-nanoarrow) makes producing/consuming these structs a two-file, zero-dependency C library — pyarrow's ~100 MB is *not* required. On the Rust side, [pyo3-arrow](https://crates.io/crates/pyo3-arrow)/[arro3](https://github.com/kylebarron/arro3) already give PyO3 functions automatic zero-copy Arrow arguments (<1 MB Python package).
- **[verified]** Arrow's JS implementation plus the C data interface cover the Node/browser side; jco/WASI-P3 components exchange typed data with "zero serialization overhead" claims in the P3 async model ([wasmCloud WASI P3](https://wasmcloud.com/blog/wasi-p3-on-wasmcloud/)).
- **[inference]** For **tensors** (Sema's embeddings, brief §3.1), the cross-framework standard is [DLPack](https://github.com/dmlc/dlpack) (NumPy/PyTorch/JAX/CuPy zero-copy, including device memory) — Sema's native embedding values should export `__dlpack__` on the Python side so `torch.from_dlpack(sema_val)` is free, and Arrow for tabular/record data.
- **[inference]** [serde](https://serde.rs/) remains the right tool for *config/small structured messages* (serde_json, MessagePack via ormsgpack-style bridges), but it is a **copy** boundary; Sema's semantics should be: small graph-shaped values cross by serialization, large flat values cross by Arrow/DLPack handle, never implicitly copied. The runtime knowledge graph (brief §3.9) should record which regime each crossing used — that's what makes cross-language provenance debuggable.

---

## 4. Case studies: what adoption evidence actually says

### 4.1 Mojo — the superset trap and single-vendor gravity

- **[verified]** Mojo launched (2023) marketed as a Python superset; the current FAQ **no longer describes it as a superset**, instead "combines the usability of Python with the systems programming features it's missing," with compatibility explicitly deprioritized as an end goal ([Mojo FAQ](https://docs.modular.com/mojo/faq/)). The 1.0 roadmap targets GPU/CPU kernels first, open-sourcing the compiler committed for **Fall 2026** — still closed at the time of writing ([The path to Mojo 1.0](https://www.modular.com/blog/the-path-to-mojo-1-0)).
- **[verified]** Adoption is thin: "job listings asking for Mojo are basically nonexistent"; the realistic story became "swap out the bottleneck modules one at a time," i.e. exactly the PyO3 pattern but with vendor lock-in to MAX; community commentary flags that "AI infrastructure languages controlled by a single company tend to stall" ([HN thread](https://news.ycombinator.com/item?id=45138008), [Mojo 1.0 beta coverage](https://trend.hulryung.com/en/posts/2026-05-09-1000-mojo-10-beta-release-modular-ai-programming-language-python-performance/)).
- **[inference]** Lessons for Sema: (1) "superset of Python" is a promise you will break — Sema rightly never makes it; interop-by-bridge beats interop-by-imitation. (2) Closed compiler + commercial platform coupling froze evangelism for three years; Sema's compiler and bridges must be open from the first public release. (3) Mojo's *actually shipped* interop (call Mojo from Python via generated bindings) validates the extension-module direction as the adoption wedge.

### 4.2 Julia — great bridges, still niche

- **[verified]** [PythonCall.jl/juliacall](https://github.com/JuliaPy/PythonCall.jl) is a mature, symmetric, bidirectional bridge: non-copying array exchange, no eager conversion (results stay Python objects), and per-project isolated Python dependencies via CondaPkg. The **GIL still throttles Julia-from-Python**, with GIL-release work only "in future versions" ([arXiv:2404.18170](https://arxiv.org/html/2404.18170v1)).
- **[verified]** Practitioners report the environment/linking setup — two runtimes, two package managers, version linking — "took quite a bit of time and experimentation" ([Baumgartner](https://www.peterbaumgartner.com/blog/incorporating-julia-into-python-programs/)); 14 separate repos exist just to connect Julia and Python ([arXiv:2404.18170](https://arxiv.org/html/2404.18170v1)).
- **[inference]** Julia's failure mode was not bridge quality — it was **deployment shape**: a garbage-collected JIT runtime with multi-second warmup that cannot be compiled into a small library others embed. Users had to *enter* Julia's world to benefit. Lessons: Sema must be embeddable as a dumb shared library (§5), with zero interpreter warmup on the importing side, and there must be exactly **one blessed bridge per ecosystem**, shipped by the core team, not 14 community attempts.

### 4.3 Elixir NIFs / Rustler — safety discipline + solved distribution

- **[verified]** [Rustler](https://docs.rs/rustler) writes BEAM NIFs in safe Rust "so there should be no ways to crash the BEAM": panics are caught and surfaced as Erlang exceptions; long-running native calls must be flagged `DirtyCpu`/`DirtyIo` to run on separate scheduler pools because normal NIFs must return in <1 ms or they starve the VM's preemptive scheduler ([rustler nif attr](https://docs.rs/rustler/latest/rustler/attr.nif.html)).
- **[verified]** [rustler_precompiled](https://github.com/philss/rustler_precompiled) lets packages ship **CI-built, SHA256-checksummed** native artifacts so end users never need a Rust toolchain — this is how [Explorer](https://github.com/elixir-explorer/explorer) delivers Polars to Elixir users ([precompilation guide](https://hexdocs.pm/rustler_precompiled/precompilation_guide.html)).
- **[inference]** Lessons: (1) a host VM with latency guarantees forces an explicit *scheduling contract* on foreign calls — Sema's runtime should impose the same on Python/JS calls (declare blocking class; runtime routes to the right pool), which also feeds the observability requirement. (2) Checksummed precompiled artifacts with transparent CI provenance is the distribution+supply-chain pattern Sema's governed package manager (brief §3.5) should make *native*, not optional.

### 4.4 GraalVM polyglot — the reimplementation wall

- **[verified]** GraalVM/Truffle delivers genuinely seamless cross-language value passing, and [GraalPy](https://github.com/oracle/graalpython) is a Python 3.12-compliant runtime embeddable in Java — but its Achilles heel is **CPython C-extension parity**: heavy native scientific stacks need ABI-level compatibility that "isn't identical — validation is needed early," and the cost of native-crossing is an active optimization area ([GraalVM polyglot docs](https://www.graalvm.org/latest/reference-manual/polyglot-programming/), [GraalPy docs](https://graalpy.org/python-developers/docs/), [when polyglot pays off](https://medium.com/@Modexa/graalvm-for-python-bridges-when-polyglot-pays-off-508b83eb9788)).
- **[inference]** Oracle has spent a decade and world-class compiler talent on this; the ecosystem still treats GraalPy as "relatively new technology… early adoption comes with risks." Lesson: **never reimplement Python — embed CPython**. The value of Python is `import torch`, and only CPython runs `torch` flawlessly. Same logic says Sema should embed real engines (CPython, V8/QuickJS) rather than building "Python-flavored" or "JS-flavored" evaluation.

### 4.5 Gleam — dual-target as a first-class feature works

- **[verified]** [Gleam](https://gleam.run/) compiles one statically-typed codebase to both Erlang/BEAM and JavaScript; multi-target projects landed in v0.34 ([announcement](https://gleam.run/news/v0.34-multi-target-projects/)); externals let each target bind native functions per platform ([externals guide](https://gleam.run/documentation/externals/)). In the 2025 Stack Overflow survey it was the **2nd most-admired language (70%)**, behind only Rust, months after 1.0; in production the JS target is the *more* used one ([byteiota](https://byteiota.com/gleam-hits-70-admiration-in-stack-overflow-survey-2025/), [Gleam dev survey](https://gleam.run/news/developer-survey-2024-results/)).
- **[inference]** Lesson: shipping to two ecosystems from one source is a real adoption lever *when it's in the compiler from day one* (single stdlib with per-target externals), not a bolt-on. Sema's analog: the Python-extension artifact and the Node-addon artifact must be first-class compiler outputs (`sema build --target py-wheel|npm|wasm-component`), sharing one C-ABI core.

### 4.6 Rye/uv — conquer the toolchain, then the language follows

- **[verified]** Rust tools took over Python's developer workflow without asking anyone to write Rust: Ruff and uv reached tens of millions of monthly downloads; uv >10% of PyPI traffic ([astral.sh/uv](https://astral.sh/blog/uv), [Jane Street talk](https://www.janestreet.com/tech-talks/uv-an-extremely-fast-python-package-manager/)).
- **[inference]** The wedge sequence Sema should copy: (1) ship an irresistibly fast *tool* into the existing ecosystem (for Sema: the semantic/verification runtime as a Python/npm library), (2) earn daily-driver trust, (3) only then ask users to write `.sema` files. Interop is not a feature of the language; it *is* the go-to-market.

---

## 5. Recommended architecture

### 5.0 Layering: one C-ABI core, thin per-ecosystem shells

```
                    ┌────────────────────────────────────────────┐
                    │            sema-core (Rust)                │
                    │  runtime · scheduler · models · policy ·   │
                    │  knowledge graph · embedding kernels       │
                    └──────┬──────────────┬──────────────┬───────┘
                    libsema C ABI   (cbindgen-generated, versioned, stable)
                       │                  │                  │
        ┌──────────────┴───┐   ┌──────────┴────────┐  ┌──────┴───────────┐
        │ sema-py (PyO3)   │   │ sema-js (napi-rs) │  │ sema.wasm        │
        │ abi3 / abi3t     │   │ Node-API addon    │  │ (WASM component, │
        │ wheels via       │   │ + .d.ts, npm      │  │  WIT interface)  │
        │ maturin + uv     │   │ per-platform pkgs │  │  browser/edge    │
        └──────────────────┘   └───────────────────┘  └──────────────────┘
```

**[inference]** The core exposes a *narrow, versioned C ABI* (`sema_value_t` handles, Arrow/DLPack export functions, callback registration). PyO3 and napi-rs shells are thin: they translate calling conventions and generate ecosystem-native types; they contain no logic. This is the Polars architecture (one Rust core, Python + Node.js frontends — [PyO3 README](https://github.com/PyO3/pyo3)) and it is what keeps N ecosystems from becoming N implementations.

### 5.a `import sema` from Python

- **[inference]** Ship `pip install sema` as a **maturin-built wheel**; matrix per §1.3: abi3 (3.10+ GIL builds) + 3.14t + abi3t, converging on abi3t-only. Declare `gil_used = false` from the start — Sema's core is GIL-independent by construction, and free-threaded users are exactly Sema's target audience.
- **[inference]** Sema's runtime threads live *outside* Python: importing sema starts the Sema scheduler in-process; Python calls into it are non-blocking submissions returning awaitables (both sync-blocking and `asyncio`-compatible facades). Semantic values expose `__dlpack__` (embeddings) and `__arrow_c_array__` (records/streams) so NumPy/PyTorch/pandas interchange is zero-copy (§3).
- **[inference]** Python→Sema callbacks (e.g. a Python function used inside a Sema circuit) are wrapped as foreign ops with a declared blocking class; the scheduler routes them to the GIL-executor pool (§1.4) and the observability tool shows them as a distinct queue.

### 5.b `import sema` from Node / Bun / Deno

- **[inference]** One **napi-rs addon**, published as per-platform npm packages + napi-rs v3 WASM fallback (§2.1) — this covers Node, Bun (Node-API verified in CI — [bun #158](https://github.com/oven-sh/bun/issues/158)), Deno, and even StackBlitz-class browsers in one publish pipeline. TypeScript definitions are **generated from Sema's type declarations** through the napi-rs type-def mechanism; Sema contracts (brief §3.10) map to branded TS types so `simulate` outputs arrive typed in the editor.
- **[inference]** Async mapping is natural: every Sema call returns a Promise backed by a `ThreadsafeFunction` completion; Sema's parallel branches never block the JS event loop. Arrow JS handles bulk data. A `bun:ffi` fast path over libsema's C ABI is a later optimization, gated on Bun stabilizing it (§2.1).

### 5.c Calling Python libraries from Sema

- **[inference]** **Embed CPython dynamically** (dlopen libpython; PyO3 embedding API), never statically (§1.4), never reimplement (§4.4). Interpreter provisioning delegated to uv: `sema.toml` declares Python deps; the toolchain materializes a pinned interpreter + venv (uv's interpreter management, §1.6), eliminating the Julia-style linking hell (§4.2).
- **[inference]** Concurrency contract: on GIL builds, all Python calls flow through a bounded attach-pool (GIL = one more semaphore in the resource manager, visible in `sema top`); on free-threaded builds the pool widens automatically. Sub-interpreters are used only for module-state isolation of mutually incompatible libs, **never** as a policy boundary (PEP 734's own warning, §1.1). Signal ownership: Sema owns SIGINT and forwards cooperatively; Python signal handlers are disabled by default (documented, overridable).
- **[inference]** Policy integration: a Python call is a *foreign effect* — the `policy` engine sees "python:numpy.fft" as a capability, and a "no subprocess" policy denies `subprocess` at the Sema boundary. Honest limitation to document: once inside CPython, confinement is process-level only (same-process memory is shared, per PEP 734); for hard confinement, run Python in a separate governed worker process connected by Arrow IPC — Sema should offer both `python.inline` and `python.isolated` modes.

### 5.d Calling JS/TS from Sema

- **[inference]** Two tiers, chosen by policy:
  1. **Governed default — WASM component**: user TS is transpiled (oxc/swc) and componentized via ComponentizeJS/StarlingMonkey (§2.2), run under Wasmtime with WASI 0.3 async. Capabilities = WIT imports = direct 1:1 hooks for Sema `policy`; a prompt-injected `simulate` that emits JS literally cannot open a socket the policy didn't grant. This is the only JS path allowed for *generated* code.
  2. **Performance/compat tier — embedded engine**: `deno_core` (V8, ops-gated capabilities, snapshot startup — §2.3) as an optional heavyweight feature for trusted code needing npm-ecosystem semantics or JIT speed; rquickjs as the small-footprint variant for embedded targets (brief's robotics forcing function). Full Node-ecosystem needs (native npm addons, node:fs) go out-of-process to a real Node/Bun host over Arrow IPC + JSON-RPC — don't chase Node emulation in-process.

### 5.e C ABI substrate + the `native` keyword decision tree

- **[inference]** libsema's C ABI is both the *export* surface (what PyO3/napi-rs shells consume) and the *import* substrate (brief §5: "reuse existing C/C++ implementations via bindings rather than re-translating"). Decision tree for `native import X`:

```
native import X
│
├─ X is C/C++/Rust with a stable C ABI (BLAS, SQLite, llama.cpp, tokenizers…)
│   → BIND. Generate Sema externs from headers (bindgen-class tooling);
│     wrap in policy-scoped capability; ship precompiled + checksummed
│     (rustler_precompiled pattern, §4.3). NEVER translate mature C.
│
├─ X is Python source
│   ├─ leans on CPython ecosystem (imports numpy/torch/requests…)
│   │   → BIND via embedded CPython (§5.c). Translation would sever the
│   │     ecosystem — the exact thing brief §5 forbids.
│   └─ self-contained algorithmic code with tests
│       → TRANSLATE: LLM-assisted, toolchain-deterministic (brief §3.7):
│         translation cached + content-addressed in the lockfile, verified by
│         (1) `testable` synthesized tests, (2) differential execution vs. the
│         original under embedded CPython, (3) contract checks. A translation
│         that fails differential testing falls back to BIND automatically.
│
├─ X is TypeScript/JS source
│   ├─ npm-ecosystem-dependent → BIND (component tier or Node host, §5.d)
│   └─ self-contained → TRANSLATE with the same verified-translation pipeline
│
└─ X is a WASM component with WIT
    → BIND natively; WIT types map mechanically onto Sema contracts.
```

- **[inference]** The rule of thumb the tree encodes: **binding preserves ecosystems, translation preserves guarantees**. Translate only when Sema's verification machinery can *prove* the translation equivalent (differential tests + contracts); bind whenever the value of the foreign code is its ecosystem or its maturity. This is also the honest reading of every case study above: Mojo's imitation stalled, GraalPy's reimplementation stalled, HPy's new-ABI stalled — while PyO3's bind-and-embed, Rustler's bind-with-discipline, and Gleam's dual-target-with-externals all won their niches.

### Bridge comparison summary

| Path | Mechanism | Perf | Guarantee/confinement | Maturity 2026 |
|---|---|---|---|---|
| Python → Sema | PyO3 ext, abi3/abi3t wheel | native, zero-copy via Arrow/DLPack | Sema-side full | proven (Polars-class) |
| Node/Bun/Deno → Sema | napi-rs addon + .d.ts | native | Sema-side full | proven (swc/Rolldown-class) |
| Browser/edge → Sema | WASM component (jco) | good, no threads guarantees | strong sandbox | production-viable, newest |
| Sema → Python | embedded CPython (dylib) | GIL-bound until 3.14t common | process-level only; `isolated` mode for hard confinement | proven w/ known hazards (§1.4) |
| Sema → JS (governed) | ComponentizeJS + Wasmtime | moderate (engine-in-wasm) | capability-exact (WIT) | shipping, WASI 0.3 new |
| Sema → JS (trusted/fast) | deno_core (V8) / rquickjs | high / moderate | ops-gated / weak | mature / mature-small |

---

## Implications for Sema

1. **Interop is the go-to-market, not a feature.** First public artifact should be `pip install sema` + `npm i sema` libraries that make *existing* Python/TS code more reliable (semantic equality, contracts, policies as a library), following the uv wedge (§4.6). The language rides in on the runtime users already trust.
2. **One Rust core, C-ABI narrow waist, thin generated shells** (§5.0). No logic in the bridges. Every new ecosystem is a codegen target, not a port.
3. **Be free-threading-native from day one**: `gil_used = false`, abi3t on 3.15+, GIL modeled as a scheduler resource on legacy builds (§1.1, §5.c). Sema's parallel-by-default claim dies publicly if `import sema` convoys on the GIL.
4. **Embed, don't imitate**: real CPython, real JS engines. GraalPy/Mojo/HPy demonstrate the reimplementation wall (§4.1, §4.4, §1.5). Budget instead for the *hazard engineering* of embedding: signal ownership, fork, dylib discovery via uv-provisioned interpreters.
5. **Zero-copy is a language semantic, not a library**: Sema values must natively speak Arrow C-data (records/streams) and DLPack (tensors/embeddings), and the runtime knowledge graph should record every boundary crossing's regime (handle vs copy) for semantic debugging (§3).
6. **The Component Model is Sema's policy-shaped interop tier**: WIT imports = capabilities = `policy` hooks. All *generated* foreign code (from `simulate`/self-healing) executes only as components; embedded V8/CPython are for trusted, human-vetted dependencies (§5.d). This turns brief §3.5's "prompt-injected code can emit text but nothing it produces can ever run" into an enforced mechanism rather than a convention.
7. **`native` = decision tree, compiled into the toolchain** (§5.e): bind mature/ecosystem code, translate only self-contained code under differential verification, cache translations content-addressed in the lockfile, auto-fallback to binding on verification failure. Translation without a differential-test gate would recreate the LLM-laziness problem the brief exists to kill.
8. **Distribution discipline is governance**: precompiled per-platform artifacts with CI-provenance and checksums (rustler_precompiled pattern, §4.3) should be the *only* install path Sema's package manager accepts by default — supply-chain policy natively enforced, per brief §3.5.
9. **Type generation is one-directional and mechanical**: Sema contracts → generated `.d.ts` (napi-rs) and Python `.pyi` stubs + WIT worlds, from a single internal IR. Never hand-maintain bridge types; drift there is an adoption killer.
10. **Watch-list, not bet-list**: PEP 803 rollout pace, WASI 0.3 guest-toolchain maturity, Bun FFI stabilization, free-threaded ecosystem share. Architecture above degrades gracefully if any of them slips.

## Sources

- Brief: [../BRIEF.md](../BRIEF.md)
- [PEP 779 — Criteria for supported status for free-threaded Python](https://peps.python.org/pep-0779/)
- [Python free-threading HOWTO (3.14)](https://docs.python.org/3/howto/free-threading-python.html)
- [py-free-threading.github.io — compatibility tracker](https://py-free-threading.github.io/)
- [Python's Free-Threading Mode 2026 status](https://www.nandann.com/blog/python-free-threading-2026)
- [PEP 734 — Multiple Interpreters in the Stdlib](https://peps.python.org/pep-0734/)
- [concurrent.interpreters docs](https://docs.python.org/3/library/concurrent.interpreters.html)
- [PEP 803 — "abi3t": Stable ABI for Free-Threaded Builds](https://peps.python.org/pep-0803/)
- [PyO3 repository](https://github.com/PyO3/pyo3) · [releases](https://github.com/pyo3/pyo3/releases)
- [PyO3 guide: free-threading](https://pyo3.rs/v0.27.2/free-threading) · [building & distribution](https://pyo3.rs/main/building-and-distribution) · [multiple Python versions](https://pyo3.rs/main/building-and-distribution/multiple-python-versions) · [FAQ](https://pyo3.rs/main/faq)
- [pyo3::marker::Python docs (signals, auto-initialize)](https://docs.rs/pyo3/latest/pyo3/marker/struct.Python.html) · [auto-initialize PR #1347](https://github.com/PyO3/pyo3/pull/1347) · [abi3 forward-compat issue #5505](https://github.com/PyO3/pyo3/issues/5505)
- [maturin](https://github.com/PyO3/maturin)
- [HPy project](https://hpyproject.org/) · [github.com/hpyproject/hpy](https://github.com/hpyproject/hpy) · [C API WG discussion](https://discuss.python.org/t/c-api-working-group-and-plan-to-get-a-python-c-api-compatible-with-alternative-python-implementations/89477/19)
- [uv](https://github.com/astral-sh/uv) · [astral.sh/blog/uv](https://astral.sh/blog/uv) · [uv docs](https://docs.astral.sh/uv/) · [Jane Street tech talk](https://www.janestreet.com/tech-talks/uv-an-extremely-fast-python-package-manager/)
- [napi-rs](https://github.com/napi-rs/napi-rs) · [Announcing NAPI-RS v3](https://napi.rs/blog/announce-v3) · [types overwrite](https://napi.rs/docs/concepts/types-overwrite)
- [Bun Node-API tracking issue #158](https://github.com/oven-sh/bun/issues/158) · [Bun FFI docs](https://bun.com/docs/runtime/ffi) · [Bun v1.1.29 (N-API in cc/dlopen)](https://bun.com/blog/bun-v1.1.29)
- [Deno Node addon compatibility](https://docs.deno.com/runtime/fundamentals/node/)
- [Bytecode Alliance: WASI 0.3 launched](https://bytecodealliance.org/articles/WASI-0.3) · [Road to Component Model 1.0](https://bytecodealliance.org/articles/the-road-to-component-model-1-0) · [Component Model book](https://component-model.bytecodealliance.org/running-components/wasmtime.html)
- [wit-bindgen](https://github.com/bytecodealliance/wit-bindgen) · [ComponentizeJS](https://github.com/bytecodealliance/ComponentizeJS) · [WASI P3 on wasmCloud](https://wasmcloud.com/blog/wasi-p3-on-wasmcloud/) · [Component Model & WASI 0.3 for JS devs](https://jsmanifest.com/wasm-component-model-wasi-javascript-developers)
- [deno_core crate](https://docs.rs/deno_core/latest/deno_core/) · [deno_core ARCHITECTURE.md](https://github.com/denoland/deno_core/blob/main/ARCHITECTURE.md) · [Roll your own JS runtime pt.2](https://deno.com/blog/roll-your-own-javascript-runtime-pt2)
- [rquickjs](https://github.com/DelSkayn/rquickjs) · [Boa](https://github.com/boa-dev/boa)
- [Arrow C Data Interface / PyCapsule Interface](https://arrow.apache.org/docs/format/CDataInterface/PyCapsuleInterface.html) · [nanoarrow](https://github.com/apache/arrow-nanoarrow) · [pyo3-arrow](https://crates.io/crates/pyo3-arrow) · [arro3](https://github.com/kylebarron/arro3)
- [DLPack](https://github.com/dmlc/dlpack) · [serde](https://serde.rs/)
- [The path to Mojo 1.0 (Modular)](https://www.modular.com/blog/the-path-to-mojo-1-0) · [Mojo FAQ](https://docs.modular.com/mojo/faq/) · [HN: no significant Mojo adoption](https://news.ycombinator.com/item?id=45138008) · [Mojo 1.0 beta coverage](https://trend.hulryung.com/en/posts/2026-05-09-1000-mojo-10-beta-release-modular-ai-programming-language-python-performance/)
- [PythonCall.jl / juliacall](https://github.com/JuliaPy/PythonCall.jl) · [Bridging Worlds: Julia–Python interop (arXiv:2404.18170)](https://arxiv.org/html/2404.18170v1) · [Incorporating Julia into Python programs](https://www.peterbaumgartner.com/blog/incorporating-julia-into-python-programs/)
- [Rustler](https://docs.rs/rustler) · [rustler nif attribute (dirty schedulers)](https://docs.rs/rustler/latest/rustler/attr.nif.html) · [rustler_precompiled](https://github.com/philss/rustler_precompiled) · [Explorer](https://github.com/elixir-explorer/explorer)
- [GraalVM polyglot programming](https://www.graalvm.org/latest/reference-manual/polyglot-programming/) · [GraalPy](https://github.com/oracle/graalpython) · [GraalPy docs](https://graalpy.org/python-developers/docs/) · [GraalVM for Python bridges](https://medium.com/@Modexa/graalvm-for-python-bridges-when-polyglot-pays-off-508b83eb9788)
- [Gleam](https://gleam.run/) · [multi-target projects (v0.34)](https://gleam.run/news/v0.34-multi-target-projects/) · [externals guide](https://gleam.run/documentation/externals/) · [Gleam dev survey 2024](https://gleam.run/news/developer-survey-2024-results/) · [SO 2025 admiration coverage](https://byteiota.com/gleam-hits-70-admiration-in-stack-overflow-survey-2025/)
