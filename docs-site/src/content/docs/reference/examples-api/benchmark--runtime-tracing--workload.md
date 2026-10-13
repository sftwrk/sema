---
title: "benchmark--runtime-tracing--workload"
description: "Workload. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 51
---

> Workload. Explicit consumer/numerical evidence, not external production qualification.

Classification: **benchmark-correctness**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **entry-correctness**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`benchmarks/runtime-tracing/workload/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/benchmarks/runtime-tracing/workload/src/main.sema), lines 1–29 of 29. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Fixed deterministic workload for the runtime tracing overhead gate.

Each iteration performs bounded integer work and crosses one structured
observation boundary. Journal-off runs still evaluate the same arguments;
audit runs also serialize, hash-chain, and append each event through a bounded
buffer that is flushed at lifecycle boundaries and finalization.
"""

assure silver

def mix(state: int, index: int) -> int !{}:
    return (state * 31 + index * 17 + index // 3) % 1000003

def kernel(iterations: int) -> int !{observe.record}:
    mut state = 7
    for index in range(iterations):
        state = mix(state, index)
        observe.record("kernel.step", {"index": index, "state": state})
    return state

test "integer kernel remains deterministic":
    check mix(7, 0) == 217
    check mix(217, 1) == 6744

def main() -> int !{observe.record}:
    result = kernel(12000)
    ensure result == 197888
    print("event.checksum", result)
    return result
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/benchmarks/runtime-tracing/workload) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
