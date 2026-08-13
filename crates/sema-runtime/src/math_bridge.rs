//! Bridge between the runtime `Value` world and the `sema-math` equation engine
//! (LANGUAGE §5.28). Converts numeric values across the boundary, runs
//! `equation` calls and inline `equation:` blocks, and flows `:=` bindings back
//! into the runtime scope.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use num_rational::BigRational;
use num_traits::One;

use sema_core::math_ast::{EqItem, EqItemKind, EquationDef, MathExpr, MathKind};
use sema_math::{
    func_val, BezoutCertificate, EvalCtx, FuncTable, ItemOutcome, MathError, MathValue,
    ProofResult, Sym,
};

use crate::domains::DomainVal;
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::*;

/// Runtime value -> math value (numeric shapes only; anything else is None).
pub fn to_math(v: &Value) -> Option<MathValue> {
    match v {
        Value::Int(i) => Some(MathValue::Int(*i)),
        // Exact runtime scalars enter the equation engine's numeric exact
        // lane (canonical Int/Exact), not the symbolic lane: arithmetic on
        // them must compute, while `sym(...)` remains the only symbolic door.
        Value::BigInt(value) => Some(MathValue::exact(BigRational::from_integer(
            (**value).clone(),
        ))),
        Value::Rational(value) => Some(MathValue::exact((**value).clone())),
        Value::Float(f) => Some(MathValue::Num(*f)),
        Value::Domain(domain) if matches!(domain.as_ref(), DomainVal::Complex(_)) => {
            let DomainVal::Complex(value) = domain.as_ref() else {
                unreachable!("guard establishes the complex domain")
            };
            Some(MathValue::Complex(*value))
        }
        Value::Bool(b) => Some(MathValue::Bool(*b)),
        Value::Truth(crate::finite::TruthValue::False) => {
            Some(MathValue::Truth(sema_math::MathTruth::False))
        }
        Value::Truth(crate::finite::TruthValue::Unknown(reason)) => Some(MathValue::Truth(
            sema_math::MathTruth::Unknown(reason.clone()),
        )),
        Value::Truth(crate::finite::TruthValue::True) => {
            Some(MathValue::Truth(sema_math::MathTruth::True))
        }
        Value::Sim(s) => Some(MathValue::Num(*s)),
        Value::Duration(d) => Some(MathValue::Num(*d)),
        Value::List(items) => {
            let mut out = Vec::new();
            for it in items.borrow().iter() {
                out.push(to_math(it)?);
            }
            Some(MathValue::List(out))
        }
        Value::Tuple(items) => {
            let mut out = Vec::new();
            for it in items.iter() {
                out.push(to_math(it)?);
            }
            Some(MathValue::Tuple(out))
        }
        Value::FiniteSet(items) => Some(MathValue::Set(
            items.values().map(to_math).collect::<Option<Vec<_>>>()?,
        )),
        Value::Embedding(v) => Some(MathValue::Vector((**v).clone())),
        // Native tensors bridge to the equation engine as vectors/matrices;
        // rank-1/2 complex tensors bridge to the bounded complex lane.
        Value::Tensor(t) => match (t.shape.as_slice(), &t.data) {
            ([_], TensorData::F64(data)) => Some(MathValue::Vector(data.clone())),
            ([r, c], TensorData::F64(data)) => Some(MathValue::Matrix {
                rows: *r,
                cols: *c,
                data: data.clone(),
            }),
            ([_], TensorData::Complex(data)) => Some(MathValue::ComplexVector(data.clone())),
            ([r, c], TensorData::Complex(data)) => Some(MathValue::ComplexMatrix {
                rows: *r,
                cols: *c,
                data: data.clone(),
            }),
            _ => None,
        },
        Value::SparseMatrix(matrix) => Some(MathValue::SparseMatrix(matrix.clone())),
        _ => None,
    }
}

