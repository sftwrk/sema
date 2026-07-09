"""Plain-assert test suite for the GraphRAG reference implementation.

Run: .venv/bin/python3 test_graphrag.py
Prints "ALL TESTS PASSED" and exits 0 on success; raises AssertionError
(non-zero exit) on failure. No pytest.
"""

import math
import sys

import graphrag as g

EPS = 1e-9


def test_tokenization():
    assert g.tokens("Hello, World-2!") == ["hello", "world-2"]
    assert g.tokens("A_b c") == ["a_b", "c"]
    assert g.tokens("") == []


def test_hashing_deterministic_and_nonnegative():
    h1 = g.hash_int("cosine")
    h2 = g.hash_int("cosine")
    assert h1 == h2
    assert h1 >= 0
    assert h1 <= g.MASK63
    # known FNV-1a check: fnv1a("") == FNV offset basis
    assert g.fnv1a(b"") == g.FNV_OFFSET
    # one-step reference value for a single byte 'a' (0x61)
    ref = ((g.FNV_OFFSET ^ 0x61) & g.MASK64) * g.FNV_PRIME & g.MASK64
    assert g.fnv1a(b"a") == ref


def test_embedding_is_l2_normalized():
    v = g.embed("transformer self attention")
    assert len(v) == g.D
    norm = math.sqrt(sum(x * x for x in v))
    assert abs(norm - 1.0) < EPS, norm


def test_embed_identical_text_identical_vector():
    a = g.embed("vector database cosine")
    b = g.embed("vector database cosine")
    assert a == b


def test_embed_empty_text_is_zero_vector():
    v = g.embed("!!! ???")   # no valid tokens
    assert len(v) == g.D
    assert all(x == 0.0 for x in v)


def test_cosine_self_is_one():
    x = g.embed("rust memory safety")
    c = g.cosine(x, x)
    assert abs(c - 1.0) < EPS, c   # IEEE rounding: 1.0000000000000002, not exact


def test_cosine_zero_guard():
    z = [0.0] * g.D
    x = g.embed("metal apple gpu")
    assert g.cosine(z, x) == 0.0
    assert g.cosine(x, z) == 0.0


def test_projection_length_is_K():
    v = g.embed("cosine similarity of normalized embeddings")
    p = g.project(v)
    assert len(p) == g.K


def test_projection_deterministic():
    v = g.embed("random projections johnson lindenstrauss")
    assert g.project(v) == g.project(v)


def test_full_text_search_finds_known_terms():
    rag = g.GraphRAG()
    rag.build_index()
    cosine_ids = rag.full_text_search("cosine")
    assert cosine_ids, "expected 'cosine' to appear in the corpus"
    # ascending id order
    assert cosine_ids == sorted(cosine_ids)
    # each returned chunk actually contains the term (case-insensitive)
    for cid in cosine_ids:
        assert "cosine" in rag.store.get(cid).text.lower()
    # a term that appears in exactly one line
    metal_ids = rag.full_text_search("metal")
    assert metal_ids, "expected 'metal' to appear in the corpus"
    for cid in metal_ids:
        assert "metal" in rag.store.get(cid).text.lower()
    # unknown term -> empty
    assert rag.full_text_search("zzzznotpresent") == []
    # case-insensitive
    assert rag.full_text_search("COSINE") == cosine_ids


def test_retrieve_topk_descending_scores():
    rag = g.GraphRAG()
    rag.build_index()
    results = rag.retrieve("approximate nearest neighbor graph", top_k=3)
    assert len(results) == 3
    ids = [cid for (cid, _) in results]
    scores = [s for (_, s) in results]
    # ids are valid and unique
    assert len(set(ids)) == len(ids)
    for cid in ids:
        assert 0 <= cid < len(rag.corpus)
    # descending scores, ties broken by ascending id
    for a in range(len(results) - 1):
        sa, ia = scores[a], ids[a]
        sb, ib = scores[a + 1], ids[a + 1]
        assert (sa > sb) or (abs(sa - sb) < EPS and ia < ib), (results,)


def test_query_api_shape():
    rag = g.GraphRAG()
    rag.build_index()
    out = rag.query("how does retrieval augmented generation work", top_k=3)
    assert set(out.keys()) == {"answer", "sources", "scores"}
    assert len(out["sources"]) == 3
    assert len(out["scores"]) == 3
    # answer is the text of the #1 retrieved chunk
    assert out["answer"] == rag.store.get(out["sources"][0]).text
    # scores are rounded to 6 dp
    for s in out["scores"]:
        assert round(s, 6) == s


def test_graph_shape():
    rag = g.GraphRAG()
    rag.build_index()
    assert len(rag.neighbors) == len(rag.corpus)
    for cid, nbrs in rag.neighbors.items():
        assert len(nbrs) == 3
        assert cid not in nbrs            # no self loops
        assert len(set(nbrs)) == 3        # distinct neighbors


def main():
    tests = [v for name, v in sorted(globals().items())
             if name.startswith("test_") and callable(v)]
    for t in tests:
        t()
        print("ok  -", t.__name__)
    print("ALL TESTS PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
