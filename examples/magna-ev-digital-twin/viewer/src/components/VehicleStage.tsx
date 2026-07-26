import { useEffect, useMemo, useRef, useState } from "react";
import { VehicleSceneController } from "../scene/VehicleSceneController";
import type { VerifiedExteriorAsset } from "../scene/VehicleSceneController";
import type { AeroBasis, WindTunnelFrame } from "../scene/windTunnelField";
import { MODE_LABELS } from "../types";
import type { AssemblyExport } from "./AssemblyGraphView";
import type { PcbBoard } from "./PcbBoardView";
import type { NetGraphPart, VehicleNet } from "./NetGraphView";
import type { DynamicsFrame, OperationDefinition, PcbExport, SourceGate, SourceRecord, VehicleNetRecord, ViewMode } from "../types";
import { AssemblyGraphView } from "./AssemblyGraphView";
import { NetGraphView } from "./NetGraphView";
import { PcbBoardView } from "./PcbBoardView";
import { WindTunnelHud } from "./WindTunnelHud";

/** The slice of the scene controller App's Build clock drives directly, once per animation frame. */
export interface AssemblyScene {
  setAssemblyProgress(progress: number): void;
  setAssemblyPlaying(playing: boolean): void;
}

/** Everything the wind tunnel needs; owned by App, applied to the scene here. */
export interface TunnelStageProps {
  basis: AeroBasis | null;
  measurement: WindTunnelFrame | null;
  windMps: number;
  yawDeg: number;
  surfaceCp: boolean;
  fidelityNote: string;
  onWind: (mps: number) => void;
  onYaw: (deg: number) => void;
  onSurfaceCp: (enabled: boolean) => void;
  onExit: () => void;
}

interface VehicleStageProps {
  mode: ViewMode;
  configurationVariant: "conventional" | "circuitframe";
  frame: DynamicsFrame | null;
  selectedId: string | null;
  section: number;
  /** 0 shut, 1 fully open; ignored by the scene when the exterior manifest declares no closures. */
  closuresOpen: number;
  assemblyStep: number;
  /** The declared manufacturing sequence; the scene derives its own reveal order from it. */
  operations: OperationDefinition[];
  exportRequest: number;
  sourceGate: SourceGate;
  exteriorSource: SourceRecord | null;
  aeroFidelity: string;
  tunnel: TunnelStageProps;
  inspectionEntities: Array<{ id: string; name: string }>;
  onSelect: (entityId: string) => void;
  onFps: (fps: number) => void;
  /** How many closures the loaded exterior manifest declared; 0 hides the rail control. */
  onClosureCount: (count: number) => void;
  onExportResult: (message: string) => void;
  /** Handed the live controller on mount and `null` on teardown. */
  onScene: (scene: AssemblyScene | null) => void;
}

const stageTitles: Record<ViewMode, string> = {
  Form: "Exterior design",
  Structure: "Structural cutaway",
  Circuit: "E/E architecture",
  Motion: "Coupled vehicle dynamics",
  Flow: "Turntable and smoke rake",
  Build: "Assembly sequence",
  Sema: "Executable Sema model",
  Evidence: "Engineering evidence",
};

