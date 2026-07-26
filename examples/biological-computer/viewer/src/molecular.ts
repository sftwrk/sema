import * as THREE from "three";
import { MarchingCubes } from "three/addons/objects/MarchingCubes.js";
import type { MolecularStructurePayload } from "./sema-client.js";

const ELEMENT_COLORS: Record<number, number> = {
  1: 0xf4f7f8,
  6: 0x4d5961,
  7: 0x315cff,
  8: 0xef443c,
  9: 0x6cd48f,
  11: 0x9566dc,
  12: 0x80b5df,
  15: 0xf49c31,
  16: 0xf0cf3a,
  17: 0x55bf70,
  20: 0x4b9ce2,
  26: 0xd27c4b,
  30: 0x7b91a8,
};
const ELEMENT_METADATA: Record<number, { name: string; symbol: string; mass: number }> = {
  1: { name: "Hydrogen", symbol: "H", mass: 1.008 },
  6: { name: "Carbon", symbol: "C", mass: 12.011 },
  7: { name: "Nitrogen", symbol: "N", mass: 14.007 },
  8: { name: "Oxygen", symbol: "O", mass: 15.999 },
  9: { name: "Fluorine", symbol: "F", mass: 18.998 },
  11: { name: "Sodium", symbol: "Na", mass: 22.99 },
  12: { name: "Magnesium", symbol: "Mg", mass: 24.305 },
  15: { name: "Phosphorus", symbol: "P", mass: 30.974 },
  16: { name: "Sulfur", symbol: "S", mass: 32.06 },
  17: { name: "Chlorine", symbol: "Cl", mass: 35.45 },
  20: { name: "Calcium", symbol: "Ca", mass: 40.078 },
  26: { name: "Iron", symbol: "Fe", mass: 55.845 },
  30: { name: "Zinc", symbol: "Zn", mass: 65.38 },
};
const CHAIN_COLORS = [0x66d5d6, 0xee8578, 0xb69ae8, 0xe0be69, 0x76cf9a, 0x79a9e8, 0xdb83bc, 0x9dd5cc];
const yAxis = new THREE.Vector3(0, 1, 0);
const dummy = new THREE.Object3D();
const workA = new THREE.Vector3();
const workB = new THREE.Vector3();
const workC = new THREE.Vector3();

export interface RenderStructure {
  entry: {
    key: string;
    label: string;
    pdb_id: string;
    fidelity: string;
    source: { sha256: string };
    sha256: string;
    source_page: string;
  };
  label: string;
  pdb_id: string;
  sourceSha256: string;
  topologySha256: string;
  positions: Float32Array;
  atomicNumbers: Uint8Array;
  elementNames: string[];
  labels: string[];
  bonds: Uint16Array;
  traces: Array<Omit<MolecularStructurePayload["traces"][number], "positions"> & { positions: Float32Array }>;
  covalentRadii: Float32Array;
  vdwRadii: Float32Array;
  unitScale: number;
  radiusNm: number;
  extentNm: number[];
  centerOffsetAngstrom: number[];
  baseBondCount: number;
  bondCapacity: number;
  structuralEdits: number;
  coordinateEdits: number;
}

type MolecularMesh = InstanceType<typeof THREE.InstancedMesh>;
type MolecularRenderable = InstanceType<typeof THREE.Object3D>;

interface MolecularMaterialParameters {
  depthWrite?: boolean;
  [key: string]: unknown;
}

interface OpacityRenderable {
  material: THREE.Material | THREE.Material[];
}

interface AtomMeshSet {
  meshes: MolecularMesh[];
  atomInstances: Array<[MolecularMesh, number]>;
}

export interface RenderModel {
  root: InstanceType<typeof THREE.Group>;
  pickables: MolecularRenderable[];
  atomicPickables: MolecularMesh[];
  structure: RenderStructure;
  ball: AtomMeshSet;
  spacefill: AtomMeshSet;
  bonds: MolecularMesh;
  ribbons: Array<InstanceType<typeof THREE.Mesh>>;
  surface: InstanceType<typeof MarchingCubes>;
  setMode(mode: string, atomsVisible?: boolean, bondsVisible?: boolean, ribbonOpacity?: number): void;
  setDetail(detail: number): void;
}


