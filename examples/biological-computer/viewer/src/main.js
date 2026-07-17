import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { MarchingCubes } from "three/addons/objects/MarchingCubes.js";
import "./style.css";

const ui = Object.fromEntries(
  [
    "stage",
    "loading",
    "source-id",
    "scale-name",
    "scale-range",
    "fidelity-chip",
    "representation-name",
    "representation-note",
    "boundary-message",
    "atom-tooltip",
    "potential-value",
    "force-value",
    "phi-value",
    "psi-value",
    "step-value",
    "time-value",
    "energy-spark",
    "term-list",
    "entity-probe",
    "geometry-origin",
    "render-rate",
    "projection-latency",
    "force-toggle",
    "play-toggle",
    "frame-counter",
    "timeline",
    "speed-toggle",
    "proof-state",
    "proof-hash",
  ].map((id) => [id, document.getElementById(id)]),
);

const state = {
  data: null,
  frames: [],
  frameIndex: 0,
  currentScale: "atomic",
  playing: true,
  playbackSpeed: 1,
  lastFrameAt: 0,
  boundaryTimer: null,
  cameraTween: null,
  selectedAtom: null,
  forceVectorsVisible: false,
  boundRadius: 4,
  termRefs: new Map(),
  atomMeshes: [],
  atomMaterials: new Map(),
  bondMeshes: [],
  forceArrows: [],
  renderWindowStartedAt: 0,
  renderWindowFrames: 0,
  projectionSamples: new Float32Array(128),
  projectionSampleCount: 0,
  projectionSampleCursor: 0,
};

const yAxis = new THREE.Vector3(0, 1, 0);
const workA = new THREE.Vector3();
const workB = new THREE.Vector3();
const workC = new THREE.Vector3();
const workQuaternion = new THREE.Quaternion();
const raycaster = new THREE.Raycaster();
const pointer = new THREE.Vector2();

function formatNumber(value, digits = 2) {
  return value.toLocaleString("en-US", {
    maximumFractionDigits: digits,
    minimumFractionDigits: digits,
  });
}

function hexDigest(buffer) {
  return crypto.subtle.digest("SHA-256", buffer).then((digest) =>
    [...new Uint8Array(digest)]
      .map((byte) => byte.toString(16).padStart(2, "0"))
      .join(""),
  );
}

function validateData(data, expectedDigest, actualDigest) {
  if (expectedDigest.length !== 64 || expectedDigest !== actualDigest) {
    throw new Error("Scene byte digest does not match its published sidecar");
  }
  if (data.schema !== "sema.multiscale-viewer/v1") {
    throw new Error("Unsupported multiscale observation schema");
  }
  if (data.source.mode !== "canonical_recording_replay" || data.source.live_compute) {
    throw new Error("Viewer source must be an explicit canonical replay");
  }
  const atoms = data.topology.atoms;
  const frames = data.frames;
  if (!Array.isArray(atoms) || atoms.length < 1 || atoms.length > 256) {
    throw new Error("Atom count is outside the bounded viewer contract");
  }
  if (!Array.isArray(frames) || frames.length < 1 || frames.length > 101) {
    throw new Error("Frame count is outside the bounded viewer contract");
  }
  if (frames.some((frame) => frame.positions_angstrom.length !== atoms.length)) {
    throw new Error("Topology and recorded frame sizes differ");
  }
  if (data.lod.some((level) => !level.id || !level.fidelity || !level.origin)) {
    throw new Error("Semantic scale metadata is incomplete");
  }
}

function prepareFrames(data) {
  let maximumRadius = 0;
  state.frames = data.frames.map((frame) => {
    const raw = frame.positions_angstrom;
    const center = raw.reduce(
      (sum, position) => {
        sum[0] += position[0];
        sum[1] += position[1];
        sum[2] += position[2];
        return sum;
      },
      [0, 0, 0],
    );
    center[0] /= raw.length;
    center[1] /= raw.length;
    center[2] /= raw.length;
    const centered = new Float32Array(raw.length * 3);
    raw.forEach((position, index) => {
      const offset = index * 3;
      centered[offset] = position[0] - center[0];
      centered[offset + 1] = position[1] - center[1];
      centered[offset + 2] = position[2] - center[2];
      maximumRadius = Math.max(
        maximumRadius,
        Math.hypot(centered[offset], centered[offset + 1], centered[offset + 2]),
      );
    });
    return { source: frame, centered };
  });
  state.boundRadius = Math.max(3.2, maximumRadius + 1.8);
}

