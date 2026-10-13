//! B3: explicit FTCS diffusion on a 3-D voxel grid (docs/PHYSICS.md
//! "physics.field").
//!
//! Concentrations are SI (mol/m³ = mM) at voxel centres; voxel `(i, j, k)`
//! has its centre at `origin + (i + ½, j + ½, k + ½)·dx` and flat index
//! `(i·ny + j)·nz + k`. The domain boundary is closed (zero flux): the
//! 7-point Laplacian only sums over neighbours that exist, so the update is
//! a flux form that conserves `Σ c·V` exactly up to rounding. Explicit FTCS is
//! stable for `dt ≤ dx²/(6D)`; a larger `dt` is a `StabilityError`.
//!
//! Per step and species: diffusion (parallel over x-slabs, each voxel reads
//! the previous field only), then sources in insertion order, then Dirichlet
//! voxels reset to their value. Totals are sequential fixed-order sums, so the
//! field is bit-identical for any thread count.

use std::sync::Arc;

use rayon::prelude::*;

use crate::engine::Engine;
use crate::frame::{Channel, ChannelData, EngineKind, Event, Frame};
use crate::{PhysicsError, MIN_PARALLEL};

pub struct FieldSpec {
    pub shape: [usize; 3],
    /// Voxel edge, metres.
    pub spacing: f64,
    /// Corner of voxel (0, 0, 0), metres.
    pub origin: [f64; 3],
    /// `(name, D in m²/s)`.
    pub species: Vec<(String, f64)>,
    /// Uniform initial concentration per species, mol/m³.
    pub initial: Vec<f64>,
    /// Step, seconds.
    pub dt: f64,
}

pub struct FieldMeta {
    pub shape: [usize; 3],
    pub spacing: f64,
    pub origin: [f64; 3],
    pub species: Vec<String>,
    pub diffusion: Vec<f64>,
    pub dt: f64,
}

impl FieldMeta {
    pub fn voxels(&self) -> usize {
        self.shape[0] * self.shape[1] * self.shape[2]
    }
    pub fn voxel_volume(&self) -> f64 {
        self.spacing * self.spacing * self.spacing
    }
    pub fn species_index(&self, name: &str) -> Result<usize, PhysicsError> {
        self.species.iter().position(|s| s == name).ok_or_else(|| {
            PhysicsError::value(format!(
                "field has no species `{name}`; species: {}",
                self.species.join(", ")
            ))
        })
    }
    pub fn index(&self, i: usize, j: usize, k: usize) -> usize {
        (i * self.shape[1] + j) * self.shape[2] + k
    }
    /// The voxel containing a point (metres), or an error outside the box.
    pub fn voxel_at(&self, point: [f64; 3]) -> Result<usize, PhysicsError> {
        let mut ijk = [0usize; 3];
        for a in 0..3 {
            let u = (point[a] - self.origin[a]) / self.spacing;
            if !(u >= 0.0 && u < self.shape[a] as f64) {
                return Err(PhysicsError::value(format!(
                    "point {point:?} m lies outside the field box"
                )));
            }
            ijk[a] = u as usize;
        }
        Ok(self.index(ijk[0], ijk[1], ijk[2]))
    }
}

struct Dirichlet {
    id: u64,
    species: usize,
    voxels: Vec<u32>,
    value: f64,
}

struct Source {
    id: u64,
    species: usize,
    voxels: Vec<u32>,
    /// mol/s, spread evenly over `voxels`; negative = sink.
    rate: f64,
    /// Finite mol inventory, added once at the next field step (never a held rate).
    pending_amount: f64,
}

pub struct Field {
    meta: Arc<FieldMeta>,
    c: Vec<Vec<f64>>,
    next: Vec<f64>,
    dirichlet: Vec<Dirichlet>,
    sources: Vec<Source>,
    steps: u64,
    initial_amount: Vec<f64>,
    added: Vec<f64>,
    exchanged: Vec<f64>,
}

