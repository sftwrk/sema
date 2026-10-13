---
title: Budgets & Metering
description: Ambient usage metering and hard spend caps in Sema — with meter as u, with budget(model_calls=, tokens=), the one budget vocabulary shared by agents, circuits, and simulate, and the scheduler that batches and distributes model calls.
---

Model spend in Sema is **ambient, not threaded.** You do not return a `(result,
usage)` tuple from every function and thread it up the call stack; you wrap a scope
in `with meter as u:` and every model call inside it accumulates into `u`. When you
need a hard limit, `with budget(...)` is the same thing with a cap that *raises*
rather than overspends. And when you issue many calls at once, the scheduler batches
and distributes them without you wiring threads or queues.

## Why usage is ambient

Conventional LLM code threads usage everywhere: each call returns its token counts,
each wrapper adds them up, and the accounting logic tangles with the business logic —
a heavyweight usage tracker is grown for exactly this. Sema removes the plumbing. A
model call returns *the value only*; the surrounding meter observes usage as a side
effect of the effect-handler stack ([effects](/governance/effects/) are handlers, and
metering is one of them). Meters nest, and each call attributes to *all* enclosing
frames.

## Metering: `with meter as u:`

`with meter as u:` accumulates every model call's usage within the block into `u`,
which is read inside the block (the name is scoped to it):

