//! B1: particles (docs/PHYSICS.md "physics.particles").
//!
//! Point particles with a radius in a periodic box, a sphere or a slab whose
//! bottom plane is a membrane. Storage is structure-of-arrays (positions,
//! velocities for inertial dynamics, forces, displacement since insertion,
//! species `u16`, discrete state `u8`, stable id `u32`, motor attachment).
//!
//! Per step: forces (pair energies with symbolically derived `dU/dr` over a
//! cell list rebuilt every step, external fields, energy walls), the
//! integrator (Brownian Euler–Maruyama, Langevin BAOAB, NVE velocity Verlet),
//! then — sequentially, in a fixed order — motor attach/detach/advance, Doi
//! reactions, Markov state transitions and zero-order supply.
//!
//! Units: SI throughout (m, s, J, kg, K, C). Kernels receive SI numbers; frames
//! carry positions in the engine's declared `frame_unit`.
//!
//! Determinism: every random number is drawn from a counter-based stream keyed
//! by `(seed, particle id or pair of ids, step, purpose)`, so no draw depends on
//! the thread count, the partition or the particle order. Parallel loops write
//! disjoint per-particle outputs from read-only inputs; each particle sums its
//! own pair forces in cell-list order (no shared accumulators); every reduction
//! (observables, energies) runs sequentially in particle order. Reaction
//! candidates are resolved in the order of a random priority drawn from their
//! own stream, so a trajectory is bit-identical for any thread count.

use std::collections::HashMap;
use std::sync::Arc;

use sema_kernel::{Kernel, ScalarFn};

use crate::engine::Engine;
use crate::frame::{Channel, ChannelData, EngineKind, Event, Frame};
use crate::PhysicsError;

/// Boltzmann constant, J/K (exact, SI 2019).
pub const K_B: f64 = 1.380_649e-23;
/// Avogadro constant, 1/mol (exact, SI 2019).
pub const N_A: f64 = 6.022_140_76e23;
/// Most parameters a particle kernel may take.
pub const MAX_ARGS: usize = 32;
const NONE: u32 = u32::MAX;
/// Particles below which a sweep runs on the calling thread.
const PAR_MIN: usize = 512;
/// Most grid cells a cell list allocates (the cell edge grows beyond this).
const MAX_CELLS: usize = 1 << 19;
/// Exact state-chain integration is bounded even for pathological rate laws.
/// Exhaustion fails the engine rather than truncating the chain silently.
const MAX_MARKOV_JUMPS_PER_PARTICLE_STEP: usize = 4096;
const MAX_MARKOV_JUMPS_PER_STEP: usize = 1_000_000;

/// Particle event kinds (frame event table; docs/PHYSICS.md §5.7).
pub mod particle_event {
    /// A particle was added: `a` = id, `b` = species, `pos`.
    pub const ADD: u16 = 256;
    /// A particle was removed by `remove`: `a` = id, `b` = species, `pos`.
    pub const REMOVE: u16 = 257;
    /// Doi fusion `A + B -> C`: `a` = id of the A educt, which becomes the
    /// product and keeps its id; `b` = id of the consumed B educt; `pos` =
    /// product position; payload = `[product species, reaction index]`.
    pub const FUSE: u16 = 258;
    /// Fission `C -> P1 + P2 (+ …)`: one event per extra product. `a` = id of
    /// the parent, which becomes P1 and keeps its id; `b` = id of the new
    /// particle; `pos` = its position; payload = `[its species, reaction index]`.
    pub const SPLIT: u16 = 259;
    /// Conversion `A -> B`: `a` = id, `b` = new species, `pos`, payload =
    /// `[old species, reaction index]`.
    pub const CONVERT: u16 = 260;
    /// Markov transition: `a` = id, `b` = species, `pos`, payload = `[from, to]`.
    pub const TRANSITION: u16 = 261;
    /// Zero-order supply moved a particle between states: as `TRANSITION`.
    pub const SUPPLY: u16 = 262;
    /// A particle attached to a track: `a` = id, `b` = track index (within
    /// its `tracks` system), `pos`, payload = `[arc position (frame unit),
    /// direction ±1]`.
    pub const ATTACH: u16 = 263;
    /// A particle detached: `a` = id, `b` = track, `pos`, payload = `[arc
    /// position (frame unit), reason: 0 off-rate, 1 end of track]`.
    pub const DETACH: u16 = 264;
}

// ---------------------------------------------------------------------------
// Counter-based random streams.

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

#[inline]
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// RNG stream ids. Plain purposes are small constants; per-index purposes
/// (one stream per reaction or motor system) use [`stream::indexed`], which
/// puts the purpose in the high 32 bits, so no two (purpose, index) pairs —
/// and no plain purpose — share a stream for the same `(seed, a, b)` key.
mod stream {
    pub const MOVE: u64 = 1;
    pub const THERMOSTAT: u64 = 2;
    pub const MARKOV: u64 = 3;
    pub const SUPPLY: u64 = 4;
    pub const PLACE: u64 = 5;
    pub const VELOCITY: u64 = 7;
    /// Indexed purposes.
    pub const SPLIT_PLACE: u64 = 6;
    pub const REACT: u64 = 8;
    pub const MOTOR: u64 = 9;

    #[inline]
    pub fn indexed(purpose: u64, index: u64) -> u64 {
        debug_assert!(index <= u32::MAX as u64);
        (purpose << 32) | (index & 0xFFFF_FFFF)
    }
}

/// SplitMix64 over a key derived from `(seed, a, b, stream)`.
pub struct Rng {
    s: u64,
    spare: Option<f64>,
}

impl Rng {
    #[inline]
    pub fn new(seed: u64, a: u64, b: u64, stream: u64) -> Rng {
        let k = mix(mix(mix(seed ^ GOLDEN) ^ a) ^ b.wrapping_mul(GOLDEN) ^ stream.rotate_left(40));
        Rng { s: k, spare: None }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.s = self.s.wrapping_add(GOLDEN);
        mix(self.s)
    }

    /// Uniform in `[0, 1)`.
    #[inline]
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// Standard normal (Marsaglia polar method).
    #[inline]
    pub fn normal(&mut self) -> f64 {
        if let Some(s) = self.spare.take() {
            return s;
        }
        loop {
            let u = 2.0 * self.uniform() - 1.0;
            let v = 2.0 * self.uniform() - 1.0;
            let s = u * u + v * v;
            if s > 0.0 && s < 1.0 {
                let m = (-2.0 * s.ln() / s).sqrt();
                self.spare = Some(v * m);
                return u * m;
            }
        }
    }

    pub fn unit_vector(&mut self) -> [f64; 3] {
        loop {
            let v = [self.normal(), self.normal(), self.normal()];
            let n = norm(v);
            if n > 1e-12 {
                return [v[0] / n, v[1] / n, v[2] / n];
            }
        }
    }

    pub fn poisson(&mut self, mean: f64) -> u64 {
        if mean <= 0.0 {
            return 0;
        }
        if mean < 30.0 {
            let limit = (-mean).exp();
            let mut k = 0u64;
            let mut p = self.uniform();
            while p > limit {
                k += 1;
                p *= self.uniform();
            }
            k
        } else {
            (mean + mean.sqrt() * self.normal()).round().max(0.0) as u64
        }
    }
}

#[inline]
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// Probability of at least one event of rate `k` in `dt`.
#[inline]
fn jump(k: f64, dt: f64) -> f64 {
    -(-k * dt).exp_m1()
}

// ---------------------------------------------------------------------------
// Geometry.

/// The simulation box.
#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    /// `[0, Lx) × [0, Ly) × [0, Lz)`, periodic in every axis.
    Periodic([f64; 3]),
    /// A sphere of this radius centred at the origin; its surface is the membrane.
    Sphere(f64),
    /// `[0, Lx) × [0, Ly)` periodic, `z ∈ [0, Lz]` bounded; the plane `z = 0`
    /// is the membrane, `z = Lz` a second wall.
    Slab([f64; 3]),
}

impl Geometry {
    pub fn code(&self) -> u8 {
        match self {
            Geometry::Periodic(_) => 1,
            Geometry::Sphere(_) => 2,
            Geometry::Slab(_) => 3,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Geometry::Periodic(_) => "periodic",
            Geometry::Sphere(_) => "sphere",
            Geometry::Slab(_) => "slab",
        }
    }

    pub fn volume(&self) -> f64 {
        match self {
            Geometry::Periodic(l) | Geometry::Slab(l) => l[0] * l[1] * l[2],
            Geometry::Sphere(r) => 4.0 / 3.0 * std::f64::consts::PI * r * r * r,
        }
    }

    /// `[x, y, z]` extents (sphere: radius, 0, 0).
    pub fn extents(&self) -> [f64; 3] {
        match self {
            Geometry::Periodic(l) | Geometry::Slab(l) => *l,
            Geometry::Sphere(r) => [*r, 0.0, 0.0],
        }
    }

    pub fn has_membrane(&self) -> bool {
        !matches!(self, Geometry::Periodic(_))
    }

    fn space(&self) -> Space {
        let (lo, len, periodic) = match self {
            Geometry::Periodic(l) => ([0.0; 3], *l, [true; 3]),
            Geometry::Sphere(r) => ([-r; 3], [2.0 * r; 3], [false; 3]),
            Geometry::Slab(l) => ([0.0; 3], *l, [true, true, false]),
        };
        Space {
            lo,
            len,
            inv_len: len.map(|l| 1.0 / l),
            periodic,
        }
    }

    /// Surface gap between a particle of radius `a` at `p` and the membrane
    /// (sphere surface; slab plane `z = 0`); `+inf` in a periodic box.
    #[inline]
    pub fn membrane_gap(&self, p: [f64; 3], a: f64) -> f64 {
        match self {
            Geometry::Periodic(_) => f64::INFINITY,
            Geometry::Sphere(r) => r - norm(p) - a,
            Geometry::Slab(_) => p[2] - a,
        }
    }

    /// Whether a particle of radius `a` at `p` lies inside (periodic axes
    /// are always inside after wrapping).
    fn contains(&self, p: [f64; 3], a: f64) -> bool {
        match self {
            Geometry::Periodic(_) => true,
            Geometry::Sphere(r) => norm(p) <= r - a,
            Geometry::Slab(l) => p[2] >= a && p[2] <= l[2] - a,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Space {
    lo: [f64; 3],
    len: [f64; 3],
    inv_len: [f64; 3],
    periodic: [bool; 3],
}

impl Space {
    /// `a - b` under the minimum-image convention on periodic axes.
    #[inline]
    fn delta(&self, a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        let mut d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        for (k, x) in d.iter_mut().enumerate() {
            if self.periodic[k] {
                *x -= self.len[k] * (*x * self.inv_len[k]).round();
            }
        }
        d
    }

    #[inline]
    fn wrap(&self, p: &mut [f64; 3]) {
        for (k, x) in p.iter_mut().enumerate() {
            if self.periodic[k] {
                let mut y = (*x - self.lo[k]).rem_euclid(self.len[k]);
                if y >= self.len[k] {
                    y = 0.0;
                }
                *x = self.lo[k] + y;
            }
        }
    }
}

/// How the box boundary acts on particles.
#[derive(Clone)]
pub enum Wall {
    /// Specular reflection of the particle surface at the boundary.
    Reflect,
    /// A wall energy `U(h, …)` of the surface gap `h`, applied while
    /// `h < cutoff` (shifted to 0 there when `shift`), plus reflection as a
    /// containment guard.
    Energy(WallEnergy),
}

#[derive(Clone)]
pub struct WallEnergy {
    pub energy: BoundFn,
    /// `dU/dh` (symbolic derivative).
    pub force: BoundFn,
    pub cutoff: f64,
    pub shift: bool,
}

/// Integrator and its parameters (SI).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dynamics {
    /// Overdamped Euler–Maruyama: `x += D/kT F dt + sqrt(2 D dt) ξ`.
    Brownian { temperature: f64, dt: f64 },
    /// BAOAB Langevin with friction `γ` (1/s).
    Langevin {
        temperature: f64,
        friction: f64,
        dt: f64,
    },
    /// NVE velocity Verlet.
    Verlet { dt: f64 },
}

impl Dynamics {
    pub fn dt(&self) -> f64 {
        match *self {
            Dynamics::Brownian { dt, .. }
            | Dynamics::Langevin { dt, .. }
            | Dynamics::Verlet { dt } => dt,
        }
    }

    pub fn temperature(&self) -> Option<f64> {
        match *self {
            Dynamics::Brownian { temperature, .. } | Dynamics::Langevin { temperature, .. } => {
                Some(temperature)
            }
            Dynamics::Verlet { .. } => None,
        }
    }

    pub fn inertial(&self) -> bool {
        !matches!(self, Dynamics::Brownian { .. })
    }

    pub fn name(&self) -> &'static str {
        match self {
            Dynamics::Brownian { .. } => "brownian",
            Dynamics::Langevin { .. } => "langevin",
            Dynamics::Verlet { .. } => "verlet",
        }
    }
}

// ---------------------------------------------------------------------------
// Kernel argument binding.

/// A value the engine supplies to a kernel parameter by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auto {
    /// Position components, m.
    X,
    Y,
    Z,
    /// Pair distance, m.
    R,
    /// Wall surface gap, m.
    H,
    /// Membrane surface gap, m.
    Membrane,
    /// Simulated time, s.
    T,
    /// The particle's radius (walls), m.
    Radius,
    /// Pair radii (m) and charges (C) of the two species.
    RadiusA,
    RadiusB,
    ChargeA,
    ChargeB,
    /// An engine input by index.
    Input(usize),
}

impl Auto {
    pub fn name(self) -> &'static str {
        match self {
            Auto::X => "x",
            Auto::Y => "y",
            Auto::Z => "z",
            Auto::R => "r",
            Auto::H => "h",
            Auto::Membrane => "membrane",
            Auto::T => "t",
            Auto::Radius => "radius",
            Auto::RadiusA => "radius_a",
            Auto::RadiusB => "radius_b",
            Auto::ChargeA => "charge_a",
            Auto::ChargeB => "charge_b",
            Auto::Input(_) => "input",
        }
    }
}

/// Values for [`Auto`] parameters at one evaluation.
#[derive(Clone, Copy, Default)]
pub struct Env<'a> {
    pub x: [f64; 3],
    pub r: f64,
    pub h: f64,
    pub membrane: f64,
    pub t: f64,
    pub radius: f64,
    pub radius_a: f64,
    pub radius_b: f64,
    pub charge_a: f64,
    pub charge_b: f64,
    pub inputs: &'a [f64],
}

impl Env<'_> {
    #[inline]
    fn get(&self, a: Auto) -> f64 {
        match a {
            Auto::X => self.x[0],
            Auto::Y => self.x[1],
            Auto::Z => self.x[2],
            Auto::R => self.r,
            Auto::H => self.h,
            Auto::Membrane => self.membrane,
            Auto::T => self.t,
            Auto::Radius => self.radius,
            Auto::RadiusA => self.radius_a,
            Auto::RadiusB => self.radius_b,
            Auto::ChargeA => self.charge_a,
            Auto::ChargeB => self.charge_b,
            Auto::Input(k) => self.inputs[k],
        }
    }
}

/// A kernel's argument layout: fixed values plus engine-supplied slots.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub args: Vec<f64>,
    pub autos: Vec<(usize, Auto)>,
}

