/**
 * Wind-tunnel velocity field and smoke integrator.
 *
 * Pure TypeScript, no three.js. Everything here evaluates the *same* discrete solution Sema
 * integrated to produce the reported forces: a 3D constant-strength source-panel representation
 * (Hess-Smith) with an image ground plane. Potential flow alone carries no drag; the reported
 * drag comes from Sema's empirical viscous and base-pressure closure, and the wake block below is
 * a kinematic model of that closure -- it is *not* a Navier-Stokes solve and must never be
 * described as one.
 *
 * Frames
 * ------
 * Vehicle frame: +x forward (nose at +2.311 m), +y left, +z up, origin on the ground at
 * mid-wheelbase. The aero basis lives here. Yaw beta > 0 means the wind arrives from the
 * vehicle's left.
 *
 * Tunnel frame: the studio. The tunnel axis is fixed -- air always travels along -x -- and the
 * *vehicle* rotates. The two frames are related by a rotation about z:
 *
 *     p_vehicle = Rz(+beta) . p_tunnel        u_tunnel = Rz(-beta) . u_vehicle
 *
 * so a vehicle Object3D placed in the tunnel carries `rotation.z = -beta`.
 *
 * Sign convention
 * ---------------
 * `sigmaAt` is the literal contract combination `sigma_i = V*(cos b*sx_i + sin b*sy_i)`.
 * Whether that pairs with `U_inf = +V*(cos b, sin b, 0)` or with its negation depends on which
 * direction the backend solved the unit modes for, so the basis carries `solver.render_sign`:
 * +1 when `(sigma, U_inf = -V*(cos b, sin b, 0))` is already the nose-to-tail solution, -1 when
 * the whole field must be negated for display. Negating sigma and U_inf together is exact -- it
 * is the solution for the reversed freestream around the identical body -- so the rendered field
 * is always nose-to-tail regardless of which convention the basis was solved in.
 */

const INV_FOUR_PI = 1 / (4 * Math.PI);
const TWO_PI = Math.PI * 2;

export interface AeroPanelRecord {
  i: number;
  /** Panel centroid in the vehicle frame, metres. */
  c: [number, number, number];
  /** Outward unit normal. */
  n: [number, number, number];
  /** Panel area, m^2. */
  a: number;
  /** Source strength for a unit freestream along the first basis direction. */
  sx: number;
  /** Source strength for a unit freestream along the second basis direction. */
  sy: number;
}

export interface AeroBasisReference {
  frontal_area_m2: number;
  planform_area_m2: number;
  side_area_m2: number;
  wetted_area_m2: number;
  length_m: number;
  width_m: number;
  height_m: number;
  wheelbase_m: number;
  ride_height_m: number;
}

export interface AeroBasisSolver {
  residual_max: number;
  modes: number;
  ground_image: boolean;
  /** +1 when the contract combination is already the nose-to-tail field, -1 when it must be negated. */
  render_sign?: number;
  freestream_convention?: string;
  strength_model?: string;
  geometry?: string;
}

export interface AeroBasisCalibration {
  cd_pressure: number;
  cd_friction: number;
  cd_base: number;
  cd_wheels: number;
  cd_total: number;
}

/** `sema.circuitframe-aero-basis/v1`. */
export interface AeroBasis {
  schema: string;
  method: string;
  panel_count: number;
  reference: AeroBasisReference;
  panels: AeroPanelRecord[];
  solver: AeroBasisSolver;
  calibration: AeroBasisCalibration;
}

/** How a reported quantity was obtained. The backend supplies these; never synthesise one. */
export type ProvenanceTag = string;

/** Measurement block of `sema.circuitframe-wind-tunnel/v1`. */
export interface TunnelMeasurement {
  cd: number;
  cl: number;
  cy: number;
  cmz: number;
  cd_pressure: number;
  cd_friction: number;
  cd_base: number;
  cd_wheels: number;
  drag_n: number;
  lift_n: number;
  side_n: number;
  yaw_moment_nm: number;
  front_lift_n: number;
  rear_lift_n: number;
  dynamic_pressure_pa: number;
  reynolds_number: number;
  separation_x_m: number;
  cp_min: number;
  cp_max: number;
  base_pressure_coefficient: number;
  wake_width_m: number;
  wake_deficit_fraction: number;
  wake_shedding_hz: number;
  turbulence_intensity: number;
  solver_residual: number;
  force_closure_residual: number;
}

/** `sema.circuitframe-wind-tunnel/v1`. */
export interface WindTunnelFrame {
  schema: string;
  wind_mps: number;
  yaw_deg: number;
  yaw_rad: number;
  measurement: TunnelMeasurement;
  provenance: Partial<Record<keyof TunnelMeasurement, ProvenanceTag>>;
  surface_cp: number[];
}

/** Reads the wake block of a measurement into the kinematic wake model. */
export function wakeFromMeasurement(measurement: TunnelMeasurement, field: AeroField): WakeModel {
  return {
    separationX: measurement.separation_x_m,
    width: measurement.wake_width_m,
    deficit: measurement.wake_deficit_fraction,
    sheddingHz: measurement.wake_shedding_hz,
    turbulence: measurement.turbulence_intensity,
    recirculationLength: Math.max(0.6, measurement.wake_width_m * 1.35),
    centreY: 0,
    centreZ: Math.max(0.35, field.maxZ * 0.52),
  };
}

