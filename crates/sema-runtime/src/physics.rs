//! `import physics` (docs/PHYSICS.md, decision D160): Sema's binding to the
//! native engines in `crates/sema-physics`.
//!
//! The boundary converts every dimensional argument (a `Quantity`) to the
//! engine's unit system with a dimension check (`DimensionError` names the
//! argument), compiles equations once through `sema-kernel`, and hands the
//! engine to a [`Runner`] that may step it on a background thread. The Sema
//! value is an opaque [`PhysicsHandle`] that never leaves the interpreter
//! thread; only the `Send` engine crosses threads.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use sema_core::span::Span;
use sema_core::units::{self, Dims};
use sema_physics::field::{self, Field, FieldMeta, FieldSpec};
use sema_physics::frame::{self, Frame};
use sema_physics::network::{self, Method, Network, NetworkMeta, NetworkSpec, OutputKernel};
use sema_physics::particles::Particles;
use sema_physics::{Command, Group, JournalEntry, PhysicsError, Runner};

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::{TensorData, TensorVal, Value};

mod particles;

/// The engine behind a handle.
pub enum EngineHandle {
    /// `param_units`: the construction-time `units={param: unit}` entries,
    /// reused by `set_input` when it gets a Quantity without `unit=`.
    Network {
        runner: Runner<Network>,
        meta: Arc<NetworkMeta>,
        param_units: BTreeMap<String, String>,
    },
    Field {
        runner: Runner<Field>,
        meta: Arc<FieldMeta>,
    },
    /// `input_units`: the declared unit of each quantity-valued input.
    Particles {
        runner: Runner<Particles>,
        input_units: BTreeMap<String, String>,
    },
    /// `physics.group(...)`: several engines on one simulated clock. Holds
    /// the member handles so they outlive the group's driver.
    Group {
        group: Group,
        members: Vec<Rc<PhysicsHandle>>,
    },
}

/// A region/source/coupling handed out by id before its (possibly timed)
/// create command has applied.
struct Created {
    /// The create command's `at=` (seconds), if timed.
    at: Option<f64>,
    /// Set by the create command when it lands.
    applied: Arc<AtomicBool>,
}

/// A Sema `physics` handle: the engine runner plus per-handle snapshot
/// bookkeeping (frame counter, time of the previous snapshot).
pub struct PhysicsHandle {
    pub engine: EngineHandle,
    frame_id: Cell<u32>,
    last_snapshot_t: Cell<Option<f64>>,
    sources: RefCell<Vec<Created>>,
    dirichlet: RefCell<Vec<Created>>,
    couplings: RefCell<Vec<Created>>,
}

impl PhysicsHandle {
    fn new(engine: EngineHandle) -> PhysicsHandle {
        PhysicsHandle {
            engine,
            frame_id: Cell::new(0),
            last_snapshot_t: Cell::new(None),
            sources: RefCell::new(Vec::new()),
            dirichlet: RefCell::new(Vec::new()),
            couplings: RefCell::new(Vec::new()),
        }
    }

    pub fn kind(&self) -> &'static str {
        match &self.engine {
            EngineHandle::Network { .. } => "network",
            EngineHandle::Field { .. } => "field",
            EngineHandle::Particles { .. } => "particles",
            EngineHandle::Group { .. } => "group",
        }
    }

    /// `<physics.network cells=… states=…>` / `<physics.field shape=…>`.
    pub fn describe(&self) -> String {
        match &self.engine {
            EngineHandle::Network { meta, .. } => {
                format!(
                    "<physics.network cells={} states={} method={}>",
                    meta.count,
                    meta.states(),
                    meta.method.name()
                )
            }
            EngineHandle::Field { meta, .. } => format!(
                "<physics.field shape={}x{}x{} species={}>",
                meta.shape[0],
                meta.shape[1],
                meta.shape[2],
                meta.species.join(",")
            ),
            EngineHandle::Particles { runner, .. } => {
                let latest = runner.latest();
                match &latest.data.meta {
                    Some(m) => format!(
                        "<physics.particles box={} dynamics={} species={} particles={}>",
                        m.geometry.name(),
                        m.dynamics.name(),
                        m.species.len(),
                        latest.data.id.len()
                    ),
                    None => "<physics.particles>".to_string(),
                }
            }
            EngineHandle::Group { group, .. } => {
                format!(
                    "<physics.group members={} dt_sync={}s>",
                    group.names().join(","),
                    group.dt_sync()
                )
            }
        }
    }

    fn next_frame(&self, t: f64) -> (u32, f64) {
        let id = self.frame_id.get();
        self.frame_id.set(id.wrapping_add(1));
        let dt = self.last_snapshot_t.get().map_or(0.0, |prev| t - prev);
        self.last_snapshot_t.set(Some(t));
        (id, dt)
    }
}

/// Hand out the next id of `list` for a create command queued with `at`;
/// the returned flag is set by the command when it lands.
fn create_id(list: &RefCell<Vec<Created>>, at: Option<f64>) -> (u64, Arc<AtomicBool>) {
    let applied = Arc::new(AtomicBool::new(false));
    let mut list = list.borrow_mut();
    list.push(Created {
        at,
        applied: Arc::clone(&applied),
    });
    ((list.len() - 1) as u64, applied)
}

/// A `set_*` on id `id` of `list` must not land before the create command:
/// with FIFO among due commands it is safe when the create already applied,
/// is untimed, or becomes due at the same boundary as the set or earlier.
/// `now`/`dt`: the engine's published time and step (seconds). Unknown ids
/// read "`owner` has no `what` `id`".
fn check_set(
    list: &RefCell<Vec<Created>>,
    owner: &str,
    what: &str,
    id: i64,
    at: Option<f64>,
    now: f64,
    dt: f64,
) -> R<u64> {
    let list = list.borrow();
    let Some(c) = usize::try_from(id).ok().and_then(|i| list.get(i)) else {
        return fail("ValueError", format!("{owner} has no {what} {id}"));
    };
    if let Some(created) = c.at {
        if !c.applied.load(Ordering::Acquire) {
            // The first boundary at which a command timed `t` is due.
            let boundary = |t: f64| ((t - 0.5 * dt) / dt).ceil();
            let lands = at.unwrap_or(now).max(now);
            if boundary(lands) < boundary(created) {
                return fail(
                    "ValueError",
                    format!(
                        "{what} {id} is created at t = {created} s (queued with at=), so it cannot be changed at t = {lands} s; pass at= no earlier than its creation"
                    ),
                );
            }
        }
    }
    Ok(id as u64)
}

/// Methods a handle answers (attribute lookup binds only these).
pub(crate) fn is_method(handle: &PhysicsHandle, name: &str) -> bool {
    method_names(handle.kind()).any(|method| method == name)
}

pub(crate) fn method_names(kind: &str) -> impl Iterator<Item = &'static str> {
    const COMMON: &[&str] = &[
        "step", "advance", "run", "pause", "stop", "status", "snapshot", "observe", "journal",
    ];
    const NETWORK: &[&str] = &["couple", "set_coupling", "set_input", "set_state", "read"];
    const FIELD: &[&str] = &[
        "dirichlet",
        "set_dirichlet",
        "source",
        "set_source",
        "add_source_amount",
        "sample",
        "slice",
    ];
    const GROUP: &[&str] = &[
        "step", "advance", "run", "pause", "stop", "status", "observe", "members",
    ];
    let (common, specific) = match kind {
        "group" => (&[][..], GROUP),
        "network" => (COMMON, NETWORK),
        "field" => (COMMON, FIELD),
        "particles" => (COMMON, particles::METHODS),
        _ => (&[][..], &[][..]),
    };
    common.iter().chain(specific).copied()
}

/// A typed boundary failure.
struct Fail {
    kind: &'static str,
    message: String,
}

type R<T> = Result<T, Fail>;

fn fail<T>(kind: &'static str, message: impl Into<String>) -> R<T> {
    Err(Fail {
        kind,
        message: message.into(),
    })
}

