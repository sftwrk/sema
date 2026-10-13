//! Numeric solvers (LANGUAGE §5.28): every result is an `Approx` carrying its
//! method + convergence, so an approximation is never laundered as exact.
//! - Integral: adaptive Simpson (tol 1e-9).
//! - Limit: bounded multi-scale two-sided stabilization.
//! - Fix: fixed-point iteration.
//! - Opt: exhaustive over discrete domains (EXACT, not Approx); golden-section
//!   over an interval; gradient descent with backtracking over `Reals(n)`;
//!   constraints via an increasing quadratic penalty.

use sema_core::math_ast::*;

use std::rc::Rc;

use crate::eval::{EvalCtx, R};
use crate::value::{FuncVal, MathError, MathValue};

const INTEGRAL_TOLERANCE: f64 = 1e-9;
const INTEGRAL_INITIAL_PANELS: u32 = 64;
const MAX_INTEGRAL_DEPTH: u32 = 40;
const MAX_INTEGRAL_EVALUATIONS: u32 = 16_384;
const OPT_GRADIENT_TOLERANCE: f64 = 1e-9;
const OPT_STEP_TOLERANCE: f64 = 1e-12;
const OPT_OBJECTIVE_TOLERANCE: f64 = 1e-12;
const OPT_CONSTRAINT_TOLERANCE: f64 = 1e-8;
const OPT_CURVATURE_TOLERANCE: f64 = 1e-6;
const MAX_OPTIMIZATION_DIMENSION: usize = 256;
const MAX_CURVATURE_DIMENSION: usize = 16;

struct IntegralEstimate {
    value: f64,
    error: f64,
    converged: bool,
}

struct IntegralState {
    evaluations: u32,
    iterations: u32,
}

/// A callable reference used by `Fix`: a user equation or a builtin.
enum FnRef {
    User(Rc<FuncVal>),
    Builtin(String),
}

impl EvalCtx {
    // ---- integral ----------------------------------------------------

    pub(crate) fn eval_integral(
        &mut self,
        var: &str,
        lo: &MathExpr,
        hi: &MathExpr,
        body: &MathExpr,
    ) -> R<MathValue> {
        let a = self.scalar(lo)?;
        let b = self.scalar(hi)?;
        let mut state = IntegralState {
            evaluations: 0,
            iterations: 0,
        };
        let width = (b - a) / f64::from(INTEGRAL_INITIAL_PANELS);
        let mut seeds = Vec::with_capacity(INTEGRAL_INITIAL_PANELS as usize);
        for panel in 0..INTEGRAL_INITIAL_PANELS {
            let left = a + width * f64::from(panel);
            let right = if panel + 1 == INTEGRAL_INITIAL_PANELS {
                b
            } else {
                left + width
            };
            let middle = 0.5 * (left + right);
            let fl = self.fx(var, body, left)?;
            let fr = self.fx(var, body, right)?;
            let fm = self.fx(var, body, middle)?;
            state.evaluations += 3;
            let whole = (right - left) / 6.0 * (fl + 4.0 * fm + fr);
            seeds.push((left, right, fl, fr, fm, whole));
        }
        let mut estimate = IntegralEstimate {
            value: 0.0,
            error: 0.0,
            converged: true,
        };
        for (left, right, fl, fr, fm, whole) in seeds {
            let part = self.simpson(
                var,
                body,
                left,
                right,
                fl,
                fr,
                fm,
                whole,
                INTEGRAL_TOLERANCE / f64::from(INTEGRAL_INITIAL_PANELS),
                MAX_INTEGRAL_DEPTH,
                &mut state,
            )?;
            estimate.value += part.value;
            estimate.error += part.error;
            estimate.converged &= part.converged;
        }
        if !estimate.value.is_finite() {
            return Err(MathError::Diverged {
                residual: f64::INFINITY,
            });
        }
        let converged = estimate.converged && estimate.error <= INTEGRAL_TOLERANCE;
        Ok(approx(
            MathValue::Num(estimate.value),
            estimate.error,
            converged,
            "adaptive-simpson",
            state.iterations,
        ))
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
        state: &mut IntegralState,
    ) -> R<IntegralEstimate> {
        state.iterations += 1;
        if state.evaluations > MAX_INTEGRAL_EVALUATIONS.saturating_sub(2) {
            return Ok(IntegralEstimate {
                value: whole,
                error: f64::INFINITY,
                converged: false,
            });
        }
        let m = 0.5 * (a + b);
        let lm = 0.5 * (a + m);
        let rm = 0.5 * (m + b);
        let flm = self.fx(var, body, lm)?;
        let frm = self.fx(var, body, rm)?;
        state.evaluations += 2;
        let left = (m - a) / 6.0 * (fa + 4.0 * flm + fm);
        let right = (b - m) / 6.0 * (fm + 4.0 * frm + fb);
        let delta = left + right - whole;
        let error = delta.abs() / 15.0;
        let value = left + right + delta / 15.0;
        if error <= eps {
            return Ok(IntegralEstimate {
                value,
                error,
                converged: true,
            });
        }
        if depth == 0 {
            return Ok(IntegralEstimate {
                value,
                error,
                converged: false,
            });
        }
        let l = self.simpson(
            var,
            body,
            a,
            m,
            fa,
            fm,
            flm,
            left,
            eps / 2.0,
            depth - 1,
            state,
        )?;
        let r = self.simpson(
            var,
            body,
            m,
            b,
            fm,
            fb,
            frm,
            right,
            eps / 2.0,
            depth - 1,
            state,
        )?;
        Ok(IntegralEstimate {
            value: l.value + r.value,
            error: l.error + r.error,
            converged: l.converged && r.converged,
        })
    }