/** Struct-of-arrays repacking of an `AeroBasis`. Built once; the hot loops read only this. */
export interface AeroField {
  readonly panelCount: number;
  readonly cx: Float64Array;
  readonly cy: Float64Array;
  readonly cz: Float64Array;
  readonly nx: Float64Array;
  readonly ny: Float64Array;
  readonly nz: Float64Array;
  readonly area: Float64Array;
  /** Regularisation radius `0.5*sqrt(a_i)`, precomputed. */
  readonly rEps: Float64Array;
  readonly sx: Float64Array;
  readonly sy: Float64Array;
  readonly renderSign: number;
  readonly reference: AeroBasisReference;
  /** Axis-aligned bounds of the panel centroids, vehicle frame. */
  readonly minX: number;
  readonly maxX: number;
  readonly maxAbsY: number;
  readonly maxZ: number;
}

export function packBasis(basis: AeroBasis): AeroField {
  const panelCount = basis.panels.length;
  const cx = new Float64Array(panelCount);
  const cy = new Float64Array(panelCount);
  const cz = new Float64Array(panelCount);
  const nx = new Float64Array(panelCount);
  const ny = new Float64Array(panelCount);
  const nz = new Float64Array(panelCount);
  const area = new Float64Array(panelCount);
  const rEps = new Float64Array(panelCount);
  const sx = new Float64Array(panelCount);
  const sy = new Float64Array(panelCount);
  let minX = Infinity;
  let maxX = -Infinity;
  let maxAbsY = 0;
  let maxZ = 0;
  for (let i = 0; i < panelCount; i += 1) {
    const panel = basis.panels[i];
    cx[i] = panel.c[0];
    cy[i] = panel.c[1];
    cz[i] = panel.c[2];
    nx[i] = panel.n[0];
    ny[i] = panel.n[1];
    nz[i] = panel.n[2];
    area[i] = panel.a;
    rEps[i] = 0.5 * Math.sqrt(panel.a);
    sx[i] = panel.sx;
    sy[i] = panel.sy;
    minX = Math.min(minX, panel.c[0]);
    maxX = Math.max(maxX, panel.c[0]);
    maxAbsY = Math.max(maxAbsY, Math.abs(panel.c[1]));
    maxZ = Math.max(maxZ, panel.c[2]);
  }
  const renderSign = basis.solver.render_sign === undefined ? -1 : Math.sign(basis.solver.render_sign) || -1;
  return { panelCount, cx, cy, cz, nx, ny, nz, area, rEps, sx, sy, renderSign, reference: basis.reference, minX, maxX, maxAbsY, maxZ };
}

/**
 * Physical panel source strengths: `sigma_i = V*(cos b*sx_i + sin b*sy_i)`.
 * Pure; writes into `out` when supplied so callers can keep a single allocation.
 */
export function sigmaAt(field: AeroField, yawRad: number, windMps: number, out?: Float64Array): Float64Array {
  const sigma = out ?? new Float64Array(field.panelCount);
  const wx = windMps * Math.cos(yawRad);
  const wy = windMps * Math.sin(yawRad);
  for (let i = 0; i < field.panelCount; i += 1) sigma[i] = wx * field.sx[i] + wy * field.sy[i];
  return sigma;
}

/** The freestream vector that `sigmaAt` was solved against, vehicle frame. */
export function freeStreamAt(field: AeroField, yawRad: number, windMps: number, out?: Float64Array): Float64Array {
  const vector = out ?? new Float64Array(3);
  const scale = -field.renderSign * windMps;
  vector[0] = scale * Math.cos(yawRad);
  vector[1] = scale * Math.sin(yawRad);
  vector[2] = 0;
  return vector;
}

/**
 * Exact contract formula, vehicle frame, no approximations:
 *
 *     u(p) = U_inf + sum_i sigma_i*a_i*(p - c_i)/(4*pi*max(r, r_eps)^3) + mirrored image term
 *
 * with the image centroid reflected through z = 0 and `r_eps = 0.5*sqrt(a_i)`.
 */
export function velocityAt(field: AeroField, sigma: Float64Array, freeStream: ArrayLike<number>, p: ArrayLike<number>, out: Float64Array): Float64Array {
  const px = p[0];
  const py = p[1];
  const pz = p[2];
  let vx = freeStream[0];
  let vy = freeStream[1];
  let vz = freeStream[2];
  for (let i = 0; i < field.panelCount; i += 1) {
    const weight = sigma[i] * field.area[i] * INV_FOUR_PI;
    if (weight === 0) continue;
    const limit = field.rEps[i];
    const dx = px - field.cx[i];
    const dy = py - field.cy[i];
    const dz = pz - field.cz[i];
    let radius = Math.sqrt(dx * dx + dy * dy + dz * dz);
    if (radius < limit) radius = limit;
    let scale = weight / (radius * radius * radius);
    vx += dx * scale;
    vy += dy * scale;
    vz += dz * scale;
    const mz = pz + field.cz[i];
    radius = Math.sqrt(dx * dx + dy * dy + mz * mz);
    if (radius < limit) radius = limit;
    scale = weight / (radius * radius * radius);
    vx += dx * scale;
    vy += dy * scale;
    vz += mz * scale;
  }
  out[0] = vx;
  out[1] = vy;
  out[2] = vz;
  return out;
}

