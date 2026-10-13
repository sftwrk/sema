//! B2: coupled-cell ODE networks (docs/PHYSICS.md "physics.network").
//!
//! `count` cells share one compiled right-hand side `f(t, y, p...)`
//! (`sema_kernel::RhsFn`); each cell has its own state row and parameter
//! row. Optional diffusive couplings add `-Σ_j k_ij (Y_i[s] - Y_j[s])` to one
//! state's derivative, with `k_ij = g_ij / C_i` in the network's time unit
//! (gap junctions: `C dV_i/dt = -I_ion - Σ g_ij (V_i - V_j)`).
//!
//! Every stage of the integrator is one parallel sweep over cells: a sweep
//! reads only the previous stage's (complete) buffers and writes disjoint
//! per-cell rows, and each cell's coupling sum runs over its neighbours in a
//! fixed (sorted) order. Results are therefore bit-identical for any thread
//! count and partition.

use std::sync::{Arc, Mutex};

use sema_kernel::RhsFn;

use crate::engine::Engine;
use crate::frame::{Channel, ChannelData, EngineKind, Event, Frame};
use crate::{PhysicsError, MIN_PARALLEL};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Explicit trapezoidal (Heun, RK2): two sweeps per step.
    Heun,
    /// Classical Runge–Kutta 4: four sweeps per step.
    Rk4,
}

