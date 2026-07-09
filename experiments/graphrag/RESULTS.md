# GraphRAG parity experiment — results

Two one-to-one implementations of a GraphRAG backend (vector store + kNN graph +
JL projection + coarse-to-fine retrieval + semantic/full-text search + a query
API), one in **Python** (pure stdlib), one in **Sema**, built to the same
[`SPEC.md`](SPEC.md) and the same 24-paragraph corpus
(`examples/graphrag/corpus.txt`). Both are fully deterministic.

## Correctness / capability parity — ACHIEVED (bit-exact)

`parity_check.py` runs the Sema binary and diffs it against the Python
reference's `parity.json`:

```
embedding[0] max_abs_diff=0.000e+00  OK
embedding[1] max_abs_diff=0.000e+00  OK
embedding[2] max_abs_diff=0.000e+00  OK
query[0] sema=[1, 5, 4]      python=[1, 5, 4]      OK
query[1] sema=[14, 10, 11]   python=[14, 10, 11]   OK
query[2] sema=[14, 4, 17]    python=[14, 4, 17]    OK
query[3] sema=[8, 3, 13]     python=[8, 3, 13]     OK
query[4] sema=[6, 18, 12]    python=[6, 18, 12]    OK
PARITY PASSED
```

Embeddings are **identical to the last bit** (max abs diff 0.0, not just within
tolerance), and all five queries plus every full-text-search term
(`graph→[4,5,9,10,17]`, `cosine→[3,8]`, `quantized→[14,15]`, `metal→[17]`)
return identical results. Two independently-written implementations converge
exactly because the spec fixes the hashing (FNV-1a), tokenization, float loop
orders, and tie-breaking.

| Capability | Python | Sema |
|---|---|---|
| Feature-hash embeddings (D=96) | ✅ | ✅ |
| JL random projection (D→K=32) | ✅ pure loops | ✅ native `matmul` |
| Cosine similarity | ✅ | ✅ |
| Vector store, coarse-to-fine search | ✅ | ✅ |
| kNN similarity graph + 1-hop expansion | ✅ | ✅ |
| Semantic + full-text search | ✅ | ✅ |
| Query API (answer + sources + scores) | ✅ | ✅ |
| HTTP endpoint | (n/a) | ✅ `http.serve` — `/query`, `/search` |
| Real local LLM answer (GGUF, GPU) | via `sema infer` | via `sema infer` |
| Test suite green | ✅ 13 asserts | ✅ Rust `examples_run` |

## Performance (both pure interpreters, no numpy)

Apple M3 Max. Sema built `--release`. Python is CPython 3 stdlib only (no numpy)
so it is an interpreter-vs-interpreter comparison.

| Phase | Python (pure) | Sema (initial) | Sema (optimized) |
|---|---|---|---|
| Index build (embed+project+graph, 24 docs) | ~6.5–7.7 ms | ~17 ms | **~7–8 ms** |
| Query set (5 queries, top-k=3) | ~1.4–1.7 ms | ~3 ms | **~1 ms** |
| Total | ~8–9 ms | ~20 ms | **~8–9 ms** |

**Result: parity reached.** After an optimization pass, the Sema tree-walker
went from ~2× slower to **at parity** with pure CPython — and it **wins the query
path** (~1 ms vs ~1.5 ms). This closes the earlier honest gap.

What moved the needle (each verified to preserve bit-parity):

1. **FxHash symbol table** — variable lookup used std SipHash; swapping in an
   inline FxHash-style hasher for scope frames cut per-lookup cost (the hottest
   tree-walker path). (`crates/sema-runtime/src/env.rs`)
2. **Native stdlib sort** — the kNN graph originally hand-rolled a selection
   sort calling a Sema `better()` comparator ~6,300×. Making the `sort_by_score_desc`
   builtin a stable `(score desc, id asc)` total order (matching the spec's tie
   rule) let the program use the stdlib sort — eliminating those calls.
3. **Vectorized embedding** — `[0.0] * dim` list-repetition (new) instead of a
   96-iteration append loop, and `l2norm` via native tensor ops (one `dot` for
   the norm, one scalar division) instead of interpreted per-element loops.
   Embeddings flow as native tensors end-to-end; `matmul` does the projection.
4. **Namespaced-call fast path** — `math.sqrt(x)` no longer materializes a
   `"math.sqrt"` Builtin string (two allocs + a split) per call; `eval_call`
   dispatches module methods directly.

