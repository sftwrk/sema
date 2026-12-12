# The Sema verdict

> **Release verdict (2026-07-13): NO-SHIP.** Sema is a substantial development
> preview, not a production release. The conformance inventory has 2 shipping,
> 55 partial, and 2 planned language rows; the scientific inventory has no
> shipping rows. Cargo-deny and OSV are green, and the full 598-row non-Rust
> dependency ledger now has zero review debt and zero blockers; exact artifact
> evidence remains scoped and fail-closed for redistribution. Independent
> review approved the current sensitive source inventory, and the complete
> local release-security gate passes all three Cargo graphs and all 11 locks.
> The current isolated arm64 release artifact (`800de46ab70e…`) passes all 35
> packaged example projects, and the strict scientific release gate passes
> under exact CPython 3.12.12 with pinned PyTorch 2.12.1, NumPy 2.4.6,
> SciPy 1.17.1, and SymPy 1.14.0. These are strong bounded gates, not broad
> scientific shipping evidence: 273/275 proposed-profile rows remain blocked.
> The fifth retained complete v2 performance matrix fails one of 5 fixed gates
> and 2 of 14 preserved budgets; it is not regraded. Active policy v3 now uses
> workload-appropriate throughput, signed-latency, endpoint, and A/A-noise gates
> from a sealed ten-lane runner, but both recorded controlled-host preflights
> were correctly `INVALID`, so qualification remains at 0/2 complete cold-start matrices.
> Generated references are drift-free and the current docs build has 110 pages.
> Publication and supported-platform matrices are also incomplete. The binding evidence and stop-ship list are
> in [PRODUCTION-READINESS.md](./PRODUCTION-READINESS.md).

Sema is designed as a general-purpose neurosymbolic programming language —
statistical (neural) inference and formal (symbolic) reasoning as native peers,
in a language you write ordinary software in (unlike the logic-DSL neurosymbolic
languages Scallop/DeepProbLog). See [NEUROSYMBOLIC.md](./NEUROSYMBOLIC.md). And
the repository is **batteries-included**: it contains an SDK written in Sema ([sdk/](../sdk/)),
a candidate model catalog plus an explicitly incomplete immutable native-text
manifest, a package manager (`sema add name==version`, uv-wrapped)
that exposes supported Python packages — including classes — through a generic
persistent worker, plus source installers and local candidate distributions
`sema-lang`, `sema-lang-sdk`, and `sema-lang-native`
([INSTALL.md](./INSTALL.md)). None is reserved or published, and cross-platform
lifecycle evidence remains open.

The one-paragraph thesis, and the evidence behind each word.

> **Sema's target is to be fast, memory-safe, correct, concise, and straightforward
> to integrate while reusing existing ecosystems. The evidence below is bounded;
> it does not establish that target across the release matrix yet.**

A language earns adoption on five axes at once. Most languages trade some away.
Sema's bet is that you do not have to. Each axis below has working evidence for
named slices, alongside open release gates.

## 1. Fast — promising workload evidence, release matrix red

The tier-0 runtime is a tree-walking interpreter, yet after an optimization pass
it ran one GraphRAG fixture near **parity with its CPython reference** (index ~7–8 ms vs
~6.5–7.7 ms; query set ~1 ms vs ~1.5 ms — Sema *wins* the query path). Native
n-dimensional tensors push the heavy math (embeddings, projection, matmul) into
Rust/SIMD, and an opt-in **bytecode VM** (`SEMA_VM=1`) already gives ~1.35–1.45×
on one interpreted-compute benchmark. These historical measurements are not a
general Python-parity claim. The latest retained immutable v2 nine-lane,
60-pair/3-warmup matrix (binary `888abffa…`, recorded
2026-07-12T06:33:20Z) remains `FAIL`: fixed gates are 4/5 because event-dense
Standard p95 is +11.98% against `<5%`; preserved budgets are 12/14 because
debug-web p95 is +10.07% against 1.8% and model-seam p95 is +14.55% against
13.3%. DAP, kernel Standard, no-journal, and replay pass their v2 contracts.
This failure is immutable and not regraded. Active v3 (`sha256:d60c66a…`)
replaces unstable short-process percentage tails with signed milliseconds,
grades dense Standard as per-observation/per-effect throughput, adds five
debugger endpoint classes plus an A/A noise lane, and executes ten lanes from a
sealed digest-pinned snapshot. Every attempt is retained under
`.sema/raw-v3/<attempt>/results` with a bound `attempt.json`; qualification
selects the chronological first two complete matrices, never best-of-N. Its
reviewed producer hash is `e97bf5bf…` and runner hash is `7afbb508…`. Both
recorded preflights are `INVALID`; the current host remains in Automatic power
mode with load/core above the 0.10 ceiling, so timing lanes were not started.
Qualification is therefore honestly `PENDING` at 0/2 complete controlled-host
cold-start matrices. Multi-platform evidence and the other release blockers
remain mandatory.
→ [experiments/graphrag/RESULTS.md](../experiments/graphrag/RESULTS.md), [LANGUAGE §5.32, §5.36](./LANGUAGE.md)

## 1b. Robust — bounded recovery and fail-closed evidence

