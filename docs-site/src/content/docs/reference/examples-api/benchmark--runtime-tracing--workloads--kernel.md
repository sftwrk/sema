---
title: "benchmark--runtime-tracing--workloads--kernel"
description: "Kernel. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 52
---

> Kernel. Explicit consumer/numerical evidence, not external production qualification.

Classification: **benchmark-correctness**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **entry-correctness**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`benchmarks/runtime-tracing/workloads/kernel/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/benchmarks/runtime-tracing/workloads/kernel/src/main.sema), lines 1–28 of 28. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Kernel-dominant tensor workload for the tracing overhead lanes.

Native matmul/reduction work dominates; each round crosses exactly one
observation boundary, so trace cost is amortized across heavy compute.
(J + I)^2 = (size + 2)J + I for the all-ones matrix J, so the reduction
has a closed-form checksum: rounds * ((size + 2) * size^2 + size).
"""

assure silver

def kernel(rounds: int, size: int) -> float !{observe.record}:
    base = ones([size, size]) + eye(size)
    mut acc = 0.0
    for index in range(rounds):
        product = matmul(base, base)
        acc = acc + sum(product)
        observe.record("kernel.round", {"index": index})
    return acc

test "matmul checksum holds for a small case":
    small = ones([2, 2]) + eye(2)
    check sum(matmul(small, small)) == 18.0

def main() -> float !{observe.record}:
    total = kernel(24, 200)
    ensure total == 193924800.0
    print("kernel.checksum", total)
    return total
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/benchmarks/runtime-tracing/workloads/kernel) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
