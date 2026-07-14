---
title: "dense-linalg-solvers"
description: "The dense-linalg-solvers worked example."
sidebar:
  order: 17
---

> The dense-linalg-solvers worked example.

Run it from `sema/`:

```bash
sema check examples/dense-linalg-solvers
SEMA_STRICT=1 sema run examples/dense-linalg-solvers
sema assure examples/dense-linalg-solvers --grade silver
```

## Source

### `src/main.sema`

```sema
"""Bounded SVD-derived dense-real solvers with explicit numerical evidence.

`pinv` returns the Moore-Penrose pseudoinverse, `cond` returns the spectral
2-norm condition number, and `lstsq` returns
`(solution, residual_norm, numerical_rank, singular_values)`.
"""

import math

assure silver

equation rectangular_profile() -> any:
    matrix := [[2.0, 0.0, 0.0], [0.0, 4.0, 0.0]]
    return (pinv(matrix), pseudoinverse(matrix), cond(matrix), condition_number(matrix))

equation minimum_norm_fit() -> any:
    matrix := [[1.0], [1.0]]
    rhs := [1.0, 3.0]
    return (lstsq(matrix, rhs), least_squares(matrix, rhs))

equation singular_condition() -> any:
    return cond([[1.0, 0.0], [0.0, 0.0]])

test "rectangular pseudoinverse reverses the matrix shape":
    profile = rectangular_profile()
    inverse = profile[0]
    check shape(inverse) == [3, 2]
    check inverse[0][0] == 0.5
    check inverse[1][1] == 0.25
    check all(inverse == profile[1])
    check profile[2] == profile[3]
    check profile[2] == 2.0

test "least squares returns the minimum-norm solution and diagnostics":
    fits = minimum_norm_fit()
    fit = fits[0]
    check abs(fit[0][0] - 2.0) < 1e-12
    check abs(fit[1] * fit[1] - 2.0) < 1e-12
    check fit[2] == 1
    check abs(fit[3][0] * fit[3][0] - 2.0) < 1e-12
    check fit == fits[1]

test "rank deficiency has an explicit infinite condition number":
    check singular_condition() == math.inf

def main() -> dict !{}:
    profile = rectangular_profile()
    fit = minimum_norm_fit()[0]
    return {
        "pseudoinverse": profile[0],
        "condition_number": profile[2],
        "solution": fit[0],
        "residual_norm": fit[1],
        "rank": fit[2],
        "singular_values": fit[3],
        "singular_condition": singular_condition(),
    }
```

## Reflected API

# `main`

Bounded SVD-derived dense-real solvers with explicit numerical evidence.

`pinv` returns the Moore-Penrose pseudoinverse, `cond` returns the spectral
2-norm condition number, and `lstsq` returns
`(solution, residual_norm, numerical_rank, singular_values)`.

# `def main`

```sema
def main() -> dict !{}
```

**Returns** `dict`

**Effects** `!{}`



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