/**
 * Squared radius beyond which one panel's contribution drops below `relTol` of the wind speed.
 * `|du|/V = |cos b*sx_i + sin b*sy_i|*a_i/(4*pi*r^2)`, which is independent of wind speed, so the
 * radii only have to be refreshed when yaw changes.
 */
export function cullRadiiSq(field: AeroField, yawRad: number, relTol: number, out?: Float64Array): Float64Array {
  const radii = out ?? new Float64Array(field.panelCount);
  const cosYaw = Math.cos(yawRad);
  const sinYaw = Math.sin(yawRad);
  for (let i = 0; i < field.panelCount; i += 1) {
    const strength = Math.abs(cosYaw * field.sx[i] + sinYaw * field.sy[i]);
    radii[i] = strength * field.area[i] * INV_FOUR_PI / relTol;
  }
  return radii;
}

/**
 * Uniform bucket grid over the panel centroids, in CSR form. Built once; used to find the one
 * to three panels close enough to contribute a sheet term without scanning all of them.
 */
export interface PanelIndex {
  readonly cell: number;
  readonly x0: number;
  readonly y0: number;
  readonly z0: number;
  readonly nx: number;
  readonly ny: number;
  readonly nz: number;
  readonly starts: Int32Array;
  readonly items: Int32Array;
  readonly reach: number;
}

export function buildPanelIndex(field: AeroField): PanelIndex {
  let reach = 0;
  for (let i = 0; i < field.panelCount; i += 1) reach = Math.max(reach, field.rEps[i]);
  const cell = Math.max(reach, 0.12);
  let minX = Infinity;
  let minY = Infinity;
  let minZ = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  let maxZ = -Infinity;
  for (let i = 0; i < field.panelCount; i += 1) {
    minX = Math.min(minX, field.cx[i]);
    minY = Math.min(minY, field.cy[i]);
    minZ = Math.min(minZ, field.cz[i]);
    maxX = Math.max(maxX, field.cx[i]);
    maxY = Math.max(maxY, field.cy[i]);
    maxZ = Math.max(maxZ, field.cz[i]);
  }
  const x0 = minX - cell;
  const y0 = minY - cell;
  const z0 = minZ - cell;
  const nx = Math.floor((maxX - x0) / cell) + 2;
  const ny = Math.floor((maxY - y0) / cell) + 2;
  const nz = Math.floor((maxZ - z0) / cell) + 2;
  const counts = new Int32Array(nx * ny * nz + 1);
  const bucketOf = (i: number): number => {
    const bx = Math.floor((field.cx[i] - x0) / cell);
    const by = Math.floor((field.cy[i] - y0) / cell);
    const bz = Math.floor((field.cz[i] - z0) / cell);
    return (bz * ny + by) * nx + bx;
  };
  for (let i = 0; i < field.panelCount; i += 1) counts[bucketOf(i) + 1] += 1;
  for (let b = 0; b < counts.length - 1; b += 1) counts[b + 1] += counts[b];
  const starts = counts;
  const cursor = Int32Array.from(starts.subarray(0, starts.length - 1));
  const items = new Int32Array(field.panelCount);
  for (let i = 0; i < field.panelCount; i += 1) {
    const bucket = bucketOf(i);
    items[cursor[bucket]] = i;
    cursor[bucket] += 1;
  }
  return { cell, x0, y0, z0, nx, ny, nz, starts, items, reach };
}

/**
 * Analytic sheet closure, added to `out`.
 *
 * The contract formula is the far-field point-source form of a constant-strength source panel,
 * whose self-term at its own centroid vanishes because `p - c_i` does. The exact panel carries a
 * normal jump of `sigma_i/2` across its own sheet, so the point form is short by exactly that,
 * purely normal and purely local:  `n_i . u_point(c_i) = -sigma_i/2`. Restoring it with a compact
 * kernel that reaches only `r_eps_i` makes the body a stream surface again without touching the
 * far field, the streaklines or the wake. Derivation confirmed against the Sema solve, which
 * collocates with the classic `A_ii = 1/2` sheet diagonal.
 *
 * Apply before the render-sign negation: this is part of `u`, not of the display convention.
 */
export function sheetClosure(field: AeroField, index: PanelIndex, sigma: Float64Array, px: number, py: number, pz: number, out: Float64Array): void {
  const cell = index.cell;
  const bx = Math.floor((px - index.x0) / cell);
  if (bx < -1 || bx > index.nx) return;
  const by = Math.floor((py - index.y0) / cell);
  if (by < -1 || by > index.ny) return;
  const bz = Math.floor((pz - index.z0) / cell);
  if (bz < -1 || bz > index.nz) return;
  const iLo = Math.max(0, bx - 1);
  const iHi = Math.min(index.nx - 1, bx + 1);
  const jLo = Math.max(0, by - 1);
  const jHi = Math.min(index.ny - 1, by + 1);
  const kLo = Math.max(0, bz - 1);
  const kHi = Math.min(index.nz - 1, bz + 1);
  for (let k = kLo; k <= kHi; k += 1) {
    for (let j = jLo; j <= jHi; j += 1) {
      const rowBase = (k * index.ny + j) * index.nx;
      const from = index.starts[rowBase + iLo];
      const to = index.starts[rowBase + iHi + 1];
      for (let slot = from; slot < to; slot += 1) {
        const i = index.items[slot];
        const dx = px - field.cx[i];
        const dy = py - field.cy[i];
        const dz = pz - field.cz[i];
        const limit = field.rEps[i];
        const t2 = (dx * dx + dy * dy + dz * dz) / (limit * limit);
        if (t2 >= 1) continue;
        const window = (1 - t2) * (1 - t2);
        const jump = 0.5 * sigma[i] * window;
        out[0] += jump * field.nx[i];
        out[1] += jump * field.ny[i];
        out[2] += jump * field.nz[i];
      }
    }
  }
}

