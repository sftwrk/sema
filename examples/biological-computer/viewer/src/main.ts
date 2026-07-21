import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";

import {
  atomPosition as sourceAtomPosition,
  atomicStyle as sourceAtomicStyle,
  buildStructure,
  nearestAtom,
  structureFromSema,
  syncStructure,
} from "./molecular.js";
import { SemaApiError, SemaClient } from "./sema-client.js";
import type { CodexProposal, DynamicsStep, MolecularSession, PhysiologyObservation, ProgramResult } from "./sema-client.js";
import "./style.css";

const ui = Object.fromEntries(
  [
    "stage", "loading", "source-id", "scale-name", "scale-range", "fidelity-chip",
    "representation-name", "representation-note", "boundary-message", "atom-tooltip", "selection-indicator", "selection-label",
    "potential-value", "energy-delta", "energy-frame", "force-value", "phi-value", "psi-value", "step-value", "time-value",
    "energy-spark", "term-list", "interaction-list", "dynamics-title", "dynamics-source", "entity-probe", "render-rate", "projection-latency", "context-legend",
    "representation-controls", "structure-source", "ribbon-opacity", "ribbon-opacity-value",
    "geometry-origin", "volume-stream-state", "volume-fidelity", "force-toggle", "play-toggle",
    "frame-counter", "timeline", "speed-toggle", "proof-state", "proof-hash", "slice-control",
    "slice-value", "opacity-control", "opacity-value", "segment-control", "volume-frame-state",
    "fov-control", "focus-path", "scenario-control", "edit-form", "edit-input", "edit-apply",
    "edit-propose", "edit-reset", "edit-status", "edit-equation", "edit-history",
    "assistant-proposal", "assistant-summary", "assistant-rationale", "assistant-operations",
    "assistant-warning", "assistant-apply", "assistant-dismiss", "physiology-time",
    "physiology-glucose", "physiology-insulin", "physiology-beta", "physiology-immune",
    "physiology-graft", "physiology-solver", "measurement-open", "measurement-dialog",
    "measurement-thumb", "measurement-image", "measurement-title",
    "measurement-attribution", "measurement-pixel-size", "measurement-image-id", "measurement-license",
    "measurement-deep-zoom", "measurement-modality", "atoms-toggle", "bonds-toggle",
    "force-magnitude", "force-magnitude-value", "force-tool", "molecule-kind", "molecule-dose",
    "molecule-inject", "mutation-kind", "mutation-seeds", "mutation-apply", "ablation-apply",
    "viable-count", "mutated-count", "adapted-count", "injected-count", "intervention-status",
  ].map((id) => [id, document.getElementById(id)]),
);

function input(id: string) {
  return ui[id] as HTMLInputElement;
}

function button(id: string) {
  return ui[id] as HTMLButtonElement;
}

function image(id: string) {
  return ui[id] as HTMLImageElement;
}

function link(id: string) {
  return ui[id] as HTMLAnchorElement;
}

function dialog(id: string) {
  return ui[id] as HTMLDialogElement;
}

const SCALE_ORDER = ["atomic", "molecular", "cellular", "tissue"];
const SCALE_PRESETS = { atomic: 15, molecular: 130, cellular: 445, tissue: 585 };
const ELEMENTS = {
  1: [0xffffff, 0.27], 6: [0x36454f, 0.42], 7: [0x2f61ff, 0.39], 8: [0xf04444, 0.38],
  15: [0xff8a1f, 0.46], 16: [0xffcc20, 0.47],
};
const LOCAL_UNITS_PER_MICROMETER = Object.freeze({ tissue: 1 / 50, cellular: 1, molecular: 1000, atomic: 1000 });
const PHASE10_PROFILE_ID = "apple_m3_max_chrome_webgl2_v1";
const PHASE10_SAMPLE_LIMITS = Object.freeze({ frames: 240, fps: 16, input: 512, updates: 256, gpu: 64, picks: 128 });

const CELLULAR_BASE_QUATERNION = new THREE.Quaternion().setFromEuler(new THREE.Euler(-0.15, 0.2, 0.05));
const MOLECULAR_BASE_QUATERNION = new THREE.Quaternion().setFromEuler(new THREE.Euler(-0.35, 0.45, 0.08));
const semaClient = new SemaClient();

function initialEditState() {
  return {
    version: 0, targetKind: "all", targetType: -1, motionScale: 1, amplitudeScale: 1,
    morphologyScale: 1, attraction: 0, molecularTemperature: 1, bondStiffness: 1,
    signalOverrides: [null, null, null, null], structuralEdits: 0, command: "",
  };
}
const yAxis = new THREE.Vector3(0, 1, 0);
const zAxis = new THREE.Vector3(0, 0, 1);
const pointer = new THREE.Vector2();
const raycaster = new THREE.Raycaster();
const dummy = new THREE.Object3D();
const workA = new THREE.Vector3();
const workB = new THREE.Vector3();
const workQuaternion = new THREE.Quaternion();

const workQuaternionB = new THREE.Quaternion();
const currentScenario = Object.freeze({
  id: "current",
  name: "Current Sema program",
  glucose_millimolar: 5.5,
  oxygen_fraction: 8 / 12,
  cytokine_fraction: 0,
  insulin_demand_fraction: 0.55,
});
const state = {
  data: null,
  model: null,
  decoded: null,
  renderer: null,
  scene: null,
  camera: null,
  controls: null,
  groups: new Map(),
  pickables: new Map(),
  dynamicUniforms: [],
  currentScale: null,
  frameIndex: 0,
  playing: true,
  playbackSpeed: 1,
  lastTimestamp: 0,
  simulationTime: 0,
  dynamics: true,
  scenarioIndex: -1,
  contextOpacity: 1,
  cutaway: 1,
  population: "all",
  selected: null,
  contextId: "beta",
  selectedProteinAtom: 0,
  focusLabels: ["PANCREAS", "ISLET 01", "β CELL 0001"],
  focus: { contextId: "beta", tissueIndex: 0, vesselIndex: -1, cellularKind: "protein", cellularIndex: -1, atomIndex: -1 },
  coupling: { molecularIntegrity: 1, secretionCapacity: 1, tissueResponse: 1, damagedBondImpact: 0 },
  sema: { status: null, values: null, population: null, program: null, physiology: null as PhysiologyObservation | null, molecular: null, molecularIntegrity: 1, cellularGain: 1, sequence: 0, stateVersion: 0, accumulator: 0, pending: null, latencyMs: 0, fault: null, recoveries: 0, contentionAt: 0, recoveryPending: false, recoveryAttempts: 0, retryAt: 0 },
  intervention: { injected: 0, mutated: new Set(), adapted: new Set(), dead: new Set(), collapsed: new Set(), injections: [], visualSignature: "" },
  visibility: { atoms: true, bonds: true },
  pointerDown: null,
  termRefs: new Map(),
  interactionRefs: new Map(),
  interactionKey: "",
  energyPoints: [],
  energyPathLength: 0,
  clippingPlane: new THREE.Plane(new THREE.Vector3(0, 0, -1), 100),
  pickSamples: new Float32Array(128),
  pickCursor: 0,
  pickCount: 0,
  renderStartedAt: 0,
  renderFrames: 0,
  droppedFrames: 0,
  gpuUploadBytes: 32,
  visibleInstances: 0,
  boundaryTimer: null,
  cameraTween: null,
  fovTween: null,
  fovValue: 600,
  lastClickAt: 0,
  lastClickKey: "",
  edit: initialEditState(),
  assistantProposal: null as CodexProposal | null,
  editHistory: [],
  molecular: null,
  activeMolecularModel: null,
  molecularTargetKey: "insulin",
  molecularRequest: 0,
  representationMode: "composite",
  ribbonOpacity: 0.28,
  cellularSpatialKey: "",
  cellularFocusAnchor: new THREE.Vector3(),
  cellularFocusTarget: new THREE.Vector3(),
  cellularFocusScale: new THREE.Vector3(1, 1, 1),
  lineageFocusPosition: new THREE.Vector3(),
  lineageFocusKey: "",
  molecularFocusAnchor: new THREE.Vector3(),
  molecularFocusPosition: new THREE.Vector3(),
  molecularFocusKey: "",
  molecularFocusMode: "none",
  molecularFrameInitialized: false,
  semanticMagnification: 1,
  phase10: {
    sceneSha256: "",
    canonicalSha256: "",
    frameSamples: Object.fromEntries(SCALE_ORDER.map((scale) => [scale, []])),
    frameCounts: Object.fromEntries(SCALE_ORDER.map((scale) => [scale, 0])),
    fpsSamples: Object.fromEntries(SCALE_ORDER.map((scale) => [scale, []])),
    inputTimestamps: [],
    semaUpdates: [],
    gpuSamples: [],
    pickedBindings: [],
    totalFrames: 0,
    contextLoss: { classification: "not_observed", lostAtMs: null, restoredAtMs: null, framesBefore: 0, framesAfter: 0 },
  },
};

function formatNumber(value, digits = 2) {
  return Number(value).toLocaleString("en-US", {
    maximumFractionDigits: digits,
    minimumFractionDigits: digits,
  });
}

async function hexDigest(buffer) {
  const digest = await crypto.subtle.digest("SHA-256", buffer);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, "0")).join("");
}

async function decodeArray(record) {
  if (!record || record.items < 1 || record.components < 1) throw new Error("Encoded scene array is incomplete");
  const binary = atob(record.base64);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
  if ((await hexDigest(bytes.buffer)) !== record.sha256) throw new Error("Encoded scene array digest differs");
  let values;
  if (record.encoding.includes("f4")) values = new Float32Array(bytes.buffer);
  else if (record.encoding.includes("u2")) values = new Uint16Array(bytes.buffer);
  else if (record.encoding.includes("u1")) values = bytes;
  else throw new Error("Encoded scene array type is unsupported");
  if (values.length !== record.items * record.components) throw new Error("Encoded scene array shape differs");
  return values;
}

function validateData(data, expectedDigest, actualDigest) {
  if (expectedDigest.length !== 64 || expectedDigest !== actualDigest) throw new Error("Scene byte digest differs from its sidecar");
  if (typeof data.scene_sha256 !== "string" || data.scene_sha256.length !== 64) throw new Error("Canonical scene digest is absent");
  if (data.schema !== "sema.multiscale-viewer/v4") throw new Error("Unsupported multiscale scene schema");
  if (data.source?.mode !== "canonical_recording_replay") throw new Error("Scientific reference must be an explicit canonical replay");
  if (data.volumes?.schema !== "sema.biological-volume-frames/v2") throw new Error("Unsupported biological volume schema");
  if (data.scene_model?.schema !== "sema.biological-scene-model/v1") throw new Error("Unsupported biological scene model");
  if (
    data.api_contract?.schema !== "sema.biological-api/v1"
    || data.api_contract.backend !== "Sema"
    || data.api_contract.base_path !== "/api/sema"
    || data.api_contract.state_ownership !== "sema"
    || data.api_contract.endpoints?.length !== 8
  ) throw new Error("Generated Sema API contract is absent or incompatible");
  if (data.scene_model.tissue.cell_count > data.scene_model.budgets.max_visible_instances) throw new Error("Scene instance budget exceeded");
  const contexts = data.scene_model.cellular?.contexts;
  const expectedContexts = ["beta", "alpha", "delta", "pp", "acinar", "adipocyte", "immune", "vessel"];
  if (!Array.isArray(contexts) || contexts.length !== expectedContexts.length || expectedContexts.some((id) => !contexts.some((entry) => entry.id === id))) {
    throw new Error("Biological descendant context profiles are incomplete");
  }
  if (!Array.isArray(data.scene_model.detail_bindings) || data.scene_model.detail_bindings.length !== expectedContexts.length * 2 + 1) {
    throw new Error("Biological descendant bindings are incomplete");
  }
  const library = data.scene_model.molecular_library;
  if (library?.schema !== "sema.molecular-structure-library/v1" || library.entries?.length !== 10 || Object.keys(library.bindings ?? {}).length !== 10) {
    throw new Error("Source-bound molecular structure library is incomplete");
  }
  if (library.entries.some((entry) => entry.sha256?.length !== 64 || entry.source?.sha256?.length !== 64 || entry.bytes < 1)) {
    throw new Error("Source-bound molecular structure provenance is incomplete");
  }
  const measured = data.measurement_sources;
  if (!Array.isArray(measured) || measured.length < 1 || measured.some((source) => source.fidelity !== "measured" || !source.license || !source.deep_zoom_url)) {
    throw new Error("Measured anatomy provenance is absent or incomplete");
  }
}

function recordBounded(samples, value, maximum) {
  samples.push(value);
  if (samples.length > maximum) samples.splice(0, samples.length - maximum);
}

function primitiveBinding(object, primitiveIndex, instanceId = 0) {
  const kind = object.userData.kind;
  const source = state.activeMolecularModel?.structure;
  const atomIndex = object.userData.atomMap?.[instanceId] ?? instanceId;
  const composition = state.data ? compositionProfile() : null;
  const binding = state.model?.detail_bindings?.find((entry) => (
    entry.parent_scale === "cellular"
    && entry.parent_selector === `context=${state.contextId};kind=${kind}`
  ));
  let canonicalEntityId;
  let evidenceId;
  let fidelity;
  if (["source-atom", "atomic-neighborhood", "protein-atom"].includes(kind)) {
    canonicalEntityId = `${source?.entry.key ?? state.model?.molecular.entity_id ?? "MOLECULAR:UNKNOWN"}:ATOM:${atomIndex}`;
    evidenceId = source?.entry.source.sha256 ?? state.model?.molecular.source_sha256;
    fidelity = source?.entry.fidelity ?? state.model?.molecular.fidelity ?? "unknown";
  } else if (["source-chain", "source-surface"].includes(kind)) {
    const chain = source?.traces[object.userData.chainIndex]?.chain_id ?? "assembly";
    canonicalEntityId = `${source?.entry.key ?? "MOLECULAR:UNKNOWN"}:${kind === "source-chain" ? `CHAIN:${chain}` : "SURFACE"}`;
    evidenceId = source?.entry.source.sha256;
    fidelity = source?.entry.fidelity ?? "unknown";
  } else if (kind === "tissue-cell" || kind === "vessel") {
    canonicalEntityId = `TISSUE:${state.data?.scenario_id ?? "UNKNOWN"}:${kind === "tissue-cell" ? "CELL" : "VESSEL"}:${instanceId}`;
    evidenceId = state.data?.source.result_sha256;
    fidelity = "modeled_unvalidated";
  } else {
    canonicalEntityId = `${state.model?.cellular.entity_id ?? "CELL:UNKNOWN"}:${state.contextId}:${kind}:${instanceId}`;
    evidenceId = binding?.evidence_ids?.[0] ?? composition?.evidence;
    fidelity = "modeled_unvalidated";
  }
  if (typeof evidenceId !== "string" || evidenceId.length !== 64) evidenceId = state.data?.source.result_sha256;
  const frameHash = state.data?.source.frames_sha256;
  const sourceStep = state.data?.frames?.[state.frameIndex]?.step;
  const semanticId = `${canonicalEntityId}:${kind}`;
  const valid = frameHash?.length === 64 && Number.isInteger(sourceStep)
    && typeof canonicalEntityId === "string" && !canonicalEntityId.includes("UNKNOWN")
    && typeof evidenceId === "string" && evidenceId.length === 64
    && [state.sema.status?.equation_id, fidelity]
      .every((value) => typeof value === "string" && value.length > 0 && value !== "unknown");
  return {
    layer_id: state.currentScale ?? "unknown",
    primitive_id: `${state.currentScale ?? "unknown"}:${kind}:${primitiveIndex}`,
    semantic_id: semanticId,
    canonical_entity_id: canonicalEntityId,
    equation_id: state.sema.status?.equation_id ?? "unknown",
    evidence_id: evidenceId ?? "unknown",
    source_frame: state.frameIndex,
    fidelity,
    visible: true,
    roundtrip_pass: valid,
  };
}

function visiblePrimitiveBindings() {
  if (!state.renderer || !state.currentScale) return [];
  const bindings = [];
  for (const object of currentPickables()) {
    const count = object.isInstancedMesh ? object.count : 1;
    for (let instanceId = 0; instanceId < count; instanceId += 1) {
      const candidate = primitiveBinding(object, bindings.length, instanceId);
      const roundtrip = primitiveBinding(object, bindings.length, instanceId);
      candidate.roundtrip_pass = candidate.roundtrip_pass
        && candidate.semantic_id === roundtrip.semantic_id
        && candidate.canonical_entity_id === roundtrip.canonical_entity_id;
      bindings.push(candidate);
    }
  }
  return bindings;
}

function recordPickedBinding(hit) {
  if (!hit) return;
  const pickables = currentPickables();
  const primitiveIndex = Math.max(0, pickables.indexOf(hit.object));
  recordBounded(
    state.phase10.pickedBindings,
    { ...primitiveBinding(hit.object, primitiveIndex, hit.instanceId ?? 0), timestamp_ms: performance.now() },
    PHASE10_SAMPLE_LIMITS.picks,
  );
}

function rendererResources() {
  if (!state.renderer || !state.scene) return { allocated_bytes: 0, resource_count: 0, visible_instances: 0 };
  const buffers = new Set();
  let allocatedBytes = 0;
  state.scene.traverse((object) => {
    const geometry = object.geometry;
    if (geometry) {
      for (const attribute of Object.values(geometry.attributes) as THREE.BufferAttribute[]) {
        const buffer = attribute.array?.buffer;
        if (buffer && !buffers.has(buffer)) {
          buffers.add(buffer);
          allocatedBytes += buffer.byteLength;
        }
      }
      const indexBuffer = geometry.index?.array?.buffer;
      if (indexBuffer && !buffers.has(indexBuffer)) {
        buffers.add(indexBuffer);
        allocatedBytes += indexBuffer.byteLength;
      }
    }
    for (const attribute of [object.instanceMatrix, object.instanceColor]) {
      const buffer = attribute?.array?.buffer;
      if (buffer && !buffers.has(buffer)) {
        buffers.add(buffer);
        allocatedBytes += buffer.byteLength;
      }
    }
  });
  const info = state.renderer.info;
  const visibleInstances = currentPickables().reduce((total, object) => total + (object.isInstancedMesh ? object.count : 1), 0);
  return {
    allocated_bytes: allocatedBytes,
    resource_count: info.memory.geometries + info.memory.textures + (info.programs?.length ?? 0),
    visible_instances: visibleInstances,
  };
}

function webglIdentity() {
  if (!state.renderer) return null;
  const context = state.renderer.getContext();
  const debug = context.getExtension("WEBGL_debug_renderer_info");
  return {
    version: context.getParameter(context.VERSION),
    shading_language_version: context.getParameter(context.SHADING_LANGUAGE_VERSION),
    vendor: debug ? context.getParameter(debug.UNMASKED_VENDOR_WEBGL) : context.getParameter(context.VENDOR),
    renderer: debug ? context.getParameter(debug.UNMASKED_RENDERER_WEBGL) : context.getParameter(context.RENDERER),
    max_texture_size: context.getParameter(context.MAX_TEXTURE_SIZE),
    max_renderbuffer_size: context.getParameter(context.MAX_RENDERBUFFER_SIZE),
  };
}

function phase10Snapshot() {
  const resources = rendererResources();
  const unsupportedLayers = ["quantum", "molecular", "cellular", "tissue"].map((layerId) => ({
    layer_id: layerId,
    canonical_entity_id: "unknown",
    fidelity: "unknown",
    result: "unknown",
  }));
  return {
    schema: "sema.phase10-render-surface/v1",
    profile_id: PHASE10_PROFILE_ID,
    ready: Boolean(state.data && (state.renderer || document.body.dataset.phase10Viewer === "disabled")),
    viewer_enabled: Boolean(state.renderer),
    scene: {
      sha256: state.phase10.sceneSha256,
      canonical_sha256: state.phase10.canonicalSha256,
      scientific_result_sha256: state.data?.source.result_sha256 ?? "",
    },
    profile: {
      scale_id: state.currentScale,
      fov_value: state.fovValue,
      preset: state.currentScale ? SCALE_PRESETS[state.currentScale] : null,
      transitioning: Boolean(state.fovTween),
    },
    frame_samples: structuredClone(state.phase10.frameSamples),
    frame_counts: { ...state.phase10.frameCounts },
    fps_samples: structuredClone(state.phase10.fpsSamples),
    input_timestamps: [...state.phase10.inputTimestamps],
    canonical_updates: structuredClone(state.phase10.semaUpdates),
    pick_samples_ms: Array.from(state.pickSamples.subarray(0, state.pickCount)),
    picked_bindings: structuredClone(state.phase10.pickedBindings),
    visible_primitives: visiblePrimitiveBindings(),
    gpu: {
      ...resources,
      renderer: webglIdentity(),
      samples: structuredClone(state.phase10.gpuSamples),
      render: state.renderer ? structuredClone(state.renderer.info.render) : null,
      maximum_visible_instances: state.model?.budgets.max_visible_instances ?? 0,
    },
    dropped_frames: state.droppedFrames,
    context_loss: structuredClone(state.phase10.contextLoss),
    external_reference: state.data ? {
      ...structuredClone(state.data.measurement_sources[0]),
      role: "external_reference_evidence",
      geometry_input: false,
    } : null,
    modeled_layers: ["cellular", "tissue"].map((layer_id) => ({ layer_id, scientific_validated: false })),
    unsupported_layers: unsupportedLayers,
  };
}

function installPhase10Surface() {
  const phase10Window = window as typeof window & { __SEMA_PHASE10__?: { read: () => object } };
  if (phase10Window.__SEMA_PHASE10__) return;
  Object.defineProperty(phase10Window, "__SEMA_PHASE10__", {
    configurable: false,
    enumerable: false,
    writable: false,
    value: Object.freeze({ read: () => structuredClone(phase10Snapshot()) }),
  });
}

async function prepareModel(model) {
  const tissue = model.tissue;
  const cellular = model.cellular;
  const molecular = model.molecular;
  const entries = {
    tissuePositions: tissue.positions,
    tissueTypes: tissue.type_indices,
    tissueRadii: tissue.radii_um,
    tissueParents: tissue.parent_islets,
    tissueStates: tissue.state_parameters,
    isletCenters: tissue.islet_centers,
    vesselEdges: tissue.vessel_edges,
    vesselRadii: tissue.vessel_radii_um,
    matrixEdges: tissue.matrix_edges,
    granules: cellular.granules,
    granuleStates: cellular.granule_states,
    mitochondria: cellular.mitochondria,
    receptors: cellular.receptors,
    proteins: cellular.proteins,
    cytoskeleton: cellular.cytoskeleton_edges,
    proteinPositions: molecular.positions_angstrom,
    atomicNumbers: molecular.atomic_numbers,
    proteinBonds: molecular.bonds,
  };
  const decoded = {};
  await Promise.all(Object.entries(entries).map(async ([name, record]) => { decoded[name] = await decodeArray(record); }));
  return decoded;
}

function contextProfile(contextId = state.focus.contextId) {
  const profile = state.model.cellular.contexts.find((entry) => entry.id === contextId);
  if (!profile) throw new Error(`No biological context profile exists for ${contextId}`);
  return profile;
}

function compositionProfile(contextId = state.focus.contextId) {
  const profile = state.data.composition_profiles[contextId];
  if (!profile) throw new Error(`No composition evidence exists for ${contextId}`);
  return profile;
}

function makeMaterial(parameters, baseOpacity = parameters.opacity ?? 1) {
  const material = new THREE.MeshPhysicalMaterial({ transparent: true, dithering: true, envMapIntensity: 0.82, ...parameters });
  material.userData.baseOpacity = baseOpacity;
  material.userData.baseDepthWrite = parameters.depthWrite ?? baseOpacity >= 0.99;
  material.forceSinglePass = true;
  material.opacity = baseOpacity;
  return material;
}

function liftVertexColors(material, amount) {
  const previousCompile = material.onBeforeCompile;
  const previousKey = material.customProgramCacheKey();
  material.onBeforeCompile = (shader) => {
    previousCompile.call(material, shader);
    shader.fragmentShader = shader.fragmentShader.replace(
      "#include <opaque_fragment>",
      `#ifdef USE_INSTANCING_COLOR\noutgoingLight = mix(outgoingLight, vColor, ${amount.toFixed(3)});\n#else\noutgoingLight = mix(outgoingLight, diffuseColor.rgb, ${amount.toFixed(3)});\n#endif\n#include <opaque_fragment>`,
    );
  };
  material.customProgramCacheKey = () => `${previousKey}-sema-color-lift-${amount}`;
  return material;
}

