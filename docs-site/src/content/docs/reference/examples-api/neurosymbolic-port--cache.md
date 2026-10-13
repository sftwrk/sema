---
title: "neurosymbolic-port--cache"
description: "Cache. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 29
---

> Cache. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/cache/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/cache/src/main.sema), lines 1–25 of 25. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ③ — caching via the stdlib `memoize` decorator.

Imports `memoize` from `std.cache` and applies it as a decorator to `double`; the
equivalence test proves the stdlib decorator matches a hand-rolled pickle
memoization helper (same results, one body execution per distinct key).
"""

from std.cache import memoize
from std.collections import join_ints

# `misses` counts how many times the body actually ran (cache misses).
@memoize
def double(x: int) -> int !{memory.read, memory.write}:
    memory.set("misses", memory.get("misses") + 1)
    return x * 2

def main() !{memory.read, memory.write}:
    memory.set("misses", 0)
    mut results: list[int] = []
    for x in [1, 1, 2, 1, 2, 3]:
        results.append(double(x))
    return "results=" + join_ints(results, ",") + "\nmisses=" + str(memory.get("misses"))

test "memoization executes once per distinct key":
    ensure main() == "results=2,2,4,2,4,6\nmisses=3"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/cache) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `main`
- `native-agent`
- `native-binary`
- `native-clock`
- `native-code`
- `native-config`
- `native-crypto`
- `native-csv`
- `native-db`
- `native-env`
- `native-event`
- `native-fs`
- `native-http`
- `native-io`
- `native-json`
- `native-log`
- `native-mcp`
- `native-memory`
- `native-net`
- `native-observe`
- `native-package`
- `native-path`
- `native-physics`
- `native-proc`
- `native-protocol`
- `native-receiver-bytes`
- `native-receiver-code`
- `native-receiver-dict`
- `native-receiver-list`
- `native-receiver-model`
- `native-receiver-physics-field`
- `native-receiver-physics-group`
- `native-receiver-physics-network`
- `native-receiver-physics-particles`
- `native-receiver-quantity`
- `native-receiver-signal`
- `native-receiver-str`
- `native-receiver-structtype`
- `native-receiver-task`
- `native-receiver-tensor`
- `native-semantic`
- `native-simulation`
- `native-skills`
- `native-sql`
- `native-stream`
- `native-toml`
- `native-tools`
- `native-truth`
- `native-ui`
- `native-yaml`
