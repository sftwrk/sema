---
title: "neurosymbolic-port--belief"
description: "Belief. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 27
---

> Belief. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/belief/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/belief/src/main.sema), lines 1–25 of 25. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ⑤ — belief, now driving the Sema standard library.

This program *imports* the belief type from the shipped Sema stdlib (`std.belief`)
rather than defining it — so the equivalence test (`equiv_belief`) proves the
stdlib module itself matches the reference confidence tracker. `main()` emits
the same key=value vector as `../reference/belief_ref.py`.
"""

from std.belief import Belief, prior
from std.collections import r6, join_floats

def main() !{}:
    mut b = prior()
    for d in [0.8, 0.6, 0.9, 0.55, 0.95]:
        b.update(d)
    mut out = "alpha=" + str(r6(b.alpha))
    out = out + "\nbeta=" + str(r6(b.beta))
    out = out + "\nconfidence=" + str(r6(b.confidence()))
    out = out + "\nmode=" + str(r6(b.mode()))
    out = out + "\nvariance=" + str(r6(b.variance()))
    out = out + "\nhistory=" + join_floats(b.history, ",")
    return out

test "belief stdlib matches the pinned reference vector":
    ensure main() == "alpha=4.8\nbeta=2.2\nconfidence=0.685714\nmode=0.76\nvariance=0.026939\nhistory=0.5,0.6,0.6,0.66,0.641667,0.685714"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/belief) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
