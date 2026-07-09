//! The equation evaluator (LANGUAGE §5.28): structural evaluation over
//! `MathValue`, native numeric kernels, and forward-mode dual-number autodiff
//! for `∇`/`∂`/`d`/jacobian/hessian/laplacian.

use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::math_ast::*;

use crate::matrix::*;
use crate::value::*;

pub enum ItemOutcome {
    Bound(String, MathValue),
    Returned(MathValue),
    Evaluated(MathValue),
}

pub struct EvalCtx {
    pub(crate) vars: BTreeMap<String, MathValue>,
    pub(crate) funcs: BTreeMap<String, Rc<FuncVal>>,
}

pub(crate) type R<T> = Result<T, MathError>;

impl EvalCtx {
    pub fn new() -> EvalCtx {
        let mut vars = BTreeMap::new();
        vars.insert("pi".into(), MathValue::Num(std::f64::consts::PI));
        vars.insert("e".into(), MathValue::Num(std::f64::consts::E));
        vars.insert("tau".into(), MathValue::Num(std::f64::consts::TAU));
        vars.insert("inf".into(), MathValue::Num(f64::INFINITY));
        EvalCtx { vars, funcs: BTreeMap::new() }
    }

    /// Register a top-level equation as a callable.
    pub fn register(&mut self, def: &EquationDef) {
        self.funcs.insert(
            def.name.clone(),
            Rc::new(FuncVal {
                params: def.params.iter().map(|p| p.name.clone()).collect(),
                body: FuncBody::Block(def.body.clone()),
            }),
        );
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
            EqItemKind::Define { name, params: Some(ps), expr } => {
                let f = Rc::new(FuncVal {
                    params: ps.iter().map(|p| p.name.clone()).collect(),
                    body: FuncBody::Expr(expr.clone()),
                });
                self.funcs.insert(name.clone(), f);
                Ok(ItemOutcome::Bound(name.clone(), MathValue::Bool(true)))
            }
            EqItemKind::Define { name, params: None, expr } => {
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
        let f = self
            .funcs
            .get(name)
            .cloned()
            .ok_or_else(|| MathError::Undefined { name: name.to_string() })?;
        self.apply(&f, args)
    }

    pub(crate) fn apply(&mut self, f: &Rc<FuncVal>, args: Vec<MathValue>) -> R<MathValue> {
        // Functions are pure and self-contained: fresh var scope with params
        // bound, sharing the global function table + constants.
        let saved = std::mem::take(&mut self.vars);
        self.vars = EvalCtx::new().vars; // constants only
        for (p, a) in f.params.iter().zip(args.into_iter()) {
            self.vars.insert(p.clone(), a);
        }
        let out = match &f.body {
            FuncBody::Expr(e) => self.eval(e),
            FuncBody::Block(items) => {
                let mut last = MathValue::Bool(true);
                let mut result = None;
                for it in items {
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
        };
        self.vars = saved;
        out
    }

    // ---- expression evaluation ---------------------------------------

    pub fn eval(&mut self, e: &MathExpr) -> R<MathValue> {
        match &e.kind {
            MathKind::Int(i) => Ok(MathValue::Int(*i)),
            MathKind::Num(n) => Ok(MathValue::Num(*n)),
            MathKind::Bool(b) => Ok(MathValue::Bool(*b)),
            // A string literal in an equation is a symbolic variable (§5.31).
            MathKind::Str(s) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::var(s)))),
            MathKind::Infinity => Ok(MathValue::Num(f64::INFINITY)),
            MathKind::Name(n) => self
                .vars
                .get(n)
                .cloned()
                .or_else(|| self.funcs.get(n).map(|f| MathValue::Func(f.clone())))
                .ok_or_else(|| MathError::Undefined { name: n.clone() }),
            MathKind::List(items) => Ok(MathValue::List(self.eval_all(items)?)),
            MathKind::Tuple(items) => Ok(MathValue::Tuple(self.eval_all(items)?)),
            MathKind::SetLit(items) => Ok(dedup_set(self.eval_all(items)?)),
            MathKind::Range { lo, hi } => {
                let (lo, hi) = (self.eval_int(lo)?, self.eval_int(hi)?);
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
                let v = self.eval(x)?;
                match v.as_f64() {
                    Some(n) => Ok(MathValue::Num(n.abs())),
                    None => Err(MathError::ShapeError { expected: "scalar".into(), got: v.type_name().into() }),
                }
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
            MathKind::Opt { op, binder, body, constraints } => {
                self.eval_opt(*op, binder.as_deref(), body, constraints)
            }
            MathKind::Diff { op, target } => self.eval_diff(op, target),
            MathKind::Limit { var, to, body } => self.eval_limit(var, to, body),
            MathKind::Transpose(m) => {
                let mv = self.eval(m)?;
                transpose(&mv)
            }
            MathKind::Factorial(x) => {
                let n = self.eval_int(x)?;
                if n < 0 {
                    return Err(MathError::DomainError { msg: "factorial of a negative".into() });
                }
                let mut acc: i64 = 1;
                for k in 2..=n {
                    acc = acc.checked_mul(k).ok_or(MathError::DomainError { msg: "factorial overflow".into() })?;
                }
                Ok(MathValue::Int(acc))
            }
            MathKind::SetBuilder { binder, pred } => {
                let domain = self.eval_domain(&binder.domain)?;
                let mut out = Vec::new();
                for item in domain {
                    self.with_var(&binder.var, item.clone(), |ctx| {
                        if ctx.eval(pred)?.as_f64().map(|x| x != 0.0).unwrap_or(false) {
                            out.push(item.clone());
                        }
                        Ok(())
                    })?;
                }
                Ok(dedup_set(out))
            }
            MathKind::Call { func, args } => self.eval_call(func, args),
        }
    }

    fn eval_all(&mut self, items: &[MathExpr]) -> R<Vec<MathValue>> {
        items.iter().map(|e| self.eval(e)).collect()
    }

    fn eval_int(&mut self, e: &MathExpr) -> R<i64> {
        self.eval(e)?.as_f64().map(|n| n as i64).ok_or(MathError::ShapeError {
            expected: "int".into(),
            got: "non-numeric".into(),
        })
    }

    pub(crate) fn scalar(&mut self, e: &MathExpr) -> R<f64> {
        self.eval(e)?.as_f64().ok_or(MathError::ShapeError { expected: "scalar".into(), got: "non-numeric".into() })
    }

    pub(crate) fn vec(&mut self, e: &MathExpr) -> R<Vec<f64>> {
        self.eval(e)?.as_vector().ok_or(MathError::ShapeError { expected: "vector".into(), got: "non-vector".into() })
    }

    pub(crate) fn with_var<T>(&mut self, name: &str, v: MathValue, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let prev = self.vars.insert(name.to_string(), v);
        let out = f(self);
        match prev {
            Some(p) => { self.vars.insert(name.to_string(), p); }
            None => { self.vars.remove(name); }
        }
        out
    }

    fn eval_unary(&mut self, op: MathUnary, e: &MathExpr) -> R<MathValue> {
        match op {
            MathUnary::Neg => {
                let v = self.eval(e)?;
                match v {
                    MathValue::Int(i) => Ok(MathValue::Int(-i)),
                    MathValue::Vector(xs) => Ok(MathValue::Vector(xs.iter().map(|x| -x).collect())),
                    MathValue::Sym(s) => Ok(MathValue::Sym(Rc::new(crate::symbolic::Sym::neg((*s).clone())))),
                    other => Ok(MathValue::Num(-other.as_f64().ok_or(MathError::ShapeError {
                        expected: "numeric".into(),
                        got: other.type_name().into(),
                    })?)),
                }
            }
            MathUnary::Not => Ok(MathValue::Bool(!truthy(&self.eval(e)?))),
            MathUnary::Sqrt => Ok(MathValue::Num(self.scalar(e)?.sqrt())),
        }
    }

    fn eval_binary(&mut self, op: MathBin, le: &MathExpr, re: &MathExpr) -> R<MathValue> {
        use MathBin::*;
        // Short-circuit logic.
        match op {
            And => return Ok(MathValue::Bool(truthy(&self.eval(le)?) && truthy(&self.eval(re)?))),
            Or => return Ok(MathValue::Bool(truthy(&self.eval(le)?) || truthy(&self.eval(re)?))),
            Implies => {
                let l = truthy(&self.eval(le)?);
                return Ok(MathValue::Bool(!l || truthy(&self.eval(re)?)));
            }
            Iff => return Ok(MathValue::Bool(truthy(&self.eval(le)?) == truthy(&self.eval(re)?))),
            Xor => return Ok(MathValue::Bool(truthy(&self.eval(le)?) ^ truthy(&self.eval(re)?))),
            _ => {}
        }
        let l = self.eval(le)?;
        let r = self.eval(re)?;
        match op {
            Eq => return Ok(MathValue::Bool(l.eq_val(&r))),
            Ne => return Ok(MathValue::Bool(!l.eq_val(&r))),
            In => return Ok(MathValue::Bool(set_contains(&r, &l))),
            NotIn => return Ok(MathValue::Bool(!set_contains(&r, &l))),
            Subset => return Ok(MathValue::Bool(is_subset(&l, &r, true))),
            SubsetEq => return Ok(MathValue::Bool(is_subset(&l, &r, false))),
            Union => return set_op(&l, &r, SetJoin::Union),
            Inter => return set_op(&l, &r, SetJoin::Inter),
            SetDiff => return set_op(&l, &r, SetJoin::Diff),
            _ => {}
        }
        // Comparisons.
        if let (Lt | Le | Gt | Ge, Some(a), Some(b)) = (op, l.as_f64(), r.as_f64()) {
            return Ok(MathValue::Bool(match op {
                Lt => a < b,
                Le => a <= b,
                Gt => a > b,
                _ => a >= b,
            }));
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

    /// Scalar/vector/matrix arithmetic dispatch.
    fn numeric_binop(&self, op: MathBin, l: &MathValue, r: &MathValue) -> R<Option<MathValue>> {
        use MathBin::*;
        // Symbolic propagation (§5.31): if either operand is symbolic, build a
        // symbolic result instead of computing a number.
        if matches!(l, MathValue::Sym(_)) || matches!(r, MathValue::Sym(_)) {
            if let (Some(a), Some(b)) = (to_sym(l), to_sym(r)) {
                let res = match op {
                    Add => crate::symbolic::Sym::add(a, b),
                    Sub => crate::symbolic::Sym::sub(a, b),
                    Mul => crate::symbolic::Sym::mul(a, b),
                    Div => crate::symbolic::Sym::div(a, b),
                    Pow => crate::symbolic::Sym::pow(a, b),
                    _ => return Ok(None),
                };
                return Ok(Some(MathValue::Sym(Rc::new(res))));
            }
        }
        // Scalar op Scalar.
        if let (Some(a), Some(b)) = (l.as_f64(), r.as_f64()) {
            let both_int = matches!(l, MathValue::Int(_)) && matches!(r, MathValue::Int(_));
            let val = match op {
                Add => a + b,
                Sub => a - b,
                Mul => a * b,
                Div => a / b,
                Mod => a % b,
                Pow => a.powf(b),
                _ => return Ok(None),
            };
            return Ok(Some(if both_int && !matches!(op, Div) {
                MathValue::Int(val as i64)
            } else {
                MathValue::Num(val)
            }));
        }
        let lv = l.as_vector();
        let rv = r.as_vector();
        // scalar * vector / vector * scalar.
        if let (Some(s), Some(v)) = (l.as_f64(), &rv) {
            if matches!(op, Mul) {
                return Ok(Some(MathValue::Vector(v.iter().map(|x| s * x).collect())));
            }
        }
        if let (Some(v), Some(s)) = (&lv, r.as_f64()) {
            let f = match op {
                Mul => Some(s),
                Div => Some(1.0 / s),
                _ => None,
            };
            if let Some(s) = f {
                return Ok(Some(MathValue::Vector(v.iter().map(|x| x * s).collect())));
            }
        }
        // vector +/- vector, Hadamard.
        if let (Some(a), Some(b)) = (&lv, &rv) {
            if a.len() == b.len() {
                let f: Option<fn(f64, f64) -> f64> = match op {
                    Add => Some(|x, y| x + y),
                    Sub => Some(|x, y| x - y),
                    Hadamard => Some(|x, y| x * y),
                    _ => None,
                };
                if let Some(f) = f {
                    return Ok(Some(MathValue::Vector(a.iter().zip(b).map(|(x, y)| f(*x, *y)).collect())));
                }
            }
        }
        // Matrix products.
        if let (MathValue::Matrix { .. }, _) | (_, MathValue::Matrix { .. }) = (l, r) {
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
                let mut acc = if matches!(op, BigOpKind::Sum) { 0.0 } else { 1.0 };
                let mut all_int = true;
                for item in domain {
                    if !matches!(item, MathValue::Int(_)) {
                        all_int = false;
                    }
                    let term = self.with_var(&binder.var, item, |ctx| ctx.scalar(body))?;
                    if !matches!(term.fract(), f if f == 0.0) {
                        all_int = false;
                    }
                    if matches!(op, BigOpKind::Sum) { acc += term } else { acc *= term }
                }
                Ok(if all_int { MathValue::Int(acc as i64) } else { MathValue::Num(acc) })
            }
            BigOpKind::UnionN | BigOpKind::InterN => {
                let mut acc: Option<MathValue> = None;
                for item in domain {
                    let set = self.with_var(&binder.var, item, |ctx| ctx.eval(body))?;
                    acc = Some(match acc {
                        None => set,
                        Some(a) => set_op(&a, &set, if matches!(op, BigOpKind::UnionN) { SetJoin::Union } else { SetJoin::Inter })?,
                    });
                }
                Ok(acc.unwrap_or(MathValue::Set(Vec::new())))
            }
        }
    }

    fn eval_quant(&mut self, q: QuantKind, binder: &Binder, pred: &MathExpr) -> R<MathValue> {
        let domain = match self.eval_domain(&binder.domain) {
            Ok(d) => d,
            Err(_) => return Err(MathError::UnboundedDomain),
        };
        let mut count = 0usize;
        let mut all = true;
        for item in domain {
            let hit = self.with_var(&binder.var, item, |ctx| Ok(truthy(&ctx.eval(pred)?)))?;
            if hit {
                count += 1;
            } else {
                all = false;
            }
        }
        Ok(MathValue::Bool(match q {
            QuantKind::Forall => all,
            QuantKind::Exists => count >= 1,
            QuantKind::ExistsUnique => count == 1,
        }))
    }

    fn eval_call(&mut self, func: &MathExpr, args: &[MathExpr]) -> R<MathValue> {
        let name = match &func.kind {
            MathKind::Name(n) => n.clone(),
            _ => {
                // Higher-order: evaluate func to a Func value.
                let f = self.eval(func)?;
                let argv = self.eval_all(args)?;
                return match f {
                    MathValue::Func(f) => self.apply(&f, argv),
                    _ => Err(MathError::DomainError { msg: "call of a non-function".into() }),
                };
            }
        };
        // User-defined function?
        if let Some(f) = self.funcs.get(&name).cloned() {
            let argv = self.eval_all(args)?;
            return self.apply(&f, argv);
        }
        self.eval_builtin(&name, args)
    }

    fn eval_builtin(&mut self, name: &str, args: &[MathExpr]) -> R<MathValue> {
        // Fixed-point and convolution take function/vector args specially.
        match name {
            "Fix" => return self.kernel_fix(args),
            "Reals" => {
                return Err(MathError::DomainError {
                    msg: "Reals(n) is a domain marker, valid only in an optimization binder".into(),
                })
            }
            _ => {}
        }
        let a = self.eval_all(args)?;
        let s = |i: usize| a.get(i).and_then(|v| v.as_f64());
        match name {
            "min" => Ok(MathValue::Num(fold_args(&a, f64::min)?)),
            "max" => Ok(MathValue::Num(fold_args(&a, f64::max)?)),
            "exp" => Ok(MathValue::Num(s(0).ok_or(argerr("exp"))?.exp())),
            "log" | "ln" => Ok(MathValue::Num(s(0).ok_or(argerr("log"))?.ln())),
            "log2" => Ok(MathValue::Num(s(0).ok_or(argerr("log2"))?.log2())),
            "log10" => Ok(MathValue::Num(s(0).ok_or(argerr("log10"))?.log10())),
            "sqrt" => Ok(MathValue::Num(s(0).ok_or(argerr("sqrt"))?.sqrt())),
            "sin" => Ok(MathValue::Num(s(0).ok_or(argerr("sin"))?.sin())),
            "cos" => Ok(MathValue::Num(s(0).ok_or(argerr("cos"))?.cos())),
            "tan" => Ok(MathValue::Num(s(0).ok_or(argerr("tan"))?.tan())),
            "abs" => Ok(MathValue::Num(s(0).ok_or(argerr("abs"))?.abs())),
            "floor" => Ok(MathValue::Int(s(0).ok_or(argerr("floor"))?.floor() as i64)),
            "ceil" => Ok(MathValue::Int(s(0).ok_or(argerr("ceil"))?.ceil() as i64)),
            "round" => Ok(MathValue::Int(s(0).ok_or(argerr("round"))?.round() as i64)),
            "sgn" => Ok(MathValue::Int(s(0).ok_or(argerr("sgn"))?.signum() as i64)),
            "C" => {
                let (n, k) = (s(0).ok_or(argerr("C"))? as i64, s(1).ok_or(argerr("C"))? as i64);
                Ok(MathValue::Int(binomial(n, k)))
            }
            // Linear algebra.
            "det" => Ok(MathValue::Num(determinant(&a[0])?)),
            "tr" | "trace" => Ok(MathValue::Num(trace(&a[0])?)),
            "rank" => Ok(MathValue::Int(matrix_rank(&a[0])? as i64)),
            "dim" => Ok(MathValue::Int(dim_of(&a[0]) as i64)),
            "inv" => inverse(&a[0]),
            // Linear-algebra solve `A x = b`; symbolic `solve(expr, var)` is
            // routed to the CAS arm below when the first arg is symbolic.
            "solve" if !matches!(a.first(), Some(MathValue::Sym(_))) => solve(&a[0], &a[1]),
            "outer" => outer(&a[0], &a[1]),
            "proj" => projection(&a[0], &a[1]),
            "conv" => convolution(&a[0], &a[1]),
            // Probability / information (over concrete lists).
            "E" | "mean" => Ok(MathValue::Num(mean(&data_vec(&a[0])?))),
            "Var" | "variance" => Ok(MathValue::Num(variance(&data_vec(&a[0])?))),
            "std" => Ok(MathValue::Num(variance(&data_vec(&a[0])?).sqrt())),
            "Cov" => Ok(MathValue::Num(covariance(&data_vec(&a[0])?, &data_vec(&a[1])?)?)),
            "Corr" => Ok(MathValue::Num(correlation(&data_vec(&a[0])?, &data_vec(&a[1])?)?)),
            "H" | "entropy" => Ok(MathValue::Num(entropy(&data_vec(&a[0])?)?)),
            "cross_entropy" => Ok(MathValue::Num(cross_entropy(&data_vec(&a[0])?, &data_vec(&a[1])?)?)),
            "D_KL" | "KL" => Ok(MathValue::Num(kl_divergence(&data_vec(&a[0])?, &data_vec(&a[1])?)?)),
            // Symbolic algebra (§5.31): build and manipulate symbolic forms.
            "sym" => Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?))),
            "simplify" => Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?.simplify()))),
            "expand" => Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?.expand()))),
            "diff" if a.len() >= 2 => {
                Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?.diff(&sym_var(&a[1])))))
            }
            "factor" if a.len() >= 2 => {
                Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?.factor(&sym_var(&a[1])))))
            }
            "subst" if a.len() >= 3 => {
                Ok(MathValue::Sym(Rc::new(as_sym(&a[0])?.subst(&sym_var(&a[1]), &as_sym(&a[2])?))))
            }
            "solve" if a.len() >= 2 => {
                let roots = as_sym(&a[0])?
                    .solve(&sym_var(&a[1]))
                    .map_err(|m| MathError::DomainError { msg: m })?;
                Ok(MathValue::List(roots.into_iter().map(|r| MathValue::Sym(Rc::new(r))).collect()))
            }
            // Deliberately unimplemented atlas kernels — notation-complete,
            // honestly partial (§5.28 rejected: symbolic/exotic-by-default).
            "eig" | "eigenvalues" | "spectrum" | "spec" => {
                Err(MathError::NotImplemented { atlas: "§6".into(), symbol: name.into() })
            }
            "svd" | "qr" | "lu" | "cholesky" => {
                Err(MathError::NotImplemented { atlas: "§6".into(), symbol: name.into() })
            }
            "fft" | "dft" | "fourier" | "laplace" => {
                Err(MathError::NotImplemented { atlas: "§13".into(), symbol: name.into() })
            }
            _ => Err(MathError::Undefined { name: name.into() }),
        }
    }
}

