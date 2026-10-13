---
title: "neurosymbolic-port--purify"
description: "Purify. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 35
---

> Purify. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/purify/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/purify/src/main.sema), lines 1–62 of 62. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ⑧ — semantic dedup/purify (deterministic merge core).

A hand-rolled embed-cluster-merge dedup routine embeds facts, clusters them
(HDBSCAN), LLM-merges each cluster, and rebuilds ids + a citation map. The
clustering backend and the LLM merge are non-deterministic — in Sema the
clustering is one verb, `semantic.cluster`/`semantic.dedup` (tested behaviorally).
What must be *correct* regardless of backend is the citation-union + renumber
logic, expressed here and proven identical to `../reference/purify_ref.py`
(`equiv_purify`) over the same fixed clustering.
"""

from std.collections import dedup_ints, join_ints

struct Fact:
    subject: str
    value: str
    citation_id: int

struct Purified:
    facts: list[Fact]
    citation_map: list[list[int]]     # citation_map[k-1] = citations for fact k

# Merge each cluster into one fact whose citations are the union of the cluster's,
# renumbering facts 1..N. (The merge *decision* is the LLM's job; this is the
# deterministic bookkeeping the pipeline depends on.)
def purify(facts: list[Fact], clustering: list[list[int]]) !{}:
    mut new_facts: list[Fact] = []
    mut cmap: list[list[int]] = []
    for group in clustering:
        mut cids: list[int] = []
        for idx in group:
            cids.append(facts[idx].citation_id)
        deduped = dedup_ints(cids)
        rep = facts[group[0]]
        new_facts.append(Fact(subject=rep.subject, value=rep.value, citation_id=deduped[0]))
        cmap.append(deduped)
    return Purified(facts=new_facts, citation_map=cmap)

def main() !{}:
    facts = [
        Fact(subject="A", value="X", citation_id=10),
        Fact(subject="B", value="Y", citation_id=11),
        Fact(subject="A2", value="X2", citation_id=12),
        Fact(subject="C", value="Z", citation_id=13),
        Fact(subject="C2", value="Z2", citation_id=13),
    ]
    clustering = [[0, 2], [1], [3, 4]]
    p = purify(facts, clustering)

    mut out = "count=" + str(len(p.facts))
    mut k = 1
    for f in p.facts:
        out = out + "\nf" + str(k) + "=" + f.value + "|" + str(f.citation_id)
        k = k + 1
    k = 1
    for cids in p.citation_map:
        out = out + "\ncmap" + str(k) + "=" + join_ints(cids, ",")
        k = k + 1
    return out

test "purification keeps representative order and unions citations":
    ensure main() == "count=3\nf1=X|10\nf2=Y|11\nf3=Z|13\ncmap1=10,12\ncmap2=11\ncmap3=13"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/purify) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
