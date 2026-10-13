---
title: "robotics-cell"
description: "Offline planning telemetry. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 43
---

> Offline planning telemetry. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **gold**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/robotics-cell/README.md) before running.

## Profiles and prerequisites

- **offline-planning-telemetry**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/robotics-cell/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/robotics-cell/src/main.sema), lines 1–80 of 172. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
from robotics_cell.domain import FaultEvent, FaultKind, JointVector, MotionPlan, Pose, RobotState, TelemetryFrame, WorkOrder, is_bin_id, plan_duration_budget, resolve_bin_pose
from robotics_cell.interop import trapezoid_profile
from robotics_cell.planner import build_nominal_plan, detect_fault, distance_between
from robotics_cell.policies import OfflinePlanning
from std.json import encode as encode_json

import math

assure gold

pub def parse_robot_state(label: str) -> RobotState !{}:
    states = {"idle": RobotState.idle, "moving": RobotState.moving, "gripping": RobotState.gripping, "blocked": RobotState.blocked, "faulted": RobotState.faulted, "safe_stopped": RobotState.safe_stopped}
    ensure label in states
    return states[label]

struct TelemetryRow:
    order_id: str where len(value) > 0
    epoch_us: i64 where value >= 0
    x_mm: f64
    y_mm: f64
    z_mm: f64
    roll_rad: f64
    pitch_rad: f64
    yaw_rad: f64
    values_rad: list[f64] where len(value) == 6
    gripper_force_n: f32 where value >= 0.0
    vibration_rms: f32 where value >= 0.0
    state: RobotState coerce by parse_robot_state

pub struct OrderObservation:
    order_id: str
    frame: TelemetryFrame

pub struct InputEvidence:
    path: str
    sha256: str

pub struct OfflineOrderAnalysis:
    order: WorkOrder
    plan: MotionPlan
    frames: int
    faults: list[FaultEvent]
    final_state: RobotState
    timed_out: bool
    observed_idle: bool
    hardware_executed: bool
    nominal_profile: list[f64]
    nominal_duration_ms: int
    latency_budget_ms: int
    budget_feasible: bool
    elapsed_us: i64
    latency_budget_us: i64

pub struct OfflineAnalysis:
    profile: str
    orders_sources: list[InputEvidence]
    telemetry_sources: list[InputEvidence]
    analyses: list[OfflineOrderAnalysis]

pub def discover_input_files(input_dir: str) -> list[str] !{fs.read}:
    require path.is_relative_to(input_dir, "config") and not path.contains_parent_ref(input_dir)
    require fs.is_dir(input_dir)
    mut files: list[str] = []
    for name in sorted(fs.list(input_dir)):
        ensure not path.contains_parent_ref(name) and "/" not in name and "\\" not in name
        if not name.endswith(".json"):
            continue
        input_path = f"{input_dir}/{name}"
        ensure fs.is_file(input_path)
        files.append(input_path)
    ensure len(files) > 0
    return files

pub def read_work_orders(input_path: str) -> Result[list[WorkOrder], ContractViolation] !{fs.read}:
    require path.is_relative_to(input_path, "config") and not path.contains_parent_ref(input_path)
    raw_orders = json.read(input_path)
    ensure domain_of(raw_orders) == "list"
    mut orders: list[WorkOrder] = []
    for raw in raw_orders:
        ensure domain_of(raw) == "dict"
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/robotics-cell) contains 10 admitted source files and 37 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `assurance`
- `domain`
- `interop`
- `main`
- `models`
- `monitors`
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
- `planner`
- `policies`
- `protocols`
- `supervision`
