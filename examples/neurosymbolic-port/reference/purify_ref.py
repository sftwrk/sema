#!/usr/bin/env python3
"""Reference implementation of citation-union renumbering, stdlib-only.

Deduplicating a pile of extracted facts has two halves. One is pluggable and
non-deterministic: embed the facts, cluster the embeddings, ask a model to merge
each cluster into a single statement. The other is bookkeeping that has to be
exactly right — rebuild the fact list with fresh sequential ids, keep one
representative per cluster, and give each merged fact the union of its members'
citation ids, duplicates dropped and first-seen order kept. Only the bookkeeping
can be pinned down by an equivalence test, so the clustering arrives as a fixed
input here.

Equivalence oracle for `../purify/src/main.sema`. In practice the native
`semantic.cluster`/`dedup` verbs produce the clustering, and they are tested
behaviourally on the Sema side. The fixture makes the dedup observable: two of its
three clusters merge a pair of facts, and the pair in the last cluster shares one
citation id, so the union has to drop the repeat.

Run via the operator-named interpreter:  "$SEMA_PYTHON" purify_ref.py
"""
from __future__ import annotations

from typing import NamedTuple


class Fact(NamedTuple):
    subject: str
    value: str
    citation: int


FACTS = [
    Fact("A", "X", 10),
    Fact("B", "Y", 11),
    Fact("A2", "X2", 12),
    Fact("C", "Z", 13),
    Fact("C2", "Z2", 13),
]
CLUSTERS = [[0, 2], [1], [3, 4]]


def consolidate(facts, clusters):
    """Collapse each cluster onto its first member and union the citations behind it.

    Returns the merged facts in cluster order plus a map from each merged fact's
    1-based id to the citation ids it stands for.
    """
    merged = []
    citations = {}
    for merged_id, members in enumerate(clusters, start=1):
        union = list(dict.fromkeys(facts[index].citation for index in members))
        keeper = facts[members[0]]
        merged.append(keeper._replace(citation=union[0]))
        citations[merged_id] = union
    return merged, citations


def main() -> None:
    merged, citations = consolidate(FACTS, CLUSTERS)
    print(f"count={len(merged)}")
    for merged_id, fact in enumerate(merged, start=1):
        print(f"f{merged_id}={fact.value}|{fact.citation}")
    for merged_id in sorted(citations):
        print(f"cmap{merged_id}=" + ",".join(str(cid) for cid in citations[merged_id]))


if __name__ == "__main__":
    main()