/** `velocityAt` with the per-panel radius cut from `cullRadiiSq` applied. */
export function velocityAtCulled(
  field: AeroField,
  sigma: Float64Array,
  freeStream: ArrayLike<number>,
  cullR2: Float64Array,
  px: number,
  py: number,
  pz: number,
  out: Float64Array,
): Float64Array {
  let vx = freeStream[0];
  let vy = freeStream[1];
  let vz = freeStream[2];
  for (let i = 0; i < field.panelCount; i += 1) {
    const dx = px - field.cx[i];
    const dy = py - field.cy[i];
    const dz = pz - field.cz[i];
    const distance2 = dx * dx + dy * dy + dz * dz;
    if (distance2 > cullR2[i]) continue;
    const weight = sigma[i] * field.area[i] * INV_FOUR_PI;
    const limit = field.rEps[i];
    let radius = Math.sqrt(distance2);
    if (radius < limit) radius = limit;
    let scale = weight / (radius * radius * radius);
    vx += dx * scale;
    vy += dy * scale;
    vz += dz * scale;
    const mz = pz + field.cz[i];
    radius = Math.sqrt(dx * dx + dy * dy + mz * mz);
    if (radius < limit) radius = limit;
    scale = weight / (radius * radius * radius);
    vx += dx * scale;
    vy += dy * scale;
    vz += mz * scale;
  }
  out[0] = vx;
  out[1] = vy;
  out[2] = vz;
  return out;
}

/**
 * Boundary-condition diagnostic: normal velocity at a panel centroid, closing the panel's own
 * singular contribution with the analytic constant-source sheet term `sigma_i/2` that the
 * far-field point-source approximation drops. Zero here means the body is a stream surface.
 */
export function panelNormalVelocity(field: AeroField, sigma: Float64Array, freeStream: ArrayLike<number>, index: number, scratch: Float64Array): number {
  let vx = freeStream[0] + 0.5 * sigma[index] * field.nx[index];
  let vy = freeStream[1] + 0.5 * sigma[index] * field.ny[index];
  let vz = freeStream[2] + 0.5 * sigma[index] * field.nz[index];
  const px = field.cx[index];
  const py = field.cy[index];
  const pz = field.cz[index];
  for (let i = 0; i < field.panelCount; i += 1) {
    const weight = sigma[i] * field.area[i] * INV_FOUR_PI;
    const limit = field.rEps[i];
    const dx = px - field.cx[i];
    const dy = py - field.cy[i];
    const mz = pz + field.cz[i];
    let radius = Math.sqrt(dx * dx + dy * dy + mz * mz);
    if (radius < limit) radius = limit;
    let scale = weight / (radius * radius * radius);
    vx += dx * scale;
    vy += dy * scale;
    vz += mz * scale;
    if (i === index) continue;
    const dz = pz - field.cz[i];
    radius = Math.sqrt(dx * dx + dy * dy + dz * dz);
    if (radius < limit) radius = limit;
    scale = weight / (radius * radius * radius);
    vx += dx * scale;
    vy += dy * scale;
    vz += dz * scale;
  }
  scratch[0] = vx;
  scratch[1] = vy;
  scratch[2] = vz;
  return vx * field.nx[index] + vy * field.ny[index] + vz * field.nz[index];
}

/**
 * Cached unit-mode induced velocity on a uniform lattice.
 *
 * The panel field is linear in the freestream direction, so the induced velocity for any
 * `(V, beta)` is `V*cos(b)*Kx(p) + V*sin(b)*Ky(p)` where `Kx`/`Ky` are the sums for `sx_i` and
 * `sy_i`. Those two vector fields never change, so caching them turns a per-sample
 * `O(panelCount)` loop into an `O(1)` trilinear fetch and makes dragging the yaw dial free.
 */
export interface FlowGrid {
  readonly kx: Float32Array;
  readonly ky: Float32Array;
  readonly x0: number;
  readonly y0: number;
  readonly z0: number;
  readonly cell: number;
  readonly nx: number;
  readonly ny: number;
  readonly nz: number;
}

export interface FlowGridSpec {
  x0: number;
  y0: number;
  z0: number;
  cell: number;
  nx: number;
  ny: number;
  nz: number;
}