function buildSparkline() {
  const values = state.frames.map((frame) => frame.source.potential_energy_kj_mol);
  const minimum = Math.min(...values);
  const maximum = Math.max(...values);
  const span = maximum - minimum || 1;
  const points = values.map((value, index) => {
    const x = (index / Math.max(1, values.length - 1)) * 280;
    const y = 49 - ((value - minimum) / span) * 43;
    return [x, y];
  });
  const line = points
    .map(([x, y], index) => `${index ? "L" : "M"}${x.toFixed(2)},${y.toFixed(2)}`)
    .join(" ");
  ui["energy-spark"].querySelector(".spark-line").setAttribute("d", line);
  ui["energy-spark"]
    .querySelector(".spark-area")
    .setAttribute("d", `${line} L280,54 L0,54 Z`);
}

function readableTermName(name) {
  const withoutOrder = name.length > 3 && name[2] === "_" ? name.slice(3) : name;
  return withoutOrder.replaceAll("Force", "").replaceAll("CMMotionRemover", "COM motion");
}

function buildEquationTerms() {
  const firstTerms = state.frames[0].source.energy_terms_kj_mol;
  for (const name of Object.keys(firstTerms)) {
    const row = document.createElement("div");
    row.className = "equation-term";
    const label = document.createElement("span");
    label.className = "term-name";
    label.textContent = readableTermName(name);
    label.title = name;
    const track = document.createElement("span");
    track.className = "term-track";
    const bar = document.createElement("span");
    bar.className = "term-bar";
    track.append(bar);
    const value = document.createElement("span");
    value.className = "term-value";
    row.append(label, track, value);
    ui["term-list"].append(row);
    state.termRefs.set(name, {
      bar,
      value,
      maximum: Math.max(
        ...state.frames.map((frame) => Math.abs(frame.source.energy_terms_kj_mol[name])),
        1e-12,
      ),
    });
  }
}

function createRenderer() {
  state.scene3d = new THREE.Scene();
  state.scene3d.background = new THREE.Color(0x071017);
  state.scene3d.fog = new THREE.FogExp2(0x071017, 0.016);

  state.camera = new THREE.PerspectiveCamera(38, 1, 0.1, state.boundRadius * 30);
  const initialDistance = state.boundRadius * 3.15;
  state.camera.position.set(initialDistance * 0.68, initialDistance * 0.34, initialDistance * 0.88);

  state.renderer = new THREE.WebGLRenderer({ antialias: true, powerPreference: "high-performance" });
  state.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 1.75));
  state.renderer.outputColorSpace = THREE.SRGBColorSpace;
  state.renderer.toneMapping = THREE.ACESFilmicToneMapping;
  state.renderer.toneMappingExposure = 1.12;
  state.renderer.shadowMap.enabled = true;
  state.renderer.shadowMap.type = THREE.PCFSoftShadowMap;
  state.renderer.domElement.setAttribute("aria-label", "Alanine dipeptide molecular trajectory");
  ui.stage.append(state.renderer.domElement);

  state.controls = new OrbitControls(state.camera, state.renderer.domElement);
  state.controls.enableDamping = true;
  state.controls.dampingFactor = 0.065;
  state.controls.minDistance = state.boundRadius * 1.55;
  state.controls.maxDistance = state.boundRadius * 7.2;
  state.controls.rotateSpeed = 0.5;
  state.controls.zoomSpeed = 0.72;
  state.controls.panSpeed = 0.4;
  state.controls.target.set(0, 0, 0);

  const hemisphere = new THREE.HemisphereLight(0xaed4df, 0x151014, 1.4);
  const key = new THREE.DirectionalLight(0xe8f3f2, 4.3);
  key.position.set(6, 11, 8);
  key.castShadow = true;
  key.shadow.mapSize.set(1024, 1024);
  key.shadow.camera.near = 0.1;
  key.shadow.camera.far = state.boundRadius * 8;
  const rim = new THREE.PointLight(0x4f7fd0, 13, state.boundRadius * 8, 2);
  rim.position.set(-state.boundRadius * 2, 0.5, -state.boundRadius * 1.6);
  const warmth = new THREE.PointLight(0xe87a68, 8, state.boundRadius * 7, 2);
  warmth.position.set(state.boundRadius * 1.7, -state.boundRadius, 1);
  state.scene3d.add(hemisphere, key, rim, warmth);

  const groundMaterial = new THREE.ShadowMaterial({ color: 0x000000, opacity: 0.16 });
  const ground = new THREE.Mesh(
    new THREE.PlaneGeometry(state.boundRadius * 10, state.boundRadius * 10),
    groundMaterial,
  );
  ground.rotation.x = -Math.PI / 2;
  ground.position.y = -state.boundRadius * 1.35;
  ground.receiveShadow = true;
  state.scene3d.add(ground);

  const grid = new THREE.GridHelper(state.boundRadius * 8, 18, 0x4b6f78, 0x29434b);
  grid.position.y = ground.position.y + 0.02;
  grid.material.transparent = true;
  grid.material.opacity = 0.08;
  state.scene3d.add(grid);

  state.molecule = new THREE.Group();
  state.atomGroup = new THREE.Group();
  state.bondGroup = new THREE.Group();
  state.forceGroup = new THREE.Group();
  state.molecule.add(state.bondGroup, state.atomGroup, state.forceGroup);
  state.scene3d.add(state.molecule);

  createAtoms();
  createBonds();
  createEnvelope();
  createSelectionProbe();
  installSceneInteractions();

  const resizeObserver = new ResizeObserver(resizeRenderer);
  resizeObserver.observe(ui.stage);
  state.resizeObserver = resizeObserver;
}

