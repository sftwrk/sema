#!/usr/bin/env python3
"""Faithful, stdlib-only reference for SymbolicAI usage accounting.

Transcribed from `RuntimeInfo.__add__` (symbolicai/symai/utils.py) and the
`estimate_cost` used in `tests/test_components.py`. This is the deterministic
core that `MetadataTracker` (~470 lines of per-provider token math) exists to
feed. In Sema this becomes a small struct + one cost function — and, ultimately,
an ambient meter (see the design note); this port proves the arithmetic matches.

Run via the operator-named interpreter:  "$SEMA_PYTHON" usage_ref.py
"""
from __future__ import annotations


class Usage:
    """Mirrors RuntimeInfo's 8 accumulated fields."""

    def __init__(self, prompt=0, completion=0, reasoning=0, cached=0, calls=0, total=0, cost=0.0):
        self.prompt_tokens = prompt
        self.completion_tokens = completion
        self.reasoning_tokens = reasoning
        self.cached_tokens = cached
        self.total_calls = calls
        self.total_tokens = total
        self.cost_estimate = cost

    def __add__(self, o: "Usage") -> "Usage":
        return Usage(
            self.prompt_tokens + o.prompt_tokens,
            self.completion_tokens + o.completion_tokens,
            self.reasoning_tokens + o.reasoning_tokens,
            self.cached_tokens + o.cached_tokens,
            self.total_calls + o.total_calls,
            self.total_tokens + o.total_tokens,
            self.cost_estimate + o.cost_estimate,
        )


def estimate_cost(u: Usage, pricing: dict) -> float:
    """Exactly the test's cost model: (prompt-cached)*in + cached*cached_in +
    completion*out + calls*call."""
    input_cost = (u.prompt_tokens - u.cached_tokens) * pricing.get("input", 0)
    cached_input_cost = u.cached_tokens * pricing.get("cached_input", 0)
    output_cost = u.completion_tokens * pricing.get("output", 0)
    call_cost = u.total_calls * pricing.get("calls", 0)
    return input_cost + cached_input_cost + output_cost + call_cost


# A fixed set of per-call usage records (as a MetadataTracker would surface),
# and a pricing table (gpt-4.1-mini-ish, $/token).
CALLS = [
    Usage(prompt=1000, completion=200, reasoning=0, cached=100, calls=1, total=1200),
    Usage(prompt=500, completion=800, reasoning=300, cached=0, calls=1, total=1300),
    Usage(prompt=2000, completion=150, reasoning=0, cached=500, calls=1, total=2150),
]
PRICING = {
    "input": 0.40 / 1e6,
    "cached_input": 0.10 / 1e6,
    "output": 1.60 / 1e6,
    "calls": 0.0,
}


def r6(x: float) -> float:
    return round(x, 6)


def main() -> None:
    total = Usage()
    for c in CALLS:
        total = total + c
    total.cost_estimate = estimate_cost(total, PRICING)
    lines = [
        f"prompt_tokens={total.prompt_tokens}",
        f"completion_tokens={total.completion_tokens}",
        f"reasoning_tokens={total.reasoning_tokens}",
        f"cached_tokens={total.cached_tokens}",
        f"total_calls={total.total_calls}",
        f"total_tokens={total.total_tokens}",
        f"cost_estimate={r6(total.cost_estimate)}",
    ]
    print("\n".join(lines))


if __name__ == "__main__":
    main()
