import type { DriveControls, DynamicsFrame, LiveStatus, ViewMode } from "../types";

/** The Build playhead. `progress` is continuous in operation units; App owns the clock. */
export interface AssemblyTransport {
  progress: number;
  playing: boolean;
  speed: number;
  onPlaying: (playing: boolean) => void;
  onSpeed: (speed: number) => void;
  onSeek: (progress: number) => void;
}

/**
 * The viewer-side cruise governor. It is a demonstration controller, not a modelled vehicle ECU:
 * it commands the same throttle and brake a user would, and touching either hands them straight back.
 */
export interface CruiseGovernor {
  engaged: boolean;
  targetKph: number;
  onEngaged: (engaged: boolean) => void;
  onTarget: (targetKph: number) => void;
}

/** Exterior closure articulation; App passes null when the manifest declares no closures. */
export interface ClosureTransport {
  open: number;
  onOpen: (fraction: number) => void;
}

interface CausalRailProps {
  mode: ViewMode;
  status: LiveStatus;
  frame: DynamicsFrame | null;
  controls: DriveControls;
  running: boolean;
  lifecycleBusy: boolean;
  assemblyBusy: boolean;
  section: number;
  transport: AssemblyTransport;
  closures: ClosureTransport | null;
  cruise: CruiseGovernor;
  onControls: (controls: DriveControls) => void;
  onRunning: (running: boolean) => void;
  onReset: () => void;
  onSection: (value: number) => void;
}

/** One playback second covers this many seconds of published line time. */
export const assemblySpeeds = [20, 40, 80, 160];

function Metric({ label, value, unit }: { label: string; value: string; unit: string }) {
  return <div className="rail-metric"><span>{label}</span><strong>{value}</strong><em>{unit}</em></div>;
}

function AssemblyControl({ status, transport, busy }: { status: LiveStatus; transport: AssemblyTransport; busy: boolean }) {
  const operations = status.vehicle.operations;
  const last = Math.max(0, operations.length - 1);
  const index = Math.min(Math.floor(transport.progress), last);
  const operation = operations[index] ?? null;
  const fraction = transport.progress - index;
  const seek = (value: number) => transport.onSeek(Math.min(last, Math.max(0, value)));

  return (
    <div className="assembly-control">
      <div className="transport">
        <div className="transport-buttons" role="group" aria-label="Assembly playback">
          <button className="transport-button" onClick={() => seek(Math.ceil(transport.progress - 1))} disabled={transport.progress <= 0} title="Previous operation">Prev</button>
          <button
            className={`transport-button primary${transport.playing ? " playing" : ""}`}
            onClick={() => transport.onPlaying(!transport.playing)}
            aria-pressed={transport.playing}
            title={transport.playing ? "Pause the assembly sequence" : "Play the assembly sequence"}
          >
            {transport.playing ? "Pause" : "Play"}
          </button>
          <button className="transport-button" onClick={() => seek(Math.floor(transport.progress + 1))} disabled={transport.progress >= last} title="Next operation">Next</button>
        </div>
        <label className="transport-scrub">
          <span className="sr-only">Scrub the assembly sequence</span>
          <input
            type="range"
            min="0"
            max={last}
            step="0.01"
            value={transport.progress}
            disabled={operations.length === 0}
            onChange={(event) => transport.onSeek(Number(event.target.value))}
            aria-valuetext={`Operation ${index + 1} of ${operations.length}, ${(fraction * 100).toFixed(0)} percent installed`}
          />
          <i style={{ width: `${last === 0 ? 0 : (transport.progress / last) * 100}%` }} aria-hidden="true" />
        </label>
        <div className="transport-speed" role="group" aria-label="Playback compression">
          {assemblySpeeds.map((value) => (
            <button key={value} className={value === transport.speed ? "active" : ""} aria-pressed={value === transport.speed} onClick={() => transport.onSpeed(value)} title={`One second of playback covers ${value} seconds of line time`}>{value}×</button>
          ))}
        </div>
      </div>
      <dl className="transport-readout">
        <div className="wide"><dt>{operation?.id ?? "—"} · operation {index + 1} of {operations.length}{busy ? " · committing" : ""}</dt><dd>{operation?.name ?? "No operation is declared at this step."}</dd></div>
        <div><dt>Station</dt><dd>{operation?.station ?? "—"}</dd></div>
        <div><dt>Resource</dt><dd>{operation?.resource ?? "—"}</dd></div>
        <div><dt>Cycle</dt><dd>{operation ? `${operation.cycle_time_s.toFixed(0)} s` : "—"}</dd></div>
        <div><dt>Installed</dt><dd>{(fraction * 100).toFixed(0)}%</dd></div>
      </dl>
    </div>
  );
}

