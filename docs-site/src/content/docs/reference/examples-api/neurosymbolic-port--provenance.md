---
title: "neurosymbolic-port--provenance"
description: "Provenance. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 34
---

> Provenance. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/provenance/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/provenance/src/main.sema), lines 1–39 of 39. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ⑥ — citation provenance, driving the stdlib.

Imports the `Cit`/`Doc` types + `build_url_to_id`/`rewrite` from `std.provenance`;
the equivalence test proves the stdlib matches hand-rolled citation-id allocation
and marker rewriting.
"""

from std.provenance import Cit, Doc, build_url_to_id, rewrite
from std.collections import join_str

def main() !{}:
    docs = [
        Doc(text="P [1] Q [2]", citations=[Cit(url="x.com", start=2, end=5), Cit(url="y.com", start=8, end=11)]),
        Doc(text="R [1] S [2]", citations=[Cit(url="y.com", start=2, end=5), Cit(url="z.com", start=8, end=11)]),
    ]
    ids = build_url_to_id(docs)

    mut id_list: list[str] = []
    mut url_list: list[str] = []
    mut n = 1
    while n <= len(ids):
        id_list.append(str(n))
        n = n + 1
    for d in docs:
        for c in d.citations:
            if not (c.url in url_list):
                url_list.append(c.url)

    mut rewritten: list[str] = []
    for d in docs:
        rewritten.append(rewrite(d.text, d.citations, ids))

    mut out = "ids=" + join_str(id_list, ",")
    out = out + "\nurls=" + join_str(url_list, ",")
    out = out + "\nrewritten=" + join_str(rewritten, "|")
    return out

test "citation identities remain global and deterministic across documents":
    ensure main() == "ids=1,2,3\nurls=x.com,y.com,z.com\nrewritten=P [1] Q [2]|R [2] S [3]"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/provenance) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
