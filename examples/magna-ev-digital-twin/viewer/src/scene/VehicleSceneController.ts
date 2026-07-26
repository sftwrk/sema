import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { GLTFExporter } from "three/addons/exporters/GLTFExporter.js";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import { WindTunnelLayer } from "./WindTunnelLayer";
import type { AeroBasis, TunnelMeasurement } from "./windTunnelField";
import type { DynamicsFrame, OperationDefinition, SourceGate, SourceRecord, ViewMode } from "../types";


/**
 * One mechanical mesh in the build sequence. `base` is the pose the CAD authored, `staged` is where
 * the part waits before its operation runs. Nothing about a node is per-mesh: the reveal step and
 * the fade both belong to the entity, so a 737-mesh assembly still reads as ~40 parts arriving.
 */
interface AssemblyNode {
  object: THREE.Object3D;
  entityId: string;
  base: THREE.Vector3;
  staged: THREE.Vector3;
  revealStep: number;
}

/** One corner of the solved double-wishbone closure, `frame.suspension.<corner>`. */
interface CornerSuspension {
  vertical_load_n: number;
  wheel_travel_m: number;
  camber_deg: number;
  toe_deg: number;
  damper_length_m: number;
  spring_force_n: number;
  travel_utilisation: number;
}
const suspensionCornerFields = ["front_left", "front_right", "rear_left", "rear_right"] as const;
type SuspensionBlock = Record<typeof suspensionCornerFields[number], CornerSuspension>;

/**
 * The solved linkage is newer than the frame contract this viewer was written against, so the block
 * is narrowed rather than assumed: an older backend simply reports no suspension and the corner rigs
 * fall back to axle load.
 */
function frameSuspension(frame: DynamicsFrame): SuspensionBlock | null {
  if (!("suspension" in frame)) return null;
  const block = frame.suspension;
  if (!block || typeof block !== "object") return null;
  for (const field of suspensionCornerFields) if (!(field in block)) return null;
  // All four corner keys are present, so the backend is publishing the full per-corner closure.
  const corners = block as SuspensionBlock;
  return corners;
}
const palette = {
  pearl: 0xe8e7e2,
  aluminium: 0x9ca4a6,
  dark: 0x111416,
  glass: 0x172126,
  hv: 0xf36c21,
  lv: 0x2676d9,
  signal: 0x7654d6,
  thermal: 0x18bfd0,
  copper: 0xb76536,
  valid: 0x147d64,
};
/**
 * CAD entities the process model never names. The B-Rep decomposition is finer than the consumed
 * part list, so each of these is pinned to the operation that physically installs it; every other
 * entity takes the first `manufacturing_operations` entry that consumes it.
 */
const assemblyEntityOperations: Record<string, string> = {
  "crash-structure": "op-010",
  "circuitframe-conductors": "op-020",
  "hv-pack-front": "op-020",
  "hv-pack-rear": "op-020",
  "hv-charge": "op-020",
  "lv-zones": "op-020",
  "data-backbone": "op-020",
  "front-drive-control": "op-020",
  "rear-drive-control": "op-020",
  "thermal-sensors": "op-020",
  "reduction-gears": "op-060",
  "heat-pump": "op-060",
  cockpit: "op-080",
  "onboard-charger": "op-100",
  "dc-dc": "op-100",
  "charge-port": "op-100",
  "lv-battery": "op-100",
};
/**
 * Where a part waits before its operation seats it, metres in the CAD frame (+x rearward, +y vehicle
 * right, +z up). A non-zero y is mirrored onto the part's own side, so sills and corner modules come
 * in from outboard instead of all sliding across from the right.
 */
const assemblyApproachVectors: Record<string, readonly [number, number, number]> = {
  "crash-structure": [-1.7, 0, 0],
  "sill-panels": [0, 1.2, 0],
  "circuitframe-conductors": [0, 0.9, 0],
  "hv-junction": [0, 0, 0.9],
  "front-zone-controller": [0, 0, 0.85],
  "rear-zone-controller": [0, 0, 0.85],
  "cabin-zone-controller": [0, 0, 0.85],
  "central-compute": [0, 0, 0.85],
  "battery-modules": [0, 0, -1.9],
  "front-inverter": [0, 0, 0.8],
  "rear-inverter": [0, 0, 0.8],
  "thermal-loop": [0, 0, 0.8],
  "heat-pump": [0, 0, 0.8],
  brakes: [0, 0.9, 0],
  wheels: [0, 1.3, 0],
  tires: [0, 1.6, 0],
  suspension: [0, 0.9, -0.35],
  seats: [0, 0, 1.5],
  cockpit: [0, 0, 1.3],
  "onboard-charger": [0, 0, 0.8],
  "dc-dc": [0, 0, 0.8],
  "charge-port": [0, 0, 0.8],
  "lv-battery": [0, 0, 0.8],
};
/** Parts with no authored approach rise onto the line from below. */
const defaultApproachVector: readonly [number, number, number] = [0, 0, -1.05];
/** The build playhead spans one unit per operation; twelve operations, so eleven is fully built. */
const fallbackLastAssemblyStep = 11;
/** Solver wheel radius, `physics.sema:WHEEL_RADIUS_M`. Drivetrain spin uses this; the tyre does NOT.
 *  The licensed presentation mesh's arch only accepts a 0.305 m tyre, so the visible wheel rolls at
 *  its own measured radius to stay planted against the scrolling road, and the two differ by 21%.
 *  Never derive one from the other or one of the two contradictions becomes visible. */
const wheelRadiusM = 0.3695;
/** `physics.sema:GEAR_RATIO` split across the two visible reduction stages. */
const gearStageRatio = 3.0166;
/** `physics.sema:GEAR_RATIO`: motor revolutions per wheel revolution, whole reduction. */
const finalDriveRatio = 9.1;
/** Metres of road per texture tile; the scroll offset is the solved distance over this. */
const roadTileM = 2;
/**
 * Solved corner jounce is millimetric, so the rigid body attitude it implies is invisible. This
 * multiplies the whole corner solution until a real 3 m/s^2 stop reads, without caricature.
 */
const bodyAttitudeGain = 3.2;
/**
 * The reduced model carries no lateral load transfer, so cornering produces identical left and
 * right corners. This is the wheel travel per g that a real anti-roll balance would add.
 */
const rollTravelPerGM = 0.03;
/**
 * Seed axle and track geometry, metres in the CAD frame. Replaced by the measured wheel centres as
 * soon as the corner rigs exist, so a CAD revision moves the pitch solution with it.
 */
const seedAxleGeometry = { frontX: -1.47389, rearX: 1.41611, halfTrack: 0.8175, centreY: 0 };
/** Fallback wheel rate per corner, N/m, used only while `frame.suspension` is absent. */
const cornerWheelRateNPerM = 45000;
/** Declared bump and rebound stops, metres of wheel travel. */
const jounceLimitM = 0.09;
const reboundLimitM = 0.08;
/**
 * How far a tire may reach below the road before the contact guard calls it breached, metres. The
 * measured closure in `settleContactPatches` holds the real figure at zero; the tolerance exists so
 * that a regression in the rig chain, the wheel geometry or the pose gains is reported, not hidden.
 */
const contactToleranceM = 0.0005;
/**
 * Every surface the car stands on, as the clearance in metres it keeps BELOW the one measured
 * contact plane. Each value is a positive drop and none may be zero or negative: level with the
 * plane a surface z-fights the contact patch, and above it a surface cuts the tire it is drawn to
 * carry. The wind tunnel's grid used to sit a millimetre over the plane, which is exactly what a
 * wheel sunk into the floor looks like from a low camera.
 */
const surfaceDropM = {
  ground: 0.002,
  motionRoad: 0.001,
  /** A decal on the road rather than a surface of its own, so it rides between road and rubber. */
  contactShadow: 0.0005,
  /** The tunnel's measurement grid, ruled a millimetre over the dark plane and under the tire. */
  studioGrid: 0.001,
};
/** Fraction of the closure sweep spent staggering, so the panels never move as one rigid block. */
const closureStaggerSpan = 0.34;
const conventionalElectricalRouteIds = [
  "hv-pack-front",
  "hv-pack-rear",
  "hv-charge",
  "lv-zones",
  "data-backbone",
  "front-drive-control",
  "rear-drive-control",
  "thermal-sensors",
] as const;
const circuitFrameElectricalRouteIds = ["circuitframe-conductors"] as const;
const electricalRouteIds = new Set<string>([...conventionalElectricalRouteIds, ...circuitFrameElectricalRouteIds]);
const cornerNames = ["front-left", "front-right", "rear-left", "rear-right"] as const;
/** Longitudinal stations used to sample the attributed body plan for containment checks. */
const bodyPlanStationCount = 81;
/** Deep studio red used for the paint in wind-tunnel mode only. */
const tunnelPaint = { color: 0x8c1220, metalness: 0.24, roughness: 0.31, clearcoat: 1, clearcoatRoughness: 0.045, envMapIntensity: 1.05 };
const hiddenMechanicalEntitiesByMode: Partial<Record<ViewMode, ReadonlySet<string>>> = {
  Structure: new Set(["tires", "wheels"]),
  // Motion shows the whole running gear; only the crash rails get in the way of the driveline.
  Motion: new Set(["crash-structure"]),
};
const visibleMechanicalSystems: Record<ViewMode, ReadonlySet<string>> = {
  Form: new Set(),
  Structure: new Set(["structure", "battery", "running-gear", "steering"]),
  Circuit: new Set(["structure", "battery", "driveline", "power-electronics", "electrical"]),
  Motion: new Set(["structure", "battery", "driveline", "running-gear", "steering"]),
  Flow: new Set(),
  Build: new Set(["structure", "battery", "driveline", "power-electronics", "running-gear", "steering", "thermal", "electrical", "interior", "robot"]),
  Sema: new Set(["battery", "driveline"]),
  Evidence: new Set(),
};


interface SceneAssetDescriptor {
  id: string;
  path: string;
  sha256: string;
}

type ExteriorAsset = SourceGate["exterior_lods"][number];
type MechanicalAsset = SourceGate["mechanical_lods"][number];
interface MechanicalMeshRecord {
  mesh: THREE.Mesh;
  entityId: string;
  role: string;
  materialClass: string;
  dynamicRole: string;
}

/**
 * Nested corner rig: `travel` carries the whole upright vertically, `steer` takes toe plus rack
 * angle, `camber` leans the wheel plane, `roll` spins it. Two rigs exist per corner — one for the
 * attributed exterior wheel, one for the CAD running gear — and both are driven identically.
 */
interface CornerRig {
  field: typeof suspensionCornerFields[number];
  /** Index into `suspensionCornerFields`; both rigs of a corner share one contact solution. */
  index: number;
  front: boolean;
  centre: THREE.Vector3;
  travel: THREE.Group;
  steer: THREE.Group;
  camber: THREE.Group;
  roll: THREE.Group;
  /** Multiplies metres into this rig's local units: the CAD scene is still millimetres here. */
  unitScale: number;
  /** The CAD rig also carries a visible linkage; the exterior wheel is a bare ghost. */
  linkage: SuspensionRig | null;
  /** Steering axis in this rig's frame: the CAD kingpin once the outboard ball joints are read. */
  kingpin: THREE.Vector3;
  /** Tire vertices frozen into the roll frame. Non-null marks a rig the contact guard measures. */
  contactVertices: Float32Array | null;
  /** The tire meshes those vertices came from, so the guard can tell what is actually on screen. */
  contactMeshes: THREE.Mesh[];
  /** Rest depth of the tire below its own hub, metres: the contact reference with faceting removed. */
  contactRadius: number;
  /** Static travel, metres, that puts this rig's own tire on the shared plane; see `seatContactRigs`. */
  contactSeatM: number;
  /** The attributed exterior defines the plane, the axle geometry and the one travel per corner. */
  defining: boolean;
}

/**
 * Which of the two wheel sets a list of rigs covers. The guard publishes this for the set it can
 * see and again for the set it measured, so a reader can tell an honest number about the wrong mesh
 * from an honest number about the one on screen.
 */
function wheelSetNames(rigs: readonly CornerRig[]): string {
  const exterior = rigs.some((rig) => rig.defining);
  const cad = rigs.some((rig) => !rig.defining);
  if (exterior && cad) return "exterior+cad";
  return exterior ? "exterior" : cad ? "cad" : "none";
}

/** Linkage members that follow the upright without belonging to it. */
interface SuspensionRig {
  field: typeof suspensionCornerFields[number];
  /** Wishbone legs, rotated about their inboard bush; `lever` is the lateral arm to the knuckle. */
  arms: Array<{ pivot: THREE.Group; lever: number }>;
  damper: THREE.Group | null;
  damperLengthM: number;
  /** Damper axis component of one metre of wheel travel. */
  damperAxialFraction: number;
  /** Coils bottom-up; coil `i` of `n` follows `1 - i/(n-1)` of the travel. */
  coils: THREE.Object3D[];
  unitScale: number;
}

interface RobotAnchors {
  base: THREE.Vector3;
  shoulder: THREE.Vector3;
  elbow: THREE.Vector3;
  wrist: THREE.Vector3;
  axes: { shoulder: THREE.Vector3; elbow: THREE.Vector3; wrist: THREE.Vector3 };
}

interface MechanicalManifest {
  schema: string;
  authority: string;
  features: number;
  artifacts: { lods: MechanicalAsset[] };
  nodes: Array<{ entity_id: string; system: string }>;
  kinematics?: {
    assembly_robot?: {
      base: number[];
      shoulder: number[];
      elbow: number[];
      wrist: number[];
      tool?: number[];
      axes?: { shoulder: number[]; elbow: number[]; wrist: number[] };
    };
  };
}

/** One articulated exterior panel, `closures[]` beside the LOD descriptors in the same manifest. */
interface ExteriorClosure {
  id: string;
  mesh: string;
  hinge_origin_m: [number, number, number];
  hinge_axis: [number, number, number];
  open_rad: number;
  kind: "door" | "hood" | "hatch" | "charge-flap";
}

interface ExteriorManifest {
  lods: ExteriorAsset[];
  closures?: ExteriorClosure[];
}

/** A bound closure: the hinge its panel was reparented into, and how far that hinge swings. */
interface ClosureHinge {
  id: string;
  pivot: THREE.Group;
  axis: THREE.Vector3;
  openRad: number;
}

/**
 * `build_robot()` in `tools/generate-mechanical-assembly.py`, absolute GLB millimetres. The manifest
 * publishes these, so this only covers an asset that predates the `kinematics` block.
 */
const fallbackRobotAnchors: RobotAnchors = {
  base: new THREE.Vector3(1150, -2600, 70),
  shoulder: new THREE.Vector3(1150, -2600, 630),
  elbow: new THREE.Vector3(1130, -2260, 1470),
  wrist: new THREE.Vector3(1180, -1500, 1300),
  axes: { shoulder: new THREE.Vector3(0, 1, 0), elbow: new THREE.Vector3(0, 1, 0), wrist: new THREE.Vector3(0, 0, 1) },
};

export interface VerifiedExteriorAsset {
  id: string;
  path: string;
  sha256: string;
}

export type ExteriorAssetStatus = { ok: true; asset: VerifiedExteriorAsset; mechanical: VerifiedExteriorAsset } | { ok: false; error: string };

function assetTier(asset: SceneAssetDescriptor): "hero" | "medium" | "compact" | null {
  const id = asset.id.toLowerCase();
  if (id.includes("hero")) return "hero";
  if (id.includes("medium")) return "medium";
  if (id.includes("compact")) return "compact";
  return null;
}

/**
 * Which LOD ladder a viewport earns. The two callers are deliberately split: the exterior is the
 * surface the eye is actually on, and its medium tier carries more than twenty times hero's shell
 * error, so hero is taken at any workstation-sized canvas and only a genuinely small one drops tier.
 * The mechanical assembly is read at a distance behind a ghosted body, so it keeps the conservative
 * ladder rather than spending frame time where nobody is looking.
 *
 * Mechanical hero is 1,368,362 triangles against the exterior hero's 823,792, and the two are resident
 * together in Structure, Circuit and Build. Loading both at hero crashed a headless tab outright and
 * measured 2 fps before that, so the mechanical ladder is capped at medium: 812,344 triangles seen
 * through a ghosted body at working distance, where the hero tier's extra half-million triangles are
 * not resolvable. Raise `mechanicalCeiling` to "hero" only with a frame-time measurement on real
 * hardware, taken with a fresh browser per configuration.
 */
const exteriorTierThresholds = { hero: 1000, medium: 600 };
const mechanicalTierThresholds = { hero: 1800, medium: 900 };
const mechanicalCeiling: "hero" | "medium" | "compact" = "medium";
/** Best tier first, so an upgrade can tell a better tier from a merely different one. */
const tierRank = { hero: 0, medium: 1, compact: 2 };
/** Milliseconds the canvas must hold its new size before an exterior upgrade is worth starting. */
const exteriorUpgradeSettleMs = 900;

function sceneAssetCandidates<T extends SceneAssetDescriptor>(assets: T[], displayWidthPx: number, thresholds: { hero: number; medium: number }, ceiling: "hero" | "medium" | "compact" = "hero"): T[] {
  // A tier above the ceiling is excluded outright, never merely deprioritised, so it cannot return as a fallback.
  const allowed = assets.filter((asset) => {
    const tier = assetTier(asset);
    return tier === null || tierRank[tier] >= tierRank[ceiling];
  });
  const wide = displayWidthPx >= thresholds.hero ? ["hero", "medium", "compact"] : displayWidthPx >= thresholds.medium ? ["medium", "compact"] : ["compact"];
  const preferred = wide.flatMap((tier) => allowed.filter((asset) => assetTier(asset) === tier));
  return [...preferred, ...allowed.filter((asset) => !preferred.includes(asset))];
}

