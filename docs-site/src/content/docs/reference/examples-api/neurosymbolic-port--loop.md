---
title: "neurosymbolic-port--loop"
description: "Loop. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 32
---

> Loop. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/loop/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/loop/src/main.sema), lines 1–37 of 37. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ④ — the agent loop, driving the stdlib.

Imports `loop_until` (`std.agent_loop`) and the belief type (`std.belief`), then
composes them: `step`/`done` are pure lambdas over an immutable `LoopState`. Proves
the stdlib combinator + belief match the termination behavior of a long
hand-rolled agentic search loop (including the IEEE-754 threshold edge — both
stop at iteration 4).
"""

from std.agent_loop import loop_until
from std.belief import Belief
from std.collections import r6

struct LoopState:
    i: int
    facts: int
    belief: Belief

def main() !{}:
    decisions = [0.7, 0.8, 0.9, 0.95]
    facts_per = [3, 2, 4, 1]
    threshold = 0.68

    step = lambda s: LoopState(
        i=s.i + 1,
        facts=s.facts + facts_per[s.i],
        belief=s.belief.bumped(decisions[s.i]),
    )
    done = lambda s: s.belief.confidence() >= threshold

    start = LoopState(i=0, facts=0, belief=Belief(alpha=1.0, beta=1.0, history=[0.5]))
    r = loop_until(start, len(decisions), step, done)

    return "stopped=" + str(r.i) + "\nfacts=" + str(r.facts) + "\nconfidence=" + str(r6(r.belief.confidence()))

test "belief loop converges at the pinned threshold without overshooting":
    ensure main() == "stopped=4\nfacts=10\nconfidence=0.725"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/loop) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
