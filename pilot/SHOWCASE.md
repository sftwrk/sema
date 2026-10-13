# Sema Epistemic Flight Lab

## Brief

The Epistemic Flight Lab is the presentation surface for Sema's adaptive-differential-dynamics pilot. It turns a mathematically dense result into one live story:

1. Sema advances a bounded nonlinear world and receives noisy observations.
2. A hidden structural forcing enters without being disclosed to the runtime.
3. Residual evidence contracts the reliable prediction horizon, so policy support is withheld.
4. A parameter-only refit fails held-out validation.
5. A different equation family passes validation and invariants, then becomes active.
6. The reliable horizon is restored and execution resumes.

The visual layer is not a prerecorded animation. Python calls the loaded Sema project once per frame through the in-process PyO3 addon. Sema performs the integration, detection, candidate fitting, uncertainty composition, horizon estimation, and policy decision. The host only maps the canonical frame into graphics.

## Why Rerun

[Rerun](https://rerun.io/docs/overview/what-is-rerun) is the selected presentation framework. It already supplies the capabilities this project needs: a polished native viewer, a browser viewer, synchronized 3D/time-series/text views, live streaming, timeline replay, and portable `.rrd` recordings. The pinned `rerun-sdk==0.34.1` package is licensed `MIT OR Apache-2.0`.

This is a better fit than building a bespoke Three.js or Babylon.js interface: those libraries solve rendering, but this project would still own camera controls, synchronized plots, event logs, playback, selection, recording, and cross-platform packaging. Robotics planning and physics platforms such as MoveIt, Webots, or MuJoCo were also rejected for this slice; the benchmark is a dynamical state-space proof, not a claim that a robot or physical plant has been simulated.

The result reuses an open-source observability tool without hiding Sema behind it. Rerun is the lens; Sema remains the runtime.

## Architecture

```mermaid
flowchart LR
    Launcher[run.py] --> Bridge[sema_runtime.py]
    Bridge --> Addon[sema_lang_native / PyO3]
    Addon --> API[pilot.showcase JSON API]
    API --> Live[pilot.live causal runtime]
    Live --> Math[equations + estimation + horizons + policy]
    API --> Frame[canonical frame-v1]
    Frame --> Projection[visualization.py]
    Projection --> Embodiment[embodiment.py procedural vehicle proxy]
    Projection --> Viewer[Rerun native / web / RRD]
```

The API has two operations:

- `showcase.initialize(config_json) -> envelope-v1`
- `showcase.advance(state_json) -> envelope-v1`

Each envelope contains an opaque replay state plus one canonical `frame-v1`. The host returns only that state on the next call. `causal_prefix_samples == step + 1` is checked on both sides of the bridge. Candidate fitting is unavailable until the tick that completes its training and held-out validation windows; no future observation is present in the state.

The activation boundary is explicit. The step-26 residual belongs to the previously active nominal model, while the validated structural model supplies the next forecast. Policy remains abstained until the first post-activation residual arrives at step 27.

## What the viewer encodes

| Surface | Meaning |
| --- | --- |
| Cyan 3D trajectory | Hidden-world Lorenz state emitted by Sema |
| White samples | Noisy observations available to the runtime |
| Colored probe | Current observation, active equation family, decision, and horizon |
| Pure-dynamics tab | Unembodied state-space curve, probe, flow, and forecast |
| Autonomous-vehicle tab | The same causal frame driving an asset-free animated vehicle proxy |
| Green forecast segment | Prefix covered by the current conditional guarantee |
| Amber forecast segment | Computed continuation outside the guaranteed prefix |
| Translucent envelopes | Visual scaling of Sema's decomposed uncertainty values |
| Milestone markers | Oracle shift, runtime detection, and validated activation |
| Residual plot | Static, parameter-only, and complete adaptive-runtime errors |
| Reliability plot | Reliable horizon, scaled uncertainty, and policy-support gate |
| Audit stream | Causal regime, validation, activation, abstention, and recovery records |

The uncertainty geometry is deliberately labeled as a visual mapping, not a statistical confidence region. In vehicle mode it becomes a policy wireframe around the proxy. The proxy is an illustrative embodiment—not robot physics—and oracle-only truth remains separated from runtime-visible evidence in every event record.

## Run it

From `sema/pilot/showcase`:

```bash
uv sync --locked
```

Native cross-platform viewer:

```bash
uv run python run.py
```

Switch live between **MODE // PURE DYNAMICS** and **MODE // AUTONOMOUS VEHICLE** with the tabs above the 3D view. Both consume the same Sema frame; the second tab maps causal position, validated flow, uncertainty, and policy support onto a procedural drone with animated rotors.

Local browser viewer:

```bash
uv run python run.py --viewer web
```

Web mode uses local data port `9877` and viewer port `9090` by default so it can coexist with a native Rerun viewer on `9876`. Override collisions explicitly with `--grpc-port` and `--web-port`; `--no-browser` prints the exact URL.

Portable recording without a UI:

```bash
uv run python run.py \
  --viewer none \
  --output /tmp/sema-adaptive-showcase.rrd \
  --no-sleep
```

The first launch builds and installs `sema_lang_native` into this isolated virtual environment with pinned Maturin. Later launches reuse it. Native and web modes run at 4 causal ticks per second by default; `--hz` changes presentation speed, not simulation time or numerical results.

The web path serves both the viewer and Rerun's data endpoint locally. It does not require a cloud account. See Rerun's [operating modes](https://rerun.io/docs/reference/sdk/operating-modes) and [web embedding options](https://rerun.io/docs/howto/integrations/embed-web) for deployment variants.

## Installed-host acceptance

With a genuinely built `sema-lang-native` installed in the managed Python environment, run the finite in-process consumer against a fresh manifest-admitted pilot root:

```bash
MANAGED_PYTHON pilot/showcase/validate_host.py \
  --pilot-root ISOLATED_ADMITTED_PILOT \
  --showcase-module "$PWD/pilot/showcase/sema_runtime.py"
```

This consumer imports the extension before loading the showcase host, so missing bindings fail instead of triggering its interactive auto-build path. It calls actual `showcase.initialize`/`advance` exports, checks every sequential causal frame and ordered detection/adaptation/recovery, closes in a `finally` block, verifies idempotent close and use-after-close rejection, and rejects malformed state in a second actual session. Each session must have one unique terminal `run.end`, with outcomes `ok` and `error` respectively; repeated close must not mutate their journals. It does not start a viewer or certify Rerun/process lifecycle. The existing independent scientific oracle remains required. Viewer/recording release acceptance separately needs the locked Rerun environment and an owned child process terminated and waited by its supervising harness; never infer that evidence from this finite host script.

## Maintain it

- Scientific state and decisions belong in `src/live.sema`; never compute them in Python.
- JSON schema projection belongs in `src/showcase.sema`; schema changes require a version change and bridge validation update.
- Rerun colors, layout, labels, and visual scaling belong in `showcase/visualization.py`.
- Asset-free vehicle geometry and display-only pose mapping belong in `showcase/embodiment.py`; they must not introduce plant dynamics or policy.
- Process/bootstrap behavior belongs in `showcase/sema_runtime.py` and `showcase/run.py`.
- Keep dependencies exact in `showcase/pyproject.toml` and `showcase/uv.lock`.
- Preserve the causal-prefix assurance in `src/assurance.sema`.

## Honest boundary

This showcase proves the bounded Lorenz structural-regime-shift scenario. It does not claim robot physics, arbitrary equation discovery, causal identification, stiff/DAE/PDE support, real model-generated proposals, or unconditional real-world guarantees. The probe and procedural vehicle are illustrative agents moving through dynamical state space. A future robot or protein-binding demonstration should provide its own validated equations, observation adapter, invariants, and actuation policy while reusing the same frame and viewer architecture.
