import { createHash } from "node:crypto";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { mkdir, readFile, realpath, stat, writeFile } from "node:fs/promises";

import * as THREE from "three";
import { GLTFExporter } from "three/addons/exporters/GLTFExporter.js";
import { mergeVertices, toCreasedNormals } from "three/addons/utils/BufferGeometryUtils.js";
import { MeshoptSimplifier } from "three/addons/libs/meshopt_simplifier.module.js";

class NodeFileReader {
  result = null;
  onerror = null;
  onloadend = null;

  readAsArrayBuffer(blob) {
    blob.arrayBuffer().then((result) => {
      this.result = result;
      this.onloadend?.();
    }, (error) => {
      this.onerror?.(error);
    });
  }
}

globalThis.FileReader = NodeFileReader;

const viewerRoot = dirname(dirname(fileURLToPath(import.meta.url)));
const projectRoot = dirname(viewerRoot);
const sourceRoot = join(projectRoot, "assets/sources/printables-model-1111101");
const approvedManifestSha256 = "b8103d4aaee21da0607d178e87f35edb9abab1c6e9ac3848b75a6b240e1ec5ec";
const sourceManifestBytes = await readFile(join(sourceRoot, "source.json"));
const sourceManifestSha256 = createHash("sha256").update(sourceManifestBytes).digest("hex");
if (sourceManifestSha256 !== approvedManifestSha256) throw new Error("Source manifest digest does not match the approved record");
const sourceManifest = JSON.parse(sourceManifestBytes.toString("utf8"));
if (
  sourceManifest.schema !== "sema.circuitframe-source-artifact/v1"
  || sourceManifest.id !== "printables-model-1111101-stl-4641564"
  || sourceManifest.role !== "community-reference exterior surface"
  || sourceManifest.artifact?.path !== "tesla-model-y.stl"
  || sourceManifest.artifact?.format !== "binary STL"
) throw new Error("Source manifest identity or artifact path is not approved");
if (
  sourceManifest.attribution?.remix_author !== "Spark Models (@VolkswagenAr_2310776)"
  || sourceManifest.attribution?.original_author !== "SueRoger"
  || sourceManifest.attribution?.statement !== "Tesla Model Y (high detail) by Spark Models, remixed from SueRoger, used under CC BY 4.0."
) throw new Error("Source manifest attribution is not approved");
if (
  sourceManifest.license?.printables_id !== "1"
  || sourceManifest.license?.name !== "Creative Commons — Attribution"
  || sourceManifest.license?.spdx !== "CC-BY-4.0"
  || sourceManifest.license?.url !== "https://creativecommons.org/licenses/by/4.0/"
  || sourceManifest.license?.commercial_use !== true
  || sourceManifest.license?.remixing !== true
  || sourceManifest.license?.attribution_required !== true
  || sourceManifest.authority?.render !== "accepted with attribution and visible community-reference fidelity"
  || sourceManifest.authority?.simulation !== "exterior envelope only after dimensional normalization; not an engineering surface"
  || sourceManifest.authority?.manufacturing !== "prohibited as authority"
  || sourceManifest.authority?.engineering_export !== "source-derived visualization only with attribution and provenance"
) throw new Error("Source manifest rights or authority fields are not approved");
const realSourceRoot = await realpath(sourceRoot);
const resolvedSourcePath = resolve(sourceRoot, sourceManifest.artifact.path);
if (!resolvedSourcePath.startsWith(`${sourceRoot}${sep}`)) throw new Error("Source artifact path escapes the approved source root");
const sourcePath = await realpath(resolvedSourcePath);
if (!sourcePath.startsWith(`${realSourceRoot}${sep}`)) throw new Error("Source artifact resolves outside the approved source root");
const outputRoot = join(viewerRoot, "public/assets/vehicle");
const sourceStat = await stat(sourcePath);
if (!sourceStat.isFile() || sourceStat.size !== sourceManifest.artifact.bytes || sourceStat.size > 100_000_000) throw new Error("Source mesh size is outside the pinned bound");
const source = await readFile(sourcePath);
const sourceSha256 = createHash("sha256").update(source).digest("hex");
if (sourceSha256 !== sourceManifest.artifact.sha256) throw new Error("Source mesh digest does not match the pinned manifest");
if (source.byteLength < 84) throw new Error("Source is too small to be a binary STL");
const sourceView = new DataView(source.buffer, source.byteOffset, source.byteLength);
const triangleCount = sourceView.getUint32(80, true);
if (triangleCount !== sourceManifest.artifact.triangles || triangleCount > 2_000_000 || source.byteLength !== 84 + triangleCount * 50) throw new Error("Source binary STL structure is outside the pinned bound");

const raw = sourceManifest.artifact.raw_bounds;
if (![raw?.minimum, raw?.maximum, raw?.dimensions].every((values) => Array.isArray(values) && values.length === 3 && values.every(Number.isFinite))) throw new Error("Source manifest bounds are malformed");
const measuredMinimum = [Infinity, Infinity, Infinity];
const measuredMaximum = [-Infinity, -Infinity, -Infinity];
for (let triangle = 0; triangle < triangleCount; triangle += 1) {
  const firstVertex = 84 + triangle * 50 + 12;
  for (let vertex = 0; vertex < 3; vertex += 1) {
    const offset = firstVertex + vertex * 12;
    for (let axis = 0; axis < 3; axis += 1) {
      const value = sourceView.getFloat32(offset + axis * 4, true);
      if (!Number.isFinite(value)) throw new Error(`Source STL contains a non-finite vertex at triangle ${triangle}`);
      measuredMinimum[axis] = Math.min(measuredMinimum[axis], value);
      measuredMaximum[axis] = Math.max(measuredMaximum[axis], value);
    }
  }
}
for (let axis = 0; axis < 3; axis += 1) {
  const measuredDimension = measuredMaximum[axis] - measuredMinimum[axis];
  if (measuredMinimum[axis] !== raw.minimum[axis] || measuredMaximum[axis] !== raw.maximum[axis] || measuredDimension !== raw.dimensions[axis]) throw new Error(`Source STL bounds do not match the manifest on axis ${axis}`);
}
const target = { length_m: 4.75, width_m: 1.921, height_m: 1.624 };
const targetDimensions = [target.length_m, target.width_m, target.height_m];
const rawCenter = [(raw.minimum[0] + raw.maximum[0]) / 2, (raw.minimum[1] + raw.maximum[1]) / 2];
const scales = [target.width_m / raw.dimensions[0], target.length_m / raw.dimensions[1], target.height_m / raw.dimensions[2]];
// Every tier declares the shell error it is allowed to carry and the simplifier decides the triangle
// count from that, so the caps below are guard rails rather than the binding constraint. The budgets
// come from raking-light comparisons against the undecimated welded surface: on this clearcoat paint
// a 0.5 mm shell error already bends the highlight across the front wing, 0.3 mm leaves a faint
// crumple, and 0.2 mm is indistinguishable from the source. The tiers are then spaced by the display
// width each one serves, so the artefact stays sub-pixel wherever that tier is actually chosen.
// The crease angle stays at the segmentation angle in all three tiers: widening it on a coarser mesh
// smooths shut lines into mush and, measured at 60 degrees, does not remove a single highlight
// wrinkle. Cut borders stay locked at every level so the closures never crack open.
const lods = [
  { id: "hero", errorLimitM: 0.0002, creaseAngleDeg: 35, featureLockDeg: 100, maxVertices: 700000, maxTriangles: 900000 },
  { id: "medium", errorLimitM: 0.0005, creaseAngleDeg: 35, featureLockDeg: 100, maxVertices: 390000, maxTriangles: 400000 },
  { id: "compact", errorLimitM: 0.0015, creaseAngleDeg: 35, featureLockDeg: 100, maxVertices: 215000, maxTriangles: 170000 },
];
const generated = [];
await mkdir(outputRoot, { recursive: true });