impl Method {
    pub fn parse(name: &str) -> Result<Method, PhysicsError> {
        match name {
            "heun" => Ok(Method::Heun),
            "rk4" => Ok(Method::Rk4),
            other => Err(PhysicsError::value(format!(
                "network method must be \"heun\" or \"rk4\", got \"{other}\""
            ))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Method::Heun => "heun",
            Method::Rk4 => "rk4",
        }
    }
}

/// A derived per-cell output kernel `g(t, y, q...) -> [o1, ..., ok]` whose
/// parameters `q` are a subset of the network parameters, gathered by index.
#[derive(Clone)]
pub struct OutputKernel {
    pub f: RhsFn,
    pub names: Vec<String>,
    pub units: Vec<String>,
    /// For each output-kernel parameter, its index in the network parameters.
    pub param_index: Vec<usize>,
}

/// Everything a network is built from (all values already in the network's
/// unit system: `dt` in `time_unit`).
pub struct NetworkSpec {
    pub rhs: RhsFn,
    pub count: usize,
    pub state_names: Vec<String>,
    pub state_units: Vec<String>,
    /// Cell-major, `count × state_names.len()`.
    pub state: Vec<f64>,
    pub param_names: Vec<String>,
    /// Cell-major, `count × param_names.len()`.
    pub params: Vec<f64>,
    pub method: Method,
    pub dt: f64,
    pub time_unit: String,
    /// Seconds per `time_unit`.
    pub time_unit_seconds: f64,
    pub output: Option<OutputKernel>,
}

/// Immutable description shared with snapshots.
pub struct NetworkMeta {
    pub count: usize,
    pub state_names: Vec<String>,
    pub state_units: Vec<String>,
    pub param_names: Vec<String>,
    pub method: Method,
    pub dt: f64,
    pub time_unit: String,
    pub time_unit_seconds: f64,
    pub output: Option<OutputKernel>,
}

impl NetworkMeta {
    pub fn states(&self) -> usize {
        self.state_names.len()
    }
    pub fn param_count(&self) -> usize {
        self.param_names.len()
    }
    pub fn state_index(&self, name: &str) -> Option<usize> {
        self.state_names.iter().position(|n| n == name)
    }
    pub fn param_index(&self, name: &str) -> Option<usize> {
        self.param_names.iter().position(|n| n == name)
    }
    fn outputs(&self) -> usize {
        self.output.as_ref().map_or(0, |o| o.names.len())
    }
}

/// Diffusive coupling on one state, as a symmetric CSR adjacency.
struct Coupling {
    id: u64,
    state: usize,
    offsets: Vec<usize>,
    neighbour: Vec<u32>,
    /// `g_ij / C_i` in 1 / time_unit as installed (scale 1).
    base: Vec<f64>,
    /// `base · scale`: the coefficients the integrator reads.
    coef: Vec<f64>,
}

pub struct Network {
    meta: Arc<NetworkMeta>,
    rhs: RhsFn,
    y: Vec<f64>,
    params: Vec<f64>,
    couplings: Vec<Coupling>,
    /// Cap on parallel partitions (`None` = the pool's worker count).
    partitions: Option<usize>,
    steps: u64,
    // Stage scratch (k1..k4, two predictor buffers, stage outputs).
    k: [Vec<f64>; 4],
    tmp: [Vec<f64>; 2],
    o: [Vec<f64>; 4],
    out_integral: Vec<f64>,
}

/// The published half of a network's double buffer.
#[derive(Default)]
pub struct NetworkPublished {
    pub meta: Option<Arc<NetworkMeta>>,
    pub y: Vec<f64>,
    pub params: Vec<f64>,
    pub out_integral: Vec<f64>,
}

fn finite(name: &str, values: &[f64]) -> Result<(), PhysicsError> {
    match values.iter().position(|v| !v.is_finite()) {
        Some(i) => Err(PhysicsError::value(format!(
            "{name}[{i}] is not finite ({})",
            values[i]
        ))),
        None => Ok(()),
    }
}

impl Network {
    pub fn new(spec: NetworkSpec) -> Result<Network, PhysicsError> {
        let n = spec.count;
        let s = spec.state_names.len();
        let p = spec.param_names.len();
        if n == 0 {
            return Err(PhysicsError::value("network count must be at least 1"));
        }
        if s == 0 {
            return Err(PhysicsError::value(
                "a network needs at least one state (the right-hand side returns no derivatives)",
            ));
        }
        crate::check_size(
            "network count × (states + parameters)",
            n,
            s + p,
            crate::MAX_STATE_VALUES,
        )?;
        if spec.rhs.state_len() != s || spec.rhs.outputs() != s {
            return Err(PhysicsError::value(format!(
                "the right-hand side maps {} state(s) to {} derivative(s), but the network has {s} state(s)",
                spec.rhs.state_len(),
                spec.rhs.outputs()
            )));
        }
        if spec.rhs.param_count() != p {
            return Err(PhysicsError::value(format!(
                "the right-hand side takes {} parameter(s), the network supplies {p}",
                spec.rhs.param_count()
            )));
        }
        if spec.state.len() != n * s {
            return Err(PhysicsError::value(format!(
                "state has {} value(s), expected count × states = {}",
                spec.state.len(),
                n * s
            )));
        }
        if spec.params.len() != n * p {
            return Err(PhysicsError::value(format!(
                "params have {} value(s), expected count × parameters = {}",
                spec.params.len(),
                n * p
            )));
        }
        if spec.state_units.len() != s {
            return Err(PhysicsError::value("one state unit per state is required"));
        }
        if !(spec.dt.is_finite() && spec.dt > 0.0) {
            return Err(PhysicsError::value(format!(
                "dt must be finite and positive, got {}",
                spec.dt
            )));
        }
        if !(spec.time_unit_seconds.is_finite() && spec.time_unit_seconds > 0.0) {
            return Err(PhysicsError::value(
                "time unit scale must be finite and positive",
            ));
        }
        finite("state", &spec.state)?;
        finite("params", &spec.params)?;
        let outs = match &spec.output {
            Some(o) => {
                if o.f.state_len() != s {
                    return Err(PhysicsError::value(
                        "the output kernel must read the same state vector as the right-hand side",
                    ));
                }
                if o.f.outputs() != o.names.len() || o.units.len() != o.names.len() {
                    return Err(PhysicsError::value(format!(
                        "the output kernel returns {} value(s) but {} output name(s)/unit(s) were given",
                        o.f.outputs(),
                        o.names.len()
                    )));
                }
                if o.f.param_count() != o.param_index.len() || o.param_index.iter().any(|i| *i >= p)
                {
                    return Err(PhysicsError::value(
                        "output kernel parameter mapping is inconsistent",
                    ));
                }
                o.names.len()
            }
            None => 0,
        };
        let meta = Arc::new(NetworkMeta {
            count: n,
            state_names: spec.state_names,
            state_units: spec.state_units,
            param_names: spec.param_names,
            method: spec.method,
            dt: spec.dt,
            time_unit: spec.time_unit,
            time_unit_seconds: spec.time_unit_seconds,
            output: spec.output,
        });
        let stages = match spec.method {
            Method::Heun => 2,
            Method::Rk4 => 4,
        };
        let buf = |len: usize, used: bool| if used { vec![0.0; len] } else { Vec::new() };
        Ok(Network {
            rhs: spec.rhs,
            y: spec.state,
            params: spec.params,
            couplings: Vec::new(),
            partitions: None,
            steps: 0,
            k: std::array::from_fn(|i| buf(n * s, i < stages)),
            tmp: std::array::from_fn(|i| buf(n * s, i == 0 || stages == 4)),
            o: std::array::from_fn(|i| buf(n * outs, i < stages)),
            out_integral: vec![0.0; n * outs],
            meta,
        })
    }

