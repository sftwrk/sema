---
title: "magna-ev-digital-twin"
description: "Circuitframe native numerical. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 26
---

> Circuitframe native numerical. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **circuitframe-native-numerical**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/magna-ev-digital-twin/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/magna-ev-digital-twin/src/main.sema), lines 1–54 of 54. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""CircuitFrame Lab automotive digital-twin entrypoint."""

from magna_ev_digital_twin.aero import aero_solve
from magna_ev_digital_twin.live import serve_live
from magna_ev_digital_twin.physics import physics_context
from magna_ev_digital_twin.vehicle import completeness_report, vehicle_identity

assure silver


args CircuitFrameCli:
    live: bool = flag("--live")
    port: int = option("--port", default=8794)


def main() !{net.listen, observe.record}:
    identity = vehicle_identity()
    report = completeness_report("circuitframe")
    ensure not report.major_assembly_complete and not report.production_complete
    if CircuitFrameCli.live:
        serve_live(CircuitFrameCli.port)
        return
    context = physics_context()
    head_on = aero_solve(context.basis, 27.8, 0.0)
    yawed = aero_solve(context.basis, 27.8, 0.34906585039886593)
    print(
        "configuration=" + identity.id
        + " revision=" + str(identity.revision)
        + " profile=" + report.profile
        + " parts=" + str(report.declared_parts)
        + " instances=" + str(report.declared_instances)
        + " nets=" + str(report.declared_nets)
        + " operations=" + str(report.declared_operations)
        + " major_assembly_complete=" + str(report.major_assembly_complete)
        + " production_complete=" + str(report.production_complete)
    )
    print(
        "aero panels=" + str(context.basis.panel_count)
        + " cd0=" + str(head_on.cd)
        + " cd20=" + str(yawed.cd)
        + " cy20=" + str(yawed.cy)
        + " drag_n=" + str(head_on.drag_n)
        + " solver_residual=" + str(head_on.solver_residual)
        + " closure_residual=" + str(head_on.force_closure_residual)
    )
    print(
        "surrogate calm_rms=" + str(context.calm.fit_rms_cd)
        + " crosswind_rms=" + str(context.crosswind.fit_rms_cd)
        + " active_validation=" + str(context.holdout.active_validation_error)
        + " candidate_validation=" + str(context.holdout.candidate_validation_error)
        + " mass_kg=" + str(context.parameters.mass_kg)
        + " izz=" + str(context.parameters.yaw_inertia_kg_m2)
        + " cg_height_m=" + str(context.parameters.cg_height_m)
    )
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/magna-ev-digital-twin) contains 12 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `adaptation`
- `aero`
- `assembly`
- `authoring`
- `candidate`
- `domain`
- `hardware`
- `live`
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
- `pcb`
- `physics`
- `vehicle`
