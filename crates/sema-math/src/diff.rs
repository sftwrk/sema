//! Forward-mode automatic differentiation (LANGUAGE §5.28). A `Dual` carries a
//! value and its partials w.r.t. every seeded dimension, so one evaluation of a
//! function over vector-forward duals yields the full gradient — exact to
//! machine precision (no finite-difference truncation). Non-smooth operations
//! reached on a differentiated path raise `NotDifferentiable`. The Hessian is
//! central finite differences of the exact dual gradient (documented choice).

use std::collections::BTreeMap;

use num_rational::BigRational;

use sema_core::math_ast::*;

use crate::approx_domains::Complex64;
use crate::eval::{constant_vars, EvalCtx, R};
use crate::value::{exact_decimal_literal, exact_integer_literal, FuncBody, MathError, MathValue};

const MAX_AUTODIFF_DIMENSION: usize = 1_000_000;
const MAX_AUTODIFF_ELEMENTS: usize = 1_000_000;
const MAX_AUTODIFF_WORK: usize = 10_000_000;

fn resource_limit(operation: &str, metric: &str, limit: usize) -> MathError {
    MathError::ResourceLimit {
        msg: format!("{operation} exceeds automatic-differentiation {metric} limit ({limit})"),
    }
}

fn checked_product(factors: &[usize], limit: usize, operation: &str, metric: &str) -> R<usize> {
    let value = factors
        .iter()
        .try_fold(1usize, |value, factor| value.checked_mul(*factor))
        .ok_or_else(|| resource_limit(operation, metric, limit))?;
    if value > limit {
        return Err(resource_limit(operation, metric, limit));
    }
    Ok(value)
}

fn checked_dimension(value: usize, operation: &str) -> R<()> {
    if value > MAX_AUTODIFF_DIMENSION {
        return Err(resource_limit(
            operation,
            "dimension",
            MAX_AUTODIFF_DIMENSION,
        ));
    }
    Ok(())
}

fn checked_shape(lanes: usize, dim: usize, operation: &str) -> R<usize> {
    checked_dimension(lanes, operation)?;
    checked_dimension(dim, operation)?;
    checked_product(&[lanes, dim], MAX_AUTODIFF_ELEMENTS, operation, "element")
}

fn checked_work(operation: &str, factors: &[usize]) -> R<()> {
    checked_product(factors, MAX_AUTODIFF_WORK, operation, "work")?;
    Ok(())
}

fn checked_seed(dim: usize, operation: &str) -> R<()> {
    checked_shape(dim, dim, operation)?;
    checked_work(operation, &[dim, dim])
}

fn checked_vector_work(lanes: usize, dim: usize, operation: &str) -> R<()> {
    checked_shape(lanes, dim, operation)?;
    checked_work(operation, &[lanes, dim])
}

/// A value carrying its partials w.r.t. each seeded dimension.
#[derive(Clone)]
pub struct Dual {
    pub v: f64,
    pub d: Vec<f64>,
}

impl Dual {
    fn cst(v: f64, dim: usize) -> Dual {
        Dual {
            v,
            d: vec![0.0; dim],
        }
    }
    fn zip(&self, o: &Dual, f: impl Fn(f64, f64) -> f64) -> Vec<f64> {
        self.d.iter().zip(&o.d).map(|(a, b)| f(*a, *b)).collect()
    }
    fn add(&self, o: &Dual) -> Dual {
        Dual {
            v: self.v + o.v,
            d: self.zip(o, |a, b| a + b),
        }
    }
    fn sub(&self, o: &Dual) -> Dual {
        Dual {
            v: self.v - o.v,
            d: self.zip(o, |a, b| a - b),
        }
    }
    fn mul(&self, o: &Dual) -> Dual {
        Dual {
            v: self.v * o.v,
            d: self.zip(o, |a, b| a * o.v + b * self.v),
        }
    }
    fn div(&self, o: &Dual) -> Dual {
        let inv = 1.0 / o.v;
        Dual {
            v: self.v / o.v,
            d: self.zip(o, |a, b| (a * o.v - b * self.v) * inv * inv),
        }
    }
    fn neg(&self) -> Dual {
        Dual {
            v: -self.v,
            d: self.d.iter().map(|x| -x).collect(),
        }
    }
    fn chain(&self, val: f64, dval: f64) -> Dual {
        // f(u): value val, derivative f'(u)=dval.
        Dual {
            v: val,
            d: self.d.iter().map(|x| x * dval).collect(),
        }
    }
    fn powf(&self, p: f64) -> Dual {
        self.chain(self.v.powf(p), p * self.v.powf(p - 1.0))
    }

    fn scientific(&self, name: &str, function: fn(f64) -> f64) -> R<Dual> {
        let value = crate::eval::checked_scientific_unary(name, function, self.v, None)?;
        let derivative = scientific_derivative(name, self.v, value)?;
        if self.v.is_finite() && !derivative.is_finite() {
            return Err(nd(&format!(
                "{name} has no finite derivative at {}",
                self.v
            )));
        }
        Ok(self.chain(value, derivative))
    }
}

/// A dual-carrying value: scalar or vector (matrices are not differentiated).
#[derive(Clone)]
pub enum DVal {
    S(Dual),
    V(Vec<Dual>),
}

impl DVal {
    fn scalar(self, at: &str) -> R<Dual> {
        match self {
            DVal::S(d) => Ok(d),
            DVal::V(_) => Err(MathError::ShapeError {
                expected: format!("scalar at {at}"),
                got: "vector".into(),
            }),
        }
    }
}

impl EvalCtx {
    // ---- public entry: the Diff node ---------------------------------

    pub(crate) fn eval_diff(&mut self, op: &DiffKind, target: &MathExpr) -> R<MathValue> {
        match op {
            DiffKind::Grad => self.grad(target),
            DiffKind::Partial(x) | DiffKind::Deriv(x) => {
                let g = self.grad_wrt(target, &[x.clone()])?;
                Ok(MathValue::Num(g[0]))
            }
            DiffKind::Jacobian => self.jacobian(target),
            DiffKind::Hessian => self.hessian(target),
            DiffKind::Laplacian => {
                let h = self.hessian(target)?;
                match h {
                    MathValue::Matrix { rows, cols, data } => Ok(MathValue::Num(
                        (0..rows.min(cols)).map(|i| data[i * cols + i]).sum(),
                    )),
                    other => Ok(other),
                }
            }
        }
    }