    pub fn meta(&self) -> &Arc<NetworkMeta> {
        &self.meta
    }

    pub fn state(&self) -> &[f64] {
        &self.y
    }

    pub fn params(&self) -> &[f64] {
        &self.params
    }

    pub fn output_integrals(&self) -> &[f64] {
        &self.out_integral
    }

    /// Validate a coupling without installing it (for synchronous errors
    /// before a command is queued).
    pub fn check_coupling(
        meta: &NetworkMeta,
        state: usize,
        edges: &[(u32, u32)],
        conductance: &[f64],
        capacitance: &[f64],
    ) -> Result<(), PhysicsError> {
        let n = meta.count;
        if state >= meta.states() {
            return Err(PhysicsError::value(format!(
                "coupling state index {state} is out of range (the network has {} states)",
                meta.states()
            )));
        }
        if conductance.len() != 1 && conductance.len() != edges.len() {
            return Err(PhysicsError::value(format!(
                "conductance must be one value or one per edge ({} edges), got {}",
                edges.len(),
                conductance.len()
            )));
        }
        if capacitance.len() != 1 && capacitance.len() != n {
            return Err(PhysicsError::value(format!(
                "capacitance must be one value or one per cell ({n}), got {}",
                capacitance.len()
            )));
        }
        for (k, (i, j)) in edges.iter().enumerate() {
            if *i as usize >= n || *j as usize >= n {
                return Err(PhysicsError::value(format!(
                    "edge {k} ({i}, {j}) names a cell outside 0..{n}"
                )));
            }
            if i == j {
                return Err(PhysicsError::value(format!(
                    "edge {k} couples cell {i} to itself"
                )));
            }
        }
        if let Some(g) = conductance.iter().find(|g| !(g.is_finite() && **g >= 0.0)) {
            return Err(PhysicsError::value(format!(
                "conductance must be finite and non-negative, got {g}"
            )));
        }
        if let Some(c) = capacitance.iter().find(|c| !(c.is_finite() && **c > 0.0)) {
            return Err(PhysicsError::value(format!(
                "capacitance must be finite and positive, got {c}"
            )));
        }
        Ok(())
    }

