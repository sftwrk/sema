//! The equation evaluator (LANGUAGE §5.28): structural evaluation over
//! `MathValue`, native numeric kernels, and forward-mode dual-number autodiff
//! for `∇`/`∂`/`d`/jacobian/hessian/laplacian.

use std::collections::BTreeMap;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use sema_core::math_ast::*;

use crate::matrix::*;
use crate::value::*;

/// Describe a non-callable `∘` operand. Array-shaped operands get an explicit
/// redirect: `∘` is morphism composition, and the elementwise product they are
/// most likely reaching for is `⊙` (`MathBin::Hadamard`), a distinct operator.
///
/// `List`/`Tuple` are included because equation source has no matrix literal:
/// a matrix is written `[[1, 2], [3, 4]]` and coerced at the use site, so a
/// matrix operand of `∘` almost always arrives here still shaped as a list.
/// `⊙` accepts exactly these same shapes, so the redirect is actionable.
fn compose_operand_hint(value: &MathValue) -> String {
    match value {
        MathValue::Matrix { .. }
        | MathValue::ComplexMatrix { .. }
        | MathValue::SparseMatrix(_)
        | MathValue::Vector(_)
        | MathValue::ComplexVector(_)
        | MathValue::List(_)
        | MathValue::Tuple(_) => format!(
            "{} (∘ composes functions; use ⊙ for the elementwise Hadamard product)",
            value.type_name()
        ),
        _ => value.type_name().to_string(),
    }
}

const MAX_DOMAIN_ELEMENTS: i128 = 1_000_000;
/// Parameter name given to a native kernel lifted into a value by `∘`. It is
/// never bound (the `Native` arm of `apply` consumes the argument directly);
/// it exists so the lifted callable reports arity 1 like any other unary.
const NATIVE_COMPOSE_PARAM: &str = "x";

pub enum ItemOutcome {
    Bound(String, MathValue),
    Returned(MathValue),
    Evaluated(MathValue),
}

pub struct EvalCtx {
    pub(crate) vars: BTreeMap<String, MathValue>,
    /// Functions defined *during* this evaluation (`f(x) := ...` block items).
    /// Shadows `base_funcs` and is never written back, so per-evaluation
    /// definitions cannot leak into the shared program table.
    pub(crate) funcs: Rc<FuncTable>,
    /// Top-level program equations, built once and shared by every context
    /// created from the same program (see `with_funcs`).
    pub(crate) base_funcs: Rc<FuncTable>,
    /// True while evaluating the body of an f64-lane equation (all
    /// parameters `f64`/`Vec[f64]`, `crate::native`): literals are the
    /// nearest `f64` and scalar arithmetic/library calls follow IEEE-754.
    pub(crate) ieee: bool,
    /// Native backend for kernel-able equation callbacks (`crate::native`).
    pub(crate) kernels: Option<Rc<dyn crate::native::KernelProvider>>,
}

pub(crate) type R<T> = Result<T, MathError>;

/// Name -> callable for top-level equations.
pub type FuncTable = BTreeMap<String, Rc<FuncVal>>;

/// The constants every equation scope opens with; resolution shares this table.
const REAL_CONSTANTS: &[(&str, f64)] = &[
    ("pi", std::f64::consts::PI),
    ("π", std::f64::consts::PI),
    ("e", std::f64::consts::E),
    ("ℯ", std::f64::consts::E),
    ("tau", std::f64::consts::TAU),
    ("τ", std::f64::consts::TAU),
    ("inf", f64::INFINITY),
    ("infinity", f64::INFINITY),
];
const IMAGINARY_CONSTANTS: &[&str] = &["imaginary_unit", "ⅈ"];
pub fn is_constant_name(name: &str) -> bool {
    REAL_CONSTANTS.iter().any(|(key, _)| *key == name) || IMAGINARY_CONSTANTS.contains(&name)
}
pub(crate) fn constant_vars() -> BTreeMap<String, MathValue> {
    let mut vars: BTreeMap<String, MathValue> = REAL_CONSTANTS
        .iter()
        .map(|(name, value)| (name.to_string(), MathValue::Num(*value)))
        .collect();
    for name in IMAGINARY_CONSTANTS {
        vars.insert(
            name.to_string(),
            MathValue::Complex(crate::Complex64::new(0.0, 1.0).expect("i is finite")),
        );
    }
    vars
}

/// Build the callable for a top-level equation. Shares `def` instead of
/// copying its body, so cost is one allocation regardless of body AST size.
pub fn func_val(def: &Rc<EquationDef>) -> Rc<FuncVal> {
    Rc::new(FuncVal {
        params: def.params.iter().map(|p| p.name.clone()).collect(),
        param_types: def.params.iter().map(|p| p.ty.clone()).collect(),
        ret: def.ret.clone(),
        body: FuncBody::Block(def.clone()),
        captures: Rc::new(BTreeMap::new()),
        scope: None,
    })
}

pub fn scoped_func_val(
    def: &Rc<EquationDef>,
    scope: &Rc<std::cell::OnceCell<Rc<FuncTable>>>,
) -> Rc<FuncVal> {
    let mut value = func_val(def);
    Rc::get_mut(&mut value)
        .expect("fresh equation callable")
        .scope = Some(FuncScope::Module(Rc::downgrade(scope)));
    value
}

impl EvalCtx {
    pub fn new() -> EvalCtx {
        EvalCtx::with_funcs(Rc::new(FuncTable::new()))
    }

    /// Context over an already-built equation table. The table is shared, not
    /// copied, so this is O(1) in the number of program equations.
    pub fn with_funcs(base_funcs: Rc<FuncTable>) -> EvalCtx {
        EvalCtx {
            vars: constant_vars(),
            funcs: Rc::new(FuncTable::new()),
            base_funcs,
            ieee: false,
            kernels: None,
        }
    }

    /// Install the native backend that callback consumers (`ode`, `dae`,
    /// `orbit`, `Fix`, `nonlinear_program`, geometry callbacks) use for
    /// kernel-able f64-lane equations. Results are bit-identical either way.
    pub fn set_kernel_provider(&mut self, provider: Rc<dyn crate::native::KernelProvider>) {
        self.kernels = Some(provider);
    }

    /// The native form of a callback, when a provider is installed and the
    /// callback is a kernel-able f64-lane equation.
    pub(crate) fn native_callback(&self, f: &Rc<FuncVal>) -> R<Option<crate::native::NativeFn>> {
        let Some(provider) = self.kernels.clone() else {
            return Ok(None);
        };
        if crate::native::block_def(f).is_none() || !crate::native::func_is_f64_lane(&f.param_types)
        {
            return Ok(None);
        }
        provider.native(f, &|name| self.func(name))
    }

    /// Apply a callback, through its native form when it has one and the
    /// arguments fit it; otherwise (or without a native form) interpret.
    pub(crate) fn apply_callback(
        &mut self,
        f: &Rc<FuncVal>,
        native: Option<&crate::native::NativeFn>,
        args: Vec<MathValue>,
    ) -> R<MathValue> {
        if let Some(native) = native {
            if let Some(result) = crate::native::call_native(f, native.as_ref(), &args) {
                return result;
            }
        }
        self.apply(f, args)
    }

    /// Apply a top-level equation definition directly (not by table name), so
    /// a derived equation (`diff(eq, "x")`) is callable like a declared one.
    pub fn call_def(&mut self, def: &Rc<EquationDef>, args: Vec<MathValue>) -> R<MathValue> {
        self.apply(&func_val(def), args)
    }

    /// Resolve a callee name exactly as an equation call site does
    /// (block-local definitions, then program equations). Native-kernel
    /// lowering uses this so inlining resolves the same callee.
    pub fn resolve(&self, name: &str) -> Option<Rc<FuncVal>> {
        self.func(name)
    }

    /// Resolve a callable: block-local definitions shadow program equations.
    pub(crate) fn func(&self, name: &str) -> Option<Rc<FuncVal>> {
        self.funcs
            .get(name)
            .or_else(|| self.base_funcs.get(name))
            .cloned()
    }

    fn function_value(&self, name: &str) -> Option<Rc<FuncVal>> {
        if let Some(function) = self.funcs.get(name) {
            let mut value = (**function).clone();
            value.scope = Some(FuncScope::Local {
                locals: self.funcs.clone(),
                program: self.base_funcs.clone(),
            });
            Some(Rc::new(value))
        } else {
            self.base_funcs.get(name).cloned()
        }
    }

    pub(crate) fn enter_function_scope(
        &mut self,
        function: &FuncVal,
    ) -> Option<(Rc<FuncTable>, Rc<FuncTable>)> {
        let (locals, program) = match &function.scope {
            Some(FuncScope::Local { locals, program }) => (locals.clone(), program.clone()),
            _ if matches!(&function.body, FuncBody::Block(_)) => (
                Rc::new(FuncTable::new()),
                function
                    .scope_table()
                    .unwrap_or_else(|| self.base_funcs.clone()),
            ),
            _ => return None,
        };
        Some((
            std::mem::replace(&mut self.funcs, locals),
            std::mem::replace(&mut self.base_funcs, program),
        ))
    }

    pub(crate) fn restore_function_scope(
        &mut self,
        previous: Option<(Rc<FuncTable>, Rc<FuncTable>)>,
    ) {
        if let Some((locals, program)) = previous {
            self.funcs = locals;
            self.base_funcs = program;
        }
    }

    pub(crate) fn has_func(&self, name: &str) -> bool {
        self.funcs.contains_key(name) || self.base_funcs.contains_key(name)
    }

    /// Register a top-level equation as a callable.
    pub fn register(&mut self, def: &Rc<EquationDef>) {
        Rc::make_mut(&mut self.base_funcs).insert(def.name.clone(), func_val(def));
    }

    pub fn set_var(&mut self, name: &str, v: MathValue) {
        self.vars.insert(name.to_string(), v);
    }

    pub fn get_var(&self, name: &str) -> Option<MathValue> {
        self.vars.get(name).cloned()
    }

    /// Execute one equation-block/def item.
    pub fn run_item(&mut self, item: &EqItem) -> R<ItemOutcome> {
        match &item.kind {
            EqItemKind::Define {
                name,
                params: Some(ps),
                expr,
            } => {
                let params: Vec<String> = ps.iter().map(|p| p.name.clone()).collect();
                let mut captures = BTreeMap::new();
                sema_core::math_ast::visit_names(expr, &params, &mut |name, _, bound, _| {
                    if !bound {
                        if let Some(value) = self.vars.get(name) {
                            captures.insert(name.to_string(), value.clone());
                        }
                    }
                });
                let f = Rc::new(FuncVal {
                    params,
                    param_types: ps.iter().map(|p| p.ty.clone()).collect(),
                    ret: None,
                    body: FuncBody::Expr(Rc::new(expr.clone())),
                    captures: Rc::new(captures),
                    scope: None,
                });
                Rc::make_mut(&mut self.funcs).insert(name.clone(), f);
                Ok(ItemOutcome::Bound(name.clone(), MathValue::Bool(true)))
            }
            EqItemKind::Define {
                name,
                params: None,
                expr,
            } => {
                let v = self.eval(expr)?;
                self.vars.insert(name.clone(), v.clone());
                Ok(ItemOutcome::Bound(name.clone(), v))
            }
            EqItemKind::Return(e) => Ok(ItemOutcome::Returned(self.eval(e)?)),
            EqItemKind::Expr(e) => Ok(ItemOutcome::Evaluated(self.eval(e)?)),
        }
    }

    /// Call a registered function by name.
    pub fn call(&mut self, name: &str, args: Vec<MathValue>) -> R<MathValue> {
        let f = self.func(name).ok_or_else(|| MathError::Undefined {
            name: name.to_string(),
        })?;
        self.apply(&f, args)
    }

