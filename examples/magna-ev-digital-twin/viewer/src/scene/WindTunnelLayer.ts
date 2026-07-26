/**
 * Wind-tunnel presentation layer.
 *
 * Owns the studio staging (near-black room, fine grid floor with a soft mirror sheen, a bounded
 * working-section outline, restrained key/rim lighting) and the smoke: a rake of streaklines drawn
 * as camera-facing ribbons plus a denser cloud of sprite puffs, both advected through the panel
 * solution in `windTunnelField.ts`. The reported forces and the smoke therefore come from one
 * solution -- this is a source-panel potential solve with an empirical viscous/base closure for the
 * wake, not a Navier-Stokes simulation.
 *
 * The tunnel axis is fixed: air always travels along -x. `setYaw` rotates the vehicle, never the
 * flow, exactly as a turntable in a real tunnel does.
 *
 * Public API
 * ----------
 *   new WindTunnelLayer(scene, opts)  attach to an existing scene
 *   setBasis(basis)                   install an aero basis and rebuild the cached lattice
 *   setMeasurement(measurement)       feed the solved forces and the wake closure
 *   setWind(mps)                      free-stream speed
 *   setYaw(rad)                       turntable angle; rotates the vehicle about z
 *   setSurfaceCp(cp | null)           per-panel Cp overlay on the car body, null restores paint
 *   setVehicle(object3D | null)       the car to rotate, mirror and paint
 *   update(dtSeconds)                 advance the smoke one frame
 *   setVisible(bool)                  show or hide everything this layer owns
 *   dispose()                         detach and release every GPU resource
 */
import * as THREE from "three";
import {
  advect,
  createSolution,
  NEUTRAL_WAKE,
  packBasis,
  pressureRamp,
  setSolutionState,
  wakeFromMeasurement,
} from "./windTunnelField";
import type { AeroBasis, AeroField, TunnelMeasurement, TunnelSolution, WakeModel } from "./windTunnelField";

export interface WindTunnelLayerOptions {
  /** Add the studio floor, tunnel outline, background and lights. Default true. */
  staging?: boolean;
  /** Number of streaklines in the upstream rake. Default 64. */
  ribbonCount?: number;
  /** Vertices per streakline. Default 90. */
  ribbonVertices?: number;
  /** Sprite puffs advected through the same field. Default 3000. */
  puffCount?: number;
  /** Deterministic seed for the rake jitter and the turbulence volume. */
  seed?: number;
  /** Damp the unsteady wake terms for `prefers-reduced-motion`. */
  reducedMotion?: boolean;
}

export interface WindTunnelStats {
  /** Advected points per frame: ribbon vertices plus puffs. */
  particles: number;
  panels: number;
  ribbons: number;
  puffs: number;
  /** Wall time of the last `update`, milliseconds, exponentially smoothed. */
  frameMs: number;
  /** Milliseconds spent building the cached lattice in the last `setBasis`. */
  latticeBuildMs: number;
  cpRange: [number, number];
}

const RAKE_X = 4.35;
const RAKE_HALF_WIDTH = 1.26;
const RAKE_MIN_Z = 0.07;
const RAKE_MAX_Z = 1.94;
const VERTEX_SPACING_M = 0.15;
const PUFF_LIFETIME_M = 13.5;
const FLOOR_SIZE = 64;
const SMOKE_TINT = new THREE.Color(1, 0.985, 0.955);
const CP_SCALE_MIN = -2;
const CP_SCALE_MAX = 1;

const ribbonVertexShader = /* glsl */ `
attribute vec3 aTangent;
attribute float aSide;
attribute float aAge;
attribute float aDensity;
uniform float uWidth;
uniform float uOpacity;
varying float vAlpha;
varying float vEdge;
void main() {
  vec4 mv = modelViewMatrix * vec4(position, 1.0);
  vec3 tangent = (modelViewMatrix * vec4(aTangent, 0.0)).xyz;
  float tangentLength = length(tangent);
  vec3 view = normalize(-mv.xyz);
  vec3 across = cross(tangent / max(tangentLength, 1e-5), view);
  float acrossLength = length(across);
  // Edge-on segments have no stable billboard axis, so they fade out instead of flipping.
  float stable = smoothstep(0.06, 0.34, acrossLength) * step(1e-5, tangentLength);
  across = acrossLength > 1e-4 ? across / acrossLength : vec3(0.0, 0.0, 1.0);
  float depth = -mv.z;
  mv.xyz += across * aSide * uWidth * (0.55 + aAge * 2.3);
  gl_Position = projectionMatrix * mv;
  float fadeIn = smoothstep(0.0, 0.07, aAge);
  float fadeOut = 1.0 - smoothstep(0.68, 1.0, aAge);
  float near = smoothstep(0.35, 1.4, depth);
  float far = 1.0 - smoothstep(11.0, 26.0, depth);
  vAlpha = uOpacity * fadeIn * fadeOut * near * far * aDensity * stable;
  vEdge = aSide;
}
`;

const ribbonFragmentShader = /* glsl */ `
uniform vec3 uTint;
varying float vAlpha;
varying float vEdge;
void main() {
  float across = 1.0 - vEdge * vEdge;
  float soft = across * across;
  float alpha = vAlpha * soft;
  if (alpha < 0.002) discard;
  gl_FragColor = vec4(uTint * alpha, alpha);
}
`;

