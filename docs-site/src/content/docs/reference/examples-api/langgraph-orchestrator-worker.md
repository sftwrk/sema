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
"""LangGraph-parity orchestrator-worker flow over durable native Sema circuits.

The pinned reference (`reference/oracle.py`, langgraph==1.2.9 +
langchain-core==1.4.9) EXECUTES LangGraph: reducer-backed state, dynamic
`Send` worker dispatch, checkpointer persistence, node caching, one retried
worker whose failed write rolls back, a typed approval interrupt/resume, and
replay/fork time travel. This fixture expresses the same scenario matrix with
native agents and circuits; `sema-runtime`'s `langgraph_parity` test compares
canonical final state, canonical worker event sequences, and counters.

`SCENARIO` selects one lane per process (all spellings are 8 bytes so the
parity test can swap scenarios and resume runs without moving source spans):

- `matrix00` (default): fan-out at 1/3/16/64 workers, retry-with-rollback,
  and the approval-request phase — one canonical JSON line each.
- `fanout01|fanout03|fanout16|fanout64`, `retry000`: single lanes. A resumed
  `fanout03` run is the replay lane (all worker leaves reused, zero model
  calls); resuming it after the planner's `Methods:`->`Results:` edit is the
  fork lane (exactly one leaf re-executes).
- `approve0`/`approve1`: approval request, then resume-with-decision on the
  same run id (all leaves reused). Sema has no durable typed interrupt value
  yet, so the decision arrives as typed circuit input on resume; the runtime
  gap is classified in the example README.
"""

assure silver

TOPIC = "Reliable agent workflows"
SCENARIO = "matrix00"

def plan_sections(topic: str, count: int) -> list[str] !{}:
    if count == 3:
        return ["Context: " + topic, "Methods: " + topic, "Risks: " + topic]
    mut sections = []
    for index in range(count):
        sections.append("Part " + str(index) + ": " + topic)
    return sections

@provides("agent.execute")
def scripted_executor(packet: dict[str, any]) -> str !{}:
    section = packet["inputs"]["section"]
    if packet["agent"] == "flaky_writer" and packet["inputs"]["attempt"] == 0 and section.startswith("Methods"):
        return ""
    return "drafted:" + section

agent section_writer(section: str) -> str by scripted_model:
    sem "Write exactly the assigned report section without reordering it"
    budget model_calls=1, tokens=64
    ensure len(result) > 0

agent flaky_writer(section: str, attempt: int) -> str by scripted_model:
    sem "Write the assigned section; the flaky section fails its first attempt"
    budget model_calls=1, tokens=64
    ensure len(result) > 0

circuit write_report(topic: str, count: int) -> list[str] !{model.invoke}:
    budget agents=64, spawn_depth=0, model_calls=64, tokens=16384
    sections = plan_sections(topic, count)
    return parallel [section_writer(section) for section in sections]

circuit write_report_retry(topic: str) -> dict[str, any] !{model.invoke, agent.spawn}:
    budget agents=4, spawn_depth=1, model_calls=4, tokens=1024
    sections = plan_sections(topic, 3)
    mut report = []
    mut failed = 0
    for section in sections:
        outcome = (spawn flaky_writer(section, 0)).join()
        match outcome:
            case Ok(text):
                report.append(text)
            case Err(_):
                failed = failed + 1
                report.append(flaky_writer(section, 1))
    return {"report": report, "failed": failed}

circuit approved_report(topic: str, approved: bool, note: str) -> dict[str, any] !{model.invoke}:
    budget agents=3, spawn_depth=0, model_calls=3, tokens=1024
    sections = plan_sections(topic, 3)
    report = parallel [section_writer(section) for section in sections]
    summary = "approve " + str(len(report)) + " sections"
    if approved:
        return {"status": "approved", "report": report, "note": note, "summary": summary}
    return {"status": "awaiting_approval", "report": report, "summary": summary}

def canonical(scenario: str, plan: list[str], sections: list[str], approval: any, interrupt: any, executed: int, reused: int, failed: int) -> str !{}:
    return json.dumps({
        "scenario": scenario,
        "final": {"topic": TOPIC, "plan": plan, "sections": sections, "approval": approval},
        "interrupt": interrupt,
        "counters": {"executed": executed, "reused": reused, "failed": failed, "model_calls": executed + failed},
    })

