---
title: "pilot"
description: "Pilot. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 50
---

> Pilot. Explicit consumer/numerical evidence, not external production qualification.

Classification: **pilot**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **bounded-adaptive-dynamics**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`pilot/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/pilot/src/main.sema), lines 1–80 of 87. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Executable adaptive-differential-dynamics proof-of-concept."""

from pilot.baselines import adaptation_only_baseline, static_baseline
from pilot.domain import PilotReport
from pilot.runtime import run_adaptive
from pilot.simulation import generate_world, observations
from std.adaptive_dynamics import ModelLifecycle, ValidationStatus


pub def run_pilot() -> Result[PilotReport, str] !{}:
    steps = 40
    shift_step = 18
    dt = 0.02
    error_limit = 0.05
    samples = generate_world(steps, shift_step, dt, 8.0)
    stream = observations(samples)
    adaptive = run_adaptive(stream, 8, dt, error_limit)
    match adaptive:
        case Err(reason):
            return Err(reason)
        case Ok(runtime):
            static = static_baseline(stream, dt, error_limit)
            adaptation = adaptation_only_baseline(stream, dt, error_limit, runtime.adaptation_step, runtime.parameter_fit)
            final_state = samples[len(samples) - 1].truth
            active_family = runtime.active_model.family
            return Ok(PilotReport(
                samples=len(samples),
                shift_step=shift_step,
                detection_step=runtime.detection_step,
                adaptation_step=runtime.adaptation_step,
                recovery_step=runtime.recovery_step,
                active_family=active_family,
                parameter_validation_error=runtime.parameter_fit.validation_error,
                structural_validation_error=runtime.structural_fit.validation_error,
                horizon_at_detection=runtime.horizon_at_detection,
                horizon_after_recovery=runtime.horizon_after_recovery,
                static_baseline=static,
                adaptation_baseline=adaptation,
                complete_runtime=runtime.complete_metrics,
                audit_records=len(runtime.audits),
                parameter_rejected=runtime.parameter_fit.status == ValidationStatus.failed,
                structural_activated=active_family == "forced" and runtime.active_model.lifecycle == ModelLifecycle.active,
                guarantee_restored=runtime.horizon_after_recovery >= 4,
                final_x=final_state.x,
                final_y=final_state.y,
                final_z=final_state.z,
                audits=runtime.audits,
            ))


circuit execute_pilot() -> Result[PilotReport, str] !{observe.record}:
    budget agent_calls=1, spawn_depth=0, model_calls=1
    outcome = run_pilot()
    match outcome:
        case Err(reason):
            log.error("adaptive dynamics pilot failed", reason=reason)
            return Err(reason)
        case Ok(report):
            log.info(
                "adaptive dynamics pilot",
                samples=report.samples,
                shift_step=report.shift_step,
                detection_step=report.detection_step,
                adaptation_step=report.adaptation_step,
                recovery_step=report.recovery_step,
                active_family=report.active_family,
                parameter_validation_error=report.parameter_validation_error,
                structural_validation_error=report.structural_validation_error,
                horizon_at_detection=report.horizon_at_detection,
                horizon_after_recovery=report.horizon_after_recovery,
                static_invalid_actions=report.static_baseline.invalid_actions,
                adaptation_invalid_actions=report.adaptation_baseline.invalid_actions,
                complete_invalid_actions=report.complete_runtime.invalid_actions,
                complete_abstentions=report.complete_runtime.abstentions,
                audit_records=report.audit_records,
                parameter_rejected=report.parameter_rejected,
                structural_activated=report.structural_activated,
                guarantee_restored=report.guarantee_restored,
                final_x=report.final_x,
                final_y=report.final_y,
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/pilot) contains 12 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `assurance`
- `baselines`
- `domain`
- `equations`
- `estimation`
- `horizons`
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
- `policy`
- `runtime`
- `showcase`
- `simulation`
