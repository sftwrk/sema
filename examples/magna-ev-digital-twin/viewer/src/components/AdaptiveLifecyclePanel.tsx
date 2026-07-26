import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { CircuitFrameApiError, setRegimeSweep } from "../api";
import type { DynamicsFrame, EquationDefinition, EquationPhase, LiveStatus, ResidualHistory } from "../types";

interface Sample {
  sequence: number;
  residual: number;
  score: number;
}

/**
 * The five states the lifecycle actually occupies. Each one is read off live backend state, never
 * off a timer: `observing` and `suspected` come from the residual detector, `shifted` from its
 * declared trip, `validated` from the selection gate's verdict and `activated` from the model the
 * frame was integrated with.
 */
const LIFECYCLE = [
  { id: "observing", label: "Observing", detail: "residual sits inside the declared baseline" },
  { id: "suspected", label: "Suspected", detail: "score over threshold, consecutive dwell not met" },
  { id: "shifted", label: "Shifted", detail: "detector declares the regime changed" },
  { id: "validated", label: "Validated", detail: "candidate cleared every selection-gate condition" },
  { id: "activated", label: "Activated", detail: "the frame is integrated with the candidate" },
];

const PHASE_LABELS: Record<EquationPhase, string> = {
  per_step: "contributing",
  sampled: "solved at startup",
  on_demand: "dormant",
};

const PHASE_DETAIL: Record<EquationPhase, string> = {
  per_step: "evaluated inside the 20 Hz step that produced the frame on screen",
  sampled: "solved once at startup; every step reads the result",
  on_demand: "only evaluated when an endpoint asks for it, not by the frame",
};

function seedSamples(history: ResidualHistory) {
  const first = history.last_sequence - history.residual.length + 1;
  return history.residual.map((residual, index) => ({ sequence: first + index, residual, score: history.score[index] ?? 0 }));
}

function GateRow({ label, detail, value, pass }: { label: string; detail: string; value: string; pass: boolean }) {
  return (
    <div className={pass ? "al-gate-row pass" : "al-gate-row fail"}>
      <i aria-hidden="true">{pass ? "✓" : "✕"}</i>
      <span>{label}<small>{detail}</small></span>
      <strong>{value}</strong>
    </div>
  );
}

interface AdaptiveLifecycleProps {
  status: LiveStatus;
  frame: DynamicsFrame | null;
  running: boolean;
  /** Start the 20 Hz loop, because the ramp below is consumed by ordinary steps and nothing else. */
  onRunLoop: () => void;
  onResetTwin: () => Promise<LiveStatus | null>;
}