export function buildFlowGrid(field: AeroField, spec: FlowGridSpec): FlowGrid {
  const nodes = spec.nx * spec.ny * spec.nz;
  const kx = new Float32Array(nodes * 3);
  const ky = new Float32Array(nodes * 3);
  for (let iz = 0; iz < spec.nz; iz += 1) {
    const pz = spec.z0 + iz * spec.cell;
    for (let iy = 0; iy < spec.ny; iy += 1) {
      const py = spec.y0 + iy * spec.cell;
      for (let ix = 0; ix < spec.nx; ix += 1) {
        const px = spec.x0 + ix * spec.cell;
        let ax = 0;
        let ay = 0;
        let az = 0;
        let bx = 0;
        let by = 0;
        let bz = 0;
        for (let i = 0; i < field.panelCount; i += 1) {
          const limit = field.rEps[i];
          const weight = field.area[i] * INV_FOUR_PI;
          const dx = px - field.cx[i];
          const dy = py - field.cy[i];
          const dz = pz - field.cz[i];
          let radius = Math.sqrt(dx * dx + dy * dy + dz * dz);
          if (radius < limit) radius = limit;
          let scale = weight / (radius * radius * radius);
          let gx = dx * scale;
          let gy = dy * scale;
          let gz = dz * scale;
          const mz = pz + field.cz[i];
          radius = Math.sqrt(dx * dx + dy * dy + mz * mz);
          if (radius < limit) radius = limit;
          scale = weight / (radius * radius * radius);
          gx += dx * scale;
          gy += dy * scale;
          gz += mz * scale;
          const modeX = field.sx[i];
          const modeY = field.sy[i];
          ax += modeX * gx;
          ay += modeX * gy;
          az += modeX * gz;
          bx += modeY * gx;
          by += modeY * gy;
          bz += modeY * gz;
        }
        const offset = ((iz * spec.ny + iy) * spec.nx + ix) * 3;
        kx[offset] = ax;
        kx[offset + 1] = ay;
        kx[offset + 2] = az;
        ky[offset] = bx;
        ky[offset + 1] = by;
        ky[offset + 2] = bz;
      }
    }
  }
  return { kx, ky, x0: spec.x0, y0: spec.y0, z0: spec.z0, cell: spec.cell, nx: spec.nx, ny: spec.ny, nz: spec.nz };
}

/** Trilinear fetch of `wx*Kx + wy*Ky`; samples outside the lattice clamp to the boundary cell. */
export function sampleFlowGrid(grid: FlowGrid, wx: number, wy: number, px: number, py: number, pz: number, out: Float64Array): void {
  const inverse = 1 / grid.cell;
  const fx = (px - grid.x0) * inverse;
  const fy = (py - grid.y0) * inverse;
  const fz = (pz - grid.z0) * inverse;
  let i0 = fx | 0;
  let j0 = fy | 0;
  let k0 = fz | 0;
  if (i0 < 0) i0 = 0;
  else if (i0 > grid.nx - 2) i0 = grid.nx - 2;
  if (j0 < 0) j0 = 0;
  else if (j0 > grid.ny - 2) j0 = grid.ny - 2;
  if (k0 < 0) k0 = 0;
  else if (k0 > grid.nz - 2) k0 = grid.nz - 2;
  let tx = fx - i0;
  let ty = fy - j0;
  let tz = fz - k0;
  if (tx < 0) tx = 0;
  else if (tx > 1) tx = 1;
  if (ty < 0) ty = 0;
  else if (ty > 1) ty = 1;
  if (tz < 0) tz = 0;
  else if (tz > 1) tz = 1;
  const kxData = grid.kx;
  const kyData = grid.ky;
  let rx = 0;
  let ry = 0;
  let rz = 0;
  for (let dk = 0; dk < 2; dk += 1) {
    const wk = dk === 1 ? tz : 1 - tz;
    for (let dj = 0; dj < 2; dj += 1) {
      const wj = wk * (dj === 1 ? ty : 1 - ty);
      const base = (((k0 + dk) * grid.ny + (j0 + dj)) * grid.nx + i0) * 3;
      const w0 = wj * (1 - tx);
      const w1 = wj * tx;
      rx += w0 * (wx * kxData[base] + wy * kyData[base]) + w1 * (wx * kxData[base + 3] + wy * kyData[base + 3]);
      ry += w0 * (wx * kxData[base + 1] + wy * kyData[base + 1]) + w1 * (wx * kxData[base + 4] + wy * kyData[base + 4]);
      rz += w0 * (wx * kxData[base + 2] + wy * kyData[base + 2]) + w1 * (wx * kxData[base + 5] + wy * kyData[base + 5]);
    }
  }
  out[0] = rx;
  out[1] = ry;
  out[2] = rz;
}

/**
 * Empirical wake closure, all values supplied by the backend measurement.
 * `separationX` is the vehicle-frame station where the boundary layer leaves the body; everything
 * downstream of it (smaller x) is inside the modelled wake.
 */
export interface WakeModel {
  separationX: number;
  /** Full wake width at the separation plane, metres. */
  width: number;
  /** Peak streamwise velocity deficit as a fraction of the freestream. */
  deficit: number;
  /** von Karman shedding frequency, Hz. */
  sheddingHz: number;
  /** Turbulence intensity, 0..1. */
  turbulence: number;
  /** Recirculation length used as the deficit decay scale, metres. */
  recirculationLength: number;
  /** Wake axis anchor in the vehicle frame (base centre). */
  centreY: number;
  centreZ: number;
}

export const NEUTRAL_WAKE: Readonly<WakeModel> = Object.freeze({
  separationX: -2.1,
  width: 1.62,
  deficit: 0.34,
  sheddingHz: 2.4,
  turbulence: 0.09,
  recirculationLength: 2.2,
  centreY: 0,
  centreZ: 0.82,
});