    /// ∇ of an expression: gradient w.r.t. the first vector argument of a call
    /// target, or w.r.t. all free scalar variables of a bare expression.
    fn grad(&mut self, target: &MathExpr) -> R<MathValue> {
        if let MathKind::Call { func, .. } = &target.kind {
            if matches!(&func.kind, MathKind::Name(name) if self.has_func(name)) {
                let g = self.grad_call(target)?;
                return Ok(if g.len() == 1 {
                    MathValue::Num(g[0])
                } else {
                    MathValue::Vector(g)
                });
            }
        }
        let vars = self.free_scalar_vars(target);
        if vars.is_empty() {
            return Err(MathError::NotDifferentiable {
                at: "no free scalar variable to differentiate".into(),
            });
        }
        let g = self.grad_wrt(target, &vars)?;
        Ok(if g.len() == 1 {
            MathValue::Num(g[0])
        } else {
            MathValue::Vector(g)
        })
    }

    /// Gradient of `expr` w.r.t. named scalar variables (seeded from ctx).
    fn grad_wrt(&mut self, expr: &MathExpr, names: &[String]) -> R<Vec<f64>> {
        let dim = names.len();
        checked_seed(dim, "gradient")?;
        let mut denv: BTreeMap<String, DVal> = BTreeMap::new();
        for (i, n) in names.iter().enumerate() {
            let v = self
                .get_var(n)
                .and_then(|x| x.as_f64())
                .ok_or(MathError::Undefined { name: n.clone() })?;
            let mut d = vec![0.0; dim];
            d[i] = 1.0;
            denv.insert(n.clone(), DVal::S(Dual { v, d }));
        }
        let out = self.eval_dual(expr, &denv, dim)?.scalar("gradient body")?;
        Ok(out.d)
    }

    /// ∇f(args): differentiate the call's function w.r.t. its first argument.
    fn grad_call(&mut self, target: &MathExpr) -> R<Vec<f64>> {
        let (output, _) = self.dual_call_first_argument(target, "gradient")?;
        Ok(output.scalar("gradient of f")?.d)
    }

    fn full_derivative(&mut self, target: &MathExpr, operation: &str) -> R<(DVal, usize)> {
        if let MathKind::Call { func, .. } = &target.kind {
            if matches!(&func.kind, MathKind::Name(name) if self.has_func(name)) {
                return self.dual_call_first_argument(target, operation);
            }
        }
        let variables = self.free_scalar_vars(target);
        let dimension = variables.len();
        if dimension == 0 {
            return Err(MathError::NotDifferentiable {
                at: format!("{operation} target has no free scalar variable"),
            });
        }
        checked_seed(dimension, operation)?;
        let mut environment = BTreeMap::new();
        for (index, name) in variables.iter().enumerate() {
            let value = self
                .get_var(name)
                .ok_or_else(|| MathError::Undefined { name: name.clone() })?;
            let mut derivative = vec![0.0; dimension];
            derivative[index] = 1.0;
            environment.insert(
                name.clone(),
                DVal::S(Dual {
                    v: exact_safe_f64(&value, operation)?,
                    d: derivative,
                }),
            );
        }
        Ok((self.eval_dual(target, &environment, dimension)?, dimension))
    }

