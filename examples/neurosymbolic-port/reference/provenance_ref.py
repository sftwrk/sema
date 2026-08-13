#!/usr/bin/env python3
"""Reference implementation of citation-id allocation and marker rewriting, stdlib-only.

Passages retrieved by separate searches each arrive numbered from their own local
`[1]`, so merging them means giving every distinct URL one stable global id —
first appearance wins — and splicing those global ids over the local markers.
Splicing from the rightmost span leftwards keeps the recorded spans valid while
the text underneath them is being edited.

Equivalence oracle for `std.provenance` (`../provenance/src/main.sema`). The
fixture makes the rewrite observable: the second passage cites one URL already
seen and one that is new, so its local 1 and 2 come out as 2 and 3.

Run via the operator-named interpreter:  "$SEMA_PYTHON" provenance_ref.py
"""
from __future__ import annotations

from itertools import count
from operator import attrgetter
from typing import NamedTuple


class Marker(NamedTuple):
    """One citation: the URL it points at and the half-open span of its `[n]` marker."""

    url: str
    begin: int
    end: int


def cited_urls(passages):
    """Every cited URL, in the order the passages mention them."""
    return (marker.url for _text, markers in passages for marker in markers)


def allocate_ids(passages, known=None):
    """Give each distinct URL a global id, continuing past any already assigned."""
    ids = dict(known) if known else {}
    fresh = count(max(ids.values(), default=0) + 1)
    for url in cited_urls(passages):
        if url not in ids:
            ids[url] = next(fresh)
    return ids


def relabel(text, markers, ids):
    """Overwrite each local marker with its global id, rightmost span first."""
    if not (text and markers):
        return text
    for marker in sorted(markers, key=attrgetter("begin"), reverse=True):
        global_id = ids.get(marker.url)
        if global_id is not None:
            text = f"{text[:marker.begin]}[{global_id}]{text[marker.end:]}"
    return text


PASSAGES = [
    ("P [1] Q [2]", [Marker("x.com", 2, 5), Marker("y.com", 8, 11)]),
    ("R [1] S [2]", [Marker("y.com", 2, 5), Marker("z.com", 8, 11)]),
]


def main() -> None:
    ids = allocate_ids(PASSAGES)
    by_id = sorted(ids, key=ids.get)
    print("ids=" + ",".join(str(ids[url]) for url in by_id))
    print("urls=" + ",".join(by_id))
    print("rewritten=" + "|".join(relabel(text, markers, ids) for text, markers in PASSAGES))


if __name__ == "__main__":
    main()
