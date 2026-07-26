import { useMemo, useState } from "react";

export interface AssemblyFrame {
  origin: string;
  x: string;
  y: string;
  z: string;
  front_axle_x_m: number;
  rear_axle_x_m: number;
  half_track_m: number;
  wheel_radius_m: number;
  wheelbase_m: number;
  length_m: number;
  width_m: number;
  height_m: number;
  nose_x_m: number;
  tail_x_m: number;
  ride_height_m: number;
}

export interface MassProperties {
  total_mass_kg: number;
  sprung_mass_kg: number;
  unsprung_mass_kg: number;
  cg_x_m: number;
  cg_y_m: number;
  cg_z_m: number;
  ixx_kg_m2: number;
  iyy_kg_m2: number;
  izz_kg_m2: number;
  front_axle_load_kg: number;
  rear_axle_load_kg: number;
  front_mass_fraction: number;
  wheelbase_m: number;
  cg_height_m: number;
  part_count: number;
  instance_count: number;
  closure_residual_kg: number;
}

export interface AssemblyPlacement {
  part_id: string;
  name: string;
  group: string;
  pattern: string;
  instances: number;
  mass_kg: number;
  centre: number[];
  extent: number[];
  span: number[];
  instance_centres: number[][];
  unsprung_fraction: number;
}

export interface AssemblyPort {
  id: string;
  part: string;
  kind: string;
  mate_port: string | null;
  required: boolean;
  terminated: boolean;
}

export interface AssemblyMate {
  id: string;
  port_a: string;
  port_b: string;
  kind: string;
  preload_n: number;
  sealed: boolean;
  serviceable: boolean;
  robot_accessible: boolean;
}

export interface AssemblyJoint {
  id: string;
  name: string;
  kind: string;
  parent_part: string;
  child_part: string;
  parent_link: string;
  child_link: string;
  axis: number[];
  origin: number[];
  limit_lower: number | null;
  limit_upper: number | null;
  ratio: number;
  dof: number;
  corner: string | null;
  loop_closing: boolean;
}

export interface LoadReaction {
  index: number;
  part_id: string;
  role: string;
  force_n: number;
  moment_nm: number;
}

export interface LoadPath {
  id: string;
  name: string;
  kind: string;
  part_ids: string[];
  rated_load_n: number;
  applied_n: number;
  reaction_n: number;
  residual_n: number;
  peak_force_n: number;
  utilisation: number;
  reactions: LoadReaction[];
}

export interface CornerMobility {
  corner: string;
  links: number;
  joints: number;
  joint_dof_sum: number;
  gross_mobility: number;
  idle_dof: number;
  effective_mobility: number;
  expected_mobility: number;
  independent_loops: number;
  ok: boolean;
}

export interface AssemblyChecks {
  mobility_ok: boolean;
  ports_terminated: boolean;
  equilibrium_residual_n: number;
  mass_closure_residual_kg: number;
  unterminated_required_ports: number;
  open_optional_ports: number;
  port_count: number;
  mate_count: number;
  joint_count: number;
  placement_count: number;
  load_path_count: number;
}

export interface AssemblyExport {
  schema: string;
  configuration_variant: string;
  frame: AssemblyFrame;
  mass_properties: MassProperties;
  placements: AssemblyPlacement[];
  ports: AssemblyPort[];
  mates: AssemblyMate[];
  joints: AssemblyJoint[];
  load_paths: LoadPath[];
  mobility: CornerMobility[];
  checks: AssemblyChecks;
}

export interface AssemblyGraphViewProps {
  assembly: AssemblyExport | null;
  selectedPartId: string | null;
  onSelectPart: (partId: string | null) => void;
}

