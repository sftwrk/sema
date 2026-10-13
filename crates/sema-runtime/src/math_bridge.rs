//! Bridge between the runtime `Value` world and the `sema-math` equation engine
//! (LANGUAGE §5.28). Converts numeric values across the boundary, runs
//! `equation` calls and inline `equation:` blocks, and flows `:=` bindings back
//! into the runtime scope.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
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

pub(crate) type ModuleTables = BTreeMap<String, Rc<std::cell::OnceCell<Rc<FuncTable>>>>;

/// The first quantity in a value (directly or inside a list/tuple).
fn nested_quantity(value: &Value) -> Option<crate::domains::QuantityVal> {
    match value {
        Value::List(items) => items.borrow().iter().find_map(nested_quantity),
        Value::Tuple(items) => items.iter().find_map(nested_quantity),
        other => crate::domains::as_quantity_val(other).cloned(),
    }
}

fn quantity_boundary_message(site: &str, quantity: crate::domains::QuantityVal) -> String {
    let unit = quantity.unit_text();
    format!(
        "{site} is the quantity {} ({}); equations compute on plain numbers — pass its magnitude in a chosen unit, e.g. `x.value_in(\"{unit}\")`, and rebuild a quantity from the result with `Quantity(y, \"{unit}\")`",
        sema_core::units::display(quantity.value_si(), quantity.dimensions(), quantity.unit.as_deref()),
        sema_core::units::describe_dims(quantity.dimensions()),
    )
}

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
        // A top-level equation value (a declared equation, or a derived one
        // from `diff(eq, "x")`) crosses as a callable equation.
        MathValue::Func(f) => match &f.body {
            sema_math::FuncBody::Block(def) => Value::Equation(def.clone()),
            _ => Value::None,
        },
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
        MathError::KernelError { msg } => ("KernelError", msg),
        other => ("MathError", other.to_string()),
    };
    if let Some(location) = location {
        message.push_str(&format!(" [{location}]"));
    }
    Flow::Error(RtError::new(kind, message))
}

/// Per-interpreter cache of native kernels for equations called from Sema:
/// `EquationDef` address → (equation generation, the def kept alive so the
/// address stays unique, the kernel or `None` when outside the fragment).
pub(crate) type EquationKernels =
    HashMap<usize, (u64, Rc<EquationDef>, Option<sema_kernel::Kernel>)>;