    // ---- limit -------------------------------------------------------

    pub(crate) fn eval_limit(&mut self, var: &str, to: &MathExpr, body: &MathExpr) -> R<MathValue> {
        let a = self.scalar(to)?;
        let mut previous = f64::NAN;
        let mut value = f64::NAN;
        let mut residual = f64::INFINITY;
        let mut stable_scales = 0;
        for scale in 1..=10 {
            let h = 10.0_f64.powi(-scale);
            let left = self.fx(var, body, a - h)?;
            let right = self.fx(var, body, a + h)?;
            if !left.is_finite() || !right.is_finite() {
                return Err(MathError::Diverged {
                    residual: f64::INFINITY,
                });
            }
            value = 0.5 * (left + right);
            residual = (right - left).abs();
            if previous.is_finite() {
                residual = residual.max((value - previous).abs());
            }
            let tolerance = 1e-7 * (1.0 + value.abs());
            stable_scales = if residual <= tolerance {
                stable_scales + 1
            } else {
                0
            };
            previous = value;
        }
        Ok(approx(
            MathValue::Num(value),
            residual,
            stable_scales >= 3,
            "multiscale-two-sided",
            20,
        ))
    }

    // ---- fixed point -------------------------------------------------

    pub(crate) fn kernel_fix(&mut self, args: &[MathExpr]) -> R<MathValue> {
        // The iterated map is a function reference: a user equation or a
        // builtin (e.g. `Fix(cos, 1.0)`).
        let fref: FnRef = match &args[0].kind {
            MathKind::Name(n) => match self.func(n) {
                Some(f) => FnRef::User(f),
                None => FnRef::Builtin(n.clone()),
            },
            _ => match self.eval(&args[0])? {
                MathValue::Func(f) => FnRef::User(f),
                _ => {
                    return Err(MathError::DomainError {
                        msg: "Fix expects a function as its first argument".into(),
                    })
                }
            },
        };
        let native = match &fref {
            FnRef::User(f) => self.native_callback(f)?,
            FnRef::Builtin(_) => None,
        };
        let mut x = self.eval(&args[1])?;
        let tol = 1e-12;
        let max = 10_000u32;
        let mut residual = f64::INFINITY;
        let mut iters = 0u32;
        while iters < max {
            iters += 1;
            let next = self.apply_ref(&fref, native.as_ref(), x.clone())?;
            if !math_value_is_finite(&next) {
                return Err(MathError::DomainError {
                    msg: "fixed-point iteration produced a non-finite value".into(),
                });
            }
            residual = fix_delta(&x, &next);
            if !residual.is_finite() {
                return Err(MathError::Diverged { residual });
            }
            x = next;
            if residual < tol {
                return Ok(approx(x, residual, true, "fixed-point", iters));
            }
        }
        Ok(approx(x, residual, false, "fixed-point", iters))
    }