async function sha256Hex(bytes: ArrayBuffer): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/**
 * One `roadTileM` of carriageway: lane edges, a dashed centre line and an expansion joint. It tiles
 * along travel only, so the lane markings stay lane markings instead of repeating sideways.
 */
function createRoadTexture(): THREE.CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = 128;
  canvas.height = 512;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("The motion road surface needs a 2D canvas context.");
  context.fillStyle = "#121618";
  context.fillRect(0, 0, 128, 512);
  context.fillStyle = "#171c1f";
  context.fillRect(0, 118, 128, 276);
  for (let grain = 0; grain < 900; grain += 1) {
    const x = (grain * 61) % 128;
    const y = (grain * 173) % 512;
    context.fillStyle = grain % 3 === 0 ? "rgba(255,255,255,0.035)" : "rgba(0,0,0,0.05)";
    context.fillRect(x, y, 2, 2);
  }
  context.fillStyle = "rgba(206,214,214,0.62)";
  context.fillRect(0, 118, 128, 3);
  context.fillRect(0, 391, 128, 3);
  context.fillStyle = "rgba(224,230,228,0.5)";
  context.fillRect(0, 254, 64, 4);
  context.fillStyle = "rgba(0,0,0,0.4)";
  context.fillRect(124, 118, 4, 276);
  const texture = new THREE.CanvasTexture(canvas);
  texture.wrapS = THREE.RepeatWrapping;
  texture.wrapT = THREE.ClampToEdgeWrapping;
  texture.colorSpace = THREE.SRGBColorSpace;
  texture.anisotropy = 8;
  texture.repeat.set(60 / roadTileM, 1);
  return texture;
}

/** A soft elliptical occlusion under the car; the key light's shadow alone does not ground it. */
function createContactShadowTexture(): THREE.CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = 256;
  canvas.height = 128;
  const context = canvas.getContext("2d");
  if (!context) throw new Error("The motion contact shadow needs a 2D canvas context.");
  const gradient = context.createRadialGradient(128, 64, 6, 128, 64, 118);
  gradient.addColorStop(0, "rgba(0,0,0,0.92)");
  gradient.addColorStop(0.55, "rgba(0,0,0,0.46)");
  gradient.addColorStop(1, "rgba(0,0,0,0)");
  context.fillStyle = gradient;
  context.fillRect(0, 0, 256, 128);
  return new THREE.CanvasTexture(canvas);
}

export class VehicleSceneController {
  private readonly renderer: THREE.WebGLRenderer;
  private readonly scene = new THREE.Scene();
  private readonly camera = new THREE.PerspectiveCamera(36, 1, 0.05, 120);
  private readonly controls: OrbitControls;
  private readonly raycaster = new THREE.Raycaster();
  private readonly pointer = new THREE.Vector2();
  private readonly vehicle = new THREE.Group();
  private readonly sourcedExteriorGroup = new THREE.Group();
  private readonly mechanicalGroup = new THREE.Group();
  private readonly ground = new THREE.Mesh(
    new THREE.PlaneGeometry(30, 30),
    new THREE.MeshStandardMaterial({ color: 0x111719, roughness: 0.92, metalness: 0.08 }),
  );
  /** Motion's static reference: the road scrolls at the solved speed so wheel spin reads as travel. */
  private readonly roadTexture = createRoadTexture();
  private readonly motionRoad = new THREE.Mesh(
    new THREE.PlaneGeometry(60, 26),
    new THREE.MeshStandardMaterial({ map: this.roadTexture, roughness: 0.94, metalness: 0.05 }),
  );
  private readonly contactShadow = new THREE.Mesh(
    new THREE.PlaneGeometry(5.8, 2.9),
    new THREE.MeshBasicMaterial({ map: createContactShadowTexture(), transparent: true, opacity: 0.55, depthWrite: false }),
  );
  private rotorAngle = 0;
  private continuityStep = fallbackLastAssemblyStep;
  private continuityLit = false;
  /** Fine studio floor, wind-tunnel mode only; the reference is a measured grid, not a game plane. */
  private readonly studioFloor = new THREE.Group();
  /** Rotated by `WindTunnelLayer.setYaw`; the tunnel axis stays fixed and the turntable moves. */
  private readonly tunnelPivot = new THREE.Group();
  /** Carries the fixed pi that turns the GLB's -x nose into the +x nose the panel frame expects. */
  private readonly tunnelFrame = new THREE.Group();
  private tunnelLayer: WindTunnelLayer | null = null;
  private sourcedExteriorScene: THREE.Group | null = null;
  private aeroBasis: AeroBasis | null = null;
  private aeroBasisInstalled = false;
  private tunnelMounted = false;
  private readonly bodyPlanHalfWidths = new Float32Array(bodyPlanStationCount);
  private bodyPlanMinX = -2.48;
  private bodyPlanMaxX = 2.48;
  private bodyPlanReady = false;
  private readonly axleGeometry = { ...seedAxleGeometry };
  private readonly cornerRigs: CornerRig[] = [];
  /**
   * The one number every surface the car stands on is placed from: world z of the plane the tires
   * touch, measured from the attributed wheel geometry rather than assumed anywhere.
   */
  private contactPlaneZ = 0;
  /** Measured tire radius, metres, published beside the solver's own `wheelRadiusM`. */
  private contactRadiusM = 0;
  /** Metres of travel per corner, indexed as `suspensionCornerFields`; both rigs of a corner share it. */
  private readonly cornerTravelM = new Float64Array(suspensionCornerFields.length);
  /** Deepest measured tire of each corner this frame, metres below the plane, before the closure. */
  private readonly cornerDepthScratch = new Float64Array(suspensionCornerFields.length);
  private contactGuardBreached = false;
  /** Each corner's contact rig beside its CAD running-gear twin, re-measured by the guard each frame. */
  private readonly wheelPairs: Array<{ contact: CornerRig; mechanical: CornerRig }> = [];
  private readonly pairScratch = new THREE.Vector3();
  /** Smoothed rigid-body attitude. Position is derived from it, so the state is what gets eased. */
  private readonly attitude = { roll: 0, pitch: 0, yaw: 0, lateral: 0, heave: 0 };
  /** Pitch and roll pivot here: the contact plane at the wheelbase and track centre. */
  private readonly attitudePivot = new THREE.Vector3();
  private readonly poseScratch = new THREE.Vector3();
  private readonly closureHinges: ClosureHinge[] = [];
  private closureTarget = 0;
  private closureApplied = 0;
  private readonly sourcedWheelMeshes: THREE.Mesh[] = [];
  private readonly entityMaterialCache = new Map<string, THREE.Material>();
  private readonly sourcedBodyMeshes: THREE.Mesh[] = [];
  private readonly rotorPivots: THREE.Group[] = [];
  private readonly gearPivots: THREE.Group[] = [];
  /** Canvas width the mounted exterior LOD was chosen for, and the guards around re-choosing it. */
  private exteriorDisplayWidthPx = 0;
  private exteriorLoading = false;
  private exteriorUpgradeTimer = 0;
  /** Half-shafts spin about their own axis, so each keeps the quaternion that aligned it. */
  private readonly driveshaftPivots: Array<{ pivot: THREE.Group; rest: THREE.Quaternion }> = [];
  private readonly coilMaterials = new Set<THREE.MeshStandardMaterial>();
  private readonly robotRoot = new THREE.Group();
  private robotAnchors: RobotAnchors | null = null;
  private readonly robotJoints: { shoulder?: THREE.Group; elbow?: THREE.Group; wrist?: THREE.Group } = {};
  private readonly mechanicalMaterials = new Set<THREE.MeshStandardMaterial | THREE.MeshPhysicalMaterial>();
  private readonly selectable: THREE.Object3D[] = [];
  private readonly entityObjects = new Map<string, THREE.Object3D[]>();
  private readonly entitySystems = new Map<string, string>();
  private readonly electricalRouteMaterials = new Set<THREE.MeshStandardMaterial>();
  /** Per-mesh route materials with their longitudinal station, for the continuity-test sweep. */
  private readonly electricalRouteScan: Array<{ material: THREE.MeshStandardMaterial; x: number }> = [];
  /** One material set per entity, so a part can fade in without dragging the whole assembly with it. */
  private readonly entityMaterials = new Map<string, Set<THREE.MeshStandardMaterial | THREE.MeshPhysicalMaterial>>();
  private readonly entityCentres = new Map<string, THREE.Vector3>();
  private readonly assemblyNodes: AssemblyNode[] = [];
  private readonly assemblyNodesByStep = new Map<number, AssemblyNode[]>();
  private readonly assemblySteps = new Map<string, number>();
  private assemblyOperations: readonly OperationDefinition[] = [];
  private assemblyLastStep = fallbackLastAssemblyStep;
  private assemblyProgress = fallbackLastAssemblyStep;
  private assemblyPlaying = false;
  private appliedAssemblyFloor = Number.NaN;
  private readonly selectedMaterials = new Map<THREE.MeshStandardMaterial | THREE.MeshPhysicalMaterial, { color: number; intensity: number }>();
  private readonly sectionPlane = new THREE.Plane(new THREE.Vector3(-1, 0, 0), 0);
  private readonly sectionVisual = new THREE.Mesh(
    new THREE.PlaneGeometry(3.3, 2.5),
    new THREE.MeshBasicMaterial({ color: 0xf36c21, transparent: true, opacity: 0.09, side: THREE.DoubleSide, depthWrite: false }),
  );
  private readonly clock = new THREE.Clock();
  private animationFrame = 0;
  private readonly motionPreference = window.matchMedia("(prefers-reduced-motion: reduce)");
  private reducedMotion = this.motionPreference.matches;
  private pickStart: { pointerId: number; x: number; y: number; moved: boolean } | null = null;
  private activeExterior: VerifiedExteriorAsset | null = null;
  private activeMechanical: VerifiedExteriorAsset | null = null;
  private lastFrameTimeMs = performance.now();
  private latestFrameReceivedAtMs = performance.now();
  private readonly stageBackground = new THREE.Color(0x0b0f11);
  private readonly studioBackground = new THREE.Color(0x060809);
  private readonly stageFog = new THREE.FogExp2(0x0b0f11, 0.026);
  private resizeObserver: ResizeObserver;
  private narrowViewport = false;
  private mode: ViewMode = "Form";
  private configurationVariant: "conventional" | "circuitframe" = "conventional";
  private latestFrame: DynamicsFrame | null = null;
  private selectedId: string | null = null;
  private motionRigged = false;
  private renderedDistanceM = 0;
  private disposed = false;