    fn dual_call_first_argument(&mut self, target: &MathExpr, operation: &str) -> R<(DVal, usize)> {
        let MathKind::Call { func, args } = &target.kind else {
            return Err(MathError::NotDifferentiable {
                at: format!("{operation} target is not a call"),
            });
        };
        let function_name = match &func.kind {
            MathKind::Name(name) => name.clone(),
            _ => {
                return Err(MathError::NotDifferentiable {
                    at: format!("{operation} of a non-named call"),
                })
            }
        };
        let function = self.func(&function_name).ok_or(MathError::Undefined {
            name: function_name,
        })?;
        checked_call_arity(function.params.len(), args.len())?;
        let arguments = args
            .iter()
            .map(|argument| self.eval(argument))
            .collect::<R<Vec<_>>>()?;
        let first = arguments
            .first()
            .ok_or_else(|| MathError::NotDifferentiable {
                at: format!("{operation} needs a first argument"),
            })?;
        let dimension = numeric_vector_len(first)
            .or_else(|| first.as_f64().map(|_| 1))
            .ok_or_else(|| MathError::NotDifferentiable {
                at: format!("{operation} first argument is not a real scalar or flat vector"),
            })?;
        checked_seed(dimension, operation)?;
        let seeded = seed_var(first, dimension, operation)?;
        let saved = std::mem::take(&mut self.vars);
        self.vars = constant_vars();
        self.vars.extend(
            function
                .captures
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
        let saved_scope = self.enter_function_scope(&function);
        for (parameter, argument) in function.params.iter().zip(&arguments) {
            self.set_var(parameter, argument.clone());
        }
        let mut environment = BTreeMap::new();
        if let Some(parameter) = function.params.first() {
            environment.insert(parameter.clone(), seeded);
        }
        let output = self.apply_dual(&function.body, &function.params, environment, dimension);
        self.vars = saved;
        self.restore_function_scope(saved_scope);
        output.map(|value| (value, dimension))
    }

    fn jacobian(&mut self, target: &MathExpr) -> R<MathValue> {
        // Vector-valued target over free scalar vars: each output row is a grad.
        let vars = self.free_scalar_vars(target);
        let dim = vars.len();
        checked_seed(dim, "jacobian")?;
        if let Ok(value) = self.eval(target) {
            if let Some(outputs) = numeric_lanes(&value) {
                checked_vector_work(outputs, dim, "jacobian")?;
            }
        }
        let mut denv: BTreeMap<String, DVal> = BTreeMap::new();
        for (i, n) in vars.iter().enumerate() {
            let v = self
                .get_var(n)
                .and_then(|x| x.as_f64())
                .ok_or(MathError::Undefined { name: n.clone() })?;
            let mut d = vec![0.0; dim];
            d[i] = 1.0;
            denv.insert(n.clone(), DVal::S(Dual { v, d }));
        }
        match self.eval_dual(target, &denv, dim)? {
            DVal::V(rows) => {
                let m = rows.len();
                let elements = checked_shape(m, dim, "jacobian")?;
                checked_work("jacobian", &[m, dim])?;
                let mut data = vec![0.0; elements];
                for (r, dual) in rows.iter().enumerate() {
                    for c in 0..dim {
                        data[r * dim + c] = dual.d[c];
                    }
                }
                Ok(MathValue::Matrix {
                    rows: m,
                    cols: dim,
                    data,
                })
            }
            DVal::S(d) => Ok(MathValue::Vector(d.d)),
        }
    }

    /// Forward Jacobian-vector product over the target's sorted free scalar
    /// variables. One dual lane carries the supplied direction, so work is
    /// linear in the target evaluation rather than materializing a Jacobian.
    pub(crate) fn jvp(&mut self, target: &MathExpr, tangent: &MathExpr) -> R<MathValue> {
        let tangent = directional_vector(&self.eval(tangent)?, "jvp tangent")?;
        checked_dimension(tangent.len(), "jvp")?;
        let vars = self.free_scalar_vars(target);
        if vars.is_empty() {
            return Err(MathError::NotDifferentiable {
                at: "jvp target has no free scalar variable".into(),
            });
        }
        if tangent.len() != vars.len() {
            return Err(MathError::ShapeError {
                expected: format!("tangent of length {} for variables {vars:?}", vars.len()),
                got: format!("length {}", tangent.len()),
            });
        }
        checked_vector_work(vars.len(), 1, "jvp")?;
        let mut denv = BTreeMap::new();
        for ((name, direction), value) in vars.iter().zip(tangent).zip(
            vars.iter()
                .map(|name| self.get_var(name).expect("free variable was filtered")),
        ) {
            if matches!(value, MathValue::Bool(_)) {
                return Err(MathError::DTypeError {
                    expected: "finite real scalar variables".into(),
                    got: format!("bool variable {name}"),
                });
            }
            denv.insert(
                name.clone(),
                DVal::S(Dual {
                    v: exact_safe_f64(&value, "jvp variable")?,
                    d: vec![direction],
                }),
            );
        }
        match self.eval_dual(target, &denv, 1)? {
            DVal::S(value) => Ok(MathValue::Num(direction_of(value, "scalar jvp")?)),
            DVal::V(values) => values
                .into_iter()
                .map(|value| direction_of(value, "vector jvp"))
                .collect::<R<Vec<_>>>()
                .map(MathValue::Vector),
        }
    }

    /// Vector-Jacobian product with respect to a user function's first
    /// scalar/flat-vector argument, or a bare target's sorted scalar variables.
    /// The bounded reference lane contracts the exact forward dual Jacobian;
    /// callers observe VJP semantics without an unbounded reverse tape.
    pub(crate) fn vjp(&mut self, target: &MathExpr, cotangent: &MathExpr) -> R<MathValue> {
        let cotangent = directional_vector(&self.eval(cotangent)?, "vjp cotangent")?;
        let (output, dimension) = self.full_derivative(target, "vjp")?;
        let outputs = match output {
            DVal::S(value) => vec![value],
            DVal::V(values) => values,
        };
        if cotangent.len() != outputs.len() {
            return Err(MathError::ShapeError {
                expected: format!("cotangent of length {}", outputs.len()),
                got: format!("length {}", cotangent.len()),
            });
        }
        checked_work("vjp", &[outputs.len(), dimension])?;
        let mut product = vec![0.0; dimension];
        for (weight, output) in cotangent.iter().zip(outputs) {
            if !output.v.is_finite()
                || output.d.len() != dimension
                || output.d.iter().any(|value| !value.is_finite())
            {
                return Err(MathError::NotDifferentiable {
                    at: "vjp target has no finite derivative".into(),
                });
            }
            for (result, derivative) in product.iter_mut().zip(output.d) {
                *result += weight * derivative;
            }
        }
        if product.iter().any(|value| !value.is_finite()) {
            return Err(MathError::NotDifferentiable {
                at: "vjp contraction is non-finite".into(),
            });
        }
        Ok(if product.len() == 1 {
            MathValue::Num(product[0])
        } else {
            MathValue::Vector(product)
        })
    }

    /// Wirtinger derivatives for `f(x + i y) = u(x,y) + i v(x,y)`.
    /// The target must expose `[u, v]` over exactly two real coordinates.
    /// Results are `[∂f/∂z, ∂f/∂z̄]`; holomorphic points have a zero second lane.
    pub(crate) fn wirtinger(&mut self, target: &MathExpr) -> R<MathValue> {
        let (output, dimension) = self.full_derivative(target, "wirtinger")?;
        if dimension != 2 {
            return Err(MathError::ShapeError {
                expected: "two real input coordinates [x, y]".into(),
                got: format!("{dimension} coordinates"),
            });
        }
        let DVal::V(components) = output else {
            return Err(MathError::ShapeError {
                expected: "two real output components [u, v]".into(),
                got: "scalar output".into(),
            });
        };
        if components.len() != 2 {
            return Err(MathError::ShapeError {
                expected: "two real output components [u, v]".into(),
                got: format!("{} components", components.len()),
            });
        }
        if components.iter().any(|component| {
            !component.v.is_finite()
                || component.d.len() != 2
                || component.d.iter().any(|value| !value.is_finite())
        }) {
            return Err(MathError::NotDifferentiable {
                at: "wirtinger target has no finite first derivative".into(),
            });
        }
        let (u_x, u_y) = (components[0].d[0], components[0].d[1]);
        let (v_x, v_y) = (components[1].d[0], components[1].d[1]);
        let dz = Complex64::new(0.5 * (u_x + v_y), 0.5 * (v_x - u_y)).map_err(|error| {
            MathError::DomainError {
                msg: format!("invalid wirtinger derivative: {error:?}"),
            }
        })?;
        let dz_bar = Complex64::new(0.5 * (u_x - v_y), 0.5 * (v_x + u_y)).map_err(|error| {
            MathError::DomainError {
                msg: format!("invalid conjugate wirtinger derivative: {error:?}"),
            }
        })?;
        Ok(MathValue::ComplexVector(vec![dz, dz_bar]))
    }

    /// Hessian via central differences of the exact dual gradient.
    fn hessian(&mut self, target: &MathExpr) -> R<MathValue> {
        let vars = self.free_scalar_vars(target);
        let n = vars.len();
        if n == 0 {
            return Err(MathError::NotDifferentiable {
                at: "no free variable for hessian".into(),
            });
        }
        let elements = checked_shape(n, n, "hessian")?;
        checked_work("hessian", &[2, n, n, n])?;
        let h = 1e-5;
        let base: Vec<f64> = vars
            .iter()
            .map(|v| {
                self.get_var(v)
                    .and_then(|x| x.as_f64())
                    .ok_or(MathError::Undefined { name: v.clone() })
            })
            .collect::<R<_>>()?;
        let mut data = vec![0.0; elements];
        for j in 0..n {
            let mut plus = base.clone();
            let mut minus = base.clone();
            plus[j] += h;
            minus[j] -= h;
            let gp = self.grad_at(target, &vars, &plus)?;
            let gm = self.grad_at(target, &vars, &minus)?;
            for i in 0..n {
                data[i * n + j] = (gp[i] - gm[i]) / (2.0 * h);
            }
        }
        Ok(MathValue::Matrix {
            rows: n,
            cols: n,
            data,
        })
    }

    /// Gradient of `expr` w.r.t. `names` evaluated at a given point (used by the
    /// Hessian's outer finite differences and by continuous optimization).
    pub(crate) fn grad_at(
        &mut self,
        expr: &MathExpr,
        names: &[String],
        point: &[f64],
    ) -> R<Vec<f64>> {
        let saved: Vec<Option<MathValue>> = names.iter().map(|n| self.get_var(n)).collect();
        for (n, x) in names.iter().zip(point) {
            self.set_var(n, MathValue::Num(*x));
        }
        let out = self.grad_wrt(expr, names);
        for (n, prev) in names.iter().zip(saved) {
            match prev {
                Some(v) => self.set_var(n, v),
                None => {
                    self.vars.remove(n);
                }
            }
        }
        out
    }

    /// Gradient of `body` w.r.t. a vector-valued variable `var` at `point`
    /// (used by continuous optimization over `Reals(n)`).
    pub(crate) fn grad_vec_at(&mut self, body: &MathExpr, var: &str, point: &[f64]) -> R<Vec<f64>> {
        let dim = point.len();
        checked_seed(dim, "forward gradient")?;
        let mut denv: BTreeMap<String, DVal> = BTreeMap::new();
        denv.insert(
            var.to_string(),
            seed_vector(point.iter().copied(), point.len(), dim, "forward gradient")?,
        );
        let out = self.eval_dual(body, &denv, dim)?.scalar("objective")?;
        Ok(out.d)
    }

    /// Free variable names appearing in `expr` that are bound to scalars in the
    /// current scope (sorted for deterministic gradient ordering).
    fn free_scalar_vars(&self, expr: &MathExpr) -> Vec<String> {
        let mut out = Vec::new();
        collect_names(expr, &mut out);
        out.sort();
        out.dedup();
        out.retain(|n| self.get_var(n).and_then(|v| v.as_f64()).is_some());
        out
    }

    // ---- the dual evaluator ------------------------------------------

    fn eval_dual(&mut self, e: &MathExpr, denv: &BTreeMap<String, DVal>, dim: usize) -> R<DVal> {
        // Constant folding: a subexpression that touches no seeded variable is
        // differentiation-invariant — evaluate it with the plain evaluator and
        // wrap the (scalar or vector) result as a constant dual. This lets
        // constant data like `X[i]`, `y[i]`, `lam` flow through the dual path
        // without needing a dual representation for every value shape.
        if !uses_denv(e, denv) {
            if let Ok(v) = self.eval(e) {
                if let Ok(dv) = const_dval(&v, dim) {
                    return Ok(dv);
                }
            }
        }
        match &e.kind {
            MathKind::Int(i) => Ok(DVal::S(Dual::cst(*i as f64, dim))),
            // Exact literals enter the (inherently approximate) dual path
            // through one checked exact→f64 boundary: a constant without a
            // finite f64 image fails typed instead of seeding ±inf partials.
            MathKind::BigInt(text) => {
                let value =
                    MathValue::exact(BigRational::from_integer(exact_integer_literal(text)?));
                Ok(DVal::S(Dual::cst(
                    exact_safe_f64(&value, "constant in diff")?,
                    dim,
                )))
            }
            MathKind::Decimal(text) => {
                let value = MathValue::exact(exact_decimal_literal(text)?);
                Ok(DVal::S(Dual::cst(
                    exact_safe_f64(&value, "constant in diff")?,
                    dim,
                )))
            }
            MathKind::Name(n) => {
                if let Some(dv) = denv.get(n) {
                    return Ok(dv.clone());
                }
                let v = self
                    .get_var(n)
                    .ok_or(MathError::Undefined { name: n.clone() })?;
                const_dval(&v, dim)
            }
            MathKind::Index { obj, index } => {
                let base = self.eval_dual(obj, denv, dim)?;
                let i = usize::try_from(self.eval_int(index)?).map_err(|_| nd("negative index"))?;
                match base {
                    DVal::V(items) => items
                        .get(i)
                        .cloned()
                        .map(DVal::S)
                        .ok_or(nd("index out of range")),
                    DVal::S(_) => Err(nd("indexing a scalar")),
                }
            }
            MathKind::Unary { op, expr } => {
                let x = self.eval_dual(expr, denv, dim)?.scalar("unary")?;
                match op {
                    MathUnary::Neg => Ok(DVal::S(x.neg())),
                    MathUnary::Sqrt => Ok(DVal::S(dual_scientific(&x, "sqrt")?)),
                    MathUnary::Cbrt => Ok(DVal::S(dual_scientific(&x, "cbrt")?)),
                    MathUnary::Not => Err(nd("logical not is not differentiable")),
                }
            }
            MathKind::Binary { op, left, right } => self.dual_binary(*op, left, right, denv, dim),
            MathKind::Inner(a, b) => {
                let x = self.eval_dual_vec(a, denv, dim)?;
                let y = self.eval_dual_vec(b, denv, dim)?;
                if x.len() != y.len() {
                    return Err(MathError::ShapeError {
                        expected: "equal-length vectors".into(),
                        got: "mismatch".into(),
                    });
                }
                checked_work("forward differentiation", &[x.len(), dim])?;
                let mut acc = Dual::cst(0.0, dim);
                for (xi, yi) in x.iter().zip(&y) {
                    acc = acc.add(&xi.mul(yi));
                }
                Ok(DVal::S(acc))
            }
            MathKind::Norm { expr, p } => {
                let two = p
                    .as_ref()
                    .map(|pe| self.eval(pe).ok().and_then(|v| v.as_f64()))
                    .unwrap_or(Some(2.0));
                if two != Some(2.0) {
                    return Err(nd("only the 2-norm is differentiable here"));
                }
                let x = self.eval_dual_vec(expr, denv, dim)?;
                checked_work("forward differentiation", &[x.len(), dim])?;
                let mut acc = Dual::cst(0.0, dim);
                for xi in &x {
                    acc = acc.add(&xi.mul(xi));
                }
                Ok(DVal::S(dual_scientific(&acc, "sqrt")?))
            }
            MathKind::BigOp {
                op: BigOpKind::Sum,
                binder,
                body,
            } => self.dual_bigsum(binder, body, denv, dim, true),
            MathKind::BigOp {
                op: BigOpKind::Prod,
                binder,
                body,
            } => self.dual_bigsum(binder, body, denv, dim, false),
            MathKind::Call { func, args } => self.dual_call(func, args, denv, dim),
            MathKind::Abs(x) => {
                let d = self.eval_dual(x, denv, dim)?.scalar("abs")?;
                if d.v == 0.0 {
                    return Err(MathError::NotDifferentiable {
                        at: "abs at 0".into(),
                    });
                }
                let s = d.v.signum();
                Ok(DVal::S(d.chain(d.v.abs(), s)))
            }
            MathKind::List(items) => {
                checked_vector_work(items.len(), dim, "forward differentiation")?;
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.eval_dual(it, denv, dim)?.scalar("list element")?);
                }
                Ok(DVal::V(out))
            }
            MathKind::Tuple(items) => {
                checked_vector_work(items.len(), dim, "forward differentiation")?;
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    out.push(self.eval_dual(it, denv, dim)?.scalar("tuple element")?);
                }
                Ok(DVal::V(out))
            }
            other => Err(MathError::NotDifferentiable {
                at: format!(
                    "unsupported construct in a differentiated expression: {}",
                    kind_name(other)
                ),
            }),
        }
    }

    fn eval_dual_vec(
        &mut self,
        e: &MathExpr,
        denv: &BTreeMap<String, DVal>,
        dim: usize,
    ) -> R<Vec<Dual>> {
        match self.eval_dual(e, denv, dim)? {
            DVal::V(v) => Ok(v),
            DVal::S(s) => Ok(vec![s]),
        }
    }

    fn dual_binary(
        &mut self,
        op: MathBin,
        le: &MathExpr,
        re: &MathExpr,
        denv: &BTreeMap<String, DVal>,
        dim: usize,
    ) -> R<DVal> {
        use MathBin::*;
        // Pow with a constant exponent is the common differentiable case.
        if matches!(op, Pow) {
            let exp_value = self.eval(re)?;
            if exp_value.as_f64().is_none() {
                return Err(nd("non-constant exponent"));
            }
            let exp = exact_safe_f64(&exp_value, "exponent")?;
            // `‖x‖_2^2` is smooth everywhere (= ⟨x,x⟩) even though `‖x‖` alone
            // has a cone singularity at 0; evaluate it directly as Σ xᵢ².
            if (exp - 2.0).abs() < 1e-12 {
                if let MathKind::Norm { expr, p } = &le.kind {
                    let is_two = p
                        .as_ref()
                        .map(|pe| self.eval(pe).ok().and_then(|v| v.as_f64()))
                        .unwrap_or(Some(2.0));
                    if is_two == Some(2.0) {
                        let x = self.eval_dual_vec(expr, denv, dim)?;
                        checked_work("forward differentiation", &[x.len(), dim])?;
                        let mut acc = Dual::cst(0.0, dim);
                        for xi in &x {
                            acc = acc.add(&xi.mul(xi));
                        }
                        return Ok(DVal::S(acc));
                    }
                }
            }
            let base = self.eval_dual(le, denv, dim)?.scalar("pow base")?;
            return Ok(DVal::S(base.powf(exp)));
        }
        let l = self.eval_dual(le, denv, dim)?;
        let r = self.eval_dual(re, denv, dim)?;
        match (l, r) {
            (DVal::S(a), DVal::S(b)) => Ok(DVal::S(match op {
                Add => a.add(&b),
                Sub => a.sub(&b),
                Mul => a.mul(&b),
                Div => a.div(&b),
                _ => return Err(nd("non-differentiable scalar operator")),
            })),
            (DVal::V(a), DVal::V(b)) if a.len() == b.len() => {
                checked_vector_work(a.len(), dim, "forward differentiation")?;
                let f: fn(&Dual, &Dual) -> Dual = match op {
                    Add => Dual::add,
                    Sub => Dual::sub,
                    Mul => Dual::mul,
                    _ => return Err(nd("non-differentiable vector operator")),
                };
                Ok(DVal::V(a.iter().zip(&b).map(|(x, y)| f(x, y)).collect()))
            }
            (DVal::S(s), DVal::V(v)) | (DVal::V(v), DVal::S(s)) if matches!(op, Mul) => {
                checked_vector_work(v.len(), dim, "forward differentiation")?;
                Ok(DVal::V(v.iter().map(|x| x.mul(&s)).collect()))
            }
            _ => Err(nd("shape-incompatible differentiated operands")),
        }
    }

    fn dual_bigsum(
        &mut self,
        binder: &Binder,
        body: &MathExpr,
        denv: &BTreeMap<String, DVal>,
        dim: usize,
        is_sum: bool,
    ) -> R<DVal> {
        let domain = self.eval_domain(&binder.domain)?;
        checked_work("differentiated aggregate", &[domain.len(), dim])?;
        let mut acc = Dual::cst(if is_sum { 0.0 } else { 1.0 }, dim);
        for item in domain {
            // The binder variable is a concrete index/element (constant).
            let prev = self.vars.insert(binder.var.clone(), item);
            let term = self
                .eval_dual(body, denv, dim)
                .and_then(|d| d.scalar("bigop body"));
            match prev {
                Some(p) => {
                    self.vars.insert(binder.var.clone(), p);
                }
                None => {
                    self.vars.remove(&binder.var);
                }
            }
            let term = term?;
            acc = if is_sum {
                acc.add(&term)
            } else {
                acc.mul(&term)
            };
        }
        Ok(DVal::S(acc))
    }

    fn dual_call(
        &mut self,
        func: &MathExpr,
        args: &[MathExpr],
        denv: &BTreeMap<String, DVal>,
        dim: usize,
    ) -> R<DVal> {
        let name = match &func.kind {
            MathKind::Name(n) => n.clone(),
            _ => return Err(nd("differentiating a non-named call")),
        };
        if let Some((canonical, function)) = crate::eval::scientific_unary(&name) {
            if args.len() != 1 {
                return Err(MathError::DomainError {
                    msg: format!("{name} expects exactly one argument, got {}", args.len()),
                });
            }
            return match self.eval_dual(&args[0], denv, dim)? {
                DVal::S(value) => Ok(DVal::S(value.scientific(canonical, function)?)),
                DVal::V(values) => {
                    checked_vector_work(values.len(), dim, "forward differentiation")?;
                    values
                        .iter()
                        .map(|value| value.scientific(canonical, function))
                        .collect::<R<_>>()
                        .map(DVal::V)
                }
            };
        }
        // Inline a user-defined pure function.
        if let Some(fv) = self.func(&name) {
            checked_call_arity(fv.params.len(), args.len())?;
            let mut inner: BTreeMap<String, DVal> = BTreeMap::new();
            for (p, a) in fv.params.iter().zip(args.iter()) {
                inner.insert(p.clone(), self.eval_dual(a, denv, dim)?);
            }
            let saved = std::mem::take(&mut self.vars);
            self.vars = constant_vars();
            self.vars.extend(
                fv.captures
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone())),
            );
            let saved_scope = self.enter_function_scope(&fv);
            for (param, value) in &inner {
                self.vars.insert(param.clone(), primal_value(value));
            }
            let out = self.apply_dual(&fv.body, &fv.params, inner, dim);
            self.vars = saved;
            self.restore_function_scope(saved_scope);
            return out;
        }
        Err(MathError::NotDifferentiable {
            at: format!("call to `{name}` in a differentiated expression"),
        })
    }

    fn apply_dual(
        &mut self,
        body: &FuncBody,
        _params: &[String],
        denv: BTreeMap<String, DVal>,
        dim: usize,
    ) -> R<DVal> {
        match body {
            FuncBody::Expr(e) => self.eval_dual(e, &denv, dim),
            FuncBody::Block(def) => {
                let mut denv = denv;
                let mut last: Option<DVal> = None;
                for it in &def.body {
                    match &it.kind {
                        EqItemKind::Define {
                            name,
                            params: None,
                            expr,
                        } => {
                            let v = self.eval_dual(expr, &denv, dim)?;
                            // Mirror scalar definitions into the plain scope so
                            // that domains/indices (`0..n`, `x[i]`) evaluated by
                            // the non-dual evaluator can resolve them.
                            if let DVal::S(d) = &v {
                                self.set_var(name, MathValue::Num(d.v));
                            }
                            denv.insert(name.clone(), v);
                        }
                        EqItemKind::Return(e) => return self.eval_dual(e, &denv, dim),
                        EqItemKind::Expr(e) => last = Some(self.eval_dual(e, &denv, dim)?),
                        EqItemKind::Define {
                            params: Some(_), ..
                        } => {
                            return Err(nd(
                                "local function definition inside a differentiated function",
                            ))
                        }
                    }
                }
                last.ok_or(nd("differentiated function has no result"))
            }
            // Unreachable today: `apply_dual` is only entered from `dual_call`
            // via a *named* lookup in the equation table, and a `∘`-built
            // callable is a value, never a table entry. A composed callable
            // reached syntactically (`(f ∘ g)(x)`) is already refused earlier
            // as a non-named call. Fail typed rather than panic so a future
            // caller gets a diagnostic instead of an abort.
            FuncBody::Native { .. } | FuncBody::Compose { .. } => {
                Err(nd("composed callable in a differentiated expression"))
            }
        }
    }
}

