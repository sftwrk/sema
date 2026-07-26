#!/usr/bin/env python3
"""Faithful, stdlib-only reference for report assembly.

Transcribed from a `WriteExecutor._assemble_report` routine: assemble a research report
(title, context, confidence, takeaways, TOC, section bodies, conclusion) into
markdown. This is the *render* half of pattern ⑦ (typed document IR): the model
fills a typed structure and rendering is a deterministic, testable function — no
regex repair of freeform LLM markdown (contrast `assemble_basic_answer`, which
`re.sub`-patches list/bullet/spacing quirks precisely because the doc is a string).

Newlines are represented as the two-char sequence \\n so the golden stays a single
line for the key=value harness. The Sema port emits the same.

Run via the operator-named interpreter:  "$SEMA_PYTHON" document_ref.py
"""
from __future__ import annotations

NL = "\\n"  # literal backslash-n; stands in for a newline in the single-line golden


def fmt1(x: float) -> str:
    return f"{x:.1f}"


def render(title, context, confidence, rationale, takeaways, section_titles, sections_text, conclusion):
    parts = ["# " + title, "", "_" + context + "_", "", "---", ""]
    if confidence is not None:
        parts += ["Confidence: **" + fmt1(confidence * 100) + "%**", "", rationale, ""]
    parts += ["## Key Takeaways", ""]
    for t in takeaways:
        parts.append("* " + t)
    parts += ["", "## Table of Contents", ""]
    for st in section_titles:
        parts.append("- " + st)
    parts += ["- Conclusion", "- References"]
    parts += ["", "---", "", sections_text, "", "---", "", "## Conclusion", "", conclusion]
    return NL.join(parts)


TITLE = "Research Findings"
CONTEXT = "A synthesized overview."
CONFIDENCE = 0.87
RATIONALE = "Grounded in multiple sources."
TAKEAWAYS = ["First point.", "Second point."]
SECTION_TITLES = ["Alpha", "Beta"]
SECTIONS_TEXT = NL.join(["## Alpha", "", "Body A [1].", "", "## Beta", "", "Body B [2]."])
CONCLUSION = "In summary, the evidence converges."


def main() -> None:
    report = render(
        TITLE, CONTEXT, CONFIDENCE, RATIONALE, TAKEAWAYS, SECTION_TITLES, SECTIONS_TEXT, CONCLUSION
    )
    print("report=" + report)


if __name__ == "__main__":
    main()