export function VehicleStage({ mode, configurationVariant, frame, selectedId, section, closuresOpen, assemblyStep, operations, exportRequest, sourceGate, exteriorSource, aeroFidelity, tunnel, inspectionEntities, onSelect, onFps, onExportResult, onClosureCount, onScene }: VehicleStageProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  // The controller is state, not a ref, so every push effect below lists it as a dependency and a
  // rebuilt controller is replayed the whole current view. A ref would leave a fresh controller
  // sitting at its constructor defaults until each prop happened to change again.
  const [controller, setController] = useState<VehicleSceneController | null>(null);
  const [assetState, setAssetState] = useState<
    { kind: "loading" } | { kind: "ready"; asset: VerifiedExteriorAsset; mechanical: VerifiedExteriorAsset } | { kind: "error" | "webgl-error"; message: string }
  >({ kind: "loading" });
  const selectRef = useRef(onSelect);
  const fpsRef = useRef(onFps);
  const exportResultRef = useRef(onExportResult);
  const sceneRef = useRef(onScene);
  const closureCountRef = useRef(onClosureCount);
  const configurationRef = useRef(configurationVariant);
  selectRef.current = onSelect;
  fpsRef.current = onFps;
  exportResultRef.current = onExportResult;
  sceneRef.current = onScene;
  closureCountRef.current = onClosureCount;
  configurationRef.current = configurationVariant;
  const tunnelActive = mode === "Flow";

  useEffect(() => {
    if (!canvasRef.current) return;
    setAssetState({ kind: "loading" });
    let next: VehicleSceneController;
    try {
      next = new VehicleSceneController(
        canvasRef.current,
        sourceGate,
        exteriorSource,
        (id) => selectRef.current(id),
        (fps) => fpsRef.current(fps),
        (result) => setAssetState(result.ok ? { kind: "ready", asset: result.asset, mechanical: result.mechanical } : { kind: "error", message: result.error }),
      );
    } catch (error) {
      setAssetState({ kind: "webgl-error", message: error instanceof Error ? error.message : "WebGL initialization failed" });
      return;
    }
    setController(next);
    sceneRef.current(next);
    return () => {
      sceneRef.current(null);
      setController(null);
      next.dispose();
    };
  }, [exteriorSource, sourceGate]);

  useEffect(() => controller?.setOperations(operations), [controller, operations]);
  useEffect(() => controller?.setMode(mode), [controller, mode]);
  useEffect(() => controller?.setConfiguration(configurationVariant), [controller, configurationVariant]);
  useEffect(() => controller?.updateFrame(frame), [controller, frame]);
  useEffect(() => controller?.selectEntity(selectedId), [controller, selectedId]);
  useEffect(() => controller?.setSection(section), [controller, section]);
  useEffect(() => controller?.setClosuresOpen(closuresOpen), [controller, closuresOpen]);
  // The manifest is only parsed once the verified exterior has mounted, so the count is read off
  // the same ready transition the provenance strip renders from.
  useEffect(() => closureCountRef.current(controller && assetState.kind === "ready" ? controller.closureCount() : 0), [controller, assetState.kind]);
  // The scene publishes why the visual tyre radius and the solved rolling radius differ; it is set
  // once as the exterior binds, so the same ready transition is when it becomes readable.
  const [radiusNote, setRadiusNote] = useState("");
  useEffect(() => setRadiusNote(assetState.kind === "ready" ? canvasRef.current?.dataset.rollingRadiusNote ?? "" : ""), [controller, assetState.kind]);
  // Build drives the scene from App's continuous playhead instead; pushing the integer step there
  // would snap the in-flight part back to its operation boundary on every backend commit.
  useEffect(() => { if (mode !== "Build") controller?.setAssemblyStep(assemblyStep); }, [controller, assemblyStep, mode]);
  // The scene is only ready for a basis once the verified exterior has been mounted in the turntable.
  useEffect(() => controller?.setAeroBasis(tunnel.basis), [controller, tunnel.basis, assetState.kind]);
  useEffect(() => controller?.setTunnelWind(tunnel.windMps), [controller, tunnel.windMps]);
  useEffect(() => controller?.setTunnelYaw((tunnel.yawDeg * Math.PI) / 180), [controller, tunnel.yawDeg]);
  useEffect(() => controller?.setTunnelMeasurement(tunnel.measurement?.measurement ?? null), [controller, tunnel.measurement]);
  useEffect(() => {
    controller?.setSurfaceCp(tunnel.surfaceCp ? tunnel.measurement?.surface_cp ?? null : null);
  }, [controller, tunnel.surfaceCp, tunnel.measurement, assetState.kind]);
  useEffect(() => {
    if (exportRequest === 0 || !controller) return;
    void controller.exportGlb()
      .then(() => exportResultRef.current(`Downloaded the evidence-labelled ${configurationRef.current} reconstruction GLB with the live source license, attribution, and verified digests embedded. Internal systems remain engineered assumptions, not manufacturing CAD.`))
      .catch((error: unknown) => exportResultRef.current(error instanceof Error ? error.message : "GLB export failed."));
  }, [controller, exportRequest]);
  return (
    <section className={`vehicle-stage${assetState.kind === "webgl-error" ? " webgl-unavailable" : ""}${tunnelActive ? " stage-tunnel" : ""}`} aria-label={`${MODE_LABELS[mode]} vehicle visualization`}>
      <canvas ref={canvasRef} aria-hidden="true" />
      <div className="stage-title">
        <span>{MODE_LABELS[mode]}</span>
        <strong>{mode === "Circuit" ? `${configurationVariant === "conventional" ? "Wiring harness" : "Structural conductors"} comparison` : stageTitles[mode]}</strong>
      </div>
      {tunnelActive ? (
        <button className="stage-exit" onClick={tunnel.onExit}>← Back to console</button>
      ) : (
        <label className="entity-inspection">
          <span>Keyboard inspection</span>
          <select value={selectedId ?? ""} onChange={(event) => { if (event.target.value) onSelect(event.target.value); }} aria-label="Inspect a vehicle part or electrical net">
            <option value="">Choose an entity</option>
            {inspectionEntities.map((entity) => <option key={entity.id} value={entity.id}>{entity.name}</option>)}
          </select>
        </label>
      )}
      {assetState.kind === "ready"
        ? !tunnelActive && <div className="asset-provenance" aria-label="Verified exterior and mechanical source evidence">
            <strong>Source gate verified</strong>
            <span>{exteriorSource?.rights_scope} exterior · {sourceGate.mechanical_features} FreeCAD/OCCT features</span>
            <code>EXT {assetState.asset.id} · {assetState.asset.sha256.slice(0, 12)}…</code>
            <code>CAD {assetState.mechanical.id} · {assetState.mechanical.sha256.slice(0, 12)}…</code>
            {radiusNote && <code className="assumption">{radiusNote}</code>}
          </div>
        : <div className="asset-state" role="status">{assetState.kind === "loading" ? "Fetching and verifying attributed EV reference bytes…" : `3D visualization unavailable · ${assetState.message}`}</div>}
      {tunnelActive && assetState.kind !== "webgl-error" && (
        <WindTunnelHud
          yawDeg={tunnel.yawDeg}
          windMps={tunnel.windMps}
          measurement={tunnel.measurement}
          onYawChange={tunnel.onYaw}
          onWindChange={tunnel.onWind}
          surfaceCp={tunnel.surfaceCp}
          onSurfaceCpToggle={tunnel.onSurfaceCp}
          fidelityNote={aeroFidelity}
        />
      )}
    </section>
  );
}