const puffVertexShader = /* glsl */ `
attribute float aSeed;
attribute float aLife;
uniform float uSize;
uniform float uViewportHeight;
uniform float uOpacity;
varying float vAlpha;
void main() {
  vec4 mv = modelViewMatrix * vec4(position, 1.0);
  float depth = max(-mv.z, 0.05);
  gl_Position = projectionMatrix * mv;
  float grow = 0.42 + aLife * 1.65 + aSeed * 0.5;
  gl_PointSize = clamp(uSize * grow * uViewportHeight / depth, 1.0, 168.0);
  float fadeIn = smoothstep(0.0, 0.09, aLife);
  float fadeOut = 1.0 - smoothstep(0.66, 1.0, aLife);
  float far = 1.0 - smoothstep(12.0, 27.0, depth);
  vAlpha = uOpacity * fadeIn * fadeOut * far * (0.55 + aSeed * 0.75);
}
`;

const puffFragmentShader = /* glsl */ `
uniform vec3 uTint;
varying float vAlpha;
void main() {
  vec2 offset = gl_PointCoord - 0.5;
  float radius = dot(offset, offset) * 4.0;
  if (radius > 1.0) discard;
  float falloff = exp(-3.1 * radius) - 0.045;
  float alpha = vAlpha * max(falloff, 0.0);
  if (alpha < 0.002) discard;
  gl_FragColor = vec4(uTint * alpha, alpha);
}
`;

const floorVertexShader = /* glsl */ `
varying vec2 vPlane;
void main() {
  vPlane = position.xy;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
}
`;

const floorFragmentShader = /* glsl */ `
uniform vec3 uBase;
uniform vec3 uLine;
uniform float uCell;
uniform float uHorizon;
uniform float uAlpha;
varying vec2 vPlane;
float gridMask(vec2 plane, float cell) {
  vec2 coord = plane / cell;
  vec2 wrapped = abs(fract(coord - 0.5) - 0.5) / fwidth(coord);
  return 1.0 - min(min(wrapped.x, wrapped.y), 1.0);
}
void main() {
  float distance = length(vPlane);
  float horizon = 1.0 - smoothstep(uHorizon * 0.16, uHorizon, distance);
  float fine = gridMask(vPlane, uCell) * 0.34;
  float major = gridMask(vPlane, uCell * 5.0) * 0.9;
  // Pool of light under the working section keeps the eye on the car, not the room.
  float pool = 1.0 - smoothstep(1.5, 11.0, distance);
  vec3 colour = uBase * (0.72 + pool * 0.55) + uLine * (fine + major) * horizon;
  gl_FragColor = vec4(colour, uAlpha);
}
`;

const mirrorVertexShader = /* glsl */ `
varying float vDepth;
void main() {
  vec4 world = modelMatrix * vec4(position, 1.0);
  vDepth = abs(world.z);
  gl_Position = projectionMatrix * viewMatrix * world;
}
`;

const mirrorFragmentShader = /* glsl */ `
uniform vec3 uTint;
uniform float uOpacity;
varying float vDepth;
void main() {
  // A glossy floor only holds the reflection close to the contact patch.
  float alpha = uOpacity * exp(-vDepth * 2.1);
  if (alpha < 0.003) discard;
  gl_FragColor = vec4(uTint * alpha, alpha);
}
`;

/** 32-bit avalanche mixer of two integers to a unit float; deterministic and well distributed. */
function mix32(a: number, b: number): number {
  let h = Math.imul(a ^ 0x9e3779b9, 0x85ebca6b);
  h ^= h >>> 13;
  h = Math.imul(h ^ Math.imul(b, 0x27d4eb2f), 0xc2b2ae35);
  h ^= h >>> 16;
  return (h >>> 8) / 16777216;
}

interface CpBinding {
  mesh: THREE.Mesh;
  overlay: THREE.Mesh;
  indices: Int32Array;
  weights: Float32Array;
  colours: Float32Array;
}

function disposeMaterial(material: THREE.Material | THREE.Material[]): void {
  if (Array.isArray(material)) for (const entry of material) entry.dispose();
  else material.dispose();
}

export class WindTunnelLayer {
  private readonly root = new THREE.Group();
  private readonly staging = new THREE.Group();
  private readonly smoke = new THREE.Group();
  private readonly mirror = new THREE.Group();
  private readonly options: Required<Omit<WindTunnelLayerOptions, "reducedMotion">> & { reducedMotion: boolean };

  private readonly ribbonPath: Float32Array;
  private readonly ribbonPositions: Float32Array;
  private readonly ribbonTangents: Float32Array;
  private readonly ribbonDensity: Float32Array;
  private readonly ribbonGeometry = new THREE.BufferGeometry();
  private readonly ribbonMaterial: THREE.ShaderMaterial;
  private readonly ribbonMesh: THREE.Mesh;
  private readonly rakeOrigins: Float32Array;

  private readonly puffPositions: Float32Array;
  private readonly puffLife: Float32Array;
  private readonly puffAge: Float32Array;
  private readonly puffSpan: Float32Array;
  private readonly puffCycle: Uint16Array;
  private readonly puffGeometry = new THREE.BufferGeometry();
  private readonly puffMaterial: THREE.ShaderMaterial;
  private readonly puffCloud: THREE.Points;

