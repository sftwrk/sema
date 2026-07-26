#!/usr/bin/env python3
"""Faithful, stdlib-only reference for the deterministic core of a
`WriteExecutor._purify_facts` routine.

`_purify_facts` embeds facts, clusters them (HDBSCAN), LLM-merges each cluster,
then rebuilds the fact list with new sequential ids and a citation map that unions
every source fact's citation id (order-preserving dedup). The clustering backend
(HDBSCAN) and the merge decision (an LLM) are non-deterministic and pluggable —
out of scope for exact equivalence. What IS deterministic and must be correct is
the **citation-union + renumber** logic (lines 503-546 of the original): given a
clustering, produce merged facts + a citation map. That is what this reference and
the Sema port (`../purify/src/main.sema`) both implement, over the SAME fixed
clustering, and are proven identical (`equiv_purify`). The native `semantic.cluster`
/`dedup` verbs (design ⑧) supply the clustering in practice; they are tested
behaviorally in Sema.

Run via the operator-named interpreter:  "$SEMA_PYTHON" purify_ref.py
"""
from __future__ import annotations

# (subject, value, citation_id). Group [0,2] and [3,4] merge; [3,4] share cid 13
# so the union must dedup it.
FACTS = [
    ("A", "X", 10),
    ("B", "Y", 11),
    ("A2", "X2", 12),
    ("C", "Z", 13),
    ("C2", "Z2", 13),
]
CLUSTERING = [[0, 2], [1], [3, 4]]


def purify(facts, clustering):
    new_facts = []
    citation_map = {}
    k = 1
    for group in clustering:
        cids = []
        for idx in group:
            cid = facts[idx][2]
            if cid not in cids:  # order-preserving dedup
                cids.append(cid)
        rep = facts[group[0]]  # representative = first member
        new_facts.append((rep[0], rep[1], cids[0]))
        citation_map[k] = cids
        k += 1
    return new_facts, citation_map


def main() -> None:
    new_facts, cmap = purify(FACTS, CLUSTERING)
    print("count=" + str(len(new_facts)))
    for i, (_subj, val, cid) in enumerate(new_facts, 1):
        print(f"f{i}={val}|{cid}")
    for i in range(1, len(new_facts) + 1):
        print(f"cmap{i}=" + ",".join(str(c) for c in cmap[i]))


if __name__ == "__main__":
    main()
