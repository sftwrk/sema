#!/usr/bin/env python3
"""Faithful, stdlib-only reference for citation provenance.

Transcribed from `_build_url_to_id_mapping` and `_rewrite_text_with_global_ids`
helpers: assign each unique source
URL a stable global id (first-seen order), then rewrite each search result's
local `[n]` citation markers to the global ids by exact-position splice.

Run via the operator-named interpreter:  "$SEMA_PYTHON" provenance_ref.py
"""
from __future__ import annotations


class Cit:
    """Mirrors a Citation: a URL and the [start, end) span of its
    `[n]` marker in the text."""

    def __init__(self, url: str, start: int, end: int):
        self.url = url
        self.start = start
        self.end = end


def build_url_to_id(results, existing=None):
    url_to_id = dict(existing) if existing else {}
    next_id = max(url_to_id.values(), default=0) + 1
    for _text, cits in results:
        for c in cits:
            if c.url not in url_to_id:
                url_to_id[c.url] = next_id
                next_id += 1
    return url_to_id


def rewrite(text, cits, url_to_id):
    if not text or not cits:
        return text
    for c in sorted(cits, key=lambda c: c.start, reverse=True):
        gid = url_to_id.get(c.url)
        if gid is not None:
            text = text[: c.start] + f"[{gid}]" + text[c.end :]
    return text


# The fixed corpus both implementations consume. Text1 remaps y.com 1->2 and
# z.com 2->3, so the rewrite is observable.
RESULTS = [
    ("P [1] Q [2]", [Cit("x.com", 2, 5), Cit("y.com", 8, 11)]),
    ("R [1] S [2]", [Cit("y.com", 2, 5), Cit("z.com", 8, 11)]),
]


def main() -> None:
    url_to_id = build_url_to_id(RESULTS)
    by_id = sorted(url_to_id.items(), key=lambda kv: kv[1])
    ids = [str(i) for _, i in by_id]
    urls = [u for u, _ in by_id]
    rewritten = [rewrite(text, cits, url_to_id) for text, cits in RESULTS]
    print("ids=" + ",".join(ids))
    print("urls=" + ",".join(urls))
    print("rewritten=" + "|".join(rewritten))


if __name__ == "__main__":
    main()
