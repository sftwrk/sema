"""Generate parity.json for cross-language (Python vs Sema) parity checking.

Run: .venv/bin/python3 make_parity.py
Writes parity.json next to this file.
"""

import json
import os

import graphrag as g

PROBE_TEXTS = [
    "transformer self attention",
    "vector database cosine",
    "rust memory safety",
]

QUERIES = [
    "approximate nearest neighbor graph",
    "how does retrieval augmented generation work",
    "quantized models on apple gpu",
    "cosine similarity of normalized embeddings",
    "memory safety in language runtimes",
]

FTS_TERMS = ["graph", "cosine", "quantized", "metal"]

TOP_K = 3

OUT_PATH = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                        "parity.json")


def main():
    rag = g.GraphRAG()
    build_ms = rag.build_index()

    # embeddings: full-precision D=96 vectors for probe texts
    embeddings = {text: g.embed(text) for text in PROBE_TEXTS}

    # queries: run the fixed set and time the whole set together
    results, queries_ms = rag.run_queries(QUERIES, top_k=TOP_K)
    queries = {}
    for q, out in zip(QUERIES, results):
        queries[q] = {
            "sources": out["sources"],
            "scores": out["scores"],          # already rounded to 6 dp
            "answer": out["answer"],
        }

    # full-text search id lists
    fts = {term: rag.full_text_search(term) for term in FTS_TERMS}

    payload = {
        "meta": {
            "D": g.D,
            "K": g.K,
            "top_k": TOP_K,
            "corpus_len": len(rag.corpus),
        },
        "embeddings": embeddings,
        "queries": queries,
        "fts": fts,
        "timings_ms": {
            "index_build": build_ms,
            "queries_total": queries_ms,
        },
    }

    with open(OUT_PATH, "w", encoding="utf-8") as f:
        json.dump(payload, f, indent=2, ensure_ascii=False)
        f.write("\n")

    print("wrote", OUT_PATH)
    print("keys:", list(payload.keys()))


if __name__ == "__main__":
    main()