function installGpuDynamics(geometry, material, states, amplitude, types = new Float32Array(states.length / 4), kind = "all", populationScoped = false) {
  geometry.setAttribute("instanceState", new THREE.InstancedBufferAttribute(states, 4));
  geometry.setAttribute("instanceType", new THREE.InstancedBufferAttribute(types, 1));
  const uniforms = {
    simulationTime: { value: 0 },
    scenarioVector: { value: new THREE.Vector4(0.4, 0.96, 0.05, 0.55) },
    couplingVector: { value: new THREE.Vector4(1, 1, 1, 0) },
    motionEnabled: { value: 1 },
    editMotion: { value: new THREE.Vector4(1, 1, 1, 0) },
    editTargetType: { value: -1 },
    editTargetPoint: { value: new THREE.Vector3() },
  };
  const previousCompile = material.onBeforeCompile;
  const previousKey = material.customProgramCacheKey();
  material.onBeforeCompile = (shader) => {
    previousCompile.call(material, shader);
    Object.assign(shader.uniforms, uniforms);
    shader.vertexShader = shader.vertexShader
      .replace(
        "#include <common>",
        "#include <common>\nattribute vec4 instanceState; attribute float instanceType; uniform float simulationTime; uniform vec4 scenarioVector; uniform vec4 couplingVector; uniform float motionEnabled; uniform vec4 editMotion; uniform float editTargetType; uniform vec3 editTargetPoint;",
      )
      .replace(
        "#include <begin_vertex>",
        `#include <begin_vertex>
         float typeMatch = 1.0 - step(0.5, abs(instanceType - editTargetType));
         typeMatch = max(typeMatch, 1.0 - step(-0.5, editTargetType));
         float response = couplingVector.z * clamp(scenarioVector.x * scenarioVector.y * scenarioVector.w - scenarioVector.z * instanceState.z, -1.0, 1.0);
         float phase = simulationTime * mix(1.0, editMotion.x, typeMatch) * (0.72 + instanceState.y) + instanceState.x * 6.2831853;
         float immune = step(5.5, instanceType);
         float beta = 1.0 - step(0.5, abs(instanceType));
         float stressScale = (1.0 + immune * scenarioVector.z * 0.22 - beta * scenarioVector.z * 0.08) * mix(0.94, 1.0, beta * couplingVector.z + (1.0 - beta));
         transformed *= stressScale * mix(1.0, editMotion.z, typeMatch) * (1.0 + ${amplitude.toFixed(4)} * 0.3 * motionEnabled * couplingVector.z * sin(phase + response));`,
      )
      .replace(
        "#include <project_vertex>",
        `vec4 mvPosition = vec4(transformed, 1.0);
         #ifdef USE_INSTANCING
           mvPosition = instanceMatrix * mvPosition;
           vec3 home = instanceMatrix[3].xyz;
           vec3 targetDirection = normalize(editTargetPoint - home + vec3(0.000001));
           vec3 radialDirection = normalize(home + vec3(0.000001));
           vec3 tangentDirection = normalize(cross(radialDirection, vec3(0.37, 0.71, 0.29)) + vec3(0.000001));
           vec3 oscillation = vec3(sin(phase), cos(phase * 0.79 + instanceState.z), sin(phase * 1.17 + instanceState.w));
           float interactionActivity = clamp(0.28 + couplingVector.y * 0.5 + couplingVector.z * 2.0 + scenarioVector.z * 0.3, 0.2, 1.6);
           float membraneBound = ${kind === "receptor" ? "1.0" : "0.0"};
           vec3 constrainedOscillation = mix(oscillation, oscillation - radialDirection * dot(oscillation, radialDirection), membraneBound);
           vec3 constrainedTarget = mix(targetDirection, targetDirection - radialDirection * dot(targetDirection, radialDirection), membraneBound);
           vec3 interactionMotion = tangentDirection * cos(phase * 0.61 + length(home) * 0.19) - radialDirection * (1.0 - membraneBound) * sin(phase * 0.43 + instanceState.x * 3.0) * 0.42;
           float migration = typeMatch * editMotion.w * (0.55 + 0.45 * sin(phase * 0.37));
           mvPosition.xyz += motionEnabled * ${amplitude.toFixed(4)} * mix(1.0, editMotion.y, typeMatch) * ((0.72 + immune * scenarioVector.z * 2.2) * constrainedOscillation + interactionActivity * interactionMotion + 5.0 * migration * constrainedTarget);
         #endif
         mvPosition = modelViewMatrix * mvPosition;
         gl_Position = projectionMatrix * mvPosition;`,
      );
  };
  material.customProgramCacheKey = () => `${previousKey}-sema-gpu-live-dynamics-${amplitude}-${kind}`;
  state.dynamicUniforms.push({ uniforms, kind, populationScoped });
}

function setCylinder(mesh, index, start, end, radius) {
  workA.subVectors(end, start);
  const length = workA.length();
  dummy.position.copy(start).addScaledVector(workA, 0.5);
  workQuaternion.setFromUnitVectors(yAxis, workA.multiplyScalar(1 / Math.max(length, 1e-9)));
  dummy.quaternion.copy(workQuaternion);
  dummy.scale.set(radius, length, radius);
  dummy.updateMatrix();
  mesh.setMatrixAt(index, dummy.matrix);
}

function vectorAt(values, index, scale = 1) {
  const offset = index * 3;
  return new THREE.Vector3(values[offset] * scale, values[offset + 1] * scale, values[offset + 2] * scale);
}

function stabilizeRenderableBounds(group) {
  group.traverse((object) => {
    if (object.isObject3D) object.frustumCulled = false;
  });
}

function registerGroup(id, group, pickables) {
  group.userData.opacity = 0;
  group.userData.targetOpacity = id === state.currentScale ? 1 : 0;
  group.visible = true;
  stabilizeRenderableBounds(group);
  state.groups.set(id, group);
  state.pickables.set(id, pickables);
  state.scene.add(group);
}