#[derive(Default)]
pub struct FieldPublished {
    pub meta: Option<Arc<FieldMeta>>,
    pub c: Vec<Vec<f64>>,
    pub mask: Vec<u8>,
}

impl Field {
    pub fn new(spec: FieldSpec) -> Result<Field, PhysicsError> {
        let [nx, ny, nz] = spec.shape;
        if nx == 0 || ny == 0 || nz == 0 {
            return Err(PhysicsError::value(format!(
                "field shape {:?} must be positive on every axis",
                spec.shape
            )));
        }
        let voxels = nx
            .checked_mul(ny)
            .and_then(|v| v.checked_mul(nz))
            .filter(|v| *v <= u32::MAX as usize)
            .ok_or_else(|| PhysicsError::value("field has too many voxels"))?;
        // Each species holds one buffer, plus the shared `next` buffer.
        crate::check_size(
            "field voxels × (species + 1)",
            voxels,
            spec.species.len() + 1,
            crate::MAX_STATE_VALUES,
        )?;
        if !(spec.spacing.is_finite() && spec.spacing > 0.0) {
            return Err(PhysicsError::value(
                "field spacing must be finite and positive",
            ));
        }
        if !(spec.dt.is_finite() && spec.dt > 0.0) {
            return Err(PhysicsError::value("field dt must be finite and positive"));
        }
        if spec.species.is_empty() {
            return Err(PhysicsError::value("a field needs at least one species"));
        }
        if spec.initial.len() != spec.species.len() {
            return Err(PhysicsError::value(
                "one initial concentration per species is required",
            ));
        }
        for (name, d) in &spec.species {
            if !(d.is_finite() && *d >= 0.0) {
                return Err(PhysicsError::value(format!(
                    "diffusion coefficient of `{name}` must be finite and non-negative"
                )));
            }
            let limit = spec.spacing * spec.spacing / (6.0 * d);
            if spec.dt > limit {
                return Err(PhysicsError::stability(format!(
                    "explicit FTCS is unstable for `{name}`: dt = {:e} s exceeds dx²/(6D) = {:e} s (dx = {:e} m, D = {:e} m²/s)",
                    spec.dt, limit, spec.spacing, d
                )));
            }
        }
        let volume = spec.spacing.powi(3);
        let c: Vec<Vec<f64>> = spec.initial.iter().map(|c0| vec![*c0; voxels]).collect();
        let initial_amount = c.iter().map(|v| v.iter().sum::<f64>() * volume).collect();
        let n_species = spec.species.len();
        Ok(Field {
            meta: Arc::new(FieldMeta {
                shape: spec.shape,
                spacing: spec.spacing,
                origin: spec.origin,
                species: spec.species.iter().map(|(n, _)| n.clone()).collect(),
                diffusion: spec.species.iter().map(|(_, d)| *d).collect(),
                dt: spec.dt,
            }),
            c,
            next: vec![0.0; voxels],
            dirichlet: Vec::new(),
            sources: Vec::new(),
            steps: 0,
            initial_amount,
            added: vec![0.0; n_species],
            exchanged: vec![0.0; n_species],
        })
    }

    pub fn meta(&self) -> &Arc<FieldMeta> {
        &self.meta
    }

    pub fn concentration(&self, species: usize) -> &[f64] {
        &self.c[species]
    }

    /// Overwrite a species' concentrations (mol/m³), e.g. an initial profile.
    /// The change is booked as Dirichlet-style exchange so the conservation
    /// residual stays meaningful.
    pub fn set_concentration(
        &mut self,
        species: usize,
        values: &[f64],
    ) -> Result<(), PhysicsError> {
        if values.len() != self.meta.voxels() {
            return Err(PhysicsError::value(format!(
                "expected {} voxel values, got {}",
                self.meta.voxels(),
                values.len()
            )));
        }
        let before = self.amount(species);
        self.c[species].copy_from_slice(values);
        self.exchanged[species] += self.amount(species) - before;
        Ok(())
    }

