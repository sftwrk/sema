---
title: Collectors & Taps
description: Non-interfering instrumentation in Sema — collector blocks, the |> tap pipe that records a value without changing it, bounded retention, and a local JSON export.
---

A `collector` is a typed telemetry channel, and `|>` is the **tap pipe** that feeds
it. The defining property is *non-interference*: a tap records a value and evaluates
to that exact same value, so you can instrument any expression in a hot path without
changing control flow, dataflow, or the value's identity. Metrics never become the
bug.

Collectors are the **value/metric** telemetry channel. They are strictly observational
— unlike [events](/governance/events/), a collector can *never* drive control flow.

## Why instrumentation is a language construct

Bolted-on instrumentation is a classic source of bugs and drift: hand-written logging
calls around every scalar wrap real code in ceremony; plotting libraries that
monkey-patch values are not replayable or type-visible; unbounded in-memory metric
lists turn a long run into an OOM. Sema makes the telemetry channel typed, bounded,
and non-interfering by construction — you declare *what* you collect and *how much* is
retained, and the compiler enforces it.

## Syntax

A `collector` block declares typed aggregation channels; a `def` taps values into
them with `|>`:

**Complete executable project — [`governance-collectors-1`](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).** Source below is `src/main.sema`; configuration, supporting input files and expected assertions are in the fixture.

```sema
collector TrainMetrics:
    loss: float mode series retention ring(1000)
    prediction: str mode set retention limit(3)
    status: str mode last
    export local

def step(x: float) -> float !{observe.record}:
    y = x * 2.0 |> TrainMetrics.loss(split="train")
    "ok" |> TrainMetrics.status()
    return y

def main() -> None !{observe.record}:
    ensure step(1.0) == 2.0
    print("collector step: 2")
```

## The tap pipe `|>`

`left |> Collector.field(args...)` records `left` into the typed collector sink and
**evaluates to `left`** — same type, same value identity. The collector call may
attach labels, tags, run ids, source spans, or grouping keys, but it **must not
transform the value**. Because taps are expression-level, they need no special
assignment form; the verified `finops-ledger` reconciler taps a score inline:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/finops-ledger/src/reconcile.sema`](https://github.com/Xpitfire/sema/blob/main/examples/finops-ledger/src/reconcile.sema#L33-L36); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
        score = candidate_score(bank, entry) |> ReconciliationMetrics.candidate_score(
            bank_line_id=bank.id,
            ledger_entry_id=entry.id,
        )
```

is equivalent, for dataflow, to assigning `candidate_score(...)` directly. The same
example taps whole decisions and candidates on their way through:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/finops-ledger/src/reconcile.sema`](https://github.com/Xpitfire/sema/blob/main/examples/finops-ledger/src/reconcile.sema#L61-L61); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
        return decision |> ReconciliationMetrics.decision(bank_line_id=bank.id)
```

:::caution
`|>` is **reserved syntax, not an overloadable operator.** This is deliberate: a
redefinable pipe could be turned into control flow, defeating the non-interference
guarantee. The left expression's type must be assignable to the collector channel
type, the whole expression carries the left expression's type and trust label, and
its [effect row](/governance/effects/) adds `observe.record`.
:::

## Modes and retention

Each channel has a value type, an optional **mode**, and an optional **retention**
bound. The mode vocabulary is closed:

| Mode | Behavior |
| --- | --- |
| `series` | append every value (the default when the mode is omitted) |
| `set` | de-duplicate |
| `bag` | collect objects |
| `last` | keep only the newest value |

Retention is `ring(N)` (evict the oldest past `N`) or `limit(N)` (refuse taps past
`N` and count them as `dropped`), with `N` a positive integer literal. A channel with
no retention is unbounded. Any other mode or retention (`stack`, `histogram`,
`counts`, `sample(...)`), or a mode/retention on a non-collector field, is a
`sema check` error.

## Non-interference and the hot path

Tap recording is a bounded, hot-path operation: append to the channel and return the
original value. **The runtime never plots, exports over the network, embeds, or calls
a model in the tap hot path.** A tap refused by `limit(N)` still returns its value
unchanged; it is only counted in `dropped`.

## Export

At run end the runtime writes each collector to `.sema/collectors/<Name>.json`, with
per-field `mode`, `count`, `dropped`, and `values`, plus `"export": "local"`. The only
export clause is `export local` (stating that default); network sinks, `path=`, and
any other destination are rejected by `sema check`. Running the example above with
`step(1.0)` writes:

**Foreign/configuration example — not standalone Sema.** Illustrative output data, not executable Sema or a fresh verification record.

```json
{"collector":"TrainMetrics","export":"local","fields":{
  "loss":{"count":1,"dropped":0,"mode":"series","values":[2.0]},
  "prediction":{"count":0,"dropped":0,"mode":"set","values":[]},
  "status":{"count":1,"dropped":0,"mode":"last","values":["ok"]}}}
```

## Collectors vs monitors vs events

| Construct | Role | Drives control flow? |
| --- | --- | --- |
| `collector` | record values/metrics | never |
| [`monitor`](/governance/monitor/) | detect distribution drift | via `on drifted:` |
| [`event`](/governance/events/) | typed domain signals | yes, deliveries do work |

Collectors are the *value/metric* channel; the *narrative* channel — structured log
records, console output — shares this section's exporter machinery and
non-interference rules but is a separate construct.

## Failure modes

- **Unknown mode/retention, non-literal `N`, or an export other than `export local`**
  → `sema check` error; the program does not load.
- **`limit(N)` exceeded** → the tap is refused and counted in `dropped`; the value
  flows on unchanged.

## How it's checked

- `sema check <project>` validates modes, retention bounds, and the export clause.
- Taps add `observe.record` to the function's row.
- The local `.sema/collectors/<Name>.json` artifact is always produced, so a run's
  telemetry is inspectable after the fact.

## See also

- [Monitors & Drift](/governance/monitor/) — the statistical channel that *can* react.
- [Events](/governance/events/) — the signal channel that drives control flow.
- [Effects & Capabilities](/governance/effects/) — `observe.record`.
