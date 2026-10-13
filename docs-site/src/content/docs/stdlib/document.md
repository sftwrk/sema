---
title: std.document
description: A typed report IR the model fills and a pure, deterministic render to markdown — no regex repair of freeform LLM output.
sidebar:
  order: 5
---

`std.document` separates *what a report contains* from *how it is laid out*. A
model fills a typed `Report` struct — title, takeaways, sections, conclusion — and
a pure function `render` turns it into markdown. Section and table placement is
structural, so you never regex-repair freeform model markdown again.

**Import fragment — included in each complete program below.**

```sema
from std.document import Report, render
```

## Why it exists

The classic failure mode of "ask a model for a markdown report" is that the model
controls the *structure* as well as the content, so you end up parsing and
repairing its output. Codebases grow a hand-rolled markdown report-assembly layer
with regex repair for exactly this. `std.document` inverts the control: the
model supplies typed fields, and rendering is a deterministic Sema function you
own. This is the standard-library face of documentation-as-artifact (spec §5.47) —
structure lives in the language, prose comes from the model.

## The `Report` type

A `Report` is a flat struct of typed fields:

| Field | Type | Meaning |
|---|---|---|
| `title` | `str` | Document title (rendered as `#`) |
| `context` | `str` | Italic lead-in under the title |
| `confidence` | `f64` | Confidence in `[0,1]`; **`< 0` omits the confidence section** |
| `rationale` | `str` | Prose shown alongside the confidence |
| `takeaways` | `list[str]` | Bulleted key points |
| `section_titles` | `list[str]` | Table-of-contents entries |
| `sections_text` | `str` | The rendered body sections |
| `conclusion` | `str` | Closing section |

## Rendering

`render(r, nl)` produces the markdown. The second argument, `nl`, is the newline
separator — parametrized so the **same renderer** emits real newlines for output
or a single-line form for tests:

**Complete executable program — `src/main.sema` with an empty `sema.toml`; no model call is made.**

```sema
from std.document import Report, render

def main() -> str !{}:
    r = Report(
        title="Latency experiment",
        context="Illustrative input, not a measured benchmark.",
        confidence=0.87,
        rationale="Caller-supplied example score, not a calibration result.",
        takeaways=["Compare the same workload before choosing a backend"],
        section_titles=["Method"],
        sections_text="## Method\nUse a fixed workload and record latency.",
        conclusion="No backend ranking is established by this example.",
    )
    md = render(r, "\n")
    ensure md.startswith("# Latency experiment")
    ensure "Confidence: **87.0%**" in md
    ensure "## Method" in md
    return md
```

Set `confidence = -1.0` to drop the confidence block entirely — handy when a
report is qualitative and a percentage would be misleading:

**Complete executable alternative — use its own `src/main.sema` and empty `sema.toml`, not a second `main` in the preceding program.**

```sema
from std.document import Report, render

def main() -> str !{}:
    qualitative = Report(
        title="Notes", context="Qualitative review", confidence=-1.0,
        rationale="", takeaways=["Record assumptions before measurements"],
        section_titles=[], sections_text="", conclusion="Collect evidence next.",
    )
    md = render(qualitative, "\n")
    ensure "Confidence:" not in md
    ensure "Collect evidence next." in md
    return md
```

:::tip[Let a model fill it, not format it]
Pair `Report` with a `simulate def` that returns the typed fields under a `sem`
descriptor. The model reasons about content; `render` guarantees the layout. For
the end-to-end pattern, see the [Documents guide](/guides/documents/).
:::

:::note[fmt1 for one-decimal display]
The private helper `fmt1` formats a number to one decimal place; `render` uses
it for the confidence percentage. It is not a public import. A `Report` score
is caller-supplied data: rendering it does not establish calibrated confidence.
:::

See the full field and function reference in the generated
[std.document API reference](/reference/stdlib-api/document/).