/** Stroke recipe per joint kind: the dash pattern carries the type, never colour alone. */
const JOINT_STYLE: Record<string, { dash: string; width: number; color: string; glyph: string; label: string }> = {
  revolute: { dash: "", width: 1.5, color: "#22bed0", glyph: "circle", label: "revolute" },
  prismatic: { dash: "8 4", width: 1.5, color: "#7ee8df", glyph: "bar", label: "prismatic" },
  spherical: { dash: "1.5 3.5", width: 1.7, color: "#b58cf0", glyph: "ring", label: "spherical" },
  cylindrical: { dash: "10 3 2 3", width: 1.5, color: "#8fd0e8", glyph: "bar", label: "cylindrical" },
  gear: { dash: "6 2 1.5 2", width: 1.8, color: "#f3c461", glyph: "gear", label: "gear" },
  fixed: { dash: "", width: 2.6, color: "#8f9a9f", glyph: "none", label: "fixed" },
  rigid_bond: { dash: "", width: 3.4, color: "#f0642d", glyph: "none", label: "rigid bond" },
};
const FALLBACK_JOINT = { dash: "4 4", width: 1.4, color: "#8f9a9f", glyph: "none", label: "unclassified" };

const GROUP_TINT: Record<string, string> = {
  body: "#586d76", chassis: "#6f7f86", energy: "#f3c461", drive: "#f0642d", motion: "#22bed0",
  control: "#7ee8df", thermal: "#5fb0a4", electrical: "#e8a33d", cabin: "#8a8f7e", safety: "#b58cf0",
  manufacturing: "#767c80",
};

const CORNER_SCOPES = [
  { id: "all", label: "ALL" },
  { id: "front-left", label: "FL" },
  { id: "front-right", label: "FR" },
  { id: "rear-left", label: "RL" },
  { id: "rear-right", label: "RR" },
  { id: "structure", label: "STRUCTURE" },
];

const GRAPH_W = 900;
const NODE_W = 116;
const ROW_H = 34;

