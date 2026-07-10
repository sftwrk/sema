---
title: "graphrag"
description: "Graph-structured retrieval-augmented generation with semantic operations over a knowledge graph."
sidebar:
  order: 16
---

> Graph-structured retrieval-augmented generation with semantic operations over a knowledge graph.

Run it from `sema/`:

```bash
sema check examples/graphrag
SEMA_STRICT=1 sema run examples/graphrag
sema assure examples/graphrag --grade silver
```

## Source

### `src/main.sema`

```sema
# GraphRAG backend in Sema — entry point. The implementation is split across
# modules (types / embed / similarity / store / api) to demonstrate proper
# folder + namespace modularity (§5.35). One-to-one with the Python reference
# (experiments/graphrag/SPEC.md); deterministic and bit-comparable.

# Standard-library modules are imported explicitly: `math` (via the libraries),
# `io` (files + stdio), `http` (the API server). Effect capabilities (fs, net,
# ...) stay declared in the `!{...}` effect rows.
import io
import http
from graphrag.store import GraphRAG, build_index
from graphrag.embed import embed
from graphrag.api import handle, json_ints, json_floats, json_answer

# ---- host entry points (called in-process by the Python/TS bridge) ---------
# The index is built once and cached in a module-level dict, so repeated host
# calls reuse it (constant work per call). These take/return strings (JSON), the
# neutral boundary the embedding API uses (INTEROP.md §4).

_CACHE = dict([])

def load_corpus() -> list[str] !{fs.read}:
    raw = io.lines("corpus.txt")
    lines = []
    for l in raw:
        if len(l.strip()) > 0:
            lines.append(l)
    return lines

def get_index() -> GraphRAG !{fs.read}:
    if not _CACHE.has("g"):
        _CACHE.set("g", build_index(load_corpus(), 96, 32, 3))
    return _CACHE.get("g")

def api_query(q: str) -> str !{fs.read}:
    return json_answer(get_index().query(q, 3))

def api_search(q: str) -> str !{fs.read}:
    return "{\"ids\": " + json_ints(get_index().full_text_search(q)) + "}"

def main() -> None !{fs.read, net.connect, net.listen, observe.record, clock.read, env.read, ui.render}:
    dim = 96
    kdim = 32
    kn = 3
    top_k = 3
    lines = load_corpus()

    t0 = clock.mono_ms()
    g = build_index(lines, dim, kdim, kn)
    t1 = clock.mono_ms()
    log.info("indexed corpus", n=len(g.chunks), build_ms=round(t1 - t0))

    queries = [
        "approximate nearest neighbor graph",
        "how does retrieval augmented generation work",
        "quantized models on apple gpu",
        "cosine similarity of normalized embeddings",
        "memory safety in language runtimes",
    ]
    t2 = clock.mono_ms()
    for q in queries:
        a = g.query(q, top_k)
        log.info("query", q=q, sources=a.sources, answer=a.answer)
    t3 = clock.mono_ms()
    log.info("query set done", ms=round(t3 - t2))

    log.info("full-text 'graph'", ids=g.full_text_search("graph"))
    log.info("full-text 'cosine'", ids=g.full_text_search("cosine"))

    # Native tensor showcase: project one embedding via the stored matrix.
    e = tensor(g.chunks.first().vec)
    log.info("tensor matmul projection", dims=shape(matmul(g.proj, e)))

    # Machine-readable parity dump for cross-language checking (SEMA_PARITY=1).
    if env.var("SEMA_PARITY") == "1":
        probes = ["transformer self attention", "vector database cosine", "rust memory safety"]
        pj = "{\"embeddings\": ["
        i = 0
        for p in probes:
            if i > 0:
                pj = pj + ", "
            pj = pj + json_floats(embed(p, dim))
            i = i + 1
        pj = pj + "], \"queries\": ["
        i = 0
        for q in queries:
            if i > 0:
                pj = pj + ", "
            pj = pj + json_ints(g.query(q, top_k).sources)
            i = i + 1
        pj = pj + "]}"
        io.print("PARITY:" + pj + "\n")

    # Serve the API when asked (SEMA_SERVE=1); the default demo run just exits.
    # The port is configurable (SEMA_PORT) so an embedding host can pick a free
    # one — this is what the Python/TS interop bridge uses (INTEROP.md).
    if env.var("SEMA_SERVE") == "1":
        p = env.var("SEMA_PORT")
        port = 8080
        if len(p) > 0:
            port = int(p)
        log.info("serving", url="http://127.0.0.1:" + str(port) + "  (/query?q=...  /search?q=...)")
        http.serve(port, lambda req: handle(g, req))
```

