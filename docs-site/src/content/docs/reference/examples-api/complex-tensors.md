---
title: "complex-tensors"
description: "Native complex tensors. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 16
---

> Native complex tensors. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-complex-tensors**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/complex-tensors/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/complex-tensors/src/main.sema), lines 1–30 of 30. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Bounded dense-complex tensor construction and elementwise math."""

import math

assure silver

def signal():
    return tensor([complex(1.0, 2.0), complex(-0.5, 0.25)], dtype="complex")

test "complex tensor dtype, shape, promotion, and magnitude":
    values = signal()
    check dtype(values) == "complex"
    check shape(values) == [2]
    check dtype(values + tensor([2.0, 3.0])) == "complex"
    check sum(values) == complex(0.5, 2.25)
    check mean(values) == complex(0.25, 1.125)
    check prod(values) == complex(-1.0, -0.75)
    matrix = tensor([[complex(1.0, 2.0), complex(-0.5, 0.25)], [complex(1.0, 2.0), complex(-0.5, 0.25)]], dtype="complex")
    check shape(sum(matrix, axis=-1, keepdims=true)) == [2, 1]
    selected = where(tensor([true, false], dtype="bool"), values, tensor([complex(0.0, 0.0), complex(0.0, 0.0)], dtype="complex"))
    check dtype(selected) == "complex"
    check shape(selected) == [2]
    check sum(selected) == complex(1.0, 2.0)
    check sum(abs(values)) > 0.0

def main():
    values = signal()
    mask = tensor([true, false], dtype="bool")
    zeros = tensor([complex(0.0, 0.0), complex(0.0, 0.0)], dtype="complex")
    return (dtype(values), shape(values), sum(values), mean(values), prod(values), where(mask, values, zeros), abs(values), math.exp(values))
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/complex-tensors) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
