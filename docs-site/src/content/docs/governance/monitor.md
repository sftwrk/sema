---
title: Monitors & Drift
description: Native distribution tracking in Sema — monitor declarations, conformal-martingale drift detection with anytime-valid bounds, and on-drifted reactions.
---

A `monitor` watches the *distribution* of a function's outputs over time and answers
one question with statistical honesty: **has this stream shifted from what it was
calibrated on?** When it has, the monitor's `on drifted:` block runs. This is the
construct that keeps calibrated guarantees — every `~=` similarity branch and
`semantics()` check — truthful in production, because a calibrated certificate is
only honest while the deployment distribution matches calibration.

Monitors are Sema's answer to silent model degradation: a model that starts drifting
does not quietly return worse answers, it *trips a monitor* that the language sees.

## Why drift detection is in the language

A calibrated `semantics()` guard gives you a `statistical(α)` guarantee — a bounded
false-verdict rate *under exchangeability*, i.e. as long as production data looks
like the calibration data. That assumption erodes over time: prompts shift, the model
provider updates a checkpoint, the domain moves. Nothing in a conventional stack
notices. In Sema the [gradual guarantee lattice](/neurosymbolic/verification/) makes
this explicit: **a `statistical(α)` obligation requires an active monitor on its
input stream, or it decays to `best_effort` at the type level.** The `monitor`
construct is what discharges that obligation.

## Syntax

**Non-runnable sketch.** Monitor shape sketch, not runnable: summarize, its captured output fields and writer_large belong to the application. This is not a complete model or calibration configuration.

```text
monitor summary_drift on summarize:
    capture  topics, sentiment, result.embedding      # channels
    test     conformal_martingale(alpha=0.01)
    on drifted:
        degrade(summarize, to=writer_large)
        alert("summaries drifting")
    on undecided: log.debug("insufficient evidence")
```