impl From<PhysicsError> for Fail {
    fn from(e: PhysicsError) -> Fail {
        Fail {
            kind: e.kind,
            message: e.message,
        }
    }
}

impl From<frame::FrameError> for Fail {
    fn from(e: frame::FrameError) -> Fail {
        Fail {
            kind: "PhysicsError",
            message: e.0,
        }
    }
}

struct Kw {
    map: BTreeMap<String, Value>,
}

impl Kw {
    fn new(what: &str, kwargs: Vec<(String, Value)>, allowed: &[&str]) -> R<Kw> {
        let mut map = BTreeMap::new();
        for (k, v) in kwargs {
            if !allowed.contains(&k.as_str()) {
                return fail(
                    "TypeError",
                    format!(
                        "{what} got an unexpected keyword argument '{k}' (accepted: {})",
                        allowed.join(", ")
                    ),
                );
            }
            if map.contains_key(&k) {
                return fail(
                    "TypeError",
                    format!("{what} received duplicate keyword '{k}'"),
                );
            }
            map.insert(k, v);
        }
        Ok(Kw { map })
    }
    fn get(&self, k: &str) -> Option<&Value> {
        self.map.get(k).filter(|v| !matches!(v, Value::None))
    }
    fn req(&self, what: &str, k: &str) -> R<&Value> {
        self.get(k).ok_or_else(|| Fail {
            kind: "TypeError",
            message: format!("{what} requires the keyword argument '{k}'"),
        })
    }
}

/// Positional-or-keyword argument `index`/`name`.
fn arg<'a>(args: &'a [Value], kw: &'a Kw, index: usize, name: &str) -> Option<&'a Value> {
    args.get(index).or_else(|| kw.get(name))
}

fn req_arg<'a>(
    what: &str,
    args: &'a [Value],
    kw: &'a Kw,
    index: usize,
    name: &str,
) -> R<&'a Value> {
    arg(args, kw, index, name).ok_or_else(|| Fail {
        kind: "TypeError",
        message: format!("{what} requires the argument '{name}'"),
    })
}

fn dims_text(d: Dims) -> String {
    units::describe_dims(d)
}

/// A Quantity (or a plain number when `dims` is dimensionless) in SI.
fn si(what: &str, v: &Value, dims: Dims) -> R<f64> {
    if let Some(q) = crate::domains::as_quantity_val(v) {
        if q.dimensions() != dims {
            return fail(
                "DimensionError",
                format!(
                    "{what} must be a {} quantity, got {} ({})",
                    dims_text(dims),
                    v.display(),
                    dims_text(q.dimensions())
                ),
            );
        }
        return Ok(q.value_si());
    }
    match v.as_f64() {
        Some(x) if dims == units::DIMENSIONLESS => Ok(x),
        Some(_) => fail(
            "DimensionError",
            format!(
                "{what} must be a {} quantity (e.g. with a unit literal), got a plain number",
                dims_text(dims)
            ),
        ),
        None => fail(
            "TypeError",
            format!("{what} must be a quantity, got {}", v.type_name()),
        ),
    }
}

fn unit_scale(unit: &str) -> R<(f64, Dims)> {
    units::resolve(unit).map_err(|e| Fail {
        kind: "UnitError",
        message: format!("unit `{unit}`: {e}"),
    })
}

/// A number already in `unit`, or a Quantity converted to `unit`.
fn in_unit(what: &str, v: &Value, unit: Option<&str>) -> R<f64> {
    if let Some(q) = crate::domains::as_quantity_val(v) {
        let Some(unit) = unit else {
            return fail(
                "DimensionError",
                format!("{what} is a quantity ({}), but no engine unit is declared for it — add it to units={{...}}", v.display()),
            );
        };
        let (scale, dims) = unit_scale(unit)?;
        if q.dimensions() != dims {
            return fail(
                "DimensionError",
                format!(
                    "{what} must be in {unit} ({}), got {}",
                    dims_text(dims),
                    v.display()
                ),
            );
        }
        return Ok(q.value_si() / scale);
    }
    v.as_f64().ok_or_else(|| Fail {
        kind: "TypeError",
        message: format!("{what} must be a number or quantity, got {}", v.type_name()),
    })
}

/// A scalar or a flat list/tuple/tensor of numbers (or quantities in `unit`).
fn values(what: &str, v: &Value, unit: Option<&str>) -> R<Vec<f64>> {
    match v {
        Value::Tensor(t) => t.f64s().map(|x| x.to_vec()).ok_or_else(|| Fail {
            kind: "DTypeError",
            message: format!("{what} must be an f64 tensor"),
        }),
        Value::List(items) => items
            .borrow()
            .iter()
            .enumerate()
            .map(|(i, x)| in_unit(&format!("{what}[{i}]"), x, unit))
            .collect(),
        Value::Tuple(items) => items
            .iter()
            .enumerate()
            .map(|(i, x)| in_unit(&format!("{what}[{i}]"), x, unit))
            .collect(),
        other => Ok(vec![in_unit(what, other, unit)?]),
    }
}

/// A list/tuple/tensor of SI quantities of `dims` (or one quantity).
fn si_values(what: &str, v: &Value, dims: Dims) -> R<Vec<f64>> {
    match v {
        Value::List(items) => items
            .borrow()
            .iter()
            .enumerate()
            .map(|(i, x)| si(&format!("{what}[{i}]"), x, dims))
            .collect(),
        Value::Tuple(items) => items
            .iter()
            .enumerate()
            .map(|(i, x)| si(&format!("{what}[{i}]"), x, dims))
            .collect(),
        other => Ok(vec![si(what, other, dims)?]),
    }
}

fn int(what: &str, v: &Value) -> R<i64> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Float(f) if f.fract() == 0.0 && f.is_finite() => Ok(*f as i64),
        other => fail(
            "TypeError",
            format!("{what} must be an int, got {}", other.type_name()),
        ),
    }
}

fn text(what: &str, v: &Value) -> R<String> {
    match v {
        Value::Str(s) => Ok(s.to_string()),
        other => fail(
            "TypeError",
            format!("{what} must be a str, got {}", other.type_name()),
        ),
    }
}

fn texts(what: &str, v: &Value) -> R<Vec<String>> {
    match v {
        Value::List(items) => items.borrow().iter().map(|x| text(what, x)).collect(),
        Value::Tuple(items) => items.iter().map(|x| text(what, x)).collect(),
        other => fail(
            "TypeError",
            format!("{what} must be a list of str, got {}", other.type_name()),
        ),
    }
}

fn dict_entries(what: &str, v: &Value) -> R<Vec<(String, Value)>> {
    match v {
        Value::Dict(d) => {
            let d = d.borrow();
            let entries = d.string_entries().map_err(|_| Fail {
                kind: "TypeError",
                message: format!("{what} keys must be str"),
            })?;
            Ok(entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect())
        }
        other => fail(
            "TypeError",
            format!("{what} must be a dict, got {}", other.type_name()),
        ),
    }
}

/// Rows of a rank-2 tensor or a list of lists: `(rows, width)`.
fn rows(what: &str, v: &Value, width: usize, unit: Option<&str>) -> R<Vec<Vec<f64>>> {
    match v {
        Value::Tensor(t) => {
            let data = t.f64s().ok_or_else(|| Fail {
                kind: "DTypeError",
                message: format!("{what} must be an f64 tensor"),
            })?;
            if t.shape.len() != 2 || t.shape[1] != width {
                return fail(
                    "ShapeError",
                    format!("{what} must have shape [N, {width}], got {}", t.shape_str()),
                );
            }
            Ok(data.chunks(width).map(|r| r.to_vec()).collect())
        }
        Value::List(items) => items
            .borrow()
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let r = values(&format!("{what}[{i}]"), row, unit)?;
                if r.len() != width {
                    return fail(
                        "ShapeError",
                        format!("{what}[{i}] must have {width} entries, got {}", r.len()),
                    );
                }
                Ok(r)
            })
            .collect(),
        other => fail(
            "TypeError",
            format!(
                "{what} must be a list of rows or a rank-2 tensor, got {}",
                other.type_name()
            ),
        ),
    }
}

