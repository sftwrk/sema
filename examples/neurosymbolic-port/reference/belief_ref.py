#!/usr/bin/env python3
"""Reference implementation of Beta-Bernoulli confidence tracking, stdlib-only.

Code that has to answer "how sure am I so far?" keeps a Beta(alpha, beta)
posterior over a success rate and folds every decision in as a soft Bernoulli
observation: a calibrated confidence c in [0, 1] contributes c to alpha and
1 - c to beta. The posterior mean is the running confidence, the mode is the most
likely success rate once both shape parameters exceed 1, and the variance says
how settled the estimate is.

Equivalence oracle for `std.belief`: the numeric summary is printed as key=value
lines that the Sema port (`../belief/src/main.sema`) reproduces. Only the
arithmetic lives here; nothing is rendered or visualised.

Run via the operator-named interpreter:  "$SEMA_PYTHON" belief_ref.py
"""
from __future__ import annotations


class BetaPosterior:
    """Conjugate Beta posterior, updated by soft (fractional) evidence."""

    __slots__ = ("a", "b", "trace")

    def __init__(self, a: float = 1.0, b: float = 1.0) -> None:
        self.a = float(a)
        self.b = float(b)
        self.trace = [self.mean()]

    def observe(self, weight: float) -> None:
        """Fold one calibrated confidence in and record the resulting mean."""
        self.a += weight
        self.b += 1.0 - weight
        self.trace.append(self.mean())

    def mean(self) -> float:
        return self.a / (self.a + self.b)

    def peak(self) -> float | None:
        """Mode of the posterior; undefined while either shape sits at or below 1."""
        if min(self.a, self.b) <= 1.0:
            return None
        return (self.a - 1.0) / (self.a + self.b - 2.0)

    def spread(self) -> float:
        concentration = self.a + self.b
        return self.a * self.b / (concentration * concentration * (concentration + 1.0))


EVIDENCE = [0.8, 0.6, 0.9, 0.55, 0.95]


def q6(value: float) -> str:
    """Render at the six-decimal tolerance the equivalence harness compares at."""
    return str(round(value, 6))


def main() -> None:
    posterior = BetaPosterior()
    for weight in EVIDENCE:
        posterior.observe(weight)
    mode = posterior.peak()
    print(f"alpha={q6(posterior.a)}")
    print(f"beta={q6(posterior.b)}")
    print(f"confidence={q6(posterior.mean())}")
    print(f"mode={q6(mode)}")
    print(f"variance={q6(posterior.spread())}")
    print("history=" + ",".join(q6(seen) for seen in posterior.trace))


if __name__ == "__main__":
    main()
