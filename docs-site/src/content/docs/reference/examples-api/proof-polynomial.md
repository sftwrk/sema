---
title: "proof-polynomial"
description: "The proof-polynomial worked example."
sidebar:
  order: 27
---

> The proof-polynomial worked example.

Run it from `sema/`:

```bash
sema check examples/proof-polynomial
SEMA_STRICT=1 sema run examples/proof-polynomial
sema assure examples/proof-polynomial --grade silver
```

## Source

### `src/main.sema`

```sema
"""Exact, checked polynomial identities without pretending Sema is Lean.

`prove_identity(lhs, rhs)` reads the equation syntax directly, normalizes only
the bounded integer-polynomial fragment, and independently replays the emitted
certificate. Unsupported/domain-sensitive claims stay `unknown`; false claims
carry a concrete checked counterexample.
"""

assure silver

equation binomial_cube() -> Proof:
    return prove_identity(
        ("x" + "y")^3,
        "x"^3 + 3*"x"^2*"y" + 3*"x"*"y"^2 + "y"^3,
    )

equation false_square() -> Proof:
    return prove_identity("x"^2, "x")

equation domain_sensitive() -> Proof:
    return prove_identity("x" / "x", 1)

test "checked polynomial proof outcomes remain distinct":
    check binomial_cube().status == "proved"
    check binomial_cube().accepted
    check false_square().status == "disproved"
    check domain_sensitive().status == "unknown"

def main() -> str !{observe.record}:
    proved = binomial_cube()
    disproved = false_square()
    unknown = domain_sensitive()
    ensure proved.status == "proved" and proved.accepted
    ensure disproved.status == "disproved"
    ensure unknown.status == "unknown"
    log.info(
        "polynomial proof",
        proof_ref=proved.proof_ref,
        certificate=proved.certificate,
        counterexample=disproved.counterexample,
        unknown_reason=unknown.reason,
    )
    return proved.proof_ref
```

## Reflected API

# `main`

Exact, checked polynomial identities without pretending Sema is Lean.

`prove_identity(lhs, rhs)` reads the equation syntax directly, normalizes only
the bounded integer-polynomial fragment, and independently replays the emitted
certificate. Unsupported/domain-sensitive claims stay `unknown`; false claims
carry a concrete checked counterexample.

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


