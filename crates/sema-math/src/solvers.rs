//! Numeric solvers (LANGUAGE §5.28): every result is an `Approx` carrying its
//! method + convergence, so an approximation is never laundered as exact.
//! - Integral: adaptive Simpson (tol 1e-9).
//! - Limit: two-sided evaluation with a residual gate.
//! - Fix: fixed-point iteration.
//! - Opt: exhaustive over discrete domains (EXACT, not Approx); golden-section
//!   over an interval; gradient descent with backtracking over `Reals(n)`;
//!   constraints via an increasing quadratic penalty.

use sema_core::math_ast::*;

use std::rc::Rc;

use crate::eval::{EvalCtx, R};
use crate::value::{FuncVal, MathError, MathValue};

/// A callable reference used by `Fix`: a user equation or a builtin.
enum FnRef {
    User(Rc<FuncVal>),
    Builtin(String),
}

impl EvalCtx {
    // ---- integral ----------------------------------------------------

    pub(crate) fn eval_integral(&mut self, var: &str, lo: &MathExpr, hi: &MathExpr, body: &MathExpr) -> R<MathValue> {
        let a = self.scalar(lo)?;
        let b = self.scalar(hi)?;
        let fa = self.fx(var, body, a)?;
        let fb = self.fx(var, body, b)?;
        let m = 0.5 * (a + b);
        let fm = self.fx(var, body, m)?;
        let whole = (b - a) / 6.0 * (fa + 4.0 * fm + fb);
        let mut iters = 0u32;
        let val = self.simpson(var, body, a, b, fa, fb, fm, whole, 1e-9, 40, &mut iters)?;
        if !val.is_finite() {
            return Err(MathError::Diverged { residual: f64::INFINITY });
        }
        Ok(approx(MathValue::Num(val), 1e-9, true, "adaptive-simpson", iters))
    }

    fn fx(&mut self, var: &str, body: &MathExpr, x: f64) -> R<f64> {
        self.with_var(var, MathValue::Num(x), |c| c.scalar(body))
    }

    #[allow(clippy::too_many_arguments)]
    fn simpson(
        &mut self,
        var: &str,
        body: &MathExpr,
        a: f64,
        b: f64,
        fa: f64,
        fb: f64,
        fm: f64,
        whole: f64,
        eps: f64,
        depth: u32,
        iters: &mut u32,
    ) -> R<f64> {
        *iters += 1;
        let m = 0.5 * (a + b);
        let lm = 0.5 * (a + m);
        let rm = 0.5 * (m + b);
        let flm = self.fx(var, body, lm)?;
        let frm = self.fx(var, body, rm)?;
        let left = (m - a) / 6.0 * (fa + 4.0 * flm + fm);
        let right = (b - m) / 6.0 * (fm + 4.0 * frm + fb);
        if depth == 0 || (left + right - whole).abs() <= 15.0 * eps {
            return Ok(left + right + (left + right - whole) / 15.0);
        }
        let l = self.simpson(var, body, a, m, fa, fm, flm, left, eps / 2.0, depth - 1, iters)?;
        let r = self.simpson(var, body, m, b, fm, fb, frm, right, eps / 2.0, depth - 1, iters)?;
        Ok(l + r)
    }

    // ---- limit -------------------------------------------------------

    pub(crate) fn eval_limit(&mut self, var: &str, to: &MathExpr, body: &MathExpr) -> R<MathValue> {
        let a = self.scalar(to)?;
        let h = 1e-5;
        let fl = self.fx(var, body, a - h)?;
        let fr = self.fx(var, body, a + h)?;
        if !fl.is_finite() || !fr.is_finite() {
            return Err(MathError::Diverged { residual: f64::INFINITY });
        }
        let residual = (fr - fl).abs();
        let value = 0.5 * (fl + fr);
        let converged = residual < 1e-3;
        if !converged && residual > 1.0 {
            return Err(MathError::Diverged { residual });
        }
        Ok(approx(MathValue::Num(value), residual, converged, "two-sided", 2))
    }

