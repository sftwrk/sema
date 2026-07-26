import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

export interface PcbLayer {
  id: string;
  name: string;
  index: number;
  kind: string;
  copper_oz: number;
  copper_um: number;
  dielectric_mm: number;
  color: string;
  internal: boolean;
}

export interface PcbPin {
  number: string;
  at: number[];
  size: number[];
  net_id: string | null;
}

export interface PcbComponent {
  refdes: string;
  part_number: string;
  description: string;
  footprint: string;
  kind: string;
  center: number[];
  rotation: number;
  size: number[];
  layer: string;
  dissipation_w: number;
  pins: PcbPin[];
}

export interface PcbTrace {
  id: string;
  net_id: string;
  layer: string;
  width_mm: number;
  points: number[][];
  current_a: number;
  delta_t_c: number;
  length_mm: number;
  resistance_mohm: number;
  drop_mv: number;
  required_width_mm: number;
  compliant: boolean;
}

export interface PcbVia {
  id: string;
  net_id: string;
  at: number[];
  drill_mm: number;
  pad_mm: number;
  from_layer: string;
  to_layer: string;
  count: number;
}

export interface PcbPour {
  id: string;
  layer: string;
  net_id: string;
  label: string;
  points: number[][];
}

export interface PcbBoardNet {
  id: string;
  name: string;
  net_class: string;
  current_a: number;
  note: string;
  worst_drop_mv: number;
  trace_count: number;
  vehicle_net_id: string | null;
}

export interface PcbViolation {
  trace_id: string;
  net_id: string;
  layer: string;
  width_mm: number;
  required_width_mm: number;
  current_a: number;
  delta_t_c: number;
  deficit_mm: number;
  severity: string;
}

export interface PcbAnalysis {
  board_id: string;
  layer_count: number;
  component_count: number;
  pin_count: number;
  net_count: number;
  trace_count: number;
  via_count: number;
  routed_length_mm: number;
  copper_area_mm2: number;
  total_dissipation_w: number;
  worst_drop_mv: number;
  worst_drop_net_id: string;
  rule: string;
  violations: PcbViolation[];
  verdict: string;
}

export interface PcbBoard {
  id: string;
  name: string;
  part_id: string;
  zone: string;
  substrate: string;
  substrate_label: string;
  size: number[];
  corner_radius: number;
  summary: string;
  layers: PcbLayer[];
  components: PcbComponent[];
  traces: PcbTrace[];
  vias: PcbVia[];
  pours: PcbPour[];
  nets: PcbBoardNet[];
  analysis: PcbAnalysis;
  netlist: string;
}

export interface PcbBoardViewProps {
  board: PcbBoard | null;
  selectedNetId: string | null;
  onSelectNet: (netId: string | null) => void;
  showLayers: Record<string, boolean>;
  onToggleLayer: (layerId: string) => void;
}

const SUBSTRATE: Record<string, { fill: string; edge: string; hatch: string; label: string }> = {
  fr4: { fill: "#0d1912", edge: "#294636", hatch: "#16281e", label: "Etched copper on woven glass epoxy" },
  ims: { fill: "#111619", edge: "#37424a", hatch: "#1a2126", label: "Copper on thermal dielectric over aluminium" },
  "structural-sill": { fill: "#19120e", edge: "#4a3222", hatch: "#251a13", label: "Printed copper on a load-bearing extrusion" },
};
const FALLBACK_SUBSTRATE = { fill: "#12171a", edge: "#333c42", hatch: "#1b2226", label: "Unclassified substrate" };

const NET_CLASS_COLOR: Record<string, string> = {
  hv: "#f0642d",
  power: "#f3c461",
  data: "#22bed0",
  signal: "#7ee8df",
  sensor: "#b58cf0",
  ground: "#7d888d",
};

const PAD_COPPER = "#b98a55";
const LABEL_PX_PER_MM = 7;
const NICE_STEPS = [0.5, 1, 2, 5, 10, 20, 50, 100, 200, 500];

function fmt(value: number, digits = 2) {
  return value.toLocaleString("en-GB", { minimumFractionDigits: digits, maximumFractionDigits: digits });
}

/** Board millimetres to SVG user units: +y is up on the board, down in SVG. */
function polyline(height: number, points: number[][]) {
  return points.map(([x, y]) => `${x},${height - y}`).join(" ");
}