function createAtoms() {
  const geometry = new THREE.SphereGeometry(1, 40, 28);
  for (const atom of state.data.topology.atoms) {
    let material = state.atomMaterials.get(atom.element);
    if (!material) {
      material = new THREE.MeshPhysicalMaterial({
        color: atom.color,
        roughness: atom.element === "H" ? 0.3 : 0.22,
        metalness: 0.04,
        clearcoat: 0.62,
        clearcoatRoughness: 0.24,
      });
      state.atomMaterials.set(atom.element, material);
    }
    const mesh = new THREE.Mesh(geometry, material);
    mesh.scale.setScalar(Math.max(0.42, atom.radius_angstrom * 0.38));
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    mesh.userData.atomIndex = atom.index;
    state.atomMeshes.push(mesh);
    state.atomGroup.add(mesh);

    const arrow = new THREE.ArrowHelper(yAxis, workA, 1, 0xe6a66d, 0.22, 0.12);
    arrow.line.material.transparent = true;
    arrow.line.material.opacity = 0.6;
    arrow.cone.material.transparent = true;
    arrow.cone.material.opacity = 0.72;
    state.forceArrows.push(arrow);
    state.forceGroup.add(arrow);
  }
  state.forceGroup.visible = false;
}

function createBonds() {
  const geometry = new THREE.CylinderGeometry(0.115, 0.115, 1, 18, 1, false);
  state.bondMaterial = new THREE.MeshPhysicalMaterial({
    color: 0x98a5a8,
    roughness: 0.38,
    metalness: 0.08,
    transparent: true,
    opacity: 0.74,
  });
  for (const [left, right] of state.data.topology.bonds) {
    const mesh = new THREE.Mesh(geometry, state.bondMaterial);
    mesh.userData.left = left;
    mesh.userData.right = right;
    mesh.castShadow = true;
    state.bondMeshes.push(mesh);
    state.bondGroup.add(mesh);
  }
}

