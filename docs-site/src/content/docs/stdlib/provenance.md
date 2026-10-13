---
title: std.provenance
description: Citation-id mapping and rewrite — assign each unique source a stable global id and rewrite local [n] markers across documents.
sidebar:
  order: 8
---

`std.provenance` keeps citations honest when you assemble one answer from many
sources. Each unique source URL gets a stable **global id** in first-seen order,
and each document's local `[n]` markers are rewritten to those global ids — so a
merged report cites `[1]`, `[2]`, `[3]` consistently, no matter what each source
called them.

**Import fragment — included in the complete program below.**

```sema
from std.provenance import Cit, Doc, build_url_to_id, rewrite
```

## Why it exists

When you combine several model outputs, their per-document `[1]`, `[2]` markers
collide and lose meaning. Reconciling them into one global bibliography is
fiddly bookkeeping (typically hand-rolled citation-id allocation paired with
marker rewriting). `std.provenance` standardizes it so
citations survive assembly — the traceability half of provenance. For the broader
concept, see [Provenance](/governance/provenance/).

## The types

A `Cit` identifies a URL and a half-open `[start, end)` span in its document's
text. A `Doc` is text plus citations. This ASCII example supplies the exact
marker offsets. The `.example` URLs are fixture identities; no source is fetched
or scientifically verified by this pure mapping operation:

**Complete executable program — `src/main.sema` with an empty `sema.toml`; assertions check identity and exact rewritten text.**

```sema
from std.provenance import Cit, Doc, build_url_to_id, rewrite

def main() -> str !{}:
    doc_a = Doc(text="A [1].", citations=[
        Cit(url="https://a.example", start=2, end=5),
    ])
    doc_b = Doc(text="B [1], A [2].", citations=[
        Cit(url="https://b.example", start=2, end=5),
        Cit(url="https://a.example", start=9, end=12),
    ])
    ids = build_url_to_id([doc_a, doc_b])
    ensure ids == {"https://a.example": 1, "https://b.example": 2}
    merged_a = rewrite(doc_a.text, doc_a.citations, ids)
    merged_b = rewrite(doc_b.text, doc_b.citations, ids)
    ensure merged_a == "A [1]."
    ensure merged_b == "B [2], A [1]."
    return merged_b
```

## Assigning global ids

`build_url_to_id(docs)` scans all documents and returns a dict mapping each unique
URL to a stable id, numbered in first-seen order across the whole set:

**Body fragment — uses `doc_a` and `doc_b` inside the complete program above, not standalone source.**

```sema
ids = build_url_to_id([doc_a, doc_b])
# {"https://a.example": 1, "https://b.example": 2}
```

## Rewriting markers

`rewrite(text, cits, ids)` replaces each citation span in a document's text with
its global `[id]`, assembled left-to-right. It sorts spans by start offset first
(via the module's `by_start`), so it is robust to citation order:

**Body fragment — uses the documents in the complete program above; do not paste duplicate immutable bindings into its body.**

```sema
ids = build_url_to_id([doc_a, doc_b])
merged_a = rewrite(doc_a.text, doc_a.citations, ids)
merged_b = rewrite(doc_b.text, doc_b.citations, ids)
# Both now reference the same global [1], [2], … numbering.
```

:::note[Everything here is pure]
`build_url_to_id` and `rewrite` carry `!{}` — deterministic, no I/O. The sorting
helper `by_start` is private, not a public import. Provenance rewriting is a
pure transformation over data you already have,
which is exactly what makes it auditable.
:::

:::tip[Pair it with document]
`std.provenance` produces the citation-consistent body text; feed it into a
[`std.document` Report](/stdlib/document/) as `sections_text` to render a report
whose references line up end to end.
:::

See the full type and function reference in the generated
[std.provenance API reference](/reference/stdlib-api/provenance/).