fn dual_scientific(value: &Dual, name: &str) -> R<Dual> {
    let (canonical, function) = crate::eval::scientific_unary(name)
        .expect("internal AD scientific function must be registered");
    value.scientific(canonical, function)
}

fn scientific_derivative(name: &str, input: f64, output: f64) -> R<f64> {
    let square = |value: f64| value * value;
    Ok(match name {
        "sin" => input.cos(),
        "cos" => -input.sin(),
        "tan" => input.cos().recip().powi(2),
        "asin" => (1.0 - square(input)).sqrt().recip(),
        "acos" => -(1.0 - square(input)).sqrt().recip(),
        "atan" => (1.0 + square(input)).recip(),
        "sinh" => input.cosh(),
        "cosh" => input.sinh(),
        "tanh" => 1.0 - square(output),
        "asinh" => (1.0 + square(input)).sqrt().recip(),
        "acosh" => ((input - 1.0).sqrt() * (input + 1.0).sqrt()).recip(),
        "atanh" => (1.0 - square(input)).recip(),
        "exp" => output,
        "exp2" => std::f64::consts::LN_2 * output,
        "expm1" => input.exp(),
        "ln" => input.recip(),
        "log2" => (input * std::f64::consts::LN_2).recip(),
        "log10" => (input * std::f64::consts::LN_10).recip(),
        "log1p" => (1.0 + input).recip(),
        "sqrt" => (2.0 * output).recip(),
        "cbrt" => (3.0 * square(output)).recip(),
        "abs" if input != 0.0 => input.signum(),
        "sign" if input != 0.0 => 0.0,
        "recip" => -square(input).recip(),
        "degrees" => 180.0 / std::f64::consts::PI,
        "radians" => std::f64::consts::PI / 180.0,
        "erf" => 2.0 / std::f64::consts::PI.sqrt() * (-square(input)).exp(),
        "erfc" => -2.0 / std::f64::consts::PI.sqrt() * (-square(input)).exp(),
        "gamma" | "lgamma" => {
            return Err(nd(&format!(
                "{name} needs a checked digamma kernel before differentiation"
            )))
        }
        "abs" | "sign" => return Err(nd(&format!("{name} is not differentiable at 0"))),
        _ => {
            return Err(nd(&format!(
                "unsupported scientific derivative for `{name}`"
            )))
        }
    })
}