    /// Install a symmetric diffusive coupling on `state`, named `id` for
    /// [`Network::set_coupling_scale`]. `conductance` and `capacitance` are SI
    /// (S, F) — one value or one per edge / per cell. Each undirected edge
    /// `(i, j)` adds `g/C_i (Y_j - Y_i)` to cell i and `g/C_j (Y_i - Y_j)` to
    /// cell j.
    pub fn couple(
        &mut self,
        id: u64,
        state: usize,
        edges: &[(u32, u32)],
        conductance: &[f64],
        capacitance: &[f64],
    ) -> Result<(), PhysicsError> {
        Network::check_coupling(&self.meta, state, edges, conductance, capacitance)?;
        if self.couplings.iter().any(|c| c.id == id) {
            return Err(PhysicsError::value(format!(
                "network already has coupling {id}"
            )));
        }
        let n = self.meta.count;
        let tu = self.meta.time_unit_seconds;
        let g = |k: usize| conductance[if conductance.len() == 1 { 0 } else { k }];
        let c = |i: usize| capacitance[if capacitance.len() == 1 { 0 } else { i }];
        let mut rows: Vec<Vec<(u32, f64)>> = vec![Vec::new(); n];
        for (k, (i, j)) in edges.iter().enumerate() {
            let (i, j) = (*i as usize, *j as usize);
            rows[i].push((j as u32, g(k) / c(i) * tu));
            rows[j].push((i as u32, g(k) / c(j) * tu));
        }
        let mut offsets = Vec::with_capacity(n + 1);
        let mut neighbour = Vec::with_capacity(edges.len() * 2);
        let mut base = Vec::with_capacity(edges.len() * 2);
        offsets.push(0);
        for mut row in rows {
            row.sort_by_key(|(j, _)| *j); // stable: duplicate edges keep input order
            for (j, k) in row {
                neighbour.push(j);
                base.push(k);
            }
            offsets.push(neighbour.len());
        }
        self.couplings.push(Coupling {
            id,
            state,
            offsets,
            neighbour,
            coef: base.clone(),
            base,
        });
        Ok(())
    }

    /// Scale every conductance of coupling `id` by `scale` relative to its
    /// installed values (e.g. a gap-junction uncoupler at 0.3). Idempotent:
    /// the scale is absolute, not cumulative.
    pub fn set_coupling_scale(&mut self, id: u64, scale: f64) -> Result<(), PhysicsError> {
        if !(scale.is_finite() && scale >= 0.0) {
            return Err(PhysicsError::value(format!(
                "coupling scale must be finite and non-negative, got {scale}"
            )));
        }
        let coupling = self
            .couplings
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| PhysicsError::value(format!("network has no coupling {id}")))?;
        for (coef, base) in coupling.coef.iter_mut().zip(&coupling.base) {
            *coef = base * scale;
        }
        Ok(())
    }

    /// Replace one parameter for every cell (`values.len() == 1`) or per cell.
    pub fn set_param(&mut self, index: usize, values: &[f64]) -> Result<(), PhysicsError> {
        let n = self.meta.count;
        let p = self.meta.param_count();
        if index >= p {
            return Err(PhysicsError::value(format!(
                "parameter index {index} out of range"
            )));
        }
        if values.len() != 1 && values.len() != n {
            return Err(PhysicsError::value(format!(
                "expected one value or one per cell ({n}), got {}",
                values.len()
            )));
        }
        finite(&self.meta.param_names[index], values)?;
        for i in 0..n {
            self.params[i * p + index] = values[if values.len() == 1 { 0 } else { i }];
        }
        Ok(())
    }

    /// Replace one state for every cell or per cell.
    pub fn set_state(&mut self, index: usize, values: &[f64]) -> Result<(), PhysicsError> {
        let n = self.meta.count;
        let s = self.meta.states();
        if index >= s {
            return Err(PhysicsError::value(format!(
                "state index {index} out of range"
            )));
        }
        if values.len() != 1 && values.len() != n {
            return Err(PhysicsError::value(format!(
                "expected one value or one per cell ({n}), got {}",
                values.len()
            )));
        }
        finite(&self.meta.state_names[index], values)?;
        for i in 0..n {
            self.y[i * s + index] = values[if values.len() == 1 { 0 } else { i }];
        }
        Ok(())
    }

