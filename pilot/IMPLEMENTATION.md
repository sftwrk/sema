# Adaptive Differential Dynamics Pilot

## Working contract

This file is the shared coordination surface for the Sema adaptive-dynamics pilot. Parallel work must preserve existing changes, use additive modules where possible, and record any shared compiler/runtime edit here before landing it.

The pilot implements the deliberately narrow initial scope from `SPECIFICATION.md` §5.2 and §35:

- ordinary differential equations;
- typed state, observations, evidence, assumptions, and model lifecycle;
- parameter adaptation distinct from structural model switching;
- decomposed uncertainty and explicit unknown/abstain outcomes;
- regime-shift detection;
- two runtime horizon estimators;
- conditional forecast guarantees;
- horizon-aware policy decisions;
- bounded audit and deterministic replay evidence;
- static, adaptation-only, and complete-system baselines;
- one SciPy differential oracle.

It does not claim arbitrary equation discovery, stiff ODEs, DAE/PDE support, causal identification, or unconditional real-world guarantees.

## Current Sema capability map

| Requirement | Current surface | Verdict |
| --- | --- | --- |
| Typed state and observations | `struct`, `enum`, refinements, invariants, events | Usable |
| Deterministic mathematics | `equation`, tensors, exact/approximate values | Usable |
| ODE integration | equation-only generic `ode(..., params, method)` with typed `Approx` evidence | Partial; `"rk45"` is the only method |
| Agentic orchestration | effects, policies, budgets, `agent`, durable `circuit` | Usable for a bounded deterministic controller |
| Drift monitoring | conformal `monitor` with three-valued verdicts | Partial; verdict is not synchronous domain state |
| Runtime contracts | `require`, `ensure`, `check`, `invariant` | Usable |
| Audit and replay | circuit journal, observation ABI, explicit domain records | Usable |
| Uncertainty | `Sim`, monitor evidence, scalar `std.belief.Belief` | Insufficient for decomposed compositional uncertainty |
| Prediction horizon | no first-class domain value or policy helper | Missing |
| Model lifecycle | no reusable candidate/validated/active registry | Missing |
| Units and dimensions | scientific conformance matrix marks this missing | Missing |
| Unknown and abstention | expressible with enums, not supplied as a reusable contract | Missing reusable abstraction |

## Gaps and decisions

### G1 — Generic ODE interface and parameterized callbacks

The original public operator encoded one implementation in the ambient name, `ode_rk45`, and accepted only callbacks shaped `(t, y)`. The naming would reserve another global for every solver, while the callback restriction forced adaptive models to smuggle parameters into the state vector or generate declarations. Both obscure the actual dynamics.

**Decision:** expose one equation operator, `ode(rhs, t0, y0, t1, rtol, atol, max_steps, params, method)`. Parameters remain separate from state, and the replaceable implementation id is always last so the callback and mathematics dominate the reading order. `"rk45"` selects the current bounded Dormand–Prince implementation; unsupported methods fail typed. The former public spelling is removed rather than aliased. This is a general solver capability, not pilot syntax (LANGUAGE D134).

### G2 — Decomposed, compositional epistemic values

Sema has trust labels and graded semantic evidence, but no public value that keeps aleatoric, epistemic, parameter, structural, distributional, numerical, evidence, and agent uncertainty attached through ordinary deterministic computations.

**Decision:** add `std.epistemic` in Sema. It supplies generic epistemic estimates, evidence, assumptions, validity, calibrated horizons, conditional guarantees, explicit unknown values, and accept/abstain decisions. Composition is explicit and conservative; metadata cannot silently reset.

### G3 — Adaptive model lifecycle and regime state

The language can encode these concepts but currently makes every project rebuild candidate validation, activation discipline, dwell time, hysteresis, and transition audit records.

**Decision:** add `std.adaptive_dynamics` in Sema. It supplies model lifecycle, adaptation-mode, regime-detector, validation, registry, and audited-transition primitives. Numerical fitting and domain equations stay in the pilot.

### G4 — Unit and dimensional safety

Sema tensor shape checking is not physical dimensional analysis. The scientific matrix explicitly records units/dimensions as missing.