  private readonly headScratch: Float32Array;
  private readonly floorMaterial: THREE.ShaderMaterial;
  private readonly outlineMaterial: THREE.LineBasicMaterial;
  private readonly mirrorMaterial: THREE.ShaderMaterial;
  private readonly disposables: Array<{ dispose(): void }> = [];

  private field: AeroField | null = null;
  private solution: TunnelSolution | null = null;
  private measurement: TunnelMeasurement | null = null;
  private vehicle: THREE.Object3D | null = null;
  private vehicleBaseYaw = 0;
  private cpBindings: CpBinding[] = [];
  private surfaceCp: Float32Array | null = null;
  private windMps = 0;
  private yawRad = 0;
  private emitAccumulator = 0;
  private previousBackground: THREE.Scene["background"] = null;
  private readonly studioBackground = new THREE.Color(0x070909);
  private disposed = false;

  readonly stats: WindTunnelStats;

  constructor(private readonly scene: THREE.Scene, options: WindTunnelLayerOptions = {}) {
    this.options = {
      staging: options.staging ?? true,
      ribbonCount: options.ribbonCount ?? 64,
      ribbonVertices: options.ribbonVertices ?? 90,
      puffCount: options.puffCount ?? 3000,
      seed: options.seed ?? 20260724,
      reducedMotion: options.reducedMotion ?? false,
    };
    const { ribbonCount, ribbonVertices, puffCount } = this.options;
    const samples = ribbonCount * ribbonVertices;

    this.ribbonPath = new Float32Array(samples * 3);
    this.ribbonPositions = new Float32Array(samples * 6);
    this.ribbonTangents = new Float32Array(samples * 6);
    this.ribbonDensity = new Float32Array(samples * 2);
    this.rakeOrigins = new Float32Array(ribbonCount * 3);
    this.headScratch = new Float32Array(ribbonCount * 3);
    this.puffPositions = new Float32Array(puffCount * 3);
    this.puffLife = new Float32Array(puffCount);
    this.puffAge = new Float32Array(puffCount);
    this.puffSpan = new Float32Array(puffCount);
    this.puffCycle = new Uint16Array(puffCount);

    this.ribbonMaterial = new THREE.ShaderMaterial({
      uniforms: { uWidth: { value: 0.07 }, uOpacity: { value: 0.44 }, uTint: { value: SMOKE_TINT } },
      vertexShader: ribbonVertexShader,
      fragmentShader: ribbonFragmentShader,
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      side: THREE.DoubleSide,
      toneMapped: false,
    });
    this.puffMaterial = new THREE.ShaderMaterial({
      uniforms: { uSize: { value: 0.3 }, uViewportHeight: { value: 900 }, uOpacity: { value: 0.13 }, uTint: { value: SMOKE_TINT } },
      vertexShader: puffVertexShader,
      fragmentShader: puffFragmentShader,
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      toneMapped: false,
    });
    this.floorMaterial = new THREE.ShaderMaterial({
      uniforms: {
        uBase: { value: new THREE.Color(0x0b0e10) },
        uLine: { value: new THREE.Color(0x6d94a1) },
        uCell: { value: 0.5 },
        uHorizon: { value: 21 },
        uAlpha: { value: 0.9 },
      },
      vertexShader: floorVertexShader,
      fragmentShader: floorFragmentShader,
      transparent: true,
      depthWrite: true,
    });
    this.outlineMaterial = new THREE.LineBasicMaterial({ color: 0x9fc4cf, transparent: true, opacity: 0.16, depthWrite: false, toneMapped: false });
    this.mirrorMaterial = new THREE.ShaderMaterial({
      uniforms: { uTint: { value: new THREE.Color(0x4a6068) }, uOpacity: { value: 0.42 } },
      vertexShader: mirrorVertexShader,
      fragmentShader: mirrorFragmentShader,
      transparent: true,
      depthWrite: false,
      side: THREE.DoubleSide,
      blending: THREE.AdditiveBlending,
      toneMapped: false,
    });

    this.ribbonMesh = this.buildRibbonMesh();
    this.puffCloud = this.buildPuffCloud();
    this.smoke.add(this.ribbonMesh, this.puffCloud);
    this.smoke.visible = false;
    this.mirror.scale.set(1, 1, -1);
    this.mirror.renderOrder = -20;
    this.root.add(this.smoke, this.mirror);
    if (this.options.staging) this.buildStaging();
    this.root.add(this.staging);
    scene.add(this.root);

    this.seedRake();
    this.seedPuffs();
    this.stats = {
      particles: samples + puffCount,
      panels: 0,
      ribbons: ribbonCount,
      puffs: puffCount,
      frameMs: 0,
      latticeBuildMs: 0,
      cpRange: [-1, 1],
    };
    this.disposables.push(this.ribbonGeometry, this.ribbonMaterial, this.puffGeometry, this.puffMaterial, this.floorMaterial, this.outlineMaterial, this.mirrorMaterial);
  }

  // ---------------------------------------------------------------- construction

