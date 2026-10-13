---
title: Control Flow
description: Sema's control constructs — if/elif/else, for, while, scoped with, and the declarative loop … until for bounded agent loops.
---

Sema's imperative control flow is Python-shaped: `if`/`elif`/`else`, `for … in`,
`while`, `break`, `continue`, `return`, `pass`. Two constructs are Sema-specific
and matter a lot: **`with`** for scoped resources (there are no destructors), and
**`loop … until`** — a declarative bounded do-until loop built for agents.

`match`/`case` also lives here in spirit, but it is large enough to have its own
page — see [Pattern Matching](/language/pattern-matching/).

:::note[No `assert`, no `try`/`raise`]
`assert` is a reserved, rejected token with a fix-it to `ensure`/`check`. There is
no `try`/`raise`/`finally` — failures are typed values handled with `expect`/
`except` and `?` (see [Error Handling](/language/error-handling/)). And blocks
introduce no new scope (Python rules), except the `with … as x:` binding — see
below.
:::

## `if` / `elif` / `else`

**Named real-context fragment — `language-control-flow-1`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
def tier(score: f32) -> str !{}:
    if score >= 0.9:
        return "hot"
    elif score >= 0.5:
        return "warm"
    else:
        return "cold"
```

A binding made inside an `if` arm is visible after the block — blocks do not open a
new scope. For the concise expression form (only the taken branch is evaluated),
use the conditional expression `x if cond else y`, which chains:

**Named real-context fragment — `language-control-flow-2`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
label = "hot" if score > 0.9 else ("warm" if score > 0.5 else "cold")
```

## `for … in`

`for` iterates any `Iterable` — lists, dicts, sets, ranges, and `Stream[T]`:

**Complete executable program — `language-control-flow-3`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
stream def readings() -> Stream[int] !{}:
    yield 0
    yield 3
    yield 7

def main() -> int !{observe.record}:
    mut best = 0
    for capacity in [0, 3, 7]:
        if capacity <= 0:
            continue
        if capacity > best:
            best = capacity
    mut total = 0
    for capacity in readings():
        total += capacity
    ensure best == 7
    ensure total == 10
    print(f"best={best} total={total}")
    return total
```

Comprehensions are the expression form of the same protocol:

**Named real-context fragment — `language-control-flow-4`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
struct User:
    id: int

def positive(x: int) -> bool !{}:
    return x > 0

xs = [-1, 0, 2, 3]
users = [User(id=1), User(id=2)]
kept = [x for x in xs if positive(x)]
by_id = {u.id: u for u in users}
```

## `while`

**Complete executable program — `language-control-flow-5`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
def main() -> int !{}:
    rows = [2, 3, 8]
    mut i = 0
    mut total = 0
    while i < len(rows) and total < 5:
        total += rows[i]
        i += 1
    ensure i == 2
    ensure total == 5
    return total
```

`while` runs under a runaway guard. For agent-style "keep going until a condition
holds" loops, prefer `loop … until` (below) — it is the idiomatic replacement for
the hand-rolled `while i < max: … if stop: break` shape.

## `loop … until` — bounded do-until

Alongside `while`/`for`, `loop … until` is the declarative surface for a **bounded
agentic loop**. The body runs, *then* the condition is checked — it is a do-until,
so it runs **at least once**:

**Complete executable program — `language-control-flow-6`.** Complete finite evidence-accumulation loop; confidence is the observed fraction of this fixed evidence list, not a model-calibrated probability. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
struct ResearchState:
    facts: list[str]

def main() -> int !{observe.record}:
    evidence = ["A measured 3", "B measured 5", "C measured 8"]
    mut state = ResearchState(facts=[])
    mut confidence = 0.0
    mut index = 0
    loop until confidence >= 0.9 max_iters len(evidence):
        state.facts += [evidence[index]]
        index += 1
        confidence = f64(len(state.facts)) / f64(len(evidence))
    ensure state.facts == evidence
    ensure index == 3
    print(f"facts={len(state.facts)} iterations={index}")
    return index
```