**Decision:** use the native quantities of LANGUAGE §5.55 (D-8; they replaced the earlier library `std.quantities`): seven-base-dimension exponent vectors, SI-prefixed units, checked conversion, arithmetic, and derivative-dimension validation. The Lorenz benchmark is dimensionless, but its time variable and derivative contract still exercise the boundary. This is a foundation, not a claim of affine-unit or symbolic-unit completeness.

### G5 — Horizon estimation

A horizon is not a scalar confidence. It needs a criterion, threshold, coverage, method, assumptions, uncertainty, and validity state.

**Decision:** keep `horizon` out of the grammar for now. `std.epistemic.Horizon` is first-class typed data; pilot estimators implement perturbation-divergence and residual-growth methods, then combine them conservatively. A keyword would duplicate structs/contracts and is not justified by two independent workloads.

### G6 — Regime monitoring as policy input

`monitor` is appropriate for ambient anytime-valid drift alarms, but its current handler-oriented verdict is not a synchronous value the controller can compose with model residuals and dwell-time rules.

**Decision:** retain `monitor` unchanged. Use an explicit bounded residual detector from `std.adaptive_dynamics` as controller state and emit typed regime transitions. A future first-class monitor snapshot API may be warranted, but this pilot does not need a new keyword.

### G7 — Generated model activation

`simulate` can propose structured candidates, but a real provider is intentionally not assumed and deterministic fallback would be dishonest.

**Decision:** the executable pilot selects among predefined equation families and validates every candidate before activation. This exercises the same candidate/validated/active semantics without a fake model. Model-backed proposal generation remains an optional later experiment.

### G8 — Trajectory output

The native RK45 slice returns only the final state. The pilot can construct a bounded fixed-grid trajectory by repeated parameterized solves, preserving typed error evidence but paying restart overhead.

**Decision:** use the Sema-level fixed-grid integrator for this pilot. Add a native dense-output/event API only after a separate solver contract defines interpolation, event ordering, and resource evidence; do not improvise those semantics here.

### G9 — Live 3D presentation without a second scientific runtime

A custom WebGL application could render the trajectory, but it would make this project own synchronized plots, event logs, playback, recording, camera controls, and browser/native packaging. A robotics simulator would add a false physical-plant claim to a state-space benchmark.

**Decision:** use the open-source Rerun viewer as a projection of canonical Sema frames. Sema is called in-process once per tick and remains solely responsible for dynamics, evidence, fitting, horizons, and decisions. Python performs transport validation and visual mapping only. Native, web, and `.rrd` modes share the same frame stream; visual uncertainty envelopes are explicitly non-statistical. Pure-state and autonomous-vehicle tabs reuse that stream, and the asset-free vehicle is an illustrative projection rather than a second simulator.


## Architecture

```text
pilot/
├── sema.toml
├── IMPLEMENTATION.md
├── SHOWCASE.md
├── SPECIFICATION.md
├── oracle.py
├── showcase/
│   ├── embodiment.py        # procedural vehicle geometry and display-only pose
│   ├── pyproject.toml        # exact Rerun/Maturin environment
│   ├── uv.lock               # cross-platform dependency lock
│   ├── run.py                # CLI and real-time tick pacing
│   ├── sema_runtime.py       # in-process PyO3 bridge and schema validation
│   └── visualization.py      # Rerun scene, plots, status, and audit projection
├── src/
│   ├── domain.sema          # benchmark and report types
│   ├── equations.sema       # Lorenz families and generic parameterized ODE seam
│   ├── simulation.sema      # hidden regime-shift world and observations
│   ├── estimation.sema      # residuals, parameter fit, model validation
│   ├── horizons.sema        # perturbation and residual-growth horizons
│   ├── policy.sema          # accept/observe/switch/stop decisions
│   ├── runtime.sema         # bounded batch epistemic update cycle
│   ├── live.sema            # causal prefix state and per-tick analysis
│   ├── showcase.sema        # versioned transport-neutral JSON projection
│   ├── baselines.sema       # static and adaptation-only comparisons
│   ├── main.sema            # pure report builder plus durable executable circuit
│   └── assurance.sema       # cross-module observable contracts
```

Dependency direction:

```text
domain <- equations <- simulation
   ^          ^             |
   |          +-- estimation+
   |                 |
   +-- horizons <----+
   +-- policy <------+
   +-- runtime <-----+-- main
   +-- baselines <---+
   +-- live <--------+
          |
       showcase.sema -> PyO3 bridge -> Rerun projection
```