function biconcaveDiscGeometry(rings = 10, segments = 28) {
  const positions = [];
  const indices = [];
  for (let side = 0; side < 2; side += 1) {
    const sign = side === 0 ? 1 : -1;
    for (let ring = 0; ring <= rings; ring += 1) {
      const radius = ring / rings;
      const radiusSquared = radius * radius;
      const height = sign * 0.5 * Math.sqrt(Math.max(0, 1 - radiusSquared))
        * (0.81 + 7.83 * radiusSquared - 4.39 * radiusSquared * radiusSquared) / 3.91;
      for (let segment = 0; segment < segments; segment += 1) {
        const angle = segment / segments * Math.PI * 2;
        positions.push(Math.cos(angle) * radius, Math.sin(angle) * radius, height);
      }
    }
    const sideOffset = side * (rings + 1) * segments;
    for (let ring = 0; ring < rings; ring += 1) {
      for (let segment = 0; segment < segments; segment += 1) {
        const next = (segment + 1) % segments;
        const a = sideOffset + ring * segments + segment;
        const b = sideOffset + ring * segments + next;
        const c = sideOffset + (ring + 1) * segments + segment;
        const d = sideOffset + (ring + 1) * segments + next;
        if (side === 0) indices.push(a, c, b, b, c, d);
        else indices.push(a, b, c, b, d, c);
      }
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.Float32BufferAttribute(positions, 3));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}

function createTissue() {
  const group = new THREE.Group();
  group.name = "tissue";
  const decoded = state.decoded;
  const tissue = state.model.tissue;
  const cellCount = tissue.cell_count;
  const cellGeometry = new THREE.SphereGeometry(1, 18, 12);
  const cellMaterial = liftVertexColors(makeMaterial({
    color: 0xdce6e5,
    emissive: 0x142b32,
    emissiveIntensity: 0.2,
    roughness: 0.58,
    clearcoat: 0.14,
    vertexColors: true,
    opacity: 0.82,
    transparent: false,
    alphaHash: true,
    alphaToCoverage: true,
    depthWrite: true,
  }, 0.82), 0.94);
  installGpuDynamics(cellGeometry, cellMaterial, decoded.tissueStates, 0.11, decoded.tissueTypes, "tissue-cell", true);
  cellMaterial.clippingPlanes = [state.clippingPlane];
  const cells = new THREE.InstancedMesh(cellGeometry, cellMaterial, cellCount);
  cells.name = "composition-resolved-tissue-cells";
  cells.userData.kind = "tissue-cell";
  cells.frustumCulled = false;
  const colors = tissue.cell_types.map((entry) => new THREE.Color(entry.color));
  const morphologies = tissue.cell_types.map((type) => (
    state.model.cellular.contexts.find((context) => context.id === type.id)?.shape ?? [1, 1, 1]
  ));
  const cargoGeometry = new THREE.IcosahedronGeometry(1, 1);
  const cargoMaterial = liftVertexColors(makeMaterial({
    color: 0xffffff,
    emissive: 0x4b3218,
    emissiveIntensity: 0.38,
    roughness: 0.34,
    vertexColors: true,
    opacity: 0.96,
    transparent: false,
    alphaHash: true,
    alphaToCoverage: true,
    depthWrite: true,
  }, 0.96), 0.92);
  cargoMaterial.clippingPlanes = [state.clippingPlane];
  const cargo = new THREE.InstancedMesh(cargoGeometry, cargoMaterial, cellCount);
  cargo.name = "composition-signatures";
  const cargoColors = [0xf0c46b, 0xef806c, 0xc39be8, 0xa4d675, 0xe0b386, 0xf2d8a0, 0xa8d6ca, 0xd68498];
  for (let index = 0; index < cellCount; index += 1) {
    const typeIndex = decoded.tissueTypes[index];
    const morphology = morphologies[typeIndex] ?? [1, 1, 1];
    const radius = decoded.tissueRadii[index] / 50;
    dummy.position.copy(vectorAt(decoded.tissuePositions, index, 1 / 50));
    dummy.scale.set(radius * morphology[0], radius * morphology[1], radius * morphology[2]);
    dummy.quaternion.setFromEuler(new THREE.Euler(index * 0.07, index * 0.11, index * 0.03));
    dummy.updateMatrix();
    cells.setMatrixAt(index, dummy.matrix);
    cells.setColorAt(index, colors[typeIndex]);
    dummy.position.add(new THREE.Vector3(
      Math.sin(index * 1.71) * radius * 0.42,
      Math.cos(index * 1.13) * radius * 0.34,
      Math.sin(index * 0.83) * radius * 0.38,
    ));
    const cargoScale = radius * ([0.2, 0.16, 0.13, 0.1, 0.08, 0.06, 0.08, 0.07][typeIndex] ?? 0.08);
    dummy.scale.setScalar(cargoScale);
    dummy.updateMatrix();
    cargo.setMatrixAt(index, dummy.matrix);
    cargo.setColorAt(index, new THREE.Color(cargoColors[typeIndex] ?? 0xb8c7ca));
  }
  cells.instanceMatrix.needsUpdate = true;
  cells.instanceColor.needsUpdate = true;
  cargo.instanceMatrix.needsUpdate = true;
  cargo.instanceColor.needsUpdate = true;
  group.add(cells, cargo);
  const shellGeometries = [
    new THREE.DodecahedronGeometry(1, 1),
    new THREE.IcosahedronGeometry(1, 1),
    new THREE.OctahedronGeometry(1, 1),
    new THREE.TetrahedronGeometry(1, 1),
    new THREE.ConeGeometry(0.92, 1.8, 8),
    new THREE.SphereGeometry(1, 12, 7),
    new THREE.IcosahedronGeometry(1, 0),
    new THREE.CapsuleGeometry(0.7, 0.7, 5, 9),
  ];
  const compositionShells = [];
  for (let typeIndex = 0; typeIndex < tissue.cell_types.length; typeIndex += 1) {
    const indices = [];
    for (let index = 0; index < cellCount; index += 1) if (decoded.tissueTypes[index] === typeIndex) indices.push(index);
    const shellMaterial = new THREE.MeshBasicMaterial({
      color: colors[typeIndex],
      transparent: true,
      opacity: 0.42,
      wireframe: true,
      depthWrite: false,
      clippingPlanes: [state.clippingPlane],
    });
    shellMaterial.userData.baseOpacity = 0.42;
    shellMaterial.userData.baseDepthWrite = false;
    const shell = new THREE.InstancedMesh(shellGeometries[typeIndex], shellMaterial, indices.length);
    shell.name = `${tissue.cell_types[typeIndex].id}-composition-shells`;
    shell.userData.typeIndex = typeIndex;
    shell.userData.cellMap = indices;
    for (let instance = 0; instance < indices.length; instance += 1) {
      const index = indices[instance];
      const radius = decoded.tissueRadii[index] / 50;
      const morphology = morphologies[typeIndex];
      dummy.position.copy(vectorAt(decoded.tissuePositions, index, 1 / 50));
      dummy.scale.set(radius * morphology[0] * 1.04, radius * morphology[1] * 1.04, radius * morphology[2] * 1.04);
      dummy.quaternion.setFromEuler(new THREE.Euler(index * 0.07, index * 0.11, index * 0.03));
      dummy.updateMatrix();
      shell.setMatrixAt(instance, dummy.matrix);
    }
    shell.instanceMatrix.needsUpdate = true;
    compositionShells.push(shell);
    group.add(shell);
  }

  const nucleusGeometry = new THREE.SphereGeometry(1, 12, 9);
  const nucleusMaterial = makeMaterial({ color: 0x7d5aa8, emissive: 0x251833, emissiveIntensity: 0.2, roughness: 0.52, opacity: 0.78, transparent: false, alphaHash: true, alphaToCoverage: true, depthWrite: true }, 0.78);
  installGpuDynamics(nucleusGeometry, nucleusMaterial, decoded.tissueStates, 0.11, decoded.tissueTypes, "tissue-cell", true);
  nucleusMaterial.clippingPlanes = [state.clippingPlane];
  const nuclei = new THREE.InstancedMesh(nucleusGeometry, nucleusMaterial, cellCount);
  nuclei.name = "cell-nuclei";
  for (let index = 0; index < cellCount; index += 1) {
    dummy.position.copy(vectorAt(decoded.tissuePositions, index, 1 / 50));
    const radius = decoded.tissueRadii[index] / 50;
    dummy.scale.set(radius * 0.34, radius * 0.26, radius * 0.3);
    dummy.quaternion.setFromEuler(new THREE.Euler(index * 0.13, index * 0.07, 0));
    dummy.updateMatrix();
    nuclei.setMatrixAt(index, dummy.matrix);
  }
  nuclei.instanceMatrix.needsUpdate = true;
  group.add(nuclei);

  const vesselCount = decoded.vesselRadii.length;
  const vesselStates = new Float32Array(vesselCount * 4);
  for (let index = 0; index < vesselCount; index += 1) {
    vesselStates[index * 4] = (index * 0.61803398875) % 1;
    vesselStates[index * 4 + 1] = 0.35 + (index % 7) * 0.04;
  }
  const vascularLayer = new THREE.Group();
  vascularLayer.name = "vascular-wall-lumen-blood";
  const wallGeometry = new THREE.CylinderGeometry(1, 1, 1, 14, 1, true);
  const wallMaterial = makeMaterial({ color: 0xe88799, emissive: 0x431522, emissiveIntensity: 0.18, roughness: 0.45, transmission: 0.08, opacity: 0.68, transparent: false, alphaHash: true, alphaToCoverage: true, depthWrite: true }, 0.68);
  installGpuDynamics(wallGeometry, wallMaterial, vesselStates, 0.035, undefined, "vessel");
  wallMaterial.clippingPlanes = [state.clippingPlane];
  const vesselWalls = new THREE.InstancedMesh(wallGeometry, wallMaterial, vesselCount);
  vesselWalls.name = "endothelial-vessel-walls";
  vesselWalls.userData.kind = "vessel";
  const lumenGeometry = new THREE.CylinderGeometry(1, 1, 1, 10, 1, false);
  const lumenMaterial = makeMaterial({ color: 0x6f172d, emissive: 0x26040e, emissiveIntensity: 0.3, roughness: 0.25, clearcoat: 0.28, opacity: 0.98, transparent: false, alphaHash: true, alphaToCoverage: true, depthWrite: true }, 0.98);
  installGpuDynamics(lumenGeometry, lumenMaterial, vesselStates.slice(), 0.035, undefined, "vessel");
  lumenMaterial.clippingPlanes = [state.clippingPlane];
  const vesselLumens = new THREE.InstancedMesh(lumenGeometry, lumenMaterial, vesselCount);
  vesselLumens.name = "blood-filled-lumens";
  vesselLumens.userData.kind = "vessel";
  const erythrocytes = new THREE.InstancedMesh(
    biconcaveDiscGeometry(7, 18),
    makeMaterial({ color: 0xcd4358, emissive: 0x3f0814, emissiveIntensity: 0.24, roughness: 0.64, opacity: 0.92, transparent: false, alphaHash: true, alphaToCoverage: true, depthWrite: true }, 0.92),
    vesselCount * 2,
  );
  erythrocytes.name = "erythrocytes";
  const vesselJunctions = new Map();
  for (let index = 0; index < vesselCount; index += 1) {
    const offset = index * 6;
    const start = new THREE.Vector3(decoded.vesselEdges[offset], decoded.vesselEdges[offset + 1], decoded.vesselEdges[offset + 2]).multiplyScalar(1 / 50);
    const end = new THREE.Vector3(decoded.vesselEdges[offset + 3], decoded.vesselEdges[offset + 4], decoded.vesselEdges[offset + 5]).multiplyScalar(1 / 50);
    const vesselRadius = decoded.vesselRadii[index] / 50;
    for (const point of [start, end]) {
      const key = `${point.x.toFixed(5)},${point.y.toFixed(5)},${point.z.toFixed(5)}`;
      const previous = vesselJunctions.get(key);
      if (!previous || vesselRadius > previous.radius) vesselJunctions.set(key, { point: point.clone(), radius: vesselRadius });
    }
    setCylinder(vesselWalls, index, start, end, vesselRadius * 1.34);
    setCylinder(vesselLumens, index, start, end, vesselRadius * 0.82);
    workA.subVectors(end, start);
    workQuaternion.setFromUnitVectors(zAxis, workA.clone().normalize());
    for (let particle = 0; particle < 2; particle += 1) {
      dummy.position.copy(start).lerp(end, 0.3 + particle * 0.4);
      dummy.quaternion.copy(workQuaternion);
      dummy.scale.setScalar(vesselRadius * 0.68);
      dummy.updateMatrix();
      erythrocytes.setMatrixAt(index * 2 + particle, dummy.matrix);
    }
  }
  const wallJunctions = new THREE.InstancedMesh(new THREE.SphereGeometry(1, 12, 8), wallMaterial, vesselJunctions.size);
  const lumenJunctions = new THREE.InstancedMesh(new THREE.SphereGeometry(1, 10, 7), lumenMaterial, vesselJunctions.size);
  let junctionIndex = 0;
  for (const junction of vesselJunctions.values()) {
    dummy.position.copy(junction.point);
    dummy.quaternion.identity();
    dummy.scale.setScalar(junction.radius * 1.34);
    dummy.updateMatrix();
    wallJunctions.setMatrixAt(junctionIndex, dummy.matrix);
    dummy.scale.setScalar(junction.radius * 0.82);
    dummy.updateMatrix();
    lumenJunctions.setMatrixAt(junctionIndex, dummy.matrix);
    junctionIndex += 1;
  }
  wallJunctions.instanceMatrix.needsUpdate = true;
  lumenJunctions.instanceMatrix.needsUpdate = true;
  vesselWalls.instanceMatrix.needsUpdate = true;
  vesselLumens.instanceMatrix.needsUpdate = true;
  erythrocytes.instanceMatrix.needsUpdate = true;
  vascularLayer.add(vesselWalls, wallJunctions, vesselLumens, lumenJunctions, erythrocytes);
  Object.assign(vascularLayer.userData, { walls: vesselWalls, lumens: vesselLumens, erythrocytes });
  group.add(vascularLayer);

  const matrixPositions = new Float32Array(decoded.matrixEdges.length);
  for (let index = 0; index < matrixPositions.length; index += 1) matrixPositions[index] = decoded.matrixEdges[index] / 50;
  const matrixGeometry = new THREE.BufferGeometry();
  matrixGeometry.setAttribute("position", new THREE.BufferAttribute(matrixPositions, 3));
  const matrixMaterial = new THREE.LineBasicMaterial({ color: 0xe6a9c0, transparent: true, opacity: 0.17 });
  matrixMaterial.userData.baseOpacity = 0.17;
  matrixMaterial.userData.baseDepthWrite = false;
  matrixMaterial.clippingPlanes = [state.clippingPlane];
  group.add(new THREE.LineSegments(matrixGeometry, matrixMaterial));

  const boundaryMaterial = makeMaterial({ color: 0xba6d9d, roughness: 0.6, wireframe: true, opacity: 0.08, depthWrite: false }, 0.08);
  const boundary = new THREE.Mesh(new THREE.SphereGeometry(1, 32, 18), boundaryMaterial);
  boundary.scale.set(10, 6.8, 10);
  group.add(boundary);
  for (let index = 0; index < tissue.islet_count; index += 1) {
    const islet = new THREE.Mesh(
      new THREE.SphereGeometry(1.5, 20, 12),
      makeMaterial({ color: 0x6fced0, wireframe: true, opacity: 0.1, depthWrite: false }, 0.1),
    );
    islet.position.copy(vectorAt(decoded.isletCenters, index, 1 / 50));
    group.add(islet);
  }
  group.userData.cells = cells;
  group.userData.cargo = cargo;
  group.userData.nuclei = nuclei;
  group.userData.compositionShells = compositionShells;
  group.userData.vessels = vascularLayer;
  group.userData.cellCount = cellCount;
  registerGroup("tissue", group, [cells, vesselWalls, vesselLumens]);
}

function instancedObjects(geometry, material, positions, scale, kind, states = null) {
  const count = positions.length / 3;
  const dynamicStates = states ?? new Float32Array(count * 4);
  if (!states) {
    for (let index = 0; index < count; index += 1) {
      dynamicStates[index * 4] = (index * 0.61803398875) % 1;
      dynamicStates[index * 4 + 1] = 0.25 + (index % 13) * 0.035;
      dynamicStates[index * 4 + 2] = (index % 5) / 5;
    }
  }
  const amplitude = kind === "granule" ? 0.34 : kind === "receptor" ? 0.12 : 0.24;
  installGpuDynamics(geometry, material, dynamicStates, amplitude, undefined, kind);
  const mesh = new THREE.InstancedMesh(geometry, material, count);
  mesh.userData.kind = kind;
  mesh.frustumCulled = false;
  for (let index = 0; index < count; index += 1) {
    dummy.position.copy(vectorAt(positions, index));
    dummy.scale.setScalar(scale);
    dummy.quaternion.setFromEuler(new THREE.Euler(index * 0.31, index * 0.17, index * 0.11));
    dummy.updateMatrix();
    mesh.setMatrixAt(index, dummy.matrix);
  }
  mesh.instanceMatrix.needsUpdate = true;
  return mesh;
}

function createCellular() {
  const group = new THREE.Group();
  group.name = "cellular";
  const membrane = new THREE.Mesh(
    new THREE.SphereGeometry(1, 48, 32),
    makeMaterial({ color: 0x72ccd0, roughness: 0.28, transmission: 0.18, thickness: 0.8, opacity: 0.3, depthWrite: false, side: THREE.DoubleSide }, 0.3),
  );
  const nucleus = new THREE.Mesh(
    new THREE.SphereGeometry(1, 36, 24),
    makeMaterial({ color: 0x704b94, roughness: 0.42, clearcoat: 0.2, opacity: 0.88 }, 0.88),
  );
  membrane.userData.kind = "membrane";
  const innerMembrane = new THREE.Mesh(
    new THREE.SphereGeometry(0.982, 48, 32),
    makeMaterial({ color: 0xa6e3df, roughness: 0.34, transmission: 0.12, opacity: 0.22, depthWrite: false, side: THREE.BackSide }, 0.22),
  );
  const lipidHeads = new THREE.InstancedMesh(
    new THREE.SphereGeometry(1, 7, 5),
    makeMaterial({ color: 0xb9e6df, roughness: 0.5, opacity: 0.55, depthWrite: false }, 0.55),
    384,
  );
  for (let index = 0; index < lipidHeads.count; index += 1) {
    const vertical = 1 - 2 * (index + 0.5) / lipidHeads.count;
    const radial = Math.sqrt(1 - vertical * vertical);
    const angle = index * 2.399963;
    dummy.position.set(Math.cos(angle) * radial, vertical, Math.sin(angle) * radial).multiplyScalar(0.992);
    dummy.scale.setScalar(0.018);
    dummy.quaternion.identity();
    dummy.updateMatrix();
    lipidHeads.setMatrixAt(index, dummy.matrix);
  }
  lipidHeads.instanceMatrix.needsUpdate = true;
  membrane.add(innerMembrane, lipidHeads);
  nucleus.userData.kind = "nucleus";
  const chromatin = new THREE.Group();
  for (let strand = 0; strand < 4; strand += 1) {
    const points = [];
    for (let index = 0; index < 28; index += 1) {
      const ratio = index / 27;
      const angle = ratio * Math.PI * (5 + strand * 0.7) + strand;
      points.push(new THREE.Vector3(Math.cos(angle) * (0.22 + 0.46 * ratio), ratio * 1.5 - 0.75, Math.sin(angle) * (0.34 + 0.24 * ratio)));
    }
    chromatin.add(new THREE.Mesh(
      new THREE.TubeGeometry(new THREE.CatmullRomCurve3(points), 84, 0.018, 6, false),
      makeMaterial({ color: strand % 2 ? 0xc08ad0 : 0x7e65b4, emissive: 0x241533, emissiveIntensity: 0.16, roughness: 0.55 }, 1),
    ));
  }
  nucleus.add(chromatin);
  group.add(membrane, nucleus);
  const states = new Float32Array((state.decoded.granules.length / 3) * 4);
  for (let index = 0; index < states.length; index += 4) {
    states[index] = ((index / 4) * 0.61803398875) % 1;
    states[index + 1] = 0.2 + ((index / 4) % 11) / 20;
    states[index + 2] = state.decoded.granuleStates[index / 4] / 3;
    states[index + 3] = 0.5;
  }
  const granules = instancedObjects(
    new THREE.SphereGeometry(1, 12, 9),
    makeMaterial({ color: 0xe8b955, emissive: 0x402808, roughness: 0.32, clearcoat: 0.4, opacity: 0.96 }, 0.96),
    state.decoded.granules,
    0.15,
    "granule",
    states,
  );
  const mitochondria = instancedObjects(
    new THREE.CapsuleGeometry(0.17, 0.75, 4, 8),
    makeMaterial({ color: 0xe27968, roughness: 0.34, clearcoat: 0.18, opacity: 0.9 }, 0.9),
    state.decoded.mitochondria,
    1,
    "mitochondrion",
  );
  const receptorProfile = [
    new THREE.Vector2(0.03, -0.24), new THREE.Vector2(0.045, 0.08),
    new THREE.Vector2(0.11, 0.15), new THREE.Vector2(0.13, 0.23),
    new THREE.Vector2(0.075, 0.31), new THREE.Vector2(0.035, 0.36),
  ];
  const receptors = instancedObjects(
    new THREE.LatheGeometry(receptorProfile, 10),
    makeMaterial({ color: 0x7ed9ba, roughness: 0.4, opacity: 0.92 }, 0.92),
    state.decoded.receptors, 1, "receptor",
  );
  const proteinStates = new Float32Array((state.decoded.proteins.length / 3) * 4);
  for (let index = 0; index < proteinStates.length; index += 4) {
    proteinStates[index] = ((index / 4 * 37) % 101) / 101;
    proteinStates[index + 1] = 0.2 + ((index / 4) % 9) * 0.05;
  }
  const proteins = instancedObjects(
    new THREE.DodecahedronGeometry(0.16, 1),
    makeMaterial({ color: 0x55c9d5, emissive: 0x0a2931, roughness: 0.3, clearcoat: 0.32, opacity: 0.96 }, 0.96),
    state.decoded.proteins,
    1,
    "protein",
    proteinStates,
  );
  group.add(granules, mitochondria, receptors, proteins);
  const fiberGeometry = new THREE.BufferGeometry();
  fiberGeometry.setAttribute("position", new THREE.BufferAttribute(state.decoded.cytoskeleton, 3));
  const fiberMaterial = new THREE.LineBasicMaterial({ color: 0x7bd4bd, transparent: true, opacity: 0.2 });
  fiberMaterial.userData.baseOpacity = 0.2;
  fiberMaterial.userData.baseDepthWrite = false;
  const cytoskeleton = new THREE.LineSegments(fiberGeometry, fiberMaterial);
  const er = new THREE.Group();
  er.userData.kind = "endoplasmic-reticulum";
  const erMaterial = makeMaterial({ color: 0xd687b0, emissive: 0x2c1021, roughness: 0.4, opacity: 0.48, depthWrite: false }, 0.48);
  for (let layer = 0; layer < 7; layer += 1) {
    const points = [];
    for (let index = 0; index < 24; index += 1) {
      const angle = index / 24 * Math.PI * 2;
      const radius = 2.7 + layer * 0.28 + Math.sin(angle * 3 + layer) * 0.16;
      points.push(new THREE.Vector3(Math.cos(angle) * radius, (layer - 3) * 0.22 + Math.sin(angle * 2) * 0.16, Math.sin(angle) * radius * 0.72));
    }
    const cisterna = new THREE.Mesh(new THREE.TubeGeometry(new THREE.CatmullRomCurve3(points, true), 96, 0.075, 7, true), erMaterial);
    cisterna.userData.kind = "endoplasmic-reticulum";
    er.add(cisterna);
  }
  const lipidDroplet = new THREE.Mesh(
    new THREE.SphereGeometry(1, 40, 28),
    makeMaterial({ color: 0xe7c95d, roughness: 0.18, transmission: 0.12, thickness: 1.8, opacity: 0.82 }, 0.82),
  );
  lipidDroplet.userData.kind = "lipid-droplet";
  const vascular = new THREE.Group();
  const vesselWall = new THREE.Mesh(
    new THREE.CylinderGeometry(4.0, 4.0, 22, 36, 1, true),
    makeMaterial({ color: 0xd45b78, roughness: 0.38, transmission: 0.22, thickness: 0.45, opacity: 0.22, side: THREE.DoubleSide, depthWrite: false }, 0.22),
  );
  vesselWall.userData.kind = "vessel-wall";
  const vesselLumen = new THREE.Mesh(
    new THREE.CylinderGeometry(3.55, 3.55, 21.8, 32),
    makeMaterial({ color: 0x8d4055, emissive: 0x1d0910, roughness: 0.16, transmission: 0.18, opacity: 0.1, depthWrite: false }, 0.1),
  );
  vesselLumen.userData.kind = "vessel-lumen";
  const erythrocytes = new THREE.InstancedMesh(
    biconcaveDiscGeometry(12, 32),
    makeMaterial({ color: 0xb73d4e, emissive: 0x350811, roughness: 0.46, opacity: 0.88 }, 0.88),
    8,
  );
  erythrocytes.userData.kind = "erythrocyte";
  erythrocytes.userData.contextPositions = new Float32Array(erythrocytes.count * 3);
  for (let index = 0; index < erythrocytes.count; index += 1) {
    const angle = index * 2.399963;
    const radial = index % 2 ? 0.16 : 0.05;
    dummy.position.set(Math.cos(angle) * radial, -8.4 + index * 2.4, Math.sin(angle) * radial);
    erythrocytes.userData.contextPositions.set([dummy.position.x, dummy.position.y, dummy.position.z], index * 3);
    dummy.scale.setScalar(3.2);
    dummy.quaternion.setFromEuler(new THREE.Euler(Math.PI / 2 + Math.sin(angle) * 0.09, 0, angle * 0.04));
    dummy.updateMatrix();
    erythrocytes.setMatrixAt(index, dummy.matrix);
  }
  erythrocytes.instanceMatrix.needsUpdate = true;
  vascular.add(vesselWall, vesselLumen, erythrocytes);
  Object.assign(vascular.userData, { walls: vesselWall, lumen: vesselLumen, erythrocytes });
  vascular.rotation.z = 0.58;
  cytoskeleton.userData.kind = "cytoskeleton";
  group.add(cytoskeleton, er, lipidDroplet, vascular);
  group.rotation.set(-0.15, 0.2, 0.05);
  Object.assign(group.userData, {
    membrane, nucleus, granules, mitochondria, receptors, proteins, cytoskeleton,
    er, endoplasmicReticulum: er, lipidDroplet, vascular, vesselWall, vesselLumen, erythrocytes,
  });
  registerGroup("cellular", group, [
    membrane, nucleus, granules, mitochondria, receptors, proteins, cytoskeleton,
    ...er.children, lipidDroplet, vesselWall, vesselLumen, erythrocytes,
  ]);
  applyCellularContext(contextProfile());
}

function rebuildCellularInstances(mesh, positions, context, role, baseScale) {
  const count = context.counts[role];
  const roleScale = role === "granule" && context.id === "acinar" ? 1.9
    : role === "granule" && context.id === "adipocyte" ? 2.4 : 1;
  const objectRadius = baseScale * roleScale;
  const axes = new THREE.Vector3(
    context.radius_um * context.shape[0],
    context.radius_um * context.shape[1],
    context.radius_um * context.shape[2],
  );
  mesh.count = count;
  mesh.userData.contextPositions ??= new Float32Array(positions.length);
  for (let index = 0; index < count; index += 1) {
    const offset = index * 3;
    workA.set(positions[offset], positions[offset + 1], positions[offset + 2]);
    if (context.kind === "vessel") {
      const angle = index * 2.399963;
      const wallBound = role === "receptor";
      const radial = wallBound ? 3.38 : Math.min(2.75, 0.35 + (index % 9) * 0.29);
      workA.set(Math.cos(angle) * radial, -9.4 + (index * 3.71) % 18.8, Math.sin(angle) * radial);
    } else {
      workA.multiplyScalar(context.radius_um / 10);
      workA.set(workA.x * context.shape[0], workA.y * context.shape[1], workA.z * context.shape[2]);
      if (context.localization === "apical" && role === "granule") {
        workA.x = Math.abs(workA.x) * 0.55 + context.radius_um * 0.32;
      } else if (context.localization === "peripheral") {
        workA.normalize().multiplyScalar(context.radius_um * (0.72 + (index % 7) * 0.025));
      }
      let normalizedRadius = Math.hypot(workA.x / axes.x, workA.y / axes.y, workA.z / axes.z);
      const boundary = role === "receptor" ? 0.965 : Math.max(0.58, 0.86 - objectRadius / Math.min(axes.x, axes.y, axes.z));
      if (role === "receptor" && normalizedRadius > 0) workA.multiplyScalar(boundary / normalizedRadius);
      else if (normalizedRadius > boundary) workA.multiplyScalar(boundary / normalizedRadius);
      if (role !== "receptor" && context.id !== "adipocyte") {
        workB.copy(workA).sub(new THREE.Vector3().fromArray(context.nucleus_offset_um));
        const exclusionRadius = context.nucleus_radius_um * 1.04 + objectRadius;
        if (workB.length() < exclusionRadius) {
          if (workB.lengthSq() < 1e-6) workB.set(1, 0, 0);
          workA.copy(new THREE.Vector3().fromArray(context.nucleus_offset_um)).add(workB.setLength(exclusionRadius));
          normalizedRadius = Math.hypot(workA.x / axes.x, workA.y / axes.y, workA.z / axes.z);
          if (normalizedRadius > boundary) workA.multiplyScalar(boundary / normalizedRadius);
        }
      }
    }
    mesh.userData.contextPositions.set([workA.x, workA.y, workA.z], index * 3);
    dummy.position.copy(workA);
    dummy.scale.setScalar(objectRadius);
    if (role === "receptor") dummy.quaternion.setFromUnitVectors(yAxis, workA.clone().normalize());
    else dummy.quaternion.setFromEuler(new THREE.Euler(index * 0.31, index * 0.17, index * 0.11));
    dummy.updateMatrix();
    mesh.setMatrixAt(index, dummy.matrix);
  }
  mesh.instanceMatrix.needsUpdate = true;
  mesh.boundingSphere = null;
}

function applyCellularContext(context) {
  const group = state.groups.get("cellular");
  if (!group) return;
  const vessel = context.kind === "vessel";
  const cell = focusedCell();
  const radiusScale = !vessel && cell?.type.id === context.id
    ? state.decoded.tissueRadii[cell.index] / context.radius_um
    : 1;
  const profile = radiusScale === 1 ? context : {
    ...context,
    radius_um: context.radius_um * radiusScale,
    nucleus_radius_um: context.nucleus_radius_um * radiusScale,
    nucleus_offset_um: context.nucleus_offset_um.map((value) => value * radiusScale),
  };
  const { membrane, nucleus, granules, mitochondria, receptors, proteins, cytoskeleton, er, lipidDroplet, vascular } = group.userData;
  membrane.visible = !vessel;
  nucleus.visible = !vessel;
  cytoskeleton.visible = !vessel;
  er.visible = !vessel && profile.id !== "adipocyte";
  vascular.visible = vessel;
  granules.visible = !vessel;
  mitochondria.visible = !vessel;
  receptors.visible = !vessel;
  proteins.visible = !vessel;
  lipidDroplet.visible = profile.id === "adipocyte";
  membrane.scale.set(
    profile.radius_um * profile.shape[0],
    profile.radius_um * profile.shape[1],
    profile.radius_um * profile.shape[2],
  );
  membrane.material.color.set(profile.membrane_color);
  nucleus.position.fromArray(profile.nucleus_offset_um);
  nucleus.scale.set(profile.nucleus_radius_um * 1.1, profile.nucleus_radius_um * 0.78, profile.nucleus_radius_um * 0.96);
  nucleus.material.color.set(profile.nucleus_color);
  lipidDroplet.scale.setScalar(profile.radius_um * 0.79);
  lipidDroplet.position.set(profile.radius_um * 0.08, 0, 0);
  er.scale.setScalar(profile.id === "acinar" ? 1.35 : profile.radius_um / 10);
  cytoskeleton.scale.fromArray(profile.shape).multiplyScalar(profile.radius_um / 10);
  granules.material.color.set(profile.cargo_color);
  proteins.material.color.set(profile.molecule_color);
  rebuildCellularInstances(granules, state.decoded.granules, profile, "granule", 0.15);
  rebuildCellularInstances(mitochondria, state.decoded.mitochondria, profile, "mitochondrion", 1);
  rebuildCellularInstances(receptors, state.decoded.receptors, profile, "receptor", 1);
  rebuildCellularInstances(proteins, state.decoded.proteins, profile, "protein", 1);
  document.body.dataset.cellularContext = profile.id;
  document.body.dataset.cellularGranules = String(profile.counts.granule);
  document.body.dataset.cellularMitochondria = String(profile.counts.mitochondrion);
  document.body.dataset.cellularReceptors = String(profile.counts.receptor);
  document.body.dataset.cellularProteins = String(profile.counts.protein);
  document.body.dataset.cellularRadiusUm = profile.radius_um.toFixed(3);
  state.gpuUploadBytes += (profile.counts.granule + profile.counts.mitochondrion + profile.counts.receptor + profile.counts.protein) * 64;
}

function atomStyle(atomicNumber) {
  const entry = ELEMENTS[atomicNumber] ?? [0xb18bc8, 0.4];
  return { color: new THREE.Color(entry[0]), radius: entry[1] };
}

function createElementAtomMeshes(geometry, atomIndices, capacity = 0, kind = "protein-atom") {
  const grouped = new Map();
  for (const atomicNumber of new Set([...Object.keys(ELEMENTS).map(Number), ...state.decoded.atomicNumbers])) grouped.set(atomicNumber, []);
  for (const atom of atomIndices) {
    const atomicNumber = state.decoded.atomicNumbers[atom];
    if (!grouped.has(atomicNumber)) grouped.set(atomicNumber, []);
    grouped.get(atomicNumber).push(atom);
  }
  const meshes = [];
  const byAtomicNumber = new Map();
  for (const [atomicNumber, indices] of grouped) {
    const style = atomStyle(atomicNumber);
    const material = makeMaterial({
      color: style.color,
      emissive: style.color,
      emissiveIntensity: atomicNumber === 1 ? 0.06 : atomicNumber === 6 ? 0.04 : 0.18,
      roughness: 0.48,
      clearcoat: 0.08,
      opacity: 1,
    }, 1);
    const mesh = new THREE.InstancedMesh(geometry, material, capacity || indices.length);
    mesh.count = indices.length;
    mesh.userData.kind = kind;
    mesh.userData.atomMap = indices;
    mesh.userData.atomicNumber = atomicNumber;
    mesh.frustumCulled = false;
    meshes.push(mesh);
    byAtomicNumber.set(atomicNumber, mesh);
  }
  return { meshes, byAtomicNumber };
}

function createProtein() {
  const group = new THREE.Group();
  group.name = "molecular";
  const sourcePositions = state.decoded.proteinPositions;
  let radius = 0;
  for (let index = 0; index < sourcePositions.length; index += 3) radius = Math.max(radius, Math.hypot(sourcePositions[index], sourcePositions[index + 1], sourcePositions[index + 2]));
  const unitScale = 9.5 / radius;
  const atomCount = state.decoded.atomicNumbers.length;
  const basePositions = new Float32Array(sourcePositions.length);
  for (let index = 0; index < sourcePositions.length; index += 1) basePositions[index] = sourcePositions[index] * unitScale;
  const baseBondCount = state.decoded.proteinBonds.length / 2;
  const bondCapacity = baseBondCount;
  const bondPairs = new Uint16Array(bondCapacity * 2);
  bondPairs.set(state.decoded.proteinBonds);
  const bondRestLengths = new Float32Array(bondCapacity);
  const activeBonds = new Uint8Array(bondCapacity);
  for (let index = 0; index < baseBondCount; index += 1) {
    const left = bondPairs[index * 2] * 3;
    const right = bondPairs[index * 2 + 1] * 3;
    bondRestLengths[index] = Math.hypot(
      basePositions[right] - basePositions[left],
      basePositions[right + 1] - basePositions[left + 1],
      basePositions[right + 2] - basePositions[left + 2],
    );
    activeBonds[index] = 1;
  }
  const atomGeometry = new THREE.SphereGeometry(1, 14, 10);
  const atomLayers = createElementAtomMeshes(atomGeometry, Array.from({ length: atomCount }, (_, index) => index));
  const bondMaterial = liftVertexColors(makeMaterial({ color: 0x305a61, emissive: 0x0c2b31, emissiveIntensity: 0.38, roughness: 0.72, vertexColors: true, opacity: 0.82 }, 0.82), 0.42);
  const bonds = new THREE.InstancedMesh(new THREE.CylinderGeometry(1, 1, 1, 7), bondMaterial, bondCapacity);
  bonds.frustumCulled = false;
  const canonicalRoot = new THREE.Group();
  canonicalRoot.add(bonds, ...atomLayers.meshes);
  const contextGeometry = new THREE.SphereGeometry(1, 14, 10);
  const contextMaterial = makeMaterial({ color: 0x79ced6, emissive: 0x12333a, emissiveIntensity: 0.3, roughness: 0.38, clearcoat: 0.22, vertexColors: true, opacity: 0.96 }, 0.96);
  const contextStates = new Float32Array(224 * 4);
  for (let index = 0; index < 224; index += 1) {
    contextStates[index * 4] = (index * 0.61803398875) % 1;
    contextStates[index * 4 + 1] = 0.24 + (index % 11) * 0.04;
    contextStates[index * 4 + 2] = (index % 7) / 7;
  }
  installGpuDynamics(contextGeometry, contextMaterial, contextStates, 0.2, undefined, "protein");
  const contextBeads = new THREE.InstancedMesh(contextGeometry, contextMaterial, 224);
  contextBeads.count = 0;
  contextBeads.frustumCulled = false;
  contextBeads.userData.kind = "protein";
  contextBeads.userData.contextual = true;
  const contextBonds = new THREE.InstancedMesh(
    new THREE.CylinderGeometry(1, 1, 1, 7),
    makeMaterial({ color: 0x426d74, emissive: 0x0c262c, emissiveIntensity: 0.24, roughness: 0.66, opacity: 0.76 }, 0.76),
    224,
  );
  contextBonds.count = 0;
  contextBonds.frustumCulled = false;
  const contextRoot = new THREE.Group();
  contextRoot.add(contextBonds, contextBeads);
  const sourceRoot = new THREE.Group();
  sourceRoot.name = "source-bound-molecular-structure";
  group.add(canonicalRoot, contextRoot, sourceRoot);
  Object.assign(group.userData, {
    unitScale, atomMeshes: atomLayers.meshes, bonds, canonicalRoot, contextRoot, sourceRoot,
    contextBeads, contextBonds, contextPositions: new Float32Array(224 * 3),
    contextBondPairs: new Uint16Array(224 * 2), contextBondCount: 0,
  });
  group.quaternion.copy(MOLECULAR_BASE_QUATERNION);
  state.molecular = {
    basePositions,
    positions: basePositions.slice(),
    bondPairs,
    bondRestLengths,
    activeBonds,
    baseBondCount,
    bondCount: baseBondCount,
    bondCapacity,
    atomCount,
    unitScale,
    atomMeshes: atomLayers.meshes,
    bonds,
    bondColor: new THREE.Color(),
    accumulator: 0,
  };
  updateMolecularMeshes();
  registerGroup("molecular", group, [...atomLayers.meshes, contextBeads]);
  applyMolecularContext(contextProfile());
}

function contextualMoleculePosition(form, index, count) {
  const ratio = index / Math.max(1, count - 1);
  if (form === "cyclic") {
    const angle = ratio * Math.PI * 2;
    return workA.set(Math.cos(angle) * 5.2, Math.sin(angle) * 5.2, Math.sin(angle * 3) * 0.9);
  }
  if (form === "helix") {
    const angle = ratio * Math.PI * 9;
    return workA.set(Math.sin(angle) * 2.5, (ratio - 0.5) * 15, Math.cos(angle) * 2.5);
  }
  if (form === "globular") {
    const angle = index * 2.399963;
    const vertical = 1 - 2 * ratio;
    const radial = Math.sqrt(Math.max(0, 1 - vertical * vertical));
    const radius = 3.4 + (index % 9) * 0.16;
    return workA.set(Math.cos(angle) * radial * radius, vertical * radius, Math.sin(angle) * radial * radius);
  }
  if (form === "lipid") {
    const column = index % 16;
    const row = Math.floor(index / 16);
    return workA.set((column - 7.5) * 0.72, row % 2 ? 1.8 : -1.8, (Math.floor(row / 2) - 1.5) * 2.1 + (column % 2) * 0.22);
  }
  if (form === "cytokine") {
    const branch = Math.floor(index / 32);
    const local = (index % 32) / 31;
    const angle = branch * Math.PI * 2 / 3 + local * Math.PI * 3;
    return workA.set(Math.cos(angle) * (1.2 + local * 4.4), (local - 0.5) * 7, Math.sin(angle) * (1.2 + local * 4.4));
  }
  if (form === "vascular") {
    if (index < 96) {
      const column = index % 16;
      const row = Math.floor(index / 16);
      return workA.set((column - 7.5) * 0.72, row % 2 ? 2.2 : -2.2, (Math.floor(row / 2) - 1) * 3.1);
    }
    if (index < 160) {
      const local = (index - 96) / 63;
      return workA.set((local - 0.5) * 16, Math.sin(local * Math.PI * 6) * 1.2, Math.cos(local * Math.PI * 4) * 1.4);
    }
    const angle = index * 2.399963;
    return workA.set(Math.cos(angle) * (2 + index % 6), -5 + (index * 1.37) % 10, Math.sin(angle) * (1.5 + index % 5));
  }
  const angle = ratio * Math.PI * 8;
  return workA.set((ratio - 0.5) * 16, Math.sin(angle) * 1.5, Math.cos(angle) * 1.5);
}

function rebuildContextMolecules(context) {
  const group = state.groups.get("molecular");
  const limits = { peptide: 64, cyclic: 48, helix: 72, globular: 144, lipid: 128, cytokine: 96, vascular: 192 };
  const count = Math.min(limits[context.molecular_form] ?? 96, context.counts.protein);
  const { contextBeads, contextBonds, contextPositions } = group.userData;
  const moleculeColor = new THREE.Color(context.molecule_color);
  const cargoColor = new THREE.Color(context.cargo_color);
  let bondCount = 0;
  contextBeads.count = count;
  for (let index = 0; index < count; index += 1) {
    contextualMoleculePosition(context.molecular_form, index, count);
    contextPositions.set([workA.x, workA.y, workA.z], index * 3);
    const solute = context.molecular_form === "vascular" && index >= 160;
    dummy.position.copy(workA);
    dummy.scale.setScalar(solute ? 0.24 + (index % 3) * 0.09 : 0.34 + (index % 5) * 0.035);
    dummy.quaternion.identity();
    dummy.updateMatrix();
    contextBeads.setMatrixAt(index, dummy.matrix);
    contextBeads.setColorAt(index, solute || index % 7 === 0 ? cargoColor : moleculeColor);
    const startsChain = index === 0
      || (context.molecular_form === "lipid" && index % 16 === 0)
      || (context.molecular_form === "cytokine" && index % 32 === 0)
      || (context.molecular_form === "vascular" && (index === 96 || index === 160));
    const unbondedSolute = context.molecular_form === "vascular" && index >= 160;
    if (!startsChain && !unbondedSolute) {
      group.userData.contextBondPairs[bondCount * 2] = index - 1;
      group.userData.contextBondPairs[bondCount * 2 + 1] = index;
      bondCount += 1;
    }
  }
  group.userData.contextBondCount = bondCount;
  contextBeads.instanceMatrix.needsUpdate = true;
  contextBeads.boundingSphere = null;
  contextBeads.instanceColor.needsUpdate = true;
  updateContextBonds();
  document.body.dataset.molecularEntities = String(count);
}

function updateContextBonds() {
  const group = state.groups.get("molecular");
  const { contextBonds, contextBondPairs, contextBondCount, contextPositions } = group.userData;
  for (let bond = 0; bond < contextBondCount; bond += 1) {
    workA.fromArray(contextPositions, contextBondPairs[bond * 2] * 3);
    workB.fromArray(contextPositions, contextBondPairs[bond * 2 + 1] * 3);
    setCylinder(contextBonds, bond, workA, workB, 0.055);
  }
  contextBonds.count = contextBondCount;
  contextBonds.instanceMatrix.needsUpdate = true;
}

function molecularBindingKey(context) {
  const bindings = state.model.molecular_library.bindings;
  if (state.focus.cellularKind === "nucleus") return bindings.nucleus;
  if (state.focus.cellularKind === "erythrocyte") return bindings.erythrocyte;
  if (["vessel", "vessel-wall", "vessel-lumen"].includes(state.focus.cellularKind)) return bindings.vessel;
  return bindings[context.id] ?? bindings.beta;
}

function molecularEntry(context = contextProfile()) {
  const key = molecularBindingKey(context);
  return state.model.molecular_library.entries.find((candidate) => candidate.key === key);
}

function applyMolecularVisibility() {
  const group = state.groups.get("molecular");
  const model = state.activeMolecularModel;
  if (!group || !model) return;
  const mode = state.currentScale === "atomic" ? "composite" : state.representationMode;
  model.setMode(mode, state.visibility.atoms, state.visibility.bonds, state.ribbonOpacity);
  model.setDetail(molecularDetailForSlider(state.fovValue));
  group.userData.sourceRoot.visible = true;
  group.userData.canonicalRoot.visible = false;
  group.userData.contextRoot.visible = false;
  for (const button of ui["representation-controls"].querySelectorAll("button")) {
    button.setAttribute("aria-pressed", String(button.dataset.molecularMode === state.representationMode));
  }
}

async function activateMolecularStructure(context) {
  const entry = molecularEntry(context);
  if (!entry) throw new Error(`Molecular structure binding ${molecularBindingKey(context)} is absent`);
  const request = ++state.molecularRequest;
  ui["structure-source"].textContent = `PDB ${entry.pdb_id} · loading Sema-owned coordinates`;
  try {
    const session = await runSemaTransaction(() => semaClient.loadMolecule(entry.key));
    if (request !== state.molecularRequest) return;
    state.sema.molecular = session;
    state.sema.molecularIntegrity = session.integrity;
    const model = buildStructure(structureFromSema(session.structure));
    const group = state.groups.get("molecular");
    group.userData.sourceRoot.clear();
    group.userData.sourceRoot.add(model.root);
    state.activeMolecularModel = model;
    state.molecularTargetKey = entry.key;
    state.pickables.set("molecular", model.pickables);
    state.pickables.set("atomic", model.atomicPickables);
    const atomFocused = ["protein-atom", "source-atom"].includes(state.selected?.kind) || state.currentScale === "atomic";
    state.selectedProteinAtom = atomFocused ? Math.min(state.selectedProteinAtom, model.structure.atomicNumbers.length - 1) : 0;
    state.focus.atomIndex = atomFocused ? state.selectedProteinAtom : -1;
    applyMolecularVisibility();
    if (state.currentScale === "atomic") rebuildAtomicNeighborhood(state.selectedProteinAtom);
    ui["structure-source"].textContent = `PDB ${entry.pdb_id} · ${model.structure.atomicNumbers.length.toLocaleString()} atoms · ${model.structure.bonds.length / 2} bonds · ${model.structure.traces.length} ${model.structure.traces.length === 1 ? "chain" : "chains"}`;
    document.body.dataset.molecularSource = entry.pdb_id;
    document.body.dataset.molecularEntities = String(model.structure.atomicNumbers.length);
    document.body.dataset.molecularBonds = String(model.structure.bonds.length / 2);
    document.body.dataset.molecularChains = String(model.structure.traces.length);
    updateRepresentation(state.currentScale);
    refreshFocusLabels();
    updateProbe();
  } catch (error) {
    if (request !== state.molecularRequest) return;
    ui["structure-source"].textContent = `Sema structure rejected · ${error instanceof Error ? error.message : String(error)}`;
    document.body.dataset.semaError = error instanceof Error ? error.message : String(error);
  }
}
function applyMolecularContext(context) {
  const group = state.groups.get("molecular");
  if (!group) return;
  group.userData.sourceRoot.visible = false;
  state.activeMolecularModel = null;
  state.molecularTargetKey = molecularBindingKey(context);
  group.userData.canonicalRoot.visible = false;
  group.userData.contextRoot.visible = true;
  rebuildContextMolecules(context);
  state.pickables.set("molecular", [...group.userData.atomMeshes, group.userData.contextBeads]);
  document.body.dataset.molecularContext = context.id;
  document.body.dataset.molecularFidelity = context.molecular_fidelity;
  void activateMolecularStructure(context);
}

function currentAtomCount() {
  return state.activeMolecularModel?.structure.atomicNumbers.length ?? state.molecular.atomCount;
}

function currentAtomPosition(atomIndex) {
  return state.activeMolecularModel ? sourceAtomPosition(state.activeMolecularModel, atomIndex) : vectorAt(state.molecular.positions, atomIndex);
}

function currentAtomicNumber(atomIndex) {
  return state.activeMolecularModel?.structure.atomicNumbers[atomIndex] ?? state.decoded.atomicNumbers[atomIndex];
}

function currentAtomRadius(atomIndex) {
  if (!state.activeMolecularModel) return atomStyle(currentAtomicNumber(atomIndex)).radius;
  return state.activeMolecularModel.structure.covalentRadii[atomIndex] * state.activeMolecularModel.structure.unitScale * 0.48;
}

function molecularSessionMatchesActiveModel(session) {
  const model = state.activeMolecularModel;
  const source = session?.structure;
  return Boolean(
    model
    && source
    && source.key === model.structure.entry.key
    && source.pdb_id === model.structure.entry.pdb_id
    && source.source_sha256 === model.structure.sourceSha256
    && source.atomic_numbers.length === model.structure.atomicNumbers.length,
  );
}

function syncActiveMolecularSession(session) {
  if (!molecularSessionMatchesActiveModel(session)) {
    document.body.dataset.molecularStream = "different-source-session";
    return false;
  }
  syncStructure(state.activeMolecularModel, session.structure);
  document.body.dataset.molecularStream = "source-bound";
  return true;
}

async function reconcileActiveMolecularSession(session) {
  if (!state.activeMolecularModel) {
    state.sema.molecular = session;
    if (session) state.sema.molecularIntegrity = session.integrity;
    return;
  }
  const activeKey = state.activeMolecularModel.structure.entry.key;
  let activeSession = session;
  if (!molecularSessionMatchesActiveModel(activeSession)) {
    document.body.dataset.molecularStream = "reacquiring-source";
    activeSession = await semaClient.loadMolecule(activeKey);
    if (state.activeMolecularModel?.structure.entry.key !== activeKey) return;
  }
  if (!syncActiveMolecularSession(activeSession)) throw new Error("Sema molecular source changed during reconciliation");
  state.sema.molecular = activeSession;
  state.sema.molecularIntegrity = activeSession.integrity;
}

function currentBondTopology() {
  if (state.activeMolecularModel) {
    const bonds = state.activeMolecularModel.structure.bonds;
    return { count: bonds.length / 2, pairs: bonds, active: null, rest: null };
  }
  return {
    count: state.molecular.bondCount,
    pairs: state.molecular.bondPairs,
    active: state.molecular.activeBonds,
    rest: state.molecular.bondRestLengths,
  };
}

function bondedNeighborhood(atomIndex, maximumAtoms = 72) {
  const topology = currentBondTopology();
  const included = new Uint8Array(currentAtomCount());
  const atoms = [atomIndex];
  included[atomIndex] = 1;
  for (let cursor = 0; cursor < atoms.length && atoms.length < maximumAtoms; cursor += 1) {
    const atom = atoms[cursor];
    for (let bond = 0; bond < topology.count && atoms.length < maximumAtoms; bond += 1) {
      if (topology.active && !topology.active[bond]) continue;
      const left = topology.pairs[bond * 2];
      const right = topology.pairs[bond * 2 + 1];
      const neighbor = left === atom ? right : right === atom ? left : -1;
      if (neighbor < 0 || included[neighbor]) continue;
      included[neighbor] = 1;
      atoms.push(neighbor);
    }
  }
  return atoms;
}

function rebuildAtomicNeighborhood(atomIndex) {
  const group = state.groups.get("atomic");
  if (!group || !state.molecular || currentAtomCount() === 0) return;
  const selected = Math.max(0, Math.min(atomIndex, currentAtomCount() - 1));
  state.selectedProteinAtom = selected;
  state.focus.atomIndex = selected;
  const center = currentAtomPosition(selected);
  const atomMap = bondedNeighborhood(selected);
  let radiusSquared = 0;
  for (const atom of atomMap) radiusSquared = Math.max(radiusSquared, currentAtomPosition(atom).distanceToSquared(center));
  group.userData.atomMap = atomMap;
  group.userData.atomSet = new Set(atomMap);
  group.userData.viewScale = 1;
  group.userData.neighborhoodRadiusNm = Math.sqrt(radiusSquared);
  group.userData.atomCount = atomMap.length;
  updateAtomicMeshes();
}


function updateAtomicMeshes() {
  const group = state.groups.get("atomic");
  if (!group?.userData.atomMap?.length || !state.molecular) return;
  const center = currentAtomPosition(state.selectedProteinAtom);
  const scale = group.userData.viewScale;
  for (const mesh of group.userData.atomMeshes) {
    mesh.count = 0;
    mesh.userData.atomMap.length = 0;
  }
  for (const atom of group.userData.atomMap) {
    const atomicNumber = currentAtomicNumber(atom);
    const mesh = group.userData.atomMeshesByNumber.get(atomicNumber);
    const instance = mesh.count;
    dummy.position.copy(currentAtomPosition(atom).sub(center).multiplyScalar(scale));
    dummy.scale.setScalar(currentAtomRadius(atom) * scale);
    dummy.quaternion.identity();
    dummy.updateMatrix();
    mesh.setMatrixAt(instance, dummy.matrix);
    mesh.userData.atomMap[instance] = atom;
    mesh.count += 1;
  }
  for (const mesh of group.userData.atomMeshes) {
    mesh.instanceMatrix.needsUpdate = true;
    mesh.boundingSphere = null;
  }
  const topology = currentBondTopology();
  const bonds = group.userData.bonds;
  let cursor = 0;
  for (let bond = 0; bond < topology.count && cursor < 192; bond += 1) {
    if (topology.active && !topology.active[bond]) continue;
    const left = topology.pairs[bond * 2];
    const right = topology.pairs[bond * 2 + 1];
    if (!group.userData.atomSet.has(left) || !group.userData.atomSet.has(right)) continue;
    const start = currentAtomPosition(left).sub(center).multiplyScalar(scale);
    const end = currentAtomPosition(right).sub(center).multiplyScalar(scale);
    const sourceLength = start.distanceTo(end) / scale;
    const strain = topology.rest ? Math.min(1, Math.abs(sourceLength - topology.rest[bond]) / Math.max(topology.rest[bond], 0.0001) * 9) : 0;
    setCylinder(bonds, cursor, start, end, (0.022 + strain * 0.012) * scale);
    group.userData.bondColor.setRGB(0.25 + strain * 0.6, 0.54 - strain * 0.24, 0.58 - strain * 0.3);
    bonds.setColorAt(cursor, group.userData.bondColor);
    cursor += 1;
  }
  bonds.count = cursor;
  bonds.instanceMatrix.needsUpdate = true;
  bonds.boundingSphere = null;
  if (bonds.instanceColor) bonds.instanceColor.needsUpdate = true;
}

function updateMolecularMeshes() {
  const molecule = state.molecular;
  if (!molecule) return;
  for (const mesh of molecule.atomMeshes) {
    for (let instance = 0; instance < mesh.userData.atomMap.length; instance += 1) {
      const atom = mesh.userData.atomMap[instance];
      const style = atomStyle(state.decoded.atomicNumbers[atom]);
      dummy.position.copy(vectorAt(molecule.positions, atom));
      dummy.scale.setScalar(style.radius * molecule.unitScale * 0.62);
      dummy.quaternion.identity();
      dummy.updateMatrix();
      mesh.setMatrixAt(instance, dummy.matrix);
    }
    mesh.instanceMatrix.needsUpdate = true;
    mesh.boundingSphere = null;
  }
  let cursor = 0;
  for (let bond = 0; bond < molecule.bondCount; bond += 1) {
    if (!molecule.activeBonds[bond]) continue;
    const left = molecule.bondPairs[bond * 2];
    const right = molecule.bondPairs[bond * 2 + 1];
    const start = vectorAt(molecule.positions, left);
    const end = vectorAt(molecule.positions, right);
    const length = start.distanceTo(end);
    const strain = Math.min(1, Math.abs(length - molecule.bondRestLengths[bond]) / Math.max(molecule.bondRestLengths[bond], 0.0001) * 9);
    setCylinder(molecule.bonds, cursor, start, end, 0.038 + strain * 0.018);
    molecule.bondColor.setRGB(0.28 + strain * 0.64, 0.58 - strain * 0.28, 0.62 - strain * 0.34);
    molecule.bonds.setColorAt(cursor, molecule.bondColor);
    cursor += 1;
  }
  molecule.bonds.count = cursor;
  molecule.bonds.instanceMatrix.needsUpdate = true;
  molecule.bonds.boundingSphere = null;
  molecule.bonds.instanceColor.needsUpdate = true;
  if (!state.activeMolecularModel) updateAtomicMeshes();
  state.gpuUploadBytes += (molecule.atomCount + cursor) * 64;
}





function createAtomicLayers(geometry, capacity) {
  const meshes = [];
  const byAtomicNumber = new Map();
  for (const atomicNumber of [1, 6, 7, 8, 9, 11, 12, 15, 16, 17, 20, 26, 30]) {
    const style = sourceAtomicStyle(atomicNumber);
    const mesh = new THREE.InstancedMesh(geometry, makeMaterial({
      color: style.color,
      emissive: style.color,
      emissiveIntensity: atomicNumber === 6 ? 0.04 : 0.16,
      roughness: 0.44,
      clearcoat: 0.12,
    }, 1), capacity);
    mesh.count = 0;
    mesh.userData.kind = "atomic-neighborhood";
    mesh.userData.atomMap = [];
    mesh.frustumCulled = false;
    meshes.push(mesh);
    byAtomicNumber.set(atomicNumber, mesh);
  }
  return { meshes, byAtomicNumber };
}


function createAtomic() {
  const group = new THREE.Group();
  group.name = "atomic";
  const atomLayers = createAtomicLayers(new THREE.SphereGeometry(1, 20, 14), 72);
  const bondMaterial = liftVertexColors(makeMaterial({ color: 0x294f55, emissive: 0x0b292e, emissiveIntensity: 0.38, roughness: 0.7, vertexColors: true, opacity: 0.78 }, 0.78), 0.4);
  const bonds = new THREE.InstancedMesh(new THREE.CylinderGeometry(1, 1, 1, 10), bondMaterial, 192);
  group.add(...atomLayers.meshes, bonds);
  group.userData.atomMeshes = atomLayers.meshes;
  group.userData.atomMeshesByNumber = atomLayers.byAtomicNumber;
  group.userData.bonds = bonds;
  group.userData.bondColor = new THREE.Color();
  registerGroup("atomic", group, atomLayers.meshes);
}

function createRenderer() {
  state.scene = new THREE.Scene();
  state.scene.background = new THREE.Color(0x061017);
  state.scene.fog = new THREE.FogExp2(0x071017, 0.013);
  state.camera = new THREE.PerspectiveCamera(38, 1, 0.02, 300);
  state.camera.position.set(16, 9, 30);
  state.renderer = new THREE.WebGLRenderer({ antialias: true, powerPreference: "high-performance", stencil: false });
  state.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 1.75));
  state.renderer.outputColorSpace = THREE.SRGBColorSpace;
  state.renderer.toneMapping = THREE.ACESFilmicToneMapping;
  state.renderer.toneMappingExposure = 1.32;
  state.renderer.localClippingEnabled = true;
  state.renderer.shadowMap.enabled = true;
  state.renderer.shadowMap.type = THREE.PCFSoftShadowMap;
  state.renderer.setAnimationLoop(animate);
  ui.stage.append(state.renderer.domElement);
  state.renderer.domElement.addEventListener("webglcontextlost", (event) => {
    event.preventDefault();
    state.phase10.contextLoss = {
      classification: state.renderer.domElement.dataset.phase10ContextTest === "requested" ? "expected_test" : "unexpected",
      lostAtMs: performance.now(),
      restoredAtMs: null,
      framesBefore: state.phase10.totalFrames,
      framesAfter: state.phase10.totalFrames,
    };
  });
  state.renderer.domElement.addEventListener("webglcontextrestored", () => {
    state.phase10.contextLoss.restoredAtMs = performance.now();
    state.phase10.contextLoss.framesAfter = state.phase10.totalFrames;
    delete state.renderer.domElement.dataset.phase10ContextTest;
  });
  const environment = new RoomEnvironment();
  const pmrem = new THREE.PMREMGenerator(state.renderer);
  state.scene.environment = pmrem.fromScene(environment).texture;
  environment.dispose();
  pmrem.dispose();
  state.controls = new OrbitControls(state.camera, state.renderer.domElement);
  state.controls.enableDamping = true;
  state.controls.enableZoom = false;
  state.controls.enablePan = true;
  state.controls.screenSpacePanning = true;
  state.controls.panSpeed = 0.75;
  state.controls.mouseButtons = { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.PAN, RIGHT: THREE.MOUSE.PAN };
  state.controls.touches = { ONE: THREE.TOUCH.ROTATE, TWO: THREE.TOUCH.DOLLY_PAN };
  state.controls.minPolarAngle = 0.18;
  state.controls.maxPolarAngle = Math.PI - 0.18;
  state.scene.add(new THREE.HemisphereLight(0xb7e7ec, 0x351a38, 1.7));
  const key = new THREE.DirectionalLight(0xffe8dc, 3.2);
  key.position.set(9, 13, 11);
  key.castShadow = true;
  state.scene.add(key);
  const rim = new THREE.DirectionalLight(0x68cbd8, 2.1);
  rim.position.set(-12, 4, -8);
  state.scene.add(rim);
  createTissue();
  createCellular();
  createProtein();
  createAtomic();
  resizeRenderer();
  window.addEventListener("resize", resizeRenderer);
}

