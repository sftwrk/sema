---
title: Protocols & Sessions
description: Session-typed generative exchanges in Sema — protocol declarations compiled to state machines, transition checking, and structured concurrency.
---

A `protocol` is a **session type**: it declares the legal *shape* of a multi-turn
interaction — a generative conversation, a tool exchange, an operator recovery
workflow — as a state machine of named transitions. The runtime checks a session
against it, so an illegal interaction sequence is caught rather than silently allowed.
The insight that makes this work with models is simple and sharp:

> **Message content is stochastic; message structure is not.**

A `simulate` may produce any *text* at a given step, but *which step comes next* is a
compile-time fact. That turns fidelity, progress, and deadlock-freedom into things the
compiler can reason about, even for a conversation whose words are generated.

## Why interaction shape belongs in the type

Multi-turn LLM code — an agent loop, a critique/revise exchange, a tool-calling
session — usually has an *implicit* protocol living in prose and conditionals: "the
model proposes, then we critique, then it either revises or we accept." Nothing checks
that the sequence is actually followed; a bug that accepts before critiquing, or loops
forever, is invisible to the type system. Sema lifts that protocol into a declaration
and checks every transition, subsuming MCP-style tool schemas as degenerate two-party
sessions.

## Syntax

A `protocol` declares states and their outgoing transitions. Each line is
`state: PayloadType -> target | target | ...`:

**Non-runnable sketch.** Protocol-shape sketch, not runnable: Draft, Critique and Final are application-defined payload types; this state-machine declaration is not an exchange driver.

```text
protocol Review:                        # session type for a multi-turn generative exchange
    propose:  Draft    -> critique
    critique: Critique -> revise | accept
    revise:   Draft    -> critique
    accept:   Final    -> end
```

Read it as a state machine: from `propose` (carrying a `Draft`) you may only go to
`critique`; from `critique` (carrying a `Critique`) you may go to `revise` or
`accept`; and so on. A state with **no outgoing transition is terminal** — `end` is
the optional explicit terminal.

The verified `robotics-cell` corpus declares two operational protocols this way — an
operator recovery workflow and the cell supervisor lifecycle:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/robotics-cell/src/protocols.sema`](https://github.com/Xpitfire/sema/blob/main/examples/robotics-cell/src/protocols.sema#L6-L18); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
protocol OperatorRecovery:
    fault: FaultEvent -> propose
    propose: RecoveryPlan -> approve | reject | request_more_evidence
    request_more_evidence: WorkOrder -> propose
    approve: RecoveryPlan -> close
    reject: RecoveryPlan -> close

protocol CellSupervisor:
    order: WorkOrder -> running | rejected
    running: WorkOrder -> complete | fault
    fault: FaultEvent -> safe_stop | maintenance_review
    safe_stop: FaultEvent -> maintenance_review
    maintenance_review: RecoveryPlan -> resume | manual_hold
```

These make the *deterministic shape* of a workflow explicit even though individual
payloads (a `RecoveryPlan`, a human approval) are stochastic or human-authored.

## The protocol runtime

A `protocol` compiles to a **session-type state machine** (states plus declared
transitions). The `protocol.*` operations check a live session against it:

- `protocol.open(name)` — starts a session at the initial state.
- `protocol.step(session, to)` — advances the session, **only if `state -> to` is a
  declared transition**; otherwise it raises `ProtocolViolation`.
- `protocol.state(session)` — reads the current state.
- `protocol.can(session, to)` — tests a transition *without* taking it.

An illegal sequence — say, stepping from `propose` straight to `accept` in `Review` —
does not quietly succeed; it raises `ProtocolViolation` at the step.

## Protocols and `simulate`

Protocols are driven explicitly through the protocol runtime above. There is no
`use protocol <Name>` binding: `use` accepts only `tools`, `context`, and
`template`, so `use protocol` on a `simulate`, `context`, or service is rejected.
For a single generative exchange the schema-typed return of a
[`simulate def`](/neurosymbolic/simulate/) is the checked interaction shape.

## Structured concurrency: `scope`, `spawn`, `parallel`

Protocols live alongside Sema's structured-concurrency constructs, and both obey the
same discipline: **no orphan tasks.** A `scope` is a structured nursery — children
that outlive the scope are an error; scope exit joins all children, and a failure
cancels siblings and propagates typed:

**Non-runnable sketch.** Structured-concurrency sketch, not runnable: summarize, classify, embed_related and feed are application declarations. A Task handle is not a promise of independent background execution.

```text
def triage(article: str) -> list[str]:
    scope:                              # structured nursery, inside a function body
        a = spawn summarize(article)
        b = spawn classify(article)
        c = spawn embed_related(article)
        # scope exit joins all; failures cancel siblings and propagate typed
    return parallel [summarize(x) for x in feed] # input order; batches model calls
```

- `spawn` returns a `Task[T]` handle with `join() -> Result[T, TaskError]` and
  `cancel()`; cancellation is cooperative, propagates the scope's cancellation token,
  and is journaled.
- `parallel` evaluates in input order; real concurrency exists only for
  `parallel [agent(x) for x in xs]`, sized by `[scheduler] max_agent_parallel`.
  Concurrent model calls are [batched](/governance/budget/) by the scheduler.
- `scope`/`spawn` closures obey the same capture rule as parallel lambdas: immutable
  captures unless the type is thread-safe.

## Failure modes

- **A declared-illegal transition** → `ProtocolViolation` at `protocol.step`, or a
  compile error where the interaction shape is statically known — *independent of the
  payloads*.
- **A protocol with no reachable terminal** → surfaces in analysis as a
  progress/deadlock concern.
- **Unbatchable serial chains** in a concurrent scope → visible in the observability
  tool as scheduler stalls, not mystery latency.

## How it's checked

- `sema check <project>` compiles each `protocol` to a state machine and validates
  transition targets.
- `protocol.step` violations and `spawn` cancellations are journaled, so replay
  reproduces the exact interaction and concurrency trace.

## See also

- [Simulate](/neurosymbolic/simulate/) — schema-typed returns.
- [Events](/governance/events/) — asynchronous typed signals (vs. synchronous session
  transitions).
- [Budgets & Metering](/governance/budget/) — how the scheduler batches concurrent
  model calls.
- [Construct Catalog](/reference/language-spec/05-construct-catalog/) — the full
  `protocol` and concurrency grammar.
