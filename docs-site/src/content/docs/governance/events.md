---
title: Events
description: Typed domain signals in Sema — event declarations with contract-checked payloads, emit, and subscriber handlers with bounded queues and journaled delivery.
---

An `event` is a **typed domain signal** whose deliveries are *allowed to make the
program do something*. It is the third member of Sema's telemetry-and-reaction family,
and the one that closes the loop:

- [`collector`](/governance/collectors/) records telemetry that can **never** drive
  control flow.
- [`monitor`](/governance/monitor/) answers "has this stream's distribution shifted?"
- **`event`** is the construct whose deliveries **do work** — the missing counterpart
  that corpus code used to improvise as ambient `alert(...)` calls, watcher tasks with
  manual `cancel`, and approval-record polling.

## Why events are a language construct

Callback and listener APIs are invisible to the type system: they don't appear in
[effect rows](/governance/effects/), they escape [policies](/governance/policy/), and
they hide the delivery graph. Fire-and-forget delivery with unbounded queues loses
signals silently. Sema replaces all of that with a construct where the payload is a
contract, delivery is journaled and bounded, handlers run under their *own* policy,
and the compiler sees the complete emit/subscribe graph at load time.

## Syntax

An `event` declares a nominal payload record; a function `emit`s it; a `subscriber`
handles it:

**Non-runnable sketch.** Application event sketch, not runnable: Incident and audit_store must be real domain types/storage code. The next excerpt names the actual crisis-logistics subscriber context.

```text
event IncidentQuarantined:
    sem "An ingested item was quarantined by a semantic guard"
    incident: Incident
    reason: str

def quarantine(i: Incident, why: str) -> None !{event.emit, fs.write}:
    audit_store(i)
    emit IncidentQuarantined(incident=i, reason=why)

subscriber quarantine_review on IncidentQuarantined:
    sem "Queue quarantined incidents for analyst review"
    handle event !{observe.record}:
        if event.incident.severity >= 3:     # filtering is ordinary handler code
            print(event.incident.region)
```

The current `crisis-logistics` source declares this event for its live public
briefing guard. A denied candidate emits a withheld/redacted briefing and private
verdict evidence; the declaration itself neither installs a persistence subscriber
nor proves that a live publication/backend profile has been qualified:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/crisis-logistics/src/dispatch.sema`](https://github.com/Xpitfire/sema/blob/main/examples/crisis-logistics/src/dispatch.sema#L147-L150); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
event IncidentQuarantined:
    sem "A public briefing was blocked by a semantic guard before publication"
    briefing: PublicBriefing sem "The withheld briefing, redacted but unpublished"
    evidence: SemanticsViolation sem "Guard verdict with predicate, judge, and excerpts"
```

## The payload is a boundary contract at the emit site

An `event` declaration is a nominal payload record of fields and `sem` only (a `key`
clause is rejected). `emit E(...)` is checked against it: an unknown field or a
missing required field is a `TypeError`; an omitted field with a default
(`tag: str = "x"`) gets the default evaluated in the event's module; a field
refinement (`n: int where value > 0`) is checked at emit and fails as a
`ContractViolation` blamed on the emitter — the payload *never enters the stream*.
`emit` adds `event.emit` to the caller's [effect row](/governance/effects/), and
policies confine it *per event type*:

**Non-runnable sketch.** Policy-clause sketch, not runnable alone: place this clause inside a policy whose module defines or imports IncidentQuarantined.

```text
forbid event.emit except event.emit(IncidentQuarantined)
```

## Subscribers: static and row-confined

A `subscriber` is a **static declaration**, parallel in shape to a `monitor`.
Registration happens at module load, so the compiler sees the complete delivery
graph. Besides `sem`, its body is exactly one **`handle [name] [!{row}]:`** block;
`where` filters and `queue` clauses are rejected (filter inside the handler). The
row confines the handler exactly like a function row: `!{}` is pure, scoped entries
such as `fs.write("out/**")` keep their scope, `!{*}` is the wildcard, and with no
row the handler runs under the emitter's frame.

The `robotics-cell` corpus brings the cell to a deterministic safe stop when a
[monitor](/governance/monitor/) emits a fault event — the monitor detects drift, the
event carries it, the subscriber reacts:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/robotics-cell/src/monitors.sema`](https://github.com/Xpitfire/sema/blob/main/examples/robotics-cell/src/monitors.sema#L18-L22); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
subscriber safe_stop on CellFaultDetected:
    sem "Bring the cell to a deterministic safe stop when a telemetry fault is detected"
    handle event !{ffi.call, observe.record}:
        hardware_safe_stop()
        log.info("cell safe-stop requested after telemetry fault", order=event.order_id)
```

## Delivery semantics: journaled and isolated

Emission is recorded in the **same hash-chained journal** as model calls and
contract verdicts — the event bus is *not* a side channel, and replay reproduces
delivery order and handler effect traces exactly. A handler failure is isolated and
journaled as `subscriber.error`; **the emitter is never affected.**

:::caution[Emitting endorses nothing]
The payload's trust label is the meet of its field labels at emission and **travels
with delivery**. An `untrusted` [`simulate`](/neurosymbolic/simulate/) output emitted
as an event is still `untrusted` in every handler — the event bus is not an
endorsement door ([trust labels](/governance/provenance/)).
:::

## Runtime lifecycle events are ordinary subscribers

The prelude declares runtime lifecycle events on this *same* construct — `Alert` (the
target of the `alert(...)` sugar), `MonitorVerdictChanged`, `HealEvent`,
`ContainerStarted`, `PolicyDenied`, `RepairExhausted`. So operational reactions like
"page someone when a heal escalates" are ordinary subscribers, not special runtime
hooks:

**Non-runnable sketch.** Subscriber adapter sketch, not runnable: page is an application-owned on-call transport and requires real endpoint configuration plus net.connect authority.

```text
subscriber page_oncall on RepairExhausted:
    handle event !{net.connect}:
        page(event.supervisor, event.outcome)
```

## Failure modes

- **Emit under a policy without `event.emit`** → typed denial.
- **A handler doing an effect outside its `handle` row** → denied like any
  out-of-row effect.
- **A contract-failing payload** → emitter-blamed `ContractViolation`; nothing is
  delivered.
- **`where`, `queue`, or more than one `handle` on a subscriber** → `sema check`
  error.

## How it's checked

- `sema check <project>` builds the emit/subscribe graph and rejects any subscriber
  clause other than `sem` and one `handle`.
- Emission and delivery are journaled, so replay reproduces the exact delivery
  sequence.
- An event stream is a valid [monitor](/governance/monitor/) target
  (`monitor X on IncidentQuarantined:`).

## See also

- [Monitors & Drift](/governance/monitor/) — the statistical channel that emits events
  on drift.
- [Collectors & Taps](/governance/collectors/) — the observation-only channel that
  cannot react.
- [Supervise & Heal](/governance/supervise/) — scope-level recovery for the code
  that emits.
- [Policies](/governance/policy/) — confining `event.emit` per event type.