function resizeRenderer() {
  const width = Math.max(1, ui.stage.clientWidth);
  const height = Math.max(1, ui.stage.clientHeight);
  state.renderer.setSize(width, height, false);
  state.camera.aspect = width / height;
  state.camera.updateProjectionMatrix();
}

function applyGroupOpacity(group) {
  const contextOpacity = group.name === "tissue" || group.name === "cellular" ? state.contextOpacity : 1;
  const groupOpacity = group.userData.opacity;
  group.traverse((object) => {
    if (!object.material) return;
    const materials = Array.isArray(object.material) ? object.material : [object.material];
    for (const material of materials) {
      const base = material.userData.baseOpacity ?? material.opacity;
      material.opacity = base * groupOpacity * contextOpacity;
      material.depthWrite = material.alphaHash || (material.userData.baseDepthWrite && material.opacity > 0.985);
    }
  });
}

function activeScenario() {
  return state.model.scenarios[state.scenarioIndex] ?? currentScenario;
}


function scenarioVector() {
  const scenario = activeScenario();
  const physiology = state.sema.physiology;
  if (physiology) {
    return new THREE.Vector4(
      physiology.glucose_millimolar / 20,
      physiology.oxygen_kilopascal / 12,
      physiology.cytokine_fraction,
      scenario.insulin_demand_fraction,
    );
  }
  const values = [
    scenario.glucose_millimolar / 20,
    scenario.oxygen_fraction,
    scenario.cytokine_fraction,
    scenario.insulin_demand_fraction,
  ];
  for (let index = 0; index < values.length; index += 1) {
    if (state.edit.signalOverrides[index] !== null) values[index] = state.edit.signalOverrides[index];
  }
  return new THREE.Vector4(...values);
}

function updateMultiscaleCoupling() {
  const molecularIntegrity = state.sema.molecularIntegrity;
  const physiology = state.sema.physiology;
  const physiologyCapacity = physiology
    ? THREE.MathUtils.clamp(physiology.beta_function_fraction * (1 - physiology.cytokine_fraction * 0.45), 0, 1)
    : 1;
  const secretionCapacity = (state.sema.values?.[2] ?? state.sema.cellularGain) * physiologyCapacity;
  const tissueResponse = state.sema.values?.[3] ?? 0;
  state.coupling = {
    molecularIntegrity,
    secretionCapacity,
    tissueResponse,
    damagedBondImpact: 1 - molecularIntegrity,
  };
}

function updateDynamicUniforms() {
  const vector = scenarioVector();
  const tissueTypes = state.model.tissue.cell_types;
  let targetPoint = new THREE.Vector3();
  let targetIndex = -1;
  if (state.selected?.kind === "tissue-cell" && state.selected.type.id === "beta") targetIndex = state.selected.index;
  if (targetIndex < 0) targetIndex = state.decoded.tissueTypes.findIndex((type) => tissueTypes[type].id === "beta");
  if (targetIndex >= 0) targetPoint = vectorAt(state.decoded.tissuePositions, targetIndex, 1 / 50);
  for (const record of state.dynamicUniforms) {
    const { uniforms, kind, populationScoped } = record;
    const targetedPopulation = populationScoped && state.edit.targetType >= 0;
    const applies = state.edit.targetKind === "all" || kind === state.edit.targetKind || targetedPopulation;
    uniforms.simulationTime.value = state.simulationTime;
    uniforms.scenarioVector.value.copy(vector);
    uniforms.couplingVector.value.set(
      state.coupling.molecularIntegrity,
      state.coupling.secretionCapacity,
      state.coupling.tissueResponse,
      state.coupling.damagedBondImpact,
    );
    uniforms.motionEnabled.value = state.dynamics ? 1 : 0;
    uniforms.editMotion.value.set(
      applies ? state.edit.motionScale : 1,
      applies ? state.edit.amplitudeScale : 1,
      applies ? state.edit.morphologyScale : 1,
      applies ? state.edit.attraction : 0,
    );
    uniforms.editTargetType.value = targetedPopulation ? state.edit.targetType : -1;
    uniforms.editTargetPoint.value.copy(targetPoint);
  }
}

function scaleForSlider(value) {
  if (value < 30) return "atomic";
  if (value < 300) return "molecular";
  if (value < 500) return "cellular";
  return "tissue";
}

function fovMicrometers(value) {
  return 10 ** (value / 100 - 3);
}

function formatFov(value) {
  const micrometers = fovMicrometers(value);
  if (micrometers < 1) return [formatNumber(micrometers * 1000, micrometers < 0.01 ? 2 : 1), "nm"];
  if (micrometers < 1000) return [formatNumber(micrometers, micrometers < 10 ? 2 : 1), "µm"];
  return [formatNumber(micrometers / 1000, 2), "mm"];
}

function smoothstep(minimum, maximum, value) {
  const ratio = THREE.MathUtils.clamp((value - minimum) / (maximum - minimum), 0, 1);
  return ratio * ratio * (3 - 2 * ratio);
}

function hierarchicalVisibility(value) {
  const atomicToMolecular = smoothstep(20, 45, value);
  const molecularToCellular = smoothstep(330, 380, value);
  const cellularReveal = smoothstep(300, 355, value);
  const cellularToTissue = smoothstep(500, 545, value);
  const tissueReveal = smoothstep(480, 525, value);
  return {
    atomic: 1 - atomicToMolecular,
    molecular: atomicToMolecular * (1 - molecularToCellular),
    sourceMolecular: 1 - molecularToCellular,
    cellular: cellularReveal * (1 - cellularToTissue),
    tissue: tissueReveal,
  };
}

function molecularDetailForSlider(value) {
  return 1 - smoothstep(55, 175, value);
}

function focusedCell() {
  const index = state.focus.tissueIndex;
  if (index < 0) return null;
  const type = state.model.tissue.cell_types[state.decoded.tissueTypes[index]];
  return { index, type, parent: state.decoded.tissueParents[index] };
}

function focusedCellLabels() {
  if (state.focus.contextId === "vessel") {
    return ["PANCREAS", "MICROVASCULATURE", `SEGMENT ${String(state.focus.vesselIndex + 1).padStart(3, "0")}`];
  }
  const cell = focusedCell();
  if (!cell) return ["PANCREAS"];
  const compartment = cell.parent === 255 ? "EXOCRINE TISSUE" : `ISLET ${String(cell.parent + 1).padStart(2, "0")}`;
  return ["PANCREAS", compartment, `${cell.type.name.toUpperCase()} ${String(cell.index + 1).padStart(4, "0")}`];
}

function bindingFor(parentScale, parentSelector) {
  return (state.model.detail_bindings ?? []).find((entry) => entry.parent_scale === parentScale && entry.parent_selector === parentSelector);
}

function focusNearestBoundCell(binding) {
  const prefix = "type=";
  if (!binding?.parent_selector.startsWith(prefix)) return false;
  const targetType = binding.parent_selector.slice(prefix.length);
  const reference = state.focus.tissueIndex;
  const positions = state.decoded.tissuePositions;
  let nearest = -1;
  let nearestDistance = Infinity;
  for (let index = 0; index < state.decoded.tissueTypes.length; index += 1) {
    const type = state.model.tissue.cell_types[state.decoded.tissueTypes[index]];
    if (type.id !== targetType) continue;
    let distance = 0;
    if (reference >= 0) {
      const offset = index * 3;
      const referenceOffset = reference * 3;
      const x = positions[offset] - positions[referenceOffset];
      const y = positions[offset + 1] - positions[referenceOffset + 1];
      const z = positions[offset + 2] - positions[referenceOffset + 2];
      distance = x * x + y * y + z * z;
    }
    if (distance >= nearestDistance) continue;
    nearest = index;
    nearestDistance = distance;
  }
  if (nearest < 0) return false;
  const type = state.model.tissue.cell_types[state.decoded.tissueTypes[nearest]];
  state.focus = { contextId: type.id, tissueIndex: nearest, vesselIndex: -1, cellularKind: null, cellularIndex: -1, atomIndex: -1 };
  state.selected = { kind: "tissue-cell", index: nearest, type, parent: state.decoded.tissueParents[nearest] };
  document.body.dataset.navigationResolution = binding.id;
  refreshFocusLabels();
  return true;
}

function boundFovToFocus(value, notify = false) {
  const requested = Math.max(0, Math.min(600, Number(value)));
  const bindings = state.model.detail_bindings ?? [];
  let focusChanged = false;
  let cell = focusedCell();
  let cellBinding = bindingFor("tissue", `type=${state.focus.contextId}`);
  if (requested < 500 && !cellBinding) {
    const nearestBinding = bindings.find((entry) => entry.parent_scale === "tissue" && entry.parent_selector.startsWith("type=") && entry.parent_selector !== "type=vessel");
    focusChanged = focusNearestBoundCell(nearestBinding);
    cell = focusedCell();
    cellBinding = bindingFor("tissue", `type=${state.focus.contextId}`);
  }
  let minimum = cellBinding ? 0 : 500;
  let molecularBinding = null;
  if (requested < 300 && cellBinding) {
    if (!state.focus.cellularKind) {
      state.focus.cellularKind = cellBinding.default_child_kind;
      state.focus.cellularIndex = cellBinding.default_child_index;
      state.focus.atomIndex = -1;
      state.selected = { kind: state.focus.cellularKind, index: state.focus.cellularIndex };
      focusChanged = true;
      refreshFocusLabels();
    }
    molecularBinding = bindingFor("cellular", `context=${state.focus.contextId};kind=${state.focus.cellularKind}`);
    const sourceEntry = molecularEntry();
    if (!molecularBinding && sourceEntry) molecularBinding = { id: `source:${sourceEntry.pdb_id}` };
    if (!molecularBinding) {
      state.focus.cellularKind = cellBinding.default_child_kind;
      state.focus.cellularIndex = cellBinding.default_child_index;
      state.focus.atomIndex = -1;
      state.selected = { kind: state.focus.cellularKind, index: state.focus.cellularIndex };
      focusChanged = true;
      molecularBinding = bindingFor("cellular", `context=${state.focus.contextId};kind=${state.focus.cellularKind}`);
      document.body.dataset.navigationResolution = `${cellBinding.id}>${molecularBinding?.id ?? "blocked"}`;
      refreshFocusLabels();
    }
    if (!molecularBinding) minimum = 300;
  }
  if (requested < 60 && minimum === 0 && state.focus.atomIndex < 0) {
    const sourceEntry = molecularEntry();
    const atomicBinding = bindingFor("molecular", `context=${state.focus.contextId};kind=atom`)
      ?? (sourceEntry ? { id: `source-atoms:${sourceEntry.pdb_id}`, default_child_index: 0 } : null);
    if (!atomicBinding || !molecularBinding) {
      if (requested < 30) minimum = 30;
    } else {
      state.focus.atomIndex = atomicBinding.default_child_index;
      state.selectedProteinAtom = state.focus.atomIndex;
      state.selected = { kind: state.activeMolecularModel ? "source-atom" : "protein-atom", index: state.focus.atomIndex };
      focusChanged = true;
      document.body.dataset.navigationResolution = `${cellBinding.id}>${molecularBinding.id}>${atomicBinding.id}`;
      rebuildAtomicNeighborhood(state.focus.atomIndex);
      refreshFocusLabels();
    }
  }
  const bounded = Math.max(minimum, requested);
  if (focusChanged) updateProbe();
  if (notify && bounded !== requested) showBoundary("No source-bound detail exists below this entity");
  return bounded;
}

