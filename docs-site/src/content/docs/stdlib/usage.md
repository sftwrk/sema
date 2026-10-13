---
title: std.usage
description: Model usage accounting — accumulate token counts across calls and price them with caller-supplied rates. Complements the ambient with meter scope.
sidebar:
  order: 7
---

`std.usage` is explicit **model usage accounting**: a `Usage` struct you add up
across calls, and a `Pricing` struct that turns those counts into a cost estimate.
Rates are always passed in by the caller — nothing is hardcoded.

**Import fragment — the public accounting types/functions used by the two complete programs below.**

```sema
from std.usage import Usage, Pricing, zero, estimate_cost
```

## Why it exists

Tracking tokens and cost across a pipeline is otherwise done by threading a
`(result, usage)` tuple through every function, or by a heavyweight framework
usage tracker. `std.usage` gives you a small, addable value instead — and because
`Pricing` is a parameter, the same accounting works for any provider's rate card.

## `Usage` — an accumulating tally

`Usage` records prompt, completion, reasoning, and cached tokens, plus call and
token totals and a running `cost_estimate`. Start from `zero()` and combine tallies
with `add`, which returns a **new** summed `Usage`:

**Complete executable program — `src/main.sema` and an empty `sema.toml`; the records are supplied example data.**

```sema
from std.usage import Usage, zero

def main() -> int !{}:
    # Supplied accounting records, not observations of a live model call.
    call_one_usage = Usage(prompt_tokens=100, completion_tokens=20,
        reasoning_tokens=0, cached_tokens=40, total_calls=1,
        total_tokens=120, cost_estimate=0.0)
    call_two_usage = Usage(prompt_tokens=50, completion_tokens=10,
        reasoning_tokens=0, cached_tokens=0, total_calls=1,
        total_tokens=60, cost_estimate=0.0)
    total = zero().add(call_one_usage).add(call_two_usage)
    ensure total.total_tokens == 180
    ensure total.total_calls == 2
    ensure total.cached_tokens == 40
    return total.total_tokens
```

## `Pricing` — caller-supplied rates

`Pricing` holds per-unit rates: `input`, `cached_input`, `output`, and per-`calls`.
`estimate_cost(u, p)` prices a `Usage` against a `Pricing`, charging cached input
tokens at the cached rate and everything else at its rate:

**Complete executable alternative — its own `src/main.sema` and empty `sema.toml`; rates are illustrative.**

```sema
from std.usage import Usage, Pricing, estimate_cost

def main() -> float !{}:
    usage = Usage(prompt_tokens=150, completion_tokens=30,
        reasoning_tokens=0, cached_tokens=40, total_calls=2,
        total_tokens=180, cost_estimate=0.0)
    # Illustrative dollars per token, not a current provider rate card.
    rates = Pricing(input=0.00000015, cached_input=0.000000075,
                    output=0.0000006, calls=0.0)
    cost = estimate_cost(usage, rates)
    ensure abs(cost - 0.0000375) < 1e-12
    return cost
```

## Ambient metering vs. explicit accounting

`std.usage` is the *explicit* path — you hold and pass the `Usage` values
yourself. For *ambient, automatic* accounting, Sema has a language construct:

**Complete executable model-accounting program — pair `src/main.sema` with the explicit test-engine configuration below.**

```sema
def main() -> int !{model.invoke}:
    article = "Sema keeps model calls explicit in effect rows."
    with meter as u:
        summary = generate(article)
        ensure len(summary) > 0
        ensure u.total_calls == 1
        ensure u.total_tokens > 0
        return u.total_calls
```

For this meter fixture only, explicitly opt into the hermetic test engine in
`sema.toml`; it demonstrates accounting, not model quality:

**Project configuration — save as `sema.toml` beside the meter program; TOML, not Sema source.**

```toml
[engine]
deterministic = true
```

For a real model run, remove that opt-in and configure a real provider/model.
Missing or failed model setup is an error, not a request for a silent mock.

The `with meter as u:` scope (spec §3.6) tallies every model call in its body
without any tuple threading, and `with budget(tokens=…, model_calls=…) as b:` adds a
hard spend cap that aborts when exceeded. Use the ambient scopes for enforcement
and convenience; use `std.usage` when you need to hold, merge, or serialize
tallies explicitly.

:::tip[Governance builds on this]
Usage accounting is the raw material for spend caps and reporting. See
[Budgets](/governance/budget/) for how `with budget(...)` turns these counts
into enforced limits.
:::

:::note[add and estimate_cost are pure]
`Usage.add`, `zero`, and `estimate_cost` all carry `!{}` — no I/O, no model
calls. They are safe to use anywhere in the deterministic core.
:::

See the full field and function reference in the generated
[std.usage API reference](/reference/stdlib-api/usage/).