  private buildRibbonMesh(): THREE.Mesh {
    const { ribbonCount, ribbonVertices } = this.options;
    const samples = ribbonCount * ribbonVertices;
    const side = new Float32Array(samples * 2);
    const age = new Float32Array(samples * 2);
    for (let line = 0; line < ribbonCount; line += 1) {
      for (let v = 0; v < ribbonVertices; v += 1) {
        const slot = (line * ribbonVertices + v) * 2;
        side[slot] = -1;
        side[slot + 1] = 1;
        const fraction = v / (ribbonVertices - 1);
        age[slot] = fraction;
        age[slot + 1] = fraction;
      }
    }
    this.ribbonDensity.fill(1);
    const quads = ribbonCount * (ribbonVertices - 1);
    const indices = new Uint32Array(quads * 6);
    let cursor = 0;
    for (let line = 0; line < ribbonCount; line += 1) {
      for (let v = 0; v < ribbonVertices - 1; v += 1) {
        const a = (line * ribbonVertices + v) * 2;
        indices[cursor] = a;
        indices[cursor + 1] = a + 1;
        indices[cursor + 2] = a + 2;
        indices[cursor + 3] = a + 1;
        indices[cursor + 4] = a + 3;
        indices[cursor + 5] = a + 2;
        cursor += 6;
      }
    }
    this.ribbonGeometry.setAttribute("position", new THREE.BufferAttribute(this.ribbonPositions, 3).setUsage(THREE.DynamicDrawUsage));
    this.ribbonGeometry.setAttribute("aTangent", new THREE.BufferAttribute(this.ribbonTangents, 3).setUsage(THREE.DynamicDrawUsage));
    this.ribbonGeometry.setAttribute("aDensity", new THREE.BufferAttribute(this.ribbonDensity, 1).setUsage(THREE.DynamicDrawUsage));
    this.ribbonGeometry.setAttribute("aSide", new THREE.BufferAttribute(side, 1));
    this.ribbonGeometry.setAttribute("aAge", new THREE.BufferAttribute(age, 1));
    this.ribbonGeometry.setIndex(new THREE.BufferAttribute(indices, 1));
    const mesh = new THREE.Mesh(this.ribbonGeometry, this.ribbonMaterial);
    mesh.name = "wind-tunnel-streakline-ribbons";
    mesh.frustumCulled = false;
    mesh.renderOrder = 4;
    return mesh;
  }

  private buildPuffCloud(): THREE.Points {
    const { puffCount, seed } = this.options;
    const seeds = new Float32Array(puffCount);
    let state = seed | 0;
    for (let i = 0; i < puffCount; i += 1) {
      state = Math.imul(state ^ (state >>> 15), 0x2c1b3c6d);
      state ^= state >>> 13;
      seeds[i] = (state >>> 8) / 16777216;
    }
    this.puffGeometry.setAttribute("position", new THREE.BufferAttribute(this.puffPositions, 3).setUsage(THREE.DynamicDrawUsage));
    this.puffGeometry.setAttribute("aLife", new THREE.BufferAttribute(this.puffLife, 1).setUsage(THREE.DynamicDrawUsage));
    this.puffGeometry.setAttribute("aSeed", new THREE.BufferAttribute(seeds, 1));
    const cloud = new THREE.Points(this.puffGeometry, this.puffMaterial);
    cloud.name = "wind-tunnel-smoke-puffs";
    cloud.frustumCulled = false;
    cloud.renderOrder = 3;
    cloud.onBeforeRender = (renderer) => {
      const size = renderer.getDrawingBufferSize(new THREE.Vector2());
      this.puffMaterial.uniforms.uViewportHeight.value = size.y * 0.5;
    };
    return cloud;
  }

  private buildStaging(): void {
    this.previousBackground = this.scene.background;
    this.scene.background = this.studioBackground;

    const floor = new THREE.Mesh(new THREE.PlaneGeometry(FLOOR_SIZE, FLOOR_SIZE), this.floorMaterial);
    floor.name = "wind-tunnel-grid-floor";
    floor.renderOrder = -10;
    floor.position.z = -0.001;
    this.disposables.push(floor.geometry);

    const volume = new THREE.BoxGeometry(12.4, 6.2, 3.3);
    const outline = new THREE.LineSegments(new THREE.EdgesGeometry(volume), this.outlineMaterial);
    outline.name = "wind-tunnel-working-section";
    outline.position.set(-1.05, 0, 1.65);
    outline.renderOrder = -5;
    volume.dispose();
    this.disposables.push(outline.geometry);

    // Photographic studio, not a game level: one soft key, one cool rim, a whisper of bounce.
    const key = new THREE.DirectionalLight(0xfff3e6, 2.35);
    key.position.set(5.6, -4.1, 7.2);
    const rim = new THREE.DirectionalLight(0x9fd4e8, 1.7);
    rim.position.set(-6.4, 4.6, 2.4);
    const bounce = new THREE.HemisphereLight(0x35474f, 0x05070a, 0.85);
    this.staging.add(floor, outline, key, rim, bounce);
  }

  // ---------------------------------------------------------------- inputs

  setBasis(basis: AeroBasis | null): void {
    if (this.disposed) return;
    if (!basis) {
      this.field = null;
      this.solution = null;
      this.stats.panels = 0;
      this.smoke.visible = false;
      return;
    }
    const start = performance.now();
    this.field = packBasis(basis);
    this.solution = createSolution(this.field, { seed: this.options.seed });
    this.stats.latticeBuildMs = performance.now() - start;
    this.stats.panels = this.field.panelCount;
    this.applyWake();
    setSolutionState(this.solution, this.windMps, this.yawRad);
    this.rebindSurfaceCp();
    this.warmStart();
    this.smoke.visible = this.root.visible && this.windMps > 0.05;
  }

