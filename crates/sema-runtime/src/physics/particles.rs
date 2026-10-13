//! `physics.particles` (B1) boundary: box/dynamics constructors, the Doi rate
//! helpers, and the particle handle's methods (docs/PHYSICS.md §5).
//!
//! Every dimensional argument is converted to SI with a dimension check.
//! Equations are compiled here (energies, their symbolic derivatives, rate and
//! drift kernels) and handed to the engine as `Send` kernels. Configuration
//! methods apply synchronously through `Runner::command_now` (journaled,
//! typed errors at the call); particle insertion/removal and inputs may be
//! queued with `at=`.

use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::math_ast::EquationDef;
use sema_core::units::{self, Dims};
use sema_physics::particles::{
    self, Auto, Bound, BoundFn, ChainSpec, Cutoff, Direction, DriftSpec, Dynamics, ExternalSpec,
    Geometry, Guard, PairSpec, Particles, ParticlesSpec, PlaceRule, Placement, Rate, ReactionKind,
    ReactionSpec, Region, Species, SupplySpec, TrackSpec, TransitionSpec, Wall, WallEnergy,
};
use sema_physics::{Command, Runner};

use super::{
    arg, bytes_value, dict_entries, fail, int, points, req_arg, si, tensor, text, texts,
    unit_scale, values, EngineHandle, Fail, Kw, PhysicsHandle, R,
};
use crate::interp::Interp;
use crate::value::Value;

const DIFFUSIVITY: Dims = [2, 0, -1, 0, 0, 0, 0];
const RATE: Dims = [0, 0, -1, 0, 0, 0, 0];
const VELOCITY: Dims = [1, 0, -1, 0, 0, 0, 0];
const CHARGE: Dims = [0, 0, 1, 1, 0, 0, 0];
const VOLUME_RATE: Dims = [3, 0, -1, 0, 0, 0, 0];
const MOLAR_VOLUME_RATE: Dims = [3, 0, -1, 0, 0, -1, 0];

/// Keywords each particle method accepts.
pub(super) fn allowed(method: &str) -> &'static [&'static str] {
    match method {
        "species" => &["name", "radius", "diffusion", "mass", "charge"],
        "exclude_sphere" => &["species", "center", "radius", "point_unit"],
        "pair" => &["a", "b", "energy", "params", "cutoff", "shift"],
        "external" => &["species", "energy", "params"],
        "drift" => &["species", "velocity", "params"],
        "tracks" => &[
            "polylines",
            "speed",
            "on_rate",
            "off_rate",
            "species",
            "capture",
            "direction",
            "point_unit",
        ],
        "fuse" => &["a", "b", "product", "rate", "radius", "name"],
        "split" => &["c", "products", "rate", "separation", "placement", "name"],
        "convert" => &["a", "b", "rate", "name"],
        "reaction_placement" => &["policy"],
        "states" => &["species", "names", "transitions", "initial", "immobile"],
        "supply" => &["species", "state", "rate", "source", "guard"],
        "sites" => &["name", "points", "point_unit"],
        "conserve" => &["name", "weights"],
        "place" => &[
            "species",
            "count",
            "rule",
            "positions",
            "region",
            "point_unit",
            "temperature",
            "at",
        ],
        "add" => &["species", "positions", "point_unit", "at"],
        "remove" => &["ids", "at"],
        "set_input" => &["name", "value", "unit", "at"],
        "read" => &["channel", "unit"],
        "snapshot" => &["channels", "stream_id", "entity_id", "generation"],
        _ => &[],
    }
}

/// Methods a particle handle answers beyond the common ones.
pub(super) const METHODS: &[&str] = &[
    "species",
    "pair",
    "external",
    "drift",
    "tracks",
    "fuse",
    "split",
    "convert",
    "reaction_placement",
    "states",
    "supply",
    "sites",
    "conserve",
    "place",
    "add",
    "remove",
    "set_input",
    "read",
    "exclude_sphere",
];

fn dict(entries: Vec<(&str, Value)>) -> Value {
    Value::dict(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect::<BTreeMap<_, _>>(),
    )
}

/// A number, or a Quantity in SI (kernel parameters are SI numbers).
fn si_number(what: &str, v: &Value) -> R<f64> {
    if let Some(q) = crate::domains::as_quantity_val(v) {
        return Ok(q.value_si());
    }
    v.as_f64().ok_or_else(|| Fail {
        kind: "TypeError",
        message: format!("{what} must be a number or quantity, got {}", v.type_name()),
    })
}

fn quantity(value: f64, unit: &str) -> R<Value> {
    crate::domains::quantity(value, unit).map_err(|e| Fail {
        kind: e.kind,
        message: e.message,
    })
}

fn bool_arg(what: &str, v: Option<&Value>, default: bool) -> R<bool> {
    match v {
        None => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(other) => fail(
            "TypeError",
            format!("{what} must be a bool, got {}", other.type_name()),
        ),
    }
}

/// Module-level `physics.<op>` for particles; `None` when `op` is not one.
pub(super) fn module_op(
    interp: &mut Interp,
    op: &str,
    args: &[Value],
    kwargs: Vec<(String, Value)>,
) -> Option<R<Value>> {
    Some(match op {
        "particles" => interp.physics_particles(args, kwargs),
        "periodic" | "slab" => box_value(op, args, kwargs),
        "sphere" => box_value(op, args, kwargs),
        "brownian" | "langevin" | "verlet" => dynamics_value(op, args, kwargs),
        "doi_rate" => doi(op, args, kwargs),
        "doi_k_on" => doi(op, args, kwargs),
        _ => return None,
    })
}

