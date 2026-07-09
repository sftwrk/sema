# 11 — Runtime-Native Semantic Memory

> Research input for Sema requirement §3.9 (semantic runtime memory) of [../BRIEF.md](../BRIEF.md), with direct
> consequences for §3.8 (self-healing), §3.6 (`monitor`), §3.4 (`testable` incrementality), and §6 (toolchain/AST-as-artifact).
> Date: 2026-07-07. Survey window prioritized: 2024–2026, plus the load-bearing older systems (Joern 2014, Adapton 2014, HNSW 2016).

**Question.** What structure lets a language runtime hold — always current, memory-compact, and **LLM-free on the hot
path** — a knowledge graph linking code (AST, call graph, data deps), semantics (descriptors, contracts, embeddings),
and runtime reality (values, traces, error causality, output distributions), such that self-healing, semantic
debugging, drift detection, and refactoring are cheap graph queries rather than ad-hoc archaeology?

**Answer in one line.** Nothing off the shelf does all of it, but every layer has a proven donor: code property graphs
(Joern) for the *shape*, stack graphs + SCIP for *incremental identity*, Salsa for the *update discipline*, usearch +
binary/Matryoshka quantization for *affordable semantics*, and OTel/PROV/Pernosco for *provenance* — while the
agent-memory literature (GraphRAG/HippoRAG/MemGPT/Engram) mostly demonstrates what to keep **out** of the hot path.

---

## 1. Code graphs: what exists and what to steal

### 1.1 Joern code property graphs (CPG)