    /// Cap the parallel partitions (`None` = all pool workers). Results are
    /// identical for every value; this exists for tests and for sharing the
    /// machine with other engines.
    pub fn set_partitions(&mut self, parts: Option<usize>) {
        self.partitions = parts.map(|p| p.max(1));
    }

    fn one_step(&mut self) {
        let meta = Arc::clone(&self.meta);
        let n = (meta.count, self.partitions);
        let s = meta.states();
        let p = meta.param_count();
        let no = meta.outputs();
        let dt = meta.dt;
        let t = self.steps as f64 * dt;
        let ctx = StageCtx {
            rhs: &self.rhs,
            output: meta.output.as_ref(),
            params: &self.params,
            couplings: &self.couplings,
            s,
            p,
            no,
        };
        let [k1, k2, k3, k4] = &mut self.k;
        let [ta, tb] = &mut self.tmp;
        let [o1, o2, o3, o4] = &mut self.o;
        let y = &mut self.y;
        let oi = &mut self.out_integral;
        match meta.method {
            Method::Heun => {
                // k1 = F(t, y); ta = y + dt k1
                let yr = &y[..];
                par_cells(
                    n,
                    [s, s, no],
                    [&mut k1[..], &mut ta[..], &mut o1[..]],
                    |i0, [kc, tc, oc]| {
                        for c in 0..kc.len() / s {
                            let i = i0 + c;
                            ctx.eval(
                                t,
                                yr,
                                i,
                                &mut kc[c * s..(c + 1) * s],
                                &mut oc[c * no..(c + 1) * no],
                            );
                            for j in 0..s {
                                tc[c * s + j] = yr[i * s + j] + dt * kc[c * s + j];
                            }
                        }
                    },
                );
                // k2 = F(t + dt, ta); y += dt/2 (k1 + k2)
                let (k1r, tar, o1r) = (&k1[..], &ta[..], &o1[..]);
                par_cells(
                    n,
                    [s, s, no, no],
                    [&mut k2[..], &mut y[..], &mut o2[..], &mut oi[..]],
                    |i0, [kc, yc, oc, ic]| {
                        for c in 0..kc.len() / s {
                            let i = i0 + c;
                            let k = &mut kc[c * s..(c + 1) * s];
                            ctx.eval(t + dt, tar, i, k, &mut oc[c * no..(c + 1) * no]);
                            for j in 0..s {
                                yc[c * s + j] += 0.5 * dt * (k1r[i * s + j] + k[j]);
                            }
                            for j in 0..no {
                                ic[c * no + j] += 0.5 * dt * (o1r[i * no + j] + oc[c * no + j]);
                            }
                        }
                    },
                );
            }
            Method::Rk4 => {
                let h = 0.5 * dt;
                let yr = &y[..];
                // k1 = F(t, y); ta = y + h k1
                par_cells(
                    n,
                    [s, s, no],
                    [&mut k1[..], &mut ta[..], &mut o1[..]],
                    |i0, [kc, tc, oc]| {
                        for c in 0..kc.len() / s {
                            let i = i0 + c;
                            ctx.eval(
                                t,
                                yr,
                                i,
                                &mut kc[c * s..(c + 1) * s],
                                &mut oc[c * no..(c + 1) * no],
                            );
                            for j in 0..s {
                                tc[c * s + j] = yr[i * s + j] + h * kc[c * s + j];
                            }
                        }
                    },
                );
                // k2 = F(t + h, ta); tb = y + h k2
                let tar = &ta[..];
                par_cells(
                    n,
                    [s, s, no],
                    [&mut k2[..], &mut tb[..], &mut o2[..]],
                    |i0, [kc, tc, oc]| {
                        for c in 0..kc.len() / s {
                            let i = i0 + c;
                            ctx.eval(
                                t + h,
                                tar,
                                i,
                                &mut kc[c * s..(c + 1) * s],
                                &mut oc[c * no..(c + 1) * no],
                            );
                            for j in 0..s {
                                tc[c * s + j] = yr[i * s + j] + h * kc[c * s + j];
                            }
                        }
                    },
                );
                // k3 = F(t + h, tb); ta = y + dt k3
                let tbr = &tb[..];
                par_cells(
                    n,
                    [s, s, no],
                    [&mut k3[..], &mut ta[..], &mut o3[..]],
                    |i0, [kc, tc, oc]| {
                        for c in 0..kc.len() / s {
                            let i = i0 + c;
                            ctx.eval(
                                t + h,
                                tbr,
                                i,
                                &mut kc[c * s..(c + 1) * s],
                                &mut oc[c * no..(c + 1) * no],
                            );
                            for j in 0..s {
                                tc[c * s + j] = yr[i * s + j] + dt * kc[c * s + j];
                            }
                        }
                    },
                );
                // k4 = F(t + dt, ta); y += dt/6 (k1 + 2k2 + 2k3 + k4)
                let (k1r, k2r, k3r, tar) = (&k1[..], &k2[..], &k3[..], &ta[..]);
                let (o1r, o2r, o3r) = (&o1[..], &o2[..], &o3[..]);
                let sixth = dt / 6.0;
                par_cells(
                    n,
                    [s, s, no, no],
                    [&mut k4[..], &mut y[..], &mut o4[..], &mut oi[..]],
                    |i0, [kc, yc, oc, ic]| {
                        for c in 0..kc.len() / s {
                            let i = i0 + c;
                            ctx.eval(
                                t + dt,
                                tar,
                                i,
                                &mut kc[c * s..(c + 1) * s],
                                &mut oc[c * no..(c + 1) * no],
                            );
                            for j in 0..s {
                                let g = i * s + j;
                                yc[c * s + j] +=
                                    sixth * (k1r[g] + 2.0 * k2r[g] + 2.0 * k3r[g] + kc[c * s + j]);
                            }
                            for j in 0..no {
                                let g = i * no + j;
                                ic[c * no + j] +=
                                    sixth * (o1r[g] + 2.0 * o2r[g] + 2.0 * o3r[g] + oc[c * no + j]);
                            }
                        }
                    },
                );
            }
        }
        self.steps += 1;
    }
}