function cellularObjectMesh(kind) {
  const group = state.groups.get("cellular");
  return {
    granule: group?.userData.granules,
    mitochondrion: group?.userData.mitochondria,
    receptor: group?.userData.receptors,
    protein: group?.userData.proteins,
    membrane: group?.userData.membrane,
    nucleus: group?.userData.nucleus,
    cytoskeleton: group?.userData.cytoskeleton,
    "endoplasmic-reticulum": group?.userData.endoplasmicReticulum,
    "lipid-droplet": group?.userData.lipidDroplet,
    "vessel-wall": group?.userData.vesselWall,
    "vessel-lumen": group?.userData.vesselLumen,
    erythrocyte: group?.userData.erythrocytes,
  }[kind];
}

function cellularFocusTransform(position, scale) {
  const mesh = cellularObjectMesh(state.focus.cellularKind);
  position.set(0, 0, 0);
  scale.set(1, 1, 1);
  if (mesh?.isInstancedMesh && state.focus.cellularIndex >= 0 && state.focus.cellularIndex < mesh.count) {
    mesh.getMatrixAt(state.focus.cellularIndex, dummy.matrix);
    dummy.matrix.decompose(position, workQuaternion, scale);
  } else if (mesh) {
    position.copy(mesh.position);
    scale.copy(mesh.scale);
  }
  return mesh;
}

function cellularFocusRadiusUm(mesh) {
  const geometry = mesh?.geometry ?? mesh?.children.find((child) => child.geometry)?.geometry;
  if (geometry && !geometry.boundingSphere) geometry.computeBoundingSphere();
  return THREE.MathUtils.clamp(
    (geometry?.boundingSphere?.radius ?? 0.16) * Math.max(state.cellularFocusScale.x, state.cellularFocusScale.y, state.cellularFocusScale.z),
    0.04,
    8,
  );
}

function focusedLineageWorldPosition() {
  if (state.focus.cellularIndex >= 0) {
    const cellular = state.groups.get("cellular");
    cellular.updateWorldMatrix(true, false);
    return cellular.localToWorld(state.cellularFocusTarget.clone());
  }
  const tissue = state.groups.get("tissue");
  if (tissue && (state.focus.tissueIndex >= 0 || state.focus.vesselIndex >= 0)) {
    tissue.updateWorldMatrix(true, false);
    return tissue.localToWorld(scaleAnchor("tissue", state.fovValue));
  }
  return state.controls?.target.clone() ?? new THREE.Vector3();
}

function focusCameraOn(position) {
  if (!state.controls || !state.camera || state.controls.target.distanceToSquared(position) < 0.000001) return;
  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  state.cameraTween = {
    from: state.controls.target.clone(),
    to: position.clone(),
    offset: state.camera.position.clone().sub(state.controls.target),
    startedAt: performance.now(),
    duration: reducedMotion ? 1 : THREE.MathUtils.clamp(620 + state.controls.target.distanceTo(position) * 28, 680, 1250),
  };
}

function updateCameraTween(timestamp) {
  if (!state.cameraTween) return;
  const progress = Math.min(1, (timestamp - state.cameraTween.startedAt) / state.cameraTween.duration);
  const eased = progress ** 3 * (progress * (progress * 6 - 15) + 10);
  state.controls.target.lerpVectors(state.cameraTween.from, state.cameraTween.to, eased);
  state.camera.position.copy(state.controls.target).add(state.cameraTween.offset);
  if (progress === 1) state.cameraTween = null;
}

function focusIndicatorCoverage() {
  const fovUm = fovMicrometers(state.fovValue);
  if (state.fovValue < 45 && state.activeMolecularModel && state.focus.atomIndex >= 0) {
    const radiusAngstrom = state.activeMolecularModel.structure.covalentRadii[state.focus.atomIndex] ?? 0;
    return radiusAngstrom * 0.0002 / fovUm;
  }
  const visibility = hierarchicalVisibility(state.fovValue);
  if (state.activeMolecularModel && visibility.sourceMolecular > 0.08) {
    return state.activeMolecularModel.structure.radiusNm * 0.002 * state.semanticMagnification / fovUm;
  }
  const cell = focusedCell();
  if (cell) return state.decoded.tissueRadii[cell.index] * 2 / fovUm;
  if (state.focus.vesselIndex >= 0) return state.decoded.vesselRadii[state.focus.vesselIndex] * 2 / fovUm;
  return 0;
}

function focusIndicatorLabel() {
  if (state.fovValue < 45 && state.focus.atomIndex >= 0) return atomMetadata(state.focus.atomIndex).label;
  if (state.activeMolecularModel && hierarchicalVisibility(state.fovValue).sourceMolecular > 0.08) {
    return state.activeMolecularModel.structure.entry.label;
  }
  if (state.focus.cellularKind && state.fovValue < 380) return cellularFocusLabel(state.focus.cellularKind);
  return focusedCellLabels().at(-1) ?? "Selected entity";
}

function updateSelectionIndicator() {
  const indicator = ui["selection-indicator"];
  if (!state.selected || !state.camera) {
    indicator.hidden = true;
    return;
  }
  const position = state.molecularFocusMode === "none" || state.fovValue >= 380
    ? state.lineageFocusPosition.clone()
    : state.molecularFocusPosition.clone();
  const projected = position.project(state.camera);
  const coverage = focusIndicatorCoverage();
  const opacity = 0.92 * (1 - smoothstep(0.18, 0.46, coverage));
  const onscreen = projected.z > -1 && projected.z < 1 && Math.abs(projected.x) < 1.12 && Math.abs(projected.y) < 1.12;
  indicator.hidden = !onscreen;
  if (!onscreen) return;
  const size = THREE.MathUtils.clamp(38 + coverage * ui.stage.clientHeight * 0.55, 44, 132);
  indicator.style.left = `${(projected.x * 0.5 + 0.5) * 100}%`;
  indicator.style.top = `${(-projected.y * 0.5 + 0.5) * 100}%`;
  indicator.style.opacity = opacity.toFixed(3);
  indicator.style.setProperty("--selection-size", `${size.toFixed(1)}px`);
  ui["selection-label"].textContent = `SELECTED · ${focusIndicatorLabel()}`;
  document.body.dataset.selectionCoverage = coverage.toFixed(4);
  document.body.dataset.selectionOpacity = opacity.toFixed(4);
}

function molecularSemanticMagnification(value, focusMesh) {
  const radiusNm = state.activeMolecularModel?.structure.radiusNm;
  if (!radiusNm) return 1;
  const fovUm = fovMicrometers(value);
  const proxyCoverage = THREE.MathUtils.clamp(2 * cellularFocusRadiusUm(focusMesh) / fovUm, 0.1, 0.34);
  const inspectionGrowth = 0.44 * (1 - smoothstep(130, 330, value));
  const desiredCoverage = Math.min(0.78, proxyCoverage + inspectionGrowth);
  return THREE.MathUtils.clamp(desiredCoverage * fovUm * 1000 / (2 * radiusNm), 1, 256);
}

function scaleAnchor(scale, value) {
  if (scale === "tissue" && state.focus.tissueIndex >= 0) {
    return vectorAt(state.decoded.tissuePositions, state.focus.tissueIndex, 1 / 50);
  }
  if (scale === "tissue" && state.focus.vesselIndex >= 0) {
    const offset = state.focus.vesselIndex * 6;
    return new THREE.Vector3(
      (state.decoded.vesselEdges[offset] + state.decoded.vesselEdges[offset + 3]) / 100,
      (state.decoded.vesselEdges[offset + 1] + state.decoded.vesselEdges[offset + 4]) / 100,
      (state.decoded.vesselEdges[offset + 2] + state.decoded.vesselEdges[offset + 5]) / 100,
    );
  }
  if (scale === "cellular" && state.focus.cellularIndex >= 0) {
    return state.cellularFocusAnchor.clone();
  }
  if (scale === "molecular" && state.activeMolecularModel && state.molecularFocusMode !== "none") {
    return state.molecularFocusAnchor.clone();
  }
  if (scale === "molecular" && state.focus.atomIndex >= 0) {
    const anchor = currentAtomPosition(Math.min(state.focus.atomIndex, currentAtomCount() - 1));
    return state.activeMolecularModel ? anchor : anchor.multiplyScalar(1 - smoothstep(30, 60, value));
  }
  return new THREE.Vector3();
}

function cellularChildQuaternion() {
  const mesh = cellularObjectMesh(state.focus.cellularKind);
  const index = state.focus.cellularIndex;
  workQuaternion.identity();
  if (mesh?.isInstancedMesh && index >= 0 && index < mesh.count) {
    mesh.getMatrixAt(index, dummy.matrix);
    dummy.matrix.decompose(dummy.position, workQuaternion, dummy.scale);
  } else if (mesh) {
    workQuaternion.copy(mesh.quaternion);
  }
  return workQuaternion;
}

function updateLineageFrames(deltaSeconds = 0) {
  const cellular = state.groups.get("cellular");
  const molecular = state.groups.get("molecular");
  const atomic = state.groups.get("atomic");
  if (!cellular || !molecular || !atomic) return;
  if (state.focus.contextId === "vessel" && state.focus.vesselIndex >= 0) {
    const offset = state.focus.vesselIndex * 6;
    workA.set(
      state.decoded.vesselEdges[offset + 3] - state.decoded.vesselEdges[offset],
      state.decoded.vesselEdges[offset + 4] - state.decoded.vesselEdges[offset + 1],
      state.decoded.vesselEdges[offset + 5] - state.decoded.vesselEdges[offset + 2],
    ).normalize();
    workB.copy(yAxis).applyQuaternion(cellular.userData.vascular.quaternion).normalize();
    cellular.quaternion.setFromUnitVectors(workB, workA);
  } else if (state.focus.tissueIndex >= 0) {
    const index = state.focus.tissueIndex;
    dummy.rotation.set(index * 0.07, index * 0.11, index * 0.03);
    cellular.quaternion.setFromEuler(dummy.rotation);
  } else {
    cellular.quaternion.copy(CELLULAR_BASE_QUATERNION);
  }
  workQuaternionB.copy(cellular.quaternion).multiply(cellularChildQuaternion()).multiply(MOLECULAR_BASE_QUATERNION);
  if (!state.molecularFrameInitialized) {
    molecular.quaternion.copy(workQuaternionB);
    state.molecularFrameInitialized = true;
  } else {
    molecular.quaternion.slerp(workQuaternionB, 1 - Math.exp(-12 * deltaSeconds));
  }
  atomic.quaternion.copy(molecular.quaternion);
}

function updateZoomTransforms(value, deltaSeconds = 0) {
  const visibility = hierarchicalVisibility(value);
  const sourceHierarchy = Boolean(state.activeMolecularModel);
  const cameraDistance = 34;
  const cameraOffset = workA.subVectors(state.camera.position, state.controls.target);
  if (cameraOffset.lengthSq() < 0.001) cameraOffset.set(16, 9, 30);
  state.camera.position.copy(state.controls.target).add(cameraOffset.setLength(cameraDistance));
  state.camera.fov = 40;
  state.camera.updateProjectionMatrix();
  const cellular = state.groups.get("cellular");
  const focusMesh = cellularFocusTransform(state.cellularFocusTarget, state.cellularFocusScale);
  const focusKey = `${state.focus.contextId}:${state.focus.tissueIndex}:${state.focus.vesselIndex}:${state.focus.cellularKind}:${state.focus.cellularIndex}`;
  if (focusKey !== state.lineageFocusKey) {
    state.lineageFocusPosition.copy(focusedLineageWorldPosition());
    state.lineageFocusKey = focusKey;
    focusCameraOn(state.lineageFocusPosition);
  }
  state.cellularFocusAnchor.copy(state.cellularFocusTarget);
  updateLineageFrames(deltaSeconds);
  state.activeMolecularModel?.setDetail(molecularDetailForSlider(value));
  const atomFocusKey = sourceHierarchy && state.focus.atomIndex >= 0
    ? `${state.molecularTargetKey}:${state.focus.atomIndex}`
    : "";
  if (atomFocusKey && atomFocusKey !== state.molecularFocusKey) {
    state.molecularFocusAnchor.copy(currentAtomPosition(Math.min(state.focus.atomIndex, currentAtomCount() - 1)));
    state.molecularFocusPosition.copy(state.molecularFocusAnchor);
    state.groups.get("molecular").localToWorld(state.molecularFocusPosition);
    state.molecularFocusMode = "atom";
    focusCameraOn(state.molecularFocusPosition);
  } else if (!atomFocusKey && state.molecularFocusMode === "atom") {
    state.molecularFocusMode = "none";
  }
  state.molecularFocusKey = atomFocusKey;
  state.semanticMagnification = molecularSemanticMagnification(value, focusMesh);
  const viewportHeight = 2 * cameraDistance * Math.tan(THREE.MathUtils.degToRad(state.camera.fov / 2));
  const fovUm = fovMicrometers(value);
  let focusError = 0;
  for (const [scale, group] of state.groups) {
    if (scale === "atomic" && sourceHierarchy) {
      group.userData.targetOpacity = 0;
      continue;
    }
    let objectScale = viewportHeight / (fovUm * LOCAL_UNITS_PER_MICROMETER[scale]);
    const anchor = scaleAnchor(scale, value);
    let target = null;
    const lineageActive = state.focus.tissueIndex >= 0 || state.focus.vesselIndex >= 0;
    if ((scale === "tissue" || scale === "cellular") && lineageActive) {
      target = state.lineageFocusPosition;
    } else if (scale === "molecular") {
      if (sourceHierarchy) objectScale *= state.semanticMagnification;
      target = state.molecularFocusMode === "none" ? state.lineageFocusPosition : state.molecularFocusPosition;
    }
    group.scale.setScalar(objectScale);
    group.position.copy(anchor).multiplyScalar(-objectScale).applyQuaternion(group.quaternion);
    if (target) group.position.add(target);
    group.userData.targetOpacity = scale === "molecular" && sourceHierarchy ? visibility.sourceMolecular : visibility[scale];
    const residual = anchor.clone().multiplyScalar(objectScale).applyQuaternion(group.quaternion).add(group.position);
    if (target) residual.sub(target);
    focusError = Math.max(focusError, residual.length());
  }
  document.body.dataset.cameraDistance = cameraDistance.toFixed(3);
  const requestedScale = scaleForSlider(value);
  const activeGeometryGroup = sourceHierarchy && requestedScale === "atomic" ? state.groups.get("molecular") : state.groups.get(requestedScale);
  const sourceDiameterUm = (state.activeMolecularModel?.structure.radiusNm ?? 0) * 2 / 1000;
  const lensValue = state.semanticMagnification < 10 ? formatNumber(state.semanticMagnification, 1) : Math.round(state.semanticMagnification);
  const lens = visibility.sourceMolecular > 0.02 && state.semanticMagnification > 1.05 ? ` · SOURCE LENS ×${lensValue}` : "";
  const [, unitName] = formatFov(value);
  const scaleReadout = `${unitName} · ${requestedScale.toUpperCase()} · CONTINUOUS${lens}`;
  if (ui["scale-range"].textContent !== scaleReadout) ui["scale-range"].textContent = scaleReadout;
  document.body.dataset.zoomScale = activeGeometryGroup.scale.x.toFixed(4);
  document.body.dataset.lodWeights = SCALE_ORDER.map((scale) => state.groups.get(scale).userData.targetOpacity.toFixed(3)).join(",");
  document.body.dataset.sourceDetail = molecularDetailForSlider(value).toFixed(3);
  document.body.dataset.semanticMagnification = state.semanticMagnification.toFixed(3);
  document.body.dataset.sourceCoverage = (sourceDiameterUm * state.semanticMagnification / fovUm).toFixed(3);
  document.body.dataset.lineageFocus = state.lineageFocusPosition.toArray().map((coordinate) => coordinate.toFixed(6)).join(",");
  document.body.dataset.viewTarget = state.controls.target.toArray().map((coordinate) => coordinate.toFixed(6)).join(",");
  document.body.dataset.lodMode = sourceHierarchy ? "shared-source-hierarchy" : "bounded-fallback";
  document.body.dataset.molecularFocus = state.molecularFocusPosition.toArray().map((coordinate) => coordinate.toFixed(6)).join(",");
  document.body.dataset.focusError = focusError.toExponential(2);
}

function updateRepresentation(scale) {
  if (!scale || !state.data) return;
  const context = contextProfile();
  const composition = compositionProfile();
  const lod = state.data.lod.find((entry) => entry.id === scale);
  const structure = state.activeMolecularModel?.structure;
  const source = structure?.entry;
  const sourceScale = source && (scale === "molecular" || scale === "atomic");
  const fidelity = sourceScale ? source.fidelity : lod.fidelity;
  ui["fidelity-chip"].textContent = fidelity.toUpperCase().replaceAll("_", " ");
  ui["fidelity-chip"].className = `fidelity ${sourceScale ? "derived" : fidelity}`;
  const atomLabel = structure?.labels[state.selectedProteinAtom] ?? "selected atom";
  const atomicNumber = structure?.atomicNumbers[state.selectedProteinAtom];
  const atom = atomicNumber ? atomMetadata(state.selectedProteinAtom) : null;
  ui["representation-name"].textContent = {
    atomic: source ? `${atomLabel} · ${atom.name} · atom-centered source structure` : "Selected insulin residue · dynamic atom neighborhood",
    molecular: source ? `${source.label} · PDB ${source.pdb_id}` : `${context.molecular_name} · loading source structure`,
    cellular: `${composition.name} · ${context.cellular_summary}`,
    tissue: "Dynamic endocrine / exocrine tissue · continuous microvasculature",
  }[scale];
  ui["representation-note"].textContent = source && scale === "atomic"
    ? `${atom.symbol} · Z=${atomicNumber} · ${formatNumber(atom.mass, 3)} u · atom-centered source coordinates · bonds resolved from the same structure`
    : source && scale === "molecular"
      ? `${structure.atomicNumbers.length.toLocaleString()} atoms · ${structure.bonds.length / 2} bonds · source surface → backbone → atoms as field of view narrows`
      : scale === "molecular"
        ? `Loading digest-verified PDB coordinates for ${composition.name}`
        : lod.warning ?? "Evidence-bound representation";
  ui["context-legend"].textContent = `${composition.name} · ${composition.hormone}`;
}

function applyBiologicalContext(contextId) {
  const changed = contextId !== state.contextId;
  state.contextId = contextId;
  const spatialKey = `${contextId}:${state.focus.tissueIndex}:${state.focus.vesselIndex}`;
  if (changed || spatialKey !== state.cellularSpatialKey) {
    applyCellularContext(contextProfile(contextId));
    state.cellularSpatialKey = spatialKey;
  }
  if (changed) applyMolecularContext(contextProfile(contextId));
  document.body.dataset.biologicalContext = contextId;
  updateRepresentation(state.currentScale);
}

function activateScale(scale) {
  if (!SCALE_ORDER.includes(scale)) return;
  state.currentScale = scale;
  document.body.dataset.scale = scale;
  applyMolecularVisibility();
  if (scale === "molecular" && state.activeMolecularModel && !["source-atom", "protein-atom"].includes(state.selected?.kind)) {
    state.selected = { kind: "source-molecule", index: -1 };
    refreshFocusLabels();
  }
  for (const button of document.querySelectorAll<HTMLElement>(".scale-stop")) {
    const active = button.dataset.scale === scale;
    button.classList.toggle("active", active);
    button.setAttribute("aria-pressed", String(active));
  }
  updateRepresentation(scale);
  updateProbe();
}

function setFov(value, notify = false) {
  const bounded = boundFovToFocus(value, notify);
  state.fovValue = bounded;
  input("fov-control").value = String(bounded);
  const [number] = formatFov(bounded);
  const scale = scaleForSlider(bounded);
  ui["scale-name"].textContent = number;
  document.body.dataset.fovUm = fovMicrometers(bounded).toFixed(6);
  updateZoomTransforms(bounded);
  if (scale !== state.currentScale) activateScale(scale);
}

function animateFovTo(value, notify = true, fast = false) {
  const to = boundFovToFocus(value, notify);
  const distance = Math.abs(to - state.fovValue);
  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  state.fovTween = {
    from: state.fovValue,
    to,
    startedAt: performance.now(),
    duration: reducedMotion ? 1 : fast ? THREE.MathUtils.clamp(100 + distance, 130, 340) : THREE.MathUtils.clamp(520 + distance * 2.7, 600, 2200),
  };
}

function showBoundary(message) {
  clearTimeout(state.boundaryTimer);
  ui["boundary-message"].textContent = message;
  ui["boundary-message"].classList.add("visible");
  state.boundaryTimer = setTimeout(() => ui["boundary-message"].classList.remove("visible"), 3600);
}

function currentPickables() {
  return (state.pickables.get(state.currentScale) ?? []).filter((object) => {
    for (let ancestor = object; ancestor; ancestor = ancestor.parent) {
      if (!ancestor.visible) return false;
    }
    return true;
  });
}

function pickSceneEntity(event) {
  const startedAt = performance.now();
  const bounds = state.renderer.domElement.getBoundingClientRect();
  pointer.x = ((event.clientX - bounds.left) / bounds.width) * 2 - 1;
  pointer.y = -((event.clientY - bounds.top) / bounds.height) * 2 + 1;
  raycaster.setFromCamera(pointer, state.camera);
  const pickables = currentPickables();
  const intersections = raycaster.intersectObjects(pickables, false);
  const molecularOverview = state.currentScale === "molecular" && ["composite", "ribbon", "surface"].includes(state.representationMode);
  const selectable = (hit) => hit.object.userData.kind !== "tissue-cell"
    || state.population === "all"
    || state.model.tissue.cell_types[state.decoded.tissueTypes[hit.instanceId]].id === state.population;
  const intersection = intersections.find((hit) => selectable(hit) && hit.object.userData.kind === "nucleus")
    ?? (molecularOverview ? intersections.find((hit) => selectable(hit) && ["source-chain", "source-surface"].includes(hit.object.userData.kind)) : null)
    ?? intersections.find((hit) => selectable(hit) && !["membrane", "cytoskeleton", "vessel-wall", "vessel-lumen", "source-chain", "source-surface"].includes(hit.object.userData.kind))
    ?? intersections.find(selectable) ?? null;
  state.pickSamples[state.pickCursor] = performance.now() - startedAt;
  state.pickCursor = (state.pickCursor + 1) % state.pickSamples.length;
  state.pickCount = Math.min(state.pickCount + 1, state.pickSamples.length);
  recordPickedBinding(intersection);
  return intersection;
}

function cellularFocusLabel(kind) {
  const context = contextProfile();
  if (kind === "granule") return context.cargo_name.toUpperCase();
  if (kind === "protein") return context.molecular_name.toUpperCase();
  return {
    mitochondrion: "MITOCHONDRION",
    receptor: "SURFACE RECEPTOR",
    membrane: "PLASMA MEMBRANE",
    nucleus: "NUCLEUS",
    cytoskeleton: "CYTOSKELETON",
    "endoplasmic-reticulum": "ENDOPLASMIC RETICULUM",
    "lipid-droplet": "LIPID DROPLET",
    "vessel-wall": "ENDOTHELIAL WALL",
    "vessel-lumen": "BLOOD PLASMA",
    erythrocyte: "ERYTHROCYTE",
  }[kind] ?? kind.toUpperCase();
}

function refreshFocusLabels() {
  const labels = focusedCellLabels();
  if (state.focus.cellularKind) {
    labels.push(`${cellularFocusLabel(state.focus.cellularKind)} ${String(state.focus.cellularIndex + 1).padStart(3, "0")}`);
  }
  const model = state.activeMolecularModel?.structure;
  if (state.selected?.kind === "source-molecule" && model) {
    labels.push(`${model.entry.label.toUpperCase()} · PDB ${model.entry.pdb_id}`);
  }
  if (state.focus.atomIndex >= 0) {
    labels.push(model ? `${model.entry.label.toUpperCase()} · PDB ${model.entry.pdb_id}` : "INSULIN 6S34", model?.labels[state.focus.atomIndex] ?? state.model.molecular.labels[state.focus.atomIndex]);
  }
  state.focusLabels = labels;
}