    fn apply_ref(
        &mut self,
        fref: &FnRef,
        native: Option<&crate::native::NativeFn>,
        x: MathValue,
    ) -> R<MathValue> {
        match fref {
            FnRef::User(f) => self.apply_callback(f, native, vec![x]),
            FnRef::Builtin(name) => {
                let v = x.as_f64().ok_or(MathError::ShapeError {
                    expected: "scalar".into(),
                    got: x.type_name().into(),
                })?;
                let r = match name.as_str() {
                    "cos" => v.cos(),
                    "sin" => v.sin(),
                    "exp" => v.exp(),
                    "sqrt" => v.sqrt(),
                    "log" | "ln" => v.ln(),
                    "tan" => v.tan(),
                    _ => return Err(MathError::Undefined { name: name.clone() }),
                };
                if !r.is_finite() {
                    return Err(MathError::DomainError {
                        msg: format!("{name} produced a non-finite fixed-point iterate"),
                    });
                }
                Ok(MathValue::Num(r))
            }
        }
    }

    // ---- optimization ------------------------------------------------

    pub(crate) fn eval_opt(
        &mut self,
        op: OptKind,
        binder: Option<&Binder>,
        body: &MathExpr,
        constraints: &[MathExpr],
    ) -> R<MathValue> {
        let binder = binder.ok_or(MathError::DomainError {
            msg: "optimization needs a bound variable".into(),
        })?;
        // Continuous domains are recognized structurally (they don't evaluate
        // to a finite value set).
        match &binder.domain.kind {
            MathKind::Interval { lo, hi } => {
                let a = self.scalar(lo)?;
                let b = self.scalar(hi)?;
                self.opt_interval(op, &binder.var, body, constraints, a, b)
            }
            MathKind::Call { func, args } if is_reals(func) => {
                let n = if args.is_empty() {
                    1
                } else {
                    exact_dimension(&self.eval(&args[0])?).ok_or(MathError::DomainError {
                        msg: "optimization dimension must be an exact positive integer".into(),
                    })?
                };
                if n == 0 || n > MAX_OPTIMIZATION_DIMENSION {
                    return Err(MathError::DomainError {
                        msg: format!(
                            "optimization dimension must be in 1..={MAX_OPTIMIZATION_DIMENSION}"
                        ),
                    });
                }
                self.opt_reals(op, &binder.var, body, constraints, n)
            }
            _ => self.opt_discrete(op, binder, body, constraints),
        }
    }

    /// Exhaustive search over a finite domain. Integer objective ordering stays
    /// exact; floating objectives remain explicitly floating.
    fn opt_discrete(
        &mut self,
        op: OptKind,
        binder: &Binder,
        body: &MathExpr,
        constraints: &[MathExpr],
    ) -> R<MathValue> {
        let domain = self.eval_domain(&binder.domain)?;
        let want_max = matches!(op, OptKind::Max | OptKind::Argmax | OptKind::Sup);
        let mut best: Option<(MathValue, MathValue)> = None;
        for item in domain {
            let feasible = self.with_var(&binder.var, item.clone(), |c| c.feasible(constraints))?;
            if !feasible {
                continue;
            }
            let val = self.with_var(&binder.var, item.clone(), |c| c.eval(body))?;
            let better = match &best {
                None => true,
                Some((current, _)) => numeric_better(&val, current, want_max)?,
            };
            if better {
                best = Some((val, item));
            }
        }
        let (val, point) = best.ok_or(MathError::DomainError {
            msg: "no feasible point in domain".into(),
        })?;
        Ok(match op {
            OptKind::Argmin | OptKind::Argmax => point,
            _ => val,
        })
    }