/// Math value -> runtime value. Approximation evidence exits as an inspectable
/// result record; it is intentionally not accepted back as authenticated
/// solver evidence by `to_math`.
pub fn from_math(v: MathValue) -> Result<Value, String> {
    Ok(match v {
        MathValue::Int(i) => Value::Int(i),
        // Exact scalars exit on the ordinary runtime's canonical numeric
        // spellings: integers as Int/BigInt (QQ slots widen losslessly),
        // non-integers as canonical QQ.
        MathValue::Exact(exact) => exact_exit(&exact)?,
        MathValue::Num(n) => Value::Float(n),
        MathValue::Complex(value) => Value::Domain(Rc::new(DomainVal::Complex(value))),
        MathValue::Bool(b) => Value::Bool(b),
        MathValue::Truth(sema_math::MathTruth::False) => {
            Value::Truth(crate::finite::TruthValue::False)
        }
        MathValue::Truth(sema_math::MathTruth::Unknown(reason)) => {
            Value::Truth(crate::finite::TruthValue::Unknown(reason))
        }
        MathValue::Truth(sema_math::MathTruth::True) => {
            Value::Truth(crate::finite::TruthValue::True)
        }
        // Equation-engine vectors/matrices return as native tensors (§5.32).
        MathValue::Vector(xs) => crate::tensor::try_tensor(vec![xs.len()], xs)
            .map_err(|error| format!("equation vector result is invalid: {error:?}"))?,
        MathValue::Matrix { rows, cols, data } => crate::tensor::try_tensor(vec![rows, cols], data)
            .map_err(|error| format!("equation matrix result is invalid: {error:?}"))?,
        MathValue::List(items) => {
            Value::list(items.into_iter().map(from_math).collect::<Result<_, _>>()?)
        }
        // Complex equation results return as native complex tensors (§5.32).
        MathValue::ComplexVector(values) => {
            let shape = vec![values.len()];
            crate::tensor::try_complex_tensor(shape, values)
                .map_err(|error| format!("equation complex vector result is invalid: {error:?}"))?
        }
        MathValue::ComplexMatrix { rows, cols, data } => {
            crate::tensor::try_complex_tensor(vec![rows, cols], data)
                .map_err(|error| format!("equation complex matrix result is invalid: {error:?}"))?
        }
        MathValue::SparseMatrix(matrix) => Value::SparseMatrix(matrix),
        MathValue::Set(items) => {
            Value::finite_set(items.into_iter().map(from_math).collect::<Result<_, _>>()?)
                .map_err(|error| format!("equation finite set is invalid: {}", error.message))?
        }
        MathValue::Tuple(items) => {
            Value::tuple(items.into_iter().map(from_math).collect::<Result<_, _>>()?)
        }
        MathValue::Approx {
            value,
            residual,
            converged,
            method,
            iterations,
        } => {
            let fields = BTreeMap::from([
                ("value".into(), from_math(*value)?),
                ("residual".into(), Value::Float(residual)),
                ("converged".into(), Value::Bool(converged)),
                ("method".into(), Value::str(method)),
                ("iterations".into(), Value::Int(i64::from(iterations))),
            ]);
            Value::Struct(Rc::new(StructVal {
                ty: "Approx".into(),
                fields: RefCell::new(fields),
            }))
        }
        MathValue::LinearProgram(result) => {
            let fields = BTreeMap::from([
                ("status".into(), Value::str(result.status.as_str())),
                (
                    "solution".into(),
                    result
                        .solution
                        .map(|values| crate::tensor::try_tensor(vec![values.len()], values))
                        .transpose()
                        .map_err(|error| format!("LP solution is invalid: {error:?}"))?
                        .unwrap_or(Value::None),
                ),
                (
                    "objective".into(),
                    result.objective.map(Value::Float).unwrap_or(Value::None),
                ),
                (
                    "primal_residual".into(),
                    result
                        .primal_residual
                        .map(Value::Float)
                        .unwrap_or(Value::None),
                ),
                (
                    "iterations".into(),
                    Value::Int(i64::from(result.iterations)),
                ),
                ("method".into(), Value::str(result.method)),
            ]);
            Value::Struct(Rc::new(StructVal {
                ty: "LinearProgramResult".into(),
                fields: RefCell::new(fields),
            }))
        }
        MathValue::OptimizationProgram(result) => {
            let fields = BTreeMap::from([
                ("status".into(), Value::str(result.status.as_str())),
                (
                    "solution".into(),
                    result
                        .solution
                        .map(|values| crate::tensor::try_tensor(vec![values.len()], values))
                        .transpose()
                        .map_err(|error| format!("optimization solution is invalid: {error:?}"))?
                        .unwrap_or(Value::None),
                ),
                (
                    "objective".into(),
                    result.objective.map(Value::Float).unwrap_or(Value::None),
                ),
                (
                    "primal_residual".into(),
                    result
                        .primal_residual
                        .map(Value::Float)
                        .unwrap_or(Value::None),
                ),
                (
                    "optimality_residual".into(),
                    result
                        .optimality_residual
                        .map(Value::Float)
                        .unwrap_or(Value::None),
                ),
                (
                    "bound".into(),
                    result.bound.map(Value::Float).unwrap_or(Value::None),
                ),
                (
                    "relative_gap".into(),
                    result.relative_gap.map(Value::Float).unwrap_or(Value::None),
                ),
                (
                    "iterations".into(),
                    Value::Int(i64::from(result.iterations)),
                ),
                ("nodes".into(), Value::Int(i64::from(result.nodes))),
                ("method".into(), Value::str(result.method)),
                ("scope".into(), Value::str(result.scope)),
            ]);
            Value::Struct(Rc::new(StructVal {
                ty: "OptimizationResult".into(),
                fields: RefCell::new(fields),
            }))
        }
        MathValue::Proof(result) => proof_value(result)?,
        MathValue::Sym(value) => match &*value {
            Sym::Exact(exact) => exact_exit(exact)?,
            Sym::Approx(value) if value.is_finite() => Value::Float(*value),
            Sym::Approx(_) => {
                return Err("equation produced a non-finite approximate result".into())
            }
            _ => Value::str(value.render()),
        },
        MathValue::Func(_) => Value::None,
    })
}