A `monitor` is a **declaration** that attaches to a callable's output stream (`on
summarize`). It has three parts:

- **`capture`** — the *channels* to track, evaluated per observation in the call's
  scope with `result` bound. Numbers score directly, embeddings by distance to the
  channel's running centroid, non-numeric lists by length; a struct/dict channel is
  a typed `MonitorError`, and a `None` channel makes the observation undecided.
  Each channel runs its own martingale at `alpha/k`.
- **`test`** — `conformal_martingale(alpha=…)` with a float literal in `(0, 0.5]`
  (default `0.01`); it is the only test. There is no `baseline` clause — the
  martingale scores against the stream's own history.
- **`on drifted:` / `on undecided:`** — the reactions (no other `on` clause exists).

### Capture channel resolution

Capture expressions resolve in the monitored call's scope: parameter names,
`result`, and field paths under either. A **bare name that is a field of a struct
result abbreviates `result.<name>`**; if that name is *also* bound at the call
(parameter, local, module name, builtin) the monitor raises `MonitorError` asking for
`result.<name>`. A struct-returning target needs a `capture`. From the verified
`robotics-cell` corpus:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/robotics-cell/src/monitors.sema`](https://github.com/Xpitfire/sema/blob/main/examples/robotics-cell/src/monitors.sema#L24-L28); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
monitor recovery_plan_drift on propose_recovery:
    capture summary.embedding, safe_steps, requires_operator
    test conformal_martingale(alpha=0.01)
    on drifted: alert("recovery procedure drafts drifted")
    on undecided: log.debug("recovery monitor undecided")
```

## Conformal test martingales: anytime-valid honesty

The heart of the construct is *how* it decides. A naïve approach — run a fixed-sample
statistical test repeatedly on a stream — is statistically dishonest: repeated tests
eventually false-alarm no matter how stable the stream. Sema uses an **anytime-valid**
test instead: a conformal test martingale (a power martingale over randomized
conformal p-values computed against the stream's *own history* — no external
calibration set required). It bounds the false-alarm probability at ≤ α over an
*unbounded* horizon.

- Each monitored output is scored into a conformal p-value.
- The martingale accumulates evidence; when it crosses the Ville threshold `1/alpha`
  (from `test conformal_martingale(alpha=…)`), `on drifted:` runs.
- An unscoreable observation runs `on undecided:`.
- A **stable stream does not raise a false alarm** — under the null, the p-values are
  uniform, so the martingale does not drift.

Verdicts are three-valued — `{conforming, drifted, undecided}` — for honesty: the
monitor never pretends to a conclusion the evidence does not support. The drift
verdict is journaled as `monitor.drift`.

:::caution[Prior vs armed runtime null — burn-in]
The compile/test-time artifact is a **prior**, not the armed runtime null: the
verification harness samples the generative component and stores versioned, mergeable
sketch profiles (t-digest / count-min / centroids — never raw samples). **Production
burn-in** promotes that compiled prior into the runtime null. *Before* burn-in a
mismatch can only *warn* about deployment drift — it cannot honestly trigger
`degrade` or `heal`, because the null is not yet armed.
:::

## Reacting to drift

The `on drifted:` block is ordinary handler code, plus two governed actions:

### `degrade(site, to=model)` — swap a model at a `simulate` site

`degrade` is a *typed runtime action*, not an ad-hoc callback. It atomically and
journal-visibly swaps the model binding used by the named [`simulate`](/neurosymbolic/simulate/)
site — scoped to the enclosing container/process — until the site's monitors report
`conforming` after burn-in, or a human operator resets the binding (an audited
action). The target must be a compatible-role pinned model, and the site's
[policy envelope](/governance/policy/) must admit `model.load` for it. `degrade`
targets **only** model-backed sites.

### Deterministic reactions are events

For anything that is not a model swap — a safe stop, a mode change, a shutdown —
emit an [event](/governance/events/). The `robotics-cell` monitor raises an alarm on
a drift verdict, while the deterministic hardware reaction to a faulted frame is the
`CellFaultDetected` event that synchronous live execution emits:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/robotics-cell/src/monitors.sema`](https://github.com/Xpitfire/sema/blob/main/examples/robotics-cell/src/monitors.sema#L5-L16); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
monitor telemetry_fault_drift on detect_fault:
    # Physical channels remain geometry, never a model embedding of a Pose.
    # The optional structured fault is projected to its observed presence.
    capture frame.pose.x_mm, frame.pose.y_mm, frame.pose.z_mm, frame.pose.roll_rad, frame.pose.pitch_rad, frame.pose.yaw_rad, frame.gripper_force_n, frame.vibration_rms, result != None
    test conformal_martingale(alpha=0.005)
    on drifted:
        # A drift verdict is a statement about the telemetry distribution, not
        # about one frame, so it raises an alarm. The deterministic reaction to
        # a faulted frame is the CellFaultDetected event synchronous live execution emits.
        alert("robot telemetry distribution drifted")
    on undecided:
        log.debug("telemetry fault monitor undecided")
```

## Derived monitors for decision sites

Requiring a hand-written `monitor` for *every* calibrated `~=` branch and
`semantics()` guard would be a tax that pushes authors toward `best_effort` — exactly
the silent degradation the lattice exists to prevent. So the compiler **auto-derives**
an input monitor for any calibrated decision site not covered by an explicit
declaration.

Derived monitors are **shared by judge identity**: all sites keyed on the same
`(judge hash, calibration set)` pair feed one aggregated monitor, because the
exchangeability assumption they guard is the same assumption. The monitor population
therefore grows with distinct judge+calibration pairs, not with syntactic sites. Each
derived monitor is the same O(1)-per-observation mergeable sketch as a declared one
and is charged to the module's sketch-memory budget. There is no `sema doctor`
command or shipped per-monitor CPU/memory report; inspect actual observation
and debug records without treating them as a performance measurement. An explicit `monitor` on the same stream overrides and absorbs the derived
one.

:::note
Aggregation is deliberately conservative: a shared monitor that alarms decays *all*
sites on that judge+calibration pair. Per-site re-validation is an explicit-declaration
upgrade path, not a default.
:::

## `monitor` vs `event` vs `collector`

These three are complementary and easy to confuse:

| Construct | Question it answers | May drive control flow? |
| --- | --- | --- |
| `monitor` | "Has this stream's distribution shifted?" | Via `on drifted:` reactions |
| [`event`](/governance/events/) | "This typed thing happened — react." | Yes, deliveries do work |
| [`collector`](/governance/collectors/) | "Record this value for later." | No — never |

A monitor is **not** the event system — it computes anytime-valid statistics and
yields three-valued verdicts. But a monitor may *attach to* an event stream
(`monitor X on <EventType>:`) as a capture source, and its `on drifted:` may emit an
event.

## Failure modes

- **Reference profile too small** → `undecided` verdicts, surfaced amber at compile
  time.
- **Embedding-model drift (monitor-on-the-monitor)** → judge-identity pinning makes a
  judge change a *build event*, not silent decay.
- **A `degrade` target that is not a compatible pinned model, or a policy without
  `model.load`** → rejected; the swap does not happen silently.
- **A calibrated site the compiler cannot cover with a derived monitor** → decays to
  `best_effort` with a diagnostic naming the missing monitor.

## How it's checked

- `sema check <project>` validates channel types, capture resolution, and
  monitor-or-decay coverage of calibrated sites.
- `sema assure <project>` exercises the generative component the monitor watches.
- Drift verdicts are journaled (`monitor.drift`), so replay reproduces exactly when a
  stream drifted.

## See also

- [Verification](/neurosymbolic/verification/) — the gradual guarantee lattice and
  `statistical(α)` obligations.
- [Collectors & Taps](/governance/collectors/) — the non-interfering telemetry channel.
- [Supervise & Heal](/governance/supervise/) — `monitors.conforming_after_burnin` as
  a heal gate.
- [Events](/governance/events/) — deterministic reactions to drift.
