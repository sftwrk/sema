---
title: "biological-computer"
description: "Headless implementation. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 15
---

> Headless implementation. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/biological-computer/README.md) before running.

## Profiles and prerequisites

- **headless-implementation**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/biological-computer/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/biological-computer/src/main.sema), lines 1–80 of 104. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Real-time multiscale glucose-stimulated insulin secretion: organism ⇄ islet, closed loop.

    sema run .                                  headless validation run (prints a summary)
    sema run . -- --live [--port 8790]          live model server (README.md)
    sema run . -- --calibrate-wave 30.0         wave speed at mean g = 30 pS → data/calibration/
    sema run . -- --calibrate-dose              single-cell dose-response → data/calibration/
    sema run . -- --calibrate-state             equilibrated cell states per ξ at G* and 11.1 mM → data/calibration/
"""

import clock
from std.json import encode as encode_json
from biological_computer.calibration import calibrate_wave, calibrate_dose_response, calibrate_state
from biological_computer.organism import fixed_point
from biological_computer.beta_cell import G_REF_MM
from biological_computer.units_and_sources import MG_DL_PER_MM
from biological_computer.server import serve_live, build_model_calibrated, control, observe
from biological_computer.levels import couple, step_synchronously
import physics
import fs

assure silver

pub HEADLESS_PRE_S = 60       # simulated seconds at the fasting fixed point before the glucose step
pub HEADLESS_POST_S = 300     # simulated seconds after the step to 11.1 mM (first burst + plateau)


args IsletCli:
    live: bool = flag("--live")
    port: int = option("--port", default=8790)
    calibrate_wave_g: float = option("--calibrate-wave", default=0.0)
    calibrate_dose: bool = flag("--calibrate-dose")
    calibrate_state: bool = flag("--calibrate-state")
    decode_file: str = option("--decode-file", default="")


def headless() -> dict !{clock.read, fs.read, observe.record, ffi.call}:
    """Validation run: startup checks, then the closed loop at islet focus stepped synchronously
    (deterministic): HEADLESS_SIM_S at the fasting fixed point, a glucose step to 11.1 mM, another
    HEADLESS_SIM_S, then the conservation ledger. Real-time running is the live server's job."""
    m = build_model_calibrated()
    print(f"built geometry + engines in {m['build_ms']:.0f} ms")
    t0 = clock.mono_ms()
    couple(m, 0.0, 0.0)
    step_synchronously(m, HEADLESS_PRE_S)
    isr_before = m["coupler"]["isr_mol_s"]
    control(m, {"action": "intervene", "id": "glucose_step", "value": 11.1})
    mut trace = []
    for k in range(HEADLESS_POST_S // 30):
        step_synchronously(m, 30)
        trace.append({"t_s": HEADLESS_PRE_S + 30 * (k + 1), "isr_amol_s": m["coupler"]["isr_mol_s"] * 1.0e18, "mean_c_um": m["islet"]["net"].read("c").mean(), "plasma_g_mm": m["organism"].read("g")[0] / 18.0, "plasma_i_pm": m["organism"].read("i")[0] * 6.0})
    wall = (clock.mono_ms() - t0) / 1000.0
    mut obs = {}
    expect o = observe(m):
        obs = o
    except ContractViolation as v:
        print("conservation check failed:", encode_json(m["coupler"].get("last_release_check", {})))
        ensure false
    return {"observe": obs, "wall_s": wall, "sim_s": HEADLESS_PRE_S + HEADLESS_POST_S, "isr_before_amol_s": isr_before * 1.0e18, "trace": trace}


def all_pass(checks: dict) -> bool !{}:
    mut ok = true
    for k in checks.keys():
        v = checks[k]
        if v.contains("pass"):
            ok = ok and v["pass"]
        else:
            ok = ok and all_pass(v)
    return ok


def main() -> any !{clock.read, fs.read, fs.write, net.listen, observe.record, ffi.call}:
    if IsletCli.decode_file != "":
        frames = physics.decode(fs.read_bytes(IsletCli.decode_file))
        print(encode_json([{"kind": f["kind"], "stream_id": f["meta"].get("stream_id"), "count": f["count"], "t_s": f["t"]} for f in frames]))
        return 0
    if IsletCli.calibrate_wave_g > 0.0:
        print(encode_json(calibrate_wave(IsletCli.calibrate_wave_g)))
        return 0
    if IsletCli.calibrate_dose:
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/biological-computer) contains 18 admitted source files and 15 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `atomic`
- `beta_cell`
- `calibration`
- `cell`
- `coupling`
- `interventions`
- `islet`
- `ledger`
- `levels`
- `main`
- `molecular`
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
- `organism`
- `server`
- `units_and_sources`
- `validation`