Deliberately **not** done: shortcutting the math (e.g. `cosine→dot` for
normalized vectors, or computing only half the symmetric kNN matrix) — those
would break the one-to-one comparison and the bit-parity. Parity was reached by
making the *interpreter* faster and using the stdlib properly, not by changing
the algorithm.

Where Sema wins on substance beyond speed: a single self-contained binary (no
Python runtime, no numpy/torch), native n-dimensional tensors with **dimension
safety**, a built-in HTTP server, a real local GGUF inference backend on the
GPU, explicit library imports, and multi-file modularity — the whole stack in
one language, in ~300 lines across 6 small modules.

### The next lever: a bytecode VM

The tree-walker now matches CPython, but the ceiling for *beating* it is a
bytecode VM: compile the AST to a flat instruction stream once, resolve
variables to frame slots (indices, no hashing at all), and dispatch in a tight
loop. That removes the residual per-node match/dispatch overhead and the symbol
table entirely, and it doubles as an interop substrate — a stable bytecode is a
natural interchange/transpilation target. It is a tier-1 effort (a real
compiler + VM), scoped separately; the tree-walker stays as the reference
semantics and test oracle.

## Real LLM, full stack

Retrieval feeds a real local model. Grounding TinyLlama-1.1B (GGUF, Metal GPU)
on the retrieved context via `sema infer`:

> **Q:** how does retrieval augmented generation work
> **Context (retrieved):** "Retrieval augmented generation grounds a language
> model by fetching relevant documents from an external store before decoding."
> **Answer (TinyLlama, GPU):** "Retrieval augmented generation (RAG) is a
> technique … that involves retrieving relevant documents from an external store
> before decoding. This process allows the language model to access and integrate
> external knowledge into its generation process…"

## Language features added / changed for this experiment

- `hash_int(s)` — non-negative FNV-1a as an int (configurable-dim feature hashing).
- `words(s)` — real word tokenizer as a list (the existing `tokens` returns a count).
- `clock.mono_ms()` — real monotonic clock for benchmarking (logical determinism unaffected).
- `http.serve(port, handler)` + `env.var(name)` — the HTTP API endpoint and real-env gating.
- `[x] * n` / `"s" * n` — sequence repetition (also a general perf primitive).
- **Explicit stdlib imports** (§5.35) — `math`/`io`/`http` require `import`;
  effect verbs stay ambient; missing import is a clear error.
- **Perf**: FxHash symbol table, stable `sort_by_score_desc`, namespaced-call
  fast path (all bit-parity-preserving).
- **Artifact dir** moved `out/` → hidden `.sema/journal.jsonl`.

## File layout (multi-file modularity)

```
examples/graphrag/
  corpus.txt                 # 24 shared paragraphs
  src/
    types.sema               # Chunk / Scored / Answer structs
    embed.sema               # embeddings + JL projection  (import math)
    similarity.sema          # cosine + rank               (import math)
    store.sema               # GraphRAG + kNN graph + index (imports the above)
    api.sema                 # JSON + HTTP request handler
    main.sema                # entry point (import io, http; wires modules)
```

Cross-module imports (`from graphrag.similarity import cosine`), shared structs,
and methods that dispatch across module boundaries all work — no monolith.

## How to run

```
# Sema demo (retrieval + FTS + tensor projection), release:
cargo build --release -p sema-cli
./target/release/sema run examples/graphrag

# Sema HTTP API:
SEMA_SERVE=1 ./target/release/sema run examples/graphrag
curl 'http://127.0.0.1:8080/query?q=approximate+nearest+neighbor+graph'
curl 'http://127.0.0.1:8080/search?q=cosine'

# Python reference:
experiments/graphrag/python/.venv/bin/python3 experiments/graphrag/python/test_graphrag.py
experiments/graphrag/python/.venv/bin/python3 experiments/graphrag/python/bench.py

# Cross-language parity gate:
experiments/graphrag/python/.venv/bin/python3 experiments/graphrag/parity_check.py

# Real LLM (needs the candle backend + a model, scripts/get-model.sh):
cargo build --release -p sema-cli --features real-model
./target/release/sema infer --gguf models/tinyllama-1.1b-chat.Q4_K_M.gguf \
  --tokenizer models/tinyllama-tokenizer.json --prompt "..." --max 70
```
