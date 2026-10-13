---
title: "dentate-os-simulator"
description: "Pinned world fixtures. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 19
---

> Pinned world fixtures. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **pinned-world-fixtures**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/dentate-os-simulator/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/dentate-os-simulator/src/main.sema), lines 1–80 of 505. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Bounded deterministic port of Dentate's pinned M6 OS-simulator materializer."""

from std.world_model import State, Action, Transition, Trajectory, action, advance, bounds, fork, project_replay, project_shrink, project_trajectory, project_world, replay, reward, shrink, start, state, terminal, transition, world_tree

assure silver

BASE_EPOCH = 1767225600
PROMPT = "root@sandbox:~# "
PINNED_SHA = "2084188481" + "321255ba41" + "7ddb1852a9" + "61f5342760"

struct DentateVisible:
    steps: list[any]
    turns: list[any]
    index: int
    invariant index >= 0
    invariant len(steps) == index
    invariant len(turns) == 2 + 2 * index

struct DentateHidden:
    diff: dict[str, any]
    target_steps: int
    mode: str
    scenario: str
    invariant target_steps > 0
    invariant mode == "solve" or mode == "recovery" or mode == "negative"
    invariant len(scenario) > 0

def system_prompt():
    return "You are an autonomous command-line agent working on a Ubuntu 22.04 LTS machine through its bash shell. The user gives you a task in natural language; accomplish it by reasoning about their intent and interacting with the system one command at a time.\n" + "Work in a think → act → observe loop: in <think></think> reason about what the user actually wants, what you still need to find out, and why your next command helps — refining your understanding as you gather information; then issue exactly ONE shell command as your action; read the output; and repeat. When the task is done, give the final answer in <out></out>. Prefer inspecting before modifying, and avoid destructive or irreversible actions without good reason."

def machine_ids():
    return [
        "bd395595" + "7c42416a" + "e5c10baa" + "d97aa43c",
        "28ec40ba" + "8d94348f" + "14707226" + "604e40b7",
        "9fa4e251" + "b78e749d" + "11d61b13" + "b1b91a33",
        "3152def9" + "a3e22aec" + "dd98973d" + "45165007",
        "7c3b3c9e" + "5fa02d1e" + "8dfe799d" + "4ceb4345",
        "283edbee" + "eed299a4" + "0ca79ed8" + "0556697f",
        "794e3327" + "a49d9829" + "4dbfaebf" + "b6af3403",
        "4bad8cc1" + "03586238" + "3b3589d5" + "aea704ec",
    ]

def office_quarters():
    return ["Q4", "Q2", "Q1", "Q2", "Q2", "Q3", "Q1", "Q3"]

def office_revenue():
    return [[17700, 19300, 13300], [15200, 18800, 18200], [9100, 9000, 12600], [15500, 14900, 9600], [11800, 9300, 17200], [17400, 12500, 18100], [14200, 17700, 11300], [9900, 13000, 16300]]

def coding_names():
    return ["widget", "toolbox", "greeter", "toolbox", "toolbox", "cli", "greeter", "cli"]

def data_statuses():
    return [
        ["inactive", "active", "inactive", "inactive", "inactive", "inactive", "inactive", "inactive", "active", "active", "inactive", "active", "active", "inactive"],
        ["active", "inactive", "active", "inactive", "inactive", "inactive", "inactive", "active", "active", "inactive"],
        ["active", "active", "inactive", "active", "inactive", "inactive", "active", "active"],
        ["active", "inactive", "inactive", "active", "active", "inactive", "inactive", "active", "active", "inactive", "inactive"],
        ["inactive", "active", "inactive", "inactive", "active", "active", "active", "active", "inactive", "inactive", "active"],
        ["inactive", "active", "inactive", "active", "active", "active", "active", "inactive", "inactive", "active", "inactive", "active"],
        ["inactive", "inactive", "active", "active", "active", "inactive", "inactive", "inactive", "active"],
        ["active", "inactive", "active", "active", "active", "inactive", "active", "active", "active", "active", "inactive", "inactive", "active"],
    ]

def sysadmin_users():
    return ["svc-web", "ci", "deploy", "ci", "ci", "backup", "deploy", "backup"]

def digest_rows(kind: str):
    # Pinned FNV-1a63 outcomes: [initial, solve-final, recovery-final].
    if kind == "office":
        return [
            [648379058904026169, 2152469218083486973, 2174285689872918235], [7119438617174256390, 7914721833027378381, 5706000098737348523],
            [4496043268793250005, 6816847648011301832, 892111194999356570], [4283170752688007589, 1335294731965189689, 5359688259154353917],
            [7738306448848875887, 2032796215882458107, 5504021624272786927], [5969013676825952443, 8186879920087803808, 8276008036788957530],
            [8038376325984590647, 3309753165176860441, 6440637733244519811], [6206603193085860383, 7402495551415190338, 7819522538775251218],
        ]
    if kind == "coding":
        return [
            [6758028937975732601, 4566877572277416647, 8757633971593965131], [6377450835294037199, 6782068847759240831, 3616218016268875969],
            [6260446032531944049, 3789482009098303529, 5251017798071244443], [8817638292260231500, 6268581115410028522, 5323439973004634508],
            [3995474281190714744, 8905307928577412558, 6538381313400561920], [5881658318994998513, 333912418997728653, 3521578953524713811],
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/dentate-os-simulator) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