/// `physics.periodic(lx, ly, lz)`, `physics.slab(lx, ly, lz, wall=…)`,
/// `physics.sphere(radius, wall=…)`: a box description dict.
fn box_value(op: &str, args: &[Value], kwargs: Vec<(String, Value)>) -> R<Value> {
    let what = format!("physics.{op}");
    let mut entries = vec![("kind", Value::str(op))];
    let walls = ["wall", "wall_params", "wall_cutoff", "wall_shift"];
    let kw = if op == "sphere" {
        let kw = Kw::new(&what, kwargs, super::module_keywords(op))?;
        let r = req_arg(&what, args, &kw, 0, "radius")?;
        si("radius", r, units::LENGTH)?;
        entries.push(("radius", r.clone()));
        kw
    } else {
        let allowed = super::module_keywords(op);
        let kw = Kw::new(&what, kwargs, allowed)?;
        for (i, name) in ["lx", "ly", "lz"].iter().enumerate() {
            let v = req_arg(&what, args, &kw, i, name)?;
            si(name, v, units::LENGTH)?;
            entries.push((name, v.clone()));
        }
        kw
    };
    if !matches!(kw.get("wall"), Some(Value::Equation(_)))
        && ["wall_params", "wall_cutoff", "wall_shift"]
            .iter()
            .any(|name| kw.get(name).is_some())
    {
        return fail(
            "TypeError",
            "wall_params/wall_cutoff/wall_shift require an energy-equation wall, not reflection",
        );
    }
    if args.len() > if op == "sphere" { 1 } else { 3 } {
        return fail(
            "TypeError",
            format!("{what} got too many positional arguments"),
        );
    }
    for w in walls {
        if let Some(v) = kw.get(w) {
            entries.push((w, v.clone()));
        }
    }
    Ok(dict(entries))
}

/// `physics.brownian(temperature, dt)`, `physics.langevin(temperature,
/// friction, dt)`, `physics.verlet(dt)`: a dynamics description dict.
fn dynamics_value(op: &str, args: &[Value], kwargs: Vec<(String, Value)>) -> R<Value> {
    let what = format!("physics.{op}");
    let names: &[&str] = match op {
        "brownian" => &["temperature", "dt"],
        "langevin" => &["temperature", "friction", "dt"],
        _ => &["dt"],
    };
    let kw = Kw::new(&what, kwargs, super::module_keywords(op))?;
    if args.len() > names.len() {
        return fail(
            "TypeError",
            format!("{what} takes {} arguments", names.len()),
        );
    }
    let mut entries = vec![("kind", Value::str(op))];
    for (i, name) in names.iter().enumerate() {
        let v = req_arg(&what, args, &kw, i, name)?;
        let dims = match *name {
            "temperature" => units::TEMPERATURE,
            "friction" => RATE,
            _ => units::TIME,
        };
        si(name, v, dims)?;
        entries.push((name, v.clone()));
    }
    Ok(dict(entries))
}

/// `physics.doi_rate(k_on, d_a, d_b, radius) -> λ` (Erban–Chapman Eq. 31
/// solved for the microscopic rate) and its inverse `physics.doi_k_on(rate,
/// d_a, d_b, radius) -> k_on` (m³/s per pair).
fn doi(op: &str, args: &[Value], kwargs: Vec<(String, Value)>) -> R<Value> {
    let what = format!("physics.{op}");
    let first = if op == "doi_rate" { "k_on" } else { "rate" };
    let kw = Kw::new(&what, kwargs, super::module_keywords(op))?;
    let d = si("d_a", req_arg(&what, args, &kw, 1, "d_a")?, DIFFUSIVITY)?
        + si("d_b", req_arg(&what, args, &kw, 2, "d_b")?, DIFFUSIVITY)?;
    let rho = si(
        "radius",
        req_arg(&what, args, &kw, 3, "radius")?,
        units::LENGTH,
    )?;
    let v = req_arg(&what, args, &kw, 0, first)?;
    if op == "doi_rate" {
        let q = crate::domains::as_quantity_val(v).ok_or_else(|| Fail {
            kind: "DimensionError",
            message: "k_on must be a rate-constant quantity (m^3/s per pair, or 1/(M*s))".into(),
        })?;
        let k = match q.dimensions() {
            VOLUME_RATE => q.value_si(),
            MOLAR_VOLUME_RATE => q.value_si() / particles::N_A,
            other => {
                return fail(
                    "DimensionError",
                    format!(
                        "k_on must be m^3/s (per pair) or 1/(M*s), got {} ({})",
                        v.display(),
                        units::describe_dims(other)
                    ),
                )
            }
        };
        quantity(particles::doi_lambda(k, d, rho)?, "1/s")
    } else {
        let lambda = si("rate", v, RATE)?;
        if !(lambda.is_finite() && lambda > 0.0 && d > 0.0 && rho > 0.0) {
            return fail(
                "ValueError",
                "doi_k_on needs a positive rate, diffusion coefficients and radius",
            );
        }
        quantity(particles::doi_k_on(lambda, d, rho), "m^3/s")
    }
}

fn box_kind(v: &Value) -> R<(Vec<(String, Value)>, String)> {
    let entries = dict_entries("box", v)?;
    let kind = entries
        .iter()
        .find(|(k, _)| k == "kind")
        .map(|(_, v)| text("box kind", v))
        .transpose()?
        .ok_or_else(|| Fail {
            kind: "TypeError",
            message:
                "box must come from physics.periodic(...), physics.sphere(...) or physics.slab(...)"
                    .into(),
        })?;
    Ok((entries, kind))
}

fn entry<'a>(entries: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    entries
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .filter(|v| !matches!(v, Value::None))
}

fn need<'a>(what: &str, entries: &'a [(String, Value)], key: &str) -> R<&'a Value> {
    entry(entries, key).ok_or_else(|| Fail {
        kind: "TypeError",
        message: format!("{what} is missing `{key}`"),
    })
}