/// Canonical runtime spelling for an exact equation scalar: integral values
/// exit as `Int`/`BigInt` under the shared 16,384-bit ceiling, non-integral
/// values as canonical `QQ`. Ceiling violations carry the typed limit error.
fn exact_exit(value: &BigRational) -> Result<Value, String> {
    if value.denom().is_one() {
        return Value::integer(value.numer().clone())
            .map_err(|error| format!("equation exact result exceeds runtime limits: {error}"));
    }
    Value::rational_value(value.clone())
        .map_err(|error| format!("equation exact result exceeds runtime limits: {error}"))
}

fn proof_value(result: ProofResult) -> Result<Value, String> {
    let mut fields = BTreeMap::from([
        ("accepted".into(), Value::Bool(false)),
        ("proof_ref".into(), Value::None),
        ("legacy_proof_ref".into(), Value::None),
        ("certificate".into(), Value::None),
        ("certificate_data".into(), Value::None),
        ("counterexample".into(), Value::None),
        ("reason".into(), Value::None),
    ]);
    match result {
        ProofResult::Proved {
            proof_ref,
            certificate,
        } => {
            fields.insert("status".into(), Value::str("proved"));
            fields.insert("accepted".into(), Value::Bool(true));
            fields.insert("proof_ref".into(), Value::str(proof_ref));
            fields.insert("certificate".into(), Value::str(certificate.render()));
        }
        ProofResult::ProvedBezout {
            proof_ref,
            certificate,
        } => {
            fields.insert("status".into(), Value::str("proved"));
            fields.insert("accepted".into(), Value::Bool(true));
            fields.insert("proof_ref".into(), Value::str(proof_ref.clone()));
            fields.insert(
                "legacy_proof_ref".into(),
                Value::str(certificate.legacy_proof_ref()),
            );
            fields.insert("certificate".into(), Value::str(certificate.render()));
            fields.insert(
                "certificate_data".into(),
                bezout_certificate_value(&certificate, &proof_ref)?,
            );
        }
        ProofResult::Disproved { counterexample } => {
            fields.insert("status".into(), Value::str("disproved"));
            let values = counterexample
                .into_iter()
                .map(|(name, value)| (name, Value::Int(value)))
                .collect();
            fields.insert("counterexample".into(), Value::dict(values));
        }
        ProofResult::Unknown { reason } => {
            fields.insert("status".into(), Value::str("unknown"));
            fields.insert("reason".into(), Value::str(reason));
        }
    }
    Ok(Value::Struct(Rc::new(StructVal {
        ty: "ProofResult".into(),
        fields: RefCell::new(fields),
    })))
}