const NOISE_SIZE = 32;
const NOISE_MASK = NOISE_SIZE - 1;

/** Tileable 32^3 RGB value-noise volume. Deterministic in `seed`, so screenshots reproduce. */
function buildNoiseVolume(seed: number): Float32Array {
  const data = new Float32Array(NOISE_SIZE * NOISE_SIZE * NOISE_SIZE * 3);
  let state = (seed | 0) ^ 0x9e3779b9;
  for (let i = 0; i < data.length; i += 1) {
    state = Math.imul(state ^ (state >>> 15), 0x2c1b3c6d);
    state = Math.imul(state ^ (state >>> 12), 0x297a2d39);
    state ^= state >>> 15;
    data[i] = (state >>> 0) / 2147483648 - 1;
  }
  return data;
}

function sampleNoise(data: Float32Array, x: number, y: number, z: number, out: Float64Array): void {
  const xi = Math.floor(x);
  const yi = Math.floor(y);
  const zi = Math.floor(z);
  const fx = x - xi;
  const fy = y - yi;
  const fz = z - zi;
  const ux = fx * fx * (3 - 2 * fx);
  const uy = fy * fy * (3 - 2 * fy);
  const uz = fz * fz * (3 - 2 * fz);
  const x0 = xi & NOISE_MASK;
  const y0 = yi & NOISE_MASK;
  const z0 = zi & NOISE_MASK;
  const x1 = (xi + 1) & NOISE_MASK;
  const y1 = (yi + 1) & NOISE_MASK;
  const z1 = (zi + 1) & NOISE_MASK;
  let rx = 0;
  let ry = 0;
  let rz = 0;
  for (let dk = 0; dk < 2; dk += 1) {
    const zc = dk === 1 ? z1 : z0;
    const wk = dk === 1 ? uz : 1 - uz;
    for (let dj = 0; dj < 2; dj += 1) {
      const yc = dj === 1 ? y1 : y0;
      const wj = wk * (dj === 1 ? uy : 1 - uy);
      const rowBase = ((zc * NOISE_SIZE + yc) * NOISE_SIZE) * 3;
      const a = rowBase + x0 * 3;
      const b = rowBase + x1 * 3;
      const w0 = wj * (1 - ux);
      const w1 = wj * ux;
      rx += w0 * data[a] + w1 * data[b];
      ry += w0 * data[a + 1] + w1 * data[b + 1];
      rz += w0 * data[a + 2] + w1 * data[b + 2];
    }
  }
  out[0] = rx;
  out[1] = ry;
  out[2] = rz;
}

export interface TunnelSolutionOptions {
  /** Deterministic seed for the turbulence volume. */
  seed?: number;
  /** Longest advection step at zero flow deviation, metres. */
  maxStepMeters?: number;
  /** Hard cap on RK2 substeps per point per frame. */
  maxSubsteps?: number;
  /** Relative tolerance for `cullRadiiSq`, used by the direct fallback path. */
  cullRelTol?: number;
  /** Vehicle-frame lattice around the body. */
  nearGrid?: FlowGridSpec;
  /** Vehicle-frame lattice over the whole working section. */
  farGrid?: FlowGridSpec;
}

export const DEFAULT_NEAR_GRID: Readonly<FlowGridSpec> = Object.freeze({ x0: -3.6, y0: -1.9, z0: 0, cell: 0.075, nx: 92, ny: 52, nz: 33 });
export const DEFAULT_FAR_GRID: Readonly<FlowGridSpec> = Object.freeze({ x0: -10.5, y0: -6, z0: 0, cell: 0.3, nx: 58, ny: 41, nz: 14 });

/** Everything the integrator needs for one `(wind, yaw, wake, time)` state. */
export interface TunnelSolution {
  readonly field: AeroField;
  readonly near: FlowGrid;
  readonly far: FlowGrid;
  readonly index: PanelIndex;
  readonly sigma: Float64Array;
  readonly freeStream: Float64Array;
  readonly cullR2: Float64Array;
  wake: WakeModel;
  windMps: number;
  yawRad: number;
  timeS: number;
  /** Cached `cos(yaw)`/`sin(yaw)` for the frame rotation. */
  cosYaw: number;
  sinYaw: number;
  /** Cached `windMps*cos(yaw)` / `windMps*sin(yaw)` lattice weights. */
  modeWeightX: number;
  modeWeightY: number;
  readonly maxStepMeters: number;
  readonly maxSubsteps: number;
  readonly noise: Float32Array;
  /** Blend margin between the near and far lattices, metres. */
  readonly blendMargin: number;
  /** Scratch, never allocated in the hot loop. */
  readonly scratchA: Float64Array;
  readonly scratchB: Float64Array;
  readonly scratchC: Float64Array;
}