- `max_iters <n>` bounds the iteration count. Omit it and the loop runs until the
  condition holds, under the same runaway guard as `while`.
- `break` and `continue` work inside.
- It replaces the hand-rolled counter-and-break pattern with something that states
  its intent and its bound.

A complete finite example using the same `Belief` API as the
[`research-agent` example](/reference/examples-api/research-agent/): iterate
until the Beta-Bernoulli posterior mean crosses a threshold, bounded by the
evidence available. This numerical threshold alone is not a calibration claim:

**Complete executable program — `language-control-flow-7`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
from std.belief import Belief

def main() -> int !{}:
    decisions = [1.0, 1.0, 1.0, 0.0]
    mut belief = Belief(alpha=1.0, beta=1.0, history=[0.5])
    mut iters = 0
    loop until belief.confidence() >= 0.7 max_iters len(decisions):
        belief.update(decisions[iters])
        iters += 1
    ensure iters == 2
    ensure belief.confidence() == 0.75
    return iters
```

:::tip[The value-returning form]
`loop … until` is a statement. When you want a loop that *returns a value*, use
the functional form `std.agent_loop.loop_until`. See
[/stdlib/agent_loop/](/stdlib/agent_loop/) and the [agent-loops
guide](/guides/agent-loops/).
:::

## `with` — scoped resources

`with <expr> as x:` is Sema's **single** scoped-binding construct. It acquires a
resource (an effect), binds it for the block, and **deterministically releases** it
at scope exit — on success, failure, *and* cancellation, in reverse acquisition
order. There are **no user destructors or finalizers**, because nondeterministic
finalization would break replay.

**Non-runnable sketch.** Resource-lifetime shape only; cfg, the database connection/provider and query belong to an application, not this standalone page.

```text
with db.connect(cfg.ledger_dsn) as conn:      # acquire is an effect; release is deterministic
    rows = conn.query(query)
# `conn` is released here and cannot be referenced afterwards
```

The same construct expresses three things — policy scoping, model rebinding, and
resource lifetimes are all one mechanism:

**Non-runnable sketch.** Three independent scope shapes, not one program; each needs its application policy/model/callable declarations. Meter values must be copied inside the scope before using them outside.

```text
with policy(NoExecFromGen):                    # scope a governance policy
    run_pipeline(inputs)

with models.writer = local_small:              # scoped model rebinding
    draft = summarize(article)

with meter as u:                               # ambient usage metering
    answer = write_report(facts)
```

Key rules:

- The `as`-binding is **affine and block-scoped** — the handle is released at scope
  exit and **cannot escape** the block. Referencing it afterwards is a compile
  error (capture checking).
- Release is journaled; a release failure is a typed `ReleaseError` routed to the
  owning scope, never masking the body's result.
- Double-release is impossible by construction.

Because `with` is what replaces `finally`, cleanup never lives in a handler — it is
owned by the scope. See the [error-flow ergonomics
table](/language/error-handling/#no-cascade-tax--the-mainstream-vocabulary-flat).

## `match` — a first look

`match`/`case` is the structural branching construct — it destructures structs,
enums, tuples, and regex captures, with exhaustiveness checking and guards:

**Non-runnable sketch.** Option-handling shape only; application assignment, commit and defer operations are intentionally not defined here.

```text
match choose_assignment(incident, resources):
    case Some(assignment): commit(assignment)
    case None:             defer(incident)
```

This is how you consume `Option`/`Result` and pattern-match enum payloads. The full
treatment — refutable vs irrefutable patterns, guards, or-patterns, exhaustiveness,
and interpolated literals — is on the [Pattern
Matching](/language/pattern-matching/) page.

## What's next

- **Destructuring in depth** → [Pattern Matching](/language/pattern-matching/)
- **Typed failures and `?`** → [Error Handling](/language/error-handling/)
- **Building real agent loops** → [Agent Loops guide](/guides/agent-loops/)
