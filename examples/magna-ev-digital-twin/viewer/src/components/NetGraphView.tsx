import { useMemo, useState } from "react";
import type { PcbBoard } from "./PcbBoardView";

export type NetVariantKey = "conventional" | "circuitframe";
export type NetGraphVariant = NetVariantKey | "compare";
export type VehicleZone = "rear" | "centre" | "cabin" | "front";

export interface NetVariantDetail {
  conductor: string;
  section_mm2: number;
  length_m: number;
  mass_kg: number;
  resistance_mohm: number;
  drop_v: number;
  loss_w: number;
  connectors: number;
  splices: number;
  route: string;
}

export interface VehicleNet {
  id: string;
  name: string;
  domain: string;
  voltage_v: number;
  current_a: number;
  source_part_id: string;
  target_part_ids: string[];
  board_ids: string[];
  variants: Record<string, NetVariantDetail>;
  delta: { mass_kg: number; connectors: number; drop_v: number; length_m: number };
}

/** Structurally satisfied by the viewer's PartDefinition; `zone` overrides the declared zone map. */
export interface NetGraphPart {
  id: string;
  name: string;
  group?: string;
  zone?: string;
}

export interface NetGraphViewProps {
  nets: VehicleNet[];
  parts: NetGraphPart[];
  boards: PcbBoard[];
  selectedNetId: string | null;
  onSelectNet: (netId: string | null) => void;
  variant: NetGraphVariant;
}

const DOMAIN_COLOR: Record<string, string> = {
  HV: "#f0642d",
  LV: "#f3c461",
  DATA: "#22bed0",
  SENSOR: "#b58cf0",
  GND: "#7d888d",
};

/** Vehicle zone for every declared part id; anything unlisted falls back to `centre`. */
const PART_ZONE: Record<string, VehicleZone> = {
  "front-subframe": "front", "front-motor": "front", "front-inverter": "front", "front-zone-controller": "front",
  "heat-pump": "front", "lv-battery": "front", "dc-dc": "front", "steering": "front",
  "rear-subframe": "rear", "rear-motor": "rear", "rear-inverter": "rear", "rear-zone-controller": "rear",
  "charge-port": "rear", "onboard-charger": "rear", "reduction-gears": "rear",
  "cabin-zone-controller": "cabin", "seats": "cabin", "interior": "cabin", "restraints": "cabin",
  "glazing": "cabin", "closures": "cabin", "sensors": "cabin", "central-compute": "cabin",
};

const ZONES: { id: VehicleZone; label: string }[] = [
  { id: "rear", label: "REAR" },
  { id: "centre", label: "CENTRE" },
  { id: "cabin", label: "CABIN" },
  { id: "front", label: "FRONT" },
];

const W = 900;
const H = 540;
const LANE_TOP = 74;
const LANE_BOTTOM = 352;
const TRUNK_TOP = 404;
const TRUNK_BOTTOM = 512;
const NODE_W = 168;
const NODE_H = 24;

function roundedPath(waypoints: number[][], radius: number) {
  // Two nodes on the same row collapse a corner to zero length; rounding it would divide by zero and emit NaN.
  const points = waypoints.filter((p, i) => i === 0 || Math.hypot(p[0] - waypoints[i - 1][0], p[1] - waypoints[i - 1][1]) > 1e-6);
  if (points.length < 3) return `M ${points.map((p) => p.join(" ")).join(" L ")}`;
  let d = `M ${points[0][0]} ${points[0][1]}`;
  for (let i = 1; i < points.length - 1; i += 1) {
    const [px, py] = points[i - 1];
    const [cx, cy] = points[i];
    const [nx, ny] = points[i + 1];
    const a = Math.hypot(cx - px, cy - py);
    const b = Math.hypot(nx - cx, ny - cy);
    const r = Math.min(radius, a * 0.45, b * 0.45);
    d += ` L ${cx - ((cx - px) / a) * r} ${cy - ((cy - py) / a) * r}`;
    d += ` Q ${cx} ${cy} ${cx + ((nx - cx) / b) * r} ${cy + ((ny - cy) / b) * r}`;
  }
  const last = points[points.length - 1];
  return `${d} L ${last[0]} ${last[1]}`;
}

function pointAt(points: number[][], t: number) {
  const segments = points.slice(1).map((p, i) => Math.hypot(p[0] - points[i][0], p[1] - points[i][1]));
  const total = segments.reduce((a, b) => a + b, 0);
  let travelled = t * total;
  for (let i = 0; i < segments.length; i += 1) {
    if (travelled <= segments[i] || i === segments.length - 1) {
      const f = segments[i] === 0 ? 0 : travelled / segments[i];
      return [points[i][0] + (points[i + 1][0] - points[i][0]) * f, points[i][1] + (points[i + 1][1] - points[i][1]) * f];
    }
    travelled -= segments[i];
  }
  return points[0];
}