function selectIntersection(hit, drillDown = false) {
  if (!hit) return;
  const kind = hit.object.userData.kind;
  const molecularSelection = ["protein-atom", "source-atom", "atomic-neighborhood", "source-chain", "source-surface"].includes(kind);
  if (!molecularSelection) {
    state.molecularFocusKey = "";
    state.molecularFocusMode = "none";
  }
  let molecularTargetChanged = false;
  if (kind === "tissue-cell") {
    const index = hit.instanceId;
    const type = state.model.tissue.cell_types[state.decoded.tissueTypes[index]];
    const parent = state.decoded.tissueParents[index];
    state.focus = { contextId: type.id, tissueIndex: index, vesselIndex: -1, cellularKind: null, cellularIndex: -1, atomIndex: -1 };
    state.selected = { kind, index, type, parent };
    refreshFocusLabels();
  } else if (kind === "vessel") {
    state.focus = { contextId: "vessel", tissueIndex: -1, vesselIndex: hit.instanceId, cellularKind: null, cellularIndex: -1, atomIndex: -1 };
    state.selected = { kind, index: hit.instanceId };
    refreshFocusLabels();
  } else if (["granule", "mitochondrion", "receptor", "protein", "membrane", "nucleus", "cytoskeleton", "endoplasmic-reticulum", "lipid-droplet", "vessel-wall", "vessel-lumen", "erythrocyte"].includes(kind)) {
    state.focus.cellularKind = kind;
    state.focus.cellularIndex = hit.instanceId ?? 0;
    state.focus.atomIndex = -1;
    state.selected = { kind, index: state.focus.cellularIndex, contextual: hit.object.userData.contextual === true };
    molecularTargetChanged = true;
    refreshFocusLabels();
  } else if (["protein-atom", "source-atom", "atomic-neighborhood"].includes(kind)) {
    const atomIndex = hit.object.userData.atomMap[hit.instanceId];
    state.focus.atomIndex = atomIndex;
    state.selectedProteinAtom = atomIndex;
    state.selected = { kind: state.activeMolecularModel ? "source-atom" : "protein-atom", index: atomIndex };
    rebuildAtomicNeighborhood(atomIndex);
    refreshFocusLabels();
  } else if (kind === "source-chain" || kind === "source-surface") {
    if (drillDown) {
      const point = state.activeMolecularModel.root.worldToLocal(hit.point.clone());
      const atomIndex = nearestAtom(state.activeMolecularModel, point);
      state.focus.atomIndex = atomIndex;
      state.selectedProteinAtom = atomIndex;
      state.selected = { kind: "source-atom", index: atomIndex };
      rebuildAtomicNeighborhood(atomIndex);
    } else {
      const molecular = state.groups.get("molecular");
      state.molecularFocusPosition.copy(hit.point);
      state.molecularFocusAnchor.copy(hit.point);
      molecular.worldToLocal(state.molecularFocusAnchor);
      state.molecularFocusKey = "";
      state.molecularFocusMode = "surface";
      focusCameraOn(state.molecularFocusPosition);
      state.focus.atomIndex = -1;
      state.selected = { kind: "source-molecule", index: hit.object.userData.chainIndex ?? -1 };
    }
    refreshFocusLabels();
  }
  applyBiologicalContext(state.focus.contextId);
  if (molecularTargetChanged) applyMolecularContext(contextProfile());
  updateProbe();
}


function atomMetadata(index) {
  const source = state.activeMolecularModel?.structure;
  const label = source?.labels[index] ?? state.model.molecular.labels[index];
  const [chain = "—", residueNumber = "—", residue = "—", atomName = "—"] = label.split(":");
  const atomicNumber = source?.atomicNumbers[index] ?? state.decoded.atomicNumbers[index];
  const style = sourceAtomicStyle(atomicNumber);
  return {
    index,
    label,
    chain,
    residueNumber,
    residue,
    atomName,
    atomicNumber,
    ...style,
    name: source?.elementNames[index] ?? style.name,
    covalent: source?.covalentRadii[index] ?? atomStyle(atomicNumber).radius,
    vdw: source?.vdwRadii[index] ?? atomStyle(atomicNumber).radius,
  };
}

function probeRows() {
  if (!state.selected) return null;
  const scenario = activeScenario();
  const composition = compositionProfile();
  const context = contextProfile();
  if (state.selected.kind === "tissue-cell") {
    const { index, type, parent } = state.selected;
    return [
      ["Entity", `${type.name} ${String(index + 1).padStart(4, "0")}`],
      ["Compartment", parent === 255 ? "Exocrine / stromal" : `Islet ${parent + 1}`],
      ["Radius", `${formatNumber(state.decoded.tissueRadii[index], 2)} µm`],
      ["Cargo", composition.hormone],
      ["Markers", composition.markers.join(" · ")],
      ["Descendant anatomy", context.cellular_summary],
      ["Scenario", scenario.name],
      ["Cross-scale response", `${formatNumber(state.coupling.tissueResponse * 100, 1)}% · illustrative coupling`],
      ["Evidence", composition.evidence],
      ["Geometry", "Illustrative · literature-constrained"],
    ];
  }
  if (state.selected.kind === "vessel") {
    return [
      ["Entity", `Vessel segment ${state.selected.index + 1}`],
      ["Compartment", "Endothelium / lumen / perivascular space"],
      ["Contents", context.cellular_summary],
      ["Markers", composition.markers.join(" · ")],
      ["Scenario", scenario.name],
      ["Evidence", composition.evidence],
      ["Geometry", "Illustrative continuous microvascular segment"],
    ];
  }
  const cellularKinds = ["granule", "mitochondrion", "receptor", "protein", "membrane", "nucleus", "cytoskeleton", "endoplasmic-reticulum", "lipid-droplet", "vessel-wall", "vessel-lumen", "erythrocyte"];
  if (cellularKinds.includes(state.selected.kind)) {
    const makeup = {
      granule: `${context.cargo_name} · membrane · granule matrix`,
      mitochondrion: "Outer membrane · inner membrane · cristae · matrix",
      receptor: "Transmembrane protein · extracellular and cytosolic domains",
      protein: context.molecular_name,
      membrane: "Phospholipid bilayer · cholesterol · membrane proteins",
      nucleus: "Nuclear envelope · chromatin · DNA · nucleoplasm",
      cytoskeleton: "Actin filaments · intermediate filaments · microtubules",
      "endoplasmic-reticulum": "Membrane cisternae · lumen · ribosome-bound sheets",
      "lipid-droplet": "Neutral-lipid core · phospholipid monolayer · associated proteins",
      "vessel-wall": "Endothelial membrane · glycocalyx · junctional proteins",
      "vessel-lumen": "Plasma · erythrocytes · soluble proteins and ions",
      erythrocyte: "Lipid membrane · spectrin cytoskeleton · hemoglobin-rich cytosol",
    }[state.selected.kind];
    return [
      ["Entity", `${cellularFocusLabel(state.selected.kind)} ${state.selected.index + 1}`],
      ["Parent", focusedCellLabels().slice(0, 3).at(-1)],
      ["Biological context", composition.name],
      ["Made of", makeup],
      ["Molecular descendant", molecularEntry()?.label ?? context.molecular_name],
      ["Motion", state.dynamics ? "GPU equation active" : "Paused"],
      ["Fidelity", state.selected.contextual ? context.molecular_fidelity : "illustrative"],
      ["Geometry", "Compartment-constrained biological model"],
    ];
  }
  if (state.selected.kind === "source-molecule") {
    const source = state.activeMolecularModel.structure;
    const chain = state.selected.index >= 0 ? source.traces[state.selected.index] : null;
    return [
      ["Entity", chain ? `${source.entry.label} · chain ${chain.chain_id}` : source.entry.label],
      ["Structure", `PDB ${source.entry.pdb_id} · ${chain?.polymer_type ?? "complete assembly"}`],
      ["Atoms / bonds", `${source.atomicNumbers.length.toLocaleString()} / ${(source.bonds.length / 2).toLocaleString()}`],
      ["Chains", source.traces.map((trace) => `${trace.chain_id} (${trace.polymer_type})`).join(" · ")],
      ["Physical extent", source.extentNm.map((value) => `${formatNumber(value, 2)} nm`).join(" × ")],
      ["Coordinate fidelity", source.entry.fidelity.replaceAll("_", " ")],
      ["Source digest", source.entry.source.sha256.slice(0, 20)],
      ["Compiled digest", source.entry.sha256.slice(0, 20)],
      ["Source page", source.entry.source_page],
    ];
  }
  if (state.selected.kind === "protein-atom" || state.selected.kind === "source-atom") {
    const index = state.selected.index;
    const source = state.activeMolecularModel?.structure;
    if (source) {
      const metadata = atomMetadata(index);
      const position = currentAtomPosition(index);
      return [
        ["Entity", metadata.label],
        ["Element", `${metadata.name} (${metadata.symbol})`],
        ["Atomic number / mass", `${metadata.atomicNumber} / ${formatNumber(metadata.mass, 3)} u`],
        ["Chain / residue / atom", `${metadata.chain} / ${metadata.residue} ${metadata.residueNumber} / ${metadata.atomName}`],
        ["Centered coordinate", `${formatNumber(position.x, 3)}, ${formatNumber(position.y, 3)}, ${formatNumber(position.z, 3)} nm`],
        ["Covalent / van der Waals radius", `${formatNumber(metadata.covalent * 100, 0)} / ${formatNumber(metadata.vdw * 100, 0)} pm`],
        ["Bonded neighborhood", `${state.groups.get("atomic").userData.atomCount} atoms · source topology`],
        ["Structure", `${source.entry.label} · PDB ${source.entry.pdb_id}`],
        ["Source / compiled digest", `${source.entry.source.sha256.slice(0, 12)} / ${source.entry.sha256.slice(0, 12)}`],
        ["Coordinate fidelity", source.entry.fidelity.replaceAll("_", " ")],
        ["Representation", state.currentScale === "atomic" ? "atom neighborhood · balls + bonds" : state.representationMode.replaceAll("_", " ")],
        ["Source page", source.entry.source_page],
      ];
    }
    const profile = state.model.scientific_compute.profiles.find((entry) => entry.method === "learned_potential" && entry.qualified);
    return [
      ["Entity", state.model.molecular.labels[index]],
      ["Atomic number", String(state.decoded.atomicNumbers[index])],
      ["Structure", "RCSB 6S34 · assembly 1"],
      ["Source", state.model.molecular.source_sha256.slice(0, 16)],
      ["Geometry", "Canonical reconstructed structure"],
      ["Interaction profile", profile.id],
      ["Computed properties", profile.properties.join(" · ")],
      ["Selected profile topology changes", profile.supports_topology_change ? "Qualified" : "Blocked · fixed topology"],
      ["Molecular integrity", `${formatNumber(state.coupling.molecularIntegrity * 100, 1)}% · illustrative coupling`],
    ];
  }
  return null;
}

function updateProbe() {
  ui["focus-path"].textContent = state.focusLabels.join(" › ");
  const cellSelected = state.selected?.kind === "tissue-cell";
  button("ablation-apply").disabled = !cellSelected;
  ui["ablation-apply"].title = cellSelected ? "Ablate the selected tissue cell" : "Select a tissue cell to enable ablation";
  const rows = probeRows();
  if (!rows) {
    ui["entity-probe"].textContent = "Select a cell, organelle, protein, or atom";
    ui["entity-probe"].classList.add("empty-probe");
    return;
  }
  const list = document.createElement("dl");
  list.className = "probe-grid";
  for (const [label, value] of rows) {
    const term = document.createElement("dt");
    const description = document.createElement("dd");
    term.textContent = label;
    description.textContent = value;
    list.append(term, description);
  }
  ui["entity-probe"].replaceChildren(list);
  ui["entity-probe"].classList.remove("empty-probe");
}

function tooltipLabel(hit) {
  if (!hit) return "";
  const kind = hit.object.userData.kind;
  if (hit.object.userData.contextual) return `${contextProfile().molecular_name} element ${(hit.instanceId ?? 0) + 1}`;
  if (kind === "tissue-cell") return `${state.model.tissue.cell_types[state.decoded.tissueTypes[hit.instanceId]].name} ${hit.instanceId + 1}`;
  if (["protein-atom", "source-atom", "atomic-neighborhood"].includes(kind)) {
    const atom = atomMetadata(hit.object.userData.atomMap[hit.instanceId]);
    return `${atom.symbol} · ${atom.name} · Z=${atom.atomicNumber} · ${formatNumber(atom.mass, 3)} u\n${atom.label} · chain ${atom.chain} · ${atom.residue} ${atom.residueNumber}\nCovalent ${formatNumber(atom.covalent * 100, 0)} pm · van der Waals ${formatNumber(atom.vdw * 100, 0)} pm`;
  }
  if (kind === "source-chain" || kind === "source-surface") {
    const source = state.activeMolecularModel.structure;
    const chain = kind === "source-chain" ? source.traces[hit.object.userData.chainIndex] : null;
    return `${source.entry.label} · PDB ${source.entry.pdb_id}\n${chain ? `Chain ${chain.chain_id} · ${chain.polymer_type}` : "Complete molecular surface"}\n${source.atomicNumbers.length.toLocaleString()} atoms · ${(source.bonds.length / 2).toLocaleString()} bonds · ${source.entry.fidelity.replaceAll("_", " ")}`;
  }
  return `${kind.replaceAll("-", " ")} ${(hit.instanceId ?? 0) + 1}`;
}

function descendSelection() {
  if (!state.selected) return;
  if (state.selected.kind === "tissue-cell" || state.selected.kind === "vessel") {
    animateFovTo(SCALE_PRESETS.cellular);
  } else if (state.selected.kind === "protein-atom" || state.selected.kind === "source-atom") {
    animateFovTo(SCALE_PRESETS.atomic);
  } else {
    animateFovTo(SCALE_PRESETS.molecular);
  }
}


function installSceneInteractions() {
  state.renderer.domElement.addEventListener("contextmenu", (event) => event.preventDefault());
  state.renderer.domElement.addEventListener("pointerdown", (event) => {
    state.cameraTween = null;
    state.pointerDown = { x: event.clientX, y: event.clientY };
  });
  state.renderer.domElement.addEventListener("pointermove", (event) => {
    recordBounded(state.phase10.inputTimestamps, performance.now(), PHASE10_SAMPLE_LIMITS.input);
    const hit = pickSceneEntity(event);
    ui["atom-tooltip"].hidden = !hit;
    if (!hit) return;
    ui["atom-tooltip"].textContent = tooltipLabel(hit);
    const bounds = ui.stage.getBoundingClientRect();
    ui["atom-tooltip"].style.left = `${event.clientX - bounds.left + 12}px`;
    ui["atom-tooltip"].style.top = `${event.clientY - bounds.top + 12}px`;
  });
  state.renderer.domElement.addEventListener("pointerleave", () => { ui["atom-tooltip"].hidden = true; });
  state.renderer.domElement.addEventListener("click", (event) => {
    if (event.button !== 0) return;
    const movement = state.pointerDown ? Math.hypot(event.clientX - state.pointerDown.x, event.clientY - state.pointerDown.y) : 0;
    state.pointerDown = null;
    if (movement > 5) return;
    const now = performance.now();
    const hit = pickSceneEntity(event);
    if (!hit) {
      state.lastClickAt = 0;
      state.lastClickKey = "";
      return;
    }
    const key = `${hit.object.uuid}:${hit.instanceId ?? -1}`;
    const doubleClick = key === state.lastClickKey && now - state.lastClickAt < 460;
    selectIntersection(hit, doubleClick);
    if (doubleClick) descendSelection();
    state.lastClickAt = now;
    state.lastClickKey = key;
  });
  state.renderer.domElement.addEventListener("wheel", (event) => {
    event.preventDefault();
    const target = state.fovTween?.to ?? state.fovValue;
    animateFovTo(target + event.deltaY * 0.18, false, true);
  }, { passive: false });
}

function filterTissue() {
  const group = state.groups.get("tissue");
  const selectedType = state.model.tissue.cell_types.findIndex((entry) => entry.id === state.population);
  const baseColors = state.model.tissue.cell_types.map((entry) => new THREE.Color(entry.color));
  for (let index = 0; index < group.userData.cellCount; index += 1) {
    const visible = state.population === "all" || (selectedType >= 0 && state.decoded.tissueTypes[index] === selectedType);
    let color = visible ? baseColors[state.decoded.tissueTypes[index]] : new THREE.Color(0x11191c);
    if (visible && state.intervention.mutated.has(index)) color = new THREE.Color(0xe4528c);
    if (visible && state.intervention.adapted.has(index)) color = new THREE.Color(0x72d8bb);
    if (state.intervention.dead.has(index)) color = new THREE.Color(0x303638);
    group.userData.cells.setColorAt(index, color);
  }
  group.userData.cells.instanceColor.needsUpdate = true;
  group.userData.vessels.visible = state.population === "all" || state.population === "vessel";
  group.userData.cells.visible = state.population !== "vessel";
  group.userData.cargo.visible = state.population !== "vessel";
  group.userData.nuclei.visible = state.population !== "vessel";
  for (const shell of group.userData.compositionShells) shell.visible = state.population === "all" || shell.userData.typeIndex === selectedType;
  state.gpuUploadBytes += group.userData.cellCount * 16;
}

function buildSparkline() {
  const values = state.data.frames.map((frame) => frame.potential_energy_kj_mol);
  const minimum = Math.min(...values);
  const maximum = Math.max(...values);
  const span = Math.max(1e-9, maximum - minimum);
  state.energyPoints = values.map((value, index) => [index / (values.length - 1) * 280, 49 - (value - minimum) / span * 43]);
  const line = state.energyPoints.map(([x, y], index) => `${index ? "L" : "M"}${x.toFixed(2)},${y.toFixed(2)}`).join(" ");
  const spark = ui["energy-spark"];
  const progress = spark.querySelector<SVGPathElement>(".spark-progress");
  spark.querySelector<SVGPathElement>(".spark-line").setAttribute("d", line);
  spark.querySelector<SVGPathElement>(".spark-area").setAttribute("d", `${line} L280,54 L0,54 Z`);
  progress.setAttribute("d", line);
  state.energyPathLength = progress.getTotalLength();
  progress.style.strokeDasharray = String(state.energyPathLength);
}

function buildEquationTerms() {
  const names = Object.keys(state.data.frames[0].energy_terms_kj_mol);
  for (const name of names) {
    const row = document.createElement("div");
    row.className = "equation-term";
    const label = document.createElement("span");
    label.className = "term-name";
    label.textContent = name.replaceAll("Force", "").replaceAll("CMotionRemover", "COM motion");
    const track = document.createElement("span");
    track.className = "term-track";
    const bar = document.createElement("i");
    bar.className = "term-bar";
    const marker = document.createElement("b");
    marker.className = "term-marker";
    track.append(bar, marker);
    const value = document.createElement("strong");
    value.className = "term-value";
    row.append(label, track, value);
    ui["term-list"].append(row);
    const values = state.data.frames.map((frame) => frame.energy_terms_kj_mol[name]);
    const minimum = Math.min(...values);
    const maximum = Math.max(...values);
    const maximumAbsolute = Math.max(...values.map(Math.abs), 1);
    state.termRefs.set(name, { row, bar, marker, value, minimum, maximum, maximumAbsolute, previous: null });
  }
}

function buildInteractionTerms() {
  for (const name of ["ASSOCIATION", "PARTICLE DRIFT", "COUPLING FIELD", "CELLULAR GAIN", "TISSUE RESPONSE", "INTEGRITY"]) {
    const row = document.createElement("div");
    row.className = "equation-term normalized";
    const label = document.createElement("span");
    label.className = "term-name";
    label.textContent = name;
    const track = document.createElement("span");
    track.className = "term-track";
    const bar = document.createElement("i");
    bar.className = "term-bar";
    const marker = document.createElement("b");
    marker.className = "term-marker";
    track.append(bar, marker);
    const value = document.createElement("strong");
    value.className = "term-value";
    row.append(label, track, value);
    ui["interaction-list"].append(row);
    state.interactionRefs.set(name, { row, bar, marker, value, previous: null });
  }
}

function updateDynamicsPanel() {
  const liveInteractions = state.currentScale === "tissue" || state.currentScale === "cellular";
  const key = `${state.currentScale}:${state.sema.sequence}:${state.edit.version}:${state.dynamics}`;
  if (key === state.interactionKey) return;
  state.interactionKey = key;
  ui["term-list"].hidden = liveInteractions;
  ui["interaction-list"].hidden = !liveInteractions;
  ui["dynamics-title"].textContent = liveInteractions ? "LIVE INTERACTIONS" : "REFERENCE DYNAMICS";
  if (!liveInteractions || !state.sema.values) {
    ui["dynamics-source"].innerHTML = "CANONICAL ALA2 · kJ mol<sup>−1</sup>";
    return;
  }
  const [monomer, dimer] = state.sema.values;
  const association = THREE.MathUtils.clamp(2 * dimer / Math.max(1e-9, monomer + 2 * dimer), 0, 1);
  const cytokine = scenarioVector().z;
  const field = THREE.MathUtils.clamp((0.28 + state.coupling.secretionCapacity * 0.5 + state.coupling.tissueResponse * 2 + cytokine * 0.3) / 1.6, 0, 1);
  const profile = contextProfile();
  const entityCount = liveInteractions && state.currentScale === "cellular"
    ? profile.counts.granule + profile.counts.mitochondrion + profile.counts.receptor + profile.counts.protein
    : state.model.tissue.cell_count;
  const values = new Map([
    ["ASSOCIATION", association],
    ["PARTICLE DRIFT", THREE.MathUtils.clamp(field * state.edit.amplitudeScale / 2, 0, 1)],
    ["COUPLING FIELD", field],
    ["CELLULAR GAIN", THREE.MathUtils.clamp(state.coupling.secretionCapacity, 0, 1)],
    ["TISSUE RESPONSE", THREE.MathUtils.clamp(state.coupling.tissueResponse, 0, 1)],
    ["INTEGRITY", THREE.MathUtils.clamp(state.coupling.molecularIntegrity, 0, 1)],
  ]);
  ui["dynamics-source"].textContent = `SEMA S${String(state.sema.sequence).padStart(4, "0")} · ${entityCount.toLocaleString("en-US")} ENTITIES`;
  for (const [name, refs] of state.interactionRefs) {
    const value = values.get(name);
    refs.bar.style.width = `${value * 100}%`;
    refs.marker.style.left = `${value * 100}%`;
    refs.value.textContent = `${formatNumber(value * 100, 1)}%`;
    refs.row.dataset.direction = refs.previous === null || Math.abs(value - refs.previous) < 0.0001 ? "steady" : value < refs.previous ? "falling" : "rising";
    refs.previous = value;
  }
  document.body.dataset.interactionActivity = field.toFixed(6);
  document.body.dataset.interactingEntities = String(entityCount);
}

function updateEvidence() {
  const frame = state.data.frames[state.frameIndex];
  const previous = state.data.frames[Math.max(0, state.frameIndex - 1)];
  const delta = frame.potential_energy_kj_mol - previous.potential_energy_kj_mol;
  const progress = state.frameIndex / Math.max(1, state.data.frames.length - 1);
  const point = state.energyPoints[state.frameIndex];
  const spark = ui["energy-spark"];
  ui["potential-value"].textContent = formatNumber(frame.potential_energy_kj_mol, 1);
  ui["energy-delta"].textContent = `${delta >= 0 ? "+" : ""}${formatNumber(delta, 1)} Δ`;
  ui["energy-delta"].className = Math.abs(delta) < 0.05 ? "steady" : delta < 0 ? "falling" : "rising";
  ui["energy-frame"].textContent = `FRAME ${String(state.frameIndex).padStart(3, "0")} · ${formatNumber(frame.physical_time_ps, 2)} ps`;
  ui["force-value"].textContent = formatNumber(frame.max_force_kj_mol_nm, 1);
  ui["phi-value"].textContent = formatNumber(frame.phi_rad, 3);
  ui["psi-value"].textContent = formatNumber(frame.psi_rad, 3);
  ui["step-value"].textContent = frame.step.toLocaleString("en-US");
  ui["time-value"].textContent = `${formatNumber(frame.physical_time_ps, 3)} ps`;
  ui["frame-counter"].textContent = `${String(state.frameIndex).padStart(3, "0")} / ${String(state.data.frames.length - 1).padStart(3, "0")}`;
  input("timeline").value = String(state.frameIndex);
  ui.timeline.style.setProperty("--timeline-progress", `${progress * 100}%`);
  spark.querySelector<SVGLineElement>(".spark-cursor").setAttribute("x1", point[0]);
  spark.querySelector<SVGLineElement>(".spark-cursor").setAttribute("x2", point[0]);
  spark.querySelector<SVGCircleElement>(".spark-point").setAttribute("cx", point[0]);
  spark.querySelector<SVGCircleElement>(".spark-point").setAttribute("cy", point[1]);
  spark.querySelector<SVGPathElement>(".spark-progress").style.strokeDashoffset = String(state.energyPathLength * (1 - progress));
  for (const [name, refs] of state.termRefs) {
    const termValue = frame.energy_terms_kj_mol[name];
    const width = Math.min(50, Math.abs(termValue) / refs.maximumAbsolute * 50);
    const range = Math.max(1e-9, refs.maximum - refs.minimum);
    const position = (termValue - refs.minimum) / range * 100;
    refs.bar.style.width = `${width}%`;
    refs.bar.style.left = termValue < 0 ? `${50 - width}%` : "50%";
    refs.bar.classList.toggle("negative", termValue < 0);
    refs.marker.style.left = `${position}%`;
    refs.value.textContent = formatNumber(termValue, Math.abs(termValue) < 10 ? 3 : 1);
    refs.row.dataset.direction = refs.previous === null || Math.abs(termValue - refs.previous) < 1e-9 ? "steady" : termValue < refs.previous ? "falling" : "rising";
    refs.previous = termValue;
  }
}

function setFrame(index) {
  state.frameIndex = Math.max(0, Math.min(state.data.frames.length - 1, Math.round(index)));
  updateEvidence();
}