function element(atomicNumber: number) {
  const metadata = ELEMENT_METADATA[atomicNumber] ?? { name: "Unmapped element", symbol: "?", mass: 0 };
  return { color: ELEMENT_COLORS[atomicNumber] ?? 0xb58bc8, ...metadata };
}

export function structureFromSema(source: MolecularStructurePayload): RenderStructure {
  const atomCount = source.atomic_numbers.length;
  if (
    atomCount === 0
    || source.positions.length !== atomCount * 3
    || source.labels.length !== atomCount
    || source.element_names.length !== atomCount
    || source.covalent_radii_angstrom.length !== atomCount
    || source.vdw_radii_angstrom.length !== atomCount
    || source.bonds.length % 2 !== 0
    || source.extent_nm.length !== 3
    || source.center_offset_angstrom.length !== 3
    || source.source_sha256.length !== 64
    || source.asset_sha256.length !== 64
    || !source.fidelity
    || !source.source_page
  ) throw new Error("Sema molecular structure failed its render boundary contract");
  return {
    entry: {
      key: source.key,
      label: source.label,
      pdb_id: source.pdb_id,
      fidelity: source.fidelity,
      source: { sha256: source.source_sha256 },
      sha256: source.asset_sha256,
      source_page: source.source_page,
    },
    label: source.label,
    pdb_id: source.pdb_id,
    sourceSha256: source.source_sha256,
    topologySha256: source.topology_sha256,
    positions: new Float32Array(source.positions),
    atomicNumbers: new Uint8Array(source.atomic_numbers),
    elementNames: source.element_names,
    labels: source.labels,
    bonds: new Uint16Array(source.bonds),
    traces: source.traces.map((trace) => ({ ...trace, positions: new Float32Array(trace.positions) })),
    covalentRadii: new Float32Array(source.covalent_radii_angstrom),
    vdwRadii: new Float32Array(source.vdw_radii_angstrom),
    unitScale: source.unit_scale,
    radiusNm: source.radius_nm,
    extentNm: source.extent_nm,
    centerOffsetAngstrom: source.center_offset_angstrom,
    baseBondCount: source.base_bond_count,
    bondCapacity: source.bond_capacity,
    structuralEdits: source.structural_edits,
    coordinateEdits: source.coordinate_edits,
  };
}

function fadeMaterial(parameters: MolecularMaterialParameters, opacity = 1) {
  const value = new THREE.MeshPhysicalMaterial({ ...parameters, transparent: true, opacity });
  value.userData.baseOpacity = opacity;
  value.userData.baseDepthWrite = parameters.depthWrite ?? true;
  return value;
}

function material(atomicNumber: number, opacity = 1) {
  const color = element(atomicNumber).color;
  return fadeMaterial({
    color,
    emissive: color,
    emissiveIntensity: atomicNumber === 6 ? 0.025 : 0.08,
    roughness: 0.38,
    clearcoat: 0.24,
  }, opacity);
}