fn bezout_certificate_value(
    certificate: &BezoutCertificate,
    proof_ref: &str,
) -> Result<Value, String> {
    let fields = BTreeMap::from([
        ("schema".into(), Value::str("sema.bezout-certificate/v1")),
        ("version".into(), Value::Int(i64::from(certificate.version))),
        ("domain".into(), Value::str(certificate.domain.clone())),
        ("algorithm".into(), Value::str("sha256")),
        ("proof_ref".into(), Value::str(proof_ref)),
        (
            "left".into(),
            Value::integer(certificate.left.clone())
                .map_err(|error| format!("Bézout certificate left value is invalid: {error}"))?,
        ),
        (
            "right".into(),
            Value::integer(certificate.right.clone())
                .map_err(|error| format!("Bézout certificate right value is invalid: {error}"))?,
        ),
        (
            "gcd".into(),
            Value::integer(certificate.gcd.clone())
                .map_err(|error| format!("Bézout certificate gcd is invalid: {error}"))?,
        ),
        (
            "left_coefficient".into(),
            Value::integer(certificate.left_coefficient.clone()).map_err(|error| {
                format!("Bézout certificate left coefficient is invalid: {error}")
            })?,
        ),
        (
            "right_coefficient".into(),
            Value::integer(certificate.right_coefficient.clone()).map_err(|error| {
                format!("Bézout certificate right coefficient is invalid: {error}")
            })?,
        ),
    ]);
    Ok(Value::Struct(Rc::new(StructVal {
        ty: "BezoutCertificate".into(),
        fields: RefCell::new(fields),
    })))
}

fn math_error_flow(error: MathError, location: Option<String>) -> Flow {
    let (kind, mut message) = match error {
        MathError::ResourceLimit { msg } => ("ResourceLimit", msg),
        MathError::ShapeError { expected, got } => {
            ("ShapeError", format!("expected {expected}, got {got}"))
        }
        MathError::DomainError { msg } => ("DomainError", msg),
        MathError::Undefined { name } => ("Undefined", format!("undefined `{name}`")),
        MathError::DTypeError { expected, got } => {
            ("DTypeError", format!("expected {expected}, got {got}"))
        }
        MathError::NotDifferentiable { at } => ("NotDifferentiable", at),
        MathError::NotImplemented { atlas, symbol } => {
            ("NotImplemented", format!("{symbol} (atlas {atlas})"))
        }
        MathError::SingularMatrix { detail } => ("SingularMatrix", detail),
        MathError::IllConditioned {
            condition,
            residual,
            detail,
        } => (
            "IllConditioned",
            format!("condition={condition:e}, residual={residual:e}: {detail}"),
        ),
        MathError::NonSymmetric { max_asymmetry } => (
            "NonSymmetric",
            format!("maximum asymmetry {max_asymmetry:e}"),
        ),
        MathError::NonFinite { what } => ("NonFinite", what),
        other => ("MathError", other.to_string()),
    };
    if let Some(location) = location {
        message.push_str(&format!(" [{location}]"));
    }
    Flow::Error(RtError::new(kind, message))
}

pub(crate) fn from_math_result(result: Result<MathValue, MathError>) -> ExecResult<Value> {
    let value = result.map_err(|error| math_error_flow(error, None))?;
    from_math(value).map_err(|message| Flow::Error(RtError::new("MathBridgeError", message)))
}

