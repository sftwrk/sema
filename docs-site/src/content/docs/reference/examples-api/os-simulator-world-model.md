---
title: "os-simulator-world-model"
description: "Bounded native world. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 37
---

> Bounded native world. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **bounded-native-world**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/os-simulator-world-model/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/os-simulator-world-model/src/main.sema), lines 1–80 of 235. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""A deterministic, fail-closed shell model on `std.world_model`.

`ShellState.phase` is the proof-friendly state machine: 0=boot,
1=instructions, 2=workspace, 3=goal, 4=artifact, 5=done. The agent receives
only `Observation.value`; model-private counters and artifact state remain in
`State.hidden`. The policy converges with bounded steps, and phase 5 is an
absorbing terminal that never touches the host filesystem.
"""

from std.agent_loop import loop_until
from std.world_model import State, Action, Transition, Trajectory, action, advance, bounds, fork, project_replay, project_shrink, project_trajectory, project_world, replay, reward, shrink, start, state, terminal, transition, world_tree

assure silver

struct ShellState:
    cwd: str
    phase: int
    steps: int
    invariant 0 <= phase <= 5
    invariant steps >= 0
    invariant phase < 2 or cwd == "/root/workspace"
    invariant phase >= 2 or cwd == "/root"

struct ShellHidden:
    artifact_present: bool
    denied_actions: int
    invariant denied_actions >= 0


def model_bounds() !{}:
    return bounds(8, 8, 64, 32)


def initial_state() !{}:
    return state(
        ShellState(cwd="/root", phase=0, steps=0),
        ShellHidden(artifact_present=false, denied_actions=0),
        "shell-hidden-v1",
        "shell-clock-v1",
        "shell-rng-v1",
    )


def shell_invariant(item: State):
    world = item.visible
    private = item.hidden.value
    if world.steps != item.tick or private.denied_actions < 0:
        return false
    if world.phase < 0 or world.phase > 5:
        return false
    if world.phase >= 2 and world.cwd != "/root/workspace":
        return false
    if world.phase < 2 and world.cwd != "/root":
        return false
    if world.phase >= 4 and not private.artifact_present:
        return false
    return true


def shell_action(command: str) !{}:
    require len(command) > 0
    return action("shell.command", command)


def shell_transition(
    before: State,
    selected: Action,
    cwd: str,
    phase: int,
    output: str,
    valid: bool,
    changed: bool,
) !{}:
    require selected.kind == "shell.command"
    private = before.hidden.value
    denied = private.denied_actions + (0 if valid else 1)
    artifact = private.artifact_present or selected.payload == "touch solved.flag" and valid
    visible = ShellState(cwd=cwd, phase=phase, steps=before.tick + 1)
    hidden = ShellHidden(artifact_present=artifact, denied_actions=denied)
    done = phase == 5
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/os-simulator-world-model) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