function atomMeshes(structure: RenderStructure, radiusKind: "covalent" | "vdw", opacity = 1) {
  const geometry = new THREE.SphereGeometry(1, radiusKind === "vdw" ? 18 : 14, radiusKind === "vdw" ? 13 : 10);
  const grouped = new Map<number, number[]>();
  for (let atom = 0; atom < structure.atomicNumbers.length; atom += 1) {
    const atomicNumber = structure.atomicNumbers[atom];
    let atoms = grouped.get(atomicNumber);
    if (!atoms) {
      atoms = [];
      grouped.set(atomicNumber, atoms);
    }
    atoms.push(atom);
  }
  const meshes: MolecularMesh[] = [];
  const atomInstances = new Array<[MolecularMesh, number]>(structure.atomicNumbers.length);
  for (const [atomicNumber, atoms] of grouped) {
    const mesh = new THREE.InstancedMesh(geometry, material(atomicNumber, opacity), atoms.length);
    mesh.userData.kind = "source-atom";
    mesh.userData.atomMap = atoms;
    mesh.frustumCulled = false;
    for (let instance = 0; instance < atoms.length; instance += 1) {
      const atom = atoms[instance];
      dummy.position.fromArray(structure.positions, atom * 3).multiplyScalar(structure.unitScale);
      const radius = radiusKind === "vdw" ? structure.vdwRadii[atom] : structure.covalentRadii[atom] * 0.48;
      dummy.scale.setScalar(radius * structure.unitScale);
      dummy.quaternion.identity();
      dummy.updateMatrix();
      mesh.setMatrixAt(instance, dummy.matrix);
      atomInstances[atom] = [mesh, instance];
    }
    mesh.instanceMatrix.needsUpdate = true;
    meshes.push(mesh);
  }
  return { meshes, atomInstances };
}

function bondMesh(structure: RenderStructure) {
  const mesh = new THREE.InstancedMesh(
    new THREE.CylinderGeometry(1, 1, 1, 8),
    fadeMaterial({ color: 0x9db9be, roughness: 0.5, metalness: 0.04 }),
    structure.bondCapacity,
  );
  mesh.count = structure.bonds.length / 2;
  mesh.frustumCulled = false;
  for (let bond = 0; bond < structure.bonds.length / 2; bond += 1) {
    const left = structure.bonds[bond * 2];
    const right = structure.bonds[bond * 2 + 1];
    workA.fromArray(structure.positions, left * 3).multiplyScalar(structure.unitScale);
    workB.fromArray(structure.positions, right * 3).multiplyScalar(structure.unitScale);
    const length = workA.distanceTo(workB);
    dummy.position.copy(workA).add(workB).multiplyScalar(0.5);
    dummy.quaternion.setFromUnitVectors(yAxis, workC.copy(workB).sub(workA).normalize());
    const radius = Math.max(0.012, structure.unitScale * 0.18);
    dummy.scale.set(radius, length, radius);
    dummy.updateMatrix();
    mesh.setMatrixAt(bond, dummy.matrix);
  }
  mesh.instanceMatrix.needsUpdate = true;
  return mesh;
}

function ribbonGeometry(points: Array<InstanceType<typeof THREE.Vector3>>, secondary: string, unitScale: number) {
  const curve = new THREE.CatmullRomCurve3(points, false, "centripetal", 0.45);
  const samples = Math.max(18, points.length * 6);
  const positions = [];
  const indices = [];
  let normal = new THREE.Vector3(0, 1, 0);
  let previousTangent = curve.getTangentAt(0).normalize();
  if (Math.abs(previousTangent.dot(normal)) > 0.88) normal.set(1, 0, 0);
  normal.sub(previousTangent.clone().multiplyScalar(previousTangent.dot(normal))).normalize();
  for (let sample = 0; sample <= samples; sample += 1) {
    const ratio = sample / samples;
    const point = curve.getPointAt(ratio);
    const tangent = curve.getTangentAt(ratio).normalize();
    normal.applyQuaternion(new THREE.Quaternion().setFromUnitVectors(previousTangent, tangent)).normalize();
    const sourceIndex = Math.min(secondary.length - 1, Math.round(ratio * (secondary.length - 1)));
    const width = (secondary[sourceIndex] === "E" ? 2.2 : secondary[sourceIndex] === "H" ? 1.45 : 0.62) * unitScale;
    const binormal = tangent.clone().cross(normal).normalize();
    const thickness = 0.28 * unitScale;
    for (const [side, face] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) {
      positions.push(...point.clone().addScaledVector(normal, side * width).addScaledVector(binormal, face * thickness));
    }
    if (sample > 0) {
      const base = sample * 4;
      const previous = base - 4;
      indices.push(previous, previous + 1, base, base, previous + 1, base + 1);
      indices.push(previous + 2, base + 2, previous + 3, base + 2, base + 3, previous + 3);
      indices.push(previous, base, previous + 2, base, base + 2, previous + 2);
      indices.push(previous + 1, previous + 3, base + 1, base + 1, previous + 3, base + 3);
    }
    previousTangent = tangent;
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.Float32BufferAttribute(positions, 3));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}