struct StageCtx<'a> {
    rhs: &'a RhsFn,
    output: Option<&'a OutputKernel>,
    params: &'a [f64],
    couplings: &'a [Coupling],
    s: usize,
    p: usize,
    no: usize,
}

impl StageCtx<'_> {
    /// `k = F(t, Y)_i` (kernel + couplings) and the outputs `g(t, Y_i)`.
    #[inline]
    fn eval(&self, t: f64, ys: &[f64], i: usize, k: &mut [f64], out: &mut [f64]) {
        let s = self.s;
        let yi = &ys[i * s..(i + 1) * s];
        let pi = &self.params[i * self.p..(i + 1) * self.p];
        self.rhs.call(t, yi, pi, k);
        for c in self.couplings {
            let v = yi[c.state];
            let mut sum = 0.0;
            for e in c.offsets[i]..c.offsets[i + 1] {
                sum += c.coef[e] * (v - ys[c.neighbour[e] as usize * s + c.state]);
            }
            k[c.state] -= sum;
        }
        if let Some(o) = self.output {
            debug_assert_eq!(out.len(), self.no);
            eval_output(o, t, yi, pi, out);
        }
    }
}

fn eval_output(o: &OutputKernel, t: f64, yi: &[f64], pi: &[f64], out: &mut [f64]) {
    let mut q = [0.0f64; 32];
    let mut heap = Vec::new();
    let q: &mut [f64] = if o.param_index.len() <= q.len() {
        &mut q[..o.param_index.len()]
    } else {
        heap.resize(o.param_index.len(), 0.0);
        &mut heap
    };
    for (slot, index) in q.iter_mut().zip(&o.param_index) {
        *slot = pi[*index];
    }
    o.f.call(t, yi, q, out);
}

