"""GraphRAG reference implementation (pure Python standard library only).

This is the *reference* side of a Python-vs-Sema parity/performance experiment.
It follows experiments/graphrag/SPEC.md EXACTLY so that results are
bit-comparable against the Sema tree-walking interpreter implementation.

Constraints (deliberate):
  * Pure Python stdlib only -- no numpy/torch. All vector math (dot, norm,
    projection matmul) is written out in plain Python so this is an honest
    interpreter-vs-interpreter comparison.
  * Fully deterministic: no RNG, no network. FNV-1a hashing with explicit
    64-bit wrapping, fixed loop orders, and deterministic tie-breaking.

Ambiguities resolved (chosen for cross-language determinism):
  * Chunk ids are 0-based integers assigned in corpus (file line) order.
  * Corpus lines are read from examples/graphrag/corpus.txt, each `str`-ipped
    of surrounding whitespace; empty lines are skipped (yields 24 chunks).
  * Sorting everywhere is descending by score, ties broken by ascending id,
    implemented with key=(-score, id).
"""

import math
import os
import re
import time

# --- constants -------------------------------------------------------------

D = 96                       # embedding dimension
K = 32                       # projected dimension (Johnson-Lindenstrauss)

FNV_OFFSET = 0xcbf29ce484222325
FNV_PRIME = 0x100000001b3
MASK64 = 0xFFFFFFFFFFFFFFFF   # 2**64 - 1
MASK63 = 0x7FFFFFFFFFFFFFFF   # non-negative mask

_TOKEN_RE = re.compile(r"[a-z0-9_-]+")

# corpus path computed relative to this file:
#   .../sema/experiments/graphrag/python/graphrag.py
#   -> up 3 dirs gives .../sema, then examples/graphrag/corpus.txt
_HERE = os.path.dirname(os.path.abspath(__file__))
_SEMA_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(_HERE)))
CORPUS_PATH = os.path.join(_SEMA_ROOT, "examples", "graphrag", "corpus.txt")


# --- 1. tokenization -------------------------------------------------------

def tokens(text):
    """Lowercase, then maximal runs of [a-z0-9_-]."""
    return _TOKEN_RE.findall(text.lower())


# --- 2. hashing: FNV-1a (64-bit) ------------------------------------------

def fnv1a(data):
    """FNV-1a over a bytes-like object, wrapping to 64 bits each step."""
    h = FNV_OFFSET
    for b in data:                       # iterating bytes yields ints 0..255
        h = (h ^ b) & MASK64
        h = (h * FNV_PRIME) & MASK64
    return h


def hash_int(s):
    """Non-negative 63-bit hash of a string's UTF-8 bytes."""
    return fnv1a(s.encode("utf-8")) & MASK63


# --- 3. embedding: feature hashing ----------------------------------------

def l2_normalize(v):
    """L2-normalize; norm sum iterates index 0..len(v) in order."""
    n = 0.0
    for i in range(len(v)):
        n += v[i] * v[i]
    n = math.sqrt(n)
    if n == 0.0:
        return v
    return [x / n for x in v]


def embed(text, d=D):
    """Feature-hash `text` into a D-dim L2-normalized vector."""
    v = [0.0] * d
    for t in tokens(text):
        v[hash_int(t) % d] += 1.0
    return l2_normalize(v)


# --- 4. projection: deterministic Johnson-Lindenstrauss (D -> K) ----------

def proj_entry(i, j):
    h = hash_int("proj:" + str(i) + ":" + str(j))
    u = (h % 1000003) / 1000003.0        # in [0, 1)
    return (u * 2.0 - 1.0) / math.sqrt(K)


def build_projection(k=K, d=D):
    """K rows x D cols projection matrix, deterministic per proj_entry."""
    return [[proj_entry(i, j) for j in range(d)] for i in range(k)]


# Built once at import time; deterministic, so it is a module constant.
P = build_projection()


def project(v, matrix=None):
    """Project length-D vector `v` to length-K. i-outer / j-inner loop order."""
    mat = P if matrix is None else matrix
    out = [0.0] * K
    for i in range(K):
        s = 0.0
        row = mat[i]
        for j in range(D):
            s += row[j] * v[j]
        out[i] = s
    return out


# --- 5. cosine similarity --------------------------------------------------

def dot(a, b):
    s = 0.0
    for i in range(len(a)):
        s += a[i] * b[i]
    return s


def cosine(a, b):
    d = dot(a, b)
    na = math.sqrt(dot(a, a))
    nb = math.sqrt(dot(b, b))
    if na == 0.0 or nb == 0.0:
        return 0.0
    return d / (na * nb)


# --- 6/7. vector store + kNN graph ----------------------------------------