function VariantGraph({
  nets, nodes, variantKey, selectedNetId, hoverNetId, onSelectNet, onHover,
}: {
  nets: VehicleNet[];
  nodes: Record<string, { x: number; y: number; name: string; zone: VehicleZone }>;
  variantKey: NetVariantKey;
  selectedNetId: string | null;
  hoverNetId: string | null;
  onSelectNet: (netId: string | null) => void;
  onHover: (netId: string | null) => void;
}) {
  const active = hoverNetId ?? selectedNetId;
  const structural = variantKey === "circuitframe";

  const edges = nets.flatMap((net, netIndex) => {
    // Each net owns one trunk height and one lateral offset, so parallel runs never merge into a single line.
    const trunkY = TRUNK_TOP + ((netIndex + 0.5) * (TRUNK_BOTTOM - TRUNK_TOP)) / nets.length;
    const lateral = (netIndex - (nets.length - 1) / 2) * 9;
    return net.target_part_ids
      .filter((target) => nodes[target] && nodes[net.source_part_id])
      .map((target) => {
        const a = nodes[net.source_part_id];
        const b = nodes[target];
        const ax = a.x + (b.x >= a.x ? NODE_W / 2 : -NODE_W / 2);
        const bx = b.x + (a.x > b.x ? NODE_W / 2 : -NODE_W / 2);
        const waypoints = structural
          ? Math.abs(b.x - a.x) < 1
            ? [[ax, a.y], [ax + NODE_W / 2 + 18 + lateral, a.y], [ax + NODE_W / 2 + 18 + lateral, b.y], [bx, b.y]]
            : [[ax, a.y], [(ax + bx) / 2 + lateral, a.y], [(ax + bx) / 2 + lateral, b.y], [bx, b.y]]
          : [[ax, a.y], [ax + (b.x >= a.x ? 22 : -22), a.y], [ax + (b.x >= a.x ? 22 : -22), trunkY],
             [bx + (a.x > b.x ? 22 : -22), trunkY], [bx + (a.x > b.x ? 22 : -22), b.y], [bx, b.y]];
        return { key: `${net.id}->${target}`, net, detail: net.variants[variantKey], waypoints };
      });
  });

  return (
    <g>
      <g className="cv-spine">
        <rect x={14} y={TRUNK_TOP - 10} width={W - 28} height={TRUNK_BOTTOM - TRUNK_TOP + 20} />
        <text x={24} y={TRUNK_TOP - 18} className="cv-spine-label">
          {structural
            ? "NO HARNESS TRUNK — EVERY CONDUCTOR IS STRUCTURE"
            : "HARNESS TRUNK — ONE HEIGHT PER NET, CONNECTORS MARKED"}
        </text>
      </g>

      {edges.map(({ key, net, detail, waypoints }) => {
        const lit = active === net.id;
        const faded = active !== null && !lit;
        const stroke = DOMAIN_COLOR[net.domain] ?? "#7d888d";
        const width = 1.1 + 4.2 * Math.sqrt(net.current_a / 520);
        const marks = Math.min(detail.connectors, 6);
        return (
          <g key={key} opacity={faded ? 0.13 : 1}>
            <path
              d={roundedPath(waypoints, 16)}
              fill="none"
              stroke={stroke}
              strokeWidth={width}
              strokeLinecap="round"
              strokeOpacity={lit ? 1 : 0.68}
              className="cv-net-edge"
              onPointerEnter={() => onHover(net.id)}
              onPointerLeave={() => onHover(null)}
              onClick={() => onSelectNet(net.id === selectedNetId ? null : net.id)}
            >
              <title>{`${net.name} — ${net.domain}, ${net.current_a} A, ${detail.conductor}`}</title>
            </path>
            {Array.from({ length: marks }, (_, i) => {
              const [mx, my] = pointAt(waypoints, (i + 1) / (marks + 1));
              return <rect key={i} x={mx - 2.6} y={my - 2.6} width={5.2} height={5.2} fill="#0b0f11" stroke={stroke} strokeWidth={1} />;
            })}
          </g>
        );
      })}

      {Object.entries(nodes).map(([id, node]) => {
        const touching = active !== null && nets.some((n) => n.id === active && (n.source_part_id === id || n.target_part_ids.includes(id)));
        return (
          <g key={id} className="cv-net-node" opacity={active !== null && !touching ? 0.28 : 1}>
            <rect
              x={node.x - NODE_W / 2}
              y={node.y - NODE_H / 2}
              width={NODE_W}
              height={NODE_H}
              rx={2}
              fill="#111719"
              stroke={touching ? "#f0642d" : "rgba(232,238,236,.24)"}
            >
              <title>{`${node.name} — ${id}`}</title>
            </rect>
            <text x={node.x} y={node.y + 3.6} textAnchor="middle">
              {node.name.length > 25 ? `${node.name.slice(0, 24)}…` : node.name}
            </text>
          </g>
        );
      })}
    </g>
  );
}

