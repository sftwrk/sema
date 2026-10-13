---
title: std.belief
description: Beta-Bernoulli evidence accumulation with explicit priors and honest calibration limits.
sidebar:
  order: 2
---

`std.belief` represents a Beta distribution over a Bernoulli probability. A soft
observation `conf` updates `alpha += conf` and `beta += 1 - conf`. The mean is
`alpha / (alpha + beta)`. This mathematical posterior is **not empirical
calibration evidence** for a model or for arbitrarily supplied scores.

## A complete bounded example

Complete executable project: save the source as `src/main.sema` in a normal Sema
project. It uses no model, network, or external data. The observation values below
are explicit synthetic evidence used to demonstrate arithmetic, not measured
classifier performance.

Complete executable program — `belief-posterior`; [source and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
from std.belief import Belief, prior
from std.agent_loop import loop_until

def main() -> None !{observe.record}:
    uniform = prior()
    skeptical = Belief(alpha=1.0, beta=4.0, history=[0.2])
    ensure uniform.confidence() == 0.5
    ensure skeptical.confidence() == 0.2
    uniform.update(0.9)
    uniform.update(0.8)
    uniform.update(0.3)
    ensure abs(uniform.confidence() - 0.6) < 1e-12
    ensure len(uniform.history) == 4
    updated = loop_until(prior(), 3, state => state.bumped(1.0), state => state.confidence() >= 0.8)
    ensure updated.confidence() == 0.8
    ensure prior().confidence() == 0.5
    informative = Belief(alpha=8.0, beta=2.0, history=[0.8])
    ensure informative.confidence() == 0.8
    ensure informative.mode() == 0.875
    ensure abs(informative.variance() - 16.0 / 1100.0) < 1e-12
    print("posterior=0.6 bounded-loop=0.8 mode=0.875")
```

Run `sema check .` and `SEMA_STRICT=1 sema run .`. The exact output is
`posterior=0.6 bounded-loop=0.8 mode=0.875`. The executable requirements verify the
posterior, bounded functional loop, unchanged fresh prior and analytic variance.

## Constructing and updating

`prior()` is the public uniform Beta(1, 1) constructor. For a chosen prior, use the
public `Belief(alpha=..., beta=..., history=...)` constructor with positive shape
parameters and an initial mean in `history`. `prior_with` is an internal helper,
not an importable public API. No documentation-only export is implied.

`update(conf)` mutates the receiver and appends the updated confidence to history.
`bumped(conf)` returns a new belief for immutable state threading; it does not
append a history sample. Admit confidence observations in `[0, 1]` at your input
boundary. Do not interpret a score of `0.5` as no observation: it adds equal
pseudo-counts, changing uncertainty even when the mean remains the same.

## Reading the distribution

| Method | Meaning |
|---|---|
| `confidence()` | Posterior mean `alpha / (alpha + beta)` |
| `mode()` | Interior mode `(alpha - 1)/(alpha + beta - 2)` when both shapes exceed 1; the current implementation returns `0.0` otherwise |
| `variance()` | `alpha * beta / ((alpha + beta)^2 * (alpha + beta + 1))` |

A stopping threshold is an application choice, not a scientific guarantee. Keep
its validation separate from the correctness of these update equations. See the
[generated API](/reference/stdlib-api/belief/) for public declarations and effects.