function ribbons(structure: RenderStructure) {
  const meshes = [];
  for (let index = 0; index < structure.traces.length; index += 1) {
    const trace = structure.traces[index];
    const points = [];
    for (let offset = 0; offset < trace.positions.length; offset += 3) {
      points.push(new THREE.Vector3(trace.positions[offset], trace.positions[offset + 1], trace.positions[offset + 2]).multiplyScalar(structure.unitScale));
    }
    const color = CHAIN_COLORS[index % CHAIN_COLORS.length];
    const geometry = trace.polymer_type === "nucleic"
      ? new THREE.TubeGeometry(new THREE.CatmullRomCurve3(points, false, "centripetal"), Math.max(24, points.length * 7), 0.48 * structure.unitScale, 8, false)
      : ribbonGeometry(points, trace.secondary, structure.unitScale);
    const mesh = new THREE.Mesh(geometry, fadeMaterial({ color, emissive: color, emissiveIntensity: 0.08, roughness: 0.42, side: THREE.DoubleSide }));
    mesh.userData.kind = "source-chain";
    mesh.userData.chainIndex = index;
    meshes.push(mesh);
  }
  return meshes;
}

function molecularSurface(structure: RenderStructure) {
  const resolution = structure.atomicNumbers.length > 3000 ? 36 : structure.atomicNumbers.length > 1200 ? 42 : 48;
  const surfaceMaterial = fadeMaterial({
    color: 0xbad5d7,
    emissive: 0x17343a,
    emissiveIntensity: 0.08,
    roughness: 0.34,
    clearcoat: 0.32,
    transmission: 0.08,
    side: THREE.DoubleSide,
    depthWrite: false,
  }, 0.08);
  const surface = new MarchingCubes(resolution, surfaceMaterial, false, false, 500000);
  const minimum = new THREE.Vector3(Infinity, Infinity, Infinity);
  const maximum = new THREE.Vector3(-Infinity, -Infinity, -Infinity);
  for (let atom = 0; atom < structure.atomicNumbers.length; atom += 1) {
    workA.fromArray(structure.positions, atom * 3);
    minimum.min(workA);
    maximum.max(workA);
  }
  const extent = maximum.clone().sub(minimum);
  const largest = Math.max(extent.x, extent.y, extent.z, 1);
  const center = minimum.clone().add(maximum).multiplyScalar(0.5);
  for (let atom = 0; atom < structure.atomicNumbers.length; atom += 1) {
    workA.fromArray(structure.positions, atom * 3).sub(center).divideScalar(largest).multiplyScalar(0.76).addScalar(0.5);
    surface.addBall(workA.x, workA.y, workA.z, 0.11, 12);
  }
  surface.update();
  surface.scale.setScalar(largest * structure.unitScale / 1.52);
  surface.position.copy(center).multiplyScalar(structure.unitScale);
  surface.userData.kind = "source-surface";
  return surface;
}

