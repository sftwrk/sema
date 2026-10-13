---
title: "neurosymbolic-port--dedup"
description: "Dedup. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 30
---

> Dedup. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/dedup/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/dedup/src/main.sema), lines 1–23 of 23. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ⑧ (verbs) — native `semantic.cluster` / `semantic.dedup`.

The clustering half of a hand-rolled embed-cluster-merge dedup routine — embed +
group near-duplicates — collapses to one native verb. `semantic.cluster(items,
threshold)` groups by `~=` similarity (single-linkage); `semantic.dedup(items,
threshold)` keeps one representative per group. This is a Sema behavioral test
(the similarity backend is deterministic in the mock; a real embedder plugs in
through the same `~=` path). Emits stable counts so `dedup_verb_behaves` can
assert grouping without depending on exact scores.
"""

def main() !{model.embed}:
    items = ["cat", "cat", "dog", "cat", "dog"]
    deduped = semantic.dedup(items, 0.99)          # -> ["cat", "dog"]
    groups = semantic.cluster(items, 0.99)         # -> [[cat,cat,cat],[dog,dog]]
    mut out = "dedup_len=" + str(len(deduped))
    out = out + "\ngroup_count=" + str(len(groups))
    out = out + "\ngroup0_size=" + str(len(groups[0]))
    out = out + "\ngroup1_size=" + str(len(groups[1]))
    return out

test "semantic dedup preserves first representatives and stable groups":
    ensure main() == "dedup_len=2\ngroup_count=2\ngroup0_size=3\ngroup1_size=2"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/dedup) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
