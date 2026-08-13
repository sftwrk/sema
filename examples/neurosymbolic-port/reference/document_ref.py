#!/usr/bin/env python3
"""Reference implementation of deterministic report rendering, stdlib-only.

When a report is held as one long string, assembling it means gluing fragments
together and then patching the result with regexes — repairing bullet spacing and
stray blank lines after the fact. Holding it as a typed value instead makes
rendering a single deterministic function: a model fills in the fields, and
turning those fields into markdown is ordinary code with nothing left to repair.

Equivalence oracle for `std.document` — the `Report` value and its `render`, which
the Sema port (`../document/src/main.sema`) mirrors. Line breaks are emitted as the
two-character sequence \\n so the whole report stays on one line for the key=value
harness; the Sema port does the same.

Run via the operator-named interpreter:  "$SEMA_PYTHON" document_ref.py
"""
from __future__ import annotations

from dataclasses import dataclass

BREAK = "\\n"


@dataclass(frozen=True)
class Report:
    """Everything a rendered report needs, with no markdown in it yet."""

    title: str
    summary: str
    takeaways: tuple[str, ...]
    section_titles: tuple[str, ...]
    sections: str
    conclusion: str
    confidence: float | None = None
    rationale: str = ""


def render(report: Report) -> str:
    """Heading, framing summary, optional confidence, takeaways, table of contents,
    the section bodies as given, then the conclusion."""
    out = [f"# {report.title}", "", f"_{report.summary}_", "", "---", ""]
    if report.confidence is not None:
        percent = format(report.confidence * 100, ".1f")
        out.extend([f"Confidence: **{percent}%**", "", report.rationale, ""])
    out.extend(["## Key Takeaways", ""])
    out.extend(f"* {point}" for point in report.takeaways)
    out.extend(["", "## Table of Contents", ""])
    out.extend(f"- {name}" for name in report.section_titles)
    out.extend(["- Conclusion", "- References", "", "---", ""])
    out.extend([report.sections, "", "---", "", "## Conclusion", "", report.conclusion])
    return BREAK.join(out)


FINDINGS = Report(
    title="Research Findings",
    summary="A synthesized overview.",
    takeaways=("First point.", "Second point."),
    section_titles=("Alpha", "Beta"),
    sections=BREAK.join(["## Alpha", "", "Body A [1].", "", "## Beta", "", "Body B [2]."]),
    conclusion="In summary, the evidence converges.",
    confidence=0.87,
    rationale="Grounded in multiple sources.",
)


def main() -> None:
    print("report=" + render(FINDINGS))


if __name__ == "__main__":
    main()
