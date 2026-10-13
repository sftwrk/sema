# Robotics Cell

The explicit portable `offline-planning-telemetry` profile discovers sorted actual
`.json` files in `config/orders/` and `config/telemetry/`. It admits every work-order
and observation row, resolves the fixed A1–D6 rack geometry, builds nominal motion
plans through the public `build_nominal_plan` API, and analyzes every stored frame
for vibration, gripper slip, and escaped Cartesian bounds. Supplied observations
are synthetic example data, not hardware measurements or driver receipts.

From the repository, run `sema check examples/robotics-cell`,
`SEMA_STRICT=1 sema run examples/robotics-cell`, and
`SEMA_STRICT=1 sema assure examples/robotics-cell --grade gold` after integration.
These commands are acceptance instructions, not a claim that they have passed.
The default main cannot invoke hardware or models: its `OfflinePlanning` policy
permits only config reads and state writes. The explicit deterministic project
setting does not stand in for commissioned hardware or a real recovery model.

`main` returns and writes `state/offline-analysis.json`: `profile`,
`orders_sources` and `telemetry_sources` (sorted `{path, sha256}` records), and
`analyses`. Each analysis includes its actual `order`, `plan`, frame count,
recorded `faults`, terminal `final_state`, `timed_out`, `observed_idle`,
`hardware_executed=false`, `nominal_profile`, `nominal_duration_ms`,
`latency_budget_ms`, `budget_feasible`, `elapsed_us`, and `latency_budget_us`.
Per-file digests replace the old singular digest proposal; no aggregate hash is
misrepresented as the digest of an input file. `analyze_inputs` remains the public
single-file-pair consumer for boundary fixtures; `analyze_files` and
`analyze_discovered` share the same full admission and analysis path as main.

Discovery ignores non-JSON names, rejects matching directories, and requires
nonempty roots under `config`. File order, then row order, controls ingestion.
Order IDs must be unique across all files; every observation must reference an
admitted order and every order must have frames. Recorded epochs must strictly
increase per order across the sorted files; observations are not reordered to
hide a bad timeline. Missing, malformed, empty, wrong-base, duplicate or unknown
input evidence rejects before publication. Changing, adding, removing or renaming
admitted files changes the actual discovery result rather than a fixed manifest.

Text identity fields must be JSON strings. Latency and epoch fields must be exact
signed-64-bit integer scalars before typed parsing; float, fractional, boolean,
and out-of-range values reject. Epochs are nonnegative and latency positive.
Each pose/orientation, force/vibration and each of six joint entries must be an
actual finite numeric scalar, not text or a boolean. This is typed admission,
not joint-limit verification or evidence of physical safety calibration.

Profile times are cumulative. Physical nominal duration uses the final timestamp,
rounded up to milliseconds (at least one millisecond to retain the MotionPlan
invariant), never the sum of timestamps or a budget-clipped value. The near
fixture needs 1000 ms but requests 500 ms, so `budget_feasible=false`. Changing a
budget does not change the physical plan duration. The example's maximum admitted
latency budget remains 30000 ms; no threshold is changed to satisfy lint advice.

Recorded timeout analysis uses `elapsed_us = last.epoch_us - first.epoch_us` and
the bounded latency budget in microseconds. Terminal moving/gripping or a recorded
window strictly over budget means `timed_out=true`. Idle exactly at the deadline
is not late; late idle remains `observed_idle=true` and `timed_out=true`. This
window is file evidence, not a measured actuation deadline or hardware completion.
The fixed 2.4 vibration/1.0 force thresholds and Cartesian bounds are configured
example limits, not evidenced physical calibration.

Telemetry drift captures the six actual pose coordinates, force, vibration and
the presence of a detected fault. It does not request a semantic embedding of
physical geometry or treat a structured fault record as a numeric score.

`run_supervised_order` is a separate live boundary. `execute_order` checks physical
nominal duration before IK or submission, monitors frames synchronously, and
requests hardware safe stop before propagating a detected fault or non-idle
settlement failure. Its admission and settlement decisions are the pure
`physical_duration_admitted` and `settlement_requires_safe_stop` functions, and the
fallback record is `stopped_summary`; tests exercise those directly, while the
hardware call sequence itself has no offline driver and stays external evidence.
Deferred unjoined/cancelled monitoring is not used. Vendor
imports declare interfaces, not checked-in drivers. Actual acceptance still needs
admitted `robot.vendor.motion.inverse_kinematics` and PLC `submit_motion`,
`read_frame`, `safe_torque_off` implementations, a commissioned six-axis cell,
calibrated limits, independently functional hardwired STO/interlocks, and approved
connectivity to `plc.internal:44818`. Live clock/deadline, controller latching,
fault-event delivery, failure/restart and cleanup observations are mandatory
external evidence. Source-level stop requests and stored `safe_stopped` records
are not stop receipts. This lane remains incomplete without those prerequisites.

Model recovery text cannot actuate hardware or bypass interlocks. Maintenance
recovery needs a genuinely configured model and trained operator review. Soft
drift monitors are not hard safety guarantees. `failed_order_replays_fixed()`
stays false: no failed-order replay, canary rollout or stop certification is
invented. The concrete assurance consumers exercise public planning, discovery,
mutation, numeric/text admission, exact deadline/late-idle facts, live admission and
settlement decisions, and main's published result. Because `CellRuntime` grants no
`state/` reads, the release harness, not the program, compares the written
`state/offline-analysis.json` with that result. They do not claim vendor, PLC, IK
or real-model qualification.