/// Points as `[x, y, z]` length quantities, or a `[N, 3]` tensor/number
/// rows in `point_unit`; returned in metres.
fn points(what: &str, v: &Value, point_unit: Option<&str>) -> R<Vec<[f64; 3]>> {
    let scale = match point_unit {
        Some(u) => {
            let (scale, dims) = unit_scale(u)?;
            if dims != units::LENGTH {
                return fail(
                    "DimensionError",
                    format!("point_unit must be a length unit, got `{u}`"),
                );
            }
            Some(scale)
        }
        None => None,
    };
    let as_metres = |label: &str, x: &Value| -> R<f64> {
        if crate::domains::as_quantity_val(x).is_some() {
            return si(label, x, units::LENGTH);
        }
        match (x.as_f64(), scale) {
            (Some(n), Some(s)) => Ok(n * s),
            (Some(_), None) => fail(
                "DimensionError",
                format!("{label} is a plain number; give length quantities or point_unit=\"um\""),
            ),
            (None, _) => fail(
                "TypeError",
                format!("{label} must be a length, got {}", x.type_name()),
            ),
        }
    };
    match v {
        Value::Tensor(_) => {
            let Some(s) = scale else {
                return fail("DimensionError", format!("{what} is a tensor of plain numbers; pass point_unit=\"um\" (or a list of length quantities)"));
            };
            Ok(rows(what, v, 3, None)?
                .into_iter()
                .map(|r| [r[0] * s, r[1] * s, r[2] * s])
                .collect())
        }
        Value::List(items) => {
            let items = items.borrow();
            // A single point `[x, y, z]` of scalars, or a list of points.
            let single = items.len() == 3
                && items
                    .iter()
                    .all(|x| !matches!(x, Value::List(_) | Value::Tuple(_)));
            let one = |label: String, p: &Value| -> R<[f64; 3]> {
                let parts: Vec<Value> = match p {
                    Value::List(xs) => xs.borrow().clone(),
                    Value::Tuple(xs) => xs.to_vec(),
                    other => {
                        return fail(
                            "TypeError",
                            format!("{label} must be [x, y, z], got {}", other.type_name()),
                        )
                    }
                };
                if parts.len() != 3 {
                    return fail("ShapeError", format!("{label} must have 3 coordinates"));
                }
                Ok([
                    as_metres(&label, &parts[0])?,
                    as_metres(&label, &parts[1])?,
                    as_metres(&label, &parts[2])?,
                ])
            };
            if single {
                return Ok(vec![one(what.to_string(), v)?]);
            }
            items
                .iter()
                .enumerate()
                .map(|(i, p)| one(format!("{what}[{i}]"), p))
                .collect()
        }
        other => fail(
            "TypeError",
            format!("{what} must be a list of points, got {}", other.type_name()),
        ),
    }
}

fn tensor(shape: Vec<usize>, data: Vec<f64>) -> Value {
    Value::Tensor(Rc::new(TensorVal {
        shape,
        data: TensorData::F64(data),
    }))
}

fn float_dict(entries: Vec<(String, f64)>) -> Value {
    Value::dict(
        entries
            .into_iter()
            .map(|(k, v)| (k, Value::Float(v)))
            .collect(),
    )
}

fn journal_value(entries: Vec<JournalEntry>) -> Value {
    Value::list(
        entries
            .into_iter()
            .map(|e| {
                let mut m = BTreeMap::new();
                m.insert("seq".into(), Value::Int(e.seq as i64));
                m.insert("label".into(), Value::str(e.label));
                m.insert(
                    "at".into(),
                    e.requested_at.map_or(Value::None, Value::Float),
                );
                m.insert("time".into(), Value::Float(e.time));
                m.insert("step".into(), Value::Int(e.step as i64));
                m.insert("error".into(), e.error.map_or(Value::None, Value::str));
                Value::dict(m)
            })
            .collect(),
    )
}

/// A decoded frame as a Sema dict (the reference decoder exposed to Sema).
fn frame_value(f: &Frame) -> Value {
    let mut m = BTreeMap::new();
    m.insert("kind".into(), Value::str(f.kind.name()));
    m.insert("frame_id".into(), Value::Int(f.frame_id as i64));
    m.insert("step".into(), Value::Int(f.step as i64));
    m.insert("t".into(), Value::Float(f.t));
    m.insert("dt_keyframe".into(), Value::Float(f.dt_keyframe));
    m.insert("count".into(), Value::Int(f.count as i64));
    m.insert(
        "schema_hash".into(),
        Value::str(format!("{:016x}", f.schema_hash)),
    );
    m.insert("meta".into(), float_dict(f.meta.clone()));
    let mut channels = BTreeMap::new();
    for c in &f.channels {
        let mut cm = BTreeMap::new();
        cm.insert("unit".into(), Value::str(c.unit.clone()));
        cm.insert("dtype".into(), Value::str(c.data.dtype().name()));
        cm.insert(
            "shape".into(),
            Value::list(c.shape.iter().map(|d| Value::Int(*d as i64)).collect()),
        );
        cm.insert(
            "values".into(),
            tensor(
                c.shape.iter().map(|d| *d as usize).collect(),
                c.data.to_f64(),
            ),
        );
        channels.insert(c.name.clone(), Value::dict(cm));
    }
    m.insert("channels".into(), Value::dict(channels));
    m.insert(
        "events".into(),
        Value::list(
            f.events
                .iter()
                .map(|e| {
                    let mut em = BTreeMap::new();
                    em.insert("t".into(), Value::Float(e.t));
                    em.insert("kind".into(), Value::Int(e.kind as i64));
                    em.insert("a".into(), Value::Int(e.a as i64));
                    em.insert("b".into(), Value::Int(e.b as i64));
                    em.insert(
                        "pos".into(),
                        Value::list(e.pos.iter().map(|p| Value::Float(*p as f64)).collect()),
                    );
                    em.insert(
                        "payload".into(),
                        Value::list(e.payload.iter().map(|p| Value::Float(*p as f64)).collect()),
                    );
                    Value::dict(em)
                })
                .collect(),
        ),
    );
    Value::dict(m)
}

fn bytes_value(b: Vec<u8>) -> Value {
    Value::Bytes(Rc::new(b))
}