impl Bound {
    /// Map each equation parameter (in order) to an automatic value
    /// (`automatic` names), a fixed value (`fixed`), or an engine input.
    pub fn new(
        what: &str,
        equation: &str,
        params: &[String],
        automatic: &[Auto],
        fixed: &[(String, f64)],
        inputs: &[String],
    ) -> Result<Bound, PhysicsError> {
        if params.len() > MAX_ARGS {
            return Err(PhysicsError::value(format!(
                "{what} `{equation}` takes {} parameters; particle kernels take at most {MAX_ARGS}",
                params.len()
            )));
        }
        for (name, _) in fixed {
            if !params.contains(name) {
                return Err(PhysicsError::value(format!(
                    "{what} params names `{name}`, which is not a parameter of `{equation}` ({})",
                    params.join(", ")
                )));
            }
        }
        let mut args = vec![0.0; params.len()];
        let mut autos = Vec::new();
        for (slot, p) in params.iter().enumerate() {
            if let Some(a) = automatic.iter().find(|a| a.name() == p) {
                if fixed.iter().any(|(n, _)| n == p) {
                    return Err(PhysicsError::value(format!(
                        "{what}: `{p}` is supplied by the engine and cannot be given in params"
                    )));
                }
                autos.push((slot, *a));
            } else if let Some((_, v)) = fixed.iter().find(|(n, _)| n == p) {
                args[slot] = *v;
            } else if let Some(k) = inputs.iter().position(|n| n == p) {
                autos.push((slot, Auto::Input(k)));
            } else {
                let auto: Vec<&str> = automatic.iter().map(|a| a.name()).collect();
                return Err(PhysicsError::value(format!(
                    "{what}: parameter `{p}` of `{equation}` is unbound; give it in params={{...}}{}{}",
                    if auto.is_empty() { String::new() } else { format!(" (engine-supplied: {})", auto.join(", ")) },
                    if inputs.is_empty() { String::new() } else { format!(" or name an engine input ({})", inputs.join(", ")) }
                )));
            }
        }
        Ok(Bound { args, autos })
    }

    pub fn uses(&self, a: Auto) -> bool {
        self.autos.iter().any(|(_, x)| *x == a)
    }

    #[inline]
    fn fill(&self, env: &Env<'_>, buf: &mut [f64; MAX_ARGS]) -> usize {
        let n = self.args.len();
        buf[..n].copy_from_slice(&self.args);
        for (slot, a) in &self.autos {
            buf[*slot] = env.get(*a);
        }
        n
    }

    /// Fix every automatic value except `keep`, returning the arguments and
    /// the slot of `keep` (if the equation takes it).
    fn specialize(&self, env: &Env<'_>, keep: Auto) -> ([f64; MAX_ARGS], usize, Option<usize>) {
        let mut buf = [0.0; MAX_ARGS];
        let n = self.args.len();
        buf[..n].copy_from_slice(&self.args);
        let mut slot = None;
        for (s, a) in &self.autos {
            if *a == keep {
                slot = Some(*s);
            } else {
                buf[*s] = env.get(*a);
            }
        }
        (buf, n, slot)
    }
}

/// A compiled scalar kernel with its argument layout.
#[derive(Clone)]
pub struct BoundFn {
    pub f: ScalarFn,
    pub bound: Bound,
}

impl BoundFn {
    #[inline]
    pub fn eval(&self, env: &Env<'_>) -> f64 {
        let mut buf = [0.0; MAX_ARGS];
        let n = self.bound.fill(env, &mut buf);
        self.f.call(&buf[..n])
    }
}

/// A kernel specialised to one dynamic argument.
#[derive(Clone)]
struct Special {
    f: ScalarFn,
    args: [f64; MAX_ARGS],
    n: usize,
    slot: usize,
}

impl Special {
    fn new(b: &BoundFn, env: &Env<'_>, keep: Auto) -> Special {
        let (args, n, slot) = b.bound.specialize(env, keep);
        Special {
            f: b.f.clone(),
            args,
            n,
            slot: slot.unwrap_or(MAX_ARGS),
        }
    }

    #[inline]
    fn call(&self, x: f64) -> f64 {
        let mut a = self.args;
        if self.slot < MAX_ARGS {
            a[self.slot] = x;
        }
        self.f.call(&a[..self.n])
    }
}

// ---------------------------------------------------------------------------
// Model components.

#[derive(Clone, Debug, PartialEq)]
pub struct Species {
    pub name: String,
    /// m.
    pub radius: f64,
    /// m²/s.
    pub diffusion: f64,
    /// kg (0 = unset).
    pub mass: f64,
    /// C.
    pub charge: f64,
}

/// Pair cutoff: a distance, or contact `radius_a + radius_b` per species pair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cutoff {
    Distance(f64),
    Contact,
}

/// `pair(a, b, energy=U(r, …), …)`: `U` and its symbolic `dU/dr`.
#[derive(Clone)]
pub struct PairSpec {
    pub a: Vec<u16>,
    pub b: Vec<u16>,
    pub energy: BoundFn,
    pub force: BoundFn,
    pub cutoff: Cutoff,
    pub shift: bool,
}

#[derive(Clone)]
struct PairInst {
    energy: Special,
    /// `dU/dr`.
    du: Special,
    rc: f64,
    rc2: f64,
    shift: f64,
}

/// `external(species, energy=U(x, y, z, …))` with its symbolic gradient.
#[derive(Clone)]
pub struct ExternalSpec {
    pub species: Vec<u16>,
    pub energy: BoundFn,
    /// `dU/dx`, `dU/dy`, `dU/dz` (absent when `U` does not take that axis).
    pub grad: [Option<BoundFn>; 3],
}

/// `drift(species, velocity=v(x, y, z, …) -> [vx, vy, vz])`, m/s.
#[derive(Clone)]
pub struct DriftSpec {
    pub species: Vec<u16>,
    pub velocity: Kernel,
    pub bound: Bound,
}

/// A transition or supply rate: constant (1/s) or an equation (1/s).
#[derive(Clone)]
pub enum Rate {
    Constant(f64),
    Equation(BoundFn),
}

/// Geometric precondition of a transition/supply.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guard {
    /// Maximum membrane surface gap, m.
    pub membrane: Option<f64>,
    /// `(site set index, maximum centre distance in m)`.
    pub site: Option<(usize, f64)>,
}

#[derive(Clone)]
pub struct TransitionSpec {
    pub from: u8,
    pub to: u8,
    pub rate: Rate,
    pub guard: Guard,
}

/// `states(species, names, transitions, initial, immobile)`.
#[derive(Clone)]
pub struct ChainSpec {
    pub species: Vec<u16>,
    pub names: Vec<String>,
    pub transitions: Vec<TransitionSpec>,
    pub initial: u8,
    pub immobile: Vec<bool>,
}

struct Chain {
    names: Vec<String>,
    transitions: Vec<TransitionSpec>,
    by_state: Vec<Vec<usize>>,
    initial: u8,
    immobile: Vec<bool>,
    counts: Vec<u64>,
}

/// `supply(species, state, rate, source=, guard=)`.
#[derive(Clone)]
pub struct SupplySpec {
    pub species: u16,
    pub from: u8,
    pub to: u8,
    /// Events per second (zero order).
    pub rate: f64,
    pub guard: Guard,
}

struct Supply {
    spec: SupplySpec,
    count: u64,
    unmet: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Toward the polyline's last point.
    Plus,
    Minus,
    /// Random per attachment.
    Both,
}

/// `tracks(polylines, speed, on_rate, off_rate, species, capture, direction)`.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackSpec {
    pub polylines: Vec<Vec<[f64; 3]>>,
    pub species: Vec<u16>,
    /// m/s.
    pub speed: f64,
    /// 1/s.
    pub on_rate: f64,
    pub off_rate: f64,
    /// Capture radius, m.
    pub capture: f64,
    pub direction: Direction,
}

struct Polyline {
    pts: Vec<[f64; 3]>,
    cum: Vec<f64>,
}

impl Polyline {
    fn new(pts: Vec<[f64; 3]>) -> Polyline {
        let mut cum = vec![0.0];
        for w in pts.windows(2) {
            let d = [w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]];
            cum.push(cum.last().copied().unwrap_or(0.0) + norm(d));
        }
        Polyline { pts, cum }
    }

    fn length(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    fn segment(&self, s: f64) -> usize {
        let k = self.cum.partition_point(|c| *c <= s);
        k.saturating_sub(1).min(self.pts.len().saturating_sub(2))
    }

    fn tangent(&self, s: f64) -> [f64; 3] {
        let k = self.segment(s);
        let (a, b) = (self.pts[k], self.pts[k + 1]);
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let n = norm(d);
        if n > 0.0 {
            [d[0] / n, d[1] / n, d[2] / n]
        } else {
            [0.0; 3]
        }
    }

    /// `(squared distance, arc position)` of the nearest point to `p`.
    fn nearest(&self, space: &Space, p: [f64; 3]) -> (f64, f64) {
        let mut best = (f64::INFINITY, 0.0);
        for k in 0..self.pts.len() - 1 {
            let (a, b) = (self.pts[k], self.pts[k + 1]);
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let ap = space.delta(p, a);
            let l2 = dot(ab, ab);
            let u = if l2 > 0.0 {
                (dot(ap, ab) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = [ap[0] - u * ab[0], ap[1] - u * ab[1], ap[2] - u * ab[2]];
            let d2 = dot(d, d);
            if d2 < best.0 {
                best = (d2, self.cum[k] + u * l2.sqrt());
            }
        }
        best
    }
}

struct MotorSystem {
    spec: TrackSpec,
    tracks: Vec<Polyline>,
    attaches: u64,
    detaches: u64,
}

/// A particle's motor state (`track == NONE`: free).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Motor {
    track: u32,
    system: u16,
    dir: i8,
    s: f64,
}

const FREE: Motor = Motor {
    track: NONE,
    system: 0,
    dir: 0,
    s: 0.0,
};

/// Doi-scheme reactions.
#[derive(Clone, Debug, PartialEq)]
pub enum ReactionKind {
    /// `A + B -> C` with rate `λ` for pairs closer than `radius`.
    Fuse {
        a: u16,
        b: u16,
        product: u16,
        radius: f64,
    },
    /// `C -> P1 + P2 (+ …)`, products placed `separation` apart.
    Split {
        c: u16,
        products: Vec<u16>,
        separation: f64,
        placement: Placement,
    },
    /// `A -> B`.
    Convert { a: u16, b: u16 },
}

/// Fission product placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Relative vector uniform in the ball of radius `separation` (iPRD-DB
    /// detailed balance with Doi fusion of radius `separation` for
    /// non-interacting products).
    Uniform,
    /// Exactly `separation` apart.
    Shell,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReactionSpec {
    pub name: String,
    pub kind: ReactionKind,
    /// 1/s.
    pub rate: f64,
}

struct SiteGrid {
    points: Vec<[f64; 3]>,
    within: f64,
    cell: [f64; 3],
    n: [i64; 3],
    map: HashMap<[i64; 3], Vec<u32>>,
}

impl SiteGrid {
    fn new(space: &Space, points: &[[f64; 3]], within: f64) -> SiteGrid {
        let mut cell = [within.max(1e-30); 3];
        let mut n = [0i64; 3];
        for k in 0..3 {
            if space.periodic[k] {
                let m = ((space.len[k] / within).floor() as i64).max(1);
                n[k] = m;
                cell[k] = space.len[k] / m as f64;
            }
        }
        let mut grid = SiteGrid {
            points: points.to_vec(),
            within,
            cell,
            n,
            map: HashMap::new(),
        };
        for (i, p) in points.iter().enumerate() {
            let key = grid.key(space, *p);
            grid.map.entry(key).or_default().push(i as u32);
        }
        grid
    }

    fn key(&self, space: &Space, p: [f64; 3]) -> [i64; 3] {
        let mut key = [0i64; 3];
        for k in 0..3 {
            let c = ((p[k] - space.lo[k]) / self.cell[k]).floor() as i64;
            key[k] = if self.n[k] > 0 {
                c.rem_euclid(self.n[k])
            } else {
                c
            };
        }
        key
    }

    fn near(&self, space: &Space, p: [f64; 3]) -> bool {
        let base = self.key(space, p);
        let w2 = self.within * self.within;
        let mut seen: Vec<[i64; 3]> = Vec::with_capacity(27);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let mut key = [base[0] + dx, base[1] + dy, base[2] + dz];
                    for k in 0..3 {
                        if self.n[k] > 0 {
                            key[k] = key[k].rem_euclid(self.n[k]);
                        }
                    }
                    if seen.contains(&key) {
                        continue;
                    }
                    seen.push(key);
                    if let Some(list) = self.map.get(&key) {
                        for &s in list {
                            let d = space.delta(p, self.points[s as usize]);
                            if dot(d, d) <= w2 {
                                return true;
                            }
                        }
                    }
                }
            }
        }
        false
    }
}

struct SiteSet {
    name: String,
    points: Vec<[f64; 3]>,
}

struct Conserved {
    name: String,
    weights: Vec<f64>,
    baseline: f64,
}

/// Placement rule for [`Particles::place`].
#[derive(Clone, Debug, PartialEq)]
pub enum PlaceRule {
    /// Seeded random sequential addition without overlap.
    Random,
    /// A simple cubic lattice filling the region.
    Lattice,
    /// Explicit positions (m).
    Positions(Vec<[f64; 3]>),
}

/// Placement region (m).
#[derive(Clone, Debug, PartialEq)]
pub enum Region {
    Ball { centre: [f64; 3], radius: f64 },
    Aabb { lo: [f64; 3], hi: [f64; 3] },
}

impl Region {
    fn contains(&self, p: [f64; 3]) -> bool {
        match self {
            Region::Ball { centre, radius } => {
                let d = [p[0] - centre[0], p[1] - centre[1], p[2] - centre[2]];
                dot(d, d) <= radius * radius
            }
            Region::Aabb { lo, hi } => (0..3).all(|k| p[k] >= lo[k] && p[k] <= hi[k]),
        }
    }
}

// ---------------------------------------------------------------------------
// Cell list.

struct Grid {
    lo: [f64; 3],
    n: [usize; 3],
    inv: [f64; 3],
    neigh_start: Vec<u32>,
    neigh: Vec<u32>,
}

impl Grid {
    fn new(space: &Space, rc: f64) -> Grid {
        let mut edge = rc;
        let mut n = [1usize; 3];
        loop {
            for k in 0..3 {
                n[k] = ((space.len[k] / edge).floor() as usize).clamp(1, MAX_CELLS);
            }
            // Checked: an extreme-aspect box can give ~1e10 cells per axis.
            if n[0]
                .checked_mul(n[1])
                .and_then(|c| c.checked_mul(n[2]))
                .is_some_and(|c| c <= MAX_CELLS)
            {
                break;
            }
            edge *= 1.25;
        }
        let inv = [
            n[0] as f64 / space.len[0],
            n[1] as f64 / space.len[1],
            n[2] as f64 / space.len[2],
        ];
        let total = n[0] * n[1] * n[2];
        let mut neigh_start = Vec::with_capacity(total + 1);
        let mut neigh = Vec::with_capacity(total * 27);
        neigh_start.push(0u32);
        let mut list: Vec<u32> = Vec::with_capacity(27);
        for i in 0..n[0] {
            for j in 0..n[1] {
                for k in 0..n[2] {
                    list.clear();
                    for di in -1i64..=1 {
                        for dj in -1i64..=1 {
                            for dk in -1i64..=1 {
                                let mut c = [i as i64 + di, j as i64 + dj, k as i64 + dk];
                                let mut ok = true;
                                for d in 0..3 {
                                    if c[d] < 0 || c[d] >= n[d] as i64 {
                                        if space.periodic[d] {
                                            c[d] = c[d].rem_euclid(n[d] as i64);
                                        } else {
                                            ok = false;
                                        }
                                    }
                                }
                                if ok {
                                    let idx = ((c[0] as usize * n[1] + c[1] as usize) * n[2]
                                        + c[2] as usize)
                                        as u32;
                                    if !list.contains(&idx) {
                                        list.push(idx);
                                    }
                                }
                            }
                        }
                    }
                    list.sort_unstable();
                    neigh.extend_from_slice(&list);
                    neigh_start.push(neigh.len() as u32);
                }
            }
        }
        Grid {
            lo: space.lo,
            n,
            inv,
            neigh_start,
            neigh,
        }
    }

    fn cells(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }

    #[inline]
    fn cell(&self, p: [f64; 3]) -> u32 {
        let mut c = [0usize; 3];
        for k in 0..3 {
            let x = ((p[k] - self.lo[k]) * self.inv[k]).floor();
            c[k] = if x <= 0.0 {
                0
            } else {
                (x as usize).min(self.n[k] - 1)
            };
        }
        ((c[0] * self.n[1] + c[1]) * self.n[2] + c[2]) as u32
    }

