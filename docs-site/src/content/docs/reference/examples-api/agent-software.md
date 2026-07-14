---
title: "agent-software"
description: "The agent-software worked example."
sidebar:
  order: 12
---

> The agent-software worked example.

Run it from `sema/`:

```bash
sema check examples/agent-software
SEMA_STRICT=1 sema run examples/agent-software
sema assure examples/agent-software --grade silver
```

## Source

### `src/main.sema`

```sema
"""Explorer→engineer→hardener delivery circuit with owned task handoff."""

assure silver

struct ChangeRequest:
    goal: str

struct PatchArtifact:
    summary: str
    verified: bool

def inspect(query: str) -> str !{}:
    return "project evidence for " + query

agent explorer(request: ChangeRequest) -> str by explorer_model:
    sem "Inspect read-only context and return a bounded evidence packet"
    use tools [inspect]
    budget model_calls=2, tokens=512

agent engineer(evidence: str) -> PatchArtifact by engineer_model:
    sem "Produce one isolated patch artifact; do not change unassigned files"
    budget model_calls=2, tokens=1024
    ensure result.verified == true

agent hardener(patch: PatchArtifact) -> PatchArtifact by reviewer_model:
    sem "Review correctness, security, recovery, and acceptance evidence"
    budget model_calls=2, tokens=768
    ensure result.verified == true

circuit deliver(request: ChangeRequest) -> PatchArtifact !{agent.spawn, model.invoke}:
    budget agents=4, spawn_depth=1, model_calls=8, tokens=6000
    evidence = explorer(request)
    implementation = spawn engineer(evidence)
    patch = implementation.join()?
    return hardener(patch)

def main() -> PatchArtifact !{agent.spawn, model.invoke}:
    result = deliver(ChangeRequest(goal="add bounded retry handling"))
    print(result.summary)
    return result
```

## Reflected API

# `main`

Explorer→engineer→hardener delivery circuit with owned task handoff.

# `struct ChangeRequest`

**Fields**

| field | type | descriptor |
|---|---|---|
| `goal` | `str` |  |

# `struct PatchArtifact`

**Fields**

| field | type | descriptor |
|---|---|---|
| `summary` | `str` |  |
| `verified` | `bool` |  |

# `def inspect`

```sema
def inspect(query: str) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `query` | `str` |

**Returns** `str`

**Effects** `!{}`

# `agent explorer`

```sema
agent explorer(request: ChangeRequest) -> str
```

**Parameters**

| name | type |
|---|---|
| `request` | `ChangeRequest` |

**Returns** `str`

# `agent engineer`

```sema
agent engineer(evidence: str) -> PatchArtifact
```

**Parameters**

| name | type |
|---|---|
| `evidence` | `str` |

**Returns** `PatchArtifact`

# `agent hardener`

```sema
agent hardener(patch: PatchArtifact) -> PatchArtifact
```

**Parameters**

| name | type |
|---|---|
| `patch` | `PatchArtifact` |

**Returns** `PatchArtifact`

# `circuit deliver`

```sema
circuit deliver(request: ChangeRequest) -> PatchArtifact !{agent.spawn, model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `request` | `ChangeRequest` |

**Returns** `PatchArtifact`

**Effects** `!{agent.spawn, model.invoke}`

# `def main`

```sema
def main() -> PatchArtifact !{agent.spawn, model.invoke}
```

**Returns** `PatchArtifact`

**Effects** `!{agent.spawn, model.invoke}`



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