export function buildStructure(structure: RenderStructure): RenderModel {
  const root = new THREE.Group();
  const ball = atomMeshes(structure, "covalent");
  const spacefill = atomMeshes(structure, "vdw");
  const bonds = bondMesh(structure);
  const ribbonMeshes = ribbons(structure);
  const surface = molecularSurface(structure);
  const ballRoot = new THREE.Group();
  const spacefillRoot = new THREE.Group();
  const ribbonRoot = new THREE.Group();
  ballRoot.add(...ball.meshes, bonds);
  spacefillRoot.add(...spacefill.meshes);
  ribbonRoot.add(...ribbonMeshes);
  root.add(surface, ribbonRoot, ballRoot, spacefillRoot);
  const pickables = [...ball.meshes, ...spacefill.meshes, ...ribbonMeshes, surface];
  let mode = "composite";
  let atomsVisible = true;
  let bondsVisible = true;
  let ribbonOpacity = 0.28;
  let detail = 0;
  const smoothstep = (minimumValue: number, maximumValue: number, value: number) => {
    const ratio = THREE.MathUtils.clamp((value - minimumValue) / (maximumValue - minimumValue), 0, 1);
    return ratio * ratio * (3 - 2 * ratio);
  };
  const setOpacity = (objects: OpacityRenderable | OpacityRenderable[], opacity: number, depthWrite = opacity > 0.985) => {
    for (const object of [objects].flat()) {
      const materials = Array.isArray(object.material) ? object.material : [object.material];
      for (const material of materials) {
        material.userData.baseOpacity = opacity;
        material.userData.baseDepthWrite = depthWrite;
        material.opacity = opacity;
        material.depthWrite = depthWrite;
      }
    }
  };
  function applyLayers() {
    const nucleic = structure.traces.some((trace) => trace.polymer_type === "nucleic");
    const effectiveMode = root.userData.sourceGeometryEdited && ["composite", "ribbon", "surface"].includes(mode) ? "ball_stick" : mode;
    const overview = effectiveMode === "composite";
    if (overview) {
      const surfaceToRibbon = smoothstep(0.08, 0.3, detail);
      const ribbonToAtoms = smoothstep(0.38, 0.66, detail);
      const surfaceOpacity = 0.44 * (1 - smoothstep(0.22, 0.56, detail));
      const backboneOpacity = ribbonOpacity * (0.55 + 0.45 * surfaceToRibbon) * (1 - ribbonToAtoms);
      const atomOpacity = ribbonToAtoms;
      const bondOpacity = smoothstep(0.46, 0.7, detail);
      ballRoot.visible = atomsVisible && atomOpacity > 0.002;
      for (const mesh of ball.meshes) mesh.visible = ballRoot.visible;
      bonds.visible = ballRoot.visible && bondsVisible && bondOpacity > 0.002;
      spacefillRoot.visible = false;
      ribbonRoot.visible = backboneOpacity > 0.002;
      surface.visible = surfaceOpacity > 0.002;
      setOpacity(ball.meshes, atomOpacity);
      setOpacity(bonds, bondOpacity);
      setOpacity(spacefill.meshes, 0);
      setOpacity(ribbonMeshes, backboneOpacity);
      setOpacity(surface, surfaceOpacity, false);
      return;
    }
    const inspectionOpacity = smoothstep(0.18, 0.72, detail);
    if (effectiveMode !== "ball_stick" && inspectionOpacity > 0.002) {
      const representationOpacity = 1 - inspectionOpacity;
      ballRoot.visible = atomsVisible && inspectionOpacity > 0.002;
      for (const mesh of ball.meshes) mesh.visible = ballRoot.visible;
      bonds.visible = ballRoot.visible && bondsVisible;
      spacefillRoot.visible = atomsVisible && effectiveMode === "spacefill" && representationOpacity > 0.002;
      ribbonRoot.visible = effectiveMode === "ribbon" && representationOpacity > 0.002;
      surface.visible = effectiveMode === "surface" && representationOpacity > 0.002;
      setOpacity(ball.meshes, inspectionOpacity);
      setOpacity(bonds, inspectionOpacity);
      setOpacity(spacefill.meshes, representationOpacity);
      setOpacity(ribbonMeshes, representationOpacity);
      setOpacity(surface, effectiveMode === "surface" ? 0.72 * representationOpacity : 0, false);
      return;
    }
    ballRoot.visible = atomsVisible && (effectiveMode === "ball_stick" || (effectiveMode === "ribbon" && nucleic));
    for (const mesh of ball.meshes) mesh.visible = ballRoot.visible;
    bonds.visible = ballRoot.visible && bondsVisible;
    spacefillRoot.visible = atomsVisible && effectiveMode === "spacefill";
    ribbonRoot.visible = effectiveMode === "ribbon";
    surface.visible = effectiveMode === "surface";
    setOpacity(ball.meshes, 1);
    setOpacity(bonds, 1);
    setOpacity(spacefill.meshes, 1);
    setOpacity(ribbonMeshes, 1);
    setOpacity(surface, effectiveMode === "surface" ? 0.72 : 0, effectiveMode === "surface");
  }
  function setMode(nextMode: string, nextAtomsVisible = true, nextBondsVisible = true, nextRibbonOpacity = 0.28) {
    mode = nextMode;
    atomsVisible = nextAtomsVisible;
    bondsVisible = nextBondsVisible;
    ribbonOpacity = nextRibbonOpacity;
    applyLayers();
  }
  function setDetail(nextDetail: number) {
    const bounded = THREE.MathUtils.clamp(nextDetail, 0, 1);
    if (Math.abs(bounded - detail) < 0.002) return;
    detail = bounded;
    applyLayers();
  }
  setMode("composite");
  return {
    root,
    pickables,
    atomicPickables: ball.meshes,
    structure,
    ball,
    spacefill,
    bonds,
    ribbons: ribbonMeshes,
    surface,
    setMode,
    setDetail,
  };
}