export function AdaptiveLifecyclePanel({ status, frame, running, onRunLoop, onResetTwin }: AdaptiveLifecycleProps) {
  const queryClient = useQueryClient();
  const history = status.residual_history;
  const detector = status.detector;
  const adaptation = status.adaptation;
  const rom = status.surrogates;
  const live = status.frame && (!frame || status.frame.sequence > frame.sequence) ? status.frame : frame;

  const [samples, setSamples] = useState(() => seedSamples(history));
  const [activatedAt, setActivatedAt] = useState(history.activated_at_sequence);
  const [seen, setSeen] = useState(history.count);
  const [sweep, setSweep] = useState(status.sweep);
  const [armedAt, setArmedAt] = useState<number | null>(status.sweep.active ? status.sequence - status.sweep.step_index : null);
  const [stalled, setStalled] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const lastSequence = useRef(history.last_sequence);
  const sequenceRef = useRef(status.sequence);
  sequenceRef.current = status.sequence;

  useEffect(() => {
    if (!live || live.sequence === lastSequence.current) return;
    const rewound = live.sequence < lastSequence.current;
    lastSequence.current = live.sequence;
    const sample = { sequence: live.sequence, residual: live.aero_residual_fraction, score: adaptation.detector_score };
    setSamples((current) => (rewound ? [sample] : [...current.slice(1 - history.capacity), sample]));
    setSeen((current) => (rewound ? 1 : current + 1));
    if (rewound) setActivatedAt(0);
    if (adaptation.activated) setActivatedAt(live.sequence);
  }, [live, adaptation.detector_score, adaptation.activated, history.capacity]);

  const stepsDone = armedAt === null ? 0 : Math.max(0, Math.min(sweep.total_steps, status.sequence - armedAt));
  const sweepActive = armedAt !== null && stepsDone < sweep.total_steps;

  useEffect(() => {
    if (armedAt !== null && stepsDone >= sweep.total_steps) setArmedAt(null);
  }, [armedAt, stepsDone, sweep.total_steps]);

  // The ramp is consumed by ordinary steps, so the demonstration only advances while the drive loop
  // runs. The panel deliberately does not step on its own: that would make Pause meaningless and
  // desync App's frame state. It says the loop is paused instead.
  useEffect(() => {
    if (!sweepActive) {
      setStalled(false);
      return;
    }
    setStalled(false);
    const timer = window.setTimeout(() => setStalled(true), 600);
    return () => window.clearTimeout(timer);
  }, [sweepActive, status.sequence]);

  const changeSweep = useCallback(async (action: "start" | "stop", restart: boolean, atSequence?: number) => {
    setBusy(true);
    setNotice(null);
    try {
      const state = await setRegimeSweep(action, restart);
      setSweep(state.sweep);
      setArmedAt(state.sweep.active ? atSequence ?? sequenceRef.current : null);
      if (restart) {
        setSamples([]);
        setActivatedAt(0);
        setSeen(0);
      }
      queryClient.setQueryData<LiveStatus>(["circuitframe-status"], (previous) => previous && {
        ...previous,
        adaptation: state.adaptation,
        model_id: state.model_id,
        detector: state.detector,
        residual_history: state.residual_history,
        sweep: state.sweep,
      });
      return true;
    } catch (error) {
      setNotice(error instanceof CircuitFrameApiError ? `${error.code}: ${error.message}` : "The regime sweep request failed.");
      return false;
    } finally {
      setBusy(false);
    }
  }, [queryClient]);

  // Arming alone changes nothing visible: the ramp is consumed by ordinary steps, so a paused loop
  // leaves it holding at step 0. Arming therefore starts the loop as well. A loop already running
  // under manual control is left exactly as the user set it.
  const arm = async (restart: boolean) => {
    if (await changeSweep("start", restart) && !running) onRunLoop();
  };

  // The way out of an out-of-envelope operating point, in one action.
  const resetAndArm = async () => {
    setBusy(true);
    const next = await onResetTwin();
    if (!next) {
      setBusy(false);
      return;
    }
    if (await changeSweep("start", true, next.sequence)) onRunLoop();
  };

  // The trip is declared on the detector score; this is the residual that produces it, so the
  // sparkline and the threshold line share one axis instead of being two unrelated numbers.
  const tripResidual = detector.baseline_mean + detector.threshold * detector.baseline_scale;
  // The 20 Hz merge in App carries `adaptation` but not `detector`, so everything that moves is read
  // from the adaptation summary or recomputed from the ring. Only the detector's fixed configuration
  // — threshold, baseline, dwell — is taken from the status snapshot, and that never changes.
  const regime = adaptation.regime;
  const score = adaptation.detector_score;
  const consecutive = useMemo(() => {
    let run = 0;
    for (let index = samples.length - 1; index >= 0 && samples[index].score >= detector.threshold; index -= 1) run += 1;
    return Math.min(detector.required_consecutive, run);
  }, [samples, detector.threshold, detector.required_consecutive]);
  const spark = useMemo(() => {
    const peak = Math.max(tripResidual * 1.3, ...samples.map((sample) => sample.residual));
    const points = samples.map((sample, index) => `${samples.length < 2 ? 0 : (index / (samples.length - 1)) * 100},${(1 - sample.residual / peak) * 100}`).join(" ");
    const switchIndex = samples.findIndex((sample) => sample.sequence === activatedAt);
    return {
      peak,
      points,
      tripY: (1 - tripResidual / peak) * 100,
      switchX: switchIndex < 0 || samples.length < 2 ? null : (switchIndex / (samples.length - 1)) * 100,
    };
  }, [samples, tripResidual, activatedAt]);

  const activeModelId = live?.state.model_id ?? status.model_id;
  const switched = activeModelId === rom.candidate.id;
  const improvement = rom.holdout.active_validation_error > 0 ? (rom.holdout.active_validation_error - rom.holdout.candidate_validation_error) / rom.holdout.active_validation_error : 0;
  const sideslipDeg = ((live?.sideslip_rad ?? 0) * 180) / Math.PI;
  const validated = adaptation.validation_status === "passed_reduced_analytic";
  const reached = switched ? 4 : validated ? 3 : regime === "shifted" ? 2 : regime === "suspected" ? 1 : 0;
  // The candidate can only be activated inside its declared validity region, so say that before the
  // demonstration runs rather than letting it trip the detector and then silently refuse to switch.
  const roadSpeed = live?.state.speed_mps ?? 0;
  const insideEnvelope = roadSpeed <= sweep.envelope_max_speed_mps && Math.abs(sideslipDeg) <= sweep.envelope_max_sideslip_deg;

  const gate = [
    { label: "Detector tripped", detail: `${detector.required_consecutive} consecutive steps with score ≥ ${detector.threshold.toFixed(2)}`, value: `${consecutive}/${detector.required_consecutive}`, pass: regime === "shifted" },
    { label: "Validation improvement ≥ 25%", detail: "candidate held-out error against the active model's", value: `${(improvement * 100).toFixed(1)}%`, pass: improvement >= 0.25 },
    { label: "Validation error ≤ 4%", detail: "candidate against held-out panel-solve stations", value: `${(rom.holdout.candidate_validation_error * 100).toFixed(2)}%`, pass: rom.holdout.candidate_validation_error <= 0.04 },
    { label: "Invariant violations = 0", detail: "structural invariants checked on the candidate", value: `${rom.holdout.invariant_violations}`, pass: rom.holdout.invariant_violations === 0 },
    { label: "Dwell ≥ 12 steps", detail: "declared minimum before a structural switch commits", value: `${adaptation.dwell_steps}`, pass: adaptation.dwell_steps >= 12 },
    { label: "Inside declared envelope", detail: `speed ≤ ${sweep.envelope_max_speed_mps.toFixed(0)} m/s and |β| ≤ ${sweep.envelope_max_sideslip_deg.toFixed(0)}°`, value: `${roadSpeed.toFixed(1)} m/s · ${sideslipDeg.toFixed(1)}°`, pass: insideEnvelope },
  ];

  return (
    <section className="inspector-section al-panel">
      <div className="section-heading">
        <h3>Adaptive lifecycle</h3>
        <span className={switched ? "status-pill valid" : regime === "shifted" ? "status-pill warn" : "status-pill"}>{regime}</span>
      </div>
      <p className="al-explainer">
        Two reduced-order drag models are least-squares fitted to the same 240-panel solve at startup:
        <b> {rom.active.id}</b> over ±{rom.active.fit_max_yaw_deg.toFixed(0)}° of apparent-wind sideslip and
        <b> {rom.candidate.id}</b> over ±{rom.candidate.fit_max_yaw_deg.toFixed(0)}°. Every step the residual below measures how far the
        model in use has drifted from the panel solve it was fitted to, as a fraction of the solved Cd. It becomes decisive when that
        residual stays above {(tripResidual * 100).toFixed(1)}% for {detector.required_consecutive} steps in a row — the declared trip — and the wider
        model then has to pass the gate below before anything changes. When it switches, the drag, lift, side force and yaw moment the
        vehicle integrates come from the wider fit instead; the panel solve itself never changes.
      </p>

      <div className="al-lifecycle">
        {LIFECYCLE.map((state, index) => (
          <div key={state.id} className={index < reached ? "al-step done" : index === reached ? "al-step current" : "al-step"}>
            <i>{index + 1}</i>
            <span>{state.label}<small>{state.detail}</small></span>
          </div>
        ))}
      </div>

      <div className="al-spark-wrap">
        <div className="al-spark-head">
          <span>Residual vs solved Cd</span>
          <strong>{((live?.aero_residual_fraction ?? 0) * 100).toFixed(2)}%</strong>
          <em>score {score.toFixed(2)} / {detector.threshold.toFixed(2)}</em>
        </div>
        {samples.length > 1 ? (
          <svg className="al-spark" viewBox="0 0 100 100" preserveAspectRatio="none" role="img" aria-label={`Residual history, ${samples.length} samples, trip line at ${(tripResidual * 100).toFixed(1)} percent`}>
            <line className="al-spark-trip" x1="0" y1={spark.tripY} x2="100" y2={spark.tripY} vectorEffect="non-scaling-stroke" />
            {spark.switchX !== null && <line className="al-spark-switch" x1={spark.switchX} y1="0" x2={spark.switchX} y2="100" vectorEffect="non-scaling-stroke" />}
            <polyline className="al-spark-line" points={spark.points} vectorEffect="non-scaling-stroke" />
          </svg>
        ) : (
          <p className="reason">No residual samples yet. Run the drive loop, or start the demonstration below, and this fills at 20 Hz.</p>
        )}
        <div className="al-spark-legend">
          <span className="al-key-line">residual</span>
          <span className="al-key-trip">trip {(tripResidual * 100).toFixed(1)}%</span>
          {activatedAt > 0 && <span className="al-key-switch">switched at step {activatedAt}</span>}
          <span>{samples.length}/{history.capacity} samples · {seen} seen</span>
        </div>
      </div>

      <div className="surrogate-grid">
        <div className={switched ? "surrogate-card stale" : "surrogate-card"}>
          <span>{switched ? "SUPERSEDED" : "ACTIVE"}</span>
          <strong>{rom.active.id}</strong>
          <small>fitted ±{rom.active.fit_max_yaw_deg.toFixed(0)}° · {rom.active.fit_nodes} nodes · fit RMS Cd {rom.active.fit_rms_cd.toFixed(5)}</small>
          <b>{(rom.holdout.active_validation_error * 100).toFixed(1)}%</b>
          <em>held-out error · {(rom.holdout.active_training_error * 100).toFixed(2)}% on training</em>
        </div>
        <div className={switched ? "surrogate-card active" : "surrogate-card"}>
          <span>{switched ? "IN USE" : "CANDIDATE"}</span>
          <strong>{rom.candidate.id}</strong>
          <small>fitted ±{rom.candidate.fit_max_yaw_deg.toFixed(0)}° · {rom.candidate.fit_nodes} nodes · fit RMS Cd {rom.candidate.fit_rms_cd.toFixed(5)}</small>
          <b>{(rom.holdout.candidate_validation_error * 100).toFixed(2)}%</b>
          <em>held-out error · {(rom.holdout.candidate_training_error * 100).toFixed(2)}% on training</em>
        </div>
      </div>

      <div className="al-gate">
        <div className="section-heading"><h4>Selection gate</h4><span>{gate.filter((row) => row.pass).length}/{gate.length}</span></div>
        {gate.map((row) => <GateRow key={row.label} {...row} />)}
        <p className="reason">{adaptation.reason}. Model producing the current frame: <b>{activeModelId}</b>; selected for the next step: <b>{adaptation.selected_model_id}</b>.</p>
      </div>

      <div className="al-sweep">
        <div className="section-heading"><h4>Force a regime shift</h4><span>{sweepActive ? `${stepsDone}/${sweep.total_steps}` : "idle"}</span></div>
        <p className="reason">
          A bounded scripted demonstration, not an autonomous decision. For exactly {sweep.total_steps} ordinary steps the backend takes
          over {sweep.drives.join(" and ")} and aims the apparent-wind sideslip at {sweep.target_sideslip_deg.toFixed(0)}°, ramped from 0°
          over {sweep.ramp_steps} steps and then held — outside {rom.active.id}'s ±{rom.active.fit_max_yaw_deg.toFixed(0)}° fit and inside the
          declared ±35° envelope. It aims the angle rather than fixing a wind, because a fixed crosswind barely moves the apparent angle at
          motorway speed; the wind vector it solves for stays between {sweep.min_wind_mps.toFixed(0)} and {sweep.max_wind_mps.toFixed(0)} m/s.
          The body's own lateral drift adds to the commanded angle, so the achieved β is shown live below rather than assumed. Everything
          after that is the ordinary lifecycle: the detector scores the real residual, the gate evaluates the real held-out errors, and the
          switch commits or it does not.
        </p>
        {sweepActive && (
          <div className="al-sweep-live">
            <div className="al-sweep-bar"><i style={{ width: `${(stepsDone / sweep.total_steps) * 100}%` }} /></div>
            <span>commanded {(live?.controls.wind_mps ?? 0).toFixed(1)} m/s at {(live?.controls.wind_yaw_deg ?? 0).toFixed(1)}° · β {(((live?.sideslip_rad ?? 0) * 180) / Math.PI).toFixed(1)}° · {sweep.total_steps - stepsDone} steps left</span>
          </div>
        )}
        {sweepActive && stalled && <p className="reason">The drive loop is paused, so the ramp is holding at step {stepsDone}. Press Run in the causal rail to continue.</p>}
        <div className="al-sweep-actions">
          {sweepActive
            ? <button className="secondary-action" disabled={busy} onClick={() => void changeSweep("stop", false)}>Stop the demonstration</button>
            : <button className="primary-action" disabled={busy || !insideEnvelope} onClick={() => void arm(switched)}>{busy ? "Arming…" : running ? "Force a regime shift" : "Start the drive loop and force a regime shift"}</button>}
        </div>
        {!insideEnvelope && !sweepActive && (
          <div className="al-envelope-out">
            <p className="reason">
              The operating point is outside the candidate's declared validity region — {roadSpeed.toFixed(1)} m/s at β {sideslipDeg.toFixed(1)}°,
              against a limit of {sweep.envelope_max_speed_mps.toFixed(0)} m/s and ±{sweep.envelope_max_sideslip_deg.toFixed(0)}°. The detector
              would still trip, but the gate would refuse to activate anything out of scope. Brake back inside the region, or take the reset below.
            </p>
            <button className="secondary-action" disabled={busy} onClick={() => void resetAndArm()}>{busy ? "Resetting…" : `Reset the twin to ${sweep.envelope_max_speed_mps.toFixed(0)} m/s and under, then arm`}</button>
            <small>Causal state returns to the immutable configuration revision: speed, distance, state of charge, temperatures, the residual ring and the sequence all go back to their declared initial values. The configuration revision, the panel geometry and both surrogate fits are untouched. The drive loop then restarts under the cruise governor.</small>
          </div>
        )}
        {switched && !sweepActive && <p className="reason">{rom.candidate.id} is already in use, so there is no shift left to detect. The button re-arms the lifecycle at {rom.active.id} and clears the residual ring first, then runs the same ramp; vehicle state, sequence and generation are untouched.</p>}
        {notice && <p className="reason al-error">{notice}</p>}
      </div>

      <section className="truth-note"><strong>Fidelity boundary</strong><p>{status.fidelity.aerodynamics}. Both surrogates are fitted to and scored against that same solve, so the lifecycle proves one reduced model beats another over the declared window — it is not evidence against a governing CFD field or a tunnel.</p></section>
    </section>
  );
}

