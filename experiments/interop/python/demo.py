"""A plain Python program that uses the Sema GraphRAG module as if it were a
Python library. Nothing here reveals that the retrieval engine is written in a
different language — that is the interop goal.

Run:  experiments/graphrag/python/.venv/bin/python3 experiments/interop/python/demo.py
"""

from sema_bridge import SemaModule


def main() -> None:
    # One line to bring a Sema module into a Python program. The Sema runtime is
    # started once here and reused for every call below (serve mode), then torn
    # down automatically at exit.
    rag = SemaModule("examples/graphrag")
    print(f"(transport: {rag.transport})\n")

    questions = [
        "approximate nearest neighbor graph",
        "quantized models on apple gpu",
        "memory safety in language runtimes",
    ]
    print("== Python calling Sema GraphRAG.query ==")
    for q in questions:
        ans = rag.query(q)
        print(f"  Q: {q}")
        print(f"     sources={ans['sources']}  answer={ans['answer'][:70]}...")

    print("== Python calling Sema GraphRAG.search (full-text) ==")
    for term in ["cosine", "graph", "metal"]:
        print(f"  '{term}' -> {rag.search(term)['ids']}")


if __name__ == "__main__":
    main()