/// Fixed kernel parameters from a `params={...}` dict (Quantities in SI).
fn fixed_params(v: Option<&Value>) -> R<Vec<(String, f64)>> {
    match v {
        None => Ok(Vec::new()),
        Some(v) => dict_entries("params", v)?
            .into_iter()
            .map(|(k, x)| Ok((k.clone(), si_number(&format!("params[\"{k}\"]"), &x)?)))
            .collect(),
    }
}

/// One species name, a list of names, or `"*"` (every declared species).
fn species_list(what: &str, v: &Value, meta: &particles::ParticlesMeta) -> R<Vec<u16>> {
    match v {
        Value::Str(s) if s.as_str() == "*" => Ok((0..meta.species.len() as u16).collect()),
        Value::Str(s) => Ok(vec![meta.species_index(s)?]),
        Value::List(_) | Value::Tuple(_) => texts(what, v)?
            .iter()
            .map(|s| Ok(meta.species_index(s)?))
            .collect(),
        other => fail(
            "TypeError",
            format!(
                "{what} must be a species name, a list of names or \"*\", got {}",
                other.type_name()
            ),
        ),
    }
}

/// A guard request: `{"membrane": length, "site": name, "within": length}`.
#[derive(Clone)]
struct GuardReq {
    membrane: Option<f64>,
    site: Option<(String, f64)>,
}

fn guard_req(v: Option<&Value>) -> R<GuardReq> {
    let Some(v) = v else {
        return Ok(GuardReq {
            membrane: None,
            site: None,
        });
    };
    let entries = dict_entries("guard", v)?;
    for (k, _) in &entries {
        if !["membrane", "site", "within"].contains(&k.as_str()) {
            return fail(
                "TypeError",
                format!("guard has no key `{k}` (membrane, site, within)"),
            );
        }
    }
    let membrane = entry(&entries, "membrane")
        .map(|m| si("guard membrane distance", m, units::LENGTH))
        .transpose()?;
    let site = match (entry(&entries, "site"), entry(&entries, "within")) {
        (Some(s), Some(w)) => Some((
            text("guard site", s)?,
            si("guard within", w, units::LENGTH)?,
        )),
        (None, None) => None,
        _ => return fail("TypeError", "a site guard needs both `site` and `within`"),
    };
    Ok(GuardReq { membrane, site })
}

fn resolve_guard(e: &mut Particles, g: &GuardReq) -> Result<Guard, sema_physics::PhysicsError> {
    let site = match &g.site {
        Some((name, within)) => {
            let s = e.meta().site_index(name)?;
            Some((e.site_guard(s, *within)?, *within))
        }
        None => None,
    };
    Ok(Guard {
        membrane: g.membrane,
        site,
    })
}

impl Interp {
    /// Compile `v` (an f64-lane equation) bound to its parameters.
    fn particle_kernel(
        &self,
        what: &str,
        v: &Value,
        automatic: &[Auto],
        fixed: &[(String, f64)],
        inputs: &[String],
    ) -> R<(Rc<EquationDef>, BoundFn)> {
        let (def, kernel) = self.kernel_for(what, v)?;
        let f = kernel.scalar_fn().map_err(|_| Fail {
            kind: "KernelError",
            message: format!(
                "{what} `{}` must return one scalar (an energy or a rate)",
                def.name
            ),
        })?;
        let names: Vec<String> = def.params.iter().map(|p| p.name.clone()).collect();
        let bound = Bound::new(what, &def.name, &names, automatic, fixed, inputs)?;
        Ok((def, BoundFn { f, bound }))
    }

    /// The symbolic derivative `d def / d var`, compiled and bound.
    fn derived_kernel(
        &self,
        what: &str,
        def: &Rc<EquationDef>,
        var: &str,
        automatic: &[Auto],
        fixed: &[(String, f64)],
        inputs: &[String],
    ) -> R<BoundFn> {
        let mctx = self.math_ctx_for_equation(def);
        let (ddef, kernel) = sema_kernel::derive_def(def, var, &|name| mctx.resolve(name))
            .map_err(|e| Fail {
                kind: "KernelError",
                message: format!(
                    "{what}: cannot differentiate `{}` by `{var}`: {e}",
                    def.name
                ),
            })?;
        let f = kernel.scalar_fn().map_err(|e| Fail {
            kind: "KernelError",
            message: e.to_string(),
        })?;
        let names: Vec<String> = ddef.params.iter().map(|p| p.name.clone()).collect();
        let bound = Bound::new(what, &ddef.name, &names, automatic, fixed, inputs)?;
        Ok(BoundFn { f, bound })
    }

