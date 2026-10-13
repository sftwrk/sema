---
title: "lean-theorems"
description: "Hermetic. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 25
---

> Hermetic. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **gold**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/lean-theorems/README.md) before running.

## Profiles and prerequisites

- **hermetic**: lane `managed-formal`, expected `success`; program arguments `["--profile","hermetic"]`.
  Prerequisites: SEMA_LEAN_TEST_BINARY selects the genuine Lean 4.10.0 executable for whole-project Gold assurance, including the development-kernel contract and false-theorem rejection; ordinary --profile hermetic run remains kernel-free..
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/lean-theorems/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/lean-theorems/src/main.sema), lines 1–80 of 212. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Six bounded Lean declarations, with separate hermetic and development profiles.

`sema check` actually elaborates all six theorem declarations below and checks
that their translations belong to the adapter's supported fragment. It does
not launch Lean or establish universal truth. The default hermetic runtime
executes 31 concrete regressions; its counts are not kernel proof evidence.
The quotient, remainder and range receipts come from those same executions,
not from a second copy of the inputs and computations.

`sema run PROJECT -- --profile development` hands the six exact translations
pinned by the existing elaborator golden to the installed real Lean 4.10.0.
The public API takes source strings: declarations are not runtime callables.
The returned immutable evidence records actual process/version/source/kernel
identity. This development path is CheckedUntrusted, accepted=false and
is_verified=false, never Verified. Missing/wrong Lean fails the profile.
Whole-project Gold assurance also executes this genuine development consumer;
unlike the ordinary hermetic run, it requires the pinned development toolchain.

Production remains a separate unavailable prerequisite: an immutable root-owned
pinned toolchain, deny-by-default execution confinement and independent proof
replay. This program never clears pins or falls back from production to PATH.

The supported fragment is exact Int/Nat linear arithmetic with core omega or
closed decide. Imports, existentials, nonlinear variable products, powers,
true division, decimals, infinity, strings, sets, tensors, calculus and Bool
parameters are not admitted theorem syntax. No Mathlib or universal/ML proof
is claimed by these concrete regressions or development process evidence.
"""

import lean
import crypto

assure gold

args LeanCli:
    profile: str = option("--profile", default="hermetic")

# The successor of a strictly smaller integer still fits.
theorem succ_bound(x: int, y: int):
    x < y ⟹ x + 1 ≤ y

# Floor division and remainder reconstruct positive and negative dividends.
theorem div_mod_reconstructs(n: int):
    2 * (n // 2) + n % 2 = n

# Non-negativity is built into Lean's Nat parameter type.
theorem nat_is_non_negative(n: nat):
    n ≥ 0

# Range domains are half-open; negative/zero upper bounds are empty.
theorem range_is_half_open(n: int):
    ∀ i ∈ 0..n : i < n

# Integer strict positivity is equivalent to being at least one.
theorem positive_iff_at_least_one(x: int):
    x > 0 ⟺ x ≥ 1

# This closed proposition elaborates with decide rather than omega.
theorem product_is_exact():
    7 * 6 = 42


def instances() -> dict !{}:
    """Concrete arithmetic coverage and its actual observations, not a universal proof."""
    mut held = []
    mut quotients = []
    mut remainders = []
    mut ranges = []
    for pair in [(-5, -4), (-1, 0), (0, 1), (3, 5), (1000000, 1000001), (-1, -1), (5, -5)]:
        x = pair[0]
        y = pair[1]
        held.append(not (x < y) or x + 1 <= y)
    for n in [-1000001, -8, -7, -1, 0, 1, 7, 8, 1000001]:
        quotient = n // 2
        remainder = n % 2
        quotients.append(quotient)
        remainders.append(remainder)
        held.append(2 * quotient + remainder == n)
    for n in [0, 1, 42, 1000000]:
        held.append(n >= 0)
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/lean-theorems) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