function transformedVertex(offset) {
  const rawX = sourceView.getFloat32(offset, true);
  const rawY = sourceView.getFloat32(offset + 4, true);
  const rawZ = sourceView.getFloat32(offset + 8, true);
  return [(rawY - rawCenter[1]) * scales[1], -(rawX - rawCenter[0]) * scales[0], (rawZ - raw.minimum[2]) * scales[2]];
}
const sourceWheelFacetCount = 252;
const bodyTriangleCount = triangleCount - sourceWheelFacetCount * 4;
if (bodyTriangleCount !== 1_606_854) throw new Error("Pinned source wheel component boundary changed");
const sourceWheelComponents = ["front-left", "rear-left", "front-right", "rear-right"].map((corner, index) => ({
  corner,
  firstTriangle: bodyTriangleCount + index * sourceWheelFacetCount,
  center: [0, 0, 0],
}));
for (const component of sourceWheelComponents) {
  const minimum = [Infinity, Infinity, Infinity];
  const maximum = [-Infinity, -Infinity, -Infinity];
  for (let triangle = component.firstTriangle; triangle < component.firstTriangle + sourceWheelFacetCount; triangle += 1) {
    const base = 84 + triangle * 50 + 12;
    for (let vertex = 0; vertex < 3; vertex += 1) {
      const position = transformedVertex(base + vertex * 12);
      for (let axis = 0; axis < 3; axis += 1) {
        minimum[axis] = Math.min(minimum[axis], position[axis]);
        maximum[axis] = Math.max(maximum[axis], position[axis]);
      }
    }
  }
  component.center = minimum.map((value, axis) => (value + maximum[axis]) / 2);
  const diameter = maximum[0] - minimum[0];
  if (diameter < 0.58 || diameter > 0.63 || component.center[2] < 0.35 || component.center[2] > 0.4) throw new Error(`${component.corner} source wheel bounds changed`);
}

const brandRegions = {
  front_badge: { minimum: [-2.205, -0.055, 0.825], maximum: [-2.145, 0.055, 0.85] },
  rear_badge: { minimum: [2.295, -0.06, 1.09], maximum: [2.325, 0.06, 1.135] },
};
// The removal footprint is dilated so decimation near the cut-out rim can never drift back over the reviewed badge box.
const badgeMarginM = 0.004;
function brandRegion(vertices) {
  const center = [0, 0, 0];
  for (const vertex of vertices) for (let axis = 0; axis < 3; axis += 1) center[axis] += vertex[axis] / 3;
  for (const [id, box] of Object.entries(brandRegions)) {
    if (center.every((value, axis) => value > box.minimum[axis] - badgeMarginM && value < box.maximum[axis] + badgeMarginM)) return id;
  }
  return null;
}

const weldToleranceM = 0.00001;
const envelopeBandM = 0.003;
const segmentCreaseRad = (35 * Math.PI) / 180;

const gapProbeM = 0.003;
const gapFacingDot = -0.8;
const vertexKeyStride = 4194304;
const gridKeyStride = 2048;
const gridKeyOffset = 1024;

function weldSoup(soup) {
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.Float32BufferAttribute(soup, 3));
  const welded = mergeVertices(geometry, weldToleranceM);
  const positions = welded.getAttribute("position").array;
  const indexed = welded.getIndex().array;
  if (positions.length / 3 >= vertexKeyStride) throw new Error("Welded vertex count exceeds the edge key range");
  const index = new Uint32Array(indexed.length);
  let kept = 0;
  for (let face = 0; face < indexed.length; face += 3) {
    const a = indexed[face];
    const b = indexed[face + 1];
    const c = indexed[face + 2];
    if (a === b || b === c || c === a) continue;
    index[kept] = a;
    index[kept + 1] = b;
    index[kept + 2] = c;
    kept += 3;
  }
  welded.dispose();
  return { positions: positions instanceof Float32Array ? positions : new Float32Array(positions), index: index.subarray(0, kept), degenerate: (indexed.length - kept) / 3 };
}

