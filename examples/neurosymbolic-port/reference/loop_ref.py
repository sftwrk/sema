#!/usr/bin/env python3
"""Faithful, stdlib-only reference for deep-loop termination.

Distills the control logic of a `_run_deep` loop (~300 lines): each iteration
accumulates facts and updates the Beta belief with that iteration's calibrated
confidence, and the loop stops when the posterior crosses the threshold, when
iterations run out, or at max_iters. The Sema port expresses the same thing as a
reusable `loop_until` combinator composed with the belief type
(../loop/src/main.sema), proven equivalent here.

Run via the operator-named interpreter:  "$SEMA_PYTHON" loop_ref.py
"""
from __future__ import annotations


class Belief:
    def __init__(self):
        self.alpha = 1.0
        self.beta = 1.0

    def update(self, c: float) -> None:
        self.alpha += c
        self.beta += 1.0 - c

    @property
    def confidence(self) -> float:
        return self.alpha / (self.alpha + self.beta)


DECISIONS = [0.7, 0.8, 0.9, 0.95]   # scripted per-iteration calibrated confidence
FACTS_PER = [3, 2, 4, 1]
MAX_ITERS = 8
THRESHOLD = 0.68


def deep_loop():
    b = Belief()
    facts = 0
    stopped = 0
    for i in range(1, MAX_ITERS + 1):
        if i - 1 >= len(DECISIONS):
            break
        facts += FACTS_PER[i - 1]
        b.update(DECISIONS[i - 1])
        stopped = i
        if b.confidence >= THRESHOLD:
            break
    return stopped, facts, b.confidence


def main() -> None:
    stopped, facts, conf = deep_loop()
    print(f"stopped={stopped}")
    print(f"facts={facts}")
    print(f"confidence={round(conf, 6)}")


if __name__ == "__main__":
    main()