  setMeasurement(measurement: TunnelMeasurement | null): void {
    this.measurement = measurement;
    this.applyWake();
  }

  setWind(mps: number): void {
    this.windMps = Math.max(0, mps);
    if (this.solution) setSolutionState(this.solution, this.windMps, this.yawRad);
    this.smoke.visible = this.root.visible && this.solution !== null && this.windMps > 0.05;
  }

  setYaw(rad: number): void {
    this.yawRad = rad;
    if (this.solution) setSolutionState(this.solution, this.windMps, rad);
    // The tunnel axis never moves; the turntable does.
    if (this.vehicle) this.vehicle.rotation.z = this.vehicleBaseYaw - rad;
    this.mirror.rotation.z = this.vehicleBaseYaw - rad;
  }

  setVehicle(object3D: THREE.Object3D | null): void {
    this.clearMirror();
    this.vehicle = object3D;
    this.vehicleBaseYaw = object3D ? object3D.rotation.z : 0;
    if (!object3D) {
      this.cpBindings = [];
      return;
    }
    object3D.rotation.z = this.vehicleBaseYaw - this.yawRad;
    if (this.options.staging) this.buildMirror(object3D);
    this.rebindSurfaceCp();
  }

  setSurfaceCp(cp: ArrayLike<number> | null): void {
    if (!cp) {
      this.surfaceCp = null;
      for (const binding of this.cpBindings) binding.overlay.visible = false;
      return;
    }
    if (!this.surfaceCp || this.surfaceCp.length !== cp.length) this.surfaceCp = new Float32Array(cp.length);
    for (let i = 0; i < cp.length; i += 1) this.surfaceCp[i] = cp[i];
    // Fixed symmetric scale, the usual aerodynamic post-processing convention: stagnation is Cp = 1 and
    // the suction floor is pinned at -2, so a colour means the same pressure at every yaw and wind speed.
    this.stats.cpRange = [CP_SCALE_MIN, CP_SCALE_MAX];
    if (this.cpBindings.length === 0) this.rebindSurfaceCp();
    this.paintSurfaceCp();
  }

  setVisible(visible: boolean): void {
    this.root.visible = visible;
    this.smoke.visible = visible && this.solution !== null && this.windMps > 0.05;
    // The Cp overlay is parented to the car, not to this layer's root, so it has to be hidden explicitly
    // or the pressure map leaks into every other view mode.
    for (const binding of this.cpBindings) binding.overlay.visible = visible && this.surfaceCp !== null;
    if (this.options.staging) this.scene.background = visible ? this.studioBackground : this.previousBackground;
  }

  // ---------------------------------------------------------------- frame

  update(dtSeconds: number): void {
    if (this.disposed || !this.solution || !this.root.visible) return;
    const solution = this.solution;
    if (this.windMps <= 0.05) {
      this.smoke.visible = false;
      return;
    }
    this.smoke.visible = true;
    const started = performance.now();
    const dt = Math.min(Math.max(dtSeconds, 0), 1 / 24);
    solution.timeS += dt;

    const { ribbonCount, ribbonVertices } = this.options;
    advect(solution, this.ribbonPath, ribbonCount * ribbonVertices, dt);
    advect(solution, this.puffPositions, this.options.puffCount, dt);

    const emitInterval = VERTEX_SPACING_M / Math.max(this.windMps, 1);
    this.emitAccumulator += dt;
    let emissions = 0;
    while (this.emitAccumulator >= emitInterval && emissions < 6) {
      this.emitAccumulator -= emitInterval;
      this.emitRibbonVertex(this.emitAccumulator);
      emissions += 1;
    }
    if (this.emitAccumulator > emitInterval) this.emitAccumulator = emitInterval;

    this.recyclePuffs(dt);
    this.writeRibbonBuffers();
    this.writePuffBuffers();

    const elapsed = performance.now() - started;
    this.stats.frameMs = this.stats.frameMs === 0 ? elapsed : this.stats.frameMs * 0.9 + elapsed * 0.1;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.clearMirror();
    for (const binding of this.cpBindings) {
      binding.overlay.removeFromParent();
      binding.overlay.geometry.dispose();
      disposeMaterial(binding.overlay.material);
    }
    this.cpBindings = [];
    this.root.removeFromParent();
    for (const entry of this.disposables) entry.dispose();
    this.disposables.length = 0;
    if (this.options.staging && this.previousBackground !== undefined) this.scene.background = this.previousBackground;
  }

  // ---------------------------------------------------------------- smoke internals

  private applyWake(): void {
    if (!this.solution || !this.field) return;
    const wake: WakeModel = this.measurement
      ? wakeFromMeasurement(this.measurement, this.field)
      : { ...NEUTRAL_WAKE, separationX: this.field.minX + 0.34, centreZ: Math.max(0.35, this.field.maxZ * 0.52) };
    if (this.options.reducedMotion) {
      wake.sheddingHz = 0;
      wake.turbulence = Math.min(wake.turbulence, 0.02);
    }
    this.solution.wake = wake;
  }