function faceMetrics(positions, index) {
  const faceCount = index.length / 3;
  const normals = new Float32Array(faceCount * 3);
  const centroids = new Float32Array(faceCount * 3);
  const areas = new Float32Array(faceCount);
  for (let face = 0; face < faceCount; face += 1) {
    const a = index[face * 3] * 3;
    const b = index[face * 3 + 1] * 3;
    const c = index[face * 3 + 2] * 3;
    const ux = positions[b] - positions[a];
    const uy = positions[b + 1] - positions[a + 1];
    const uz = positions[b + 2] - positions[a + 2];
    const vx = positions[c] - positions[a];
    const vy = positions[c + 1] - positions[a + 1];
    const vz = positions[c + 2] - positions[a + 2];
    const nx = uy * vz - uz * vy;
    const ny = uz * vx - ux * vz;
    const nz = ux * vy - uy * vx;
    const length = Math.hypot(nx, ny, nz);
    const inverse = length > 0 ? 1 / length : 0;
    normals[face * 3] = nx * inverse;
    normals[face * 3 + 1] = ny * inverse;
    normals[face * 3 + 2] = nz * inverse;
    centroids[face * 3] = (positions[a] + positions[b] + positions[c]) / 3;
    centroids[face * 3 + 1] = (positions[a + 1] + positions[b + 1] + positions[c + 1]) / 3;
    centroids[face * 3 + 2] = (positions[a + 2] + positions[b + 2] + positions[c + 2]) / 3;
    areas[face] = length / 2;
  }
  return { faceCount, normals, centroids, areas };
}

function facePairs(index, faceCount) {
  const first = new Map();
  const left = [];
  const right = [];
  for (let face = 0; face < faceCount; face += 1) {
    for (let corner = 0; corner < 3; corner += 1) {
      const a = index[face * 3 + corner];
      const b = index[face * 3 + (corner + 1) % 3];
      const key = a < b ? a * vertexKeyStride + b : b * vertexKeyStride + a;
      const seen = first.get(key);
      if (seen === undefined) first.set(key, face);
      else {
        left.push(seen);
        right.push(face);
      }
    }
  }
  return { left: Int32Array.from(left), right: Int32Array.from(right) };
}

// A panel gap is a slot a few millimetres wide, so its two walls sit close together and face each other.
function detectGapFaces(metrics) {
  const { faceCount, normals, centroids } = metrics;
  const buckets = new Map();
  const cellKey = (bx, by, bz) => ((bx + gridKeyOffset) * gridKeyStride + (by + gridKeyOffset)) * gridKeyStride + (bz + gridKeyOffset);
  for (let face = 0; face < faceCount; face += 1) {
    const cell = [0, 1, 2].map((axis) => Math.floor(centroids[face * 3 + axis] / gapProbeM));
    if (cell.some((value) => value < -gridKeyOffset || value >= gridKeyOffset)) throw new Error("Panel gap probe grid index is out of range");
    const key = cellKey(cell[0], cell[1], cell[2]);
    const bucket = buckets.get(key);
    if (bucket === undefined) buckets.set(key, [face]);
    else bucket.push(face);
  }
  const gap = new Uint8Array(faceCount);
  const limit = gapProbeM * gapProbeM;
  for (let face = 0; face < faceCount; face += 1) {
    const cx = centroids[face * 3];
    const cy = centroids[face * 3 + 1];
    const cz = centroids[face * 3 + 2];
    const nx = normals[face * 3];
    const ny = normals[face * 3 + 1];
    const nz = normals[face * 3 + 2];
    const bx = Math.floor(cx / gapProbeM);
    const by = Math.floor(cy / gapProbeM);
    const bz = Math.floor(cz / gapProbeM);
    search: for (let dx = -1; dx <= 1; dx += 1) for (let dy = -1; dy <= 1; dy += 1) for (let dz = -1; dz <= 1; dz += 1) {
      const bucket = buckets.get(cellKey(bx + dx, by + dy, bz + dz));
      if (bucket === undefined) continue;
      for (let entry = 0; entry < bucket.length; entry += 1) {
        const other = bucket[entry];
        if (other === face) continue;
        const ox = centroids[other * 3] - cx;
        const oy = centroids[other * 3 + 1] - cy;
        const oz = centroids[other * 3 + 2] - cz;
        if (ox * ox + oy * oy + oz * oz > limit) continue;
        if (ox * nx + oy * ny + oz * nz <= 0) continue;
        if (normals[other * 3] * nx + normals[other * 3 + 1] * ny + normals[other * 3 + 2] * nz > gapFacingDot) continue;
        gap[face] = 1;
        break search;
      }
    }
  }
  return gap;
}

function unionFind(count) {
  const parent = new Int32Array(count);
  for (let item = 0; item < count; item += 1) parent[item] = item;
  const find = (item) => {
    let root = item;
    while (parent[root] !== root) root = parent[root];
    while (parent[item] !== root) {
      const next = parent[item];
      parent[item] = root;
      item = next;
    }
    return root;
  };
  return { find, union: (a, b) => { const ra = find(a); const rb = find(b); if (ra !== rb) parent[Math.max(ra, rb)] = Math.min(ra, rb); } };
}

// Regions are surface patches bounded by real geometry: sharp creases and the walls of detected panel gaps.
function segmentRegions(metrics, pairs, gap) {
  const { faceCount, normals } = metrics;
  const creaseDot = Math.cos(segmentCreaseRad);
  const patches = unionFind(faceCount);
  for (let pair = 0; pair < pairs.left.length; pair += 1) {
    const a = pairs.left[pair];
    const b = pairs.right[pair];
    if (gap[a] !== gap[b]) continue;
    if (normals[a * 3] * normals[b * 3] + normals[a * 3 + 1] * normals[b * 3 + 1] + normals[a * 3 + 2] * normals[b * 3 + 2] <= creaseDot) continue;
    patches.union(a, b);
  }
  const label = new Int32Array(faceCount);
  const remap = new Map();
  for (let face = 0; face < faceCount; face += 1) {
    const root = patches.find(face);
    let id = remap.get(root);
    if (id === undefined) {
      id = remap.size;
      remap.set(root, id);
    }
    label[face] = id;
  }
  return { label, count: remap.size };
}

const closureSpecs = [
  { id: "door-front-left", kind: "door", hinge: "min-x", axis: [0, 0, -1], open_rad: 1.05, roi: [-0.96, 0.2275, -1, -0.34, 0.2, 1.36] },
  { id: "door-rear-left", kind: "door", hinge: "min-x", axis: [0, 0, -1], open_rad: 1.05, roi: [0.2275, 1.34, -1, -0.34, 0.2, 1.36] },
  { id: "door-front-right", kind: "door", hinge: "min-x", axis: [0, 0, 1], open_rad: 1.05, roi: [-0.96, 0.2275, 0.34, 1, 0.2, 1.36] },
  { id: "door-rear-right", kind: "door", hinge: "min-x", axis: [0, 0, 1], open_rad: 1.05, roi: [0.2275, 1.34, 0.34, 1, 0.2, 1.36] },
  { id: "hood", kind: "hood", hinge: "max-x", axis: [0, 1, 0], open_rad: 0.8, roi: [-2.32, -1.16, -0.66, 0.66, 0.74, 1.16] },
  { id: "hatch", kind: "hatch", hinge: "max-z", axis: [0, -1, 0], open_rad: 1.15, roi: [1.28, 2.4, -0.56, 0.56, 0.9, 1.56] },
];
const closureContainment = 0.95;
const hingeEdgeBandM = 0.02;

