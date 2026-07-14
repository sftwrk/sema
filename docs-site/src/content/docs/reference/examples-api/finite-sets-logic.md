---
title: "finite-sets-logic"
description: "The finite-sets-logic worked example."
sidebar:
  order: 19
---

> The finite-sets-logic worked example.

Run it from `sema/`:

```bash
sema check examples/finite-sets-logic
SEMA_STRICT=1 sema run examples/finite-sets-logic
sema assure examples/finite-sets-logic --grade silver
```

## Source

### `src/main.sema`

```sema
"""Bounded exact finite sets and explicit three-valued logic.

`FiniteSet` is immutable, extensional, and never inferred from a scalar. Sets
hold at most 4,096 canonical finite elements; `power_set` accepts at most 12
inputs, and indexed intersection of an empty family is `UnknownUniverse`.
`Truth.unknown(reason)` has no implicit boolean conversion: resolve it with the
strong-Kleene `logical_*` operations or compare it explicitly.
"""

assure silver

def classify(value: int) -> Truth !{}:
    if value == 2:
        return Truth.unknown("classification for 2 is pending")
    return Truth.true

test "constructors and algebra are exact and canonical":
    left = FiniteSet(3, 1, 2, 2)
    right = set([2, 4])
    check left == {1, 2, 3}
    check union(left, right) == {1, 2, 3, 4}
    check intersection(left, right) == {2}
    check set_difference(left, right) == {1, 3}
    check symmetric_difference(left, right) == {1, 3, 4}

test "bounded derived sets stay explicit":
    check cartesian_product({1, 2}, {3}) == {(1, 3), (2, 3)}
    check len(power_set({1, 2, 3})) == 8
    check indexed_union([{1, 2}, {2, 3}]) == {1, 2, 3}
    check indexed_intersection([{1, 2}, {2, 3}]) == {2}

test "unknown quantifier results are never false by coercion":
    verdict = forall({1, 2, 3}, classify)
    check verdict == Truth.unknown("classification for 2 is pending")
    check logical_and(verdict, false) == Truth.false
    check logical_or(verdict, true) == Truth.true

def main() -> str !{observe.record}:
    values = {1, 2, 3}
    verdict = forall(values, classify)
    ensure verdict == Truth.unknown("classification for 2 is pending")
    log.info("finite logic", values=values, verdict=verdict)
    return "bounded finite-set algebra and explicit Unknown verified"
```

## Reflected API

# `main`

Bounded exact finite sets and explicit three-valued logic.

`FiniteSet` is immutable, extensional, and never inferred from a scalar. Sets
hold at most 4,096 canonical finite elements; `power_set` accepts at most 12
inputs, and indexed intersection of an empty family is `UnknownUniverse`.
`Truth.unknown(reason)` has no implicit boolean conversion: resolve it with the
strong-Kleene `logical_*` operations or compare it explicitly.

# `def classify`

```sema
def classify(value: int) -> Truth !{}
```

**Parameters**

| name | type |
|---|---|
| `value` | `int` |

**Returns** `Truth`

**Effects** `!{}`

# `def main`

```sema
def main() -> str !{observe.record}
```

**Returns** `str`

**Effects** `!{observe.record}`



# python (native adapter)

Governed persistent Python worker — bring it in with `import python`; calls require their declared process effects.

# interop

## `python.import(module) -> any`

Import a Python module through the governed persistent worker and return an authenticated immutable object handle.

- domain: one nonempty dotted ASCII module name, at most 512 UTF-8 bytes
- shape: scalar
- returns: `any`
- effects: `ffi.call`
- example: `python.import("builtins")`

## `python.call(module, member, args) -> any`

Call one Python module member with explicit positional arguments and forwarded unique keyword arguments.

- domain: bounded dotted ASCII module, one ASCII member, explicit positional-argument list, and unique forwarded keywords
- shape: scalar
- returns: `any`
- keywords: any unique names
- effects: `ffi.call`
- example: `python.call("builtins", "len", [[1, 2]])`

## `python.method(object, member, args) -> any`

Resolve and call one exact member on an authenticated Python object handle.

- domain: authenticated Python handle, one ASCII member, explicit positional-argument list, and unique forwarded keywords
- shape: scalar
- returns: `any`
- keywords: any unique names
- effects: `ffi.call`
- example: `python.method(python.import("builtins"), "dict", [])`

## `python.attr(object, member) -> any`

Resolve one exact member on an authenticated Python object handle.

- domain: authenticated Python handle and one ASCII member at most 256 UTF-8 bytes
- shape: scalar
- returns: `any`
- effects: `ffi.call`
- example: `python.attr(python.import("builtins"), "len")`

## `python.str(object) -> str`

Return Python's bounded string representation of an authenticated handle.

- domain: authenticated Python object handle
- shape: scalar
- returns: `str`
- effects: `ffi.call`
- example: `python.str(python.import("builtins"))`

## `python.free(object) -> any`

Release an authenticated Python object handle and propagate worker failures.

- domain: authenticated Python object handle
- shape: scalar
- returns: `any`
- effects: `ffi.call`
- example: `python.free(python.import("builtins"))`