    #[inline]
    fn neighbours(&self, cell: u32) -> &[u32] {
        let c = cell as usize;
        &self.neigh[self.neigh_start[c] as usize..self.neigh_start[c + 1] as usize]
    }
}

#[derive(Default)]
struct CellList {
    start: Vec<u32>,
    items: Vec<u32>,
    cell_of: Vec<u32>,
}

impl CellList {
    fn build(&mut self, grid: &Grid, pos: &[[f64; 3]]) {
        let cells = grid.cells();
        self.cell_of.clear();
        self.cell_of.extend(pos.iter().map(|p| grid.cell(*p)));
        self.start.clear();
        self.start.resize(cells + 1, 0);
        for &c in &self.cell_of {
            self.start[c as usize + 1] += 1;
        }
        for c in 0..cells {
            self.start[c + 1] += self.start[c];
        }
        self.items.clear();
        self.items.resize(pos.len(), 0);
        let mut fill: Vec<u32> = self.start[..cells].to_vec();
        for (i, &c) in self.cell_of.iter().enumerate() {
            let slot = &mut fill[c as usize];
            self.items[*slot as usize] = i as u32;
            *slot += 1;
        }
    }

    #[inline]
    fn members(&self, cell: u32) -> &[u32] {
        &self.items[self.start[cell as usize] as usize..self.start[cell as usize + 1] as usize]
    }
}

// ---------------------------------------------------------------------------
// Parallel sweeps.

/// Disjoint-write handle into a slice shared across partitions.
#[derive(Clone, Copy)]
struct Out<T>(*mut T);
// SAFETY: partitions write disjoint indices; `parallel` joins before return.
unsafe impl<T: Send> Send for Out<T> {}
unsafe impl<T: Send> Sync for Out<T> {}

impl<T> Out<T> {
    fn new(v: &mut [T]) -> Out<T> {
        Out(v.as_mut_ptr())
    }
    /// # Safety
    /// `i` is in bounds and written by exactly one partition.
    #[inline]
    #[allow(clippy::mut_from_ref)]
    unsafe fn at(&self, i: usize) -> &mut T {
        unsafe { &mut *self.0.add(i) }
    }
}

/// Run `f(start, end)` over contiguous particle ranges on the persistent pool.
fn parallel(n: usize, cap: Option<usize>, f: &(dyn Fn(usize, usize) + Sync)) {
    let pool = &*crate::pool::POOL;
    let parts = if n < PAR_MIN {
        1
    } else {
        pool.workers()
            .min(cap.unwrap_or(usize::MAX))
            .min(n / 64)
            .max(1)
    };
    if parts == 1 {
        f(0, n);
        return;
    }
    let cs = n.div_ceil(parts);
    pool.run(&|k| {
        let a = k * cs;
        if a < n {
            f(a, (a + cs).min(n));
        }
    });
}

// ---------------------------------------------------------------------------
// The engine.

/// Immutable description shared with snapshots (replaced on configuration).
#[derive(Clone, Debug)]
pub struct ParticlesMeta {
    pub geometry: Geometry,
    pub dynamics: Dynamics,
    pub species: Vec<Species>,
    /// Discrete state names per species (`None`: no `states`).
    pub states: Vec<Option<Vec<String>>>,
    pub frame_unit: String,
    /// Metres per frame unit.
    pub frame_unit_m: f64,
    /// Keyframe stride, steps.
    pub stride: u64,
    pub inputs: Vec<String>,
    pub sites: Vec<String>,
    pub reactions: Vec<String>,
    pub track_systems: usize,
}