export function NetGraphView({ nets, parts, boards, selectedNetId, onSelectNet, variant }: NetGraphViewProps) {
  const [hoverNetId, setHoverNetId] = useState<string | null>(null);
  // A net without both variant records cannot be compared, so it is reported rather than half-drawn.
  const drawable = nets.filter((n) => n.variants?.conventional && n.variants?.circuitframe);
  const incomplete = nets.length - drawable.length;

  const nodes = useMemo(() => {
    const partById = Object.fromEntries(parts.map((p) => [p.id, p]));
    const used = Array.from(new Set(drawable.flatMap((n) => [n.source_part_id, ...n.target_part_ids]))).filter((id) => partById[id]);
    const lanes: Record<VehicleZone, string[]> = { rear: [], centre: [], cabin: [], front: [] };
    // Deterministic: bucket by declared zone, then order by part id so the layout never moves between renders.
    for (const id of used.sort()) {
      const zone = (partById[id].zone ?? PART_ZONE[id] ?? "centre") as VehicleZone;
      lanes[zone in lanes ? zone : "centre"].push(id);
    }
    const out: Record<string, { x: number; y: number; name: string; zone: VehicleZone }> = {};
    ZONES.forEach((zone, index) => {
      const column = lanes[zone.id];
      const x = ((index + 0.5) * W) / ZONES.length;
      column.forEach((id, row) => {
        const span = LANE_BOTTOM - LANE_TOP;
        const y = column.length === 1 ? LANE_TOP + span / 2 : LANE_TOP + (row * span) / (column.length - 1);
        out[id] = { x, y, name: partById[id].name, zone: zone.id };
      });
    });
    return out;
  }, [drawable, parts]);

  if (drawable.length === 0 || parts.length === 0) {
    return (
      <section className="cv-panel cv-netgraph" aria-label="Vehicle electrical topology">
        <div className="cv-empty">
          <span className="eyebrow">NO TOPOLOGY</span>
          <p>
            {nets.length === 0
              ? "No vehicle nets were published, so there is no topology to draw."
              : parts.length === 0
                ? "Nets were published but no part list arrived, so no node can be placed. The diagram refuses to invent endpoints."
                : `All ${nets.length} published nets are missing a conventional or circuitframe conductor record, so no comparison can be drawn.`}
          </p>
        </div>
      </section>
    );
  }

  const activeNetId = hoverNetId ?? selectedNetId;
  const activeNet = drawable.find((n) => n.id === activeNetId) ?? null;
  const panels: NetVariantKey[] = variant === "compare" ? ["conventional", "circuitframe"] : [variant];
  const totals = (key: NetVariantKey) => ({
    mass: drawable.reduce((a, n) => a + n.variants[key].mass_kg, 0),
    connectors: drawable.reduce((a, n) => a + n.variants[key].connectors, 0),
    loss: drawable.reduce((a, n) => a + n.variants[key].loss_w, 0),
  });
  const carriedBy = activeNet
    ? boards.filter((b) => activeNet.board_ids.includes(b.id) || b.nets.some((n) => n.id === activeNet.id))
    : [];

  return (
    <section className="cv-panel cv-netgraph" aria-label="Vehicle electrical topology">
      <header className="cv-panel-head">
        <div>
          <span className="eyebrow">VEHICLE ELECTRICAL TOPOLOGY</span>
          <h3>{variant === "compare" ? "Harness versus structural conductors" : variant === "circuitframe" ? "Structural conductors" : "Conventional harness"}</h3>
          <p>
            Lanes are declared vehicle zones, not scale positions. Stroke width is conductor current; colour is the
            electrical domain.
            {incomplete > 0 && ` ${incomplete} of ${nets.length} published nets carry no conductor record for both configurations and are omitted.`}
          </p>
        </div>
        <div className="cv-legend">
          {Object.entries(DOMAIN_COLOR).map(([domain, color]) => (
            <span key={domain}>
              <i style={{ background: color }} />
              {domain}
            </span>
          ))}
        </div>
      </header>

      <div className={`cv-graph-grid${panels.length > 1 ? " cv-split" : ""}`}>
        {panels.map((key) => {
          const t = totals(key);
          return (
            <figure key={key} className="cv-graph-figure">
              <figcaption>
                <b>{key === "circuitframe" ? "CIRCUITFRAME" : "CONVENTIONAL"}</b>
                <span>{t.mass.toFixed(1)} kg conductor</span>
                <span>{t.connectors} connectors</span>
                <span>{t.loss.toFixed(0)} W loss at rated current</span>
              </figcaption>
              <svg viewBox={`0 0 ${W} ${H}`} className="cv-svg cv-graph-svg" role="img" aria-label={`${key} electrical topology`}>
                {ZONES.map((zone, index) => (
                  <g key={zone.id} className="cv-lane">
                    <rect x={(index * W) / ZONES.length} y={48} width={W / ZONES.length} height={LANE_BOTTOM - 20} />
                    <text x={((index + 0.5) * W) / ZONES.length} y={28} textAnchor="middle">
                      {zone.label}
                    </text>
                  </g>
                ))}
                {/* Both variants stay mounted so switching cross-fades rather than snapping. */}
                {(["conventional", "circuitframe"] as NetVariantKey[]).map((candidate) => (
                  <g key={candidate} className="cv-variant-layer" style={{ opacity: candidate === key ? 1 : 0 }} aria-hidden={candidate !== key}>
                    <VariantGraph
                      nets={drawable}
                      nodes={nodes}
                      variantKey={candidate}
                      selectedNetId={selectedNetId}
                      hoverNetId={hoverNetId}
                      onSelectNet={onSelectNet}
                      onHover={setHoverNetId}
                    />
                  </g>
                ))}
              </svg>
            </figure>
          );
        })}
      </div>

      <div className="cv-net-detail">
        <ul className="cv-list cv-net-picker" role="listbox" aria-label="Vehicle nets">
          {drawable.map((net) => (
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
                <i style={{ background: DOMAIN_COLOR[net.domain] ?? "#7d888d" }} />
                <b>{net.name}</b>
                <span>{net.domain}</span>
                <small>{net.current_a} A</small>
                <em>{net.delta.mass_kg > 0 ? "+" : ""}{net.delta.mass_kg.toFixed(2)} kg</em>
              </button>
            </li>
          ))}
        </ul>

        <div className="cv-net-readout" aria-live="polite">
          {activeNet ? (
            <>
              <h4>{activeNet.name}</h4>
              <p className="cv-note">
                {activeNet.voltage_v} V · {activeNet.current_a} A · {activeNet.source_part_id} →{" "}
                {activeNet.target_part_ids.join(", ")}
              </p>
              <table className="cv-compare">
                <thead>
                  <tr>
                    <th scope="col">quantity</th>
                    <th scope="col">conventional</th>
                    <th scope="col">circuitframe</th>
                  </tr>
                </thead>
                <tbody>
                  {([
                    ["conductor", (d: NetVariantDetail) => d.conductor],
                    ["length", (d: NetVariantDetail) => `${d.length_m.toFixed(2)} m`],
                    ["section", (d: NetVariantDetail) => `${d.section_mm2} mm²`],
                    ["mass", (d: NetVariantDetail) => `${d.mass_kg.toFixed(3)} kg`],
                    ["resistance", (d: NetVariantDetail) => `${d.resistance_mohm.toFixed(3)} mΩ`],
                    ["drop at rated I", (d: NetVariantDetail) => `${d.drop_v.toFixed(3)} V`],
                    ["loss", (d: NetVariantDetail) => `${d.loss_w.toFixed(1)} W`],
                    ["connectors / splices", (d: NetVariantDetail) => `${d.connectors} / ${d.splices}`],
                  ] as const).map(([label, pick]) => (
                    <tr key={label}>
                      <th scope="row">{label}</th>
                      <td>{pick(activeNet.variants.conventional)}</td>
                      <td>{pick(activeNet.variants.circuitframe)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <h5>Boards carrying this net</h5>
              {carriedBy.length > 0 ? (
                <ul className="cv-board-links">
                  {carriedBy.map((board) => {
                    const detail = board.nets.find((n) => n.id === activeNet.id);
                    return (
                      <li key={board.id}>
                        <b>{board.name}</b>
                        <span>{board.substrate_label}</span>
                        {detail && (
                          <small>
                            {detail.trace_count} traces · worst drop {detail.worst_drop_mv.toFixed(1)} mV
                          </small>
                        )}
                      </li>
                    );
                  })}
                </ul>
              ) : (
                <p className="cv-note">No published board carries this net — it runs entirely as cable or busbar.</p>
              )}
            </>
          ) : (
            <>
              <h4>Select a net</h4>
              <p className="cv-note">
                Hover an edge or pick from the list. Every quantity shown comes from the published payload; nothing is
                interpolated between the two configurations.
              </p>
            </>
          )}
        </div>
      </div>
    </section>
  );
}