// ---- helpers (free functions) --------------------------------------------

fn argerr(f: &str) -> MathError {
    MathError::ShapeError { expected: format!("numeric argument to {f}"), got: "none".into() }
}

/// Coerce a numeric/symbolic value into a symbolic expression.
fn to_sym(v: &MathValue) -> Option<crate::symbolic::Sym> {
    match v {
        MathValue::Sym(s) => Some((**s).clone()),
        MathValue::Int(i) => Some(crate::symbolic::Sym::Const(*i as f64)),
        MathValue::Num(n) => Some(crate::symbolic::Sym::Const(*n)),
        _ => None,
    }
}

fn as_sym(v: &MathValue) -> R<crate::symbolic::Sym> {
    to_sym(v).ok_or(MathError::ShapeError { expected: "symbolic expression".into(), got: v.type_name().into() })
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

fn truthy(v: &MathValue) -> bool {
    match v {
        MathValue::Bool(b) => *b,
        other => other.as_f64().map(|x| x != 0.0).unwrap_or(false),
    }
}

fn fold_args(a: &[MathValue], f: fn(f64, f64) -> f64) -> R<f64> {
    let items: Vec<f64> = if a.len() == 1 {
        a[0].as_vector().unwrap_or_default()
    } else {
        a.iter().filter_map(|v| v.as_f64()).collect()
    };
    items.into_iter().reduce(f).ok_or(MathError::DomainError { msg: "min/max of empty".into() })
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
        _ => Err(MathError::ShapeError { expected: "indexable".into(), got: base.type_name().into() }),
    }
}

