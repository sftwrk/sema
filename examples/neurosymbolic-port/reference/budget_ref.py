#!/usr/bin/env python3
"""Reference implementation of agentic-loop budget consumption, stdlib-only.

A long-running search loop needs one scalar to answer "how much of the allowance
is gone?" before deciding whether to keep going. That scalar is the worse of two
independent pressures — rounds already completed against the round limit, minutes
elapsed against the minute limit — clamped at fully spent. A limit of zero exerts
no pressure at all.

Equivalence oracle for the budget arithmetic that the Sema port
(`../budget/src/main.sema`) exposes as a queryable scope: one comma-separated
vector of consumption readings, one reading per scripted scenario.

Run via the operator-named interpreter:  "$SEMA_PYTHON" budget_ref.py
"""
from __future__ import annotations


def fraction_spent(
    round_index: int, round_limit: int, minutes_used: float, minute_limit: float
) -> float:
    """Consumption in [0, 1]. `round_index` is 1-based and names the round about
    to run, so the rounds already behind it number `round_index - 1`."""
    by_rounds = (round_index - 1) / round_limit if round_limit > 0 else 0.0
    by_clock = minutes_used / minute_limit if minute_limit > 0 else 0.0
    pressure = max(by_rounds, by_clock)
    return 1.0 if pressure > 1.0 else pressure


SCENARIOS = [
    (1, 8, 0.0, 30.0),
    (5, 8, 10.0, 30.0),
    (8, 8, 20.0, 30.0),
    (3, 8, 28.0, 30.0),
    (9, 8, 40.0, 30.0),
]


def main() -> None:
    readings = []
    for round_index, round_limit, minutes_used, minute_limit in SCENARIOS:
        spent = fraction_spent(round_index, round_limit, minutes_used, minute_limit)
        readings.append(str(round(spent, 6)))
    print("budget=" + ",".join(readings))


if __name__ == "__main__":
    main()