### `src/api.sema`

```sema
# The HTTP API surface: JSON encoding + the request handler. Depends on the
# store (for the GraphRAG type) and the shared Answer type (§5.35).

from graphrag.types import Answer
from graphrag.store import GraphRAG

def json_ints(ids: list[int]) -> str !{}:
    out = "["
    i = 0
    for x in ids:
        if i > 0:
            out = out + ", "
        out = out + str(x)
        i = i + 1
    return out + "]"

def json_floats(xs: list[f64]) -> str !{}:
    out = "["
    i = 0
    for x in xs:
        if i > 0:
            out = out + ", "
        out = out + str(x)
        i = i + 1
    return out + "]"

def json_answer(a: Answer) -> str !{}:
    txt = a.answer.replace("\"", "'")
    return "{\"answer\": \"" + txt + "\", \"sources\": " + json_ints(a.sources) + "}"

def qparam(query: str, key: str) -> str !{}:
    for p in query.split("&"):
        kv = p.split("=")
        if kv.first() == key:
            if len(kv) > 1:
                return kv[1]
            return ""
    return ""

# GET /query?q=...  -> {answer, sources};  GET /search?q=... -> {query, ids}
def handle(g: GraphRAG, req: dict) -> str !{}:
    q = qparam(req.get("query"), "q")
    if len(q) == 0:
        return "{\"error\": \"missing q parameter\"}"
    if req.get("path") == "/search":
        return "{\"query\": \"" + q + "\", \"ids\": " + json_ints(g.full_text_search(q)) + "}"
    return json_answer(g.query(q, 3))
```

### `src/embed.sema`

```sema
# Feature-hashing embeddings + deterministic Johnson-Lindenstrauss projection.
# Pure numeric code — imports the `math` library explicitly (§5.35).

import math

# ---- feature-hashing embedding (dim D) -----------------------------------

def embed(text: str, dim: int) -> list[f64] !{}:
    v = [0.0] * dim                    # native fill, not an append loop
    for w in words(text):
        b = hash_int(w) % dim
        v[b] = v[b] + 1.0
    return l2norm(v)

# Normalize via native tensor ops: one dot for the norm, one scalar division
# for the whole vector (no interpreted per-element loop).
def l2norm(v: list[f64]) -> list[f64] !{}:
    t = tensor(v)
    n = math.sqrt(dot(t, t))
    if n == 0.0:
        return v
    return t / n

# ---- deterministic Johnson-Lindenstrauss projection (D -> K) --------------

def proj_entry(i: int, j: int, kdim: int) -> f64 !{}:
    h = hash_int("proj:" + str(i) + ":" + str(j))
    u = (h % 1000003) / 1000003.0
    return (u * 2.0 - 1.0) / math.sqrt(float(kdim))

def build_proj(kdim: int, dim: int) -> list[list[f64]] !{}:
    p = []
    for i in range(kdim):
        row = []
        for j in range(dim):
            row.append(proj_entry(i, j, kdim))
        p.append(row)
    return p

# Interpreted reference projection (kept for benchmarking vs the native path).
def project_loop(v: list[f64], proj: list[list[f64]], kdim: int, dim: int) -> list[f64] !{}:
    out = []
    for i in range(kdim):
        s = 0.0
        row = proj[i]
        for j in range(dim):
            s = s + row[j] * v[j]
        out.append(s)
    return out

# Native path: the whole K x D projection runs as one Rust-speed matmul on
# tensors. Same arithmetic (i-outer/j-inner) as project_loop, so bit-identical.
# `v` may be a list or a tensor; matmul coerces either.
def project(v, proj_t, kdim: int, dim: int) !{}:
    return matmul(proj_t, v)

def round6(x: f64) -> f64 !{}:
    return round(x * 1000000.0) / 1000000.0
```