function createEnvelope() {
  state.envelopeMaterial = new THREE.MeshPhysicalMaterial({
    color: 0x82b9c4,
    roughness: 0.18,
    metalness: 0,
    transmission: 0.12,
    thickness: 0.8,
    clearcoat: 0.5,
    transparent: true,
    opacity: 0.08,
    side: THREE.DoubleSide,
    depthWrite: false,
  });
  state.envelope = new MarchingCubes(38, state.envelopeMaterial, false, false, 50000);
  state.envelope.isolation = 58;
  state.envelope.scale.setScalar(state.boundRadius);
  state.envelope.renderOrder = 2;
  state.scene3d.add(state.envelope);
}

function createSelectionProbe() {
  const geometry = new THREE.TorusGeometry(0.78, 0.018, 8, 80);
  const material = new THREE.MeshBasicMaterial({
    color: 0x9ed4db,
    transparent: true,
    opacity: 0.8,
    depthTest: false,
  });
  state.selectionRing = new THREE.Mesh(geometry, material);
  state.selectionRing.visible = false;
  state.selectionRing.renderOrder = 5;
  state.scene3d.add(state.selectionRing);
}

function installSceneInteractions() {
  state.renderer.domElement.addEventListener("pointermove", (event) => {
    const hit = pickAtom(event);
    if (!hit) {
      ui["atom-tooltip"].hidden = true;
      return;
    }
    const atom = state.data.topology.atoms[hit.object.userData.atomIndex];
    ui["atom-tooltip"].textContent = atom.label;
    ui["atom-tooltip"].hidden = false;
    const bounds = ui.stage.getBoundingClientRect();
    ui["atom-tooltip"].style.left = `${event.clientX - bounds.left + 12}px`;
    ui["atom-tooltip"].style.top = `${event.clientY - bounds.top + 12}px`;
  });
  state.renderer.domElement.addEventListener("pointerleave", () => {
    ui["atom-tooltip"].hidden = true;
  });
  state.renderer.domElement.addEventListener("click", (event) => {
    const hit = pickAtom(event);
    if (hit) {
      state.selectedAtom = hit.object.userData.atomIndex;
      updateEntityProbe();
    }
  });
}

function pickAtom(event) {
  const bounds = state.renderer.domElement.getBoundingClientRect();
  pointer.x = ((event.clientX - bounds.left) / bounds.width) * 2 - 1;
  pointer.y = -((event.clientY - bounds.top) / bounds.height) * 2 + 1;
  raycaster.setFromCamera(pointer, state.camera);
  return raycaster.intersectObjects(state.atomMeshes, false)[0] ?? null;
}

function resizeRenderer() {
  const width = Math.max(1, ui.stage.clientWidth);
  const height = Math.max(1, ui.stage.clientHeight);
  state.renderer.setSize(width, height, false);
  state.camera.aspect = width / height;
  state.camera.updateProjectionMatrix();
}

function updateMolecule(frame) {
  const positions = frame.centered;
  state.atomMeshes.forEach((mesh, index) => {
    const offset = index * 3;
    mesh.position.set(positions[offset], positions[offset + 1], positions[offset + 2]);
  });

  for (const bond of state.bondMeshes) {
    const left = state.atomMeshes[bond.userData.left].position;
    const right = state.atomMeshes[bond.userData.right].position;
    workA.subVectors(right, left);
    const length = workA.length();
    bond.position.copy(left).addScaledVector(workA, 0.5);
    workQuaternion.setFromUnitVectors(yAxis, workA.multiplyScalar(1 / Math.max(length, 1e-9)));
    bond.quaternion.copy(workQuaternion);
    bond.scale.set(1, length, 1);
  }

  updateEnvelope(positions);
  updateForceVectors(frame.source.forces_kj_mol_nm);
}

function updateEnvelope(positions) {
  const startedAt = performance.now();
  state.envelope.reset();
  const fieldDiameter = state.boundRadius * 2;
  for (let index = 0; index < positions.length; index += 3) {
    const normalizedX = 0.5 + positions[index] / fieldDiameter;
    const normalizedY = 0.5 + positions[index + 1] / fieldDiameter;
    const normalizedZ = 0.5 + positions[index + 2] / fieldDiameter;
    state.envelope.addBall(normalizedX, normalizedY, normalizedZ, 0.46, 19);
  }
  state.envelope.update();
  state.projectionSamples[state.projectionSampleCursor] = performance.now() - startedAt;
  state.projectionSampleCursor =
    (state.projectionSampleCursor + 1) % state.projectionSamples.length;
  state.projectionSampleCount = Math.min(
    state.projectionSampleCount + 1,
    state.projectionSamples.length,
  );
}