impl Interp {
    /// `physics.<op>(...)` module functions.
    pub(crate) fn physics_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let result = match op {
            "network" => self.physics_network(args, kwargs),
            "field" => physics_field(args, kwargs),
            "decode" => physics_decode(args, kwargs),
            "bundle" => physics_bundle(args, kwargs),
            "group" => physics_group(args, kwargs),
            other => match particles::module_op(self, other, &args, kwargs) {
                Some(r) => r,
                None => fail(
                    "NameError",
                    format!("unknown operation 'physics.{other}' (members: particles, network, field, group, periodic, sphere, slab, brownian, langevin, verlet, doi_rate, doi_k_on, decode, bundle)"),
                ),
            },
        };
        match result {
            Ok(v) => Ok(v),
            Err(f) => self.err_at(ctx, span, f.kind, &f.message),
        }
    }

    /// `handle.<method>(...)`.
    pub(crate) fn physics_method(
        &mut self,
        ctx: &Ctx,
        handle: &Rc<PhysicsHandle>,
        method: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let Some(row) = crate::native_registry::physics_member(handle.kind(), method) else {
            return self.err_at(
                ctx,
                span,
                "AttributeError",
                &format!("physics.{} has no method '{method}'", handle.kind()),
            );
        };
        if let Err(message) =
            row.validate_arguments(args.len(), kwargs.iter().map(|(name, _)| name.as_str()))
        {
            return self.err_at(ctx, span, "TypeError", &message);
        }
        let result = match &handle.engine {
            EngineHandle::Network {
                runner,
                meta,
                param_units,
            } => network_method(handle, runner, meta, param_units, method, &args, kwargs),
            EngineHandle::Field { runner, meta } => {
                field_method(handle, runner, meta, method, &args, kwargs)
            }
            EngineHandle::Particles {
                runner,
                input_units,
            } => match method_kw(handle, method, kwargs) {
                Ok(kw) => match common_method(runner, method, &args, &kw) {
                    Ok(Some(v)) => Ok(v),
                    Ok(None) => {
                        self.particles_method(handle, runner, input_units, method, &args, &kw)
                    }
                    Err(e) => Err(e),
                },
                Err(e) => Err(e),
            },
            EngineHandle::Group { group, members } => {
                group_method(handle, group, members, method, &args, kwargs)
            }
        };
        match result {
            Ok(v) => Ok(v),
            Err(f) => self.err_at(ctx, span, f.kind, &f.message),
        }
    }

    fn kernel_for(
        &self,
        what: &str,
        v: &Value,
    ) -> R<(Rc<sema_core::math_ast::EquationDef>, sema_kernel::Kernel)> {
        let Value::Equation(def) = v else {
            return fail(
                "TypeError",
                format!("{what} must be an equation, got {}", v.type_name()),
            );
        };
        let mctx = self.math_ctx_for_equation(def);
        match self.equation_kernel(def, &mctx) {
            Ok(Some(k)) => Ok((def.clone(), k)),
            Ok(None) => {
                let error = sema_kernel::check(def, &|name| mctx.resolve(name))
                    .err()
                    .map_or_else(
                        || format!("`{}` is outside the kernel fragment", def.name),
                        |e| e.to_string(),
                    );
                fail(
                    "KernelError",
                    format!("{what} requires a kernel-able equation; {error}"),
                )
            }
            Err(e) => fail("KernelError", e.to_string()),
        }
    }

    fn physics_network(&mut self, args: Vec<Value>, kwargs: Vec<(String, Value)>) -> R<Value> {
        const W: &str = "physics.network";
        if !args.is_empty() {
            return fail("TypeError", format!("{W} takes keyword arguments only"));
        }
        let kw = Kw::new(W, kwargs, module_keywords("network"))?;
        let (def, kernel) = self.kernel_for("rhs", kw.req(W, "rhs")?)?;
        if def.params.len() < 2 {
            return fail(
                "KernelError",
                format!(
                    "rhs `{}` must have the form f(t: f64, y: Vec[f64], params...)",
                    def.name
                ),
            );
        }
        let count = int("count", kw.req(W, "count")?)?;
        if count < 1 {
            return fail("ValueError", "count must be at least 1");
        }
        let n = count as usize;
        let s = match kernel.result_shape() {
            sema_kernel::ResultShape::List(k) | sema_kernel::ResultShape::Vector(k) => k,
            sema_kernel::ResultShape::Scalar => {
                return fail(
                    "KernelError",
                    format!("rhs `{}` returns a scalar, not a derivative list", def.name),
                )
            }
        };
        let param_names: Vec<String> = def.params[2..].iter().map(|p| p.name.clone()).collect();
        let p = param_names.len();
        if s == 0 {
            return fail(
                "ValueError",
                format!(
                    "rhs `{}` returns no derivatives; a network needs at least one state",
                    def.name
                ),
            );
        }
        // Before any allocation: count × (states + params) values.
        sema_physics::check_size(
            "network count × (states + parameters)",
            n,
            s + p,
            sema_physics::MAX_STATE_VALUES,
        )?;
        let rhs = kernel.rhs_fn(s, p).map_err(|e| Fail {
            kind: "KernelError",
            message: e.to_string(),
        })?;
        // Units: `time_unit` for t and dt; `units` per parameter name.
        let time_unit = match kw.get("time_unit") {
            Some(v) => text("time_unit", v)?,
            None => "s".to_string(),
        };
        let (tu, tdims) = unit_scale(&time_unit)?;
        if tdims != units::TIME {
            return fail(
                "DimensionError",
                format!("time_unit must be a time unit, got `{time_unit}`"),
            );
        }
        let dt = si("dt", kw.req(W, "dt")?, units::TIME)? / tu;
        let mut param_units: BTreeMap<String, String> = BTreeMap::new();
        if let Some(u) = kw.get("units") {
            for (k, v) in dict_entries("units", u)? {
                if !param_names.contains(&k) {
                    return fail(
                        "ValueError",
                        format!(
                            "units names `{k}`, which is not a parameter of `{}`",
                            def.name
                        ),
                    );
                }
                let unit = text("units value", &v)?;
                unit_scale(&unit)?;
                param_units.insert(k, unit);
            }
        }
        // State: [N, S], [S] (broadcast) or a flat list.
        let state_v = kw.req(W, "state")?;
        let flat = match state_v {
            Value::List(items)
                if items
                    .borrow()
                    .first()
                    .is_some_and(|x| matches!(x, Value::List(_) | Value::Tuple(_))) =>
            {
                rows("state", state_v, s, None)?.concat()
            }
            other => values("state", other, None)?,
        };
        let state = if flat.len() == s {
            flat.repeat(n)
        } else if flat.len() == n * s {
            flat
        } else {
            return fail("ShapeError", format!("state must hold {s} values (one row, broadcast) or count × {s} = {} values, got {}", n * s, flat.len()));
        };
        // Params: every rhs parameter by name; scalar (broadcast) or per cell.
        let entries = dict_entries("params", kw.req(W, "params")?)?;
        let mut params = vec![0.0; n * p];
        for (k, v) in &entries {
            let Some(j) = param_names.iter().position(|x| x == k) else {
                return fail(
                    "ValueError",
                    format!(
                        "params names `{k}`, which is not a parameter of `{}` ({})",
                        def.name,
                        param_names.join(", ")
                    ),
                );
            };
            let vals = values(
                &format!("params[\"{k}\"]"),
                v,
                param_units.get(k).map(String::as_str),
            )?;
            if vals.len() != 1 && vals.len() != n {
                return fail(
                    "ShapeError",
                    format!(
                        "params[\"{k}\"] must be one value or one per cell ({n}), got {}",
                        vals.len()
                    ),
                );
            }
            for i in 0..n {
                params[i * p + j] = vals[if vals.len() == 1 { 0 } else { i }];
            }
        }
        let missing: Vec<&String> = param_names
            .iter()
            .filter(|x| !entries.iter().any(|(k, _)| k == *x))
            .collect();
        if !missing.is_empty() {
            return fail(
                "ValueError",
                format!(
                    "params is missing {}",
                    missing
                        .iter()
                        .map(|m| format!("`{m}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            );
        }
        let state_names = match kw.get("names") {
            Some(v) => {
                let names = texts("names", v)?;
                if names.len() != s {
                    return fail(
                        "ShapeError",
                        format!("names must name all {s} states, got {}", names.len()),
                    );
                }
                names
            }
            None => (0..s).map(|j| format!("y{j}")).collect(),
        };
        let state_units = match kw.get("state_units") {
            Some(v) => {
                let u = texts("state_units", v)?;
                if u.len() != s {
                    return fail(
                        "ShapeError",
                        format!("state_units must give all {s} states, got {}", u.len()),
                    );
                }
                u
            }
            None => vec![String::new(); s],
        };
        let output = match kw.get("outputs") {
            Some(v) => {
                let (odef, okernel) = self.kernel_for("outputs", v)?;
                if odef.params.len() < 2 {
                    return fail(
                        "KernelError",
                        format!(
                            "outputs `{}` must have the form g(t: f64, y: Vec[f64], params...)",
                            odef.name
                        ),
                    );
                }
                let k = match okernel.result_shape() {
                    sema_kernel::ResultShape::List(k) | sema_kernel::ResultShape::Vector(k) => k,
                    sema_kernel::ResultShape::Scalar => {
                        return fail(
                            "KernelError",
                            format!(
                                "outputs `{}` must return a list, e.g. `return [rate]`",
                                odef.name
                            ),
                        )
                    }
                };
                let mut index = Vec::new();
                for prm in &odef.params[2..] {
                    let Some(j) = param_names.iter().position(|x| *x == prm.name) else {
                        return fail(
                            "ValueError",
                            format!(
                                "outputs parameter `{}` is not a network parameter",
                                prm.name
                            ),
                        );
                    };
                    index.push(j);
                }
                let f = okernel.rhs_fn(s, index.len()).map_err(|e| Fail {
                    kind: "KernelError",
                    message: e.to_string(),
                })?;
                let names = texts("output_names", kw.req(W, "output_names")?)?;
                if names.len() != k {
                    return fail(
                        "ShapeError",
                        format!(
                            "outputs returns {k} value(s) but output_names has {}",
                            names.len()
                        ),
                    );
                }
                let units = match kw.get("output_units") {
                    Some(v) => texts("output_units", v)?,
                    None => vec![String::new(); k],
                };
                if units.len() != k {
                    return fail(
                        "ShapeError",
                        format!("output_units must give all {k} outputs"),
                    );
                }
                Some(OutputKernel {
                    f,
                    names,
                    units,
                    param_index: index,
                })
            }
            None => {
                if kw.get("output_names").is_some() || kw.get("output_units").is_some() {
                    return fail(
                        "TypeError",
                        "output_names/output_units need outputs=<equation>",
                    );
                }
                None
            }
        };
        let method = Method::parse(&match kw.get("method") {
            Some(v) => text("method", v)?,
            None => "heun".into(),
        })?;
        let net = Network::new(NetworkSpec {
            rhs,
            count: n,
            state_names,
            state_units,
            state,
            param_names,
            params,
            method,
            dt,
            time_unit,
            time_unit_seconds: tu,
            output,
        })?;
        let meta = Arc::clone(net.meta());
        Ok(Value::Physics(Rc::new(PhysicsHandle::new(
            EngineHandle::Network {
                runner: Runner::new(net),
                meta,
                param_units,
            },
        ))))
    }
}

/// `physics.group(members, dt_sync=None)`: `members` is a list of engine
/// handles (named by kind: `network`, `field`, `particles`, suffixed with
/// their index when a kind repeats) or a dict `{name: handle}`.
fn physics_group(args: Vec<Value>, kwargs: Vec<(String, Value)>) -> R<Value> {
    const W: &str = "physics.group";
    let kw = Kw::new(W, kwargs, module_keywords("group"))?;
    let members_v = req_arg(W, &args, &kw, 0, "members")?;
    if args.len() > 1 {
        return fail(
            "TypeError",
            format!("{W} takes one positional argument (members); give dt_sync= by keyword"),
        );
    }
    let as_handle = |what: &str, v: &Value| -> R<Rc<PhysicsHandle>> {
        match v {
            Value::Physics(h) if !matches!(h.engine, EngineHandle::Group { .. }) => {
                Ok(Rc::clone(h))
            }
            Value::Physics(_) => fail(
                "TypeError",
                format!("{what} is a physics.group; groups do not nest"),
            ),
            other => fail(
                "TypeError",
                format!(
                    "{what} must be a physics engine handle, got {}",
                    other.type_name()
                ),
            ),
        }
    };
    let named: Vec<(String, Rc<PhysicsHandle>)> = match members_v {
        Value::Dict(_) => dict_entries("members", members_v)?
            .into_iter()
            .map(|(k, v)| Ok((k.clone(), as_handle(&format!("members[\"{k}\"]"), &v)?)))
            .collect::<R<_>>()?,
        Value::List(_) | Value::Tuple(_) => {
            let items: Vec<Value> = match members_v {
                Value::List(xs) => xs.borrow().clone(),
                Value::Tuple(xs) => xs.to_vec(),
                _ => unreachable!("matched list or tuple"),
            };
            let handles: Vec<Rc<PhysicsHandle>> = items
                .iter()
                .enumerate()
                .map(|(i, v)| as_handle(&format!("members[{i}]"), v))
                .collect::<R<_>>()?;
            handles
                .iter()
                .enumerate()
                .map(|(i, h)| {
                    let repeats = handles.iter().filter(|o| o.kind() == h.kind()).count() > 1;
                    let name = if repeats {
                        format!("{}{i}", h.kind())
                    } else {
                        h.kind().to_string()
                    };
                    (name, Rc::clone(h))
                })
                .collect()
        }
        other => {
            return fail(
                "TypeError",
                format!(
                "{W} members must be a list of engine handles or a dict {{name: handle}}, got {}",
                other.type_name()
            ),
            )
        }
    };
    for (i, (name, h)) in named.iter().enumerate() {
        if named[..i].iter().any(|(_, o)| Rc::ptr_eq(o, h)) {
            return fail(
                "ValueError",
                format!("{W}: member `{name}` is listed twice"),
            );
        }
    }
    let dt_sync = kw
        .get("dt_sync")
        .map(|v| si("dt_sync", v, units::TIME))
        .transpose()?;
    let members = named
        .iter()
        .map(|(name, h)| {
            let m = match &h.engine {
                EngineHandle::Network { runner, .. } => runner.member(),
                EngineHandle::Field { runner, .. } => runner.member(),
                EngineHandle::Particles { runner, .. } => runner.member(),
                EngineHandle::Group { .. } => unreachable!("groups rejected above"),
            };
            (name.clone(), m)
        })
        .collect();
    let group = Group::new(members, dt_sync)?;
    Ok(Value::Physics(Rc::new(PhysicsHandle::new(
        EngineHandle::Group {
            group,
            members: named.into_iter().map(|(_, h)| h).collect(),
        },
    ))))
}

fn group_method(
    handle: &PhysicsHandle,
    group: &Group,
    members: &[Rc<PhysicsHandle>],
    method: &str,
    args: &[Value],
    kwargs: Vec<(String, Value)>,
) -> R<Value> {
    let kw = method_kw(handle, method, kwargs)?;
    Ok(match method {
        "step" => {
            let n = match args.first().or_else(|| kw.get("n")) {
                Some(v) => int("n", v)?,
                None => 1,
            };
            if n < 0 {
                return fail("ValueError", "step count must be non-negative");
            }
            group.step(n as u64)?;
            Value::None
        }
        "advance" => {
            let d = si(
                "duration",
                req_arg("advance", args, &kw, 0, "duration")?,
                units::TIME,
            )?;
            Value::Int(group.advance(d)? as i64)
        }
        "run" => {
            let rate = si(
                "rate (simulated time per wall second)",
                req_arg("run", args, &kw, 0, "rate")?,
                units::DIMENSIONLESS,
            )?;
            group.run(rate)?;
            Value::None
        }
        "pause" => {
            group.pause();
            Value::None
        }
        "stop" => {
            group.stop();
            Value::None
        }
        "status" => Value::str(group.status()),
        "observe" => float_dict(group.observe()),
        "members" => Value::dict(
            group
                .names()
                .iter()
                .zip(members)
                .map(|(n, h)| (n.clone(), Value::Physics(Rc::clone(h))))
                .collect(),
        ),
        other => {
            return fail(
                "AttributeError",
                format!("physics.group has no method '{other}'"),
            )
        }
    })
}

fn physics_field(args: Vec<Value>, kwargs: Vec<(String, Value)>) -> R<Value> {
    const W: &str = "physics.field";
    if !args.is_empty() {
        return fail("TypeError", format!("{W} takes keyword arguments only"));
    }
    let kw = Kw::new(W, kwargs, module_keywords("field"))?;
    let shape_v = values("shape", kw.req(W, "shape")?, None)?;
    if shape_v.len() != 3 || shape_v.iter().any(|x| x.fract() != 0.0 || *x < 1.0) {
        return fail("ShapeError", "shape must be [nx, ny, nz] positive integers");
    }
    let shape = [
        shape_v[0] as usize,
        shape_v[1] as usize,
        shape_v[2] as usize,
    ];
    let spacing = si("spacing", kw.req(W, "spacing")?, units::LENGTH)?;
    let dt = si("dt", kw.req(W, "dt")?, units::TIME)?;
    let diffusivity: Dims = [2, 0, -1, 0, 0, 0, 0];
    let concentration: Dims = [-3, 0, 0, 0, 0, 1, 0];
    let species: Vec<(String, f64)> = dict_entries("species", kw.req(W, "species")?)?
        .into_iter()
        .map(|(k, v)| {
            Ok((
                k.clone(),
                si(
                    &format!("species[\"{k}\"] (diffusion coefficient)"),
                    &v,
                    diffusivity,
                )?,
            ))
        })
        .collect::<R<_>>()?;
    let mut initial = vec![0.0; species.len()];
    if let Some(v) = kw.get("initial") {
        for (k, c) in dict_entries("initial", v)? {
            let Some(j) = species.iter().position(|(n, _)| *n == k) else {
                return fail(
                    "ValueError",
                    format!("initial names `{k}`, which is not a species"),
                );
            };
            initial[j] = si(&format!("initial[\"{k}\"]"), &c, concentration)?;
        }
    }
    let origin = match kw.get("origin") {
        Some(v) => {
            let p = points("origin", v, None)?;
            if p.len() != 1 {
                return fail("ShapeError", "origin must be one point [x, y, z]");
            }
            p[0]
        }
        None => [0.0; 3],
    };
    let f = Field::new(FieldSpec {
        shape,
        spacing,
        origin,
        species,
        initial,
        dt,
    })?;
    let meta = Arc::clone(f.meta());
    Ok(Value::Physics(Rc::new(PhysicsHandle::new(
        EngineHandle::Field {
            runner: Runner::new(f),
            meta,
        },
    ))))
}

fn physics_decode(args: Vec<Value>, kwargs: Vec<(String, Value)>) -> R<Value> {
    if !kwargs.is_empty() || args.len() != 1 {
        return fail("TypeError", "physics.decode expects one bytes argument");
    }
    let Value::Bytes(b) = &args[0] else {
        return fail(
            "TypeError",
            format!("physics.decode expects bytes, got {}", args[0].type_name()),
        );
    };
    let frames = frame::decode_bundle(b)?;
    Ok(Value::list(frames.iter().map(frame_value).collect()))
}

fn physics_bundle(args: Vec<Value>, kwargs: Vec<(String, Value)>) -> R<Value> {
    if !kwargs.is_empty() || args.len() != 1 {
        return fail("TypeError", "physics.bundle expects one list of frames");
    }
    let items: Vec<Value> = match &args[0] {
        Value::List(items) => items.borrow().clone(),
        Value::Tuple(items) => items.to_vec(),
        other => {
            return fail(
                "TypeError",
                format!(
                    "physics.bundle expects a list of bytes frames, got {}",
                    other.type_name()
                ),
            )
        }
    };
    let mut frames: Vec<Rc<Vec<u8>>> = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        match item {
            Value::Bytes(b) => frames.push(Rc::clone(b)),
            other => {
                return fail(
                    "TypeError",
                    format!(
                        "physics.bundle element {i} must be bytes, got {}",
                        other.type_name()
                    ),
                )
            }
        }
    }
    let refs: Vec<&[u8]> = frames.iter().map(|b| b.as_slice()).collect();
    Ok(bytes_value(frame::bundle(&refs)?))
}

/// `at=` (simulated time) on queued commands.
fn at_time(kw: &Kw) -> R<Option<f64>> {
    kw.get("at").map(|v| si("at", v, units::TIME)).transpose()
}

/// Methods shared by every engine kind.
fn common_method<E: sema_physics::Engine>(
    runner: &Runner<E>,
    method: &str,
    args: &[Value],
    kw: &Kw,
) -> R<Option<Value>> {
    let v = match method {
        "step" => {
            let n = match args.first().or_else(|| kw.get("n")) {
                Some(v) => int("n", v)?,
                None => 1,
            };
            if n < 0 {
                return fail("ValueError", "step count must be non-negative");
            }
            runner.step(n as u64)?;
            Value::None
        }
        "advance" => {
            let d = si(
                "duration",
                req_arg("advance", args, kw, 0, "duration")?,
                units::TIME,
            )?;
            Value::Int(runner.advance(d)? as i64)
        }
        "run" => {
            let rate = si(
                "rate (simulated time per wall second)",
                req_arg("run", args, kw, 0, "rate")?,
                units::DIMENSIONLESS,
            )?;
            runner.run(rate)?;
            Value::None
        }
        "pause" => {
            runner.pause()?;
            Value::None
        }
        "stop" => {
            runner.stop()?;
            Value::None
        }
        "status" => Value::str(runner.status()),
        "observe" => float_dict(runner.observe()),
        "journal" => journal_value(runner.journal()),
        _ => return Ok(None),
    };
    Ok(Some(v))
}

/// Canonical accepted names, shared by dispatch and the native registry.
pub(crate) fn method_keywords(kind: &str, method: &str) -> &'static [&'static str] {
    match (method, kind) {
        ("step", _) => &["n"],
        ("advance", _) => &["duration"],
        ("run", _) => &["rate"],
        (_, "particles") => particles::allowed(method),
        ("snapshot", "field") => &["channels", "stride", "stream_id", "entity_id", "generation"],
        ("snapshot", _) => &["channels", "stream_id", "entity_id", "generation"],
        ("couple", _) => &["state", "edges", "conductance", "capacitance", "unit", "at"],
        ("set_coupling", _) => &["id", "scale", "at"],
        ("set_input" | "set_state", _) => &["name", "value", "unit", "at"],
        ("read", _) => &["channel"],
        ("dirichlet", _) => &[
            "species",
            "value",
            "mask",
            "voxels",
            "points",
            "point_unit",
            "at",
        ],
        ("set_dirichlet", _) => &["id", "value", "at"],
        ("source", _) => &[
            "species",
            "rate",
            "mask",
            "voxels",
            "point",
            "points",
            "point_unit",
            "at",
        ],
        ("set_source", _) => &["id", "rate", "at"],
        ("add_source_amount", _) => &["id", "amount", "at"],
        ("sample", _) => &["species", "points", "point_unit", "unit"],
        ("slice", _) => &["species", "axis", "index", "unit"],
        _ => &[],
    }
}

pub(crate) fn module_keywords(operation: &str) -> &'static [&'static str] {
    match operation {
        "network" => &[
            "rhs",
            "count",
            "state",
            "params",
            "method",
            "dt",
            "time_unit",
            "names",
            "state_units",
            "units",
            "outputs",
            "output_names",
            "output_units",
        ],
        "field" => &["shape", "spacing", "species", "dt", "initial", "origin"],
        "group" => &["members", "dt_sync"],
        "particles" => &[
            "box",
            "dynamics",
            "seed",
            "frame_unit",
            "stride",
            "output_interval",
            "inputs",
            "units",
        ],
        "periodic" => &["lx", "ly", "lz"],
        "sphere" => &["radius", "wall", "wall_params", "wall_cutoff", "wall_shift"],
        "slab" => &[
            "lx",
            "ly",
            "lz",
            "wall",
            "wall_params",
            "wall_cutoff",
            "wall_shift",
        ],
        "brownian" => &["temperature", "dt"],
        "langevin" => &["temperature", "friction", "dt"],
        "verlet" => &["dt"],
        "doi_rate" => &["k_on", "d_a", "d_b", "radius"],
        "doi_k_on" => &["rate", "d_a", "d_b", "radius"],
        _ => &[],
    }
}