Pure scientific equations and estimators stay effect-free. Execution and presentation side effects remain in thin circuit and Python/Rerun shells.

## Demonstration scenario

1. Generate a bounded Lorenz-63 observation stream under the nominal equation.
2. At an undisclosed step, add a forcing term to one derivative, creating a structural regime shift.
3. Keep the static baseline on the nominal model; it continues producing plausible but invalid forecasts.
4. Let the adaptation-only baseline refit nominal parameters but continue acting without a horizon gate.
5. Let the complete runtime observe residual growth and horizon contraction.
6. Attempt parameter refitting first and reject it when held-out residual improvement is insufficient.
7. Validate a forced-family candidate, then activate it only after validation and dwell/hysteresis checks.
8. Re-estimate uncertainty and horizons.
9. Abstain while the required decision horizon is unavailable, then resume after the horizon is restored.
10. Return bounded metrics and model-transition audit records.

## Acceptance milestones

### M0 — Grounded design

- Every initial-scope specification concept maps to an existing Sema construct, a reusable additive module, or an explicit non-goal.
- No new keyword is added without a semantic need that structs, traits, equations, contracts, policies, and circuits cannot satisfy.

### M1 — Reusable foundations

- Generic `ode(rhs, t0, y0, t1, rtol, atol, max_steps, params, method)` keeps the numerical method last, rejects unknown methods, has no method-specific public alias, and works identically in tree and VM execution.
- `std.epistemic` and `std.adaptive_dynamics` are importable, bounded, check-clean Sema modules; dimensions use the native quantities (§5.55).
- Uncertainty/evidence/assumptions survive composition, and uncertain values require an explicit accept/abstain match.
- Model activation rejects unvalidated candidates.

### M2 — Working pilot

- The static baseline records silent forecast failures after the hidden regime shift.
- Parameter-only adaptation is attempted before structural switching and is rejected on validation evidence.
- The complete runtime detects the shift, contracts its horizon, abstains, validates and activates the structural candidate, and restores a usable horizon.
- Every consequential transition has a typed audit record.

### M3 — Independent evidence

- `sema check pilot` has no warnings.
- `SEMA_STRICT=1 sema run pilot` succeeds in tree and bytecode VM modes with equivalent report fields.
- `sema assure pilot --grade silver` passes behavioral contracts.
- The SciPy 1.17.1 oracle agrees within declared tolerances on trajectories, residual ordering, detection, selected model family, and horizon-policy outcomes.
- Compiler/runtime changes pass their focused Rust tests, build without warnings, and keep grammar drift clean.

### M4 — Live showcase

- Each visual frame is produced by one in-process Sema call from an opaque causal prefix; `causal_prefix_samples == step + 1`.
- Candidate fitting remains absent until its training and held-out validation transitions have arrived.
- The activation tick stays abstained until the first post-activation residual restores policy support.
- Native, local-web, and `.rrd` modes consume the same versioned frame schema.
- Oracle-only truth, runtime-visible evidence, guaranteed and speculative forecast segments, and non-statistical visual uncertainty are labeled separately.
- Pure-dynamics and autonomous-vehicle tabs switch presentation without changing or recomputing the canonical frame.
- The live assurance gate reproduces detection 20, adaptation 26, recovery 27, parameter rejection, structural activation, and final eight-step reliable horizon.


## Change log

- 2026-07-14: specification audited against the current Sema language, scientific conformance matrix, RK45 implementation, standard library, and worked examples. Decisions G1–G8 recorded before implementation.
- 2026-07-14: public `ode_rk45` spelling removed after API review. D134 records the generic `ode(..., params, method)` cutover; the method selector is final, `"rk45"` is the first supported implementation, and unsupported methods fail typed.
- 2026-07-14: modular pilot, bounded durable `execute_pilot` circuit, silver behavioral assurance, and pinned NumPy 2.4.6/SciPy 1.17.1 end-to-end differential oracle implemented.
- 2026-07-14: added a causal per-tick Sema API plus an in-process, cross-platform Rerun showcase. Recorded mode emitted 41 canonical frames into a portable `.rrd`; native launch exited successfully; and the local web viewer rendered toggleable pure-dynamics and procedural-vehicle modes beside synchronized residual, horizon/policy, epistemic-status, and audit views. Silver assurance passes 4/4 behavioral tests.
