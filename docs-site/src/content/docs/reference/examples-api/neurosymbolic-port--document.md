---
title: "neurosymbolic-port--document"
description: "Document. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 31
---

> Document. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-neurosymbolic-vector**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/neurosymbolic-port/document/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/neurosymbolic-port/document/src/main.sema), lines 1–32 of 32. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Neurosymbolic port ⑦ — document render, driving the stdlib (`std.document`).

Imports the typed `Report` + `render` from the stdlib; the equivalence test proves
the renderer matches hand-rolled markdown report assembly with regex repair.
Newlines are the two-char `\\n` so the output stays a single line for the
key=value harness (`render` takes the separator as a parameter).
"""

from std.document import Report, render

def main() !{}:
    nl = "\\n"
    sections_text = "## Alpha" + nl + "" + nl + "Body A [1]." + nl + "" + nl + "## Beta" + nl + "" + nl + "Body B [2]."
    r = Report(
        title="Research Findings",
        context="A synthesized overview.",
        confidence=0.87,
        rationale="Grounded in multiple sources.",
        takeaways=["First point.", "Second point."],
        section_titles=["Alpha", "Beta"],
        sections_text=sections_text,
        conclusion="In summary, the evidence converges.",
    )
    return "report=" + render(r, nl)

test "document rendering preserves every authored section":
    report = main()
    ensure report.startswith("report=# Research Findings\\n\\n_A synthesized overview._")
    ensure report.contains("## Key Takeaways")
    ensure report.contains("## Alpha\\n\\nBody A [1].")
    ensure report.contains("## Beta\\n\\nBody B [2].")
    ensure report.endswith("In summary, the evidence converges.")
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/neurosymbolic-port/document) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
