---
title: "benchmark--runtime-tracing--workloads--model-seam"
description: "Model seam. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 54
---

> Model seam. Explicit consumer/numerical evidence, not external production qualification.

Classification: **benchmark-correctness**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **entry-correctness**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{"SEMA_DETERMINISTIC":"1"}`.

## Source preview

Named real-context fragment: [`benchmarks/runtime-tracing/workloads/model-seam/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/benchmarks/runtime-tracing/workloads/model-seam/src/main.sema), lines 1–28 of 28. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Model-seam workload for the tracing overhead lanes.

Every round crosses the model boundary through the deterministic
MockEngine (RUNTIME §2.2): semantic filter/rank/classify/combine derive
`model.invoke`, and `embed` derives `model.embed`. The checksum is pinned
from the engine's stable outputs, so any seam drift fails the run.
"""

assure silver

def seam(rounds: int) -> int !{model.invoke, model.embed}:
    names = ["Wei Chen", "John Smith", "Li Hua", "Maria Garcia", "Antoine Dubois", "Yuki Tanaka"]
    tickets = ["app keeps crashing on launch", "please add dark mode", "how do I export data"]
    mut checksum = 0
    for index in range(rounds):
        kept = semantic.filter(names, "names that sound Chinese")
        ranked = semantic.rank(names, by="formality")
        label = semantic.classify(tickets[index % 3], options=["bug", "feature", "question"])
        merged = semantic.combine("status", label)
        dims = shape(embed("vectorize this sentence"))
        checksum = checksum + len(kept) * 7 + len(ranked) * 3 + len(label) + len(merged) + len(dims)
    return checksum

def main() -> int !{model.invoke, model.embed, observe.record}:
    result = seam(250)
    ensure result == 12994
    print("seam.checksum", result)
    return result
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/benchmarks/runtime-tracing/workloads/model-seam) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
