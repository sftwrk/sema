#!/usr/bin/env python3
"""Reference implementation of memoized step execution, stdlib-only.

Pipelines whose steps are expensive model calls wrap each step in a keyed lookup:
if this key was computed before, hand back the stored value; otherwise run the
body once, keep the result, and return it. Two things about that are worth
pinning down — the value sequence a repeated-key workload produces, and how many
times the body actually ran.

Equivalence oracle for `std.cache`, where the same behaviour is a `memoize`
decorator over the `memory` store (`../cache/src/main.sema`), making caching a
library concern rather than a set of hand-managed files.

Run via the operator-named interpreter:  "$SEMA_PYTHON" cache_ref.py
"""
from __future__ import annotations


class Memo:
    """Keyed value store that runs the supplied body only when a key is missing."""

    def __init__(self) -> None:
        self.entries = {}
        self.evaluations = 0

    def fetch(self, key, body, *args):
        try:
            return self.entries[key]
        except KeyError:
            self.evaluations += 1
            self.entries[key] = value = body(*args)
            return value


def twice(n: int) -> int:
    return n * 2


QUERIES = [1, 1, 2, 1, 2, 3]


def main() -> None:
    memo = Memo()
    values = [memo.fetch(n, twice, n) for n in QUERIES]
    print("results=" + ",".join(map(str, values)))
    print(f"misses={memo.evaluations}")


if __name__ == "__main__":
    main()
