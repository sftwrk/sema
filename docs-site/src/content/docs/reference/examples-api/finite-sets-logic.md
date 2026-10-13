---
title: "finite-sets-logic"
description: "Native finite logic. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 20
---

> Native finite logic. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-finite-logic**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/finite-sets-logic/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/finite-sets-logic/src/main.sema), lines 1–55 of 55. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Bounded exact finite sets and explicit strong-Kleene logic.

The returned record projects actual computed finite/logic values into ordinary
JSON data. It does not serialize Truth or claim unsupported implicit coercion.
"""
assure silver

def classify(value: int):
    if value == 2:
        return Truth.unknown("classification for 2 is pending")
    return Truth.true

test "constructors and algebra are exact and canonical":
    left = FiniteSet(3, 1, 2, 2)
    right = set([2, 4])
    ensure left == {1, 2, 3}
    ensure union(left, right) == {1, 2, 3, 4}
    ensure intersection(left, right) == {2}
    ensure set_difference(left, right) == {1, 3}
    ensure symmetric_difference(left, right) == {1, 3, 4}

test "bounded derived sets stay explicit":
    ensure cartesian_product({1, 2}, {3}) == {(1, 3), (2, 3)}
    ensure len(power_set({1, 2, 3})) == 8
    ensure indexed_union([{1, 2}, {2, 3}]) == {1, 2, 3}
    ensure indexed_intersection([{1, 2}, {2, 3}]) == {2}

test "unknown quantifier results remain distinct from false":
    verdict = forall({1, 2, 3}, classify)
    ensure verdict == Truth.unknown("classification for 2 is pending")
    ensure verdict != Truth.false
    ensure logical_and(verdict, false) == Truth.false
    ensure logical_or(verdict, true) == Truth.true
    ensure forall({1, 3}, classify) == Truth.true
    ensure forall({2}, classify) == Truth.unknown("classification for 2 is pending")

def main() !{observe.record}:
    left = FiniteSet(3, 1, 2, 2)
    right = set([2, 4])
    verdict = forall(left, classify)
    ensure verdict == Truth.unknown("classification for 2 is pending")
    log.info("finite logic", values=left, verdict=verdict)
    return {
        "values": sorted(list(left)),
        "union": sorted(list(union(left, right))),
        "intersection": sorted(list(intersection(left, right))),
        "difference": sorted(list(set_difference(left, right))),
        "symmetric_difference": sorted(list(symmetric_difference(left, right))),
        "power_set_count": len(power_set(left)),
        "verdict_is_unknown": verdict == Truth.unknown("classification for 2 is pending"),
        "verdict_is_false": verdict == Truth.false,
        "and_false_is_false": logical_and(verdict, false) == Truth.false,
        "or_true_is_true": logical_or(verdict, true) == Truth.true,
        "resolved_subset_is_true": forall({1, 3}, classify) == Truth.true,
    }
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/finite-sets-logic) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `main`
- `native-agent`
- `native-binary`
- `native-clock`
- `native-code`
- `native-config`
- `native-crypto`
- `native-csv`
- `native-db`
- `native-env`
- `native-event`
- `native-fs`
- `native-http`
- `native-io`
- `native-json`
- `native-log`
- `native-mcp`
- `native-memory`
- `native-net`
- `native-observe`
- `native-package`
- `native-path`
- `native-physics`
- `native-proc`
- `native-protocol`
- `native-receiver-bytes`
- `native-receiver-code`
- `native-receiver-dict`
- `native-receiver-list`
- `native-receiver-model`
- `native-receiver-physics-field`
- `native-receiver-physics-group`
- `native-receiver-physics-network`
- `native-receiver-physics-particles`
- `native-receiver-quantity`
- `native-receiver-signal`
- `native-receiver-str`
- `native-receiver-structtype`
- `native-receiver-task`
- `native-receiver-tensor`
- `native-semantic`
- `native-simulation`
- `native-skills`
- `native-sql`
- `native-stream`
- `native-toml`
- `native-tools`
- `native-truth`
- `native-ui`
- `native-yaml`