    /// Golden-section search on [a, b] (unimodal assumption; documented).
    fn opt_interval(
        &mut self,
        op: OptKind,
        var: &str,
        body: &MathExpr,
        constraints: &[MathExpr],
        a: f64,
        b: f64,
    ) -> R<MathValue> {
        if matches!(op, OptKind::Sup | OptKind::Inf) {
            return Err(MathError::NotImplemented {
                atlas: "§5".into(),
                symbol: "sup/inf over a continuous interval".into(),
            });
        }
        if !a.is_finite() || !b.is_finite() || a > b {
            return Err(MathError::DomainError {
                msg: "optimization interval must have finite ordered bounds".into(),
            });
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
        let step_residual = (hi - lo).abs();
        let feasible = self.with_var(var, MathValue::Num(x), |c| c.feasible(constraints))?;
        let constraint_residual = self.with_var(var, MathValue::Num(x), |c| {
            c.constraint_residual(constraints)
        })?;
        let constraint_residual = feasibility_residual(constraint_residual, feasible);
        let probe = ((b - a).abs() * 1e-6).max(1e-8);
        let base = obj(self, x)?;
        let mut local_residual = 0.0_f64;
        for point in [(x - probe).max(a), (x + probe).min(b)] {
            if point != x {
                local_residual = local_residual.max((base - obj(self, point)?).max(0.0));
            }
        }
        let residual = step_residual.max(constraint_residual).max(local_residual);
        let fx = self.fx(var, body, x)?;
        let value = match op {
            OptKind::Argmin | OptKind::Argmax => MathValue::Num(x),
            _ => MathValue::Num(fx),
        };
        let converged = fx.is_finite()
            && step_residual <= 1e-9
            && feasible
            && constraint_residual <= OPT_CONSTRAINT_TOLERANCE
            && local_residual <= OPT_OBJECTIVE_TOLERANCE;
        Ok(approx(
            value,
            residual,
            converged,
            "golden-section-local",
            iters,
        ))
    }

    /// Gradient descent with backtracking line search from the zero vector over
    /// R^n; constraints folded in as an increasing quadratic penalty.
    fn opt_reals(
        &mut self,
        op: OptKind,
        var: &str,
        body: &MathExpr,
        constraints: &[MathExpr],
        n: usize,
    ) -> R<MathValue> {
        if matches!(op, OptKind::Sup | OptKind::Inf) {
            return Err(MathError::NotImplemented {
                atlas: "§5".into(),
                symbol: "sup/inf over R^n".into(),
            });
        }
        let want_max = matches!(op, OptKind::Max | OptKind::Argmax);
        let sign = if want_max { -1.0 } else { 1.0 };
        let mut x = vec![0.0; n];
        let mut penalty_w = 1.0;
        let mut iters = 0u32;
        let mut last_step = f64::INFINITY;
        let mut last_objective_delta = f64::INFINITY;
        for round in 0..8 {
            for _step in 0..500 {
                iters += 1;
                let g = self.penalized_grad(var, body, constraints, &x, sign, penalty_w)?;
                let gnorm: f64 = g.iter().map(|v| v * v).sum::<f64>().sqrt();
                if gnorm <= OPT_GRADIENT_TOLERANCE {
                    last_step = 0.0;
                    last_objective_delta = 0.0;
                    break;
                }
                // Backtracking line search.
                let f0 = self.penalized_obj(var, body, constraints, &x, sign, penalty_w)?;
                let mut lr = 1.0;
                loop {
                    let trial: Vec<f64> = x.iter().zip(&g).map(|(xi, gi)| xi - lr * gi).collect();
                    let f1 = self.penalized_obj(var, body, constraints, &trial, sign, penalty_w)?;
                    if f1 < f0 - 1e-4 * lr * gnorm * gnorm || lr < 1e-12 {
                        last_step = lr * gnorm;
                        last_objective_delta = (f0 - f1).abs();
                        x = trial;
                        break;
                    }
                    lr *= 0.5;
                }
            }
            if round < 7 {
                penalty_w *= 10.0;
            }
        }
        let raw = self.with_var(var, MathValue::Vector(x.clone()), |c| c.scalar(body))?;
        let final_gradient = self.penalized_grad(var, body, constraints, &x, sign, penalty_w)?;
        let gradient_residual = final_gradient.iter().map(|v| v * v).sum::<f64>().sqrt();
        let feasible = self.with_var(var, MathValue::Vector(x.clone()), |c| {
            c.feasible(constraints)
        })?;
        let constraint_residual = self.with_var(var, MathValue::Vector(x.clone()), |c| {
            c.constraint_residual(constraints)
        })?;
        let constraint_residual = feasibility_residual(constraint_residual, feasible);
        let curvature_residual =
            self.local_curvature_residual(var, body, constraints, &x, sign, penalty_w)?;
        let residual = gradient_residual
            .max(constraint_residual)
            .max(curvature_residual);
        let settled =
            last_step <= OPT_STEP_TOLERANCE || last_objective_delta <= OPT_OBJECTIVE_TOLERANCE;
        let converged = raw.is_finite()
            && gradient_residual <= OPT_GRADIENT_TOLERANCE
            && settled
            && feasible
            && constraint_residual <= OPT_CONSTRAINT_TOLERANCE
            && curvature_residual <= OPT_CURVATURE_TOLERANCE;
        let method = if converged {
            "grad-descent-local-gershgorin"
        } else if gradient_residual <= OPT_GRADIENT_TOLERANCE && settled {
            "stationary-unverified"
        } else {
            "grad-descent-incomplete"
        };
        Ok(match op {
            OptKind::Argmin | OptKind::Argmax => {
                approx(MathValue::Vector(x), residual, converged, method, iters)
            }
            _ => approx(MathValue::Num(raw), residual, converged, method, iters),
        })
    }

    fn local_curvature_residual(
        &mut self,
        var: &str,
        body: &MathExpr,
        constraints: &[MathExpr],
        x: &[f64],
        sign: f64,
        penalty_w: f64,
    ) -> R<f64> {
        if x.len() > MAX_CURVATURE_DIMENSION {
            return Ok(f64::INFINITY);
        }
        let base = self.penalized_obj(var, body, constraints, x, sign, penalty_w)?;
        let h = 1e-4 * (1.0 + x.iter().map(|value| value * value).sum::<f64>().sqrt());
        let mut hessian = vec![0.0; x.len() * x.len()];
        for i in 0..x.len() {
            let mut plus = x.to_vec();
            let mut minus = x.to_vec();
            plus[i] += h;
            minus[i] -= h;
            hessian[i * x.len() + i] =
                (self.penalized_obj(var, body, constraints, &plus, sign, penalty_w)? - 2.0 * base
                    + self.penalized_obj(var, body, constraints, &minus, sign, penalty_w)?)
                    / (h * h);
            for j in i + 1..x.len() {
                let mut pp = x.to_vec();
                let mut pm = x.to_vec();
                let mut mp = x.to_vec();
                let mut mm = x.to_vec();
                pp[i] += h;
                pp[j] += h;
                pm[i] += h;
                pm[j] -= h;
                mp[i] -= h;
                mp[j] += h;
                mm[i] -= h;
                mm[j] -= h;
                let mixed = (self.penalized_obj(var, body, constraints, &pp, sign, penalty_w)?
                    - self.penalized_obj(var, body, constraints, &pm, sign, penalty_w)?
                    - self.penalized_obj(var, body, constraints, &mp, sign, penalty_w)?
                    + self.penalized_obj(var, body, constraints, &mm, sign, penalty_w)?)
                    / (4.0 * h * h);
                hessian[i * x.len() + j] = mixed;
                hessian[j * x.len() + i] = mixed;
            }
        }
        let mut lower_bound = f64::INFINITY;
        for row in 0..x.len() {
            let diagonal = hessian[row * x.len() + row];
            let radius = (0..x.len())
                .filter(|column| *column != row)
                .map(|column| hessian[row * x.len() + column].abs())
                .sum::<f64>();
            if !diagonal.is_finite() || !radius.is_finite() {
                return Ok(f64::INFINITY);
            }
            lower_bound = lower_bound.min(diagonal - radius);
        }
        Ok((-lower_bound).max(0.0))
    }

    fn penalized_obj(
        &mut self,
        var: &str,
        body: &MathExpr,
        constraints: &[MathExpr],
        x: &[f64],
        sign: f64,
        w: f64,
    ) -> R<f64> {
        let f = self.with_var(var, MathValue::Vector(x.to_vec()), |c| c.scalar(body))?;
        let pen = self.with_var(var, MathValue::Vector(x.to_vec()), |c| {
            c.penalty_scaled(constraints, w)
        })?;
        Ok(sign * f + pen)
    }

    fn penalized_grad(
        &mut self,
        var: &str,
        body: &MathExpr,
        constraints: &[MathExpr],
        x: &[f64],
        sign: f64,
        w: f64,
    ) -> R<Vec<f64>> {
        let mut g = self.grad_vec_at(body, var, x)?;
        for gi in &mut g {
            *gi *= sign;
        }
        // Numerical gradient of the penalty term (constraints may be non-smooth).
        if !constraints.is_empty() {
            let h = 1e-6;
            let base = self.with_var(var, MathValue::Vector(x.to_vec()), |c| {
                c.penalty_scaled(constraints, w)
            })?;
            for i in 0..x.len() {
                let mut xp = x.to_vec();
                xp[i] += h;
                let fp = self.with_var(var, MathValue::Vector(xp), |c| {
                    c.penalty_scaled(constraints, w)
                })?;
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

    fn constraint_residual(&mut self, constraints: &[MathExpr]) -> R<f64> {
        let mut residual = 0.0_f64;
        for constraint in constraints {
            residual = residual.max(self.violation(constraint)?);
        }
        Ok(residual)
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
                    _ => {
                        if truthy_constraint(&self.eval(c)?) {
                            0.0
                        } else {
                            1.0
                        }
                    }
                });
            }
        }
        Ok(if truthy_constraint(&self.eval(c)?) {
            0.0
        } else {
            1.0
        })
    }
}

