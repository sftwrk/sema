#!/usr/bin/env python3
"""Faithful, stdlib-only reference belief tracker (Beta-Bernoulli).

Transcribed from a Beta-Bernoulli belief-tracker core (the ASCII `render()` viz is
omitted — it is not part of the numeric contract). This is the "old Python
version" side of the equivalence test: it emits key=value golden lines that the
Sema port (`../belief/src/main.sema`) must reproduce.

Run via the operator-named interpreter:  "$SEMA_PYTHON" belief_ref.py
"""
from __future__ import annotations


class BeliefTracker:
    """Beta(alpha, beta) posterior; conjugate update treats each confidence as a
    soft Bernoulli observation: alpha += conf, beta += 1 - conf."""

    def __init__(self, alpha: float = 1.0, beta: float = 1.0):
        self.alpha = float(alpha)
        self.beta = float(beta)
        self.history = [alpha / (alpha + beta)]

    def update(self, calibrated: float) -> float:
        self.alpha += calibrated
        self.beta += 1.0 - calibrated
        self.history.append(self.confidence)
        return calibrated

    @property
    def confidence(self) -> float:
        return self.alpha / (self.alpha + self.beta)

    @property
    def mode(self):
        if self.alpha > 1 and self.beta > 1:
            return (self.alpha - 1) / (self.alpha + self.beta - 2)
        return None

    @property
    def variance(self) -> float:
        ab = self.alpha + self.beta
        return (self.alpha * self.beta) / (ab * ab * (ab + 1))


# The fixed evidence stream both implementations consume.
DECISIONS = [0.8, 0.6, 0.9, 0.55, 0.95]


def r6(x: float) -> float:
    return round(x, 6)


def main() -> None:
    t = BeliefTracker()
    for d in DECISIONS:
        t.update(d)
    lines = [
        f"alpha={r6(t.alpha)}",
        f"beta={r6(t.beta)}",
        f"confidence={r6(t.confidence)}",
        f"mode={r6(t.mode)}",
        f"variance={r6(t.variance)}",
        "history=" + ",".join(str(r6(h)) for h in t.history),
    ]
    print("\n".join(lines))


if __name__ == "__main__":
    main()