fn nd(msg: &str) -> MathError {
    MathError::NotDifferentiable {
        at: msg.to_string(),
    }
}

fn checked_call_arity(expected: usize, actual: usize) -> R<()> {
    if actual != expected {
        return Err(MathError::ShapeError {
            expected: format!("{expected} equation arguments"),
            got: format!("{actual} arguments"),
        });
    }
    Ok(())
}

fn primal_value(value: &DVal) -> MathValue {
    match value {
        DVal::S(value) => MathValue::Num(value.v),
        DVal::V(values) => MathValue::Vector(values.iter().map(|value| value.v).collect()),
    }
}

/// Does `e` reference any seeded (differentiated) variable?
fn uses_denv(e: &MathExpr, denv: &BTreeMap<String, DVal>) -> bool {
    let mut names = Vec::new();
    collect_names(e, &mut names);
    names.iter().any(|n| denv.contains_key(n))
}

fn directional_vector(value: &MathValue, operation: &str) -> R<Vec<f64>> {
    let values = match value {
        MathValue::Vector(values) => {
            checked_dimension(values.len(), operation)?;
            values.clone()
        }
        MathValue::List(values) => {
            checked_dimension(values.len(), operation)?;
            let mut direction = Vec::with_capacity(values.len());
            for value in values {
                if matches!(value, MathValue::Bool(_)) {
                    return Err(MathError::DTypeError {
                        expected: format!("one-dimensional finite real {operation}"),
                        got: "bool element".into(),
                    });
                }
                direction.push(exact_safe_f64(value, operation)?);
            }
            direction
        }
        MathValue::Approx { value, .. } => return directional_vector(value, operation),
        other => {
            return Err(MathError::ShapeError {
                expected: format!("one-dimensional finite real {operation}"),
                got: other.type_name().into(),
            })
        }
    };
    if values.iter().any(|value| !value.is_finite()) {
        return Err(MathError::NonFinite {
            what: operation.into(),
        });
    }
    Ok(values)
}