    // ---- fixed point -------------------------------------------------

    pub(crate) fn kernel_fix(&mut self, args: &[MathExpr]) -> R<MathValue> {
        // The iterated map is a function reference: a user equation or a
        // builtin (e.g. `Fix(cos, 1.0)`).
        let fref: FnRef = match &args[0].kind {
            MathKind::Name(n) if self.funcs.contains_key(n) => FnRef::User(self.funcs.get(n).unwrap().clone()),
            MathKind::Name(n) => FnRef::Builtin(n.clone()),
            _ => match self.eval(&args[0])? {
                MathValue::Func(f) => FnRef::User(f),
                _ => return Err(MathError::DomainError { msg: "Fix expects a function as its first argument".into() }),
            },
        };
        let mut x = self.eval(&args[1])?;
        let tol = 1e-12;
        let max = 10_000u32;
        let mut residual = f64::INFINITY;
        let mut iters = 0u32;
        while iters < max {
            iters += 1;
            let next = self.apply_ref(&fref, x.clone())?;
            residual = fix_delta(&x, &next);
            x = next;
            if residual < tol {
                return Ok(approx(x, residual, true, "fixed-point", iters));
            }
        }
        Ok(approx(x, residual, false, "fixed-point", iters))
    }

    fn apply_ref(&mut self, fref: &FnRef, x: MathValue) -> R<MathValue> {
        match fref {
            FnRef::User(f) => self.apply(f, vec![x]),
            FnRef::Builtin(name) => {
                let v = x.as_f64().ok_or(MathError::ShapeError { expected: "scalar".into(), got: x.type_name().into() })?;
                let r = match name.as_str() {
                    "cos" => v.cos(),
                    "sin" => v.sin(),
                    "exp" => v.exp(),
                    "sqrt" => v.sqrt(),
                    "log" | "ln" => v.ln(),
                    "tan" => v.tan(),
                    _ => return Err(MathError::Undefined { name: name.clone() }),
                };
                Ok(MathValue::Num(r))
            }
        }
    }

    // ---- optimization ------------------------------------------------

    pub(crate) fn eval_opt(&mut self, op: OptKind, binder: Option<&Binder>, body: &MathExpr, constraints: &[MathExpr]) -> R<MathValue> {
        let binder = binder.ok_or(MathError::DomainError { msg: "optimization needs a bound variable".into() })?;
        // Continuous domains are recognized structurally (they don't evaluate
        // to a finite value set).
        match &binder.domain.kind {
            MathKind::Interval { lo, hi } => {
                let a = self.scalar(lo)?;
                let b = self.scalar(hi)?;
                self.opt_interval(op, &binder.var, body, constraints, a, b)
            }
            MathKind::Call { func, args } if is_reals(func) => {
                let n = if args.is_empty() { 1 } else { self.eval(&args[0])?.as_f64().unwrap_or(1.0) as usize };
                self.opt_reals(op, &binder.var, body, constraints, n)
            }
            _ => self.opt_discrete(op, binder, body, constraints),
        }
    }

    /// Exhaustive exact search over a finite domain.
    fn opt_discrete(&mut self, op: OptKind, binder: &Binder, body: &MathExpr, constraints: &[MathExpr]) -> R<MathValue> {
        let domain = self.eval_domain(&binder.domain)?;
        let want_max = matches!(op, OptKind::Max | OptKind::Argmax | OptKind::Sup);
        let mut best: Option<(f64, MathValue)> = None;
        for item in domain {
            let feasible = self.with_var(&binder.var, item.clone(), |c| c.feasible(constraints))?;
            if !feasible {
                continue;
            }
            let val = self.with_var(&binder.var, item.clone(), |c| c.scalar(body))?;
            let better = match &best {
                None => true,
                Some((b, _)) => if want_max { val > *b } else { val < *b },
            };
            if better {
                best = Some((val, item));
            }
        }
        let (val, point) = best.ok_or(MathError::DomainError { msg: "no feasible point in domain".into() })?;
        Ok(match op {
            OptKind::Argmin | OptKind::Argmax => point,
            _ => MathValue::Num(val),
        })
    }