fn method_kw(handle: &PhysicsHandle, method: &str, kwargs: Vec<(String, Value)>) -> R<Kw> {
    let allowed = method_keywords(handle.kind(), method);
    let kw = Kw::new(&format!("{}.{method}", handle.kind()), kwargs, allowed)?;
    if method == "snapshot" {
        for name in ["stream_id", "entity_id", "generation"] {
            if let Some(value) = kw.get(name) {
                let id = int(name, value)?;
                if !(0..=u32::MAX as i64).contains(&id) {
                    return fail(
                        "ValueError",
                        format!("{name} must be an unsigned 32-bit integer"),
                    );
                }
            }
        }
    }
    Ok(kw)
}

fn channels_arg(args: &[Value], kw: &Kw) -> R<Vec<String>> {
    match arg(args, kw, 0, "channels") {
        Some(v) => texts("channels", v),
        None => Ok(Vec::new()),
    }
}

fn snapshot_stream(frame: &mut sema_physics::frame::Frame, kw: &Kw) {
    for name in ["stream_id", "entity_id", "generation"] {
        if let Some(Value::Int(id)) = kw.get(name) {
            frame.meta.push((name.into(), *id as f64));
        }
    }
}

fn network_method(
    handle: &PhysicsHandle,
    runner: &Runner<Network>,
    meta: &Arc<NetworkMeta>,
    param_units: &BTreeMap<String, String>,
    method: &str,
    args: &[Value],
    kwargs: Vec<(String, Value)>,
) -> R<Value> {
    let kw = method_kw(handle, method, kwargs)?;
    if let Some(v) = common_method(runner, method, args, &kw)? {
        return Ok(v);
    }
    match method {
        "snapshot" => {
            let channels = channels_arg(args, &kw)?;
            let latest = runner.latest();
            let (id, dt) = handle.next_frame(latest.time);
            let mut f = network::frame(&latest, &channels, id, dt, runner.take_events())?;
            snapshot_stream(&mut f, &kw);
            Ok(bytes_value(f.encode()?))
        }
        "read" => {
            let name = text("channel", req_arg("read", args, &kw, 0, "channel")?)?;
            let latest = runner.latest();
            let (vals, _) =
                network::channel_values(&latest.data, latest.step as f64 * meta.dt, &name)?;
            Ok(tensor(vec![vals.len()], vals))
        }
        "couple" => {
            let state_v = req_arg("couple", args, &kw, 0, "state")?;
            let state = match state_v {
                Value::Str(s) => meta.state_index(s).ok_or_else(|| Fail {
                    kind: "ValueError",
                    message: format!("network has no state `{s}`"),
                })?,
                other => {
                    let j = int("state", other)?;
                    if j < 0 {
                        return fail("ValueError", "state index must be non-negative");
                    }
                    j as usize
                }
            };
            let edge_rows = rows("edges", req_arg("couple", args, &kw, 1, "edges")?, 2, None)?;
            let mut edges = Vec::with_capacity(edge_rows.len());
            for (k, r) in edge_rows.iter().enumerate() {
                if r.iter()
                    .any(|x| x.fract() != 0.0 || *x < 0.0 || *x > u32::MAX as f64)
                {
                    return fail(
                        "ValueError",
                        format!("edge {k} must hold two non-negative cell indices"),
                    );
                }
                edges.push((r[0] as u32, r[1] as u32));
            }
            let siemens: Dims = [-2, -1, 3, 2, 0, 0, 0];
            let farad: Dims = [-2, -1, 4, 2, 0, 0, 0];
            let g_v = req_arg("couple", args, &kw, 2, "conductance")?;
            let conductance =
                match (g_v, kw.get("unit")) {
                    (Value::Tensor(_), Some(u)) | (Value::List(_), Some(u)) => {
                        let u = text("unit", u)?;
                        let (scale, dims) = unit_scale(&u)?;
                        if dims != siemens {
                            return fail(
                                "DimensionError",
                                format!("conductance unit must be a conductance (S), got `{u}`"),
                            );
                        }
                        values("conductance", g_v, None)?
                            .into_iter()
                            .map(|g| g * scale)
                            .collect()
                    }
                    (Value::Tensor(_), None) => return fail(
                        "DimensionError",
                        "a conductance tensor needs unit=\"pS\" (or pass conductance quantities)",
                    ),
                    _ => si_values("conductance", g_v, siemens)?,
                };
            let capacitance = si_values(
                "capacitance",
                req_arg("couple", args, &kw, 3, "capacitance")?,
                farad,
            )?;
            Network::check_coupling(meta, state, &edges, &conductance, &capacitance)?;
            let at = at_time(&kw)?;
            let (id, applied) = create_id(&handle.couplings, at);
            let label = format!(
                "couple {id} {} ({} edges)",
                meta.state_names[state],
                edges.len()
            );
            runner.command(Command {
                at,
                label,
                apply: Box::new(move |net: &mut Network| {
                    net.couple(id, state, &edges, &conductance, &capacitance)?;
                    applied.store(true, Ordering::Release);
                    Ok(())
                }),
            })?;
            Ok(Value::Int(id as i64))
        }
        "set_coupling" => {
            let id = int("id", req_arg("set_coupling", args, &kw, 0, "id")?)?;
            let scale = in_unit(
                "scale",
                req_arg("set_coupling", args, &kw, 1, "scale")?,
                None,
            )?;
            if !(scale.is_finite() && scale >= 0.0) {
                return fail(
                    "ValueError",
                    format!("coupling scale must be finite and non-negative, got {scale}"),
                );
            }
            let at = at_time(&kw)?;
            let id = check_set(
                &handle.couplings,
                "network",
                "coupling",
                id,
                at,
                runner.latest().time,
                meta.dt * meta.time_unit_seconds,
            )?;
            runner.command(Command {
                at,
                label: format!("set_coupling {id} scale {scale}"),
                apply: Box::new(move |net: &mut Network| net.set_coupling_scale(id, scale)),
            })?;
            Ok(Value::None)
        }
        "set_input" | "set_state" => {
            let name = text("name", req_arg(method, args, &kw, 0, "name")?)?;
            let index = if method == "set_input" {
                meta.param_index(&name).ok_or_else(|| Fail {
                    kind: "ValueError",
                    message: format!(
                        "network has no input/parameter `{name}` ({})",
                        meta.param_names.join(", ")
                    ),
                })?
            } else {
                meta.state_index(&name).ok_or_else(|| Fail {
                    kind: "ValueError",
                    message: format!(
                        "network has no state `{name}` ({})",
                        meta.state_names.join(", ")
                    ),
                })?
            };
            // A Quantity converts to `unit=`, else to the construction-time
            // unit: `units={...}` for parameters, `state_units=[...]` for states.
            let unit = match kw.get("unit") {
                Some(u) => Some(text("unit", u)?),
                None if method == "set_input" => param_units.get(&name).cloned(),
                None => Some(meta.state_units[index].clone()).filter(|u| !u.is_empty()),
            };
            let vals = values(
                "value",
                req_arg(method, args, &kw, 1, "value")?,
                unit.as_deref(),
            )?;
            if vals.len() != 1 && vals.len() != meta.count {
                return fail(
                    "ShapeError",
                    format!(
                        "{method} value must be one value or one per cell ({}), got {}",
                        meta.count,
                        vals.len()
                    ),
                );
            }
            if let Some(i) = vals.iter().position(|v| !v.is_finite()) {
                return fail("ValueError", format!("{method} value[{i}] is not finite"));
            }
            let at = at_time(&kw)?;
            let apply: sema_physics::engine::Apply<Network> = if method == "set_input" {
                Box::new(move |net: &mut Network| net.set_param(index, &vals))
            } else {
                Box::new(move |net: &mut Network| net.set_state(index, &vals))
            };
            runner.command(Command {
                at,
                label: format!("{method} {name}"),
                apply,
            })?;
            Ok(Value::None)
        }
        other => fail(
            "AttributeError",
            format!("physics.network has no method '{other}'"),
        ),
    }
}