def run_fanout(count: int) -> str !{model.invoke}:
    mut calls = 0
    mut report = []
    with meter as usage:
        report = write_report(TOPIC, count)
        calls = usage.total_calls
    return canonical("fanout_" + str(count), plan_sections(TOPIC, count), report, None, None, calls, count - calls, 0)

def run_retry() -> str !{model.invoke, agent.spawn}:
    mut calls = 0
    mut outcome = {}
    with meter as usage:
        outcome = write_report_retry(TOPIC)
        calls = usage.total_calls
    failed = outcome["failed"]
    return canonical("retry_rollback", plan_sections(TOPIC, 3), outcome["report"], None, None, calls - failed, 0, failed)

def approval_value(approved: bool, note: str) -> any !{}:
    if approved:
        return {"approved": approved, "note": note}
    return "pending"

def interrupt_value(approved: bool, summary: str) -> any !{}:
    if approved:
        return None
    return {"summary": summary}

def run_approval(approved: bool) -> str !{model.invoke}:
    mut calls = 0
    mut outcome = {}
    with meter as usage:
        if approved:
            outcome = approved_report(TOPIC, true, "ship it")
        else:
            outcome = approved_report(TOPIC, false, "")
        calls = usage.total_calls
    mut note = ""
    if approved:
        note = outcome["note"]
    interrupt = interrupt_value(approved, outcome["summary"])
    return canonical("approval", plan_sections(TOPIC, 3), outcome["report"], approval_value(approved, note), interrupt, calls, 3 - calls, 0)

test "planner preserves canonical section order":
    check plan_sections("Sema", 3) == ["Context: Sema", "Methods: Sema", "Risks: Sema"]

test "planner scales to dynamic worker counts":
    check len(plan_sections("Sema", 64)) == 64
    check plan_sections("Sema", 2) == ["Part 0: Sema", "Part 1: Sema"]

test "scripted executor drafts deterministically and fails the flaky first attempt":
    check scripted_executor({"agent": "section_writer", "inputs": {"section": "Context: X"}}) == "drafted:Context: X"
    check scripted_executor({"agent": "flaky_writer", "inputs": {"section": "Methods: X", "attempt": 0}}) == ""
    check scripted_executor({"agent": "flaky_writer", "inputs": {"section": "Methods: X", "attempt": 1}}) == "drafted:Methods: X"

def run_single(name: str) -> str !{model.invoke, agent.spawn}:
    if name == "fanout01":
        return run_fanout(1)
    if name == "fanout03":
        return run_fanout(3)
    if name == "fanout16":
        return run_fanout(16)
    if name == "fanout64":
        return run_fanout(64)
    if name == "retry000":
        return run_retry()
    if name == "approve0":
        return run_approval(false)
    return run_approval(true)

def main() -> str !{model.invoke, agent.spawn}:
    require SCENARIO in ["matrix00", "fanout01", "fanout03", "fanout16", "fanout64", "retry000", "approve0", "approve1"]
    mut lines = []
    if SCENARIO == "matrix00":
        lines = [run_fanout(1), run_fanout(3), run_fanout(16), run_fanout(64), run_retry(), run_approval(false)]
    else:
        lines = [run_single(SCENARIO)]
    result = "\n".join(lines)
    print(result)
    return result