export function AssemblyGraphView({ assembly, selectedPartId, onSelectPart }: AssemblyGraphViewProps) {
  const [scope, setScope] = useState("all");
  const [loadPathId, setLoadPathId] = useState<string | null>(null);
  const [hoverJointId, setHoverJointId] = useState<string | null>(null);

  const graph = useMemo(() => {
    if (!assembly) return null;
    const joints = assembly.joints.filter((j) =>
      scope === "all" ? true : scope === "structure" ? j.corner === null : j.corner === scope,
    );
    const partOfLink: Record<string, string> = {};
    const adjacency: Record<string, string[]> = {};
    for (const joint of joints) {
      partOfLink[joint.parent_link] = joint.parent_part;
      partOfLink[joint.child_link] = joint.child_part;
      (adjacency[joint.parent_link] ??= []).push(joint.child_link);
      (adjacency[joint.child_link] ??= []).push(joint.parent_link);
    }
    // Deterministic layering: breadth-first from the body datum, ties broken by link id.
    const depth: Record<string, number> = {};
    const roots = ["body-datum", ...Object.keys(adjacency).sort()].filter((id) => adjacency[id]);
    for (const root of roots) {
      if (depth[root] !== undefined) continue;
      depth[root] = 0;
      const queue = [root];
      while (queue.length > 0) {
        const current = queue.shift() as string;
        for (const next of [...adjacency[current]].sort()) {
          if (depth[next] === undefined) {
            depth[next] = depth[current] + 1;
            queue.push(next);
          }
        }
      }
    }
    const columns: Record<number, string[]> = {};
    for (const id of Object.keys(depth).sort()) (columns[depth[id]] ??= []).push(id);
    const depths = Object.keys(columns).map(Number).sort((a, b) => a - b);
    const rows = Math.max(1, ...depths.map((d) => columns[d].length));
    const nodes: Record<string, { x: number; y: number; part: string; label: string }> = {};
    depths.forEach((d, index) => {
      const column = columns[d];
      const x = 70 + (index * (GRAPH_W - 150)) / Math.max(1, depths.length - 1);
      column.forEach((id, row) => {
        nodes[id] = { x, y: 40 + (row + (rows - column.length) / 2) * ROW_H, part: partOfLink[id], label: id };
      });
    });
    return { joints, nodes, height: 60 + rows * ROW_H };
  }, [assembly, scope]);

  if (!assembly) {
    return (
      <section className="cv-panel cv-assembly" aria-label="Assembly and load paths">
        <div className="cv-empty">
          <span className="eyebrow">NO ASSEMBLY MODEL</span>
          <p>
            No <code>sema.circuitframe-assembly/v1</code> payload is loaded, so there are no placements, joints or load
            paths to draw. The panel stays empty rather than showing a guessed vehicle.
          </p>
        </div>
      </section>
    );
  }

  const { frame, mass_properties: mass, placements, checks, mobility } = assembly;
  const activePath = assembly.load_paths.find((p) => p.id === loadPathId) ?? null;
  const partPorts = assembly.ports.filter((p) => p.part === selectedPartId);
  const partPortIds = partPorts.map((p) => p.id);
  const partMates = assembly.mates.filter((m) => partPortIds.includes(m.port_a) || partPortIds.includes(m.port_b));
  const partJoints = assembly.joints.filter((j) => j.parent_part === selectedPartId || j.child_part === selectedPartId);
  const partPaths = assembly.load_paths.filter((p) => selectedPartId !== null && p.part_ids.includes(selectedPartId));
  // A contact-patch reaction acts on the ground plane, not at the tire centroid.
  const reactionPoint = (reaction: LoadReaction) => {
    const centre = placements.find((p) => p.part_id === reaction.part_id)?.centre;
    return centre ? [centre[0], centre[1], reaction.role.includes("contact patch") ? 0 : centre[2]] : null;
  };

  const x0 = frame.tail_x_m - 0.22;
  const x1 = frame.nose_x_m + 0.22;
  const SIDE_W = 620;
  const s = SIDE_W / (x1 - x0);
  const zTop = frame.height_m + 0.18;
  const sideH = zTop * s + 26;
  const planH = frame.width_m * s + 34;
  const px = (x: number) => (x - x0) * s;
  const pz = (z: number) => (zTop - z) * s;
  const py = (y: number) => planH / 2 - y * s;
  // A part whose box spans most of the vehicle is a distributed system, not a discrete lump: outline it, never fill it.
  const spread = placements.map((placement) => ({
    placement,
    diffuse: placement.pattern === "distributed",
    bulk: placement.extent[0] * placement.extent[1] * placement.extent[2],
  }));
  // Largest first so small, dense hardware stays legible on top.
  const ordered = spread.slice().sort((a, b) => b.bulk - a.bulk);
  const project = (centres: number[][], drop: number) => {
    const seen = new Set<string>();
    return centres.filter((c) => {
      const key = c.filter((_, i) => i !== drop).map((v) => v.toFixed(3)).join(",");
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
  };

  return (
    <section className="cv-panel cv-assembly" aria-label="Assembly, joints and load paths">
      <header className="cv-panel-head">
        <div>
          <span className="eyebrow">MECHANICAL ASSEMBLY · {assembly.configuration_variant.toUpperCase()}</span>
          <h3>How the parts fit and carry load</h3>
          <p>
            {frame.origin}; {frame.x} +x, {frame.y} +y, {frame.z} +z. {checks.placement_count} placements,{" "}
            {checks.joint_count} joints, {checks.mate_count} mates.
          </p>
        </div>
        <div className="cv-verdicts">
          <span className={`cv-chip ${checks.mobility_ok ? "cv-ok" : "cv-warn"}`}>
            GRÜBLER {mobility.every((m) => m.ok) ? "MATCHED" : "MISMATCH"}
          </span>
          <span className={`cv-chip ${checks.unterminated_required_ports === 0 ? "cv-ok" : "cv-warn"}`}>
            PORTS {checks.port_count - checks.open_optional_ports}/{checks.port_count}
          </span>
          <span className={`cv-chip ${Math.abs(checks.mass_closure_residual_kg) < 0.05 ? "cv-ok" : "cv-warn"}`}>
            MASS Δ {checks.mass_closure_residual_kg.toFixed(2)} kg
          </span>
        </div>
      </header>

      <div className="cv-assembly-body">
        <div className="cv-views">
          <figure className="cv-view">
            <figcaption>
              SIDE ELEVATION · x–z
              <span>
                {mass.front_axle_load_kg.toFixed(0)} kg front / {mass.rear_axle_load_kg.toFixed(0)} kg rear ·{" "}
                {(mass.front_mass_fraction * 100).toFixed(1)}% front
              </span>
            </figcaption>
            <svg viewBox={`0 0 ${SIDE_W} ${sideH}`} className="cv-svg" role="img" aria-label="Vehicle side elevation from declared placements">
              <rect
                className="cv-envelope"
                x={px(frame.tail_x_m)}
                y={pz(frame.height_m)}
                width={(frame.nose_x_m - frame.tail_x_m) * s}
                height={frame.height_m * s}
              />
              <line className="cv-ground" x1={0} y1={pz(0)} x2={SIDE_W} y2={pz(0)} />
              {[frame.front_axle_x_m, frame.rear_axle_x_m].map((ax) => (
                <line key={ax} className="cv-axle-line" x1={px(ax)} y1={pz(zTop)} x2={px(ax)} y2={pz(-0.06)} />
              ))}
              {ordered.map(({ placement, diffuse }) =>
                project(placement.instance_centres, 1).map((centre, index) => {
                  const lit = placement.part_id === selectedPartId;
                  return (
                    <rect
                      key={`${placement.part_id}-${index}`}
                      className="cv-box"
                      x={px(centre[0] - placement.extent[0] / 2)}
                      y={pz(centre[2] + placement.extent[2] / 2)}
                      width={placement.extent[0] * s}
                      height={placement.extent[2] * s}
                      fill={diffuse && !lit ? "none" : GROUP_TINT[placement.group] ?? "#6f7f86"}
                      fillOpacity={lit ? 0.36 : selectedPartId ? 0.04 : 0.17}
                      stroke={lit ? "#f0642d" : diffuse ? GROUP_TINT[placement.group] ?? "#6f7f86" : "rgba(232,238,236,.3)"}
                      strokeOpacity={lit ? 1 : diffuse ? 0.3 : 0.7}
                      strokeDasharray={diffuse && !lit ? "3 4" : undefined}
                      strokeWidth={lit ? 1.6 : 0.7}
                      onClick={() => onSelectPart(placement.part_id === selectedPartId ? null : placement.part_id)}
                    >
                      <title>{`${placement.name} — ${placement.mass_kg} kg over ${placement.instances} · ${placement.pattern}`}</title>
                    </rect>
                  );
                }),
              )}
              {[frame.front_axle_x_m, frame.rear_axle_x_m].map((ax) => (
                <g key={ax} className="cv-axle">
                  <circle cx={px(ax)} cy={pz(frame.wheel_radius_m)} r={frame.wheel_radius_m * s} />
                  <circle cx={px(ax)} cy={pz(frame.wheel_radius_m)} r={2} />
                </g>
              ))}
              {activePath && (
                <g className="cv-loadpath">
                  <polyline
                    points={activePath.reactions
                      .map((reaction, index) => {
                        const c = reactionPoint(reaction);
                        return c ? `${px(c[0])},${pz(c[2]) - index * 3}` : "";
                      })
                      .filter(Boolean)
                      .join(" ")}
                  />
                  {activePath.reactions.map((reaction, index) => {
                    const c = reactionPoint(reaction);
                    if (!c) return null;
                    return (
                      <circle
                        key={reaction.index}
                        cx={px(c[0])}
                        cy={pz(c[2]) - index * 3}
                        r={3 + 5 * Math.sqrt(reaction.force_n / activePath.peak_force_n)}
                      >
                        <title>{`${reaction.role} — ${(reaction.force_n / 1000).toFixed(2)} kN`}</title>
                      </circle>
                    );
                  })}
                </g>
              )}
              <g className="cv-cg">
                <circle cx={px(mass.cg_x_m)} cy={pz(mass.cg_z_m)} r={7} />
                <path d={`M ${px(mass.cg_x_m)} ${pz(mass.cg_z_m)} l 7 0 a 7 7 0 0 0 -7 -7 z`} />
                <path d={`M ${px(mass.cg_x_m)} ${pz(mass.cg_z_m)} l -7 0 a 7 7 0 0 0 7 7 z`} />
                <text x={px(mass.cg_x_m) + 12} y={pz(mass.cg_z_m) - 8}>
                  CG {mass.cg_x_m.toFixed(3)}, {mass.cg_z_m.toFixed(3)} m
                </text>
              </g>
            </svg>
          </figure>

          <figure className="cv-view">
            <figcaption>
              PLAN VIEW · x–y<span>track {(frame.half_track_m * 2).toFixed(3)} m · wheelbase {frame.wheelbase_m} m</span>
            </figcaption>
            <svg viewBox={`0 0 ${SIDE_W} ${planH}`} className="cv-svg" role="img" aria-label="Vehicle plan view from declared placements">
              <rect
                className="cv-envelope"
                x={px(frame.tail_x_m)}
                y={py(frame.width_m / 2)}
                width={(frame.nose_x_m - frame.tail_x_m) * s}
                height={frame.width_m * s}
              />
              <line className="cv-ground" x1={0} y1={py(0)} x2={SIDE_W} y2={py(0)} strokeDasharray="4 4" />
              {[frame.front_axle_x_m, frame.rear_axle_x_m].map((ax) => (
                <line key={ax} className="cv-axle-line" x1={px(ax)} y1={py(frame.half_track_m + 0.15)} x2={px(ax)} y2={py(-frame.half_track_m - 0.15)} />
              ))}
              {ordered.map(({ placement, diffuse }) =>
                project(placement.instance_centres, 2).map((centre, index) => {
                  const lit = placement.part_id === selectedPartId;
                  return (
                    <rect
                      key={`${placement.part_id}-${index}`}
                      className="cv-box"
                      x={px(centre[0] - placement.extent[0] / 2)}
                      y={py(centre[1] + placement.extent[1] / 2)}
                      width={placement.extent[0] * s}
                      height={placement.extent[1] * s}
                      fill={diffuse && !lit ? "none" : GROUP_TINT[placement.group] ?? "#6f7f86"}
                      fillOpacity={lit ? 0.36 : selectedPartId ? 0.04 : 0.17}
                      stroke={lit ? "#f0642d" : diffuse ? GROUP_TINT[placement.group] ?? "#6f7f86" : "rgba(232,238,236,.3)"}
                      strokeOpacity={lit ? 1 : diffuse ? 0.3 : 0.7}
                      strokeDasharray={diffuse && !lit ? "3 4" : undefined}
                      strokeWidth={lit ? 1.6 : 0.7}
                      onClick={() => onSelectPart(placement.part_id === selectedPartId ? null : placement.part_id)}
                    >
                      <title>{`${placement.name} — ${placement.pattern}, ${placement.instances} instances`}</title>
                    </rect>
                  );
                }),
              )}
              <g className="cv-cg">
                <circle cx={px(mass.cg_x_m)} cy={py(mass.cg_y_m)} r={7} />
                <path d={`M ${px(mass.cg_x_m)} ${py(mass.cg_y_m)} l 7 0 a 7 7 0 0 0 -7 -7 z`} />
                <path d={`M ${px(mass.cg_x_m)} ${py(mass.cg_y_m)} l -7 0 a 7 7 0 0 0 7 7 z`} />
              </g>
            </svg>
          </figure>

          <div className="cv-loadpath-chips" role="group" aria-label="Load paths">
            <span className="cv-chip-label">LOAD PATH</span>
            {assembly.load_paths.map((path) => (
              <button
                key={path.id}
                type="button"
                className={`cv-chip cv-btn${path.id === loadPathId ? " cv-active" : ""}${partPaths.some((p) => p.id === path.id) ? " cv-related" : ""}`}
                aria-pressed={path.id === loadPathId}
                onClick={() => setLoadPathId(path.id === loadPathId ? null : path.id)}
              >
                {path.name} · {(path.peak_force_n / 1000).toFixed(1)} kN · {(path.utilisation * 100).toFixed(0)}%
              </button>
            ))}
          </div>
        </div>

        <div className="cv-graph-pane">
          <div className="cv-scope" role="group" aria-label="Joint graph scope">
            {CORNER_SCOPES.map((item) => (
              <button
                key={item.id}
                type="button"
                className={scope === item.id ? "cv-active" : ""}
                aria-pressed={scope === item.id}
                onClick={() => setScope(item.id)}
              >
                {item.label}
              </button>
            ))}
          </div>

          <div className="cv-graph-scroll">
            <svg viewBox={`0 0 ${GRAPH_W} ${graph?.height ?? 200}`} className="cv-svg cv-joint-graph" role="img" aria-label="Joint and link graph">
              {graph?.joints.map((joint) => {
                const a = graph.nodes[joint.parent_link];
                const b = graph.nodes[joint.child_link];
                if (!a || !b) return null;
                const style = JOINT_STYLE[joint.kind] ?? FALLBACK_JOINT;
                const related = selectedPartId !== null && (joint.parent_part === selectedPartId || joint.child_part === selectedPartId);
                const inPath = activePath !== null && activePath.part_ids.includes(joint.parent_part) && activePath.part_ids.includes(joint.child_part);
                const mx = (a.x + b.x) / 2 + NODE_W / 2;
                const my = (a.y + b.y) / 2;
                return (
                  <g
                    key={joint.id}
                    opacity={selectedPartId !== null && !related ? 0.2 : 1}
                    onPointerEnter={() => setHoverJointId(joint.id)}
                    onPointerLeave={() => setHoverJointId(null)}
                  >
                    <path
                      className={inPath ? "cv-joint-edge cv-flowing" : "cv-joint-edge"}
                      d={`M ${a.x + NODE_W} ${a.y} C ${a.x + NODE_W + 40} ${a.y}, ${b.x - 40} ${b.y}, ${b.x} ${b.y}`}
                      fill="none"
                      stroke={inPath ? "#f0642d" : style.color}
                      strokeWidth={hoverJointId === joint.id ? style.width + 1.4 : style.width}
                      strokeDasharray={inPath ? "10 6" : style.dash}
                      strokeOpacity={hoverJointId === joint.id ? 1 : 0.78}
                    >
                      <title>
                        {`${joint.name} — ${style.label}, ${joint.dof} DOF${joint.ratio !== 1 ? `, ratio ${joint.ratio}` : ""}${joint.loop_closing ? ", loop closing" : ""}`}
                      </title>
                    </path>
                    {style.glyph === "circle" && <circle cx={mx} cy={my} r={3.4} fill="#0b0f11" stroke={style.color} strokeWidth={1.3} />}
                    {style.glyph === "ring" && (
                      <>
                        <circle cx={mx} cy={my} r={4.4} fill="none" stroke={style.color} strokeWidth={1} />
                        <circle cx={mx} cy={my} r={1.8} fill={style.color} />
                      </>
                    )}
                    {style.glyph === "bar" && <rect x={mx - 5} y={my - 2.2} width={10} height={4.4} fill="#0b0f11" stroke={style.color} strokeWidth={1.1} />}
                    {style.glyph === "gear" && (
                      <g stroke={style.color} strokeWidth={1.2} fill="none">
                        <circle cx={mx} cy={my} r={4.2} />
                        <line x1={mx - 6.4} y1={my} x2={mx + 6.4} y2={my} />
                        <line x1={mx} y1={my - 6.4} x2={mx} y2={my + 6.4} />
                      </g>
                    )}
                  </g>
                );
              })}
              {graph &&
                Object.entries(graph.nodes).map(([id, node]) => {
                  const lit = node.part === selectedPartId;
                  return (
                    <g key={id} className="cv-link-node">
                      <rect
                        x={node.x}
                        y={node.y - 11}
                        width={NODE_W}
                        height={22}
                        rx={2}
                        fill={lit ? "rgba(240,100,45,.16)" : "#111719"}
                        stroke={lit ? "#f0642d" : "rgba(232,238,236,.22)"}
                        onClick={() => onSelectPart(node.part === selectedPartId ? null : node.part)}
                      >
                        <title>{`${id} — ${node.part}`}</title>
                      </rect>
                      <text x={node.x + NODE_W / 2} y={node.y + 3.6} textAnchor="middle">
                        {id}
                      </text>
                    </g>
                  );
                })}
            </svg>
          </div>

          <div className="cv-joint-legend">
            {Object.entries(JOINT_STYLE).map(([kind, style]) => (
              <span key={kind}>
                <svg width="30" height="8" aria-hidden="true">
                  <line x1="1" y1="4" x2="29" y2="4" stroke={style.color} strokeWidth={style.width} strokeDasharray={style.dash} />
                </svg>
                {style.label}
              </span>
            ))}
          </div>
        </div>
      </div>

      <div className="cv-assembly-foot">
        <div className="cv-rail-block">
          <div className="cv-rail-head">
            <h4>Mobility</h4>
            <span>Grübler–Kutzbach</span>
          </div>
          <table className="cv-compare">
            <thead>
              <tr>
                <th scope="col">corner</th>
                <th scope="col">n / j / Σf</th>
                <th scope="col">gross</th>
                <th scope="col">idle</th>
                <th scope="col">effective</th>
                <th scope="col">expected</th>
              </tr>
            </thead>
            <tbody>
              {mobility.map((m) => (
                <tr key={m.corner} className={m.ok ? "" : "cv-bad"}>
                  <th scope="row">{m.corner}</th>
                  <td>
                    {m.links} / {m.joints} / {m.joint_dof_sum}
                  </td>
                  <td>{m.gross_mobility}</td>
                  <td>{m.idle_dof}</td>
                  <td>{m.effective_mobility}</td>
                  <td>{m.expected_mobility}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <p className="cv-note">
            F = 6(n − 1 − j) + Σfᵢ. Idle freedoms are the tie-rod and damper spins about their own axes; they are removed
            before the comparison with the expected mobility.
          </p>
        </div>

        <div className="cv-rail-block" aria-live="polite">
          <div className="cv-rail-head">
            <h4>{selectedPartId ?? "No part selected"}</h4>
            <span>{selectedPartId ? `${partJoints.length} joints` : `${checks.placement_count} placements`}</span>
          </div>
          {selectedPartId ? (
            <>
              <p className="cv-note">
                {partPorts.length} ports, {partPorts.filter((p) => p.terminated).length} terminated · {partMates.length}{" "}
                mates · {partPaths.length} load paths
              </p>
              <ul className="cv-list cv-flat">
                {partJoints.map((joint) => (
                  <li key={joint.id}>
                    <span className="cv-tag" style={{ borderColor: (JOINT_STYLE[joint.kind] ?? FALLBACK_JOINT).color }}>
                      {(JOINT_STYLE[joint.kind] ?? FALLBACK_JOINT).label}
                    </span>
                    <b>{joint.name}</b>
                    <small>
                      {joint.parent_link} → {joint.child_link}
                    </small>
                  </li>
                ))}
                {partMates.map((mate) => (
                  <li key={mate.id}>
                    <span className="cv-tag">{mate.kind.replace("_", " ")}</span>
                    <b>{mate.id}</b>
                    <small>
                      {mate.preload_n > 0 ? `${(mate.preload_n / 1000).toFixed(1)} kN preload · ` : ""}
                      {mate.serviceable ? "serviceable" : "permanent"}
                      {mate.sealed ? " · sealed" : ""}
                    </small>
                  </li>
                ))}
                {partPaths.map((path) => (
                  <li key={path.id}>
                    <span className="cv-tag" style={{ borderColor: "#f0642d" }}>
                      {path.kind}
                    </span>
                    <b>{path.name}</b>
                    <small>
                      peak {(path.peak_force_n / 1000).toFixed(1)} kN of {(path.rated_load_n / 1000).toFixed(0)} kN rated
                    </small>
                  </li>
                ))}
              </ul>
            </>
          ) : (
            <p className="cv-note">
              Click a box in either view, or a link node in the graph, to highlight that part&apos;s ports, mates, joints
              and every load path it carries. {checks.open_optional_ports} optional ports are declared open by design.
            </p>
          )}
        </div>
      </div>
    </section>
  );
}
