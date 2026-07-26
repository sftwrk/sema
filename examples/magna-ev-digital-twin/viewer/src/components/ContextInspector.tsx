import type { ReactNode } from "react";
import type { CandidatePreview, CircuitAuthoringResult, DynamicsFrame, LiveStatus, SuspensionCorners, ViewMode } from "../types";
import { AdaptiveLifecyclePanel, EquationModelPanel } from "./AdaptiveLifecyclePanel";
import { CircuitAuthoring } from "./CircuitAuthoring";

const CORNERS: Array<[keyof SuspensionCorners, string]> = [["front_left", "Front left"], ["front_right", "Front right"], ["rear_left", "Rear left"], ["rear_right", "Rear right"]];

/** The two axles, each paired with the declared machine and brake set that produce its forces. */
const AXLES: Array<[("front_axle" | "rear_axle"), string, ("front_motor" | "rear_motor"), ("front_brake" | "rear_brake")]> = [
  ["front_axle", "Front axle", "front_motor", "front_brake"],
  ["rear_axle", "Rear axle", "rear_motor", "rear_brake"],
];

/**
 * Backend constraint ids rendered as the component a viewer would recognise, with the tone that
 * says whether the hardware or the road surface is the thing in the way. `brake-torque` is the one
 * that matters: it means the calipers, not the tyres, are setting the deceleration, so from there
 * the stop lengthens with every kilogram added.
 */
const CONSTRAINTS: Record<string, { label: string; tone: "neutral" | "valid" | "warn" | "failed" }> = {
  "motor-torque": { label: "motor torque", tone: "valid" },
  "motor-power": { label: "motor power", tone: "valid" },
  "inverter-power": { label: "inverter power", tone: "valid" },
  "tyre-grip": { label: "tyre grip", tone: "valid" },
  "brake-torque": { label: "brake torque", tone: "failed" },
  released: { label: "brakes off", tone: "neutral" },
  coasting: { label: "coasting", tone: "neutral" },
};
const UNPUBLISHED_CONSTRAINT = { label: "\u2014", tone: "warn" } as const;

interface ContextInspectorProps {
  mode: ViewMode;
  status: LiveStatus;
  frame: DynamicsFrame | null;
  /** How each aerodynamic quantity was obtained, keyed by the tunnel measurement's field names. */
  provenance: Record<string, string> | null;
  selectedId: string | null;
  candidate: CandidatePreview | null;
  candidateBusy: boolean;
  authoring: CircuitAuthoringResult | null;
  authoringBusy: boolean;
  running: boolean;
  onRunLoop: () => void;
  onResetTwin: () => Promise<LiveStatus | null>;
  onCreateCandidate: () => void;
  onCommitCandidate: () => void;
  onExport: () => void;
  onExportGlb: () => void;
  onCompileCircuit: (description: string) => void;
}

/**
 * A measured number formatted for display, or `null` when there is no measurement to format. Every
 * row renders `null` as an em dash: a stand-in zero would read as a reading, and it is not one.
 */
function measured(value: number | null | undefined, digits: number, scale = 1) {
  return value === null || value === undefined ? null : (value * scale).toFixed(digits);
}

function exponential(value: number | null | undefined, digits: number) {
  return value === null || value === undefined ? null : value.toExponential(digits);
}

function ValueRow({ label, value, unit = "" }: { label: string; value: string | number | null; unit?: string }) {
  return <div className="value-row"><span>{label}</span>{value === null ? <i className="prov-chips prov-missing" title="The runtime has not produced this quantity yet">&mdash;</i> : <strong>{value}</strong>}{unit && <em>{unit}</em>}</div>;
}

/**
 * A measured quantity with the backend's own provenance tag. The tag is never synthesised: an
 * untagged quantity renders an em dash so the gap stays visible.
 */
function TaggedRow({ label, value, unit = "", tag }: { label: string; value: string | number | null; unit?: string; tag: string | undefined }) {
  return (
    <div className="value-row tagged-row">
      <span>{label}</span>
      {tag
        ? <i className="prov-chips">{tag.split("+").map((part) => <b key={part}>{part.trim()}</b>)}</i>
        : <i className="prov-chips prov-missing" title="The backend did not tag this quantity">&mdash;</i>}
      {value === null ? <i className="prov-chips prov-missing" title="The runtime has not produced this quantity yet">&mdash;</i> : <strong>{value}</strong>}{unit && <em>{unit}</em>}
    </div>
  );
}

function StatusPill({ children, tone = "neutral" }: { children: ReactNode; tone?: "neutral" | "valid" | "warn" | "failed" }) {
  return <span className={`status-pill ${tone}`}>{children}</span>;
}