function appendEditHistory(command: string, version: number) {
  state.editHistory.unshift({ version, text: command });
  state.editHistory.length = Math.min(state.editHistory.length, 4);
  ui["edit-history"].replaceChildren(...state.editHistory.map((entry) => {
    const item = document.createElement("li");
    const versionLabel = document.createElement("span");
    const text = document.createElement("span");
    versionLabel.textContent = `E${String(entry.version).padStart(3, "0")}`;
    text.textContent = entry.text;
    item.append(versionLabel, text);
    return item;
  }));
}

function projectProgramResult(result: ProgramResult, command: string) {
  const signals = result.program.signals;
  state.sema.program = result.program;
  state.edit = {
    ...initialEditState(),
    version: result.program.state_version,
    motionScale: signals.amplitude,
    amplitudeScale: signals.amplitude,
    morphologyScale: signals.morphology,
    attraction: signals.attraction,
    molecularTemperature: signals.molecular_temperature,
    bondStiffness: signals.bond_stiffness,
    signalOverrides: [signals.glucose / 20, signals.oxygen / 12, signals.cytokine, null],
    structuralEdits: result.molecular?.structure.structural_edits ?? state.sema.molecular?.structure.structural_edits ?? 0,
    command,
  };
  if (result.molecular) {
    state.sema.molecular = result.molecular;
    state.sema.molecularIntegrity = result.molecular.integrity;
    if (syncActiveMolecularSession(result.molecular)) {
      state.pickables.set("molecular", state.activeMolecularModel.pickables);
      state.pickables.set("atomic", state.activeMolecularModel.atomicPickables);
      if (state.currentScale === "atomic") rebuildAtomicNeighborhood(state.selectedProteinAtom);
      applyMolecularVisibility();
    }
  }
  state.dynamics = true;
  state.playing = true;
  updateMultiscaleCoupling();
  updateDynamicUniforms();
  ui["force-toggle"].textContent = "SEMA DYNAMICS ON";
  ui["force-toggle"].setAttribute("aria-pressed", "true");
  ui["play-toggle"].classList.remove("paused");
  ui["edit-status"].classList.remove("rejected");
  ui["edit-status"].querySelector("strong").textContent = `E${String(state.edit.version).padStart(3, "0")} · SEMA COMMITTED`;
  ui["edit-status"].querySelector("small").textContent = `${result.summary.length} bounded operation${result.summary.length === 1 ? "" : "s"} committed by Sema; scientific validation status is unchanged.`;
  ui["edit-equation"].textContent = result.summary.join("  ·  ");
  document.body.classList.add("simulation-running");
  document.body.dataset.editVersion = String(state.edit.version);
  document.body.dataset.editStatus = "sema-committed";
  appendEditHistory(command, state.edit.version);
  updateProbe();
}

async function submitBiologicalEdit(command: string) {
  const normalized = command.trim();
  if (!normalized) throw new Error("Describe a bounded biological program");
  if (!state.sema.program) throw new Error("Sema programming state is unavailable");
  const result = await runSemaTransaction(() => semaClient.program({
    program_state_version: state.sema.program.state_version,
    molecular_state_version: state.sema.molecular?.state_version,
    command: normalized,
  }));
  projectProgramResult(result, normalized);
}

async function resetLiveEdit() {
  await submitBiologicalEdit("reset simulation");
}

function rejectBiologicalEdit(error: unknown) {
  const message = error instanceof SemaApiError ? `${error.code} · ${error.message}` : error instanceof Error ? error.message : String(error);
  ui["edit-status"].classList.add("rejected");
  ui["edit-status"].querySelector("strong").textContent = "SEMA PROGRAM REJECTED";
  ui["edit-status"].querySelector("small").textContent = message;
  ui["edit-equation"].textContent = "state unchanged";
  document.body.dataset.editStatus = "rejected";
  showBoundary(message);
}

function validPhysiologyObservation(observation: PhysiologyObservation) {
  return observation?.schema === "sema.metabolic-immune-observation/v1"
    && observation.technical_pass === true
    && observation.scientific_validated === false
    && Array.isArray(observation.state)
    && observation.state.length === 7
    && observation.state.every(Number.isFinite)
    && Number.isFinite(observation.model_time_days)
    && Number.isFinite(observation.glucose_millimolar)
    && Number.isFinite(observation.insulin_micro_u_ml)
    && Number.isFinite(observation.native_beta_mass_mg)
    && Number.isFinite(observation.graft_beta_mass_mg)
    && observation.beta_function_fraction >= 0
    && observation.beta_function_fraction <= 1.5
    && observation.immune_effector_fraction >= 0
    && observation.immune_effector_fraction <= 1;
}

function updatePhysiologyObservation(observation: PhysiologyObservation) {
  if (!validPhysiologyObservation(observation)) throw new Error("Sema physiology observation failed its numerical contract");
  state.sema.physiology = observation;
  ui["physiology-time"].textContent = formatNumber(observation.model_time_days, observation.model_time_days < 1 ? 4 : 2);
  ui["physiology-glucose"].textContent = formatNumber(observation.glucose_millimolar, 2);
  ui["physiology-insulin"].textContent = formatNumber(observation.insulin_micro_u_ml, 1);
  ui["physiology-beta"].textContent = formatNumber(observation.native_beta_mass_mg, 1);
  ui["physiology-immune"].textContent = formatNumber(observation.immune_effector_fraction, 3);
  ui["physiology-graft"].textContent = formatNumber(observation.graft_beta_mass_mg, 1);
  ui["physiology-solver"].textContent = `${observation.integration_method.toUpperCase()} · ${observation.integration_steps_accepted} ACCEPTED`;
  document.body.dataset.physiologyModelTimeDays = observation.model_time_days.toFixed(6);
  document.body.dataset.physiologyGlucoseMillimolar = observation.glucose_millimolar.toFixed(6);
  document.body.dataset.physiologyInsulinMicroUml = observation.insulin_micro_u_ml.toFixed(6);
  document.body.dataset.physiologyBetaMassMg = observation.native_beta_mass_mg.toFixed(6);
  document.body.dataset.physiologyImmuneEffector = observation.immune_effector_fraction.toFixed(6);
  document.body.dataset.physiologyGraftMassMg = observation.graft_beta_mass_mg.toFixed(6);
}

async function applyScenario(index: number) {
  const scenario = state.model.scenarios[index];
  if (!scenario || !Array.isArray(scenario.program_operations) || !state.sema.program) throw new Error("Scenario has no bounded Sema program");
  const result = await runSemaTransaction(() => semaClient.program({
    program_state_version: state.sema.program.state_version,
    molecular_state_version: state.sema.molecular?.state_version,
    operations: scenario.program_operations,
  }));
  state.scenarioIndex = index;
  input("scenario-control").value = scenario.id;
  document.body.dataset.scenario = scenario.id;
  projectProgramResult(result, `scenario · ${scenario.name}`);
}

function validateAssistantProposal(proposal: CodexProposal) {
  const capabilities = state.sema.status?.programming_capabilities;
  if (
    proposal?.schema !== "sema.biological-llm-proposal/v1"
    || proposal.provider !== "Cortex"
    || proposal.harness !== "omp"
    || proposal.model !== "openai-codex/gpt-5.6-sol"
    || proposal.requires_explicit_apply !== true
    || proposal.scientific_validated !== false
    || !Array.isArray(proposal.operations)
    || proposal.operations.length < 1
    || proposal.operations.length > 6
    || !capabilities
  ) throw new Error("Cortex proposal failed its identity or bounded-operation contract");
  for (const operation of proposal.operations) {
    const bounds = operation.kind === "set_signal"
      ? capabilities.signals[operation.name]
      : operation.kind === "set_parameter"
        ? capabilities.parameters[operation.name]
        : null;
    if (!bounds || !Number.isFinite(operation.value) || operation.value < bounds[0] || operation.value > bounds[1]) {
      throw new Error(`Cortex proposal operation ${operation.name} is outside the Sema contract`);
    }
  }
}

function renderAssistantProposal(proposal: CodexProposal) {
  ui["assistant-proposal"].hidden = false;
  ui["assistant-summary"].textContent = proposal.summary;
  ui["assistant-rationale"].textContent = proposal.rationale;
  ui["assistant-operations"].replaceChildren(...proposal.operations.map((operation) => {
    const item = document.createElement("li");
    item.textContent = `${operation.kind} · ${operation.name} = ${operation.value} ${operation.unit}`;
    return item;
  }));
  ui["assistant-warning"].textContent = [...proposal.assumptions, ...proposal.warnings].join(" · ");
  document.body.dataset.assistantStatus = "proposed";
}

async function requestAssistantProposal() {
  const prompt = input("edit-input").value.trim();
  if (!prompt) throw new Error("Describe the simulation change for GPT-5.6-Sol");
  if (!state.sema.program || !state.sema.physiology) throw new Error("Sema program and physiology state are unavailable");
  button("edit-propose").disabled = true;
  ui["assistant-proposal"].hidden = false;
  ui["assistant-summary"].textContent = "GOVERNED PROPOSAL RUNNING";
  ui["assistant-rationale"].textContent = "Cortex proposal-only harness · no executable code · no live-state mutation";
  ui["assistant-operations"].replaceChildren();
  ui["assistant-warning"].textContent = "";
  document.body.dataset.assistantStatus = "running";
  try {
    const result = await semaClient.proposeCortex({
      prompt,
      scenario_id: activeScenario().id,
      program: state.sema.program,
      physiology: state.sema.physiology,
    });
    validateAssistantProposal(result);
    state.assistantProposal = result;
    renderAssistantProposal(result);
  } finally {
    button("edit-propose").disabled = false;
  }
}

async function applyAssistantProposal() {
  const proposal = state.assistantProposal;
  if (!proposal || !state.sema.program) throw new Error("No bounded Cortex proposal is awaiting apply");
  validateAssistantProposal(proposal);
  button("assistant-apply").disabled = true;
  try {
    const operations = proposal.operations.map(({ unit: _, ...operation }) => operation);
    const result = await runSemaTransaction(() => semaClient.program({
      program_state_version: state.sema.program.state_version,
      molecular_state_version: state.sema.molecular?.state_version,
      operations,
    }));
    projectProgramResult(result, `GPT-5.6-Sol · ${proposal.summary}`);
    state.assistantProposal = null;
    ui["assistant-proposal"].hidden = true;
    document.body.dataset.assistantStatus = "applied";
  } finally {
    button("assistant-apply").disabled = false;
  }
}

function bindMeasuredReference() {
  const source = state.data.measurement_sources[0];
  image("measurement-thumb").src = source.preview_url;
  image("measurement-image").src = source.preview_url;
  ui["measurement-title"].textContent = source.title;
  ui["measurement-modality"].textContent = `MEASURED · ${source.modality.toUpperCase()}`;
  ui["measurement-attribution"].textContent = `${source.attribution}. ${source.warning}`;
  ui["measurement-pixel-size"].textContent = `${formatNumber(source.pixel_size_nm, 3)} nm/px`;
  ui["measurement-image-id"].textContent = `IDR image ${source.image_id} · ${source.dimensions_px[0].toLocaleString("en-US")} × ${source.dimensions_px[1].toLocaleString("en-US")} px`;
  ui["measurement-license"].textContent = source.license;
  link("measurement-deep-zoom").href = source.deep_zoom_url;
  ui["measurement-open"].addEventListener("click", () => dialog("measurement-dialog").showModal());
}

function setTopologyVisibility(kind, visible) {
  state.visibility[kind] = visible;
  const molecular = state.groups.get("molecular");
  if (state.activeMolecularModel) {
    applyMolecularVisibility();
  } else {
    if (kind === "atoms") molecular.userData.contextBeads.visible = visible;
    else molecular.userData.contextBonds.visible = visible;
  }
  const atomic = state.groups.get("atomic");
  if (kind === "atoms") for (const mesh of atomic.userData.atomMeshes) mesh.visible = visible;
  else atomic.userData.bonds.visible = visible;
  const button = ui[`${kind}-toggle`];
  button.setAttribute("aria-pressed", String(visible));
  button.textContent = `${kind.toUpperCase()} ${visible ? "ON" : "OFF"}`;
}

function validPopulationState(population) {
  return population?.schema === "sema.biological-population-state/v2"
    && Number.isInteger(population.total_cells)
    && Number.isInteger(population.viable_cells)
    && Number.isInteger(population.dead_cells)
    && Number.isInteger(population.mutated_cells)
    && Number.isInteger(population.adapted_cells)
    && population.total_cells > 0
    && population.viable_cells + population.dead_cells === population.total_cells
    && population.mutated_cells >= 0
    && population.mutated_cells <= population.viable_cells
    && population.adapted_cells >= 0
    && population.adapted_cells <= population.viable_cells
    && population.scientific_validated === false
    && ["none", "population", "tissue-cell", "vessel", "granule", "mitochondrion", "receptor", "protein", "protein-atom", "source-atom", "membrane", "nucleus", "cytoskeleton", "endoplasmic-reticulum", "lipid-droplet", "vessel-wall", "vessel-lumen", "erythrocyte"].includes(population.affected_kind);
}
async function runSemaTransaction(operation) {
  const sema = state.sema;
  const previous = sema.pending;
  let release;
  const turn = new Promise((resolve) => { release = resolve; });
  sema.pending = turn;
  if (previous) await previous;
  try {
    return await operation();
  } finally {
    release();
    if (sema.pending === turn) sema.pending = null;
  }
}

function recordSemaContention(error) {
  const sema = state.sema;
  sema.recoveries += 1;
  sema.contentionAt = performance.now();
  document.body.dataset.semaConflictRecoveries = String(sema.recoveries);
  document.body.dataset.semaSync = "contended";
  document.body.dataset.semaTransientError = error instanceof Error ? error.message : String(error);
}

function clearSemaContention() {
  state.sema.contentionAt = 0;
  document.body.dataset.semaSync = "live";
  delete document.body.dataset.semaTransientError;
}

function isSemaStateConflict(error) {
  return error instanceof SemaApiError && (error.code === "LiveStateConflict" || error.code === "MolecularStateConflict")
    || error instanceof Error && (error.name === "LiveStateConflict" || error.name === "MolecularStateConflict");
}

async function postSemaTransition(path, createPayload) {
  for (let attempt = 0; attempt < 8; attempt += 1) {
    const payload = createPayload();
    const response = await fetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    const result = await response.json();
    if (response.ok) return { payload, result };
    if (response.status !== 409 || result.error !== "LiveStateConflict") throw new Error(result.detail ?? `Sema transition failed (${response.status})`);
    recordSemaContention(result.detail);
    const { promise, resolve } = Promise.withResolvers<void>();
    setTimeout(resolve, 8 + attempt * 11);
    await promise;
    await loadSemaStatus(state.sema.status.scene_sha256);
  }
  const error = new Error("Sema-owned state kept advancing during this action");
  error.name = "LiveStateConflict";
  throw error;
}

function growIndexSet(target, count, seed, blocked = new Set()) {
  while (target.size > count) target.delete([...target].at(-1));
  let cursor = 0;
  while (target.size < count && cursor < state.model.tissue.cell_count * 2) {
    const index = (seed + cursor * 37) % state.model.tissue.cell_count;
    if (!blocked.has(index)) target.add(index);
    cursor += 1;
  }
}

function reconcilePopulationVisuals(population) {
  if (!validPopulationState(population)) throw new Error("Sema population state violated its contract");
  state.sema.population = population;
  ui["viable-count"].textContent = population.viable_cells.toLocaleString("en-US");
  ui["mutated-count"].textContent = population.mutated_cells.toLocaleString("en-US");
  ui["adapted-count"].textContent = population.adapted_cells.toLocaleString("en-US");
  ui["injected-count"].textContent = `${formatNumber(population.injected_micromolar, 2)} µM`;
  document.body.dataset.viableCells = String(population.viable_cells);
  document.body.dataset.deadCells = String(population.dead_cells);
  document.body.dataset.mutatedCells = String(population.mutated_cells);
  document.body.dataset.adaptedCells = String(population.adapted_cells);
  document.body.dataset.injectedMicromolar = population.injected_micromolar.toFixed(6);
  const signature = [population.viable_cells, population.mutated_cells, population.adapted_cells, population.affected_kind, population.affected_index].join(":");
  if (signature === state.intervention.visualSignature || !state.model) return;
  state.intervention.visualSignature = signature;
  const seed = Math.max(0, population.affected_index);
  growIndexSet(state.intervention.dead, population.dead_cells, seed + 11);
  growIndexSet(state.intervention.mutated, population.mutated_cells, seed + 3, state.intervention.dead);
  growIndexSet(state.intervention.adapted, population.adapted_cells, seed + 7, state.intervention.dead);
  const group = state.groups.get("tissue");
  if (!group) return;
  const cells = group.userData.cells;
  const baseColors = state.model.tissue.cell_types.map((entry) => new THREE.Color(entry.color));
  for (let index = 0; index < state.model.tissue.cell_count; index += 1) {
    let color = baseColors[state.decoded.tissueTypes[index]];
    if (state.intervention.mutated.has(index)) color = new THREE.Color(0xe4528c);
    if (state.intervention.adapted.has(index)) color = new THREE.Color(0x72d8bb);
    if (state.intervention.dead.has(index)) color = new THREE.Color(0x303638);
    cells.setColorAt(index, color);
  }
  cells.instanceColor.needsUpdate = true;
  for (const index of state.intervention.dead) {
    if (state.intervention.collapsed.has(index)) continue;
    for (const mesh of [group.userData.cells, group.userData.cargo, group.userData.nuclei]) {
      mesh.getMatrixAt(index, dummy.matrix);
      dummy.matrix.decompose(dummy.position, dummy.quaternion, dummy.scale);
      dummy.scale.multiplyScalar(0.58);
      dummy.updateMatrix();
      mesh.setMatrixAt(index, dummy.matrix);
      mesh.instanceMatrix.needsUpdate = true;
    }
    state.intervention.collapsed.add(index);
  }
}

function translateInstance(mesh, index, direction) {
  if (!mesh || index < 0 || index >= mesh.count) return;
  mesh.getMatrixAt(index, dummy.matrix);
  dummy.matrix.decompose(dummy.position, dummy.quaternion, dummy.scale);
  dummy.position.add(direction);
  dummy.updateMatrix();
  mesh.setMatrixAt(index, dummy.matrix);
  mesh.instanceMatrix.needsUpdate = true;
}

function selectionScale(selection) {
  if (!selection) return state.currentScale;
  if (selection.contextual) return "molecular";
  if (selection.kind === "tissue-cell" || selection.kind === "vessel") return "tissue";
  if (selection.kind === "protein-atom" || selection.kind === "source-atom") return state.currentScale === "atomic" ? "atomic" : "molecular";
  return "cellular";
}

function selectedEntityPosition(selection) {
  if (!selection) return new THREE.Vector3();
  if (selection.contextual) return vectorAt(state.groups.get("molecular").userData.contextPositions, selection.index);
  if (selection.kind === "tissue-cell") return vectorAt(state.decoded.tissuePositions, selection.index, 1 / 50);
  if (selection.kind === "vessel") {
    const offset = selection.index * 6;
    return new THREE.Vector3(
      (state.decoded.vesselEdges[offset] + state.decoded.vesselEdges[offset + 3]) / 100,
      (state.decoded.vesselEdges[offset + 1] + state.decoded.vesselEdges[offset + 4]) / 100,
      (state.decoded.vesselEdges[offset + 2] + state.decoded.vesselEdges[offset + 5]) / 100,
    );
  }
  const mesh = cellularObjectMesh(selection.kind);
  if (mesh?.userData.contextPositions) return vectorAt(mesh.userData.contextPositions, selection.index);
  if ((selection.kind === "protein-atom" || selection.kind === "source-atom") && state.currentScale === "molecular") return currentAtomPosition(selection.index);
  if (mesh?.position) return mesh.position.clone();
  return new THREE.Vector3();
}

function forceDirection(selection, magnitude) {
  const atomSelected = selection.kind === "protein-atom" || selection.kind === "source-atom";
  const group = state.groups.get(atomSelected ? "molecular" : selectionScale(selection));
  group.updateWorldMatrix(true, false);
  return state.camera.getWorldDirection(new THREE.Vector3())
    .transformDirection(group.matrixWorld.clone().invert())
    .multiplyScalar(magnitude * 0.0035);
}

function projectForce(selection, magnitude) {
  const direction = forceDirection(selection, magnitude);
  if (selection.kind === "tissue-cell") {
    const tissue = state.groups.get("tissue");
    for (const mesh of [tissue.userData.cells, tissue.userData.cargo, tissue.userData.nuclei]) translateInstance(mesh, selection.index, direction);
    const shell = tissue.userData.compositionShells[state.decoded.tissueTypes[selection.index]];
    translateInstance(shell, shell.userData.cellMap.indexOf(selection.index), direction);
    const offset = selection.index * 3;
    for (let axis = 0; axis < 3; axis += 1) state.decoded.tissuePositions[offset + axis] += direction.getComponent(axis) * 50;
  } else if (selection.kind === "vessel") {
    const { walls, lumens, erythrocytes } = state.groups.get("tissue").userData.vessels.userData;
    translateInstance(walls, selection.index, direction);
    translateInstance(lumens, selection.index, direction);
    translateInstance(erythrocytes, selection.index * 2, direction);
    translateInstance(erythrocytes, selection.index * 2 + 1, direction);
    const offset = selection.index * 6;
    for (let axis = 0; axis < 6; axis += 1) state.decoded.vesselEdges[offset + axis] += direction.getComponent(axis % 3) * 50;
  } else if (selection.contextual) {
    const molecular = state.groups.get("molecular");
    translateInstance(molecular.userData.contextBeads, selection.index, direction);
    const offset = selection.index * 3;
    for (let axis = 0; axis < 3; axis += 1) molecular.userData.contextPositions[offset + axis] += direction.getComponent(axis);
    updateContextBonds();
  } else if (selection.kind === "source-atom" || selection.kind === "protein-atom") {
    return;
  } else {
    const mesh = cellularObjectMesh(selection.kind);
    if (mesh?.isInstancedMesh) {
      translateInstance(mesh, selection.index, direction);
      const offset = selection.index * 3;
      if (mesh.userData.contextPositions) {
        for (let axis = 0; axis < 3; axis += 1) mesh.userData.contextPositions[offset + axis] += direction.getComponent(axis);
      }
    } else if (mesh) {
      mesh.position.add(direction);
    }
  }
}

function projectInjection(molecule, dose, selection) {
  const group = state.groups.get(selectionScale(selection));
  const count = Math.min(64, Math.ceil(dose * 2) + 8);
  const colors = { insulin: 0x66d5d6, glucose: 0xe0ba65, cytokine: 0xec6885, oxygen: 0x8eb6ff };
  const mesh = new THREE.InstancedMesh(
    new THREE.SphereGeometry(0.035, 8, 6),
    makeMaterial({ color: colors[molecule], emissive: colors[molecule], emissiveIntensity: 0.42, roughness: 0.32, opacity: 0.9 }, 0.9),
    count,
  );
  mesh.name = `injected-${molecule}`;
  const center = selectedEntityPosition(selection);
  for (let index = 0; index < count; index += 1) {
    const radius = 0.4 + (index % 7) * 0.09;
    dummy.position.set(Math.sin(index * 2.4) * radius, Math.cos(index * 1.7) * radius * 0.7, Math.sin(index * 0.91) * radius).add(center);
    dummy.scale.setScalar(0.7 + (index % 3) * 0.16);
    dummy.quaternion.identity();
    dummy.updateMatrix();
    mesh.setMatrixAt(index, dummy.matrix);
  }
  mesh.instanceMatrix.needsUpdate = true;
  group.add(mesh);
  state.intervention.injections.push(mesh);
  if (state.intervention.injections.length > 4) state.intervention.injections.shift().removeFromParent();
}

async function submitIntervention(kind) {
  const selection = state.selected ? { ...state.selected } : null;
  let targetIndex = selection?.index ?? -1;
  let targetKind = selection?.kind ?? "population";
  if (kind === "force" && !selection) throw new Error("Select an entity before applying force");
  if (kind === "force" && (selection.kind === "source-atom" || selection.kind === "protein-atom") && !state.activeMolecularModel) {
    throw new Error("Load the Sema molecular source before applying atom force");
  }
  if (kind === "ablate" && selection?.kind !== "tissue-cell") throw new Error("Select a tissue cell before ablation");
  if (kind === "mutate" && selection?.kind !== "tissue-cell") {
    targetIndex = 0;
    targetKind = "population";
  }
  const magnitude = kind === "force" ? Number(input("force-magnitude").value) : 0;
  const amount = kind === "inject" ? Number(input("molecule-dose").value) : 0;
  const molecule = input("molecule-kind").value;
  const mutation = input("mutation-kind").value;
  const seedCells = kind === "mutate" ? Number(input("mutation-seeds").value) : 0;
  return runSemaTransaction(async () => {
    const { payload, result: status } = await postSemaTransition("/api/sema/intervene", () => ({
      state_version: state.sema.stateVersion,
      kind,
      target_index: targetIndex,
      target_kind: targetKind,
      magnitude,
      amount,
      molecule,
      mutation,
      seed_cells: seedCells,
    }));
    validateSemaStatus(status, state.sema.status.scene_sha256);
    if (status.state_version !== payload.state_version + 1) throw new Error("Sema intervention failed its version contract");
    state.sema.status = status;
    state.sema.values = [...status.state];
    state.sema.sequence = status.sequence;
    state.sema.stateVersion = status.state_version;
    state.sema.program = status.program;
    state.sema.molecular = status.molecular;
    clearSemaFault();
    clearSemaContention();
    if (kind === "force" && (selection.kind === "source-atom" || selection.kind === "protein-atom")) {
      const direction = forceDirection(selection, magnitude).divideScalar(state.activeMolecularModel.structure.unitScale);
      const result = await semaClient.program({
        program_state_version: state.sema.program.state_version,
        molecular_state_version: state.sema.molecular.state_version,
        operations: [{
          kind: "translate_atom",
          atom_index: selection.index,
          delta_angstrom: [direction.x, direction.y, direction.z],
        }],
      });
      projectProgramResult(result, `force atom ${selection.index + 1}`);
      state.representationMode = "ball_stick";
      applyMolecularVisibility();
      ui["structure-source"].textContent = `PDB ${state.activeMolecularModel.structure.entry.pdb_id} · Sema coordinate edit · derived ribbon/surface hidden`;
    } else if (kind === "force") projectForce(selection, magnitude);
    if (kind === "inject") projectInjection(molecule, amount, selection);
    if (kind === "mutate" && targetKind === "tissue-cell") state.intervention.mutated.add(targetIndex);
    if (kind === "ablate") state.intervention.dead.add(targetIndex);
    state.intervention.visualSignature = "";
    reconcilePopulationVisuals(status.population);
    updatePhysiologyObservation(status.physiology);
    ui["intervention-status"].textContent = `Sema committed ${kind} at state V${status.state_version}; stress ${formatNumber(status.population.stress_fraction * 100, 2)}%.`;
    document.body.dataset.semaStateVersion = String(status.state_version);
    updateProbe();
  });
}