  /** Deterministic rake: a staggered lattice of release points across the working section. */
  private seedRake(): void {
    const { ribbonCount } = this.options;
    const columns = Math.max(4, Math.round(Math.sqrt(ribbonCount * 1.9)));
    const rows = Math.ceil(ribbonCount / columns);
    for (let index = 0; index < ribbonCount; index += 1) {
      const column = index % columns;
      const row = Math.floor(index / columns);
      const stagger = (row % 2) * 0.5;
      const u = columns === 1 ? 0.5 : (column + stagger + 0.25) / columns;
      const v = rows === 1 ? 0.5 : row / (rows - 1);
      this.rakeOrigins[index * 3] = RAKE_X;
      this.rakeOrigins[index * 3 + 1] = (u * 2 - 1) * RAKE_HALF_WIDTH;
      this.rakeOrigins[index * 3 + 2] = RAKE_MIN_Z + v * (RAKE_MAX_Z - RAKE_MIN_Z);
    }
    for (let index = 0; index < ribbonCount; index += 1) {
      for (let v = 0; v < this.options.ribbonVertices; v += 1) {
        const slot = (index * this.options.ribbonVertices + v) * 3;
        this.ribbonPath[slot] = this.rakeOrigins[index * 3] + v * VERTEX_SPACING_M * 0.01;
        this.ribbonPath[slot + 1] = this.rakeOrigins[index * 3 + 1];
        this.ribbonPath[slot + 2] = this.rakeOrigins[index * 3 + 2];
      }
    }
  }

  private seedPuffs(): void {
    const { puffCount, seed } = this.options;
    let state = (seed ^ 0x5bf03635) | 0;
    const random = (): number => {
      state = Math.imul(state ^ (state >>> 15), 0x2c1b3c6d);
      state ^= state >>> 13;
      return (state >>> 8) / 16777216;
    };
    for (let i = 0; i < puffCount; i += 1) {
      this.puffPositions[i * 3] = RAKE_X - random() * (RAKE_X + 6.5);
      this.puffPositions[i * 3 + 1] = (random() * 2 - 1) * RAKE_HALF_WIDTH;
      this.puffPositions[i * 3 + 2] = RAKE_MIN_Z + random() * (RAKE_MAX_Z - RAKE_MIN_Z);
      this.puffSpan[i] = PUFF_LIFETIME_M * (0.7 + random() * 0.6);
      this.puffAge[i] = random() * this.puffSpan[i];
    }
  }

  /**
   * Integrate every streakline from the rake through the current field so the smoke is fully
   * formed the moment the basis lands. For a steady potential field the streakline is the
   * streamline, so this is the same curve the per-frame advection converges to.
   */
  private warmStart(): void {
    if (!this.solution) return;
    const { ribbonCount, ribbonVertices } = this.options;
    const wind = this.windMps;
    if (wind <= 0.05) return;
    const step = VERTEX_SPACING_M / Math.max(wind, 1);
    this.headScratch.set(this.rakeOrigins);
    for (let v = 0; v < ribbonVertices; v += 1) {
      for (let line = 0; line < ribbonCount; line += 1) {
        const target = (line * ribbonVertices + v) * 3;
        this.ribbonPath[target] = this.headScratch[line * 3];
        this.ribbonPath[target + 1] = this.headScratch[line * 3 + 1];
        this.ribbonPath[target + 2] = this.headScratch[line * 3 + 2];
      }
      advect(this.solution, this.headScratch, ribbonCount, step);
    }
    this.emitAccumulator = 0;
  }

  /**
   * Shift each streakline one slot downstream and release a fresh particle at the rake.
   * `elapsed` is the time since that particle should have left the rake, so several releases
   * inside one frame land at distinct stations instead of stacking into a degenerate quad.
   */
  private emitRibbonVertex(elapsed: number): void {
    const { ribbonCount, ribbonVertices } = this.options;
    const stride = ribbonVertices * 3;
    // Two metres upstream of the nose the induced velocity is a fraction of a percent, so
    // carrying the fresh particle on the free stream for at most one frame is exact enough.
    const carry = -this.windMps * elapsed;
    for (let line = 0; line < ribbonCount; line += 1) {
      const base = line * stride;
      this.ribbonPath.copyWithin(base + 3, base, base + stride - 3);
      this.ribbonPath[base] = this.rakeOrigins[line * 3] + carry;
      this.ribbonPath[base + 1] = this.rakeOrigins[line * 3 + 1];
      this.ribbonPath[base + 2] = this.rakeOrigins[line * 3 + 2];
    }
  }