export function ContextInspector({ mode, status, frame, provenance, selectedId, candidate, candidateBusy, authoring, authoringBusy, running, onRunLoop, onResetTwin, onCreateCandidate, onCommitCandidate, onCompileCircuit, onExport, onExportGlb }: ContextInspectorProps) {
  const part = status.vehicle.parts.find((item) => item.id === selectedId);
  const net = status.vehicle.nets.find((item) => item.id === selectedId);
  const selected = part ?? net;
  const sourceGate = status.vehicle.source_gate;
  const sourceBinding = status.vehicle.source_bindings.find((item) => item.entity_id === part?.id);
  const sourceRecord = status.vehicle.sources.find((item) => item.id === sourceBinding?.source_record_id);

  if (mode === "Sema") {
    // A runtime started before the lifecycle landed publishes none of this. Say so rather than
    // crashing the tab or drawing an empty chart that looks like a measurement.
    const lifecycleReady = Boolean(status.detector && status.residual_history && status.sweep);
    return (
      <aside className="context-inspector sema-inspector">
        <header><div><span className="eyebrow">SEMA RUNTIME</span><h2>Source → physics</h2></div><StatusPill tone={lifecycleReady ? "valid" : "warn"}>{lifecycleReady ? "LIVE" : "OUT OF DATE"}</StatusPill></header>
        {lifecycleReady ? (
          <>
            <AdaptiveLifecyclePanel status={status} frame={frame} running={running} onRunLoop={onRunLoop} onResetTwin={onResetTwin} />
            <EquationModelPanel status={status} frame={frame} />
          </>
        ) : (
          <section className="inspector-section">
            <div className="section-heading"><h3>Adaptive lifecycle</h3><StatusPill tone="warn">not published</StatusPill></div>
            <p className="reason">This Sema runtime publishes no residual detector, no residual history and no sweep envelope, so there is nothing live to show here. Restart the backend so it re-reads <code>live.sema</code>.</p>
          </section>
        )}
        <section className="inspector-section source-code">
          <h3>Executable Sema</h3>
          {status.source_excerpt && status.source_excerpt.length > 0
            ? <pre>{status.source_excerpt.map((line, index) => <code key={`${index}-${line}`}>{line}{"\n"}</code>)}</pre>
            : <p className="reason">The live runtime publishes the {status.equations.length} declared equations above but no source excerpt; read the model text from the checked-in <code>.sema</code> files or the evidence bundle.</p>}
        </section>
      </aside>
    );
  }

  if (mode === "Structure") {
    const structuralCases = status.vehicle.validation_cases.filter((item) => item.domain === "structure" || item.domain === "crash");
    const mass = status.mass_properties;
    return (
      <aside className="context-inspector">
        <header><div><span className="eyebrow">LOAD PATH + DVP</span><h2>Structure and crash qualification</h2></div><StatusPill tone="warn">external solver required</StatusPill></header>
        <section className="inspector-section">
          <h3>Live reduced reactions</h3>
          <ValueRow label="Front axle" value={measured(frame?.front_axle_normal_force_n, 2, 0.001)} unit="kN" />
          <ValueRow label="Rear axle" value={measured(frame?.rear_axle_normal_force_n, 2, 0.001)} unit="kN" />
          <ValueRow label="Longitudinal accel." value={measured(frame?.state.acceleration_mps2, 3)} unit="m/s²" />
          <ValueRow label="Lateral accel." value={measured(frame?.state.lateral_acceleration_mps2, 3)} unit="m/s²" />
          <ValueRow label="Lift" value={measured(frame?.lift_force_n, 1)} unit="N" />
          <ValueRow label="Tire utilization" value={measured(frame?.tire_utilization_fraction, 1, 100)} unit="%" />
        </section>
        <section className="inspector-section">
          <div className="section-heading"><h3>Derived mass budget</h3><StatusPill>{mass.total_mass_kg.toFixed(1)} kg</StatusPill></div>
          <ValueRow label="Front axle share" value={(mass.front_mass_fraction * 100).toFixed(2)} unit="%" />
          <ValueRow label="Front axle load" value={(mass.total_mass_kg * mass.front_mass_fraction).toFixed(1)} unit="kg" />
          <ValueRow label="Rear axle load" value={(mass.total_mass_kg * (1 - mass.front_mass_fraction)).toFixed(1)} unit="kg" />
          <ValueRow label="CG height" value={mass.cg_height_m.toFixed(4)} unit="m" />
          <ValueRow label="CG to front axle" value={mass.cg_to_front_axle_m.toFixed(4)} unit="m" />
          <ValueRow label="CG to rear axle" value={mass.cg_to_rear_axle_m.toFixed(4)} unit="m" />
          <ValueRow label="Wheelbase" value={mass.wheelbase_m.toFixed(3)} unit="m" />
          <ValueRow label="Yaw inertia" value={mass.yaw_inertia_kg_m2.toFixed(1)} unit="kg·m²" />
          <p className="reason">{mass.source}</p>
        </section>
        {part && <section className="inspector-section"><h3>Selected load-path entity</h3><ValueRow label="Part" value={part.name} /><ValueRow label="Material" value={part.material} /><ValueRow label="Declared mass" value={part.mass_kg} unit="kg" /><ValueRow label="Fidelity" value={part.fidelity} /></section>}
        <section className="inspector-section">
          <div className="section-heading"><h3>Qualification cases</h3><span>{structuralCases.length}</span></div>
          <ul className="validation-list">{structuralCases.map((validationCase) => <li key={validationCase.id}><div><strong>{validationCase.name}</strong><StatusPill tone="warn">{validationCase.status.replaceAll("_", " ")}</StatusPill></div><p>{validationCase.method}</p><small>{validationCase.authority}</small></li>)}</ul>
        </section>
        <section className="truth-note"><strong>Fidelity boundary</strong><p>Only axle reactions from the reduced vehicle model are live. Stress, deformation, fatigue, occupant injury, battery intrusion, and crash behavior require meshed assemblies, material cards, load cases, correlation, and external governing solvers.</p></section>
      </aside>
    );
  }

  if (mode === "Circuit") {
    const isCircuitFrame = status.configuration_variant === "circuitframe";
    const trace = ['Battery', 'Protection', isCircuitFrame ? 'Structural conductor' : 'Cable harness', 'Inverter', 'Motor', 'Wheel'];
    return (
      <aside className="context-inspector">
        <header><div><span className="eyebrow">E/E ARCHITECTURE</span><h2>{isCircuitFrame ? "CircuitFrame topology" : "Conventional topology"}</h2></div><StatusPill tone="warn">800 V</StatusPill></header>
        <section className="inspector-section trace-chain">
          {trace.map((item, index) => <div key={item}><i>{index + 1}</i><span>{item}</span></div>)}
        </section>
        <section className="inspector-section">
          <h3>Live electrical state</h3>
          <ValueRow label="Configuration" value={status.configuration_variant} />
          <ValueRow label="Pack voltage" value={measured(frame?.pack_voltage_v, 0)} unit="V" />
          <ValueRow label="Pack current" value={measured(frame?.pack_current_a, 1)} unit="A" />
          {isCircuitFrame ? <ValueRow label="Panel width" value={status.panel.width_mm.toFixed(0)} unit="mm" /> : <ValueRow label="Service model" value="replaceable harness" />}
          <ValueRow label="Revision" value={status.configuration_revision} />
        </section>
        <CircuitAuthoring result={authoring} busy={authoringBusy} onCompile={onCompileCircuit} />
        {isCircuitFrame ? (
          <section className="inspector-section candidate-section">
            <div className="section-heading"><h3>Bounded agent candidate</h3><StatusPill>proposal only</StatusPill></div>
            {!candidate ? (
              <><p>Enumerate conductor widths under current-density, voltage-drop, thermal, manufacturing, and service constraints.</p><button className="primary-action" disabled={candidateBusy || !sourceGate.physical_completeness} onClick={onCreateCandidate}>{!sourceGate.physical_completeness ? "Validated routing required" : candidateBusy ? "Evaluating…" : "Reduce conductor mass"}</button></>
            ) : (
              <>
                <ValueRow label="Selected width" value={candidate.selected.width_mm} unit="mm" />
                <ValueRow label="Mass reduction" value={(candidate.selected.mass_reduction_fraction * 100).toFixed(1)} unit="%" />
                <ValueRow label="Current density" value={candidate.selected.current_density_a_mm2.toFixed(2)} unit="A/mm²" />
                <ValueRow label="Voltage drop" value={candidate.selected.voltage_drop_v.toFixed(3)} unit="V" />
                <ValueRow label="Temperature" value={candidate.selected.estimated_temp_c.toFixed(1)} unit="°C" />
                <p className="reason">{candidate.selected.reason}</p>
                <button className="primary-action" disabled={!sourceGate.physical_completeness || !candidate.commit_authorized || candidateBusy} onClick={onCommitCandidate}>Commit candidate</button>
              </>
            )}
          </section>
        ) : (
          <section className="inspector-section candidate-section">
            <div className="section-heading"><h3>Comparison baseline</h3><StatusPill>assumption</StatusPill></div>
            <p>Serviceable cable bundles and discrete connectors preserve conventional assembly and repair access. Select CircuitFrame to compare protected panel conductors over the same vehicle identities.</p>
          </section>
        )}
      </aside>
    );
  }

  if (mode === "Motion") {
    const state = frame?.state ?? status.state;
    const suspension = frame?.suspension ?? null;
    const hardware = status.hardware ?? null;
    const fade = frame?.brake_fade_fraction ?? null;
    const limit = CONSTRAINTS[frame?.limiting_constraint ?? ""] ?? UNPUBLISHED_CONSTRAINT;
    return (
      <aside className="context-inspector">
        <header><div><span className="eyebrow">MULTIPHYSICS</span><h2>Coupled vehicle response</h2></div><StatusPill tone="warn">live reduced</StatusPill></header>
        <section className="inspector-section">
          <h3>Body and tire state</h3>
          <ValueRow label="Longitudinal accel." value={state.acceleration_mps2.toFixed(3)} unit="m/s²" />
          <ValueRow label="Lateral accel." value={state.lateral_acceleration_mps2.toFixed(3)} unit="m/s²" />
          <ValueRow label="Lateral speed" value={state.lateral_speed_mps.toFixed(3)} unit="m/s" />
          <ValueRow label="Yaw rate" value={state.yaw_rate_rps.toFixed(4)} unit="rad/s" />
          <ValueRow label="Tire slip" value={measured(frame?.tire_slip_ratio, 2, 100)} unit="%" />
          <ValueRow label="Tire utilization" value={measured(frame?.tire_utilization_fraction, 1, 100)} unit="%" />
          <ValueRow label="Front axle load" value={measured(frame?.front_axle_normal_force_n, 2, 0.001)} unit="kN" />
          <ValueRow label="Rear axle load" value={measured(frame?.rear_axle_normal_force_n, 2, 0.001)} unit="kN" />
          <ValueRow label="Drive force" value={measured(frame?.drive_force_n, 0)} unit="N" />
          <ValueRow label="Brake force" value={measured(frame?.brake_force_n, 0)} unit="N" />
          <ValueRow label="Regen power" value={measured(frame?.regenerative_power_kw, 2)} unit="kW" />
        </section>
        {hardware ? (
          <section className="inspector-section">
            <div className="section-heading"><h3>What is limiting the vehicle</h3><StatusPill tone={limit.tone}>{limit.label}</StatusPill></div>
            <div className="al-corner-grid">
              {AXLES.map(([key, label, motorKey, brakeKey]) => {
                const axle = frame?.[key];
                const motor = hardware[motorKey];
                const brakes = hardware[brakeKey];
                return (
                  <div key={key} className="al-corner">
                    <span>{label}</span>
                    <b>{(CONSTRAINTS[(axle?.brake_constraint === "released" ? axle?.drive_constraint : axle?.brake_constraint) ?? ""] ?? UNPUBLISHED_CONSTRAINT).label}<i>binding</i></b>
                    <small>{motor.part_id} {motor.peak_torque_nm.toFixed(0)} N·m peak · {motor.corner_power_kw.toFixed(0)} kW from {motor.base_speed_rpm.toFixed(0)} rpm · current set by {motor.current_limited_by === "inverter-rating" ? motor.inverter_part_id : motor.part_id}</small>
                    <small>brakes ×2 · {brakes.corner_torque_nm.toFixed(0)} N·m per corner at {(hardware.limits.max_line_pressure_pa / 100000).toFixed(0)} bar → {(brakes.axle_force_n / 1000).toFixed(1)} kN</small>
                    <small>{axle ? `tyre limit ${(axle.tire_limit_n / 1000).toFixed(2)} kN at µ ${axle.friction_coefficient.toFixed(3)} · brake demand ${(axle.brake_capability_n / 1000).toFixed(2)} kN · drive ${(axle.drive_force_n / 1000).toFixed(2)} kN` : "no live frame; run the drive loop"}</small>
                    <div className="al-corner-bar" title="Share of this axle's tyre limit currently used"><i style={{ width: `${axle ? Math.min(100, (100 * (axle.brake_force_n + axle.drive_force_n)) / Math.max(1, axle.tire_limit_n)) : 0}%` }} /></div>
                  </div>
                );
              })}
            </div>
            <p className="reason">Peak {hardware.limits.max_motor_torque_nm.toFixed(0)} N·m comes from {hardware.front_motor.part_id} plus {hardware.rear_motor.part_id} at {hardware.front_motor.peak_torque_nm.toFixed(0)} and {hardware.rear_motor.peak_torque_nm.toFixed(0)} N·m, through {hardware.driveline.final_drive_ratio.toFixed(2)}:1 from {hardware.driveline.part_id} onto the {hardware.tire.rolling_radius_m.toFixed(4)} m rolling radius of {hardware.tire.size} {hardware.tire.part_id}. The {(hardware.limits.max_brake_force_n / 1000).toFixed(1)} kN of brake force is four {hardware.front_brake.part_id} corner modules at {(hardware.limits.max_line_pressure_pa / 100000).toFixed(0)} bar. At the tyre limit a stop barely moves with mass; the moment a caliper is the binding constraint it does.</p>
          </section>
        ) : (
          <section className="inspector-section">
            <div className="section-heading"><h3>What is limiting the vehicle</h3><StatusPill tone="warn">not published</StatusPill></div>
            <p className="reason">This runtime publishes no derived hardware limits, so there is nothing to attribute a drive or brake force to. Restart the backend so it re-reads <code>hardware.sema</code>.</p>
          </section>
        )}
        <section className="inspector-section">
          <div className="section-heading"><h3>Brake discs</h3>{fade === null ? <StatusPill tone="warn">not published</StatusPill> : <StatusPill tone={fade < 0.999 ? "failed" : "valid"}>{fade < 0.999 ? `${((1 - fade) * 100).toFixed(0)}% fade` : "no fade"}</StatusPill>}</div>
          <ValueRow label="Front disc" value={measured(frame?.front_disc_temp_c ?? state.front_disc_temp_c, 1)} unit="°C" />
          <ValueRow label="Rear disc" value={measured(frame?.rear_disc_temp_c ?? state.rear_disc_temp_c, 1)} unit="°C" />
          <ValueRow label="Line pressure" value={measured(frame?.brake_line_pressure_pa, 1, 0.00001)} unit="bar" />
          <ValueRow label="Pad friction left" value={fade === null ? null : (fade * 100).toFixed(1)} unit="%" />
          {hardware && <p className="reason">Each stop puts half m v² less the recovered share into {(hardware.front_brake.disc_mass_kg).toFixed(1)} kg front and {(hardware.rear_brake.disc_mass_kg).toFixed(1)} kg rear discs, {(hardware.front_brake.disc_thermal_capacity_j_k / 1000).toFixed(1)} and {(hardware.rear_brake.disc_thermal_capacity_j_k / 1000).toFixed(1)} kJ/K of derived thermal mass. The declared pad compound holds its {hardware.limits.pad_friction.toFixed(2)} friction to {hardware.limits.fade_onset_temp_c.toFixed(0)} °C and then loses {(hardware.limits.fade_rate_per_k * 100).toFixed(2)}% per kelvin. A heavier car puts more energy into the same discs, so it reaches that line sooner.</p>}
        </section>
        {suspension ? (
          <section className="inspector-section">
            <div className="section-heading"><h3>Corner state</h3><StatusPill tone="valid">declared joints</StatusPill></div>
            <div className="al-corner-grid">
              {CORNERS.map(([key, label]) => {
                const corner = suspension[key];
                return (
                  <div key={key} className="al-corner">
                    <span>{label}</span>
                    <b>{(corner.wheel_travel_m * 1000).toFixed(1)}<i>mm travel</i></b>
                    <small>{(corner.vertical_load_n / 1000).toFixed(2)} kN · camber {corner.camber_deg.toFixed(2)}° · toe {corner.toe_deg.toFixed(2)}°</small>
                    <small>damper {(corner.damper_length_m * 1000).toFixed(0)} mm · spring {(corner.spring_force_n / 1000).toFixed(2)} kN</small>
                    <div className="al-corner-bar" title={`${(corner.travel_utilisation * 100).toFixed(0)}% of the declared travel to the stop`}><i style={{ width: `${Math.min(100, corner.travel_utilisation * 100)}%` }} /></div>
                  </div>
                );
              })}
            </div>
            <p className="reason">Each corner is closed through the declared double-wishbone joint set: the four-bar closure gives camber, the steering-link constraint gives toe, and a polytropic air spring balances the load. Lateral load transfer, taken at the centre-of-gravity height over the {status.mass_properties.track_m.toFixed(3)} m hardpoint track, moves normal force onto the outside pair, so the two sides separate through a corner and match in a straight line. Steady-state and algebraic: no roll-stiffness distribution and no transient.</p>
          </section>
        ) : (
          <section className="inspector-section">
            <div className="section-heading"><h3>Corner state</h3><StatusPill tone="warn">not published</StatusPill></div>
            <p className="reason">This frame carries no suspension block, so there is nothing solved to show. Run the drive loop and the declared joint set is closed on every step.</p>
          </section>
        )}
        <section className="inspector-section">
          <h3>Equivalent circuit and heat</h3>
          <ValueRow label="Open-circuit voltage" value={measured(frame?.pack_open_circuit_voltage_v, 1)} unit="V" />
          <ValueRow label="Terminal voltage" value={measured(frame?.pack_voltage_v, 1)} unit="V" />
          <ValueRow label="Pack current" value={measured(frame?.pack_current_a, 1)} unit="A" />
          <ValueRow label="Cell/pack loss" value={measured(frame?.battery_loss_kw, 3)} unit="kW" />
          <ValueRow label="Motor loss" value={measured(frame?.motor_loss_kw, 3)} unit="kW" />
          <ValueRow label="Inverter loss" value={measured(frame?.inverter_loss_kw, 3)} unit="kW" />
          <ValueRow label="Battery" value={state.battery_temp_c.toFixed(2)} unit="°C" />
          <ValueRow label="Motor" value={state.motor_temp_c.toFixed(2)} unit="°C" />
          <ValueRow label="Inverter" value={state.inverter_temp_c.toFixed(2)} unit="°C" />
          <ValueRow label="Tire" value={state.tire_temp_c.toFixed(2)} unit="°C" />
        </section>
        <section className="truth-note"><strong>Fidelity boundary</strong><p>{status.fidelity.dynamics}. {status.fidelity.thermal}</p></section>
      </aside>
    );
  }

  if (mode === "Flow") {
    const tag = (key: string) => provenance?.[key];
    const solved = frame?.solved ?? null;
    const surrogate = frame?.surrogate ?? null;
    const rom = status.surrogates;
    const yawDeg = frame ? (frame.sideslip_rad * 180) / Math.PI : null;
    const outsideWindow = Math.abs(yawDeg ?? 0) > rom.active.fit_max_yaw_deg;
    return (
      <aside className="context-inspector">
        <header><div><span className="eyebrow">WIND TUNNEL</span><h2>Panel solve and closure</h2></div><StatusPill tone="warn">not governing CFD</StatusPill></header>
        <section className="inspector-section">
          <div className="section-heading"><h3>Operating point</h3><span>{measured(frame?.controls.wind_mps, 1) ?? "—"} m/s · {measured(frame?.controls.wind_yaw_deg, 0) ?? "—"}°</span></div>
          <TaggedRow label="Apparent airspeed" value={measured(frame?.apparent_air_speed_mps, 2)} unit="m/s" tag={tag("apparent_air_speed_mps")} />
          <TaggedRow label="Sideslip β" value={measured(yawDeg, 2)} unit="deg" tag={tag("sideslip_rad")} />
          <TaggedRow label="Dynamic pressure" value={measured(frame?.dynamic_pressure_pa, 1)} unit="Pa" tag={tag("dynamic_pressure_pa")} />
          <TaggedRow label="Reynolds number" value={measured(frame?.reynolds_number, 3, 0.000001)} unit="×10⁶" tag={tag("reynolds_number")} />
        </section>
        <section className="inspector-section">
          <div className="section-heading"><h3>Drag build-up</h3><span>Cd {measured(frame?.model_cd, 4) ?? "—"}</span></div>
          <TaggedRow label="Active Cd" value={measured(frame?.model_cd, 4)} tag={tag("cd")} />
          <TaggedRow label="Reference Cd" value={measured(frame?.reference_cd, 4)} tag={tag("reference_cd")} />
          <TaggedRow label="Pressure" value={measured(frame?.cd_pressure, 4)} tag={tag("cd_pressure")} />
          <TaggedRow label="Base" value={measured(frame?.cd_base, 4)} tag={tag("cd_base")} />
          <TaggedRow label="Friction" value={measured(frame?.cd_friction, 4)} tag={tag("cd_friction")} />
          <TaggedRow label="Wheels and underbody" value={measured(frame?.cd_wheels, 4)} tag={tag("cd_wheels")} />
        </section>
        <section className="inspector-section">
          <h3>Solved loads</h3>
          <TaggedRow label="Drag" value={measured(frame?.drag_force_n, 1)} unit="N" tag={tag("drag_n")} />
          <TaggedRow label="Lift" value={measured(frame?.lift_force_n, 1)} unit="N" tag={tag("lift_n")} />
          <TaggedRow label="Side force" value={measured(frame?.side_force_n, 1)} unit="N" tag={tag("side_n")} />
          <TaggedRow label="Yaw moment" value={measured(frame?.aero_yaw_moment_nm, 1)} unit="N·m" tag={tag("yaw_moment_nm")} />
          <TaggedRow label="Front lift" value={measured(solved?.front_lift_n, 1)} unit="N" tag={tag("front_lift_n")} />
          <TaggedRow label="Rear lift" value={measured(solved?.rear_lift_n, 1)} unit="N" tag={tag("rear_lift_n")} />
        </section>
        <section className="inspector-section">
          <h3>Surface and wake</h3>
          <TaggedRow label="Cp min" value={measured(frame?.cp_min, 3)} tag={tag("cp_min")} />
          <TaggedRow label="Cp max" value={measured(frame?.cp_max, 3)} tag={tag("cp_max")} />
          <TaggedRow label="Base pressure Cp" value={measured(frame?.base_pressure_coefficient, 3)} tag={tag("base_pressure_coefficient")} />
          <TaggedRow label="Separation x" value={measured(frame?.separation_x_m, 3)} unit="m" tag={tag("separation_x_m")} />
          <TaggedRow label="Wake width" value={measured(frame?.wake_width_m, 3)} unit="m" tag={tag("wake_width_m")} />
          <TaggedRow label="Wake deficit" value={measured(frame?.wake_velocity_deficit_fraction, 1, 100)} unit="%" tag={tag("wake_deficit_fraction")} />
          <TaggedRow label="Recirculation length" value={measured(frame?.wake_recirculation_length_m, 2)} unit="m" tag={tag("wake_recirculation_length_m")} />
          <TaggedRow label="Shedding" value={measured(frame?.wake_shedding_hz, 2)} unit="Hz" tag={tag("wake_shedding_hz")} />
          <TaggedRow label="Turbulence intensity" value={measured(frame?.turbulence_intensity, 1, 100)} unit="%" tag={tag("turbulence_intensity")} />
        </section>
        <section className="inspector-section">
          <h3>Residuals</h3>
          <TaggedRow label="Panel solver" value={exponential(frame?.aero_solver_residual, 2)} tag={tag("solver_residual")} />
          <TaggedRow label="Force closure" value={exponential(frame?.aero_force_closure_residual, 2)} tag={tag("force_closure_residual")} />
          <TaggedRow label="d'Alembert Cd" value={measured(frame?.dalembert_residual_cd, 5)} tag={tag("dalembert_residual_cd")} />
          <TaggedRow label="Surrogate vs solved Cd" value={measured(frame?.aero_residual_fraction, 2, 100)} unit="%" tag={tag("aero_residual_fraction")} />
          <TaggedRow label="Thermal energy" value={exponential(frame?.thermal_energy_residual_w, 2)} unit="W" tag={tag("thermal_energy_residual_w")} />
        </section>
        <section className="inspector-section">
          <div className="section-heading"><h3>Surrogate lifecycle</h3><StatusPill tone={outsideWindow ? "warn" : "valid"}>{outsideWindow ? "outside fit window" : "inside fit window"}</StatusPill></div>
          <div className="surrogate-grid">
            <div className={outsideWindow ? "surrogate-card stale" : "surrogate-card"}>
              <span>ACTIVE</span>
              <strong>{rom.active.id}</strong>
              <small>fitted to ±{rom.active.fit_max_yaw_deg.toFixed(0)}° over {rom.active.fit_nodes} nodes · RMS Cd {rom.active.fit_rms_cd.toFixed(5)}</small>
              <b>{(rom.holdout.active_validation_error * 100).toFixed(1)}%</b>
              <em>held-out validation error · {(rom.holdout.active_training_error * 100).toFixed(2)}% on training</em>
            </div>
            <div className="surrogate-card">
              <span>CANDIDATE</span>
              <strong>{rom.candidate.id}</strong>
              <small>fitted to ±{rom.candidate.fit_max_yaw_deg.toFixed(0)}° over {rom.candidate.fit_nodes} nodes · RMS Cd {rom.candidate.fit_rms_cd.toFixed(5)}</small>
              <b>{(rom.holdout.candidate_validation_error * 100).toFixed(2)}%</b>
              <em>held-out validation error · {(rom.holdout.candidate_training_error * 100).toFixed(2)}% on training</em>
            </div>
          </div>
          <ValueRow label="Invariant violations" value={rom.holdout.invariant_violations.toFixed(0)} />
          <ValueRow label="Solved Cd" value={measured(solved?.cd, 4)} />
          <ValueRow label="Surrogate Cd" value={measured(surrogate?.cd, 4)} />
          <p className="reason">{status.adaptation.reason}</p>
        </section>
        <section className="truth-note"><strong>Fidelity boundary</strong><p>{status.fidelity.aerodynamics}. Forces, surface pressures and the smoke you see all come from the same 240-panel solution; the wake closure is empirical.</p></section>
      </aside>
    );
  }

  if (mode === "Build") {
    const operation = status.vehicle.operations[status.assembly_step] ?? null;
    if (!operation) {
      return (
        <aside className="context-inspector">
          <header><div><span className="eyebrow">MANUFACTURING</span><h2>No declared operation</h2></div><StatusPill tone="warn">step {status.assembly_step}</StatusPill></header>
          <section className="inspector-section"><p>The live configuration declares {status.vehicle.operations.length} operations, so step {status.assembly_step} has nothing bound to it. Move the sequence slider back into range.</p></section>
        </aside>
      );
    }
    return (
      <aside className="context-inspector">
        <header><div><span className="eyebrow">MANUFACTURING</span><h2>{operation.name}</h2></div><StatusPill tone="warn">scripted preview</StatusPill></header>
        <section className="inspector-section"><ValueRow label="Operation" value={operation.id} /><ValueRow label="Station" value={operation.station} /><ValueRow label="Resource" value={operation.resource} /><ValueRow label="Cycle" value={operation.cycle_time_s} unit="s" /></section>
        <section className="inspector-section"><h3>Created features</h3><ul>{operation.created_features.map((item) => <li key={item}>{item}</li>)}</ul></section>
        <section className="truth-note"><strong>Evidence boundary</strong><p>The robot path is a deterministic kinematic demonstrator. Only operations marked robot validated carry matching profile evidence; manual work remains counted.</p></section>
      </aside>
    );
  }

  if (mode === "Evidence") {
    const completeness = status.vehicle.completeness;
    return (
      <aside className="context-inspector">
        <header><div><span className="eyebrow">ENGINEERING HANDOFF</span><h2>Evidence and export</h2></div><StatusPill tone={sourceGate.status === "qualified" ? "valid" : "warn"}>{sourceGate.status}</StatusPill></header>
        <section className="inspector-section"><ValueRow label="Qualified sources" value={sourceGate.accepted_source_records} /><ValueRow label="Assumption records" value={sourceGate.assumption_records} /><ValueRow label="Reference-only sources" value={sourceGate.reference_only_records} /><ValueRow label="Reconstructed groups" value={sourceGate.bound_reconstruction_groups} /><ValueRow label="Fixture groups" value={sourceGate.bound_fixture_groups} /><ValueRow label="Part families" value={completeness.declared_parts} /><ValueRow label="Instances" value={completeness.declared_instances} /><ValueRow label="Nets" value={completeness.declared_nets} /><ValueRow label="Operations" value={completeness.declared_operations} /><ValueRow label="Required port inventory" value={completeness.required_port_inventory_complete ? `${completeness.unterminated_required_ports} open` : "not inventoried"} /></section>
        <section className="inspector-section"><div className="section-heading"><h3>Parametric assembly</h3><StatusPill tone="valid">source-gated</StatusPill></div><ValueRow label="Generator" value="FreeCAD / OCCT" /><ValueRow label="Named features" value={sourceGate.mechanical_features} /><ValueRow label="Engineering masters" value="STEP + FCStd" /><ValueRow label="Web LODs" value={sourceGate.mechanical_lods.length} /><p className="reason">{sourceGate.mechanical_authority}</p></section>
        <section className="truth-note"><strong>Evidence boundary</strong><p>{sourceGate.reason}. Attributed viewer and manifest exports are permitted; manufacturing, homologation, and physical candidate authority remain blocked.</p></section>
        <section className="inspector-section"><h3>Source ledger</h3><ul>{status.vehicle.sources.map((source) => <li key={source.id}><strong>{source.authority}</strong> · {source.vehicle_model} · {source.artifact_kind}</li>)}</ul></section>
        <section className="inspector-section"><div className="section-heading"><h3>Qualification matrix</h3><span>{status.vehicle.validation_cases.length}</span></div><ul className="validation-list">{status.vehicle.validation_cases.map((validationCase) => <li key={validationCase.id}><div><strong>{validationCase.name}</strong><StatusPill tone={validationCase.status === "executable_reduced" ? "valid" : "warn"}>{validationCase.status.replaceAll("_", " ")}</StatusPill></div><p>{validationCase.method}</p><small>{validationCase.authority}</small></li>)}</ul></section>
        <section className="inspector-section"><h3>Explicit exclusions</h3><ul>{completeness.exclusions.map((item) => <li key={item}>{item}</li>)}</ul></section>
        <button className="primary-action" disabled={!sourceGate.presentation_qualified} onClick={onExport}>Export Sema evidence bundle</button>
        <button className="secondary-action" disabled={!sourceGate.presentation_qualified} onClick={onExportGlb}>Export evidence-labelled reconstruction GLB</button>
        <div className="export-grid">
          <a className="secondary-action download-action" href="/assets/mechanical/circuitframe-mechanical-assembly.step" download>Download STEP reconstruction</a>
          <a className="secondary-action download-action" href="/assets/mechanical/circuitframe-mechanical-assembly.FCStd" download>Download FreeCAD master</a>
        </div>
      </aside>
    );
  }

  return (
    <aside className="context-inspector">
      <header><div><span className="eyebrow">{selected ? "SELECTED ENTITY" : mode.toUpperCase()}</span><h2>{selected?.name ?? status.vehicle.identity.name}</h2></div><StatusPill tone={sourceGate.presentation_qualified ? "neutral" : "failed"}>{sourceGate.presentation_qualified ? selected?.fidelity ?? status.fidelity.vehicle_geometry : "fixture"}</StatusPill></header>
      {part ? (
        <>
          <section className="inspector-section"><ValueRow label="Identity" value={part.id} /><ValueRow label="Group" value={part.group} /><ValueRow label="Instances" value={part.count} /><ValueRow label="Mass" value={part.mass_kg} unit="kg" /><ValueRow label="Source" value={sourceRecord?.authority ?? "missing"} /></section>
          <section className="inspector-section"><h3>Material and authority</h3><p>{part.material}</p><p className="reason">{sourceRecord?.rights_scope ?? "No source authority is attached."}</p></section>
        </>
      ) : net ? (
        <section className="inspector-section"><ValueRow label="Domain" value={net.domain} /><ValueRow label="Voltage" value={net.nominal_voltage_v} unit="V" /><ValueRow label="Current limit" value={net.maximum_current_a} unit="A" /><p>{net.route}</p></section>
      ) : (
        <>
          <section className="inspector-section"><ValueRow label="Configuration" value={`${status.configuration_id} · ${status.configuration_variant}`} /><ValueRow label="Revision" value={status.configuration_revision} /><ValueRow label="Source gate" value={sourceGate.status} /><ValueRow label="Qualified sources" value={sourceGate.accepted_source_records} /><ValueRow label="Assumption records" value={sourceGate.assumption_records} /></section>
          <section className="inspector-section"><h3>Reference reconstruction</h3><p>{sourceGate.reason}. Explore the attributed exterior and assumption-labelled systems; physical optimization and manufacturing claims remain locked.</p></section>
        </>
      )}
    </aside>
  );
}