    pub(super) fn physics_particles(
        &mut self,
        args: &[Value],
        kwargs: Vec<(String, Value)>,
    ) -> R<Value> {
        const W: &str = "physics.particles";
        if !args.is_empty() {
            return fail("TypeError", format!("{W} takes keyword arguments only"));
        }
        let kw = Kw::new(W, kwargs, super::module_keywords("particles"))?;
        let (bx, kind) = box_kind(kw.req(W, "box")?)?;
        let geometry = match kind.as_str() {
            "periodic" | "slab" => {
                let l = [
                    si("lx", need("box", &bx, "lx")?, units::LENGTH)?,
                    si("ly", need("box", &bx, "ly")?, units::LENGTH)?,
                    si("lz", need("box", &bx, "lz")?, units::LENGTH)?,
                ];
                if kind == "periodic" {
                    Geometry::Periodic(l)
                } else {
                    Geometry::Slab(l)
                }
            }
            "sphere" => Geometry::Sphere(si("radius", need("box", &bx, "radius")?, units::LENGTH)?),
            other => return fail("ValueError", format!("unknown box kind `{other}`")),
        };
        let wall = match entry(&bx, "wall") {
            None => Wall::Reflect,
            Some(Value::Str(s)) if s.as_str() == "reflect" => Wall::Reflect,
            Some(eq @ Value::Equation(_)) => {
                let fixed = fixed_params(entry(&bx, "wall_params"))?;
                let auto = [Auto::H, Auto::Radius];
                let (def, energy) = self.particle_kernel("wall", eq, &auto, &fixed, &[])?;
                if !energy.bound.uses(Auto::H) {
                    return fail(
                        "ValueError",
                        format!(
                            "wall energy `{}` must take the surface gap `h: f64`",
                            def.name
                        ),
                    );
                }
                let force = self.derived_kernel("wall", &def, "h", &auto, &fixed, &[])?;
                let cutoff = si(
                    "wall_cutoff",
                    need("box", &bx, "wall_cutoff")?,
                    units::LENGTH,
                )?;
                let shift = bool_arg("wall_shift", entry(&bx, "wall_shift"), true)?;
                Wall::Energy(WallEnergy {
                    energy,
                    force,
                    cutoff,
                    shift,
                })
            }
            Some(other) => {
                return fail(
                    "TypeError",
                    format!(
                        "wall must be \"reflect\" or an energy equation U(h, ...), got {}",
                        other.type_name()
                    ),
                )
            }
        };
        let (dy, dkind) = box_kind(kw.req(W, "dynamics")?).map_err(|_| Fail {
            kind: "TypeError",
            message: "dynamics must come from physics.brownian(...), physics.langevin(...) or physics.verlet(...)".into(),
        })?;
        let dt = si("dt", need("dynamics", &dy, "dt")?, units::TIME)?;
        let dynamics = match dkind.as_str() {
            "brownian" => Dynamics::Brownian {
                temperature: si(
                    "temperature",
                    need("dynamics", &dy, "temperature")?,
                    units::TEMPERATURE,
                )?,
                dt,
            },
            "langevin" => Dynamics::Langevin {
                temperature: si(
                    "temperature",
                    need("dynamics", &dy, "temperature")?,
                    units::TEMPERATURE,
                )?,
                friction: si("friction", need("dynamics", &dy, "friction")?, RATE)?,
                dt,
            },
            "verlet" => Dynamics::Verlet { dt },
            other => return fail("ValueError", format!("unknown dynamics `{other}`")),
        };
        let seed = match kw.get("seed") {
            Some(v) => int("seed", v)? as u64,
            None => 0,
        };
        let frame_unit = match kw.get("frame_unit") {
            Some(v) => text("frame_unit", v)?,
            None => "nm".into(),
        };
        let (frame_unit_m, fdims) = unit_scale(&frame_unit)?;
        if fdims != units::LENGTH {
            return fail(
                "DimensionError",
                format!("frame_unit must be a length unit, got `{frame_unit}`"),
            );
        }
        let stride = match (kw.get("stride"), kw.get("output_interval")) {
            (Some(_), Some(_)) => {
                return fail(
                    "TypeError",
                    "give stride= (steps) or output_interval= (time), not both",
                )
            }
            (Some(v), None) => int("stride", v)?,
            (None, Some(v)) => (si("output_interval", v, units::TIME)? / dt).round() as i64,
            (None, None) => 1,
        };
        if stride < 1 {
            return fail("ValueError", "the output stride must be at least one step");
        }
        let mut input_units: BTreeMap<String, String> = BTreeMap::new();
        if let Some(u) = kw.get("units") {
            for (k, v) in dict_entries("units", u)? {
                let unit = text("units value", &v)?;
                unit_scale(&unit)?;
                input_units.insert(k, unit);
            }
        }
        let mut inputs = Vec::new();
        if let Some(v) = kw.get("inputs") {
            for (k, x) in dict_entries("inputs", v)? {
                let val = super::in_unit(
                    &format!("inputs[\"{k}\"]"),
                    &x,
                    input_units.get(&k).map(String::as_str),
                )?;
                inputs.push((k, val));
            }
        }
        if let Some(k) = input_units
            .keys()
            .find(|k| !inputs.iter().any(|(n, _)| n == *k))
        {
            return fail(
                "ValueError",
                format!("units names `{k}`, which is not an input"),
            );
        }
        let engine = Particles::new(ParticlesSpec {
            geometry,
            wall,
            dynamics,
            seed,
            frame_unit,
            frame_unit_m,
            stride: stride as u64,
            inputs,
        })?;
        let handle = PhysicsHandle::new(EngineHandle::Particles {
            runner: Runner::new(engine),
            input_units,
        });
        Ok(Value::Physics(Rc::new(handle)))
    }

