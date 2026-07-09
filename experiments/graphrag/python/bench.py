"""Benchmark: index build + fixed query set, wall-clock in ms.

Run: .venv/bin/python3 bench.py
"""

import graphrag as g

# FIXED query set (verbatim; shared with the Sema implementation).
QUERIES = [
    "approximate nearest neighbor graph",
    "how does retrieval augmented generation work",
    "quantized models on apple gpu",
    "cosine similarity of normalized embeddings",
    "memory safety in language runtimes",
]

TOP_K = 3


def main():
    rag = g.GraphRAG()
    print("corpus lines: %d" % len(rag.corpus))

    build_ms = rag.build_index()
    print("index build : %8.3f ms" % build_ms)

    results, total_ms = rag.run_queries(QUERIES, top_k=TOP_K)

    print("")
    print("query set (top_k=%d):" % TOP_K)
    per_query_total = 0.0
    for q in QUERIES:
        # per-query timing (re-run individually for a per-item number)
        _, one_ms = rag.run_queries([q], top_k=TOP_K)
        per_query_total += one_ms
        out = rag.query(q, top_k=TOP_K)
        print("  %8.3f ms | sources=%-12s | %s"
              % (one_ms, str(out["sources"]), q))

    print("")
    print("queries total (batched): %8.3f ms" % total_ms)
    print("queries total (summed) : %8.3f ms" % per_query_total)
    print("index+queries          : %8.3f ms" % (build_ms + total_ms))


if __name__ == "__main__":
    main()