**Complete executable project — [`governance-budget-1`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture. Explicit `[engine] deterministic = true` is test mode, not real model inference.

```sema
def main() -> None !{model.invoke, observe.record}:
    facts = "Solar capacity grew while costs fell."
    with meter as u:
        answer = generate(facts, 64)
        ensure len(answer) > 0
        ensure u.total_calls == 1
        print(u.total_calls)
```

The meter exposes:

- `u.total_calls` — number of model calls
- `u.prompt_tokens`, `u.completion_tokens`, `u.total_tokens`
- `u.cost` — priced from `[pricing] per_token` in `sema.toml`

The verified `research-agent` example reads exactly these fields at the end of a
synthesis step, with no tuple threading anywhere in the call chain:

**Complete executable project — [`governance-budget-2`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture. Explicit `[engine] deterministic = true` is test mode, not real model inference.

```sema
def main() -> None !{model.invoke, observe.record}:
    mut calls = 0
    mut cost = 0.0
    with meter as u:
        _synthesis = generate("Summarize renewable energy findings", 64)
        calls = u.total_calls
        cost = u.cost
    ensure calls == 1
    ensure cost >= 0.0
    print(calls)
```

:::note[Meter vs the `std.usage` struct]
The ambient `with meter as u:` scope is the *automatic* accounting path and is what
you should reach for. The [`std.usage`](/stdlib/usage/) module exposes a `Usage`
struct and an `estimate_cost(usage, pricing)` helper for the cases where you want to
carry, merge (`Usage.add`), or price usage *explicitly* — for example aggregating
across runs. They share the same accounting model; the meter is the ergonomic default.
:::

## Budgets: `with budget(...)` — a hard cap

A budget is a meter with a ceiling. A model call that would push spend *past* the cap
raises `BudgetExceeded{dimension, limit, spent}` **before** the call is made (pre-flight),
blamed on the call site, rather than silently overspending:

**Complete executable project — [`governance-budget-3`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture. Explicit `[engine] deterministic = true` is test mode, not real model inference.

```sema
def main() -> None !{model.invoke, observe.record}:
    with budget(model_calls=1, tokens=1024) as b:
        summary = generate("Summarize renewable energy findings", 64)
        ensure len(summary) > 0
        ensure b.total_calls == 1
        print(b.total_calls)
```

Because `BudgetExceeded` is an ordinary [typed failure](/language/error-handling/),
you catch and degrade rather than crash:

**Complete executable project — [`governance-budget-4`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture. Explicit `[engine] deterministic = true` is test mode, not real model inference.

```sema
def summarize(query: str) -> str !{model.invoke}:
    with budget(model_calls=0):
        expect summary = generate(query, 64):
            return summary
        except BudgetExceeded:
            return "No summary: model-call budget exhausted."

def main() -> None !{model.invoke, observe.record}:
    summary = summarize("Renewable capacity grew.")
    ensure summary == "No summary: model-call budget exhausted."
    print(summary)
```

`b` exposes the same fields as a meter (`b.total_tokens`, `b.cost`, `b.total_calls`),
so you can report *and* cap in one scope. Budgets and meters nest freely; an inner
budget bounds a sub-computation while an outer meter still sees the whole thing. A
nested cap is effectively `min(child, parent remaining)` — an inner scope can never
spend more than what its enclosing budget has left.

## One budget vocabulary

`with budget(...)`, the `budget` clause on `agent` / `circuit` / `simulate def`, and the
`std.agents` `Budget` record all use the same keys (normative table:
[LANGUAGE §5.54 Budgets](/reference/language-spec/05-construct-catalog/#554-native-agents-and-durable-circuits)):

| key | counts | value |
|---|---|---|
| `model_calls` | model invocations | non-negative int constant expression |
| `tokens` | prompt + completion tokens | non-negative int constant expression |
| `agent_calls` | agent invocations that execute (memo hits are free) | non-negative int constant expression |
| `spawn_depth` | spawn nesting; the declaring construct is depth 0 | non-negative int constant expression |
| `time` | wall clock | a duration literal such as `90s` or `250ms` — not a string |

**Non-runnable sketch.** Signature sketch, not runnable: the ellipsis omits the circuit body. The complete researcher/writer project in the native-agent guide demonstrates the same budget keys.

```text
circuit synthesize(questions: list[str]) -> str !{model.invoke}:
    budget agent_calls=8, model_calls=16, tokens=8000
    ...
```

- **Absent key = uncapped.** There are no hidden defaults; write the caps you mean.
- The `budget` clause is a top-level line of an `agent`, `circuit`, or `simulate
  def` (or `def … by model`) only; in a plain `def`, nested in a block, or inside a
  `policy` it is a `sema check` error. Heal caps are spelled `heal attempts=N`, not
  `heal budget=`.
- `simulate def` budgets take only `model_calls`, `tokens`, and `time`.
- One `budget` line per construct; duplicate or unknown keys are errors. Values are
  literals, module-level immutable constants, or `+ - * // % **` over them.
- At `assure silver` and above, an agent must declare `model_calls`; an agent or
  circuit that (transitively) invokes agents must declare `agent_calls`; one that
  spawns must declare `spawn_depth`; a circuit whose row has `model.invoke` must
  declare `model_calls`. A key is never required for a dimension the construct cannot
  consume — and caps it cannot consume are dead weight, so leave them out.
- These five keys are the only spellings; `sema check` rejects any other key (such as
  a legacy agent-count or call-count name, or a quoted duration) with a fix-it.

:::tip
Budgets are not policy rules: a `policy` has no `budget` vocabulary. Use the
callable `budget` clause to bound one generative site or agent/circuit, and the
`with budget(...)` scope for "stop this run before it costs too much".
:::

## Automatic scheduling, batching, and distribution

The other half of budget-consciousness is *efficiency*: making model calls fast
without the programmer wiring threads, queues, or load balancers. By default a model
has **one warm instance** and requests run on it. When a program issues *many*
requests at once — `generate_batch(prompts)`, or the SDK `chat_batch` — the scheduler
**distributes** them across the configured resources: the local instance plus any
remote API endpoints.

Configuration is optional and lives in `sema.toml`; the default is a single local
instance:

**Foreign/configuration example — not standalone Sema.** TOML configuration fragment, not executable Sema; merge into the named project configuration.

```toml
# sema.toml — all optional
[scheduler]
endpoints = "https://api.example/v1/chat/completions,https://b/v1/..."
max_batch = 16    # requests coalesced per flush (the batching-window knob)
```

- **Round-robin partition** across resources is deterministic and order-recoverable —
  results merge back in submission order.
- **`max_batch`** caps how many requests coalesce into one flush.
- **Remote resources are I/O-bound**, so their shares are dispatched concurrently
  across OS threads (payloads are plain strings — safe to send); the local share runs
  on the main thread.
- A **failed or unreachable endpoint degrades to a labelled result** rather than
  crashing the batch.

:::caution[Honest scope of parallelism]
Because the tree-walking interpreter is single-threaded and a local candle model is
not shareable across threads, *local* requests in a batch are processed sequentially
on the one warm instance — the win there is no reload plus one code path. The genuine
parallelism is across **remote** resources, and that is where distribution scales. A
future concurrent runtime can widen local parallelism behind the same
`generate_batch` API without any program change.
:::

The scheduler is *substrate*: it is deliberately not exposed as threads, queues, or
futures. An ordinary program calls `generate_batch` and gets automatic distribution;
experts tune `endpoints` / `max_batch` or supply a custom resource. This pairs
naturally with [`simulate`](/neurosymbolic/simulate/) and its `budget tokens=…,
time=…` descriptor clause, which bounds a single generative site, whereas
`with budget(...)` bounds a whole scope.

## Failure modes

- **A budget scope would overspend** → `BudgetExceeded{dimension, limit, spent}` raised
  before the model call, agent call, or spawn that would cross the cap; no silent overrun.
- **A remote endpoint is unreachable** → a labelled degraded result in the batch, not
  a crashed batch.
- **Pricing not configured** → cost fields report from the available data; configure
  `[pricing] per_token` in `sema.toml` for accurate `u.cost`.

## How it's checked

- Model calls run through the effect-handler stack, so metering and budgeting are
  handlers — the same mechanism that powers record/replay and mocking.
- Every model call is journaled with its usage, so `sema run` (and replay) reproduce
  spend exactly.

## See also

- [std.usage](/stdlib/usage/) — the explicit `Usage` struct and `estimate_cost`.
- [Simulate](/neurosymbolic/simulate/) — per-site `budget tokens=…, time=…` on a
  generative function.
- [Effects & Capabilities](/governance/effects/) — `model.invoke` / `model.embed` and
  the handler stack.