    /// Hold `voxels` of `species` at `value` (mol/m³) after every step;
    /// applied immediately as well. `id` names the region for
    /// [`Field::set_dirichlet_value`].
    pub fn add_dirichlet(
        &mut self,
        id: u64,
        species: usize,
        voxels: Vec<u32>,
        value: f64,
    ) -> Result<(), PhysicsError> {
        self.check_voxels(&voxels)?;
        if !value.is_finite() {
            return Err(PhysicsError::value("Dirichlet value must be finite"));
        }
        self.hold(species, &voxels, value);
        self.dirichlet.push(Dirichlet {
            id,
            species,
            voxels,
            value,
        });
        Ok(())
    }

    /// Change the held value of an existing Dirichlet region (e.g. a
    /// capillary boundary following plasma concentration). Applied
    /// immediately; the jump is booked as Dirichlet exchange.
    pub fn set_dirichlet_value(&mut self, id: u64, value: f64) -> Result<(), PhysicsError> {
        if !value.is_finite() {
            return Err(PhysicsError::value("Dirichlet value must be finite"));
        }
        let index = self
            .dirichlet
            .iter()
            .position(|d| d.id == id)
            .ok_or_else(|| PhysicsError::value(format!("field has no Dirichlet region {id}")))?;
        let (species, voxels) = (
            self.dirichlet[index].species,
            std::mem::take(&mut self.dirichlet[index].voxels),
        );
        self.hold(species, &voxels, value);
        self.dirichlet[index].voxels = voxels;
        self.dirichlet[index].value = value;
        Ok(())
    }

    /// Set `voxels` of `species` to `value`, booking the change as exchange.
    fn hold(&mut self, species: usize, voxels: &[u32], value: f64) {
        let v = self.meta.voxel_volume();
        for x in voxels {
            let slot = &mut self.c[species][*x as usize];
            self.exchanged[species] += (value - *slot) * v;
            *slot = value;
        }
    }

    pub fn check_voxels(&self, voxels: &[u32]) -> Result<(), PhysicsError> {
        check_voxels(&self.meta, voxels)
    }

    /// Add a source (mol/s, negative = sink) spread evenly over `voxels`.
    pub fn add_source(
        &mut self,
        id: u64,
        species: usize,
        voxels: Vec<u32>,
        rate: f64,
    ) -> Result<(), PhysicsError> {
        self.check_voxels(&voxels)?;
        if voxels.is_empty() {
            return Err(PhysicsError::value("a source needs at least one voxel"));
        }
        if !rate.is_finite() {
            return Err(PhysicsError::value("source rate must be finite"));
        }
        self.sources.push(Source {
            id,
            species,
            voxels,
            rate,
            pending_amount: 0.0,
        });
        Ok(())
    }