impl ParticlesMeta {
    pub fn species_index(&self, name: &str) -> Result<u16, PhysicsError> {
        self.species
            .iter()
            .position(|s| s.name == name)
            .map(|i| i as u16)
            .ok_or_else(|| {
                PhysicsError::value(format!(
                    "particles have no species `{name}` (declared: {})",
                    if self.species.is_empty() {
                        "none".to_string()
                    } else {
                        self.species
                            .iter()
                            .map(|s| s.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                ))
            })
    }

    pub fn state_index(&self, species: u16, name: &str) -> Result<u8, PhysicsError> {
        let sp = &self.species[species as usize].name;
        let names = self.states[species as usize].as_ref().ok_or_else(|| {
            PhysicsError::value(format!(
                "species `{sp}` has no discrete states; declare them with states(...)"
            ))
        })?;
        names
            .iter()
            .position(|n| n == name)
            .map(|i| i as u8)
            .ok_or_else(|| {
                PhysicsError::value(format!(
                    "species `{sp}` has no state `{name}` ({})",
                    names.join(", ")
                ))
            })
    }

    pub fn input_index(&self, name: &str) -> Result<usize, PhysicsError> {
        self.inputs.iter().position(|n| n == name).ok_or_else(|| {
            PhysicsError::value(format!(
                "particles have no input `{name}` (declared: {})",
                self.inputs.join(", ")
            ))
        })
    }

    pub fn site_index(&self, name: &str) -> Result<usize, PhysicsError> {
        self.sites.iter().position(|n| n == name).ok_or_else(|| {
            PhysicsError::value(format!(
                "particles have no site set `{name}`; declare it with sites(...)"
            ))
        })
    }

    pub fn kt(&self) -> Option<f64> {
        self.dynamics.temperature().map(|t| K_B * t)
    }

    /// Validate a placement request against this (static) description:
    /// the species exists, the count stays within [`crate::MAX_PARTICLES`],
    /// `temperature` is finite and non-negative, and explicit positions are
    /// finite and inside the box for the species radius (after periodic
    /// wrapping). Runs at the call, so a queued `place`/`add` fails there
    /// like an immediate one; returns the wrapped explicit positions.
    pub fn check_place(
        &self,
        sp: u16,
        positions: Option<&[[f64; 3]]>,
        count: usize,
        temperature: Option<f64>,
    ) -> Result<Vec<[f64; 3]>, PhysicsError> {
        let Some(species) = self.species.get(sp as usize) else {
            return Err(PhysicsError::value(format!(
                "particles have no species code {sp}"
            )));
        };
        if count > crate::MAX_PARTICLES {
            return Err(PhysicsError::value(format!(
                "cannot place {count} particles: the engine size limit is {} particles",
                crate::MAX_PARTICLES
            )));
        }
        if let Some(t) = temperature {
            if !(t.is_finite() && t >= 0.0) {
                return Err(PhysicsError::value(format!(
                    "temperature must be finite and non-negative, got {t} K"
                )));
            }
        }
        let a = species.radius;
        let space = self.geometry.space();
        let mut out = Vec::new();
        for (k, p) in positions.unwrap_or(&[]).iter().enumerate() {
            let mut q = *p;
            if q.iter().any(|x| !x.is_finite()) {
                return Err(PhysicsError::value(format!("position {k} is not finite")));
            }
            space.wrap(&mut q);
            if !self.geometry.contains(q, a) {
                return Err(PhysicsError::value(format!(
                    "position {k} lies outside the {} box (for radius {a} m)",
                    self.geometry.name()
                )));
            }
            out.push(q);
        }
        Ok(out)
    }
}

/// Everything a particle engine is built from (SI).
pub struct ParticlesSpec {
    pub geometry: Geometry,
    pub wall: Wall,
    pub dynamics: Dynamics,
    pub seed: u64,
    pub frame_unit: String,
    pub frame_unit_m: f64,
    pub stride: u64,
    pub inputs: Vec<(String, f64)>,
}

/// The published half of the double buffer (and the keyframe).
#[derive(Clone, Default)]
pub struct ParticlesPublished {
    pub meta: Option<Arc<ParticlesMeta>>,
    /// Step and time of this state (the keyframe's, with a stride).
    pub step: u64,
    pub time: f64,
    pub pos: Vec<[f64; 3]>,
    pub vel: Vec<[f64; 3]>,
    pub species: Vec<u16>,
    pub state: Vec<u8>,
    pub id: Vec<u32>,
    /// 1 while attached to a track.
    pub attached: Vec<u8>,
}

struct SphereExclusion {
    species: Vec<u16>,
    center: [f64; 3],
    radius: f64,
}

pub struct Particles {
    meta: Arc<ParticlesMeta>,
    space: Space,
    wall: Wall,
    seed: u64,
    pos: Vec<[f64; 3]>,
    vel: Vec<[f64; 3]>,
    force: Vec<[f64; 3]>,
    disp: Vec<[f64; 3]>,
    species: Vec<u16>,
    state: Vec<u8>,
    id: Vec<u32>,
    motor: Vec<Motor>,
    next_id: u32,
    steps: u64,
    inputs: Vec<f64>,
    pair_specs: Vec<PairSpec>,
    pairs: Vec<PairInst>,
    pair_table: Vec<u32>,
    walls: Vec<Option<(Special, Special, f64, f64)>>,
    externals: Vec<ExternalSpec>,
    drifts: Vec<DriftSpec>,
    exclusion: Option<SphereExclusion>,
    reactions: Vec<(ReactionSpec, u64)>,
    reject_reaction_overlap: bool,
    reaction_rejections: Vec<u64>,
    fuse_table: Vec<Vec<u32>>,
    uni_table: Vec<Vec<u32>>,
    chains: Vec<Chain>,
    chain_of: Vec<u32>,
    supplies: Vec<Supply>,
    motors: Vec<MotorSystem>,
    sites: Vec<SiteSet>,
    site_grids: Vec<SiteGrid>,
    conserved: Vec<Conserved>,
    net_external: Vec<i64>,
    grid: Option<Grid>,
    rcell: f64,
    /// Population the grid was sized for.
    grid_count: usize,
    cells: CellList,
    forces_valid: bool,
    partitions: Option<usize>,
    keyframe: ParticlesPublished,
    events: Vec<Event>,
    e0: Option<f64>,
    place_count: u64,
    place_failures: u64,
    remove_missing: u64,
    markov_rates: Vec<f64>,
    failure: Option<PhysicsError>,
}

impl Particles {
    pub fn new(spec: ParticlesSpec) -> Result<Particles, PhysicsError> {
        let dt = spec.dynamics.dt();
        if !(dt.is_finite() && dt > 0.0) {
            return Err(PhysicsError::value(format!(
                "dt must be positive, got {dt} s"
            )));
        }
        if let Some(t) = spec.dynamics.temperature() {
            if !(t.is_finite() && t > 0.0) {
                return Err(PhysicsError::value(format!(
                    "temperature must be positive, got {t} K"
                )));
            }
        }
        if let Dynamics::Langevin { friction, .. } = spec.dynamics {
            if !(friction.is_finite() && friction > 0.0) {
                return Err(PhysicsError::value(format!(
                    "Langevin friction must be positive, got {friction} 1/s"
                )));
            }
        }
        let ok = match &spec.geometry {
            Geometry::Periodic(l) | Geometry::Slab(l) => {
                l.iter().all(|x| x.is_finite() && *x > 0.0)
            }
            Geometry::Sphere(r) => r.is_finite() && *r > 0.0,
        };
        if !ok {
            return Err(PhysicsError::value(
                "box dimensions must be positive lengths",
            ));
        }
        if spec.stride == 0 {
            return Err(PhysicsError::value("stride must be at least 1 step"));
        }
        if matches!(
            (&spec.wall, &spec.geometry),
            (Wall::Energy(_), Geometry::Periodic(_))
        ) {
            return Err(PhysicsError::value(
                "a periodic box has no wall; wall energies apply to sphere/slab boxes",
            ));
        }
        let meta = ParticlesMeta {
            geometry: spec.geometry.clone(),
            dynamics: spec.dynamics,
            species: Vec::new(),
            states: Vec::new(),
            frame_unit: spec.frame_unit,
            frame_unit_m: spec.frame_unit_m,
            stride: spec.stride,
            inputs: spec.inputs.iter().map(|(n, _)| n.clone()).collect(),
            sites: Vec::new(),
            reactions: Vec::new(),
            track_systems: 0,
        };
        let mut p = Particles {
            meta: Arc::new(meta),
            space: spec.geometry.space(),
            wall: spec.wall,
            seed: spec.seed,
            pos: Vec::new(),
            vel: Vec::new(),
            force: Vec::new(),
            disp: Vec::new(),
            species: Vec::new(),
            state: Vec::new(),
            id: Vec::new(),
            motor: Vec::new(),
            next_id: 0,
            steps: 0,
            inputs: spec.inputs.iter().map(|(_, v)| *v).collect(),
            pair_specs: Vec::new(),
            pairs: Vec::new(),
            pair_table: Vec::new(),
            walls: Vec::new(),
            externals: Vec::new(),
            drifts: Vec::new(),
            exclusion: None,
            reactions: Vec::new(),
            reject_reaction_overlap: false,
            reaction_rejections: Vec::new(),
            fuse_table: Vec::new(),
            uni_table: Vec::new(),
            chains: Vec::new(),
            chain_of: Vec::new(),
            supplies: Vec::new(),
            motors: Vec::new(),
            sites: Vec::new(),
            site_grids: Vec::new(),
            conserved: Vec::new(),
            net_external: Vec::new(),
            grid: None,
            rcell: 0.0,
            grid_count: 0,
            cells: CellList::default(),
            forces_valid: false,
            partitions: None,
            keyframe: ParticlesPublished::default(),
            events: Vec::new(),
            e0: None,
            place_count: 0,
            place_failures: 0,
            remove_missing: 0,
            markov_rates: Vec::new(),
            failure: None,
        };
        p.capture_keyframe();
        Ok(p)
    }

    pub fn meta(&self) -> &Arc<ParticlesMeta> {
        &self.meta
    }

    pub fn len(&self) -> usize {
        self.pos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }

    pub fn positions(&self) -> &[[f64; 3]] {
        &self.pos
    }

    pub fn velocities(&self) -> &[[f64; 3]] {
        &self.vel
    }

    pub fn forces(&self) -> &[[f64; 3]] {
        &self.force
    }

    pub fn ids(&self) -> &[u32] {
        &self.id
    }

    pub fn species_codes(&self) -> &[u16] {
        &self.species
    }

    pub fn states(&self) -> &[u8] {
        &self.state
    }

    /// Cap the number of parallel partitions (`None` = the pool size).
    /// Results do not depend on it.
    pub fn set_partitions(&mut self, parts: Option<usize>) {
        self.partitions = parts.map(|p| p.max(1));
    }

    fn update_meta(&mut self, f: impl FnOnce(&mut ParticlesMeta)) {
        let mut m = (*self.meta).clone();
        f(&mut m);
        self.meta = Arc::new(m);
    }

    /// One reflecting internal sphere for Brownian transport in a spherical cell.
    /// Markov states/motors are supported; species-changing reactions are not.
    pub fn exclude_sphere(
        &mut self,
        mut species: Vec<u16>,
        center: [f64; 3],
        radius: f64,
    ) -> Result<(), PhysicsError> {
        self.check_species(&species)?;
        let Geometry::Sphere(outer) = self.meta.geometry else {
            return Err(PhysicsError::value(
                "exclude_sphere requires a spherical particle box",
            ));
        };
        if species.is_empty()
            || self.meta.dynamics.inertial()
            || !self.reactions.is_empty()
            || self.exclusion.is_some()
        {
            return Err(PhysicsError::value("exclude_sphere supports one sphere with nonempty species, Brownian transport and no species-changing reactions"));
        }
        if !radius.is_finite() || radius <= 0.0 || center.iter().any(|x| !x.is_finite()) {
            return Err(PhysicsError::value(
                "exclude_sphere needs a finite center and positive radius",
            ));
        }
        species.sort_unstable();
        species.dedup();
        let max_radius = species
            .iter()
            .map(|s| self.meta.species[*s as usize].radius)
            .fold(0.0, f64::max);
        if norm(center) + radius + 2.0 * max_radius >= outer {
            return Err(PhysicsError::value(
                "exclude_sphere leaves no contained transport shell for the selected species",
            ));
        }
        for (i, p) in self.pos.iter().enumerate() {
            let d = std::array::from_fn(|k| p[k] - center[k]);
            if species.binary_search(&self.species[i]).is_ok()
                && norm(d) < radius + self.meta.species[self.species[i] as usize].radius
            {
                return Err(PhysicsError::value(
                    "an existing particle lies inside exclude_sphere",
                ));
            }
        }
        self.exclusion = Some(SphereExclusion {
            species,
            center,
            radius,
        });
        self.config_changed();
        Ok(())
    }

    #[inline]
    fn outside_exclusion(&self, species: u16, p: [f64; 3]) -> bool {
        self.exclusion.as_ref().is_none_or(|sphere| {
            let boundary = sphere.radius + self.meta.species[species as usize].radius;
            sphere.species.binary_search(&species).is_err()
                || norm(std::array::from_fn(|k| p[k] - sphere.center[k]))
                    + 32.0 * f64::EPSILON * boundary
                    >= boundary
        })
    }

    fn reflect_exclusion(&self, species: u16, old: [f64; 3], p: &mut [f64; 3]) {
        let Some(sphere) = &self.exclusion else {
            return;
        };
        if sphere.species.binary_search(&species).is_err() {
            return;
        }
        let d: [f64; 3] = std::array::from_fn(|k| p[k] - sphere.center[k]);
        let r = norm(d);
        let boundary = sphere.radius + self.meta.species[species as usize].radius;
        if r < boundary {
            let previous: [f64; 3] = std::array::from_fn(|k| old[k] - sphere.center[k]);
            let direction: [f64; 3] = if r > 0.0 {
                d.map(|x| x / r)
            } else {
                let previous_radius = norm(previous);
                previous.map(|x| x / previous_radius)
            };
            *p = std::array::from_fn(|k| sphere.center[k] + direction[k] * (2.0 * boundary - r));
        }
    }

    fn config_changed(&mut self) {
        self.forces_valid = false;
        self.e0 = None;
        // With a keyframe stride, snapshots show the keyframe between stride
        // boundaries: refresh it so a mutation (place/remove/input) is never
        // hidden behind a keyframe captured before it.
        if self.meta.stride > 1 {
            self.capture_keyframe();
        }
    }

    fn check_species(&self, list: &[u16]) -> Result<(), PhysicsError> {
        match list
            .iter()
            .find(|s| **s as usize >= self.meta.species.len())
        {
            Some(s) => Err(PhysicsError::value(format!(
                "species code {s} is not declared"
            ))),
            None => Ok(()),
        }
    }

    fn brownian_only(&self, what: &str) -> Result<(), PhysicsError> {
        if self.meta.dynamics.inertial() {
            return Err(PhysicsError::value(format!(
                "{what} is defined for brownian dynamics only (this engine runs {})",
                self.meta.dynamics.name()
            )));
        }
        Ok(())
    }

    // ----- configuration -----

    pub fn add_species(&mut self, s: Species) -> Result<u16, PhysicsError> {
        if s.name.is_empty() || self.meta.species.iter().any(|x| x.name == s.name) {
            return Err(PhysicsError::value(format!(
                "species `{}` is already declared (or empty)",
                s.name
            )));
        }
        if self.meta.species.len() >= u16::MAX as usize {
            return Err(PhysicsError::value("too many species"));
        }
        if !(s.radius.is_finite() && s.radius >= 0.0)
            || !(s.diffusion.is_finite() && s.diffusion >= 0.0)
            || !(s.mass.is_finite() && s.mass >= 0.0)
            || !s.charge.is_finite()
        {
            return Err(PhysicsError::value(format!(
                "species `{}`: radius, diffusion and mass must be finite and non-negative",
                s.name
            )));
        }
        if self.meta.dynamics.inertial() && s.mass <= 0.0 {
            return Err(PhysicsError::value(format!(
                "species `{}` needs mass= for {} dynamics",
                s.name,
                self.meta.dynamics.name()
            )));
        }
        if let Geometry::Sphere(r) = self.meta.geometry {
            if s.radius >= r {
                return Err(PhysicsError::value(format!(
                    "species `{}` (radius {} m) does not fit the sphere",
                    s.name, s.radius
                )));
            }
        }
        let code = self.meta.species.len() as u16;
        self.update_meta(|m| {
            m.species.push(s);
            m.states.push(None);
        });
        self.chain_of.push(NONE);
        self.net_external.push(0);
        for c in &mut self.conserved {
            c.weights.push(0.0);
        }
        self.rebuild()?;
        Ok(code)
    }

    /// Rebuild the species-indexed tables (pairs, walls, reactions, grid).
    fn rebuild(&mut self) -> Result<(), PhysicsError> {
        let ns = self.meta.species.len();
        let sp = &self.meta.species;
        let mut table = vec![NONE; ns * ns];
        let mut insts = Vec::new();
        let mut owner = vec![usize::MAX; ns * ns];
        for (spec_index, spec) in self.pair_specs.iter().enumerate() {
            for &a in &spec.a {
                for &b in &spec.b {
                    for (x, y) in [(a, b), (b, a)] {
                        let slot = x as usize * ns + y as usize;
                        if table[slot] != NONE {
                            if owner[slot] != spec_index {
                                return Err(PhysicsError::value(format!(
                                    "a pair energy for ({}, {}) is already declared",
                                    sp[a as usize].name, sp[b as usize].name
                                )));
                            }
                            continue;
                        }
                        owner[slot] = spec_index;
                        let (sa, sb) = (&sp[x as usize], &sp[y as usize]);
                        let env = Env {
                            radius_a: sa.radius,
                            radius_b: sb.radius,
                            charge_a: sa.charge,
                            charge_b: sb.charge,
                            ..Env::default()
                        };
                        let rc = match spec.cutoff {
                            Cutoff::Distance(d) => d,
                            Cutoff::Contact => sa.radius + sb.radius,
                        };
                        let energy = Special::new(&spec.energy, &env, Auto::R);
                        let du = Special::new(&spec.force, &env, Auto::R);
                        let shift = if spec.shift { energy.call(rc) } else { 0.0 };
                        if !shift.is_finite() {
                            return Err(PhysicsError::value(format!(
                                "pair energy is not finite at the cutoff {rc} m for ({}, {})",
                                sa.name, sb.name
                            )));
                        }
                        table[slot] = insts.len() as u32;
                        insts.push(PairInst {
                            energy,
                            du,
                            rc,
                            rc2: rc * rc,
                            shift,
                        });
                    }
                }
            }
        }
        // Walls specialised per species.
        let walls = match &self.wall {
            Wall::Reflect => vec![None; ns],
            Wall::Energy(w) => sp
                .iter()
                .map(|s| {
                    let env = Env {
                        radius: s.radius,
                        ..Env::default()
                    };
                    let e = Special::new(&w.energy, &env, Auto::H);
                    let f = Special::new(&w.force, &env, Auto::H);
                    let shift = if w.shift { e.call(w.cutoff) } else { 0.0 };
                    Some((e, f, w.cutoff, shift))
                })
                .collect(),
        };
        let mut fuse = vec![Vec::new(); ns * ns];
        let mut uni = vec![Vec::new(); ns];
        let mut rcell = insts.iter().map(|p| p.rc).fold(0.0, f64::max);
        for (k, (r, _)) in self.reactions.iter().enumerate() {
            match &r.kind {
                ReactionKind::Fuse { a, b, radius, .. } => {
                    fuse[*a as usize * ns + *b as usize].push(k as u32);
                    rcell = rcell.max(*radius);
                }
                ReactionKind::Split { c, .. } => uni[*c as usize].push(k as u32),
                ReactionKind::Convert { a, .. } => uni[*a as usize].push(k as u32),
            }
        }
        for k in 0..3 {
            if self.space.periodic[k] && rcell > 0.5 * self.space.len[k] {
                return Err(PhysicsError::value(format!(
                    "the largest interaction range {rcell} m exceeds half the periodic box ({} m)",
                    self.space.len[k]
                )));
            }
        }
        self.pair_table = table;
        self.pairs = insts;
        self.walls = walls;
        self.fuse_table = fuse;
        self.uni_table = uni;
        if rcell != self.rcell {
            self.grid = None;
            self.rcell = rcell;
        }
        self.config_changed();
        Ok(())
    }

    pub fn add_pair(&mut self, spec: PairSpec) -> Result<(), PhysicsError> {
        self.check_species(&spec.a)?;
        self.check_species(&spec.b)?;
        if let Cutoff::Distance(d) = spec.cutoff {
            if !(d.is_finite() && d > 0.0) {
                return Err(PhysicsError::value(format!(
                    "pair cutoff must be a positive length, got {d} m"
                )));
            }
        }
        self.pair_specs.push(spec);
        if let Err(e) = self.rebuild() {
            self.pair_specs.pop();
            self.rebuild()?;
            return Err(e);
        }
        Ok(())
    }

    pub fn add_external(&mut self, spec: ExternalSpec) -> Result<(), PhysicsError> {
        self.check_species(&spec.species)?;
        self.externals.push(spec);
        self.config_changed();
        Ok(())
    }

    pub fn add_drift(&mut self, spec: DriftSpec) -> Result<(), PhysicsError> {
        self.brownian_only("drift")?;
        self.check_species(&spec.species)?;
        if spec.velocity.scalar_count() != spec.bound.args.len()
            || spec.velocity.result_shape().len() != 3
            || !spec.velocity.min_vector_lens().is_empty()
        {
            return Err(PhysicsError::value(format!(
                "drift velocity `{}` must take scalar parameters and return [vx, vy, vz]",
                spec.velocity.name()
            )));
        }
        self.drifts.push(spec);
        Ok(())
    }

    pub fn add_reaction(&mut self, spec: ReactionSpec) -> Result<usize, PhysicsError> {
        if self.exclusion.is_some() {
            return Err(PhysicsError::value(
                "species-changing reactions are not supported with exclude_sphere",
            ));
        }
        if !(spec.rate.is_finite() && spec.rate >= 0.0) {
            return Err(PhysicsError::value(format!(
                "reaction rate must be non-negative, got {} 1/s",
                spec.rate
            )));
        }
        if self.reactions.iter().any(|(r, _)| r.name == spec.name) {
            return Err(PhysicsError::value(format!(
                "a reaction named `{}` already exists",
                spec.name
            )));
        }
        match &spec.kind {
            ReactionKind::Fuse {
                a,
                b,
                product,
                radius,
            } => {
                self.check_species(&[*a, *b, *product])?;
                if !(radius.is_finite() && *radius > 0.0) {
                    return Err(PhysicsError::value("fuse radius must be a positive length"));
                }
            }
            ReactionKind::Split {
                c,
                products,
                separation,
                ..
            } => {
                self.check_species(&[*c])?;
                self.check_species(products)?;
                if products.len() < 2 {
                    return Err(PhysicsError::value("split needs at least two products"));
                }
                if !(separation.is_finite() && *separation >= 0.0) {
                    return Err(PhysicsError::value(
                        "split separation must be a non-negative length",
                    ));
                }
            }
            ReactionKind::Convert { a, b } => self.check_species(&[*a, *b])?,
        }
        let k = self.reactions.len();
        let name = spec.name.clone();
        self.reactions.push((spec, 0));
        if let Err(e) = self.rebuild() {
            self.reactions.pop();
            self.rebuild()?;
            return Err(e);
        }
        self.update_meta(|m| m.reactions.push(name));
        self.reaction_rejections.push(0);
        Ok(k)
    }

    /// One geometric trial per fired reaction. Rejection does not renormalise
    /// the hazard or redraw directions; ideal-gas placement remains the default.
    pub fn reaction_placement(&mut self, nonoverlap: bool) {
        self.reject_reaction_overlap = nonoverlap;
    }

    fn reaction_trial_valid(
        &self,
        products: &[(u16, [f64; 3])],
        removed: &[usize],
        gone: &[bool],
    ) -> bool {
        if !self.reject_reaction_overlap {
            return true;
        }
        for (k, &(sp, p)) in products.iter().enumerate() {
            let a = self.meta.species[sp as usize].radius;
            if !self.meta.geometry.contains(p, a) || !self.outside_exclusion(sp, p) {
                return false;
            }
            for &(other, q) in &products[..k] {
                if !self.reaction_pair_valid(sp, p, other, q) {
                    return false;
                }
            }
            for (j, &q) in self.pos.iter().enumerate() {
                if gone[j] || removed.contains(&j) {
                    continue;
                }
                if !self.reaction_pair_valid(sp, p, self.species[j], q) {
                    return false;
                }
            }
        }
        true
    }

    fn reaction_pair_valid(&self, sp: u16, p: [f64; 3], other: u16, q: [f64; 3]) -> bool {
        let contact =
            self.meta.species[sp as usize].radius + self.meta.species[other as usize].radius;
        let d = self.space.delta(p, q);
        if dot(d, d) < contact * contact {
            return false;
        }
        let pair = self.pair_table[sp as usize * self.meta.species.len() + other as usize];
        if pair != NONE {
            let law = &self.pairs[pair as usize];
            let r = norm(d);
            if r < law.rc && (!law.energy.call(r).is_finite() || !law.du.call(r).is_finite()) {
                return false;
            }
        }
        true
    }

    pub fn add_states(&mut self, spec: ChainSpec) -> Result<(), PhysicsError> {
        self.check_species(&spec.species)?;
        let ns = spec.names.len();
        if ns == 0 || ns > 255 {
            return Err(PhysicsError::value("states needs 1..=255 state names"));
        }
        for (i, n) in spec.names.iter().enumerate() {
            if spec.names[..i].contains(n) {
                return Err(PhysicsError::value(format!("state `{n}` is listed twice")));
            }
        }
        for &s in &spec.species {
            if self.chain_of[s as usize] != NONE {
                return Err(PhysicsError::value(format!(
                    "species `{}` already has discrete states",
                    self.meta.species[s as usize].name
                )));
            }
        }
        for t in &spec.transitions {
            if t.from as usize >= ns || t.to as usize >= ns || t.from == t.to {
                return Err(PhysicsError::value(
                    "transition states must be two different declared states",
                ));
            }
            if let Rate::Constant(k) = t.rate {
                if !(k.is_finite() && k >= 0.0) {
                    return Err(PhysicsError::value(format!(
                        "transition rate must be non-negative, got {k} 1/s"
                    )));
                }
            }
            self.check_guard(&t.guard)?;
        }
        if spec.initial as usize >= ns || spec.immobile.len() != ns {
            return Err(PhysicsError::value(
                "states: invalid initial state or immobile list",
            ));
        }
        let mut by_state = vec![Vec::new(); ns];
        for (k, t) in spec.transitions.iter().enumerate() {
            by_state[t.from as usize].push(k);
        }
        for &s in &spec.species {
            self.chain_of[s as usize] = self.chains.len() as u32;
            self.chains.push(Chain {
                names: spec.names.clone(),
                transitions: spec.transitions.clone(),
                by_state: by_state.clone(),
                initial: spec.initial,
                immobile: spec.immobile.clone(),
                counts: vec![0; spec.transitions.len()],
            });
            for i in 0..self.pos.len() {
                if self.species[i] == s {
                    self.state[i] = spec.initial;
                }
            }
        }
        let names = spec.names.clone();
        self.update_meta(|m| {
            for &s in &spec.species {
                m.states[s as usize] = Some(names.clone());
            }
        });
        Ok(())
    }

    fn check_guard(&self, g: &Guard) -> Result<(), PhysicsError> {
        if g.membrane.is_some() && !self.meta.geometry.has_membrane() {
            return Err(PhysicsError::value(
                "a membrane guard needs a sphere or slab box (a periodic box has no membrane)",
            ));
        }
        if let Some((s, w)) = g.site {
            if s >= self.site_grids.len() || !(w.is_finite() && w > 0.0) {
                return Err(PhysicsError::value("invalid site guard"));
            }
        }
        Ok(())
    }

    /// Register a site set; returns its index.
    pub fn add_sites(
        &mut self,
        name: String,
        points: Vec<[f64; 3]>,
    ) -> Result<usize, PhysicsError> {
        if self.sites.iter().any(|s| s.name == name) {
            return Err(PhysicsError::value(format!(
                "site set `{name}` already exists"
            )));
        }
        if points.is_empty() || points.iter().any(|p| p.iter().any(|x| !x.is_finite())) {
            return Err(PhysicsError::value("sites need at least one finite point"));
        }
        self.sites.push(SiteSet {
            name: name.clone(),
            points,
        });
        self.update_meta(|m| m.sites.push(name));
        Ok(self.sites.len() - 1)
    }

    /// A guard on site set `site` within `within` m; returns the guard grid index.
    pub fn site_guard(&mut self, site: usize, within: f64) -> Result<usize, PhysicsError> {
        if site >= self.sites.len() || !(within.is_finite() && within > 0.0) {
            return Err(PhysicsError::value(
                "site guard needs a declared site set and a positive distance",
            ));
        }
        self.site_grids
            .push(SiteGrid::new(&self.space, &self.sites[site].points, within));
        Ok(self.site_grids.len() - 1)
    }

    pub fn add_supply(&mut self, spec: SupplySpec) -> Result<(), PhysicsError> {
        self.check_species(&[spec.species])?;
        let chain = self.chain_of[spec.species as usize];
        if chain == NONE {
            return Err(PhysicsError::value(
                "supply needs a species with discrete states",
            ));
        }
        let n = self.chains[chain as usize].names.len();
        if spec.from as usize >= n || spec.to as usize >= n || spec.from == spec.to {
            return Err(PhysicsError::value(
                "supply source and target must be two different states",
            ));
        }
        if !(spec.rate.is_finite() && spec.rate >= 0.0) {
            return Err(PhysicsError::value("supply rate must be non-negative"));
        }
        self.check_guard(&spec.guard)?;
        self.supplies.push(Supply {
            spec,
            count: 0,
            unmet: 0,
        });
        Ok(())
    }

    pub fn add_tracks(&mut self, spec: TrackSpec) -> Result<usize, PhysicsError> {
        self.brownian_only("tracks")?;
        self.check_species(&spec.species)?;
        if spec.polylines.is_empty() || spec.polylines.iter().any(|p| p.len() < 2) {
            return Err(PhysicsError::value(
                "tracks need at least one polyline of two or more points",
            ));
        }
        for v in [spec.speed, spec.on_rate, spec.off_rate, spec.capture] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(PhysicsError::value(
                    "tracks: speed, rates and capture radius must be non-negative",
                ));
            }
        }
        if self.motors.len() >= u16::MAX as usize {
            return Err(PhysicsError::value("too many track systems"));
        }
        let tracks = spec
            .polylines
            .iter()
            .map(|p| Polyline::new(p.clone()))
            .collect();
        self.motors.push(MotorSystem {
            spec,
            tracks,
            attaches: 0,
            detaches: 0,
        });
        let n = self.motors.len();
        self.update_meta(|m| m.track_systems = n);
        Ok(n - 1)
    }

