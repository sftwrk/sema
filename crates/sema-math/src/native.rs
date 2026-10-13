//! The f64 equation lane and the native-kernel seam (LANGUAGE §5.28 "Native
//! kernels", D159).
//!
//! An equation whose parameters are all annotated `f64`/`float` or
//! `Vec[f64]`/`Vector[f64]` (at least one parameter) is an **f64-lane
//! equation**. Its body evaluates in IEEE-754 binary64: numeric literals denote
//! the nearest `f64`, `/` by zero yields ±∞/NaN, and elementary functions,
//! `atan2`/`hypot`, `min`/`max`, and `floor`/`ceil`/`round`/`trunc` return the
//! IEEE result (NaN/∞ propagate) instead of the checked-domain errors the exact
//! lane raises. The rule is decided by the signature alone, so it is a static
//! property of the equation.
//!
//! The lane exists so a native kernel (crate `sema-kernel`) can compile the
//! equation and be bit-identical to this interpreter *by construction*: both
//! perform the same IEEE operations in the same order and call the same Rust
//! function pointers for every library function. The interpreter cannot see
//! the compiler (it is a downstream crate), so consumers of equation
//! callbacks (`ode`, `dae`, `orbit`, `Fix`, `nonlinear_program`, geometry
//! callbacks) ask an optional [`KernelProvider`] installed on the
//! [`EvalCtx`](crate::EvalCtx) for a [`NativeCallable`].

use std::rc::Rc;
use std::sync::Arc;

use sema_core::ast::{Param, Type, TypeKind};
use sema_core::math_ast::MathKind;

use crate::value::{FuncBody, FuncVal, MathError, MathValue};

/// `^` in the f64 lane. One function pointer shared by the interpreter and
/// every native kernel, so the two can never call different `pow`s.
pub const F64_POW: fn(f64, f64) -> f64 = f64::powf;
/// `min` fold step in the f64 lane (IEEE `minNum`: a NaN operand is ignored).
pub const F64_MIN: fn(f64, f64) -> f64 = f64::min;
/// `max` fold step in the f64 lane (IEEE `maxNum`).
pub const F64_MAX: fn(f64, f64) -> f64 = f64::max;
/// `atan2(y, x)`.
pub const F64_ATAN2: fn(f64, f64) -> f64 = f64::atan2;
/// `hypot(x, y)`.
pub const F64_HYPOT: fn(f64, f64) -> f64 = f64::hypot;

/// How one f64-lane parameter is passed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LaneParam {
    /// `f64` / `float`.
    Scalar,
    /// `Vec[f64]` / `Vector[f64]` (and `Vec[float]`).
    Vector,
}