### `src/similarity.sema`

```sema
# Similarity + ranking helpers.

import math
from graphrag.types import Scored

def cosine(a: list[f64], b: list[f64]) -> f64 !{}:
    na = math.sqrt(dot(a, a))
    nb = math.sqrt(dot(b, b))
    if na == 0.0 or nb == 0.0:
        return 0.0
    return dot(a, b) / (na * nb)

# Descending by score, ties broken by ascending id — the stdlib sort provides
# exactly this total order (a Scored has .score and .id), so we use it directly
# instead of hand-rolling a comparator loop.
def rank(items: list[Scored]) -> list[Scored] !{}:
    return sort_by_score_desc(items)

def take(items: list[Scored], n: int) -> list[Scored] !{}:
    out = []
    i = 0
    for it in items:
        if i < n:
            out.append(it)
        i = i + 1
    return out
```

### `src/store.sema`

```sema
# The vector store + kNN similarity graph + retrieval — the GraphRAG core.
# Imports its data types and the embed/similarity libraries (§5.35).

from graphrag.types import Chunk, Scored, Answer
from graphrag.embed import embed, project, build_proj, round6
from graphrag.similarity import cosine, rank, take

struct GraphRAG:
    chunks: list[Chunk]
    adj: dict                 # str(id) -> list[int]  (kNN neighbours)
    proj: Tensor              # projection matrix, K rows x D cols
    dim: int
    kdim: int

    # Coarse-to-fine vector search: rank all by projected cosine (cheap), then
    # re-rank the shortlist by full-dimensional cosine (accurate).
    def search(self, qv: list[f64], qp: list[f64], top_k: int) -> list[Scored] !{}:
        coarse = []
        for c in self.chunks:
            coarse.append(Scored(id=c.id, score=cosine(qp, c.pvec)))
        coarse = rank(coarse)
        m = top_k * 3
        fine = []
        i = 0
        for s in coarse:
            if i < m:
                fine.append(Scored(id=s.id, score=cosine(qv, self.chunks[s.id].vec)))
            i = i + 1
        fine = rank(fine)
        return take(fine, top_k)

    # Graph-expanded retrieval: seed via vector search, pull in 1-hop graph
    # neighbours, then re-rank the union by full cosine to the query.
    def query(self, question: str, top_k: int) -> Answer !{}:
        qv = embed(question, self.dim)
        qp = project(qv, self.proj, self.kdim, self.dim)
        seeds = self.search(qv, qp, top_k)
        seen = dict([])
        cand = []
        for s in seeds:
            add_unique(seen, cand, s.id)
            for nb in self.adj.get(str(s.id)):
                add_unique(seen, cand, nb)
        scored = []
        for cid in cand:
            scored.append(Scored(id=cid, score=cosine(qv, self.chunks[cid].vec)))
        ranked = rank(scored)
        top = take(ranked, top_k)
        sources = []
        scores = []
        for s in top:
            sources.append(s.id)
            scores.append(round6(s.score))
        return Answer(answer=self.chunks[top.first().id].text, sources=sources, scores=scores)

    # Literal (lexical) full-text search, ascending id.
    def full_text_search(self, term: str) -> list[int] !{}:
        t = term.lower()
        hits = []
        for c in self.chunks:
            if c.text.lower().contains(t):
                hits.append(c.id)
        return hits

def add_unique(seen: dict, out: list[int], id: int) -> None !{}:
    k = str(id)
    if not seen.has(k):
        seen.set(k, true)
        out.append(id)

# Build the whole index: embed + project every chunk, then a kNN graph over the
# full-dimensional cosine similarity.
def build_index(lines: list[str], dim: int, kdim: int, kn: int) -> GraphRAG !{}:
    proj = tensor(build_proj(kdim, dim))   # K x D projection matrix as a tensor
    chunks = []
    cid = 0
    for line in lines:
        vec = embed(line, dim)
        pvec = project(vec, proj, kdim, dim)
        chunks.append(Chunk(id=cid, text=line, vec=vec, pvec=pvec))
        cid = cid + 1
    adj = dict([])
    for c in chunks:
        scored = []
        for other in chunks:
            if other.id != c.id:
                scored.append(Scored(id=other.id, score=cosine(c.vec, other.vec)))
        ranked = rank(scored)
        neigh = []
        i = 0
        for s in ranked:
            if i < kn:
                neigh.append(s.id)
            i = i + 1
        adj.set(str(c.id), neigh)
    return GraphRAG(chunks=chunks, adj=adj, proj=proj, dim=dim, kdim=kdim)
```