The long-context and tool machinery has explicit handling for several failures
(char-safe truncation, saturating math, and a `catch_unwind` boundary). Named
recoverable cases (bad token estimate, failed window, tool error, step-limit,
call-loop) are
either recovered through an explicit path or surfaced (journal + stderr), and
`SEMA_STRICT=1` turns every recovery into a hard error for tests/CI. Nothing
in this paragraph proves that arbitrary programs cannot panic, exhaust resources,
or encounter dependency failures. Benchmarked against OpenCode/Codex/Claude Code
recovery strategies.
→ [LANGUAGE §5.40](./LANGUAGE.md)

## 2. Memory-safe & scalable — measured, not asserted

Safe Rust prevents broad classes of memory unsafety and data races; it does not
by itself prevent arithmetic overflow, panics, stack exhaustion, or denial of
service. Empirically, one historical gate reports 200k transient allocations at **12.7 MB RSS
(flat)**; an HTTP server shows **0 MB growth over 800 requests**; unbounded
recursion returning a typed error. Reference-counted reclamation avoids tracing-GC
pauses, while latency and memory still require workload and platform gates.
`Rc` reference cycles and remaining resource boundaries are documented gaps.
→ [docs/MEMORY.md](./MEMORY.md)

## 3. Correct — exact evidence for bounded slices

Correctness is the non-negotiable axis. One GraphRAG backend was built twice —
once in Python (reference), once in Sema — to the same spec, and they produce
**bit-identical** results for that fixture (embeddings `max_abs_diff = 0.0`,
identical retrieval and full-text results). Authored parity tests compare the
bytecode VM and tree walker on covered programs, but unsupported bytecode can
fall back to the tree walker. This is bounded regression evidence, not 100%
correctness, a proof of the entire implementation, or proof of Python parity.
→ [experiments/graphrag/parity_check.py](../experiments/graphrag/parity_check.py), [crates/sema-runtime/tests/vm_parity.rs](../crates/sema-runtime/tests/vm_parity.rs)

## 4. Easy to integrate — reuse everything, in both directions

Adoption is won at the boundary, not in the syntax. A Python program uses a Sema
module **today** as if it were a Python library — via an **in-process CPython
extension** (`import sema_lang_native`, embeds the runtime, no subprocess) with a serve-mode
fallback behind the *same* `SemaModule` surface; a **Node/TypeScript napi addon**
(`require('./sema.node')`) gives the same in-process access; and `python.call`
runs supported Python libraries from inside Sema — all three directions have
focused tests. Declarative Python/JavaScript/C bridges execute their real adapters;
an unavailable/unsupported adapter or plain port without an admitted translation
fails typed, and Sema never fabricates a foreign return. JavaScript executes an
exact dependency-free snapshot in a code-generation-disabled realm and rejects
imports, re-exports, asynchronous results, and host-realm escape attempts. The C
slice uses discovery/preparation/execution approvals, an identity-bound direct
macOS CLT or native Linux GCC toolchain, bounded compiler children, and private
verified Unix artifacts that are unlinked after load. Governed and DAP calls reject
before discovery; other Unix source and all Windows C execution fail closed, while signed Unix prebuilt
dependencies remain under the host-loader TCB. Governed foreign-process isolation,
same-UID native isolation, public packaging, ABI breadth, controlled performance,
and clean multi-platform lifecycle evidence remain open. The native candidate
is CPython 3.12-only and GIL-bound: its `SemaProject` is unsendable and the
module does not opt into `gil_used = false`. Thread-safe runtime ownership plus
3.14t/3.15 abi3t qualification are release blockers. Libraries are
swappable and explicit: `import math` (ours)
or `native import python.numpy as math` (theirs) — identical call sites when
compatible, flagged when not.
→ [docs/INTEROP.md](./INTEROP.md), [experiments/interop/](../experiments/interop/)

## 4b. Replace the harness — the machinery is in the language

What every LLM harness bolts on, Sema has natively: **long-stream compaction**
(`stream.fold_file` folds a 2.8M-token book to a 127-token digest at 3.4 MB
RSS — constant memory, any model), **smart defaults + a config layer**
(`sema.toml` tunes models/temperature/compaction; capabilities are a swappable
registry), and **skills + MCP** (load Markdown skills and connect to MCP servers
through one uniform registration path).
And **tool calling is native** (§5.41): a Sema function *is* a tool — the runtime
introspects it, drives the agentic loop over a model-agnostic protocol, and the
tool's effect row still governs it. Provider compatibility remains test-bounded.
**MCP is
first-class** (persistent sessions, §5.42), a **real GGUF model plugs into the
config registry** to drive the loop/compaction (§5.43), and Python libraries are
callable from Sema (§5.44). Broader provider, durability, isolation, replay,
performance, and platform work is still required around these bounded features.
→ [LANGUAGE §5.37–§5.44](./LANGUAGE.md)

## 5. Concise & AI-native — one stack in ~300 lines

The GraphRAG backend — vector store, kNN graph, projection, retrieval,
semantic + full-text search, a query API, and a real local GGUF LLM answer on
the GPU — is ~300 lines across six small modules, versus a multi-file Python
build. Semantics, verification (contracts, effect rows), governance, tensors,
symbolic math, and on-device model inference are *in the language*, not bolted
on. → [examples/graphrag/](../examples/graphrag/), [LANGUAGE §5.30–§5.33](./LANGUAGE.md)

## The through-line

The intended through-line is to be fast **and** safe **and** correct **and**
integrable **and** concise. The current implementation demonstrates that design
on several bounded fixtures, but safety, correctness, and performance are never
"free": they remain properties to measure and verify at every boundary. Sema
earns a production verdict only when the release contract passes, not from this
positioning statement.
