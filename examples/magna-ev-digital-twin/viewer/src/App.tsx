import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { CSSProperties, PointerEvent as ReactPointerEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CircuitFrameApiError, commitCandidate, compileCircuitDescription, createCandidate, downloadEngineeringExport, getAeroBasis, getAssembly, getPcb, getStatus, measureTunnel, resetVehicle, selectAssemblyStep, selectConfiguration, stepVehicle } from "./api";
import { CausalRail } from "./components/CausalRail";
import { ContextInspector } from "./components/ContextInspector";
import { MODE_ORDER, ModeMiniRail, ModeRail } from "./components/ModeRail";
import { ProgressPanel } from "./components/ProgressPanel";
import { StageWorkbench, VehicleStage } from "./components/VehicleStage";
import type { AssemblyScene } from "./components/VehicleStage";
import type { WindTunnelFrame } from "./scene/windTunnelField";
import { MODE_LABELS } from "./types";
import type { CandidatePreview, CircuitAuthoringResult, DriveControls, DynamicsFrame, LiveStatus, ViewMode } from "./types";
import "./styles.css";

const initialControls: DriveControls = { throttle: 0.28, brake: 0, steering: 0, wind_mps: 2.5, wind_yaw_deg: 0 };
/** The calibration speed the aero basis was closed at; the tunnel opens there so Cd reads 0.230. */
const initialTunnelWindMps = 27.8;
/** Long enough to swallow a dial drag, short enough that the readout tracks the hand. */
const tunnelDebounceMs = 80;

/**
 * A demonstration cruise controller living in this viewer — not a modelled vehicle ECU, and nothing
 * the Sema runtime knows about. It commands exactly the two inputs a user would, throttle and brake,
 * from a bounded proportional-plus-integral law on speed error:
 *
 *   e = v_target - v ; throttle = clamp(kp e + ki ∫e dt, 0, 1) ; brake = clamp(-kb (e + b), 0, 1)
 *
 * Gains are sized against the declared plant: ~15 kN of tractive force per unit throttle against
 * ~2100 kg, so from rest the proportional term alone saturates the throttle and the integral only
 * has to find the ~0.04 that balances drag and rolling resistance at motorway speed.
 */
const cruiseLaw = {
  kp: 0.05,
  ki: 0.005,
  kb: 0.08,
  /** Inside this band the error is treated as zero, so the command holds instead of chattering. */
  deadBandMps: 0.2,
  /** The brake is a far coarser actuator than the accelerator, so it waits for a real overspeed
   *  rather than dragging itself on and off against the top edge of the dead band. */
  brakeBandMps: 1,
  /** Anti-windup: outside this band the proportional term owns the response and the integral is frozen,
   *  so the long acceleration from rest cannot bank authority the controller then has to unwind. */
  approachBandMps: 3,
  /** Anti-windup: a hard ceiling on the integral, worth 0.6 of throttle at this ki. */
  integralMax: 120,
};
/** The backend accepts one integration interval and only one: 0.05 s, checked per step. */
const cruiseStepS = 0.05;
const defaultCruiseTargetKph = 100;

function cruiseCommand(targetMps: number, speedMps: number, integral: number, dtS: number) {
  const error = targetMps - speedMps;
  const acting = Math.abs(error) <= cruiseLaw.deadBandMps ? 0 : error;
  const candidate = Math.max(0, Math.min(cruiseLaw.integralMax, integral + acting * dtS));
  const proposed = cruiseLaw.kp * acting + cruiseLaw.ki * candidate;
  const next = Math.abs(error) < cruiseLaw.approachBandMps && proposed > 0 && proposed < 1 ? candidate : integral;
  return {
    integral: next,
    throttle: Math.max(0, Math.min(1, cruiseLaw.kp * acting + cruiseLaw.ki * next)),
    brake: Math.min(1, -cruiseLaw.kb * Math.min(0, error + cruiseLaw.brakeBandMps)),
  };
}

interface CruiseState { engaged: boolean; targetKph: number }

/** One tab of this browser drives the single-owner twin; the rest render the frames it broadcasts. */
const twinChannelName = "circuitframe-twin";
const twinHeartbeatMs = 500;
/** A tab silent for longer than this has gone; its claim on the twin is released. */
const twinLeaseMs = 1600;
/** A burst of rejected steps this large inside the window means somebody outside this browser owns it. */
const conflictBudget = 3;
const conflictWindowMs = 2000;

interface TwinPatch {
  generation: number;
  sequence: number;
  state_version: number;
  frame: DynamicsFrame;
  adaptation: LiveStatus["adaptation"];
  sweep: LiveStatus["sweep"];
  provenance: Record<string, string>;
}

type TwinMessage =
  | { kind: "claim"; id: string; driving: boolean }
  | { kind: "seize"; id: string }
  | { kind: "frame"; id: string; patch: TwinPatch };

type PanelKey = "inspector" | "dock" | "causal" | "rail" | "focus";

interface ChromeState { inspector: boolean; dock: boolean; causal: boolean; rail: boolean; focus: boolean }
interface ChromePrefs { panels: Record<ViewMode, ChromeState>; closures: Record<ViewMode, number>; dockWidth: number; inspectorWidth: number }

const chromeStorageKey = "circuitframe.chrome.v1";
const defaultDockWidth = 520;
const defaultInspectorWidth = 368;
/** Narrowest the 3D column may be squeezed to by a splitter drag. */
const stageFloorPx = 380;
const dockBounds = { min: 340, max: 900 };
const inspectorBounds = { min: 280, max: 560 };

const panelLabels: Record<PanelKey, string> = {
  inspector: "Engineering inspector",
  dock: "Workbench dock",
  causal: "Causal rail",
  rail: "Mode rail",
  focus: "Focus mode",
};

const shortcuts: Array<[string, string]> = [
  ["F", panelLabels.focus],
  ["E", panelLabels.inspector],
  ["W", panelLabels.dock],
  ["R", panelLabels.causal],
  ["M", panelLabels.rail],
  ["1–8", "Jump to a mode"],
  ["Esc", "Leave focus mode"],
  ["?", "This sheet"],
];

