---
title: "prime-sequence"
description: "Native primes. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 39
---

> Native primes. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-primes**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/prime-sequence/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/prime-sequence/src/main.sema), lines 1–16 of 16. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Bounded exact prime indexing and inclusive prime counting."""

assure silver

equation prime_landmarks() -> any:
    return (prime_nth(1), prime(100), prime_count(100), primepi(541))

test "prime aliases are exact and one based":
    values = prime_landmarks()
    check values[0] == 2
    check values[1] == 541
    check values[2] == 25
    check values[3] == 100

def main() !{}:
    return prime_landmarks()
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/prime-sequence) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
