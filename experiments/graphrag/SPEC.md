# GraphRAG parity experiment — shared specification

Two one-to-one implementations of a small **GraphRAG** backend (vector store +
kNN graph + retrieval + projection + semantic/full-text search + a query API),
one in **Python** (reference), one in **Sema**. Both implement *exactly* this
spec so results are bit-comparable and performance is measured head to head.

Everything is **deterministic** (no RNG, no network) so the two implementations
produce identical integer hashes and float results (same op order → same IEEE-754
result), which is what makes "parity" checkable.

## 1. Tokenization

`tokens(text)` = lowercase the text, then take maximal runs of characters in
`[a-z0-9_-]` (ASCII alphanumeric plus `_` and `-`). Everything else is a
separator. (Sema builtin `tokens()` == Python `re.findall(r"[a-z0-9_-]+", text.lower())`.)

## 2. Hashing — FNV-1a (64-bit)

```
FNV_OFFSET = 0xcbf29ce484222325
FNV_PRIME  = 0x100000001b3
fnv1a(bytes):
    h = FNV_OFFSET
    for b in bytes:            # UTF-8 bytes
        h = (h XOR b) mod 2^64
        h = (h * FNV_PRIME) mod 2^64
    return h
hash_int(s) = fnv1a(utf8(s)) AND 0x7FFFFFFFFFFFFFFF     # non-negative
```

Sema builtin `hash_int(s)`; Python replicates the loop with `& 0xFFFFFFFFFFFFFFFF`
each step then `& 0x7FFFFFFFFFFFFFFF`.

## 3. Embedding — feature hashing (dim D = 96)

```
embed(text, D):
    v = [0.0] * D
    for t in tokens(text):
        v[hash_int(t) % D] += 1.0
    return l2_normalize(v)
l2_normalize(v):
    n = sqrt(sum(x*x for x in v))
    return v if n == 0 else [x / n for x in v]
```

Sum for the norm iterates `v` in index order 0..D in both languages.

## 4. Projection — deterministic Johnson–Lindenstrauss (D → K, K = 32)

Projection matrix `P` is `K` rows × `D` cols, generated deterministically:

```
proj_entry(i, j):
    h = hash_int("proj:" + str(i) + ":" + str(j))
    u = (h mod 1_000_003) / 1_000_003.0          # in [0, 1)
    return (u * 2.0 - 1.0) / sqrt(K)             # in [-1/sqrt(K), 1/sqrt(K))
project(v):                                       # v is length D
    out = [0.0] * K
    for i in 0..K:
        s = 0.0
        for j in 0..D:
            s += P[i][j] * v[j]
        out[i] = s
    return out                                    # length K
```

Loop order fixed (i outer, j inner) so both languages sum identically. Sema may
compute this as `matmul(P, v)` (a `[K,D] x [D]` product) — same arithmetic.

## 5. Cosine similarity

```
cosine(a, b):
    d = dot(a, b); na = sqrt(dot(a,a)); nb = sqrt(dot(b,b))
    return 0.0 if na == 0 or nb == 0 else d / (na * nb)
```

## 6. Vector store — coarse-to-fine search

Each chunk stores `id`, `text`, full vector `vec` (dim D), projected `pvec` (dim K).

```
search(query_vec, query_pvec, top_k, coarse_m = 3*top_k):
    # coarse: rank all by cosine in projected space (cheap), take top coarse_m
    candidates = top-coarse_m ids by cosine(query_pvec, chunk.pvec)
    # fine: re-rank candidates by cosine in full space, take top_k
    return top-top_k of candidates by cosine(query_vec, chunk.vec)
```

Sorting is descending by score; ties broken by **ascending id** (so both
languages produce identical ordering even on exact ties).

## 7. kNN similarity graph (the "graph" in GraphRAG)

```
build_graph(k_neighbors = 3):
    for each node a:
        neighbors[a] = top-k_neighbors ids b != a by cosine(a.vec, b.vec)
                       (desc score, tie-break ascending id)
```

Adjacency is `id -> [id, ...]`.

## 8. GraphRAG retrieval (graph-expanded)

```
retrieve(question, top_k = 3):
    qv = embed(question, D); qp = project(qv)
    seeds = search(qv, qp, top_k)                  # coarse-to-fine
    expanded = set(seeds)
    for s in seeds: expanded |= neighbors[s]       # 1-hop graph expansion
    return top-top_k of expanded by cosine(qv, chunk.vec)   # desc, tie asc id
```

## 9. Query API (the endpoint handler)

```
query(question, top_k = 3) -> {
    answer:  extractive answer = the text of the #1 retrieved chunk,
    sources: [chunk ids in retrieved order],
    scores:  [cosine(qv, chunk.vec) rounded to 6 dp, in retrieved order],
}
full_text_search(term) -> [chunk ids whose text (lowercased) contains term (lowercased)], ascending id
```

The Sema build additionally exposes this over HTTP via `http.serve(port, handler)`:
`GET /query?q=...` and `GET /search?q=...` returning JSON. (Optional real-LLM
answer generation via the candle backend is a separate, non-default path.)

## 10. Corpus

24 short "paper paragraph" strings, defined identically (verbatim) in both
implementations (see `corpus` in each source). Topics span ML/systems so
retrieval is discriminating.

## 11. What is measured

- **Parity:** identical `embed` vectors (max abs diff < 1e-9), identical top-k
  ids for a fixed query set, identical `full_text_search` results.
- **Performance:** wall-clock for (a) index build (embed + project + graph for
  the whole corpus) and (b) running the fixed query set, reported for both.
- **Correctness:** both test suites green (Python pytest, Sema fixture test).