export function createSolution(field: AeroField, options: TunnelSolutionOptions = {}): TunnelSolution {
  const near = buildFlowGrid(field, options.nearGrid ?? DEFAULT_NEAR_GRID);
  const far = buildFlowGrid(field, options.farGrid ?? DEFAULT_FAR_GRID);
  const solution: TunnelSolution = {
    field,
    near,
    far,
    index: buildPanelIndex(field),
    sigma: new Float64Array(field.panelCount),
    freeStream: new Float64Array(3),
    cullR2: new Float64Array(field.panelCount),
    wake: { ...NEUTRAL_WAKE },
    windMps: 0,
    yawRad: 0,
    timeS: 0,
    cosYaw: 1,
    sinYaw: 0,
    modeWeightX: 0,
    modeWeightY: 0,
    maxStepMeters: options.maxStepMeters ?? 1.1,
    maxSubsteps: options.maxSubsteps ?? 8,
    noise: buildNoiseVolume(options.seed ?? 20260724),
    blendMargin: 0.32,
    scratchA: new Float64Array(3),
    scratchB: new Float64Array(3),
    scratchC: new Float64Array(3),
  };
  setSolutionState(solution, 0, 0, options.cullRelTol ?? 2e-4);
  return solution;
}

/** Recombine the cached unit modes for a new wind speed and yaw. Cheap: no lattice rebuild. */
export function setSolutionState(solution: TunnelSolution, windMps: number, yawRad: number, cullRelTol = 2e-4): void {
  solution.windMps = windMps;
  solution.yawRad = yawRad;
  solution.cosYaw = Math.cos(yawRad);
  solution.sinYaw = Math.sin(yawRad);
  solution.modeWeightX = windMps * solution.cosYaw;
  solution.modeWeightY = windMps * solution.sinYaw;
  sigmaAt(solution.field, yawRad, windMps, solution.sigma);
  freeStreamAt(solution.field, yawRad, windMps, solution.freeStream);
  cullRadiiSq(solution.field, yawRad, cullRelTol, solution.cullR2);
}

function smoothStep(edge0: number, edge1: number, value: number): number {
  const t = (value - edge0) / (edge1 - edge0);
  if (t <= 0) return 0;
  if (t >= 1) return 1;
  return t * t * (3 - 2 * t);
}

/** Potential velocity in the *vehicle* frame, already carrying the render sign. */
function potentialVehicle(solution: TunnelSolution, px: number, py: number, pz: number, out: Float64Array): void {
  const near = solution.near;
  const margin = solution.blendMargin;
  const nearX1 = near.x0 + (near.nx - 1) * near.cell;
  const nearY1 = near.y0 + (near.ny - 1) * near.cell;
  const nearZ1 = near.z0 + (near.nz - 1) * near.cell;
  let weight = smoothStep(near.x0, near.x0 + margin, px) * smoothStep(nearX1, nearX1 - margin, px);
  weight *= smoothStep(near.y0, near.y0 + margin, py) * smoothStep(nearY1, nearY1 - margin, py);
  weight *= smoothStep(nearZ1, nearZ1 - margin, pz);
  const wx = solution.modeWeightX;
  const wy = solution.modeWeightY;
  if (weight >= 1) {
    sampleFlowGrid(near, wx, wy, px, py, pz, out);
  } else if (weight <= 0) {
    sampleFlowGrid(solution.far, wx, wy, px, py, pz, out);
  } else {
    const blend = solution.scratchC;
    sampleFlowGrid(near, wx, wy, px, py, pz, out);
    sampleFlowGrid(solution.far, wx, wy, px, py, pz, blend);
    out[0] = blend[0] + (out[0] - blend[0]) * weight;
    out[1] = blend[1] + (out[1] - blend[1]) * weight;
    out[2] = blend[2] + (out[2] - blend[2]) * weight;
  }
  out[0] += solution.freeStream[0];
  out[1] += solution.freeStream[1];
  out[2] += solution.freeStream[2];
  sheetClosure(solution.field, solution.index, solution.sigma, px, py, pz, out);
  const sign = solution.field.renderSign;
  out[0] *= sign;
  out[1] *= sign;
  out[2] *= sign;
}

/**
 * Adds the empirical wake to a vehicle-frame velocity: a Gaussian-profile momentum deficit that
 * grows and decays downstream of the separation plane, a two-sided von Karman oscillation at the
 * supplied shedding frequency, and band-limited turbulence scaled by the supplied intensity.
 */
function applyWake(solution: TunnelSolution, px: number, py: number, pz: number, velocity: Float64Array): void {
  const wake = solution.wake;
  const wind = solution.windMps;
  if (wind <= 1e-6) return;
  const downstream = wake.separationX - px;
  if (downstream <= 0) return;
  const onset = smoothStep(0, 0.5, downstream);
  // The wake axis follows the freestream, so at yaw it trails off to the side of the body.
  const drift = solution.cosYaw === 0 ? 0 : (solution.sinYaw / solution.cosYaw) * downstream;
  const offsetY = py - (wake.centreY - drift);
  const offsetZ = pz - wake.centreZ;
  const halfWidth = 0.5 * wake.width * (1 + 0.22 * downstream / Math.max(wake.recirculationLength, 0.4));
  const halfHeight = halfWidth * 0.82;
  const radial = (offsetY * offsetY) / (halfWidth * halfWidth) + (offsetZ * offsetZ) / (halfHeight * halfHeight);
  const profile = Math.exp(-radial * 1.35);
  if (profile < 1e-3) return;
  const decay = 1 / (1 + downstream / Math.max(wake.recirculationLength, 0.4));
  const strength = onset * profile;

  const deficit = wake.deficit * strength * decay;
  velocity[0] -= velocity[0] * deficit;
  velocity[1] -= velocity[1] * deficit;
  velocity[2] -= velocity[2] * deficit;

  // von Karman street: vortices convect at ~0.8 U, and the two shear layers oscillate in antiphase.
  const convection = Math.max(0.35 * wind, 1);
  const phase = TWO_PI * wake.sheddingHz * (solution.timeS - downstream / convection);
  const swing = Math.sin(phase);
  const amplitude = wind * (0.10 + 0.55 * wake.deficit) * strength * decay;
  const lateral = Math.tanh(offsetY / halfWidth * 1.6);
  const vertical = Math.tanh(offsetZ / halfHeight * 1.6);
  velocity[1] += amplitude * swing * lateral;
  velocity[2] += amplitude * 0.52 * Math.sin(phase - 1.15) * vertical;

  if (wake.turbulence <= 0) return;
  const noise = solution.scratchB;
  const drift2 = solution.timeS * 0.6;
  sampleNoise(solution.noise, px * 1.7 - drift2 * 4, py * 1.7, pz * 1.7 + drift2, noise);
  const eddy = wind * wake.turbulence * onset * (0.28 + 0.92 * profile) * smoothStep(0, 1.1, downstream);
  velocity[0] += noise[0] * eddy;
  velocity[1] += noise[1] * eddy * 1.25;
  velocity[2] += noise[2] * eddy * 1.05;
}

