# The Sema verdict

**Sema is the first general-purpose neurosymbolic programming language** —
statistical (neural) inference and formal (symbolic) reasoning as native peers,
in a language you write ordinary software in (unlike the logic-DSL neurosymbolic
languages Scallop/DeepProbLog). See [NEUROSYMBOLIC.md](./NEUROSYMBOLIC.md). And
it is **batteries-included**: it ships an SDK written in Sema ([sdk/](../sdk/)),
a curated small-model bundle, a package manager (`sema add <pypi-pkg>`, uv-wrapped)
that makes the whole PyPI ecosystem usable natively from Sema — classes and all,
via a persistent Python worker — and `pip install sema-lang` / cross-platform
install ([INSTALL.md](./INSTALL.md)).

The one-paragraph thesis, and the evidence behind each word.

> **Sema wins by being fast, memory-safe, correct, and effortless to integrate —
> the cleanest, highest-performance way to write AI/ML systems, in a fraction of
> the lines, while reusing the entire existing ecosystem.**

A language earns adoption on five axes at once. Most languages trade some away.
Sema's bet is that you don't have to — and each axis below is now backed by
working, measured code, not aspiration.

## 1. Fast — at parity with CPython, and climbing

The tier-0 runtime is a tree-walking interpreter, yet after an optimization pass
it runs the GraphRAG backend **at parity with pure CPython** (index ~7–8 ms vs
~6.5–7.7 ms; query set ~1 ms vs ~1.5 ms — Sema *wins* the query path). Native
n-dimensional tensors push the heavy math (embeddings, projection, matmul) into
Rust/SIMD, and an opt-in **bytecode VM** (`SEMA_VM=1`) already gives ~1.35–1.45×
on interpreted compute with a clear path to more.
→ [experiments/graphrag/RESULTS.md](../experiments/graphrag/RESULTS.md), [LANGUAGE §5.32, §5.36](./LANGUAGE.md)

## 1b. Robust — degrade, never crash; surface, never hide

The thing users hate most — a mid-stream error that vaporizes the session — is
designed out. The long-context and tool machinery is crash-proof by construction
(char-safe truncation, saturating math, a `catch_unwind` net), every recoverable
failure (bad token estimate, failed window, tool error, step-limit, call-loop) is
recovered with a safe fallback *and* surfaced (journal + stderr), and
`SEMA_STRICT=1` turns every recovery into a hard error for tests/CI. Nothing
crashes; nothing is hidden. Benchmarked against OpenCode/Codex/Claude Code
recovery strategies (research/PRIOR-ART.md).
→ [LANGUAGE §5.40](./LANGUAGE.md)

## 2. Memory-safe & scalable — measured, not asserted

Pure safe Rust rules out use-after-free, overflows, and data races by
construction. Empirically: 200k transient allocations peak at **12.7 MB RSS
(flat)**; an HTTP server shows **0 MB growth over 800 requests**; unbounded
recursion **errors gracefully, never crashes**. Reclamation is deterministic (no
GC pauses → predictable latency for embedded/robotics). The one honest gap —
`Rc` reference cycles — is documented with its mitigation.
→ [docs/MEMORY.md](./MEMORY.md)

## 3. Correct — 100%, and provably so across implementations

Correctness is the non-negotiable axis. The GraphRAG backend was built twice —
once in Python (reference), once in Sema — to the same spec, and they produce
**bit-identical** results (embeddings `max_abs_diff = 0.0`, identical retrieval
and full-text results). The bytecode VM is held to the same bar: a parity test
asserts it matches the tree-walker on whole programs. Semantics are defined once
(the tree-walker) and everything else — the VM, the optimizations — delegates to
it, so speed never costs correctness.
→ [experiments/graphrag/parity_check.py](../experiments/graphrag/parity_check.py), [crates/sema-runtime/tests/vm_parity.rs](../crates/sema-runtime/tests/vm_parity.rs)

## 4. Easy to integrate — reuse everything, in both directions

Adoption is won at the boundary, not in the syntax. A Python program uses a Sema
module **today** as if it were a Python library — via an **in-process CPython
extension** (`import sema`, embeds the runtime, no subprocess) with a serve-mode
fallback behind the *same* `SemaModule` surface; a **Node/TypeScript napi addon**
(`require('./sema.node')`) gives the same in-process access; and `python.call`
runs Python libraries from inside Sema — all three directions work. Libraries are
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
through one uniform registration path, no new syntax, fully back-compatible).
And **tool calling is native** (§5.41): a Sema function *is* a tool — the runtime
introspects it, drives the agentic loop over a model-agnostic protocol (works on
any open-source model), and the tool's effect row still governs it. **MCP is
first-class** (persistent sessions, §5.42), a **real GGUF model plugs into the
config registry** to drive the loop/compaction (§5.43), and Python libraries are
callable from Sema (§5.44). There is nothing to build *around* the language.
→ [LANGUAGE §5.37–§5.44](./LANGUAGE.md)

## 5. Concise & AI-native — the whole stack in ~300 lines

The GraphRAG backend — vector store, kNN graph, projection, retrieval,
semantic + full-text search, a query API, and a real local GGUF LLM answer on
the GPU — is ~300 lines across six small modules, versus a multi-file Python
build. Semantics, verification (contracts, effect rows), governance, tensors,
symbolic math, and on-device model inference are *in the language*, not bolted
on. → [examples/graphrag/](../examples/graphrag/), [LANGUAGE §5.30–§5.33](./LANGUAGE.md)

## The through-line

Be fast **and** safe **and** correct **and** integrable **and** concise — no
axis sacrificed for another, because the design makes them reinforce rather than
compete: one reference semantics keeps correctness free as speed grows; Rust
gives safety for free; native primitives give performance without leaving the
language; explicit imports make reuse both seamless and legible. That is how a
new language earns its place next to Python and TypeScript rather than beside the
graveyard of technically-superior-but-unadopted ones.