function updateForceVectors(forces) {
  forces.forEach((force, index) => {
    const magnitude = Math.hypot(force[0], force[1], force[2]);
    const arrow = state.forceArrows[index];
    arrow.position.copy(state.atomMeshes[index].position);
    if (magnitude > 1e-12) {
      workA.set(force[0] / magnitude, force[1] / magnitude, force[2] / magnitude);
      arrow.setDirection(workA);
    }
    arrow.setLength(Math.min(2.6, 0.28 + Math.log10(1 + magnitude) * 0.52), 0.2, 0.1);
  });
}

function updateEvidence(frame) {
  const source = frame.source;
  ui["potential-value"].textContent = formatNumber(source.potential_energy_kj_mol, 1);
  ui["force-value"].textContent = formatNumber(source.max_force_kj_mol_nm, 1);
  ui["phi-value"].textContent = formatNumber(source.phi_rad, 3);
  ui["psi-value"].textContent = formatNumber(source.psi_rad, 3);
  ui["step-value"].textContent = source.step.toLocaleString("en-US");
  ui["time-value"].textContent = `${formatNumber(source.physical_time_ps, 3)} ps`;
  ui["frame-counter"].textContent = `${String(state.frameIndex).padStart(3, "0")} / ${String(state.frames.length - 1).padStart(3, "0")}`;
  ui.timeline.value = String(state.frameIndex);
  ui.timeline.style.setProperty(
    "--timeline-progress",
    `${(state.frameIndex / Math.max(1, state.frames.length - 1)) * 100}%`,
  );
  ui["energy-spark"].querySelector(".spark-cursor").setAttribute(
    "x1",
    String((state.frameIndex / Math.max(1, state.frames.length - 1)) * 280),
  );
  ui["energy-spark"].querySelector(".spark-cursor").setAttribute(
    "x2",
    String((state.frameIndex / Math.max(1, state.frames.length - 1)) * 280),
  );

  for (const [name, refs] of state.termRefs) {
    const termValue = source.energy_terms_kj_mol[name];
    const width = Math.min(50, (Math.abs(termValue) / refs.maximum) * 50);
    refs.bar.style.width = `${width}%`;
    refs.bar.style.left = termValue < 0 ? `${50 - width}%` : "50%";
    refs.bar.classList.toggle("negative", termValue < 0);
    refs.value.textContent = formatNumber(termValue, Math.abs(termValue) < 10 ? 3 : 1);
  }
  updateEntityProbe();
}

function updateEntityProbe() {
  if (state.selectedAtom === null) {
    state.selectionRing.visible = false;
    return;
  }
  const index = state.selectedAtom;
  const atom = state.data.topology.atoms[index];
  const frame = state.frames[state.frameIndex].source;
  const position = frame.positions_angstrom[index];
  const force = frame.forces_kj_mol_nm[index];
  const forceMagnitude = Math.hypot(force[0], force[1], force[2]);
  const values = [
    ["Entity", atom.label],
    ["Element", atom.element],
    ["Position / Å", position.map((value) => formatNumber(value, 2)).join(" · ")],
    ["|Force|", `${formatNumber(forceMagnitude, 2)} kJ mol⁻¹ nm⁻¹`],
  ];
  const list = document.createElement("dl");
  list.className = "probe-grid";
  for (const [label, value] of values) {
    const term = document.createElement("dt");
    const description = document.createElement("dd");
    term.textContent = label;
    description.textContent = value;
    list.append(term, description);
  }
  ui["entity-probe"].replaceChildren(list);
  ui["entity-probe"].classList.remove("empty-probe");
  state.selectionRing.visible = true;
  state.selectionRing.position.copy(state.atomMeshes[index].position);
}

function setFrame(index) {
  state.frameIndex = Math.max(0, Math.min(state.frames.length - 1, Math.round(index)));
  const frame = state.frames[state.frameIndex];
  updateMolecule(frame);
  updateEvidence(frame);
}

