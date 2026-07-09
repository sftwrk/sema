#!/usr/bin/env python3
"""Cross-language parity gate: compares the Sema GraphRAG output against the
Python reference's parity.json. Runs the Sema binary with SEMA_PARITY=1, parses
its PARITY: line, and asserts embeddings match (max abs diff < 1e-9) and the
top-k query source ids are identical.

Run: experiments/graphrag/python/.venv/bin/python3 experiments/graphrag/parity_check.py
"""
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
SEMA_BIN = os.path.join(REPO, "target", "release", "sema")
PARITY_JSON = os.path.join(HERE, "python", "parity.json")
EXAMPLE = os.path.join(REPO, "examples", "graphrag")


def run_sema():
    env = dict(os.environ, SEMA_PARITY="1")
    out = subprocess.run([SEMA_BIN, "run", EXAMPLE], capture_output=True, text=True, env=env)
    for line in out.stdout.splitlines():
        if line.startswith("PARITY:"):
            return json.loads(line[len("PARITY:"):])
    print("no PARITY line from Sema; stderr:\n", out.stderr[-800:])
    sys.exit(1)


def main():
    if not os.path.exists(SEMA_BIN):
        print("build the release binary first: cargo build --release -p sema-cli")
        sys.exit(1)
    ref = json.load(open(PARITY_JSON))
    sema = run_sema()

    failures = []

    # 1. Embeddings — max abs diff per probe.
    ref_emb = ref["embeddings"]
    ref_emb_list = ref_emb if isinstance(ref_emb, list) else list(ref_emb.values())
    for i, sv in enumerate(sema["embeddings"]):
        rv = ref_emb_list[i]
        if len(sv) != len(rv):
            failures.append(f"embedding {i}: length {len(sv)} != {len(rv)}")
            continue
        mad = max(abs(a - b) for a, b in zip(sv, rv))
        status = "OK" if mad < 1e-9 else "FAIL"
        print(f"embedding[{i}] max_abs_diff={mad:.3e}  {status}")
        if mad >= 1e-9:
            failures.append(f"embedding {i}: max abs diff {mad:.3e} >= 1e-9")

    # 2. Query top-k source ids — exact.
    ref_q = ref["queries"]
    ref_sources = [q["sources"] for q in ref_q] if isinstance(ref_q, list) else [ref_q[k]["sources"] for k in ref_q]
    for i, ssrc in enumerate(sema["queries"]):
        rsrc = ref_sources[i]
        status = "OK" if ssrc == rsrc else "FAIL"
        print(f"query[{i}] sema={ssrc} python={rsrc}  {status}")
        if ssrc != rsrc:
            failures.append(f"query {i}: {ssrc} != {rsrc}")

    if failures:
        print("\nPARITY FAILED:")
        for f in failures:
            print("  -", f)
        sys.exit(1)
    print("\nPARITY PASSED — Sema and Python produce identical embeddings and retrieval.")


if __name__ == "__main__":
    main()