    pub(crate) fn apply(&mut self, f: &Rc<FuncVal>, args: Vec<MathValue>) -> R<MathValue> {
        if args.len() != f.params.len() {
            return Err(MathError::ShapeError {
                expected: format!("{} equation arguments", f.params.len()),
                got: format!("{} arguments", args.len()),
            });
        }
        // Callables that only `∘` can build own no parameter scope: they
        // consume the argument vector directly instead of binding names, so
        // they are dispatched before the annotation/scope machinery below.
        match &f.body {
            FuncBody::Native { canonical, kernel } => {
                let arg = args
                    .into_iter()
                    .next()
                    .expect("native composition operands are unary by construction");
                return self.scientific(canonical, *kernel, arg);
            }
            // Right-to-left application. Recursion depth equals the length of
            // the `∘` chain, which is bounded by the source expression.
            FuncBody::Compose { outer, inner } => {
                let intermediate = self.apply(inner, args)?;
                return self.apply(outer, vec![intermediate]);
            }
            FuncBody::Expr(_) | FuncBody::Block(_) => {}
        }
        let args = f
            .params
            .iter()
            .zip(&f.param_types)
            .zip(args)
            .map(|((name, ty), value)| {
                coerce_equation_annotation(value, ty.as_ref(), &format!("argument `{name}`"))
            })
            .collect::<R<Vec<_>>>()?;
        // Functions are pure and self-contained: fresh var scope with params
        // bound, sharing the global function table + constants.
        let saved = std::mem::take(&mut self.vars);
        self.vars = constant_vars(); // constants only
        self.vars.extend(
            f.captures
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
        let saved_scope = self.enter_function_scope(f);
        for (p, a) in f.params.iter().zip(args.into_iter()) {
            self.vars.insert(p.clone(), a);
        }
        // A top-level equation's lane is fixed by its own signature; a local
        // `g(x) := …` runs in the lane of the equation that calls it.
        let saved_lane = self.ieee;
        if let FuncBody::Block(_) = &f.body {
            self.ieee = crate::native::func_is_f64_lane(&f.param_types);
        }
        let out = (|| match &f.body {
            FuncBody::Expr(e) => self.eval(e),
            FuncBody::Block(def) => {
                let mut last = MathValue::Bool(true);
                let mut result = None;
                for it in &def.body {
                    match self.run_item(it)? {
                        ItemOutcome::Returned(v) => {
                            result = Some(v);
                            break;
                        }
                        ItemOutcome::Bound(_, v) | ItemOutcome::Evaluated(v) => last = v,
                    }
                }
                Ok(result.unwrap_or(last))
            }
            // Dispatched above, before any parameter was bound.
            FuncBody::Native { .. } | FuncBody::Compose { .. } => {
                unreachable!("`∘`-built callables return before the scope prologue")
            }
        })();
        self.vars = saved;
        self.restore_function_scope(saved_scope);
        self.ieee = saved_lane;
        out.and_then(|value| coerce_equation_annotation(value, f.ret.as_ref(), "return value"))
    }

    // ---- expression evaluation ---------------------------------------

    pub fn eval(&mut self, e: &MathExpr) -> R<MathValue> {
        match &e.kind {
            MathKind::Int(_) | MathKind::BigInt(_) | MathKind::Decimal(_) if self.ieee => {
                crate::native::f64_literal(&e.kind)
                    .expect("numeric literal kinds have an f64 reading")
                    .map(MathValue::Num)
            }
            MathKind::Int(i) => Ok(MathValue::Int(*i)),
            // Oversized integer and decimal literals lower exactly: the only
            // text→number constructors for equations live in `value.rs` and
            // enforce the shared digit/bit ceilings (§5.28).
            MathKind::BigInt(text) => Ok(MathValue::exact(BigRational::from_integer(
                exact_integer_literal(text)?,
            ))),
            MathKind::Decimal(text) => Ok(MathValue::exact(exact_decimal_literal(text)?)),
            MathKind::Bool(b) => Ok(MathValue::Bool(*b)),
            // A string literal in an equation is a symbolic variable (§5.31).
            MathKind::Str(s) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::var(s)))),
            MathKind::Infinity => Ok(MathValue::Num(f64::INFINITY)),
            MathKind::Name(n) => self
                .vars
                .get(n)
                .cloned()
                .or_else(|| self.function_value(n).map(MathValue::Func))
                .ok_or_else(|| MathError::Undefined { name: n.clone() }),
            MathKind::List(items) => Ok(MathValue::List(self.eval_all(items)?)),
            MathKind::Tuple(items) => Ok(MathValue::Tuple(self.eval_all(items)?)),
            MathKind::SetLit(items) => dedup_set(self.eval_all(items)?),
            MathKind::Range { lo, hi } => {
                let (lo, hi) = (self.eval_int(lo)?, self.eval_int(hi)?);
                let elements = i128::from(hi) - i128::from(lo);
                if elements > MAX_DOMAIN_ELEMENTS {
                    return Err(MathError::ResourceLimit {
                        msg: format!(
                            "equation range has {elements} elements, exceeding the {MAX_DOMAIN_ELEMENTS}-element limit"
                        ),
                    });
                }
                Ok(MathValue::List((lo..hi).map(MathValue::Int).collect()))
            }
            MathKind::Interval { .. } => Err(MathError::DomainError {
                msg: "interval [a,b] is only valid as an optimization/binder domain".into(),
            }),
            MathKind::Index { obj, index } => {
                let base = self.eval(obj)?;
                let i = self.eval_int(index)? as usize;
                index_value(&base, i)
            }
            MathKind::Attr { name, .. } => Err(MathError::NotImplemented {
                atlas: "§23".into(),
                symbol: format!("struct field access `.{name}` in equations"),
            }),
            MathKind::Unary { op, expr } => self.eval_unary(*op, expr),
            MathKind::Binary { op, left, right } => self.eval_binary(*op, left, right),
            MathKind::Abs(x) => {
                let value = self.eval(x)?;
                self.scientific("abs", f64::abs, value)
            }
            MathKind::Norm { expr, p } => {
                let v = self.eval(expr)?.as_vector().ok_or(MathError::ShapeError {
                    expected: "vector".into(),
                    got: "non-vector".into(),
                })?;
                let p = match p {
                    Some(pe) => self.eval(pe)?,
                    None => MathValue::Int(2),
                };
                Ok(MathValue::Num(norm_p(&v, &p)))
            }
            MathKind::Inner(a, b) => {
                let (x, y) = (self.vec(a)?, self.vec(b)?);
                if x.len() != y.len() {
                    return Err(MathError::ShapeError {
                        expected: format!("vectors of equal length ({})", x.len()),
                        got: format!("{}", y.len()),
                    });
                }
                Ok(MathValue::Num(x.iter().zip(&y).map(|(a, b)| a * b).sum()))
            }
            MathKind::BigOp { op, binder, body } => self.eval_bigop(*op, binder, body),
            MathKind::Integral { var, lo, hi, body } => self.eval_integral(var, lo, hi, body),
            MathKind::Quant { q, binder, pred } => self.eval_quant(*q, binder, pred),
            MathKind::Opt {
                op,
                binder,
                body,
                constraints,
            } => self.eval_opt(*op, binder.as_deref(), body, constraints),
            MathKind::Diff { op, target } => self.eval_diff(op, target),
            MathKind::Limit { var, to, body } => self.eval_limit(var, to, body),
            MathKind::Transpose(m) => {
                let mv = self.eval(m)?;
                transpose(&mv)
            }
            MathKind::Factorial(x) => {
                let n = self.eval_int(x)?;
                if n < 0 {
                    return Err(MathError::DomainError {
                        msg: "factorial of a negative".into(),
                    });
                }
                // Exact arbitrary-precision factorial. The per-step bit check
                // bounds the loop: growth is monotone, so at most ~1,754
                // multiplications fit under the 16,384-bit ceiling.
                let mut acc = BigInt::one();
                for k in 2..=n {
                    acc *= k;
                    if acc.bits() > crate::symbolic::MAX_EXACT_SCALAR_BITS {
                        return Err(MathError::ResourceLimit {
                            msg: format!(
                                "factorial({n}) requires more than the {}-bit exact-integer ceiling",
                                crate::symbolic::MAX_EXACT_SCALAR_BITS
                            ),
                        });
                    }
                }
                Ok(MathValue::exact(BigRational::from_integer(acc)))
            }
            MathKind::SetBuilder { binder, pred } => {
                let domain = self.eval_domain(&binder.domain)?;
                let mut out = Vec::new();
                for item in domain {
                    self.with_var(&binder.var, item.clone(), |ctx| {
                        match explicit_truth(&ctx.eval(pred)?)? {
                            crate::MathTruth::True => out.push(item.clone()),
                            crate::MathTruth::False => {}
                            crate::MathTruth::Unknown(_) => return Err(MathError::UnknownTruth),
                        }
                        Ok(())
                    })?;
                }
                dedup_set(out)
            }
            MathKind::Call { func, args } => self.eval_call(func, args),
        }
    }

    pub(crate) fn eval_all(&mut self, items: &[MathExpr]) -> R<Vec<MathValue>> {
        items.iter().map(|e| self.eval(e)).collect()
    }

    /// Evaluate to an `i64` index/range bound. Exact-lane values must be
    /// integers that fit `i64` (typed errors otherwise — a 2^100 index must
    /// never truncate through f64); floats keep their historical truncating
    /// conversion in the approximate lane.
    pub(crate) fn eval_int(&mut self, e: &MathExpr) -> R<i64> {
        let value = self.eval(e)?;
        if let Some(exact) = value.exact_rational() {
            if !exact.denom().is_one() {
                return Err(MathError::DomainError {
                    msg: format!(
                        "expected an integer, got exact rational {}",
                        value.display()
                    ),
                });
            }
            return exact
                .numer()
                .to_i64()
                .ok_or_else(|| MathError::ResourceLimit {
                    msg: "exact integer exceeds the i64 index/range domain".into(),
                });
        }
        value
            .as_f64()
            .map(|n| n as i64)
            .ok_or(MathError::ShapeError {
                expected: "int".into(),
                got: "non-numeric".into(),
            })
    }

    pub(crate) fn scalar(&mut self, e: &MathExpr) -> R<f64> {
        self.eval(e)?.as_f64().ok_or(MathError::ShapeError {
            expected: "scalar".into(),
            got: "non-numeric".into(),
        })
    }

    pub(crate) fn vec(&mut self, e: &MathExpr) -> R<Vec<f64>> {
        self.eval(e)?.as_vector().ok_or(MathError::ShapeError {
            expected: "vector".into(),
            got: "non-vector".into(),
        })
    }

    pub(crate) fn with_var<T>(
        &mut self,
        name: &str,
        v: MathValue,
        f: impl FnOnce(&mut Self) -> R<T>,
    ) -> R<T> {
        let prev = self.vars.insert(name.to_string(), v);
        let out = f(self);
        match prev {
            Some(p) => {
                self.vars.insert(name.to_string(), p);
            }
            None => {
                self.vars.remove(name);
            }
        }
        out
    }

    /// A scientific unary kernel at its call site. In the f64 lane a scalar or
    /// vector input maps through `function` with IEEE semantics (no
    /// finite-domain check); everywhere else the checked exact-lane rules hold.
    fn scientific(&self, name: &str, function: fn(f64) -> f64, value: MathValue) -> R<MathValue> {
        if self.ieee {
            match value {
                MathValue::Num(x) => return Ok(MathValue::Num(function(x))),
                MathValue::Vector(xs) => {
                    return Ok(MathValue::Vector(xs.into_iter().map(function).collect()))
                }
                other => return map_scientific_unary(name, function, other),
            }
        }
        map_scientific_unary(name, function, value)
    }

    fn eval_unary(&mut self, op: MathUnary, e: &MathExpr) -> R<MathValue> {
        match op {
            MathUnary::Neg => {
                let v = self.eval(e)?;
                match v {
                    // `-i64::MIN` promotes exactly instead of wrapping.
                    MathValue::Int(i) => {
                        Ok(i.checked_neg().map(MathValue::Int).unwrap_or_else(|| {
                            MathValue::exact(-BigRational::from_integer(BigInt::from(i)))
                        }))
                    }
                    MathValue::Exact(q) => Ok(MathValue::exact(-q)),
                    MathValue::Vector(xs) => Ok(MathValue::Vector(xs.iter().map(|x| -x).collect())),
                    MathValue::Sym(s) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::neg(
                        (*s).clone(),
                    )))),
                    other => Ok(MathValue::Num(-other.as_f64().ok_or(
                        MathError::ShapeError {
                            expected: "numeric".into(),
                            got: other.type_name().into(),
                        },
                    )?)),
                }
            }
            MathUnary::Not => Ok(MathValue::Truth(explicit_truth(&self.eval(e)?)?.not())),
            MathUnary::Sqrt => {
                let value = self.eval(e)?;
                self.scientific("sqrt", f64::sqrt, value)
            }
            MathUnary::Cbrt => {
                let value = self.eval(e)?;
                self.scientific("cbrt", f64::cbrt, value)
            }
        }
    }

    fn eval_binary(&mut self, op: MathBin, le: &MathExpr, re: &MathExpr) -> R<MathValue> {
        use MathBin::*;
        // Strong-Kleene logic. Numeric/container values never acquire an
        // implicit truth value, and Unknown remains explicit.
        match op {
            And => {
                let left = explicit_truth(&self.eval(le)?)?;
                return Ok(MathValue::Truth(left.and(explicit_truth(&self.eval(re)?)?)));
            }
            Or => {
                let left = explicit_truth(&self.eval(le)?)?;
                return Ok(MathValue::Truth(left.or(explicit_truth(&self.eval(re)?)?)));
            }
            Implies => {
                let left = explicit_truth(&self.eval(le)?)?;
                return Ok(MathValue::Truth(
                    left.implies(explicit_truth(&self.eval(re)?)?),
                ));
            }
            Iff => {
                let left = explicit_truth(&self.eval(le)?)?;
                return Ok(MathValue::Truth(left.iff(explicit_truth(&self.eval(re)?)?)));
            }
            Xor => {
                let left = explicit_truth(&self.eval(le)?)?;
                return Ok(MathValue::Truth(left.xor(explicit_truth(&self.eval(re)?)?)));
            }
            // `∘` is the one binary operator whose operands are callables
            // rather than values, so it resolves them itself instead of
            // falling through to the eager `self.eval` pair below.
            Compose => return self.eval_compose(le, re),
            _ => {}
        }
        let l = self.eval(le)?;
        let r = self.eval(re)?;
        match op {
            Eq => return Ok(MathValue::Bool(l.eq_val(&r))),
            Ne => return Ok(MathValue::Bool(!l.eq_val(&r))),
            In => return Ok(MathValue::Bool(set_contains(&r, &l)?)),
            NotIn => return Ok(MathValue::Bool(!set_contains(&r, &l)?)),
            Subset => return Ok(MathValue::Bool(is_subset(&l, &r, true)?)),
            SubsetEq => return Ok(MathValue::Bool(is_subset(&l, &r, false)?)),
            Superset => return Ok(MathValue::Bool(is_subset(&r, &l, false)?)),
            Union => return set_op(&l, &r, SetJoin::Union),
            Inter => return set_op(&l, &r, SetJoin::Inter),
            SetDiff => return set_op(&l, &r, SetJoin::Diff),
            SymDiff => return set_op(&l, &r, SetJoin::SymDiff),
            _ => {}
        }
        // Comparisons stay in the exact rational lane whenever both operands
        // have scalar representations. Converting a QQ to f64 here loses the
        // distinction between adjacent integers above 2^53.
        if matches!(op, Lt | Le | Gt | Ge) {
            if let Some(ordering) = l.numeric_cmp(&r) {
                return Ok(MathValue::Bool(match op {
                    Lt => ordering.is_lt(),
                    Le => ordering.is_le(),
                    Gt => ordering.is_gt(),
                    Ge => ordering.is_ge(),
                    _ => unreachable!("comparison operator was validated"),
                }));
            }
        }
        // Vector/matrix products & elementwise.
        if let Some(v) = self.numeric_binop(op, &l, &r)? {
            return Ok(v);
        }
        Err(MathError::ShapeError {
            expected: "compatible numeric operands".into(),
            got: format!("{} {} {}", l.type_name(), bin_sym(op), r.type_name()),
        })
    }

    /// `f ∘ g` (LANGUAGE §5.28) — build the composed callable, do not apply it.
    ///
    /// **Application order is right-to-left**, the standard mathematical
    /// reading: `(f ∘ g)(x) = f(g(x))`. `g` runs first and its result becomes
    /// the argument of `f`.
    ///
    /// **Lazy.** This returns a value; nothing is evaluated until the result is
    /// called. `f ∘ g ∘ h` therefore costs three `Rc` allocations and zero
    /// applications, and each operand keeps sharing its original body.
    ///
    /// **Arity.** The composition inherits `g`'s parameter list, so
    /// `(f ∘ g)(x, y) = f(g(x, y))` is well-formed. `f` must take exactly one
    /// argument, because `g` yields exactly one value; any other arity is a
    /// typed error here, at composition time, rather than at application time.
    ///
    /// **Associativity.** `∘` parses left-associatively, so `f ∘ g ∘ h` builds
    /// `(f ∘ g) ∘ h`. Applying it runs `h`, then `g`, then `f` — the same order
    /// as `f ∘ (g ∘ h)`, so the two groupings are observationally equal.
    ///
    /// **Matrices are rejected**, not treated as an elementwise product: `⊙`
    /// (`MathBin::Hadamard`) already spells that, and aliasing `∘` onto it
    /// would leave morphism composition with no spelling at all.
    fn eval_compose(&mut self, le: &MathExpr, re: &MathExpr) -> R<MathValue> {
        let outer = self.callable_operand(le, "left")?;
        let inner = self.callable_operand(re, "right")?;
        if outer.params.len() != 1 {
            return Err(MathError::ShapeError {
                expected:
                    "left operand of ∘ to take exactly 1 argument, the result of the right operand"
                        .into(),
                got: format!("a callable taking {} arguments", outer.params.len()),
            });
        }
        Ok(MathValue::Func(Rc::new(FuncVal {
            params: inner.params.clone(),
            param_types: inner.param_types.clone(),
            ret: outer.ret.clone(),
            body: FuncBody::Compose { outer, inner },
            captures: Rc::new(BTreeMap::new()),
            scope: None,
        })))
    }

    /// Resolve one `∘` operand to a callable.
    ///
    /// A bare name is looked up as a variable or equation *first*, so a user
    /// definition always shadows; only an otherwise-unresolvable name is
    /// lifted from the scientific unary kernel table. That lift is confined to
    /// this operator on purpose: `MathKind::Name` never yields a native kernel
    /// as a value, and widening it here would make `sin` a first-class value
    /// everywhere. Kernels of other arities stay non-composable, since only
    /// the unary table carries an arity this operator can honour.
    fn callable_operand(&mut self, e: &MathExpr, side: &str) -> R<Rc<FuncVal>> {
        if let MathKind::Name(name) = &e.kind {
            if !self.vars.contains_key(name) && !self.has_func(name) {
                if let Some((canonical, kernel)) = scientific_unary(name) {
                    return Ok(Rc::new(FuncVal {
                        params: vec![NATIVE_COMPOSE_PARAM.to_string()],
                        param_types: vec![None],
                        ret: None,
                        body: FuncBody::Native { canonical, kernel },
                        captures: Rc::new(BTreeMap::new()),
                        scope: None,
                    }));
                }
            }
        }
        match self.eval(e)? {
            MathValue::Func(f) => Ok(f),
            other => Err(MathError::DTypeError {
                expected: format!("a callable as the {side} operand of ∘"),
                got: compose_operand_hint(&other),
            }),
        }
    }

    /// Scalar/vector/matrix arithmetic dispatch.
    fn numeric_binop(&self, op: MathBin, l: &MathValue, r: &MathValue) -> R<Option<MathValue>> {
        use MathBin::*;
        // Python-compatible floor division and modulo are closed over exact
        // integers/rationals. Handle them before generic symbolic propagation,
        // which cannot represent `//` as an unevaluated algebraic operator.
        if matches!(op, FloorDiv | Mod) {
            // i64 fast path first (mirrors the ordinary runtime), promoting
            // exactly on the single overflowing case `i64::MIN // -1`.
            if let (MathValue::Int(a), MathValue::Int(b)) = (l, r) {
                let (quotient, remainder) =
                    crate::python_i64_divmod(*a, *b).ok_or(MathError::DomainError {
                        msg: "division by zero".into(),
                    })?;
                return Ok(Some(match op {
                    FloorDiv => match quotient {
                        Some(value) => MathValue::Int(value),
                        None => {
                            MathValue::exact(BigRational::from_integer(-BigInt::from(i64::MIN)))
                        }
                    },
                    _ => MathValue::Int(remainder),
                }));
            }
            if let (Some(left), Some(right)) = (l.exact_rational(), r.exact_rational()) {
                if right.is_zero() {
                    return Err(MathError::DomainError {
                        msg: "division by zero".into(),
                    });
                }
                let quotient = floor_rational(&(&left / &right));
                let value = if matches!(op, FloorDiv) {
                    BigRational::from_integer(quotient)
                } else {
                    left - BigRational::from_integer(quotient) * right
                };
                return Ok(Some(MathValue::exact(value)));
            }
        }
        // Exact scalar lane (§5.28): Int/Exact operand pairs never round-trip
        // through f64. `Sym` operands keep the symbolic-propagation lane below
        // so CAS behavior is unchanged.
        if !matches!(l, MathValue::Sym(_)) && !matches!(r, MathValue::Sym(_)) {
            // i64 fast path, mirroring the ordinary runtime's checked path.
            if let (MathValue::Int(a), MathValue::Int(b)) = (l, r) {
                let fast = match op {
                    Add => a.checked_add(*b),
                    Sub => a.checked_sub(*b),
                    Mul => a.checked_mul(*b),
                    _ => None,
                };
                if let Some(value) = fast {
                    return Ok(Some(MathValue::Int(value)));
                }
            }
            if let (Some(a), Some(b)) = (l.exact_rational(), r.exact_rational()) {
                let integral_exponent = !matches!(op, Pow) || b.denom().is_one();
                if matches!(op, Add | Sub | Mul | Div | Pow) && integral_exponent {
                    let value = match op {
                        Add => crate::symbolic::checked_exact_add(&a, &b, "addition")?,
                        Sub => crate::symbolic::checked_exact_add(&a, &(-b), "subtraction")?,
                        Mul => crate::symbolic::checked_exact_mul(&a, &b, "multiplication")?,
                        Div => {
                            if b.is_zero() {
                                return Err(MathError::DomainError {
                                    msg: "division by zero".into(),
                                });
                            }
                            // Integer/integer true division forms an exact
                            // rational — never an f64 quotient.
                            crate::symbolic::checked_exact_div(&a, &b, "division")?
                        }
                        Pow => crate::symbolic::checked_exact_pow(&a, b.numer())?,
                        _ => unreachable!("exact-lane operators were filtered"),
                    };
                    return Ok(Some(MathValue::exact(value)));
                }
                // A non-integer exact exponent falls through to the f64 lane:
                // the explicit exact→approx boundary for radicals, mirroring
                // the ordinary runtime's non-integer-exponent fallback.
            }
        }
        // Symbolic propagation (§5.31): if either operand is symbolic, build a
        // symbolic result instead of computing a number.
        if matches!(l, MathValue::Sym(_)) || matches!(r, MathValue::Sym(_)) {
            if let (Some(a), Some(b)) = (to_sym(l), to_sym(r)) {
                let res = match op {
                    Add => crate::symbolic::Sym::checked_add(a, b)?,
                    Sub => crate::symbolic::Sym::checked_sub(a, b)?,
                    Mul => crate::symbolic::Sym::checked_mul(a, b)?,
                    Div => crate::symbolic::Sym::checked_div(a, b)?,
                    Pow => crate::symbolic::Sym::checked_pow(a, b)?,
                    _ => return Ok(None),
                };
                return Ok(Some(MathValue::Sym(Rc::new(res))));
            }
        }
        // Scalar op Scalar in the approximate lane (any float operand). In the
        // f64 lane `/` is IEEE division (x/0 = ±inf, 0/0 = NaN); `//` and `%`
        // keep Python's ZeroDivisionError semantics in both lanes.
        let zero_division_checked =
            |op: MathBin| matches!(op, FloorDiv | Mod) || (op == Div && !self.ieee);
        if let (Some(a), Some(b)) = (l.as_f64(), r.as_f64()) {
            if zero_division_checked(op) && b == 0.0 {
                return Err(MathError::DomainError {
                    msg: "division by zero".into(),
                });
            }
            let val = match op {
                Add => a + b,
                Sub => a - b,
                Mul => a * b,
                Div => a / b,
                FloorDiv => crate::python_float_divmod(a, b).0,
                Mod => crate::python_float_divmod(a, b).1,
                Pow => crate::native::F64_POW(a, b),
                _ => return Ok(None),
            };
            return Ok(Some(MathValue::Num(val)));
        }
        let lv = l.as_vector();
        let rv = r.as_vector();
        // Scalar/vector broadcasting. Division-family zero checks are shared
        // with ordinary tensor semantics.
        if let (Some(s), Some(v)) = (l.as_f64(), &rv) {
            if zero_division_checked(op) && v.iter().any(|value| *value == 0.0) {
                return Err(MathError::DomainError {
                    msg: "vector division by zero".into(),
                });
            }
            let f: Option<fn(f64, f64) -> f64> = match op {
                Add => Some(|a, b| a + b),
                Sub => Some(|a, b| a - b),
                Mul => Some(|a, b| a * b),
                Div => Some(|a, b| a / b),
                FloorDiv => Some(|a, b| crate::python_float_divmod(a, b).0),
                Mod => Some(|a, b| crate::python_float_divmod(a, b).1),
                Pow => Some(|a, b| a.powf(b)),
                _ => None,
            };
            if let Some(f) = f {
                return Ok(Some(MathValue::Vector(
                    v.iter().map(|value| f(s, *value)).collect(),
                )));
            }
        }
        if let (Some(v), Some(s)) = (&lv, r.as_f64()) {
            if zero_division_checked(op) && s == 0.0 {
                return Err(MathError::DomainError {
                    msg: "vector division by zero".into(),
                });
            }
            let f: Option<fn(f64, f64) -> f64> = match op {
                Add => Some(|a, b| a + b),
                Sub => Some(|a, b| a - b),
                Mul => Some(|a, b| a * b),
                Div => Some(|a, b| a / b),
                FloorDiv => Some(|a, b| crate::python_float_divmod(a, b).0),
                Mod => Some(|a, b| crate::python_float_divmod(a, b).1),
                Pow => Some(|a, b| a.powf(b)),
                _ => None,
            };
            if let Some(f) = f {
                return Ok(Some(MathValue::Vector(
                    v.iter().map(|value| f(*value, s)).collect(),
                )));
            }
        }
        // vector +/- vector, Hadamard.
        if let (Some(a), Some(b)) = (&lv, &rv) {
            if a.len() == b.len() {
                let f: Option<fn(f64, f64) -> f64> = match op {
                    Add => Some(|x, y| x + y),
                    Sub => Some(|x, y| x - y),
                    Hadamard => Some(|x, y| x * y),
                    Div if self.ieee || b.iter().all(|value| *value != 0.0) => Some(|x, y| x / y),
                    FloorDiv if b.iter().all(|value| *value != 0.0) => {
                        Some(|x, y| crate::python_float_divmod(x, y).0)
                    }
                    Mod if b.iter().all(|value| *value != 0.0) => {
                        Some(|x, y| crate::python_float_divmod(x, y).1)
                    }
                    Div | FloorDiv | Mod => {
                        return Err(MathError::DomainError {
                            msg: "vector division by zero".into(),
                        })
                    }
                    _ => None,
                };
                if let Some(f) = f {
                    return Ok(Some(MathValue::Vector(
                        a.iter().zip(b).map(|(x, y)| f(*x, *y)).collect(),
                    )));
                }
            }
        }
        // Matrix products.
        if is_matrix(l) || is_matrix(r) {
            return matrix_binop(op, l, r).map(Some);
        }
        Ok(None)
    }

    pub(crate) fn eval_domain(&mut self, e: &MathExpr) -> R<Vec<MathValue>> {
        match self.eval(e)? {
            MathValue::List(items) | MathValue::Set(items) => Ok(items),
            MathValue::Vector(v) => Ok(v.into_iter().map(MathValue::Num).collect()),
            other => Err(MathError::DomainError {
                msg: format!("cannot iterate domain of type {}", other.type_name()),
            }),
        }
    }

    fn eval_bigop(&mut self, op: BigOpKind, binder: &Binder, body: &MathExpr) -> R<MathValue> {
        let domain = self.eval_domain(&binder.domain)?;
        match op {
            BigOpKind::Sum | BigOpKind::Prod => {
                let is_sum = matches!(op, BigOpKind::Sum);
                // Exact accumulation while every term stays in the exact lane;
                // the first approximate term switches the aggregate to f64 at
                // an explicit boundary (never element-wise rounding).
                let mut exact_acc: Option<BigRational> = Some(if is_sum {
                    BigRational::zero()
                } else {
                    BigRational::one()
                });
                let mut approx_acc = if is_sum { 0.0 } else { 1.0 };
                for item in domain {
                    let term = self.with_var(&binder.var, item, |ctx| ctx.eval(body))?;
                    let exact_term = term.exact_rational();
                    match (&mut exact_acc, exact_term) {
                        (Some(acc), Some(term)) => {
                            *acc = if is_sum {
                                crate::symbolic::checked_exact_add(acc, &term, "sum")?
                            } else {
                                crate::symbolic::checked_exact_mul(acc, &term, "product")?
                            };
                        }
                        _ => {
                            if let Some(acc) = exact_acc.take() {
                                approx_acc = crate::symbolic::rational_to_f64(&acc);
                            }
                            let term = term.as_f64().ok_or(MathError::ShapeError {
                                expected: "scalar".into(),
                                got: "non-numeric".into(),
                            })?;
                            if is_sum {
                                approx_acc += term;
                            } else {
                                approx_acc *= term;
                            }
                        }
                    }
                }
                Ok(match exact_acc {
                    Some(value) => MathValue::exact(value),
                    None => MathValue::Num(approx_acc),
                })
            }
            BigOpKind::UnionN | BigOpKind::InterN => {
                const MAX_FINITE_SET_FAMILY: usize = 4_096;
                const MAX_FINITE_SET_FAMILY_WORK: usize = 1_000_000;
                const MAX_FINITE_SET_COMPARISON_WORK: usize = 1_000_000;
                if domain.len() > MAX_FINITE_SET_FAMILY {
                    return Err(MathError::ResourceLimit {
                        msg: format!(
                            "indexed set family exceeds the {MAX_FINITE_SET_FAMILY}-set limit"
                        ),
                    });
                }
                if domain.is_empty() && matches!(op, BigOpKind::InterN) {
                    return Err(MathError::UnknownUniverse);
                }
                let mut acc: Option<MathValue> = None;
                let mut work = 0usize;
                let mut comparison_work = 0usize;
                for item in domain {
                    let set = self.with_var(&binder.var, item, |ctx| ctx.eval(body))?;
                    let set_len = set_items(&set)?.len();
                    work = work
                        .checked_add(set_len)
                        .filter(|work| *work <= MAX_FINITE_SET_FAMILY_WORK)
                        .ok_or_else(|| MathError::ResourceLimit {
                            msg: format!(
                                "indexed set operation exceeds the {MAX_FINITE_SET_FAMILY_WORK}-element family-work limit"
                            ),
                        })?;
                    acc = Some(match acc {
                        None => set,
                        Some(a) => {
                            let width =
                                set_items(&a)?.len().checked_add(set_len).ok_or_else(|| {
                                    MathError::ResourceLimit {
                                        msg: "indexed set comparison-work estimate overflowed"
                                            .into(),
                                    }
                                })?;
                            comparison_work = comparison_work
                                .checked_add(width.checked_mul(width).ok_or_else(|| {
                                    MathError::ResourceLimit {
                                        msg: "indexed set comparison-work estimate overflowed"
                                            .into(),
                                    }
                                })?)
                                .filter(|work| *work <= MAX_FINITE_SET_COMPARISON_WORK)
                                .ok_or_else(|| MathError::ResourceLimit {
                                    msg: format!(
                                        "indexed set operation exceeds the {MAX_FINITE_SET_COMPARISON_WORK}-comparison work limit"
                                    ),
                                })?;
                            set_op(
                                &a,
                                &set,
                                if matches!(op, BigOpKind::UnionN) {
                                    SetJoin::Union
                                } else {
                                    SetJoin::Inter
                                },
                            )?
                        }
                    });
                }
                match acc {
                    Some(value) => Ok(value),
                    None => dedup_set(Vec::new()),
                }
            }
        }
    }

    fn eval_quant(&mut self, q: QuantKind, binder: &Binder, pred: &MathExpr) -> R<MathValue> {
        let domain = match self.eval_domain(&binder.domain) {
            Ok(d) => d,
            Err(_) => return Err(MathError::UnboundedDomain),
        };
        let mut true_count = 0usize;
        let mut unknown = Option::<crate::MathTruth>::None;
        for item in domain {
            match self.with_var(&binder.var, item, |ctx| explicit_truth(&ctx.eval(pred)?))? {
                crate::MathTruth::True => true_count += 1,
                crate::MathTruth::Unknown(reason) => {
                    let next = crate::MathTruth::Unknown(reason);
                    unknown = Some(match unknown.take() {
                        Some(previous) => previous.and(next),
                        None => next,
                    });
                }
                crate::MathTruth::False if matches!(q, QuantKind::Forall) => {
                    return Ok(MathValue::Truth(crate::MathTruth::False));
                }
                crate::MathTruth::False => {}
            }
            if matches!(q, QuantKind::Exists) && true_count != 0 {
                return Ok(MathValue::Truth(crate::MathTruth::True));
            }
            if matches!(q, QuantKind::ExistsUnique) && true_count > 1 {
                return Ok(MathValue::Truth(crate::MathTruth::False));
            }
        }
        Ok(MathValue::Truth(match q {
            QuantKind::Forall if unknown.is_none() => crate::MathTruth::True,
            QuantKind::Forall => unknown.unwrap(),
            QuantKind::Exists if unknown.is_none() => crate::MathTruth::False,
            QuantKind::Exists => unknown.unwrap(),
            QuantKind::ExistsUnique if unknown.is_some() => unknown.unwrap(),
            QuantKind::ExistsUnique if true_count == 1 => crate::MathTruth::True,
            QuantKind::ExistsUnique => crate::MathTruth::False,
        }))
    }

    fn eval_call(&mut self, func: &MathExpr, args: &[MathExpr]) -> R<MathValue> {
        let name = match &func.kind {
            MathKind::Name(n) => n.clone(),
            // Namespaced spellings (`sparse.matmul(...)`) dispatch as dotted
            // builtin keys; the registry, checker, and docs use the same keys.
            // User-defined equation names can never contain a dot, so this
            // cannot shadow a local function.
            MathKind::Attr { obj, name } if matches!(&obj.kind, MathKind::Name(_)) => {
                match &obj.kind {
                    MathKind::Name(namespace) => format!("{namespace}.{name}"),
                    _ => unreachable!("guarded by the match arm"),
                }
            }
            _ => {
                // Higher-order: evaluate func to a Func value.
                let f = self.eval(func)?;
                let argv = self.eval_all(args)?;
                return match f {
                    MathValue::Func(f) => self.apply(&f, argv),
                    _ => Err(MathError::DomainError {
                        msg: "call of a non-function".into(),
                    }),
                };
            }
        };
        // User-defined function?
        if let Some(f) = self.func(&name) {
            let argv = self.eval_all(args)?;
            return self.apply(&f, argv);
        }
        // A variable holding a callable is callable. `∘` is the operator that
        // makes this common — `twice := f ∘ g` then `twice(x)` — but any
        // `h := some_equation` binding lands here too. Checked after the
        // equation table (so named equations keep winning) and before the
        // builtins (so a local binding shadows a kernel, matching how `∘`
        // resolves its own operands). A non-callable variable falls through to
        // the builtin path, which reports the name as undefined as before.
        if let Some(MathValue::Func(f)) = self.vars.get(&name).cloned() {
            let argv = self.eval_all(args)?;
            return self.apply(&f, argv);
        }
        self.eval_builtin(&name, args)
    }

    fn eval_builtin(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        // Higher-order numeric kernels inspect callable arguments before the
        // ordinary eager argument path.
        match name {
            "Fix" => return self.kernel_fix(args),
            "ode" => return self.kernel_ode(args),
            "dae" => return self.kernel_dae(args),
            "poisson" => return self.kernel_poisson(args),
            "heat_equation" => return self.kernel_heat_equation(args),
            "wave_equation" => return self.kernel_wave_equation(args),
            "linear_program" | "lp" => return self.kernel_linear_program(args),
            "quadratic_program" | "qp" => return self.kernel_quadratic_program(args),
            "nonlinear_program" | "nlp" => return self.kernel_nonlinear_program(args),
            "mixed_integer_program" | "mip" => return self.kernel_mixed_integer_program(args),
            "prove_identity" | "rewrite" => {
                if args.len() != 2 {
                    return Err(MathError::ShapeError {
                        expected: format!("2 arguments for {name}"),
                        got: format!("{} arguments", args.len()),
                    });
                }
                return Ok(MathValue::Proof(crate::prove_polynomial_identity(
                    &args[0], &args[1],
                )));
            }
            "jvp" => {
                if args.len() != 2 {
                    return Err(MathError::ShapeError {
                        expected: "2 arguments for jvp(target, tangent)".into(),
                        got: format!("{} arguments", args.len()),
                    });
                }
                return self.jvp(&args[0], &args[1]);
            }
            "vjp" => {
                if args.len() != 2 {
                    return Err(MathError::ShapeError {
                        expected: "2 arguments for vjp(target, cotangent)".into(),
                        got: format!("{} arguments", args.len()),
                    });
                }
                return self.vjp(&args[0], &args[1]);
            }
            "wirtinger" => {
                if args.len() != 1 {
                    return Err(MathError::ShapeError {
                        expected: "1 argument for wirtinger(target)".into(),
                        got: format!("{} arguments", args.len()),
                    });
                }
                return self.wirtinger(&args[0]);
            }
            "Reals" => {
                return Err(MathError::DomainError {
                    msg: "Reals(n) is a domain marker, valid only in an optimization binder".into(),
                })
            }
            _ if crate::category_type::is_category_type_builtin(name) => {
                return self.kernel_category_type(name, args);
            }
            _ if crate::constraints::is_constraint_builtin(name) => {
                return self.kernel_constraints(name, args);
            }
            _ if crate::discrete::is_discrete_builtin(name) => {
                return self.kernel_discrete(name, args);
            }
            _ if crate::geometry::is_geometry_builtin(name) => {
                return self.kernel_geometry(name, args);
            }
            _ if crate::topology::is_topology_builtin(name) => {
                return self.kernel_topology(name, args);
            }
            _ => {}
        }
        if let Some((canonical, function)) = scientific_unary(name) {
            if args.len() != 1 {
                return Err(unary_arity_error(name, args.len()));
            }
            let value = self.eval(&args[0])?;
            return self.scientific(canonical, function, value);
        }
        if name == "norm" && !matches!(args.len(), 1 | 2) {
            return Err(MathError::ShapeError {
                expected: "1 or 2 arguments for norm".into(),
                got: format!("{} arguments", args.len()),
            });
        }
        let numeric_arity = match name {
            "floor" | "ceil" | "round" | "trunc" | "fract" | "supremum" | "sup" | "infimum"
            | "inf" => Some(1),
            "atan2" | "hypot" => Some(2),
            "conjugate" | "conj" | "overbar" | "real_part" | "Re" | "imag_part" | "Im"
            | "polar" => Some(1),
            "nullspace" | "ker" | "image" | "im" | "span" => Some(1),
            "det"
            | "determinant"
            | "tr"
            | "trace"
            | "rank"
            | "dim"
            | "inv"
            | "inverse"
            | "transpose"
            | "adjoint"
            | "qr"
            | "eigh"
            | "eig"
            | "eigenvalues"
            | "eigenvectors"
            | "spectrum"
            | "spec"
            | "svd"
            | "lu"
            | "cholesky"
            | "pseudoinverse"
            | "pinv"
            | "condition_number"
            | "cond"
            | "matrix_exp"
            | "matrix_log"
            | "matrix_sqrt"
            | "dft"
            | "DFT"
            | "fft"
            | "FFT"
            | "ifft"
            | "IFFT"
            | "fourier"
            | "autocorrelation"
            | "hilbert_transform"
            | "normal_fit"
            | "bernoulli_moments"
            | "bernoulli_fit"
            | "uniform_fit"
            | "exponential_moments"
            | "exponential_fit"
            | "poisson_moments"
            | "poisson_fit"
            | "probability"
            | "P"
            | "mutual_information"
            | "MI"
            | "anova_oneway"
            | "zeta"
            | "ζ" => Some(1),
            "solve"
            | "linalg.solve"
            | "outer"
            | "inner"
            | "kron"
            | "hadamard"
            | "proj"
            | "convolution"
            | "convolve"
            | "cross_correlation"
            | "correlate"
            | "matmul"
            | "matvec"
            | "sparse.matmul"
            | "sparse.solve"
            | "sparse.lstsq"
            | "least_squares"
            | "lstsq"
            | "wavelet"
            | "radon_transform"
            | "normal_moments"
            | "bernoulli_pmf"
            | "bernoulli_cdf"
            | "bernoulli_ppf"
            | "bernoulli_log_likelihood"
            | "uniform_moments"
            | "exponential_pdf"
            | "exponential_cdf"
            | "exponential_ppf"
            | "exponential_log_likelihood"
            | "poisson_pmf"
            | "poisson_cdf"
            | "poisson_ppf"
            | "poisson_log_likelihood"
            | "linear_regression"
            | "pearson_test"
            | "spearman_test"
            | "t_test_1samp"
            | "t_test_ind"
            | "t_test_rel"
            | "chi_square_test"
            | "mann_whitney_u"
            | "conditional_probability"
            | "moment"
            | "quantile"
            | "histogram"
            | "bayes_update"
            | "regression"
            | "mod"
            | "greater"
            | "C"
            | "choose"
            | "beta"
            | "Β"
            | "bessel_j"
            | "Jν"
            | "bessel_y"
            | "Yν"
            | "polylog"
            | "legendre"
            | "hermite" => Some(2),
            "sparse" => Some(5),
            "sparse.transpose" | "sparse.lu" | "sparse.eigs" => Some(1),
            "normal_pdf"
            | "normal_logpdf"
            | "normal_cdf"
            | "normal_sf"
            | "normal_logcdf"
            | "normal_logsf"
            | "normal_ppf"
            | "normal_logppf"
            | "uniform_pdf"
            | "uniform_cdf"
            | "uniform_ppf"
            | "bernoulli_sample"
            | "exponential_sample"
            | "poisson_sample"
            | "normal_log_likelihood"
            | "uniform_log_likelihood"
            | "stft"
            | "STFT"
            | "ks_normal_test" => Some(3),
            "normal_sample" | "uniform_sample" => Some(4),
            _ => None,
        };
        if let Some(expected) = numeric_arity {
            if args.len() != expected {
                return Err(MathError::ShapeError {
                    expected: format!("{expected} argument(s) for {name}"),
                    got: format!("{} arguments", args.len()),
                });
            }
        }
        match name {
            "partial" if args.len() != 2 => {
                return Err(MathError::ShapeError {
                    expected: "2 arguments for partial".into(),
                    got: format!("{} arguments", args.len()),
                })
            }
            "taylor" | "symbolic.sum" | "symbolic.product" | "symbolic_sum"
            | "symbolic_product"
                if args.len() != 4 =>
            {
                return Err(MathError::ShapeError {
                    expected: format!("4 arguments for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "normalize" | "assumptions" if args.len() != 1 => {
                return Err(MathError::ShapeError {
                    expected: format!("1 argument for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "collect" | "groebner" if args.len() != 2 => {
                return Err(MathError::ShapeError {
                    expected: format!("2 arguments for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "resultant" | "normal_form" if args.len() != 3 => {
                return Err(MathError::ShapeError {
                    expected: format!("3 arguments for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "cancel" if args.len() != 1 => {
                return Err(MathError::ShapeError {
                    expected: "1 argument for cancel".into(),
                    got: format!("{} arguments", args.len()),
                })
            }
            "integrate" if !matches!(args.len(), 2 | 4) => {
                return Err(MathError::ShapeError {
                    expected: "2 or 4 arguments for integrate".into(),
                    got: format!("{} arguments", args.len()),
                })
            }
            "limit" if !matches!(args.len(), 3 | 4) => {
                return Err(MathError::ShapeError {
                    expected: "3 or 4 arguments for limit".into(),
                    got: format!("{} arguments", args.len()),
                })
            }
            "series" if args.len() != 4 => {
                return Err(MathError::ShapeError {
                    expected: "4 arguments for series".into(),
                    got: format!("{} arguments", args.len()),
                })
            }
            "is_prime" | "factorint" | "next_prime" | "prev_prime" | "prime_nth" | "prime"
            | "prime_count" | "primepi" | "totient" | "divisors" | "divisor_count" | "mobius"
            | "continued_fraction" | "quadratic_residues" | "primitive_root"
                if args.len() != 1 =>
            {
                return Err(MathError::ShapeError {
                    expected: format!("1 argument for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "mod_inverse"
            | "crt"
            | "chinese_remainder"
            | "prove_bezout"
            | "polynomial_interpolate"
            | "resample"
            | "integer_nth_root"
                if args.len() != 2 =>
            {
                return Err(MathError::ShapeError {
                    expected: format!("2 arguments for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "linear_interpolate"
            | "nearest_interpolate"
            | "spline"
            | "cubic_spline"
            | "bspline"
            | "discrete_log"
            | "diophantine"
                if args.len() != 3 =>
            {
                return Err(MathError::ShapeError {
                    expected: format!("3 arguments for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "rbf_interpolate" if args.len() != 4 => {
                return Err(MathError::ShapeError {
                    expected: "4 arguments for rbf_interpolate".into(),
                    got: format!("{} arguments", args.len()),
                })
            }
            "interpolate" if args.len() != 3 => {
                return Err(MathError::ShapeError {
                    expected: format!("3 arguments for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "verify_bezout" if args.len() != 5 => {
                return Err(MathError::ShapeError {
                    expected: "5 arguments for verify_bezout".into(),
                    got: format!("{} arguments", args.len()),
                })
            }
            "expectation" | "E" | "mean" | "variance" | "Var" | "std" | "entropy" | "H"
                if args.len() != 1 =>
            {
                return Err(MathError::ShapeError {
                    expected: format!("1 argument for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            "covariance" | "Cov" | "correlation" | "Corr" | "cross_entropy" | "kl_divergence"
            | "D_KL" | "js_divergence" | "JS"
                if args.len() != 2 =>
            {
                return Err(MathError::ShapeError {
                    expected: format!("2 arguments for {name}"),
                    got: format!("{} arguments", args.len()),
                })
            }
            _ => {}
        }
        let a = self.eval_all(args)?;
        let s = |i: usize| a.get(i).and_then(|v| v.as_f64());
        match name {
            "conjugate" | "conj" | "overbar" => equation_conjugate(&a[0]),
            "real_part" | "Re" => equation_real_part(&a[0]),
            "imag_part" | "Im" => equation_imag_part(&a[0]),
            "polar" => equation_polar(&a[0]),
            "atan2" if self.ieee && all_num(&a) => Ok(MathValue::Num(crate::native::F64_ATAN2(
                num(&a[0]),
                num(&a[1]),
            ))),
            "hypot" if self.ieee && all_num(&a) => Ok(MathValue::Num(crate::native::F64_HYPOT(
                num(&a[0]),
                num(&a[1]),
            ))),
            "atan2" => equation_real_binary("atan2", crate::native::F64_ATAN2, &a),
            "hypot" => equation_real_binary("hypot", crate::native::F64_HYPOT, &a),
            "supremum" | "sup" => Ok(MathValue::Num(fold_args(&a, f64::max)?)),
            "infimum" | "inf" => Ok(MathValue::Num(fold_args(&a, f64::min)?)),
            "greater" => Ok(MathValue::Bool(
                a[0].numeric_cmp(&a[1])
                    .ok_or_else(|| MathError::DTypeError {
                        expected: "two ordered finite real scalars for greater".into(),
                        got: format!("{} and {}", a[0].type_name(), a[1].type_name()),
                    })?
                    == std::cmp::Ordering::Greater,
            )),
            "mod" => self
                .numeric_binop(MathBin::Mod, &a[0], &a[1])?
                .ok_or_else(|| MathError::DTypeError {
                    expected: "two compatible numeric operands for mod".into(),
                    got: format!("{} and {}", a[0].type_name(), a[1].type_name()),
                }),
            // f64 lane: IEEE minNum/maxNum left fold over scalar arguments and
            // IEEE rounding to an f64 (NaN/inf propagate, no exact detour).
            "min" if self.ieee && all_num(&a) => {
                Ok(MathValue::Num(ieee_fold(&a, crate::native::F64_MIN)))
            }
            "max" if self.ieee && all_num(&a) => {
                Ok(MathValue::Num(ieee_fold(&a, crate::native::F64_MAX)))
            }
            "min" => Ok(MathValue::Num(fold_args(&a, crate::native::F64_MIN)?)),
            "max" => Ok(MathValue::Num(fold_args(&a, crate::native::F64_MAX)?)),
            "floor" if self.ieee && all_num(&a) => Ok(MathValue::Num(num(&a[0]).floor())),
            "ceil" if self.ieee && all_num(&a) => Ok(MathValue::Num(num(&a[0]).ceil())),
            "round" if self.ieee && all_num(&a) => Ok(MathValue::Num(num(&a[0]).round_ties_even())),
            "trunc" if self.ieee && all_num(&a) => Ok(MathValue::Num(num(&a[0]).trunc())),
            "floor" => exact_rounding("floor", RoundMode::Floor, &a),
            "ceil" => exact_rounding("ceil", RoundMode::Ceil, &a),
            "round" => exact_rounding("round", RoundMode::HalfEven, &a),
            "trunc" => exact_rounding("trunc", RoundMode::Trunc, &a),
            "fract" => exact_rounding("fract", RoundMode::Fract, &a),
            "sgn" => Ok(MathValue::Int(s(0).ok_or(argerr("sgn"))?.signum() as i64)),
            "C" | "choose" => {
                checked_binomial(exact_i64_arg(name, &a, 0)?, exact_i64_arg(name, &a, 1)?)
            }
            "beta" | "Β" => Ok(MathValue::Num(crate::special::beta(
                s(0).ok_or(argerr("beta"))?,
                s(1).ok_or(argerr("beta"))?,
            )?)),
            "bessel_j" | "Jν" => Ok(MathValue::Num(crate::special::bessel_j(
                exact_i64_arg("bessel_j", &a, 0)?,
                s(1).ok_or(argerr("bessel_j"))?,
            )?)),
            "bessel_y" | "Yν" => Ok(MathValue::Num(crate::special::bessel_y(
                exact_i64_arg("bessel_y", &a, 0)?,
                s(1).ok_or(argerr("bessel_y"))?,
            )?)),
            "zeta" | "ζ" => Ok(MathValue::Num(crate::special::riemann_zeta(
                s(0).ok_or(argerr("zeta"))?,
            )?)),
            "polylog" => Ok(MathValue::Num(crate::special::polylog(
                s(0).ok_or(argerr("polylog"))?,
                s(1).ok_or(argerr("polylog"))?,
            )?)),
            "legendre" => Ok(MathValue::Num(crate::special::legendre(
                exact_i64_arg("legendre", &a, 0)?,
                s(1).ok_or(argerr("legendre"))?,
            )?)),
            "hermite" => Ok(MathValue::Num(crate::special::hermite(
                exact_i64_arg("hermite", &a, 0)?,
                s(1).ok_or(argerr("hermite"))?,
            )?)),
            "is_prime" => Ok(MathValue::Bool(crate::is_prime(&exact_integer_arg(
                "is_prime", &a, 0,
            )?)?)),
            "factorint" => Ok(MathValue::List(
                crate::factorint(&exact_integer_arg("factorint", &a, 0)?)?
                    .into_iter()
                    .map(|(prime, exponent)| {
                        MathValue::Tuple(vec![
                            MathValue::Int(prime as i64),
                            MathValue::Int(exponent as i64),
                        ])
                    })
                    .collect(),
            )),
            "next_prime" => Ok(MathValue::exact(BigRational::from_integer(
                crate::next_prime(&exact_integer_arg("next_prime", &a, 0)?)?,
            ))),
            "prev_prime" => Ok(MathValue::exact(BigRational::from_integer(
                crate::prev_prime(&exact_integer_arg("prev_prime", &a, 0)?)?,
            ))),
            "prime_nth" | "prime" => Ok(MathValue::exact(BigRational::from_integer(
                crate::prime_nth(&exact_integer_arg(name, &a, 0)?)?,
            ))),
            "prime_count" | "primepi" => Ok(MathValue::exact(BigRational::from_integer(
                crate::prime_count(&exact_integer_arg(name, &a, 0)?)?,
            ))),
            "totient" => Ok(MathValue::exact(BigRational::from_integer(crate::totient(
                &exact_integer_arg("totient", &a, 0)?,
            )?))),
            "divisors" => Ok(MathValue::List(
                crate::divisors(&exact_integer_arg("divisors", &a, 0)?)?
                    .into_iter()
                    .map(|value| MathValue::Int(value as i64))
                    .collect(),
            )),
            "divisor_count" => Ok(MathValue::exact(BigRational::from_integer(BigInt::from(
                crate::divisor_count(&exact_integer_arg("divisor_count", &a, 0)?)?,
            )))),
            "mobius" => Ok(MathValue::Int(
                crate::mobius(&exact_integer_arg("mobius", &a, 0)?)? as i64,
            )),
            "integer_nth_root" => Ok(MathValue::exact(BigRational::from_integer(
                crate::integer_nth_root(
                    &exact_integer_arg("integer_nth_root", &a, 0)?,
                    &exact_integer_arg("integer_nth_root", &a, 1)?,
                )?,
            ))),
            "continued_fraction" => {
                let value = a[0].exact_rational().ok_or_else(|| MathError::DTypeError {
                    expected: "exact rational argument to continued_fraction".into(),
                    got: a[0].type_name().into(),
                })?;
                Ok(MathValue::List(
                    crate::continued_fraction(value.numer(), value.denom())?
                        .into_iter()
                        .map(|term| MathValue::exact(BigRational::from_integer(term)))
                        .collect(),
                ))
            }
            "quadratic_residues" => Ok(MathValue::List(
                crate::quadratic_residues(&exact_integer_arg("quadratic_residues", &a, 0)?)?
                    .into_iter()
                    .map(|value| MathValue::Int(value as i64))
                    .collect(),
            )),
            "discrete_log" => Ok(MathValue::exact(BigRational::from_integer(
                crate::discrete_log(
                    &exact_integer_arg("discrete_log", &a, 0)?,
                    &exact_integer_arg("discrete_log", &a, 1)?,
                    &exact_integer_arg("discrete_log", &a, 2)?,
                )?,
            ))),
            "primitive_root" => Ok(MathValue::exact(BigRational::from_integer(
                crate::primitive_root(&exact_integer_arg("primitive_root", &a, 0)?)?,
            ))),
            "diophantine" => {
                let (left, right) = crate::diophantine(
                    &exact_integer_arg("diophantine", &a, 0)?,
                    &exact_integer_arg("diophantine", &a, 1)?,
                    &exact_integer_arg("diophantine", &a, 2)?,
                )?;
                Ok(MathValue::Tuple(vec![
                    MathValue::exact(BigRational::from_integer(left)),
                    MathValue::exact(BigRational::from_integer(right)),
                ]))
            }
            "prove_bezout" => Ok(MathValue::Proof(crate::prove_bezout(
                &exact_integer_arg("prove_bezout", &a, 0)?,
                &exact_integer_arg("prove_bezout", &a, 1)?,
            ))),
            "verify_bezout" => Ok(MathValue::Proof(crate::verify_bezout(
                &exact_integer_arg("verify_bezout", &a, 0)?,
                &exact_integer_arg("verify_bezout", &a, 1)?,
                &exact_integer_arg("verify_bezout", &a, 2)?,
                &exact_integer_arg("verify_bezout", &a, 3)?,
                &exact_integer_arg("verify_bezout", &a, 4)?,
            ))),
            "mod_inverse" => Ok(MathValue::exact(BigRational::from_integer(
                crate::mod_inverse(
                    &exact_integer_arg("mod_inverse", &a, 0)?,
                    &exact_integer_arg("mod_inverse", &a, 1)?,
                )?,
            ))),
            "crt" | "chinese_remainder" => {
                let moduli = exact_integer_list_arg(name, &a, 0)?;
                let residues = exact_integer_list_arg(name, &a, 1)?;
                let (solution, modulus) = crate::crt(&moduli, &residues)?;
                Ok(MathValue::Tuple(vec![
                    MathValue::exact(BigRational::from_integer(solution)),
                    MathValue::exact(BigRational::from_integer(modulus)),
                ]))
            }
            // Interpolation (bounded Newton form, exact and finite-real lanes).
            "interpolate" => equation_interpolate(&a),
            "polynomial_interpolate" => equation_polynomial_interpolate(&a),
            "linear_interpolate" | "nearest_interpolate" | "spline" | "cubic_spline" => {
                equation_piecewise_interpolate(name, &a)
            }
            "bspline" => equation_bspline(&a),
            "resample" => equation_resample(&a),
            "rbf_interpolate" => equation_rbf_interpolate(&a),
            // Linear algebra.
            "det" | "determinant" => crate::sparse_complex::determinant_dispatch(&a[0]),
            "tr" | "trace" => crate::sparse_complex::trace_dispatch(&a[0]),
            "rank" => Ok(MathValue::Int(
                crate::sparse_complex::rank_dispatch(&a[0])? as i64
            )),
            "dim" => Ok(MathValue::Int(dim_of(&a[0]) as i64)),
            "inv" | "inverse" => crate::sparse_complex::inverse_dispatch(&a[0]),
            "pseudoinverse" | "pinv" => crate::sparse_complex::pseudoinverse_dispatch(&a[0]),
            "condition_number" | "cond" => Ok(MathValue::Num(
                crate::sparse_complex::condition_number_dispatch(&a[0])?,
            )),
            "least_squares" | "lstsq" => {
                crate::sparse_complex::least_squares_dispatch(&a[0], &a[1])
            }
            "qr" => crate::sparse_complex::qr_dispatch(&a[0]),
            "lu" => crate::sparse_complex::lu_dispatch(&a[0]),
            "cholesky" => crate::sparse_complex::cholesky_dispatch(&a[0]),
            "svd" => crate::sparse_complex::svd_dispatch(&a[0]),
            "matrix_exp" => crate::sparse_complex::matrix_exponential_dispatch(&a[0]),
            "matrix_sqrt" => crate::sparse_complex::matrix_sqrt_dispatch(&a[0]),
            "matrix_log" => crate::sparse_complex::matrix_logarithm_dispatch(&a[0]),
            "eigh" | "eig" => crate::sparse_complex::eigh_dispatch(&a[0]),
            "eigenvalues" | "spectrum" | "spec" => equation_eigen_component(&a[0], 0),
            "eigenvectors" => equation_eigen_component(&a[0], 1),
            "image" | "im" | "span" => crate::sparse_complex::image_dispatch(&a[0]),
            "nullspace" | "ker" => crate::sparse_complex::nullspace_dispatch(&a[0]),
            // Linear-algebra solve `A x = b`; symbolic `solve(expr, var)` is
            // routed to the CAS arm below when the first arg is symbolic.
            "solve" | "linalg.solve" if !matches!(a.first(), Some(MathValue::Sym(_))) => {
                crate::sparse_complex::solve_dispatch(&a[0], &a[1])
            }
            // Bounded dense real/complex products and the CSR sparse slice.
            "matmul" => crate::sparse_complex::dense_matmul_value(&a[0], &a[1]),
            "matvec" => crate::sparse_complex::dense_matvec_value(&a[0], &a[1]),
            "sparse" => crate::sparse_complex::sparse_construct(&a),
            "sparse.matmul" => crate::sparse_complex::sparse_matmul(&a[0], &a[1]),
            "sparse.solve" => crate::sparse_complex::sparse_solve(&a[0], &a[1]),
            "sparse.transpose" => crate::sparse_complex::sparse_transpose(&a[0]),
            "sparse.lstsq" => crate::sparse_complex::sparse_lstsq(&a[0], &a[1]),
            "sparse.lu" => crate::sparse_complex::sparse_lu(&a[0]),
            "sparse.eigs" => crate::sparse_complex::sparse_eigs(&a[0], 1_000, 1e-10),
            "outer" => outer(&a[0], &a[1]),
            "transpose" | "adjoint" => transpose(&a[0]),
            "norm" => {
                let values = a[0].as_vector().ok_or(MathError::ShapeError {
                    expected: "vector".into(),
                    got: a[0].type_name().into(),
                })?;
                let p = a.get(1).cloned().unwrap_or(MathValue::Int(2));
                Ok(MathValue::Num(norm_p(&values, &p)))
            }
            "inner" => {
                let (left, right) = (
                    a[0].as_vector().ok_or(MathError::ShapeError {
                        expected: "vector".into(),
                        got: a[0].type_name().into(),
                    })?,
                    a[1].as_vector().ok_or(MathError::ShapeError {
                        expected: "vector".into(),
                        got: a[1].type_name().into(),
                    })?,
                );
                if left.len() != right.len() {
                    return Err(MathError::ShapeError {
                        expected: format!("vectors of equal length ({})", left.len()),
                        got: right.len().to_string(),
                    });
                }
                Ok(MathValue::Num(
                    left.iter().zip(&right).map(|(x, y)| x * y).sum(),
                ))
            }
            "kron" => matrix_binop(MathBin::Kron, &a[0], &a[1]),
            "hadamard" => matrix_binop(MathBin::Hadamard, &a[0], &a[1]),
            "proj" => projection(&a[0], &a[1]),
            "convolution" | "convolve" => convolution(&a[0], &a[1]),
            "cross_correlation" | "correlate" => cross_correlation(&a[0], &a[1]),
            "dft" | "DFT" => crate::dft_value(&a[0]),
            "fft" | "FFT" | "fourier" => crate::fft_value(&a[0]),
            "ifft" | "IFFT" => crate::ifft_value(&a[0]),
            "autocorrelation" => crate::autocorrelation_value(&a[0]),
            "stft" | "STFT" => crate::stft_value(
                &a[0],
                exact_integer_arg(name, &a, 1)?.to_usize().ok_or_else(|| {
                    MathError::DomainError {
                        msg: "stft window_size must be a non-negative machine integer".into(),
                    }
                })?,
                exact_integer_arg(name, &a, 2)?.to_usize().ok_or_else(|| {
                    MathError::DomainError {
                        msg: "stft hop_size must be a non-negative machine integer".into(),
                    }
                })?,
            ),
            "hilbert_transform" => crate::hilbert_transform_value(&a[0]),
            "wavelet" => crate::haar_wavelet_value(
                &a[0],
                exact_integer_arg(name, &a, 1)?.to_usize().ok_or_else(|| {
                    MathError::DomainError {
                        msg: "wavelet levels must be a non-negative machine integer".into(),
                    }
                })?,
            ),
            "radon_transform" => crate::radon_transform_value(&a[0], &a[1]),
            "normal_pdf" => Ok(MathValue::Num(crate::normal_pdf(
                normal_scalar(&a[0], "x")?,
                normal_scalar(&a[1], "loc")?,
                normal_scalar(&a[2], "scale")?,
            )?)),
            "normal_logpdf" => Ok(MathValue::Num(crate::normal_logpdf(
                normal_scalar(&a[0], "x")?,
                normal_scalar(&a[1], "loc")?,
                normal_scalar(&a[2], "scale")?,
            )?)),
            "normal_cdf" => Ok(MathValue::Num(crate::normal_cdf(
                normal_scalar(&a[0], "x")?,
                normal_scalar(&a[1], "loc")?,
                normal_scalar(&a[2], "scale")?,
            )?)),
            "normal_sf" => Ok(MathValue::Num(crate::normal_sf(
                normal_scalar(&a[0], "x")?,
                normal_scalar(&a[1], "loc")?,
                normal_scalar(&a[2], "scale")?,
            )?)),
            "normal_logcdf" => Ok(MathValue::Num(crate::normal_logcdf(
                normal_scalar(&a[0], "x")?,
                normal_scalar(&a[1], "loc")?,
                normal_scalar(&a[2], "scale")?,
            )?)),
            "normal_logsf" => Ok(MathValue::Num(crate::normal_logsf(
                normal_scalar(&a[0], "x")?,
                normal_scalar(&a[1], "loc")?,
                normal_scalar(&a[2], "scale")?,
            )?)),
            "normal_ppf" => Ok(MathValue::Num(crate::normal_ppf(
                normal_scalar(&a[0], "probability")?,
                normal_scalar(&a[1], "loc")?,
                normal_scalar(&a[2], "scale")?,
            )?)),
            "normal_logppf" => Ok(MathValue::Num(crate::normal_logppf(
                normal_scalar(&a[0], "log_probability")?,
                normal_scalar(&a[1], "loc")?,
                normal_scalar(&a[2], "scale")?,
            )?)),
            "normal_sample" => Ok(MathValue::Vector(crate::normal_sample(
                distribution_scalar(&a[0], name, "location")?,
                distribution_scalar(&a[1], name, "scale")?,
                sample_count(name, &a, 2)?,
                sample_seed(name, &a, 3)?,
            )?)),
            "normal_moments" => Ok(MathValue::Vector(
                crate::normal_moments(
                    distribution_scalar(&a[0], name, "location")?,
                    distribution_scalar(&a[1], name, "scale")?,
                )?
                .to_vec(),
            )),
            "normal_fit" => Ok(MathValue::Vector(
                crate::normal_fit(&data_vec(&a[0])?)?.to_vec(),
            )),
            "normal_log_likelihood" => Ok(MathValue::Num(crate::normal_log_likelihood(
                &data_vec(&a[0])?,
                distribution_scalar(&a[1], name, "location")?,
                distribution_scalar(&a[2], name, "scale")?,
            )?)),
            "bernoulli_pmf" => Ok(MathValue::Num(crate::bernoulli_pmf(
                strict_i64_arg(name, &a, 0)?,
                distribution_scalar(&a[1], name, "probability")?,
            )?)),
            "bernoulli_cdf" => Ok(MathValue::Num(crate::bernoulli_cdf(
                strict_i64_arg(name, &a, 0)?,
                distribution_scalar(&a[1], name, "probability")?,
            )?)),
            "bernoulli_ppf" => Ok(MathValue::Int(crate::bernoulli_ppf(
                distribution_scalar(&a[0], name, "quantile")?,
                distribution_scalar(&a[1], name, "probability")?,
            )?)),
            "bernoulli_sample" => Ok(integer_list(crate::bernoulli_sample(
                distribution_scalar(&a[0], name, "probability")?,
                sample_count(name, &a, 1)?,
                sample_seed(name, &a, 2)?,
            )?)),
            "bernoulli_moments" => Ok(MathValue::Vector(
                crate::bernoulli_moments(distribution_scalar(&a[0], name, "probability")?)?
                    .to_vec(),
            )),
            "bernoulli_fit" => Ok(MathValue::Num(crate::bernoulli_fit(&integer_data(
                name, &a, 0,
            )?)?)),
            "bernoulli_log_likelihood" => Ok(MathValue::Num(crate::bernoulli_log_likelihood(
                &integer_data(name, &a, 0)?,
                distribution_scalar(&a[1], name, "probability")?,
            )?)),
            "uniform_pdf" => Ok(MathValue::Num(crate::uniform_pdf(
                distribution_scalar(&a[0], name, "value")?,
                distribution_scalar(&a[1], name, "low")?,
                distribution_scalar(&a[2], name, "high")?,
            )?)),
            "uniform_cdf" => Ok(MathValue::Num(crate::uniform_cdf(
                distribution_scalar(&a[0], name, "value")?,
                distribution_scalar(&a[1], name, "low")?,
                distribution_scalar(&a[2], name, "high")?,
            )?)),
            "uniform_ppf" => Ok(MathValue::Num(crate::uniform_ppf(
                distribution_scalar(&a[0], name, "quantile")?,
                distribution_scalar(&a[1], name, "low")?,
                distribution_scalar(&a[2], name, "high")?,
            )?)),
            "uniform_sample" => Ok(MathValue::Vector(crate::uniform_sample(
                distribution_scalar(&a[0], name, "low")?,
                distribution_scalar(&a[1], name, "high")?,
                sample_count(name, &a, 2)?,
                sample_seed(name, &a, 3)?,
            )?)),
            "uniform_moments" => Ok(MathValue::Vector(
                crate::uniform_moments(
                    distribution_scalar(&a[0], name, "low")?,
                    distribution_scalar(&a[1], name, "high")?,
                )?
                .to_vec(),
            )),
            "uniform_fit" => Ok(MathValue::Vector(
                crate::uniform_fit(&data_vec(&a[0])?)?.to_vec(),
            )),
            "uniform_log_likelihood" => Ok(MathValue::Num(crate::uniform_log_likelihood(
                &data_vec(&a[0])?,
                distribution_scalar(&a[1], name, "low")?,
                distribution_scalar(&a[2], name, "high")?,
            )?)),
            "exponential_pdf" => Ok(MathValue::Num(crate::exponential_pdf(
                distribution_scalar(&a[0], name, "value")?,
                distribution_scalar(&a[1], name, "rate")?,
            )?)),
            "exponential_cdf" => Ok(MathValue::Num(crate::exponential_cdf(
                distribution_scalar(&a[0], name, "value")?,
                distribution_scalar(&a[1], name, "rate")?,
            )?)),
            "exponential_ppf" => Ok(MathValue::Num(crate::exponential_ppf(
                distribution_scalar(&a[0], name, "quantile")?,
                distribution_scalar(&a[1], name, "rate")?,
            )?)),
            "exponential_sample" => Ok(MathValue::Vector(crate::exponential_sample(
                distribution_scalar(&a[0], name, "rate")?,
                sample_count(name, &a, 1)?,
                sample_seed(name, &a, 2)?,
            )?)),
            "exponential_moments" => Ok(MathValue::Vector(
                crate::exponential_moments(distribution_scalar(&a[0], name, "rate")?)?.to_vec(),
            )),
            "exponential_fit" => Ok(MathValue::Num(crate::exponential_fit(&data_vec(&a[0])?)?)),
            "exponential_log_likelihood" => Ok(MathValue::Num(crate::exponential_log_likelihood(
                &data_vec(&a[0])?,
                distribution_scalar(&a[1], name, "rate")?,
            )?)),
            "poisson_pmf" => Ok(MathValue::Num(crate::poisson_pmf(
                strict_i64_arg(name, &a, 0)?,
                distribution_scalar(&a[1], name, "rate")?,
            )?)),
            "poisson_cdf" => Ok(MathValue::Num(crate::poisson_cdf(
                strict_i64_arg(name, &a, 0)?,
                distribution_scalar(&a[1], name, "rate")?,
            )?)),
            "poisson_ppf" => Ok(MathValue::Int(crate::poisson_ppf(
                distribution_scalar(&a[0], name, "quantile")?,
                distribution_scalar(&a[1], name, "rate")?,
            )?)),
            "poisson_sample" => Ok(integer_list(crate::poisson_sample(
                distribution_scalar(&a[0], name, "rate")?,
                sample_count(name, &a, 1)?,
                sample_seed(name, &a, 2)?,
            )?)),
            "poisson_moments" => Ok(MathValue::Vector(
                crate::poisson_moments(distribution_scalar(&a[0], name, "rate")?)?.to_vec(),
            )),
            "poisson_fit" => Ok(MathValue::Num(crate::poisson_fit(&integer_data(
                name, &a, 0,
            )?)?)),
            "poisson_log_likelihood" => Ok(MathValue::Num(crate::poisson_log_likelihood(
                &integer_data(name, &a, 0)?,
                distribution_scalar(&a[1], name, "rate")?,
            )?)),
            "linear_regression" | "regression" => Ok(MathValue::Vector(
                crate::linear_regression(&data_vec(&a[0])?, &data_vec(&a[1])?)?.to_vec(),
            )),
            "pearson_test" => Ok(MathValue::Vector(
                crate::pearson_test(&data_vec(&a[0])?, &data_vec(&a[1])?)?.to_vec(),
            )),
            "spearman_test" => Ok(MathValue::Vector(
                crate::spearman_test(&data_vec(&a[0])?, &data_vec(&a[1])?)?.to_vec(),
            )),
            "t_test_1samp" => Ok(MathValue::Vector(
                crate::t_test_1samp(
                    &data_vec(&a[0])?,
                    distribution_scalar(&a[1], name, "expected_mean")?,
                )?
                .to_vec(),
            )),
            "t_test_ind" => Ok(MathValue::Vector(
                crate::t_test_ind(&data_vec(&a[0])?, &data_vec(&a[1])?)?.to_vec(),
            )),
            "t_test_rel" => Ok(MathValue::Vector(
                crate::t_test_rel(&data_vec(&a[0])?, &data_vec(&a[1])?)?.to_vec(),
            )),
            "chi_square_test" => Ok(MathValue::Vector(
                crate::chi_square_test(&data_vec(&a[0])?, &data_vec(&a[1])?)?.to_vec(),
            )),
            "anova_oneway" => Ok(MathValue::Vector(
                crate::anova_oneway(&grouped_data(&a[0])?)?.to_vec(),
            )),
            "mann_whitney_u" => Ok(MathValue::Vector(
                crate::mann_whitney_u(&data_vec(&a[0])?, &data_vec(&a[1])?)?.to_vec(),
            )),
            "ks_normal_test" => Ok(MathValue::Vector(
                crate::ks_normal_test(
                    &data_vec(&a[0])?,
                    distribution_scalar(&a[1], name, "location")?,
                    distribution_scalar(&a[2], name, "scale")?,
                )?
                .to_vec(),
            )),
            // Probability / information (over concrete lists).
            "probability" | "P" => Ok(MathValue::Num(crate::probability(&data_vec(&a[0])?)?)),
            "conditional_probability" => Ok(MathValue::Num(crate::conditional_probability(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "moment" => Ok(MathValue::Num(crate::moment(
                &data_vec(&a[0])?,
                exact_i64_arg("moment", &a, 1)?,
            )?)),
            "quantile" => Ok(MathValue::Num(crate::quantile(
                &data_vec(&a[0])?,
                s(1).ok_or(argerr("quantile"))?,
            )?)),
            "histogram" => {
                let (counts, edges) =
                    crate::histogram(&data_vec(&a[0])?, exact_i64_arg("histogram", &a, 1)?)?;
                Ok(MathValue::Tuple(vec![
                    MathValue::List(counts.into_iter().map(MathValue::Int).collect()),
                    MathValue::Vector(edges),
                ]))
            }
            "mutual_information" | "MI" => {
                // The joint matrix arrives in the nested-list spelling every
                // other dense kernel accepts (`det([[1.0, 2.0], [3.0, 4.0]])`),
                // because an equation list literal always evaluates to
                // `MathValue::List` — never to `Matrix`. Share their checked
                // conversion so the registry's canonical example dispatches.
                let Some((rows, cols, joint)) = crate::matrix::checked_matrix(&a[0], name)? else {
                    return Err(MathError::ShapeError {
                        expected: "rank-2 finite joint-probability matrix".into(),
                        got: a[0].type_name().into(),
                    });
                };
                Ok(MathValue::Num(crate::mutual_information(
                    rows, cols, &joint,
                )?))
            }
            "bayes_update" => Ok(MathValue::Vector(crate::bayes_update(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "expectation" | "E" | "mean" => Ok(MathValue::Num(crate::mean(&data_vec(&a[0])?)?)),
            "variance" | "Var" => Ok(MathValue::Num(crate::variance(&data_vec(&a[0])?)?)),
            "std" => Ok(MathValue::Num(crate::standard_deviation(&data_vec(
                &a[0],
            )?)?)),
            "covariance" | "Cov" => Ok(MathValue::Num(crate::covariance(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "correlation" | "Corr" => Ok(MathValue::Num(crate::correlation(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "entropy" | "H" => Ok(MathValue::Num(crate::entropy(&data_vec(&a[0])?)?)),
            "cross_entropy" => Ok(MathValue::Num(crate::cross_entropy(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "kl_divergence" | "D_KL" => Ok(MathValue::Num(crate::kl_divergence(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            "js_divergence" | "JS" => Ok(MathValue::Num(crate::js_divergence(
                &data_vec(&a[0])?,
                &data_vec(&a[1])?,
            )?)),
            // Symbolic algebra (§5.31): build and manipulate symbolic forms.
            "sym" => Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?))),
            "simplify" => Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?.simplify()))),
            "normalize" => multivariate_symbolic(crate::polynomial_normalize(&as_sym(&a[0])?)),
            "collect" => {
                multivariate_symbolic(crate::polynomial_collect(&as_sym(&a[0])?, &sym_var(&a[1])))
            }
            "resultant" => multivariate_symbolic(crate::resultant(
                &as_sym(&a[0])?,
                &as_sym(&a[1])?,
                &sym_var(&a[2]),
            )),
            "groebner" => {
                let expressions = symbolic_values(&a[0])?;
                let variables = ordered_variables(&a[1])?;
                let basis = crate::groebner(&expressions, &variables)
                    .map_err(|msg| MathError::DomainError { msg })?;
                Ok(MathValue::List(
                    basis
                        .into_iter()
                        .map(|value| MathValue::Sym(Rc::new(value)))
                        .collect(),
                ))
            }
            "normal_form" => {
                let basis = symbolic_values(&a[1])?;
                let variables = ordered_variables(&a[2])?;
                multivariate_symbolic(crate::normal_form(&as_sym(&a[0])?, &basis, &variables))
            }
            "assumptions" => {
                let conditions = crate::conditional_simplify(&as_sym(&a[0])?)?.conditions;
                Ok(MathValue::List(
                    conditions
                        .into_iter()
                        .map(condition_symbol)
                        .map(|value| MathValue::Sym(Rc::new(value)))
                        .collect(),
                ))
            }
            "cancel" => conditional_value(crate::conditional_simplify(&as_sym(&a[0])?)?),
            "integrate" => {
                let expression = as_sym(&a[0])?;
                let variable = sym_var(&a[1]);
                let result = if a.len() == 2 {
                    crate::integrate(&expression, &variable)
                } else {
                    let lower = a[2].exact_rational().ok_or(MathError::ShapeError {
                        expected: "exact lower integration bound".into(),
                        got: a[2].type_name().into(),
                    })?;
                    let upper = a[3].exact_rational().ok_or(MathError::ShapeError {
                        expected: "exact upper integration bound".into(),
                        got: a[3].type_name().into(),
                    })?;
                    crate::integrate_definite(&expression, &variable, &lower, &upper)
                };
                conditional_value(result?)
            }
            "symbolic.sum" | "symbolic_sum" => Ok(MathValue::Sym(Rc::new(crate::symbolic_sum(
                &as_sym(&a[0])?,
                &sym_var(&a[1]),
                &exact_integer_arg(name, &a, 2)?,
                &exact_integer_arg(name, &a, 3)?,
            )?))),
            "symbolic.product" | "symbolic_product" => {
                Ok(MathValue::Sym(Rc::new(crate::symbolic_product(
                    &as_sym(&a[0])?,
                    &sym_var(&a[1]),
                    &exact_integer_arg(name, &a, 2)?,
                    &exact_integer_arg(name, &a, 3)?,
                )?)))
            }
            "limit" => {
                let expression = as_sym(&a[0])?;
                let variable = sym_var(&a[1]);
                let point = a[2].exact_rational().ok_or(MathError::ShapeError {
                    expected: "exact finite limit point".into(),
                    got: a[2].type_name().into(),
                })?;
                let side = if a.len() == 3 {
                    crate::LimitSide::Both
                } else {
                    match sym_var(&a[3]).as_str() {
                        "both" => crate::LimitSide::Both,
                        "left" => crate::LimitSide::Left,
                        "right" => crate::LimitSide::Right,
                        side => {
                            return Err(MathError::DomainError {
                                msg: format!(
                                    "limit side must be `both`, `left`, or `right`, got `{side}`"
                                ),
                            })
                        }
                    }
                };
                limit_value(crate::limit_rational(&expression, &variable, &point, side)?)
            }
            "series" | "taylor" => {
                let expression = as_sym(&a[0])?;
                let variable = sym_var(&a[1]);
                let point = a[2].exact_rational().ok_or(MathError::ShapeError {
                    expected: "exact finite series point".into(),
                    got: a[2].type_name().into(),
                })?;
                let order = a[3].exact_rational().ok_or(MathError::ShapeError {
                    expected: "exact non-negative integer series order".into(),
                    got: a[3].type_name().into(),
                })?;
                if !order.denom().is_one() || order.is_negative() {
                    return Err(MathError::DomainError {
                        msg: "series order must be a non-negative integer".into(),
                    });
                }
                let order = order.numer().to_usize().ok_or(MathError::ResourceLimit {
                    msg: "series order does not fit usize".into(),
                })?;
                conditional_value(crate::taylor_series_rational(
                    &expression,
                    &variable,
                    &point,
                    order,
                )?)
            }
            "expand" => {
                symbolic_result(as_sym(&a[0])?.expand()).map(|value| MathValue::Sym(Rc::new(value)))
            }
            // `diff(eq, "x")` on an f64-lane equation: the derivative is a new
            // equation with the same signature (§5.28 "Native kernels").
            "diff" | "partial" if a.len() == 2 && matches!(a[0], MathValue::Func(_)) => {
                let MathValue::Func(f) = &a[0] else {
                    unreachable!("guarded by the arm pattern")
                };
                let variable = sym_var(&a[1]);
                let def = crate::derive::derive_equation(f, &variable, &|name| self.func(name))?;
                Ok(MathValue::Func(func_val(&def)))
            }
            "diff" | "partial" if a.len() >= 2 => {
                symbolic_result(as_sym(&a[0])?.diff(&sym_var(&a[1])))
                    .map(|value| MathValue::Sym(Rc::new(value)))
            }
            "factor" if a.len() >= 2 => symbolic_result(as_sym(&a[0])?.factor(&sym_var(&a[1])))
                .map(|value| MathValue::Sym(Rc::new(value))),
            "subst" if a.len() >= 3 => {
                symbolic_result(as_sym(&a[0])?.checked_subst(&sym_var(&a[1]), &as_sym(&a[2])?))
                    .map(|value| MathValue::Sym(Rc::new(value)))
            }
            "solve" if a.len() >= 2 => {
                let roots = as_sym(&a[0])?
                    .solve(&sym_var(&a[1]))
                    .map_err(|m| MathError::DomainError { msg: m })?;
                Ok(MathValue::List(
                    roots
                        .into_iter()
                        .map(|r| MathValue::Sym(Rc::new(r)))
                        .collect(),
                ))
            }
            // Deliberately unimplemented transform kernels remain loud.
            "laplace" | "laplace_transform" | "inverse_laplace" | "z_transform" | "inverse_z" => {
                Err(MathError::NotImplemented {
                    atlas: "§13".into(),
                    symbol: name.into(),
                })
            }
            _ => Err(MathError::Undefined { name: name.into() }),
        }
    }
}

// ---- helpers (free functions) --------------------------------------------

fn conditional_value(result: crate::CondSym) -> R<MathValue> {
    let conditions = result
        .conditions
        .into_iter()
        .map(|condition| {
            let (name, value) = match condition {
                crate::Condition::NonZero(value) => ("nonzero", value),
                crate::Condition::NonNegative(value) => ("nonnegative", value),
                crate::Condition::Positive(value) => ("positive", value),
            };
            MathValue::Sym(Rc::new(crate::symbolic::Sym::Fun(
                name.into(),
                Box::new(value),
            )))
        })
        .collect();
    Ok(MathValue::Tuple(vec![
        MathValue::Sym(Rc::new(result.expr)),
        MathValue::List(conditions),
    ]))
}

fn limit_value(result: crate::LimitResult) -> R<MathValue> {
    match result.verdict {
        crate::LimitVerdict::Finite(expr) => conditional_value(crate::CondSym {
            expr,
            conditions: result.conditions,
        }),
        crate::LimitVerdict::PosInf => Err(MathError::DomainError {
            msg: "limit is +infinity".into(),
        }),
        crate::LimitVerdict::NegInf => Err(MathError::DomainError {
            msg: "limit is -infinity".into(),
        }),
        crate::LimitVerdict::DoesNotExist { reason } => Err(MathError::DomainError { msg: reason }),
        crate::LimitVerdict::Unknown { reason } => Err(MathError::NotImplemented {
            atlas: "§5.31 limit".into(),
            symbol: format!("Unknown: {reason}"),
        }),
    }
}

impl From<crate::CalcError> for MathError {
    fn from(error: crate::CalcError) -> Self {
        match error {
            crate::CalcError::Unsupported { op, reason } => MathError::NotImplemented {
                atlas: format!("§5.31 {op}"),
                symbol: reason,
            },
            crate::CalcError::Resource { msg } => MathError::ResourceLimit { msg },
            crate::CalcError::Domain { msg } => MathError::DomainError { msg },
        }
    }
}

/// Canonical equation scientific-unary name and its numeric kernel. Aliases
/// share one symbolic spelling so evaluation, AD, and rendered forms agree.
pub fn scientific_unary(name: &str) -> Option<(&'static str, fn(f64) -> f64)> {
    Some(match name {
        "sin" => ("sin", f64::sin),
        "cos" => ("cos", f64::cos),
        "tan" => ("tan", f64::tan),
        "asin" => ("asin", f64::asin),
        "acos" => ("acos", f64::acos),
        "atan" => ("atan", f64::atan),
        "sinh" => ("sinh", f64::sinh),
        "cosh" => ("cosh", f64::cosh),
        "tanh" => ("tanh", f64::tanh),
        "asinh" => ("asinh", f64::asinh),
        "acosh" => ("acosh", f64::acosh),
        "atanh" => ("atanh", f64::atanh),
        "exp" => ("exp", f64::exp),
        "exp2" => ("exp2", f64::exp2),
        "expm1" => ("expm1", f64::exp_m1),
        "log" | "ln" => ("ln", f64::ln),
        "log2" => ("log2", f64::log2),
        "log10" => ("log10", f64::log10),
        "log1p" => ("log1p", f64::ln_1p),
        "sqrt" => ("sqrt", f64::sqrt),
        "cbrt" => ("cbrt", f64::cbrt),
        "abs" | "fabs" => ("abs", f64::abs),
        "sign" | "sgn" => ("sign", f64::signum),
        "recip" => ("recip", f64::recip),
        "degrees" | "rad2deg" => ("degrees", f64::to_degrees),
        "radians" | "deg2rad" => ("radians", f64::to_radians),
        "erf" => ("erf", libm::erf),
        "erfc" => ("erfc", libm::erfc),
        "gamma" | "Γ" => ("gamma", libm::tgamma),
        "lgamma" => ("lgamma", libm::lgamma),
        _ => return None,
    })
}

pub(crate) fn checked_scientific_unary(
    name: &str,
    function: fn(f64) -> f64,
    input: f64,
    index: Option<usize>,
) -> R<f64> {
    let output = function(input);
    if input.is_finite() && !output.is_finite() {
        let location = index
            .map(|index| format!(" at element {index}"))
            .unwrap_or_default();
        return Err(MathError::DomainError {
            msg: format!("{name}{location} is outside the finite real domain at {input}"),
        });
    }
    Ok(output)
}

fn equation_real_binary(
    name: &str,
    function: fn(f64, f64) -> f64,
    args: &[MathValue],
) -> R<MathValue> {
    let left = distribution_scalar(&args[0], name, "left")?;
    let right = distribution_scalar(&args[1], name, "right")?;
    let output = function(left, right);
    if !output.is_finite() {
        return Err(MathError::DomainError {
            msg: format!("{name} result is outside the finite real domain"),
        });
    }
    Ok(MathValue::Num(output))
}

fn map_scientific_unary(name: &str, function: fn(f64) -> f64, value: MathValue) -> R<MathValue> {
    match value {
        // Integer identities stay exact (Python parity); transcendental
        // kernels use the explicit int→f64 boundary as before.
        MathValue::Int(input) => match name {
            "abs" => Ok(input.checked_abs().map(MathValue::Int).unwrap_or_else(|| {
                MathValue::exact(-BigRational::from_integer(BigInt::from(input)))
            })),
            "sign" => Ok(MathValue::Int(input.signum())),
            _ => checked_scientific_unary(name, function, input as f64, None).map(MathValue::Num),
        },
        // Exact scalars: total exact identities compute exactly; everything
        // else crosses the explicit exact→f64 kernel boundary, failing typed
        // when the value has no finite f64 image.
        MathValue::Exact(exact) => match name {
            "abs" => Ok(MathValue::exact(exact.abs())),
            "sign" => Ok(MathValue::exact(exact.signum())),
            "recip" => {
                // Canonical `Exact` is never zero (zero fits i64), but stay total.
                if exact.is_zero() {
                    return Err(MathError::DomainError {
                        msg: "recip is undefined at zero".into(),
                    });
                }
                Ok(MathValue::exact(exact.recip()))
            }
            _ => {
                let input = crate::symbolic::rational_to_f64(&exact);
                if !input.is_finite() {
                    return Err(MathError::DomainError {
                        msg: format!("{name} of an exact value beyond the finite f64 kernel range"),
                    });
                }
                checked_scientific_unary(name, function, input, None).map(MathValue::Num)
            }
        },
        MathValue::Num(input) => {
            checked_scientific_unary(name, function, input, None).map(MathValue::Num)
        }
        MathValue::Vector(inputs) => inputs
            .into_iter()
            .enumerate()
            .map(|(index, input)| checked_scientific_unary(name, function, input, Some(index)))
            .collect::<R<_>>()
            .map(MathValue::Vector),
        MathValue::Matrix { rows, cols, data } => data
            .into_iter()
            .enumerate()
            .map(|(index, input)| checked_scientific_unary(name, function, input, Some(index)))
            .collect::<R<_>>()
            .map(|data| MathValue::Matrix { rows, cols, data }),
        MathValue::Sym(value) => {
            symbolic_result(crate::symbolic::Sym::checked_func(name, (*value).clone()))
                .map(|value| MathValue::Sym(Rc::new(value)))
        }
        other => Err(MathError::ShapeError {
            expected: format!("scalar, vector, or matrix argument to {name}"),
            got: other.type_name().into(),
        }),
    }
}

fn equation_conjugate(value: &MathValue) -> R<MathValue> {
    match value {
        MathValue::Complex(value) => Ok(MathValue::Complex(value.conjugate())),
        MathValue::ComplexVector(values) => Ok(MathValue::ComplexVector(
            values.iter().map(|value| value.conjugate()).collect(),
        )),
        MathValue::ComplexMatrix { rows, cols, data } => Ok(MathValue::ComplexMatrix {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|value| value.conjugate()).collect(),
        }),
        MathValue::Int(_)
        | MathValue::Exact(_)
        | MathValue::Num(_)
        | MathValue::Vector(_)
        | MathValue::Matrix { .. } => Ok(value.clone()),
        MathValue::Sym(value) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::func(
            "conjugate",
            (**value).clone(),
        )))),
        other => Err(MathError::ShapeError {
            expected: "real, complex, symbolic, vector, or matrix argument to conjugate".into(),
            got: other.type_name().into(),
        }),
    }
}

fn equation_real_part(value: &MathValue) -> R<MathValue> {
    match value {
        MathValue::Complex(value) => Ok(MathValue::Num(value.real())),
        MathValue::ComplexVector(values) => Ok(MathValue::Vector(
            values.iter().map(|value| value.real()).collect(),
        )),
        MathValue::ComplexMatrix { rows, cols, data } => Ok(MathValue::Matrix {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|value| value.real()).collect(),
        }),
        MathValue::Int(_)
        | MathValue::Exact(_)
        | MathValue::Num(_)
        | MathValue::Vector(_)
        | MathValue::Matrix { .. } => Ok(value.clone()),
        MathValue::Sym(value) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::func(
            "real_part",
            (**value).clone(),
        )))),
        other => Err(MathError::ShapeError {
            expected: "real, complex, symbolic, vector, or matrix argument to real_part".into(),
            got: other.type_name().into(),
        }),
    }
}

fn equation_imag_part(value: &MathValue) -> R<MathValue> {
    match value {
        MathValue::Complex(value) => Ok(MathValue::Num(value.imag())),
        MathValue::ComplexVector(values) => Ok(MathValue::Vector(
            values.iter().map(|value| value.imag()).collect(),
        )),
        MathValue::ComplexMatrix { rows, cols, data } => Ok(MathValue::Matrix {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|value| value.imag()).collect(),
        }),
        MathValue::Int(_) | MathValue::Exact(_) | MathValue::Num(_) => Ok(MathValue::Int(0)),
        MathValue::Vector(values) => Ok(MathValue::Vector(vec![0.0; values.len()])),
        MathValue::Matrix { rows, cols, .. } => Ok(MathValue::Matrix {
            rows: *rows,
            cols: *cols,
            data: vec![0.0; *rows * *cols],
        }),
        MathValue::Sym(value) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::func(
            "imag_part",
            (**value).clone(),
        )))),
        other => Err(MathError::ShapeError {
            expected: "real, complex, symbolic, vector, or matrix argument to imag_part".into(),
            got: other.type_name().into(),
        }),
    }
}

fn equation_polar(value: &MathValue) -> R<MathValue> {
    let complex = match value {
        MathValue::Complex(value) => *value,
        value => {
            let value = value
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| MathError::ShapeError {
                    expected: "finite real or complex scalar argument to polar".into(),
                    got: value.type_name().into(),
                })?;
            crate::Complex64::from_real(value).map_err(|error| MathError::DomainError {
                msg: error.to_string(),
            })?
        }
    };
    Ok(MathValue::Tuple(vec![
        MathValue::Num(complex.abs().map_err(|error| MathError::DomainError {
            msg: error.to_string(),
        })?),
        MathValue::Num(complex.arg()),
    ]))
}

fn equation_eigen_component(value: &MathValue, index: usize) -> R<MathValue> {
    let MathValue::Tuple(parts) = crate::sparse_complex::eigh_dispatch(value)? else {
        unreachable!("Hermitian eigen dispatch returns a pair")
    };
    Ok(parts
        .into_iter()
        .nth(index)
        .expect("Hermitian eigen pair has two components"))
}

fn unary_arity_error(name: &str, actual: usize) -> MathError {
    MathError::DomainError {
        msg: format!("{name} expects exactly one argument, got {actual}"),
    }
}

fn argerr(f: &str) -> MathError {
    MathError::ShapeError {
        expected: format!("numeric argument to {f}"),
        got: "none".into(),
    }
}

/// Coerce a numeric/symbolic value into a symbolic expression.
fn to_sym(v: &MathValue) -> Option<crate::symbolic::Sym> {
    match v {
        MathValue::Sym(s) => Some((**s).clone()),
        MathValue::Int(i) => Some(crate::symbolic::Sym::int(*i)),
        MathValue::Exact(q) => Some(crate::symbolic::Sym::Exact(q.clone())),
        MathValue::Num(n) => Some(crate::symbolic::Sym::approx(*n)),
        _ => None,
    }
}

fn symbolic_result(result: Result<crate::symbolic::Sym, String>) -> R<crate::symbolic::Sym> {
    result.map_err(|msg| MathError::DomainError { msg })
}

pub(crate) fn coerce_equation_annotation(
    value: MathValue,
    annotation: Option<&sema_core::ast::Type>,
    position: &str,
) -> R<MathValue> {
    let Some(sema_core::ast::Type {
        kind: sema_core::ast::TypeKind::Named { path, args },
        ..
    }) = annotation
    else {
        return Ok(value);
    };
    let Some(name) = path.last().map(String::as_str) else {
        return Ok(value);
    };
    if name == "Approx" {
        return match value {
            MathValue::Approx {
                value,
                residual,
                converged,
                method,
                iterations,
            } => Ok(MathValue::Approx {
                value: Box::new(coerce_equation_annotation(
                    *value,
                    args.first(),
                    "Approx value",
                )?),
                residual,
                converged,
                method,
                iterations,
            }),
            other => Err(MathError::ShapeError {
                expected: format!("Approx {position}"),
                got: other.type_name().into(),
            }),
        };
    }
    if matches!(name, "Vec" | "Vector") {
        return coerce_equation_vector(value).ok_or_else(|| MathError::ShapeError {
            expected: format!("{name} {position}"),
            got: "non-vector".into(),
        });
    }
    if name == "Matrix" {
        return coerce_equation_matrix(value).ok_or_else(|| MathError::ShapeError {
            expected: format!("Matrix {position}"),
            got: "non-matrix".into(),
        });
    }
    let valid = match name {
        "any" => return Ok(value),
        "QQ" | "Rational" | "rational" => match &value {
            MathValue::Int(_) | MathValue::Exact(_) => true,
            MathValue::Sym(symbol) => symbol.exact_value().is_some(),
            _ => false,
        },
        "int" | "i64" => match &value {
            MathValue::Int(_) => true,
            MathValue::Exact(exact) => exact.denom().is_one(),
            MathValue::Sym(symbol) => symbol
                .exact_value()
                .is_some_and(|exact| exact.denom().is_one()),
            _ => false,
        },
        "f64" | "float" => match &value {
            MathValue::Int(integer) => return Ok(MathValue::Num(*integer as f64)),
            MathValue::Exact(exact) => {
                let approximate = crate::symbolic::rational_to_f64(exact);
                if approximate.is_finite() {
                    return Ok(MathValue::Num(approximate));
                }
                false
            }
            MathValue::Num(_) => true,
            _ => false,
        },
        "bool" => matches!(value, MathValue::Bool(_)),
        "Truth" => matches!(value, MathValue::Truth(_)),
        "list" => matches!(value, MathValue::List(_)),
        "str" => matches!(value, MathValue::Sym(_)),
        _ => return Ok(value),
    };
    if valid {
        Ok(value)
    } else {
        let expected = if matches!(name, "QQ" | "Rational" | "rational") {
            "exact rational"
        } else {
            name
        };
        Err(MathError::ShapeError {
            expected: format!("{expected} {position}"),
            got: value.type_name().into(),
        })
    }
}

fn coerce_equation_vector(value: MathValue) -> Option<MathValue> {
    match value {
        value @ MathValue::Vector(_) => Some(value),
        MathValue::List(values) => values
            .iter()
            .map(|value| match value {
                MathValue::Int(_) | MathValue::Exact(_) | MathValue::Num(_) => value.as_f64(),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(MathValue::Vector),
        _ => None,
    }
}

fn coerce_equation_matrix(value: MathValue) -> Option<MathValue> {
    match value {
        MathValue::Matrix { rows, cols, data } if rows.checked_mul(cols) == Some(data.len()) => {
            Some(MathValue::Matrix { rows, cols, data })
        }
        MathValue::List(rows) if !rows.is_empty() => {
            let rows = rows
                .into_iter()
                .map(coerce_equation_vector)
                .collect::<Option<Vec<_>>>()?;
            let cols = match &rows[0] {
                MathValue::Vector(values) => values.len(),
                _ => unreachable!("vector coercion returned a non-vector"),
            };
            if cols == 0
                || rows
                    .iter()
                    .any(|row| !matches!(row, MathValue::Vector(values) if values.len() == cols))
            {
                return None;
            }
            let row_count = rows.len();
            let data = rows
                .into_iter()
                .flat_map(|row| match row {
                    MathValue::Vector(values) => values,
                    _ => unreachable!("validated matrix row is not a vector"),
                })
                .collect();
            Some(MathValue::Matrix {
                rows: row_count,
                cols,
                data,
            })
        }
        _ => None,
    }
}

fn as_sym(v: &MathValue) -> R<crate::symbolic::Sym> {
    to_sym(v).ok_or(MathError::ShapeError {
        expected: "symbolic expression".into(),
        got: v.type_name().into(),
    })
}

/// Extract a variable name from a symbolic `Var` (or the value's display).
fn sym_var(v: &MathValue) -> String {
    match v {
        MathValue::Sym(s) => match &**s {
            crate::symbolic::Sym::Var(n) => n.clone(),
            other => other.render(),
        },
        other => other.display(),
    }
}

fn multivariate_symbolic(result: Result<crate::Sym, String>) -> R<MathValue> {
    result
        .map(|value| MathValue::Sym(Rc::new(value)))
        .map_err(|msg| MathError::DomainError { msg })
}

fn symbolic_values(value: &MathValue) -> R<Vec<crate::Sym>> {
    let values = match value {
        MathValue::List(values) | MathValue::Tuple(values) | MathValue::Set(values) => values,
        other => {
            return Err(MathError::ShapeError {
                expected: "a finite list or tuple of symbolic polynomials".into(),
                got: other.type_name().into(),
            })
        }
    };
    values.iter().map(as_sym).collect()
}

fn ordered_variables(value: &MathValue) -> R<Vec<String>> {
    let values = match value {
        MathValue::List(values) | MathValue::Tuple(values) => values,
        other => {
            return Err(MathError::ShapeError {
                expected: "an ordered list or tuple of symbolic variables".into(),
                got: other.type_name().into(),
            })
        }
    };
    values
        .iter()
        .map(|value| match value {
            MathValue::Sym(symbol) => match &**symbol {
                crate::Sym::Var(name) => Ok(name.clone()),
                _ => Err(MathError::ShapeError {
                    expected: "a symbolic variable".into(),
                    got: value.display(),
                }),
            },
            other => Err(MathError::ShapeError {
                expected: "a symbolic variable".into(),
                got: other.type_name().into(),
            }),
        })
        .collect()
}

fn condition_symbol(condition: crate::Condition) -> crate::Sym {
    match condition {
        crate::Condition::NonZero(value) => crate::Sym::func("nonzero", value),
        crate::Condition::NonNegative(value) => crate::Sym::func("nonnegative", value),
        crate::Condition::Positive(value) => crate::Sym::func("positive", value),
    }
}

fn floor_rational(value: &BigRational) -> BigInt {
    let quotient = value.numer() / value.denom();
    let remainder = value.numer() % value.denom();
    if value.is_negative() && !remainder.is_zero() {
        quotient - 1
    } else {
        quotient
    }
}

/// Rounding modes for the equation-level rounding builtins (§5.28).
#[derive(Clone, Copy)]
enum RoundMode {
    Floor,
    Ceil,
    Trunc,
    HalfEven,
    Fract,
}

/// Rounding with exact semantics for the exact lane and Python-parity floats:
/// `round` is banker's (ties to even) in both lanes, integral float results
/// are exact integers even past 2^53, and `fract` keeps the input's sign.
fn exact_rounding(name: &str, mode: RoundMode, args: &[MathValue]) -> R<MathValue> {
    if args.len() != 1 {
        return Err(unary_arity_error(name, args.len()));
    }
    round_value(
        name,
        mode,
        args[0].clone(),
        0,
        &mut Vec::new(),
        &mut RoundBudget::default(),
    )
}

const MAX_ROUND_DEPTH: usize = 128;
const MAX_ROUND_VALUES: usize = 1_000_000;

#[derive(Default)]
struct RoundBudget {
    values: usize,
}

impl RoundBudget {
    fn consume(&mut self, count: usize, depth: usize) -> R<()> {
        if depth > MAX_ROUND_DEPTH {
            return Err(MathError::ResourceLimit {
                msg: format!("rounding container exceeds nesting depth {MAX_ROUND_DEPTH}"),
            });
        }
        self.values = self
            .values
            .checked_add(count)
            .ok_or_else(|| MathError::ResourceLimit {
                msg: "rounding work counter overflowed".into(),
            })?;
        if self.values > MAX_ROUND_VALUES {
            return Err(MathError::ResourceLimit {
                msg: format!("rounding input exceeds the {MAX_ROUND_VALUES}-value work limit"),
            });
        }
        Ok(())
    }
}

fn round_value(
    name: &str,
    mode: RoundMode,
    value: MathValue,
    depth: usize,
    path: &mut Vec<usize>,
    budget: &mut RoundBudget,
) -> R<MathValue> {
    budget.consume(1, depth)?;
    if let Some(exact) = value.exact_rational() {
        crate::symbolic::validate_exact(&exact, name)?;
        return Ok(match mode {
            RoundMode::Floor => MathValue::exact(exact.floor()),
            RoundMode::Ceil => MathValue::exact(exact.ceil()),
            RoundMode::Trunc => MathValue::exact(exact.trunc()),
            RoundMode::HalfEven => MathValue::exact(crate::symbolic::round_half_even_exact(&exact)),
            RoundMode::Fract => MathValue::exact(exact.fract()),
        });
    }
    match value {
        MathValue::Num(input) => {
            let rounded = round_float(name, mode, input, path)?;
            if matches!(mode, RoundMode::Fract) {
                Ok(MathValue::Num(rounded))
            } else {
                BigRational::from_float(rounded)
                    .map(MathValue::exact)
                    .ok_or_else(|| MathError::DomainError {
                        msg: format!("{name}{} produced a non-finite value", round_path(path)),
                    })
            }
        }
        MathValue::Vector(values) => {
            budget.consume(values.len(), depth + 1)?;
            let mut rounded = Vec::with_capacity(values.len());
            for (index, value) in values.into_iter().enumerate() {
                path.push(index);
                let result = round_float(name, mode, value, path);
                path.pop();
                rounded.push(result?);
            }
            Ok(MathValue::Vector(rounded))
        }
        MathValue::Matrix { rows, cols, data } => {
            if rows.checked_mul(cols) != Some(data.len()) {
                return Err(MathError::ShapeError {
                    expected: format!("a valid {rows}x{cols} matrix"),
                    got: format!("{} values", data.len()),
                });
            }
            budget.consume(data.len(), depth + 1)?;
            let mut rounded = Vec::with_capacity(data.len());
            for (index, value) in data.into_iter().enumerate() {
                let row = index / cols;
                let col = index % cols;
                path.extend([row, col]);
                let result = round_float(name, mode, value, path);
                path.truncate(path.len() - 2);
                rounded.push(result?);
            }
            Ok(MathValue::Matrix {
                rows,
                cols,
                data: rounded,
            })
        }
        MathValue::List(values) => {
            round_container(name, mode, values, depth, path, budget).map(MathValue::List)
        }
        MathValue::Tuple(values) => {
            round_container(name, mode, values, depth, path, budget).map(MathValue::Tuple)
        }
        MathValue::Sym(value) => {
            symbolic_result(crate::symbolic::Sym::checked_func(name, (*value).clone()))
                .map(|value| MathValue::Sym(Rc::new(value)))
        }
        MathValue::Approx {
            value,
            residual,
            converged,
            method,
            iterations,
        } => round_value(name, mode, *value, depth + 1, path, budget).map(|value| {
            MathValue::Approx {
                value: Box::new(value),
                residual,
                converged,
                method: format!("{method}->{name}"),
                iterations,
            }
        }),
        other => Err(MathError::ShapeError {
            expected: format!("finite scalar, vector, matrix, or numeric container for {name}"),
            got: other.type_name().into(),
        }),
    }
}

fn round_container(
    name: &str,
    mode: RoundMode,
    values: Vec<MathValue>,
    depth: usize,
    path: &mut Vec<usize>,
    budget: &mut RoundBudget,
) -> R<Vec<MathValue>> {
    let mut rounded = Vec::with_capacity(values.len());
    for (index, value) in values.into_iter().enumerate() {
        path.push(index);
        let result = round_value(name, mode, value, depth + 1, path, budget);
        path.pop();
        rounded.push(result?);
    }
    Ok(rounded)
}

fn round_float(name: &str, mode: RoundMode, input: f64, path: &[usize]) -> R<f64> {
    if !input.is_finite() {
        return Err(MathError::NonFinite {
            what: format!(
                "{name}{} expects a finite real value, got {input}",
                round_path(path)
            ),
        });
    }
    Ok(match mode {
        RoundMode::Floor => input.floor(),
        RoundMode::Ceil => input.ceil(),
        RoundMode::Trunc => input.trunc(),
        RoundMode::HalfEven => input.round_ties_even(),
        RoundMode::Fract => {
            let fractional = input.fract();
            if fractional == 0.0 {
                0.0f64.copysign(input)
            } else {
                fractional
            }
        }
    })
}

fn round_path(path: &[usize]) -> String {
    path.iter().map(|index| format!("[{index}]")).collect()
}

/// Exact `i64` argument for integer builtins: exact-lane values must be
/// integers in the `i64` domain (typed errors otherwise); floats keep the
/// historical truncating conversion.
fn exact_i64_arg(name: &str, args: &[MathValue], index: usize) -> R<i64> {
    let value = args.get(index).ok_or(argerr(name))?;
    if let Some(exact) = value.exact_rational() {
        if !exact.denom().is_one() {
            return Err(MathError::DomainError {
                msg: format!("{name} expects integers, got {}", value.display()),
            });
        }
        return exact
            .numer()
            .to_i64()
            .ok_or_else(|| MathError::ResourceLimit {
                msg: format!("{name} argument exceeds the i64 domain"),
            });
    }
    Ok(value.as_f64().ok_or(argerr(name))? as i64)
}

fn exact_integer_arg(name: &str, args: &[MathValue], index: usize) -> R<BigInt> {
    let value = args.get(index).ok_or(argerr(name))?;
    exact_integer_value(value)
}

fn exact_integer_list_arg(name: &str, args: &[MathValue], index: usize) -> R<Vec<BigInt>> {
    let value = args.get(index).ok_or(argerr(name))?;
    let values = match value {
        MathValue::List(values) | MathValue::Tuple(values) => values,
        other => {
            return Err(MathError::DTypeError {
                expected: "list of exact integers".into(),
                got: other.type_name().into(),
            })
        }
    };
    values.iter().map(exact_integer_value).collect()
}

fn exact_integer_value(value: &MathValue) -> R<BigInt> {
    let exact = value
        .exact_rational()
        .ok_or_else(|| MathError::DTypeError {
            expected: "exact integer".into(),
            got: value.type_name().into(),
        })?;
    if !exact.denom().is_one() {
        return Err(MathError::DTypeError {
            expected: "exact integer".into(),
            got: value.display(),
        });
    }
    Ok(exact.to_integer())
}

/// One interpolation input kept in its source lane: exact stays exact, floats
/// stay floats, and everything else is a typed mismatch.
enum InterpolationScalar {
    Exact(BigRational),
    Real(f64),
}

fn interpolation_scalar(name: &str, what: &str, value: &MathValue) -> R<InterpolationScalar> {
    match value {
        MathValue::Int(value) => Ok(InterpolationScalar::Exact(BigRational::from_integer(
            BigInt::from(*value),
        ))),
        MathValue::Exact(value) => Ok(InterpolationScalar::Exact(value.clone())),
        MathValue::Num(value) if value.is_finite() => Ok(InterpolationScalar::Real(*value)),
        MathValue::Num(_) => Err(MathError::NonFinite {
            what: format!("{name} {what}"),
        }),
        other => Err(MathError::DTypeError {
            expected: format!("finite real or exact {what} for {name}"),
            got: other.type_name().into(),
        }),
    }
}

/// Flat interpolation axis in source lanes. The shape and the shared point
/// ceiling are preflighted by the caller before any element is converted.
fn interpolation_axis(name: &str, what: &str, value: &MathValue) -> R<Vec<InterpolationScalar>> {
    match value {
        MathValue::Vector(values) => values
            .iter()
            .map(|value| {
                if value.is_finite() {
                    Ok(InterpolationScalar::Real(*value))
                } else {
                    Err(MathError::NonFinite {
                        what: format!("{name} {what}"),
                    })
                }
            })
            .collect(),
        MathValue::List(values) | MathValue::Tuple(values) => values
            .iter()
            .map(|value| interpolation_scalar(name, what, value))
            .collect(),
        other => Err(MathError::ShapeError {
            expected: format!("flat {what} list, tuple, or vector"),
            got: other.type_name().into(),
        }),
    }
}

/// Container length without element conversion, for preflight shape checks.
fn interpolation_axis_len(what: &str, value: &MathValue) -> R<usize> {
    match value {
        MathValue::Vector(values) => Ok(values.len()),
        MathValue::List(values) | MathValue::Tuple(values) => Ok(values.len()),
        other => Err(MathError::ShapeError {
            expected: format!("flat {what} list, tuple, or vector"),
            got: other.type_name().into(),
        }),
    }
}

fn interpolation_all_exact(values: &[InterpolationScalar]) -> bool {
    values
        .iter()
        .all(|value| matches!(value, InterpolationScalar::Exact(_)))
}

fn interpolation_exact_axis(values: Vec<InterpolationScalar>) -> Vec<BigRational> {
    values
        .into_iter()
        .map(|value| match value {
            InterpolationScalar::Exact(value) => value,
            InterpolationScalar::Real(_) => unreachable!("checked exact interpolation lane"),
        })
        .collect()
}

/// Lower one lane-tagged scalar into the strict `f64` lane. Exact values that
/// overflow `f64` are a typed failure, never a silent infinity.
fn interpolation_real_scalar(name: &str, what: &str, value: InterpolationScalar) -> R<f64> {
    let value = match value {
        InterpolationScalar::Exact(value) => crate::symbolic::rational_to_f64(&value),
        InterpolationScalar::Real(value) => value,
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::NonFinite {
            what: format!("{name} exact {what} overflows the f64 lane"),
        })
    }
}

fn interpolation_real_axis(
    name: &str,
    what: &str,
    values: Vec<InterpolationScalar>,
) -> R<Vec<f64>> {
    values
        .into_iter()
        .map(|value| interpolation_real_scalar(name, what, value))
        .collect()
}

fn equation_interpolate(args: &[MathValue]) -> R<MathValue> {
    const NAME: &str = "interpolate";
    crate::interpolation::validate_samples(
        NAME,
        interpolation_axis_len("knot", &args[0])?,
        interpolation_axis_len("value", &args[1])?,
    )?;
    let knots = interpolation_axis(NAME, "knot", &args[0])?;
    let values = interpolation_axis(NAME, "value", &args[1])?;
    let query = interpolation_scalar(NAME, "query", &args[2])?;
    if interpolation_all_exact(&knots)
        && interpolation_all_exact(&values)
        && matches!(query, InterpolationScalar::Exact(_))
    {
        let query = match query {
            InterpolationScalar::Exact(query) => query,
            InterpolationScalar::Real(_) => unreachable!("checked exact interpolation lane"),
        };
        return Ok(MathValue::exact(crate::interpolate_exact(
            &interpolation_exact_axis(knots),
            &interpolation_exact_axis(values),
            &query,
        )?));
    }
    Ok(MathValue::Num(crate::interpolate_real(
        &interpolation_real_axis(NAME, "knot", knots)?,
        &interpolation_real_axis(NAME, "value", values)?,
        interpolation_real_scalar(NAME, "query", query)?,
    )?))
}

fn equation_polynomial_interpolate(args: &[MathValue]) -> R<MathValue> {
    const NAME: &str = "polynomial_interpolate";
    crate::interpolation::validate_samples(
        NAME,
        interpolation_axis_len("knot", &args[0])?,
        interpolation_axis_len("value", &args[1])?,
    )?;
    let knots = interpolation_axis(NAME, "knot", &args[0])?;
    let values = interpolation_axis(NAME, "value", &args[1])?;
    if interpolation_all_exact(&knots) && interpolation_all_exact(&values) {
        let coefficients = crate::polynomial_interpolate_exact(
            &interpolation_exact_axis(knots),
            &interpolation_exact_axis(values),
        )?;
        return Ok(MathValue::List(
            coefficients.into_iter().map(MathValue::exact).collect(),
        ));
    }
    let coefficients = crate::polynomial_interpolate_real(
        &interpolation_real_axis(NAME, "knot", knots)?,
        &interpolation_real_axis(NAME, "value", values)?,
    )?;
    Ok(MathValue::List(
        coefficients.into_iter().map(MathValue::Num).collect(),
    ))
}

fn equation_piecewise_interpolate(name: &str, args: &[MathValue]) -> R<MathValue> {
    let knots = interpolation_axis(name, "knot", &args[0])?;
    let values = interpolation_axis(name, "value", &args[1])?;
    let query = interpolation_scalar(name, "query", &args[2])?;
    let knots = interpolation_real_axis(name, "knot", knots)?;
    let values = interpolation_real_axis(name, "value", values)?;
    let query = interpolation_real_scalar(name, "query", query)?;
    let result = match name {
        "linear_interpolate" => crate::interpolation::linear_interpolate(&knots, &values, query),
        "nearest_interpolate" => crate::interpolation::nearest_interpolate(&knots, &values, query),
        "spline" | "cubic_spline" => crate::interpolation::cubic_spline(&knots, &values, query),
        _ => unreachable!("piecewise interpolation name is prefiltered"),
    }?;
    Ok(MathValue::Num(result))
}

fn equation_bspline(args: &[MathValue]) -> R<MathValue> {
    let values = interpolation_axis("bspline", "control-point", &args[0])?;
    let values = interpolation_real_axis("bspline", "control-point", values)?;
    Ok(MathValue::Num(crate::interpolation::bspline(
        &values,
        exact_i64_arg("bspline", args, 1)?,
        interpolation_real_scalar(
            "bspline",
            "parameter",
            interpolation_scalar("bspline", "parameter", &args[2])?,
        )?,
    )?))
}

fn equation_resample(args: &[MathValue]) -> R<MathValue> {
    let values = interpolation_axis("resample", "value", &args[0])?;
    let values = interpolation_real_axis("resample", "value", values)?;
    Ok(MathValue::Vector(crate::interpolation::resample(
        &values,
        exact_i64_arg("resample", args, 1)?,
    )?))
}

fn interpolation_points(name: &str, value: &MathValue) -> R<Vec<Vec<f64>>> {
    match value {
        MathValue::Matrix { rows, cols, data } => {
            let cols = *cols;
            Ok((0..*rows)
                .map(|row| data[row * cols..(row + 1) * cols].to_vec())
                .collect())
        }
        MathValue::List(rows) | MathValue::Tuple(rows) => rows
            .iter()
            .map(|row| {
                let values = interpolation_axis(name, "point", row)?;
                interpolation_real_axis(name, "point", values)
            })
            .collect(),
        other => Err(MathError::ShapeError {
            expected: format!("rank-2 finite-real point matrix for {name}"),
            got: other.type_name().into(),
        }),
    }
}

fn equation_rbf_interpolate(args: &[MathValue]) -> R<MathValue> {
    let points = interpolation_points("rbf_interpolate", &args[0])?;
    let values = interpolation_axis("rbf_interpolate", "value", &args[1])?;
    let values = interpolation_real_axis("rbf_interpolate", "value", values)?;
    let query = interpolation_axis("rbf_interpolate", "query", &args[2])?;
    let query = interpolation_real_axis("rbf_interpolate", "query", query)?;
    let epsilon = interpolation_real_scalar(
        "rbf_interpolate",
        "epsilon",
        interpolation_scalar("rbf_interpolate", "epsilon", &args[3])?,
    )?;
    Ok(MathValue::Num(crate::interpolation::rbf_interpolate(
        &points, &values, &query, epsilon,
    )?))
}

/// Exact binomial coefficient under the shared bit ceiling. The running
/// value is the exact `C(n, i+1)` prefix, monotone over the loop, so the
/// per-step check bounds the work for every admissible result.
fn checked_binomial(n: i64, k: i64) -> R<MathValue> {
    if k < 0 || k > n {
        return Ok(MathValue::Int(0));
    }
    let k = k.min(n - k);
    let mut result = BigInt::one();
    for i in 0..k {
        result *= n - i;
        result /= i + 1;
        if result.bits() > crate::symbolic::MAX_EXACT_SCALAR_BITS {
            return Err(MathError::ResourceLimit {
                msg: format!(
                    "C({n}, {k}) requires more than the {}-bit exact-integer ceiling",
                    crate::symbolic::MAX_EXACT_SCALAR_BITS
                ),
            });
        }
    }
    Ok(MathValue::exact(BigRational::from_integer(result)))
}

fn explicit_truth(v: &MathValue) -> R<crate::MathTruth> {
    match v {
        MathValue::Bool(true) => Ok(crate::MathTruth::True),
        MathValue::Bool(false) => Ok(crate::MathTruth::False),
        MathValue::Truth(value) => Ok(value.clone()),
        other => Err(MathError::DTypeError {
            expected: "bool or Truth".into(),
            got: other.type_name().into(),
        }),
    }
}

/// Every argument is a plain f64 scalar (the f64-lane fast forms).
fn all_num(a: &[MathValue]) -> bool {
    !a.is_empty() && a.iter().all(|value| matches!(value, MathValue::Num(_)))
}

fn num(value: &MathValue) -> f64 {
    match value {
        MathValue::Num(x) => *x,
        _ => unreachable!("guarded by all_num"),
    }
}

/// Left fold in argument order — the order a native kernel uses too.
fn ieee_fold(a: &[MathValue], function: fn(f64, f64) -> f64) -> f64 {
    a.iter()
        .map(num)
        .reduce(function)
        .expect("guarded by all_num")
}

fn fold_args(a: &[MathValue], function: fn(f64, f64) -> f64) -> R<f64> {
    let items = if a.len() == 1 {
        match &a[0] {
            MathValue::Vector(values) => values.clone(),
            MathValue::List(values) | MathValue::Tuple(values) => values
                .iter()
                .map(|value| {
                    value
                        .as_f64()
                        .filter(|value| value.is_finite())
                        .ok_or_else(|| MathError::DTypeError {
                            expected: "finite numeric min/max item".into(),
                            got: value.type_name().into(),
                        })
                })
                .collect::<R<Vec<_>>>()?,
            value => vec![value
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| MathError::DTypeError {
                    expected: "finite numeric min/max argument".into(),
                    got: value.type_name().into(),
                })?],
        }
    } else {
        a.iter()
            .map(|value| {
                value
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| MathError::DTypeError {
                        expected: "finite numeric min/max argument".into(),
                        got: value.type_name().into(),
                    })
            })
            .collect::<R<Vec<_>>>()?
    };
    if items.len() > MAX_DOMAIN_ELEMENTS as usize {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "min/max received {} values, exceeding the {MAX_DOMAIN_ELEMENTS}-value limit",
                items.len()
            ),
        });
    }
    items
        .into_iter()
        .reduce(function)
        .ok_or(MathError::DomainError {
            msg: "min/max of empty".into(),
        })
}

fn index_value(base: &MathValue, i: usize) -> R<MathValue> {
    match base {
        MathValue::Vector(v) => v.get(i).map(|x| MathValue::Num(*x)).ok_or(oob(i)),
        MathValue::List(items) | MathValue::Tuple(items) | MathValue::Set(items) => {
            items.get(i).cloned().ok_or(oob(i))
        }
        MathValue::Matrix { cols, data, rows } => {
            if i >= *rows {
                return Err(oob(i));
            }
            Ok(MathValue::Vector(data[i * cols..(i + 1) * cols].to_vec()))
        }
        _ => Err(MathError::ShapeError {
            expected: "indexable".into(),
            got: base.type_name().into(),
        }),
    }
}

fn oob(i: usize) -> MathError {
    MathError::DomainError {
        msg: format!("index {i} out of range"),
    }
}

fn dedup_set(items: Vec<MathValue>) -> R<MathValue> {
    const MAX_FINITE_SET_ELEMENTS: usize = 4_096;
    if items.len() > MAX_FINITE_SET_ELEMENTS {
        return Err(MathError::ResourceLimit {
            msg: format!("finite set exceeds the {MAX_FINITE_SET_ELEMENTS}-element limit"),
        });
    }
    let mut out: Vec<MathValue> = Vec::new();
    for v in items {
        if let Some(existing) = out.iter().find(|existing| existing.eq_val(&v)) {
            if std::mem::discriminant(existing) != std::mem::discriminant(&v) {
                return Err(MathError::DTypeError {
                    expected: format!(
                        "one canonical representation for equal finite-set values ({})",
                        existing.type_name()
                    ),
                    got: v.type_name().into(),
                });
            }
        } else {
            out.push(v);
        }
    }
    Ok(MathValue::Set(out))
}

fn set_items(v: &MathValue) -> R<&[MathValue]> {
    match v {
        MathValue::Set(items) => Ok(items),
        other => Err(MathError::DTypeError {
            expected: "FiniteSet".into(),
            got: other.type_name().into(),
        }),
    }
}

fn set_contains(set: &MathValue, x: &MathValue) -> R<bool> {
    Ok(set_items(set)?.iter().any(|y| y.eq_val(x)))
}

fn is_subset(a: &MathValue, b: &MathValue, proper: bool) -> R<bool> {
    let (ai, bi) = (set_items(a)?, set_items(b)?);
    let subset = ai.iter().all(|x| bi.iter().any(|y| y.eq_val(x)));
    Ok(if proper {
        subset && ai.len() < bi.len()
    } else {
        subset
    })
}

enum SetJoin {
    Union,
    Inter,
    Diff,
    SymDiff,
}

fn set_op(a: &MathValue, b: &MathValue, join: SetJoin) -> R<MathValue> {
    let (ai, bi) = (set_items(a)?, set_items(b)?);
    let mut out: Vec<MathValue> = Vec::new();
    let push = |v: MathValue, out: &mut Vec<MathValue>| {
        if !out.iter().any(|x| x.eq_val(&v)) {
            out.push(v);
        }
    };
    match join {
        SetJoin::Union => {
            for v in ai.iter().chain(bi.iter()) {
                push(v.clone(), &mut out);
            }
        }
        SetJoin::Inter => {
            for v in ai {
                if bi.iter().any(|y| y.eq_val(&v)) {
                    push(v.clone(), &mut out);
                }
            }
        }
        SetJoin::Diff => {
            for v in ai {
                if !bi.iter().any(|y| y.eq_val(&v)) {
                    push(v.clone(), &mut out);
                }
            }
        }
        SetJoin::SymDiff => {
            for v in ai.iter().chain(bi.iter()) {
                if set_contains(a, v)? != set_contains(b, v)? {
                    push(v.clone(), &mut out);
                }
            }
        }
    }
    dedup_set(out)
}

fn norm_p(v: &[f64], p: &MathValue) -> f64 {
    if let MathValue::Num(x) = p {
        if x.is_infinite() {
            return v.iter().fold(0.0, |m, e| m.max(e.abs()));
        }
    }
    match p.as_f64() {
        Some(pp) if pp.is_infinite() => v.iter().fold(0.0, |m, e| m.max(e.abs())),
        Some(pp) if (pp - 1.0).abs() < 1e-12 => v.iter().map(|e| e.abs()).sum(),
        Some(pp) if (pp - 2.0).abs() < 1e-12 => v.iter().map(|e| e * e).sum::<f64>().sqrt(),
        Some(pp) => v
            .iter()
            .map(|e| e.abs().powf(pp))
            .sum::<f64>()
            .powf(1.0 / pp),
        None => v.iter().map(|e| e * e).sum::<f64>().sqrt(),
    }
}

fn bin_sym(op: MathBin) -> &'static str {
    use MathBin::*;
    match op {
        Add => "+",
        Sub => "-",
        Mul => "*",
        Div => "/",
        FloorDiv => "//",
        Mod => "%",
        Pow => "^",
        _ => "?",
    }
}

fn dim_of(v: &MathValue) -> usize {
    match v {
        MathValue::Vector(x) => x.len(),
        MathValue::List(x) | MathValue::Set(x) | MathValue::Tuple(x) => x.len(),
        MathValue::Matrix { rows, cols, .. } => rows * cols,
        _ => 1,
    }
}

fn data_vec(v: &MathValue) -> R<Vec<f64>> {
    match v {
        MathValue::Vector(values) => Ok(values.clone()),
        MathValue::List(values) | MathValue::Tuple(values) => values
            .iter()
            .map(|value| match value {
                MathValue::Int(_) | MathValue::Exact(_) | MathValue::Num(_) => {
                    Ok(value.as_f64().expect("matched numeric scalar"))
                }
                _ => Err(MathError::DTypeError {
                    expected: "finite real scalar data".into(),
                    got: value.type_name().into(),
                }),
            })
            .collect(),
        _ => Err(MathError::ShapeError {
            expected: "flat real list, tuple, or vector".into(),
            got: v.type_name().into(),
        }),
    }
}

fn grouped_data(value: &MathValue) -> R<Vec<Vec<f64>>> {
    match value {
        MathValue::List(groups) | MathValue::Tuple(groups) => groups.iter().map(data_vec).collect(),
        _ => Err(MathError::ShapeError {
            expected: "list or tuple of finite-real observation groups".into(),
            got: value.type_name().into(),
        }),
    }
}

fn normal_scalar(value: &MathValue, name: &str) -> R<f64> {
    let scalar = match value {
        MathValue::Int(_) | MathValue::Exact(_) | MathValue::Num(_) => value
            .as_f64()
            .expect("matched normal scalar must convert to f64"),
        _ => {
            return Err(MathError::DTypeError {
                expected: format!("finite real scalar for normal {name}"),
                got: value.type_name().into(),
            })
        }
    };
    if scalar.is_finite() {
        Ok(scalar)
    } else {
        Err(MathError::NonFinite {
            what: format!("normal {name}"),
        })
    }
}

fn distribution_scalar(value: &MathValue, operation: &str, parameter: &str) -> R<f64> {
    let value = match value {
        MathValue::Int(_) | MathValue::Exact(_) | MathValue::Num(_) => value
            .as_f64()
            .expect("matched distribution scalar must convert to f64"),
        _ => {
            return Err(MathError::DTypeError {
                expected: format!("finite real {parameter} for {operation}"),
                got: value.type_name().into(),
            })
        }
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::NonFinite {
            what: format!("{operation} {parameter}"),
        })
    }
}

fn strict_i64_arg(name: &str, args: &[MathValue], index: usize) -> R<i64> {
    exact_integer_arg(name, args, index)?
        .to_i64()
        .ok_or_else(|| MathError::ResourceLimit {
            msg: format!("{name} argument {} exceeds i64", index + 1),
        })
}

fn sample_count(name: &str, args: &[MathValue], index: usize) -> R<usize> {
    exact_integer_arg(name, args, index)?
        .to_usize()
        .ok_or_else(|| MathError::DomainError {
            msg: format!("{name} count must be a non-negative machine integer"),
        })
}

fn sample_seed(name: &str, args: &[MathValue], index: usize) -> R<u64> {
    exact_integer_arg(name, args, index)?
        .to_u64()
        .ok_or_else(|| MathError::DomainError {
            msg: format!("{name} seed must be a non-negative 64-bit integer"),
        })
}

fn integer_data(name: &str, args: &[MathValue], index: usize) -> R<Vec<i64>> {
    exact_integer_list_arg(name, args, index)?
        .into_iter()
        .map(|value| {
            value.to_i64().ok_or_else(|| MathError::ResourceLimit {
                msg: format!("{name} sample exceeds i64"),
            })
        })
        .collect()
}

fn integer_list(values: Vec<i64>) -> MathValue {
    MathValue::List(values.into_iter().map(MathValue::Int).collect())
}

#[cfg(test)]
mod compose_tests {
    use super::*;
    use sema_core::{ast::DeclKind, parser};

    /// Register every top-level equation in `program`, then evaluate `probe()`.
    /// Returns the raw result so error cases can assert on the typed variant.
    fn probe(program: &str) -> R<MathValue> {
        let module = parser::parse(program).expect("parse test program");
        let mut ctx = EvalCtx::new();
        for decl in module.decls {
            if let DeclKind::Equation(definition) = decl.kind {
                ctx.register(&Rc::new(*definition));
            }
        }
        ctx.call("probe", vec![])
    }

    fn probe_int(program: &str) -> i64 {
        match probe(program).expect("composition evaluates") {
            MathValue::Int(value) => value,
            other => panic!("expected an int, got {}", other.type_name()),
        }
    }

    /// `Result::expect_err` needs `MathValue: Debug`, which the value type
    /// deliberately does not derive; unwrap the error side by hand instead.
    fn probe_err(program: &str) -> MathError {
        match probe(program) {
            Err(error) => error,
            Ok(value) => panic!("expected a typed error, got {}", value.type_name()),
        }
    }

    /// `inc` and `ten` do not commute, so the two orderings distinguish
    /// right-to-left from left-to-right rather than merely agreeing.
    const UNARY_PAIR: &str = "\
equation inc(x):
    return x + 1

equation ten(x):
    return x * 10

";

    #[test]
    fn composition_applies_right_to_left() {
        let right_to_left = format!("{UNARY_PAIR}equation probe():\n    return (inc ∘ ten)(2)\n");
        // ten(2) = 20 runs first, then inc(20) = 21.
        assert_eq!(probe_int(&right_to_left), 21);

        let flipped = format!("{UNARY_PAIR}equation probe():\n    return (ten ∘ inc)(2)\n");
        // inc(2) = 3 runs first, then ten(3) = 30.
        assert_eq!(probe_int(&flipped), 30);
    }

    #[test]
    fn three_way_composition_associates() {
        let groupings = [
            "((inc ∘ ten) ∘ inc)(2)",
            "(inc ∘ (ten ∘ inc))(2)",
            "(inc ∘ ten ∘ inc)(2)",
        ];
        for grouping in groupings {
            let program = format!("{UNARY_PAIR}equation probe():\n    return {grouping}\n");
            // inc(2) = 3, ten(3) = 30, inc(30) = 31 under every grouping.
            assert_eq!(probe_int(&program), 31, "grouping {grouping}");
        }
    }

    #[test]
    fn composition_with_native_unary_kernel_applies() {
        let program = "\
equation square(x):
    return x * x

equation probe():
    return (sqrt ∘ square)(7)
";
        // square(7) = 49, then the native sqrt kernel yields 7.0.
        match probe(program).expect("native composition evaluates") {
            MathValue::Num(value) => assert!((value - 7.0).abs() < 1e-12, "got {value}"),
            other => panic!("expected a num, got {}", other.type_name()),
        }
    }

    /// A user equation named like a kernel must win: the kernel lift is only a
    /// fallback for names that resolve to nothing else.
    #[test]
    fn user_equation_shadows_a_native_kernel_in_composition() {
        let program = "\
equation sqrt(x):
    return x + 100

equation probe():
    return (sqrt ∘ sqrt)(1)
";
        assert_eq!(probe_int(program), 201);
    }

    #[test]
    fn composition_arity_mismatch_is_typed() {
        let program = "\
equation add(x, y):
    return x + y

equation ten(x):
    return x * 10

equation probe():
    return (add ∘ ten)(2)
";
        let error = probe_err(program);
        let MathError::ShapeError { expected, got } = error else {
            panic!("expected a ShapeError, got {error}");
        };
        assert!(expected.contains("exactly 1 argument"), "{expected}");
        assert!(got.contains('2'), "{got}");
    }

    #[test]
    fn composing_a_non_callable_is_typed() {
        let program = "\
equation ten(x):
    return x * 10

equation probe():
    return (3 ∘ ten)(2)
";
        let error = probe_err(program);
        let MathError::DTypeError { expected, got } = error else {
            panic!("expected a DTypeError, got {error}");
        };
        assert!(expected.contains("left operand"), "{expected}");
        assert_eq!(got, "int");
    }

    #[test]
    fn matrix_composition_is_rejected_with_the_hadamard_hint() {
        let program = "\
equation probe():
    return [[1, 2], [3, 4]] ∘ [[5, 6], [7, 8]]
";
        let error = probe_err(program);
        let MathError::DTypeError { got, .. } = error else {
            panic!("expected a DTypeError, got {error}");
        };
        assert!(
            got.contains('⊙'),
            "hint must name the Hadamard operator: {got}"
        );
    }

    /// Building a composition must not apply it: a component that fails on
    /// every input still composes cleanly, and only calling it raises.
    #[test]
    fn composition_is_lazy() {
        let program = "\
equation boom(x):
    return x / 0

equation ten(x):
    return x * 10

equation probe():
    return (boom ∘ ten) == (boom ∘ ten)
";
        assert!(matches!(probe(program), Ok(MathValue::Bool(_))));
    }

    /// A composition is a first-class value, so binding it and calling the
    /// binding must behave exactly like applying it inline.
    #[test]
    fn a_bound_composition_is_callable_by_name() {
        let program = format!(
            "{UNARY_PAIR}equation probe():\n    twice := inc ∘ ten\n    return twice(2) - (inc ∘ ten)(2)\n"
        );
        assert_eq!(probe_int(&program), 0);
    }
}