/**
 * Circuit and Structure open with the inspector out of the way so the dock and the 3D stage share
 * the width; the wind tunnel opens in focus mode, which is the one mechanism that clears the chrome.
 */
const defaultPanels: Record<ViewMode, ChromeState> = {
  Form: { inspector: true, dock: true, causal: true, rail: true, focus: false },
  Structure: { inspector: false, dock: true, causal: true, rail: true, focus: false },
  Circuit: { inspector: false, dock: true, causal: true, rail: true, focus: false },
  Motion: { inspector: true, dock: true, causal: true, rail: true, focus: false },
  Flow: { inspector: true, dock: true, causal: true, rail: true, focus: true },
  Build: { inspector: true, dock: true, causal: true, rail: true, focus: false },
  Sema: { inspector: true, dock: true, causal: true, rail: true, focus: false },
  Evidence: { inspector: true, dock: true, causal: true, rail: true, focus: false },
};

/** Closures start shut in every mode; only Form and Structure ever surface the control. */
const defaultClosures = Object.fromEntries(Object.keys(defaultPanels).map((mode) => [mode, 0])) as Record<ViewMode, number>;

function loadChrome(): ChromePrefs {
  const fallback = { panels: defaultPanels, closures: defaultClosures, dockWidth: defaultDockWidth, inspectorWidth: defaultInspectorWidth };
  try {
    const stored = JSON.parse(window.localStorage.getItem(chromeStorageKey) ?? "null") as ChromePrefs | null;
    if (!stored) return fallback;
    return { panels: { ...defaultPanels, ...stored.panels }, closures: { ...defaultClosures, ...stored.closures }, dockWidth: stored.dockWidth, inspectorWidth: stored.inspectorWidth };
  } catch {
    return fallback;
  }
}

/** Keys typed into these belong to the control, not to the workspace shortcuts. */
const captiveFocus = "input, textarea, select, [role=slider], [contenteditable=true], svg[tabindex]";

interface SplitterProps {
  className: string;
  label: string;
  width: number;
  min: number;
  max: number;
  /** Maps a pointer x to the width the panel should take. */
  resolve: (clientX: number) => number;
  onPreview: (width: number) => void;
  onCommit: (width: number) => void;
  onReset: () => void;
}

/**
 * The drag handle between two real grid tracks. Dragging writes the custom property straight onto
 * the workspace so the canvas `ResizeObserver` re-frames every frame; React only sees the release.
 */
function Splitter({ className, label, width, min, max, resolve, onPreview, onCommit, onReset }: SplitterProps) {
  const dragging = useRef(false);
  const clamp = (value: number) => Math.round(Math.min(max, Math.max(min, value)));
  const finish = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!dragging.current) return;
    dragging.current = false;
    event.currentTarget.classList.remove("dragging");
    onCommit(clamp(resolve(event.clientX)));
  };
  return (
    <div
      className={`splitter ${className}`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={width}
      aria-valuemin={min}
      aria-valuemax={max}
      tabIndex={0}
      title={`${label} — drag or use arrow keys, double-click to reset`}
      onPointerDown={(event) => {
        event.preventDefault();
        event.currentTarget.setPointerCapture(event.pointerId);
        event.currentTarget.classList.add("dragging");
        dragging.current = true;
      }}
      onPointerMove={(event) => { if (dragging.current) onPreview(clamp(resolve(event.clientX))); }}
      onPointerUp={finish}
      onPointerCancel={finish}
      onDoubleClick={onReset}
      onKeyDown={(event) => {
        const direction = event.key === "ArrowLeft" ? 1 : event.key === "ArrowRight" ? -1 : 0;
        if (direction === 0) return;
        event.preventDefault();
        onCommit(clamp(width + direction * (event.shiftKey ? 48 : 16)));
      }}
    />
  );
}