fn is_reals(func: &MathExpr) -> bool {
    matches!(&func.kind, MathKind::Name(n) if n == "Reals" || n == "R")
}

fn exact_dimension(value: &MathValue) -> Option<usize> {
    match value {
        MathValue::Int(value) => usize::try_from(*value).ok(),
        MathValue::Num(value)
            if value.is_finite()
                && value.fract() == 0.0
                && *value >= 0.0
                && *value <= usize::MAX as f64 =>
        {
            Some(*value as usize)
        }
        _ => None,
    }
}

fn numeric_better(candidate: &MathValue, current: &MathValue, want_max: bool) -> R<bool> {
    let ordering = match (candidate, current) {
        (MathValue::Int(candidate), MathValue::Int(current)) => candidate.cmp(current),
        _ => {
            let candidate = candidate.as_f64().ok_or(MathError::ShapeError {
                expected: "numeric optimization objective".into(),
                got: candidate.type_name().into(),
            })?;
            let current = current.as_f64().ok_or(MathError::ShapeError {
                expected: "numeric optimization objective".into(),
                got: current.type_name().into(),
            })?;
            if !candidate.is_finite() || !current.is_finite() {
                return Err(MathError::DomainError {
                    msg: "optimization objective must be finite".into(),
                });
            }
            candidate.total_cmp(&current)
        }
    };
    Ok(if want_max {
        ordering.is_gt()
    } else {
        ordering.is_lt()
    })
}