export function CausalRail({ mode, status, frame, controls, running, lifecycleBusy, assemblyBusy, section, transport, closures, cruise, onControls, onRunning, onReset, onSection }: CausalRailProps) {
  const state = frame?.state ?? status.state;
  const needsSection = mode === "Structure";
  const needsAssembly = mode === "Build";
  // Closures are an exterior-body affordance, so they belong to the two modes that show the body.
  const shownClosures = mode === "Form" || mode === "Structure" ? closures : null;
  // An armed regime sweep makes the backend the author of both wind inputs; the rail must not keep
  // presenting them as if the user still held them.
  const swept = status.sweep.active;
  const windMps = swept ? status.sweep.commanded_wind_mps : controls.wind_mps;
  const windYawDeg = swept ? status.sweep.commanded_yaw_deg : controls.wind_yaw_deg;
  // Throttle and brake get the same amber driven-not-owned treatment the swept wind inputs get, but
  // stay grabbable: the values on them are the governor's own last command. Authorship comes back on
  // the pointer going down, before the value can move, so taking hold changes nothing at all — and on
  // change as well, which is what a keyboard user gets.
  const takeBack = () => cruise.onEngaged(false);
  const governed = cruise.engaged ? "driven" : "";
  const governedTitle = cruise.engaged ? "Commanded by the cruise governor — take hold of it to drive" : undefined;
  const cruiseErrorKph = state.speed_mps * 3.6 - cruise.targetKph;

  return (
    <section className="causal-rail" aria-label="Causal controls and timeline">
      <div className="rail-head">
        <div><span className="eyebrow">CAUSAL RAIL</span><strong>{needsAssembly ? "Manufacturing sequence" : mode === "Motion" ? "Live vehicle dynamics" : "Physical time"}</strong></div>
        <div className="rail-actions">
          <button
            className={running ? "control-button pause" : "control-button run"}
            disabled={lifecycleBusy}
            aria-pressed={running}
            title={running ? "Stop advancing the live twin" : "Advance the live twin at 20 Hz"}
            onClick={() => onRunning(!running)}
          >
            {running ? <><i aria-hidden="true" />Pause drive</> : "Run drive"}
          </button>
          <button className="control-button quiet" disabled={lifecycleBusy} onClick={onReset} title="Zero the twin back to the immutable configuration revision">Reset</button>
        </div>
      </div>

      <div className="rail-middle">
        {needsSection ? (
          <label className="precision-control">
            <span>Section position</span>
            <input type="range" min="0" max="1" step="0.002" value={section} onChange={(event) => onSection(Number(event.target.value))} />
            <output>{(section * 5 - 2.5).toFixed(2)} m</output>
          </label>
        ) : needsAssembly ? (
          <AssemblyControl status={status} transport={transport} busy={assemblyBusy} />
        ) : (
          <div className="rail-timeline" aria-label="Physical time">
            <div className="timeline-progress" style={{ width: `${(state.time_s % 20) * 5}%` }} />
            <span style={{ left: "18%" }}>control</span><span style={{ left: "48%" }}>residual</span><span style={{ left: "72%" }}>model gate</span>
          </div>
        )}
        {shownClosures && (
          <div className="precision-control closure-control" title="Swing the doors, hood and hatch on their published hinges.">
            <span>Closures<button type="button" onClick={() => shownClosures.onOpen(shownClosures.open < 0.5 ? 1 : 0)}>{shownClosures.open < 0.5 ? "OPEN" : "SHUT"}</button></span>
            <input type="range" min="0" max="1" step="0.01" value={shownClosures.open} aria-label="How far the doors, hood and hatch are open" onChange={(event) => shownClosures.onOpen(Number(event.target.value))} />
            <output>{(shownClosures.open * 100).toFixed(0)}%</output>
          </div>
        )}
      </div>

      <div className="rail-bottom">
        <div className="drive-inputs">
          <label className={governed} title={governedTitle}>{cruise.engaged ? "Throttle · cruise" : "Throttle"}<input type="range" min="0" max="1" step="0.01" value={controls.throttle} onPointerDown={takeBack} onChange={(event) => { takeBack(); onControls({ ...controls, throttle: Number(event.target.value) }); }} /><output>{(controls.throttle * 100).toFixed(0)}%</output></label>
          <label className={governed} title={governedTitle}>{cruise.engaged ? "Brake · cruise" : "Brake"}<input type="range" min="0" max="1" step="0.01" value={controls.brake} onPointerDown={takeBack} onChange={(event) => { takeBack(); onControls({ ...controls, brake: Number(event.target.value) }); }} /><output>{(controls.brake * 100).toFixed(0)}%</output></label>
          <label>Steering<input type="range" min="-1" max="1" step="0.01" value={controls.steering} onChange={(event) => onControls({ ...controls, steering: Number(event.target.value) })} /><output>{controls.steering >= 0 ? "+" : ""}{controls.steering.toFixed(2)}</output></label>
          <label className={swept ? "driven" : ""} title={swept ? "Driven by the armed regime sweep" : undefined}>{swept ? "Wind · swept" : "Wind"}<input type="range" min="0" max="60" step="0.1" value={windMps} disabled={swept} onChange={(event) => onControls({ ...controls, wind_mps: Number(event.target.value) })} /><output>{windMps.toFixed(1)} m/s<i>{(windMps * 3.6).toFixed(0)} km/h</i></output></label>
          <label className={swept ? "driven" : ""} title={swept ? "Driven by the armed regime sweep" : undefined}>{swept ? "Wind yaw · swept" : "Wind yaw"}<input type="range" min="-180" max="180" step="1" value={windYawDeg} disabled={swept} onChange={(event) => onControls({ ...controls, wind_yaw_deg: Number(event.target.value) })} /><output>{windYawDeg > 0 ? "+" : ""}{windYawDeg.toFixed(0)}°</output></label>
          {/* The 180 km/h ceiling is 50 m/s, so the governor can never hold the vehicle outside the
              candidate surrogate's declared 55 m/s validity envelope. */}
          <div className={cruise.engaged ? "drive-input cruise-control engaged" : "drive-input cruise-control"} title="A demonstration cruise controller in this viewer, not a modelled vehicle ECU: a bounded proportional-plus-integral law on speed error commanding the same throttle and brake a driver would.">
            <span>Cruise<button type="button" role="switch" aria-checked={cruise.engaged} onClick={() => cruise.onEngaged(!cruise.engaged)}>{cruise.engaged ? "ON" : "OFF"}</button></span>
            <input type="range" min="40" max="180" step="5" value={cruise.targetKph} aria-label="Cruise target speed in kilometres per hour" onChange={(event) => cruise.onTarget(Number(event.target.value))} />
            <output>{cruise.targetKph} km/h<i>{cruise.engaged ? `${cruiseErrorKph >= 0 ? "+" : "−"}${Math.abs(cruiseErrorKph).toFixed(1)} err` : "standby"}</i></output>
          </div>
        </div>
        <div className="rail-metrics">
          <Metric label="Speed" value={(state.speed_mps * 3.6).toFixed(1)} unit="km/h" />
          <Metric label="Power" value={(frame?.electrical_power_kw ?? 0).toFixed(1)} unit="kW" />
          <Metric label="SoC" value={(state.battery_soc * 100).toFixed(1)} unit="%" />
          <Metric label="Drag" value={(frame?.drag_force_n ?? 0).toFixed(0)} unit="N" />
          <Metric label="Side" value={(frame?.side_force_n ?? 0).toFixed(0)} unit="N" />
          <Metric label="Cd" value={(frame?.model_cd ?? status.frame?.model_cd ?? 0).toFixed(3)} unit="—" />
          <Metric label="Sideslip" value={((frame?.sideslip_rad ?? 0) * 180 / Math.PI).toFixed(1)} unit="deg" />
          <Metric label="Frame" value={String(status.sequence)} unit={`${status.update_hz} Hz`} />
        </div>
      </div>
    </section>
  );
}