- [verified] Joern unifies AST + control-flow graph (CFG) + program dependence graph (PDG: control- and data-dependence)
  into one queryable property graph; the same node (e.g. a `METHOD`) participates in all three layers via shared
  identity, and Joern can export AST/CFG/CDG/DDG/PDG/CPG views per method ([Joern export docs](https://docs.joern.io/export/),
  [CPG spec](https://cpg.joern.io/)). The construct originates in Yamaguchi et al., *Modeling and Discovering
  Vulnerabilities with Code Property Graphs*, IEEE S&P 2014 ([paper](https://ieeexplore.ieee.org/document/6956589)).
- [verified] The CPG is built in **layers/overlays**: a base AST layer, then CFG edges (`FLOWS_TO`-style), then
  dependence edges (`REACHING_DEF`/CDG) added as passes over the same node set ([Joern docs](https://docs.joern.io/),
  [overview](https://coderpad.io/blog/development/code-property-graph-oriented-databases-source-code-analysis/)).
- [inference] The key idea to steal is **one node identity, many edge layers**. Sema should not maintain "an AST" and
  "a call graph" and "a semantics table" as separate stores that drift; it should maintain one node space with typed
  edge overlays, where each overlay has its own producer (parser, resolver, dataflow pass, runtime) and its own
  freshness metadata. The mistake to avoid: Joern's CPG is a **batch artifact** (re-run the frontend, get a new CPG);
  it has no incremental story. Sema takes the schema, not the lifecycle.

### 1.2 GitHub stack graphs — incremental name resolution

- [verified] Stack graphs (Creager & van Antwerpen, [arXiv:2211.01224](https://arxiv.org/abs/2211.01224),
  [github/stack-graphs](https://github.com/github/stack-graphs)) turn name resolution into path-finding over a graph
  with symbol/scope stacks. The decisive property: "graph construction and path-finding judgments are
  **file-incremental**: for each source file, we create an isolated subgraph without any knowledge of, or visibility
  into, any other file" — cross-file binding is assembled at query time from per-file partial paths. This is what lets
  GitHub amortize indexing across "thousands of pushes per minute" without whole-program reanalysis.
- [verified] Graph construction is **purely syntactic and declarative**: per-language rules in a
  tree-sitter-graph DSL, no build-system integration required ([GitHub blog](https://github.blog/open-source/introducing-stack-graphs/)).
- [inference] For Sema the transferable invariant is: **every derived subgraph must be attributable to exactly one
  compilation unit**, with cross-unit edges represented as unsaturated "partial paths" resolved lazily. That makes
  edit-time invalidation trivial (drop the file's subgraph, re-derive, keep everything else) and makes the memory graph
  shardable per module. Sema is *better* positioned than GitHub: the compiler owns the real resolver, so Sema gets
  precise bindings with stack-graph-style incrementality instead of best-effort syntactic ones.

### 1.3 SCIP / LSIF — stable symbol identity as an interchange format

- [verified] SCIP (Sourcegraph, [announcement](https://sourcegraph.com/blog/announcing-scip),
  [repo](https://github.com/sourcegraph/scip)) replaced LSIF with a Protobuf format centered on **human-readable,
  globally stable string symbol IDs** instead of LSIF's opaque graph-ID soup; uncompressed LSIF payloads were ~5×
  larger, and scip-typescript indexed ~10× faster than lsif-node in CI.
- [verified] Meta's [Glean](https://glean.software/docs/introduction/) stores code facts as immutable, automatically
  deduplicated terms forming a DAG in RocksDB, with per-language schemas and a Datalog-like query language (Angle);
  it powers go-to-def, find-refs, dead-code detection, and API-migration tooling at Meta scale.
- [inference] Two lessons. (1) **Symbol identity must be a content-derived, stable, serializable string/hash**, not a
  pointer or index — that is what makes memory survive recompiles, ship between machines, and join against traces
  recorded by an older binary. (2) Glean's "immutable deduplicated facts + rebuildable derived indexes" is the right
  durability posture: the graph is a cache of facts the compiler can always re-derive; corruption is never fatal.

### 1.4 tree-sitter — incremental parsing as the substrate

- [verified] tree-sitter is an incremental GLR parsing library, "fast enough to parse on every keystroke," robust to
  syntax errors, with a dependency-free pure-C11 runtime ([docs](https://tree-sitter.github.io/tree-sitter/)). Edited
  trees share unchanged subtree structure with their predecessors.
- [inference] Sema's own parser should be designed incremental-first (tree-sitter-grade: keystroke-latency reparse,
  error-tolerant trees, structural sharing) because the memory graph's static layer is only "always current" if the
  parse layer is. Error tolerance matters doubly for Sema: self-healing (§3.8) must reason about *broken* programs,
  and generated code (§3.3 `simulate`, §3.7 `native`) arrives malformed more often than human code.

### 1.5 Aider's repo map — existence proof for LLM-free graph ranking

- [verified] Aider builds its repository map with tree-sitter symbol extraction plus a **graph ranking algorithm
  (PageRank-family) over a file dependency graph**, selecting the most relevant symbols under a token budget — the map
  is built "through static code analysis — not by querying the LLM" ([aider repo map docs](https://aider.chat/docs/repomap.html)).
- [inference] This is the pattern for Sema's *context assembly* API: when the self-healing runtime needs "the semantic
  neighborhood of this failure," a personalized-PageRank-style walk from the failing nodes over the typed graph,
  budgeted by tokens/bytes, is cheap, deterministic, and LLM-free. The LLM (if any) is strictly a *consumer* of the
  assembled context.

## 2. Incremental computation: keeping the graph current at edit/execution speed

### 2.1 Salsa (rust-analyzer)

- [verified] Salsa memoizes "tracked functions" with recorded dependencies; a global **revision** counter increments on
  input change; on re-query it re-validates dependencies and reuses cached values, with **backdating** ("even though the
  inputs changed, the output didn't") to stop invalidation waves, and **durability** classes so a change to
  low-durability data (the open file) never forces traversal of dependencies on high-durability data (crates.io)
  ([Salsa book, red-green algorithm](https://salsa-rs.github.io/salsa/reference/algorithm.html);
  [rust-analyzer durable incrementality](https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html)).
  rustc's incremental compilation uses the same red-green query discipline
  ([rustc dev guide](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation.html)).
- [inference] Sema's compiler should be a **query engine, not a pass pipeline**, from day one: `parse(file)`,
  `resolve(symbol)`, `call_graph(module)`, `embedding(node)`, `synthesized_tests(fn)` are all memoized queries over the
  same revision-stamped database. This single decision makes §3.4's "unchanged paths are not re-tested" and §3.9's
  "always current" the *default behavior* rather than features. Durability maps naturally: stdlib = high, locked
  dependencies = medium, workspace = low, the file being edited = lowest.

### 2.2 Adapton and demand-driven incrementality

- [verified-lite] Adapton (Hammer et al., PLDI 2014, [paper](https://dl.acm.org/doi/10.1145/2594291.2594324),
  [adapton.org](http://adapton.org/)) formalizes *demanded computation graphs*: recomputation happens only for results
  that are both dirty **and demanded**, supporting lazy/interactive workloads where most stale results are never asked
  for again.
- [inference] This is the right semantics for Sema's expensive derived layers — embeddings, synthesized tests,
  distribution baselines. An edit dirties them; nothing recomputes until a consumer (comparison operator, test run,
  monitor check, healing episode) demands them. Embeddings in particular must be **dirty-lazy**, never eager, or
  keystroke-latency dies.

### 2.3 Differential dataflow — for the graph-shaped derived views

- [verified] Differential dataflow (McSherry et al.; [Materialize explainer](https://materialize.com/blog/differential-from-scratch/),
  [repo](https://github.com/TimelyDataflow/differential-dataflow)) represents collections as streams of
  `(data, time, diff)` triples and incrementally maintains even **iterative** computations (Datalog, graph algorithms,
  reachability) under insertions *and retractions*, doing work proportional to the change.
- [verified-lite] Datalog-over-differential works but has overhead in highly dynamic settings vs. specialized engines
  ([ACM 2024 study](https://dl.acm.org/doi/fullHtml/10.1145/3639592.3639622)).
- [inference] Sema does not need the full generality. The pragmatic cut: Salsa-style memoization for tree-shaped
  compiler queries; a small **semi-naive Datalog evaluator with support for retractions** for the genuinely relational
  derived views (transitive call reachability, "everything downstream of this policy node" for §3.5 capability
  confinement, taint-style reach for §3.8 blast-radius). Policy reachability being an incrementally-maintained
  materialized view is what makes *enforcement* O(1) at call time: the runtime checks a bit, not a graph walk.

## 3. Embedded vector search: affording "every string/object has an embedding"

### 3.1 Engine landscape

- [verified] **usearch** ([repo](https://github.com/unum-cloud/usearch)): single-header C++11 HNSW, ~3k LOC vs FAISS's
  ~84k, <1 MB Python binding vs ~10 MB; supports f64/f32/bf16/f16/fp8-variants/i8/**b1x8** (single-bit) storage;
  **`view` mode serves indexes memory-mapped from disk without loading into RAM**; u40 keys allow >4B vectors; claims
  10.7× faster indexing than FAISS at 100M×96d i8 ([Unum benchmarks](https://github.com/unum-cloud/usearch-benchmarks)).
- [verified] **hnswlib** ([repo](https://github.com/nmslib/hnswlib)): header-only C++11 HNSW reference; RAM-resident;
  memory per element = vector bytes + O(M) 4-byte neighbor links ([params doc](https://github.com/nmslib/hnswlib/blob/master/ALGO_PARAMS.md)).
- [verified] **sqlite-vec** ([v0.1.0 announcement](https://alexgarcia.xyz/blog/2024/sqlite-vec-stable-release/index.html)):
  zero-dependency C, `vec0` virtual tables, float32/int8/bit vectors, `vec_quantize_binary()` (~32× smaller, "possibly
  only 5–10% quality loss" on modern models), Matryoshka truncation supported; **brute-force only** (ANN tracked in
  [issue #25](https://github.com/asg017/sqlite-vec/issues/25)); ~17–35 ms for 1M×128d KNN, 41–87 ms at 500k×960d.
- [verified] **LanceDB** ([repo](https://github.com/lancedb/lancedb)): embedded/local-first on the Lance columnar
  format, disk-based indexes, zero-copy dataset versioning, Python/TS/Rust SDKs. [verified] **FAISS** has the richest
  quantization (IVF-PQ etc.) but the largest footprint and is optimized for batch/billion scale
  ([Zilliz comparison](https://zilliz.com/blog/faiss-vs-hnswlib-choosing-the-right-tool-for-vector-search)).
- [inference] For an in-runtime component, usearch's profile (single header, b1/i8 native, mmap `view`, user-defined
  metrics) is the closest existing fit; sqlite-vec's profile fits the *durable* tier where vectors live next to
  relational graph data and exact brute-force over a filtered candidate set (e.g. "only nodes in this module") beats
  any global ANN.

### 3.2 Quantization + Matryoshka: the numbers that make it feasible

- [verified] Binary quantization: 32× memory/disk reduction and up to ~32× speedup while retaining ~96% retrieval
  quality **when paired with int8 rescoring** of a small candidate set ([HF embedding-quantization](https://huggingface.co/blog/embedding-quantization)).
- [verified] Matryoshka representation learning (MRL) lets embeddings be truncated to prefixes with graceful
  degradation ([HF matryoshka](https://huggingface.co/blog/matryoshka)); MRL truncation (e.g. 1024→128d, ~2% quality
  cost) **composes multiplicatively** with quantization ([Towards Data Science analysis](https://towardsdatascience.com/649627-2/)).
  Code-specific embedding models now ship MRL+quantization natively — e.g. voyage-code-3 evaluated at 256d/binary
  ([overview](https://wandb.ai/byyoung3/ml-news/reports/Voyage-Code-3-Smarter-More-Efficient-Code-Retrieval-with-Nested-Embeddings---VmlldzoxMDkzNDg1NQ)).
- [inference] Sema's §3.1 "every object carries an embedding" is only affordable as a **tiered representation of one
  logical embedding**: bit-prefix in RAM, int8 mid-dim on mmap, full-precision full-dim cold or recomputable. The
  semantic-equality operator `~=` then has a natural evaluation ladder: Hamming on b1×256 (32 B, SIMD popcount) →
  int8 rescoring → (rare) full-precision — the same funnel the retrieval literature converged on, applied to an
  *operator* instead of a search service. Sema's embedding model must be trained/selected MRL-first.

### 3.3 Deduplication changes the scale question

- [inference] "Every string/object in a program + execution traces" sounds like billions of vectors, but runtime values
  are massively repetitive. The unit of embedding must be the **interned semantic value** (content-hash of the
  canonical flattening, per §3.1), not the value occurrence. Occurrences are graph edges to the interned node; only
  distinct contents ever meet the embedding model, and exact-hash memoization makes the common case free. A long-running
  service touching 10⁹ values typically has 10⁵–10⁷ distinct semantic contents — vector-search-tractable on one machine
  (compare sqlite-vec's 1M brute-force numbers above; usearch handles orders of magnitude more).

## 4. Provenance and trace capture: stack traces that arrive with their semantics

- [verified] **OpenTelemetry** models execution as spans (operation, timestamps, attributes, links, status) in traces
  with propagated context ([OTel trace spec](https://opentelemetry.io/docs/specs/otel/trace/api/)); overhead discipline
  comes from batch processors and cardinality control ([Dash0 explainer](https://www.dash0.com/knowledge/opentelemetry-tracing)).
  [inference] OTel is the right *export* format for Sema traces (instant ecosystem integration: §4 observability), but
  the wrong *internal* model — spans carry string attributes, not graph references; Sema spans should carry symbol IDs
  and value-hashes that join against the memory graph, with OTel as a lossy projection.
- [verified] **W3C PROV-DM** ([spec](https://www.w3.org/TR/prov-dm/)) standardizes provenance as Entities, Activities,
  Agents and relations (`used`, `wasGeneratedBy`, `wasDerivedFrom`, `wasAttributedTo`, `actedOnBehalfOf`).
  [inference] This maps exactly onto Sema's runtime layer: Entity = interned value, Activity = activation/call,
  Agent = human | model-binding | healing-runtime. Adopting PROV vocabulary (not necessarily RDF serialization) gives
  §3.8's "auto-repair is a governed, visible act" an audit trail with a standards-grade semantics: every repaired
  function `wasGeneratedBy` a healing Activity `wasAssociatedWith` a model Agent, `used` specific trace Entities.
- [verified] **Event sourcing / omniscient debugging**: Pernosco records with rr and "builds an omniscient database" of
  program states by replaying with binary instrumentation, deferring database construction to the replay phase to keep
  recording overhead low ([Pernosco vision](https://pernos.co/about/vision/), [rr](https://rr-project.org/)).
- [inference] The Pernosco lesson is the hot-path design rule: **record cheaply, derive expensively, off-path**. Sema's
  runtime hot path appends fixed-size binary events (call-site ID, value hashes, timestamps) to a per-thread ring
  buffer; a background folder turns sampled events into graph nodes/edges. Full always-on capture of everything is
  neither needed nor affordable — capture is *policy-controlled sampling* that escalates to full retention in a window
  around anomalies (error thrown, contract violated, drift alarm), which is precisely when §3.8 needs the data.

## 5. Agent-memory systems: what transfers, what is explicitly out of scope

- [verified] **GraphRAG** ([arXiv:2404.16130](https://arxiv.org/abs/2404.16130)) uses an **LLM to extract** an entity
  graph, Leiden community detection, and LLM-written community summaries — strong for global sense-making, but the
  index itself is LLM-priced. [inference] Out of scope for Sema's graph *maintenance*: Sema's compiler already knows
  the true entities and relations; no extraction model is needed or wanted. Community/module-level summaries are
  legitimate only as *offline, cached, provenance-stamped* artifacts (like §3.7's toolchain-deterministic posture).
- [verified] **HippoRAG / HippoRAG 2** ([arXiv:2405.14831](https://arxiv.org/abs/2405.14831),
  [arXiv:2502.14802](https://arxiv.org/abs/2502.14802)) retrieve via **Personalized PageRank over a KG** seeded from the
  query, fusing phrase and passage nodes; HippoRAG 2 beats embedding retrievers by ~7 F1 on associative tasks with much
  cheaper offline indexing than GraphRAG. [inference] The transferable core is the **retrieval operator**: PPR over a
  typed graph with embedding-selected seeds is LLM-free at query time and is exactly the right "assemble semantic
  context for this failure/refactor" primitive (aider independently validates the same family, §1.5). HippoRAG's
  LLM-based triple extraction and filtering stay out.
- [verified] **MemGPT/Letta** ([arXiv:2310.08560](https://arxiv.org/abs/2310.08560),
  [letta-ai/letta](https://github.com/letta-ai/letta)) contributes OS-style **memory tiering** (fast context vs. paged
  external store) with the LLM self-editing memory via tool calls. [inference] Tiering transfers (it is §6 below);
  LLM-managed writes do not — Sema's graph writes are compiler/runtime-deterministic, and any model-initiated write is
  a governed act under §3.5 policy, never a maintenance mechanism.
- [verified] **Cortex Engram** (local spec: `/Users/xpitfire/workspace/cortex/docs/CORTEX_MEMORY.md`, §1–3) splits
  memory into a canonical human-auditable store plus a **derived, rebuildable index** (FTS + vectors + edges), with
  **cheap LLM-free capture at session end** and an expensive LLM "gardener" only in bounded offline runs; embeddings
  are local, Matryoshka-truncated, quantized. [inference] This is the closest architectural sibling and its split is
  the one to copy: *hot path = mechanical capture + derived-index update; anything generative = scheduled, budgeted,
  governed, and never load-bearing for correctness*. Where Engram's canon is markdown for human/agent navigation,
  Sema's canon is **source code + trace log**; the graph is always a derived, rebuildable cache (Glean posture, §1.3).

---

## 6. Proposal: the Sema Memory Graph (SMG)

### 6.1 Schema — node types (four layers, one identity space)

All nodes carry: `smg_id` (stable content-derived hash; SCIP-style human-readable symbol string for code nodes),
`layer`, `unit` (owning compilation unit or trace epoch — the stack-graphs shardability invariant), `rev`
(revision stamp), optional `embed_ref` (tiered embedding record).

**L0 — Static code (producer: compiler queries)**
| Node | Notes |
|---|---|
| `Module`, `Decl{Function,Type,Const,Model,SimulateIface}` | SCIP-style stable symbol IDs |
| `Param`, `Field` | with declared types + descriptors |
| `SyntaxAnchor` | span into the incremental syntax tree; the full AST lives in the parser's structure-shared trees, **not** duplicated per-token in the graph |
| `ForeignBinding` | Python/TS/C ABI surface (interop, §5 of brief) |

**L1 — Semantics & governance (producer: compiler + annotation processing)**
| Node | Notes |
|---|---|
| `Descriptor` | natural-language descriptor text + embedding ref |
| `ContractClause` | type/range/semantic-trait clause (§3.10) |
| `SemanticsPredicate` | §3.2 predicate, compiled verifier ref |
| `Policy` | §3.5 capability set |
| `TestCase` | synthesized test (§3.4) with coverage fingerprint |
| `DistBaseline` | compiled distribution snapshot for `monitor` (§3.6): sketches (t-digest / count–min / centroid+diagonal-covariance over embeddings), never raw samples |

**L2 — Runtime provenance (producer: runtime event folder; PROV-DM vocabulary)**
| Node | Notes |
|---|---|
| `Activation` | sampled call instance (PROV Activity) |
| `Value` | interned semantic value: content hash, type ref, flattening digest, embedding ref (PROV Entity) |
| `Agent` | human / model-binding / healer (PROV Agent) |
| `ErrorEvent`, `ViolationEvent`, `DriftEvent` | anomalies; each pins a full-retention trace window |
| `RepairAction` | §3.8 healing episode: diff, verification results, PROV links |

**L3 — Derived views (producer: incremental Datalog; rebuildable, never authored)**
reachability closures, policy-downstream sets, symbol-similarity clusters, module summaries.

### 6.2 Schema — edge types

`DECLARES`, `HAS_PARAM`, `ANCHORED_AT` (L0 structure) · `CALLS`, `READS`, `WRITES`, `DATA_DEP` (CPG-style static
call/dependence overlay, §1.1) · `DESCRIBES`, `CHECKS`, `GUARDS`, `GOVERNED_BY`, `TESTS`, `MONITORS` (L1→L0) ·
`TRANSLATED_FROM` (§3.7 `native` provenance: Sema decl → foreign source + toolchain version + cache key) ·
`INVOKED` (Activation→Decl), `USED` / `GENERATED` (Activation↔Value, PROV), `RAISED`, `CAUSED` (error causality
chain), `OBSERVED` (Activation→DistBaseline deviation), `REPAIRED_BY`, `ATTRIBUTED_TO` (L2) ·
`SIMILAR_TO` (thresholded kNN edges, optional and batch-refreshed — never maintained synchronously).

### 6.3 Update strategy

**Compiler side (edit time)** — tree-sitter-grade incremental reparse → Salsa-style red-green query graph with
durability classes (stdlib high / deps medium / workspace low) → per-file L0/L1 subgraph replacement (stack-graphs
invariant: cross-file edges are partial, saturated on demand) → dirty-flag propagation to L3 Datalog views (semi-naive
with retractions) and to embedding records (Adapton-style: dirty-lazy, recomputed only on demand). Backdating stops
avalanche invalidation: reformatting a function body must not re-embed its unchanged descriptor or re-run its tests.

**Runtime side (execution time)** — hot path writes only: (a) fixed-size trace events into per-thread ring buffers
(call-site ID, interned value hashes, ns timestamps); (b) content-hash interning of semantic values (lock-free map);
(c) sketch updates for `monitor` points (t-digest/CMS update = O(1), no embedding call); (d) policy bit checks against
the precomputed downstream view. **No embedding computation, no graph mutation, no LLM on the hot path.** A background
folder (Pernosco posture, §4) samples rings into L2 nodes/edges; anomaly signals flip the surrounding window to full
retention. `~=` on cold values may demand an embedding — that is a bounded model call on a resident quantized encoder
(§3.1/§3.11), memoized by content hash, and still involves no generative LLM.

**Failure path (the payoff)** — when an exception crosses a `try/with semantics` boundary or healing triggers, the
runtime materializes a *semantic stack trace* by joining live frames against SMG: for each frame — decl, descriptor,
contracts, governing policies, the actual argument `Value` nodes with provenance, recent `DistBaseline` deviations —
then runs budgeted PPR (§5) from the failing nodes to rank the wider context. All deterministic graph queries,
milliseconds, LLM-free; the healed *fix* may use a model, but its input context assembly never does.

### 6.4 Storage tiers and budgets

| Tier | Contents | Medium | Budget target (1 MLOC program, ~200k L0/L1 nodes, ~1M edges, ~500k distinct semantic values) |
|---|---|---|---|
| T0 hot | current syntax trees, symbol tables, ring buffers (e.g. 256k events × 64 B ≈ 16 MB), sketches, **b1×256 embeddings (32 B/vec)** + usearch graph links | RAM | nodes+edges ≈ 25–40 MB (32 B/node, 16–24 B/edge) + 500k×32 B = 16 MB vectors + ~25–50 MB ANN links/interning ≈ **100–150 MB total** |
| T1 warm | full graph (SQLite/RocksDB, Glean-style immutable facts), **int8×256 embeddings (256 B/vec = 128 MB)**, usearch `view`-mode index served mmap from disk | mmap/disk | ~0.5–1 GB on disk; RAM cost = page cache only ([usearch view](https://github.com/unum-cloud/usearch)) |
| T2 cold | full-precision/full-dim embeddings (optional — recomputable from content, so *deletable*), historic trace epochs, healed-code lineage, versioned snapshots | disk/object store | f32×768 for 500k values ≈ 1.5 GB **only if retained**; default: recompute on demand |

[inference] The controlling insight: embeddings are a **cache of a pure function** of content — every tier below b1 is
evictable without correctness loss, which is what makes "every object carries an embedding" compatible with embedded
targets (brief §1 robotics forcing function). On a 100 kLOC embedded program the same scheme is ~10× smaller: T0 in
the 10–20 MB range.

### 6.5 Open questions

1. Interned-value cardinality under adversarial workloads (e.g. streaming unique strings) — needs admission policy
   (embed only values that flow through semantic operators/contracts/monitors) + LRU eviction; policy interaction TBD.
2. Cross-process/distributed SMG (Sema service fleets): per-node graphs + SCIP-style symbol identity make federation
   plausible, but trace-join across nodes is unexplored here (OTel context propagation is the obvious carrier).
3. Whether L3 needs full differential dataflow or whether Salsa-style recompute of small strata suffices at 1 MLOC —
   benchmark before adopting the heavier machinery ([overhead evidence](https://dl.acm.org/doi/fullHtml/10.1145/3639592.3639622)).
4. Privacy/policy: `Value` nodes capture real data; §3.5 policies must govern *memory retention itself* (a `no-PII`
   policy should confine what the folder may persist).

---

## ## Implications for Sema

1. **One node space, layered edge overlays, derived-and-rebuildable.** Adopt the CPG shape (AST+CFG+PDG-lite over
   shared identity) with Glean's immutable-facts posture: SMG is always a cache the compiler+trace-log can regenerate;
   deleting it is never data loss. This de-risks corruption, versioning, and format evolution.
2. **The compiler is a Salsa-style query engine or §3.9 is unimplementable.** "Always current" + "incremental testable"
   + "cheap re-verification" all reduce to red-green memoization with durability and backdating. This is an
   architecture decision that cannot be retrofitted; it constrains the compiler design doc directly.
3. **File/unit-incremental subgraphs with lazy cross-unit saturation** (stack-graphs invariant) — mandate that no
   compiler pass writes edges outside its unit's subgraph except as partial paths. Gives edit-speed invalidation,
   sharding, and parallel builds for free.
4. **Stable string symbol IDs (SCIP-style) are part of the language ABI.** Traces recorded against binary N must join
   the graph of binary N+1. Symbol identity, not memory identity, is the join key everywhere — including interop
   bindings, so Python/TS callers appear in the graph natively.
5. **Embeddings are tiered caches of a pure function, and `~=` is an evaluation funnel**: Hamming-on-binary →
   int8 rescore → full precision, mirroring the 32×-cheaper retrieval stack the 2024–25 literature validated. The
   language spec should define `~=` semantics so implementations may legally answer from any tier that meets the
   requested confidence — graded similarity with a stated precision, not a fake exact number.
6. **Intern first, embed on demand.** Semantic identity = content hash of the canonical flattening; embedding only
   distinct interned contents (dirty-lazy, Adapton-style) is the difference between megabytes and terabytes.
7. **Hot path contract, enforceable in the spec:** runtime memory operations permitted per event are O(1) appends,
   hash interning, sketch updates, and precomputed-bit policy checks. Embedding model calls only on demand from
   semantic operators; generative LLM calls *never* for maintenance — only inside governed constructs
   (`simulate`, healing), consuming graph-assembled context.
8. **PROV-DM vocabulary for the runtime layer.** Entities/Activities/Agents with `wasGeneratedBy`/`used`/
   `wasAttributedTo` give self-healing (§3.8) an audit semantics for free and make "never silent" checkable: a repair
   without a complete PROV chain is a *policy violation* the runtime can reject.
9. **Record cheap, derive rich, escalate on anomaly** (rr/Pernosco): sampled ring-buffer capture by default, full
   window retention around errors/violations/drift — exactly when self-healing needs it, and affordable on embedded
   targets.
10. **Context assembly is a language-level primitive, not an agent trick**: budgeted personalized PageRank from seed
    nodes over SMG (HippoRAG/aider pattern), deterministic and LLM-free, exposed to healing, semantic debugging
    (§6 toolchain: "step through meanings"), refactoring, and to *external* agents via the toolchain — Sema programs
    become self-describing to the models that extend them.
11. **`monitor` stores sketches, not samples.** Distribution baselines as t-digest/count–min/centroid sketches keep §3.6
    O(1) per observation and put drift detection in T0 RAM budgets; raw-sample retention is an opt-in debugging mode.
12. **What agent-memory research contributes is the negative space**: no LLM extraction of the graph (GraphRAG), no
    LLM-managed writes (MemGPT), generative reorganization only as budgeted offline jobs with provenance (Engram's
    capture/gardener split). Sema's advantage over every RAG system is that its graph is *true by construction* —
    the compiler and runtime are the extractors.

## Sources

- Joern docs — graph exports & CPG layers: https://docs.joern.io/export/ · CPG spec: https://cpg.joern.io/
- Yamaguchi et al., *Modeling and Discovering Vulnerabilities with Code Property Graphs*, IEEE S&P 2014: https://ieeexplore.ieee.org/document/6956589
- CPG intro (CoderPad): https://coderpad.io/blog/development/code-property-graph-oriented-databases-source-code-analysis/
- Creager & van Antwerpen, *Stack graphs: Name resolution at scale*: https://arxiv.org/abs/2211.01224 · repo: https://github.com/github/stack-graphs · GitHub blog: https://github.blog/open-source/introducing-stack-graphs/
- SCIP announcement: https://sourcegraph.com/blog/announcing-scip · repo: https://github.com/sourcegraph/scip
- Glean (Meta): https://glean.software/docs/introduction/
- tree-sitter: https://tree-sitter.github.io/tree-sitter/
- Aider repository map: https://aider.chat/docs/repomap.html
- Salsa red-green algorithm: https://salsa-rs.github.io/salsa/reference/algorithm.html · rust-analyzer durable incrementality: https://rust-analyzer.github.io/blog/2023/07/24/durable-incrementality.html · rustc incremental: https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation.html
- Hammer et al., *Adapton*, PLDI 2014: https://dl.acm.org/doi/10.1145/2594291.2594324 · http://adapton.org/
- Differential dataflow: https://materialize.com/blog/differential-from-scratch/ · https://github.com/TimelyDataflow/differential-dataflow · Datalog-on-DD study: https://dl.acm.org/doi/fullHtml/10.1145/3639592.3639622
- usearch: https://github.com/unum-cloud/usearch · benchmarks: https://github.com/unum-cloud/usearch-benchmarks
- hnswlib: https://github.com/nmslib/hnswlib · params: https://github.com/nmslib/hnswlib/blob/master/ALGO_PARAMS.md
- sqlite-vec v0.1.0: https://alexgarcia.xyz/blog/2024/sqlite-vec-stable-release/index.html · ANN tracking: https://github.com/asg017/sqlite-vec/issues/25
- LanceDB: https://github.com/lancedb/lancedb
- FAISS vs HNSWlib (Zilliz): https://zilliz.com/blog/faiss-vs-hnswlib-choosing-the-right-tool-for-vector-search
- HF binary/scalar embedding quantization: https://huggingface.co/blog/embedding-quantization · Matryoshka embeddings: https://huggingface.co/blog/matryoshka · quantization vs MRL cost analysis: https://towardsdatascience.com/649627-2/ · voyage-code-3 nested embeddings: https://wandb.ai/byyoung3/ml-news/reports/Voyage-Code-3-Smarter-More-Efficient-Code-Retrieval-with-Nested-Embeddings---VmlldzoxMDkzNDg1NQ
- Malkov & Yashunin, HNSW: https://arxiv.org/abs/1603.09320
- OpenTelemetry trace API spec: https://opentelemetry.io/docs/specs/otel/trace/api/ · tracing explainer: https://www.dash0.com/knowledge/opentelemetry-tracing
- W3C PROV-DM: https://www.w3.org/TR/prov-dm/
- Pernosco vision: https://pernos.co/about/vision/ · rr: https://rr-project.org/
- GraphRAG: https://arxiv.org/abs/2404.16130
- HippoRAG: https://arxiv.org/abs/2405.14831 · HippoRAG 2: https://arxiv.org/abs/2502.14802 · repo: https://github.com/osu-nlp-group/hipporag
- MemGPT: https://arxiv.org/abs/2310.08560 · Letta: https://github.com/letta-ai/letta
- Cortex Engram spec (local, outside this repo): /Users/xpitfire/workspace/cortex/docs/CORTEX_MEMORY.md
- Sema brief: [../BRIEF.md](../BRIEF.md)