function selectClosure(spec, regions, metrics, pairs) {
  const { label, count } = regions;
  const { faceCount, centroids, areas } = metrics;
  const totalArea = new Float64Array(count);
  const insideArea = new Float64Array(count);
  const faces = new Int32Array(count);
  for (let face = 0; face < faceCount; face += 1) {
    const region = label[face];
    totalArea[region] += areas[face];
    faces[region] += 1;
    const x = centroids[face * 3];
    const y = centroids[face * 3 + 1];
    const z = centroids[face * 3 + 2];
    if (x >= spec.roi[0] && x <= spec.roi[1] && y >= spec.roi[2] && y <= spec.roi[3] && z >= spec.roi[4] && z <= spec.roi[5]) insideArea[region] += areas[face];
  }
  const candidate = new Uint8Array(count);
  let seed = -1;
  for (let region = 0; region < count; region += 1) {
    if (insideArea[region] <= 0 || insideArea[region] < totalArea[region] * closureContainment) continue;
    candidate[region] = 1;
    if (seed < 0 || faces[region] > faces[seed]) seed = region;
  }
  if (seed < 0) return null;
  const groups = unionFind(count);
  for (let pair = 0; pair < pairs.left.length; pair += 1) {
    const a = label[pairs.left[pair]];
    const b = label[pairs.right[pair]];
    if (a !== b && candidate[a] === 1 && candidate[b] === 1) groups.union(a, b);
  }
  const root = groups.find(seed);
  const selected = new Uint8Array(count);
  for (let region = 0; region < count; region += 1) if (candidate[region] === 1 && groups.find(region) === root) selected[region] = 1;
  return selected;
}

function hingeFrom(spec, positions, index, faces) {
  const minimum = [Infinity, Infinity, Infinity];
  const maximum = [-Infinity, -Infinity, -Infinity];
  for (const face of faces) for (let corner = 0; corner < 3; corner += 1) {
    const base = index[face * 3 + corner] * 3;
    for (let axis = 0; axis < 3; axis += 1) {
      minimum[axis] = Math.min(minimum[axis], positions[base + axis]);
      maximum[axis] = Math.max(maximum[axis], positions[base + axis]);
    }
  }
  const edgeAxis = spec.hinge === "max-z" ? 2 : 0;
  const atMaximum = spec.hinge !== "min-x";
  // A stray sliver must not drag the hinge off the panel, so the edge is the 2 per cent quantile, not the extreme.
  const along = new Float64Array(faces.length * 3);
  let cursor = 0;
  for (const face of faces) for (let corner = 0; corner < 3; corner += 1) {
    along[cursor] = positions[index[face * 3 + corner] * 3 + edgeAxis];
    cursor += 1;
  }
  along.sort();
  const edge = along[Math.round((atMaximum ? 0.98 : 0.02) * (along.length - 1))];
  const bound = atMaximum ? edge - hingeEdgeBandM : edge + hingeEdgeBandM;
  const sum = [0, 0, 0];
  let counted = 0;
  for (const face of faces) for (let corner = 0; corner < 3; corner += 1) {
    const base = index[face * 3 + corner] * 3;
    const value = positions[base + edgeAxis];
    if (atMaximum ? value < bound : value > bound) continue;
    for (let axis = 0; axis < 3; axis += 1) sum[axis] += positions[base + axis];
    counted += 1;
  }
  if (counted === 0) throw new Error(`${spec.id} hinge edge band is empty`);
  const origin = sum.map((value) => value / counted);
  origin[edgeAxis] = edge;
  if (spec.kind !== "door") origin[1] = (minimum[1] + maximum[1]) / 2;
  else origin[2] = (minimum[2] + maximum[2]) / 2;
  return { origin, minimum, maximum };
}

const removedBrandTriangles = { front_badge: 0, rear_badge: 0 };
const bodySoup = new Float32Array(bodyTriangleCount * 9);
let bodySoupFaces = 0;
for (let triangle = 0; triangle < bodyTriangleCount; triangle += 1) {
  const base = 84 + triangle * 50 + 12;
  const vertices = [transformedVertex(base), transformedVertex(base + 12), transformedVertex(base + 24)];
  const region = brandRegion(vertices);
  if (region !== null) {
    removedBrandTriangles[region] += 1;
    continue;
  }
  for (let vertex = 0; vertex < 3; vertex += 1) for (let axis = 0; axis < 3; axis += 1) bodySoup[bodySoupFaces * 9 + vertex * 3 + axis] = vertices[vertex][axis];
  bodySoupFaces += 1;
}
const removedBrandTriangleTotal = Object.values(removedBrandTriangles).reduce((sum, count) => sum + count, 0);
if (Object.values(removedBrandTriangles).some((count) => count < 100) || removedBrandTriangleTotal > 10000) throw new Error(`Debranding removed ${JSON.stringify(removedBrandTriangles)} source triangles outside the reviewed bound`);

const body = weldSoup(bodySoup.subarray(0, bodySoupFaces * 9));
const bodyEnvelope = { minimum: [Infinity, Infinity, Infinity], maximum: [-Infinity, -Infinity, -Infinity] };
for (let vertex = 0; vertex < body.positions.length; vertex += 3) {
  for (let axis = 0; axis < 3; axis += 1) {
    bodyEnvelope.minimum[axis] = Math.min(bodyEnvelope.minimum[axis], body.positions[vertex + axis]);
    bodyEnvelope.maximum[axis] = Math.max(bodyEnvelope.maximum[axis], body.positions[vertex + axis]);
  }
}
const bodyMetrics = faceMetrics(body.positions, body.index);
const bodyPairs = facePairs(body.index, bodyMetrics.faceCount);
const bodyGap = detectGapFaces(bodyMetrics);
const bodyRegions = segmentRegions(bodyMetrics, bodyPairs, bodyGap);

