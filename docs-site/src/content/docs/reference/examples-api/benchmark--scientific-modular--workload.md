---
title: "benchmark--scientific-modular--workload"
description: "Workload. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 55
---

> Workload. Explicit consumer/numerical evidence, not external production qualification.

Classification: **benchmark-correctness**. Required assurance: **bronze**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **entry-correctness**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`benchmarks/scientific-modular/workload/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/benchmarks/scientific-modular/workload/src/main.sema), lines 1–15 of 15. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Exact modular-constructor benchmark with deterministic tagged output."""

assure bronze

def main() -> str !{observe.record}:
    mut left = modint(10000000000000000000000000000000000000001, 9223372036854775808)
    mut right = Modular(-10000000000000000000000000000000000000001, 97)
    for index in range(2048):
        left = left + modint(10000000000000000000000000000000000000001 + index, 9223372036854775808)
        right = right + Modular(-10000000000000000000000000000000000000001 - index, 97)
    ensure left.modulus == 9223372036854775808
    ensure right.modulus == 97
    encoded = json.stringify([left, right, modint(-1, 2), Modular(-1, 9223372036854775808)])
    print(encoded)
    return encoded
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/benchmarks/scientific-modular/workload) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