fn oob(i: usize) -> MathError {
    MathError::DomainError { msg: format!("index {i} out of range") }
}

fn dedup_set(items: Vec<MathValue>) -> MathValue {
    let mut out: Vec<MathValue> = Vec::new();
    for v in items {
        if !out.iter().any(|x| x.eq_val(&v)) {
            out.push(v);
        }
    }
    MathValue::Set(out)
}

fn set_items(v: &MathValue) -> Vec<MathValue> {
    match v {
        MathValue::Set(items) | MathValue::List(items) | MathValue::Tuple(items) => items.clone(),
        MathValue::Vector(xs) => xs.iter().map(|x| MathValue::Num(*x)).collect(),
        other => vec![other.clone()],
    }
}

fn set_contains(set: &MathValue, x: &MathValue) -> bool {
    set_items(set).iter().any(|y| y.eq_val(x))
}

fn is_subset(a: &MathValue, b: &MathValue, proper: bool) -> bool {
    let (ai, bi) = (set_items(a), set_items(b));
    let subset = ai.iter().all(|x| bi.iter().any(|y| y.eq_val(x)));
    if proper {
        subset && ai.len() < bi.len()
    } else {
        subset
    }
}

enum SetJoin {
    Union,
    Inter,
    Diff,
}

fn set_op(a: &MathValue, b: &MathValue, join: SetJoin) -> R<MathValue> {
    let (ai, bi) = (set_items(a), set_items(b));
    let mut out: Vec<MathValue> = Vec::new();
    let push = |v: MathValue, out: &mut Vec<MathValue>| {
        if !out.iter().any(|x| x.eq_val(&v)) {
            out.push(v);
        }
    };
    match join {
        SetJoin::Union => {
            for v in ai.into_iter().chain(bi.into_iter()) {
                push(v, &mut out);
            }
        }
        SetJoin::Inter => {
            for v in ai {
                if bi.iter().any(|y| y.eq_val(&v)) {
                    push(v, &mut out);
                }
            }
        }
        SetJoin::Diff => {
            for v in ai {
                if !bi.iter().any(|y| y.eq_val(&v)) {
                    push(v, &mut out);
                }
            }
        }
    }
    Ok(MathValue::Set(out))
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
        Some(pp) => v.iter().map(|e| e.abs().powf(pp)).sum::<f64>().powf(1.0 / pp),
        None => v.iter().map(|e| e * e).sum::<f64>().sqrt(),
    }
}

