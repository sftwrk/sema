#!/usr/bin/env python3
"""Faithful, stdlib-only reference for step caching.

Mirrors `SearchUtils.cache_or_load(path, fn, *args)`: if a key is present return
the cached value, else compute once, store, and return. The whole deep/shallow
search wraps every step in this. In Sema it is a `memoize` decorator over the
`memory` store (see ../cache/src/main.sema) — caching becomes a library concern,
not hand-built pickle paths.

The golden reports the computed results for a repeated-key sequence plus the miss
count (how many times the body actually ran).

Run via the operator-named interpreter:  "$SEMA_PYTHON" cache_ref.py
"""
from __future__ import annotations


class Cache:
    def __init__(self):
        self.store = {}
        self.misses = 0

    def cache_or_load(self, key, fn, *args):
        if key in self.store:
            return self.store[key]
        self.misses += 1
        value = fn(*args)
        self.store[key] = value
        return value


def double(x: int) -> int:
    return x * 2


INPUTS = [1, 1, 2, 1, 2, 3]


def main() -> None:
    c = Cache()
    results = [c.cache_or_load(x, double, x) for x in INPUTS]
    print("results=" + ",".join(str(r) for r in results))
    print("misses=" + str(c.misses))


if __name__ == "__main__":
    main()