    pub fn add_conserved(
        &mut self,
        name: String,
        weights: Vec<(u16, f64)>,
    ) -> Result<(), PhysicsError> {
        if self.conserved.iter().any(|c| c.name == name) {
            return Err(PhysicsError::value(format!(
                "conserved quantity `{name}` already exists"
            )));
        }
        let mut w = vec![0.0; self.meta.species.len()];
        for (s, x) in weights {
            self.check_species(&[s])?;
            w[s as usize] = x;
        }
        let mut c = Conserved {
            name,
            weights: w,
            baseline: 0.0,
        };
        c.baseline = self.conserved_value(&c).0 - self.conserved_value(&c).1;
        self.conserved.push(c);
        Ok(())
    }

    /// `(Σ w·count, Σ w·net external additions)`.
    fn conserved_value(&self, c: &Conserved) -> (f64, f64) {
        let mut counts = vec![0u64; self.meta.species.len()];
        for &s in &self.species {
            counts[s as usize] += 1;
        }
        let total = counts
            .iter()
            .zip(&c.weights)
            .map(|(n, w)| *n as f64 * w)
            .sum();
        let flux = self
            .net_external
            .iter()
            .zip(&c.weights)
            .map(|(n, w)| *n as f64 * w)
            .sum();
        (total, flux)
    }

    pub fn set_input(&mut self, index: usize, value: f64) {
        self.inputs[index] = value;
        // External energies may read inputs: refresh forces and the energy baseline.
        self.config_changed();
    }

    // ----- particles -----

    fn initial_state(&self, sp: u16) -> u8 {
        match self.chain_of[sp as usize] {
            NONE => 0,
            c => self.chains[c as usize].initial,
        }
    }

    fn event(&mut self, kind: u16, a: u32, b: u32, pos: [f64; 3], payload: [f32; 2], t: f64) {
        let u = self.meta.frame_unit_m;
        self.events.push(Event {
            t,
            kind,
            a,
            b,
            pos: [
                (pos[0] / u) as f32,
                (pos[1] / u) as f32,
                (pos[2] / u) as f32,
            ],
            payload,
        });
    }

