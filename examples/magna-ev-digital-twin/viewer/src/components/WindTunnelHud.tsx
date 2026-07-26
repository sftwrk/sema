import { useCallback, useId, useRef, useState } from "react";
import type { KeyboardEvent, PointerEvent as ReactPointerEvent } from "react";
import type { TunnelMeasurement, WindTunnelFrame } from "../scene/windTunnelField";

/**
 * Wind-tunnel control card: turntable dial, wind slider and the solved data readout.
 * Presentational only -- every value arrives as a prop, nothing is fetched or derived here.
 */
export interface WindTunnelHudProps {
  yawDeg: number;
  windMps: number;
  /** The `sema.circuitframe-wind-tunnel/v1` payload; carries both the values and their provenance. */
  measurement: WindTunnelFrame | null;
  onYawChange: (yawDeg: number) => void;
  onWindChange: (windMps: number) => void;
  surfaceCp: boolean;
  onSurfaceCpToggle: (enabled: boolean) => void;
  /** One honest line about how the numbers were produced. */
  fidelityNote: string;
}

interface ReadoutRow {
  key: keyof TunnelMeasurement;
  label: string;
  unit: string;
  digits: number;
  scale?: number;
}

const READOUT_ROWS: readonly ReadoutRow[] = [
  { key: "cd", label: "Cd", unit: "", digits: 3 },
  { key: "cl", label: "Cl", unit: "", digits: 3 },
  { key: "cy", label: "Cy", unit: "", digits: 3 },
  { key: "drag_n", label: "Drag", unit: "N", digits: 1 },
  { key: "lift_n", label: "Lift", unit: "N", digits: 1 },
  { key: "side_n", label: "Side", unit: "N", digits: 1 },
  { key: "yaw_moment_nm", label: "Yaw moment", unit: "N\u00b7m", digits: 1 },
  { key: "dynamic_pressure_pa", label: "Dynamic pressure", unit: "Pa", digits: 0 },
  { key: "reynolds_number", label: "Reynolds", unit: "\u00d710\u2076", digits: 2, scale: 1e-6 },
  { key: "separation_x_m", label: "Separation x", unit: "m", digits: 3 },
  { key: "cp_min", label: "Cp min", unit: "", digits: 3 },
  { key: "cp_max", label: "Cp max", unit: "", digits: 3 },
  { key: "wake_shedding_hz", label: "Shedding", unit: "Hz", digits: 2 },
];

const TICKS = Array.from({ length: 36 }, (_, index) => index * 10);
const YAW_LIMIT = 180;

function clampYaw(value: number): number {
  if (value > YAW_LIMIT) return value - 360;
  if (value <= -YAW_LIMIT) return value + 360;
  return value;
}

function ProvenanceChips({ tag }: { tag: string | undefined }) {
  // The backend owns provenance. When a quantity arrives untagged, say so plainly rather than
  // dressing the gap up as a tag.
  if (!tag) return <span className="wt-no-provenance" title="The backend did not tag this quantity">&mdash;</span>;
  return (
    <span className="wt-chips">
      {tag.split("+").map((part) => (
        <em key={part} className={`wt-chip wt-chip-${part.trim()}`}>{part.trim()}</em>
      ))}
    </span>
  );
}