const assignment = new Int32Array(bodyMetrics.faceCount).fill(-1);
const closures = [];
for (const spec of closureSpecs) {
  const selected = selectClosure(spec, bodyRegions, bodyMetrics, bodyPairs);
  if (selected === null) throw new Error(`${spec.id} matched no region inside its region of interest`);
  const faces = [];
  for (let face = 0; face < bodyMetrics.faceCount; face += 1) {
    if (selected[bodyRegions.label[face]] !== 1) continue;
    if (assignment[face] !== -1) throw new Error(`${spec.id} overlaps ${closureSpecs[assignment[face]].id}`);
    assignment[face] = closures.length;
    faces.push(face);
  }
  if (faces.length < 2000) throw new Error(`${spec.id} segmented only ${faces.length} triangles`);
  const { origin, minimum, maximum } = hingeFrom(spec, body.positions, body.index, faces);
  closures.push({ spec, faces, origin, minimum, maximum });
}
const shellFaces = [];
for (let face = 0; face < bodyMetrics.faceCount; face += 1) if (assignment[face] === -1) shellFaces.push(face);
const partitioned = shellFaces.length + closures.reduce((sum, closure) => sum + closure.faces.length, 0);
if (partitioned !== bodyMetrics.faceCount) throw new Error(`Closure and shell partition covers ${partitioned} of ${bodyMetrics.faceCount} welded body triangles`);

const wheelParts = [];
for (const component of sourceWheelComponents) {
  for (const materialClass of ["tire", "rim"]) {
    const soup = new Float32Array(sourceWheelFacetCount * 9);
    let kept = 0;
    for (let triangle = component.firstTriangle; triangle < component.firstTriangle + sourceWheelFacetCount; triangle += 1) {
      const base = 84 + triangle * 50 + 12;
      const vertices = [transformedVertex(base), transformedVertex(base + 12), transformedVertex(base + 24)];
      const centerX = (vertices[0][0] + vertices[1][0] + vertices[2][0]) / 3;
      const centerZ = (vertices[0][2] + vertices[1][2] + vertices[2][2]) / 3;
      const radial = Math.hypot(centerX - component.center[0], centerZ - component.center[2]);
      if (materialClass === "tire" ? radial < 0.245 : radial >= 0.245) continue;
      for (let vertex = 0; vertex < 3; vertex += 1) for (let axis = 0; axis < 3; axis += 1) soup[kept * 9 + vertex * 3 + axis] = vertices[vertex][axis];
      kept += 1;
    }
    if (kept < 10) throw new Error(`${component.corner} ${materialClass} surface is unexpectedly empty`);
    const welded = weldSoup(soup.subarray(0, kept * 9));
    wheelParts.push({ id: `wheel-${component.corner}-${materialClass}`, corner: component.corner, materialClass, ...welded });
  }
}
// The exporter sees float32 welded positions, so the centre the LODs must hold is the one those
// positions define; it may only differ from the double-precision source centre by float32 rounding.
for (const component of sourceWheelComponents) {
  const minimum = [Infinity, Infinity, Infinity];
  const maximum = [-Infinity, -Infinity, -Infinity];
  for (const part of wheelParts) if (part.corner === component.corner) {
    for (let vertex = 0; vertex < part.positions.length; vertex += 3) for (let axis = 0; axis < 3; axis += 1) {
      minimum[axis] = Math.min(minimum[axis], part.positions[vertex + axis]);
      maximum[axis] = Math.max(maximum[axis], part.positions[vertex + axis]);
    }
  }
  component.weldedCenter = minimum.map((value, axis) => (value + maximum[axis]) / 2);
  for (let axis = 0; axis < 3; axis += 1) if (Math.abs(component.weldedCenter[axis] - component.center[axis]) > 0.000001) throw new Error(`${component.corner} welded wheel center left the source centre on axis ${axis}`);
}

await MeshoptSimplifier.ready;
if (!MeshoptSimplifier.supported) throw new Error("MeshoptSimplifier is unavailable");

function extractPart(positions, index, faces) {
  const remap = new Int32Array(positions.length / 3).fill(-1);
  const partPositions = [];
  const partIndex = new Uint32Array(faces.length * 3);
  let cursor = 0;
  for (const face of faces) for (let corner = 0; corner < 3; corner += 1) {
    const vertex = index[face * 3 + corner];
    if (remap[vertex] === -1) {
      remap[vertex] = partPositions.length / 3;
      partPositions.push(positions[vertex * 3], positions[vertex * 3 + 1], positions[vertex * 3 + 2]);
    }
    partIndex[cursor] = remap[vertex];
    cursor += 1;
  }
  return { positions: Float32Array.from(partPositions), index: partIndex };
}

// Cut borders and hard feature edges are pinned so shut lines, glass edges and wheel-arch lips survive decimation.
function lockedVertices(positions, index, featureRad) {
  const metrics = faceMetrics(positions, index);
  const lock = new Uint8Array(positions.length / 3);
  const featureDot = Math.cos(featureRad);
  const opposite = new Map();
  const pin = (a, b) => { lock[a] = 1; lock[b] = 1; };
  for (let face = 0; face < metrics.faceCount; face += 1) {
    for (let corner = 0; corner < 3; corner += 1) {
      const a = index[face * 3 + corner];
      const b = index[face * 3 + (corner + 1) % 3];
      const key = a < b ? a * vertexKeyStride + b : b * vertexKeyStride + a;
      const seen = opposite.get(key);
      if (seen === undefined) opposite.set(key, face);
      else {
        opposite.delete(key);
        const dot = metrics.normals[seen * 3] * metrics.normals[face * 3] + metrics.normals[seen * 3 + 1] * metrics.normals[face * 3 + 1] + metrics.normals[seen * 3 + 2] * metrics.normals[face * 3 + 2];
        if (dot <= featureDot) pin(a, b);
      }
    }
  }
  for (const key of opposite.keys()) pin(Math.floor(key / vertexKeyStride), key % vertexKeyStride);
  // Vertices that define the vehicle envelope are pinned too, so no LOD can shrink the measured bounds.
  for (let vertex = 0; vertex < lock.length; vertex += 1) {
    for (let axis = 0; axis < 3; axis += 1) {
      const value = positions[vertex * 3 + axis];
      if (value <= bodyEnvelope.minimum[axis] + envelopeBandM || value >= bodyEnvelope.maximum[axis] - envelopeBandM) lock[vertex] = 1;
    }
  }
  return lock;
}