function setScale(scaleId, moveCamera = false) {
  const level = state.data.lod.find((candidate) => candidate.id === scaleId);
  if (!level?.available) {
    showBoundary(
      `${scaleId.toUpperCase()} BOUNDARY — ${level?.representation.replaceAll("_", " ") ?? "source unavailable"}. No geometry invented.`,
    );
    return;
  }
  state.currentScale = scaleId;
  for (const button of document.querySelectorAll(".scale-stop")) {
    const active = button.dataset.scale === scaleId;
    button.classList.toggle("active", active);
    button.setAttribute("aria-pressed", String(active));
  }

  const atomic = scaleId === "atomic";
  for (const material of state.atomMaterials.values()) {
    material.transparent = !atomic;
    material.opacity = atomic ? 1 : 0.34;
    material.depthWrite = atomic;
  }
  state.bondMaterial.opacity = atomic ? 0.74 : 0.24;
  state.envelopeMaterial.opacity = atomic ? 0.075 : 0.32;
  state.envelopeMaterial.color.setHex(atomic ? 0x82b9c4 : 0x7eb8c4);
  ui["scale-name"].textContent = scaleId.toUpperCase();
  ui["scale-range"].textContent = level.scale_label;
  ui["fidelity-chip"].textContent = level.fidelity.toUpperCase();
  ui["fidelity-chip"].className = `fidelity ${level.fidelity}`;
  ui["representation-name"].textContent = atomic
    ? "Topology-resolved atoms"
    : "Gaussian occupancy envelope";
  ui["representation-note"].textContent = atomic
    ? "Simulated positions · exact recorded frame"
    : "Derived visual proxy · not electron density";

  if (moveCamera) {
    const desiredDistance = state.boundRadius * (atomic ? 3.15 : 5.55);
    const direction = state.camera.position.clone().sub(state.controls.target).normalize();
    state.cameraTween = {
      startedAt: performance.now(),
      start: state.camera.position.clone(),
      end: direction.multiplyScalar(desiredDistance),
      duration: 680,
    };
  }
}

function inferScaleFromCamera() {
  if (state.cameraTween) return;
  const ratio = state.camera.position.distanceTo(state.controls.target) / state.boundRadius;
  if (state.currentScale === "atomic" && ratio > 4.35) {
    setScale("molecular");
  } else if (state.currentScale === "molecular" && ratio < 3.85) {
    setScale("atomic");
  }
}

function showBoundary(message) {
  clearTimeout(state.boundaryTimer);
  ui["boundary-message"].textContent = message;
  ui["boundary-message"].classList.add("visible");
  state.boundaryTimer = setTimeout(
    () => ui["boundary-message"].classList.remove("visible"),
    4200,
  );
}

function installInterface() {
  for (const button of document.querySelectorAll(".scale-stop")) {
    button.addEventListener("click", () => setScale(button.dataset.scale, true));
  }
  ui["play-toggle"].addEventListener("click", () => {
    state.playing = !state.playing;
    ui["play-toggle"].classList.toggle("paused", !state.playing);
    ui["play-toggle"].setAttribute("aria-label", state.playing ? "Pause trajectory" : "Play trajectory");
  });
  ui.timeline.max = String(state.frames.length - 1);
  ui.timeline.addEventListener("input", () => {
    state.playing = false;
    ui["play-toggle"].classList.add("paused");
    setFrame(Number(ui.timeline.value));
  });
  ui["speed-toggle"].addEventListener("click", () => {
    const speeds = [0.5, 1, 2];
    state.playbackSpeed = speeds[(speeds.indexOf(state.playbackSpeed) + 1) % speeds.length];
    ui["speed-toggle"].textContent = `${state.playbackSpeed}×`;
  });
  ui["force-toggle"].addEventListener("click", () => {
    state.forceVectorsVisible = !state.forceVectorsVisible;
    state.forceGroup.visible = state.forceVectorsVisible;
    ui["force-toggle"].textContent = state.forceVectorsVisible
      ? "FORCE VECTORS ON"
      : "FORCE VECTORS OFF";
    ui["force-toggle"].setAttribute("aria-pressed", String(state.forceVectorsVisible));
  });
}