/// The lane of one parameter annotation, `None` when it is not an f64-lane type.
pub fn lane_param(ty: Option<&Type>) -> Option<LaneParam> {
    let Type {
        kind: TypeKind::Named { path, args },
        ..
    } = ty?
    else {
        return None;
    };
    let name = path.last()?.as_str();
    match (name, args.as_slice()) {
        ("f64" | "float", []) => Some(LaneParam::Scalar),
        ("Vec" | "Vector", [element]) => match &element.kind {
            TypeKind::Named { path, args }
                if args.is_empty()
                    && matches!(path.last().map(String::as_str), Some("f64" | "float")) =>
            {
                Some(LaneParam::Vector)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether a signature puts its body in the f64 lane: at least one
/// parameter, and every parameter annotated `f64` or `Vec[f64]`.
pub fn is_f64_lane(params: &[Param]) -> bool {
    !params.is_empty() && params.iter().all(|p| lane_param(p.ty.as_ref()).is_some())
}

/// Same rule over a callable's parameter annotations.
pub(crate) fn func_is_f64_lane(types: &[Option<Type>]) -> bool {
    !types.is_empty() && types.iter().all(|t| lane_param(t.as_ref()).is_some())
}

/// The value a numeric literal denotes in the f64 lane: the nearest `f64`
/// (round-to-nearest-even; magnitudes past `f64::MAX` round to ±∞). `None` for
/// non-numeric literal kinds. Shared by the interpreter and the kernel
/// lowering so both lanes read literals identically.
pub fn f64_literal(kind: &MathKind) -> Option<Result<f64, MathError>> {
    let text = match kind {
        MathKind::Int(value) => return Some(Ok(*value as f64)),
        MathKind::BigInt(text) | MathKind::Decimal(text) => text,
        _ => return None,
    };
    let cleaned: String = text.chars().filter(|c| *c != '_').collect();
    Some(cleaned.parse::<f64>().map_err(|_| MathError::DomainError {
        msg: format!("malformed numeric literal `{text}`"),
    }))
}

/// Result layout of a native kernel, mirroring the value the interpreter
/// builds for the same `return` expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResultShape {
    /// A scalar (`MathValue::Num`).
    Scalar,
    /// A list literal of scalars (`MathValue::List` of `Num`).
    List(usize),
    /// A dense vector (`MathValue::Vector`), e.g. a list coerced through a
    /// `Vec[f64]` callee boundary.
    Vector(usize),
}

impl ResultShape {
    /// Number of `f64` result slots.
    pub fn len(self) -> usize {
        match self {
            ResultShape::Scalar => 1,
            ResultShape::List(n) | ResultShape::Vector(n) => n,
        }
    }

    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// Rebuild the exact `MathValue` the interpreter returns before the
    /// return-annotation coercion.
    pub fn value(self, out: &[f64]) -> MathValue {
        match self {
            ResultShape::Scalar => MathValue::Num(out[0]),
            ResultShape::List(_) => {
                MathValue::List(out.iter().copied().map(MathValue::Num).collect())
            }
            ResultShape::Vector(_) => MathValue::Vector(out.to_vec()),
        }
    }
}

/// A compiled (or explicitly IR-interpreted) f64-lane equation. Calling it is
/// bit-identical to `EvalCtx` applying the equation to the same arguments.
pub trait NativeCallable: Send + Sync {
    /// One entry per equation parameter, in declaration order.
    fn params(&self) -> &[LaneParam];
    /// Minimum runtime length of each vector parameter (in vector order):
    /// one past the largest constant index the body reads.
    fn min_vector_lens(&self) -> &[usize];
    fn result_shape(&self) -> ResultShape;
    /// `scalars`: scalar parameters in order; `vectors`: vector parameters in
    /// order, each at least `min_vector_lens()[i]` long; `out`:
    /// `result_shape().len()` slots. Callers validate the lengths.
    fn call(&self, scalars: &[f64], vectors: &[&[f64]], out: &mut [f64]);
}

/// Shared handle to a native callable.
pub type NativeFn = Arc<dyn NativeCallable>;

/// Resolves a callee name the way `EvalCtx` does at a call site.
pub type Resolver<'a> = &'a dyn Fn(&str) -> Option<Rc<FuncVal>>;

/// The seam a native backend implements (crate `sema-kernel`).
pub trait KernelProvider {
    /// `Ok(Some)` when `f` is a kernel-able f64-lane equation, `Ok(None)` when
    /// it is outside the kernel fragment (the interpreter is then the
    /// semantics), `Err` for a genuine backend failure (codegen, invalid
    /// `SEMA_KERNEL_BACKEND`) — never swallowed into the interpreter.
    fn native(&self, f: &Rc<FuncVal>, resolve: Resolver<'_>)
        -> Result<Option<NativeFn>, MathError>;
}

/// Coerce one interpreter argument to a scalar exactly as an `f64`
/// annotation does; `None` when the annotation would reject it.
fn scalar_arg(value: &MathValue) -> Option<f64> {
    match value {
        MathValue::Num(x) => Some(*x),
        MathValue::Int(i) => Some(*i as f64),
        MathValue::Exact(q) => {
            let x = crate::symbolic::rational_to_f64(q);
            x.is_finite().then_some(x)
        }
        _ => None,
    }
}

/// Coerce one interpreter argument to a vector exactly as a `Vec[f64]`
/// annotation does.
fn vector_arg(value: &MathValue) -> Option<std::borrow::Cow<'_, [f64]>> {
    match value {
        MathValue::Vector(v) => Some(std::borrow::Cow::Borrowed(v.as_slice())),
        MathValue::List(items) => items
            .iter()
            .map(|item| match item {
                MathValue::Int(_) | MathValue::Exact(_) | MathValue::Num(_) => item.as_f64(),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(std::borrow::Cow::Owned),
        _ => None,
    }
}

/// Call `native` with interpreter arguments. `None` when the arguments do not
/// fit the kernel (arity, a coercion the annotation would reject, a vector too
/// short for a constant index): the caller then applies the interpreter, which
/// reports the identical error. Never `None` for a fitting call.
pub(crate) fn call_with_values(
    f: &FuncVal,
    native: &dyn NativeCallable,
    args: &[MathValue],
) -> Option<MathValue> {
    let params = native.params();
    if args.len() != params.len() || args.len() != f.params.len() {
        return None;
    }
    let mut scalars = Vec::with_capacity(params.len());
    let mut vectors = Vec::new();
    for (arg, lane) in args.iter().zip(params) {
        match lane {
            LaneParam::Scalar => scalars.push(scalar_arg(arg)?),
            LaneParam::Vector => vectors.push(vector_arg(arg)?),
        }
    }
    let views: Vec<&[f64]> = vectors.iter().map(|v| v.as_ref()).collect();
    if views
        .iter()
        .zip(native.min_vector_lens())
        .any(|(v, need)| v.len() < *need)
    {
        return None;
    }
    let shape = native.result_shape();
    let mut out = vec![0.0; shape.len()];
    native.call(&scalars, &views, &mut out);
    Some(shape.value(&out))
}

/// Call `native` for the equation callable `f` with interpreter arguments and
/// apply `f`'s return annotation exactly as `EvalCtx` does. `None` when the
/// arguments do not fit the kernel; the caller then interprets `f`, which
/// reports the identical error.
pub fn call_native(
    f: &FuncVal,
    native: &dyn NativeCallable,
    args: &[MathValue],
) -> Option<Result<MathValue, MathError>> {
    call_with_values(f, native, args)
        .map(|value| crate::eval::coerce_equation_annotation(value, f.ret.as_ref(), "return value"))
}

/// Whether the interpreter's return-annotation coercion leaves a list/vector
/// result's numbers unchanged for a consumer that only reads them as a dense
/// real vector (`ode`/`dae`/`orbit`). Any other annotation goes through the
/// generic path, which applies the real coercion.
pub(crate) fn plain_vector_result(f: &FuncVal) -> bool {
    match f.ret.as_ref().map(|t| &t.kind) {
        None => true,
        Some(TypeKind::Named { path, .. }) => matches!(
            path.last().map(String::as_str),
            Some("any" | "Vec" | "Vector")
        ),
        Some(_) => false,
    }
}

/// The top-level equation behind a callable, when it is one.
pub(crate) fn block_def(f: &FuncVal) -> Option<&Rc<sema_core::math_ast::EquationDef>> {
    match &f.body {
        FuncBody::Block(def) => Some(def),
        _ => None,
    }
}