function decimate(part, lod) {
  const lock = lockedVertices(part.positions, part.index, lod.featureLockDeg * Math.PI / 180);
  // Only a four-triangle floor is demanded, so the declared absolute error alone decides where
  // decimation stops. ErrorAbsolute makes both the limit and the reported error metres, not a fraction.
  const [index, absoluteError] = MeshoptSimplifier.simplifyWithAttributes(part.index, part.positions, 3, new Float32Array(0), 0, [], lock, 12, lod.errorLimitM, ["LockBorder", "ErrorAbsolute"]);
  let locked = 0;
  for (const flag of lock) locked += flag;
  return { positions: part.positions, index, locked, absoluteError, relativeError: absoluteError / MeshoptSimplifier.getScale(part.positions, 3) };
}

function regionIntruders(positions, index, box) {
  const found = [];
  for (let face = 0; face < index.length; face += 3) {
    const centroid = [0, 1, 2].map((axis) => (positions[index[face] * 3 + axis] + positions[index[face + 1] * 3 + axis] + positions[index[face + 2] * 3 + axis]) / 3);
    if (centroid.every((value, axis) => value > box.minimum[axis] && value < box.maximum[axis])) found.push(centroid);
  }
  return found;
}

function openBorderNear(positions, index, box) {
  const open = new Map();
  for (let face = 0; face < index.length; face += 3) {
    for (let corner = 0; corner < 3; corner += 1) {
      const a = index[face + corner];
      const b = index[face + (corner + 1) % 3];
      const key = a < b ? a * vertexKeyStride + b : b * vertexKeyStride + a;
      if (open.has(key)) open.delete(key);
      else open.set(key, [a, b]);
    }
  }
  for (const [a, b] of open.values()) {
    if ([0, 1, 2].every((axis) => (positions[a * 3 + axis] + positions[b * 3 + axis]) / 2 > box.minimum[axis] - 0.03 && (positions[a * 3 + axis] + positions[b * 3 + axis]) / 2 < box.maximum[axis] + 0.03)) return true;
  }
  return false;
}

// The four source wheels bypass the simplifier, so every emitted corner must still carry the exact
// welded source position; grouping the normals is the only thing the wheel geometry is allowed to see.
function assertSourceWheelUntouched(record, lod) {
  const geometry = record.mesh.geometry;
  const emittedIndex = geometry.getIndex().array;
  const emittedPositions = geometry.getAttribute("position").array;
  if (emittedIndex.length !== record.wheel.index.length) throw new Error(`${lod.id} ${record.id} triangle count drifted from the source wheel`);
  for (let slot = 0; slot < emittedIndex.length; slot += 1) for (let axis = 0; axis < 3; axis += 1) {
    if (emittedPositions[emittedIndex[slot] * 3 + axis] !== record.wheel.positions[record.wheel.index[slot] * 3 + axis]) throw new Error(`${lod.id} ${record.id} corner ${slot} moved off the source wheel`);
  }
}

// Faces around a vertex are grouped into smoothing groups bounded by creases, so a panel gets one shared
// normal per group: smooth across the panel, split only where the surface really folds.
function creasedGeometry(positions, index, creaseRad) {
  const metrics = faceMetrics(positions, index);
  const creaseDot = Math.cos(creaseRad);
  const slots = unionFind(index.length);
  const pending = new Map();
  for (let face = 0; face < metrics.faceCount; face += 1) {
    for (let corner = 0; corner < 3; corner += 1) {
      const slot = face * 3 + corner;
      const a = index[slot];
      const b = index[face * 3 + (corner + 1) % 3];
      const key = a < b ? a * vertexKeyStride + b : b * vertexKeyStride + a;
      const partner = pending.get(key);
      if (partner === undefined) {
        pending.set(key, slot);
        continue;
      }
      pending.delete(key);
      const other = (partner / 3) | 0;
      if (metrics.normals[face * 3] * metrics.normals[other * 3] + metrics.normals[face * 3 + 1] * metrics.normals[other * 3 + 1] + metrics.normals[face * 3 + 2] * metrics.normals[other * 3 + 2] <= creaseDot) continue;
      const partnerNext = other * 3 + (partner % 3 + 1) % 3;
      slots.union(slot, index[partner] === a ? partner : partnerNext);
      slots.union(face * 3 + (corner + 1) % 3, index[partner] === a ? partnerNext : partner);
    }
  }
  const emitted = new Uint32Array(index.length);
  const assigned = new Map();
  const outPositions = [];
  const outNormals = [];
  for (let slot = 0; slot < index.length; slot += 1) {
    const root = slots.find(slot);
    let vertex = assigned.get(root);
    if (vertex === undefined) {
      vertex = outPositions.length / 3;
      assigned.set(root, vertex);
      outPositions.push(positions[index[slot] * 3], positions[index[slot] * 3 + 1], positions[index[slot] * 3 + 2]);
      outNormals.push(0, 0, 0);
    }
    const face = (slot / 3) | 0;
    for (let axis = 0; axis < 3; axis += 1) outNormals[vertex * 3 + axis] += metrics.normals[face * 3 + axis] * metrics.areas[face];
    emitted[slot] = vertex;
  }
  for (let vertex = 0; vertex < outNormals.length / 3; vertex += 1) {
    const length = Math.hypot(outNormals[vertex * 3], outNormals[vertex * 3 + 1], outNormals[vertex * 3 + 2]);
    const inverse = length > 0 ? 1 / length : 0;
    for (let axis = 0; axis < 3; axis += 1) outNormals[vertex * 3 + axis] *= inverse;
  }
  const merged = new THREE.BufferGeometry();
  merged.setAttribute("position", new THREE.Float32BufferAttribute(outPositions, 3));
  merged.setAttribute("normal", new THREE.Float32BufferAttribute(outNormals, 3));
  merged.setIndex(new THREE.Uint32BufferAttribute(emitted, 1));
  merged.computeBoundingBox();
  merged.computeBoundingSphere();
  // Cross-check the grouped normals against the reference crease shader from three's BufferGeometryUtils.
  const source = new THREE.BufferGeometry();
  source.setAttribute("position", new THREE.Float32BufferAttribute(positions, 3));
  source.setIndex(new THREE.Uint32BufferAttribute(index, 1));
  const reference = toCreasedNormals(source, creaseRad);
  const referenceNormals = reference.getAttribute("normal").array;
  let deviationSum = 0;
  let deviationMax = 0;
  for (let slot = 0; slot < index.length; slot += 1) {
    const vertex = emitted[slot];
    const dot = Math.max(-1, Math.min(1, outNormals[vertex * 3] * referenceNormals[slot * 3] + outNormals[vertex * 3 + 1] * referenceNormals[slot * 3 + 1] + outNormals[vertex * 3 + 2] * referenceNormals[slot * 3 + 2]));
    const deviation = Math.acos(dot) * 180 / Math.PI;
    deviationSum += deviation;
    deviationMax = Math.max(deviationMax, deviation);
  }
  source.dispose();
  reference.dispose();
  const meanDeviation = deviationSum / index.length;
  // toCreasedNormals buckets vertices on a one-centimetre grid, so it blends unrelated surfaces on a
  // decimated mesh; it is kept as a sanity reference, not as the emitted normal set.
  if (meanDeviation > 15) throw new Error(`Grouped crease normals deviate ${meanDeviation.toFixed(2)} deg on average from toCreasedNormals`);
  const distinct = new Set(index).size;
  const split = outPositions.length / 3 / distinct;
  if (split > 3) throw new Error(`Crease splitting produced ${split.toFixed(2)} normals per vertex, which reads as flat shading`);
  return { geometry: merged, creaseMeanDeg: meanDeviation, creaseMaxDeg: deviationMax, creaseSplit: split };
}