fn direction_of(value: Dual, context: &str) -> R<f64> {
    let direction = value
        .d
        .first()
        .copied()
        .ok_or_else(|| MathError::ShapeError {
            expected: "one JVP dual lane".into(),
            got: "zero lanes".into(),
        })?;
    if !value.v.is_finite() || !direction.is_finite() {
        return Err(MathError::NotDifferentiable {
            at: format!("{context} has no finite directional derivative"),
        });
    }
    Ok(direction)
}

fn seed_var(v: &MathValue, dim: usize, operation: &str) -> R<DVal> {
    match v {
        MathValue::Vector(values) => {
            return seed_vector(values.iter().copied(), values.len(), dim, operation);
        }
        MathValue::List(values) if values.iter().all(|value| value.as_f64().is_some()) => {
            let mut converted = Vec::with_capacity(values.len());
            for value in values {
                converted.push(exact_safe_f64(value, "differentiation seed")?);
            }
            let lanes = converted.len();
            return seed_vector(converted.into_iter(), lanes, dim, operation);
        }
        MathValue::Approx { value, .. } => return seed_var(value, dim, operation),
        _ => {}
    }
    checked_shape(1, dim, operation)?;
    let x = exact_safe_f64(v, "differentiation seed")?;
    let mut d = vec![0.0; dim];
    if dim > 0 {
        d[0] = 1.0;
    }
    Ok(DVal::S(Dual { v: x, d }))
}