fn binomial(n: i64, k: i64) -> i64 {
    if k < 0 || k > n {
        return 0;
    }
    let k = k.min(n - k);
    let mut num: i128 = 1;
    for i in 0..k {
        num = num * (n - i) as i128 / (i + 1) as i128;
    }
    num as i64
}

fn bin_sym(op: MathBin) -> &'static str {
    use MathBin::*;
    match op {
        Add => "+", Sub => "-", Mul => "*", Div => "/", Mod => "%", Pow => "^",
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
    v.as_vector().ok_or(MathError::ShapeError { expected: "numeric data".into(), got: v.type_name().into() })
}

fn mean(xs: &[f64]) -> f64 {
    if xs.is_empty() { 0.0 } else { xs.iter().sum::<f64>() / xs.len() as f64 }
}

fn variance(xs: &[f64]) -> f64 {
    if xs.is_empty() {
        return 0.0;
    }
    let m = mean(xs);
    xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / xs.len() as f64
}

fn covariance(xs: &[f64], ys: &[f64]) -> R<f64> {
    if xs.len() != ys.len() || xs.is_empty() {
        return Err(MathError::ShapeError { expected: "equal non-empty vectors".into(), got: "mismatch".into() });
    }
    let (mx, my) = (mean(xs), mean(ys));
    Ok(xs.iter().zip(ys).map(|(x, y)| (x - mx) * (y - my)).sum::<f64>() / xs.len() as f64)
}