/**
 * The declared equation set as a live model rather than a list: grouped by the subsystem that owns
 * the body, marked with whether that body ran for the frame on screen, and backed by the residuals
 * the iterative solves actually reported.
 */
export function EquationModelPanel({ status, frame }: { status: LiveStatus; frame: DynamicsFrame | null }) {
  const groups = useMemo(() => {
    const order: EquationPhase[] = ["per_step", "sampled", "on_demand"];
    const byGroup = new Map<string, EquationDefinition[]>();
    for (const equation of status.equations) {
      const bucket = byGroup.get(equation.group);
      if (bucket) bucket.push(equation);
      else byGroup.set(equation.group, [equation]);
    }
    return [...byGroup.entries()]
      .map(([name, rows]) => ({ name, rows: [...rows].sort((a, b) => order.indexOf(a.phase) - order.indexOf(b.phase)), live: rows.filter((row) => row.phase === "per_step").length }))
      .sort((a, b) => b.live - a.live || a.name.localeCompare(b.name));
  }, [status.equations]);

  const contributing = status.equations.filter((equation) => equation.phase === "per_step").length;
  const residuals = [
    { label: "Panel solver", value: frame ? frame.aero_solver_residual.toExponential(2) : null, detail: "linear system residual of the source-panel solve" },
    { label: "Force closure", value: frame ? frame.aero_force_closure_residual.toExponential(2) : null, detail: "integrated surface loads against the reported forces" },
    { label: "d'Alembert Cd", value: frame ? frame.dalembert_residual_cd.toFixed(5) : null, detail: "inviscid drag that a closed body must not carry" },
    { label: "Energy balance", value: frame ? `${(frame.energy_residual_fraction * 100).toExponential(2)}%` : null, detail: "terminal power against the equivalent-circuit solution" },
  ];

  return (
    <section className="inspector-section al-equations">
      <div className="section-heading"><h3>Declared equations</h3><span>{contributing} of {status.equations.length} live</span></div>
      <p className="al-explainer">
        Every body below is pure: same inputs, same result, no hidden state. The ones marked <b>contributing</b> were evaluated inside the
        20 Hz step that produced the frame on screen. The iterative ones do not claim exactness — they publish the residual they converged
        to, and those four numbers are live here.
      </p>
      <div className="al-residuals">
        {residuals.map((row) => (
          <div key={row.label} className="value-row">
            <span>{row.label}<small>{row.detail}</small></span>
            {row.value === null ? <i className="prov-chips prov-missing" title="No frame has been integrated yet">&mdash;</i> : <strong>{row.value}</strong>}
          </div>
        ))}
      </div>
      {groups.map((group) => (
        <div key={group.name} className="al-eq-group">
          <div className="section-heading"><h4>{group.name}</h4><span>{group.live}/{group.rows.length} live</span></div>
          {group.rows.map((equation) => (
            <div key={`${group.name}:${equation.id}:${equation.source}`} className={`al-eq-row ${equation.phase}`} title={PHASE_DETAIL[equation.phase]}>
              <div className="al-eq-head"><b>{equation.source}</b><i className={`al-phase ${equation.phase}`}>{PHASE_LABELS[equation.phase]}</i></div>
              <code>{equation.expression}</code>
              <small>{equation.owner} · {equation.unit}</small>
            </div>
          ))}
        </div>
      ))}
    </section>
  );
}