class Chunk:
    __slots__ = ("id", "text", "vec", "pvec")

    def __init__(self, cid, text, vec, pvec):
        self.id = cid
        self.text = text
        self.vec = vec
        self.pvec = pvec


class VectorStore:
    def __init__(self):
        self.chunks = []
        self._by_id = {}
        self.neighbors = {}

    def add(self, cid, text):
        vec = embed(text)
        pvec = project(vec)
        c = Chunk(cid, text, vec, pvec)
        self.chunks.append(c)
        self._by_id[cid] = c
        return c

    def get(self, cid):
        return self._by_id[cid]

    def search(self, query_vec, query_pvec, top_k, coarse_m=None):
        """Coarse-to-fine cosine search. Returns [(id, fine_score), ...]."""
        if coarse_m is None:
            coarse_m = 3 * top_k
        # coarse: rank all by cosine in projected space (cheap)
        coarse = [(cosine(query_pvec, c.pvec), c.id) for c in self.chunks]
        coarse.sort(key=lambda t: (-t[0], t[1]))
        candidates = [cid for (_, cid) in coarse[:coarse_m]]
        # fine: re-rank candidates by cosine in full space
        fine = [(cosine(query_vec, self._by_id[cid].vec), cid)
                for cid in candidates]
        fine.sort(key=lambda t: (-t[0], t[1]))
        return [(cid, score) for (score, cid) in fine[:top_k]]

    def build_graph(self, k_neighbors=3):
        """kNN similarity graph: id -> [neighbor id, ...]."""
        self.neighbors = {}
        for a in self.chunks:
            scored = [(cosine(a.vec, b.vec), b.id)
                      for b in self.chunks if b.id != a.id]
            scored.sort(key=lambda t: (-t[0], t[1]))
            self.neighbors[a.id] = [cid for (_, cid) in scored[:k_neighbors]]
        return self.neighbors


# --- corpus loading --------------------------------------------------------

def load_corpus(path=None):
    """Read corpus lines (one paragraph per non-empty line)."""
    if path is None:
        path = CORPUS_PATH
    lines = []
    with open(path, "r", encoding="utf-8") as f:
        for raw in f:
            s = raw.strip()
            if s:
                lines.append(s)
    return lines


# --- 8/9. GraphRAG: retrieval + query API ---------------------------------

class GraphRAG:
    def __init__(self, corpus=None):
        self.corpus = corpus if corpus is not None else load_corpus()
        self.store = VectorStore()
        self.built = False

    # ---- index build (embed + project + graph) ----
    def build_index(self):
        """Build the full index; returns wall-clock build time in ms."""
        t0 = time.perf_counter()
        for cid, text in enumerate(self.corpus):
            self.store.add(cid, text)
        self.store.build_graph(3)
        t1 = time.perf_counter()
        self.built = True
        return (t1 - t0) * 1000.0

    @property
    def neighbors(self):
        return self.store.neighbors

    # ---- graph-expanded retrieval ----
    def retrieve(self, question, top_k=3):
        """Returns [(id, score), ...] in retrieved order (desc, tie asc id)."""
        qv = embed(question)
        qp = project(qv)
        seeds = self.store.search(qv, qp, top_k)
        seed_ids = [cid for (cid, _) in seeds]
        expanded = set(seed_ids)
        for s in seed_ids:
            for nb in self.store.neighbors[s]:
                expanded.add(nb)
        scored = [(cosine(qv, self.store.get(cid).vec), cid)
                  for cid in expanded]
        scored.sort(key=lambda t: (-t[0], t[1]))
        return [(cid, score) for (score, cid) in scored[:top_k]]

    # ---- query endpoint ----
    def query(self, question, top_k=3):
        results = self.retrieve(question, top_k)
        sources = [cid for (cid, _) in results]
        scores = [round(score, 6) for (_, score) in results]
        answer = self.store.get(sources[0]).text if sources else ""
        return {"answer": answer, "sources": sources, "scores": scores}

    # ---- lexical search ----
    def full_text_search(self, term):
        t = term.lower()
        ids = [c.id for c in self.store.chunks if t in c.text.lower()]
        ids.sort()
        return ids

    # ---- timing helper for the fixed query set ----
    def run_queries(self, queries, top_k=3):
        """Run queries; returns (results, total_ms)."""
        t0 = time.perf_counter()
        results = [self.query(q, top_k) for q in queries]
        t1 = time.perf_counter()
        return results, (t1 - t0) * 1000.0


if __name__ == "__main__":
    rag = GraphRAG()
    print("corpus lines:", len(rag.corpus))
    build_ms = rag.build_index()
    print("index build: %.3f ms" % build_ms)
    for q in ["approximate nearest neighbor graph"]:
        print(q, "->", rag.query(q))