    pub fn set_source_rate(&mut self, id: u64, rate: f64) -> Result<(), PhysicsError> {
        let source = self
            .sources
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| PhysicsError::value(format!("field has no source {id}")))?;
        source.rate = rate;
        Ok(())
    }

    /// Add a finite non-negative inventory to an existing source, without creating
    /// a source or a delayed reset. Repeated credits before stepping are additive.
    pub fn add_source_amount(&mut self, id: u64, amount: f64) -> Result<(), PhysicsError> {
        if !(amount.is_finite() && amount >= 0.0) {
            return Err(PhysicsError::value(
                "source amount must be finite and non-negative",
            ));
        }
        let source = self
            .sources
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| PhysicsError::value(format!("field has no source {id}")))?;
        let total = source.pending_amount + amount;
        if !total.is_finite() {
            return Err(PhysicsError::value("pending source amount overflow"));
        }
        source.pending_amount = total;
        Ok(())
    }

    /// Total amount of a species, mol (sequential fixed-order sum).
    pub fn amount(&self, species: usize) -> f64 {
        self.c[species].iter().sum::<f64>() * self.meta.voxel_volume()
    }

    /// `amount − initial − Σ sources − Σ Dirichlet exchange` (mol): zero up
    /// to rounding for a correct conservative scheme.
    pub fn residual(&self, species: usize) -> f64 {
        self.amount(species)
            - self.initial_amount[species]
            - self.added[species]
            - self.exchanged[species]
    }

    fn one_step(&mut self) {
        let meta = Arc::clone(&self.meta);
        let [nx, ny, nz] = meta.shape;
        let slab = ny * nz;
        let inv_dx2 = 1.0 / (meta.spacing * meta.spacing);
        let volume = meta.voxel_volume();
        for sp in 0..self.c.len() {
            let a = meta.diffusion[sp] * meta.dt * inv_dx2;
            let c = &self.c[sp];
            let update = |i: usize, out: &mut [f64]| {
                for j in 0..ny {
                    for k in 0..nz {
                        let idx = (i * ny + j) * nz + k;
                        let v = c[idx];
                        let mut lap = 0.0;
                        if i > 0 {
                            lap += c[idx - slab] - v;
                        }
                        if i + 1 < nx {
                            lap += c[idx + slab] - v;
                        }
                        if j > 0 {
                            lap += c[idx - nz] - v;
                        }
                        if j + 1 < ny {
                            lap += c[idx + nz] - v;
                        }
                        if k > 0 {
                            lap += c[idx - 1] - v;
                        }
                        if k + 1 < nz {
                            lap += c[idx + 1] - v;
                        }
                        out[j * nz + k] = v + a * lap;
                    }
                }
            };
            if nx * slab < MIN_PARALLEL * 64 {
                self.next
                    .chunks_mut(slab)
                    .enumerate()
                    .for_each(|(i, out)| update(i, out));
            } else {
                self.next
                    .par_chunks_mut(slab)
                    .enumerate()
                    .for_each(|(i, out)| update(i, out));
            }
            for s in self.sources.iter_mut().filter(|s| s.species == sp) {
                let amount = s.rate * meta.dt + s.pending_amount;
                s.pending_amount = 0.0;
                let dc = amount / (s.voxels.len() as f64 * volume);
                for v in &s.voxels {
                    self.next[*v as usize] += dc;
                }
                self.added[sp] += amount;
            }
            for d in self.dirichlet.iter().filter(|d| d.species == sp) {
                for v in &d.voxels {
                    let slot = &mut self.next[*v as usize];
                    self.exchanged[sp] += (d.value - *slot) * volume;
                    *slot = d.value;
                }
            }
            std::mem::swap(&mut self.c[sp], &mut self.next);
        }
        self.steps += 1;
    }
}

pub fn check_voxels(meta: &FieldMeta, voxels: &[u32]) -> Result<(), PhysicsError> {
    let n = meta.voxels();
    match voxels.iter().find(|v| **v as usize >= n) {
        Some(v) => Err(PhysicsError::value(format!(
            "voxel index {v} is outside the field ({n} voxels)"
        ))),
        None => Ok(()),
    }
}

impl Engine for Field {
    type Published = FieldPublished;
    const KIND: EngineKind = EngineKind::Field;

    fn dt(&self) -> f64 {
        self.meta.dt
    }

    fn time(&self) -> f64 {
        self.steps as f64 * self.meta.dt
    }

    fn steps(&self) -> u64 {
        self.steps
    }

    fn step(&mut self, n: u64) {
        for _ in 0..n {
            self.one_step();
        }
    }

    fn publish(&self, into: &mut FieldPublished) {
        into.meta = Some(Arc::clone(&self.meta));
        into.c.resize_with(self.c.len(), Vec::new);
        for (dst, src) in into.c.iter_mut().zip(&self.c) {
            dst.clear();
            dst.extend_from_slice(src);
        }
        into.mask.clear();
        into.mask.resize(self.meta.voxels(), 0);
        for d in &self.dirichlet {
            for v in &d.voxels {
                into.mask[*v as usize] = 1;
            }
        }
    }

