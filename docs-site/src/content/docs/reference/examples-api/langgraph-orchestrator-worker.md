---
title: "langgraph-orchestrator-worker"
description: "The langgraph-orchestrator-worker worked example."
sidebar:
  order: 18
---

> The langgraph-orchestrator-worker worked example.

Run it from `sema/`:

```bash
sema check examples/langgraph-orchestrator-worker
SEMA_STRICT=1 sema run examples/langgraph-orchestrator-worker
sema assure examples/langgraph-orchestrator-worker --grade silver
```

## Source

### `src/main.sema`

```sema
"""A compact LangGraph-style orchestrator-worker flow with durable native circuits.

The planner fixes canonical section order. `parallel` fans one bounded agent out
per section and merges results in that same order. The scripted executor makes
the example deterministic; a real executor can replace the same provider seam.
Circuit memos make an unchanged resume consume zero additional model calls, and
changing one planned section invalidates only that worker leaf.
"""

assure silver

def plan_sections(topic: str) -> list[str] !{}:
    return ["Context: " + topic, "Methods: " + topic, "Risks: " + topic]

@provides("agent.execute")
def scripted_executor(packet: dict[str, any]) -> str !{}:
    return packet["inputs"]["section"]

agent section_writer(section: str) -> str by scripted_model:
    sem "Write exactly the assigned report section without reordering it"
    budget model_calls=1, tokens=64
    ensure len(result) > 0

circuit write_report(topic: str) -> list[str] !{model.invoke}:
    budget agents=3, spawn_depth=0, model_calls=3, tokens=256
    sections = plan_sections(topic)
    return parallel [section_writer(section) for section in sections]

def run_report(topic: str) -> str !{model.invoke}:
    mut calls = 0
    mut report = []
    with meter as usage:
        report = write_report(topic)
        calls = usage.total_calls
    return "calls=" + str(calls) + "\n" + "\n".join(report)

test "planner preserves canonical section order":
    check plan_sections("Sema") == ["Context: Sema", "Methods: Sema", "Risks: Sema"]

def main() -> str !{model.invoke}:
    return run_report("Reliable agent workflows")
```

## Reflected API

# `main`

A compact LangGraph-style orchestrator-worker flow with durable native circuits.

The planner fixes canonical section order. `parallel` fans one bounded agent out
per section and merges results in that same order. The scripted executor makes
the example deterministic; a real executor can replace the same provider seam.
Circuit memos make an unchanged resume consume zero additional model calls, and
changing one planned section invalidates only that worker leaf.

# `def plan_sections`

```sema
def plan_sections(topic: str) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `topic` | `str` |

**Returns** `list[str]`

**Effects** `!{}`

# `def scripted_executor`

```sema
def scripted_executor(packet: dict[str, any]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `packet` | `dict[str, any]` |

**Returns** `str`

**Effects** `!{}`

# `agent section_writer`

```sema
agent section_writer(section: str) -> str
```

**Parameters**

| name | type |
|---|---|
| `section` | `str` |

**Returns** `str`

# `circuit write_report`

```sema
circuit write_report(topic: str) -> list[str] !{model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `topic` | `str` |

**Returns** `list[str]`

**Effects** `!{model.invoke}`

# `def run_report`

```sema
def run_report(topic: str) -> str !{model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `topic` | `str` |

**Returns** `str`

**Effects** `!{model.invoke}`

# `def main`

```sema
def main() -> str !{model.invoke}
```

**Returns** `str`

**Effects** `!{model.invoke}`