interface StageWorkbenchProps {
  mode: ViewMode;
  pcb: PcbExport | null;
  pcbError: string | null;
  assembly: AssemblyExport | null;
  assemblyError: string | null;
  nets: VehicleNetRecord[];
  parts: NetGraphPart[];
  configurationVariant: "conventional" | "circuitframe";
  selectedNetId: string | null;
  onSelectNet: (netId: string | null) => void;
  selectedPartId: string | null;
  onSelectPart: (partId: string | null) => void;
}

/**
 * The docked instrument panel that sits beside the 3D stage: printed boards and the vehicle net
 * graph in Circuit, the mechanical assembly in Structure. Nothing here is fetched; App owns the data.
 */
export function StageWorkbench({ mode, pcb, pcbError, assembly, assemblyError, nets, parts, configurationVariant, selectedNetId, onSelectNet, selectedPartId, onSelectPart }: StageWorkbenchProps) {
  const [boardId, setBoardId] = useState<string | null>(null);
  const [tab, setTab] = useState<"boards" | "nets">("boards");
  const [showLayers, setShowLayers] = useState<Record<string, boolean>>({});

  const boards = pcb?.boards ?? [];
  const board = boards.find((candidate) => candidate.id === boardId) ?? boards[0] ?? null;

  // The backend does not stamp vehicle nets with the boards that carry them; the boards stamp
  // themselves onto the vehicle net, so the edge is read from that side.
  const graphNets = useMemo<VehicleNet[]>(() => nets.map((net) => ({
    ...net,
    board_ids: boards.filter((candidate) => candidate.nets.some((boardNet) => boardNet.vehicle_net_id === net.id)).map((candidate) => candidate.id),
  })), [nets, boards]);

  // `/api/sema/assembly` publishes the axle frame but not the drawing envelope the diagram needs
  // (nose/tail/length/width/height). Rather than invent dimensions, close the gap from the declared
  // placements the same export already carries: the union of every instance box.
  const assemblyView = useMemo<AssemblyExport | null>(() => {
    if (!assembly) return null;
    const frame = assembly.frame;
    if (Number.isFinite(frame.nose_x_m) && Number.isFinite(frame.tail_x_m) && Number.isFinite(frame.height_m) && Number.isFinite(frame.width_m)) return assembly;
    let tail = Infinity;
    let nose = -Infinity;
    let right = Infinity;
    let left = -Infinity;
    let top = 0;
    for (const placement of assembly.placements) {
      const [ex, ey, ez] = placement.extent;
      for (const centre of placement.instance_centres.length > 0 ? placement.instance_centres : [placement.centre]) {
        tail = Math.min(tail, centre[0] - ex / 2);
        nose = Math.max(nose, centre[0] + ex / 2);
        right = Math.min(right, centre[1] - ey / 2);
        left = Math.max(left, centre[1] + ey / 2);
        top = Math.max(top, centre[2] + ez / 2);
      }
    }
    if (!Number.isFinite(tail) || !Number.isFinite(nose)) return assembly;
    return { ...assembly, frame: { ...frame, tail_x_m: tail, nose_x_m: nose, length_m: nose - tail, width_m: left - right, height_m: top } };
  }, [assembly]);

  if (mode !== "Circuit" && mode !== "Structure") return null;

  if (mode === "Structure") {
    return (
      <div className="stage-workbench" aria-label="Mechanical assembly workbench">
        {assemblyView
          ? <AssemblyGraphView assembly={assemblyView} selectedPartId={selectedPartId} onSelectPart={onSelectPart} />
          : <WorkbenchPlaceholder label="Mechanical assembly" endpoint="GET /api/sema/assembly" error={assemblyError} />}
      </div>
    );
  }

  return (
    <div className="stage-workbench" aria-label="Printed circuit workbench">
      <div className="workbench-tabs" role="tablist" aria-label="Circuit views">
        <button role="tab" aria-selected={tab === "boards"} className={tab === "boards" ? "active" : ""} onClick={() => setTab("boards")}>Boards</button>
        <button role="tab" aria-selected={tab === "nets"} className={tab === "nets" ? "active" : ""} onClick={() => setTab("nets")}>Vehicle nets</button>
        {pcb && <span className="workbench-total">{pcb.summary.violations} IPC-2221B violation{pcb.summary.violations === 1 ? "" : "s"} · {pcb.summary.copper_loss_w.toFixed(1)} W copper loss · {pcb.summary.peak_conductor_drop_mv.toFixed(0)} mV peak drop</span>}
      </div>

      {tab === "boards" ? (
        !pcb ? <WorkbenchPlaceholder label="Printed circuit export" endpoint="GET /api/sema/pcb" error={pcbError} /> : (
          <>
            <div className="board-picker" role="tablist" aria-label="Reconstructed boards">
              {boards.map((candidate) => {
                const violations = candidate.analysis.violations.length;
                return (
                  <button
                    key={candidate.id}
                    role="tab"
                    aria-selected={candidate.id === board?.id}
                    className={`board-chip${candidate.id === board?.id ? " active" : ""}${violations ? " flagged" : ""}`}
                    onClick={() => setBoardId(candidate.id)}
                  >
                    <b>{candidate.name}</b>
                    <span>{candidate.analysis.worst_drop_mv.toFixed(1)} mV worst drop · {candidate.analysis.total_dissipation_w.toFixed(2)} W</span>
                    <em>{violations ? `${violations} IPC-2221B violation` : candidate.analysis.verdict}</em>
                  </button>
                );
              })}
            </div>
            <div className="workbench-body">
              <PcbBoardView
                board={board}
                selectedNetId={selectedNetId}
                onSelectNet={onSelectNet}
                showLayers={showLayers}
                onToggleLayer={(layerId) => setShowLayers((current) => ({ ...current, [layerId]: current[layerId] === false }))}
              />
            </div>
          </>
        )
      ) : (
        <div className="workbench-body">
          <NetGraphView
            nets={graphNets}
            parts={parts}
            boards={boards as PcbBoard[]}
            selectedNetId={selectedNetId}
            onSelectNet={onSelectNet}
            variant={configurationVariant}
          />
        </div>
      )}
    </div>
  );
}

function WorkbenchPlaceholder({ label, endpoint, error }: { label: string; endpoint: string; error: string | null }) {
  return (
    <section className="cv-panel">
      <div className="cv-empty">
        <span className="eyebrow">{label}</span>
        <p>{error ? `The Sema runtime refused the export: ${error}` : "Reading the live export from the Sema runtime…"}</p>
        <code>{endpoint}</code>
      </div>
    </section>
  );
}