impl Interp {
    /// Build a math context over the program's equations. Shared with the
    /// `latex` module, which lowers equation values symbolically.
    ///
    /// The table is built once and shared behind an `Rc`, so this is O(1) in
    /// the number of program equations rather than re-registering every
    /// equation on every call. The returned context owns its own `vars` and its
    /// own block-local `funcs` overlay, so bindings made while evaluating never
    /// leak into the shared table or into the next context.
    ///
    /// Cache invariant: the cached table is valid exactly while
    /// `equations_generation` is unchanged. `push_equation` is the sole mutator
    /// of `self.equations` and bumps that counter, so a stale table is
    /// unobservable. Live patching cannot invalidate it either —
    /// `install_patch_source` installs only defs, structs, enums and impls, and
    /// ignores `DeclKind::Equation`.
    pub(crate) fn math_ctx(&self) -> EvalCtx {
        let mut cached = self.math_funcs.borrow_mut();
        if let Some((generation, table)) = cached.as_ref() {
            if *generation == self.equations_generation {
                return EvalCtx::with_funcs(Rc::clone(table));
            }
        }
        let table: Rc<FuncTable> = Rc::new(
            self.equations
                .iter()
                .map(|eq| (eq.name.clone(), func_val(eq)))
                .collect(),
        );
        *cached = Some((self.equations_generation, Rc::clone(&table)));
        EvalCtx::with_funcs(table)
    }

    /// The only way to add an equation: keeps `equations_generation` in step so
    /// the `math_ctx` cache rebuilds on next use.
    pub(crate) fn push_equation(&mut self, def: Rc<EquationDef>) {
        self.equations.push(def);
        self.equations_generation += 1;
    }

    /// Call an `equation` as a function (Value::Equation call site).
    pub fn call_equation(
        &mut self,
        def: &Rc<EquationDef>,
        args: Vec<Value>,
        span: sema_core::span::Span,
    ) -> ExecResult<Value> {
        let args = args
            .into_iter()
            .enumerate()
            .map(
                |(index, value)| match def.params.get(index).and_then(|param| param.ty.as_ref()) {
                    Some(ty) if crate::calls::is_exact_rational_annotation(ty) => {
                        crate::calls::coerce_exact_rational(value).map_err(|reason| {
                            Flow::Error(RtError::new(
                                "TypeError",
                                format!(
                                    "argument '{}' for equation {}() requires rational: {reason}",
                                    def.params[index].name, def.name
                                ),
                            ))
                        })
                    }
                    _ => Ok(value),
                },
            )
            .collect::<ExecResult<Vec<_>>>()?;
        let margs: Vec<MathValue> =
            args.iter()
                .map(to_math)
                .collect::<Option<_>>()
                .ok_or_else(|| {
                    Flow::Error(RtError::new(
                        "TypeError",
                        "equation arguments must be numeric (scalars, vectors, matrices)",
                    ))
                })?;
        let mut mctx = self.math_ctx();
        self.journal
            .record("equation.call", &[("fn", def.name.clone())]);
        match mctx.call(&def.name, margs) {
            Ok(v) => {
                let value = from_math(v)
                    .map_err(|error| Flow::Error(RtError::new("ResourceLimit", error)))?;
                match def.ret.as_ref() {
                    Some(ty) if crate::calls::is_exact_rational_annotation(ty) => {
                        crate::calls::coerce_exact_rational(value).map_err(|reason| {
                            Flow::Error(RtError::new(
                                "TypeError",
                                format!(
                                    "equation {}() declared return type rational: {reason}",
                                    def.name
                                ),
                            ))
                        })
                    }
                    _ => Ok(value),
                }
            }
            Err(error) => Err(math_error_flow(error, Some(self.locate(&self.pkg, span)))),
        }
    }