fn truthy_constraint(v: &MathValue) -> bool {
    match v {
        MathValue::Bool(b) => *b,
        other => other.as_f64().map(|x| x != 0.0).unwrap_or(false),
    }
}

fn feasibility_residual(residual: f64, feasible: bool) -> f64 {
    if !residual.is_finite() {
        f64::INFINITY
    } else if feasible || residual > 0.0 {
        residual
    } else {
        1.0
    }
}

fn approx(
    value: MathValue,
    residual: f64,
    converged: bool,
    method: &str,
    iterations: u32,
) -> MathValue {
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
        (Some(x), Some(y)) if x.len() == y.len() => x
            .iter()
            .zip(&y)
            .map(|(p, q)| (p - q).powi(2))
            .sum::<f64>()
            .sqrt(),
        _ => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs(),
            _ => f64::INFINITY,
        },
    }
}

fn math_value_is_finite(value: &MathValue) -> bool {
    match value {
        MathValue::Int(_) | MathValue::Bool(_) | MathValue::Truth(_) => true,
        // Exact rationals have no non-finite representation.
        MathValue::Exact(_) => true,
        MathValue::Num(value) => value.is_finite(),
        MathValue::Vector(values) => values.iter().all(|value| value.is_finite()),
        MathValue::Matrix { data, .. } => data.iter().all(|value| value.is_finite()),
        // Complex components and CSR values are finite by construction.
        MathValue::Complex(_) | MathValue::ComplexVector(_) | MathValue::ComplexMatrix { .. } => {
            true
        }
        MathValue::SparseMatrix(_) => true,
        MathValue::Set(values) | MathValue::List(values) | MathValue::Tuple(values) => {
            values.iter().all(math_value_is_finite)
        }
        MathValue::Approx {
            value, residual, ..
        } => residual.is_finite() && math_value_is_finite(value),
        MathValue::Sym(_)
        | MathValue::Proof(_)
        | MathValue::Func(_)
        | MathValue::LinearProgram(_)
        | MathValue::OptimizationProgram(_) => false,
    }
}
