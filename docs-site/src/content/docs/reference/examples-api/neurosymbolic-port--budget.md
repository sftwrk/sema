---
title: "neurosymbolic-port--budget"
description: "Budget. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 28
---

> Budget. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/budget/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/budget/src/main.sema), lines 1–49 of 49. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ② — budget consumption arithmetic.

A long hand-rolled agentic search loop recomputes `budget_consumed = min(1,
max(iter_ratio, time_ratio))` on every iteration to drive its stop condition.
The design note proposes a queryable `with budget(...)` scope so this becomes
`b.spent_ratio`; this port matches the raw arithmetic, proven against
`../reference/budget_ref.py`.
"""

struct Case:
    iteration: int
    max_iters: int
    elapsed_min: f64
    max_time_min: f64

def budget_consumed(c: Case):
    mut iter_ratio = 0.0
    if c.max_iters > 0:
        iter_ratio = (c.iteration - 1) / c.max_iters
    mut time_ratio = 0.0
    if c.max_time_min > 0.0:
        time_ratio = c.elapsed_min / c.max_time_min
    return min(1.0, max(iter_ratio, time_ratio))

def r6(x: f64):
    return round(x * 1000000.0) / 1000000.0

def main():
    cases = [
        Case(iteration=1, max_iters=8, elapsed_min=0.0, max_time_min=30.0),
        Case(iteration=5, max_iters=8, elapsed_min=10.0, max_time_min=30.0),
        Case(iteration=8, max_iters=8, elapsed_min=20.0, max_time_min=30.0),
        Case(iteration=3, max_iters=8, elapsed_min=28.0, max_time_min=30.0),
        Case(iteration=9, max_iters=8, elapsed_min=40.0, max_time_min=30.0),
    ]
    mut out = "budget="
    mut first = true
    for c in cases:
        if first:
            out = out + str(r6(budget_consumed(c)))
            first = false
        else:
            out = out + "," + str(r6(budget_consumed(c)))
    return out

test "budget arithmetic covers iteration, time, and saturation boundaries":
    ensure main() == "budget=0.0,0.5,0.875,0.933333,1.0"
    ensure budget_consumed(Case(iteration=1, max_iters=0, elapsed_min=0.0, max_time_min=0.0)) == 0.0
    ensure budget_consumed(Case(iteration=100, max_iters=1, elapsed_min=100.0, max_time_min=1.0)) == 1.0
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/budget) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