export default function App() {
  const queryClient = useQueryClient();
  const statusQuery = useQuery({ queryKey: ["circuitframe-status"], queryFn: getStatus, retry: false, staleTime: Infinity });
  const basisQuery = useQuery({ queryKey: ["circuitframe-aero-basis"], queryFn: getAeroBasis, retry: false, staleTime: Infinity });
  const pcbQuery = useQuery({ queryKey: ["circuitframe-pcb"], queryFn: getPcb, retry: false, staleTime: Infinity });
  const assemblyQuery = useQuery({ queryKey: ["circuitframe-assembly"], queryFn: getAssembly, retry: false, staleTime: Infinity });
  const [mode, setMode] = useState<ViewMode>("Form");
  const [previousMode, setPreviousMode] = useState<ViewMode>("Form");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [selectedNetId, setSelectedNetId] = useState<string | null>(null);
  const [frame, setFrame] = useState<DynamicsFrame | null>(null);
  const [provenance, setProvenance] = useState<Record<string, string> | null>(null);
  const [controls, setControls] = useState(initialControls);
  const [running, setRunning] = useState(false);
  const [cruise, setCruise] = useState<CruiseState>({ engaged: false, targetKph: defaultCruiseTargetKph });
  const [section, setSection] = useState(1);
  const [candidate, setCandidate] = useState<CandidatePreview | null>(null);
  const [candidateBusy, setCandidateBusy] = useState(false);
  const [lifecycleBusy, setLifecycleBusy] = useState(false);
  const [assemblyBusy, setAssemblyBusy] = useState(false);
  const [authoring, setAuthoring] = useState<CircuitAuthoringResult | null>(null);
  const [authoringBusy, setAuthoringBusy] = useState(false);
  const [progressOpen, setProgressOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [chrome, setChrome] = useState(loadChrome);
  const [announcement, setAnnouncement] = useState({ text: "", seq: 0 });
  const [viewportWidth, setViewportWidth] = useState(() => window.innerWidth);
  const [driverId, setDriverId] = useState("");
  /** Somebody outside this browser is stepping the twin, so this viewer stopped fighting for it. */
  const [conflictLocked, setConflictLocked] = useState(false);
  const [buildPlaying, setBuildPlaying] = useState(false);
  const [buildSpeed, setBuildSpeed] = useState(40);
  const [buildProgress, setBuildProgress] = useState(0);
  const [glbExportRequest, setGlbExportRequest] = useState(0);
  const [fps, setFps] = useState(0);
  /** How many closures the mounted exterior manifest declared; 0 keeps the rail control unrendered. */
  const [closureCount, setClosureCount] = useState(0);
  const [notice, setNotice] = useState<string | null>(null);
  const [tunnelWind, setTunnelWind] = useState(initialTunnelWindMps);
  const [tunnelYaw, setTunnelYaw] = useState(0);
  const [tunnelSurfaceCp, setTunnelSurfaceCp] = useState(false);
  const [tunnelFrame, setTunnelFrame] = useState<WindTunnelFrame | null>(null);
  const statusRef = useRef<LiveStatus | undefined>(undefined);
  const controlsRef = useRef(controls);
  const cruiseRef = useRef(cruise);
  const cruiseIntegralRef = useRef(0);
  const steppingRef = useRef(false);
  const lastFpsUpdate = useRef(0);
  const lifecycleEpochRef = useRef(0);
  const lifecycleMutationRef = useRef(false);
  const assemblyMutationRef = useRef(false);
  const tunnelAbortRef = useRef<AbortController | null>(null);
  const workspaceRef = useRef<HTMLElement>(null);
  const modeRef = useRef(mode);
  const chromeRef = useRef(chrome);
  const sceneRef = useRef<AssemblyScene | null>(null);
  const buildProgressRef = useRef(0);
  const buildPlayingRef = useRef(false);
  const buildSpeedRef = useRef(buildSpeed);
  /** A step the backend refused, so the playhead stops re-posting it until it crosses the next one. */
  const rejectedStepRef = useRef<number | null>(null);
  const autoDriveNoticedRef = useRef(false);
  const channelRef = useRef<BroadcastChannel | null>(null);
  /** Every tab heard from recently, including this one, and whether it wants to drive the twin. */
  const peersRef = useRef(new Map<string, { seen: number; driving: boolean }>());
  const runningRef = useRef(false);
  const seizedRef = useRef<string | null>(null);
  const conflictsRef = useRef<number[]>([]);
  /** Time-ordered so the tab that was already driving keeps the lease when a new one opens. */
  const twinId = useRef(`${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`).current;
  statusRef.current = statusQuery.data;
  controlsRef.current = controls;
  cruiseRef.current = cruise;
  modeRef.current = mode;
  chromeRef.current = chrome;
  const tunnelActive = mode === "Flow";
  // `driverId` stays empty until the roster settles, and an unsettled tab is never the driver, so a
  // newly opened tab cannot post a step before it has heard the tab that is already driving.
  const isDriver = driverId === twinId;
  const following = conflictLocked || (running && driverId !== "" && !isDriver);
  const operations = useMemo(() => statusQuery.data?.vehicle.operations ?? [], [statusQuery.data]);
  const operationsRef = useRef(operations);
  operationsRef.current = operations;

  const panels = chrome.panels[mode];
  const dockAvailable = mode === "Circuit" || mode === "Structure";
  const showInspector = !panels.focus && panels.inspector;
  const showDock = !panels.focus && panels.dock && dockAvailable;
  const showCausal = !panels.focus && panels.causal;
  const showRail = !panels.focus && panels.rail;
  // Both the drag and the render clamp against the live viewport, so a width persisted on a wide
  // screen can never squeeze the stage below its floor after a reload or a window resize. The stored
  // preference is left untouched and comes back the moment there is room for it again.
  const inspectorMax = Math.min(inspectorBounds.max, Math.max(inspectorBounds.min, viewportWidth - (showDock ? chrome.dockWidth : 0) - stageFloorPx));
  const inspectorWidth = Math.min(chrome.inspectorWidth, inspectorMax);
  const dockMax = Math.min(dockBounds.max, Math.max(dockBounds.min, viewportWidth - (showInspector ? inspectorWidth : 0) - stageFloorPx));
  const dockWidth = Math.min(chrome.dockWidth, dockMax);
  const closuresOpen = chrome.closures[mode];
  const commitClosures = (open: number) => setChrome((current) => ({ ...current, closures: { ...current.closures, [mode]: open } }));

  useEffect(() => {
    if (frame === null && statusQuery.data?.frame) setFrame(statusQuery.data.frame);
  }, [frame, statusQuery.data?.frame]);

  useEffect(() => {
    const onResize = () => setViewportWidth(window.innerWidth);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  useEffect(() => { window.localStorage.setItem(chromeStorageKey, JSON.stringify(chrome)); }, [chrome]);

  // One solve per settled operating point: the in-flight request is aborted rather than queued, so a
  // dial drag costs a single round trip instead of one per pointer move.
  useEffect(() => {
    if (!tunnelActive) return;
    const abort = new AbortController();
    tunnelAbortRef.current = abort;
    const timer = window.setTimeout(() => {
      void measureTunnel(tunnelWind, tunnelYaw, abort.signal)
        .then((result) => { if (!abort.signal.aborted) setTunnelFrame(result); })
        .catch((error: unknown) => {
          if (abort.signal.aborted || (error instanceof DOMException && error.name === "AbortError")) return;
          setNotice(error instanceof CircuitFrameApiError ? `${error.code}: ${error.message}` : "The wind-tunnel solve failed.");
        });
    }, tunnelDebounceMs);
    return () => {
      window.clearTimeout(timer);
      abort.abort();
    };
  }, [tunnelActive, tunnelWind, tunnelYaw]);

  useEffect(() => () => tunnelAbortRef.current?.abort(), []);

  const recordFps = useCallback((nextFps: number) => {
    const now = performance.now();
    if (now - lastFpsUpdate.current > 500) {
      lastFpsUpdate.current = now;
      setFps(Math.round(nextFps));
    }
  }, []);

  // The ref is written before the state so the 20 Hz loop, which may fire between this handler and
  // the next render, already sees the new authority. Engaging starts the integral at zero: the
  // proportional term alone asks for most of a full-throttle launch, so there is nothing to carry in.
  const commitCruise = useCallback((next: CruiseState) => {
    if (next.engaged && !cruiseRef.current.engaged) cruiseIntegralRef.current = 0;
    cruiseRef.current = next;
    setCruise(next);
  }, []);

  // The Sema twin is single-owner: `/step` carries the sequence and state_version the client last
  // read and the runtime rejects a mismatch. Two viewers on one backend would therefore steal the
  // lease from each other at 20 Hz, so tabs elect exactly one driver over a BroadcastChannel and the
  // driver rebroadcasts each frame — followers render live at full rate and never touch the backend.
  const applyPatch = useCallback((patch: TwinPatch) => {
    const current = statusRef.current;
    if (!current) return;
    const next = { ...current, generation: patch.generation, sequence: patch.sequence, state_version: patch.state_version, state: patch.frame.state, frame: patch.frame, adaptation: patch.adaptation, sweep: patch.sweep };
    statusRef.current = next;
    setFrame(patch.frame);
    setProvenance(patch.provenance);
    queryClient.setQueryData<LiveStatus>(["circuitframe-status"], next);
  }, [queryClient]);

  // Only a tab that actually wants the twin advancing joins the election, so a tab parked on Form
  // never holds the lease away from a tab sitting in Motion. Oldest wanting tab wins; `seize` lets a
  // follower jump the queue.
  const settle = useCallback(() => {
    const now = performance.now();
    for (const [id, peer] of peersRef.current) if (now - peer.seen > twinLeaseMs) peersRef.current.delete(id);
    peersRef.current.set(twinId, { seen: now, driving: runningRef.current });
    if (seizedRef.current && !peersRef.current.get(seizedRef.current)?.driving) seizedRef.current = null;
    const wanting = [...peersRef.current].filter(([, peer]) => peer.driving).map(([id]) => id).sort();
    setDriverId(seizedRef.current ?? wanting[0] ?? "");
  }, []);

  useEffect(() => {
    const channel = new BroadcastChannel(twinChannelName);
    channelRef.current = channel;
    const claim = () => channel.postMessage({ kind: "claim", id: twinId, driving: runningRef.current });
    channel.onmessage = (event: MessageEvent<TwinMessage>) => {
      const message = event.data;
      // A tab we have not heard from yet gets an immediate reply, so a newly opened tab learns the
      // roster within a round trip instead of stepping once and colliding.
      if (!peersRef.current.has(message.id)) claim();
      peersRef.current.set(message.id, { seen: performance.now(), driving: message.kind !== "claim" || message.driving });
      if (message.kind === "seize") seizedRef.current = message.id;
      if (message.kind === "frame") applyPatch(message.patch);
      settle();
    };
    const heartbeat = window.setInterval(() => { claim(); settle(); }, twinHeartbeatMs);
    claim();
    // One task later: any peer reply to the claim above is already queued ahead of this, so a lone
    // tab adopts the lease within a millisecond while a second tab correctly defers to the first.
    const discovery = window.setTimeout(settle, 0);
    return () => {
      window.clearTimeout(discovery);
      window.clearInterval(heartbeat);
      channel.close();
      channelRef.current = null;
    };
  }, [applyPatch, settle]);

  // Wanting the twin, or giving it up, is announced at once rather than at the next heartbeat.
  useEffect(() => {
    runningRef.current = running;
    channelRef.current?.postMessage({ kind: "claim", id: twinId, driving: running });
    settle();
  }, [running, settle]);

  const takeOver = useCallback(async () => {
    seizedRef.current = twinId;
    runningRef.current = true;
    channelRef.current?.postMessage({ kind: "seize", id: twinId });
    peersRef.current.set(twinId, { seen: performance.now(), driving: true });
    setDriverId(twinId);
    setRunning(true);
    conflictsRef.current = [];
    setConflictLocked(false);
    const next = await getStatus().catch(() => null);
    if (!next) return;
    statusRef.current = next;
    setFrame(next.frame);
    queryClient.setQueryData<LiveStatus>(["circuitframe-status"], next);
  }, [queryClient]);

  useEffect(() => {
    if (!running || !isDriver || conflictLocked) return;
    const timer = window.setInterval(async () => {
      const status = statusRef.current;
      if (!status || steppingRef.current || lifecycleMutationRef.current) return;
      const requestEpoch = lifecycleEpochRef.current;
      steppingRef.current = true;
      // The governor writes its command into the shared control state before the step, so the two
      // sliders it owns show exactly what was posted and a user grabbing one takes over from there.
      const governor = cruiseRef.current;
      if (governor.engaged) {
        const command = cruiseCommand(governor.targetKph / 3.6, status.state.speed_mps, cruiseIntegralRef.current, cruiseStepS);
        cruiseIntegralRef.current = command.integral;
        controlsRef.current = { ...controlsRef.current, throttle: command.throttle, brake: command.brake };
        setControls(controlsRef.current);
      }
      try {
        const response = await stepVehicle(status, controlsRef.current);
        if (requestEpoch !== lifecycleEpochRef.current) return;
        const patch = {
          generation: response.generation,
          sequence: response.sequence,
          state_version: response.state_version,
          frame: response.frame,
          adaptation: response.adaptation,
          // While a regime sweep is armed the backend owns the wind inputs; the rail reads this to
          // stop presenting two of its sliders as if the user still held them.
          sweep: { ...status.sweep, ...response.sweep },
          provenance: response.provenance,
        };
        applyPatch(patch);
        channelRef.current?.postMessage({ kind: "frame", id: twinId, patch });
      } catch (error) {
        if (requestEpoch !== lifecycleEpochRef.current) return;
        const code = error instanceof CircuitFrameApiError ? error.code : "";
        if (code !== "StateConflict" && code !== "GenerationConflict") {
          setRunning(false);
          setNotice(error instanceof CircuitFrameApiError ? `${error.code}: ${error.message}` : "The Sema step failed.");
          return;
        }
        // Something outside this browser moved the twin. Adopt its state and keep going; only a
        // sustained fight means somebody else genuinely owns it.
        const now = performance.now();
        conflictsRef.current = [...conflictsRef.current.filter((at) => now - at < conflictWindowMs), now];
        const resynced = await getStatus().catch(() => null);
        if (resynced && requestEpoch === lifecycleEpochRef.current) {
          statusRef.current = resynced;
          setFrame(resynced.frame);
          queryClient.setQueryData<LiveStatus>(["circuitframe-status"], resynced);
        }
        if (conflictsRef.current.length >= conflictBudget) {
          conflictsRef.current = [];
          setConflictLocked(true);
          // Stop claiming the twin as well, or sibling tabs would keep deferring to a tab that has
          // deliberately given up stepping.
          setRunning(false);
        }
      } finally {
        steppingRef.current = false;
      }
    }, 50);
    return () => window.clearInterval(timer);
  }, [applyPatch, conflictLocked, isDriver, queryClient, running]);

  const changeMode = useCallback((next: ViewMode) => {
    const current = modeRef.current;
    if (current === next) return;
    if (current !== "Flow") setPreviousMode(current);
    modeRef.current = next;
    setMode(next);
    setNotice(null);
    setAnnouncement((previous) => ({ text: `${MODE_LABELS[next]} mode.`, seq: previous.seq + 1 }));
  }, []);

  const setPanel = useCallback((key: PanelKey, value?: boolean) => {
    const active = modeRef.current;
    const panel = chromeRef.current.panels[active];
    const next = value ?? !panel[key];
    if (next === panel[key]) return;
    if (key === "dock" && active !== "Circuit" && active !== "Structure") {
      setAnnouncement((previous) => ({ text: `${panelLabels.dock} is only available in Circuit and Structure.`, seq: previous.seq + 1 }));
      return;
    }
    setChrome((current) => ({ ...current, panels: { ...current.panels, [active]: { ...current.panels[active], [key]: next } } }));
    const text = key === "focus"
      ? `Focus mode ${next ? "on. Inspector, dock, causal rail and mode rail collapsed." : "off. Panels restored."}`
      : `${panelLabels[key]} ${next ? "shown" : "collapsed"}.`;
    setAnnouncement((previous) => ({ text, seq: previous.seq + 1 }));
  }, []);

  // Every shortcut is global, so anything that owns its own keys — the two focus-scoped handlers in
  // PcbBoardView and WindTunnelHud, plus every form control — keeps them.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      if (event.target instanceof Element && event.target.closest(captiveFocus)) return;
      if (event.key >= "1" && event.key <= "8" && event.key.length === 1) {
        event.preventDefault();
        changeMode(MODE_ORDER[event.key.charCodeAt(0) - 49].id);
        return;
      }
      switch (event.key.toLowerCase()) {
        case "f": setPanel("focus"); break;
        case "e": setPanel("inspector"); break;
        case "w": setPanel("dock"); break;
        case "r": setPanel("causal"); break;
        case "m": setPanel("rail"); break;
        case "?": setHelpOpen((open) => !open); break;
        case "escape": setHelpOpen(false); setPanel("focus", false); break;
        default: return;
      }
      event.preventDefault();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [changeMode, setPanel]);

  // Motion and Sema are the only two tabs that are views of a *running* model: Motion has nothing to
  // animate and Sema has no residual history unless the sequence advances, so entering either starts
  // the 20 Hz loop and leaving it stops the loop. Nothing is reset — twin state stays continuous, and
  // Reset is the only thing that zeroes it. No other mode auto-starts.
  //
  // A loop nobody asked to drive must not accelerate for ever, so an auto-start also engages the
  // cruise governor. Pressing Run by hand does not: that is the user asking to drive.
  useEffect(() => {
    if (mode !== "Motion" && mode !== "Sema") return;
    setRunning(true);
    commitCruise({ ...cruiseRef.current, engaged: true });
    if (!autoDriveNoticedRef.current) {
      autoDriveNoticedRef.current = true;
      setNotice(`${MODE_LABELS[mode]} is driving the live twin at 20 Hz, with a demonstration cruise controller in this viewer — not a modelled vehicle ECU — holding ${cruiseRef.current.targetKph} km/h by commanding the same throttle and brake you would. Move either slider to take over. Pause any time; leaving the tab stops the loop but keeps the state, and Reset is the only thing that zeroes it.`);
    }
    return () => {
      setRunning(false);
      commitCruise({ ...cruiseRef.current, engaged: false });
    };
  }, [commitCruise, mode]);

  const commitAssemblyStep = useCallback(async (step: number) => {
    const status = statusRef.current;
    if (!status) return;
    const requestEpoch = lifecycleEpochRef.current;
    assemblyMutationRef.current = true;
    setAssemblyBusy(true);
    try {
      const result = await selectAssemblyStep(step, status.generation);
      if (requestEpoch !== lifecycleEpochRef.current || lifecycleMutationRef.current || result.generation !== status.generation) return;
      rejectedStepRef.current = null;
      queryClient.setQueryData<LiveStatus>(["circuitframe-status"], (current) => current ? { ...current, assembly_step: result.step } : current);
    } catch (error) {
      // Sema owns the discrete step, so the playhead stops rather than running ahead of the model.
      rejectedStepRef.current = step;
      setBuildPlaying(false);
      if (requestEpoch === lifecycleEpochRef.current) setNotice(error instanceof Error ? `${error.message} The assembly playhead is paused at operation ${step + 1}.` : "Assembly step failed.");
    } finally {
      assemblyMutationRef.current = false;
      setAssemblyBusy(false);
    }
  }, [queryClient]);

  const seekBuild = useCallback((progress: number) => {
    rejectedStepRef.current = null;
    buildProgressRef.current = progress;
    setBuildProgress(progress);
    sceneRef.current?.setAssemblyProgress(progress);
  }, []);

  // The Build playhead. One clock, one continuous value: each operation lasts its published cycle
  // time compressed by the speed factor, and the scene is driven straight from the frame callback.
  useEffect(() => {
    if (mode !== "Build") {
      rejectedStepRef.current = null;
      sceneRef.current?.setAssemblyPlaying(false);
      return;
    }
    let frameId = 0;
    let previous = performance.now();
    let shown = buildProgressRef.current;
    let shownAt = previous;
    const tick = (now: number) => {
      frameId = requestAnimationFrame(tick);
      const elapsed = Math.min(0.25, (now - previous) / 1000);
      previous = now;
      const end = Math.max(0, operationsRef.current.length - 1);
      if (buildPlayingRef.current) {
        const cycle = operationsRef.current[Math.min(Math.floor(buildProgressRef.current), end)]?.cycle_time_s ?? 60;
        buildProgressRef.current = Math.min(end, buildProgressRef.current + (elapsed * buildSpeedRef.current) / cycle);
        if (buildProgressRef.current >= end) {
          buildPlayingRef.current = false;
          setBuildPlaying(false);
        }
      }
      sceneRef.current?.setAssemblyProgress(buildProgressRef.current);
      if (buildProgressRef.current !== shown && (now - shownAt > 80 || !buildPlayingRef.current)) {
        shown = buildProgressRef.current;
        shownAt = now;
        setBuildProgress(shown);
      }
    };
    frameId = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(frameId);
      sceneRef.current?.setAssemblyPlaying(false);
    };
  }, [mode]);

  // Entering Build always plays; a finished sequence rewinds first so there is something to watch.
  useEffect(() => {
    if (mode !== "Build") return;
    if (buildProgressRef.current >= Math.max(0, operationsRef.current.length - 1)) seekBuild(0);
    setBuildPlaying(true);
  }, [mode, seekBuild]);

  useEffect(() => {
    // Pressing play is a fresh intent: a step Sema refused earlier is offered to it again.
    if (buildPlaying) rejectedStepRef.current = null;
    buildPlayingRef.current = buildPlaying;
    sceneRef.current?.setAssemblyPlaying(buildPlaying && mode === "Build");
  }, [buildPlaying, mode]);

  useEffect(() => { buildSpeedRef.current = buildSpeed; }, [buildSpeed]);

  // Sema stays authoritative for the discrete step: `assembly_step` only moves when a commit lands,
  // so a dropped round trip is retried on the next display tick instead of silently diverging.
  useEffect(() => {
    if (mode !== "Build" || operations.length === 0) return;
    const step = Math.min(Math.floor(buildProgress), operations.length - 1);
    if (step === statusQuery.data?.assembly_step || step === rejectedStepRef.current) return;
    if (assemblyMutationRef.current || lifecycleMutationRef.current) return;
    void commitAssemblyStep(step);
  }, [mode, buildProgress, operations.length, statusQuery.data?.assembly_step, commitAssemblyStep]);

  const inspectionEntities = useMemo(
    () => (statusQuery.data ? [...statusQuery.data.vehicle.parts, ...statusQuery.data.vehicle.nets].map(({ id, name }) => ({ id, name })) : []),
    [statusQuery.data],
  );

  if (statusQuery.isLoading) {
    return <main className="loading-screen"><div className="loading-mark">CF</div><span>Starting Sema-owned vehicle twin</span></main>;
  }

  if (!statusQuery.data || statusQuery.isError) {
    return <main className="loading-screen error-screen"><div className="loading-mark">!</div><h1>Sema runtime unavailable</h1><p>Start the native service on port 8794, then reload this viewer.</p><code>cargo run -q -p sema-cli -- run examples/magna-ev-digital-twin -- --live --port 8794</code></main>;
  }

  const status = statusQuery.data;
  const sourceGate = status.vehicle.source_gate;
  const exteriorSource = status.vehicle.sources.find((source) => source.render_allowed && source.digest.toLowerCase() === sourceGate.source_mesh_sha256.toLowerCase()) ?? null;

  const reset = async (): Promise<LiveStatus | null> => {
    if (lifecycleMutationRef.current) return null;
    lifecycleMutationRef.current = true;
    lifecycleEpochRef.current += 1;
    setLifecycleBusy(true);
    setRunning(false);
    try {
      const next = await resetVehicle();
      statusRef.current = next;
      queryClient.setQueryData(["circuitframe-status"], next);
      setFrame(next.frame);
      setProvenance(null);
      setCandidate(null);
      setAuthoring(null);
      controlsRef.current = initialControls;
      cruiseIntegralRef.current = 0;
      setControls(initialControls);
      setNotice("Causal state reset to the immutable configuration revision.");
      return next;
    } catch (error) {
      setNotice(error instanceof Error ? error.message : "Reset failed.");
      return null;
    } finally {
      lifecycleEpochRef.current += 1;
      lifecycleMutationRef.current = false;
      setLifecycleBusy(false);
    }
  };

  const changeConfiguration = async (configuration: LiveStatus["configuration_variant"]) => {
    if (configuration === status.configuration_variant || lifecycleMutationRef.current) return;
    lifecycleMutationRef.current = true;
    lifecycleEpochRef.current += 1;
    setRunning(false);
    setLifecycleBusy(true);
    try {
      const result = await selectConfiguration(configuration);
      setFrame(null);
      setCandidate(null);
      setAuthoring(null);
      setSelectedId(null);
      const next = await getStatus();
      if (next.configuration_variant !== result.configuration) throw new Error("The Sema status did not confirm the selected configuration.");
      statusRef.current = next;
      queryClient.setQueryData<LiveStatus>(["circuitframe-status"], next);
      setFrame(next.frame);
      void queryClient.invalidateQueries({ queryKey: ["circuitframe-pcb"] });
      void queryClient.invalidateQueries({ queryKey: ["circuitframe-assembly"] });
      changeMode("Circuit");
      setNotice(`${result.configuration === "conventional" ? "Conventional harness" : "CircuitFrame structural conductor"} comparison selected. Physical deltas remain engineered assumptions.`);
    } catch (error) {
      setNotice(error instanceof Error ? error.message : "Configuration selection failed.");
    } finally {
      lifecycleEpochRef.current += 1;
      lifecycleMutationRef.current = false;
      setLifecycleBusy(false);
    }
  };

  const evaluateCandidate = async () => {
    setCandidateBusy(true);
    try {
      setCandidate(await createCandidate());
      setNotice("Candidate validated by deterministic electrical, thermal, manufacturing, and service gates.");
    } catch (error) {
      setNotice(error instanceof Error ? error.message : "Candidate evaluation failed.");
    } finally {
      setCandidateBusy(false);
    }
  };

  const compileCircuit = async (description: string) => {
    setAuthoringBusy(true);
    try {
      const result = await compileCircuitDescription(description);
      setAuthoring(result);
      setNotice(result.accepted ? "Natural description compiled into a typed, reviewable Sema net relation." : result.diagnostics[0]);
    } catch (error) {
      setNotice(error instanceof Error ? error.message : "Circuit compilation failed.");
    } finally {
      setAuthoringBusy(false);
    }
  };

  const applyCandidate = async () => {
    if (!candidate) return;
    setCandidateBusy(true);
    try {
      const result = await commitCandidate(candidate.selected.id, candidate.selected.base_revision);
      await statusQuery.refetch();
      setCandidate(null);
      setNotice(`Committed ${result.panel_width_mm.toFixed(0)} mm conductor at configuration revision ${result.configuration_revision}.`);
    } catch (error) {
      setNotice(error instanceof Error ? error.message : "Candidate commit failed.");
    } finally {
      setCandidateBusy(false);
    }
  };

  const exportBundle = async () => {
    try {
      await downloadEngineeringExport();
      setNotice("Downloaded the Sema evidence bundle. No manufacturing CAD authority is implied.");
    } catch (error) {
      setNotice(error instanceof Error ? error.message : "Export failed.");
    }
  };

  // The lifecycle demonstration is consumed by ordinary steps, so arming it has to start the loop.
  // That is an auto-start rather than the user asking to drive, so it engages the governor too.
  const runForDemonstration = () => {
    if (following) void takeOver();
    commitCruise({ ...cruiseRef.current, engaged: true });
    setRunning(true);
  };

  const chips: Array<{ key: PanelKey; glyph: string; on: boolean; available: boolean }> = [
    { key: "inspector", glyph: "E", on: showInspector, available: true },
    { key: "dock", glyph: "W", on: showDock, available: dockAvailable },
    { key: "causal", glyph: "R", on: showCausal, available: true },
    { key: "rail", glyph: "M", on: showRail, available: true },
  ];

  const shellClass = `app-shell${tunnelActive ? " tunnel-mode" : ""}${panels.focus ? " focus-mode" : ""}${showCausal ? "" : " causal-closed"}`;
  const workspaceClass = `workspace${showInspector ? "" : " inspector-closed"}${showDock ? "" : " dock-closed"}${showRail ? "" : " rail-closed"}`;
  const workspaceStyle = { "--dock-w": `${showDock ? dockWidth : 0}px`, "--inspector-w": `${showInspector ? inspectorWidth : 0}px` } as CSSProperties;

  return (
    <div className={shellClass}>
      <header className="topbar">
        <div className="brand-lockup"><span className="brand-mark">CF</span><div><strong>CircuitFrame Lab</strong><small>{tunnelActive ? "Wind tunnel · 240-panel source solve" : "Sema automotive digital twin"}</small></div></div>
        <div className="configuration-lockup">
          <span>COMPARISON PROFILE · ASSUMPTION-LABELLED</span>
          <div className="configuration-toggle" role="group" aria-label="Vehicle configuration">
            <button className={status.configuration_variant === "conventional" ? "active" : ""} disabled={lifecycleBusy} aria-pressed={status.configuration_variant === "conventional"} onClick={() => void changeConfiguration("conventional")} title="Conventional serviceable cable and harness topology">Conventional</button>
            <button className={status.configuration_variant === "circuitframe" ? "active" : ""} disabled={lifecycleBusy} aria-pressed={status.configuration_variant === "circuitframe"} onClick={() => void changeConfiguration("circuitframe")} title="Protected structural-conductor topology; engineered assumption">CircuitFrame</button>
          </div>
          <span className="comparison-delta"><b>REV {status.configuration_revision}</b><span>{status.configuration_variant === "circuitframe" ? "structural conductors" : "serviceable harness"}</span></span>
        </div>
        <div className="topbar-actions">
          {!showRail && !tunnelActive && <ModeMiniRail mode={mode} onChange={changeMode} />}
          {tunnelActive && <button className="tunnel-exit" onClick={() => changeMode(previousMode === "Flow" ? "Form" : previousMode)}>Exit wind tunnel</button>}
          <span className="runtime-health"><i />SEMA LIVE</span>
          <span className="frame-rate">{fps || "—"} FPS</span>
          <div className="chrome-strip" role="group" aria-label="Workspace panels">
            <button className={`chrome-focus${panels.focus ? " active" : ""}`} aria-pressed={panels.focus} onClick={() => setPanel("focus")} title={`${panelLabels.focus} — collapse every panel (F)`}>Focus</button>
            {chips.map((chip) => (
              <button
                key={chip.key}
                className={chip.on ? "active" : ""}
                aria-pressed={chip.on}
                disabled={!chip.available}
                onClick={() => setPanel(chip.key)}
                title={`${panelLabels[chip.key]}${chip.available ? "" : " — Circuit and Structure only"} (${chip.glyph})`}
              >
                {chip.glyph}<span className="sr-only">{panelLabels[chip.key]}</span>
              </button>
            ))}
            <button className={`chrome-help${helpOpen ? " active" : ""}`} aria-expanded={helpOpen} onClick={() => setHelpOpen((open) => !open)} title="Keyboard shortcuts (?)">?</button>
          </div>
          <button className="progress-button" onClick={() => setProgressOpen(true)}><i style={{ width: `${status.progress.reduce((sum, item) => sum + item.percent, 0) / status.progress.length}%` }} />Progress</button>
        </div>
        {helpOpen && (
          <div className="shortcut-sheet" role="dialog" aria-label="Keyboard shortcuts">
            <strong>Workspace keys</strong>
            <dl>{shortcuts.map(([key, description]) => <div key={key}><dt>{key}</dt><dd>{description}</dd></div>)}</dl>
            <small>Keys are ignored while a field, slider or the board canvas has focus.</small>
          </div>
        )}
      </header>

      <main className={workspaceClass} style={workspaceStyle} ref={workspaceRef}>
        <ModeRail mode={mode} onChange={changeMode} />
        <VehicleStage
          mode={mode}
          configurationVariant={status.configuration_variant}
          frame={frame}
          selectedId={selectedId}
          section={section}
          closuresOpen={closuresOpen}
          assemblyStep={status.assembly_step}
          operations={operations}
          exportRequest={glbExportRequest}
          sourceGate={sourceGate}
          exteriorSource={exteriorSource}
          aeroFidelity={status.fidelity.aerodynamics}
          tunnel={{
            basis: basisQuery.data ?? null,
            measurement: tunnelFrame,
            windMps: tunnelWind,
            yawDeg: tunnelYaw,
            surfaceCp: tunnelSurfaceCp,
            fidelityNote: status.fidelity.aerodynamics,
            onWind: setTunnelWind,
            onYaw: setTunnelYaw,
            onSurfaceCp: setTunnelSurfaceCp,
            onExit: () => changeMode(previousMode === "Flow" ? "Form" : previousMode),
          }}
          inspectionEntities={inspectionEntities}
          onSelect={setSelectedId}
          onFps={recordFps}
          onClosureCount={setClosureCount}
          onExportResult={setNotice}
          onScene={(scene) => { sceneRef.current = scene; }}
        />
        <StageWorkbench
          mode={mode}
          pcb={pcbQuery.data ?? null}
          pcbError={pcbQuery.error instanceof Error ? pcbQuery.error.message : null}
          assembly={assemblyQuery.data ?? null}
          assemblyError={assemblyQuery.error instanceof Error ? assemblyQuery.error.message : null}
          nets={status.vehicle_nets}
          parts={status.vehicle.parts}
          configurationVariant={status.configuration_variant}
          selectedNetId={selectedNetId}
          onSelectNet={setSelectedNetId}
          selectedPartId={selectedId}
          onSelectPart={setSelectedId}
        />
        {showDock && (
          <Splitter
            className="splitter-dock"
            label="Workbench dock width"
            width={dockWidth}
            min={dockBounds.min}
            max={dockMax}
            resolve={(clientX) => (workspaceRef.current?.getBoundingClientRect().right ?? viewportWidth) - clientX - (showInspector ? inspectorWidth : 0)}
            onPreview={(width) => workspaceRef.current?.style.setProperty("--dock-w", `${width}px`)}
            onCommit={(width) => setChrome((current) => ({ ...current, dockWidth: width }))}
            onReset={() => setChrome((current) => ({ ...current, dockWidth: defaultDockWidth }))}
          />
        )}
        {showInspector && (
          <Splitter
            className="splitter-inspector"
            label="Engineering inspector width"
            width={inspectorWidth}
            min={inspectorBounds.min}
            max={inspectorMax}
            resolve={(clientX) => (workspaceRef.current?.getBoundingClientRect().right ?? viewportWidth) - clientX}
            onPreview={(width) => workspaceRef.current?.style.setProperty("--inspector-w", `${width}px`)}
            onCommit={(width) => setChrome((current) => ({ ...current, inspectorWidth: width }))}
            onReset={() => setChrome((current) => ({ ...current, inspectorWidth: defaultInspectorWidth }))}
          />
        )}
        {!sourceGate.presentation_qualified && (
          <section className="source-gate-overlay" role="status" aria-live="polite">
            <span className="eyebrow">REFERENCE INGEST · BLOCKED</span>
            <h1>Attributed EV reconstruction is unavailable</h1>
            <p>The viewer will not substitute a procedural car for missing source geometry. Load an approved, rights-compatible exterior and bind every reconstructed system to explicit evidence or engineered assumptions.</p>
            <div className="source-gate-grid">
              <div><strong>Required input</strong><span>An attributed exterior asset with digest, dimensions, rights scope, and fidelity; all inferred systems must remain visibly assumption-labelled.</span></div>
              <div><strong>Planned comparison</strong><span>Conventional and CircuitFrame configurations over shared canonical identities; unchanged parts retain the same geometry digest.</span></div>
            </div>
            <small>{sourceGate.bound_fixture_groups} groups remain bound to an unqualified fixture. Presentation and export stay blocked until replacement.</small>
          </section>
        )}
        <ContextInspector mode={mode} status={status} frame={frame} provenance={provenance} selectedId={selectedId} candidate={candidate} candidateBusy={candidateBusy} authoring={authoring} authoringBusy={authoringBusy} running={running} onRunLoop={runForDemonstration} onResetTwin={reset} onCreateCandidate={evaluateCandidate} onCommitCandidate={applyCandidate} onCompileCircuit={compileCircuit} onExport={exportBundle} onExportGlb={() => setGlbExportRequest((request) => request + 1)} />
      </main>

      <CausalRail
        mode={mode}
        status={status}
        frame={frame}
        controls={controls}
        running={running}
        lifecycleBusy={lifecycleBusy}
        assemblyBusy={assemblyBusy}
        section={section}
        transport={{ progress: buildProgress, playing: buildPlaying, speed: buildSpeed, onPlaying: setBuildPlaying, onSpeed: setBuildSpeed, onSeek: seekBuild }}
        closures={closureCount > 0 ? { open: closuresOpen, onOpen: commitClosures } : null}
        cruise={{ engaged: cruise.engaged, targetKph: cruise.targetKph, onEngaged: (engaged) => commitCruise({ ...cruiseRef.current, engaged }), onTarget: (targetKph) => commitCruise({ ...cruiseRef.current, targetKph }) }}
        onControls={setControls}
        onRunning={(next) => {
          // Run by hand is the user asking to drive, so the governor hands the sliders back.
          if (next) {
            if (following) void takeOver();
            commitCruise({ ...cruiseRef.current, engaged: false });
          }
          setRunning(next);
        }}
        onReset={reset}
        onSection={setSection}
      />

      {progressOpen && <><button className="panel-scrim" onClick={() => setProgressOpen(false)} aria-label="Close progress" /><ProgressPanel status={status} onClose={() => setProgressOpen(false)} /></>}
      {notice && <div className="notice" role="status"><span>{notice}</span><button onClick={() => setNotice(null)} aria-label="Dismiss notification">×</button></div>}
      {following && (
        <div className="notice notice-follow" role="status">
          <span>{conflictLocked
            ? "Another client outside this browser is driving this twin. This viewer stopped competing for it and is showing the last state it read."
            : "Another tab is driving this twin. This viewer is following it live; the Sema runtime accepts one driver at a time."}</span>
          <button className="notice-action" onClick={() => void takeOver()}>Take over</button>
        </div>
      )}
      <span className="sr-only" role="status" key={announcement.seq}>{announcement.text}</span>
    </div>
  );
}