fn seed_vector(
    values: impl Iterator<Item = f64>,
    lanes: usize,
    dim: usize,
    operation: &str,
) -> R<DVal> {
    checked_vector_work(lanes, dim, operation)?;
    Ok(DVal::V(
        values
            .enumerate()
            .map(|(index, value)| {
                let mut d = vec![0.0; dim];
                if index < dim {
                    d[index] = 1.0;
                }
                Dual { v: value, d }
            })
            .collect(),
    ))
}

fn numeric_vector_len(value: &MathValue) -> Option<usize> {
    match value {
        MathValue::Vector(values) => Some(values.len()),
        MathValue::List(values) if values.iter().all(|value| value.as_f64().is_some()) => {
            Some(values.len())
        }
        MathValue::Approx { value, .. } => numeric_vector_len(value),
        _ => None,
    }
}

/// One checked exact→f64 boundary for the dual (forward-AD) path. Forward AD
/// is the approximate lane by construction, but an exact value with no finite
/// f64 image must fail typed rather than silently seed ±inf partials.
fn exact_safe_f64(value: &MathValue, context: &str) -> R<f64> {
    if let Some(exact) = value.exact_rational() {
        let converted = crate::symbolic::rational_to_f64(&exact);
        if !converted.is_finite() {
            return Err(MathError::DomainError {
                msg: format!(
                    "exact {context} exceeds the finite f64 range of forward differentiation"
                ),
            });
        }
        return Ok(converted);
    }
    value
        .as_f64()
        .ok_or_else(|| nd(&format!("non-numeric {context}")))
}