for (const lod of lods) {
  const records = [];
  const shellPart = decimate(extractPart(body.positions, body.index, shellFaces), lod);
  records.push({ id: "body", materialClass: "body", dynamicRole: "static", part: shellPart });
  for (const closure of closures) {
    const part = decimate(extractPart(body.positions, body.index, closure.faces), lod);
    records.push({ id: `closure-${closure.spec.id}`, materialClass: "body", dynamicRole: "closure", closureId: closure.spec.id, part });
  }
  for (const wheel of wheelParts) records.push({ id: wheel.id, corner: wheel.corner, materialClass: wheel.materialClass, dynamicRole: "source-wheel", wheel, part: { positions: wheel.positions, index: wheel.index, relativeError: 0, absoluteError: 0 } });

  const materials = {
    body: new THREE.MeshPhysicalMaterial({ color: 0xe9e8e3, metalness: 0.18, roughness: 0.16, clearcoat: 1, clearcoatRoughness: 0.08 }),
    tire: new THREE.MeshPhysicalMaterial({ color: 0x111416, metalness: 0.02, roughness: 0.76, clearcoat: 0.08 }),
    rim: new THREE.MeshPhysicalMaterial({ color: 0xbfc4c6, metalness: 0.86, roughness: 0.2, clearcoat: 0.72, clearcoatRoughness: 0.14 }),
  };
  const scene = new THREE.Scene();
  scene.name = "CircuitFrame sourced exterior";
  const geometries = [];
  const coverGeometries = [];
  const surfaceBounds = new THREE.Box3();
  for (const record of records) {
    for (const value of record.part.positions) if (!Number.isFinite(value)) throw new Error(`${lod.id} ${record.id} contains a non-finite position`);
    const { geometry, creaseMeanDeg, creaseMaxDeg, creaseSplit } = creasedGeometry(record.part.positions, record.part.index, lod.creaseAngleDeg * Math.PI / 180);
    record.creaseMeanDeg = creaseMeanDeg;
    record.creaseMaxDeg = creaseMaxDeg;
    record.creaseSplit = creaseSplit;
    geometries.push(geometry);
    record.vertices = geometry.getAttribute("position").count;
    record.triangles = geometry.getIndex().count / 3;
    surfaceBounds.union(geometry.boundingBox);
    const mesh = new THREE.Mesh(geometry, materials[record.materialClass]);
    record.mesh = mesh;
    mesh.name = `model-y-community-reference-${record.id}`;
    mesh.userData = {
      source_id: sourceManifest.id,
      fidelity: "community_reference",
      manufacturing_authority: false,
      component: record.dynamicRole === "source-wheel" ? "source-wheel" : "body",
      corner: record.corner,
      material_class: record.materialClass,
      dynamic_role: record.dynamicRole,
      closure_id: record.closureId,
    };
    scene.add(mesh);
  }
  const measured = surfaceBounds.getSize(new THREE.Vector3()).toArray();
  // Envelope vertices are pinned in every LOD, so the measured bounds must hold to the weld scale.
  for (let axis = 0; axis < 3; axis += 1) if (Math.abs(measured[axis] - targetDimensions[axis]) > 0.005) throw new Error(`${lod.id} LOD bounds drifted ${(measured[axis] - targetDimensions[axis]).toFixed(4)} m on axis ${axis}`);
  for (const record of records) if (record.dynamicRole === "source-wheel") assertSourceWheelUntouched(record, lod);
  for (const component of sourceWheelComponents) {
    const corner = records.filter((record) => record.corner === component.corner);
    if (corner.length !== 2) throw new Error(`${lod.id} ${component.corner} wheel is not emitted as separated tire and rim meshes`);
    const cornerTriangles = corner.reduce((sum, record) => sum + record.triangles, 0);
    if (cornerTriangles !== sourceWheelFacetCount) throw new Error(`${lod.id} ${component.corner} wheel carries ${cornerTriangles} triangles instead of its ${sourceWheelFacetCount} source facets`);
    const bounds = corner.reduce((box, record) => box.union(record.mesh.geometry.boundingBox), new THREE.Box3());
    const center = bounds.getCenter(new THREE.Vector3()).toArray();
    // Nothing decimates a wheel, so its centre must be bit-identical to the welded source centre.
    for (let axis = 0; axis < 3; axis += 1) if (center[axis] !== component.weldedCenter[axis]) throw new Error(`${lod.id} ${component.corner} wheel center moved on axis ${axis}`);
  }
  const badgeCovers = {
    front_badge: { name: "front-brand-region-replacement", radius: 0.068, position: [-2.175, 0, 0.843], yaw: -0.06 },
    rear_badge: { name: "rear-brand-region-replacement", radius: 0.075, position: [2.335, 0, 1.112], yaw: Math.PI / 2 },
  };
  for (const [id, box] of Object.entries(brandRegions)) {
    const intruders = [];
    let owner = null;
    for (const record of records) {
      if (record.dynamicRole === "source-wheel") continue;
      intruders.push(...regionIntruders(record.part.positions, record.part.index, box).map((centroid) => `${record.id} ${centroid.map((value) => value.toFixed(4)).join(",")}`));
      if (owner === null && openBorderNear(record.part.positions, record.part.index, box)) owner = record;
    }
    if (intruders.length > 0) throw new Error(`${lod.id} retains ${intruders.length} triangles inside the ${id} region: ${intruders.slice(0, 6).join(" | ")}`);
    if (owner === null) throw new Error(`${lod.id} lost the open ${id} cut-out`);
    const spec = badgeCovers[id];
    const cover = new THREE.Mesh(new THREE.CircleGeometry(spec.radius, 24), materials.body);
    cover.name = spec.name;
    cover.position.set(...spec.position);
    cover.rotation.y = spec.yaw;
    // The cover rides the panel that owns the cut-out, so opening that closure carries it along.
    owner.mesh.add(cover);
    coverGeometries.push(cover.geometry);
  }
  const vertexCount = records.reduce((sum, record) => sum + record.vertices, 0);
  const outputTriangleCount = records.reduce((sum, record) => sum + record.triangles, 0);
  // The simplifier reports the error it actually spent, so the tier target is an assertion, not a hope.
  const shellErrorM = Math.max(...records.filter((record) => record.dynamicRole !== "source-wheel").map((record) => record.part.absoluteError));
  if (!(shellErrorM <= lod.errorLimitM)) throw new Error(`${lod.id} LOD carries ${(shellErrorM * 1000).toFixed(3)} mm of shell error against its ${(lod.errorLimitM * 1000).toFixed(3)} mm target`);
  if (vertexCount > lod.maxVertices || outputTriangleCount > lod.maxTriangles) throw new Error(`${lod.id} LOD exceeds its complexity cap with ${vertexCount} vertices and ${outputTriangleCount} triangles`);

  scene.userData = { source_id: sourceManifest.id, attribution: sourceManifest.attribution.statement, license: sourceManifest.license.spdx, fidelity: "community_reference", manufacturing_authority: false };
  const result = await new GLTFExporter().parseAsync(scene, { binary: true, onlyVisible: true });
  if (!(result instanceof ArrayBuffer)) throw new Error("GLTFExporter did not return a GLB");
  const bytes = Buffer.from(result);
  const filename = `model-y-${lod.id}.glb`;
  await writeFile(join(outputRoot, filename), bytes);
  generated.push({
    id: lod.id,
    path: filename,
    bytes: bytes.byteLength,
    sha256: createHash("sha256").update(bytes).digest("hex"),
    vertices: vertexCount,
    triangles: outputTriangleCount,
    shell_error_target_m: lod.errorLimitM,
    shell_error_m: shellErrorM,
    crease_angle_deg: lod.creaseAngleDeg,
    feature_lock_angle_deg: lod.featureLockDeg,
    complexity_cap: { vertices: lod.maxVertices, triangles: lod.maxTriangles },
    bounds_drift_m: measured.map((value, axis) => value - targetDimensions[axis]),
    removed_brand_region_triangles: removedBrandTriangles,
    parts: records.map((record) => ({
      id: record.id,
      vertices: record.vertices,
      triangles: record.triangles,
      simplification_error_m: record.part.absoluteError,
      locked_vertices: record.part.locked ?? 0,
      normals_per_vertex: record.creaseSplit,
      crease_reference_mean_deg: record.creaseMeanDeg,
      crease_reference_max_deg: record.creaseMaxDeg,
    })),
    separated_source_wheels: sourceWheelComponents.map(({ corner, center, weldedCenter }) => ({ corner, center, welded_center: weldedCenter, source_facets: sourceWheelFacetCount })),
  });
  for (const geometry of geometries) geometry.dispose();
  for (const geometry of coverGeometries) geometry.dispose();
  for (const material of Object.values(materials)) material.dispose();
}

