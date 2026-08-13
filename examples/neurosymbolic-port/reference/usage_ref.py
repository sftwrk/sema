#!/usr/bin/env python3
"""Reference implementation of token accounting and cost estimation, stdlib-only.

Every model call comes back with a handful of counters — prompt, completion,
reasoning and cached tokens, plus the call itself — so anything that wants to
report what a run cost has to accumulate those field by field and then price the
total. The accumulation is a record that adds field-wise; the pricing is one
formula charging uncached input, cached input, output and per-call fees at their
own rates.

Equivalence oracle for `std.usage` (`../usage/src/main.sema`), which is the record
the ambient meter scope accumulates into.

Run via the operator-named interpreter:  "$SEMA_PYTHON" usage_ref.py
"""
from __future__ import annotations

from typing import NamedTuple


class Usage(NamedTuple):
    """One call's counters, or the field-wise total of several."""

    prompt_tokens: int = 0
    completion_tokens: int = 0
    reasoning_tokens: int = 0
    cached_tokens: int = 0
    total_calls: int = 0
    total_tokens: int = 0
    cost_estimate: float = 0.0

    def __add__(self, other: "Usage") -> "Usage":
        return Usage(*(mine + theirs for mine, theirs in zip(self, other)))


class Pricing(NamedTuple):
    """Rates per token, or per call for `per_call`; a rate left out is free."""

    uncached_input: float = 0.0
    cached_input: float = 0.0
    output: float = 0.0
    per_call: float = 0.0


def price(usage: Usage, rates: Pricing) -> float:
    """Cached prompt tokens bill at the cached rate, the remaining prompt tokens at
    the input rate; completions and calls are charged on top."""
    uncached = usage.prompt_tokens - usage.cached_tokens
    return (
        uncached * rates.uncached_input
        + usage.cached_tokens * rates.cached_input
        + usage.completion_tokens * rates.output
        + usage.total_calls * rates.per_call
    )


CALLS = [
    Usage(prompt_tokens=1000, completion_tokens=200, cached_tokens=100, total_calls=1,
          total_tokens=1200),
    Usage(prompt_tokens=500, completion_tokens=800, reasoning_tokens=300, total_calls=1,
          total_tokens=1300),
    Usage(prompt_tokens=2000, completion_tokens=150, cached_tokens=500, total_calls=1,
          total_tokens=2150),
]
RATES = Pricing(uncached_input=0.40 / 1e6, cached_input=0.10 / 1e6, output=1.60 / 1e6)


def field_value(value) -> str:
    """Token counts print as integers; the cost is quantized to six decimals."""
    return str(round(value, 6)) if isinstance(value, float) else str(value)


def main() -> None:
    totals = sum(CALLS, Usage())
    billed = totals._replace(cost_estimate=price(totals, RATES))
    for name, value in zip(Usage._fields, billed):
        print(f"{name}={field_value(value)}")


if __name__ == "__main__":
    main()