function updatePerformanceTelemetry(timestamp) {
  if (state.renderWindowStartedAt === 0) {
    state.renderWindowStartedAt = timestamp;
  }
  state.renderWindowFrames += 1;
  const elapsedMs = timestamp - state.renderWindowStartedAt;
  if (elapsedMs < 1000) return;

  const framesPerSecond = (state.renderWindowFrames * 1000) / elapsedMs;
  const samples = Array.from(
    state.projectionSamples.subarray(0, state.projectionSampleCount),
  ).sort((left, right) => left - right);
  const p95Index = Math.max(0, Math.ceil(samples.length * 0.95) - 1);
  const projectionP95Ms = samples[p95Index] ?? 0;
  ui["render-rate"].textContent = `${formatNumber(framesPerSecond, 1)} FPS`;
  ui["projection-latency"].textContent = `${formatNumber(projectionP95Ms, 2)} ms`;
  ui["render-rate"].className =
    framesPerSecond >= 30 ? "value-good" : "value-unknown";
  ui["projection-latency"].className =
    projectionP95Ms <= 8 ? "value-good" : "value-unknown";
  document.body.dataset.renderFps = framesPerSecond.toFixed(3);
  document.body.dataset.projectionP95Ms = projectionP95Ms.toFixed(3);
  state.renderWindowStartedAt = timestamp;
  state.renderWindowFrames = 0;
}


function animate(timestamp) {
  requestAnimationFrame(animate);
  if (state.playing && timestamp - state.lastFrameAt >= 1000 / (24 * state.playbackSpeed)) {
    setFrame((state.frameIndex + 1) % state.frames.length);
    state.lastFrameAt = timestamp;
  }
  if (state.cameraTween) {
    const elapsed = (timestamp - state.cameraTween.startedAt) / state.cameraTween.duration;
    const progress = Math.min(1, elapsed);
    const eased = 1 - (1 - progress) ** 3;
    state.camera.position.lerpVectors(state.cameraTween.start, state.cameraTween.end, eased);
    if (progress === 1) state.cameraTween = null;
  }
  inferScaleFromCamera();
  state.controls.update();
  if (state.selectionRing.visible) state.selectionRing.quaternion.copy(state.camera.quaternion);
  state.renderer.render(state.scene3d, state.camera);
  updatePerformanceTelemetry(timestamp);
}

async function boot() {
  try {
    const [sceneResponse, digestResponse] = await Promise.all([
      fetch("/data/scene.json", { cache: "no-store" }),
      fetch("/data/scene.json.sha256", { cache: "no-store" }),
    ]);
    if (!sceneResponse.ok || !digestResponse.ok) {
      throw new Error("Run prepare_multiscale_viewer.py before starting the viewer");
    }
    const sceneBytes = await sceneResponse.arrayBuffer();
    const expectedDigest = (await digestResponse.text()).trim().slice(0, 64);
    const actualDigest = await hexDigest(sceneBytes);
    const data = JSON.parse(new TextDecoder().decode(sceneBytes));
    validateData(data, expectedDigest, actualDigest);
    state.data = data;
    prepareFrames(data);
    buildSparkline();
    buildEquationTerms();
    createRenderer();
    installInterface();
    setScale("atomic");
    setFrame(0);

    document.body.classList.add("source-ready");
    ui.loading.classList.add("loaded");
    ui["source-id"].textContent = `${data.scenario_id} / ${data.source.result_sha256.slice(0, 12)}`;
    ui["geometry-origin"].textContent = data.source.geometry_origin.toUpperCase();
    ui["proof-state"].textContent = "SCENE BYTES VERIFIED";
    ui["proof-hash"].textContent = `sha256 / ${actualDigest.slice(0, 20)}…`;
    requestAnimationFrame(animate);
  } catch (error) {
    ui.loading.classList.add("error");
    ui.loading.querySelector("strong").textContent = "OBSERVATION REJECTED";
    ui.loading.querySelector("small").textContent = error instanceof Error ? error.message : String(error);
    ui["proof-state"].textContent = "SOURCE REJECTED";
    ui["proof-hash"].textContent = "No unverified geometry rendered";
  }
}

boot();