  constructor(
    private readonly canvas: HTMLCanvasElement,
    private readonly sourceGate: SourceGate,
    private readonly exteriorSource: SourceRecord | null,
    private readonly onSelect: (entityId: string) => void,
    private readonly onMetrics: (fps: number) => void,
    private readonly onAssetStatus: (status: ExteriorAssetStatus) => void,
  ) {
    this.renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true, powerPreference: "high-performance" });
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    this.renderer.outputColorSpace = THREE.SRGBColorSpace;
    this.renderer.toneMapping = THREE.ACESFilmicToneMapping;
    this.renderer.toneMappingExposure = 1.12;
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    this.renderer.localClippingEnabled = true;
    const environment = new RoomEnvironment();
    const environmentGenerator = new THREE.PMREMGenerator(this.renderer);
    this.scene.environment = environmentGenerator.fromScene(environment, 0.04).texture;
    environment.dispose();
    environmentGenerator.dispose();
    this.camera.up.set(0, 0, 1);
    this.camera.position.set(-4.7, -5.35, 2.65);
    this.controls = new OrbitControls(this.camera, canvas);
    this.controls.target.set(0, 0, 0.75);
    this.controls.enableDamping = !this.reducedMotion;
    this.controls.dampingFactor = 0.065;
    this.controls.minDistance = 2.8;
    this.controls.maxDistance = 12;
    this.controls.maxPolarAngle = Math.PI * 0.48;
    this.controls.update();
    this.buildStage();
    this.buildVehicle();
    void this.loadSourcedExterior();
    this.scene.add(this.vehicle);
    this.tunnelLayer = new WindTunnelLayer(this.scene, { staging: false, reducedMotion: this.reducedMotion });
    this.tunnelLayer.setVisible(false);
    this.sectionVisual.rotation.y = Math.PI / 2;
    this.sectionVisual.position.set(0, 0, 0.9);
    this.scene.add(this.sectionVisual);
    this.canvas.addEventListener("pointerdown", this.handlePointerDown);
    this.canvas.addEventListener("pointermove", this.handlePointerMove);
    this.canvas.addEventListener("pointerup", this.handlePick);
    this.canvas.addEventListener("pointercancel", this.handlePointerCancel);
    this.motionPreference.addEventListener("change", this.handleMotionPreference);
    this.resizeObserver = new ResizeObserver(this.resize);
    this.resizeObserver.observe(canvas);
    this.setMode("Form");
    this.applyMotionPreference();
    this.animate();
  }

  private readonly resize = (): void => {
    const width = Math.max(1, this.canvas.clientWidth);
    const height = Math.max(1, this.canvas.clientHeight);
    this.renderer.setSize(width, height, false);
    this.camera.aspect = width / height;
    const narrowViewport = this.camera.aspect < 0.95;
    if (narrowViewport !== this.narrowViewport) {
      this.narrowViewport = narrowViewport;
      this.frameCameraFor(this.mode);
    }
    this.camera.updateProjectionMatrix();
    // Collapsing the chrome or entering focus can nearly double the canvas, and the LOD was chosen
    // for the size it had at load. A canvas that has grown past that re-earns the better tier.
    if (this.displayWidthPx() > this.exteriorDisplayWidthPx) this.scheduleExteriorUpgrade();
  };

  /**
   * Re-choose the exterior LOD once the canvas has held its new size. The settle delay means dragging
   * a splitter never starts a load, an upgrade already in flight is never stacked on itself, and only
   * upgrades happen: a canvas that shrinks again keeps the better surface it has already paid for.
   */
  private scheduleExteriorUpgrade(): void {
    window.clearTimeout(this.exteriorUpgradeTimer);
    this.exteriorUpgradeTimer = window.setTimeout(this.upgradeExterior, exteriorUpgradeSettleMs);
  }

  private readonly upgradeExterior = async (): Promise<void> => {
    const active = this.activeExterior;
    if (this.disposed || this.exteriorLoading || !active) return;
    const target = sceneAssetCandidates(this.sourceGate.exterior_lods, this.displayWidthPx(), exteriorTierThresholds)[0];
    const targetTier = target ? assetTier(target) : null;
    const activeTier = assetTier(active);
    if (!target || !targetTier || !activeTier || tierRank[targetTier] >= tierRank[activeTier]) return;
    this.exteriorLoading = true;
    try {
      this.activeExterior = await this.installExteriorAsset(target);
      this.setMode(this.mode);
      this.canvas.dataset.exteriorUpgrade = `${activeTier}-to-${targetTier}`;
    } catch {
      // A failed upgrade keeps the exterior that is already verified and on stage.
      this.canvas.dataset.exteriorUpgrade = `held-at-${activeTier}`;
    } finally {
      this.exteriorLoading = false;
    }
  };

  /**
   * The console views the car from its front-left with the nose at -x. The tunnel flips the car,
   * so the same three-quarter read now lives on the +x side, looking back down the working section.
   * Build watches from the opposite flank to the assembly cell, so the arm works behind the vehicle
   * instead of standing between the vehicle and the viewer.
   */
  private frameCameraFor(mode: ViewMode): void {
    const narrow = this.narrowViewport;
    if (mode === "Flow") this.camera.position.set(narrow ? 8.1 : 6.4, narrow ? -8.4 : -6.5, narrow ? 3.6 : 2.45);
    else if (mode === "Build") this.camera.position.set(narrow ? -6.6 : -4.9, narrow ? 7.6 : 5.6, narrow ? 4.2 : 3.1);
    else if (narrow) this.camera.position.set(-6.8, -7.8, 3.8);
    else this.camera.position.set(-4.7, -5.35, 2.65);
    this.controls.target.set(0, 0, mode === "Flow" ? 0.85 : mode === "Build" ? 0.85 : 0.75);
    this.controls.update();
  }

  private buildStage(): void {
    this.scene.background = this.stageBackground;
    this.scene.fog = this.stageFog;
    this.scene.add(new THREE.HemisphereLight(0xf5fbff, 0x060708, 2.55));
    const key = new THREE.DirectionalLight(0xffffff, 5.4);
    key.position.set(-5, -4, 8);
    key.castShadow = true;
    key.shadow.mapSize.set(2048, 2048);
    key.shadow.camera.left = -7;
    key.shadow.camera.right = 7;
    key.shadow.camera.top = 5;
    key.shadow.camera.bottom = -5;
    this.scene.add(key);
    const rim = new THREE.DirectionalLight(0x84d8e5, 3.2);
    rim.position.set(5, 4, 3.5);
    this.scene.add(rim);
    const warmFill = new THREE.DirectionalLight(0xff9b72, 1.35);
    warmFill.position.set(1, -5, 2.4);
    this.scene.add(warmFill);
    this.ground.name = "measured-tire-contact-plane";
    this.ground.receiveShadow = true;
    this.scene.add(this.ground);
    this.motionRoad.name = "motion-road-surface";
    this.motionRoad.receiveShadow = true;
    this.motionRoad.visible = false;
    this.contactShadow.name = "motion-contact-shadow";
    this.contactShadow.visible = false;
    // A cosmetic decal must be structurally incapable of drawing over the car, not merely half a
    // millimetre below it. Three sorts the transparent pass by `renderOrder` first, so a negative one
    // puts the decal ahead of every vehicle surface: opaque bodywork and rubber depth-reject it, and
    // the ghosted shell composites over it instead of being darkened by it. `depthTest` is what makes
    // that rejection happen, so it stays on and the decal never writes depth of its own.
    this.contactShadow.renderOrder = -1;
    this.scene.add(this.motionRoad, this.contactShadow);
    this.buildStudioFloor();
    this.applyContactPlane();
  }

  /**
   * Wind-tunnel floor: a 0.5 m measurement grid with a metre accent over the dark plane, so the
   * turntable angle and the wake length are readable against something.
   */
  private buildStudioFloor(): void {
    const fine = new THREE.GridHelper(64, 128, 0x2a3a40, 0x1b262b);
    const coarse = new THREE.GridHelper(64, 32, 0x51767f, 0x3c565e);
    for (const grid of [fine, coarse]) {
      grid.rotation.x = Math.PI / 2;
      grid.material.transparent = true;
      grid.material.depthWrite = false;
      grid.material.toneMapped = false;
    }
    fine.material.opacity = 0.3;
    coarse.material.opacity = 0.5;
    // The accent is coplanar with the fine grid and wins on draw order instead of on height: lifting
    // it used to put a metre line above the contact plane, straight through the contact patch.
    coarse.renderOrder = 1;
    this.studioFloor.name = "wind-tunnel-measurement-floor";
    this.studioFloor.visible = false;
    this.studioFloor.add(fine, coarse);
    this.scene.add(this.studioFloor);
  }

  /** Near-black studio in wind-tunnel mode; the console's cooler stage everywhere else. */
  private applyStudioStaging(active: boolean): void {
    this.studioFloor.visible = active;
    this.ground.material.color.setHex(active ? 0x080b0c : 0x111719);
    this.ground.material.roughness = active ? 0.62 : 0.92;
    this.scene.background = active ? this.studioBackground : this.stageBackground;
    this.stageFog.color.setHex(active ? 0x060809 : 0x0b0f11);
    this.stageFog.density = active ? 0.014 : 0.026;
    this.renderer.toneMappingExposure = active ? 0.98 : 1.12;
  }

  /**
   * Everything the car stands on is placed from the one measured contact plane: the studio ground,
   * the wind-tunnel grid, the scrolling motion road and the contact shadow. Every one of them hangs
   * below the plane by its own declared clearance, so a tire meets a surface instead of z-fighting
   * with it and no surface is ever drawn through the rubber. The pitch and roll pivot comes off the
   * same number, which is what stops an attitude from swinging the car through it.
   */
  private applyContactPlane(): void {
    this.ground.position.z = this.contactPlaneZ - surfaceDropM.ground;
    this.motionRoad.position.z = this.contactPlaneZ - surfaceDropM.motionRoad;
    this.contactShadow.position.z = this.contactPlaneZ - surfaceDropM.contactShadow;
    this.studioFloor.position.z = this.contactPlaneZ - surfaceDropM.studioGrid;
    this.attitudePivot.set((this.axleGeometry.frontX + this.axleGeometry.rearX) / 2, this.axleGeometry.centreY, this.contactPlaneZ);
    this.canvas.dataset.contactPlaneZ = this.contactPlaneZ.toFixed(4);
  }


  private sourcedBodyMaterial = new THREE.MeshPhysicalMaterial({
    color: 0x65747b,
    metalness: 0.62,
    roughness: 0.2,
    clearcoat: 1,
    clearcoatRoughness: 0.12,
    envMapIntensity: 1.32,
    side: THREE.DoubleSide,
  });
  /** Longitudinal station of the paint line, vehicle metres. Shared with the patched shader. */
  private readonly paintFront = { value: -99 };
  private readonly paintColor = { value: new THREE.Color(palette.pearl) };
  private paintStep = fallbackLastAssemblyStep;
  /**
   * A Build-only twin of the body material carrying the paint sweep. Keeping it separate means the
   * wind tunnel's shell is compiled from the untouched program it has always used.
   */
  private readonly sourcedPaintMaterial = this.createPaintMaterial();

  private createPaintMaterial(): THREE.MeshPhysicalMaterial {
    const material = this.sourcedBodyMaterial.clone();
    material.onBeforeCompile = (shader) => {
      shader.uniforms.paintFront = this.paintFront;
      shader.uniforms.paintColor = this.paintColor;
      shader.vertexShader = shader.vertexShader
        .replace("void main() {", "varying float vPaintStation;\nvoid main() {")
        .replace("#include <begin_vertex>", "#include <begin_vertex>\nvPaintStation = (modelMatrix * vec4(transformed, 1.0)).x;");
      shader.fragmentShader = shader.fragmentShader
        .replace("void main() {", "uniform float paintFront;\nuniform vec3 paintColor;\nvarying float vPaintStation;\nvoid main() {")
        .replace(
          "#include <color_fragment>",
          "#include <color_fragment>\ndiffuseColor.rgb = mix(diffuseColor.rgb, paintColor, smoothstep(paintFront + 0.35, paintFront - 0.35, vPaintStation));",
        );
    };
    return material;
  }

  private readonly sourcedTireMaterial = new THREE.MeshPhysicalMaterial({
    color: 0x111416,
    metalness: 0.01,
    roughness: 0.76,
    clearcoat: 0.12,
    clearcoatRoughness: 0.52,
    envMapIntensity: 1.1,
    side: THREE.DoubleSide,
  });

  private readonly sourcedWheelMaterial = new THREE.MeshPhysicalMaterial({
    color: 0xbfc5c7,
    metalness: 0.88,
    roughness: 0.18,
    clearcoat: 0.82,
    clearcoatRoughness: 0.12,
    envMapIntensity: 2.2,
    side: THREE.DoubleSide,
  });


  private buildVehicle(): void {
    this.sourcedExteriorGroup.userData = {
      source_record_id: this.exteriorSource?.id,
      source_provider: this.exteriorSource?.provider,
      source_license: this.exteriorSource?.rights_scope,
      source_attribution: this.sourceGate.attribution,
      source_artifact_sha256: this.exteriorSource?.digest,
      represented_entity_ids: ["body-shell", "closures", "glazing", "lamps", "tires", "wheels"],
      fidelity: this.exteriorSource?.fidelity ?? "unqualified",
      authority: this.exteriorSource?.authority ?? "unqualified",
    };
    this.mechanicalGroup.userData = {
      source_manifest: this.sourceGate.mechanical_asset_manifest,
      authority: this.sourceGate.mechanical_authority,
      represented_features: this.sourceGate.mechanical_features,
      generator: "FreeCAD 1.1.1 / Open CASCADE B-Rep",
    };
    this.vehicle.add(this.sourcedExteriorGroup, this.mechanicalGroup);
  }

  private async loadSourcedExterior(): Promise<void> {
    if (!this.sourceGate.presentation_qualified) {
      this.onAssetStatus({ ok: false, error: `Live source gate is ${this.sourceGate.status}: ${this.sourceGate.reason}` });
      return;
    }
    if (!this.exteriorSource || !this.exteriorSource.render_allowed || this.exteriorSource.digest.toLowerCase() !== this.sourceGate.source_mesh_sha256.toLowerCase()) {
      this.onAssetStatus({ ok: false, error: "No render-approved source record matches the live exterior source digest." });
      return;
    }
    if (!this.exteriorSource.id.trim() || !this.exteriorSource.rights_scope.trim() || !this.sourceGate.attribution.trim()) {
      this.onAssetStatus({ ok: false, error: "The matched source record is missing identity, license/rights, or attribution metadata." });
      return;
    }
    this.exteriorLoading = true;
    const candidates = sceneAssetCandidates(this.sourceGate.exterior_lods, this.displayWidthPx(), exteriorTierThresholds);
    if (candidates.length === 0) {
      this.exteriorLoading = false;
      this.onAssetStatus({ ok: false, error: "The live source gate does not provide a suitable LOD descriptor for this viewport." });
      return;
    }
    let lastError = "Source-derived vehicle asset failed to load";
    for (const asset of candidates) {
      // A controller torn down mid-fetch must not spend the rest of the ladder discovering that.
      if (this.disposed) break;
      try {
        this.activeExterior = await this.installExteriorAsset(asset);
        try {
          await this.loadMechanicalAssembly(this.displayWidthPx());
        } catch (error) {
          this.exteriorLoading = false;
          this.onAssetStatus({ ok: false, error: error instanceof Error ? error.message : "Mechanical assembly failed to load." });
          return;
        }
        if (!this.activeMechanical) throw new Error("Mechanical assembly verification completed without an active LOD.");
        this.exteriorLoading = false;
        this.setMode(this.mode);
        this.onAssetStatus({ ok: true, asset: this.activeExterior, mechanical: this.activeMechanical });
        return;
      } catch (error) {
        lastError = error instanceof Error ? error.message : lastError;
      }
    }
    this.exteriorLoading = false;
    if (!this.disposed) this.onAssetStatus({ ok: false, error: lastError });
  }

  /** The width the LOD ladder is judged against: CSS pixels of canvas at the device's pixel ratio. */
  private displayWidthPx(): number {
    return this.canvas.clientWidth * Math.min(devicePixelRatio, 2);
  }

  /**
   * Fetch, verify and mount one exterior LOD. Everything derived from the exterior already on stage
   * is retired first, which makes this both the first load and an in-place upgrade: the tunnel frame,
   * the mechanical assembly and every piece of view state are untouched either way. Nothing is retired
   * until the replacement has been verified and parsed, so a failed upgrade cannot empty the stage.
   */
  private async installExteriorAsset(asset: ExteriorAsset): Promise<VerifiedExteriorAsset> {
    const source = this.exteriorSource;
    if (!source) throw new Error("No render-approved exterior source record is available.");
    const expectedDigest = asset.sha256.toLowerCase();
    // Accept only a lowercase, full-length SHA-256 hexadecimal digest.
    if (!/^[0-9a-f]{64}$/.test(expectedDigest)) throw new Error(`LOD ${asset.id} has an invalid SHA-256 descriptor.`);
    const declaredUrl = new URL(asset.path, window.location.href);
    if (declaredUrl.origin !== window.location.origin || !declaredUrl.pathname.toLowerCase().endsWith(".glb")) throw new Error(`LOD ${asset.id} has an unapproved asset path.`);
    // The filenames are stable while the bytes behind them are regenerated, so a browser holding the
    // previous revision would fail verification and blank the stage with no cure but a hard reload.
    // Carrying the expected digest in the query makes every revision its own cacheable URL instead.
    const requestedUrl = new URL(declaredUrl.href);
    requestedUrl.searchParams.set("sha", expectedDigest);
    const response = await fetch(requestedUrl, { credentials: "same-origin", headers: { Accept: "model/gltf-binary" } });
    if (!response.ok) throw new Error(`LOD ${asset.id} fetch failed with HTTP ${response.status}.`);
    if (response.url && new URL(response.url).href !== requestedUrl.href) throw new Error(`LOD ${asset.id} resolved to a path not declared by the live source gate.`);
    const bytes = await response.arrayBuffer();
    const verifiedDigest = await sha256Hex(bytes);
    if (verifiedDigest !== expectedDigest) {
      throw new Error(`Exterior LOD ${asset.id} at ${asset.path} does not match the digest the live source gate declares. The gate expects ${expectedDigest}; the bytes served hash to ${verifiedDigest}. The asset and the source gate are from different builds.`);
    }
    const gltf = await new GLTFLoader().parseAsync(bytes, new URL(".", declaredUrl).href);
    if (this.disposed) throw new Error("The controller was disposed while the exterior was loading.");
    // Prove the replacement can carry the running gear before anything is torn down for it.
    let wheelSurfaces = 0;
    gltf.scene.traverse((object) => {
      if (object instanceof THREE.Mesh && object.name.includes("community-reference-wheel-")) wheelSurfaces += 1;
    });
    if (wheelSurfaces !== cornerNames.length * 2) throw new Error(`LOD ${asset.id} exposes ${wheelSurfaces}/${cornerNames.length * 2} separated wheel surfaces.`);
    this.retireExteriorScene();
    const sourceMetadata = {
      source_record_id: source.id,
      source_provider: source.provider,
      source_license: source.rights_scope,
      source_attribution: this.sourceGate.attribution,
      source_artifact_sha256: source.digest,
      active_lod_id: asset.id,
      active_asset_path: asset.path,
      active_asset_sha256: verifiedDigest,
    };
    const importedMaterials = new Set<THREE.Material>();
    gltf.scene.traverse((object) => {
      if (!(object instanceof THREE.Mesh)) return;
      const materials = Array.isArray(object.material) ? object.material : [object.material];
      for (const material of materials) importedMaterials.add(material);
      const sourceWheel = object.name.includes("community-reference-wheel-");
      if (sourceWheel) this.sourcedWheelMeshes.push(object);
      else this.sourcedBodyMeshes.push(object);
      const tire = sourceWheel && object.name.includes("-tire");
      object.material = tire ? this.sourcedTireMaterial : sourceWheel ? this.sourcedWheelMaterial : this.sourcedBodyMaterial;
      object.castShadow = true;
      object.receiveShadow = true;
      Object.assign(object.userData, sourceMetadata);
      this.register(object, "body-shell");
    });
    for (const material of importedMaterials) material.dispose();
    this.captureBodyPlanEnvelope(gltf.scene);
    gltf.scene.name = `attributed-community-exterior:${asset.id}`;
    this.bindSourcedWheelKinematics(gltf.scene);
    this.pairWheelSets();
    await this.bindExteriorClosures(gltf.scene, declaredUrl, asset.id, verifiedDigest);
    Object.assign(this.sourcedExteriorGroup.userData, sourceMetadata);
    // The GLB points its nose at -x; the panel frame and the tunnel axis both expect +x. The
    // fixed pi lives on the inner frame, so the outer pivot's yaw belongs entirely to the layer.
    // Only the wind tunnel wants that flip: every other mode keeps the exterior square with the
    // mechanical assembly, so the GLB is mounted into the frame on entry and taken back out on exit.
    this.tunnelFrame.name = "wind-tunnel-nose-alignment";
    this.tunnelFrame.rotation.z = Math.PI;
    this.tunnelPivot.name = "wind-tunnel-turntable";
    this.sourcedExteriorScene = gltf.scene;
    this.tunnelFrame.add(gltf.scene);
    this.tunnelPivot.add(this.tunnelFrame);
    this.sourcedExteriorGroup.add(this.tunnelPivot);
    // Re-entering the tunnel has to re-bind the layer to the meshes that are now inside the pivot.
    this.tunnelMounted = true;
    this.aeroBasisInstalled = false;
    this.tunnelLayer?.setVehicle(this.tunnelPivot);
    this.mountInTunnel(this.mode === "Flow");
    // Both assets are parented now, so the tires can be measured where they are really drawn.
    this.seatContactRigs();
    this.exteriorDisplayWidthPx = this.displayWidthPx();
    this.canvas.dataset.exteriorLod = asset.id;
    return { id: asset.id, path: asset.path, sha256: verifiedDigest };
  }

  /**
   * Forget the mounted exterior and everything derived from it: its meshes and their registrations,
   * the corner rigs that belong to it and its closure hinges. The tunnel frame, the CAD running gear's
   * own rigs, the mechanical assembly and the whole of the view state survive, which is what makes an
   * exterior upgrade a swap rather than a scene rebuild.
   */
  private retireExteriorScene(): void {
    const scene = this.sourcedExteriorScene;
    if (!scene) return;
    const selectedId = this.selectedId;
    this.selectEntity(null);
    const retired = new Set<THREE.Object3D>();
    scene.traverse((object) => retired.add(object));
    scene.parent?.remove(scene);
    for (const object of retired) if (object instanceof THREE.Mesh) object.geometry.dispose();
    for (const [entityId, objects] of [...this.entityObjects]) {
      const kept = objects.filter((object) => !retired.has(object));
      if (kept.length === objects.length) continue;
      if (kept.length === 0) this.entityObjects.delete(entityId);
      else this.entityObjects.set(entityId, kept);
    }
    for (let index = this.selectable.length - 1; index >= 0; index -= 1) {
      if (retired.has(this.selectable[index])) this.selectable.splice(index, 1);
    }
    for (let index = this.cornerRigs.length - 1; index >= 0; index -= 1) {
      if (retired.has(this.cornerRigs[index].travel)) this.cornerRigs.splice(index, 1);
    }
    this.wheelPairs.length = 0;
    this.sourcedBodyMeshes.length = 0;
    this.sourcedWheelMeshes.length = 0;
    this.closureHinges.length = 0;
    this.sourcedExteriorScene = null;
    this.bodyPlanReady = false;
    this.motionRigged = false;
    this.selectedId = selectedId;
  }

  /**
   * Pair each corner's contact rig with its CAD running-gear twin. Called from both sides because
   * either can arrive second: the mechanical assembly after the first exterior, or a replacement
   * exterior after the mechanical assembly is already on stage.
   */
  private pairWheelSets(): void {
    this.wheelPairs.length = 0;
    for (const rig of this.cornerRigs) {
      const contact = this.cornerRigs.find((candidate) => candidate.index === rig.index && candidate.defining);
      if (!contact || contact === rig) continue;
      this.wheelPairs.push({ contact, mechanical: rig });
    }
    // The static separation the two source assets were authored with: the attributed model's own
    // wheelbase against the CAD's declared 2.890 m. The rigs neither add to it nor take from it.
    this.canvas.dataset.wheelStaticOffsetMm = (this.wheelPairs.reduce((worst, pair) => Math.max(worst, pair.contact.centre.distanceTo(pair.mechanical.centre)), 0) * 1000).toFixed(2);
  }

  private async loadMechanicalAssembly(displayWidthPx: number): Promise<void> {
    const manifest = await this.fetchMechanicalManifest();
    const candidates = sceneAssetCandidates(this.sourceGate.mechanical_lods, displayWidthPx, mechanicalTierThresholds, mechanicalCeiling);
    if (candidates.length === 0) throw new Error("The live source gate does not provide a mechanical assembly LOD.");
    let lastError = "Mechanical assembly failed to load";
    for (const asset of candidates) {
      try {
        const manifestAsset = manifest.artifacts.lods.find((candidate) => candidate.id === asset.id);
        if (!manifestAsset || manifestAsset.path !== asset.path || manifestAsset.sha256.toLowerCase() !== asset.sha256.toLowerCase()) {
          throw new Error(`Mechanical LOD ${asset.id} does not match its checked-in manifest.`);
        }
        const expectedDigest = asset.sha256.toLowerCase();
        // Accept only a lowercase, full-length SHA-256 hexadecimal digest.
        if (!/^[0-9a-f]{64}$/.test(expectedDigest)) throw new Error(`Mechanical LOD ${asset.id} has an invalid SHA-256 descriptor.`);
        const declaredUrl = new URL(asset.path, window.location.href);
        if (declaredUrl.origin !== window.location.origin || !declaredUrl.pathname.toLowerCase().endsWith(".glb")) throw new Error(`Mechanical LOD ${asset.id} has an unapproved asset path.`);
        // Stable filename, regenerated bytes: the expected digest in the query keeps a cached copy of
        // the previous revision from failing verification and blanking the assembly.
        const requestedUrl = new URL(declaredUrl.href);
        requestedUrl.searchParams.set("sha", expectedDigest);
        const response = await fetch(requestedUrl, { credentials: "same-origin", headers: { Accept: "model/gltf-binary" } });
        if (!response.ok) throw new Error(`Mechanical LOD ${asset.id} fetch failed with HTTP ${response.status}.`);
        if (response.url && new URL(response.url).href !== requestedUrl.href) throw new Error(`Mechanical LOD ${asset.id} resolved outside its source-gated path.`);
        const bytes = await response.arrayBuffer();
        const verifiedDigest = await sha256Hex(bytes);
        if (verifiedDigest !== expectedDigest) {
          throw new Error(`Mechanical LOD ${asset.id} at ${asset.path} does not match the digest the live source gate declares. The gate expects ${expectedDigest}; the bytes served hash to ${verifiedDigest}. The assembly and the source gate are from different builds.`);
        }
        if (this.disposed) return;
        const gltf = await new GLTFLoader().parseAsync(bytes, new URL(".", declaredUrl).href);
        if (this.disposed) return;
        const systems = new Map(manifest.nodes.map((node) => [node.entity_id, node.system]));
        const records = this.prepareMechanicalScene(gltf.scene, systems);
        if (records.length < Math.floor(manifest.features * 0.9)) throw new Error(`Mechanical LOD ${asset.id} exposes only ${records.length}/${manifest.features} named features.`);
        this.validateMechanicalBodyContainment(gltf.scene, records);
        this.bindMechanicalKinematics(gltf.scene, records, manifest);
        gltf.scene.scale.setScalar(0.001);
        gltf.scene.name = `verified-freecad-mechanical-assembly:${asset.id}`;
        Object.assign(gltf.scene.userData, {
          source_manifest: this.sourceGate.mechanical_asset_manifest,
          source_authority: manifest.authority,
          active_lod_id: asset.id,
          active_asset_path: asset.path,
          active_asset_sha256: verifiedDigest,
          named_meshes: records.length,
        });
        this.activeMechanical = { id: asset.id, path: asset.path, sha256: verifiedDigest };
        this.mechanicalGroup.add(gltf.scene);
        this.seatContactRigs();
        this.setMode(this.mode);
        return;
      } catch (error) {
        lastError = error instanceof Error ? error.message : lastError;
      }
    }
    throw new Error(`Mechanical assembly unavailable: ${lastError}`);
  }


  private async fetchMechanicalManifest(): Promise<MechanicalManifest> {
    const requestedUrl = new URL(this.sourceGate.mechanical_asset_manifest, window.location.href);
    if (requestedUrl.origin !== window.location.origin || !requestedUrl.pathname.toLowerCase().endsWith(".json")) throw new Error("The mechanical manifest has an unapproved asset path.");
    // Regenerated on every build, and the descriptor it is checked against is the live gate, so a
    // cached copy would report a mismatch that does not exist. Always fetched fresh.
    const response = await fetch(requestedUrl, { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" } });
    if (!response.ok) throw new Error(`Mechanical manifest fetch failed with HTTP ${response.status}.`);
    if (response.url && new URL(response.url).href !== requestedUrl.href) throw new Error("The mechanical manifest resolved outside its source-gated path.");
    const manifest = await response.json() as MechanicalManifest;
    if (manifest.schema !== "sema.circuitframe-mechanical-assembly/v2") throw new Error("The mechanical manifest schema is unsupported.");
    if (manifest.authority !== this.sourceGate.mechanical_authority || manifest.features !== this.sourceGate.mechanical_features) throw new Error("The mechanical manifest does not match the live Sema source gate.");
    return manifest;
  }


  private prepareMechanicalScene(scene: THREE.Group, systems: ReadonlyMap<string, string>): MechanicalMeshRecord[] {
    const records: MechanicalMeshRecord[] = [];
    scene.traverse((object) => {
      if (!(object instanceof THREE.Mesh)) return;
      const metadataName = object.name.endsWith("_node") ? object.name.slice(0, -5) : object.name;
      const [prefix, entityId, role, materialClass, dynamicRole] = metadataName.split("__");
      if (prefix !== "CF" || !entityId || !role || !materialClass || !dynamicRole) return;
      const system = systems.get(entityId);
      if (!system) return;
      object.castShadow = true;
      object.receiveShadow = true;
      Object.assign(object.userData, {
        entityId,
        role,
        materialClass,
        dynamicRole,
        system,
        authority: this.sourceGate.mechanical_authority,
      });
      const sourceMaterials = Array.isArray(object.material) ? object.material : [object.material];
      // Route conductors and stator coils are driven per mesh; everything else is driven per entity,
      // which is the granularity a build sequence fades at. Sharing across entities would smear it.
      const perMesh = dynamicRole === "stator-coil" || electricalRouteIds.has(entityId);
      const materials = sourceMaterials.map((material) => perMesh ? material.clone() : this.entityMaterial(entityId, material));
      object.material = Array.isArray(object.material) ? materials : materials[0];
      const owned = this.entityMaterials.get(entityId) ?? new Set<THREE.MeshStandardMaterial | THREE.MeshPhysicalMaterial>();
      for (const material of materials) {
        this.configureMechanicalMaterial(material, materialClass, dynamicRole);
        if (electricalRouteIds.has(entityId) && material instanceof THREE.MeshStandardMaterial) this.electricalRouteMaterials.add(material);
        if (material instanceof THREE.MeshStandardMaterial || material instanceof THREE.MeshPhysicalMaterial) owned.add(material);
      }
      this.entityMaterials.set(entityId, owned);
      this.register(object, entityId);
      this.entitySystems.set(entityId, system);
      records.push({ mesh: object, entityId, role, materialClass, dynamicRole });
    });
    return records;
  }

  /** One clone per entity and imported material, created on first use and reused after that. */
  private entityMaterial(entityId: string, source: THREE.Material): THREE.Material {
    const key = `${entityId}::${source.uuid}`;
    const existing = this.entityMaterialCache.get(key);
    if (existing) return existing;
    const clone = source.clone();
    this.entityMaterialCache.set(key, clone);
    return clone;
  }
  private validateMechanicalBodyContainment(scene: THREE.Group, records: readonly MechanicalMeshRecord[]): void {
    if (!this.bodyPlanReady) throw new Error("Mechanical assembly loaded before the attributed body envelope.");
    scene.updateMatrixWorld(true);
    const vertex = new THREE.Vector3();
    for (const { mesh, entityId, role } of records) {
      if (this.entitySystems.get(entityId) !== "structure") continue;
      const positions = mesh.geometry.getAttribute("position");
      if (!(positions instanceof THREE.BufferAttribute)) continue;
      for (let index = 0; index < positions.count; index += 1) {
        vertex.fromBufferAttribute(positions, index).applyMatrix4(mesh.matrixWorld).multiplyScalar(0.001);
        const sourceHalfWidth = this.bodyPlanHalfWidthAt(vertex.x) - 0.045;
        const outsideLength = vertex.x < this.bodyPlanMinX - 0.015 || vertex.x > this.bodyPlanMaxX + 0.015;
        if (outsideLength || Math.abs(vertex.y) > sourceHalfWidth + 0.015) {
          throw new Error(`${entityId}/${role} falls outside the attributed body plan at (${vertex.x.toFixed(3)}, ${vertex.y.toFixed(3)}) m.`);
        }
      }
    }
  }




  private configureMechanicalMaterial(material: THREE.Material, materialClass: string, dynamicRole: string): void {
    if (!(material instanceof THREE.MeshStandardMaterial)) return;
    material.envMapIntensity = 1.35;
    if (materialClass === "rubber") {
      material.metalness = 0;
      material.roughness = 0.78;
    } else if (materialClass === "glass") {
      material.transparent = true;
      material.opacity = 0.3;
      material.depthWrite = false;
      material.metalness = 0.08;
      material.roughness = 0.08;
    } else if (materialClass === "interior") {
      material.metalness = 0.04;
      material.roughness = 0.62;
    } else {
      material.metalness = materialClass === "copper" ? 0.72 : 0.68;
      material.roughness = materialClass === "copper" ? 0.24 : 0.34;
    }
    if (dynamicRole === "stator-coil") this.coilMaterials.add(material);
    Object.assign(material.userData, { baseOpacity: material.opacity, baseTransparent: material.transparent, baseDepthWrite: material.depthWrite });
    this.mechanicalMaterials.add(material);
  }


  private forEachSourceBodyVertex(scene: THREE.Group, visit: (vertex: THREE.Vector3) => void): void {
    scene.updateMatrixWorld(true);
    const sourceInverse = scene.matrixWorld.clone().invert();
    const vertex = new THREE.Vector3();
    scene.traverse((object) => {
      if (!(object instanceof THREE.Mesh) || object.name.includes("community-reference-wheel-")) return;
      const positions = object.geometry.getAttribute("position");
      if (!(positions instanceof THREE.BufferAttribute)) return;
      const localToSource = new THREE.Matrix4().multiplyMatrices(sourceInverse, object.matrixWorld);
      for (let index = 0; index < positions.count; index += 1) {
        vertex.fromBufferAttribute(positions, index).applyMatrix4(localToSource);
        visit(vertex);
      }
    });
  }

  /**
   * Longitudinal half-width profile of the attributed exterior, used only to prove that no
   * reconstructed structural part pokes outside the licensed body plan.
   */
  private captureBodyPlanEnvelope(scene: THREE.Group): void {
    const bounds = new THREE.Box3();
    this.forEachSourceBodyVertex(scene, (vertex) => bounds.expandByPoint(vertex));
    if (bounds.isEmpty()) throw new Error("Attributed exterior has no body vertices for the containment envelope.");
    this.bodyPlanMinX = bounds.min.x;
    this.bodyPlanMaxX = bounds.max.x;
    this.bodyPlanHalfWidths.fill(0);
    const occupied = new Uint8Array(bodyPlanStationCount);
    const longitudinalSpan = this.bodyPlanMaxX - this.bodyPlanMinX;
    this.forEachSourceBodyVertex(scene, (vertex) => {
      const station = THREE.MathUtils.clamp(Math.round((vertex.x - this.bodyPlanMinX) / longitudinalSpan * (bodyPlanStationCount - 1)), 0, bodyPlanStationCount - 1);
      occupied[station] = 1;
      this.bodyPlanHalfWidths[station] = Math.max(this.bodyPlanHalfWidths[station], Math.abs(vertex.y));
    });
    for (let station = 0; station < bodyPlanStationCount; station += 1) {
      if (occupied[station]) continue;
      let left = station - 1;
      let right = station + 1;
      while (left >= 0 && !occupied[left]) left -= 1;
      while (right < bodyPlanStationCount && !occupied[right]) right += 1;
      const source = left >= 0 ? left : right;
      if (source < 0 || source >= bodyPlanStationCount) throw new Error("Source-derived body plan has no populated stations.");
      this.bodyPlanHalfWidths[station] = this.bodyPlanHalfWidths[source];
    }
    for (let station = 0; station < bodyPlanStationCount; station += 1) this.bodyPlanHalfWidths[station] += 0.045;
    this.bodyPlanReady = true;
    this.canvas.dataset.bodyPlanStations = String(bodyPlanStationCount);
    this.canvas.dataset.bodyPlanSource = "attributed-exterior-vertex-envelope";
  }


  /**
   * travel -> steer -> camber -> roll, nested at the wheel centre. Both the attributed exterior
   * wheel and the CAD running gear get one, and the solved corner drives them identically, so the
   * ghost tire and the hardware inside it never disagree.
   */
  private createCornerRig(scene: THREE.Group, corner: string, index: number, centre: THREE.Vector3, unitScale: number): CornerRig {
    const travel = new THREE.Group();
    const steer = new THREE.Group();
    const camber = new THREE.Group();
    const roll = new THREE.Group();
    travel.name = `${corner}-travel-pivot`;
    steer.name = `${corner}-steering-pivot`;
    camber.name = `${corner}-camber-pivot`;
    roll.name = `${corner}-wheel-roll-pivot`;
    steer.position.copy(centre);
    travel.add(steer);
    steer.add(camber);
    camber.add(roll);
    scene.add(travel);
    scene.updateMatrixWorld(true);
    const rig: CornerRig = {
      field: suspensionCornerFields[index],
      index,
      front: corner.startsWith("front-"),
      centre: centre.clone().divideScalar(unitScale),
      travel,
      steer,
      camber,
      roll,
      unitScale,
      linkage: null,
      kingpin: new THREE.Vector3(0, 0, 1),
      contactVertices: null,
      contactMeshes: [],
      contactRadius: 0,
      contactSeatM: 0,
      defining: false,
    };
    this.cornerRigs.push(rig);
    return rig;
  }

  /**
   * Wheelbase, track and the attitude pivot, re-measured from the rigs that actually touch the road,
   * so a CAD or asset revision that moves an axle moves the pitch and roll solution with it. The CAD
   * running gear is deliberately excluded: its centres are its own, and averaging the two sets would
   * put the roll couple on a track no tire stands on.
   */
  private refreshAxleGeometry(): void {
    const contact = this.cornerRigs.filter((rig) => rig.defining);
    const measured = contact.length > 0 ? contact : this.cornerRigs;
    const front = measured.filter((rig) => rig.front);
    const rear = measured.filter((rig) => !rig.front);
    if (front.length > 0) this.axleGeometry.frontX = front.reduce((total, rig) => total + rig.centre.x, 0) / front.length;
    if (rear.length > 0) this.axleGeometry.rearX = rear.reduce((total, rig) => total + rig.centre.x, 0) / rear.length;
    this.axleGeometry.halfTrack = measured.reduce((total, rig) => total + Math.abs(rig.centre.y), 0) / measured.length;
    // The attributed model's wheel centres are not quite symmetric about y = 0, so the roll axis is
    // measured too rather than assumed: the pivot belongs on the track centre the tires define.
    this.axleGeometry.centreY = measured.reduce((total, rig) => total + rig.centre.y, 0) / measured.length;
    this.applyContactPlane();
  }

  /**
   * Tire vertices frozen into the corner's roll frame. Tires do not deform, so one measurement at
   * bind time is all the contact guard ever needs: every frame then dots the cached triples against
   * the live world matrix. That keeps the guard exact — the real mesh, no radius model and no
   * angular approximation — while the whole per-frame cost stays a few hundred multiplies.
   */
  private captureContactVertices(rig: CornerRig, meshes: readonly THREE.Mesh[]): Float32Array {
    rig.roll.updateWorldMatrix(true, false);
    const worldToRoll = rig.roll.matrixWorld.clone().invert();
    const localToRoll = new THREE.Matrix4();
    const vertex = new THREE.Vector3();
    const captured: number[] = [];
    for (const mesh of meshes) {
      const positions = mesh.geometry.getAttribute("position");
      if (!(positions instanceof THREE.BufferAttribute)) continue;
      mesh.updateWorldMatrix(true, false);
      localToRoll.multiplyMatrices(worldToRoll, mesh.matrixWorld);
      for (let index = 0; index < positions.count; index += 1) {
        vertex.fromBufferAttribute(positions, index).applyMatrix4(localToRoll);
        captured.push(vertex.x, vertex.y, vertex.z);
      }
    }
    if (captured.length === 0) throw new Error(`${rig.field} exposes no tire vertices for the contact guard.`);
    return new Float32Array(captured);
  }

  /**
   * Lowest point of one corner's cached tire geometry, world z. The roll frame carries travel, steer,
   * camber, spin and the whole body attitude above it, so this is the real height of the real mesh
   * over the road — the same quantity the correction uses and the guard asserts on.
   */
  private lowestContactZ(rig: CornerRig): number {
    const vertices = rig.contactVertices;
    if (!vertices) return Number.POSITIVE_INFINITY;
    rig.roll.updateWorldMatrix(true, false);
    const pose = rig.roll.matrixWorld.elements;
    let lowest = Number.POSITIVE_INFINITY;
    for (let index = 0; index < vertices.length; index += 3) {
      const z = pose[2] * vertices[index] + pose[6] * vertices[index + 1] + pose[10] * vertices[index + 2];
      if (z < lowest) lowest = z;
    }
    return lowest + pose[14];
  }

  private bindSourcedWheelKinematics(scene: THREE.Group): void {
    scene.updateMatrixWorld(true);
    for (const [index, corner] of cornerNames.entries()) {
      const meshes: THREE.Mesh[] = [];
      scene.traverse((object) => {
        if (object instanceof THREE.Mesh && object.name.includes(`community-reference-wheel-${corner}-`)) meshes.push(object);
      });
      if (meshes.length !== 2) throw new Error(`Attributed exterior exposes ${meshes.length}/2 ${corner} wheel surfaces.`);
      const bounds = new THREE.Box3();
      for (const mesh of meshes) bounds.expandByObject(mesh);
      const rig = this.createCornerRig(scene, `${corner}-source`, index, bounds.getCenter(new THREE.Vector3()), 1);
      for (const mesh of meshes) rig.roll.attach(mesh);
      // The tire is what meets the road, so the guard watches the tire alone wherever one is named.
      const tires = meshes.filter((mesh) => mesh.name.includes("-tire"));
      rig.contactMeshes = tires.length > 0 ? tires : meshes;
      rig.contactVertices = this.captureContactVertices(rig, rig.contactMeshes);
      rig.defining = true;
    }
    this.refreshAxleGeometry();
    this.canvas.dataset.contactSolverRadiusM = wheelRadiusM.toFixed(4);
  }

  /**
   * Put every measured tire on one plane, measured where the tires are actually drawn. Neither bind
   * step can do this itself: both run before their scene is parented, and the CAD assembly is still
   * in millimetres until it is mounted, so a height taken there is not a world height. The plane is
   * the deepest resting vertex of the attributed exterior — the set that also owns the wheelbase and
   * the travel solution — and every rig then keeps the static seat that lifts its own tire onto it.
   * Without that seat the CAD tire rests 0.4 mm under the exterior's and only one of the two can be
   * on the road in the modes that draw both.
   */
  private seatContactRigs(): void {
    const measured = this.cornerRigs.filter((rig) => rig.contactVertices !== null);
    if (measured.length === 0) return;
    for (const rig of measured) rig.travel.position.z = 0;
    const rest = new Map<CornerRig, number>();
    let plane = Number.POSITIVE_INFINITY;
    for (const rig of measured) {
      const lowest = this.lowestContactZ(rig);
      rest.set(rig, lowest);
      // Each corner keeps its own rest depth below its hub, so the pose the guard reports is measured
      // against that corner's own geometry rather than against a track-wide average of it.
      rig.contactRadius = rig.centre.z - lowest;
      if (rig.defining) plane = Math.min(plane, lowest);
    }
    if (!Number.isFinite(plane)) throw new Error("Attributed exterior has no measurable tire contact plane.");
    this.contactPlaneZ = plane;
    for (const rig of measured) rig.contactSeatM = plane - (rest.get(rig) ?? plane);
    this.contactRadiusM = measured.reduce((radius, rig) => rig.defining ? Math.max(radius, rig.contactRadius) : radius, 0);
    this.applyContactPlane();
    this.canvas.dataset.contactFacetMm = (this.measureContactFacet() * 1000).toFixed(3);
    this.canvas.dataset.contactRadiusM = this.contactRadiusM.toFixed(4);
    this.canvas.dataset.contactSeatMm = measured.reduce((worst, rig) => Math.max(worst, Math.abs(rig.contactSeatM)), 0).toFixed(4);
    // An engineer who notices the 21% between the tire and the rotor should find the answer on screen,
    // beside the other provenance tags, rather than having to ask why the two disagree.
    this.canvas.dataset.rollingRadiusNote = `visual tyre ${this.contactRadiusM.toFixed(3)} m, solved rolling radius ${wheelRadiusM.toFixed(4)} m — licensed presentation mesh arch limit`;
    this.canvas.dataset.contactGuardVertices = String(measured.reduce((total, rig) => total + (rig.contactVertices?.length ?? 0) / 3, 0));
    this.applyBodyAttitude(1);
  }

  /**
   * A tire mesh is a polygon inscribed in the circle it stands for, so its lowest vertex rises and
   * falls by the facet depth as the wheel turns. Sweeping one wheel through a full revolution at rest
   * measures that band once, and the band is what bounds the residual the contact guard should ever
   * see: a residual inside it is the mesh being made of triangles, and anything outside it is a real
   * error in the pose, the rig chain or the wheel geometry.
   */
  private measureContactFacet(): number {
    const reference = this.cornerRigs.find((rig) => rig.defining);
    if (!reference) return 0;
    const rest = reference.roll.rotation.y;
    let deepest = Number.POSITIVE_INFINITY;
    let shallowest = Number.NEGATIVE_INFINITY;
    for (let step = 0; step < 256; step += 1) {
      reference.roll.rotation.y = rest + step * Math.PI / 128;
      const lowest = this.lowestContactZ(reference);
      deepest = Math.min(deepest, lowest);
      shallowest = Math.max(shallowest, lowest);
    }
    reference.roll.rotation.y = rest;
    reference.roll.updateWorldMatrix(true, false);
    return shallowest - deepest;
  }

  /** The closures manifest, or null for any reason at all: it is never worth failing an exterior over. */
  private async fetchExteriorManifest(assetUrl: URL): Promise<ExteriorManifest | null> {
    try {
      const manifestUrl = new URL("manifest.json", assetUrl);
      if (manifestUrl.origin !== window.location.origin) return null;
      // The manifest is the closure authority and its bytes change with every rebuild, so it is never
      // served from cache: the digest cross-check below is what makes the copy trustworthy.
      const response = await fetch(manifestUrl, { cache: "no-store", credentials: "same-origin", headers: { Accept: "application/json" } });
      return response.ok ? await response.json() as ExteriorManifest : null;
    } catch {
      return null;
    }
  }

  /**
   * Doors, hood and hatch as the exterior manifest declares them, beside the GLB it describes. The
   * manifest is bound to bytes this controller already hashed — the LOD entry it names has to carry
   * the digest the GLB verified against — so hinge geometry cannot arrive from an unrelated build.
   * A manifest without closures is a clean no-op: `closureCount` stays zero, which is what keeps the
   * rail control unrendered, and every panel stays exactly where the exterior put it. Closures are an
   * affordance, never a prerequisite, so a missing or malformed manifest costs the articulation and
   * nothing else — it must not cost the byte-verified exterior this method was handed.
   */
  private async bindExteriorClosures(scene: THREE.Group, assetUrl: URL, assetId: string, assetDigest: string): Promise<void> {
    this.closureHinges.length = 0;
    const manifest = await this.fetchExteriorManifest(assetUrl);
    const declared = manifest?.lods?.find((candidate) => candidate.id === assetId);
    if (!manifest || !declared || declared.sha256.toLowerCase() !== assetDigest) return;
    for (const closure of manifest.closures ?? []) {
      const panel = scene.getObjectByName(closure.mesh);
      const axis = new THREE.Vector3().fromArray(closure.hinge_axis);
      if (!panel || axis.lengthSq() === 0 || !Number.isFinite(closure.open_rad)) continue;
      const pivot = new THREE.Group();
      pivot.name = `${closure.id}-hinge-pivot`;
      // The hinge origin is declared in the exterior scene's own frame, so the pivot is seated there
      // and the panel attached into it: `attach` keeps the world pose, so a shut car is untouched.
      pivot.position.fromArray(closure.hinge_origin_m);
      scene.add(pivot);
      pivot.updateWorldMatrix(true, false);
      pivot.attach(panel);
      this.closureHinges.push({ id: closure.id, pivot, axis: axis.normalize(), openRad: closure.open_rad });
    }
    this.canvas.dataset.exteriorClosures = String(this.closureHinges.length);
    this.applyClosures(1);
  }

  /**
   * Panels swing on their own hinges over their own slice of the sweep, so the set reads as several
   * closures opening rather than one rigid block hinging away, each eased in and out of its slice.
   * The wind tunnel always sees a shut car: the stored target is kept, the applied fraction is not.
   */
  private applyClosures(blend: number): void {
    if (this.closureHinges.length === 0) return;
    const target = this.mode === "Flow" ? 0 : this.closureTarget;
    this.closureApplied = THREE.MathUtils.lerp(this.closureApplied, target, blend);
    // A lone closure owns the whole sweep; a set shares it, each panel starting a little later.
    const stagger = this.closureHinges.length > 1 ? closureStaggerSpan : 0;
    for (const [index, hinge] of this.closureHinges.entries()) {
      const opens = stagger === 0 ? 0 : stagger * index / (this.closureHinges.length - 1);
      const local = THREE.MathUtils.clamp((this.closureApplied - opens) / (1 - stagger), 0, 1);
      hinge.pivot.quaternion.setFromAxisAngle(hinge.axis, hinge.openRad * local * local * (3 - 2 * local));
    }
    this.canvas.dataset.closuresOpen = this.closureApplied.toFixed(3);
  }

  private bindMechanicalKinematics(scene: THREE.Group, records: MechanicalMeshRecord[], manifest: MechanicalManifest): void {
    scene.updateMatrixWorld(true);
    for (const [index, corner] of cornerNames.entries()) {
      const cornerRecords = records.filter((record) => record.dynamicRole === "wheel" && record.role.startsWith(`${corner}-`));
      if (cornerRecords.length === 0) continue;
      const bounds = new THREE.Box3();
      for (const record of cornerRecords) bounds.expandByObject(record.mesh);
      const rig = this.createCornerRig(scene, corner, index, bounds.getCenter(new THREE.Vector3()), 1000);
      for (const record of cornerRecords) rig.roll.attach(record.mesh);
      // The CAD corner carries rims, hub, disc and hat as well; only the carcass reaches the road.
      rig.contactMeshes = cornerRecords.filter((record) => record.role.endsWith("-tire-carcass")).map((record) => record.mesh);
      if (rig.contactMeshes.length > 0) rig.contactVertices = this.captureContactVertices(rig, rig.contactMeshes);
      this.bindSuspensionRig(scene, records, corner, index, rig);
    }
    this.pairWheelSets();
    for (const entityId of ["front-motor", "rear-motor"] as const) {
      const rotorRecords = records.filter((record) => record.entityId === entityId && record.dynamicRole === "motor-rotor");
      if (rotorRecords.length === 0) continue;
      const bounds = new THREE.Box3();
      for (const record of rotorRecords) bounds.expandByObject(record.mesh);
      const pivot = new THREE.Group();
      pivot.name = `${entityId}-rotor-pivot`;
      pivot.position.copy(bounds.getCenter(new THREE.Vector3()));
      scene.add(pivot);
      scene.updateMatrixWorld(true);
      for (const record of rotorRecords) pivot.attach(record.mesh);
      this.rotorPivots.push(pivot);
    }
    for (const record of records.filter((candidate) => candidate.dynamicRole === "gear")) {
      const center = new THREE.Box3().setFromObject(record.mesh).getCenter(new THREE.Vector3());
      const pivot = new THREE.Group();
      pivot.name = `${record.role}-pivot`;
      pivot.position.copy(center);
      scene.add(pivot);
      scene.updateMatrixWorld(true);
      pivot.attach(record.mesh);
      this.gearPivots.push(pivot);
    }
    this.bindDriveshaftKinematics(scene, records);
    this.bindRobotKinematics(scene, records.filter((record) => record.entityId === "assembly-robot"), manifest);
    this.captureAssemblyNodes(scene, records);
  }

  /**
   * The linkage that visibly follows the upright. Knuckle and caliper steer with the wheel, the
   * wishbone legs swing about their own inboard bushes, the damper telescopes toward its body mount
   * and the coil pack stacks down. Every anchor is read from the CAD's joint spheres.
   */
  private bindSuspensionRig(scene: THREE.Group, records: MechanicalMeshRecord[], corner: string, index: number, rig: CornerRig): void {
    const centreOf = (role: string): THREE.Vector3 | null => {
      const bounds = new THREE.Box3();
      for (const record of records) if (record.role === role) bounds.expandByObject(record.mesh);
      return bounds.isEmpty() ? null : bounds.getCenter(new THREE.Vector3());
    };
    // The steering axis is the line through this corner's outboard ball joints. Both of the corner's
    // rigs are re-seated onto it before anything is attached, so the knuckle and the caliper swing
    // with the wheel about the kingpin instead of yawing about the wheel-box centre.
    const lowerBall = centreOf(`${corner}-lower-control-arm-front-joint-b`);
    const upperBall = centreOf(`${corner}-upper-control-arm-front-joint-b`);
    if (lowerBall && upperBall) this.applyKingpinAxis(index, lowerBall.divideScalar(rig.unitScale), upperBall.divideScalar(rig.unitScale));
    for (const record of records) {
      if (record.role === `${corner}-knuckle` || record.role === `${corner}-caliper`) rig.steer.attach(record.mesh);
    }
    const arms: SuspensionRig["arms"] = [];
    for (const leg of ["lower-control-arm-front", "lower-control-arm-rear", "upper-control-arm-front", "upper-control-arm-rear"]) {
      const inboard = centreOf(`${corner}-${leg}-joint-a`);
      const outboard = centreOf(`${corner}-${leg}-joint-b`);
      if (!inboard || !outboard) continue;
      const pivot = new THREE.Group();
      pivot.name = `${corner}-${leg}-pivot`;
      pivot.position.copy(inboard);
      scene.add(pivot);
      scene.updateMatrixWorld(true);
      for (const record of records) if (record.role.startsWith(`${corner}-${leg}`)) pivot.attach(record.mesh);
      arms.push({ pivot, lever: outboard.y - inboard.y });
    }
    const lower = centreOf(`${corner}-damper-joint-a`);
    const upper = centreOf(`${corner}-damper-joint-b`);
    let damper: THREE.Group | null = null;
    let damperLengthM = 0;
    let damperAxialFraction = 1;
    if (lower && upper) {
      const axis = lower.clone().sub(upper);
      const installed = axis.length();
      damperLengthM = installed / 1000;
      damperAxialFraction = Math.abs(axis.z) / installed;
      damper = new THREE.Group();
      damper.name = `${corner}-damper-pivot`;
      damper.position.copy(upper);
      damper.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), axis.clone().normalize());
      scene.add(damper);
      scene.updateMatrixWorld(true);
      for (const record of records) if (record.role.startsWith(`${corner}-damper`)) damper.attach(record.mesh);
    }
    const coils = records
      .filter((record) => record.role === `${corner}-spring-coil`)
      .map((record) => ({ mesh: record.mesh, z: new THREE.Box3().setFromObject(record.mesh).getCenter(new THREE.Vector3()).z }))
      .sort((first, second) => first.z - second.z)
      .map((entry) => entry.mesh);
    rig.linkage = { field: suspensionCornerFields[index], arms, damper, damperLengthM, damperAxialFraction, coils, unitScale: rig.unitScale };
  }

  /**
   * Re-seat a corner's rigs onto the real steering axis published by the CAD hardpoints. The steer
   * pivot moves to the point on that line level with the wheel centre and the camber pivot takes up
   * the difference, so the wheel centre does not move and only the axis it turns about changes: the
   * wheel swings on its kingpin, and caster or kingpin inclination follow the hardpoints for free.
   */
  private applyKingpinAxis(index: number, lowerBallM: THREE.Vector3, upperBallM: THREE.Vector3): void {
    const axis = upperBallM.clone().sub(lowerBallM);
    if (axis.length() < 0.02) return;
    axis.normalize();
    for (const rig of this.cornerRigs) {
      if (rig.index !== index) continue;
      const origin = lowerBallM.clone().addScaledVector(axis, axis.dot(this.poseScratch.copy(rig.centre).sub(lowerBallM)));
      rig.kingpin.copy(axis);
      rig.steer.position.copy(origin).multiplyScalar(rig.unitScale);
      rig.camber.position.copy(rig.centre).sub(origin).multiplyScalar(rig.unitScale);
    }
    this.canvas.dataset.steeringAxis = "cad-outboard-ball-joints";
  }

  /** Half-shafts turn at wheel speed about their own inner-to-outer axis, not about world y. */
  private bindDriveshaftKinematics(scene: THREE.Group, records: MechanicalMeshRecord[]): void {
    const shafts = records
      .filter((record) => record.dynamicRole === "driveshaft")
      .map((record) => ({ record, centre: new THREE.Box3().setFromObject(record.mesh).getCenter(new THREE.Vector3()) }));
    for (const entityId of ["front-motor", "rear-motor"] as const) {
      for (const side of [-1, 1]) {
        const group = shafts.filter((entry) => entry.record.entityId === entityId && Math.sign(entry.centre.y) === side);
        const inner = group.find((entry) => entry.record.role === "cv-joint-inner")?.centre;
        const outer = group.find((entry) => entry.record.role === "cv-joint-outer")?.centre;
        if (!inner || !outer) continue;
        // Taken outboard-positive so both half-shafts share the single wheel angle.
        const axis = outer.clone().sub(inner).normalize().multiplyScalar(side);
        const pivot = new THREE.Group();
        pivot.name = `${entityId}-${side < 0 ? "left" : "right"}-driveshaft-pivot`;
        pivot.position.copy(inner);
        pivot.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), axis);
        scene.add(pivot);
        scene.updateMatrixWorld(true);
        for (const entry of group) pivot.attach(entry.record.mesh);
        this.driveshaftPivots.push({ pivot, rest: pivot.quaternion.clone() });
      }
    }
  }

  /**
   * One pass over every named feature: entity extents for the robot's station travel, per-mesh route
   * stations for the continuity sweep, and the staged pose each part approaches from.
   */
  private captureAssemblyNodes(scene: THREE.Group, records: MechanicalMeshRecord[]): void {
    scene.updateMatrixWorld(true);
    const extents = new Map<string, THREE.Box3>();
    const bounds = new THREE.Box3();
    for (const record of records) {
      bounds.setFromObject(record.mesh);
      const centre = bounds.getCenter(new THREE.Vector3());
      const entityExtent = extents.get(record.entityId) ?? new THREE.Box3().makeEmpty();
      entityExtent.union(bounds);
      extents.set(record.entityId, entityExtent);
      if (electricalRouteIds.has(record.entityId)) {
        const material = record.mesh.material;
        if (material instanceof THREE.MeshStandardMaterial) this.electricalRouteScan.push({ material, x: centre.x / 1000 });
        continue;
      }
      if (record.entityId === "assembly-robot") continue;
      const approach = assemblyApproachVectors[record.entityId] ?? defaultApproachVector;
      // A lateral approach is mirrored onto the part's own side, so nothing crosses the vehicle.
      const offset = new THREE.Vector3(approach[0], centre.y < 0 ? -approach[1] : approach[1], approach[2]).multiplyScalar(1000);
      const base = record.mesh.position.clone();
      this.assemblyNodes.push({
        object: record.mesh,
        entityId: record.entityId,
        base,
        staged: base.clone().add(offset),
        revealStep: this.assemblyRevealStep(record.entityId),
      });
    }
    for (const [entityId, extent] of extents) this.entityCentres.set(entityId, extent.getCenter(new THREE.Vector3()).divideScalar(1000));
    this.rebuildAssemblyBuckets();
  }

  /**
   * Exactly one operation is ever mid-travel, so bucketing by reveal step lets a running playhead
   * repaint that slice alone instead of all 700 features. Called whenever either side changes: the
   * sequence can land before the assembly does, or after it.
   */
  private rebuildAssemblyBuckets(): void {
    this.assemblyNodesByStep.clear();
    for (const node of this.assemblyNodes) {
      node.revealStep = this.assemblyRevealStep(node.entityId);
      const bucket = this.assemblyNodesByStep.get(node.revealStep) ?? [];
      bucket.push(node);
      this.assemblyNodesByStep.set(node.revealStep, bucket);
    }
    this.appliedAssemblyFloor = Number.NaN;
  }

  private bindRobotKinematics(scene: THREE.Group, records: MechanicalMeshRecord[], manifest: MechanicalManifest): void {
    const published = manifest.kinematics?.assembly_robot;
    const anchors: RobotAnchors = published
      ? {
          base: new THREE.Vector3().fromArray(published.base),
          shoulder: new THREE.Vector3().fromArray(published.shoulder),
          elbow: new THREE.Vector3().fromArray(published.elbow),
          wrist: new THREE.Vector3().fromArray(published.wrist),
          axes: {
            shoulder: new THREE.Vector3().fromArray(published.axes?.shoulder ?? [0, 1, 0]).normalize(),
            elbow: new THREE.Vector3().fromArray(published.axes?.elbow ?? [0, 1, 0]).normalize(),
            wrist: new THREE.Vector3().fromArray(published.axes?.wrist ?? [0, 0, 1]).normalize(),
          },
        }
      : fallbackRobotAnchors;
    this.robotAnchors = anchors;
    const shoulder = new THREE.Group();
    const elbow = new THREE.Group();
    const wrist = new THREE.Group();
    this.robotRoot.name = "assembly-robot-root";
    shoulder.name = "assembly-robot-shoulder-pivot";
    elbow.name = "assembly-robot-elbow-pivot";
    wrist.name = "assembly-robot-wrist-pivot";
    this.robotRoot.position.copy(anchors.base);
    shoulder.position.copy(anchors.shoulder).sub(anchors.base);
    elbow.position.copy(anchors.elbow).sub(anchors.shoulder);
    wrist.position.copy(anchors.wrist).sub(anchors.elbow);
    scene.add(this.robotRoot);
    this.robotRoot.add(shoulder);
    shoulder.add(elbow);
    elbow.add(wrist);
    scene.updateMatrixWorld(true);
    for (const record of records) {
      if (record.role === "shoulder-joint" || record.role.startsWith("upper-arm")) shoulder.attach(record.mesh);
      else if (record.role === "elbow-joint" || record.role.startsWith("forearm")) elbow.attach(record.mesh);
      else if (record.role === "wrist-joint" || record.role === "end-effector") wrist.attach(record.mesh);
      else this.robotRoot.attach(record.mesh);
    }
    this.robotJoints.shoulder = shoulder;
    this.robotJoints.elbow = elbow;
    this.robotJoints.wrist = wrist;
  }
  /** Attributed body half-width at station `x`, metres, linearly interpolated between stations. */
  private bodyPlanHalfWidthAt(x: number): number {
    const stationPosition = (THREE.MathUtils.clamp(x, this.bodyPlanMinX, this.bodyPlanMaxX) - this.bodyPlanMinX)
      / (this.bodyPlanMaxX - this.bodyPlanMinX) * (bodyPlanStationCount - 1);
    const lower = Math.floor(stationPosition);
    const upper = Math.min(bodyPlanStationCount - 1, lower + 1);
    return THREE.MathUtils.lerp(this.bodyPlanHalfWidths[lower], this.bodyPlanHalfWidths[upper], stationPosition - lower);
  }

  // ------------------------------------------------------------------ wind tunnel

  /**
   * Move the attributed exterior in and out of the nose-aligned turntable. The layer keeps one
   * vehicle object for its lifetime; remounting re-binds the surface-Cp overlay to the meshes that
   * are actually inside the pivot.
   */
  private mountInTunnel(active: boolean): void {
    const scene = this.sourcedExteriorScene;
    const layer = this.tunnelLayer;
    if (!scene || this.tunnelMounted === active) return;
    this.tunnelMounted = active;
    if (active) this.tunnelFrame.add(scene);
    else this.sourcedExteriorGroup.add(scene);
    this.tunnelPivot.visible = active;
    if (!active || !layer) return;
    // `setVehicle` captures the pivot's current z as the turntable's zero, so hand it a clean frame:
    // re-entering at +45 deg would otherwise stack the yaw on top of itself.
    this.tunnelPivot.rotation.z = 0;
    layer.setVehicle(this.tunnelPivot);
    if (this.aeroBasis && !this.aeroBasisInstalled) {
      layer.setBasis(this.aeroBasis);
      this.aeroBasisInstalled = true;
    }
  }

  setAeroBasis(basis: AeroBasis | null): void {
    this.aeroBasis = basis;
    this.aeroBasisInstalled = false;
    if (!basis || !this.tunnelMounted) return;
    this.tunnelLayer?.setBasis(basis);
    this.aeroBasisInstalled = true;
  }

  setTunnelMeasurement(measurement: TunnelMeasurement | null): void {
    this.tunnelLayer?.setMeasurement(measurement);
  }

  setTunnelWind(mps: number): void {
    this.tunnelLayer?.setWind(mps);
  }

  setTunnelYaw(rad: number): void {
    this.tunnelLayer?.setYaw(rad);
  }

  setSurfaceCp(cp: ArrayLike<number> | null): void {
    this.tunnelLayer?.setSurfaceCp(cp);
  }

  private register(object: THREE.Object3D, entityId: string): void {
    if (!(object instanceof THREE.Mesh)) return;
    object.userData.entityId = entityId;
    this.selectable.push(object);
    const objects = this.entityObjects.get(entityId) ?? [];
    objects.push(object);
    this.entityObjects.set(entityId, objects);
  }


  private applySourcedExteriorVisibility(): void {
    const build = this.mode === "Build";
    const bodyTravel = this.assemblyTravel(this.assemblyRevealStep("body-shell"));
    const bodyInstalled = bodyTravel > 0;
    const bodyOpacity = bodyInstalled
      ? this.mode === "Form" || this.mode === "Flow" || this.mode === "Evidence" ? 1
        // Motion is an x-ray of the running driveline: the shell reads as form, not as an occluder.
        : this.mode === "Motion" ? 0.5 : this.mode === "Sema" ? 0.5 : build ? 0.3 : 0.22
      : 0;
    // Deep studio red is the tunnel's paint only; every other mode keeps the console's cool pewter.
    const tunnel = this.mode === "Flow";
    for (const material of [this.sourcedBodyMaterial, this.sourcedPaintMaterial]) {
      material.color.setHex(tunnel ? tunnelPaint.color : 0x65747b);
      material.metalness = tunnel ? tunnelPaint.metalness : 0.62;
      material.roughness = tunnel ? tunnelPaint.roughness : 0.2;
      material.clearcoat = tunnel ? tunnelPaint.clearcoat : 1;
      material.clearcoatRoughness = tunnel ? tunnelPaint.clearcoatRoughness : 0.12;
      material.envMapIntensity = tunnel ? tunnelPaint.envMapIntensity : 1.32;
      material.transparent = visibleMechanicalSystems[this.mode].size > 0 || bodyOpacity < 1;
      material.opacity = bodyOpacity;
      // Only a fully opaque shell writes depth. At 0.5 it must not z-reject the driveline behind it.
      material.depthWrite = bodyOpacity >= 1;
      material.needsUpdate = true;
    }
    // The patched paint material exists only for Build, so the tunnel's program is never touched.
    const shell = build ? this.sourcedPaintMaterial : this.sourcedBodyMaterial;
    for (const mesh of this.sourcedBodyMeshes) mesh.material = shell;
    this.applyPaintSweep();

    const separatedWheelsInstalled = !build;
    // Rubber is never ghosted, in any mode. A transparent material writes no depth, so a see-through
    // tyre is composited over whatever the opaque pass left behind it — and from a grazing camera that
    // backdrop switches from running gear to road along the road's own silhouette, which is a straight
    // horizontal line at exactly road height. That prints a chord across the contact patch while the
    // geometry underneath is perfect and the contact guard honestly reads 0.000 mm. The shell is what
    // had to turn see-through to expose the driveline; the wheel never did, and opaque running gear is
    // what the ghosting was reaching for in the first place.
    for (const material of [this.sourcedTireMaterial, this.sourcedWheelMaterial]) {
      material.transparent = false;
      material.opacity = 1;
      material.depthWrite = true;
      material.needsUpdate = true;
    }
    for (const wheel of this.sourcedWheelMeshes) wheel.visible = separatedWheelsInstalled;
    // The depth state that keeps a cosmetic surface off the contact patch, published beside the
    // geometry the guard measures, so a regression back into a ghosted tyre is visible in the dataset
    // rather than only on screen.
    this.canvas.dataset.contactRubberDepth = this.sourcedTireMaterial.opacity >= 1 && this.sourcedTireMaterial.depthWrite ? "opaque-depth-writing" : "ghosted-no-depth-write";
    this.canvas.dataset.viewSourcedBody = bodyInstalled ? "installed" : "withheld";
    this.canvas.dataset.viewSourcedWheels = separatedWheelsInstalled ? "installed-separated" : "withheld";
  }

  /**
   * `op-110` coats the shell: a paint line sweeps nose to tail, the primer behind it turning into
   * the declared pearl finish and the shell gaining the opacity of a finished body.
   */
  private applyPaintSweep(): void {
    const painted = this.assemblyTravel(this.paintStep);
    this.paintFront.value = THREE.MathUtils.lerp(this.bodyPlanMinX - 0.5, this.bodyPlanMaxX + 0.5, painted);
    if (this.mode !== "Build") return;
    const arriving = THREE.MathUtils.clamp(this.assemblyTravel(this.assemblyRevealStep("body-shell")) * 3, 0, 1);
    this.sourcedPaintMaterial.opacity = THREE.MathUtils.lerp(0.3, 0.86, painted) * arriving;
  }

  private readonly handlePointerDown = (event: PointerEvent): void => {
    if (!event.isPrimary || event.button !== 0) return;
    this.pickStart = { pointerId: event.pointerId, x: event.clientX, y: event.clientY, moved: false };
  };

  private readonly handlePointerMove = (event: PointerEvent): void => {
    if (!this.pickStart || event.pointerId !== this.pickStart.pointerId) return;
    const x = event.clientX - this.pickStart.x;
    const y = event.clientY - this.pickStart.y;
    if (x * x + y * y > 36) this.pickStart.moved = true;
  };

  private readonly handlePointerCancel = (): void => {
    this.pickStart = null;
  };

  private readonly handlePick = (event: PointerEvent): void => {
    const pickStart = this.pickStart;
    this.pickStart = null;
    if (!pickStart || event.pointerId !== pickStart.pointerId || pickStart.moved) return;
    const bounds = this.canvas.getBoundingClientRect();
    this.pointer.x = ((event.clientX - bounds.left) / bounds.width) * 2 - 1;
    this.pointer.y = -((event.clientY - bounds.top) / bounds.height) * 2 + 1;
    this.raycaster.setFromCamera(this.pointer, this.camera);
    const hit = this.raycaster.intersectObjects(this.selectable, false)[0];
    const entityId = hit?.object.userData.entityId as string | undefined;
    if (entityId) {
      this.selectEntity(entityId);
      this.onSelect(entityId);
    }
  };

  selectEntity(entityId: string | null): void {
    for (const [material, base] of this.selectedMaterials) {
      material.emissive.setHex(base.color);
      material.emissiveIntensity = base.intensity;
    }
    this.selectedMaterials.clear();
    this.selectedId = entityId;
    if (!entityId) return;
    for (const object of this.entityObjects.get(entityId) ?? []) {
      const material = (object as THREE.Mesh).material;
      if (material instanceof THREE.MeshStandardMaterial || material instanceof THREE.MeshPhysicalMaterial) {
        if (!this.selectedMaterials.has(material)) {
          this.selectedMaterials.set(material, { color: material.emissive.getHex(), intensity: material.emissiveIntensity });
        }
        material.emissive.setHex(palette.hv);
        material.emissiveIntensity = 0.55;
      }
    }
  }

  private setEntityVisible(entityIds: readonly string[], visible: boolean): void {
    for (const entityId of entityIds) {
      for (const object of this.entityObjects.get(entityId) ?? []) object.visible = visible;
    }
  }
  /**
   * The single authority on what is on screen. Sequence membership comes from `assemblyTravel`, so
   * the node pass can never be overwritten by a second, differently-defaulted opinion.
   */
  private applyMechanicalSystemVisibility(mode: ViewMode): void {
    const visibleSystems = visibleMechanicalSystems[mode];
    const hiddenEntities = hiddenMechanicalEntitiesByMode[mode];
    const robotEngaged = mode === "Build" && this.robotOperatesNow();
    for (const [entityId, objects] of this.entityObjects) {
      const system = this.entitySystems.get(entityId);
      if (!system) continue;
      const sequenced = this.assemblyTravel(this.assemblyRevealStep(entityId)) > 0;
      const visible = entityId === "assembly-robot"
        ? robotEngaged
        : visibleSystems.has(system) && !hiddenEntities?.has(entityId) && sequenced;
      for (const object of objects) object.visible = visible;
    }
  }

  private applyElectricalConfigurationVisibility(): void {
    const electrical = this.mode === "Circuit" || this.mode === "Build";
    for (const [routeIds, variant] of [[conventionalElectricalRouteIds, "conventional"], [circuitFrameElectricalRouteIds, "circuitframe"]] as const) {
      for (const routeId of routeIds) {
        const installed = this.assemblyTravel(this.assemblyRevealStep(routeId)) > 0;
        this.setEntityVisible([routeId], electrical && installed && this.configurationVariant === variant);
      }
    }
  }

  /**
   * The arm only belongs to operations that actually run one. `automation` is declared unknown for
   * most of the line, so the resource the process model names is the honest discriminator.
   */
  private robotOperatesNow(): boolean {
    const operation = this.assemblyOperations[Math.min(this.assemblyLastStep, Math.floor(this.assemblyProgress) + 1)];
    // A cell that names a robot in its resource: "six-axis robot", "dual robot cell", "robot paint line".
    return operation ? /\brobots?\b/i.test(operation.resource) : false;
  }




  setConfiguration(variant: "conventional" | "circuitframe"): void {
    this.configurationVariant = variant;
    this.setMode(this.mode);
  }
  setMode(mode: ViewMode): void {
    const entering = mode !== this.mode;
    this.mode = mode;
    if (mode !== "Motion") this.applyBodyAttitude(1);
    // Snapped, not eased: entering the tunnel must never hand the panel field a half-open door.
    this.applyClosures(1);
    const visibleSystems = visibleMechanicalSystems[mode];
    const internal = visibleSystems.size > 0;
    this.sourcedExteriorGroup.visible = true;
    this.mechanicalGroup.visible = internal;
    this.applyTunnelVisibility();
    if (entering) this.frameCameraFor(mode);
    this.ground.visible = mode === "Form" || mode === "Flow" || mode === "Evidence";
    // Motion swaps the studio plane for a road that scrolls at the solved speed.
    this.motionRoad.visible = mode === "Motion";
    this.contactShadow.visible = mode === "Motion";
    this.sectionVisual.visible = mode === "Structure";
    this.applySourcedExteriorVisibility();
    const selectedId = this.selectedId;
    this.selectEntity(null);
    // This fade never reaches rubber or brakes: `visibleMechanicalSystems.Circuit` omits running-gear,
    // so the CAD wheels, tires, discs and calipers are not drawn in the one mode that fades. Every
    // mode that does draw them leaves them at their base opacity, which is what keeps a ghosted tire
    // from ever being composited over a floor again.
    for (const material of this.mechanicalMaterials) {
      const route = this.electricalRouteMaterials.has(material);
      const faded = mode === "Circuit" && !route;
      material.envMapIntensity = mode === "Build" ? 1.55 : 1.35;
      material.opacity = faded ? 0.16 : Number(material.userData.baseOpacity);
      material.transparent = faded || Boolean(material.userData.baseTransparent);
      material.depthWrite = faded ? false : Boolean(material.userData.baseDepthWrite);
      material.emissive.copy(material.color).multiplyScalar(mode === "Circuit" && route ? 0.4 : 0);
      material.needsUpdate = true;
    }
    this.applySectionClipping(mode === "Structure");
    this.appliedAssemblyFloor = Number.NaN;
    this.applyAssemblyPose();
    this.applyMechanicalSystemVisibility(mode);
    this.applyElectricalConfigurationVisibility();
    if (this.reducedMotion) this.applyMotionPreference();
    this.canvas.dataset.viewAssemblyPose = mode === "Motion" ? "live-dynamics" : mode === "Build" ? "canonical-sequenced-assembly" : "canonical-assembled";
    this.canvas.dataset.viewExteriorIdentity = this.activeExterior?.sha256 ?? "loading";
    this.canvas.dataset.viewMechanicalIdentity = this.activeMechanical?.sha256 ?? "loading";
    this.selectEntity(selectedId);
  }

  private applySectionClipping(active: boolean): void {
    this.vehicle.traverse((object) => {
      if (!(object instanceof THREE.Mesh)) return;
      const materials = Array.isArray(object.material) ? object.material : [object.material];
      for (const material of materials) {
        material.clippingPlanes = active ? [this.sectionPlane] : null;
        material.clipShadows = active;
        material.needsUpdate = true;
      }
    });
  }

  setSection(position: number): void {
    const x = THREE.MathUtils.lerp(-2.5, 2.5, position);
    this.sectionPlane.constant = x;
    this.sectionVisual.position.x = x;
  }

  /**
   * 0 shut, 1 fully open. Safe before the exterior has mounted and safe when the manifest declares
   * no closures at all: the fraction is retained either way, so a manifest that arrives afterwards
   * picks it up, and a car with nothing to open simply never moves.
   */
  setClosuresOpen(fraction: number): void {
    this.closureTarget = THREE.MathUtils.clamp(fraction, 0, 1);
  }

  /** How many closures the mounted exterior manifest declared; 0 keeps the rail control unrendered. */
  closureCount(): number {
    return this.closureHinges.length;
  }

  /**
   * Integer entry point, still the round-trip to Sema's `assembly_step`. While the playhead is
   * running it owns the pose, so an integer that merely agrees with the playhead is ignored rather
   * than snapping the in-flight operation back to its start.
   */
  setAssemblyStep(step: number): void {
    const target = THREE.MathUtils.clamp(Math.round(step), 0, this.assemblyLastStep);
    if (this.assemblyPlaying && target === Math.floor(this.assemblyProgress)) return;
    this.setAssemblyProgress(target);
  }

  /**
   * Continuous playhead in operation units. Operation `r` travels in over `progress` in
   * `[r - 1, r]`, so every integer playhead position is exactly the static step it names.
   */
  setAssemblyProgress(progress: number): void {
    this.assemblyProgress = THREE.MathUtils.clamp(progress, 0, this.assemblyLastStep);
    this.applyAssemblyPose();
  }

  setAssemblyPlaying(playing: boolean): void {
    this.assemblyPlaying = playing;
    this.canvas.dataset.assemblyPlaying = playing ? "running" : "held";
  }

  /**
   * The build sequence is the process model's, not the viewer's: which operation installs an entity,
   * where on the line it happens and whether a robot runs it all come from here. Until App pushes
   * the list nothing is withheld, so the scene simply shows the fully assembled vehicle.
   */
  setOperations(operations: OperationDefinition[]): void {
    if (operations.length === 0 || operations === this.assemblyOperations) return;
    this.applyAssemblySequence(operations);
  }

  private applyAssemblySequence(operations: readonly OperationDefinition[]): void {
    if (operations.length === 0) return;
    this.assemblyOperations = operations;
    this.assemblyLastStep = operations.length - 1;
    this.assemblySteps.clear();
    operations.forEach((operation, index) => {
      for (const partId of operation.consumed_part_ids) if (!this.assemblySteps.has(partId)) this.assemblySteps.set(partId, index);
    });
    for (const [entityId, operationId] of Object.entries(assemblyEntityOperations)) {
      const index = operations.findIndex((operation) => operation.id === operationId);
      if (index >= 0) this.assemblySteps.set(entityId, index);
    }
    // Two operations move no geometry: they consume only parts an earlier operation already fitted.
    const verifications = operations
      .map((operation, index) => (operation.consumed_part_ids.every((partId) => (this.assemblySteps.get(partId) ?? index) < index) ? index : -1))
      .filter((index) => index >= 0);
    // The one that re-coats the shell is the paint line; the other is continuity and isolation.
    this.paintStep = verifications.find((index) => operations[index].consumed_part_ids.includes("body-shell")) ?? fallbackLastAssemblyStep;
    this.continuityStep = verifications.find((index) => index !== this.paintStep) ?? fallbackLastAssemblyStep;
    this.assemblyProgress = Math.min(this.assemblyProgress, this.assemblyLastStep);
    this.rebuildAssemblyBuckets();
    this.applyAssemblyPose();
  }

  /**
   * The one authority on when a part joins the vehicle. Until the sequence arrives nothing is
   * withheld; after it, an entity no operation ever consumes only appears at the end of the line.
   */
  private assemblyRevealStep(entityId: string): number {
    if (this.assemblySteps.size === 0) return 0;
    return this.assemblySteps.get(entityId) ?? this.assemblyLastStep;
  }

  /** How far through its approach a part is: 0 still staged offline, 1 fully seated. */
  private assemblyTravel(revealStep: number): number {
    if (this.mode !== "Build") return 1;
    return THREE.MathUtils.clamp(this.assemblyProgress - revealStep + 1, 0, 1);
  }



  private applyAssemblyPose(): void {
    const floor = this.mode === "Build" ? Math.floor(this.assemblyProgress) : -1;
    const settled = floor !== this.appliedAssemblyFloor;
    this.appliedAssemblyFloor = floor;
    // Exactly one operation is ever mid-travel, so a settled playhead only repaints that slice.
    const moving = this.assemblyNodesByStep.get(floor + 1) ?? [];
    for (const node of settled ? this.assemblyNodes : moving) this.applyAssemblyNode(node);
    if (settled) {
      this.applySourcedExteriorVisibility();
      this.applyMechanicalSystemVisibility(this.mode);
      this.applyElectricalConfigurationVisibility();
    }
    this.applyAssemblyFade();
    this.applyPaintSweep();
    this.canvas.dataset.assemblyProgress = this.assemblyProgress.toFixed(3);
    this.canvas.dataset.assemblyOperation = this.assemblyOperations[Math.min(this.assemblyLastStep, floor + 1)]?.id ?? "unsequenced";
  }

  private applyAssemblyNode(node: AssemblyNode): void {
    const travel = this.assemblyTravel(node.revealStep);
    // Ease in and out of each operation's slice so parts arrive rather than snapping into place.
    const eased = travel * travel * (3 - 2 * travel);
    node.object.position.lerpVectors(node.staged, node.base, eased);
  }

  /** Parts fade up over the first third of their travel, so nothing pops into an empty fixture. */
  private applyAssemblyFade(): void {
    if (this.mode !== "Build") return;
    for (const [entityId, materials] of this.entityMaterials) {
      // The arm is cell equipment, not a part of the vehicle: it is never installed, so it never
      // fades in. Its presence is decided by whether the running operation actually uses a robot.
      if (entityId === "assembly-robot") continue;
      const travel = this.assemblyTravel(this.assemblyRevealStep(entityId));
      const arriving = THREE.MathUtils.clamp(travel * 3, 0, 1);
      for (const material of materials) {
        const base = Number(material.userData.baseOpacity);
        material.opacity = base * arriving;
        material.transparent = arriving < 1 || Boolean(material.userData.baseTransparent);
        material.depthWrite = arriving < 1 ? false : Boolean(material.userData.baseDepthWrite);
      }
    }
  }

  /** The tunnel owns the whole stage in wind-tunnel mode and nothing at all outside it. */
  private applyTunnelVisibility(): void {
    const active = this.mode === "Flow";
    this.mountInTunnel(active);
    this.tunnelLayer?.setVisible(active);
    this.applyStudioStaging(active);
    this.canvas.dataset.windTunnel = active ? "active" : "inactive";
    this.canvas.dataset.windTunnelPanels = String(this.tunnelLayer?.stats.panels ?? 0);
  }

  /**
   * The last frame this controller was handed, published so a stalled Motion read can be told apart
   * from a controller that is simply never being fed.
   */
  updateFrame(frame: DynamicsFrame | null): void {
    this.latestFrame = frame;
    this.latestFrameReceivedAtMs = performance.now();
    this.canvas.dataset.frameSequence = frame ? String(frame.sequence) : "none";
    if (this.reducedMotion) this.applyBodyAttitude(1);
  }

  /**
   * Per-corner jounce, metres, positive in bump: the solved linkage when the backend publishes it,
   * the halved axle normal force against a nominal wheel rate when it does not.
   */
  private cornerJounce(suspension: SuspensionBlock | null, frame: DynamicsFrame, field: typeof suspensionCornerFields[number], front: boolean): number {
    const solved = suspension?.[field];
    if (solved && Number.isFinite(solved.wheel_travel_m)) return solved.wheel_travel_m;
    const axle = (front ? frame.front_axle_normal_force_n : frame.rear_axle_normal_force_n) / 2;
    const mean = (frame.front_axle_normal_force_n + frame.rear_axle_normal_force_n) / 4;
    return Number.isFinite(axle) && Number.isFinite(mean) ? (axle - mean) / cornerWheelRateNPerM : 0;
  }

  /**
   * The body rides on the corners instead of rotating rigidly with them. Heave, pitch and roll are
   * the rigid-body solution of the four corner jounces, taken about the contact plane at the
   * wheelbase and track centre so a corner's patch barely moves to begin with. `applyCornerRigs`
   * then cancels what motion is left at each corner and `settleContactPatches` measures the result
   * and closes the last of it, so what survives on screen is real dive, squat and suspension travel
   * over a road the tires never leave and never enter.
   */
  private applyBodyAttitude(blend: number): void {
    const frame = this.latestFrame;
    const motion = this.mode === "Motion" && frame !== null;
    const suspension = motion ? frameSuspension(frame) : null;
    const solvedCorners = motion
      ? [
          this.cornerJounce(suspension, frame, "front_left", true),
          this.cornerJounce(suspension, frame, "front_right", true),
          this.cornerJounce(suspension, frame, "rear_left", false),
          this.cornerJounce(suspension, frame, "rear_right", false),
        ]
      : [0, 0, 0, 0];
    // The reduced model has no lateral transfer, so both sides of an axle come back identical. Only
    // then is a roll couple synthesised; the day the solver reports a split, this stops adding one.
    const flat = solvedCorners[0] === solvedCorners[1] && solvedCorners[2] === solvedCorners[3];
    const lateralG = motion && flat ? frame.state.lateral_acceleration_mps2 / 9.80665 : 0;
    const corners = solvedCorners.map((jounce, index) => {
      const side = index % 2 === 0 ? -1 : 1;
      // Clamped after the gain, never before: exaggeration reads small motions but still saturates
      // at the declared bump and rebound stops rather than driving a wheel through its arch.
      return THREE.MathUtils.clamp((jounce + rollTravelPerGM * lateralG * side) * bodyAttitudeGain, -reboundLimitM, jounceLimitM);
    });
    const frontMean = (corners[0] + corners[1]) / 2;
    const rearMean = (corners[2] + corners[3]) / 2;
    const leftMean = (corners[0] + corners[2]) / 2;
    const rightMean = (corners[1] + corners[3]) / 2;
    // Compression drops the body. Solved about the contact-plane pivot at the wheelbase centre, so
    // heave is simply the mean corner and the pitch couple carries the front-to-rear split alone.
    const { frontX, rearX, halfTrack } = this.axleGeometry;
    const pitch = (rearMean - frontMean) / (rearX - frontX);
    const roll = (leftMean - rightMean) / (2 * halfTrack);
    const heave = -(frontMean + rearMean) / 2;
    // Sway is decoration, not physics: reduced motion drops it and keeps the suspension read.
    const sway = motion && !this.reducedMotion;
    const targetYaw = sway ? THREE.MathUtils.clamp(frame.state.yaw_rate_rps * 0.16 + frame.state.steering_angle_rad * 0.08, -0.16, 0.16) : 0;
    // The solver's +y is the vehicle's left; the GLB's is its right, so lateral offsets invert.
    const targetLateralOffset = sway ? THREE.MathUtils.clamp(-frame.state.lateral_speed_mps * 0.045, -0.22, 0.22) : 0;
    const attitude = this.attitude;
    attitude.roll = THREE.MathUtils.lerp(attitude.roll, THREE.MathUtils.clamp(roll, -0.09, 0.09), blend);
    attitude.pitch = THREE.MathUtils.lerp(attitude.pitch, THREE.MathUtils.clamp(pitch, -0.09, 0.09), blend);
    attitude.yaw = THREE.MathUtils.lerp(attitude.yaw, targetYaw, blend);
    attitude.lateral = THREE.MathUtils.lerp(attitude.lateral, targetLateralOffset, blend);
    attitude.heave = THREE.MathUtils.lerp(attitude.heave, THREE.MathUtils.clamp(heave, -0.12, 0.12), blend);
    // Pitch and roll pivot about the contact plane at the wheelbase and track centre, not about the
    // group origin 70 mm under the road: that origin is what used to swing the nose through the
    // surface at a degree of dive. The compensating translation is exact, not a small-angle term.
    this.vehicle.rotation.set(attitude.roll, attitude.pitch, attitude.yaw);
    const pivot = this.attitudePivot;
    const swung = this.poseScratch.copy(pivot).applyQuaternion(this.vehicle.quaternion);
    this.vehicle.position.set(pivot.x - swung.x, pivot.y - swung.y + attitude.lateral, pivot.z - swung.z + attitude.heave);
    this.vehicle.updateMatrix();
    const steering = motion ? frame.state.steering_angle_rad : 0;
    this.applyCornerRigs(motion ? frame : null, suspension);
    this.settleContactPatches(suspension, steering);
    this.canvas.dataset.bodyPitchDeg = THREE.MathUtils.radToDeg(attitude.pitch).toFixed(2);
  }

  /**
   * Cancel the body's motion at each corner so the tires stay planted. The pose rotates about the
   * contact plane, so a corner's patch travels by the rotated lever plus heave, taken along the
   * body's own z — the whole displacement, with no small-angle term left in it. One solution per
   * corner drives both of that corner's rigs, so the CAD running gear and the attributed tire can
   * never split, however far apart their measured track happens to be.
   */
  private applyCornerRigs(frame: DynamicsFrame | null, suspension: SuspensionBlock | null): void {
    const steering = frame ? frame.state.steering_angle_rad : 0;
    const engaged = frame !== null;
    if (!engaged && !this.motionRigged) return;
    this.motionRigged = engaged;
    const pose = this.vehicle.matrix.elements;
    const pivot = this.attitudePivot;
    for (const rig of this.cornerRigs) {
      if (!rig.defining) continue;
      const swungZ = pose[2] * (rig.centre.x - pivot.x) + pose[6] * (rig.centre.y - pivot.y);
      this.cornerTravelM[rig.index] = -(this.attitude.heave + swungZ) / pose[10];
    }
    for (const rig of this.cornerRigs) this.applyCornerRig(rig, suspension, steering);
  }

  /** Seat one rig at its corner's solved travel, with the steer, camber and linkage that hang off it. */
  private applyCornerRig(rig: CornerRig, suspension: SuspensionBlock | null, steering: number): void {
    const travelM = this.cornerTravelM[rig.index];
    const corner = suspension?.[rig.field];
    const toe = corner ? THREE.MathUtils.degToRad(corner.toe_deg) : 0;
    // Negative camber leans the top of the wheel inboard, so the sign follows the corner's side.
    const camber = corner ? THREE.MathUtils.degToRad(corner.camber_deg) * (rig.centre.y < 0 ? 1 : -1) : 0;
    rig.travel.position.z = (travelM + rig.contactSeatM) * rig.unitScale;
    rig.steer.quaternion.setFromAxisAngle(rig.kingpin, (rig.front ? steering : 0) + toe);
    rig.camber.rotation.x = camber;
    if (rig.linkage) this.applySuspensionLinkage(rig.linkage, travelM, corner?.damper_length_m ?? 0);
  }

  /** True when this rig's tires are really on screen: the guard only measures what the viewer draws. */
  private rigRendered(rig: CornerRig): boolean {
    for (const mesh of rig.contactMeshes) {
      let node: THREE.Object3D | null = mesh;
      while (node !== null && node.visible) node = node.parent;
      if (node === null) return true;
    }
    return false;
  }

  /**
   * The two wheel sets share one travel solution, one kingpin and one steer pivot, so the distance
   * between their hubs must not move at all under articulation. Measured, not assumed, and published
   * on every path through the guard so a mode that closes nothing still proves the rigs agree.
   * The wind tunnel is the one case where the sets are legitimately apart: the exterior is mounted
   * on the turntable and the CAD assembly is not, so the world distance between them is the tunnel's
   * own transform and says nothing about the rigs. That is named rather than published as a number.
   */
  private publishWheelPairing(): void {
    if (this.tunnelMounted) {
      this.canvas.dataset.wheelPairingMm = "tunnel-mounted";
      return;
    }
    let pairing = 0;
    for (const pair of this.wheelPairs) {
      pair.mechanical.roll.updateWorldMatrix(true, false);
      this.pairScratch.setFromMatrixPosition(pair.mechanical.roll.matrixWorld);
      pairing = Math.max(pairing, this.poseScratch.setFromMatrixPosition(pair.contact.roll.matrixWorld).distanceTo(this.pairScratch));
    }
    this.canvas.dataset.wheelPairingMm = (pairing * 1000).toFixed(3);
  }

  /**
   * The permanent contact guard, and the last micron of the fix, in one pass. Every tire the viewer
   * is actually drawing is measured in world space once the pose, the wheel's own rolling angle and
   * the analytic cancellation have all been applied; the deepest tire of a corner is folded back into
   * that corner's travel and the same measurement repeated. Because the correction is a pure
   * translation it cannot change which vertex is lowest, so the second measurement lands on the plane
   * rather than merely near it, and taking the deepest rather than the nearest means the second wheel
   * set of a corner is lifted clear instead of being driven through the road.
   *
   * The residual before the correction is published beside the penetration after it, so the dataset
   * proves the geometry was right rather than proving a clamp fired, and every mode that cannot
   * honestly close says which reason in `data-contact-guard` instead of reporting a tidy 0.000.
   */
  private settleContactPatches(suspension: SuspensionBlock | null, steering: number): void {
    this.publishWheelPairing();
    const visible = this.cornerRigs.filter((rig) => rig.contactVertices !== null && this.rigRendered(rig));
    this.canvas.dataset.contactVisibleSet = wheelSetNames(visible);
    // Build flies its parts in along their approach vectors, so a wheel there is deliberately off the
    // road — and there is no road under it either. Nothing is measurable, so nothing is claimed.
    const measurable = this.mode === "Build" ? [] : visible;
    this.canvas.dataset.contactMeasuredSet = wheelSetNames(measurable);
    if (measurable.length === 0) {
      this.canvas.dataset.contactGuard = this.mode === "Build" ? "assembly-staged" : "no-visible-tyre";
      this.canvas.dataset.contactPoseErrorMm = "n/a";
      this.canvas.dataset.contactResidualMm = "n/a";
      this.canvas.dataset.contactPenetrationMm = "n/a";
      this.canvas.dataset.contactLiftMm = "n/a";
      return;
    }
    const deepest = this.cornerDepthScratch.fill(Number.NEGATIVE_INFINITY);
    let residual = 0;
    let poseError = 0;
    for (const rig of measurable) {
      const before = this.contactPlaneZ - this.lowestContactZ(rig);
      if (Math.abs(before) > Math.abs(residual)) residual = before;
      if (before > deepest[rig.index]) deepest[rig.index] = before;
      // The same residual with the tire's faceting taken out: the hub's own height less this corner's
      // rest depth is where a perfectly round tire of the same radius would touch, so this is the
      // error in the pose cancellation alone, independent of which vertex happens to be at the bottom.
      const pose = this.contactPlaneZ - (rig.roll.matrixWorld.elements[14] - rig.contactRadius);
      if (Math.abs(pose) > Math.abs(poseError)) poseError = pose;
    }
    this.canvas.dataset.contactPoseErrorMm = (poseError * 1000).toFixed(3);
    this.canvas.dataset.contactResidualMm = (residual * 1000).toFixed(3);
    // Nothing is drawn for this car to stand on, so there is no closure to run: the measurement above
    // is published as it stands rather than corrected onto a plane the viewer never renders.
    if (!this.ground.visible && !this.motionRoad.visible) {
      this.canvas.dataset.contactGuard = "no-surface";
      this.canvas.dataset.contactPenetrationMm = "n/a";
      this.canvas.dataset.contactLiftMm = "n/a";
      return;
    }
    const sensitivity = this.vehicle.matrix.elements[10];
    let penetration = Number.NEGATIVE_INFINITY;
    let lift = Number.NEGATIVE_INFINITY;
    for (const [index, depth] of deepest.entries()) {
      if (!Number.isFinite(depth)) continue;
      this.cornerTravelM[index] += depth / sensitivity;
      for (const rig of this.cornerRigs) if (rig.index === index) this.applyCornerRig(rig, suspension, steering);
      for (const rig of measurable) {
        if (rig.index !== index) continue;
        const after = this.contactPlaneZ - this.lowestContactZ(rig);
        penetration = Math.max(penetration, after);
        lift = Math.max(lift, -after);
      }
    }
    const breached = penetration > contactToleranceM;
    // A permanent guard has to say something the first time it trips, not once per frame afterwards.
    if (breached && !this.contactGuardBreached) console.error(`Tire contact guard breached: ${(penetration * 1000).toFixed(3)} mm below the road plane.`);
    this.contactGuardBreached = breached;
    this.canvas.dataset.contactPenetrationMm = (penetration * 1000).toFixed(3);
    // Two faceted tire meshes on one shared travel cannot both touch: the deepest is planted and the
    // other clears the plane by the difference in where their facets happen to fall. That clearance
    // is named in the guard as well as measured, so a mode that cannot close both says so instead of
    // reporting a tidy "planted" for a wheel the viewer is drawing off the road.
    this.canvas.dataset.contactLiftMm = (lift * 1000).toFixed(3);
    this.canvas.dataset.contactGuard = breached ? "breached" : lift > contactToleranceM ? "planted-with-lift" : "planted";
  }

  /** Wishbones swing about their inboard bushes, the damper telescopes, the coil pack stacks down. */
  private applySuspensionLinkage(rig: SuspensionRig, jounceM: number, installedDamperM: number): void {
    const jounce = jounceM * rig.unitScale;
    for (const arm of rig.arms) arm.pivot.rotation.x = Math.asin(THREE.MathUtils.clamp(jounce / arm.lever, -0.9, 0.9));
    const axial = jounceM * rig.damperAxialFraction;
    // Referencing the published length against its own zero-travel value keeps the ratio scale-free.
    const compressed = installedDamperM > 0.05
      ? installedDamperM / Math.max(0.05, installedDamperM + axial)
      : 1 - axial / Math.max(0.05, rig.damperLengthM);
    if (rig.damper) rig.damper.scale.y = THREE.MathUtils.clamp(compressed, 0.72, 1.28);
    const spans = Math.max(1, rig.coils.length - 1);
    for (const [index, coil] of rig.coils.entries()) coil.position.z = jounce * (1 - index / spans);
  }

  /**
   * The rolling angle, applied before the contact closure rather than after it. The closure measures
   * the real lowest vertex of a faceted tire, so it has to run on the pose that is about to be drawn:
   * spinning the wheels afterwards moves the vertex the guard just planted and publishes 0.000 mm for
   * a frame that was never rendered. The measured facet band is ~5 mm, so that is what the lag was
   * worth on screen.
   *
   * Two different radii live here and neither may be derived from the other. The tire and the disc it
   * carries touch the road, so they roll at the measured visual radius and stay honest against the
   * scrolling surface. The licensed mesh's tire is 305 mm where the solver declares 369.5 mm, so the
   * two sides differ by that ratio; chaining either off the other makes the gap visible.
   */
  private spinRoadWheels(nowMs: number): void {
    const frame = this.latestFrame;
    const motionActive = this.mode === "Motion" && frame !== null;
    const extrapolationSeconds = motionActive ? THREE.MathUtils.clamp((nowMs - this.latestFrameReceivedAtMs) / 1000, 0, 0.25) : 0;
    this.renderedDistanceM = motionActive ? frame.state.distance_m + frame.state.speed_mps * extrapolationSeconds : 0;
    const visualRadiusM = this.contactRadiusM > 0 ? this.contactRadiusM : wheelRadiusM;
    const wheelAngle = -(this.renderedDistanceM / visualRadiusM) % (Math.PI * 2);
    for (const rig of this.cornerRigs) rig.roll.rotation.y = wheelAngle;
    this.canvas.dataset.wheelAngleRad = wheelAngle.toFixed(4);
  }

  private animateMechanicalSystems(elapsed: number, deltaSeconds: number): void {
    const frame = this.latestFrame;
    const motionActive = this.mode === "Motion" && frame !== null;
    // The frame publishes rotor speed directly, so integrate it instead of inferring it from roll.
    const motorRpm = motionActive ? frame.state.motor_rpm : 0;
    this.rotorAngle = (this.rotorAngle - motorRpm * deltaSeconds * Math.PI / 30) % (Math.PI * 2);
    for (const pivot of this.rotorPivots) pivot.rotation.y = this.rotorAngle;
    for (const pivot of this.gearPivots) pivot.rotation.y = -this.rotorAngle / gearStageRatio;
    // The half-shaft is rigidly coupled to the hub in metal, but the solved quantity lives on the
    // motor side, so it is driven from the rotor through the declared reduction rather than from the
    // visual tire angle. At the licensed mesh's radius the two differ, and the solver wins.
    for (const shaft of this.driveshaftPivots) {
      shaft.pivot.quaternion.copy(shaft.rest);
      shaft.pivot.rotateY(this.rotorAngle / finalDriveRatio);
    }
    this.canvas.dataset.motorRpm = motorRpm.toFixed(0);
    const currentFraction = THREE.MathUtils.clamp(Math.abs(frame?.pack_current_a ?? 0) / 420, 0, 1);
    const ripple = this.reducedMotion ? 0 : Math.sin(elapsed * 9) * 0.18;
    for (const material of this.coilMaterials) {
      material.emissive.setHex(palette.copper);
      material.emissiveIntensity = 0.12 + currentFraction * (0.65 + ripple);
    }
    this.animateRoad();
    this.animateAssemblyRobot(elapsed);
    this.animateContinuityScan();
  }

  /** Without something sweeping past, wheel spin alone never reads as speed. */
  private animateRoad(): void {
    if (!this.motionRoad.visible) return;
    const texture = this.roadTexture;
    // Reduced motion keeps the road as a static reference rather than a scrolling field.
    texture.offset.x = this.reducedMotion ? 0 : -this.renderedDistanceM / roadTileM;
    this.contactShadow.position.y = this.vehicle.position.y;
  }

  /**
   * `op-040` signs a continuity and isolation record: no part moves, so the evidence is the test
   * itself, a probe front sweeping the conductors and leaving them proven behind it.
   */
  private animateContinuityScan(): void {
    const scanning = this.mode === "Build" && this.assemblyOperations.length > 0;
    const sweep = scanning ? this.assemblyTravel(this.continuityStep) : 1;
    if (!scanning || sweep <= 0 || sweep >= 1) {
      if (!this.continuityLit) return;
      this.continuityLit = false;
      for (const probe of this.electricalRouteScan) probe.material.emissiveIntensity = 0;
      return;
    }
    this.continuityLit = true;
    // The conductors are copper, so the probe has to be bright and cool to read against them at all.
    const front = THREE.MathUtils.lerp(this.bodyPlanMinX, this.bodyPlanMaxX, sweep);
    for (const probe of this.electricalRouteScan) {
      const offset = (probe.x - front) / 0.6;
      const under = Math.exp(-offset * offset);
      probe.material.emissive.setHex(probe.x < front ? palette.valid : palette.thermal);
      probe.material.emissiveIntensity = (probe.x < front ? 1.15 : 0) + under * 1.6;
    }
  }

  /**
   * The arm travels to the station of the operation it is running and works there, instead of
   * standing in one spot waving at a car that is already built.
   */
  private animateAssemblyRobot(elapsed: number): void {
    const anchors = this.robotAnchors;
    const shoulder = this.robotJoints.shoulder;
    const elbow = this.robotJoints.elbow;
    const wrist = this.robotJoints.wrist;
    if (!anchors || !shoulder || !elbow || !wrist) return;
    const index = Math.min(this.assemblyLastStep, Math.floor(this.assemblyProgress) + 1);
    const working = this.mode === "Build" && this.robotOperatesNow();
    const station = working ? this.operationStationX(index) : 0;
    this.robotRoot.position.x = anchors.base.x + station * 1000;
    this.canvas.dataset.assemblyRobot = working ? `${this.assemblyOperations[index]?.station ?? "unknown"}@${station.toFixed(2)}` : "idle";
    const phase = working && !this.reducedMotion ? elapsed : 0;
    shoulder.quaternion.setFromAxisAngle(anchors.axes.shoulder, 0.22 + Math.sin(phase * 0.86) * 0.24);
    elbow.quaternion.setFromAxisAngle(anchors.axes.elbow, -0.44 + Math.sin(phase * 0.86 + 1.1) * 0.3);
    wrist.quaternion.setFromAxisAngle(anchors.axes.wrist, Math.sin(phase * 1.24) * 0.28);
  }

  /** Where an operation happens: the mean station of the parts it consumes. */
  private operationStationX(index: number): number {
    const operation = this.assemblyOperations[index];
    if (!operation) return 0;
    let total = 0;
    let count = 0;
    for (const partId of operation.consumed_part_ids) {
      const centre = this.entityCentres.get(partId);
      if (!centre) continue;
      total += centre.x;
      count += 1;
    }
    return count === 0 ? 0 : total / count;
  }

  private readonly handleMotionPreference = (): void => {
    this.reducedMotion = this.motionPreference.matches;
    this.applyMotionPreference();
  };

  private applyMotionPreference(): void {
    this.controls.enableDamping = !this.reducedMotion;
    this.applyBodyAttitude(1);
  }

  async exportGlb(): Promise<void> {
    if (!this.exteriorSource?.export_allowed) throw new Error("The matched exterior source record does not permit standalone export.");
    if (!this.exteriorSource.id.trim() || !this.exteriorSource.rights_scope.trim() || !this.sourceGate.attribution.trim()) throw new Error("Standalone export requires source identity, license/rights, and attribution metadata.");
    if (!this.activeExterior || this.sourcedExteriorGroup.children.length === 0) throw new Error("The attributed exterior has not passed byte verification.");
    if (!this.activeMechanical || this.mechanicalGroup.children.length === 0) throw new Error("The FreeCAD mechanical assembly has not passed byte verification.");
    const exportRoot = new THREE.Group();
    exportRoot.name = "CircuitFrame evidence-labelled EV reconstruction";
    exportRoot.userData = {
      schema: "sema.circuitframe-derived-web-scene/v1",
      exterior_source_record_id: this.exteriorSource.id,
      exterior_source_provider: this.exteriorSource.provider,
      exterior_source_license: this.exteriorSource.rights_scope,
      exterior_source_attribution: this.sourceGate.attribution,
      exterior_source_artifact_sha256: this.exteriorSource.digest,
      active_exterior_lod_id: this.activeExterior.id,
      active_exterior_asset_path: this.activeExterior.path,
      active_exterior_asset_sha256: this.activeExterior.sha256,
      mechanical_manifest: this.sourceGate.mechanical_asset_manifest,
      mechanical_authority: this.sourceGate.mechanical_authority,
      active_mechanical_lod_id: this.activeMechanical.id,
      active_mechanical_asset_path: this.activeMechanical.path,
      active_mechanical_asset_sha256: this.activeMechanical.sha256,
      reconstruction_source_record_id: "source-circuitframe-engineered-gap-v1",
      configuration_variant: this.configurationVariant,
      authority: "attributed exterior plus source-gated FreeCAD/OCCT engineering reconstruction; not OEM manufacturing CAD, governing CFD/FEA/crash evidence, homologation, or production authority",
    };
    const mechanicalExport = this.mechanicalGroup.clone(true);
    mechanicalExport.visible = true;
    mechanicalExport.traverse((object) => {
      object.visible = true;
      const entityId = object.userData.entityId as string | undefined;
      if (!entityId) return;
      if (conventionalElectricalRouteIds.includes(entityId as typeof conventionalElectricalRouteIds[number])) object.visible = this.configurationVariant === "conventional";
      if (circuitFrameElectricalRouteIds.includes(entityId as typeof circuitFrameElectricalRouteIds[number])) object.visible = this.configurationVariant === "circuitframe";
    });
    exportRoot.add(this.sourcedExteriorGroup.clone(true), mechanicalExport);
    const result = await new Promise<ArrayBuffer>((resolve, reject) => {
      new GLTFExporter().parse(
        exportRoot,
        (output) => output instanceof ArrayBuffer ? resolve(output) : reject(new Error("GLB exporter returned JSON")),
        reject,
        { binary: true, onlyVisible: true },
      );
    });
    const link = document.createElement("a");
    link.href = URL.createObjectURL(new Blob([result], { type: "model/gltf-binary" }));
    link.download = "circuitframe-freecad-engineering-reconstruction.glb";
    link.click();
    URL.revokeObjectURL(link.href);
  }

  private animate = (): void => {
    if (this.disposed) return;
    this.animationFrame = requestAnimationFrame(this.animate);
    const elapsed = this.clock.getElapsedTime();
    const nowMs = performance.now();
    const rawDeltaSeconds = (nowMs - this.lastFrameTimeMs) / 1000;
    const deltaSeconds = Math.min(0.1, rawDeltaSeconds);
    this.lastFrameTimeMs = nowMs;
    if (this.mode === "Flow") this.tunnelLayer?.update(deltaSeconds);
    // The wheels roll before the body settles: the contact closure inside `applyBodyAttitude` has to
    // measure the tire pose this frame will actually draw, not the one the last frame left behind.
    this.spinRoadWheels(nowMs);
    // Reduced motion damps the gratuitous parts inside these two; it never freezes the physics read.
    this.applyBodyAttitude(this.reducedMotion ? 1 : 1 - Math.exp(-deltaSeconds * 5));
    this.applyClosures(this.reducedMotion ? 1 : 1 - Math.exp(-deltaSeconds * 6));
    this.animateMechanicalSystems(elapsed, deltaSeconds);
    this.controls.update();
    this.renderer.render(this.scene, this.camera);
    if (rawDeltaSeconds > 0) this.onMetrics(Math.min(240, 1 / rawDeltaSeconds));
  };

  dispose(): void {
    this.disposed = true;
    cancelAnimationFrame(this.animationFrame);
    window.clearTimeout(this.exteriorUpgradeTimer);
    this.tunnelLayer?.dispose();
    this.tunnelLayer = null;
    this.resizeObserver.disconnect();
    this.canvas.removeEventListener("pointerdown", this.handlePointerDown);
    this.canvas.removeEventListener("pointermove", this.handlePointerMove);
    this.canvas.removeEventListener("pointerup", this.handlePick);
    this.canvas.removeEventListener("pointercancel", this.handlePointerCancel);
    this.motionPreference.removeEventListener("change", this.handleMotionPreference);
    this.controls.dispose();
    this.scene.traverse((object) => {
      if (!(object instanceof THREE.Mesh) && !(object instanceof THREE.LineSegments)) return;
      object.geometry.dispose();
      const materials = Array.isArray(object.material) ? object.material : [object.material];
      for (const material of materials) material.dispose();
    });
    this.roadTexture.dispose();
    this.contactShadow.material.map?.dispose();
    this.renderer.dispose();
  }
}