```

## Reflected API

# `main`

LangGraph-parity orchestrator-worker flow over durable native Sema circuits.

The pinned reference (`reference/oracle.py`, langgraph==1.2.9 +
langchain-core==1.4.9) EXECUTES LangGraph: reducer-backed state, dynamic
`Send` worker dispatch, checkpointer persistence, node caching, one retried
worker whose failed write rolls back, a typed approval interrupt/resume, and
replay/fork time travel. This fixture expresses the same scenario matrix with
native agents and circuits; `sema-runtime`'s `langgraph_parity` test compares
canonical final state, canonical worker event sequences, and counters.

`SCENARIO` selects one lane per process (all spellings are 8 bytes so the
parity test can swap scenarios and resume runs without moving source spans):

- `matrix00` (default): fan-out at 1/3/16/64 workers, retry-with-rollback,
  and the approval-request phase — one canonical JSON line each.
- `fanout01|fanout03|fanout16|fanout64`, `retry000`: single lanes. A resumed
  `fanout03` run is the replay lane (all worker leaves reused, zero model
  calls); resuming it after the planner's `Methods:`-&gt;`Results:` edit is the
  fork lane (exactly one leaf re-executes).
- `approve0`/`approve1`: approval request, then resume-with-decision on the
  same run id (all leaves reused). Sema has no durable typed interrupt value
  yet, so the decision arrives as typed circuit input on resume; the runtime
  gap is classified in the example README.

# `def plan_sections`

```sema
def plan_sections(topic: str, count: int) -> list[str] !{}
```

**Parameters**

| name | type |
|---|---|
| `topic` | `str` |
| `count` | `int` |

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

# `agent flaky_writer`

```sema
agent flaky_writer(section: str, attempt: int) -> str
```

**Parameters**

| name | type |
|---|---|
| `section` | `str` |
| `attempt` | `int` |

**Returns** `str`

# `circuit write_report`

```sema
circuit write_report(topic: str, count: int) -> list[str] !{model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `topic` | `str` |
| `count` | `int` |

**Returns** `list[str]`

**Effects** `!{model.invoke}`

# `circuit write_report_retry`

```sema
circuit write_report_retry(topic: str) -> dict[str, any] !{model.invoke, agent.spawn}
```

**Parameters**

| name | type |
|---|---|
| `topic` | `str` |

**Returns** `dict[str, any]`

**Effects** `!{model.invoke, agent.spawn}`

# `circuit approved_report`

```sema
circuit approved_report(topic: str, approved: bool, note: str) -> dict[str, any] !{model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `topic` | `str` |
| `approved` | `bool` |
| `note` | `str` |

**Returns** `dict[str, any]`

**Effects** `!{model.invoke}`

# `def canonical`

```sema
def canonical(scenario: str, plan: list[str], sections: list[str], approval: any, interrupt: any, executed: int, reused: int, failed: int) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `scenario` | `str` |
| `plan` | `list[str]` |
| `sections` | `list[str]` |
| `approval` | `any` |
| `interrupt` | `any` |
| `executed` | `int` |
| `reused` | `int` |
| `failed` | `int` |

**Returns** `str`

**Effects** `!{}`

# `def run_fanout`

```sema
def run_fanout(count: int) -> str !{model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `count` | `int` |

**Returns** `str`

**Effects** `!{model.invoke}`

# `def run_retry`

```sema
def run_retry() -> str !{model.invoke, agent.spawn}
```

**Returns** `str`

**Effects** `!{model.invoke, agent.spawn}`

# `def approval_value`

```sema
def approval_value(approved: bool, note: str) -> any !{}
```

**Parameters**

| name | type |
|---|---|
| `approved` | `bool` |
| `note` | `str` |

**Returns** `any`

**Effects** `!{}`

# `def interrupt_value`

```sema
def interrupt_value(approved: bool, summary: str) -> any !{}
```

**Parameters**

| name | type |
|---|---|
| `approved` | `bool` |
| `summary` | `str` |

**Returns** `any`

**Effects** `!{}`

# `def run_approval`

```sema
def run_approval(approved: bool) -> str !{model.invoke}
```

**Parameters**

| name | type |
|---|---|
| `approved` | `bool` |

**Returns** `str`

**Effects** `!{model.invoke}`

# `def run_single`

```sema
def run_single(name: str) -> str !{model.invoke, agent.spawn}
```

**Parameters**

| name | type |
|---|---|
| `name` | `str` |

**Returns** `str`

**Effects** `!{model.invoke, agent.spawn}`

# `def main`

```sema
def main() -> str !{model.invoke, agent.spawn}
```

**Returns** `str`

**Effects** `!{model.invoke, agent.spawn}`



# native builtins

Ambient constructors and tensor/embedding builtins — no import required.

# rational

## `QQ(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `QQ(1, 3)`

## `Rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `Rational(2, 4)`

## `rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `rational(0.5)`

# tensor

## `tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `tensor([1.0, 2.0])`

## `matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `matmul(eye(2), ones([2, 2]))`

## `dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `dot(tensor([1.0, 2.0]), tensor([3.0, 4.0]))`

## `zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `zeros([2, 3])`

## `ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `ones(3)`

## `eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `eye(2)`

## `arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `arange(4)`

## `shape(value) -> list[int]`

Dimensions of a tensor as a list of ints.

- domain: a Tensor/Embedding/list (scalars report [])
- shape: introspection
- returns: `list[int]`
- example: `shape(zeros([2, 3]))`

# embedding

## `embed(text) -> Tensor`

Embed text as a rank-1 tensor via the configured embedding seam.

- domain: any string (deterministic hash embedder unless a model is configured)
- shape: constructor
- returns: `Tensor`
- effects: `model.embed`
- example: `embed("sema native registry")`

# reduction

## `mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `mean([1.0, 2.0, 4.0])`

## `sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `sum([1, 2, 3], start=4)`



# equation operators

Differential operators available inside `equation:` blocks (LANGUAGE §5.28) — not `math.` members.

# equation

## `jacobian(target) -> Matrix`

Jacobian matrix ∂f_i/∂x_j via forward-mode dual numbers.

- domain: vector-valued expression over free scalar variables (bounded seed/work)
- shape: differential
- returns: `Matrix`
- example: `jacobian([x^2, x * y])`

## `hessian(target) -> Matrix`

Hessian matrix via central differences of the exact dual gradient.

- domain: scalar expression with &gt;= 1 free variable (bounded cubic work)
- shape: differential
- returns: `Matrix`
- example: `hessian(x^2 + y^2)`



# math (native)

Scientific stdlib namespace — bring it in with `import math` (LANGUAGE §5.32).

# unary

## `math.cos(x) -> float | Tensor`

Cosine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cos(0.5)`

## `math.sin(x) -> float | Tensor`

Sine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sin(0.5)`

## `math.tan(x) -> float | Tensor`

Tangent of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tan(0.5)`

## `math.acos(x) -> float | Tensor`

Arc cosine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acos(0.5)`

## `math.asin(x) -> float | Tensor`

Arc sine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asin(0.5)`

## `math.atan(x) -> float | Tensor`

Arc tangent, in radians.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atan(0.5)`

## `math.cosh(x) -> float | Tensor`

Hyperbolic cosine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cosh(0.5)`

## `math.sinh(x) -> float | Tensor`

Hyperbolic sine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sinh(0.5)`

## `math.tanh(x) -> float | Tensor`

Hyperbolic tangent.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tanh(0.5)`

## `math.acosh(x) -> float | Tensor`

Inverse hyperbolic cosine.

- domain: x &gt;= 1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acosh(1.5)`

## `math.asinh(x) -> float | Tensor`

Inverse hyperbolic sine.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asinh(0.5)`

## `math.atanh(x) -> float | Tensor`

Inverse hyperbolic tangent.

- domain: x in (-1, 1)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atanh(0.5)`

## `math.exp(x) -> float | Tensor`

e raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp(1.0)`

## `math.exp2(x) -> float | Tensor`

2 raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp2(3.0)`

## `math.expm1(x) -> float | Tensor`

exp(x) - 1, accurate near zero.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.expm1(0.5)`

## `math.ln(x) -> float | Tensor`

Natural logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.ln(2.0)`

## `math.log2(x) -> float | Tensor`

Base-2 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log2(8.0)`

## `math.log10(x) -> float | Tensor`

Base-10 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log10(100.0)`

## `math.log1p(x) -> float | Tensor`

ln(1 + x), accurate near zero.

- domain: x &gt; -1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log1p(0.5)`

## `math.sqrt(x) -> float | Tensor`

Square root.

- domain: x &gt;= 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sqrt(2.0)`

## `math.cbrt(x) -> float | Tensor`

Cube root (defined for negative x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cbrt(-8.0)`

## `math.abs(x) -> float | Tensor`

Absolute value (float kernel).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.abs(-2.5)`

## `math.fabs(x) -> float | Tensor`

Absolute value (float kernel; alias of abs).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fabs(-2.5)`

## `math.fract(x) -> float | Tensor`

Fractional part (x - trunc(x)).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fract(2.75)`

## `math.degrees(x) -> float | Tensor`

Radians to degrees.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.degrees(1.0)`

## `math.rad2deg(x) -> float | Tensor`

Radians to degrees (alias of degrees).

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.rad2deg(1.0)`

## `math.radians(x) -> float | Tensor`

Degrees to radians.

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.radians(180.0)`

## `math.deg2rad(x) -> float | Tensor`

Degrees to radians (alias of radians).

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.deg2rad(180.0)`

## `math.recip(x) -> float | Tensor`

Reciprocal 1/x.

- domain: x != 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.recip(4.0)`

## `math.sign(x) -> float | Tensor`

Sign of x as -1.0, 0.0 (signed zero), or 1.0.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sign(-3.5)`

## `math.sgn(x) -> float | Tensor`

Sign of x (alias of sign).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sgn(-3.5)`

## `math.erf(x) -> float | Tensor`

Gauss error function.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erf(0.5)`

## `math.erfc(x) -> float | Tensor`

Complementary error function 1 - erf(x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erfc(0.5)`

## `math.gamma(x) -> float | Tensor`

Gamma function Γ(x).

- domain: finite real x, not a nonpositive integer; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.gamma(4.5)`

## `math.lgamma(x) -> float | Tensor`

Natural log of |Γ(x)|.

- domain: finite real x, not a nonpositive integer
- shape: elementwise
- returns: `float | Tensor`
- example: `math.lgamma(4.5)`

## `math.log(x, base?) -> float | Tensor`

Natural logarithm, or the base-`base` logarithm with two arguments.

- domain: x &gt; 0; base &gt; 0 and base != 1 when given
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log(81.0, 3.0)`

# binary

## `math.atan2(y, x) -> float | Tensor`

Arc tangent of y/x using both signs to pick the quadrant.

- domain: finite reals (signed zeros respected)
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.atan2(0.75, -0.25)`

## `math.hypot(x, y) -> float | Tensor`

Euclidean norm sqrt(x² + y²) without intermediate overflow.

- domain: finite reals; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.hypot(3.0, 4.0)`

## `math.copysign(magnitude, sign) -> float | Tensor`

Magnitude of the first argument with the sign of the second.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.copysign(3.0, -0.0)`

## `math.pow(base, exponent) -> float | Tensor`

base raised to exponent (float power).

- domain: finite reals; negative base needs an integral exponent; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.pow(2.0, 10.5)`

## `math.fmod(x, y) -> float | Tensor`

C-style remainder with the sign of x.

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.fmod(-7.5, 2.0)`

## `math.remainder(x, y) -> float | Tensor`

IEEE 754 remainder (nearest-multiple, ties to even).

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.remainder(7.0, 2.0)`

## `math.nextafter(x, toward) -> float | Tensor`

Next representable f64 after x toward the second argument.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.nextafter(1.0, 2.0)`

# integer

## `math.factorial(n) -> int`

n! with checked i64 overflow.

- domain: int 0 &lt;= n &lt;= 20 (i64 result)
- shape: scalar
- returns: `int`
- example: `math.factorial(12)`

## `math.comb(n, k) -> int`

Binomial coefficient C(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.comb(10, 3)`

## `math.perm(n, k?) -> int`

Partial permutations P(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (k defaults to n; 0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.perm(10, 3)`

## `math.gcd(values...) -> int`

Greatest common divisor of the arguments.

- domain: any i64 ints (absolute values; 0 with no arguments)
- shape: scalar
- returns: `int`
- example: `math.gcd(12, 18, 30)`

## `math.lcm(values...) -> int`

Least common multiple of the arguments with checked i64 overflow.

- domain: any i64 ints (0 if any argument is 0); checked overflow
- shape: scalar
- returns: `int`
- example: `math.lcm(4, 6)`

## `math.isqrt(n) -> int`

Integer square root: floor of the exact square root.

- domain: int n &gt;= 0
- shape: scalar
- returns: `int`
- example: `math.isqrt(17)`

# rounding

## `math.floor(x) -> int | Tensor`

Largest integer &lt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.floor(2.75)`

## `math.ceil(x) -> int | Tensor`

Smallest integer &gt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.ceil(2.25)`

## `math.trunc(x) -> int | Tensor`

Integer part of x (toward zero).

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.trunc(-2.75)`

## `math.round(x) -> int | Tensor`

Nearest integer, ties to even.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.round(2.5)`

# tensor

## `math.tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `math.tensor([1.0, 2.0])`

## `math.matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `math.matmul(math.eye(2), math.ones([2, 2]))`

## `math.dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `math.dot(math.tensor([1.0, 2.0]), math.tensor([3.0, 4.0]))`

## `math.zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.zeros([2, 3])`

## `math.ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.ones(3)`

## `math.eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.eye(2)`

## `math.arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.arange(4)`

# reduction

## `math.mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `math.mean([1.0, 2.0, 4.0])`

## `math.sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `math.sum([1, 2, 3], start=4)`

# constant

## `math.pi: float`

The circle constant π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.pi`

## `math.e: float`

Euler's number e.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.e`

## `math.tau: float`

The circle constant τ = 2π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.tau`

## `math.inf: float`

Positive infinity (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.inf`

## `math.nan: float`

Quiet NaN (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.nan`