/**
 * Rendered velocity in the *tunnel* frame at a tunnel-frame point: rotate into the vehicle frame,
 * evaluate the panel solution plus the wake closure, rotate the result back.
 */
export function flowVelocity(solution: TunnelSolution, px: number, py: number, pz: number, out: Float64Array): void {
  const cos = solution.cosYaw;
  const sin = solution.sinYaw;
  const vx = cos * px - sin * py;
  const vy = sin * px + cos * py;
  potentialVehicle(solution, vx, vy, pz, out);
  applyWake(solution, vx, vy, pz, out);
  const ux = out[0];
  const uy = out[1];
  out[0] = cos * ux + sin * uy;
  out[1] = cos * uy - sin * ux;
}

/**
 * RK2 (midpoint) advection of packed `xyz` tunnel-frame positions, in place.
 *
 * The substep count is a local CFL: the step length is shortened where the flow deviates from the
 * freestream, which is exactly where the field has structure, so a particle crossing the nose or
 * the shoulder cannot tunnel through the body while one drifting in the far field still takes a
 * single step. Nothing is allocated here.
 */
export function advect(solution: TunnelSolution, positions: Float32Array, count: number, dtSeconds: number, floorZ = 0.012): void {
  if (dtSeconds <= 0 || solution.windMps <= 1e-6) return;
  const velocity = solution.scratchA;
  const wind = solution.windMps;
  const maxStep = solution.maxStepMeters;
  const maxSubsteps = solution.maxSubsteps;
  for (let index = 0; index < count; index += 1) {
    const base = index * 3;
    let px = positions[base];
    let py = positions[base + 1];
    let pz = positions[base + 2];
    flowVelocity(solution, px, py, pz, velocity);
    const dx = velocity[0] + wind;
    const deviation = Math.sqrt(dx * dx + velocity[1] * velocity[1] + velocity[2] * velocity[2]) / wind;
    const speed = Math.sqrt(velocity[0] * velocity[0] + velocity[1] * velocity[1] + velocity[2] * velocity[2]);
    const allowed = maxStep / (1 + 9 * deviation);
    let substeps = Math.ceil(speed * dtSeconds / allowed);
    if (!(substeps >= 1)) substeps = 1;
    else if (substeps > maxSubsteps) substeps = maxSubsteps;
    const step = dtSeconds / substeps;
    const half = step * 0.5;
    for (let s = 0; s < substeps; s += 1) {
      if (s > 0) flowVelocity(solution, px, py, pz, velocity);
      let mx = px + velocity[0] * half;
      let my = py + velocity[1] * half;
      let mz = pz + velocity[2] * half;
      if (mz < floorZ) mz = floorZ;
      flowVelocity(solution, mx, my, mz, velocity);
      px += velocity[0] * step;
      py += velocity[1] * step;
      pz += velocity[2] * step;
      if (pz < floorZ) pz = floorZ;
    }
    positions[base] = px;
    positions[base + 1] = py;
    positions[base + 2] = pz;
  }
}

/** Five-stop blue-cyan-green-yellow-red pressure ramp, the usual automotive Cp scale.
 *  `t` is `Cp` normalised to 0..1 over a fixed [-2, +1] window. Writes linear RGB. */
const CP_STOPS: ReadonlyArray<readonly [number, number, number]> = [
  [0.05, 0.09, 0.55],
  [0.03, 0.52, 0.82],
  [0.13, 0.66, 0.31],
  [0.92, 0.76, 0.10],
  [0.74, 0.08, 0.06],
];

export function pressureRamp(t: number, out: Float32Array, offset: number): void {
  const clamped = t <= 0 ? 0 : t >= 1 ? 1 : t;
  const scaled = clamped * (CP_STOPS.length - 1);
  const low = Math.min(CP_STOPS.length - 2, Math.floor(scaled));
  const frac = scaled - low;
  const a = CP_STOPS[low];
  const b = CP_STOPS[low + 1];
  out[offset] = a[0] + (b[0] - a[0]) * frac;
  out[offset + 1] = a[1] + (b[1] - a[1]) * frac;
  out[offset + 2] = a[2] + (b[2] - a[2]) * frac;
}