    pub(super) fn particles_method(
        &mut self,
        handle: &PhysicsHandle,
        runner: &Runner<Particles>,
        input_units: &BTreeMap<String, String>,
        method: &str,
        args: &[Value],
        kw: &Kw,
    ) -> R<Value> {
        let meta = runner.latest().data.meta.clone().ok_or_else(|| Fail {
            kind: "PhysicsError",
            message: "particles have not published a state".into(),
        })?;
        let what = format!("particles.{method}");
        let label = |extra: &str| format!("{method} {extra}");
        match method {
            "species" => {
                let name = text("name", req_arg(&what, args, kw, 0, "name")?)?;
                let radius = si(
                    "radius",
                    req_arg(&what, args, kw, 1, "radius")?,
                    units::LENGTH,
                )?;
                let diffusion = match kw.get("diffusion") {
                    Some(v) => si("diffusion", v, DIFFUSIVITY)?,
                    None if !meta.dynamics.inertial() => {
                        return fail(
                            "TypeError",
                            "brownian particles need diffusion= (m^2/s) per species",
                        )
                    }
                    None => 0.0,
                };
                let mass = kw
                    .get("mass")
                    .map(|v| si("mass", v, units::MASS))
                    .transpose()?
                    .unwrap_or(0.0);
                let charge = kw
                    .get("charge")
                    .map(|v| si("charge", v, CHARGE))
                    .transpose()?
                    .unwrap_or(0.0);
                let s = Species {
                    name: name.clone(),
                    radius,
                    diffusion,
                    mass,
                    charge,
                };
                let code = runner.command_now(label(&name), move |e| e.add_species(s))?;
                Ok(Value::Int(code as i64))
            }
            "exclude_sphere" => {
                let species =
                    species_list("species", req_arg(&what, args, kw, 0, "species")?, &meta)?;
                let point_unit = kw
                    .get("point_unit")
                    .map(|v| text("point_unit", v))
                    .transpose()?;
                let center = points(
                    "center",
                    req_arg(&what, args, kw, 1, "center")?,
                    point_unit.as_deref(),
                )?;
                if center.len() != 1 {
                    return fail("ShapeError", "exclude_sphere center must be one point");
                }
                let center = center[0];
                let radius = si(
                    "radius",
                    req_arg(&what, args, kw, 2, "radius")?,
                    units::LENGTH,
                )?;
                runner.command_now(label("(reflective sphere)"), move |e| {
                    e.exclude_sphere(species, center, radius)
                })?;
                Ok(Value::None)
            }
            "pair" => {
                let a = req_arg(&what, args, kw, 0, "a")?.clone();
                let b = req_arg(&what, args, kw, 1, "b")?.clone();
                let fixed = fixed_params(kw.get("params"))?;
                let auto = [
                    Auto::R,
                    Auto::RadiusA,
                    Auto::RadiusB,
                    Auto::ChargeA,
                    Auto::ChargeB,
                ];
                let (def, energy) = self.particle_kernel(
                    "pair energy",
                    kw.req(&what, "energy")?,
                    &auto,
                    &fixed,
                    &[],
                )?;
                if !energy.bound.uses(Auto::R) {
                    return fail(
                        "ValueError",
                        format!("pair energy `{}` must take the distance `r: f64`", def.name),
                    );
                }
                let force = self.derived_kernel("pair energy", &def, "r", &auto, &fixed, &[])?;
                let cutoff = match kw.req(&what, "cutoff")? {
                    Value::Str(s) if s.as_str() == "contact" => Cutoff::Contact,
                    v => Cutoff::Distance(si("cutoff", v, units::LENGTH)?),
                };
                let shift = bool_arg("shift", kw.get("shift"), true)?;
                let (sa, sb) = (species_list("a", &a, &meta)?, species_list("b", &b, &meta)?);
                let spec = PairSpec {
                    a: sa,
                    b: sb,
                    energy,
                    force,
                    cutoff,
                    shift,
                };
                runner.command_now(label(&def.name), move |e| e.add_pair(spec))?;
                Ok(Value::None)
            }
            "external" => {
                let sp = species_list("species", req_arg(&what, args, kw, 0, "species")?, &meta)?;
                let fixed = fixed_params(kw.get("params"))?;
                let auto = [Auto::X, Auto::Y, Auto::Z, Auto::T];
                let (def, energy) = self.particle_kernel(
                    "external energy",
                    kw.req(&what, "energy")?,
                    &auto,
                    &fixed,
                    &meta.inputs,
                )?;
                let mut grad: [Option<BoundFn>; 3] = [None, None, None];
                let mut any = false;
                for (k, (axis, a)) in [("x", Auto::X), ("y", Auto::Y), ("z", Auto::Z)]
                    .into_iter()
                    .enumerate()
                {
                    if energy.bound.uses(a) {
                        grad[k] = Some(self.derived_kernel(
                            "external energy",
                            &def,
                            axis,
                            &auto,
                            &fixed,
                            &meta.inputs,
                        )?);
                        any = true;
                    }
                }
                if !any {
                    return fail(
                        "ValueError",
                        format!(
                            "external energy `{}` must take at least one of x, y, z",
                            def.name
                        ),
                    );
                }
                let spec = ExternalSpec {
                    species: sp,
                    energy,
                    grad,
                };
                runner.command_now(label(&def.name), move |e| e.add_external(spec))?;
                Ok(Value::None)
            }
            "drift" => {
                let sp = species_list("species", req_arg(&what, args, kw, 0, "species")?, &meta)?;
                let fixed = fixed_params(kw.get("params"))?;
                let (def, kernel) =
                    self.kernel_for("drift velocity", kw.req(&what, "velocity")?)?;
                if kernel.result_shape().len() != 3
                    || matches!(kernel.result_shape(), sema_kernel::ResultShape::Scalar)
                {
                    return fail(
                        "KernelError",
                        format!(
                            "drift velocity `{}` must return [vx, vy, vz] (m/s)",
                            def.name
                        ),
                    );
                }
                let names: Vec<String> = def.params.iter().map(|p| p.name.clone()).collect();
                let bound = Bound::new(
                    "drift velocity",
                    &def.name,
                    &names,
                    &[Auto::X, Auto::Y, Auto::Z, Auto::T],
                    &fixed,
                    &meta.inputs,
                )?;
                let spec = DriftSpec {
                    species: sp,
                    velocity: kernel,
                    bound,
                };
                runner.command_now(label(&def.name), move |e| e.add_drift(spec))?;
                Ok(Value::None)
            }
            "tracks" => {
                let point_unit = kw
                    .get("point_unit")
                    .map(|u| text("point_unit", u))
                    .transpose()?;
                let lines_v = req_arg(&what, args, kw, 0, "polylines")?;
                let items: Vec<Value> = match lines_v {
                    Value::List(items) => items.borrow().clone(),
                    Value::Tuple(items) => items.to_vec(),
                    other => {
                        return fail(
                            "TypeError",
                            format!(
                                "polylines must be a list of point lists/[K, 3] tensors, got {}",
                                other.type_name()
                            ),
                        )
                    }
                };
                let mut polylines = Vec::with_capacity(items.len());
                for (k, line) in items.iter().enumerate() {
                    polylines.push(points(
                        &format!("polylines[{k}]"),
                        line,
                        point_unit.as_deref(),
                    )?);
                }
                let speed = si("speed", kw.req(&what, "speed")?, VELOCITY)?;
                let on_rate = si("on_rate", kw.req(&what, "on_rate")?, RATE)?;
                let off_rate = si("off_rate", kw.req(&what, "off_rate")?, RATE)?;
                let capture = si("capture", kw.req(&what, "capture")?, units::LENGTH)?;
                let species = species_list("species", kw.req(&what, "species")?, &meta)?;
                let direction = match kw
                    .get("direction")
                    .map(|v| text("direction", v))
                    .transpose()?
                    .as_deref()
                {
                    None | Some("plus") => Direction::Plus,
                    Some("minus") => Direction::Minus,
                    Some("both") => Direction::Both,
                    Some(other) => {
                        return fail(
                            "ValueError",
                            format!(
                            "direction must be \"plus\", \"minus\" or \"both\", got \"{other}\""
                        ),
                        )
                    }
                };
                let n = polylines.len();
                let spec = TrackSpec {
                    polylines,
                    species,
                    speed,
                    on_rate,
                    off_rate,
                    capture,
                    direction,
                };
                let k = runner.command_now(label(&format!("({n} polylines)")), move |e| {
                    e.add_tracks(spec)
                })?;
                Ok(Value::Int(k as i64))
            }
            "reaction_placement" => {
                let policy = text("policy", req_arg(&what, args, kw, 0, "policy")?)?;
                let nonoverlap = match policy.as_str() {
                    "ideal" => false,
                    "nonoverlap" => true,
                    _ => {
                        return fail(
                            "ValueError",
                            "reaction placement policy must be \"ideal\" or \"nonoverlap\"",
                        )
                    }
                };
                runner.command_now(label(&policy), move |e| {
                    e.reaction_placement(nonoverlap);
                    Ok(())
                })?;
                Ok(Value::None)
            }
            "fuse" | "split" | "convert" => {
                let rate = si(
                    "rate",
                    kw_or(
                        args,
                        kw,
                        if method == "fuse" { 3 } else { 2 },
                        "rate",
                        &what,
                    )?,
                    RATE,
                )?;
                let kind = match method {
                    "fuse" => ReactionKind::Fuse {
                        a: meta.species_index(&text("a", req_arg(&what, args, kw, 0, "a")?)?)?,
                        b: meta.species_index(&text("b", req_arg(&what, args, kw, 1, "b")?)?)?,
                        product: meta.species_index(&text(
                            "product",
                            req_arg(&what, args, kw, 2, "product")?,
                        )?)?,
                        radius: si(
                            "radius",
                            kw_or(args, kw, 4, "radius", &what)?,
                            units::LENGTH,
                        )?,
                    },
                    "split" => ReactionKind::Split {
                        c: meta.species_index(&text("c", req_arg(&what, args, kw, 0, "c")?)?)?,
                        products: texts("products", req_arg(&what, args, kw, 1, "products")?)?
                            .iter()
                            .map(|s| Ok(meta.species_index(s)?))
                            .collect::<R<Vec<u16>>>()?,
                        separation: si(
                            "separation",
                            kw_or(args, kw, 3, "separation", &what)?,
                            units::LENGTH,
                        )?,
                        placement: match kw
                            .get("placement")
                            .map(|v| text("placement", v))
                            .transpose()?
                            .as_deref()
                        {
                            None | Some("uniform") => Placement::Uniform,
                            Some("shell") => Placement::Shell,
                            Some(other) => {
                                return fail(
                                    "ValueError",
                                    format!(
                                    "placement must be \"uniform\" or \"shell\", got \"{other}\""
                                ),
                                )
                            }
                        },
                    },
                    _ => ReactionKind::Convert {
                        a: meta.species_index(&text("a", req_arg(&what, args, kw, 0, "a")?)?)?,
                        b: meta.species_index(&text("b", req_arg(&what, args, kw, 1, "b")?)?)?,
                    },
                };
                let name = match kw.get("name") {
                    Some(v) => text("name", v)?,
                    None => format!("{method}{}", meta.reactions.len()),
                };
                let spec = ReactionSpec {
                    name: name.clone(),
                    kind,
                    rate,
                };
                let k = runner.command_now(label(&name), move |e| e.add_reaction(spec))?;
                Ok(Value::Int(k as i64))
            }
            "states" => {
                let species =
                    species_list("species", req_arg(&what, args, kw, 0, "species")?, &meta)?;
                let names = texts("names", req_arg(&what, args, kw, 1, "names")?)?;
                let index = |s: &str| -> R<u8> {
                    names
                        .iter()
                        .position(|n| n == s)
                        .map(|i| i as u8)
                        .ok_or_else(|| Fail {
                            kind: "ValueError",
                            message: format!("states has no state `{s}` ({})", names.join(", ")),
                        })
                };
                let items: Vec<Value> = match req_arg(&what, args, kw, 2, "transitions")? {
                    Value::List(items) => items.borrow().clone(),
                    Value::Tuple(items) => items.to_vec(),
                    other => return fail("TypeError", format!("transitions must be a list of (from, to, rate[, guard]) tuples, got {}", other.type_name())),
                };
                let mut transitions = Vec::with_capacity(items.len());
                let mut guards = Vec::with_capacity(items.len());
                for (k, item) in items.iter().enumerate() {
                    let parts: Vec<Value> = match item {
                        Value::List(x) => x.borrow().clone(),
                        Value::Tuple(x) => x.to_vec(),
                        other => {
                            return fail(
                                "TypeError",
                                format!(
                                    "transitions[{k}] must be (from, to, rate[, guard]), got {}",
                                    other.type_name()
                                ),
                            )
                        }
                    };
                    if !(3..=4).contains(&parts.len()) {
                        return fail(
                            "TypeError",
                            format!("transitions[{k}] must be (from, to, rate[, guard])"),
                        );
                    }
                    let from = index(&text("from", &parts[0])?)?;
                    let to = index(&text("to", &parts[1])?)?;
                    let rate = match &parts[2] {
                        eq @ Value::Equation(_) => {
                            let auto = [Auto::X, Auto::Y, Auto::Z, Auto::Membrane, Auto::T];
                            let (def, f) = self.particle_kernel(
                                "transition rate",
                                eq,
                                &auto,
                                &[],
                                &meta.inputs,
                            )?;
                            if f.bound.uses(Auto::Membrane) && !meta.geometry.has_membrane() {
                                return fail("ValueError", format!("rate `{}` uses `membrane`, but a periodic box has no membrane", def.name));
                            }
                            Rate::Equation(f)
                        }
                        v => Rate::Constant(si(&format!("transitions[{k}] rate"), v, RATE)?),
                    };
                    guards.push(guard_req(
                        parts.get(3).filter(|g| !matches!(g, Value::None)),
                    )?);
                    transitions.push(TransitionSpec {
                        from,
                        to,
                        rate,
                        guard: Guard::default(),
                    });
                }
                let initial = match kw.get("initial") {
                    Some(v) => index(&text("initial", v)?)?,
                    None => 0,
                };
                let mut immobile = vec![false; names.len()];
                if let Some(v) = kw.get("immobile") {
                    for s in texts("immobile", v)? {
                        immobile[index(&s)? as usize] = true;
                    }
                }
                let n = names.len();
                let spec = ChainSpec {
                    species,
                    names,
                    transitions,
                    initial,
                    immobile,
                };
                runner.command_now(label(&format!("({n} states)")), move |e| {
                    let mut spec = spec;
                    for (t, g) in spec.transitions.iter_mut().zip(&guards) {
                        t.guard = resolve_guard(e, g)?;
                    }
                    e.add_states(spec)
                })?;
                Ok(Value::None)
            }
            "supply" => {
                let sp =
                    meta.species_index(&text("species", req_arg(&what, args, kw, 0, "species")?)?)?;
                let to =
                    meta.state_index(sp, &text("state", req_arg(&what, args, kw, 1, "state")?)?)?;
                let rate = si("rate", req_arg(&what, args, kw, 2, "rate")?, RATE)?;
                let from = match kw.get("source") {
                    Some(v) => meta.state_index(sp, &text("source", v)?)?,
                    None => 0,
                };
                let g = guard_req(kw.get("guard"))?;
                runner.command_now(label(&meta.species[sp as usize].name), move |e| {
                    let guard = resolve_guard(e, &g)?;
                    e.add_supply(SupplySpec {
                        species: sp,
                        from,
                        to,
                        rate,
                        guard,
                    })
                })?;
                Ok(Value::None)
            }
            "sites" => {
                let name = text("name", req_arg(&what, args, kw, 0, "name")?)?;
                let point_unit = kw
                    .get("point_unit")
                    .map(|u| text("point_unit", u))
                    .transpose()?;
                let pts = points(
                    "points",
                    req_arg(&what, args, kw, 1, "points")?,
                    point_unit.as_deref(),
                )?;
                let k = runner.command_now(label(&name), move |e| e.add_sites(name, pts))?;
                Ok(Value::Int(k as i64))
            }
            "conserve" => {
                let name = text("name", req_arg(&what, args, kw, 0, "name")?)?;
                let mut weights = Vec::new();
                for (k, v) in dict_entries("weights", req_arg(&what, args, kw, 1, "weights")?)? {
                    let w = v.as_f64().ok_or_else(|| Fail {
                        kind: "TypeError",
                        message: format!("weights[\"{k}\"] must be a number"),
                    })?;
                    weights.push((meta.species_index(&k)?, w));
                }
                runner.command_now(label(&name), move |e| e.add_conserved(name, weights))?;
                Ok(Value::None)
            }
            "place" | "add" => {
                let sp =
                    meta.species_index(&text("species", req_arg(&what, args, kw, 0, "species")?)?)?;
                let point_unit = kw
                    .get("point_unit")
                    .map(|u| text("point_unit", u))
                    .transpose()?;
                let positions = match if method == "add" {
                    Some(req_arg(&what, args, kw, 1, "positions")?)
                } else {
                    kw.get("positions")
                } {
                    Some(v) => Some(points("positions", v, point_unit.as_deref())?),
                    None => None,
                };
                let (rule, count) = match positions {
                    Some(p) => {
                        if kw.get("count").is_some()
                            || kw.get("rule").is_some()
                            || method == "place" && args.len() > 1
                        {
                            return fail("TypeError", "give positions= or count=/rule=, not both");
                        }
                        let n = p.len();
                        (PlaceRule::Positions(p), n)
                    }
                    None => {
                        let count = int("count", req_arg(&what, args, kw, 1, "count")?)?;
                        if count < 0 {
                            return fail("ValueError", "count must be non-negative");
                        }
                        let rule = match kw
                            .get("rule")
                            .map(|v| text("rule", v))
                            .transpose()?
                            .as_deref()
                        {
                            None | Some("random") => PlaceRule::Random,
                            Some("lattice") => PlaceRule::Lattice,
                            Some(other) => {
                                return fail(
                                    "ValueError",
                                    format!(
                                        "rule must be \"random\" or \"lattice\", got \"{other}\""
                                    ),
                                )
                            }
                        };
                        (rule, count as usize)
                    }
                };
                let region = match kw.get("region") {
                    None => None,
                    Some(v) => {
                        let e = dict_entries("region", v)?;
                        if let (Some(c), Some(r)) = (entry(&e, "center"), entry(&e, "radius")) {
                            let c = points("region center", c, point_unit.as_deref())?;
                            if c.len() != 1 {
                                return fail("ShapeError", "region center must be one point");
                            }
                            Some(Region::Ball {
                                centre: c[0],
                                radius: si("region radius", r, units::LENGTH)?,
                            })
                        } else if let (Some(lo), Some(hi)) = (entry(&e, "lo"), entry(&e, "hi")) {
                            let (lo, hi) = (
                                points("region lo", lo, point_unit.as_deref())?,
                                points("region hi", hi, point_unit.as_deref())?,
                            );
                            if lo.len() != 1 || hi.len() != 1 {
                                return fail("ShapeError", "region lo/hi must be one point each");
                            }
                            Some(Region::Aabb {
                                lo: lo[0],
                                hi: hi[0],
                            })
                        } else {
                            return fail("TypeError", "region must be {\"center\": point, \"radius\": length} or {\"lo\": point, \"hi\": point}");
                        }
                    }
                };
                let temperature = kw
                    .get("temperature")
                    .map(|v| si("temperature", v, units::TEMPERATURE))
                    .transpose()?;
                // Static validation at the call (positions in the box, count
                // within the size limit, temperature ≥ 0), also for a queued
                // placement; only overlap/fit depends on the state it lands on.
                let explicit = match &rule {
                    PlaceRule::Positions(p) => Some(p.as_slice()),
                    _ => None,
                };
                meta.check_place(sp, explicit, count, temperature)?;
                let at = super::at_time(kw)?;
                let text_label = label(&format!("{} {count}", meta.species[sp as usize].name));
                if at.is_some() || runner.running() {
                    runner.command(Command {
                        at,
                        label: text_label,
                        // A placement that cannot fit when it lands is journaled
                        // with its error and counted in observe()["place_failures"].
                        apply: Box::new(move |e: &mut Particles| {
                            e.place(sp, rule, count, region, temperature).map(|_| ())
                        }),
                    })?;
                    return Ok(Value::None);
                }
                let ids = runner.command_now(text_label, move |e| {
                    e.place(sp, rule, count, region, temperature)
                })?;
                Ok(Value::list(
                    ids.into_iter().map(|i| Value::Int(i as i64)).collect(),
                ))
            }
            "remove" => {
                let ids: Vec<u32> = values("ids", req_arg(&what, args, kw, 0, "ids")?, None)?
                    .into_iter()
                    .map(|x| {
                        if x.fract() == 0.0 && (0.0..=u32::MAX as f64).contains(&x) {
                            Ok(x as u32)
                        } else {
                            fail("ValueError", "ids must be particle ids")
                        }
                    })
                    .collect::<R<_>>()?;
                let at = super::at_time(kw)?;
                let text_label = label(&format!("({} ids)", ids.len()));
                if at.is_some() || runner.running() {
                    runner.command(Command {
                        at,
                        label: text_label,
                        apply: Box::new(move |e: &mut Particles| {
                            e.remove(&ids);
                            Ok(())
                        }),
                    })?;
                    return Ok(Value::None);
                }
                let (removed, _) = runner.command_now(text_label, move |e| Ok(e.remove(&ids)))?;
                Ok(Value::Int(removed as i64))
            }
            "set_input" => {
                let name = text("name", req_arg(&what, args, kw, 0, "name")?)?;
                let k = meta.input_index(&name)?;
                let unit = match kw.get("unit") {
                    Some(u) => Some(text("unit", u)?),
                    None => input_units.get(&name).cloned(),
                };
                let v = super::in_unit(
                    "value",
                    req_arg(&what, args, kw, 1, "value")?,
                    unit.as_deref(),
                )?;
                if !v.is_finite() {
                    return fail("ValueError", "input value must be finite");
                }
                runner.command(Command {
                    at: super::at_time(kw)?,
                    label: format!("set_input {name}"),
                    apply: Box::new(move |e: &mut Particles| {
                        e.set_input(k, v);
                        Ok(())
                    }),
                })?;
                Ok(Value::None)
            }
            "read" => {
                let name = text("channel", req_arg(&what, args, kw, 0, "channel")?)?;
                let (mut vals, shape, _) =
                    match runner.read_idle(|engine| engine.read_channel(&name)) {
                        Some(channel) => channel?,
                        None => particles::channel_values(&runner.latest().data, &name)?,
                    };
                if let Some(u) = kw.get("unit") {
                    if !matches!(name.as_str(), "position" | "velocity") {
                        return fail("TypeError", "unit= applies to position/velocity only");
                    }
                    let u = text("unit", u)?;
                    let (scale, dims) = unit_scale(&u)?;
                    let want = if name == "position" {
                        units::LENGTH
                    } else {
                        VELOCITY
                    };
                    if dims != want {
                        return fail(
                            "DimensionError",
                            format!("unit `{u}` does not fit channel `{name}`"),
                        );
                    }
                    let f = meta.frame_unit_m / scale;
                    for x in &mut vals {
                        *x *= f;
                    }
                }
                Ok(tensor(shape, vals))
            }
            "snapshot" => {
                let channels = match arg(args, kw, 0, "channels") {
                    Some(v) => texts("channels", v)?,
                    None => Vec::new(),
                };
                let latest = runner.latest();
                let (id, dt) = handle.next_frame(latest.data.time);
                let mut f =
                    particles::frame(&latest.data, &channels, id, dt, runner.take_events())?;
                super::snapshot_stream(&mut f, kw);
                Ok(bytes_value(f.encode()?))
            }
            other => fail(
                "AttributeError",
                format!("physics.particles has no method '{other}'"),
            ),
        }
    }
}

fn kw_or<'a>(args: &'a [Value], kw: &'a Kw, index: usize, name: &str, what: &str) -> R<&'a Value> {
    req_arg(what, args, kw, index, name)
}