export function atomPosition(model: RenderModel, atomIndex: number) {
  return new THREE.Vector3().fromArray(model.structure.positions, atomIndex * 3).multiplyScalar(model.structure.unitScale);
}

export function syncStructure(model: RenderModel, source: MolecularStructurePayload) {
  const next = structureFromSema(source);
  Object.assign(model.structure, next);
  const updateAtomSet = (atomSet: AtomMeshSet, radii: Float32Array, scale: number) => {
    for (let atom = 0; atom < next.atomicNumbers.length; atom += 1) {
      const [mesh, instance] = atomSet.atomInstances[atom];
      dummy.position.fromArray(next.positions, atom * 3).multiplyScalar(next.unitScale);
      dummy.scale.setScalar(radii[atom] * next.unitScale * scale);
      dummy.quaternion.identity();
      dummy.updateMatrix();
      mesh.setMatrixAt(instance, dummy.matrix);
      mesh.instanceMatrix.needsUpdate = true;
      mesh.boundingSphere = null;
    }
  };
  updateAtomSet(model.ball, next.covalentRadii, 0.48);
  updateAtomSet(model.spacefill, next.vdwRadii, 1);
  model.bonds.count = next.bonds.length / 2;
  for (let bond = 0; bond < model.bonds.count; bond += 1) {
    const left = next.bonds[bond * 2];
    const right = next.bonds[bond * 2 + 1];
    workA.fromArray(next.positions, left * 3).multiplyScalar(next.unitScale);
    workB.fromArray(next.positions, right * 3).multiplyScalar(next.unitScale);
    const length = workA.distanceTo(workB);
    dummy.position.copy(workA).add(workB).multiplyScalar(0.5);
    dummy.quaternion.setFromUnitVectors(yAxis, workC.copy(workB).sub(workA).normalize());
    const radius = Math.max(0.012, next.unitScale * 0.18);
    dummy.scale.set(radius, length, radius);
    dummy.updateMatrix();
    model.bonds.setMatrixAt(bond, dummy.matrix);
  }
  model.bonds.instanceMatrix.needsUpdate = true;
  model.bonds.boundingSphere = null;
  model.root.userData.sourceGeometryEdited = next.structuralEdits > 0 || next.coordinateEdits > 0;
  if (next.structuralEdits > 0 || next.coordinateEdits > 0) {
    model.surface.visible = false;
    for (const ribbon of model.ribbons) ribbon.visible = false;
  }
}

export function nearestAtom(model: RenderModel, localPoint: InstanceType<typeof THREE.Vector3>) {
  let nearest = 0;
  let minimumDistance = Infinity;
  for (let atom = 0; atom < model.structure.atomicNumbers.length; atom += 1) {
    const distance = atomPosition(model, atom).distanceToSquared(localPoint);
    if (distance < minimumDistance) {
      nearest = atom;
      minimumDistance = distance;
    }
  }
  return nearest;
}

export function atomicStyle(atomicNumber: number) {
  return element(atomicNumber);
}