    /// Golden-section search on [a, b] (unimodal assumption; documented).
    fn opt_interval(&mut self, op: OptKind, var: &str, body: &MathExpr, constraints: &[MathExpr], a: f64, b: f64) -> R<MathValue> {
        if matches!(op, OptKind::Sup | OptKind::Inf) {
            return Err(MathError::NotImplemented { atlas: "§5".into(), symbol: "sup/inf over a continuous interval".into() });
        }
        let want_max = matches!(op, OptKind::Max | OptKind::Argmax);
        let gr = (5.0_f64.sqrt() - 1.0) / 2.0;
        let (mut lo, mut hi) = (a, b);
        let mut c = hi - gr * (hi - lo);
        let mut d = lo + gr * (hi - lo);
        let obj = |c: &mut Self, x: f64| -> R<f64> {
            let pen = c.with_var(var, MathValue::Num(x), |c| c.penalty(constraints))?;
            let f = c.fx(var, body, x)?;
            Ok(if want_max { -(f) } else { f } + pen)
        };
        let mut iters = 0u32;
        while (hi - lo).abs() > 1e-9 && iters < 500 {
            iters += 1;
            if obj(self, c)? < obj(self, d)? {
                hi = d;
            } else {
                lo = c;
            }
            c = hi - gr * (hi - lo);
            d = lo + gr * (hi - lo);
        }
        let x = 0.5 * (lo + hi);
        let residual = (hi - lo).abs();
        let fx = self.fx(var, body, x)?;
        let value = match op {
            OptKind::Argmin | OptKind::Argmax => MathValue::Num(x),
            _ => MathValue::Num(fx),
        };
        Ok(approx(value, residual, residual < 1e-6, "golden-section", iters))
    }

    /// Gradient descent with backtracking line search from the zero vector over
    /// R^n; constraints folded in as an increasing quadratic penalty.
    fn opt_reals(&mut self, op: OptKind, var: &str, body: &MathExpr, constraints: &[MathExpr], n: usize) -> R<MathValue> {
        if matches!(op, OptKind::Sup | OptKind::Inf) {
            return Err(MathError::NotImplemented { atlas: "§5".into(), symbol: "sup/inf over R^n".into() });
        }
        let want_max = matches!(op, OptKind::Max | OptKind::Argmax);
        let sign = if want_max { -1.0 } else { 1.0 };
        let mut x = vec![0.0; n];
        let mut penalty_w = 1.0;
        let mut iters = 0u32;
        let mut last_obj = f64::INFINITY;
        for _round in 0..8 {
            for _step in 0..500 {
                iters += 1;
                let g = self.penalized_grad(var, body, constraints, &x, sign, penalty_w)?;
                let gnorm: f64 = g.iter().map(|v| v * v).sum::<f64>().sqrt();
                if gnorm < 1e-9 {
                    break;
                }
                // Backtracking line search.
                let f0 = self.penalized_obj(var, body, constraints, &x, sign, penalty_w)?;
                let mut lr = 1.0;
                loop {
                    let trial: Vec<f64> = x.iter().zip(&g).map(|(xi, gi)| xi - lr * gi).collect();
                    let f1 = self.penalized_obj(var, body, constraints, &trial, sign, penalty_w)?;
                    if f1 < f0 - 1e-4 * lr * gnorm * gnorm || lr < 1e-12 {
                        x = trial;
                        last_obj = f1;
                        break;
                    }
                    lr *= 0.5;
                }
            }
            penalty_w *= 10.0;
        }
        let raw = self.with_var(var, MathValue::Vector(x.clone()), |c| c.scalar(body))?;
        let converged = last_obj.is_finite();
        Ok(match op {
            OptKind::Argmin | OptKind::Argmax => approx(MathValue::Vector(x), 0.0, converged, "grad-descent", iters),
            _ => approx(MathValue::Num(raw), 0.0, converged, "grad-descent", iters),
        })
    }