  /**
   * Expand the advected centrelines into the doubled ribbon buffers.
   *
   * Density falls with local strain: a stretched streak tube carries the same smoke over more
   * length, so it thins out. It also falls to zero where consecutive releases pile up or the
   * streakline folds back on itself -- the stagnation streamline genuinely does stall against the
   * nose, and smoke that stops moving disperses rather than drawing a hard crease.
   */
  private writeRibbonBuffers(): void {
    const { ribbonCount, ribbonVertices } = this.options;
    const positions = this.ribbonPositions;
    const tangents = this.ribbonTangents;
    const density = this.ribbonDensity;
    const path = this.ribbonPath;
    const collapse = VERTEX_SPACING_M * 0.3;
    for (let line = 0; line < ribbonCount; line += 1) {
      const lineBase = line * ribbonVertices;
      for (let v = 0; v < ribbonVertices; v += 1) {
        const sample = (lineBase + v) * 3;
        const previous = v === 0 ? sample : sample - 3;
        const next = v === ribbonVertices - 1 ? sample : sample + 3;
        let tx = path[next] - path[previous];
        let ty = path[next + 1] - path[previous + 1];
        let tz = path[next + 2] - path[previous + 2];
        const length = Math.sqrt(tx * tx + ty * ty + tz * tz);
        const span = v === 0 || v === ribbonVertices - 1 ? length : length * 0.5;
        if (length > 1e-6) {
          const inverse = 1 / length;
          tx *= inverse;
          ty *= inverse;
          tz *= inverse;
        } else {
          tx = 1;
          ty = 0;
          tz = 0;
        }
        const ax = path[sample] - path[previous];
        const ay = path[sample + 1] - path[previous + 1];
        const az = path[sample + 2] - path[previous + 2];
        const bx = path[next] - path[sample];
        const by = path[next + 1] - path[sample + 1];
        const bz = path[next + 2] - path[sample + 2];
        const back = Math.sqrt(ax * ax + ay * ay + az * az);
        const forward = Math.sqrt(bx * bx + by * by + bz * bz);
        const shortest = v === 0 ? forward : v === ribbonVertices - 1 ? back : Math.min(back, forward);
        // A fold reverses the local direction; both it and a collapse kill the segment.
        const straight = back > 1e-9 && forward > 1e-9 ? (ax * bx + ay * by + az * bz) / (back * forward) : 1;
        const stretch = span / VERTEX_SPACING_M;
        const intact = Math.min(1, shortest / collapse) * Math.max(0, Math.min(1, (straight + 0.15) / 0.6));
        const thin = intact / (0.55 + 0.45 * stretch * stretch);
        const slot = (lineBase + v) * 6;
        positions[slot] = path[sample];
        positions[slot + 1] = path[sample + 1];
        positions[slot + 2] = path[sample + 2];
        positions[slot + 3] = path[sample];
        positions[slot + 4] = path[sample + 1];
        positions[slot + 5] = path[sample + 2];
        tangents[slot] = tx;
        tangents[slot + 1] = ty;
        tangents[slot + 2] = tz;
        tangents[slot + 3] = tx;
        tangents[slot + 4] = ty;
        tangents[slot + 5] = tz;
        const pair = (lineBase + v) * 2;
        density[pair] = thin;
        density[pair + 1] = thin;
      }
    }
    this.ribbonGeometry.getAttribute("position").needsUpdate = true;
    this.ribbonGeometry.getAttribute("aTangent").needsUpdate = true;
    this.ribbonGeometry.getAttribute("aDensity").needsUpdate = true;
  }

  /**
   * Puffs live a fixed path length, then fade out and re-release upstream. Nothing pops.
   * The release point is hashed from the puff index and its release count, so the cloud is
   * different on every cycle yet identical between runs for a given seed.
   */
  private recyclePuffs(dt: number): void {
    const count = this.options.puffCount;
    const travel = this.windMps * dt;
    for (let i = 0; i < count; i += 1) {
      let age = this.puffAge[i] + travel;
      if (age >= this.puffSpan[i] || this.puffPositions[i * 3] < -7.4) {
        age = 0;
        const cycle = (this.puffCycle[i] + 1) & 0xffff;
        this.puffCycle[i] = cycle;
        const draw = mix32(i, cycle * 3 + this.options.seed);
        this.puffPositions[i * 3] = RAKE_X + (draw - 0.5) * 0.5;
        this.puffPositions[i * 3 + 1] = (mix32(i + 7919, cycle * 3 + 1 + this.options.seed) * 2 - 1) * RAKE_HALF_WIDTH * 1.06;
        this.puffPositions[i * 3 + 2] = RAKE_MIN_Z + mix32(i + 104729, cycle * 3 + 2 + this.options.seed) * (RAKE_MAX_Z - RAKE_MIN_Z);
      }
      this.puffAge[i] = age;
      this.puffLife[i] = age / this.puffSpan[i];
    }
  }

  private writePuffBuffers(): void {
    this.puffGeometry.getAttribute("position").needsUpdate = true;
    this.puffGeometry.getAttribute("aLife").needsUpdate = true;
  }

  // ---------------------------------------------------------------- vehicle mirror

  private buildMirror(vehicle: THREE.Object3D): void {
    const clone = vehicle.clone(true);
    clone.traverse((object) => {
      if (object instanceof THREE.Mesh) {
        object.material = this.mirrorMaterial;
        object.castShadow = false;
        object.receiveShadow = false;
        object.renderOrder = -20;
      }
    });
    clone.rotation.z = 0;
    clone.name = "wind-tunnel-floor-reflection";
    this.mirror.add(clone);
    this.mirror.rotation.z = this.vehicleBaseYaw - this.yawRad;
  }

  /** Detach only: `Object3D.clone` shares geometry with the real car, so nothing here is ours to dispose. */
  private clearMirror(): void {
    for (const child of [...this.mirror.children]) child.removeFromParent();
  }

  // ---------------------------------------------------------------- surface pressure

