# Sema Interop Architecture — the Adoption Bridge

> **Status:** design plus bounded implementation. Real Python, JavaScript/TypeScript, and C bridge adapters exist; the broader compile-target, isolation, zero-copy, and admitted-translation architecture remains staged. Requirements: [BRIEF §5](./BRIEF.md) (interop is adoption-critical), §3.7 (`native`), §4 (true parallelism), §9 (on-device north star).
> **Primary evidence:** [./research/07-interop.md](./research/07-interop.md) (bridges, case studies), [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) (host language, C ABI, engines), [./research/12-syntax-dx.md](./research/12-syntax-dx.md) (packaging, adoption empirics, keyword ergonomics).
> Code examples follow **canonical LANGUAGE.md syntax** except where foreign-language or manifest fragments are shown.

Scope note: this document covers the three foreign-code membranes — `bridge` (foreign code),
`ported` (translated code), `native import` (bound libraries). The fourth membrane,
**`service` (separate process/machine, wire ABI = the LANGUAGE §5.22 schema mapping), is
specified in LANGUAGE §5.24** with its transport profile in RUNTIME §8.1; it reuses this
document's data plane (§6) for Sema-to-Sema bulk payloads.

> **Implementation status (2026-07-13):** the full architecture below is still
> the target, but the runtime now executes real persistent-worker Python and
> JavaScript/TypeScript bridges and a bounded declaration-derived C ABI. The JS
> worker executes an exact dependency-free source snapshot in a code-generation-
> disabled realm; imports/re-exports and asynchronous returns fail typed. Qualified
> macOS and Linux (GCC) C source builds bind the driver, linker, assembler,
> resource, specs, and sysroot closure, the preprocessed translation, and the
> artifact across discovery, preparation, and execution approvals. Signed Unix
> prebuilt libraries remain available under the documented host-loader TCB; other
> Unix source compilation and every Windows C path fail before compiler discovery
> or loading. Missing or unsupported adapters
> and unadmitted plain ports fail typed; the runtime never fabricates a foreign
> result. The Python and Node host addons and the historical serve-mode bridge
> (§0) cover host→Sema. Isolation breadth, the general porting pipeline, public
> packaging, and multi-platform qualification remain incomplete.

## 0. Historical first slice — the serve-mode bridge (v0)