export function PcbBoardView({ board, selectedNetId, onSelectNet, showLayers, onToggleLayer }: PcbBoardViewProps) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState({ w: 960, h: 560 });
  const [view, setView] = useState({ k: 1, tx: 0, ty: 0 });
  const [drag, setDrag] = useState<{ x: number; y: number; tx: number; ty: number } | null>(null);
  const [hoverNetId, setHoverNetId] = useState<string | null>(null);
  const [hazard, setHazard] = useState<{ trace: PcbTrace; x: number; y: number } | null>(null);
  const [componentFilter, setComponentFilter] = useState("");
  const [netFilter, setNetFilter] = useState("");

  // Measured before paint so the board is never drawn once at the placeholder aspect and then jumped.
  useLayoutEffect(() => {
    const node = wrapRef.current;
    if (!node) return;
    const measure = (w: number, h: number) => {
      if (w > 0 && h > 0) setBox((prev) => (prev.w === w && prev.h === h ? prev : { w, h }));
    };
    const rect = node.getBoundingClientRect();
    measure(rect.width, rect.height);
    const observer = new ResizeObserver(([entry]) => measure(entry.contentRect.width, entry.contentRect.height));
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  const fit = useCallback(() => setView({ k: 1, tx: 0, ty: 0 }), []);
  useEffect(fit, [board?.id, fit]);

  const geom = useMemo(() => {
    const [bw, bh] = board ? board.size : [100, 60];
    const pad = Math.max(bw, bh) * 0.05;
    const aspect = box.w / Math.max(box.h, 1);
    let w = bw + pad * 2;
    let h = bh + pad * 2;
    if (w / h < aspect) w = h * aspect;
    else h = w / aspect;
    return { bw, bh, x: (bw - w) / 2, y: (bh - h) / 2, w, h, unitPx: box.w / w };
  }, [board, box]);

  const nets = board?.nets ?? [];
  const requestedNetId = hoverNetId ?? selectedNetId;
  const activeNet = nets.find((n) => n.id === requestedNetId) ?? null;
  // A net selected in another view may not exist here; never dim the whole board for a net this board does not carry.
  const activeNetId = activeNet?.id ?? null;

  const toBoard = useCallback(
    (event: { clientX: number; clientY: number }) => {
      const rect = wrapRef.current?.getBoundingClientRect();
      if (!rect) return { x: 0, y: 0 };
      const ux = geom.x + (event.clientX - rect.left) / geom.unitPx;
      const uy = geom.y + (event.clientY - rect.top) / geom.unitPx;
      return { x: (ux - view.tx) / view.k, y: (uy - view.ty) / view.k };
    },
    [geom, view],
  );

  const zoomAbout = useCallback((factor: number, ax: number, ay: number) => {
    setView((v) => {
      const k = Math.min(24, Math.max(0.5, v.k * factor));
      return { k, tx: ax - ((ax - v.tx) / v.k) * k, ty: ay - ((ay - v.ty) / v.k) * k };
    });
  }, []);

  const onWheel = useCallback(
    (event: React.WheelEvent) => {
      event.preventDefault();
      const rect = wrapRef.current?.getBoundingClientRect();
      if (!rect) return;
      const ax = geom.x + (event.clientX - rect.left) / geom.unitPx;
      const ay = geom.y + (event.clientY - rect.top) / geom.unitPx;
      zoomAbout(Math.exp(-event.deltaY * 0.0016), ax, ay);
    },
    [geom, zoomAbout],
  );

  const onKeyDown = useCallback(
    (event: React.KeyboardEvent) => {
      const step = 8 / view.k;
      const moves: Record<string, [number, number]> = {
        ArrowLeft: [step, 0],
        ArrowRight: [-step, 0],
        ArrowUp: [0, step],
        ArrowDown: [0, -step],
      };
      if (moves[event.key]) {
        event.preventDefault();
        const [dx, dy] = moves[event.key];
        setView((v) => ({ ...v, tx: v.tx + dx, ty: v.ty + dy }));
      } else if (event.key === "+" || event.key === "=") {
        event.preventDefault();
        zoomAbout(1.25, geom.x + geom.w / 2, geom.y + geom.h / 2);
      } else if (event.key === "-" || event.key === "_") {
        event.preventDefault();
        zoomAbout(0.8, geom.x + geom.w / 2, geom.y + geom.h / 2);
      } else if (event.key === "0") {
        event.preventDefault();
        fit();
      } else if (event.key === "Escape" && selectedNetId) {
        onSelectNet(null);
      }
    },
    [fit, geom, onSelectNet, selectedNetId, view.k, zoomAbout],
  );

  if (!board) {
    return (
      <section className="cv-panel cv-pcb" aria-label="PCB layout">
        <div className="cv-empty">
          <span className="eyebrow">NO BOARD LOADED</span>
          <p>
            The layout renderer has no <code>sema.circuitframe-pcb/v1</code> payload to draw. Nothing is inferred and
            nothing is drawn from memory — select a board once <code>/api/sema/pcb</code> has answered.
          </p>
        </div>
      </section>
    );
  }

  const skin = SUBSTRATE[board.substrate] ?? FALLBACK_SUBSTRATE;
  const { bw, bh } = geom;
  const scaleTarget = 110 / (geom.unitPx * view.k);
  const scaleMm = NICE_STEPS.find((s) => s >= scaleTarget) ?? NICE_STEPS[NICE_STEPS.length - 1];
  const labelSize = 11 / (view.k * geom.unitPx); // 11 px on screen at any zoom
  const showLabels = geom.unitPx * view.k >= LABEL_PX_PER_MM;
  const violationIds = new Set(board.analysis.violations.map((v) => v.trace_id));
  const visible = (layerId: string) => showLayers[layerId] !== false;
  const dim = (netId: string | null) => activeNetId !== null && netId !== activeNetId;

  const componentQuery = componentFilter.trim().toLowerCase();
  const shownComponents = board.components.filter(
    (c) =>
      componentQuery === "" ||
      `${c.refdes} ${c.part_number} ${c.footprint} ${c.description}`.toLowerCase().includes(componentQuery),
  );
  const netQuery = netFilter.trim().toLowerCase();
  const shownNets = nets.filter(
    (n) => netQuery === "" || `${n.id} ${n.name} ${n.net_class}`.toLowerCase().includes(netQuery),
  );
  const componentTouchesNet = (c: PcbComponent) => activeNetId !== null && c.pins.some((p) => p.net_id === activeNetId);

  return (
    <section className="cv-panel cv-pcb" aria-label={`PCB layout, ${board.name}`}>
      <header className="cv-panel-head">
        <div>
          <span className="eyebrow">{board.substrate_label}</span>
          <h3>{board.name}</h3>
          <p>{board.summary}</p>
        </div>
        <div className="cv-verdicts">
          <span className={`cv-chip ${board.analysis.violations.length ? "cv-warn" : "cv-ok"}`}>
            {board.analysis.violations.length ? `${board.analysis.violations.length} DRC` : "DRC CLEAR"}
          </span>
          <span className="cv-chip">{board.analysis.trace_count} TRACES</span>
          <span className="cv-chip">{fmt(board.analysis.total_dissipation_w, 1)} W</span>
        </div>
      </header>

      <div className="cv-pcb-body">
        <div className="cv-canvas-wrap">
          <div
            ref={wrapRef}
            className={`cv-canvas${drag ? " cv-dragging" : ""}`}
            onWheel={onWheel}
            onPointerDown={(e) => {
              if (e.button !== 0) return;
              (e.target as Element).setPointerCapture?.(e.pointerId);
              setDrag({ x: e.clientX, y: e.clientY, tx: view.tx, ty: view.ty });
            }}
            onPointerMove={(e) => {
              if (!drag) return;
              setView((v) => ({
                ...v,
                tx: drag.tx + (e.clientX - drag.x) / geom.unitPx,
                ty: drag.ty + (e.clientY - drag.y) / geom.unitPx,
              }));
            }}
            onPointerUp={() => setDrag(null)}
            onPointerLeave={() => {
              setDrag(null);
              setHoverNetId(null);
              setHazard(null);
            }}
          >
            <svg
              className="cv-svg"
              viewBox={`${geom.x} ${geom.y} ${geom.w} ${geom.h}`}
              preserveAspectRatio="xMidYMid meet"
              role="img"
              tabIndex={0}
              aria-label={`${board.name} copper layout, ${board.analysis.trace_count} traces on ${board.analysis.layer_count} layers. Arrow keys pan, plus and minus zoom, zero fits.`}
              onKeyDown={onKeyDown}
            >
              <defs>
                <pattern id={`cv-hatch-${board.id}`} width="2.4" height="2.4" patternTransform="rotate(45)" patternUnits="userSpaceOnUse">
                  <line x1="0" y1="0" x2="0" y2="2.4" stroke={skin.hatch} strokeWidth="1.1" />
                </pattern>
              </defs>
              <g transform={`translate(${view.tx} ${view.ty}) scale(${view.k})`}>
                <rect
                  x={0}
                  y={0}
                  width={bw}
                  height={bh}
                  rx={board.corner_radius}
                  fill={skin.fill}
                  stroke={skin.edge}
                  strokeWidth={0.45 / view.k}
                />
                <rect x={0} y={0} width={bw} height={bh} rx={board.corner_radius} fill={`url(#cv-hatch-${board.id})`} opacity={0.5} />

                {board.pours.filter((p) => visible(p.layer)).map((pour) => {
                  const layer = board.layers.find((l) => l.id === pour.layer);
                  return (
                    <polygon
                      key={pour.id}
                      points={polyline(bh, pour.points)}
                      fill={layer?.color ?? "#6c7b82"}
                      opacity={dim(pour.net_id) ? 0.05 : 0.12}
                      stroke={layer?.color ?? "#6c7b82"}
                      strokeWidth={0.3 / view.k}
                      strokeOpacity={0.35}
                    >
                      <title>{`${layer?.name ?? pour.layer} — ${pour.net_id}${pour.label ? ` (${pour.label})` : ""}`}</title>
                    </polygon>
                  );
                })}

                {board.layers
                  .filter((l) => visible(l.id))
                  .slice()
                  .sort((a, b) => b.index - a.index)
                  .map((layer) => (
                    <g key={layer.id}>
                      {board.traces
                        .filter((t) => t.layer === layer.id)
                        .map((trace) => {
                          const faded = dim(trace.net_id);
                          const bad = violationIds.has(trace.id);
                          return (
                            <g key={trace.id}>
                              {bad && (
                                <polyline
                                  points={polyline(bh, trace.points)}
                                  fill="none"
                                  stroke="#e2523f"
                                  strokeWidth={trace.width_mm + 1.1 / view.k}
                                  strokeLinecap={trace.width_mm > 4 ? "butt" : "round"}
                                  strokeLinejoin="round"
                                  strokeDasharray={`${2.4 / view.k} ${1.6 / view.k}`}
                                  opacity={faded ? 0.35 : 0.95}
                                />
                              )}
                              <polyline
                                className="cv-trace"
                                points={polyline(bh, trace.points)}
                                fill="none"
                                stroke={layer.color}
                                strokeWidth={trace.width_mm}
                                strokeLinecap={trace.width_mm > 4 ? "butt" : "round"}
                                strokeLinejoin="round"
                                opacity={faded ? 0.14 : activeNetId === trace.net_id ? 1 : layer.kind === "plane" ? 0.5 : 0.86}
                                onPointerEnter={(e) => {
                                  setHoverNetId(trace.net_id);
                                  if (bad) {
                                    const rect = wrapRef.current?.getBoundingClientRect();
                                    setHazard({ trace, x: e.clientX - (rect?.left ?? 0), y: e.clientY - (rect?.top ?? 0) });
                                  }
                                }}
                                onPointerLeave={() => setHazard(null)}
                                onClick={() => onSelectNet(trace.net_id === selectedNetId ? null : trace.net_id)}
                              >
                                <title>
                                  {bad
                                    ? `${trace.id} — IPC-2221B needs ${fmt(trace.required_width_mm)} mm at ${fmt(trace.current_a, 1)} A / ${fmt(trace.delta_t_c, 0)} °C rise, drawn ${fmt(trace.width_mm)} mm`
                                    : `${trace.net_id} on ${layer.name} — ${fmt(trace.width_mm)} mm, ${fmt(trace.current_a, 1)} A, ${fmt(trace.drop_mv, 1)} mV`}
                                </title>
                              </polyline>
                            </g>
                          );
                        })}
                    </g>
                  ))}

                {board.vias
                  .filter((v) => visible(v.from_layer) || visible(v.to_layer))
                  .map((via) => (
                    <g key={via.id} opacity={dim(via.net_id) ? 0.2 : 1}>
                      <circle
                        cx={via.at[0]}
                        cy={bh - via.at[1]}
                        r={(via.pad_mm + via.drill_mm) / 4}
                        fill="none"
                        stroke={PAD_COPPER}
                        strokeWidth={(via.pad_mm - via.drill_mm) / 2}
                      />
                      <circle cx={via.at[0]} cy={bh - via.at[1]} r={via.drill_mm / 2} fill="#080b0c" />
                      <title>{`${via.count} × via ${fmt(via.drill_mm, 2)} mm drill, ${via.from_layer} → ${via.to_layer}, ${via.net_id}`}</title>
                    </g>
                  ))}

                {board.components
                  .filter((c) => visible(c.layer) || c.pins.some((p) => p.net_id && !dim(p.net_id)))
                  .map((component) => {
                    const lit = componentTouchesNet(component);
                    return (
                      <g key={component.refdes} opacity={activeNetId !== null && !lit ? 0.34 : 1}>
                        <rect
                          x={component.center[0] - component.size[0] / 2}
                          y={bh - component.center[1] - component.size[1] / 2}
                          width={component.size[0]}
                          height={component.size[1]}
                          fill="rgba(232,238,236,.045)"
                          stroke={lit ? "#f0642d" : "rgba(232,238,236,.45)"}
                          strokeWidth={(lit ? 0.4 : 0.22) / view.k}
                        />
                        {component.pins.map((pin) => (
                          <rect
                            key={pin.number}
                            x={pin.at[0] - pin.size[0] / 2}
                            y={bh - pin.at[1] - pin.size[1] / 2}
                            width={pin.size[0]}
                            height={pin.size[1]}
                            rx={Math.min(pin.size[0], pin.size[1]) * 0.22}
                            fill={pin.net_id && pin.net_id === activeNetId ? "#ffd7a8" : PAD_COPPER}
                            opacity={pin.net_id && dim(pin.net_id) ? 0.3 : activeNetId && !pin.net_id ? 0.35 : 0.92}
                          />
                        ))}
                        <circle
                          cx={component.center[0] - component.size[0] / 2 - 0.6 / view.k}
                          cy={bh - component.center[1] + component.size[1] / 2 + 0.6 / view.k}
                          r={0.45 / view.k}
                          fill="rgba(232,238,236,.5)"
                        />
                        {showLabels && (
                          <text
                            x={component.center[0]}
                            y={bh - component.center[1] + labelSize * 0.36}
                            style={{ fontSize: `${labelSize}px` }}
                            textAnchor="middle"
                            fill="rgba(240,244,242,.86)"
                            className="cv-refdes"
                          >
                            {component.refdes}
                          </text>
                        )}
                      </g>
                    );
                  })}
              </g>
            </svg>

            {hazard && (
              <div className="cv-tooltip" style={{ left: Math.min(hazard.x + 14, box.w - 250), top: Math.max(hazard.y - 74, 6) }} role="status">
                <strong>IPC-2221B width violation</strong>
                <span>{hazard.trace.id}</span>
                <span>
                  required {fmt(hazard.trace.required_width_mm)} mm at {fmt(hazard.trace.current_a, 1)} A,{" "}
                  {fmt(hazard.trace.delta_t_c, 0)} °C rise
                </span>
                <span className="cv-tooltip-bad">drawn {fmt(hazard.trace.width_mm)} mm</span>
              </div>
            )}

            <div className="cv-canvas-controls">
              <button type="button" onClick={() => zoomAbout(1.3, geom.x + geom.w / 2, geom.y + geom.h / 2)} aria-label="Zoom in">
                +
              </button>
              <button type="button" onClick={() => zoomAbout(0.77, geom.x + geom.w / 2, geom.y + geom.h / 2)} aria-label="Zoom out">
                −
              </button>
              <button type="button" onClick={fit} className="cv-fit">
                FIT
              </button>
            </div>

            <div className="cv-scalebar">
              <i style={{ width: `${scaleMm * geom.unitPx * view.k}px` }} />
              <span>{scaleMm < 1 ? `${scaleMm * 1000} µm` : `${scaleMm} mm`}</span>
              <em>{fmt(view.k, 2)}×</em>
            </div>

            <p className="cv-live" aria-live="polite">
              {activeNet
                ? `${activeNet.name} selected — ${activeNet.net_class}, ${fmt(activeNet.current_a, 1)} A, worst drop ${fmt(activeNet.worst_drop_mv, 1)} mV across ${activeNet.trace_count} traces`
                : requestedNetId
                  ? `${requestedNetId} is not routed on this board`
                  : "No net selected"}
            </p>
          </div>
        </div>

        <aside className="cv-rail">
          <div className="cv-rail-block">
            <div className="cv-rail-head">
              <h4>Layer stack</h4>
              <span>{board.layers.length}</span>
            </div>
            <ul className="cv-stack">
              {board.layers.map((layer) => (
                <li key={layer.id}>
                  {layer.kind === "base" ? (
                    <span className="cv-stack-static" title="Non-conductive base — nothing to toggle">
                      <i style={{ background: layer.color, opacity: 0.4 }} />
                      <b>{layer.name}</b>
                    </span>
                  ) : (
                    <label>
                      <input type="checkbox" checked={visible(layer.id)} onChange={() => onToggleLayer(layer.id)} />
                      <i style={{ background: layer.color }} />
                      <b>{layer.name}</b>
                    </label>
                  )}
                  <small>
                    {layer.copper_oz > 0 ? `${fmt(layer.copper_oz, 2)} oz · ${fmt(layer.copper_um, 0)} µm` : "no copper"}
                    {layer.dielectric_mm > 0 ? ` · ${fmt(layer.dielectric_mm, 2)} mm dielectric` : ""}
                    {layer.internal ? " · internal" : ""}
                  </small>
                </li>
              ))}
            </ul>
          </div>

          <div className="cv-rail-block">
            <div className="cv-rail-head">
              <h4>Components</h4>
              <span>{shownComponents.length}/{board.components.length}</span>
            </div>
            <input
              className="cv-filter"
              value={componentFilter}
              placeholder="filter refdes, part, footprint"
              aria-label="Filter components"
              onChange={(e) => setComponentFilter(e.target.value)}
            />
            <ul className="cv-list">
              {shownComponents.map((component) => {
                const netId = component.pins.find((p) => p.net_id)?.net_id ?? null;
                return (
                  <li key={component.refdes}>
                    <button
                      type="button"
                      className={componentTouchesNet(component) ? "cv-lit" : ""}
                      onPointerEnter={() => setHoverNetId(netId)}
                      onPointerLeave={() => setHoverNetId(null)}
                      onFocus={() => setHoverNetId(netId)}
                      onBlur={() => setHoverNetId(null)}
                      onClick={() => onSelectNet(netId === selectedNetId ? null : netId)}
                    >
                      <b>{component.refdes}</b>
                      <span>{component.part_number}</span>
                      <small>{component.footprint}</small>
                      <em>{component.dissipation_w > 0 ? `${fmt(component.dissipation_w, 1)} W` : "—"}</em>
                    </button>
                  </li>
                );
              })}
              {shownComponents.length === 0 && <li className="cv-list-empty">No component matches “{componentFilter}”.</li>}
            </ul>
          </div>

          <div className="cv-rail-block">
            <div className="cv-rail-head">
              <h4>Nets</h4>
              <span>{shownNets.length}/{nets.length}</span>
            </div>
            <input
              className="cv-filter"
              value={netFilter}
              placeholder="filter net, class"
              aria-label="Filter nets"
              onChange={(e) => setNetFilter(e.target.value)}
            />
            <ul className="cv-list" role="listbox" aria-label="Board nets">
              {shownNets.map((net) => (
                <li key={net.id}>
                  <button
                    type="button"
                    role="option"
                    aria-selected={net.id === selectedNetId}
                    className={net.id === selectedNetId ? "cv-lit" : ""}
                    onPointerEnter={() => setHoverNetId(net.id)}
                    onPointerLeave={() => setHoverNetId(null)}
                    onFocus={() => setHoverNetId(net.id)}
                    onBlur={() => setHoverNetId(null)}
                    onClick={() => onSelectNet(net.id === selectedNetId ? null : net.id)}
                  >
                    <i style={{ background: NET_CLASS_COLOR[net.net_class] ?? "#7d888d" }} />
                    <b>{net.name}</b>
                    <span>{net.net_class}</span>
                    <small>{fmt(net.current_a, 1)} A</small>
                    <em>{fmt(net.worst_drop_mv, 1)} mV</em>
                  </button>
                </li>
              ))}
              {shownNets.length === 0 && <li className="cv-list-empty">No net matches “{netFilter}”.</li>}
            </ul>
          </div>

          <div className="cv-rail-block">
            <div className="cv-rail-head">
              <h4>Rule check</h4>
              <span>{board.analysis.violations.length}</span>
            </div>
            <p className="cv-note">{board.analysis.rule}</p>
            {board.analysis.violations.map((violation) => (
              <p key={violation.trace_id} className="cv-violation">
                <b>{violation.trace_id}</b> on {violation.layer}: needs {fmt(violation.required_width_mm)} mm for{" "}
                {fmt(violation.current_a, 1)} A at {fmt(violation.delta_t_c, 0)} °C rise, drawn {fmt(violation.width_mm)} mm
                ({fmt(violation.deficit_mm)} mm short).
              </p>
            ))}
            {board.analysis.violations.length === 0 && <p className="cv-note cv-ok">{board.analysis.verdict}</p>}
          </div>
        </aside>
      </div>
    </section>
  );
}
