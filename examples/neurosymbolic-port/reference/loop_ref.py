#!/usr/bin/env python3
"""Reference implementation of confidence-driven loop termination, stdlib-only.

Underneath the I/O of an iterative search sits a small state machine: starting from
a uniform Beta(1, 1) prior, each round harvests some facts and folds that round's
calibrated confidence into the posterior, and the loop ends the moment the
posterior crosses the confidence threshold, or the evidence runs out, or the round
limit is reached — whichever comes first.

A scripted evidence stream makes the state machine deterministic, so it can be
checked against the Sema port, which expresses the same control flow as a
reusable `loop_until` combinator composed with the belief type
(`../loop/src/main.sema`). The stream lands close to a tie on purpose:
accumulating `beta + (1.0 - weight)` in binary floating point leaves round three
a hair under the threshold, so a fourth round runs.

Run via the operator-named interpreter:  "$SEMA_PYTHON" loop_ref.py
"""
from __future__ import annotations

from itertools import islice

PRIOR = (1.0, 1.0)
CALIBRATED = [0.7, 0.8, 0.9, 0.95]
HARVEST = [3, 2, 4, 1]
ROUND_LIMIT = 8
THRESHOLD = 0.68


def search_until_confident() -> tuple[int, int, float]:
    """Return the rounds run, the facts gathered, and the final posterior mean."""
    alpha, beta = PRIOR
    facts = 0
    rounds = 0
    schedule = islice(zip(CALIBRATED, HARVEST), ROUND_LIMIT)
    for rounds, (weight, gained) in enumerate(schedule, start=1):
        facts += gained
        alpha, beta = alpha + weight, beta + (1.0 - weight)
        if alpha / (alpha + beta) >= THRESHOLD:
            break
    return rounds, facts, alpha / (alpha + beta)


def main() -> None:
    rounds, facts, confidence = search_until_confident()
    print(f"stopped={rounds}")
    print(f"facts={facts}")
    print(f"confidence={round(confidence, 6)}")


if __name__ == "__main__":
    main()
