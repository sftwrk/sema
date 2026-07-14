---
title: "complex-tensors"
description: "The complex-tensors worked example."
sidebar:
  order: 15
---

> The complex-tensors worked example.

Run it from `sema/`:

```bash
sema check examples/complex-tensors
SEMA_STRICT=1 sema run examples/complex-tensors
sema assure examples/complex-tensors --grade silver
```

## Source

### `src/main.sema`

```sema
"""Bounded dense-complex tensor construction and elementwise math."""

import math

assure silver

def signal() -> Tensor !{}:
    return tensor([complex(1.0, 2.0), complex(-0.5, 0.25)], dtype="complex")

test "complex tensor dtype, shape, promotion, and magnitude":
    values = signal()
    check dtype(values) == "complex"
    check shape(values) == [2]
    check dtype(values + tensor([2.0, 3.0])) == "complex"
    check sum(values) == complex(0.5, 2.25)
    check mean(values) == complex(0.25, 1.125)
    check prod(values) == complex(-1.0, -0.75)
    matrix = tensor([[complex(1.0, 2.0), complex(-0.5, 0.25)], [complex(1.0, 2.0), complex(-0.5, 0.25)]], dtype="complex")
    check shape(sum(matrix, axis=-1, keepdims=true)) == [2, 1]
    selected = where(tensor([true, false], dtype="bool"), values, tensor([complex(0.0, 0.0), complex(0.0, 0.0)], dtype="complex"))
    check dtype(selected) == "complex"
    check shape(selected) == [2]
    check sum(selected) == complex(1.0, 2.0)
    check sum(abs(values)) > 0.0

def main() -> any !{}:
    values = signal()
    mask = tensor([true, false], dtype="bool")
    zeros = tensor([complex(0.0, 0.0), complex(0.0, 0.0)], dtype="complex")
    return (dtype(values), shape(values), sum(values), mean(values), prod(values), where(mask, values, zeros), abs(values), math.exp(values))
```

## Reflected API

# `main`

Bounded dense-complex tensor construction and elementwise math.

# `def signal`

```sema
def signal() -> Tensor !{}
```

**Returns** `Tensor`

**Effects** `!{}`

# `def main`

```sema
def main() -> any !{}
```

**Returns** `any`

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