    fn penalized_obj(&mut self, var: &str, body: &MathExpr, constraints: &[MathExpr], x: &[f64], sign: f64, w: f64) -> R<f64> {
        let f = self.with_var(var, MathValue::Vector(x.to_vec()), |c| c.scalar(body))?;
        let pen = self.with_var(var, MathValue::Vector(x.to_vec()), |c| c.penalty_scaled(constraints, w))?;
        Ok(sign * f + pen)
    }

    fn penalized_grad(&mut self, var: &str, body: &MathExpr, constraints: &[MathExpr], x: &[f64], sign: f64, w: f64) -> R<Vec<f64>> {
        let mut g = self.grad_vec_at(body, var, x)?;
        for gi in &mut g {
            *gi *= sign;
        }
        // Numerical gradient of the penalty term (constraints may be non-smooth).
        if !constraints.is_empty() {
            let h = 1e-6;
            let base = self.with_var(var, MathValue::Vector(x.to_vec()), |c| c.penalty_scaled(constraints, w))?;
            for i in 0..x.len() {
                let mut xp = x.to_vec();
                xp[i] += h;
                let fp = self.with_var(var, MathValue::Vector(xp), |c| c.penalty_scaled(constraints, w))?;
                g[i] += (fp - base) / h;
            }
        }
        Ok(g)
    }

    // ---- constraint helpers ------------------------------------------

    /// All constraints satisfied (equality within tol, inequality g<=0)?
    fn feasible(&mut self, constraints: &[MathExpr]) -> R<bool> {
        for c in constraints {
            if !truthy_constraint(&self.eval(c)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn penalty(&mut self, constraints: &[MathExpr]) -> R<f64> {
        self.penalty_scaled(constraints, 1e3)
    }

    /// Quadratic penalty: sum of violation² scaled by w. A constraint expression
    /// is either a comparison (g<=0 / h==0) or a bare boolean predicate.
    fn penalty_scaled(&mut self, constraints: &[MathExpr], w: f64) -> R<f64> {
        let mut acc = 0.0;
        for c in constraints {
            acc += w * self.violation(c)?.powi(2);
        }
        Ok(acc)
    }

    fn violation(&mut self, c: &MathExpr) -> R<f64> {
        if let MathKind::Binary { op, left, right } = &c.kind {
            let l = self.scalar(left).ok();
            let r = self.scalar(right).ok();
            if let (Some(l), Some(r)) = (l, r) {
                return Ok(match op {
                    MathBin::Le | MathBin::Lt => (l - r).max(0.0),
                    MathBin::Ge | MathBin::Gt => (r - l).max(0.0),
                    MathBin::Eq => (l - r).abs(),
                    _ => if truthy_constraint(&self.eval(c)?) { 0.0 } else { 1.0 },
                });
            }
        }
        Ok(if truthy_constraint(&self.eval(c)?) { 0.0 } else { 1.0 })
    }
}

fn is_reals(func: &MathExpr) -> bool {
    matches!(&func.kind, MathKind::Name(n) if n == "Reals" || n == "R")
}

fn truthy_constraint(v: &MathValue) -> bool {
    match v {
        MathValue::Bool(b) => *b,
        other => other.as_f64().map(|x| x != 0.0).unwrap_or(false),
    }
}

fn approx(value: MathValue, residual: f64, converged: bool, method: &str, iterations: u32) -> MathValue {
    MathValue::Approx {
        value: Box::new(value),
        residual,
        converged,
        method: method.to_string(),
        iterations,
    }
}

fn fix_delta(a: &MathValue, b: &MathValue) -> f64 {
    match (a.as_vector(), b.as_vector()) {
        (Some(x), Some(y)) if x.len() == y.len() => {
            x.iter().zip(&y).map(|(p, q)| (p - q).powi(2)).sum::<f64>().sqrt()
        }
        _ => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs(),
            _ => f64::INFINITY,
        },
    }
}