    fn observe(&self) -> Vec<(String, f64)> {
        let mut out = vec![
            ("voxels".to_string(), self.meta.voxels() as f64),
            ("dt".to_string(), self.meta.dt),
            ("sources".to_string(), self.sources.len() as f64),
            ("dirichlet_regions".to_string(), self.dirichlet.len() as f64),
            ("threads".to_string(), rayon::current_num_threads() as f64),
        ];
        for (sp, name) in self.meta.species.iter().enumerate() {
            let c = &self.c[sp];
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for v in c {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
            out.push((format!("amount.{name}"), self.amount(sp)));
            out.push((format!("initial_amount.{name}"), self.initial_amount[sp]));
            out.push((format!("source_amount.{name}"), self.added[sp]));
            out.push((
                format!("pending_source_amount.{name}"),
                self.sources
                    .iter()
                    .filter(|s| s.species == sp)
                    .map(|s| s.pending_amount)
                    .sum(),
            ));
            out.push((format!("dirichlet_exchange.{name}"), self.exchanged[sp]));
            out.push((format!("residual.{name}"), self.residual(sp)));
            out.push((format!("min.{name}"), lo));
            out.push((format!("max.{name}"), hi));
        }
        out
    }
}

fn published_meta(p: &FieldPublished) -> Result<&Arc<FieldMeta>, PhysicsError> {
    p.meta
        .as_ref()
        .ok_or_else(|| PhysicsError::state("field has not published a state"))
}

/// Trilinear interpolation over voxel centres (clamped to the outermost
/// centres); points must lie inside the box. Returns mol/m³.
pub fn sample(
    p: &FieldPublished,
    species: &str,
    points: &[[f64; 3]],
) -> Result<Vec<f64>, PhysicsError> {
    let m = published_meta(p)?;
    let sp = m.species_index(species)?;
    let c = &p.c[sp];
    let mut out = Vec::with_capacity(points.len());
    for point in points {
        m.voxel_at(*point)?;
        let mut base = [0usize; 3];
        let mut frac = [0.0f64; 3];
        for a in 0..3 {
            let u =
                ((point[a] - m.origin[a]) / m.spacing - 0.5).clamp(0.0, (m.shape[a] - 1) as f64);
            let b = (u.floor() as usize).min(m.shape[a].saturating_sub(2));
            base[a] = b;
            frac[a] = if m.shape[a] == 1 { 0.0 } else { u - b as f64 };
        }
        let mut value = 0.0;
        for corner in 0..8 {
            let mut w = 1.0;
            let mut ijk = [0usize; 3];
            for a in 0..3 {
                let up = (corner >> a) & 1 == 1;
                if m.shape[a] == 1 && up {
                    w = 0.0;
                }
                ijk[a] = base[a] + up as usize;
                w *= if up { frac[a] } else { 1.0 - frac[a] };
            }
            if w != 0.0 {
                value += w * c[m.index(ijk[0], ijk[1], ijk[2])];
            }
        }
        out.push(value);
    }
    Ok(out)
}

/// A 2-D slice perpendicular to `axis` at `index`: `(values, [rows, cols])`
/// with rows/cols the two remaining axes in order. mol/m³.
pub fn slice(
    p: &FieldPublished,
    species: &str,
    axis: usize,
    index: usize,
) -> Result<(Vec<f64>, [usize; 2]), PhysicsError> {
    let m = published_meta(p)?;
    let sp = m.species_index(species)?;
    if axis > 2 {
        return Err(PhysicsError::value(format!(
            "slice axis must be 0, 1 or 2, got {axis}"
        )));
    }
    if index >= m.shape[axis] {
        return Err(PhysicsError::value(format!(
            "slice index {index} is outside axis {axis} (size {})",
            m.shape[axis]
        )));
    }
    let others: Vec<usize> = (0..3).filter(|a| *a != axis).collect();
    let (ra, ca) = (others[0], others[1]);
    let (rows, cols) = (m.shape[ra], m.shape[ca]);
    let mut out = Vec::with_capacity(rows * cols);
    for r in 0..rows {
        for col in 0..cols {
            let mut ijk = [0usize; 3];
            ijk[axis] = index;
            ijk[ra] = r;
            ijk[ca] = col;
            out.push(p.c[sp][m.index(ijk[0], ijk[1], ijk[2])]);
        }
    }
    Ok((out, [rows, cols]))
}

/// Block-average a species over `stride³` voxel blocks (partial edge blocks
/// average the voxels they hold). Returns values and the export shape.
pub fn downsample(p: &FieldPublished, sp: usize, stride: usize) -> (Vec<f64>, [usize; 3]) {
    let m = p.meta.as_ref().expect("published field");
    let out_shape = [0, 1, 2].map(|a| m.shape[a].div_ceil(stride));
    let mut out = Vec::with_capacity(out_shape.iter().product());
    for bi in 0..out_shape[0] {
        for bj in 0..out_shape[1] {
            for bk in 0..out_shape[2] {
                let mut sum = 0.0;
                let mut count = 0usize;
                for i in bi * stride..((bi + 1) * stride).min(m.shape[0]) {
                    for j in bj * stride..((bj + 1) * stride).min(m.shape[1]) {
                        for k in bk * stride..((bk + 1) * stride).min(m.shape[2]) {
                            sum += p.c[sp][m.index(i, j, k)];
                            count += 1;
                        }
                    }
                }
                out.push(sum / count as f64);
            }
        }
    }
    (out, out_shape)
}

/// Encode a field snapshot: one f32 3-D channel per requested species (all
/// species when `channels` is empty), plus `mask` (u8, 1 = any Dirichlet
/// voxel in the block) on request; downsampled by `stride`.
pub fn frame(
    published: &crate::engine::Published<FieldPublished>,
    channels: &[String],
    stride: usize,
    frame_id: u32,
    dt_keyframe: f64,
    events: Vec<Event>,
) -> Result<Frame, PhysicsError> {
    let p = &published.data;
    let m = published_meta(p)?;
    if stride == 0 {
        return Err(PhysicsError::value("snapshot stride must be at least 1"));
    }
    let names: Vec<String> = if channels.is_empty() {
        m.species.clone()
    } else {
        channels.to_vec()
    };
    let out_shape = [0, 1, 2].map(|a| m.shape[a].div_ceil(stride));
    let shape: Vec<u32> = out_shape.iter().map(|d| *d as u32).collect();
    let mut out = Vec::with_capacity(names.len());
    for name in names {
        if name == "mask" {
            let mut mask = Vec::with_capacity(out_shape.iter().product());
            for bi in 0..out_shape[0] {
                for bj in 0..out_shape[1] {
                    for bk in 0..out_shape[2] {
                        let mut any = 0u8;
                        for i in bi * stride..((bi + 1) * stride).min(m.shape[0]) {
                            for j in bj * stride..((bj + 1) * stride).min(m.shape[1]) {
                                for k in bk * stride..((bk + 1) * stride).min(m.shape[2]) {
                                    any |= p.mask[m.index(i, j, k)];
                                }
                            }
                        }
                        mask.push(any);
                    }
                }
            }
            out.push(Channel {
                name,
                unit: String::new(),
                shape: shape.clone(),
                data: ChannelData::U8(mask),
            });
            continue;
        }
        let sp = m.species_index(&name)?;
        let (values, _) = downsample(p, sp, stride);
        out.push(Channel {
            name,
            unit: "mol/m^3".into(),
            shape: shape.clone(),
            data: ChannelData::F32(values.iter().map(|v| *v as f32).collect()),
        });
    }
    Ok(Frame {
        kind: EngineKind::Field,
        frame_id,
        step: published.step,
        t: published.time,
        dt_keyframe,
        count: out_shape.iter().product::<usize>() as u32,
        meta: vec![
            ("origin_x".into(), m.origin[0]),
            ("origin_y".into(), m.origin[1]),
            ("origin_z".into(), m.origin[2]),
            ("spacing".into(), m.spacing * stride as f64),
            ("voxel_spacing".into(), m.spacing),
            ("stride".into(), stride as f64),
            ("dt".into(), m.dt),
        ],
        channels: out,
        events,
        schema_hash: 0,
    })
}
