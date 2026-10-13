---
title: "state-space-control"
description: "Native control. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 48
---

> Native control. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/state-space-control/README.md) before running.

## Profiles and prerequisites

- **native-control**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/state-space-control/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/state-space-control/src/main.sema), lines 1–80 of 172. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Deterministic state-space model, controllability gate, and closed-loop rollout."""

assure silver


struct StateSpace:
    a: any
    b: any
    c: any
    d: any
    sample_period_s: f64
    invariant shape(a) == [2, 2]
    invariant shape(b) == [2, 1]
    invariant shape(c) == [1, 2]
    invariant shape(d) == [1, 1]
    invariant sample_period_s > 0.0


def double_integrator(sample_period_s: f64) -> StateSpace !{}:
    return StateSpace(
        a=tensor([[1.0, sample_period_s], [0.0, 1.0]]),
        b=tensor([[0.5 * sample_period_s * sample_period_s], [sample_period_s]]),
        c=tensor([[1.0, 0.0]]),
        d=tensor([[0.0]]),
        sample_period_s=sample_period_s,
    )


equation controllability_determinant(a: any, b: any) -> any:
    ab := matmul(a, b)
    return b[0][0] * ab[1][0] - b[1][0] * ab[0][0]


def state_step(system: StateSpace, state: any, control: any) -> any !{}:
    require shape(state) == [2]
    require shape(control) == [1]
    return matmul(system.a, state) + matmul(system.b, control)


def observe(system: StateSpace, state: any, control: any) -> any !{}:
    require shape(state) == [2]
    require shape(control) == [1]
    return matmul(system.c, state) + matmul(system.d, control)


def closed_loop(system: StateSpace, initial_state: any, steps: int) -> dict[str, any] !{}:
    require steps >= 0 and steps <= 10000
    require shape(initial_state) == [2]
    # This fixed, normalized example uses an explicit numerical conditioning gate.
    require abs(controllability_determinant(system.a, system.b)) > 0.000001
    mut state = initial_state
    mut trajectory = []
    for _ in range(steps):
        control = tensor([0.0 - 2.0 * state[0] - 1.5 * state[1]])
        state = state_step(system, state, control)
        trajectory.append([state[0], state[1]])
    return {"state": [state[0], state[1]], "trajectory": trajectory}


def main() -> dict[str, any] !{observe.record}:
    system = double_integrator(0.1)
    initial_state = tensor([1.0, 0.0])
    first_control = tensor([-2.0])
    next_state = state_step(system, initial_state, first_control)
    output = observe(system, initial_state, first_control)
    result = closed_loop(system, initial_state, 40)
    final_state = result["state"]
    ensure abs(final_state[0]) < 0.1
    ensure abs(final_state[1]) < 0.1
    determinant = controllability_determinant(system.a, system.b)
    print(f"state_space determinant={determinant:.6f} steps={len(result['trajectory'])} final=({final_state[0]:.6f}, {final_state[1]:.6f})")
    return {
        "sample_period_s": system.sample_period_s,
        "controllability_determinant": determinant,
        "initial_state": [initial_state[0], initial_state[1]],
        "next_state": [next_state[0], next_state[1]],
        "initial_output": output[0],
        "final_state": final_state,
        "trajectory": result["trajectory"],
    }
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/state-space-control) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