/// Voxel selection: `mask=` bool tensor [nx, ny, nz], `voxels=` [[i, j, k]...],
/// or `points=`/`point=` positions (the voxels containing them).
fn voxel_selection(meta: &FieldMeta, kw: &Kw) -> R<Vec<u32>> {
    let mut chosen = Vec::new();
    let mut given = 0;
    if let Some(m) = kw.get("mask") {
        given += 1;
        let Value::Tensor(t) = m else {
            return fail(
                "TypeError",
                "mask must be a bool tensor of the field's shape",
            );
        };
        let bits = t.bools().ok_or_else(|| Fail {
            kind: "DTypeError",
            message: "mask must be a bool tensor".into(),
        })?;
        if t.shape != meta.shape.to_vec() {
            return fail(
                "ShapeError",
                format!(
                    "mask shape {} must equal the field shape {:?}",
                    t.shape_str(),
                    meta.shape
                ),
            );
        }
        chosen.extend(
            bits.iter()
                .enumerate()
                .filter(|(_, b)| **b != 0)
                .map(|(i, _)| i as u32),
        );
    }
    if let Some(v) = kw.get("voxels") {
        given += 1;
        for (k, r) in rows("voxels", v, 3, None)?.iter().enumerate() {
            if r.iter()
                .enumerate()
                .any(|(a, x)| x.fract() != 0.0 || *x < 0.0 || *x >= meta.shape[a] as f64)
            {
                return fail(
                    "ValueError",
                    format!(
                        "voxels[{k}] = {r:?} is outside the field shape {:?}",
                        meta.shape
                    ),
                );
            }
            chosen.push(meta.index(r[0] as usize, r[1] as usize, r[2] as usize) as u32);
        }
    }
    let point_unit = kw
        .get("point_unit")
        .map(|u| text("point_unit", u))
        .transpose()?;
    for key in ["points", "point"] {
        if let Some(v) = kw.get(key) {
            given += 1;
            for p in points(key, v, point_unit.as_deref())? {
                chosen.push(meta.voxel_at(p)? as u32);
            }
        }
    }
    if given != 1 {
        return fail(
            "TypeError",
            "select voxels with exactly one of mask=, voxels=, point= or points=",
        );
    }
    if chosen.is_empty() {
        return fail("ValueError", "the voxel selection is empty");
    }
    Ok(chosen)
}