const manifest = {
  schema: "sema.circuitframe-presentation-assets/v1",
  source: { id: sourceManifest.id, sha256: sourceManifest.artifact.sha256, license: sourceManifest.license.spdx, attribution: sourceManifest.attribution.statement },
  transformation: {
    axis_mapping: "source +Y to vehicle +X; source -X to vehicle +Y; source +Z to vehicle +Z",
    target_dimensions_m: target,
    scale_by_source_axis: { x: scales[0], y: scales[1], z: scales[2] },
    centering: "longitudinal and lateral center at origin; minimum Z at ground",
  },
  process: {
    tool: "CircuitFrame deterministic weld, quadric-decimation and closure-segmentation LOD builder",
    debranding: "Dense front and rear badge triangle regions are excluded before welding and replaced with neutral unbranded surfaces; final legal review remains required.",
    source_wheels: "The four 252-facet wheel components in the pinned source STL are preserved as separate tire/rim meshes, radially material-segmented, and animated around their measured source centers.",
    weld_tolerance_m: weldToleranceM,
    segmentation_crease_angle_deg: segmentCreaseRad * 180 / Math.PI,
    panel_gap_probe_m: gapProbeM,
    simplifier: "meshoptimizer quadric error simplification via three/addons/libs/meshopt_simplifier.module.js with locked mesh borders",
    input_triangles: triangleCount,
    welded_body_triangles: bodyMetrics.faceCount,
    degenerate_body_triangles: body.degenerate,
    note: "Visualization LODs only. Source-wheel separation and closure segmentation preserve presentation geometry but do not create engineering CAD, CFD, crash, manufacturing, or homologation authority.",
  },
  closures: closures.map((closure) => ({
    id: closure.spec.id,
    mesh: `model-y-community-reference-closure-${closure.spec.id}`,
    hinge_origin_m: closure.origin,
    hinge_axis: closure.spec.axis,
    open_rad: closure.spec.open_rad,
    kind: closure.spec.kind,
    bounds_m: { minimum: closure.minimum, maximum: closure.maximum },
    source_triangles: closure.faces.length,
  })),
  lods: generated,
};
await writeFile(join(outputRoot, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
console.log(JSON.stringify(manifest, null, 2));