The `service` membrane (separate process, local socket) is the lowest-risk
transport and was the first working bridge slice. A Sema
project run with `SEMA_SERVE=1` exposes its functions over a local HTTP endpoint
(`http.serve`, LANGUAGE §5.34) on a host-chosen port (`SEMA_PORT`). A thin
client in the host language spawns that process **once**, calls it many times
(so any model/index is loaded once and reused — the user's "don't reload per
call"), and tears it down on exit (**no leaked processes or memory**).

Python, using a Sema module as if it were a Python library
(`experiments/interop/python/`):

```python
from sema_bridge import SemaModule
rag = SemaModule("examples/graphrag")     # spawns the Sema runtime once
rag.query("approximate nearest neighbor graph")   # -> {"answer": ..., "sources": [1, 5, 4]}
rag.search("cosine")                              # -> {"ids": [3, 8]}
# process is cleaned up automatically at interpreter exit (atexit) or via `with`.
```

The Python caller never sees Sema. **Verified:** the demo returns the same
results as the native Sema run (retrieval + full-text parity), and no `sema`
subprocess survives the Python process. This is a real polyglot-microservice
transport (subprocess + loopback), honest about its cost (a socket hop); it is
the compatibility bridge retained alongside the current in-process addon
candidate (§4.1) behind the same `SemaModule` surface.

### 0.1 Swappable libraries — ours or theirs, explicitly

Because Sema library modules are brought in by explicit `import` (LANGUAGE §5.35,
D48) and the name is a bound module handle — not a magic global — *which*
implementation stands behind a name is a visible, one-line choice:

```sema
import math                      # Sema's native math/tensor library
# or:
native import python.numpy as math   # bind NumPy behind the same call sites
x = math.sqrt(v)                 # identical call site either way
```

When the two are drop-in compatible (same surface, compatible types across the
boundary per §7), swapping the import is all it takes and the rest of the program
is untouched. When they are **not** compatible — a type that can't cross the
membrane, an effect the bound library would introduce — that is surfaced at the
boundary, not hidden: `native import` carries the foreign effect into the callee's
effect row (so the mismatch is type/effect-visible and `sema check`-flaggable),
and non-mappable types either fail typed or cross only under the named loss in
the §7 contract. The default is *ours* (native, governed, memory-safe); reaching
for a foreign implementation is deliberate and legible. This is the honest form of "use
Python here, or use ours" — the choice is explicit, the compatible case is
seamless, the incompatible case is flagged.

Interop is not a feature of Sema; it is the go-to-market. The adoption empirics are unambiguous: intrinsic language features are secondary — interop, existing code, and familiarity dominate ([Meyerovich & Rabkin, OOPSLA 2013](https://dl.acm.org/doi/10.1145/2509136.2509515), via [./research/12-syntax-dx.md](./research/12-syntax-dx.md) §7). uv conquered a 30-year-old ecosystem in ~18 months from *inside* pip's world ([astral.sh](https://astral.sh/blog/uv)); Julia built excellent semantics and a good bridge and still stalled on deployment shape ([./research/07-interop.md](./research/07-interop.md) §4.2). This document fixes the compile-target strategy, both Python bridges, both TypeScript bridges, the zero-copy data plane, the semantic-type boundary contract, the `native`/`ported` pipeline, and packaging — with decision records and the evidence behind each.

---

## 1. Governing principles (evidence-derived, non-negotiable)

1. **One Rust core, one C-ABI narrow waist, thin generated shells.** The Polars architecture: a single `sema-core` behind a versioned `libsema` C ABI; PyO3 and napi-rs shells contain zero logic ([./research/07-interop.md](./research/07-interop.md) §5.0). Every new ecosystem is a codegen target, never a port.
2. **Embed real engines, never imitate them.** GraalPy, HPy, and Mojo's superset launch all hit the reimplementation/compatibility wall ([./research/07-interop.md](./research/07-interop.md) §1.5, §4.1, §4.4). Sema embeds CPython and real JS engines; the value of Python is `import torch`, and only CPython runs torch flawlessly.
3. **Bind preserves ecosystems; translate preserves guarantees.** The `native`/`ported` decision tree (§8) is the compiled form of this rule.
4. **Guarantees degrade explicitly at the boundary, never silently.** Sema's taint labels, capability confinement, and graded truth do not survive inside foreign runtimes. The type-mapping tables (§7) name the degradation per type; crossing is a typed effect under `policy`, and the runtime knowledge graph records every crossing's regime ([BRIEF §3.9](./BRIEF.md)).
5. **Both bridge artifacts are first-class compiler outputs from day one.** Gleam's dual-target compiler (BEAM + JS from one source, in the compiler since v0.34, 2nd most-admired language in SO 2025) is the proof that multi-target works *when it is not a bolt-on* ([./research/07-interop.md](./research/07-interop.md) §4.5).

### 1.1 Bridge authoring surface

Interop has two distinct authoring needs:

1. **Use existing code unchanged.** Mature Python, TypeScript, JavaScript, C, and
   C++ files should stay in their native formats so editors, formatters,
   package managers, linters, debuggers, and framework conventions still work.
2. **Expose a Sema membrane.** Sema needs a typed place to attach contracts,
   `sem` descriptors, effects, policy, monitors, validation, blame, and repair
   context.

The default shape is therefore a Sema bridge declaration over normal native
files:

```sema
bridge python.inline text_features from "foreign/python/text_features.py":
    expose:
        def extract_text_features(doc: DocumentInput) -> TextFeatures !{ffi.call}:
            sem "Call trusted Python text-feature code and revalidate the result"
            require len(doc.body) > 0
            ensure result.token_count >= 1
            check semantics("features are supported by the document text",
                            doc, result, alpha=0.02)

bridge js.component web_risk from "foreign/ts/web_risk.ts":
    expose def classify_prompt_risk(doc: DocumentInput) -> WebRisk !{ffi.call}:
        sem "Run TypeScript risk scoring inside the governed component tier"
        ensure 0.0 <= result.score <= 1.0

bridge c.abi simd_distance from "foreign/c/simd_distance.h":
    link "vendor/libsimd_distance.a" sha256="sha256:..."
    expose def cosine_distance(a: Embedding, b: Embedding) -> f32 !{ffi.call}:
        sem "Call a C ABI distance kernel over validated embeddings"
        ensure 0.0 <= result <= 2.0
```

Inline foreign blocks exist, but only as small adapter glue:

```sema
bridge python.isolated title_glue:
    expose def normalize_title(raw: str) -> str !{ffi.call}:
        sem "Normalize a title in an isolated Python worker"
        ensure len(result) > 0
    begin python
        def normalize_title(raw):
            return " ".join(raw.split())
    end python
```

The compiler treats `begin <language>` / `end <language>` text as a foreign
artifact with its own source hash and stack frames. It is never parsed as Sema
and never inherits Sema guarantees internally. The only trusted surface is the
`expose def` membrane.

The current runtime boundary is deliberately narrower than the target design:

- JavaScript/TypeScript runs in a dependency-free `vm.SourceTextModule` realm
  with string/wasm code generation disabled. The scanner rejects static imports,
  re-exports, and dynamic imports, including adversarial regex/division and
  postfix `++`/`--` spellings. Inputs and outputs cross through the bounded JSON
  codec, host objects are cloned into the guest realm, sandbox failures are guest-
  realm errors, and Promise/thenable returns fail because this adapter is
  synchronous.
- A C source call passes three distinct gates: cheap source/symbol/ABI discovery
  approval before toolchain I/O; preparation approval bound to the toolchain
  identity; and execution approval bound to the exact preprocessed translation
  and compiled artifact. On macOS only the direct Command Line Tools clang path
  is qualified; xcrun launchers are rejected, and compiler, linker, canonical SDK
  settings, `libLTO`, and the bounded Clang resource tree are hashed. On Linux
  only a native GCC driver without a sysroot is qualified, and the driver must be
  root-owned and not writable by the runtime user before identity discovery runs
  it. Discovery runs only side-effect-free driver queries (`-dumpmachine`,
  `-dumpspecs`, `-print-*`) under the compiler environment below; the source
  reaches no toolchain program before preparation approval. The preparation
  identity hashes the driver (with its built-in specs), the PATH-resolved assembler
  and linker, the whole `cc1`/`collect2`/LTO directory, the whole GCC install
  directory, and the startfiles and libraries a shared link resolves outside them
  (`crti.o`, `crtn.o`, `libc.so`, `libc_nonshared.a`, `libgcc_s.so.1`). Every
  program and library search directory must stay root-owned and unwritable, with
  no dangling link on the way. Refused: linker indirections (`real-ld`,
  `collect-ld`), internal programs, the LTO plugin, or a specs file outside the
  hashed directories, and startfiles the driver cannot locate. Before and after
  every compiler run the recorded files are re-hashed, their root immutability
  and the PATH resolution of assembler and linker re-checked; discovery is not
  repeated while an interpreter session reuses the approved identity, so a
  root-level install that adds a new file earlier on a search path in that time
  is not detected. Clang on Linux is not yet qualified.
  Compiler subprocesses have cleared environments, run in their private scratch
  directory (never the project), and have CPU, memory, file, output, process-group,
  and wall-time bounds.
- C artifacts use unique private directories and are unlinked immediately after
  successful or failed `dlopen` on Unix; handles are interpreter-local. Signed
  Unix prebuilt libraries bind the primary image bytes, while transitive dynamic
  dependencies remain part of the host loader/system-runtime TCB, as do the shared
  libraries the qualified toolchain programs themselves load and the C runtime
  (`libc.so.6`, the dynamic loader) that `libc.so` names. Source compilation on
  Unix hosts other than macOS and Linux stays disabled until its toolchain closure
  is bound. Windows source and prebuilt execution are disabled
  until safe dependency search, private ACLs, cleanup, and toolchain identity are
  implemented. Governed and DAP C calls reject before discovery on every host.

An optimized arm64 macOS diagnostic measured a cold C source call at 1.95–2.47 s
(2.03 s median, three fresh processes, about 38.2 MiB peak RSS); 1.339 s was
toolchain hashing, while a second interpreter-local call was below 1 ms. This is
workstation evidence, not a controlled performance qualification. Same-UID/process
isolation, a governed native worker, Linux `memfd`/`noexec` portability, hosted
Linux/Windows checks, and controlled performance remain release work.

When one bridge exposes several functions, `expose:` groups signatures without
changing the membrane: each nested `def` still has its own contracts, effects,
source span, and blame label. The formatter may expand it back to repeated
`expose def` declarations.

File naming follows adoption pressure:

- Keep existing `.py`, `.ts`, `.js`, `.c`, `.cc`, `.cpp`, and `.h` files for
  real foreign code.
- Use `.sema` files for bridge declarations.
- Allow optional double-extension bridge files such as `adapter.sema.py` or
  `kernel.sema.c` when a file is mostly native code with a small Sema header.
- Defer single-purpose extensions like `.semapy`/`.semats`; they look branded,
  but they sever host-language tooling and should not be the default.

The bridge mode names are capability-relevant, not marketing labels:
`python.inline`, `python.isolated`, `js.component`, `js.host`, `node.host`,
`c.abi`, and `cpp.abi`. Inline Python and trusted JS-host bridges are fast but
only best-effort confined inside the process. Generated or policy-critical
foreign code must run in `python.isolated`, `js.component`, or the
out-of-process `node.host` tier. C and C++ enter through stable C ABI wrappers;
raw C++ ABI binding is not a Sema surface.

The current `c.abi` slice is intentionally narrower than that target. It accepts
only declaration-derived homogeneous scalar/vector signatures. Qualified macOS and
Linux (GCC) source is compiled from the admitted translation; signed Unix prebuilt bytes are
copied into a private unique artifact. Unix loads immediately unlink the image and
keep the handle only for the interpreter lifetime. It never trusts a persistent
`.sema/native` cache. Source on other Unix hosts and all Windows C execution fail
before toolchain or loader entry. Governed runs and DAP sessions reject in-process C even earlier,
until an isolated worker can provide a real policy boundary and keep native stdout
away from framed debug traffic.

---

## 2. Compile-target strategy

### 2.1 Target matrix

`sema build --target <T>` produces, from one MLIR-based mid-level IR ([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §2):

| Target | Artifact | Backend | Consumers | Phase |
|---|---|---|---|---|
| `bin` | standalone static executable, runtime linked in | LLVM AOT (release) / Cranelift (dev) | servers, CLI tools, robotics Linux images | v0.1 |
| `dylib` | `libsema`-ABI shared library + generated C header | LLVM AOT | any C-ABI host; the substrate for all shells | v0.1 |
| `py-wheel` | maturin-built wheel (PyO3 shell over `dylib`) + generated `.pyi` | LLVM AOT | `pip install` / `uv add` | v0.1 |
| `npm` | napi-rs Node-API addon, per-platform npm packages + generated `.d.ts` | LLVM AOT | Node, Bun, Deno | v0.1 |
| `wasm-component` | WASM Component (WIT world generated from Sema signatures) | LLVM → wasm32-wasip2/p3 | browsers/edge via `jco`; governed plugin tier | v0.2 |
| `embedded` | static binary, no JIT, pinned models, ExecuTorch/GGML profile | LLVM AOT only | robotics/Cortex-M-adjacent (BRIEF §1 forcing function) | v0.3+ |

The dev/release codegen tiering (Cranelift ~10× faster codegen at ~14% slower code, noise next to model latency) is decided in the runtime doc ([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §2.3) and applies to `bin` only; bridge artifacts are always release-tier because they ship to other ecosystems.

### 2.2 Rejected alternatives

- **Custom bytecode VM** — forfeits GPU dialects, "close to metal" (BRIEF §4), and doubles the interop surface; rejected in [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §2.4.
- **Transpile-to-Python / transpile-to-JS** — makes Sema a thin-delta language absorbable by its host: the CoffeeScript death pattern ([./research/12-syntax-dx.md](./research/12-syntax-dx.md) §7). Sema's value (capability confinement, compile-time test synthesis, no-GIL model scheduling, distribution capture) is precisely what cannot be transpiled.
- **JVM/.NET hosting** — no story for on-device quantized inference, and it re-imports a GC'd runtime Sema exists to avoid at the edge.
- **WASM-first for everything** — the component tier is strategic (§5.2) but engine-in-WASM overhead and thread/GPU limitations disqualify it as the *primary* Node bridge ([./research/07-interop.md](./research/07-interop.md) §2.2).

---

## 3. The narrow waist: `libsema` C ABI

The C ABI is simultaneously the **export surface** (what PyO3/napi-rs shells consume) and the **import substrate** (BRIEF §5: reuse mature C/C++ via bindings). Design:

- **Handle-based**: `sema_value_t` opaque handles with explicit refcounting; no struct layouts leak. cbindgen-generated header, semver-versioned (`SEMA_ABI_VERSION`), additive-only within a major.
- **Data-plane escape hatches**: `sema_value_export_arrow(...)` (Arrow C Data structs), `sema_value_export_dlpack(...)` (tensors/embeddings), `sema_diag_json(...)` (structured diagnostics per [./research/12-syntax-dx.md](./research/12-syntax-dx.md) §3.2 — the same JSON the LSP and self-healer consume).
- **Callback registration** with a mandatory **blocking-class declaration** (`SEMA_CALL_FAST | SEMA_CALL_BLOCKING | SEMA_CALL_GIL`), the Rustler dirty-scheduler lesson: a host VM with latency guarantees must force a scheduling contract on foreign calls ([./research/07-interop.md](./research/07-interop.md) §4.3). The Sema scheduler routes each class to the right pool and surfaces each as a queue in the `sema top` observability tool (BRIEF §4).
- **No logic in shells.** Bridge types (`.pyi`, `.d.ts`, WIT worlds) are generated from one internal signature IR — never hand-maintained; drift there is an adoption killer ([./research/07-interop.md](./research/07-interop.md) Implications #9).

**Rejected alternative:** gRPC/IPC-first bridges — loses the "import like a C extension" requirement (BRIEF §5) and the zero-copy data plane; out-of-process remains a *mode* (§4.2, §5.2), not the substrate.

---

## 4. The Python bridge

### 4.1 Python → Sema: `import sema_lang_native` as a native extension

**Current candidate: a maturin-built, CPython 3.12-only, GIL-bound PyO3 wheel.**

The current in-process host surface is `sema_lang_native.SemaProject(path)`, a thin owner of the runtime `Session`, not the separate serve-mode HTTP client in §0. `project.call(func, arg="", module="main")` passes one string argument and requires a string result. `project.call_json(func, arg="null", module="main")` parses one ordinary public JSON argument, invokes the selected exported function, and returns its ordinary JSON result as a string; use `json.dumps`/`json.loads` on the host side. The omitted JSON argument is JSON null, not an empty string. Both calls are synchronous and propagate load, missing module/function, contract, execution and serialization errors as Python `RuntimeError`.

`project.close()` finalizes the Session journal and is idempotent. Both call methods reject use after close. `with SemaProject(path) as project:` closes on exit without swallowing host exceptions. Successful used sessions end with exactly one terminal `run.end` outcome `ok`; failed exported calls mark the terminal outcome `error`; unused sessions terminate as `session.unused`. Invalid JSON rejected before a runtime call is not evidence of a launched failed Sema operation. Verify the actual terminal journal under the isolated project's `.sema/runs/<run-id>/journal.jsonl`; file existence alone is not lifecycle acceptance.

Public JSON is a copy/serialization boundary, not native arbitrary-value transport. Unsupported public JSON values fail serialization; they are not replaced by diagnostic strings. Private V4 durable replay envelopes are internal persistence/worker evidence, not supported public host input/output tags. This API makes no Arrow/DLPack, zero-copy, free-threaded or async claim.


- **Wheel contract today:** version-specific `cp312-cp312` wheels only. The
  abi3/3.14t/abi3t matrix remains a target, not shipped capability.
- **GIL contract today:** `SemaProject` is `#[pyclass(unsendable)]`, `Session`
  uses `Rc`, and the module does not declare `gil_used = false`. Enabling that
  flag before thread-safe ownership is implemented would be unsound.
- **Release blocker:** make runtime ownership thread-safe, then qualify separate
  3.14t and 3.15 abi3t artifacts. Until then this bridge makes no free-threaded,
  abi3, or asynchronous-scheduler claim.
- **Target data surface (not the current string/JSON host API)**: Sema values expose `__dlpack__` (embeddings/tensors → `torch.from_dlpack` is free) and `__arrow_c_array__`/`__arrow_c_stream__` (records/streams, [Arrow PyCapsule protocol](https://arrow.apache.org/docs/format/CDataInterface/PyCapsuleInterface.html)) — §6.
- **Target callbacks** (Python functions used inside Sema circuits) are foreign ops with declared blocking class, routed to the GIL executor pool (§4.2) and visible as a distinct queue in `sema top`.

What the Python user gets *before ever writing a `.sema` file*: embedding-native values with `~=` (runtime-batched; the compile-time hoisting stays language-side), the resident-model scheduler, journaled replay, and structured diagnostics as a pip library — the uv wedge, deliberately scoped to what a library can deliver *honestly* (§10.1). Contracts and policy are **not** in this wedge: shipped at library level they would be advisory by construction — the exact library-level failure mode the language exists to kill ([VISION V1](./VISION.md); [04 §5](./research/04-ai-native-languages.md); contrast the enforced original, [Meyer 1992](https://doi.org/10.1109/2.161279)).

### 4.2 Sema → Python: embedded CPython, honestly governed

**Decision: dynamically embed libpython (dlopen; PyO3 embedding API), never statically, never reimplemented.** Interpreter and dependency provisioning delegated to **uv** (`sema.toml` declares Python deps; toolchain materializes a pinned interpreter + isolated env) — eliminating Julia-style linking hell and the dylib-discovery hazard ([./research/07-interop.md](./research/07-interop.md) §1.4, §1.6).

```python
# canonical syntax per LANGUAGE.md
import python                       # capability: ffi.call("python") (policy-gated)
np = python.import("numpy")         # foreign module handle, blocking-class inferred BLOCKING

def spectral_features(signal: Tensor) -> Tensor:
    # zero-copy: Tensor crosses as DLPack, result returns as DLPack
    return np.fft.rfft(signal).abs()
```

**Concurrency target (not implemented by the current candidate):**

- On **GIL builds** (the majority for 3–5 years, [./research/07-interop.md](./research/07-interop.md) §1.1): *all* Python calls flow through a bounded attach-pool; the GIL is modeled as one more semaphore in Sema's resource manager, visible in `sema top`. Parallel Sema branches never convoy — they queue, observably.
- On future **free-threaded builds** (`python3.14t`+): widen only after the
  ownership model and module declaration are independently verified.
- **Sub-interpreters** ([PEP 734](https://peps.python.org/pep-0734/)) are used only for module-state isolation of mutually incompatible libraries — **never as a policy/security boundary**; the PEP itself warns extension modules can violate isolation.
- **Signals**: Sema owns SIGINT and forwards cooperatively; Python signal handlers disabled by default (documented, overridable) — the embedder hazard PyO3 documents ([pyo3 marker docs](https://docs.rs/pyo3/latest/pyo3/marker/struct.Python.html)).

**Confinement honesty — a conflict with the brief, stated per the founder's request.** BRIEF §5 says "use Python libraries from Sema as if native" and §3.5 demands capability confinement of *everything downstream*. The evidence says both cannot hold simultaneously in-process: once inside libpython, memory is shared and confinement is process-level only ([./research/07-interop.md](./research/07-interop.md) §5.c). The evidence-backed resolution is **two explicit modes**:

- **`python.inline`** (default for *trusted, human-vetted* dependencies): in-process embedding, full speed, zero-copy. The `policy` engine still gates at the Sema boundary (a Python call is a typed foreign effect — `ffi.call("numpy.fft")` is a capability instance, LANGUAGE.md §3.6 spelling; a "no subprocess" policy denies `subprocess` imports at the bridge), and the kernel sandbox (Landlock/seccomp per [./research/08-policy-governance.md](./research/08-policy-governance.md)) is the backstop below the language. Documented guarantee level: **best-effort confinement, process-level blast radius**.
- **`python.isolated`** (mandatory for policy-critical contexts and for any Python code that is model-generated): out-of-process governed worker, OS-sandboxed, connected by Arrow IPC. Documented guarantee level: **capability-exact at the process boundary**. Slower; the type system marks values crossing it as copied.

The compiler refuses `python.inline` inside a policy region whose guarantee map requires deterministic confinement. "As if native" survives as ergonomics (same call syntax, zero-copy data); it does not survive as a confinement claim, and INTEROP.md is where that is written down.

**Rejected alternatives:** GraalPy-style reimplementation (a decade of Oracle compiler talent has not cleared the C-extension wall — [./research/07-interop.md](./research/07-interop.md) §4.4); HPy-style new ABI (stalled for lack of backing, §1.5); static libpython linking (not first-class in PyO3, hazard-laden); sub-interpreter-per-policy-domain (explicitly unsafe per PEP 734).

---

## 5. The TypeScript/JS bridge

### 5.1 JS/TS → Sema: one Node-API addon for Node, Bun, Deno

**Implemented host slice:** the current napi-rs addon exports synchronous `new SemaProject(path)`, `project.call(func, arg?, module?)`, `project.callJson(func, arg?, module?)`, and `project.close()`. Omitted `call` arg defaults to the empty string; omitted `callJson` arg defaults to serialized JSON null; omitted module defaults to `main`. `callJson` returns serialized ordinary public JSON, so callers encode with `JSON.stringify` and decode with `JSON.parse`. Missing exports, execution and JSON failures throw host errors. Close finalizes the shared Session lifecycle, is idempotent, and both call methods throw after close. Managed actual-addon acceptance parses terminal journal outcomes and exercises both modules and failure paths. These in-process methods do not spawn the historical serve-mode process and do not yet implement the asynchronous Promise, generated branded types or multi-runtime/platform qualification targeted below. The public JSON restrictions and private-replay separation described in §4.1 apply equally here.


**Design targets beyond the current synchronous addon: napi-rs v3 as the single binary interface.**

- **Node-API covers all three server runtimes**: Bun runs Node's own N-API test suites in CI ([bun #158](https://github.com/oven-sh/bun/issues/158)); Deno ≥2.x loads Node-API addons via npm compat. One publish pipeline, no per-runtime forks ([./research/07-interop.md](./research/07-interop.md) §2.1).
- **TypeScript types are generated from Sema signatures** via napi-rs's compile-time type-def mechanism. Sema contracts map to **branded TS types** so `simulate` outputs arrive typed in the editor; graded/statistical results carry their evidence fields in the type (§7.2).
- **Async mapping**: every Sema call returns a Promise backed by a threadsafe-function completion; Sema's parallel branches never block the JS event loop.
- **Distribution**: per-platform npm packages (`@sema/core-darwin-arm64`, …) via `optionalDependencies`, plus the napi-rs **WASM fallback package** for platforms without prebuilt binaries and StackBlitz-class environments — the esbuild/swc-proven pattern automated by the napi-rs v3 CLI.
- **`bun:ffi` fast path over `libsema`**: watch-list, not bet-list. Bun's own docs call it experimental and recommend Node-API ([Bun FFI docs](https://bun.com/docs/runtime/ffi)); revisit if Bun stabilizes it.

### 5.2 Sema → JS/TS: two tiers, chosen by policy

**Decision: the trust level of the JS code selects the engine.** This is the interop instantiation of the brief's §3.5 confinement requirement.

1. **Governed tier (default; the ONLY tier for model-generated JS):** user/generated TS is transpiled (oxc/swc as a library — TS is not an engine feature anywhere) and compiled into a **WASM Component** via ComponentizeJS/StarlingMonkey, run under Wasmtime with WASI 0.3 async ([Bytecode Alliance, ratified 2026](https://bytecodealliance.org/articles/WASI-0.3)). WIT imports **are** capabilities **are** `policy` hooks: a prompt-injected `simulate` that emits JS literally cannot open a socket the policy didn't wire. This mechanically enforces BRIEF §3.5's "can emit text but nothing it produces can ever run" — the Component Model is the only interop substrate whose capability model matches `policy` ([./research/07-interop.md](./research/07-interop.md) §2.2, Implications #6).
2. **Trusted/fast tier (opt-in via policy grant):** `deno_core` (V8; capabilities exposed only through registered ops; snapshot startup) for human-vetted dependencies needing JIT speed; **rquickjs** (QuickJS) as the small-footprint variant on embedded targets. Full Node-ecosystem needs (native npm addons, `node:fs` semantics) go **out-of-process** to the `node.host` tier — a real Node/Bun host over Arrow IPC + JSON-RPC; Sema does not chase in-process Node emulation.

```python
# canonical syntax per LANGUAGE.md
policy RenderOnly:
    forbid cap:
        net.connect, fs.read, fs.write
        code.exec, proc.spawn

simulate def make_chart_script(data: Table) -> Code[js]:
    sem "Generate a D3 rendering script for the given table"

with policy(RenderOnly):
    script = make_chart_script(readings)      # output typed Code[js], tainted
    svg = js.component.run(script, data=readings)   # ONLY runnable as a WASM component;
                                                    # WIT world = {} + render sink
```

`Code[T]` is now a LANGUAGE.md construct (§5.23: staged code with resident-compiler
admission and sandboxed interpretation). The *foreign* instantiations used here
(`Code[js]`, `Code[python]`) add one membrane rule on top: foreign staged code is never
admitted by Sema's own compiler — it runs only through the governed component tier above
(WASM + WIT capabilities), and it never re-enters Sema as executable, only as data.

**Rejected alternatives:** V8-everywhere (tens of MB + heavyweight build on embedded targets); Boa (incomplete vs test262); Node-as-required-runtime (kills the on-device story); shipping JS support without the component tier (recreates the Deno `--allow-run` class of sandbox escape documented in [./research/08-policy-governance.md](./research/08-policy-governance.md)).

---

## 6. The data plane: Arrow + DLPack + serde, with recorded regimes

**Decision: zero-copy is a language semantic, not a library.**

| Data shape | Mechanism | Copy? | Notes |
|---|---|---|---|
| Tabular / records / streams | **Arrow C Data Interface** (`ArrowSchema`/`ArrowArray`/`ArrowArrayStream`); PyCapsule dunders on Python side; Arrow JS on Node side | zero-copy | via nanoarrow/pyo3-arrow-class bindings, <1 MB dependency footprint — pyarrow's ~100 MB is not required ([./research/07-interop.md](./research/07-interop.md) §3) |
| Tensors / embeddings | **DLPack** (`__dlpack__` exported by Sema values) | zero-copy incl. device memory | NumPy/PyTorch/JAX/CuPy interchange free; embeddings cross as int8/f16 matryoshka-truncated vectors per the runtime's cache layout ([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §4.2) |
| Small structured messages / config | serde (JSON/MessagePack) | copy | explicitly a copy boundary; used for control plane, diagnostics, WIT records |
| Process boundary (`python.isolated`, `node.host`) | Arrow IPC | copy-on-write stream | the only transport for isolated/governed workers |

**Boundary rule with teeth:** small graph-shaped values cross by serialization; large flat values cross by Arrow/DLPack handle; nothing crosses implicitly copied. The **runtime knowledge graph records every crossing's regime** (handle vs copy, byte volume, direction, policy decision) — this is what makes cross-language provenance debuggable and feeds `sema top`'s "why is this slow" story (BRIEF §3.9, §4; [./research/07-interop.md](./research/07-interop.md) Implications #5).

**Streams across the membranes (LANGUAGE §5.25).** A `Stream[T]` maps to the natural lazy
protocol on each side, element-wise and pull-driven: a Python generator/iterator or an
`ArrowArrayStream` inbound becomes a `Stream[T]` whose pulls step the foreign iterator
under the bridge's policy envelope (elements enter `untrusted` and validate per element,
like any bridge value); outbound, a Sema stream exports as a Python iterator / JS async
iterable whose `next` is a governed pull — backpressure is the bounded queue on the Sema
side, so the bounded-memory law survives the membrane. Bulk element types ride the Arrow
regime above (record batches), the same framing the service transport uses Sema-to-Sema
(RUNTIME §8.2). Foreign code never sees credits, chunking, or reassembly — the unit
doctrine holds across languages: types carry meaning, the data plane carries bytes.

---

## 7. Type mapping: what survives the boundary, what degrades

The load-bearing table set of this document. Sema's semantic types carry machinery (embeddings, taint, graded truth, contracts, distribution profiles) that foreign type systems cannot express. The rule (Principle 4): **every degradation is named, typed, and policy-gated; nothing degrades silently.** Exporting a value to a foreign runtime crosses the membrane as an `ffi.call` effect instance (`ffi.call("py")`, `ffi.call("js")`) that `policy` can deny, and the crossing carries the value's trust label.

### 7.1 Sema ↔ Python

| Sema type | → Python as | Survives | Degrades / lost | ← Python back |
|---|---|---|---|---|
| `Int`, `Float`, `Bool` | `int`, `float`, `bool` | value | — | lossless |
| `Str` (embedding-carrying) | `str` + optional `sema.Text` wrapper | exact text; embedding **on demand** via wrapper's `__dlpack__` | plain-`str` export drops the cached embedding (recomputed on re-entry via content-hash cache — cheap, [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §4) | re-interned by content hash; embedding cache hit if seen before |
| `Tensor` / `Embedding` | DLPack capsule (`torch.from_dlpack` free) | data, device residency, dtype | provenance edge (recorded SMG-side only) | zero-copy re-import |
| `Table` / record streams | Arrow (PyCapsule) → polars/pandas/duckdb | schema + data, zero-copy | column-level semantic descriptors (kept SMG-side) | Arrow import, schema re-validated |
| Contract-typed value (`T with contract C`) | validated plain value + generated `.pyi` type; optionally a pydantic-model projection of `C` | structure, ranges re-checked **at re-entry** | continuous enforcement inside Python (Python can mutate freely) | **re-validated at the boundary**; violation = typed `ContractViolation`, blame = the Python frame ([./research/09-verification-testing.md](./research/09-verification-testing.md) blame spine) |
| Graded truth (`~=` result, `semantics()` verdict) | `sema.Graded` — the lowering of `Sim` (score, judge id, calibration) plus the site's `(τ, α)` (LANGUAGE.md §3.3): `float` score + `bool` decision at τ + evidence dict | score + decision + evidence | *gradedness in control flow*: Python `if` collapses it; the evidence dict is advisory there | re-imported as plain float — never re-becomes a verdict without re-judging |
| `Text<untrusted>` (tainted model output) | **blocked by default.** Export requires either endorsement (contract/verifier) or an explicit policy grant on the `ffi.call` instance for `untrusted` values; then arrives as `sema.Untrusted(str)` wrapper | the wrapper, if the host cooperates | **the guarantee.** Python cannot enforce non-executability; the wrapper is advisory | anything returning from Python re-enters as `Text<untrusted>` (Python is itself a taint source per [./research/08-policy-governance.md](./research/08-policy-governance.md)) |
| `Code[T]` (generated, unexecuted) | not exportable as executable; exportable as `str` only under the same untrusted-export policy grant | — | executability typestate (INTEROP-level, §5.2 note) | never — code re-entering is data |
| `simulate` function handle | async callable returning awaitable + evidence | call surface, batching (scheduler-side) | policy context must be re-established per call; Python caller cannot widen it | n/a |
| Capability / policy object | **never crosses** | — | by design: capabilities are unforgeable references; leaving the runtime would forge ambient authority | n/a |
| Distribution profile (`monitor` baseline) | read-only summary dict (sketch quantiles) | inspection | mergeability, alarm semantics | n/a |
| Exception (`SemanticsViolation` etc.) | typed Python exception subclass with evidence payload (predicate, judge+version, score vs threshold, counterexample — [./research/12-syntax-dx.md](./research/12-syntax-dx.md) §3.3) | full diagnostic | catchability semantics map 1:1 | Python exceptions cross as `ForeignError` with traceback attached to the SMG |

### 7.2 Sema ↔ TypeScript / WIT

| Sema type | → TS as (generated `.d.ts`) | Survives | Degrades / lost | WIT (component tier) |
|---|---|---|---|---|
| scalars, `Str` | `number`/`bigint`/`boolean`/`string` | value | embedding cache (as §7.1) | `s64`/`f64`/`bool`/`string` |
| `Tensor`/`Embedding` | `ArrayBuffer` view + shape/dtype descriptor | data | device residency (JS host is CPU-side) | `list<u8>` + record descriptor (copy) |
| `Table` | Arrow JS `Table` | zero-copy in Node addon | — | Arrow IPC bytes (copy) |
| Contract-typed value | **branded type** `T & { __contract: "C" }` + runtime re-validation at re-entry | static shape in editor; re-entry check | in-JS enforcement | WIT record; contract re-checked host-side |
| Graded truth | `{ ok: boolean; score: number; evidence: Evidence }` | all fields | control-flow gradedness | same record |
| `Text<untrusted>` | blocked by default; else `Untrusted<string>` branded type | brand (advisory) | enforcement | *stronger than Python*: in the component tier the taint rule is structural — untrusted text simply has no import to flow into |
| `simulate` handle | `(args) => Promise<Result>` with evidence in the resolved type | call surface | policy widening impossible from JS | exported WIT function |
| Capabilities | never cross | — | by design | **WIT imports ARE the capabilities** — the one boundary where Sema's policy model survives intact |

**Two consequences worth stating plainly.** (a) The **component tier is the only boundary with no degradation row for policy** — which is exactly why it is the mandatory tier for generated code (§5.2). (b) Contract re-validation at re-entry makes the boundary a **membrane**: Sema never trusts what comes back, so foreign mutation cannot launder a contract violation into checked code — this is the interop face of the verification doc's blame-carrying boundary contracts ([./research/09-verification-testing.md](./research/09-verification-testing.md)).

---

## 8. The `native`/`ported` pipeline: bind vs translate

### 8.1 Split the keyword — a deliberate divergence from the brief

BRIEF §3.7 uses one keyword, `native`, for two different operations: C-ABI binding and LLM-assisted translation. The syntax research recommends splitting them: Java's `native` means "implemented outside the language" — 30 years of exactly the binding meaning — and stretching it to cover translation muddies both ([./research/12-syntax-dx.md](./research/12-syntax-dx.md) §2.3). **Decision: `native` = bind (C ABI / embedded engine); `ported` = toolchain-deterministic translation into Sema.** The surface naming is fixed in LANGUAGE.md (D9: `ported`); the *semantics split* is decided here.

### 8.2 The decision tree (compiled into the toolchain, not left to users)

Adopted from [./research/07-interop.md](./research/07-interop.md) §5.e; the compiler executes it, the user can only tighten it:

```
native import X          # or: ported import X (forces translation intent)
│
├─ X is C/C++/Rust with a stable C ABI (BLAS, SQLite, llama.cpp, tokenizers…)
│    → BIND. bindgen-class extern generation from headers; policy-scoped
│      capability wrapper; precompiled + checksummed artifacts only
│      (rustler_precompiled pattern). NEVER translate mature C.
│
├─ X is Python source
│    ├─ ecosystem-dependent (imports numpy/torch/requests…)
│    │    → BIND via embedded CPython (§4.2). Translation would sever the
│    │      ecosystem — the exact thing BRIEF §5 forbids.
│    └─ self-contained algorithmic code (ideally with tests)
│         → PORT: the translation pipeline (§8.3). A missing or failed
│           admission gate is a typed error; binding requires an explicit
│           `native` declaration rather than an execution-regime fallback.
│
├─ X is TypeScript/JS source
│    ├─ npm-ecosystem-dependent → BIND (component or Node-host tier, §5.2)
│    └─ self-contained → PORT (same pipeline)
│
└─ X is a WASM component with WIT
     → BIND natively; WIT types map mechanically onto Sema contracts.
```

The rule the tree encodes — **binding preserves ecosystems, translation preserves guarantees** — is the distilled reading of every case study: Mojo's imitation stalled, GraalPy's reimplementation stalled, HPy's new ABI stalled; PyO3's bind-and-embed, Rustler's bind-with-discipline, and Gleam's dual-target-with-externals won their niches ([./research/07-interop.md](./research/07-interop.md) §5.e).

### 8.3 The `ported` translation pipeline: LLM-assisted, toolchain-deterministic

Translation is a **comptime effect** executed by the compiler's IR-interpreter stage, content-hash-cached and reproducible — the Mojo-derived "no AI in the compiler core" architecture ([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §2.1, Implications #2). This is how BRIEF §3.7's "toolchain-deterministic, not on-the-fly codegen" posture becomes an architectural property:

1. **Candidate generation.** Translation model emits Sema under **grammar-constrained decoding** (the shipped PEG/GBNF grammar guarantees syntactic validity — [./research/12-syntax-dx.md](./research/12-syntax-dx.md) §6) and, where available, **type-constrained decoding** so candidates are well-typed by construction ([ETH PLDI'25 line](https://arxiv.org/abs/2504.09246), per [./research/04-ai-native-languages.md](./research/04-ai-native-languages.md)).
2. **Deterministic verification gauntlet** (no LLM judgment on the acceptance path — the self-repair evidence in [./research/10-self-healing-drift.md](./research/10-self-healing-drift.md) bans it):
   a. compiles + typechecks + completeness check (no holes/stub bodies);
   b. **differential execution** vs the original running under embedded CPython/JS-engine, on original tests plus inputs synthesized by the default-on `assure` verification pipeline (edge-case-seeking, per [./research/09-verification-testing.md](./research/09-verification-testing.md); LANGUAGE.md D6 retired the opt-in `testable` keyword);
   c. contract conformance for any contracts declared at the import site;
   d. mutation-adequacy sampling on the synthesized suite so weak tests cannot launder a wrong translation (EvalPlus lesson, [./research/09-verification-testing.md](./research/09-verification-testing.md)).
3. **Content-addressed caching.** The accepted translation artifact is written to the lockfile keyed by `hash(source) × hash(translator model+prompt+seed) × hash(grammar+toolchain version)`. Rebuilds replay the artifact; the model is never consulted again unless an input hash changes. CI without model access builds from the lockfile bit-for-bit.
4. **Failure is terminal for the port.** Any gauntlet failure returns a typed
   diagnostic naming the failing stage and counterexample. The runtime does not
   silently switch to BIND: choosing the live foreign implementation requires an
   explicit `native`/`bridge` declaration. A translation that cannot be proven
   equivalent does not ship — anything weaker recreates the LLM-laziness failure
   mode the language exists to kill ([./research/07-interop.md](./research/07-interop.md) Implications #7).
5. **Byproduct:** every verified Python↔Sema translation pair is MultiPL-T-grade training/few-shot data for the LLM-fluency pipeline ([./research/12-syntax-dx.md](./research/12-syntax-dx.md) §6) — the porting toolchain feeds the docs-as-spec corpus mechanically.

```python
# canonical syntax per LANGUAGE.md
native import "sqlite3.h" as sql          # BIND: C ABI, capability-wrapped
native import numpy as np                 # BIND: embedded CPython (ecosystem)
ported import "./legacy/dedupe.py" as dedupe  # PORT: translated, gauntlet-verified,
                                              # pinned in sema.lock; fails typed if
                                              # verification/admission is unavailable
```

**Rejected alternatives:** runtime/on-the-fly translation (violates BRIEF §3.7 and the determinism posture); trust-the-model translation without differential gates (Olausson/Huang self-repair evidence, [./research/10-self-healing-drift.md](./research/10-self-healing-drift.md)); translating NumPy-class ecosystem code (severs the ecosystem; forbidden by BRIEF §5 itself).

---

## 9. Packaging and distribution

### 9.1 Artifacts

| Channel | Artifact | Mechanism |
|---|---|---|
| `pip install sema` / `uv add sema` | wheels per §4.1 matrix | maturin + CI matrix; `.pyi` stubs bundled |
| `npm i @sema/core` | per-platform packages + WASM fallback | napi-rs v3 CLI publish pipeline; `.d.ts` bundled |
| `curl -fsSL sema.dev/install \| sh`, brew, `pipx`, `npm -g` | **one static Rust binary** (`sema`: compiler, runtime, package manager, LSP, `sema top`) | the uv distribution playbook — parasitize every ecosystem's installer ([./research/07-interop.md](./research/07-interop.md) §1.6) |
| Sema packages | content-addressed archives in the governed registry | §9.2 |

### 9.2 Distribution discipline IS governance

The npm failure catalog (left-pad mutability; Shai-Hulud: install-scripts + ambient authority ⇒ a self-replicating worm across 700+ packages — [Unit 42](https://unit42.paloaltonetworks.com/npm-supply-chain-attack/), [./research/12-syntax-dx.md](./research/12-syntax-dx.md) §5.3) fixes the requirements:

1. **No install-time script execution, ever.** Installation is pure data movement; any build step runs capability-confined under the same `policy` machinery as user code.
2. **Precompiled, CI-provenance, checksummed artifacts as the only default install path** — the rustler_precompiled pattern promoted from community convention to enforced registry policy ([./research/07-interop.md](./research/07-interop.md) §4.3, Implications #8); Sigstore-style keyless provenance per [./research/08-policy-governance.md](./research/08-policy-governance.md).
3. **Immutable, content-addressed registry** (left-pad structurally impossible).
4. **Per-package capability manifests** enforced by the runtime loader — a transitive dep that suddenly wants `code.exec` fails loudly at resolution time. This includes **foreign payloads**: a Sema package embedding Python deps or C binaries declares them; `native`-bound artifacts carry their checksums in `sema.lock` next to `ported` translation hashes. One lockfile pins the whole polyglot closure.

Details of manifest semantics live in the governance doc ([./research/08-policy-governance.md](./research/08-policy-governance.md)); INTEROP.md's contribution is that **bridge artifacts and foreign binaries are inside the governance perimeter, not exceptions to it**.

---

## 10. Sequencing: what Mojo, Julia, Gleam, and uv dictate

The case-study evidence composes into an ordering, not just a warning list ([./research/07-interop.md](./research/07-interop.md) §4, [./research/12-syntax-dx.md](./research/12-syntax-dx.md) §7):

| Evidence | Rule it fixes |
|---|---|
| **uv/Ruff**: Rust tools conquered Python from inside, >10% of PyPI traffic, without asking anyone to write Rust | **Phase 0 ships libraries, not a language — but only the honest subset (§10.1)**: `pip install sema` / `npm i @sema/core` exposing semantic equality (`~=`), the resident-model scheduler, journal/replay, and structured diagnostics to *existing* Python/TS code. Earn daily-driver trust first. |
| **Mojo**: superset promise broken publicly; closed compiler froze evangelism ~3 years; near-zero job-market adoption | Never promise "your Python runs unmodified" — promise "your Python *imports* unmodified". Compiler and bridges open-source from the first public release. |
| **Julia**: excellent bridge, wrong deployment shape (JIT warmup, not embeddable, 14 community bridge repos) | Sema must be embeddable as a dumb shared library with zero warmup; **exactly one blessed bridge per ecosystem, shipped by the core team**. |
| **Gleam**: dual-target in the compiler from v0.34 → 2nd most-admired language; the *secondary* target (JS) became the more-used one | `py-wheel` and `npm` are first-class compiler targets in v0.1, sharing one C-ABI core — not post-1.0 additions. Expect the bridge you predict least to carry adoption. |
| **CoffeeScript/absorbability**: thin-delta languages get annexed by their host | The bridge libraries must funnel toward the four things Python cannot absorb (confinement, compile-time test synthesis, parallel resident-model scheduling, distribution capture) — the library is the wedge, the language is the payoff. |

### 10.1 Phase 0 scope: what a library can promise without lying

An earlier draft of this section put "contracts and policy" in the Phase-0 pip library. That contradicts the corpus's own founding argument: VISION V1 rests on the demonstrated fact that library-level enforcement is bypassable by construction — a decorator-style contract never blocks execution (the wrapped call runs anyway), and no policy surface is even *expressible* at library level ([VISION §1.3, V1](./VISION.md); [04 §5](./research/04-ai-native-languages.md); confinement needs runtime-granted authority, [Dennis & Van Horn 1966](https://doi.org/10.1145/365230.365252)). Shipping advisory contracts as Sema's first brand contact would make the first impression the exact failure mode the language exists to kill; and to the extent a library version *were* good enough, it would be evidence Python can absorb the feature — the CoffeeScript trap in the row above. **Decision (recorded here and owed to the roadmap): the Phase-0 wedge contains only capabilities that are runtime-bound and honest without language enforcement:**

- **embedding-native values and `~=`** — value + runtime batching/interning are library-deliverable; the compiler-visible optimizations (hoisting, pre-embedding literals) remain the language-only delta ([VISION §3 `~=` row](./VISION.md));
- **the resident-model scheduler** — pinned artifacts, batching, warmup; pure runtime value;
- **journal/replay and structured diagnostics** — the same JSON surface the LSP and self-healer consume (§3);
- **explicitly excluded: contracts and `policy`.** If a validation helper ships at all in Phase 0, it is named and documented as *advisory* (a linter-grade aid, not a guarantee), with the docs stating that enforcement — failed values that cannot flow onward, capability confinement — arrives only with the language. The wedge demonstrates the runtime; the *absence* of enforcement in the library is itself the pitch for the language.

### 10.2 Maintenance budget: the bridge/engine bill, costed

This document, plus the runtime doc, commits a pre-implementation project to a large recurring surface: the PyO3 wheel matrix (abi3 + 3.14t + abi3t × ~3 OS × 2 arch ≈ **12–18 CI wheel jobs** per release), napi-rs per-platform npm packages + a WASM fallback (≈ **6–8 publish artifacts**), embedded dlopen'd CPython with uv provisioning, and (v0.2) ComponentizeJS/StarlingMonkey, deno_core, rquickjs, and an out-of-process Node host — on top of the runtime doc's five inference engines and an MLIR dialect pinned to an unstable C++ API ([./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §2, §6). The cited precedents each maintain a *fraction* of this: Polars is essentially one core + two shells; Gleam is one compiler + two targets. Uncosted, this is the same N-bridge complexity explosion this document criticizes in Julia's 14 community bridge repos ([./research/07-interop.md](./research/07-interop.md) §4.2). Budget rules, in adoption-leverage order:

| Rank | Surface | Leverage | v0.1 verdict |
|---|---|---|---|
| 1 | `py-wheel` (PyO3/maturin) | the wedge ecosystem; non-negotiable | **ship** |
| 2 | `npm` addon (napi-rs core packages) | second wedge; D2's dual-target evidence | **ship** (defer the WASM fallback package to v0.2 if CI budget forces a cut — StackBlitz-class environments are not the beachhead) |
| 3 | embedded CPython (`python.inline`) | `import torch` is the value of Python | **ship** |
| 4 | WASM component tier (ComponentizeJS/StarlingMonkey) | the only policy-exact JS substrate; gates generated-JS | v0.2 as planned |
| 5 | out-of-process Node host (`node.host`) | full npm compat with near-zero engine maintenance (it *is* Node) | v0.2; this is the stopgap that makes #6 deferrable |
| 6 | deno_core, rquickjs trusted tiers | JIT speed / embedded footprint for a minority use case | **adoption-gated**: not built until demand is demonstrated post-v0.2; the Node host covers the need meanwhile |
| — | inference engines | costed in the runtime doc; this doc's dependency is only "≥1 local engine behind the scheduler ABI" | llama.cpp-class first; additional engines (ort, MLX, ExecuTorch) are the runtime doc's cut list, not interop's |

**Rule for accepting a new engine/bridge:** a new surface enters only when (a) it sits behind an existing narrow waist (`libsema` C ABI or the engine ABI) with zero logic in the shell (Principle 1), (b) a named maintainer owns its CI lane, and (c) removal is possible without a major version (feature-flagged, not load-bearing). Anything failing (a) is rejected outright — that is how the count stays at *one blessed bridge per ecosystem* instead of Julia's fourteen.

This budget, staffing implications, and per-phase negatives/risks belong in [ROADMAP.md](./ROADMAP.md), which tracks them as its open question §11 item 5 (per [BRIEF §8 item 3](./BRIEF.md) — "negatives/risks of each choice"). Until ROADMAP incorporates them, this section is the binding cut list.

**Phased rollout decision:**
- **Phase 0 (pre-language):** `sema-rt` Python/npm libraries scoped per §10.1 (`~=`/embeddings, resident-model scheduler, journal/replay, diagnostics; **no contracts/policy**) + the static `sema` binary. Validates the C ABI and the data plane with zero language risk and zero advisory-guarantee risk.
- **Phase 1 (language v0.1):** `bin`, `dylib`, `py-wheel`, `npm` targets; `native` bind path (C ABI + embedded CPython inline mode); governed registry MVP (no scripts, checksums, content-addressing).
- **Phase 2 (v0.2):** `wasm-component` target + governed JS tier (mandatory for generated code); `python.isolated` mode; `ported` pipeline with full gauntlet; capability manifests enforced at resolution.
- **Phase 3 (v0.3+):** `embedded` profile (ExecuTorch/GGML engine per [./research/06-runtime-substrate.md](./research/06-runtime-substrate.md) §6); `bun:ffi` fast path if stabilized; abi3t-only wheel consolidation.

---

## Decision record

| # | Decision | Rationale (evidence) | Rejected alternatives |
|---|---|---|---|
| D1 | One Rust core behind a versioned `libsema` C ABI; thin generated shells with zero logic | Polars-proven; N ecosystems ≠ N implementations ([07 §5.0](./research/07-interop.md)) | logic-bearing per-ecosystem ports; gRPC/IPC-first substrate |
| D2 | Bridge artifacts (`py-wheel`, `npm`) are first-class compiler targets from v0.1 | Gleam dual-target evidence ([07 §4.5](./research/07-interop.md)) | bridges as post-1.0 add-ons |
| D3 | Python→Sema currently ships only as a GIL-bound CPython 3.12 candidate; thread-safe ownership and a qualified 3.14t/abi3t matrix are blockers | Current `unsendable`/`Rc` implementation; future PEP 779/803 target ([07 §1.2–1.3](./research/07-interop.md)) | unsafely declaring `gil_used=false`; claiming unbuilt ABI matrices |
| D4 | Sema→Python: embed libpython via dlopen; uv-provisioned pinned interpreters; GIL as a scheduler semaphore visible in `sema top` | reimplementation wall (GraalPy/HPy/Mojo, [07 §4](./research/07-interop.md)); Julia linking hell ([07 §4.2](./research/07-interop.md)) | reimplementing Python; static linking; sub-interpreters as isolation |
| D5 | Two Python modes: `python.inline` (trusted, best-effort confinement, documented) and `python.isolated` (out-of-process, capability-exact, mandatory for generated/policy-critical code) — **explicitly weakening the brief's "as if native" to ergonomics-only** | PEP 734 isolation warning; process-level confinement reality ([07 §5.c](./research/07-interop.md)) | pretending in-process confinement holds; isolated-only (kills ergonomics/perf) |
| D6 | JS→Sema via one napi-rs Node-API addon (Node/Bun/Deno) + WASM fallback; generated `.d.ts` | Bun/Deno run Node-API; napi-rs v3 pipeline ([07 §2.1](./research/07-interop.md)) | per-runtime bridges; `bun:ffi` primary (experimental per Bun docs) |
| D7 | Sema→JS: WASM Component tier mandatory for generated code (WIT imports = capabilities); deno_core/rquickjs for trusted code; `node.host` out-of-process for npm-native needs | only substrate matching `policy` ([07 §2.2](./research/07-interop.md)); Deno `--allow-run` escape class ([08](./research/08-policy-governance.md)) | V8-everywhere; in-process Node emulation; single-tier JS |
| D8 | Data plane: Arrow C Data (records) + DLPack (tensors/embeddings) + serde (small copies); crossing regime recorded in the knowledge graph | zero-copy standards adoption ([07 §3](./research/07-interop.md)); BRIEF §3.9 provenance | pickle/JSON-everything; pyarrow hard dependency |
| D9 | Boundary is a membrane: contracts re-validated at re-entry; `Text<untrusted>` blocked from export by default; capabilities never cross; every degradation named in the type-mapping tables | blame-sound boundaries ([09](./research/09-verification-testing.md)); taint discipline ([08](./research/08-policy-governance.md)) | trusting returning values; silent semantic-type decay |
| D10 | Split BRIEF §3.7's `native` into `native` (bind) + `ported` (translate); compiler executes the bind-vs-translate decision tree | Java `native` precedent ([12 §2.3](./research/12-syntax-dx.md)); "binding preserves ecosystems, translation preserves guarantees" ([07 §5.e](./research/07-interop.md)) | one overloaded keyword; user-chosen translation of ecosystem code |
| D11 | `ported` = comptime effect: grammar/type-constrained generation → deterministic differential gauntlet → content-addressed lockfile artifact; absent/failed admission is typed and terminal, while binding is an explicit `native` choice | Mojo comptime architecture ([06 §2](./research/06-runtime-substrate.md)); self-repair-needs-external-feedback evidence ([10](./research/10-self-healing-drift.md)); EvalPlus weak-suite laundering ([09](./research/09-verification-testing.md)) | on-the-fly translation; LLM-judged acceptance; uncached translation; silent bind fallback |
| D12 | Distribution: no install scripts, content-addressed registry, CI-provenance checksummed prebuilt artifacts only, per-package capability manifests covering foreign payloads; one lockfile pins the polyglot closure | Shai-Hulud root cause ([12 §5.3](./research/12-syntax-dx.md)); rustler_precompiled ([07 §4.3](./research/07-interop.md)) | npm-style lifecycle scripts; source-build default; manifests advisory-only |
| D13 | Sequencing: Phase 0 libraries-first (uv wedge) → Phase 1 py-wheel+npm targets → Phase 2 component tier + `ported` + isolation → Phase 3 embedded | uv/Mojo/Julia/Gleam case studies ([07 §4](./research/07-interop.md), [12 §7](./research/12-syntax-dx.md)) | language-first launch; all-bridges-at-once |
| D14 | Phase-0 libraries carry only runtime-bound honest capabilities (`~=`/embeddings, scheduler, journal/replay, diagnostics); contracts/policy excluded or explicitly advisory-labeled, with enforcement arriving only with the language | library enforcement is bypassable by construction — advisory decorator-style contracts ([VISION V1](./VISION.md); [04 §5](./research/04-ai-native-languages.md); enforced original: [Meyer 1992](https://doi.org/10.1109/2.161279)); absorbability trap ([12 §7](./research/12-syntax-dx.md)) | advisory contracts/policy as first brand contact; full-surface library (proves Python can absorb it) |
| D15 | Bridge/engine maintenance budget with a binding v0.1 cut list: py-wheel + npm core + embedded CPython ship; WASM-fallback deferrable; deno_core/rquickjs adoption-gated behind the out-of-process Node host; new surfaces admitted only behind an existing narrow waist with a named CI-lane owner | Julia's 14-bridge sprawl ([07 §4.2](./research/07-interop.md)); Polars/Gleam maintain a fraction of the drafted surface ([07 §5.0, §4.5](./research/07-interop.md)) | uncosted all-surfaces-at-once commitment; community-owned bridges |
| D16 | Bridge authoring defaults to normal native files plus Sema `bridge` membranes; inline foreign blocks are small adapter glue; optional double-extension `*.sema.py`/`*.sema.ts` files stay secondary | Adoption depends on preserving host-language editors, linters, package managers, and framework layout, while Sema needs a typed membrane for contracts, semantics, policy, diagnostics, and re-validation | Default mixed-language `.sema` files; branded `.semapy`/`.semats` primary extensions; raw C++ ABI as a stable binding surface |

---

## Open questions

1. **Free-threading adoption slope.** How fast does the `t`-build share grow? Determines how long the GIL-executor-pool path remains the default and when the abi3t-only wheel consolidation lands ([07 §1.1](./research/07-interop.md)). Instrument: telemetry-free proxy via wheel-download splits.
2. **In-process Python confinement ceiling.** How much of the policy surface can `python.inline` honestly enforce (import hooks + audit hooks + Landlock backstop) before `python.isolated` must become the default posture for *all* third-party Python — and what is the measured Arrow-IPC overhead that decision trades against? Needs a prototype benchmark in the design phase.
3. **WASI 0.3 guest maturity for the governed JS tier on embedded targets.** StarlingMonkey (engine-in-WASM) overhead is acceptable on servers; is it viable on the robotics profile, or does the embedded target need rquickjs-with-Landlock as its governed tier instead ([07 §2.2](./research/07-interop.md))?
4. **`ported` gauntlet thresholds.** What differential-test sample size and mutation-adequacy score gate acceptance without making `ported import` minutes-slow? Interacts with [09](./research/09-verification-testing.md)'s open mutation-budget question; needs the same prototype.
5. **Type-constrained decoding for Sema generation.** Grammar-level constraint is shipped art; extending constrained decoding to Sema's contract layer for `ported` candidates is open research ([12 open questions](./research/12-syntax-dx.md)) — how much gauntlet rejection rate does it actually remove?
6. **Graded-truth projection.** Is `{ok, score, evidence}` the right foreign projection of graded verdicts, or should the Python/TS SDKs ship a `Graded` type that *refuses* implicit boolification (forcing `.at_threshold(α)`)? Leans on the guarantee-map theory doc ([05](./research/05-pl-theory-guarantees.md)); affects SDK API freeze.
7. **`bun:ffi` and Bun stabilization.** Revisit a direct C-ABI fast path if Bun promotes `bun:ffi` from experimental ([07 §2.1](./research/07-interop.md)).
8. **Registry economics for polyglot manifests.** Who runs capability verification for foreign payloads (Python wheels, C binaries) inside Sema packages — registry-side static analysis is exact for pure Sema but heuristic for foreign code ([08 open questions](./research/08-policy-governance.md)).
9. **Maintenance-budget calibration.** §10.2's CI-job estimates and cut list are pre-implementation guesses; they need validation against actual CI wall-clock/cost once the `libsema` skeleton exists, plus a staffing model (maintainers per lane) in ROADMAP.md before any v0.2 surface (component tier, Node host) is green-lit.
10. **Bridge syntax user testing.** Validate whether users prefer `bridge python.inline ... from ...` over `native python ... exposes ...`, and whether double-extension files are worth the extra tooling rules. The default remains normal native files plus `.sema` bridge declarations until user testing says otherwise.