  /**
   * Bind every body vertex to its four nearest panels once, so repainting a new Cp field is a
   * pure colour write. Lookup uses a uniform bucket grid over the panel centroids.
   */
  private rebindSurfaceCp(): void {
    for (const binding of this.cpBindings) {
      binding.overlay.removeFromParent();
      binding.overlay.geometry.dispose();
      disposeMaterial(binding.overlay.material);
    }
    this.cpBindings = [];
    const field = this.field;
    const vehicle = this.vehicle;
    if (!field || !vehicle) return;

    const cell = 0.55;
    const buckets = new Map<number, number[]>();
    const key = (ix: number, iy: number, iz: number): number => (ix + 512) * 1048576 + (iy + 512) * 1024 + (iz + 512);
    for (let i = 0; i < field.panelCount; i += 1) {
      const hash = key(Math.floor(field.cx[i] / cell), Math.floor(field.cy[i] / cell), Math.floor(field.cz[i] / cell));
      const bucket = buckets.get(hash);
      if (bucket) bucket.push(i);
      else buckets.set(hash, [i]);
    }

    vehicle.updateMatrixWorld(true);
    const toVehicle = new THREE.Matrix4().copy(vehicle.matrixWorld).invert();
    const local = new THREE.Matrix4();
    const vertex = new THREE.Vector3();
    const meshes: THREE.Mesh[] = [];
    vehicle.traverse((object) => {
      if (object instanceof THREE.Mesh && object.geometry.getAttribute("position")) meshes.push(object);
    });

    const nearIndex = new Int32Array(4);
    const nearDistance = new Float64Array(4);
    for (const mesh of meshes) {
      const source = mesh.geometry.getAttribute("position");
      const count = source.count;
      const indices = new Int32Array(count * 4);
      const weights = new Float32Array(count * 4);
      const colours = new Float32Array(count * 3);
      local.copy(toVehicle).multiply(mesh.matrixWorld);
      for (let v = 0; v < count; v += 1) {
        vertex.fromBufferAttribute(source, v).applyMatrix4(local);
        nearIndex.fill(-1);
        nearDistance.fill(Infinity);
        const bx = Math.floor(vertex.x / cell);
        const by = Math.floor(vertex.y / cell);
        const bz = Math.floor(vertex.z / cell);
        for (let radius = 1; radius <= 4; radius += 1) {
          for (let dx = -radius; dx <= radius; dx += 1) {
            for (let dy = -radius; dy <= radius; dy += 1) {
              for (let dz = -radius; dz <= radius; dz += 1) {
                if (radius > 1 && Math.max(Math.abs(dx), Math.abs(dy), Math.abs(dz)) < radius) continue;
                const bucket = buckets.get(key(bx + dx, by + dy, bz + dz));
                if (!bucket) continue;
                for (const panel of bucket) {
                  const ex = vertex.x - field.cx[panel];
                  const ey = vertex.y - field.cy[panel];
                  const ez = vertex.z - field.cz[panel];
                  const distance = ex * ex + ey * ey + ez * ez;
                  for (let slot = 0; slot < 4; slot += 1) {
                    if (distance >= nearDistance[slot]) continue;
                    for (let shift = 3; shift > slot; shift -= 1) {
                      nearDistance[shift] = nearDistance[shift - 1];
                      nearIndex[shift] = nearIndex[shift - 1];
                    }
                    nearDistance[slot] = distance;
                    nearIndex[slot] = panel;
                    break;
                  }
                }
              }
            }
          }
          if (nearIndex[3] >= 0) break;
        }
        // Shepard weights over the four nearest panels smooth the piecewise-constant panel field.
        let total = 0;
        for (let slot = 0; slot < 4; slot += 1) {
          const panel = nearIndex[slot];
          const weight = panel < 0 ? 0 : 1 / (nearDistance[slot] + 4e-3);
          weights[v * 4 + slot] = weight;
          indices[v * 4 + slot] = panel;
          total += weight;
        }
        if (total > 0) for (let slot = 0; slot < 4; slot += 1) weights[v * 4 + slot] /= total;
      }

      const geometry = mesh.geometry.clone();
      geometry.setAttribute("color", new THREE.BufferAttribute(colours, 3).setUsage(THREE.DynamicDrawUsage));
      geometry.deleteAttribute("uv");
      const overlay = new THREE.Mesh(
        geometry,
        new THREE.MeshLambertMaterial({ vertexColors: true, side: THREE.FrontSide, polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -2 }),
      );
      overlay.name = "wind-tunnel-surface-cp";
      overlay.visible = false;
      overlay.frustumCulled = false;
      mesh.add(overlay);
      this.cpBindings.push({ mesh, overlay, indices, weights, colours });
    }
    if (this.surfaceCp) this.paintSurfaceCp();
  }

  private paintSurfaceCp(): void {
    const cp = this.surfaceCp;
    if (!cp) return;
    const [min, max] = this.stats.cpRange;
    const inverse = 1 / (max - min);
    const rgb = new Float32Array(3);
    for (const binding of this.cpBindings) {
      const { indices, weights, colours, overlay } = binding;
      const vertices = colours.length / 3;
      for (let v = 0; v < vertices; v += 1) {
        let value = 0;
        for (let slot = 0; slot < 4; slot += 1) {
          const panel = indices[v * 4 + slot];
          if (panel >= 0 && panel < cp.length) value += cp[panel] * weights[v * 4 + slot];
        }
        // Blue = suction, red = stagnation, white = free-stream pressure.
        pressureRamp((value - min) * inverse, rgb, 0);
        colours[v * 3] = rgb[0];
        colours[v * 3 + 1] = rgb[1];
        colours[v * 3 + 2] = rgb[2];
      }
      overlay.geometry.getAttribute("color").needsUpdate = true;
      overlay.visible = true;
    }
  }
}
