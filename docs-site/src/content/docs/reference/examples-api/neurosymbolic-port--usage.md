---
title: "neurosymbolic-port--usage"
description: "Usage. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 36
---

> Usage. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/usage/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/usage/src/main.sema), lines 1–33 of 33. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ① — usage, driving the Sema standard library (`std.usage`).

Imports the Usage/Pricing types + estimate_cost from the stdlib; the equivalence
test proves the stdlib matches an accumulating usage record + cost model.
"""

from std.usage import Usage, Pricing, zero, estimate_cost
from std.collections import r6

def main() !{}:
    calls = [
        Usage(prompt_tokens=1000, completion_tokens=200, reasoning_tokens=0, cached_tokens=100, total_calls=1, total_tokens=1200, cost_estimate=0.0),
        Usage(prompt_tokens=500, completion_tokens=800, reasoning_tokens=300, cached_tokens=0, total_calls=1, total_tokens=1300, cost_estimate=0.0),
        Usage(prompt_tokens=2000, completion_tokens=150, reasoning_tokens=0, cached_tokens=500, total_calls=1, total_tokens=2150, cost_estimate=0.0),
    ]
    pricing = Pricing(input=0.40 / 1000000.0, cached_input=0.10 / 1000000.0, output=1.60 / 1000000.0, calls=0.0)

    mut total = zero()
    for c in calls:
        total = total.add(c)
    total.cost_estimate = estimate_cost(total, pricing)

    mut out = "prompt_tokens=" + str(total.prompt_tokens)
    out = out + "\ncompletion_tokens=" + str(total.completion_tokens)
    out = out + "\nreasoning_tokens=" + str(total.reasoning_tokens)
    out = out + "\ncached_tokens=" + str(total.cached_tokens)
    out = out + "\ntotal_calls=" + str(total.total_calls)
    out = out + "\ntotal_tokens=" + str(total.total_tokens)
    out = out + "\ncost_estimate=" + str(r6(total.cost_estimate))
    return out

test "usage accumulation and pricing match the pinned reference vector":
    ensure main() == "prompt_tokens=3500\ncompletion_tokens=1150\nreasoning_tokens=300\ncached_tokens=600\ntotal_calls=3\ntotal_tokens=4650\ncost_estimate=0.00306"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/usage) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