fn concentration_unit(kw: &Kw) -> R<(String, f64)> {
    let unit = match kw.get("unit") {
        Some(u) => text("unit", u)?,
        None => "mM".to_string(),
    };
    let (scale, dims) = unit_scale(&unit)?;
    if dims != [-3, 0, 0, 0, 0, 1, 0] {
        return fail(
            "DimensionError",
            format!("unit must be a concentration unit, got `{unit}`"),
        );
    }
    Ok((unit, scale))
}

fn field_method(
    handle: &PhysicsHandle,
    runner: &Runner<Field>,
    meta: &Arc<FieldMeta>,
    method: &str,
    args: &[Value],
    kwargs: Vec<(String, Value)>,
) -> R<Value> {
    let kw = method_kw(handle, method, kwargs)?;
    if let Some(v) = common_method(runner, method, args, &kw)? {
        return Ok(v);
    }
    let concentration: Dims = [-3, 0, 0, 0, 0, 1, 0];
    let amount_rate: Dims = [0, 0, -1, 0, 0, 1, 0];
    let species_of = |i: usize| -> R<usize> {
        let name = text("species", req_arg(method, args, &kw, i, "species")?)?;
        Ok(meta.species_index(&name)?)
    };
    match method {
        "snapshot" => {
            let channels = channels_arg(args, &kw)?;
            let stride = match kw.get("stride") {
                Some(v) => int("stride", v)?,
                None => 1,
            };
            if stride < 1 {
                return fail("ValueError", "stride must be at least 1");
            }
            let latest = runner.latest();
            let (id, dt) = handle.next_frame(latest.time);
            let mut f = field::frame(
                &latest,
                &channels,
                stride as usize,
                id,
                dt,
                runner.take_events(),
            )?;
            snapshot_stream(&mut f, &kw);
            Ok(bytes_value(f.encode()?))
        }
        "dirichlet" => {
            let sp = species_of(0)?;
            let value = si(
                "value",
                req_arg("dirichlet", args, &kw, 1, "value")?,
                concentration,
            )?;
            let voxels = voxel_selection(meta, &kw)?;
            let at = at_time(&kw)?;
            let (id, applied) = create_id(&handle.dirichlet, at);
            runner.command(Command {
                at,
                label: format!(
                    "dirichlet {id} {} ({} voxels)",
                    meta.species[sp],
                    voxels.len()
                ),
                apply: Box::new(move |f: &mut Field| {
                    f.add_dirichlet(id, sp, voxels, value)?;
                    applied.store(true, Ordering::Release);
                    Ok(())
                }),
            })?;
            Ok(Value::Int(id as i64))
        }
        "set_dirichlet" => {
            let id = int("id", req_arg("set_dirichlet", args, &kw, 0, "id")?)?;
            let value = si(
                "value",
                req_arg("set_dirichlet", args, &kw, 1, "value")?,
                concentration,
            )?;
            let at = at_time(&kw)?;
            let id = check_set(
                &handle.dirichlet,
                "field",
                "Dirichlet region",
                id,
                at,
                runner.latest().time,
                meta.dt,
            )?;
            runner.command(Command {
                at,
                label: format!("set_dirichlet {id}"),
                apply: Box::new(move |f: &mut Field| f.set_dirichlet_value(id, value)),
            })?;
            Ok(Value::None)
        }
        "source" => {
            let sp = species_of(0)?;
            let rate = si(
                "rate",
                req_arg("source", args, &kw, 1, "rate")?,
                amount_rate,
            )?;
            let voxels = voxel_selection(meta, &kw)?;
            let at = at_time(&kw)?;
            let (id, applied) = create_id(&handle.sources, at);
            runner.command(Command {
                at,
                label: format!("source {id} {} ({} voxels)", meta.species[sp], voxels.len()),
                apply: Box::new(move |f: &mut Field| {
                    f.add_source(id, sp, voxels, rate)?;
                    applied.store(true, Ordering::Release);
                    Ok(())
                }),
            })?;
            Ok(Value::Int(id as i64))
        }
        "set_source" => {
            let id = int("id", req_arg("set_source", args, &kw, 0, "id")?)?;
            let rate = si(
                "rate",
                req_arg("set_source", args, &kw, 1, "rate")?,
                amount_rate,
            )?;
            let at = at_time(&kw)?;
            let id = check_set(
                &handle.sources,
                "field",
                "source",
                id,
                at,
                runner.latest().time,
                meta.dt,
            )?;
            runner.command(Command {
                at,
                label: format!("set_source {id}"),
                apply: Box::new(move |f: &mut Field| f.set_source_rate(id, rate)),
            })?;
            Ok(Value::None)
        }
        "add_source_amount" => {
            let id = int("id", req_arg(method, args, &kw, 0, "id")?)?;
            let amount = si(
                "amount",
                req_arg(method, args, &kw, 1, "amount")?,
                [0, 0, 0, 0, 0, 1, 0],
            )?;
            if amount < 0.0 {
                return fail("ValueError", "source amount must be non-negative");
            }
            let at = at_time(&kw)?;
            let id = check_set(
                &handle.sources,
                "field",
                "source",
                id,
                at,
                runner.latest().time,
                meta.dt,
            )?;
            runner.command(Command {
                at,
                label: format!("add_source_amount {id}"),
                apply: Box::new(move |f: &mut Field| f.add_source_amount(id, amount)),
            })?;
            Ok(Value::None)
        }
        "sample" => {
            let name = meta.species[species_of(0)?].clone();
            let point_unit = kw
                .get("point_unit")
                .map(|u| text("point_unit", u))
                .transpose()?;
            let pts = points(
                "points",
                req_arg("sample", args, &kw, 1, "points")?,
                point_unit.as_deref(),
            )?;
            let (_, scale) = concentration_unit(&kw)?;
            let latest = runner.latest();
            let vals: Vec<f64> = field::sample(&latest.data, &name, &pts)?
                .into_iter()
                .map(|c| c / scale)
                .collect();
            Ok(tensor(vec![vals.len()], vals))
        }
        "slice" => {
            let name = meta.species[species_of(0)?].clone();
            let axis = int("axis", req_arg("slice", args, &kw, 1, "axis")?)?;
            let index = int("index", req_arg("slice", args, &kw, 2, "index")?)?;
            if axis < 0 || index < 0 {
                return fail("ValueError", "axis and index must be non-negative");
            }
            let (_, scale) = concentration_unit(&kw)?;
            let latest = runner.latest();
            let (vals, shape) = field::slice(&latest.data, &name, axis as usize, index as usize)?;
            Ok(tensor(
                shape.to_vec(),
                vals.into_iter().map(|c| c / scale).collect(),
            ))
        }
        other => fail(
            "AttributeError",
            format!("physics.field has no method '{other}'"),
        ),
    }
}