/// Run `f(first_cell, [chunk of each buffer])` over contiguous cell chunks,
/// over the persistent lock-step pool ([`crate::pool::POOL`]) once the
/// population is large enough. Buffer `w` holds `strides[w]` values per
/// cell (a zero stride gives empty chunks). Each partition is a fixed
/// contiguous cell range, so results never depend on the worker count.
fn par_cells<const W: usize, F>(
    cells: (usize, Option<usize>),
    strides: [usize; W],
    bufs: [&mut [f64]; W],
    f: F,
) where
    F: Fn(usize, [&mut [f64]; W]) + Sync + Send,
{
    let (n, cap) = cells;
    let pool = &*crate::pool::POOL;
    // Every partition carries at least MIN_PARALLEL cells. A lock-step sweep
    // is a barrier across the whole pool, so thinner partitions (e.g. 4 × 16
    // cells of a 64-cell cluster) spend far longer synchronizing than
    // computing: measured 46.6 s sequential vs 831 s on the default pool.
    let parts_n = pool
        .workers()
        .min(cap.unwrap_or(usize::MAX))
        .min(n / MIN_PARALLEL)
        .max(1);
    let cs = n.div_ceil(parts_n);
    let chunks_n = n.div_ceil(cs);
    let mut w = 0;
    let mut iters = bufs.map(|b| {
        let size = (cs * strides[w]).max(1);
        w += 1;
        b.chunks_mut(size)
    });
    let mut chunks: Vec<Mutex<Option<(usize, [&mut [f64]; W])>>> = Vec::with_capacity(chunks_n);
    for c in 0..chunks_n {
        let parts = std::array::from_fn(|w| iters[w].next().unwrap_or_default());
        chunks.push(Mutex::new(Some((c * cs, parts))));
    }
    let run = |k: usize| {
        let taken = chunks
            .get(k)
            .and_then(|slot| slot.lock().unwrap_or_else(|p| p.into_inner()).take());
        if let Some((i0, parts)) = taken {
            f(i0, parts);
        }
    };
    if chunks_n == 1 {
        run(0);
    } else {
        pool.run(&run);
    }
}

impl Engine for Network {
    type Published = NetworkPublished;
    const KIND: EngineKind = EngineKind::Network;

    fn dt(&self) -> f64 {
        self.meta.dt * self.meta.time_unit_seconds
    }

    fn time(&self) -> f64 {
        self.steps as f64 * self.meta.dt * self.meta.time_unit_seconds
    }

    fn steps(&self) -> u64 {
        self.steps
    }

    fn step(&mut self, n: u64) {
        for _ in 0..n {
            self.one_step();
        }
    }

    fn publish(&self, into: &mut NetworkPublished) {
        into.meta = Some(Arc::clone(&self.meta));
        into.y.clear();
        into.y.extend_from_slice(&self.y);
        into.params.clear();
        into.params.extend_from_slice(&self.params);
        into.out_integral.clear();
        into.out_integral.extend_from_slice(&self.out_integral);
    }

    fn observe(&self) -> Vec<(String, f64)> {
        let m = &self.meta;
        let (n, s) = (m.count, m.states());
        let mut out = vec![
            ("cells".to_string(), n as f64),
            ("states".to_string(), s as f64),
            ("dt".to_string(), self.dt()),
            ("couplings".to_string(), self.couplings.len() as f64),
            (
                "threads".to_string(),
                self.partitions
                    .unwrap_or(crate::pool::POOL.workers())
                    .min(crate::pool::POOL.workers()) as f64,
            ),
        ];
        for (j, name) in m.state_names.iter().enumerate() {
            let sum: f64 = (0..n).map(|i| self.y[i * s + j]).sum();
            out.push((format!("mean.{name}"), sum / n as f64));
        }
        if let Some(o) = &m.output {
            let no = o.names.len();
            for (j, name) in o.names.iter().enumerate() {
                let sum: f64 = (0..n).map(|i| self.out_integral[i * no + j]).sum();
                out.push((format!("total.{name}_integral"), sum));
            }
        }
        out
    }
}