### `src/types.sema`

```sema
# Shared data types for the GraphRAG backend. Imported by the other modules —
# a single source of truth for the record shapes (demonstrates cross-module
# struct sharing, §5.35 modularity).

struct Chunk:
    id: int
    text: str
    vec: list[f64]      # full embedding, dim D
    pvec: list[f64]     # projected embedding, dim K

struct Scored:
    id: int
    score: f64

struct Answer:
    answer: str
    sources: list[int]
    scores: list[f64]
```

## Reflected API

# `api`

# `def json_ints`

```sema
def json_ints(ids: list[int]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `ids` | `list[int]` |

**Returns** `str`

**Effects** `!{}`

# `def json_floats`

```sema
def json_floats(xs: list[f64]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `xs` | `list[f64]` |

**Returns** `str`

**Effects** `!{}`

# `def json_answer`

```sema
def json_answer(a: Answer) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `a` | `Answer` |

**Returns** `str`

**Effects** `!{}`

# `def qparam`

```sema
def qparam(query: str, key: str) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `query` | `str` |
| `key` | `str` |

**Returns** `str`

**Effects** `!{}`

# `def handle`

```sema
def handle(g: GraphRAG, req: dict) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `g` | `GraphRAG` |
| `req` | `dict` |

**Returns** `str`

**Effects** `!{}`



# `embed`

# `def embed`

```sema
def embed(text: str, dim: int) -> list[f64] !{}
```

**Parameters**

| name | type |
|---|---|
| `text` | `str` |
| `dim` | `int` |

**Returns** `list[f64]`

**Effects** `!{}`

# `def l2norm`

```sema
def l2norm(v: list[f64]) -> list[f64] !{}
```

**Parameters**

| name | type |
|---|---|
| `v` | `list[f64]` |

**Returns** `list[f64]`

**Effects** `!{}`

# `def proj_entry`

```sema
def proj_entry(i: int, j: int, kdim: int) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `i` | `int` |
| `j` | `int` |
| `kdim` | `int` |

**Returns** `f64`

**Effects** `!{}`

# `def build_proj`

```sema
def build_proj(kdim: int, dim: int) -> list[list[f64]] !{}
```

**Parameters**

| name | type |
|---|---|
| `kdim` | `int` |
| `dim` | `int` |

**Returns** `list[list[f64]]`

**Effects** `!{}`

# `def project_loop`

```sema
def project_loop(v: list[f64], proj: list[list[f64]], kdim: int, dim: int) -> list[f64] !{}
```

**Parameters**

| name | type |
|---|---|
| `v` | `list[f64]` |
| `proj` | `list[list[f64]]` |
| `kdim` | `int` |
| `dim` | `int` |

**Returns** `list[f64]`

**Effects** `!{}`

# `def project`

```sema
def project(v, proj_t, kdim: int, dim: int) !{}
```

**Parameters**

| name | type |
|---|---|
| `v` | `any` |
| `proj_t` | `any` |
| `kdim` | `int` |
| `dim` | `int` |

**Effects** `!{}`

# `def round6`

```sema
def round6(x: f64) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `x` | `f64` |

**Returns** `f64`

**Effects** `!{}`



# `main`

# `def load_corpus`

```sema
def load_corpus() -> list[str] !{fs.read}
```

**Returns** `list[str]`

**Effects** `!{fs.read}`

# `def get_index`

```sema
def get_index() -> GraphRAG !{fs.read}
```

**Returns** `GraphRAG`

**Effects** `!{fs.read}`

# `def api_query`

```sema
def api_query(q: str) -> str !{fs.read}
```

**Parameters**

| name | type |
|---|---|
| `q` | `str` |

**Returns** `str`

**Effects** `!{fs.read}`

# `def api_search`

```sema
def api_search(q: str) -> str !{fs.read}
```

**Parameters**

| name | type |
|---|---|
| `q` | `str` |

**Returns** `str`

**Effects** `!{fs.read}`

# `def main`

```sema
def main() -> None !{fs.read, net.connect, net.listen, observe.record, clock.read, env.read, ui.render}
```

**Returns** `None`

**Effects** `!{fs.read, net.connect, net.listen, observe.record, clock.read, env.read, ui.render}`



# native builtins

Ambient constructors and tensor/embedding builtins — no import required.

# rational

## `QQ(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `QQ(1, 3)`

## `Rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `Rational(2, 4)`

## `rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `rational(0.5)`

# tensor

## `tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `tensor([1.0, 2.0])`

## `matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `matmul(eye(2), ones([2, 2]))`

## `dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `dot(tensor([1.0, 2.0]), tensor([3.0, 4.0]))`

## `zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `zeros([2, 3])`

## `ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `ones(3)`

## `eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `eye(2)`

## `arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `arange(4)`

## `shape(value) -> list[int]`

Dimensions of a tensor as a list of ints.

- domain: a Tensor/Embedding/list (scalars report [])
- shape: introspection
- returns: `list[int]`
- example: `shape(zeros([2, 3]))`

# embedding

## `embed(text) -> Tensor`

Embed text as a rank-1 tensor via the configured embedding seam.

- domain: any string (deterministic hash embedder unless a model is configured)
- shape: constructor
- returns: `Tensor`
- effects: `model.embed`
- example: `embed("sema native registry")`

# reduction

## `mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `mean([1.0, 2.0, 4.0])`

## `sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `sum([1, 2, 3], start=4)`



# equation operators

Differential operators available inside `equation:` blocks (LANGUAGE §5.28) — not `math.` members.

# equation

## `jacobian(target) -> Matrix`

Jacobian matrix ∂f_i/∂x_j via forward-mode dual numbers.

- domain: vector-valued expression over free scalar variables (bounded seed/work)
- shape: differential
- returns: `Matrix`
- example: `jacobian([x^2, x * y])`

## `hessian(target) -> Matrix`

Hessian matrix via central differences of the exact dual gradient.

- domain: scalar expression with &gt;= 1 free variable (bounded cubic work)
- shape: differential
- returns: `Matrix`
- example: `hessian(x^2 + y^2)`



# math (native)

Scientific stdlib namespace — bring it in with `import math` (LANGUAGE §5.32).

# unary

## `math.cos(x) -> float | Tensor`

Cosine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cos(0.5)`

## `math.sin(x) -> float | Tensor`

Sine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sin(0.5)`

## `math.tan(x) -> float | Tensor`

Tangent of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tan(0.5)`

## `math.acos(x) -> float | Tensor`

Arc cosine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acos(0.5)`

## `math.asin(x) -> float | Tensor`

Arc sine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asin(0.5)`

## `math.atan(x) -> float | Tensor`

Arc tangent, in radians.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atan(0.5)`

## `math.cosh(x) -> float | Tensor`

Hyperbolic cosine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cosh(0.5)`

## `math.sinh(x) -> float | Tensor`

Hyperbolic sine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sinh(0.5)`

## `math.tanh(x) -> float | Tensor`

Hyperbolic tangent.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tanh(0.5)`

## `math.acosh(x) -> float | Tensor`

Inverse hyperbolic cosine.

- domain: x &gt;= 1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acosh(1.5)`

## `math.asinh(x) -> float | Tensor`

Inverse hyperbolic sine.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asinh(0.5)`

## `math.atanh(x) -> float | Tensor`

Inverse hyperbolic tangent.

- domain: x in (-1, 1)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atanh(0.5)`

## `math.exp(x) -> float | Tensor`

e raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp(1.0)`

## `math.exp2(x) -> float | Tensor`

2 raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp2(3.0)`

## `math.expm1(x) -> float | Tensor`

exp(x) - 1, accurate near zero.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.expm1(0.5)`

## `math.ln(x) -> float | Tensor`

Natural logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.ln(2.0)`

## `math.log2(x) -> float | Tensor`

Base-2 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log2(8.0)`

## `math.log10(x) -> float | Tensor`

Base-10 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log10(100.0)`

## `math.log1p(x) -> float | Tensor`

ln(1 + x), accurate near zero.

- domain: x &gt; -1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log1p(0.5)`

## `math.sqrt(x) -> float | Tensor`

Square root.

- domain: x &gt;= 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sqrt(2.0)`

## `math.cbrt(x) -> float | Tensor`

Cube root (defined for negative x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cbrt(-8.0)`

## `math.abs(x) -> float | Tensor`

Absolute value (float kernel).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.abs(-2.5)`

## `math.fabs(x) -> float | Tensor`

Absolute value (float kernel; alias of abs).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fabs(-2.5)`

## `math.fract(x) -> float | Tensor`

Fractional part (x - trunc(x)).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fract(2.75)`

## `math.degrees(x) -> float | Tensor`

Radians to degrees.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.degrees(1.0)`

## `math.rad2deg(x) -> float | Tensor`

Radians to degrees (alias of degrees).

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.rad2deg(1.0)`

## `math.radians(x) -> float | Tensor`

Degrees to radians.

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.radians(180.0)`

## `math.deg2rad(x) -> float | Tensor`

Degrees to radians (alias of radians).

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.deg2rad(180.0)`

## `math.recip(x) -> float | Tensor`

Reciprocal 1/x.

- domain: x != 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.recip(4.0)`

## `math.sign(x) -> float | Tensor`

Sign of x as -1.0, 0.0 (signed zero), or 1.0.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sign(-3.5)`

## `math.sgn(x) -> float | Tensor`

Sign of x (alias of sign).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sgn(-3.5)`

## `math.erf(x) -> float | Tensor`

Gauss error function.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erf(0.5)`

## `math.erfc(x) -> float | Tensor`

Complementary error function 1 - erf(x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erfc(0.5)`

## `math.gamma(x) -> float | Tensor`

Gamma function Γ(x).

- domain: finite real x, not a nonpositive integer; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.gamma(4.5)`

## `math.lgamma(x) -> float | Tensor`

Natural log of |Γ(x)|.

- domain: finite real x, not a nonpositive integer
- shape: elementwise
- returns: `float | Tensor`
- example: `math.lgamma(4.5)`

## `math.log(x, base?) -> float | Tensor`

Natural logarithm, or the base-`base` logarithm with two arguments.

- domain: x &gt; 0; base &gt; 0 and base != 1 when given
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log(81.0, 3.0)`

# binary

## `math.atan2(y, x) -> float | Tensor`

Arc tangent of y/x using both signs to pick the quadrant.

- domain: finite reals (signed zeros respected)
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.atan2(0.75, -0.25)`

## `math.hypot(x, y) -> float | Tensor`

Euclidean norm sqrt(x² + y²) without intermediate overflow.

- domain: finite reals; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.hypot(3.0, 4.0)`

## `math.copysign(magnitude, sign) -> float | Tensor`

Magnitude of the first argument with the sign of the second.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.copysign(3.0, -0.0)`

## `math.pow(base, exponent) -> float | Tensor`

base raised to exponent (float power).

- domain: finite reals; negative base needs an integral exponent; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.pow(2.0, 10.5)`

## `math.fmod(x, y) -> float | Tensor`

C-style remainder with the sign of x.

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.fmod(-7.5, 2.0)`

## `math.remainder(x, y) -> float | Tensor`

IEEE 754 remainder (nearest-multiple, ties to even).

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.remainder(7.0, 2.0)`

## `math.nextafter(x, toward) -> float | Tensor`

Next representable f64 after x toward the second argument.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.nextafter(1.0, 2.0)`

# integer

## `math.factorial(n) -> int`

n! with checked i64 overflow.

- domain: int 0 &lt;= n &lt;= 20 (i64 result)
- shape: scalar
- returns: `int`
- example: `math.factorial(12)`

## `math.comb(n, k) -> int`

Binomial coefficient C(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.comb(10, 3)`

## `math.perm(n, k?) -> int`

Partial permutations P(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (k defaults to n; 0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.perm(10, 3)`

## `math.gcd(values...) -> int`

Greatest common divisor of the arguments.

- domain: any i64 ints (absolute values; 0 with no arguments)
- shape: scalar
- returns: `int`
- example: `math.gcd(12, 18, 30)`

## `math.lcm(values...) -> int`

Least common multiple of the arguments with checked i64 overflow.

- domain: any i64 ints (0 if any argument is 0); checked overflow
- shape: scalar
- returns: `int`
- example: `math.lcm(4, 6)`

## `math.isqrt(n) -> int`

Integer square root: floor of the exact square root.

- domain: int n &gt;= 0
- shape: scalar
- returns: `int`
- example: `math.isqrt(17)`

# rounding

## `math.floor(x) -> int | Tensor`

Largest integer &lt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.floor(2.75)`

## `math.ceil(x) -> int | Tensor`

Smallest integer &gt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.ceil(2.25)`

## `math.trunc(x) -> int | Tensor`

Integer part of x (toward zero).

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.trunc(-2.75)`

## `math.round(x) -> int | Tensor`

Nearest integer, ties to even.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.round(2.5)`

# tensor

## `math.tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `math.tensor([1.0, 2.0])`

## `math.matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `math.matmul(math.eye(2), math.ones([2, 2]))`

## `math.dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `math.dot(math.tensor([1.0, 2.0]), math.tensor([3.0, 4.0]))`

## `math.zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.zeros([2, 3])`

## `math.ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.ones(3)`

## `math.eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.eye(2)`

## `math.arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.arange(4)`

# reduction

## `math.mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `math.mean([1.0, 2.0, 4.0])`

## `math.sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `math.sum([1, 2, 3], start=4)`

# constant

## `math.pi: float`

The circle constant π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.pi`

## `math.e: float`

Euler's number e.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.e`

## `math.tau: float`

The circle constant τ = 2π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.tau`

## `math.inf: float`

Positive infinity (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.inf`

## `math.nan: float`

Quiet NaN (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.nan`



# `similarity`

# `def cosine`

```sema
def cosine(a: list[f64], b: list[f64]) -> f64 !{}
```

**Parameters**

| name | type |
|---|---|
| `a` | `list[f64]` |
| `b` | `list[f64]` |

**Returns** `f64`

**Effects** `!{}`

# `def rank`

```sema
def rank(items: list[Scored]) -> list[Scored] !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[Scored]` |

**Returns** `list[Scored]`

**Effects** `!{}`

# `def take`

```sema
def take(items: list[Scored], n: int) -> list[Scored] !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[Scored]` |
| `n` | `int` |

**Returns** `list[Scored]`

**Effects** `!{}`



# `store`

# `struct GraphRAG`

**Fields**

| field | type | descriptor |
|---|---|---|
| `chunks` | `list[Chunk]` |  |
| `adj` | `dict` |  |
| `proj` | `Tensor` |  |
| `dim` | `int` |  |
| `kdim` | `int` |  |

# `def add_unique`

```sema
def add_unique(seen: dict, out: list[int], id: int) -> None !{}
```

**Parameters**

| name | type |
|---|---|
| `seen` | `dict` |
| `out` | `list[int]` |
| `id` | `int` |

**Returns** `None`

**Effects** `!{}`

# `def build_index`

```sema
def build_index(lines: list[str], dim: int, kdim: int, kn: int) -> GraphRAG !{}
```

**Parameters**

| name | type |
|---|---|
| `lines` | `list[str]` |
| `dim` | `int` |
| `kdim` | `int` |
| `kn` | `int` |

**Returns** `GraphRAG`

**Effects** `!{}`



# `types`

# `struct Chunk`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `int` |  |
| `text` | `str` |  |
| `vec` | `list[f64]` |  |
| `pvec` | `list[f64]` |  |

# `struct Scored`

**Fields**

| field | type | descriptor |
|---|---|---|
| `id` | `int` |  |
| `score` | `f64` |  |

# `struct Answer`

**Fields**

| field | type | descriptor |
|---|---|---|
| `answer` | `str` |  |
| `sources` | `list[int]` |  |
| `scores` | `list[f64]` |  |