    /// Execute an inline `equation:` block: seed referenced numeric runtime
    /// vars, run each item, and flow `:=` bindings back into the runtime scope.
    pub fn run_equation_block(&mut self, ctx: &Ctx, items: &[EqItem]) -> ExecResult<()> {
        let mut mctx = self.math_ctx();
        // Seed numeric runtime variables that the block references.
        let mut names = Vec::new();
        for it in items {
            collect_item_names(it, &mut names);
        }
        names.sort();
        names.dedup();
        for n in &names {
            if let Some(v) = ctx.env.get(n) {
                if let Some(mv) = to_math(&v) {
                    mctx.set_var(n, mv);
                }
            }
        }
        for it in items {
            let outcome = mctx
                .run_item(it)
                .map_err(|error| math_error_flow(error, None))?;
            if let ItemOutcome::Bound(name, val) = outcome {
                // `name := expr` flows outward into the runtime scope, so it
                // obeys the same immutability rule as an assignment (§3.8 D28)
                // rather than silently overwriting a caller's binding.
                if !matches!(val, MathValue::Bool(_)) || name_is_value_binding(it) {
                    let value = from_math(val)
                        .map_err(|error| Flow::Error(RtError::new("ResourceLimit", error)))?;
                    if ctx.env.bind(&name, value, false, it.span).is_err() {
                        return Err(Flow::Error(RtError::new(
                            "ImmutableBindingError",
                            format!(
                                "`equation` cannot rebind `{name}`: bindings are immutable by default — declare it as `mut {name} = ...`"
                            ),
                        )));
                    }
                }
            }
        }
        self.journal
            .record("equation.block", &[("bindings", names.join(","))]);
        Ok(())
    }
}

// (the runtime never re-exports Block through this module)

/// A `Define` with no params binds a value (vs. a local function definition).
fn name_is_value_binding(it: &EqItem) -> bool {
    matches!(&it.kind, EqItemKind::Define { params: None, .. })
}

fn collect_item_names(it: &EqItem, out: &mut Vec<String>) {
    match &it.kind {
        EqItemKind::Define { expr, .. } | EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
            collect_expr_names(expr, out)
        }
    }
}

fn collect_expr_names(e: &MathExpr, out: &mut Vec<String>) {
    match &e.kind {
        MathKind::Name(n) => out.push(n.clone()),
        MathKind::Attr { obj, .. } => collect_expr_names(obj, out),
        MathKind::Index { obj, index } => {
            collect_expr_names(obj, out);
            collect_expr_names(index, out);
        }
        MathKind::Unary { expr, .. } => collect_expr_names(expr, out),
        MathKind::Binary { left, right, .. } => {
            collect_expr_names(left, out);
            collect_expr_names(right, out);
        }
        MathKind::Abs(x) | MathKind::Transpose(x) | MathKind::Factorial(x) => {
            collect_expr_names(x, out)
        }
        MathKind::Norm { expr, .. } => collect_expr_names(expr, out),
        MathKind::Inner(a, b) => {
            collect_expr_names(a, out);
            collect_expr_names(b, out);
        }
        MathKind::Call { func, args } => {
            collect_expr_names(func, out);
            for a in args {
                collect_expr_names(a, out);
            }
        }
        MathKind::List(items) | MathKind::Tuple(items) | MathKind::SetLit(items) => {
            for it in items {
                collect_expr_names(it, out);
            }
        }
        MathKind::BigOp { binder, body, .. } => {
            collect_expr_names(&binder.domain, out);
            collect_expr_names(body, out);
        }
        MathKind::SetBuilder { binder, pred } => {
            collect_expr_names(&binder.domain, out);
            collect_expr_names(pred, out);
        }
        MathKind::Quant { binder, pred, .. } => {
            collect_expr_names(&binder.domain, out);
            collect_expr_names(pred, out);
        }
        MathKind::Integral { lo, hi, body, .. } => {
            collect_expr_names(lo, out);
            collect_expr_names(hi, out);
            collect_expr_names(body, out);
        }
        MathKind::Limit { to, body, .. } => {
            collect_expr_names(to, out);
            collect_expr_names(body, out);
        }
        MathKind::Opt {
            binder,
            body,
            constraints,
            ..
        } => {
            if let Some(b) = binder {
                collect_expr_names(&b.domain, out);
            }
            collect_expr_names(body, out);
            for c in constraints {
                collect_expr_names(c, out);
            }
        }
        MathKind::Diff { target, .. } => collect_expr_names(target, out),
        MathKind::Range { lo, hi } | MathKind::Interval { lo, hi } => {
            collect_expr_names(lo, out);
            collect_expr_names(hi, out);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_zero_tensor_is_not_silently_widened_to_a_vector() {
        let scalar = Value::Tensor(Rc::new(TensorVal {
            shape: Vec::new(),
            data: TensorData::F64(vec![1.5]),
        }));
        assert!(to_math(&scalar).is_none());
    }
}