function installInterface() {
  bindMeasuredReference();
  const currentOption = document.createElement("option");
  currentOption.value = currentScenario.id;
  currentOption.textContent = currentScenario.name;
  currentOption.selected = true;
  ui["scenario-control"].append(currentOption);
  for (const scenario of state.model.scenarios) {
    const option = document.createElement("option");
    option.value = scenario.id;
    option.textContent = scenario.name;
    ui["scenario-control"].append(option);
  }
  ui["scenario-control"].addEventListener("change", async () => {
    try {
      if (input("scenario-control").value === currentScenario.id) {
        state.scenarioIndex = -1;
        document.body.dataset.scenario = currentScenario.id;
        updateDynamicUniforms();
        updateProbe();
        return;
      }
      const index = state.model.scenarios.findIndex((scenario) => scenario.id === input("scenario-control").value);
      await applyScenario(index);
      updateDynamicUniforms();
      updateProbe();
    } catch (error) {
      rejectBiologicalEdit(error);
    }
  });
  for (const button of document.querySelectorAll<HTMLElement>(".scale-stop")) button.addEventListener("click", () => animateFovTo(SCALE_PRESETS[button.dataset.scale]));
  ui["fov-control"].addEventListener("input", () => {
    state.fovTween = null;
    setFov(input("fov-control").value, true);
  });
  ui["play-toggle"].addEventListener("click", () => {
    state.playing = !state.playing;
    ui["play-toggle"].classList.toggle("paused", !state.playing);
    ui["play-toggle"].setAttribute("aria-label", state.playing ? "Pause trajectory" : "Play trajectory");
  });
  input("timeline").max = String(state.data.frames.length - 1);
  ui.timeline.addEventListener("input", () => {
    state.playing = false;
    ui["play-toggle"].classList.add("paused");
    state.simulationTime = Number(input("timeline").value) / 24;
    setFrame(input("timeline").value);
  });
  ui["speed-toggle"].addEventListener("click", () => {
    const speeds = [0.5, 1, 2];
    state.playbackSpeed = speeds[(speeds.indexOf(state.playbackSpeed) + 1) % speeds.length];
    ui["speed-toggle"].textContent = `${state.playbackSpeed}×`;
  });
  ui["force-toggle"].addEventListener("click", () => {
    state.dynamics = !state.dynamics;
    ui["force-toggle"].textContent = state.dynamics ? "SEMA DYNAMICS ON" : "SEMA DYNAMICS OFF";
    ui["force-toggle"].setAttribute("aria-pressed", String(state.dynamics));
  });
  ui["atoms-toggle"].addEventListener("click", () => setTopologyVisibility("atoms", !state.visibility.atoms));
  ui["bonds-toggle"].addEventListener("click", () => setTopologyVisibility("bonds", !state.visibility.bonds));
  ui["representation-controls"].addEventListener("click", (event) => {
    const button = (event.target as Element).closest<HTMLElement>("[data-molecular-mode]");
    if (!button) return;
    if (state.activeMolecularModel?.root.userData.sourceGeometryEdited && ["composite", "ribbon", "surface"].includes(button.dataset.molecularMode)) {
      showBoundary("Derived ribbon and surface remain hidden after a Sema coordinate edit");
      return;
    }
    state.representationMode = button.dataset.molecularMode;
    applyMolecularVisibility();
    updateProbe();
  });
  ui["ribbon-opacity"].addEventListener("input", () => {
    state.ribbonOpacity = Number(input("ribbon-opacity").value) / 100;
    ui["ribbon-opacity-value"].textContent = `${Math.round(state.ribbonOpacity * 100)}%`;
    applyMolecularVisibility();
  });
  ui["force-magnitude"].addEventListener("input", () => {
    const magnitude = Number(input("force-magnitude").value);
    ui["force-magnitude-value"].textContent = `${magnitude > 0 ? "+" : ""}${magnitude} pN`;
  });
  for (const [id, kind] of [["force-tool", "force"], ["molecule-inject", "inject"], ["mutation-apply", "mutate"], ["ablation-apply", "ablate"]]) {
    ui[id].addEventListener("click", async () => {
      try {
        await submitIntervention(kind);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        ui["intervention-status"].textContent = `REJECTED · ${message}`;
        showBoundary(message);
      }
    });
  }
  ui["slice-control"].addEventListener("input", () => {
    state.cutaway = Number(input("slice-control").value) / 100;
    ui["slice-value"].textContent = `${input("slice-control").value}%`;
    state.clippingPlane.constant = -10 + state.cutaway * 110;
  });
  ui["opacity-control"].addEventListener("input", () => {
    state.contextOpacity = Number(input("opacity-control").value) / 100;
    ui["opacity-value"].textContent = `${input("opacity-control").value}%`;
  });
  ui["segment-control"].addEventListener("change", () => {
    state.population = input("segment-control").value;
    filterTissue();
  });
  ui["edit-form"].addEventListener("submit", async (event) => {
    event.preventDefault();
    try {
      await submitBiologicalEdit(input("edit-input").value);
    } catch (error) {
      rejectBiologicalEdit(error);
    }
  });
  ui["edit-reset"].addEventListener("click", async () => {
    try {
      await resetLiveEdit();
    } catch (error) {
      rejectBiologicalEdit(error);
    }
  });
  ui["edit-propose"].addEventListener("click", async () => {
    try {
      await requestAssistantProposal();
    } catch (error) {
      state.assistantProposal = null;
      ui["assistant-proposal"].hidden = false;
      ui["assistant-summary"].textContent = "CORTEX PROPOSAL REJECTED";
      ui["assistant-rationale"].textContent = error instanceof Error ? error.message : String(error);
      ui["assistant-operations"].replaceChildren();
      ui["assistant-warning"].textContent = "Live Sema state was not changed.";
      document.body.dataset.assistantStatus = "rejected";
    }
  });
  ui["assistant-apply"].addEventListener("click", async () => {
    try {
      await applyAssistantProposal();
    } catch (error) {
      rejectBiologicalEdit(error);
    }
  });
  ui["assistant-dismiss"].addEventListener("click", () => {
    state.assistantProposal = null;
    ui["assistant-proposal"].hidden = true;
    document.body.dataset.assistantStatus = "dismissed";
  });
  for (const button of document.querySelectorAll<HTMLElement>("[data-edit-example]")) {
    button.addEventListener("click", () => {
      input("edit-input").value = button.dataset.editExample;
      ui["edit-input"].focus();
    });
  }
  installSceneInteractions();
}

function updateCellularDynamics() {
  const group = state.groups.get("cellular");
  if (!group) return;
  const betaType = state.model.tissue.cell_types.findIndex((entry) => entry.id === "beta");
  const applies = state.edit.targetKind === "all" || (state.edit.targetKind === "tissue-cell" && state.edit.targetType === betaType);
  const morphology = applies ? state.edit.morphologyScale : 1;
  const signal = scenarioVector();
  const pulse = state.dynamics && state.playing ? state.coupling.secretionCapacity * Math.sin(state.simulationTime * (1.4 + signal.x)) * (0.012 + signal.x * 0.01) : 0;
  group.userData.membrane.scale.setScalar(morphology * (1 + pulse));
  group.userData.nucleus.scale.set(1.1, 0.78, 0.96).multiplyScalar(1 + pulse * 0.35);
  if (state.dynamics) {
    group.userData.er.rotation.y = state.simulationTime * 0.09;
    group.userData.er.rotation.z = Math.sin(state.simulationTime * 0.23) * 0.08;
  } else {
    group.userData.er.rotation.set(0, 0, 0);
  }
}

function validateSemaStatus(status, sceneSha256) {
  if (
    status.schema !== "sema.biological-live-status/v1"
    || status.backend !== "Sema"
    || status.scene_sha256 !== sceneSha256
    || status.scientific_validated !== false
    || !Array.isArray(status.state)
    || status.state.length !== 4
    || !status.state.every(Number.isFinite)
    || !Number.isInteger(status.sequence)
    || !Number.isInteger(status.state_version)
    || status.sequence < 0
    || status.state_version < 0
    || !Array.isArray(status.equations)
    || status.equations.length !== 4
    || !validPopulationState(status.population)
    || status.program?.schema !== "sema.biological-program-state/v2"
    || !Number.isInteger(status.program.state_version)
    || typeof status.program.signals !== "object"
    || typeof status.program.parameters !== "object"
    || !validPhysiologyObservation(status.physiology)
    || (status.molecular !== null && status.molecular?.schema !== "sema.molecular-session/v1")
  ) throw new Error("Live Sema status does not match the verified scene contract");
}

function clearSemaFault() {
  const sema = state.sema;
  const restored = Boolean(sema.fault);
  sema.fault = null;
  delete document.body.dataset.semaError;
  document.body.dataset.semaBackend = "live";
  sema.recoveryAttempts = 0;
  sema.retryAt = 0;
  if (!restored) return;
  ui["volume-stream-state"].className = "";
}
async function loadSemaStatus(sceneSha256) {
  const status = await semaClient.status();
  validateSemaStatus(status, sceneSha256);
  state.sema.status = status;
  state.sema.values = [...status.state];
  state.sema.sequence = status.sequence;
  state.sema.stateVersion = status.state_version;
  state.sema.population = status.population;
  state.sema.program = status.program;
  await reconcileActiveMolecularSession(status.molecular);
  const signals = status.program.signals;
  state.edit = {
    ...state.edit,
    version: status.program.state_version,
    motionScale: signals.amplitude,
    amplitudeScale: signals.amplitude,
    morphologyScale: signals.morphology,
    attraction: signals.attraction,
    molecularTemperature: signals.molecular_temperature,
    bondStiffness: signals.bond_stiffness,
    signalOverrides: [signals.glucose / 20, signals.oxygen / 12, signals.cytokine, null],
    structuralEdits: state.sema.molecular?.structure.structural_edits ?? 0,
  };
  updatePhysiologyObservation(status.physiology);
  document.body.dataset.semaBackend = "live";
  document.body.dataset.semaEquation = `${status.equation_id}@${status.equation_version}`;
  document.body.dataset.semaScientificValidated = String(status.scientific_validated);
  document.body.dataset.semaSequence = String(status.sequence);
  document.body.dataset.semaStateVersion = String(status.state_version);
  document.body.dataset.semaState = status.state.map((value) => value.toFixed(9)).join(",");
  clearSemaFault();
  clearSemaContention();
  if (state.model) reconcilePopulationVisuals(status.population);
}

function setSemaFault(error) {
  const sema = state.sema;
  sema.fault = error instanceof Error ? error.message : String(error);
  ui["force-toggle"].textContent = state.dynamics ? "SEMA DYNAMICS ON" : "SEMA DYNAMICS OFF";
  ui["force-toggle"].setAttribute("aria-pressed", String(state.dynamics));
  ui["volume-stream-state"].textContent = "SEMA · SYNC RETRYING · LAST VERIFIED STATE";
  ui["volume-stream-state"].className = "value-unknown";
  document.body.dataset.semaBackend = "degraded";
  document.body.dataset.semaError = sema.fault;
  document.body.dataset.semaSync = "retrying";
  sema.retryAt = performance.now() + 700;
}

async function recoverSemaFault(timestamp) {
  const sema = state.sema;
  if (!sema.fault || sema.recoveryPending || !sema.status || timestamp < sema.retryAt) return;
  sema.recoveryPending = true;
  try {
    await loadSemaStatus(sema.status.scene_sha256);
  } catch (error) {
    sema.recoveryAttempts += 1;
    sema.fault = error instanceof Error ? error.message : String(error);
    sema.retryAt = performance.now() + Math.min(5000, 700 * 2 ** Math.min(sema.recoveryAttempts, 3));
    document.body.dataset.semaError = sema.fault;
  } finally {
    sema.recoveryPending = false;
  }
}


function validateSemaStep(step: DynamicsStep, sequence: number, stateVersion: number) {
  if (
    step.schema !== "sema.multiscale-dynamics-step/v1"
    || step.sequence !== sequence
    || step.state_version !== stateVersion + 1
    || step.model_id !== state.sema.status.model_id
    || step.equation_id !== state.sema.status.equation_id
    || step.technical_pass !== true
    || step.scientific_validated !== false
    || step.molecular_mass_relative_residual > 1e-8
    || !Array.isArray(step.state)
    || step.state.length !== 4
    || !step.state.every(Number.isFinite)
    || !validPopulationState(step.population)
    || !validPhysiologyObservation(step.physiology)
  ) throw new Error("Live Sema step failed its version, identity, or numerical contract");
}

function validateMolecularStep(step: MolecularSession, sequence: number, stateVersion: number) {
  if (
    step.schema !== "sema.molecular-session/v1"
    || step.backend !== "Sema"
    || step.sequence !== sequence
    || step.state_version !== stateVersion
    || step.structure.positions.length !== step.structure.atomic_numbers.length * 3
    || step.structure.bonds.length % 2 !== 0
  ) throw new Error("Sema molecular step failed its version or geometry contract");
}

async function requestSemaStep(deltaSeconds: number) {
  const sema = state.sema;
  if (!sema.status || sema.fault || !state.playing || !state.dynamics) return;
  const interval = 1 / sema.status.update_hz;
  sema.accumulator += deltaSeconds;
  if (sema.pending || sema.accumulator < interval) return;
  sema.accumulator -= interval;
  const startedAt = performance.now();
  try {
    await runSemaTransaction(async () => {
      const demand = THREE.MathUtils.clamp(scenarioVector().w, 0, 1);
      const { payload, result: step } = await postSemaTransition("/api/sema/step", () => ({
        sequence: sema.sequence + 1,
        state_version: sema.stateVersion,
        dt_s: interval,
        target_tissue_response: 0.02 + 0.08 * demand,
      }));
      validateSemaStep(step, payload.sequence, payload.state_version);
      sema.values = step.state;
      sema.sequence = step.sequence;
      sema.stateVersion = step.state_version;
      sema.population = step.population;
      updatePhysiologyObservation(step.physiology);
      sema.molecularIntegrity = step.molecular_integrity;
      sema.cellularGain = step.cellular_gain;
      updateMultiscaleCoupling();
      reconcilePopulationVisuals(step.population);
      recordBounded(state.phase10.semaUpdates, {
        timestamp_ms: performance.now(),
        sequence: sema.sequence,
        canonical: true,
        simulation_digest: state.data.source.result_sha256,
        dt_s: interval,
      }, PHASE10_SAMPLE_LIMITS.updates);
      if (
        ["atomic", "molecular"].includes(state.currentScale)
        && sema.sequence % sema.status.update_hz === 0
        && molecularSessionMatchesActiveModel(sema.molecular)
      ) {
        const molecularSequence = sema.molecular.sequence + 1;
        const molecularStateVersion = sema.molecular.state_version;
        const molecular = await semaClient.stepMolecule(sema.molecular.structure.key, molecularSequence, molecularStateVersion, interval);
        validateMolecularStep(molecular, molecularSequence, molecularStateVersion);
        sema.molecular = molecular;
        syncActiveMolecularSession(molecular);
        state.gpuUploadBytes += (molecular.structure.atomic_numbers.length + molecular.structure.bonds.length / 2) * 64;
      }
      sema.latencyMs = performance.now() - startedAt;
      document.body.dataset.semaSequence = String(sema.sequence);
      document.body.dataset.semaStateVersion = String(sema.stateVersion);
      document.body.dataset.semaLatencyMs = sema.latencyMs.toFixed(3);
      document.body.dataset.semaState = sema.values.map((value) => value.toFixed(9)).join(",");
      document.body.dataset.semaCellularGain = step.cellular_gain.toFixed(9);
      document.body.dataset.semaMassResidual = step.molecular_mass_relative_residual.toExponential(3);
      clearSemaContention();
    });
  } catch (error) {
    if (isSemaStateConflict(error)) {
      recordSemaContention(error);
      if (error instanceof SemaApiError && error.code === "MolecularStateConflict") {
        try {
          await loadSemaStatus(sema.status.scene_sha256);
        } catch (recoveryError) {
          setSemaFault(recoveryError);
        }
      }
      return;
    }
    setSemaFault(error);
  }
}

function updateTelemetry(timestamp) {
  if (!state.renderStartedAt) state.renderStartedAt = timestamp;
  state.renderFrames += 1;
  const elapsed = timestamp - state.renderStartedAt;
  if (elapsed < 1000) return;
  const fps = state.renderFrames * 1000 / elapsed;
  const samples = Array.from(state.pickSamples.subarray(0, state.pickCount)).sort((left, right) => left - right);
  const p95 = samples[Math.max(0, Math.ceil(samples.length * 0.95) - 1)] ?? 0;
  const resources = rendererResources();
  recordBounded(state.phase10.fpsSamples[state.currentScale], fps, PHASE10_SAMPLE_LIMITS.fps);
  recordBounded(state.phase10.gpuSamples, {
    timestamp_ms: timestamp,
    allocated_bytes: resources.allocated_bytes,
    resource_count: resources.resource_count,
  }, PHASE10_SAMPLE_LIMITS.gpu);
  const level = state.model.field_of_view.levels.find((entry) => entry.id === state.currentScale);
  state.visibleInstances = resources.visible_instances;
  const activeBonds = state.sema.molecular ? state.sema.molecular.structure.bonds.length / 2 : state.molecular.baseBondCount;
  ui["render-rate"].textContent = `${formatNumber(fps, 1)} FPS`;
  ui["projection-latency"].textContent = `${formatNumber(p95, 2)} ms`;
  ui["geometry-origin"].textContent = `${state.gpuUploadBytes.toLocaleString("en-US")} B`;
  ui["volume-stream-state"].textContent = state.sema.fault
    ? "SEMA · SYNC RETRYING · VIEW CONTINUOUS"
    : state.sema.contentionAt > 0 && timestamp - state.sema.contentionAt < 1500
      ? "SEMA · CONTENDED · VIEW CONTINUOUS"
      : `SEMA ${state.sema.status.update_hz} Hz · VIEW ${state.currentScale === "molecular" || state.currentScale === "atomic" ? 120 : level.update_hz} Hz`;
  ui["volume-frame-state"].textContent = `SEMA S${String(state.sema.sequence).padStart(4, "0")} · V${String(state.sema.stateVersion).padStart(4, "0")} · E${String(state.edit.version).padStart(3, "0")}`;
  ui["render-rate"].className = fps >= 30 ? "value-good" : "value-unknown";
  ui["projection-latency"].className = p95 <= state.model.budgets.max_projection_latency_ms ? "value-good" : "value-unknown";
  document.body.dataset.renderFps = fps.toFixed(3);
  document.body.dataset.projectionP95Ms = p95.toFixed(3);
  document.body.dataset.gpuUploadBytes = String(state.gpuUploadBytes);
  document.body.dataset.visibleInstances = String(state.visibleInstances);
  document.body.dataset.scenario = activeScenario().id;
  document.body.dataset.selectedEntity = state.focusLabels.at(-1);
  document.body.dataset.simulationTime = state.simulationTime.toFixed(4);
  document.body.dataset.activeBonds = String(activeBonds);
  document.body.dataset.visibleBonds = String(state.activeMolecularModel && ["molecular", "atomic"].includes(state.currentScale) ? state.activeMolecularModel.structure.bonds.length / 2 : state.currentScale === "atomic" ? state.groups.get("atomic").userData.bonds.count : activeBonds);
  document.body.dataset.molecularIntegrity = state.coupling.molecularIntegrity.toFixed(6);
  document.body.dataset.secretionCapacity = state.coupling.secretionCapacity.toFixed(6);
  document.body.dataset.tissueResponse = state.coupling.tissueResponse.toFixed(6);
  updateDynamicsPanel();
  if (state.selected?.kind === "protein-atom" || state.selected?.kind === "source-atom") updateProbe();
  state.gpuUploadBytes = 32;
  state.renderFrames = 0;
  state.renderStartedAt = timestamp;
}

function animate(timestamp) {
  state.phase10.totalFrames += 1;
  if (state.phase10.contextLoss.restoredAtMs !== null) state.phase10.contextLoss.framesAfter = state.phase10.totalFrames;
  if (state.lastTimestamp && state.currentScale) {
    recordBounded(
      state.phase10.frameSamples[state.currentScale],
      timestamp - state.lastTimestamp,
      PHASE10_SAMPLE_LIMITS.frames,
    );
    state.phase10.frameCounts[state.currentScale] += 1;
  }
  const deltaSeconds = Math.min(0.1, state.lastTimestamp ? (timestamp - state.lastTimestamp) / 1000 : 0);
  if (state.lastTimestamp && timestamp - state.lastTimestamp > 50) state.droppedFrames += 1;
  state.lastTimestamp = timestamp;
  updateCameraTween(timestamp);
  if (state.fovTween) {
    const progress = Math.min(1, (timestamp - state.fovTween.startedAt) / state.fovTween.duration);
    const eased = progress ** 3 * (progress * (progress * 6 - 15) + 10);
    setFov(THREE.MathUtils.lerp(state.fovTween.from, state.fovTween.to, eased));
    if (progress === 1) state.fovTween = null;
  }
  updateZoomTransforms(state.fovValue, deltaSeconds);
  if (state.playing) {
    state.simulationTime += deltaSeconds * state.playbackSpeed;
    const frame = Math.floor(state.simulationTime * 24) % state.data.frames.length;
    if (frame !== state.frameIndex) setFrame(frame);
  }
  updateMultiscaleCoupling();
  void recoverSemaFault(timestamp);
  void requestSemaStep(deltaSeconds);
  updateCellularDynamics();
  updateDynamicUniforms();
  for (const group of state.groups.values()) {
    group.userData.opacity = THREE.MathUtils.damp(group.userData.opacity, group.userData.targetOpacity, 12, deltaSeconds);
    applyGroupOpacity(group);
  }
  state.controls.update();
  updateSelectionIndicator();
  state.renderer.render(state.scene, state.camera);
  updateTelemetry(timestamp);
}

async function boot() {
  try {
    const [sceneResponse, digestResponse] = await Promise.all([
      fetch("/data/scene.json", { cache: "no-store" }),
      fetch("/data/scene.json.sha256", { cache: "no-store" }),
    ]);
    if (!sceneResponse.ok || !digestResponse.ok) throw new Error("Run `npm run prepare:scene` before starting the viewer");
    const sceneBytes = await sceneResponse.arrayBuffer();
    const expectedDigest = (await digestResponse.text()).trim().slice(0, 64);
    const actualDigest = await hexDigest(sceneBytes);
    const data = JSON.parse(new TextDecoder().decode(sceneBytes));
    validateData(data, expectedDigest, actualDigest);
    state.data = data;
    state.model = data.scene_model;
    state.decoded = await prepareModel(state.model);
    state.phase10.sceneSha256 = actualDigest;
    state.phase10.canonicalSha256 = data.scene_sha256;
    if (new URLSearchParams(location.search).get("phase10-viewer") === "disabled") {
      document.body.dataset.phase10Viewer = "disabled";
      installPhase10Surface();
      document.body.classList.add("source-ready");
      ui.loading.classList.add("loaded");
      ui["source-id"].textContent = `${data.scenario_id} / ${data.source.result_sha256.slice(0, 12)}`;
      ui["proof-state"].textContent = "SOURCE VERIFIED · VIEWER DISABLED";
      ui["proof-hash"].textContent = `sha256 / ${actualDigest.slice(0, 20)}…`;
      return;
    }
    await loadSemaStatus(actualDigest);
    buildSparkline();
    buildEquationTerms();
    buildInteractionTerms();
    createRenderer();
    installInterface();
    installPhase10Surface();
    document.body.dataset.scenario = currentScenario.id;
    reconcilePopulationVisuals(state.sema.population);
    setFov(600);
    setFrame(0);
    state.selected = { kind: "tissue-cell", index: 0, type: state.model.tissue.cell_types[0], parent: 0 };
    applyBiologicalContext("beta");
    state.focus = { contextId: "beta", tissueIndex: 0, vesselIndex: -1, cellularKind: null, cellularIndex: -1, atomIndex: -1 };
    refreshFocusLabels();
    updateProbe();
    document.body.classList.add("source-ready");
    ui.loading.classList.add("loaded");
    ui["source-id"].textContent = `${data.scenario_id} / ${data.source.result_sha256.slice(0, 12)}`;
    ui["proof-state"].textContent = "SCENE + MODEL + SEMA VERIFIED";
    ui["proof-hash"].textContent = `sha256 / ${actualDigest.slice(0, 20)}…`;
    ui["volume-fidelity"].textContent = "MEASURED REF + MODELED";
  } catch (error) {
    ui.loading.classList.add("error");
    ui.loading.querySelector("strong").textContent = "OBSERVATION REJECTED";
    ui.loading.querySelector("small").textContent = error instanceof Error ? error.message : String(error);
    ui["proof-state"].textContent = "SOURCE REJECTED";
    ui["proof-hash"].textContent = "No unverified geometry rendered";
  }
}

boot();