    fn push_particle(&mut self, sp: u16, p: [f64; 3], v: [f64; 3]) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.pos.push(p);
        if self.meta.dynamics.inertial() {
            self.vel.push(v);
        }
        self.force.push([0.0; 3]);
        self.disp.push([0.0; 3]);
        self.species.push(sp);
        self.state.push(self.initial_state(sp));
        self.id.push(id);
        self.motor.push(FREE);
        id
    }

    fn thermal_velocity(&self, sp: u16, temperature: Option<f64>, rng: &mut Rng) -> [f64; 3] {
        match temperature {
            Some(t) if self.meta.dynamics.inertial() => {
                let s = (K_B * t / self.meta.species[sp as usize].mass).sqrt();
                [s * rng.normal(), s * rng.normal(), s * rng.normal()]
            }
            _ => [0.0; 3],
        }
    }

    /// Place `count` particles (or the given positions). Atomic: on failure
    /// nothing is added. Returns the new ids. `temperature` draws
    /// Maxwell–Boltzmann velocities for inertial dynamics (default: the
    /// thermostat temperature; Verlet: zero velocities).
    pub fn place(
        &mut self,
        sp: u16,
        rule: PlaceRule,
        count: usize,
        region: Option<Region>,
        temperature: Option<f64>,
    ) -> Result<Vec<u32>, PhysicsError> {
        self.check_species(&[sp])?;
        if self.pos.len().saturating_add(count) > crate::MAX_PARTICLES {
            return Err(PhysicsError::value(format!(
                "cannot place {count} more particles: the engine size limit is {} particles ({} present)",
                crate::MAX_PARTICLES,
                self.pos.len()
            )));
        }
        if let Some(t) = temperature {
            if !(t.is_finite() && t >= 0.0) {
                return Err(PhysicsError::value(format!(
                    "temperature must be finite and non-negative, got {t} K"
                )));
            }
        }
        let salt = self.place_count;
        self.place_count += 1;
        let result = self.place_positions(sp, &rule, count, region.as_ref(), salt);
        let positions = match result {
            Ok(p) => p,
            Err(e) => {
                self.place_failures += 1;
                return Err(e);
            }
        };
        let temperature = temperature.or(self.meta.dynamics.temperature());
        let t = self.time();
        let mut ids = Vec::with_capacity(positions.len());
        for (k, p) in positions.into_iter().enumerate() {
            let mut rng = Rng::new(self.seed, salt, k as u64, stream::VELOCITY);
            let v = self.thermal_velocity(sp, temperature, &mut rng);
            let id = self.push_particle(sp, p, v);
            self.event(particle_event::ADD, id, sp as u32, p, [0.0; 2], t);
            ids.push(id);
        }
        self.net_external[sp as usize] += ids.len() as i64;
        self.config_changed();
        Ok(ids)
    }

    fn place_positions(
        &self,
        sp: u16,
        rule: &PlaceRule,
        count: usize,
        region: Option<&Region>,
        salt: u64,
    ) -> Result<Vec<[f64; 3]>, PhysicsError> {
        let a = self.meta.species[sp as usize].radius;
        let geom = &self.meta.geometry;
        let in_region = |p: [f64; 3]| region.is_none_or(|r| r.contains(p));
        let max_r = self
            .meta
            .species
            .iter()
            .map(|s| s.radius)
            .fold(0.0, f64::max);
        // Overlap applies whenever a + b can be positive: a point particle
        // (a = 0) is still rejected inside an existing finite particle.
        let check_overlap = a + max_r > 0.0;
        let mut occ = Occupancy::new(&self.space, max_r);
        if max_r > 0.0 {
            for (i, p) in self.pos.iter().enumerate() {
                occ.insert(*p, self.meta.species[self.species[i] as usize].radius);
            }
        }
        let mut out = Vec::new();
        match rule {
            PlaceRule::Positions(ps) => {
                out = self.meta.check_place(sp, Some(ps), ps.len(), None)?;
            }
            PlaceRule::Random => {
                let (lo, hi) = self.sample_bounds(a, region);
                for k in 0..count {
                    let mut rng = Rng::new(self.seed, salt, k as u64, stream::PLACE);
                    let mut placed = false;
                    for _ in 0..100_000 {
                        let mut p = [0.0; 3];
                        for d in 0..3 {
                            p[d] = lo[d] + (hi[d] - lo[d]) * rng.uniform();
                        }
                        // Region test on the unwrapped candidate (a region
                        // may cross a periodic boundary), then wrap.
                        let wanted = in_region(p);
                        self.space.wrap(&mut p);
                        if wanted
                            && geom.contains(p, a)
                            && self.outside_exclusion(sp, p)
                            && (!check_overlap || !occ.overlaps(&self.space, p, a))
                        {
                            if a > 0.0 {
                                occ.insert(p, a);
                            }
                            out.push(p);
                            placed = true;
                            break;
                        }
                    }
                    if !placed {
                        return Err(PhysicsError::value(format!(
                            "random sequential addition placed only {k} of {count} `{}` particles without overlap (100000 attempts for the next); lower the count or enlarge the region",
                            self.meta.species[sp as usize].name
                        )));
                    }
                }
            }
            PlaceRule::Lattice => {
                let (lo, hi) = self.sample_bounds(a, region);
                let ext = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
                let vol = ext[0] * ext[1] * ext[2];
                let mut spacing = (vol / count.max(1) as f64).cbrt();
                for _ in 0..400 {
                    let n = ext.map(|e| ((e / spacing).floor() as usize).max(1));
                    let step = [
                        ext[0] / n[0] as f64,
                        ext[1] / n[1] as f64,
                        ext[2] / n[2] as f64,
                    ];
                    let mut pts = Vec::new();
                    'grid: for i in 0..n[0] {
                        for j in 0..n[1] {
                            for k in 0..n[2] {
                                let mut p = [
                                    lo[0] + (i as f64 + 0.5) * step[0],
                                    lo[1] + (j as f64 + 0.5) * step[1],
                                    lo[2] + (k as f64 + 0.5) * step[2],
                                ];
                                let wanted = in_region(p);
                                self.space.wrap(&mut p);
                                if wanted
                                    && geom.contains(p, a)
                                    && self.outside_exclusion(sp, p)
                                    && (!check_overlap || !occ.overlaps(&self.space, p, a))
                                {
                                    pts.push(p);
                                    if pts.len() == count {
                                        break 'grid;
                                    }
                                }
                            }
                        }
                    }
                    if pts.len() == count {
                        for (k, p) in pts.iter().enumerate() {
                            for q in &pts[..k] {
                                let d = self.space.delta(*p, *q);
                                if a > 0.0 && dot(d, d) < 4.0 * a * a {
                                    return Err(PhysicsError::value(format!("a lattice of {count} particles of radius {a} m overlaps in this region")));
                                }
                            }
                        }
                        out = pts;
                        break;
                    }
                    spacing *= 0.98;
                }
                if out.len() != count {
                    return Err(PhysicsError::value(format!(
                        "cannot fit a lattice of {count} particles in the region"
                    )));
                }
            }
        }
        if self.exclusion.is_some() && out.iter().any(|p| !self.outside_exclusion(sp, *p)) {
            return Err(PhysicsError::value("placement lies inside exclude_sphere"));
        }
        Ok(out)
    }

    /// Bounding box to sample placements from.
    fn sample_bounds(&self, a: f64, region: Option<&Region>) -> ([f64; 3], [f64; 3]) {
        let (mut lo, mut hi) = match &self.meta.geometry {
            Geometry::Periodic(l) => ([0.0; 3], *l),
            Geometry::Sphere(r) => ([-(r - a); 3], [r - a; 3]),
            Geometry::Slab(l) => ([0.0, 0.0, a], [l[0], l[1], l[2] - a]),
        };
        if let Some(r) = region {
            let (rl, rh) = match r {
                Region::Ball { centre, radius } => {
                    (centre.map(|c| c - radius), centre.map(|c| c + radius))
                }
                Region::Aabb { lo, hi } => (*lo, *hi),
            };
            for k in 0..3 {
                if self.space.periodic[k] {
                    lo[k] = rl[k];
                    hi[k] = rh[k];
                } else {
                    lo[k] = lo[k].max(rl[k]);
                    hi[k] = hi[k].min(rh[k]);
                }
            }
        }
        (lo, hi)
    }

    /// Remove particles by id; returns `(removed, missing)`.
    pub fn remove(&mut self, ids: &[u32]) -> (usize, usize) {
        let index: HashMap<u32, usize> =
            self.id.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        let mut gone = vec![false; self.pos.len()];
        let mut missing = 0;
        let t = self.time();
        for id in ids {
            match index.get(id) {
                Some(&i) if !gone[i] => {
                    gone[i] = true;
                    let (sp, p) = (self.species[i], self.pos[i]);
                    self.net_external[sp as usize] -= 1;
                    self.event(particle_event::REMOVE, *id, sp as u32, p, [0.0; 2], t);
                }
                _ => missing += 1,
            }
        }
        let removed = gone.iter().filter(|g| **g).count();
        self.compact(&gone);
        self.remove_missing += missing as u64;
        self.config_changed();
        (removed, missing)
    }

    fn compact(&mut self, gone: &[bool]) {
        fn keep<T: Copy>(v: &mut Vec<T>, gone: &[bool]) {
            if v.is_empty() {
                return;
            }
            let mut k = 0;
            v.retain(|_| {
                let g = gone[k];
                k += 1;
                !g
            });
        }
        keep(&mut self.pos, gone);
        keep(&mut self.vel, gone);
        keep(&mut self.force, gone);
        keep(&mut self.disp, gone);
        keep(&mut self.species, gone);
        keep(&mut self.state, gone);
        keep(&mut self.id, gone);
        keep(&mut self.motor, gone);
    }

    // ----- dynamics -----

    #[inline]
    fn immobile(&self, i: usize) -> bool {
        match self.chain_of[self.species[i] as usize] {
            NONE => false,
            c => self.chains[c as usize].immobile[self.state[i] as usize],
        }
    }

    fn ensure_cells(&mut self) {
        if self.rcell <= 0.0 {
            return;
        }
        // Cell edge: at least the interaction range, and about one particle
        // per cell for sparse systems (rebuilt when the population changes
        // more than twofold).
        let n = self.pos.len().max(1);
        let stale = self.grid_count == 0 || n > 2 * self.grid_count || 2 * n < self.grid_count;
        if self.grid.is_none() || stale {
            self.grid = Some(Grid::new(&self.space, self.grid_edge()));
            self.grid_count = n;
        }
        let grid = self.grid.as_ref().expect("grid built above");
        self.cells.build(grid, &self.pos);
    }

    fn grid_edge(&self) -> f64 {
        let vol = self.space.len.iter().product::<f64>();
        self.rcell.max((vol / self.pos.len().max(1) as f64).cbrt())
    }

    /// Recompute forces at the current positions (`forces()` reads them).
    pub fn compute_forces(&mut self) {
        self.compute_forces_at(self.time());
    }

    /// Forces at the current positions and simulated time `t` (the inertial
    /// integrators evaluate post-drift forces at `t_{n+1}`).
    fn compute_forces_at(&mut self, t: f64) {
        let n = self.pos.len();
        if !self.pairs.is_empty() {
            self.ensure_cells();
        }
        let mut force = std::mem::take(&mut self.force);
        force.resize(n, [0.0; 3]);
        {
            let out = Out::new(&mut force);
            let me = &*self;
            parallel(n, self.partitions, &|a, b| {
                for i in a..b {
                    // SAFETY: each index is written by one partition.
                    unsafe { *out.at(i) = me.force_on(i, t) };
                }
            });
        }
        self.force = force;
        self.forces_valid = true;
    }

    #[inline]
    fn force_on(&self, i: usize, t: f64) -> [f64; 3] {
        let mut f = [0.0; 3];
        let p = self.pos[i];
        let si = self.species[i] as usize;
        let ns = self.meta.species.len();
        if !self.pairs.is_empty() {
            if let Some(grid) = &self.grid {
                let row = &self.pair_table[si * ns..(si + 1) * ns];
                for &c in grid.neighbours(self.cells.cell_of[i]) {
                    for &j in self.cells.members(c) {
                        let j = j as usize;
                        if j == i {
                            continue;
                        }
                        let k = row[self.species[j] as usize];
                        if k == NONE {
                            continue;
                        }
                        let pair = &self.pairs[k as usize];
                        let d = self.space.delta(p, self.pos[j]);
                        let r2 = dot(d, d);
                        if r2 < pair.rc2 && r2 > 0.0 {
                            let r = r2.sqrt();
                            let s = -pair.du.call(r) / r;
                            f[0] += s * d[0];
                            f[1] += s * d[1];
                            f[2] += s * d[2];
                        }
                    }
                }
            }
        }
        if !self.externals.is_empty() {
            let env = Env {
                x: p,
                t,
                inputs: &self.inputs,
                ..Env::default()
            };
            for e in &self.externals {
                if e.species.contains(&(si as u16)) {
                    for k in 0..3 {
                        if let Some(g) = &e.grad[k] {
                            f[k] -= g.eval(&env);
                        }
                    }
                }
            }
        }
        if let Some((_, du, cutoff, _)) = &self.walls[si] {
            let a = self.meta.species[si].radius;
            match &self.meta.geometry {
                Geometry::Sphere(r) => {
                    let rr = norm(p);
                    let h = r - rr - a;
                    if h < *cutoff && rr > 0.0 {
                        let s = du.call(h) / rr;
                        f[0] += s * p[0];
                        f[1] += s * p[1];
                        f[2] += s * p[2];
                    }
                }
                Geometry::Slab(l) => {
                    let h0 = p[2] - a;
                    if h0 < *cutoff {
                        f[2] -= du.call(h0);
                    }
                    let h1 = l[2] - p[2] - a;
                    if h1 < *cutoff {
                        f[2] += du.call(h1);
                    }
                }
                Geometry::Periodic(_) => {}
            }
        }
        f
    }

    /// Reflect the particle surface at the box boundary (and the normal
    /// velocity component); wrap periodic axes.
    #[inline]
    fn confine(&self, p: &mut [f64; 3], v: Option<&mut [f64; 3]>, a: f64) {
        match &self.meta.geometry {
            Geometry::Periodic(_) => {}
            Geometry::Sphere(r) => {
                let rmax = r - a;
                let rr = norm(*p);
                if rr > rmax && rr > 0.0 {
                    let target = (2.0 * rmax - rr).clamp(0.0, rmax);
                    let n = [p[0] / rr, p[1] / rr, p[2] / rr];
                    *p = [n[0] * target, n[1] * target, n[2] * target];
                    if let Some(v) = v {
                        let vn = dot(*v, n);
                        if vn > 0.0 {
                            for k in 0..3 {
                                v[k] -= 2.0 * vn * n[k];
                            }
                        }
                    }
                }
            }
            Geometry::Slab(l) => {
                let (lo, hi) = (a, l[2] - a);
                let mut flip = false;
                if p[2] < lo {
                    p[2] = 2.0 * lo - p[2];
                    flip = true;
                }
                if p[2] > hi {
                    p[2] = 2.0 * hi - p[2];
                    flip = !flip;
                }
                p[2] = p[2].clamp(lo, hi.max(lo));
                if let (true, Some(v)) = (flip, v) {
                    v[2] = -v[2];
                }
            }
        }
        self.space.wrap(p);
    }

    fn brownian_move(&mut self, kt: f64, dt: f64) {
        let n = self.pos.len();
        let mut pos = std::mem::take(&mut self.pos);
        let mut disp = std::mem::take(&mut self.disp);
        {
            let (po, dp) = (Out::new(&mut pos), Out::new(&mut disp));
            let me = &*self;
            let step = self.steps;
            let t = self.time();
            parallel(n, self.partitions, &|a, b| {
                for i in a..b {
                    // SAFETY: each index is written by one partition.
                    unsafe { me.brownian_one(i, po.at(i), dp.at(i), kt, dt, step, t) };
                }
            });
        }
        self.pos = pos;
        self.disp = disp;
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn brownian_one(
        &self,
        i: usize,
        p: &mut [f64; 3],
        disp: &mut [f64; 3],
        kt: f64,
        dt: f64,
        step: u64,
        t: f64,
    ) {
        if self.immobile(i) {
            return;
        }
        let sp = self.species[i];
        let s = &self.meta.species[sp as usize];
        let d = s.diffusion;
        let f = self.force[i];
        let mu = d / kt * dt;
        let sig = (2.0 * d * dt).sqrt();
        let mut rng = Rng::new(self.seed, self.id[i] as u64, step, stream::MOVE);
        let old = *p;
        let mut q = [0.0; 3];
        for k in 0..3 {
            q[k] = old[k] + mu * f[k] + sig * rng.normal();
        }
        if !self.drifts.is_empty() {
            let env = Env {
                x: old,
                t,
                inputs: &self.inputs,
                ..Env::default()
            };
            for dr in &self.drifts {
                if dr.species.contains(&sp) {
                    let mut buf = [0.0; MAX_ARGS];
                    let m = dr.bound.fill(&env, &mut buf);
                    let mut v = [0.0; 3];
                    if dr.velocity.call(&buf[..m], &[], &mut v).is_ok() {
                        for k in 0..3 {
                            q[k] += v[k] * dt;
                        }
                    }
                }
            }
        }
        let m = self.motor[i];
        if m.track != NONE {
            let sys = &self.motors[m.system as usize];
            let track = &sys.tracks[m.track as usize];
            let tan = track.tangent(m.s);
            // Never carried past either end of the track.
            let step_len =
                (m.s + sys.spec.speed * dt * m.dir as f64).clamp(0.0, track.length()) - m.s;
            for k in 0..3 {
                q[k] += step_len * tan[k];
            }
        }
        let mut un = q;
        self.confine_unwrapped(&mut un, s.radius);
        if self.exclusion.is_some() {
            self.reflect_exclusion(sp, old, &mut un);
            self.confine_unwrapped(&mut un, s.radius);
        }
        for k in 0..3 {
            disp[k] += un[k] - old[k];
        }
        self.space.wrap(&mut un);
        *p = un;
    }

    /// [`confine`] without the periodic wrap (displacement bookkeeping).
    #[inline]
    fn confine_unwrapped(&self, p: &mut [f64; 3], a: f64) {
        if let Geometry::Periodic(_) = self.meta.geometry {
            return;
        }
        let saved = *p;
        self.confine(p, None, a);
        // Undo the wrap on periodic axes so displacement stays unwrapped.
        for k in 0..3 {
            if self.space.periodic[k] {
                p[k] = saved[k];
            }
        }
    }

    /// Inertial first half: `B A (O A)` (Langevin BAOAB) or `B A` with a full
    /// drift (Verlet).
    fn inertial_first(&mut self, dt: f64) {
        let n = self.pos.len();
        let dynamics = self.meta.dynamics;
        let mut pos = std::mem::take(&mut self.pos);
        let mut vel = std::mem::take(&mut self.vel);
        let mut disp = std::mem::take(&mut self.disp);
        {
            let (po, vo, dp) = (Out::new(&mut pos), Out::new(&mut vel), Out::new(&mut disp));
            let me = &*self;
            let step = self.steps;
            parallel(n, self.partitions, &|a, b| {
                for i in a..b {
                    // SAFETY: each index is written by one partition.
                    let (p, v, d) = unsafe { (po.at(i), vo.at(i), dp.at(i)) };
                    if me.immobile(i) {
                        *v = [0.0; 3];
                        continue;
                    }
                    let s = &me.meta.species[me.species[i] as usize];
                    let f = me.force[i];
                    let old = *p;
                    for k in 0..3 {
                        v[k] += 0.5 * dt * f[k] / s.mass;
                    }
                    let mut q = old;
                    match dynamics {
                        Dynamics::Langevin {
                            temperature,
                            friction,
                            ..
                        } => {
                            for k in 0..3 {
                                q[k] += 0.5 * dt * v[k];
                            }
                            let c1 = (-friction * dt).exp();
                            let c2 = ((1.0 - c1 * c1) * K_B * temperature / s.mass).sqrt();
                            let mut rng =
                                Rng::new(me.seed, me.id[i] as u64, step, stream::THERMOSTAT);
                            for k in 0..3 {
                                v[k] = c1 * v[k] + c2 * rng.normal();
                            }
                            for k in 0..3 {
                                q[k] += 0.5 * dt * v[k];
                            }
                        }
                        _ => {
                            for k in 0..3 {
                                q[k] += dt * v[k];
                            }
                        }
                    }
                    let saved = q;
                    me.confine(&mut q, Some(v), s.radius);
                    for k in 0..3 {
                        let un = if me.space.periodic[k] { saved[k] } else { q[k] };
                        d[k] += un - old[k];
                    }
                    *p = q;
                }
            });
        }
        self.pos = pos;
        self.vel = vel;
        self.disp = disp;
    }

    fn inertial_kick(&mut self, dt: f64) {
        let n = self.pos.len();
        let mut vel = std::mem::take(&mut self.vel);
        {
            let vo = Out::new(&mut vel);
            let me = &*self;
            parallel(n, self.partitions, &|a, b| {
                for i in a..b {
                    if me.immobile(i) {
                        continue;
                    }
                    let m = me.meta.species[me.species[i] as usize].mass;
                    let f = me.force[i];
                    // SAFETY: each index is written by one partition.
                    let v = unsafe { vo.at(i) };
                    for k in 0..3 {
                        v[k] += 0.5 * dt * f[k] / m;
                    }
                }
            });
        }
        self.vel = vel;
    }

    fn has_forces(&self) -> bool {
        !self.pairs.is_empty()
            || !self.externals.is_empty()
            || self.walls.iter().any(Option::is_some)
    }

    fn one_step(&mut self) -> Result<(), PhysicsError> {
        let dt = self.meta.dynamics.dt();
        match self.meta.dynamics {
            Dynamics::Brownian { temperature, .. } => {
                if self.has_forces() {
                    self.compute_forces();
                } else if self.force.len() != self.pos.len() || self.forces_valid {
                    self.force.clear();
                    self.force.resize(self.pos.len(), [0.0; 3]);
                    self.forces_valid = false;
                }
                self.brownian_move(K_B * temperature, dt);
                self.forces_valid = false;
                if self.exclusion.is_some() {
                    for (i, p) in self.pos.iter().enumerate() {
                        if !self.outside_exclusion(self.species[i], *p) {
                            return Err(PhysicsError::state("internal sphere reflection cannot contain this transport step; reduce dt"));
                        }
                    }
                }
            }
            Dynamics::Verlet { .. } | Dynamics::Langevin { .. } => {
                if !self.forces_valid {
                    self.compute_forces();
                }
                if matches!(self.meta.dynamics, Dynamics::Verlet { .. }) && self.e0.is_none() {
                    self.e0 = Some(self.kinetic_energy() + self.potential_energy());
                }
                self.inertial_first(dt);
                // Positions are now x_{n+1}: their forces belong to t_{n+1}.
                self.compute_forces_at((self.steps + 1) as f64 * dt);
                self.inertial_kick(dt);
            }
        }
        let step = self.steps;
        let t = (step + 1) as f64 * dt;
        if !self.motors.is_empty() {
            self.motors_step(step, dt, t);
        }
        if !self.reactions.is_empty() {
            self.react(step, dt, t);
        }
        if !self.chains.is_empty() {
            self.markov(step, dt, t)?;
        }
        if !self.supplies.is_empty() {
            self.supply(step, dt, t);
        }
        self.steps += 1;
        let stride = self.meta.stride;
        if stride > 1 && self.steps.is_multiple_of(stride) {
            self.capture_keyframe();
        }
        Ok(())
    }

    fn motors_step(&mut self, step: u64, dt: f64, t: f64) {
        for m in 0..self.motors.len() {
            let (speed, p_on, p_off, capture, direction) = {
                let s = &self.motors[m].spec;
                (
                    s.speed,
                    jump(s.on_rate, dt),
                    jump(s.off_rate, dt),
                    s.capture,
                    s.direction,
                )
            };
            for i in 0..self.pos.len() {
                if !self.motors[m].spec.species.contains(&self.species[i]) {
                    continue;
                }
                let mut rng = Rng::new(
                    self.seed,
                    self.id[i] as u64,
                    step,
                    stream::indexed(stream::MOTOR, m as u64),
                );
                let mot = self.motor[i];
                if mot.track != NONE {
                    if mot.system as usize != m {
                        continue;
                    }
                    let len = self.motors[m].tracks[mot.track as usize].length();
                    let s = mot.s + mot.dir as f64 * speed * dt;
                    let reason = if s <= 0.0 || s >= len {
                        Some(1.0)
                    } else if rng.uniform() < p_off {
                        Some(0.0)
                    } else {
                        None
                    };
                    match reason {
                        Some(r) => {
                            self.motor[i] = FREE;
                            self.motors[m].detaches += 1;
                            let u = self.meta.frame_unit_m;
                            self.event(
                                particle_event::DETACH,
                                self.id[i],
                                mot.track,
                                self.pos[i],
                                [(s.clamp(0.0, len) / u) as f32, r],
                                t,
                            );
                        }
                        None => self.motor[i].s = s,
                    }
                } else if !self.immobile(i) && rng.uniform() < p_on {
                    let p = self.pos[i];
                    let mut best = (capture * capture, NONE, 0.0);
                    for (k, tr) in self.motors[m].tracks.iter().enumerate() {
                        let (d2, s) = tr.nearest(&self.space, p);
                        if d2 <= best.0 {
                            best = (d2, k as u32, s);
                        }
                    }
                    if best.1 != NONE {
                        let dir: i8 = match direction {
                            Direction::Plus => 1,
                            Direction::Minus => -1,
                            Direction::Both => {
                                if rng.uniform() < 0.5 {
                                    1
                                } else {
                                    -1
                                }
                            }
                        };
                        self.motor[i] = Motor {
                            track: best.1,
                            system: m as u16,
                            dir,
                            s: best.2,
                        };
                        self.motors[m].attaches += 1;
                        let u = self.meta.frame_unit_m;
                        self.event(
                            particle_event::ATTACH,
                            self.id[i],
                            best.1,
                            p,
                            [(best.2 / u) as f32, dir as f32],
                            t,
                        );
                    }
                }
            }
        }
    }

    /// Reset per-identity bookkeeping after a species change.
    fn reidentify(&mut self, i: usize, sp: u16) {
        self.species[i] = sp;
        self.state[i] = self.initial_state(sp);
        self.disp[i] = [0.0; 3];
        self.motor[i] = FREE;
    }

    fn react(&mut self, step: u64, dt: f64, t: f64) {
        let n = self.pos.len();
        let ns = self.meta.species.len();
        // (priority, reaction, i, j)
        let mut cands: Vec<(u64, u32, u32, u32)> = Vec::new();
        for i in 0..n {
            for &r in &self.uni_table[self.species[i] as usize] {
                let rate = self.reactions[r as usize].0.rate;
                let mut rng = Rng::new(
                    self.seed,
                    self.id[i] as u64,
                    step,
                    stream::indexed(stream::REACT, r as u64),
                );
                if rng.uniform() < jump(rate, dt) {
                    cands.push((rng.next_u64(), r, i as u32, NONE));
                }
            }
        }
        if self.fuse_table.iter().any(|v| !v.is_empty()) {
            self.ensure_cells();
            let grid = self.grid.as_ref().expect("reactions build the grid");
            for i in 0..n {
                let si = self.species[i] as usize;
                if (0..ns).all(|b| self.fuse_table[si * ns + b].is_empty()) {
                    continue;
                }
                let p = self.pos[i];
                for &c in grid.neighbours(self.cells.cell_of[i]) {
                    for &j in self.cells.members(c) {
                        let j = j as usize;
                        if j == i {
                            continue;
                        }
                        let sj = self.species[j] as usize;
                        let list = &self.fuse_table[si * ns + sj];
                        if list.is_empty() || (si == sj && self.id[i] > self.id[j]) {
                            continue;
                        }
                        let d = self.space.delta(p, self.pos[j]);
                        let r2 = dot(d, d);
                        for &r in list {
                            let (spec, _) = &self.reactions[r as usize];
                            let ReactionKind::Fuse { radius, .. } = spec.kind else {
                                continue;
                            };
                            if r2 < radius * radius {
                                let key = ((self.id[i] as u64) << 32) | self.id[j] as u64;
                                let mut rng = Rng::new(
                                    self.seed,
                                    key,
                                    step,
                                    stream::indexed(stream::REACT, r as u64),
                                );
                                if rng.uniform() < jump(spec.rate, dt) {
                                    cands.push((rng.next_u64(), r, i as u32, j as u32));
                                }
                            }
                        }
                    }
                }
            }
        }
        if cands.is_empty() {
            return;
        }
        cands.sort_unstable();
        let mut used = vec![false; n];
        let mut gone = vec![false; n];
        let inertial = self.meta.dynamics.inertial();
        for (_, r, i, j) in cands {
            let (i, r) = (i as usize, r as usize);
            if used[i] || (j != NONE && used[j as usize]) {
                continue;
            }
            used[i] = true;
            let kind = self.reactions[r].0.kind.clone();
            match kind {
                ReactionKind::Convert { a, b } => {
                    if !self.reaction_trial_valid(&[(b, self.pos[i])], &[i], &gone) {
                        self.reaction_rejections[r] += 1;
                        continue;
                    }
                    self.reidentify(i, b);
                    self.event(
                        particle_event::CONVERT,
                        self.id[i],
                        b as u32,
                        self.pos[i],
                        [a as f32, r as f32],
                        t,
                    );
                }
                ReactionKind::Fuse { product, .. } => {
                    let j = j as usize;
                    used[j] = true;
                    let d = self.space.delta(self.pos[j], self.pos[i]);
                    let mut mid = [
                        self.pos[i][0] + 0.5 * d[0],
                        self.pos[i][1] + 0.5 * d[1],
                        self.pos[i][2] + 0.5 * d[2],
                    ];
                    let a = self.meta.species[product as usize].radius;
                    self.space.wrap(&mut mid);
                    if !self.reaction_trial_valid(&[(product, mid)], &[i, j], &gone) {
                        self.reaction_rejections[r] += 1;
                        continue;
                    }
                    gone[j] = true;
                    if inertial {
                        let (mi, mj) = (
                            self.meta.species[self.species[i] as usize].mass,
                            self.meta.species[self.species[j] as usize].mass,
                        );
                        let (vi, vj) = (self.vel[i], self.vel[j]);
                        for k in 0..3 {
                            self.vel[i][k] = (mi * vi[k] + mj * vj[k]) / (mi + mj);
                        }
                    }
                    let mut v = if inertial { Some(self.vel[i]) } else { None };
                    self.confine(&mut mid, v.as_mut(), a);
                    if let Some(v) = v {
                        self.vel[i] = v;
                    }
                    self.pos[i] = mid;
                    self.reidentify(i, product);
                    self.event(
                        particle_event::FUSE,
                        self.id[i],
                        self.id[j],
                        mid,
                        [product as f32, r as f32],
                        t,
                    );
                }
                ReactionKind::Split {
                    products,
                    separation,
                    placement,
                    ..
                } => {
                    let mut rng = Rng::new(
                        self.seed,
                        self.id[i] as u64,
                        step,
                        stream::indexed(stream::SPLIT_PLACE, r as u64),
                    );
                    let centre = self.pos[i];
                    let v0 = if inertial { self.vel[i] } else { [0.0; 3] };
                    let mut trial: Vec<(u16, [f64; 3])> = if products.len() == 2 {
                        let dist = match placement {
                            Placement::Uniform => separation * rng.uniform().cbrt(),
                            Placement::Shell => separation,
                        };
                        let u = rng.unit_vector();
                        let h = 0.5 * dist;
                        [
                            [h * u[0], h * u[1], h * u[2]],
                            [-h * u[0], -h * u[1], -h * u[2]],
                        ]
                        .iter()
                        .zip(&products)
                        .map(|(off, &sp)| {
                            (
                                sp,
                                [centre[0] + off[0], centre[1] + off[1], centre[2] + off[2]],
                            )
                        })
                        .collect()
                    } else {
                        products
                            .iter()
                            .map(|&sp| {
                                let u = rng.unit_vector();
                                (
                                    sp,
                                    [
                                        centre[0] + 0.5 * separation * u[0],
                                        centre[1] + 0.5 * separation * u[1],
                                        centre[2] + 0.5 * separation * u[2],
                                    ],
                                )
                            })
                            .collect()
                    };
                    if self.pos.len().saturating_add(products.len() - 1) > crate::MAX_PARTICLES {
                        self.reaction_rejections[r] += 1;
                        continue;
                    }
                    if self.reject_reaction_overlap {
                        for (_, q) in &mut trial {
                            self.space.wrap(q);
                        }
                        if !self.reaction_trial_valid(&trial, &[i], &gone) {
                            self.reaction_rejections[r] += 1;
                            continue;
                        }
                    }
                    for (k, (sp, mut q)) in trial.into_iter().enumerate() {
                        let a = self.meta.species[sp as usize].radius;
                        let mut v = v0;
                        self.confine(&mut q, if inertial { Some(&mut v) } else { None }, a);
                        if k == 0 {
                            self.pos[i] = q;
                            if inertial {
                                self.vel[i] = v;
                            }
                            self.reidentify(i, sp);
                        } else {
                            let id = self.push_particle(sp, q, v);
                            used.push(true);
                            gone.push(false);
                            self.event(
                                particle_event::SPLIT,
                                self.id[i],
                                id,
                                q,
                                [sp as f32, r as f32],
                                t,
                            );
                        }
                    }
                }
            }
            self.reactions[r].1 += 1;
        }
        if gone.iter().any(|g| *g) {
            self.compact(&gone);
        }
        self.forces_valid = false;
    }

    fn guard_ok(&self, g: &Guard, i: usize) -> bool {
        if let Some(max) = g.membrane {
            let a = self.meta.species[self.species[i] as usize].radius;
            if self.meta.geometry.membrane_gap(self.pos[i], a) > max {
                return false;
            }
        }
        if let Some((grid, _)) = g.site {
            if !self.site_grids[grid].near(&self.space, self.pos[i]) {
                return false;
            }
        }
        true
    }

    fn markov(&mut self, step: u64, dt: f64, end_time: f64) -> Result<(), PhysicsError> {
        let mut rates = std::mem::take(&mut self.markov_rates);
        let result = self.markov_events(step, dt, end_time, &mut rates);
        self.markov_rates = rates;
        result
    }

    /// Gillespie integration of each chain with positions, guards and input
    /// rates frozen over this transport step. Multiple transitions fit in a
    /// step; each carries its sampled event time, not the step's end time.
    fn markov_events(
        &mut self,
        step: u64,
        dt: f64,
        end_time: f64,
        rates: &mut Vec<f64>,
    ) -> Result<(), PhysicsError> {
        let start_time = end_time - dt;
        let mut jumps_total = 0usize;
        for i in 0..self.pos.len() {
            let c = self.chain_of[self.species[i] as usize];
            if c == NONE {
                continue;
            }
            let p = self.pos[i];
            let a = self.meta.species[self.species[i] as usize].radius;
            let mut rng = Rng::new(self.seed, self.id[i] as u64, step, stream::MARKOV);
            let mut elapsed = 0.0;
            let mut jumps = 0usize;
            while elapsed < dt {
                let chain = &self.chains[c as usize];
                let from = self.state[i] as usize;
                let outs = &chain.by_state[from];
                if outs.is_empty() {
                    break;
                }
                let env = Env {
                    x: p,
                    t: start_time,
                    membrane: self.meta.geometry.membrane_gap(p, a),
                    inputs: &self.inputs,
                    ..Env::default()
                };
                rates.clear();
                let mut total = 0.0;
                for &k in outs {
                    let tr = &chain.transitions[k];
                    let rate = if self.guard_ok(&tr.guard, i) {
                        match &tr.rate {
                            Rate::Constant(x) => *x,
                            Rate::Equation(f) => f.eval(&env),
                        }
                    } else {
                        0.0
                    };
                    if !rate.is_finite() || rate < 0.0 {
                        return Err(PhysicsError::value(format!(
                            "state transition rate must be finite and non-negative, got {rate} 1/s for particle {}",
                            self.id[i]
                        )));
                    }
                    rates.push(rate);
                    total += rate;
                }
                if !total.is_finite() {
                    return Err(PhysicsError::value(
                        "sum of state transition rates is not finite",
                    ));
                }
                if total == 0.0 {
                    break;
                }
                let waiting = -(-rng.uniform()).ln_1p() / total;
                if waiting >= dt - elapsed {
                    break;
                }
                if jumps == MAX_MARKOV_JUMPS_PER_PARTICLE_STEP
                    || jumps_total == MAX_MARKOV_JUMPS_PER_STEP
                {
                    return Err(PhysicsError::state(format!(
                        "state-chain work limit reached at step {step} for particle {}; reduce dt or transition rates",
                        self.id[i]
                    )));
                }
                elapsed += waiting;
                let mut pick = rng.uniform() * total;
                let mut chosen = outs.len() - 1;
                for (m, rate) in rates.iter().enumerate() {
                    if pick < *rate {
                        chosen = m;
                        break;
                    }
                    pick -= rate;
                }
                let k = outs[chosen];
                let to = chain.transitions[k].to;
                self.chains[c as usize].counts[k] += 1;
                self.state[i] = to;
                jumps += 1;
                jumps_total += 1;
                self.event(
                    particle_event::TRANSITION,
                    self.id[i],
                    self.species[i] as u32,
                    p,
                    [from as f32, to as f32],
                    start_time + elapsed,
                );
            }
        }
        Ok(())
    }

    fn supply(&mut self, step: u64, dt: f64, t: f64) {
        for s in 0..self.supplies.len() {
            let spec = self.supplies[s].spec.clone();
            let mut rng = Rng::new(self.seed, s as u64, step, stream::SUPPLY);
            let want = rng.poisson(spec.rate * dt) as usize;
            if want == 0 {
                continue;
            }
            let mut cands: Vec<usize> = (0..self.pos.len())
                .filter(|&i| {
                    self.species[i] == spec.species
                        && self.state[i] == spec.from
                        && self.guard_ok(&spec.guard, i)
                })
                .collect();
            let take = want.min(cands.len());
            for k in 0..take {
                let last = cands.len() - 1;
                let pick = k + (rng.uniform() * (cands.len() - k) as f64) as usize;
                cands.swap(k, pick.min(last));
                let i = cands[k];
                self.state[i] = spec.to;
                self.event(
                    particle_event::SUPPLY,
                    self.id[i],
                    spec.species as u32,
                    self.pos[i],
                    [spec.from as f32, spec.to as f32],
                    t,
                );
            }
            self.supplies[s].count += take as u64;
            self.supplies[s].unmet += (want - take) as u64;
        }
    }

    // ----- observables -----

    pub fn kinetic_energy(&self) -> f64 {
        if !self.meta.dynamics.inertial() {
            return 0.0;
        }
        let mut e = 0.0;
        for (i, v) in self.vel.iter().enumerate() {
            e += 0.5 * self.meta.species[self.species[i] as usize].mass * dot(*v, *v);
        }
        e
    }

    /// Pair (shifted, within cutoff) + external + wall energy, J. Sequential.
    pub fn potential_energy(&self) -> f64 {
        let n = self.pos.len();
        let ns = self.meta.species.len();
        let mut pair = 0.0;
        if !self.pairs.is_empty() {
            let fresh;
            let grid = match &self.grid {
                Some(g) => g,
                None => {
                    fresh = Grid::new(&self.space, self.grid_edge());
                    &fresh
                }
            };
            let mut cells = CellList::default();
            cells.build(grid, &self.pos);
            for i in 0..n {
                let si = self.species[i] as usize;
                for &c in grid.neighbours(cells.cell_of[i]) {
                    for &j in cells.members(c) {
                        let j = j as usize;
                        if j <= i {
                            continue;
                        }
                        let k = self.pair_table[si * ns + self.species[j] as usize];
                        if k == NONE {
                            continue;
                        }
                        let pr = &self.pairs[k as usize];
                        let d = self.space.delta(self.pos[i], self.pos[j]);
                        let r2 = dot(d, d);
                        if r2 < pr.rc2 && r2 > 0.0 {
                            pair += pr.energy.call(r2.sqrt()) - pr.shift;
                        }
                    }
                }
            }
        }
        let mut ext = 0.0;
        let t = self.time();
        for i in 0..n {
            let si = self.species[i];
            let p = self.pos[i];
            if !self.externals.is_empty() {
                let env = Env {
                    x: p,
                    t,
                    inputs: &self.inputs,
                    ..Env::default()
                };
                for e in &self.externals {
                    if e.species.contains(&si) {
                        ext += e.energy.eval(&env);
                    }
                }
            }
            if let Some((u, _, cutoff, shift)) = &self.walls[si as usize] {
                let a = self.meta.species[si as usize].radius;
                let hs: Vec<f64> = match &self.meta.geometry {
                    Geometry::Sphere(r) => vec![r - norm(p) - a],
                    Geometry::Slab(l) => vec![p[2] - a, l[2] - p[2] - a],
                    Geometry::Periodic(_) => Vec::new(),
                };
                for h in hs {
                    if h < *cutoff {
                        ext += u.call(h) - shift;
                    }
                }
            }
        }
        pair + ext
    }

    /// Authoritative single-channel read; never materializes a full keyframe.
    pub fn read_channel(&self, name: &str) -> Result<(Vec<f64>, Vec<usize>, String), PhysicsError> {
        channel_slices(
            ChannelSlices {
                meta: &self.meta,
                pos: &self.pos,
                vel: &self.vel,
                species: &self.species,
                state: &self.state,
                id: &self.id,
            },
            self.motor.iter().map(|motor| u8::from(motor.track != NONE)),
            name,
        )
    }

    fn capture_keyframe(&mut self) {
        let mut k = std::mem::take(&mut self.keyframe);
        self.fill_live(&mut k);
        self.keyframe = k;
    }

    fn fill_live(&self, into: &mut ParticlesPublished) {
        into.meta = Some(Arc::clone(&self.meta));
        into.step = self.steps;
        into.time = self.time();
        into.pos.clone_from(&self.pos);
        into.vel.clone_from(&self.vel);
        into.species.clone_from(&self.species);
        into.state.clone_from(&self.state);
        into.id.clone_from(&self.id);
        into.attached.clear();
        into.attached
            .extend(self.motor.iter().map(|m| u8::from(m.track != NONE)));
    }
}

