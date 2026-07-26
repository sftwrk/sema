#!/usr/bin/env python3
"""Faithful, stdlib-only reference for deep-loop budget arithmetic.

Transcribed from a `_run_deep` deep loop:
  iter_ratio = (iteration - 1) / max_iters
  time_ratio = elapsed_minutes / max_time_minutes
  budget_consumed = min(1.0, max(iter_ratio, time_ratio))

In Sema this becomes a queryable `budget` scope (see the design note); this port
matches the raw arithmetic that drives the stop condition.

Run via the operator-named interpreter:  "$SEMA_PYTHON" budget_ref.py
"""
from __future__ import annotations


def budget_consumed(iteration, max_iters, elapsed_min, max_time_min):
    iter_ratio = (iteration - 1) / max_iters if max_iters > 0 else 0.0
    time_ratio = elapsed_min / max_time_min if max_time_min else 0.0
    return min(1.0, max(iter_ratio, time_ratio))


# (iteration, max_iters, elapsed_minutes, max_time_minutes)
CASES = [
    (1, 8, 0.0, 30.0),
    (5, 8, 10.0, 30.0),
    (8, 8, 20.0, 30.0),
    (3, 8, 28.0, 30.0),
    (9, 8, 40.0, 30.0),
]


def r6(x: float) -> float:
    return round(x, 6)


def main() -> None:
    vals = [str(r6(budget_consumed(*c))) for c in CASES]
    print("budget=" + ",".join(vals))


if __name__ == "__main__":
    main()