/// One named per-cell channel of a published network: values (f64) + unit.
pub fn channel_values(
    p: &NetworkPublished,
    t_unit: f64,
    name: &str,
) -> Result<(Vec<f64>, String), PhysicsError> {
    let m = p
        .meta
        .as_ref()
        .ok_or_else(|| PhysicsError::state("network has not published a state"))?;
    let (n, s, np) = (m.count, m.states(), m.param_count());
    if name == "id" {
        return Ok(((0..n).map(|i| i as f64).collect(), String::new()));
    }
    if let Some(j) = m.state_index(name) {
        return Ok((
            (0..n).map(|i| p.y[i * s + j]).collect(),
            m.state_units[j].clone(),
        ));
    }
    if let Some(j) = m.param_index(name) {
        return Ok((
            (0..n).map(|i| p.params[i * np + j]).collect(),
            String::new(),
        ));
    }
    if let Some(o) = &m.output {
        let no = o.names.len();
        if let Some(j) = o.names.iter().position(|x| x == name) {
            let mut out = vec![0.0; no];
            let mut values = Vec::with_capacity(n);
            for i in 0..n {
                eval_output(
                    o,
                    t_unit,
                    &p.y[i * s..(i + 1) * s],
                    &p.params[i * np..(i + 1) * np],
                    &mut out,
                );
                values.push(out[j]);
            }
            return Ok((values, o.units[j].clone()));
        }
        if let Some(j) = name
            .strip_suffix("_integral")
            .and_then(|base| o.names.iter().position(|x| x == base))
        {
            let unit = if o.units[j].is_empty() {
                m.time_unit.clone()
            } else {
                format!("{}*{}", o.units[j], m.time_unit)
            };
            return Ok(((0..n).map(|i| p.out_integral[i * no + j]).collect(), unit));
        }
    }
    let mut known: Vec<String> = m.state_names.clone();
    known.extend(m.param_names.iter().cloned());
    if let Some(o) = &m.output {
        for name in &o.names {
            known.push(name.clone());
            known.push(format!("{name}_integral"));
        }
    }
    known.push("id".into());
    Err(PhysicsError::value(format!(
        "network has no channel `{name}`; channels: {}",
        known.join(", ")
    )))
}

/// Encode a network snapshot frame. `channels` empty = every state.
pub fn frame(
    published: &crate::engine::Published<NetworkPublished>,
    channels: &[String],
    frame_id: u32,
    dt_keyframe: f64,
    events: Vec<Event>,
) -> Result<Frame, PhysicsError> {
    let p = &published.data;
    let m = p
        .meta
        .as_ref()
        .ok_or_else(|| PhysicsError::state("network has not published a state"))?;
    let t_unit = published.step as f64 * m.dt;
    let names: Vec<String> = if channels.is_empty() {
        m.state_names.clone()
    } else {
        channels.to_vec()
    };
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        let shape = vec![m.count as u32];
        let channel = if name == "id" {
            Channel {
                name,
                unit: String::new(),
                shape,
                data: ChannelData::U32((0..m.count as u32).collect()),
            }
        } else {
            let (values, unit) = channel_values(p, t_unit, &name)?;
            Channel {
                name,
                unit,
                shape,
                data: ChannelData::F32(values.iter().map(|v| *v as f32).collect()),
            }
        };
        out.push(channel);
    }
    Ok(Frame {
        kind: EngineKind::Network,
        frame_id,
        step: published.step,
        t: published.time,
        dt_keyframe,
        count: m.count as u32,
        meta: vec![
            ("dt".into(), m.dt * m.time_unit_seconds),
            ("time_unit_seconds".into(), m.time_unit_seconds),
            ("states".into(), m.states() as f64),
        ],
        channels: out,
        events,
        schema_hash: 0,
    })
}