/// Overlap test grid for random sequential addition.
struct Occupancy {
    space: Space,
    edge: [f64; 3],
    n: [i64; 3],
    map: HashMap<[i64; 3], Vec<([f64; 3], f64)>>,
}

impl Occupancy {
    fn new(space: &Space, max_r: f64) -> Occupancy {
        let base = (2.0 * max_r).max(1e-30);
        let mut edge = [base; 3];
        let mut n = [0i64; 3];
        for k in 0..3 {
            if space.periodic[k] {
                let m = ((space.len[k] / base).floor() as i64).max(1);
                n[k] = m;
                edge[k] = space.len[k] / m as f64;
            }
        }
        Occupancy {
            space: *space,
            edge,
            n,
            map: HashMap::new(),
        }
    }

    fn key(&self, p: [f64; 3]) -> [i64; 3] {
        let mut key = [0i64; 3];
        for k in 0..3 {
            let c = ((p[k] - self.space.lo[k]) / self.edge[k]).floor() as i64;
            key[k] = if self.n[k] > 0 {
                c.rem_euclid(self.n[k])
            } else {
                c
            };
        }
        key
    }

    fn insert(&mut self, p: [f64; 3], a: f64) {
        let key = self.key(p);
        self.map.entry(key).or_default().push((p, a));
    }