function YawDial({ yawDeg, onYawChange }: { yawDeg: number; onYawChange: (value: number) => void }) {
  const ref = useRef<SVGSVGElement>(null);
  const [dragging, setDragging] = useState(false);
  const labelId = useId();

  const angleFromEvent = useCallback((clientX: number, clientY: number): number | null => {
    const svg = ref.current;
    if (!svg) return null;
    const box = svg.getBoundingClientRect();
    const dx = clientX - (box.left + box.width / 2);
    const dy = clientY - (box.top + box.height / 2);
    if (Math.hypot(dx, dy) < 6) return null;
    // Screen y grows downward, so measuring from "up" gives a clockwise-positive turntable angle.
    return clampYaw(Math.round((Math.atan2(dx, -dy) * 180) / Math.PI));
  }, []);

  const grab = (event: ReactPointerEvent<SVGSVGElement>) => {
    // Pointer capture keeps the drag on this element, so no window listeners can leak.
    event.currentTarget.setPointerCapture(event.pointerId);
    event.currentTarget.focus();
    setDragging(true);
    const angle = angleFromEvent(event.clientX, event.clientY);
    if (angle !== null) onYawChange(angle);
  };

  const drag = (event: ReactPointerEvent<SVGSVGElement>) => {
    if (!dragging) return;
    const angle = angleFromEvent(event.clientX, event.clientY);
    if (angle !== null) onYawChange(angle);
  };

  const release = (event: ReactPointerEvent<SVGSVGElement>) => {
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
    setDragging(false);
  };

  const key = (event: KeyboardEvent<SVGSVGElement>) => {
    const steps: Record<string, number> = { ArrowRight: 1, ArrowUp: 5, ArrowLeft: -1, ArrowDown: -5, PageUp: 15, PageDown: -15 };
    if (event.key === "Home") {
      event.preventDefault();
      onYawChange(0);
      return;
    }
    const delta = steps[event.key];
    if (delta === undefined) return;
    event.preventDefault();
    onYawChange(clampYaw(yawDeg + delta));
  };

  const radians = (yawDeg * Math.PI) / 180;
  const handleX = 60 + Math.sin(radians) * 47;
  const handleY = 60 - Math.cos(radians) * 47;

  return (
    <div className="wt-dial">
      <span className="wt-dial-title" id={labelId}>Turn the car</span>
      <svg
        ref={ref}
        viewBox="0 0 120 120"
        className={dragging ? "wt-dial-face wt-dial-dragging" : "wt-dial-face"}
        role="slider"
        tabIndex={0}
        aria-labelledby={labelId}
        aria-valuemin={-180}
        aria-valuemax={180}
        aria-valuenow={yawDeg}
        aria-valuetext={`${yawDeg > 0 ? "+" : ""}${yawDeg} degrees`}
        onPointerDown={grab}
        onPointerMove={drag}
        onPointerUp={release}
        onPointerCancel={release}
        onKeyDown={key}
      >
        <circle className="wt-dial-ring" cx="60" cy="60" r="47" />
        <g className="wt-dial-ticks">
          {TICKS.map((tick) => {
            const angle = (tick * Math.PI) / 180;
            const major = tick % 45 === 0;
            const outer = 47;
            const inner = major ? 39 : 43.5;
            return (
              <line
                key={tick}
                className={major ? "wt-tick wt-tick-major" : "wt-tick"}
                x1={60 + Math.sin(angle) * inner}
                y1={60 - Math.cos(angle) * inner}
                x2={60 + Math.sin(angle) * outer}
                y2={60 - Math.cos(angle) * outer}
              />
            );
          })}
        </g>
        <path className="wt-dial-arc" d={describeArc(60, 60, 47, 0, yawDeg)} />
        <g transform={`rotate(${yawDeg} 60 60)`}>
          {/* Plan-view car glyph, nose up: the flow always runs top to bottom of the dial. */}
          <path className="wt-car-body" d="M60 30 C66 34 69 41 69.5 50 L70 70 C70 80 67 87 60 90 C53 87 50 80 50 70 L50.5 50 C51 41 54 34 60 30 Z" />
          <path className="wt-car-glass" d="M60 41 C63.5 43.5 65 47 65.3 52 L54.7 52 C55 47 56.5 43.5 60 41 Z" />
          <line className="wt-car-axis" x1="60" y1="24" x2="60" y2="30" />
        </g>
        <circle className="wt-dial-handle" cx={handleX} cy={handleY} r="6" />
      </svg>
      <strong className="wt-dial-value">{yawDeg > 0 ? "+" : ""}{yawDeg}&deg;</strong>
      <small>yaw &beta; &mdash; positive means wind arriving from the car&rsquo;s left</small>
    </div>
  );
}

function describeArc(cx: number, cy: number, radius: number, from: number, to: number): string {
  if (Math.abs(to - from) < 0.5) return "";
  const start = ((from - 90) * Math.PI) / 180;
  const end = ((to - 90) * Math.PI) / 180;
  const sweep = to > from ? 1 : 0;
  const large = Math.abs(to - from) > 180 ? 1 : 0;
  return [
    "M", cx + Math.cos(start) * radius, cy + Math.sin(start) * radius,
    "A", radius, radius, 0, large, sweep, cx + Math.cos(end) * radius, cy + Math.sin(end) * radius,
  ].join(" ");
}

export function WindTunnelHud({ yawDeg, windMps, measurement, onYawChange, onWindChange, surfaceCp, onSurfaceCpToggle, fidelityNote }: WindTunnelHudProps) {
  const values = measurement?.measurement ?? null;
  const provenance = measurement?.provenance ?? {};

  return (
    <aside className="wt-hud" aria-label="Wind tunnel controls">
      <YawDial yawDeg={Math.round(yawDeg)} onYawChange={onYawChange} />

      <label className="wt-wind">
        <span className="wt-section-title">Wind</span>
        <output className="wt-wind-value">{windMps.toFixed(1)}<i>m/s</i></output>
        <input
          type="range"
          min="0"
          max="60"
          step="0.1"
          value={windMps}
          aria-label="Free-stream wind speed in metres per second"
          onChange={(event) => onWindChange(Number(event.target.value))}
        />
        <small className="wt-wind-secondary">{(windMps * 3.6).toFixed(0)} km/h</small>
      </label>

      <div className="wt-data">
        <span className="wt-section-title">Data</span>
        {values ? (
          <dl className="wt-rows">
            {READOUT_ROWS.map((row) => (
              <div className="wt-row" key={row.key}>
                <dt>{row.label}</dt>
                <dd>
                  {(values[row.key] * (row.scale ?? 1)).toFixed(row.digits)}
                  {row.unit ? <i>{row.unit}</i> : null}
                </dd>
                <ProvenanceChips tag={provenance[row.key]} />
              </div>
            ))}
          </dl>
        ) : (
          <p className="wt-empty">No solve yet. Turn the dial or move the wind slider to run the panel solution at this operating point.</p>
        )}
      </div>

      <div className="wt-surface">
        <button
          type="button"
          className={surfaceCp ? "wt-toggle wt-toggle-on" : "wt-toggle"}
          aria-pressed={surfaceCp}
          onClick={() => onSurfaceCpToggle(!surfaceCp)}
        >
          Surface C<sub>p</sub>
        </button>
        {surfaceCp && values ? (
          <div className="wt-legend" aria-label="Surface pressure legend, fixed scale minus two to plus one">
            <i className="wt-legend-scale" />
            <span>-2.00</span>
            <span>0</span>
            <span>+1.00</span>
          </div>
        ) : null}
      </div>

      <p className="wt-fidelity">{fidelityNote}</p>
    </aside>
  );
}
