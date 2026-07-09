//! Forward-mode automatic differentiation (LANGUAGE §5.28). A `Dual` carries a
//! value and its partials w.r.t. every seeded dimension, so one evaluation of a
//! function over vector-forward duals yields the full gradient — exact to
//! machine precision (no finite-difference truncation). Non-smooth operations
//! reached on a differentiated path raise `NotDifferentiable`. The Hessian is
//! central finite differences of the exact dual gradient (documented choice).

use std::collections::BTreeMap;

use sema_core::math_ast::*;

use crate::eval::{EvalCtx, R};
use crate::value::{FuncBody, MathError, MathValue};

/// A value carrying its partials w.r.t. each seeded dimension.
#[derive(Clone)]
pub struct Dual {
    pub v: f64,
    pub d: Vec<f64>,
}

impl Dual {
    fn cst(v: f64, dim: usize) -> Dual {
        Dual { v, d: vec![0.0; dim] }
    }
    fn zip(&self, o: &Dual, f: impl Fn(f64, f64) -> f64) -> Vec<f64> {
        self.d.iter().zip(&o.d).map(|(a, b)| f(*a, *b)).collect()
    }
    fn add(&self, o: &Dual) -> Dual {
        Dual { v: self.v + o.v, d: self.zip(o, |a, b| a + b) }
    }
    fn sub(&self, o: &Dual) -> Dual {
        Dual { v: self.v - o.v, d: self.zip(o, |a, b| a - b) }
    }
    fn mul(&self, o: &Dual) -> Dual {
        Dual { v: self.v * o.v, d: self.zip(o, |a, b| a * o.v + b * self.v) }
    }
    fn div(&self, o: &Dual) -> Dual {
        let inv = 1.0 / o.v;
        Dual { v: self.v * inv, d: self.zip(o, |a, b| (a * o.v - b * self.v) * inv * inv) }
    }
    fn neg(&self) -> Dual {
        Dual { v: -self.v, d: self.d.iter().map(|x| -x).collect() }
    }
    fn chain(&self, val: f64, dval: f64) -> Dual {
        // f(u): value val, derivative f'(u)=dval.
        Dual { v: val, d: self.d.iter().map(|x| x * dval).collect() }
    }
    fn powf(&self, p: f64) -> Dual {
        self.chain(self.v.powf(p), p * self.v.powf(p - 1.0))
    }
    fn sqrt(&self) -> Dual {
        self.chain(self.v.sqrt(), 0.5 / self.v.sqrt())
    }
    fn exp(&self) -> Dual {
        self.chain(self.v.exp(), self.v.exp())
    }
    fn ln(&self) -> Dual {
        self.chain(self.v.ln(), 1.0 / self.v)
    }
    fn sin(&self) -> Dual {
        self.chain(self.v.sin(), self.v.cos())
    }
    fn cos(&self) -> Dual {
        self.chain(self.v.cos(), -self.v.sin())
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
            DVal::V(_) => Err(MathError::ShapeError { expected: format!("scalar at {at}"), got: "vector".into() }),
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
                    MathValue::Matrix { rows, cols, data } => {
                        Ok(MathValue::Num((0..rows.min(cols)).map(|i| data[i * cols + i]).sum()))
                    }
                    other => Ok(other),
                }
            }
        }
    }

    /// ∇ of an expression: gradient w.r.t. the first vector argument of a call
    /// target, or w.r.t. all free scalar variables of a bare expression.
    fn grad(&mut self, target: &MathExpr) -> R<MathValue> {
        if let MathKind::Call { .. } = &target.kind {
            let g = self.grad_call(target)?;
            return Ok(if g.len() == 1 { MathValue::Num(g[0]) } else { MathValue::Vector(g) });
        }
        let vars = self.free_scalar_vars(target);
        if vars.is_empty() {
            return Err(MathError::NotDifferentiable { at: "no free scalar variable to differentiate".into() });
        }
        let g = self.grad_wrt(target, &vars)?;
        Ok(if g.len() == 1 { MathValue::Num(g[0]) } else { MathValue::Vector(g) })
    }

    /// Gradient of `expr` w.r.t. named scalar variables (seeded from ctx).
    fn grad_wrt(&mut self, expr: &MathExpr, names: &[String]) -> R<Vec<f64>> {
        let dim = names.len();
        let mut denv: BTreeMap<String, DVal> = BTreeMap::new();
        for (i, n) in names.iter().enumerate() {
            let v = self.get_var(n).and_then(|x| x.as_f64()).ok_or(MathError::Undefined { name: n.clone() })?;
            let mut d = vec![0.0; dim];
            d[i] = 1.0;
            denv.insert(n.clone(), DVal::S(Dual { v, d }));
        }
        let out = self.eval_dual(expr, &denv, dim)?.scalar("gradient body")?;
        Ok(out.d)
    }

    /// ∇f(args): differentiate the call's function w.r.t. its first argument.
    fn grad_call(&mut self, target: &MathExpr) -> R<Vec<f64>> {
        let MathKind::Call { func, args } = &target.kind else {
            return Err(MathError::NotDifferentiable { at: "gradient target is not a call".into() });
        };
        let fname = match &func.kind {
            MathKind::Name(n) => n.clone(),
            _ => return Err(MathError::NotDifferentiable { at: "gradient of a non-named call".into() }),
        };
        let f = self.funcs.get(&fname).cloned().ok_or(MathError::Undefined { name: fname })?;
        // Evaluate arguments to concrete values.
        let argv: Vec<MathValue> = args.iter().map(|a| self.eval(a)).collect::<R<_>>()?;
        let first = argv.first().ok_or(MathError::NotDifferentiable { at: "gradient needs an argument".into() })?;
        let dim = if let Some(v) = first.as_vector() {
            v.len()
        } else if first.as_f64().is_some() {
            1
        } else {
            return Err(MathError::NotDifferentiable { at: "first argument is not numeric".into() });
        };
        // Bind every argument as a plain var (so constant data folds through
        // the dual path), then seed ONLY the first argument in the dual env.
        let saved: Vec<Option<MathValue>> = f.params.iter().map(|p| self.get_var(p)).collect();
        for (p, a) in f.params.iter().zip(argv.iter()) {
            self.set_var(p, a.clone());
        }
        let mut denv: BTreeMap<String, DVal> = BTreeMap::new();
        if let Some(p0) = f.params.first() {
            denv.insert(p0.clone(), seed_var(first, dim));
        }
        let out = self.apply_dual(&f.body, &f.params, denv, dim);
        for (p, s) in f.params.iter().zip(saved) {
            match s {
                Some(v) => self.set_var(p, v),
                None => { self.vars.remove(p); }
            }
        }
        Ok(out?.scalar("gradient of f")?.d)
    }

    fn jacobian(&mut self, target: &MathExpr) -> R<MathValue> {
        // Vector-valued target over free scalar vars: each output row is a grad.
        let vars = self.free_scalar_vars(target);
        let dim = vars.len();
        let mut denv: BTreeMap<String, DVal> = BTreeMap::new();
        for (i, n) in vars.iter().enumerate() {
            let v = self.get_var(n).and_then(|x| x.as_f64()).ok_or(MathError::Undefined { name: n.clone() })?;
            let mut d = vec![0.0; dim];
            d[i] = 1.0;
            denv.insert(n.clone(), DVal::S(Dual { v, d }));
        }
        match self.eval_dual(target, &denv, dim)? {
            DVal::V(rows) => {
                let m = rows.len();
                let mut data = vec![0.0; m * dim];
                for (r, dual) in rows.iter().enumerate() {
                    for c in 0..dim {
                        data[r * dim + c] = dual.d[c];
                    }
                }
                Ok(MathValue::Matrix { rows: m, cols: dim, data })
            }
            DVal::S(d) => Ok(MathValue::Vector(d.d)),
        }
    }

    /// Hessian via central differences of the exact dual gradient.
    fn hessian(&mut self, target: &MathExpr) -> R<MathValue> {
        let vars = self.free_scalar_vars(target);
        let n = vars.len();
        if n == 0 {
            return Err(MathError::NotDifferentiable { at: "no free variable for hessian".into() });
        }
        let h = 1e-5;
        let base: Vec<f64> = vars
            .iter()
            .map(|v| self.get_var(v).and_then(|x| x.as_f64()).ok_or(MathError::Undefined { name: v.clone() }))
            .collect::<R<_>>()?;
        let mut data = vec![0.0; n * n];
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
        Ok(MathValue::Matrix { rows: n, cols: n, data })
    }

    /// Gradient of `expr` w.r.t. `names` evaluated at a given point (used by the
    /// Hessian's outer finite differences and by continuous optimization).
    pub(crate) fn grad_at(&mut self, expr: &MathExpr, names: &[String], point: &[f64]) -> R<Vec<f64>> {
        let saved: Vec<Option<MathValue>> = names.iter().map(|n| self.get_var(n)).collect();
        for (n, x) in names.iter().zip(point) {
            self.set_var(n, MathValue::Num(*x));
        }
        let out = self.grad_wrt(expr, names);
        for (n, prev) in names.iter().zip(saved) {
            match prev {
                Some(v) => self.set_var(n, v),
                None => { self.vars.remove(n); }
            }
        }
        out
    }

    /// Gradient of `body` w.r.t. a vector-valued variable `var` at `point`
    /// (used by continuous optimization over `Reals(n)`).
    pub(crate) fn grad_vec_at(&mut self, body: &MathExpr, var: &str, point: &[f64]) -> R<Vec<f64>> {
        let dim = point.len();
        let mut denv: BTreeMap<String, DVal> = BTreeMap::new();
        denv.insert(var.to_string(), seed_var(&MathValue::Vector(point.to_vec()), dim));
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
            MathKind::Num(n) => Ok(DVal::S(Dual::cst(*n, dim))),
            MathKind::Name(n) => {
                if let Some(dv) = denv.get(n) {
                    return Ok(dv.clone());
                }
                let v = self.get_var(n).ok_or(MathError::Undefined { name: n.clone() })?;
                const_dval(&v, dim)
            }
            MathKind::Index { obj, index } => {
                let base = self.eval_dual(obj, denv, dim)?;
                let i = self.eval(index)?.as_f64().ok_or(nd("non-numeric index"))? as usize;
                match base {
                    DVal::V(items) => items.get(i).cloned().map(DVal::S).ok_or(nd("index out of range")),
                    DVal::S(_) => Err(nd("indexing a scalar")),
                }
            }
            MathKind::Unary { op, expr } => {
                let x = self.eval_dual(expr, denv, dim)?.scalar("unary")?;
                match op {
                    MathUnary::Neg => Ok(DVal::S(x.neg())),
                    MathUnary::Sqrt => Ok(DVal::S(x.sqrt())),
                    MathUnary::Not => Err(nd("logical not is not differentiable")),
                }
            }
            MathKind::Binary { op, left, right } => self.dual_binary(*op, left, right, denv, dim),
            MathKind::Inner(a, b) => {
                let x = self.eval_dual_vec(a, denv, dim)?;
                let y = self.eval_dual_vec(b, denv, dim)?;
                if x.len() != y.len() {
                    return Err(MathError::ShapeError { expected: "equal-length vectors".into(), got: "mismatch".into() });
                }
                let mut acc = Dual::cst(0.0, dim);
                for (xi, yi) in x.iter().zip(&y) {
                    acc = acc.add(&xi.mul(yi));
                }
                Ok(DVal::S(acc))
            }
            MathKind::Norm { expr, p } => {
                let two = p.as_ref().map(|pe| self.eval(pe).ok().and_then(|v| v.as_f64())).unwrap_or(Some(2.0));
                if two != Some(2.0) {
                    return Err(nd("only the 2-norm is differentiable here"));
                }
                let x = self.eval_dual_vec(expr, denv, dim)?;
                let mut acc = Dual::cst(0.0, dim);
                for xi in &x {
                    acc = acc.add(&xi.mul(xi));
                }
                Ok(DVal::S(acc.sqrt()))
            }
            MathKind::BigOp { op: BigOpKind::Sum, binder, body } => {
                self.dual_bigsum(binder, body, denv, dim, true)
            }
            MathKind::BigOp { op: BigOpKind::Prod, binder, body } => {
                self.dual_bigsum(binder, body, denv, dim, false)
            }
            MathKind::Call { func, args } => self.dual_call(func, args, denv, dim),
            MathKind::Abs(x) => {
                let d = self.eval_dual(x, denv, dim)?.scalar("abs")?;
                if d.v == 0.0 {
                    return Err(MathError::NotDifferentiable { at: "abs at 0".into() });
                }
                let s = d.v.signum();
                Ok(DVal::S(d.chain(d.v.abs(), s)))
            }
            MathKind::List(items) => {
                let mut out = Vec::new();
                for it in items {
                    out.push(self.eval_dual(it, denv, dim)?.scalar("list element")?);
                }
                Ok(DVal::V(out))
            }
            MathKind::Tuple(items) => {
                let mut out = Vec::new();
                for it in items {
                    out.push(self.eval_dual(it, denv, dim)?.scalar("tuple element")?);
                }
                Ok(DVal::V(out))
            }
            other => Err(MathError::NotDifferentiable {
                at: format!("unsupported construct in a differentiated expression: {}", kind_name(other)),
            }),
        }
    }

    fn eval_dual_vec(&mut self, e: &MathExpr, denv: &BTreeMap<String, DVal>, dim: usize) -> R<Vec<Dual>> {
        match self.eval_dual(e, denv, dim)? {
            DVal::V(v) => Ok(v),
            DVal::S(s) => Ok(vec![s]),
        }
    }

    fn dual_binary(&mut self, op: MathBin, le: &MathExpr, re: &MathExpr, denv: &BTreeMap<String, DVal>, dim: usize) -> R<DVal> {
        use MathBin::*;
        // Pow with a constant exponent is the common differentiable case.
        if matches!(op, Pow) {
            let exp = self.eval(re)?.as_f64().ok_or(nd("non-constant exponent"))?;
            // `‖x‖_2^2` is smooth everywhere (= ⟨x,x⟩) even though `‖x‖` alone
            // has a cone singularity at 0; evaluate it directly as Σ xᵢ².
            if (exp - 2.0).abs() < 1e-12 {
                if let MathKind::Norm { expr, p } = &le.kind {
                    let is_two = p.as_ref().map(|pe| self.eval(pe).ok().and_then(|v| v.as_f64())).unwrap_or(Some(2.0));
                    if is_two == Some(2.0) {
                        let x = self.eval_dual_vec(expr, denv, dim)?;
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
                let f: fn(&Dual, &Dual) -> Dual = match op {
                    Add => Dual::add,
                    Sub => Dual::sub,
                    Mul => Dual::mul,
                    _ => return Err(nd("non-differentiable vector operator")),
                };
                Ok(DVal::V(a.iter().zip(&b).map(|(x, y)| f(x, y)).collect()))
            }
            (DVal::S(s), DVal::V(v)) | (DVal::V(v), DVal::S(s)) if matches!(op, Mul) => {
                Ok(DVal::V(v.iter().map(|x| x.mul(&s)).collect()))
            }
            _ => Err(nd("shape-incompatible differentiated operands")),
        }
    }

    fn dual_bigsum(&mut self, binder: &Binder, body: &MathExpr, denv: &BTreeMap<String, DVal>, dim: usize, is_sum: bool) -> R<DVal> {
        let domain = self.eval_domain(&binder.domain)?;
        let mut acc = Dual::cst(if is_sum { 0.0 } else { 1.0 }, dim);
        for item in domain {
            // The binder variable is a concrete index/element (constant).
            let prev = self.vars.insert(binder.var.clone(), item);
            let term = self.eval_dual(body, denv, dim).and_then(|d| d.scalar("bigop body"));
            match prev {
                Some(p) => { self.vars.insert(binder.var.clone(), p); }
                None => { self.vars.remove(&binder.var); }
            }
            let term = term?;
            acc = if is_sum { acc.add(&term) } else { acc.mul(&term) };
        }
        Ok(DVal::S(acc))
    }

    fn dual_call(&mut self, func: &MathExpr, args: &[MathExpr], denv: &BTreeMap<String, DVal>, dim: usize) -> R<DVal> {
        let name = match &func.kind {
            MathKind::Name(n) => n.clone(),
            _ => return Err(nd("differentiating a non-named call")),
        };
        // Elementary functions of one dual argument.
        let unary: Option<fn(&Dual) -> Dual> = match name.as_str() {
            "exp" => Some(Dual::exp),
            "log" | "ln" => Some(Dual::ln),
            "sqrt" => Some(Dual::sqrt),
            "sin" => Some(Dual::sin),
            "cos" => Some(Dual::cos),
            _ => None,
        };
        if let Some(f) = unary {
            let x = self.eval_dual(&args[0], denv, dim)?.scalar(&name)?;
            return Ok(DVal::S(f(&x)));
        }
        // Inline a user-defined pure function.
        if let Some(fv) = self.funcs.get(&name).cloned() {
            let mut inner: BTreeMap<String, DVal> = BTreeMap::new();
            for (p, a) in fv.params.iter().zip(args.iter()) {
                inner.insert(p.clone(), self.eval_dual(a, denv, dim)?);
            }
            return self.apply_dual(&fv.body, &fv.params, inner, dim);
        }
        Err(MathError::NotDifferentiable { at: format!("call to `{name}` in a differentiated expression") })
    }

    fn apply_dual(&mut self, body: &FuncBody, _params: &[String], denv: BTreeMap<String, DVal>, dim: usize) -> R<DVal> {
        match body {
            FuncBody::Expr(e) => self.eval_dual(e, &denv, dim),
            FuncBody::Block(items) => {
                let mut denv = denv;
                let mut last: Option<DVal> = None;
                for it in items {
                    match &it.kind {
                        EqItemKind::Define { name, params: None, expr } => {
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
                        EqItemKind::Define { params: Some(_), .. } => {
                            return Err(nd("local function definition inside a differentiated function"))
                        }
                    }
                }
                last.ok_or(nd("differentiated function has no result"))
            }
        }
    }
}

fn nd(msg: &str) -> MathError {
    MathError::NotDifferentiable { at: msg.to_string() }
}

/// Does `e` reference any seeded (differentiated) variable?
fn uses_denv(e: &MathExpr, denv: &BTreeMap<String, DVal>) -> bool {
    let mut names = Vec::new();
    collect_names(e, &mut names);
    names.iter().any(|n| denv.contains_key(n))
}

fn seed_var(v: &MathValue, dim: usize) -> DVal {
    if let Some(xs) = v.as_vector() {
        return DVal::V(
            xs.iter()
                .enumerate()
                .map(|(i, x)| {
                    let mut d = vec![0.0; dim];
                    if i < dim {
                        d[i] = 1.0;
                    }
                    Dual { v: *x, d }
                })
                .collect(),
        );
    }
    let x = v.as_f64().unwrap_or(0.0);
    let mut d = vec![0.0; dim];
    if dim > 0 {
        d[0] = 1.0;
    }
    DVal::S(Dual { v: x, d })
}

fn const_dval(v: &MathValue, dim: usize) -> R<DVal> {
    match v {
        MathValue::Vector(xs) => Ok(DVal::V(xs.iter().map(|x| Dual::cst(*x, dim)).collect())),
        MathValue::List(items) => {
            let mut out = Vec::new();
            for it in items {
                out.push(Dual::cst(it.as_f64().ok_or(nd("non-numeric list in diff"))?, dim));
            }
            Ok(DVal::V(out))
        }
        other => Ok(DVal::S(Dual::cst(other.as_f64().ok_or(nd("non-numeric constant in diff"))?, dim))),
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
        MathKind::Opt { binder, body, constraints, .. } => {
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