fn const_dval(v: &MathValue, dim: usize) -> R<DVal> {
    match v {
        MathValue::Vector(xs) => {
            checked_vector_work(xs.len(), dim, "forward differentiation")?;
            Ok(DVal::V(xs.iter().map(|x| Dual::cst(*x, dim)).collect()))
        }
        MathValue::List(items) => {
            checked_vector_work(items.len(), dim, "forward differentiation")?;
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(Dual::cst(exact_safe_f64(it, "list in diff")?, dim));
            }
            Ok(DVal::V(out))
        }
        other => {
            checked_shape(1, dim, "forward differentiation")?;
            Ok(DVal::S(Dual::cst(
                exact_safe_f64(other, "constant in diff")?,
                dim,
            )))
        }
    }
}

fn numeric_lanes(value: &MathValue) -> Option<usize> {
    match value {
        MathValue::Vector(values) => Some(values.len()),
        MathValue::List(values) | MathValue::Tuple(values)
            if values.iter().all(|value| value.as_f64().is_some()) =>
        {
            Some(values.len())
        }
        MathValue::Approx { value, .. } => numeric_lanes(value),
        value if value.as_f64().is_some() => Some(1),
        _ => None,
    }
}

fn collect_names(e: &MathExpr, out: &mut Vec<String>) {
    match &e.kind {
        MathKind::Name(n) => out.push(n.clone()),
        MathKind::Attr { obj, .. } => collect_names(obj, out),
        MathKind::Index { obj, index } => {
            collect_names(obj, out);
            collect_names(index, out);
        }
        MathKind::Unary { expr, .. } => collect_names(expr, out),
        MathKind::Binary { left, right, .. } => {
            collect_names(left, out);
            collect_names(right, out);
        }
        MathKind::Abs(x) | MathKind::Transpose(x) | MathKind::Factorial(x) => collect_names(x, out),
        MathKind::Norm { expr, .. } => collect_names(expr, out),
        MathKind::Inner(a, b) => {
            collect_names(a, out);
            collect_names(b, out);
        }
        MathKind::Call { args, .. } => {
            for a in args {
                collect_names(a, out);
            }
        }
        MathKind::List(items) | MathKind::Tuple(items) | MathKind::SetLit(items) => {
            for it in items {
                collect_names(it, out);
            }
        }
        // Binding constructs: recurse into domain + body/predicate so a seeded
        // variable used inside (e.g. `Σ_{i} f(w, i)`) is detected.
        MathKind::BigOp { binder, body, .. } => {
            collect_names(&binder.domain, out);
            collect_names(body, out);
        }
        MathKind::SetBuilder { binder, pred } => {
            collect_names(&binder.domain, out);
            collect_names(pred, out);
        }
        MathKind::Quant { binder, pred, .. } => {
            collect_names(&binder.domain, out);
            collect_names(pred, out);
        }
        MathKind::Integral { lo, hi, body, .. } => {
            collect_names(lo, out);
            collect_names(hi, out);
            collect_names(body, out);
        }
        MathKind::Limit { to, body, .. } => {
            collect_names(to, out);
            collect_names(body, out);
        }
        MathKind::Opt {
            binder,
            body,
            constraints,
            ..
        } => {
            if let Some(b) = binder {
                collect_names(&b.domain, out);
            }
            collect_names(body, out);
            for c in constraints {
                collect_names(c, out);
            }
        }
        MathKind::Diff { target, .. } => collect_names(target, out),
        MathKind::Range { lo, hi } | MathKind::Interval { lo, hi } => {
            collect_names(lo, out);
            collect_names(hi, out);
        }
        _ => {}
    }
}

fn kind_name(k: &MathKind) -> &'static str {
    match k {
        MathKind::Quant { .. } => "quantifier",
        MathKind::Opt { .. } => "optimization",
        MathKind::Integral { .. } => "integral",
        MathKind::Diff { .. } => "nested differential",
        MathKind::SetBuilder { .. } => "set-builder",
        MathKind::Limit { .. } => "limit",
        _ => "construct",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sema_core::{ast::DeclKind, parser};

    #[test]
    fn resource_boundaries_are_inclusive_and_overflow_safe() {
        assert_eq!(
            checked_shape(1_000, 1_000, "test").expect("exact element boundary"),
            MAX_AUTODIFF_ELEMENTS
        );
        assert!(checked_shape(MAX_AUTODIFF_DIMENSION, 1, "test").is_ok());
        assert!(checked_work("test", &[10, 1_000, 1_000]).is_ok());

        for result in [
            checked_shape(1_001, 1_000, "test").map(|_| ()),
            checked_shape(MAX_AUTODIFF_DIMENSION + 1, 0, "test").map(|_| ()),
            checked_work("test", &[11, 1_000, 1_000]),
            checked_work("test", &[usize::MAX, 2]),
        ] {
            assert!(matches!(result, Err(MathError::ResourceLimit { .. })));
        }
    }

    #[test]
    fn forward_solver_gradient_rejects_oversized_seed_before_allocation() {
        let module = parser::parse("equation objective(w: Vec) -> f64:\n    return w[0]^2\n")
            .expect("parse objective");
        let body = module
            .decls
            .into_iter()
            .find_map(|decl| match decl.kind {
                DeclKind::Equation(definition) => {
                    definition
                        .body
                        .into_iter()
                        .find_map(|item| match item.kind {
                            EqItemKind::Return(expr) => Some(expr),
                            _ => None,
                        })
                }
                _ => None,
            })
            .expect("objective body");
        let error = EvalCtx::new()
            .grad_vec_at(&body, "w", &vec![0.0; 1_001])
            .expect_err("oversized forward seed must fail closed");

        assert!(matches!(error, MathError::ResourceLimit { .. }));
        assert!(error.to_string().contains("forward gradient"), "{error}");
    }
}