/// A kernel error as a runtime error, located at the offending construct.
pub(crate) fn kernel_error_flow(
    error: &sema_kernel::KernelError,
    location: Option<String>,
) -> Flow {
    let mut message = error.to_string();
    if let Some(location) = location {
        message.push_str(&format!(" [{location}]"));
    }
    Flow::Error(RtError::new("KernelError", message))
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
    pub(crate) fn math_ctx_for(&self, module: &str) -> EvalCtx {
        let mut cached = self.math_funcs.borrow_mut();
        if !cached
            .as_ref()
            .is_some_and(|(generation, _)| *generation == self.equations_generation)
        {
            let slots: ModuleTables = self
                .equation_scopes
                .keys()
                .map(|module| (module.clone(), Rc::new(std::cell::OnceCell::new())))
                .collect();
            let functions: BTreeMap<(String, String), Rc<sema_math::FuncVal>> = self
                .equations
                .iter()
                .filter_map(|def| {
                    let home = self.equation_homes.get(&(Rc::as_ptr(def) as usize))?;
                    let slot = slots.get(home)?;
                    Some((
                        (home.clone(), def.name.clone()),
                        sema_math::scoped_func_val(def, slot),
                    ))
                })
                .collect();
            for (module, aliases) in &self.equation_scopes {
                let table: FuncTable = aliases
                    .iter()
                    .filter_map(|(alias, identity)| {
                        functions
                            .get(identity)
                            .map(|function| (alias.clone(), function.clone()))
                    })
                    .collect();
                slots[module]
                    .set(Rc::new(table))
                    .ok()
                    .expect("fresh module equation table");
            }
            *cached = Some((self.equations_generation, slots));
        }
        let table = cached
            .as_ref()
            .and_then(|(_, tables)| tables.get(module))
            .and_then(|slot| slot.get())
            .cloned()
            .unwrap_or_else(|| Rc::new(FuncTable::new()));
        let mut ctx = EvalCtx::with_funcs(table);
        ctx.set_kernel_provider(Rc::new(sema_kernel::NativeKernels));
        ctx
    }

    pub(crate) fn math_ctx_for_equation(&self, def: &Rc<EquationDef>) -> EvalCtx {
        let home = self
            .equation_homes
            .get(&(Rc::as_ptr(def) as usize))
            .map(String::as_str)
            .unwrap_or("");
        self.math_ctx_for(home)
    }

    /// The native kernel for `def`, compiled on first use and cached per
    /// equation generation. `Ok(None)`: outside the kernel fragment (the
    /// interpreter is the semantics). `Err`: a backend failure, never
    /// swallowed into the interpreter.
    pub(crate) fn equation_kernel(
        &self,
        def: &Rc<EquationDef>,
        mctx: &EvalCtx,
    ) -> Result<Option<sema_kernel::Kernel>, sema_kernel::KernelError> {
        let key = Rc::as_ptr(def) as usize;
        if let Some((generation, _, kernel)) = self.equation_kernels.borrow().get(&key) {
            if *generation == self.equations_generation {
                return Ok(kernel.clone());
            }
        }
        if !sema_math::native::is_f64_lane(&def.params) {
            self.equation_kernels
                .borrow_mut()
                .insert(key, (self.equations_generation, def.clone(), None));
            return Ok(None);
        }
        let kernel = match sema_kernel::Kernel::compile_def(def, &|name| mctx.resolve(name)) {
            Ok(kernel) => Some(kernel),
            Err(error) if error.is_fragment() => None,
            Err(error) => return Err(error),
        };
        self.equation_kernels.borrow_mut().insert(
            key,
            (self.equations_generation, def.clone(), kernel.clone()),
        );
        Ok(kernel)
    }

    /// The only way to add an equation: keeps `equations_generation` in step so
    /// the `math_ctx` cache rebuilds on next use.
    pub(crate) fn push_equation(&mut self, module: &str, def: Rc<EquationDef>) {
        self.equation_homes
            .insert(Rc::as_ptr(&def) as usize, module.to_string());
        self.equation_scopes
            .entry(module.to_string())
            .or_default()
            .insert(def.name.clone(), (module.to_string(), def.name.clone()));
        self.equations.push(def);
        self.equations_generation += 1;
    }

    /// `math.kernel(eq)` (§5.28 "Native kernels"): compile `eq` now and
    /// return it. An equation outside the kernel fragment is a `KernelError`
    /// naming the construct — the same finding `sema check` reports
    /// statically for a kernel-requiring API (`crate::kernel_check`).
    pub(crate) fn math_kernel(
        &mut self,
        ctx: &Ctx,
        args: &[Value],
        kwargs: usize,
        span: sema_core::span::Span,
    ) -> ExecResult<Value> {
        if kwargs != 0 {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                "math.kernel does not accept keyword arguments",
            );
        }
        let def = match args {
            [Value::Equation(def)] => def.clone(),
            [other] => {
                return self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("math.kernel expects an equation, got {}", other.type_name()),
                )
            }
            _ => {
                return self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "math.kernel expects exactly one equation, got {} arguments",
                        args.len()
                    ),
                )
            }
        };
        let mctx = self.math_ctx_for_equation(&def);
        match self.equation_kernel(&def, &mctx) {
            Ok(Some(_)) => Ok(Value::Equation(def)),
            Ok(None) => {
                let error = sema_kernel::check(&def, &|name| mctx.resolve(name))
                    .err()
                    .unwrap_or_else(|| sema_kernel::KernelError::NotEquation {
                        detail: format!("`{}` is outside the kernel fragment", def.name),
                    });
                self.err_at(ctx, span, "KernelError", &error.to_string())
            }
            Err(error) => self.err_at(ctx, span, "KernelError", &error.to_string()),
        }
    }

    /// Explicit f32 Metal batches. This never changes `math.kernel`'s f64 ABI.
    pub(crate) fn math_kernel_batch_f32(
        &mut self,
        ctx: &Ctx,
        args: &[Value],
        kwargs: usize,
        span: sema_core::span::Span,
    ) -> ExecResult<Value> {
        if kwargs != 0 {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                "math.kernel_batch_f32 rejects keyword arguments",
            );
        }
        let (def, rows) = match args {
            [Value::Equation(def), Value::List(rows)] => (def, rows.borrow()),
            _ => {
                return self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "math.kernel_batch_f32 expects an equation and a list of scalar-input rows",
                )
            }
        };
        if rows.is_empty() || rows.len() > sema_kernel::metal_f32::MAX_BATCH_ROWS {
            return self.err_at(
                ctx,
                span,
                "ShapeError",
                "Metal batch row count is outside its declared bound",
            );
        }
        let mctx = self.math_ctx_for_equation(def);
        let program = match sema_kernel::metal_f32::lower(def, &|name| mctx.resolve(name)) {
            Ok(program) => program,
            Err(error) => return self.err_at(ctx, span, "KernelError", &error.to_string()),
        };
        if !program.min_vector_lens.is_empty() || program.scalar_count == 0 {
            return self.err_at(
                ctx,
                span,
                "KernelError",
                "Metal f32 batch inputs must be scalar equation parameters",
            );
        }
        let lane_count = program
            .scalar_count
            .checked_add(program.outputs.len())
            .and_then(|columns| columns.checked_mul(rows.len()));
        if !lane_count
            .and_then(|n| n.checked_mul(4))
            .is_some_and(|bytes| bytes <= sema_kernel::metal_f32::MAX_BATCH_BYTES)
        {
            return self.err_at(
                ctx,
                span,
                "ResourceLimit",
                "Metal f32 batch exceeds its bounded input/output storage",
            );
        }
        let mut input = Vec::with_capacity(rows.len() * program.scalar_count);
        for row in rows.iter() {
            let Value::List(columns) = row else {
                return self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "each Metal input row must be a list of finite numeric scalars",
                );
            };
            let columns = columns.borrow();
            if columns.len() != program.scalar_count {
                return self.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    "Metal input row width does not match equation parameters",
                );
            }
            for value in columns.iter() {
                let Some(number) = value.as_f64().filter(|_| value.is_numeric_scalar()) else {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "Metal inputs must be dimensionless numeric scalars",
                    );
                };
                let rounded = number as f32;
                if !number.is_finite() || !rounded.is_finite() {
                    return self.err_at(
                        ctx,
                        span,
                        "DomainError",
                        "Metal input is not finite and representable as f32",
                    );
                }
                input.push(rounded);
            }
        }
        let result = match sema_kernel::metal_f32::execute(&program, &input, rows.len()) {
            Ok(result) => result,
            Err(error) => return self.err_at(ctx, span, "KernelError", &error.to_string()),
        };
        let values = result
            .values
            .chunks_exact(result.columns)
            .map(|row| {
                Value::list(
                    row.iter()
                        .map(|value| Value::Float(f64::from(*value)))
                        .collect(),
                )
            })
            .collect();
        Ok(Value::dict(BTreeMap::from([
            ("values".into(), Value::list(values)),
            ("backend".into(), Value::str("metal")),
            ("precision".into(), Value::str("f32")),
            ("device".into(), Value::str(result.device)),
            (
                "native_wall_seconds".into(),
                Value::Float(result.wall_seconds),
            ),
            (
                "gpu_seconds".into(),
                result.gpu_seconds.map(Value::Float).unwrap_or(Value::None),
            ),
            (
                "host_input_bytes".into(),
                Value::Int(std::mem::size_of_val(input.as_slice()) as i64),
            ),
            (
                "host_output_numeric_bytes".into(),
                Value::Int(std::mem::size_of_val(result.values.as_slice()) as i64),
            ),
            (
                "runtime_value_payload_bytes".into(),
                Value::Int(
                    ((result.values.len() + rows.len()) * std::mem::size_of::<Value>()) as i64,
                ),
            ),
            (
                "buffer_bytes".into(),
                Value::Int(result.buffer_bytes as i64),
            ),
            (
                "device_allocated_bytes".into(),
                Value::Int(result.device_allocated_bytes as i64),
            ),
            (
                "recommended_working_set_bytes".into(),
                Value::Int(result.recommended_working_set_bytes as i64),
            ),
        ])))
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
        // Equations compute on plain numbers (§5.55, D157): a quantity crosses
        // the boundary only as an explicit magnitude, so the unit is visible.
        for (index, value) in args.iter().enumerate() {
            if let Some(quantity) = nested_quantity(value) {
                let name = def
                    .params
                    .get(index)
                    .map_or_else(|| format!("#{}", index + 1), |param| param.name.clone());
                return Err(Flow::Error(RtError::new(
                    "DimensionError",
                    quantity_boundary_message(
                        &format!("argument '{name}' for equation {}()", def.name),
                        quantity,
                    ),
                )));
            }
        }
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
        let mut mctx = self.math_ctx_for_equation(def);
        self.journal
            .record("equation.call", &[("fn", def.name.clone())]);
        // A kernel-able f64-lane equation runs natively; the value is
        // bit-identical to interpreting it (§5.28 "Native kernels"). Arguments
        // the kernel cannot take go through the interpreter, which reports
        // the identical error.
        let kernel = self
            .equation_kernel(def, &mctx)
            .map_err(|error| kernel_error_flow(&error, Some(self.locate(&self.pkg, span))))?;
        let native = kernel
            .and_then(|kernel| sema_math::native::call_native(&func_val(def), &kernel, &margs));
        let result = match native {
            Some(result) => result,
            // Called by definition (not by table name), so a derived
            // equation from `diff(eq, "x")` is callable like a declared one.
            None => mctx.call_def(def, margs),
        };
        match result {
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
        let mut mctx = self.math_ctx_for(&ctx.module);
        // Seed numeric runtime variables that the block references.
        let mut names = Vec::new();
        for it in items {
            collect_item_names(it, &mut names);
        }
        names.sort();
        names.dedup();
        for n in &names {
            if let Some(v) = ctx.env.get(n) {
                if let Some(quantity) = nested_quantity(&v) {
                    return Err(Flow::Error(RtError::new(
                        "DimensionError",
                        quantity_boundary_message(&format!("`{n}` in an equation block"), quantity),
                    )));
                }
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