fn correlation(xs: &[f64], ys: &[f64]) -> R<f64> {
    let c = covariance(xs, ys)?;
    let d = variance(xs).sqrt() * variance(ys).sqrt();
    Ok(if d == 0.0 { 0.0 } else { c / d })
}

fn entropy(p: &[f64]) -> R<f64> {
    if (p.iter().sum::<f64>() - 1.0).abs() > 1e-6 || p.iter().any(|&x| x < -1e-12) {
        return Err(MathError::DomainError { msg: "entropy expects a probability simplex".into() });
    }
    Ok(-p.iter().filter(|&&x| x > 0.0).map(|&x| x * x.ln()).sum::<f64>())
}

fn cross_entropy(p: &[f64], q: &[f64]) -> R<f64> {
    if p.len() != q.len() {
        return Err(MathError::ShapeError { expected: "equal-length distributions".into(), got: "mismatch".into() });
    }
    let mut acc = 0.0;
    for (pi, qi) in p.iter().zip(q) {
        if *pi > 0.0 {
            if *qi <= 0.0 {
                return Err(MathError::DomainError { msg: "cross-entropy: q=0 where p>0".into() });
            }
            acc -= pi * qi.ln();
        }
    }
    Ok(acc)
}

fn kl_divergence(p: &[f64], q: &[f64]) -> R<f64> {
    if p.len() != q.len() {
        return Err(MathError::ShapeError { expected: "equal-length distributions".into(), got: "mismatch".into() });
    }
    let mut acc = 0.0;
    for (pi, qi) in p.iter().zip(q) {
        if *pi > 0.0 {
            if *qi <= 0.0 {
                return Err(MathError::DomainError { msg: "KL: q=0 where p>0".into() });
            }
            acc += pi * (pi / qi).ln();
        }
    }
    Ok(acc)
}
