---
title: "autogen-arithmetic-agent"
description: "Scripted arithmetic. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 14
---

> Scripted arithmetic. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/autogen-arithmetic-agent/README.md) before running.

## Profiles and prerequisites

- **scripted-arithmetic**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/autogen-arithmetic-agent/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/autogen-arithmetic-agent/src/main.sema), lines 1–80 of 297. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Bounded AutoGen arithmetic-team parity with persisted typed state."""

assure silver

model arithmetic_model = model("arithmetic-model")
model verifier_model = model("verifier-model")

enum OutcomeKind:
    success | failure

struct Request:
    lhs: int
    rhs: int

struct Outcome:
    kind: OutcomeKind
    value: Option[int]
    error: Option[str]
    invariant (kind == OutcomeKind.success and value != None and error == None) or (kind == OutcomeKind.failure and value == None and error != None)

struct Candidate:
    outcome: Outcome
    content: str

struct Verdict:
    outcome: Outcome
    content: str

struct TeamState:
    request: Request
    candidate: Candidate
    messages: list[dict[str, any]]
    next_speaker: str
    generation: int
    invariant len(messages) == 2
    invariant next_speaker == "verifier"
    invariant generation >= 0

struct ResetTeam:
    request: Request
    messages: list[dict[str, any]]
    next_speaker: str
    generation: int
    invariant len(messages) == 0
    invariant next_speaker == "solver"
    invariant generation >= 0

struct UsedTeam:
    request: Request
    messages: list[dict[str, any]]
    generation: int
    invariant len(messages) == 3
    invariant generation >= 0

struct Execution:
    view: dict[str, any]
    used: UsedTeam

struct ResumeExecution:
    execution: Execution
    midpoint_message_count: int
    duplicate_count: int
    invariant midpoint_message_count == 2
    invariant duplicate_count >= 0

def success(value: int):
    return Outcome(kind=OutcomeKind.success, value=Some(value), error=None)

def failure(name: str):
    require len(name) > 0
    return Outcome(kind=OutcomeKind.failure, value=None, error=Some(name))

def outcome_value(outcome: Outcome) -> int:
    match outcome.value:
        case Some(value):
            return value
        case None:
            return 0

def outcome_error(outcome: Outcome) -> str:
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/autogen-arithmetic-agent) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `main`
- `native-agent`
- `native-binary`
- `native-clock`
- `native-code`
- `native-config`
- `native-crypto`
- `native-csv`
- `native-db`
- `native-env`
- `native-event`
- `native-fs`
- `native-http`
- `native-io`
- `native-json`
- `native-log`
- `native-mcp`
- `native-memory`
- `native-net`
- `native-observe`
- `native-package`
- `native-path`
- `native-physics`
- `native-proc`
- `native-protocol`
- `native-receiver-bytes`
- `native-receiver-code`
- `native-receiver-dict`
- `native-receiver-list`
- `native-receiver-model`
- `native-receiver-physics-field`
- `native-receiver-physics-group`
- `native-receiver-physics-network`
- `native-receiver-physics-particles`
- `native-receiver-quantity`
- `native-receiver-signal`
- `native-receiver-str`
- `native-receiver-structtype`
- `native-receiver-task`
- `native-receiver-tensor`
- `native-semantic`
- `native-simulation`
- `native-skills`
- `native-sql`
- `native-stream`
- `native-toml`
- `native-tools`
- `native-truth`
- `native-ui`
- `native-yaml`