    fn overlaps(&self, space: &Space, p: [f64; 3], a: f64) -> bool {
        // Reach: a + b ≤ 2 max radius ≤ one cell edge, so ±1 cells suffice.
        let base = self.key(p);
        let mut seen: Vec<[i64; 3]> = Vec::with_capacity(27);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let mut key = [base[0] + dx, base[1] + dy, base[2] + dz];
                    for k in 0..3 {
                        if self.n[k] > 0 {
                            key[k] = key[k].rem_euclid(self.n[k]);
                        }
                    }
                    if seen.contains(&key) {
                        continue;
                    }
                    seen.push(key);
                    if let Some(list) = self.map.get(&key) {
                        for (q, b) in list {
                            let d = space.delta(p, *q);
                            let s = a + b;
                            if dot(d, d) < s * s {
                                return true;
                            }
                        }
                    }
                }
            }
        }
        false
    }
}

impl Engine for Particles {
    type Published = ParticlesPublished;
    const KIND: EngineKind = EngineKind::Particles;

    fn dt(&self) -> f64 {
        self.meta.dynamics.dt()
    }

    fn time(&self) -> f64 {
        self.steps as f64 * self.meta.dynamics.dt()
    }

    fn steps(&self) -> u64 {
        self.steps
    }

    fn step(&mut self, n: u64) {
        if let Err(error) = self.checked_step(n) {
            self.failure = Some(error);
        }
    }

    fn checked_step(&mut self, n: u64) -> Result<(), PhysicsError> {
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        for _ in 0..n {
            if let Err(error) = self.one_step() {
                self.failure = Some(error.clone());
                return Err(error);
            }
        }
        Ok(())
    }

    fn publish(&self, into: &mut ParticlesPublished) {
        if self.meta.stride <= 1 || self.steps.is_multiple_of(self.meta.stride) {
            self.fill_live(into);
        } else {
            into.clone_from(&self.keyframe);
            // Names (species, states, inputs) always resolve against the
            // live description, even between keyframes.
            into.meta = Some(Arc::clone(&self.meta));
        }
    }

    fn observe(&self) -> Vec<(String, f64)> {
        let m = &self.meta;
        let n = self.pos.len();
        let mut out = vec![
            ("particles".to_string(), n as f64),
            ("species".to_string(), m.species.len() as f64),
            ("dt".to_string(), m.dynamics.dt()),
            ("volume".to_string(), m.geometry.volume()),
            ("stride".to_string(), m.stride as f64),
            (
                "threads".to_string(),
                self.partitions
                    .unwrap_or(crate::pool::POOL.workers())
                    .min(crate::pool::POOL.workers()) as f64,
            ),
            ("place_failures".to_string(), self.place_failures as f64),
            ("remove_missing".to_string(), self.remove_missing as f64),
        ];
        let ns = m.species.len();
        let mut count = vec![0u64; ns];
        let mut msd = vec![0.0; ns];
        let mut attached = vec![0u64; ns];
        for i in 0..n {
            let s = self.species[i] as usize;
            count[s] += 1;
            msd[s] += dot(self.disp[i], self.disp[i]);
            attached[s] += u64::from(self.motor[i].track != NONE);
        }
        for (s, sp) in m.species.iter().enumerate() {
            out.push((format!("count.{}", sp.name), count[s] as f64));
            out.push((
                format!("msd.{}", sp.name),
                if count[s] > 0 {
                    msd[s] / count[s] as f64
                } else {
                    0.0
                },
            ));
            if !self.motors.is_empty() {
                out.push((format!("attached.{}", sp.name), attached[s] as f64));
            }
            if let Some(names) = &m.states[s] {
                let mut per = vec![0u64; names.len()];
                for i in 0..n {
                    if self.species[i] as usize == s {
                        per[self.state[i] as usize] += 1;
                    }
                }
                for (k, name) in names.iter().enumerate() {
                    out.push((format!("count.{}.{name}", sp.name), per[k] as f64));
                }
            }
        }
        let ke = self.kinetic_energy();
        let pe = self.potential_energy();
        out.push(("kinetic_energy".into(), ke));
        out.push(("potential_energy".into(), pe));
        out.push(("total_energy".into(), ke + pe));
        if m.dynamics.inertial() {
            let mut p = [0.0; 3];
            for (i, v) in self.vel.iter().enumerate() {
                let mass = m.species[self.species[i] as usize].mass;
                for k in 0..3 {
                    p[k] += mass * v[k];
                }
            }
            let dof = 3.0 * n as f64;
            out.push((
                "temperature".into(),
                if n > 0 { 2.0 * ke / (dof * K_B) } else { 0.0 },
            ));
            out.push(("momentum.x".into(), p[0]));
            out.push(("momentum.y".into(), p[1]));
            out.push(("momentum.z".into(), p[2]));
            out.push(("momentum".into(), norm(p)));
            if let (Dynamics::Verlet { .. }, Some(e0)) = (m.dynamics, self.e0) {
                out.push(("residual.energy".into(), ke + pe - e0));
            }
        }
        for (k, (r, c)) in self.reactions.iter().enumerate() {
            out.push((format!("reactions.{}", r.name), *c as f64));
            out.push((
                format!("reaction_rejections.{}", r.name),
                self.reaction_rejections[k] as f64,
            ));
        }
        for (s, sp) in m.species.iter().enumerate() {
            let c = self.chain_of[s];
            if c == NONE {
                continue;
            }
            let chain = &self.chains[c as usize];
            for (k, tr) in chain.transitions.iter().enumerate() {
                out.push((
                    format!(
                        "transitions.{}.{}->{}",
                        sp.name, chain.names[tr.from as usize], chain.names[tr.to as usize]
                    ),
                    chain.counts[k] as f64,
                ));
            }
        }
        for s in &self.supplies {
            let sp = &m.species[s.spec.species as usize].name;
            let to = &self.chains[self.chain_of[s.spec.species as usize] as usize].names
                [s.spec.to as usize];
            out.push((format!("supply.{sp}.{to}"), s.count as f64));
            out.push((format!("supply_unmet.{sp}.{to}"), s.unmet as f64));
        }
        for (k, sys) in self.motors.iter().enumerate() {
            out.push((format!("tracks.{k}.attaches"), sys.attaches as f64));
            out.push((format!("tracks.{k}.detaches"), sys.detaches as f64));
        }
        for c in &self.conserved {
            let (total, flux) = self.conserved_value(c);
            out.push((format!("conserved.{}", c.name), total));
            out.push((format!("residual.{}", c.name), total - flux - c.baseline));
        }
        for (k, name) in m.inputs.iter().enumerate() {
            out.push((format!("input.{name}"), self.inputs[k]));
        }
        out
    }

    fn take_events(&mut self, into: &mut Vec<Event>) {
        into.append(&mut self.events);
    }
}

// ---------------------------------------------------------------------------
// Doi rates (Erban & Chapman 2009, Eq. 31).

/// Macroscopic bimolecular rate (m³/s) of the Doi model with microscopic
/// rate `lambda` (1/s), summed diffusion `d` (m²/s) and reaction radius `rho`
/// (m): `k = 4πD [ρ − sqrt(D/λ) tanh(ρ sqrt(λ/D))]`.
pub fn doi_k_on(lambda: f64, d: f64, rho: f64) -> f64 {
    let kappa = rho * (lambda / d).sqrt();
    4.0 * std::f64::consts::PI * d * rho * shape(kappa)
}

/// `1 − tanh(κ)/κ` with a series near 0.
fn shape(kappa: f64) -> f64 {
    if kappa < 1e-4 {
        kappa * kappa / 3.0
    } else {
        1.0 - kappa.tanh() / kappa
    }
}

/// Solve [`doi_k_on`] for `λ` (1/s) given `k_on` (m³/s per molecule pair).
pub fn doi_lambda(k_on: f64, d: f64, rho: f64) -> Result<f64, PhysicsError> {
    if !(d.is_finite() && d > 0.0 && rho.is_finite() && rho > 0.0) {
        return Err(PhysicsError::value(
            "doi_rate needs positive diffusion coefficients and radius",
        ));
    }
    let kmax = 4.0 * std::f64::consts::PI * d * rho;
    if !(k_on.is_finite() && k_on > 0.0 && k_on < kmax) {
        return Err(PhysicsError::value(format!(
            "k_on = {k_on:e} m³/s is not reachable by the Doi model with radius {rho:e} m: it must lie in (0, 4π(D_a+D_b)ρ = {kmax:e} m³/s), the Smoluchowski limit"
        )));
    }
    let target = k_on / kmax;
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    while shape(hi) < target {
        hi *= 2.0;
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if shape(mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let kappa = 0.5 * (lo + hi);
    Ok(d * kappa * kappa / (rho * rho))
}

// ---------------------------------------------------------------------------
// Frames.

/// Channel names a particle frame can carry.
pub const CHANNELS: &[&str] = &["position", "velocity", "species", "state", "id", "attached"];

/// One published/keyframe channel, with shape and unit.
pub fn channel_values(
    p: &ParticlesPublished,
    name: &str,
) -> Result<(Vec<f64>, Vec<usize>, String), PhysicsError> {
    let meta = p
        .meta
        .as_ref()
        .ok_or_else(|| PhysicsError::state("particles have not published a state"))?;
    channel_slices(
        ChannelSlices {
            meta,
            pos: &p.pos,
            vel: &p.vel,
            species: &p.species,
            state: &p.state,
            id: &p.id,
        },
        p.attached.iter().copied(),
        name,
    )
}

struct ChannelSlices<'a> {
    meta: &'a ParticlesMeta,
    pos: &'a [[f64; 3]],
    vel: &'a [[f64; 3]],
    species: &'a [u16],
    state: &'a [u8],
    id: &'a [u32],
}

fn channel_slices(
    p: ChannelSlices<'_>,
    attached: impl Iterator<Item = u8>,
    name: &str,
) -> Result<(Vec<f64>, Vec<usize>, String), PhysicsError> {
    let m = p.meta;
    let n = p.id.len();
    let u = m.frame_unit_m;
    Ok(match name {
        "position" => (p.pos.iter().flat_map(|x| x.map(|c| c / u)).collect(), vec![n, 3], m.frame_unit.clone()),
        "velocity" => {
            if !m.dynamics.inertial() {
                return Err(PhysicsError::value("brownian particles have no velocity channel (overdamped dynamics has no physical velocity)"));
            }
            (p.vel.iter().flat_map(|x| x.map(|c| c / u)).collect(), vec![n, 3], format!("{}/s", m.frame_unit))
        }
        "species" => (p.species.iter().map(|x| *x as f64).collect(), vec![n], String::new()),
        "state" => (p.state.iter().map(|x| *x as f64).collect(), vec![n], String::new()),
        "id" => (p.id.iter().map(|x| *x as f64).collect(), vec![n], String::new()),
        "attached" => (attached.map(f64::from).collect(), vec![n], String::new()),
        other => return Err(PhysicsError::value(format!(
            "particles have no channel `{other}`; channels: position, velocity (inertial), species, state, id, attached"
        ))),
    })
}

/// Encode a particle frame. `channels` empty = position, species, state, id
/// (+ velocity for inertial dynamics).
pub fn frame(
    p: &ParticlesPublished,
    channels: &[String],
    frame_id: u32,
    dt_keyframe: f64,
    events: Vec<Event>,
) -> Result<Frame, PhysicsError> {
    let m = p
        .meta
        .as_ref()
        .ok_or_else(|| PhysicsError::state("particles have not published a state"))?;
    let n = p.id.len();
    let names: Vec<String> = if channels.is_empty() {
        let mut v: Vec<String> = vec!["position".into()];
        if m.dynamics.inertial() {
            v.push("velocity".into());
        }
        v.extend(["species", "state", "id"].map(String::from));
        v
    } else {
        channels.to_vec()
    };
    let u = m.frame_unit_m;
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let (unit, shape, data) = match name.as_str() {
            "position" => (
                m.frame_unit.clone(),
                vec![n as u32, 3],
                ChannelData::F32(
                    p.pos
                        .iter()
                        .flat_map(|x| x.map(|c| (c / u) as f32))
                        .collect(),
                ),
            ),
            "velocity" => {
                channel_values(p, "velocity")?;
                (
                    format!("{}/s", m.frame_unit),
                    vec![n as u32, 3],
                    ChannelData::F32(
                        p.vel
                            .iter()
                            .flat_map(|x| x.map(|c| (c / u) as f32))
                            .collect(),
                    ),
                )
            }
            "species" => (
                String::new(),
                vec![n as u32],
                ChannelData::U16(p.species.clone()),
            ),
            "state" => (
                String::new(),
                vec![n as u32],
                ChannelData::U8(p.state.clone()),
            ),
            "id" => (
                String::new(),
                vec![n as u32],
                ChannelData::U32(p.id.clone()),
            ),
            "attached" => (
                String::new(),
                vec![n as u32],
                ChannelData::U8(p.attached.clone()),
            ),
            other => {
                channel_values(p, other)?;
                unreachable!("channel_values rejects unknown channels")
            }
        };
        out.push(Channel {
            name,
            unit,
            shape,
            data,
        });
    }
    let ext = m.geometry.extents();
    let mut meta = vec![
        ("dt".to_string(), m.dynamics.dt()),
        ("stride".to_string(), m.stride as f64),
        (
            "keyframe_interval".to_string(),
            m.stride as f64 * m.dynamics.dt(),
        ),
        ("frame_unit_m".to_string(), u),
        ("box".to_string(), m.geometry.code() as f64),
        ("box_x".to_string(), ext[0] / u),
        ("box_y".to_string(), ext[1] / u),
        ("box_z".to_string(), ext[2] / u),
        (
            "inertial".to_string(),
            if m.dynamics.inertial() { 1.0 } else { 0.0 },
        ),
        (
            "temperature".to_string(),
            m.dynamics.temperature().unwrap_or(0.0),
        ),
    ];
    for (k, s) in m.species.iter().enumerate() {
        meta.push((format!("species.{}", s.name), k as f64));
        meta.push((format!("radius.{}", s.name), s.radius / u));
        if let Some(names) = &m.states[k] {
            for (j, st) in names.iter().enumerate() {
                meta.push((format!("state.{}.{st}", s.name), j as f64));
            }
        }
    }
    Ok(Frame {
        kind: EngineKind::Particles,
        frame_id,
        step: p.step,
        t: p.time,
        dt_keyframe,
        count: n as u32,
        meta,
        channels: out,
        events,
        schema_hash: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::stream;

    /// Reaction r used `REACT + r` (0x100 + r) and split placement
    /// `SPLIT_PLACE + (r << 8)`: split r = 1 drew reaction 6's stream. Every
    /// (purpose, index) pair and plain purpose is now a distinct stream id.
    #[test]
    fn rng_streams_are_disjoint() {
        let mut seen = std::collections::BTreeSet::new();
        for plain in [
            stream::MOVE,
            stream::THERMOSTAT,
            stream::MARKOV,
            stream::SUPPLY,
            stream::PLACE,
            stream::VELOCITY,
        ] {
            assert!(seen.insert(plain));
        }
        for purpose in [stream::SPLIT_PLACE, stream::REACT, stream::MOTOR] {
            for index in 0..4096 {
                assert!(
                    seen.insert(stream::indexed(purpose, index)),
                    "purpose {purpose} index {index} collides"
                );
            }
        }
    }
}
