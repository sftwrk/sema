//! Bounded explicit, stiff, and residual-form differential-equation solvers.
//!
//! Every adaptive path has explicit state, step, callback-evaluation, and
//! nonlinear-iteration ceilings. Failure to converge is typed, never silently
//! relabeled as a scientific result.

use std::fmt;
use std::rc::Rc;

use num_traits::ToPrimitive;
use sema_core::math_ast::{MathExpr, MathKind};

use crate::eval::{EvalCtx, R};
use crate::native::{LaneParam, NativeCallable, ResultShape};
use crate::value::{FuncVal, MathError, MathValue};

const MAX_ODE_DIMENSION: usize = 256;
const MAX_ODE_STEPS: u32 = 1_000_000;
const MAX_ODE_PARAMETERS: usize = 64;

const MAX_IMPLICIT_DIMENSION: usize = 32;
const MAX_ODE_EVALUATIONS: usize = 32_000_000;
const MAX_NEWTON_ITERATIONS: usize = 12;
const MAX_LINE_SEARCH_STEPS: usize = 8;
#[derive(Debug, Clone, PartialEq)]
pub enum NumericsError {
    Domain { msg: String },
    Resource { msg: String },
}

impl fmt::Display for NumericsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Domain { msg } => write!(f, "DomainError: {msg}"),
            Self::Resource { msg } => write!(f, "ResourceLimit: {msg}"),
        }
    }
}

impl std::error::Error for NumericsError {}

#[derive(Debug, Clone, PartialEq)]
pub struct OdeSolution {
    pub y: Vec<f64>,
    pub steps_accepted: u32,
    pub steps_rejected: u32,
    /// Largest normalized local error among accepted steps.
    pub max_error_estimate: f64,
}

impl EvalCtx {
    /// Equation surface: `ode(f, t0, y0, t1, rtol, atol, max_steps, params, method)`.
    ///
    /// Parameter items are appended to callback arguments after `(t, y)`;
    /// the replaceable numerical method is deliberately the final argument.
    pub(crate) fn kernel_ode(&mut self, args: &[MathExpr]) -> R<MathValue> {
        if args.len() != 9 {
            return Err(MathError::ShapeError {
                expected:
                    "9 arguments for ode(f, t0, y0, t1, rtol, atol, max_steps, params, method)"
                        .into(),
                got: format!("{} arguments", args.len()),
            });
        }
        let method = match &args[8].kind {
            MathKind::Str(method) => method.as_str(),
            _ => {
                return Err(MathError::ShapeError {
                    expected: "a literal ODE method id as the final argument".into(),
                    got: "non-literal method".into(),
                });
            }
        };
        if !matches!(method, "rk45" | "backward_euler") {
            return Err(MathError::DomainError {
                msg: format!(
                    "unsupported ODE method `{method}`; supported methods: `rk45`, `backward_euler`"
                ),
            });
        }

        let callback = ode_callback(self, &args[0])?;
        let parameters = ode_parameters(self.eval(&args[7])?)?;
        let callback_arity = 2 + parameters.len();
        if callback.params.len() != callback_arity {
            return Err(MathError::ShapeError {
                expected: format!(
                    "an ODE callback with exactly {callback_arity} arguments (t, y, then {} parameter(s))",
                    parameters.len()
                ),
                got: format!("{} callback arguments", callback.params.len()),
            });
        }
        let t0 = ode_scalar(self.eval(&args[1])?, "t0")?;
        let y0 = ode_vector(self.eval(&args[2])?, "initial state")?;
        let t1 = ode_scalar(self.eval(&args[3])?, "t1")?;
        let rtol = ode_scalar(self.eval(&args[4])?, "rtol")?;
        let atol = ode_scalar(self.eval(&args[5])?, "atol")?;
        let max_steps_value = self.eval(&args[6])?;
        let max_steps = integer_steps(&max_steps_value).ok_or_else(|| MathError::ShapeError {
            expected: "max_steps as an exact integer in the supported u32 range".into(),
            got: max_steps_value.type_name().into(),
        })?;

        // A kernel-able f64-lane right-hand side runs natively; the result is
        // bit-identical to interpreting it (crate::native), so this is purely
        // a speed-up. Anything that does not fit the `(t, y, p...)` layout
        // goes through `apply_callback`, which applies the same rule per call.
        let native = self.native_callback(&callback)?;
        let mut lanes = vec![LaneParam::Scalar, LaneParam::Vector];
        lanes.resize(callback_arity, LaneParam::Scalar);
        let direct = native
            .clone()
            .filter(|kernel| direct_vector_kernel(&callback, kernel.as_ref(), &lanes));
        let mut scalars = Vec::with_capacity(1 + parameters.len());
        let mut callback_error = None;
        let mut derivative = |t: f64, y: &[f64]| {
            if let Some(kernel) = &direct {
                if y.len() >= kernel.min_vector_lens()[0] {
                    scalars.clear();
                    scalars.push(t);
                    scalars.extend_from_slice(&parameters);
                    let mut out = vec![0.0; kernel.result_shape().len()];
                    kernel.call(&scalars, &[y], &mut out);
                    return Ok(out);
                }
            }
            let mut callback_args = Vec::with_capacity(callback_arity);
            callback_args.push(MathValue::Num(t));
            callback_args.push(MathValue::Vector(y.to_vec()));
            callback_args.extend(parameters.iter().copied().map(MathValue::Num));
            let value = match self.apply_callback(&callback, native.as_ref(), callback_args) {
                Ok(value) => value,
                Err(error) => {
                    callback_error = Some(error);
                    return Err(NumericsError::Domain {
                        msg: "ODE callback failed".into(),
                    });
                }
            };
            match ode_vector(value, "callback derivative") {
                Ok(vector) => Ok(vector),
                Err(error) => {
                    callback_error = Some(error);
                    Err(NumericsError::Domain {
                        msg: "ODE callback returned an invalid derivative".into(),
                    })
                }
            }
        };
        let solution = match method {
            "rk45" => ode_rk45(&mut derivative, t0, &y0, t1, rtol, atol, max_steps),
            "backward_euler" => {
                ode_backward_euler(&mut derivative, t0, &y0, t1, rtol, atol, max_steps)
            }
            _ => unreachable!("method was validated"),
        };
        if let Some(error) = callback_error {
            return Err(error);
        }
        let solution = solution.map_err(math_error)?;
        let iterations = solution.steps_accepted + solution.steps_rejected;
        let method = match method {
            "rk45" => "ode:rk45:dormand-prince-5(4)",
            "backward_euler" => "ode:backward-euler:step-doubling",
            _ => unreachable!("method was validated"),
        };
        Ok(MathValue::Tuple(vec![
            MathValue::Approx {
                value: Box::new(MathValue::Vector(solution.y)),
                residual: solution.max_error_estimate,
                converged: true,
                method: method.into(),
                iterations,
            },
            MathValue::Int(i64::from(solution.steps_accepted)),
            MathValue::Int(i64::from(solution.steps_rejected)),
        ]))
    }

    /// Residual-form index-1 DAE surface:
    /// `dae(residual, t0, y0, ydot0, t1, rtol, atol, max_steps, params, method)`.
    pub(crate) fn kernel_dae(&mut self, args: &[MathExpr]) -> R<MathValue> {
        if args.len() != 10 {
            return Err(MathError::ShapeError {
                expected: "10 arguments for dae(residual, t0, y0, ydot0, t1, rtol, atol, max_steps, params, method)".into(),
                got: format!("{} arguments", args.len()),
            });
        }
        let method = match &args[9].kind {
            MathKind::Str(method) => method.as_str(),
            _ => {
                return Err(MathError::ShapeError {
                    expected: "a literal DAE method id as the final argument".into(),
                    got: "non-literal method".into(),
                });
            }
        };
        if method != "backward_euler" {
            return Err(MathError::DomainError {
                msg: format!(
                    "unsupported DAE method `{method}`; supported methods: `backward_euler`"
                ),
            });
        }
        let callback = ode_callback(self, &args[0])?;
        let parameters = ode_parameters(self.eval(&args[8])?)?;
        let callback_arity = 3 + parameters.len();
        if callback.params.len() != callback_arity {
            return Err(MathError::ShapeError {
                expected: format!(
                    "a DAE residual callback with exactly {callback_arity} arguments (t, y, ydot, then {} parameter(s))",
                    parameters.len()
                ),
                got: format!("{} callback arguments", callback.params.len()),
            });
        }
        let t0 = ode_scalar(self.eval(&args[1])?, "t0")?;
        let y0 = ode_vector(self.eval(&args[2])?, "initial state")?;
        let ydot0 = ode_vector(self.eval(&args[3])?, "initial derivative")?;
        let t1 = ode_scalar(self.eval(&args[4])?, "t1")?;
        let rtol = ode_scalar(self.eval(&args[5])?, "rtol")?;
        let atol = ode_scalar(self.eval(&args[6])?, "atol")?;
        let max_steps_value = self.eval(&args[7])?;
        let max_steps = integer_steps(&max_steps_value).ok_or_else(|| MathError::ShapeError {
            expected: "max_steps as an exact integer in the supported u32 range".into(),
            got: max_steps_value.type_name().into(),
        })?;
        let native = self.native_callback(&callback)?;
        let mut lanes = vec![LaneParam::Scalar, LaneParam::Vector, LaneParam::Vector];
        lanes.resize(callback_arity, LaneParam::Scalar);
        let direct = native
            .clone()
            .filter(|kernel| direct_vector_kernel(&callback, kernel.as_ref(), &lanes));
        let mut scalars = Vec::with_capacity(1 + parameters.len());
        let mut callback_error = None;
        let solution = dae_backward_euler(
            |t, y, ydot| {
                if let Some(kernel) = &direct {
                    let need = kernel.min_vector_lens();
                    if y.len() >= need[0] && ydot.len() >= need[1] {
                        scalars.clear();
                        scalars.push(t);
                        scalars.extend_from_slice(&parameters);
                        let mut out = vec![0.0; kernel.result_shape().len()];
                        kernel.call(&scalars, &[y, ydot], &mut out);
                        return Ok(out);
                    }
                }
                let mut callback_args = Vec::with_capacity(callback_arity);
                callback_args.push(MathValue::Num(t));
                callback_args.push(MathValue::Vector(y.to_vec()));
                callback_args.push(MathValue::Vector(ydot.to_vec()));
                callback_args.extend(parameters.iter().copied().map(MathValue::Num));
                let value = match self.apply_callback(&callback, native.as_ref(), callback_args) {
                    Ok(value) => value,
                    Err(error) => {
                        callback_error = Some(error);
                        return Err(NumericsError::Domain {
                            msg: "DAE residual callback failed".into(),
                        });
                    }
                };
                match ode_vector(value, "callback residual") {
                    Ok(vector) => Ok(vector),
                    Err(error) => {
                        callback_error = Some(error);
                        Err(NumericsError::Domain {
                            msg: "DAE callback returned an invalid residual".into(),
                        })
                    }
                }
            },
            t0,
            &y0,
            &ydot0,
            t1,
            rtol,
            atol,
            max_steps,
        );
        if let Some(error) = callback_error {
            return Err(error);
        }
        let solution = solution.map_err(math_error)?;
        let iterations = solution.steps_accepted + solution.steps_rejected;
        Ok(MathValue::Tuple(vec![
            MathValue::Approx {
                value: Box::new(MathValue::Vector(solution.y)),
                residual: solution.max_error_estimate,
                converged: true,
                method: "dae:backward-euler:residual-step-doubling".into(),
                iterations,
            },
            MathValue::Int(i64::from(solution.steps_accepted)),
            MathValue::Int(i64::from(solution.steps_rejected)),
        ]))
    }
}

/// `max_steps`: an exact integer, or an integral `f64` (the form a literal
/// takes inside an f64-lane equation), within `u32`.
fn integer_steps(value: &MathValue) -> Option<u32> {
    if let MathValue::Num(x) = value {
        return (x.fract() == 0.0 && *x >= 0.0 && *x <= f64::from(u32::MAX)).then_some(*x as u32);
    }
    value
        .exact_rational()
        .filter(|value| value.is_integer())
        .and_then(|value| value.to_u32())
}

/// Whether a native callback can be called directly with `(scalars,
/// vectors)` slices and its result read as a dense real vector without
/// rebuilding the interpreter value: the lane layout matches, the result is a
/// list/vector, and the return annotation cannot change the numbers.
fn direct_vector_kernel(f: &FuncVal, kernel: &dyn NativeCallable, lanes: &[LaneParam]) -> bool {
    kernel.params() == lanes
        && crate::native::plain_vector_result(f)
        && matches!(
            kernel.result_shape(),
            ResultShape::List(_) | ResultShape::Vector(_)
        )
}

fn ode_callback(context: &mut EvalCtx, expression: &MathExpr) -> R<Rc<FuncVal>> {
    match &expression.kind {
        MathKind::Name(name) => context.func(name),
        _ => match context.eval(expression)? {
            MathValue::Func(callback) => Some(callback),
            _ => None,
        },
    }
    .ok_or_else(|| MathError::ShapeError {
        expected: "a registered equation callback f(t, y, parameters...)".into(),
        got: "non-callable".into(),
    })
}

fn ode_scalar(value: MathValue, name: &str) -> R<f64> {
    match value {
        MathValue::Int(value) => Ok(value as f64),
        MathValue::Exact(value) => Ok(crate::symbolic::rational_to_f64(&value)),
        MathValue::Num(value) => Ok(value),
        other => Err(MathError::ShapeError {
            expected: format!("{name} as a real scalar"),
            got: other.type_name().into(),
        }),
    }
}

fn ode_vector(value: MathValue, name: &str) -> R<Vec<f64>> {
    match value {
        MathValue::Vector(values) => Ok(values),
        MathValue::List(values) | MathValue::Tuple(values) => values
            .into_iter()
            .enumerate()
            .map(|(index, value)| ode_scalar(value, &format!("{name}[{index}]")))
            .collect(),
        other => Err(MathError::ShapeError {
            expected: format!("{name} as a dense real vector"),
            got: other.type_name().into(),
        }),
    }
}

fn ode_parameters(value: MathValue) -> R<Vec<f64>> {
    let parameters = ode_vector(value, "ODE parameters")?;
    if parameters.len() > MAX_ODE_PARAMETERS {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "ODE parameter count {} exceeds the supported maximum {MAX_ODE_PARAMETERS}",
                parameters.len()
            ),
        });
    }
    if parameters.iter().any(|parameter| !parameter.is_finite()) {
        return Err(MathError::DomainError {
            msg: "ODE parameters must be finite real scalars".into(),
        });
    }
    Ok(parameters)
}

fn math_error(error: NumericsError) -> MathError {
    match error {
        NumericsError::Domain { msg } => MathError::DomainError { msg },
        NumericsError::Resource { msg } => MathError::ResourceLimit { msg },
    }
}

/// Integrate `y' = f(t, y)` from `t0` to `t1` with adaptive RK45.
pub fn ode_rk45<F>(
    mut f: F,
    t0: f64,
    y0: &[f64],
    t1: f64,
    rtol: f64,
    atol: f64,
    max_steps: u32,
) -> Result<OdeSolution, NumericsError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    validate_inputs("rk45", MAX_ODE_DIMENSION, t0, y0, t1, rtol, atol, max_steps)?;
    if t0 == t1 {
        return Ok(OdeSolution {
            y: y0.to_vec(),
            steps_accepted: 0,
            steps_rejected: 0,
            max_error_estimate: 0.0,
        });
    }
    let direction = (t1 - t0).signum();
    let span = (t1 - t0).abs();
    let mut t = t0;
    let mut y = y0.to_vec();
    let mut h = direction * (span / 100.0).max(16.0 * f64::EPSILON * t0.abs().max(span));
    let mut accepted = 0;
    let mut rejected = 0;
    let mut max_error: f64 = 0.0;

    while direction * (t1 - t) > 0.0 {
        if accepted + rejected >= max_steps {
            return Err(NumericsError::Resource {
                msg: format!(
                    "ODE method `rk45` exhausted {max_steps} steps at t={t:e} (accepted={accepted}, rejected={rejected})"
                ),
            });
        }
        if direction * (t + h - t1) > 0.0 {
            h = t1 - t;
        }
        if t + h == t {
            return Err(NumericsError::Resource {
                msg: format!("ODE method `rk45` step underflow at t={t:e}"),
            });
        }

        let (candidate, error) = rk45_step(&mut f, t, &y, h, rtol, atol)?;
        let factor = if error == 0.0 {
            5.0
        } else {
            (0.9 * error.powf(-0.2)).clamp(0.2, 5.0)
        };
        if error <= 1.0 {
            t += h;
            y = candidate;
            accepted += 1;
            max_error = max_error.max(error);
        } else {
            rejected += 1;
        }
        h *= factor;
    }
    Ok(OdeSolution {
        y,
        steps_accepted: accepted,
        steps_rejected: rejected,
        max_error_estimate: max_error,
    })
}

/// Integrate a stiff ODE with backward Euler and adaptive step doubling.
pub fn ode_backward_euler<F>(
    mut f: F,
    t0: f64,
    y0: &[f64],
    t1: f64,
    rtol: f64,
    atol: f64,
    max_steps: u32,
) -> Result<OdeSolution, NumericsError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    validate_inputs(
        "backward_euler",
        MAX_IMPLICIT_DIMENSION,
        t0,
        y0,
        t1,
        rtol,
        atol,
        max_steps,
    )?;
    if t0 == t1 {
        return Ok(zero_step_solution(y0));
    }
    let direction = (t1 - t0).signum();
    let span = (t1 - t0).abs();
    let mut t = t0;
    let mut y = y0.to_vec();
    let mut h = direction * (span / 100.0).max(16.0 * f64::EPSILON * t0.abs().max(span));
    let mut accepted = 0;
    let mut rejected = 0;
    let mut evaluations = 0;
    let mut max_error = 0.0_f64;
    while direction * (t1 - t) > 0.0 {
        preflight_step("backward_euler", t, accepted, rejected, max_steps)?;
        if direction * (t + h - t1) > 0.0 {
            h = t1 - t;
        }
        ensure_progress("backward_euler", t, h)?;
        let full = implicit_ode_step(&mut f, t, &y, h, &y, rtol, atol, &mut evaluations)?;
        let half = implicit_ode_step(&mut f, t, &y, h * 0.5, &y, rtol, atol, &mut evaluations)?;
        let doubled = match half {
            Some(first) => implicit_ode_step(
                &mut f,
                t + h * 0.5,
                &first,
                h * 0.5,
                &first,
                rtol,
                atol,
                &mut evaluations,
            )?,
            None => None,
        };
        let Some((full, doubled)) = full.zip(doubled) else {
            rejected += 1;
            h *= 0.5;
            continue;
        };
        let error = normalized_difference(&doubled, &full, &y, rtol, atol)?;
        let factor = adaptive_factor(error, 0.5);
        if error <= 1.0 {
            t += h;
            y = doubled;
            accepted += 1;
            max_error = max_error.max(error);
        } else {
            rejected += 1;
        }
        h *= factor;
    }
    Ok(OdeSolution {
        y,
        steps_accepted: accepted,
        steps_rejected: rejected,
        max_error_estimate: max_error,
    })
}

/// Integrate a residual-form index-1 DAE `F(t, y, y') = 0`.
pub fn dae_backward_euler<F>(
    mut residual: F,
    t0: f64,
    y0: &[f64],
    ydot0: &[f64],
    t1: f64,
    rtol: f64,
    atol: f64,
    max_steps: u32,
) -> Result<OdeSolution, NumericsError>
where
    F: FnMut(f64, &[f64], &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    validate_inputs(
        "dae:backward_euler",
        MAX_IMPLICIT_DIMENSION,
        t0,
        y0,
        t1,
        rtol,
        atol,
        max_steps,
    )?;
    if ydot0.len() != y0.len() || ydot0.iter().any(|value| !value.is_finite()) {
        return Err(NumericsError::Domain {
            msg: "DAE initial derivative must be a finite vector matching the state".into(),
        });
    }
    let mut evaluations = 0;
    let initial = dae_residual(&mut residual, t0, y0, ydot0, y0.len(), &mut evaluations)?;
    let initial_scale = atol
        + rtol
            * y0.iter()
                .chain(ydot0)
                .map(|value| value.abs())
                .fold(1.0_f64, f64::max);
    if max_abs(&initial) > initial_scale {
        return Err(NumericsError::Domain {
            msg: format!(
                "DAE initial state and derivative are inconsistent: residual {} exceeds tolerance {initial_scale}",
                max_abs(&initial)
            ),
        });
    }
    if t0 == t1 {
        return Ok(zero_step_solution(y0));
    }
    let direction = (t1 - t0).signum();
    let span = (t1 - t0).abs();
    let mut t = t0;
    let mut y = y0.to_vec();
    let mut ydot = ydot0.to_vec();
    let mut h = direction * (span / 100.0).max(16.0 * f64::EPSILON * t0.abs().max(span));
    let mut accepted = 0;
    let mut rejected = 0;
    let mut max_error = 0.0_f64;
    while direction * (t1 - t) > 0.0 {
        preflight_step("dae:backward_euler", t, accepted, rejected, max_steps)?;
        if direction * (t + h - t1) > 0.0 {
            h = t1 - t;
        }
        ensure_progress("dae:backward_euler", t, h)?;
        let full = implicit_dae_step(&mut residual, t, &y, &ydot, h, rtol, atol, &mut evaluations)?;
        let half = implicit_dae_step(
            &mut residual,
            t,
            &y,
            &ydot,
            h * 0.5,
            rtol,
            atol,
            &mut evaluations,
        )?;
        let doubled = match half {
            Some(first) => {
                let half_derivative = difference_quotient(&first, &y, h * 0.5);
                implicit_dae_step(
                    &mut residual,
                    t + h * 0.5,
                    &first,
                    &half_derivative,
                    h * 0.5,
                    rtol,
                    atol,
                    &mut evaluations,
                )?
                .map(|second| (first, second))
            }
            None => None,
        };
        let Some((full, (half_state, doubled))) = full.zip(doubled) else {
            rejected += 1;
            h *= 0.5;
            continue;
        };
        let error = normalized_difference(&doubled, &full, &y, rtol, atol)?;
        let factor = adaptive_factor(error, 0.5);
        if error <= 1.0 {
            t += h;
            ydot = difference_quotient(&doubled, &half_state, h * 0.5);
            y = doubled;
            accepted += 1;
            max_error = max_error.max(error);
        } else {
            rejected += 1;
        }
        h *= factor;
    }
    Ok(OdeSolution {
        y,
        steps_accepted: accepted,
        steps_rejected: rejected,
        max_error_estimate: max_error,
    })
}

fn implicit_ode_step<F>(
    f: &mut F,
    t: f64,
    y: &[f64],
    h: f64,
    guess: &[f64],
    rtol: f64,
    atol: f64,
    evaluations: &mut usize,
) -> Result<Option<Vec<f64>>, NumericsError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    let mut state = guess.to_vec();
    for _ in 0..MAX_NEWTON_ITERATIONS {
        let values = budgeted_derivative(f, t + h, &state, y.len(), evaluations)?;
        let residual = state
            .iter()
            .zip(y)
            .zip(&values)
            .map(|((&next, &previous), &derivative)| next - previous - h * derivative)
            .collect::<Vec<_>>();
        if scaled_residual(&residual, &state, y, rtol, atol) <= 0.1 {
            return Ok(Some(state));
        }
        let mut matrix = vec![0.0; y.len() * y.len()];
        for column in 0..y.len() {
            let delta = f64::EPSILON.sqrt() * state[column].abs().max(1.0);
            let mut shifted = state.clone();
            shifted[column] += delta;
            let shifted_values = budgeted_derivative(f, t + h, &shifted, y.len(), evaluations)?;
            for row in 0..y.len() {
                matrix[row * y.len() + column] = usize::from(row == column) as f64
                    - h * (shifted_values[row] - values[row]) / delta;
            }
        }
        let rhs = residual.iter().map(|value| -value).collect::<Vec<_>>();
        let Ok(update) = crate::linalg::solve(y.len(), &matrix, &rhs) else {
            return Ok(None);
        };
        if !damped_ode_update(f, t + h, y, h, &residual, &mut state, &update, evaluations)? {
            return Ok(None);
        }
    }
    Ok(None)
}

fn implicit_dae_step<F>(
    residual: &mut F,
    t: f64,
    y: &[f64],
    derivative_guess: &[f64],
    h: f64,
    rtol: f64,
    atol: f64,
    evaluations: &mut usize,
) -> Result<Option<Vec<f64>>, NumericsError>
where
    F: FnMut(f64, &[f64], &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    let mut state = y
        .iter()
        .zip(derivative_guess)
        .map(|(&value, &derivative)| value + h * derivative)
        .collect::<Vec<_>>();
    for _ in 0..MAX_NEWTON_ITERATIONS {
        let derivative = difference_quotient(&state, y, h);
        let values = dae_residual(residual, t + h, &state, &derivative, y.len(), evaluations)?;
        if scaled_residual(&values, &state, y, rtol, atol) <= 0.1 {
            return Ok(Some(state));
        }
        let mut matrix = vec![0.0; y.len() * y.len()];
        for column in 0..y.len() {
            let delta = f64::EPSILON.sqrt() * state[column].abs().max(1.0);
            let mut shifted = state.clone();
            shifted[column] += delta;
            let shifted_derivative = difference_quotient(&shifted, y, h);
            let shifted_values = dae_residual(
                residual,
                t + h,
                &shifted,
                &shifted_derivative,
                y.len(),
                evaluations,
            )?;
            for row in 0..y.len() {
                matrix[row * y.len() + column] = (shifted_values[row] - values[row]) / delta;
            }
        }
        let rhs = values.iter().map(|value| -value).collect::<Vec<_>>();
        let Ok(update) = crate::linalg::solve(y.len(), &matrix, &rhs) else {
            return Ok(None);
        };
        if !damped_dae_update(
            residual,
            t + h,
            y,
            h,
            &values,
            &mut state,
            &update,
            evaluations,
        )? {
            return Ok(None);
        }
    }
    Ok(None)
}

fn damped_ode_update<F>(
    f: &mut F,
    t: f64,
    previous: &[f64],
    h: f64,
    residual: &[f64],
    state: &mut Vec<f64>,
    update: &[f64],
    evaluations: &mut usize,
) -> Result<bool, NumericsError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    let baseline = max_abs(residual);
    let mut damping = 1.0;
    for _ in 0..MAX_LINE_SEARCH_STEPS {
        let candidate = state
            .iter()
            .zip(update)
            .map(|(&value, &delta)| value + damping * delta)
            .collect::<Vec<_>>();
        if candidate.iter().all(|value| value.is_finite()) {
            let values = budgeted_derivative(f, t, &candidate, previous.len(), evaluations)?;
            let candidate_residual = candidate
                .iter()
                .zip(previous)
                .zip(values)
                .map(|((&next, &prior), derivative)| next - prior - h * derivative)
                .collect::<Vec<_>>();
            if max_abs(&candidate_residual) < baseline {
                *state = candidate;
                return Ok(true);
            }
        }
        damping *= 0.5;
    }
    Ok(false)
}

fn damped_dae_update<F>(
    residual_fn: &mut F,
    t: f64,
    previous: &[f64],
    h: f64,
    residual: &[f64],
    state: &mut Vec<f64>,
    update: &[f64],
    evaluations: &mut usize,
) -> Result<bool, NumericsError>
where
    F: FnMut(f64, &[f64], &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    let baseline = max_abs(residual);
    let mut damping = 1.0;
    for _ in 0..MAX_LINE_SEARCH_STEPS {
        let candidate = state
            .iter()
            .zip(update)
            .map(|(&value, &delta)| value + damping * delta)
            .collect::<Vec<_>>();
        if candidate.iter().all(|value| value.is_finite()) {
            let derivative = difference_quotient(&candidate, previous, h);
            let candidate_residual = dae_residual(
                residual_fn,
                t,
                &candidate,
                &derivative,
                previous.len(),
                evaluations,
            )?;
            if max_abs(&candidate_residual) < baseline {
                *state = candidate;
                return Ok(true);
            }
        }
        damping *= 0.5;
    }
    Ok(false)
}

fn budgeted_derivative<F>(
    f: &mut F,
    t: f64,
    state: &[f64],
    dimension: usize,
    evaluations: &mut usize,
) -> Result<Vec<f64>, NumericsError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    consume_evaluation(evaluations)?;
    derivative(f, t, state, dimension)
}

fn dae_residual<F>(
    residual: &mut F,
    t: f64,
    state: &[f64],
    derivative: &[f64],
    dimension: usize,
    evaluations: &mut usize,
) -> Result<Vec<f64>, NumericsError>
where
    F: FnMut(f64, &[f64], &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    consume_evaluation(evaluations)?;
    let values = residual(t, state, derivative)?;
    if values.len() != dimension || values.iter().any(|value| !value.is_finite()) {
        return Err(NumericsError::Domain {
            msg: format!(
                "DAE residual must return {dimension} finite values, got {}",
                values.len()
            ),
        });
    }
    Ok(values)
}

fn consume_evaluation(evaluations: &mut usize) -> Result<(), NumericsError> {
    if *evaluations >= MAX_ODE_EVALUATIONS {
        return Err(NumericsError::Resource {
            msg: format!(
                "implicit differential solver exceeded {MAX_ODE_EVALUATIONS} callback evaluations"
            ),
        });
    }
    *evaluations += 1;
    Ok(())
}

fn preflight_step(
    method: &str,
    t: f64,
    accepted: u32,
    rejected: u32,
    max_steps: u32,
) -> Result<(), NumericsError> {
    if accepted + rejected >= max_steps {
        return Err(NumericsError::Resource {
            msg: format!(
                "differential method `{method}` exhausted {max_steps} steps at t={t:e} (accepted={accepted}, rejected={rejected})"
            ),
        });
    }
    Ok(())
}

fn ensure_progress(method: &str, t: f64, h: f64) -> Result<(), NumericsError> {
    if t + h == t {
        return Err(NumericsError::Resource {
            msg: format!("differential method `{method}` step underflow at t={t:e}"),
        });
    }
    Ok(())
}

fn normalized_difference(
    refined: &[f64],
    coarse: &[f64],
    previous: &[f64],
    rtol: f64,
    atol: f64,
) -> Result<f64, NumericsError> {
    if refined.len() != coarse.len() || refined.len() != previous.len() {
        return Err(NumericsError::Domain {
            msg: "differential solver produced inconsistent state dimensions".into(),
        });
    }
    refined.iter().zip(coarse).zip(previous).try_fold(
        0.0_f64,
        |worst, ((&fine, &rough), &prior)| {
            let scale = atol + rtol * fine.abs().max(prior.abs());
            let error = (fine - rough).abs() / scale.max(f64::MIN_POSITIVE);
            if error.is_finite() {
                Ok(worst.max(error))
            } else {
                Err(NumericsError::Domain {
                    msg: "differential error estimate became non-finite".into(),
                })
            }
        },
    )
}

fn scaled_residual(residual: &[f64], state: &[f64], previous: &[f64], rtol: f64, atol: f64) -> f64 {
    residual
        .iter()
        .zip(state)
        .zip(previous)
        .map(|((&value, &next), &prior)| {
            value.abs() / (atol + rtol * next.abs().max(prior.abs())).max(f64::MIN_POSITIVE)
        })
        .fold(0.0, f64::max)
}

fn adaptive_factor(error: f64, exponent: f64) -> f64 {
    if error == 0.0 {
        2.0
    } else {
        (0.9 * error.powf(-exponent)).clamp(0.2, 2.0)
    }
}

fn difference_quotient(next: &[f64], previous: &[f64], step: f64) -> Vec<f64> {
    next.iter()
        .zip(previous)
        .map(|(&next, &previous)| (next - previous) / step)
        .collect()
}

fn max_abs(values: &[f64]) -> f64 {
    values.iter().map(|value| value.abs()).fold(0.0, f64::max)
}

fn zero_step_solution(state: &[f64]) -> OdeSolution {
    OdeSolution {
        y: state.to_vec(),
        steps_accepted: 0,
        steps_rejected: 0,
        max_error_estimate: 0.0,
    }
}

fn validate_inputs(
    method: &str,
    max_dimension: usize,
    t0: f64,
    y0: &[f64],
    t1: f64,
    rtol: f64,
    atol: f64,
    max_steps: u32,
) -> Result<(), NumericsError> {
    if !t0.is_finite() || !t1.is_finite() || y0.iter().any(|value| !value.is_finite()) {
        return Err(NumericsError::Domain {
            msg: format!("differential method `{method}` requires finite times and initial state"),
        });
    }
    if y0.is_empty() || y0.len() > max_dimension {
        return Err(NumericsError::Domain {
            msg: format!(
                "differential method `{method}` state dimension must be in 1..={max_dimension}"
            ),
        });
    }
    if !rtol.is_finite() || rtol <= 0.0 || !atol.is_finite() || atol < 0.0 {
        return Err(NumericsError::Domain {
            msg: format!("differential method `{method}` requires finite rtol > 0 and atol >= 0"),
        });
    }
    if max_steps == 0 || max_steps > MAX_ODE_STEPS {
        return Err(NumericsError::Domain {
            msg: format!("differential method `{method}` max_steps must be in 1..={MAX_ODE_STEPS}"),
        });
    }
    Ok(())
}

fn rk45_step<F>(
    f: &mut F,
    t: f64,
    y: &[f64],
    h: f64,
    rtol: f64,
    atol: f64,
) -> Result<(Vec<f64>, f64), NumericsError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    let k1 = derivative(f, t, y, y.len())?;
    let k2 = stage(f, t, y, h, 1.0 / 5.0, &[(&k1, 1.0 / 5.0)])?;
    let k3 = stage(
        f,
        t,
        y,
        h,
        3.0 / 10.0,
        &[(&k1, 3.0 / 40.0), (&k2, 9.0 / 40.0)],
    )?;
    let k4 = stage(
        f,
        t,
        y,
        h,
        4.0 / 5.0,
        &[(&k1, 44.0 / 45.0), (&k2, -56.0 / 15.0), (&k3, 32.0 / 9.0)],
    )?;
    let k5 = stage(
        f,
        t,
        y,
        h,
        8.0 / 9.0,
        &[
            (&k1, 19372.0 / 6561.0),
            (&k2, -25360.0 / 2187.0),
            (&k3, 64448.0 / 6561.0),
            (&k4, -212.0 / 729.0),
        ],
    )?;
    let k6 = stage(
        f,
        t,
        y,
        h,
        1.0,
        &[
            (&k1, 9017.0 / 3168.0),
            (&k2, -355.0 / 33.0),
            (&k3, 46732.0 / 5247.0),
            (&k4, 49.0 / 176.0),
            (&k5, -5103.0 / 18656.0),
        ],
    )?;
    let candidate = combine(
        y,
        h,
        &[
            (&k1, 35.0 / 384.0),
            (&k3, 500.0 / 1113.0),
            (&k4, 125.0 / 192.0),
            (&k5, -2187.0 / 6784.0),
            (&k6, 11.0 / 84.0),
        ],
    );
    let k7 = derivative(f, t + h, &candidate, y.len())?;
    let errors = combine(
        &vec![0.0; y.len()],
        h,
        &[
            (&k1, -71.0 / 57600.0),
            (&k3, 71.0 / 16695.0),
            (&k4, -71.0 / 1920.0),
            (&k5, 17253.0 / 339200.0),
            (&k6, -22.0 / 525.0),
            (&k7, 1.0 / 40.0),
        ],
    );
    let squared = errors
        .iter()
        .zip(y.iter().zip(&candidate))
        .map(|(error, (old, new))| {
            let scale = (atol + rtol * old.abs().max(new.abs())).max(f64::MIN_POSITIVE);
            (error / scale).powi(2)
        })
        .sum::<f64>();
    let error = (squared / y.len() as f64).sqrt();
    if !error.is_finite() || candidate.iter().any(|value| !value.is_finite()) {
        return Err(NumericsError::Domain {
            msg: format!(
                "ODE method `rk45` produced a non-finite state or error estimate at t={t:e}"
            ),
        });
    }
    Ok((candidate, error))
}

fn stage<F>(
    f: &mut F,
    t: f64,
    y: &[f64],
    h: f64,
    c: f64,
    terms: &[(&[f64], f64)],
) -> Result<Vec<f64>, NumericsError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    derivative(f, t + c * h, &combine(y, h, terms), y.len())
}

fn derivative<F>(f: &mut F, t: f64, y: &[f64], dimension: usize) -> Result<Vec<f64>, NumericsError>
where
    F: FnMut(f64, &[f64]) -> Result<Vec<f64>, NumericsError>,
{
    let result = f(t, y)?;
    if result.len() != dimension {
        return Err(NumericsError::Domain {
            msg: format!(
                "ODE method `rk45` derivative returned dimension {}, expected {dimension}",
                result.len()
            ),
        });
    }
    if result.iter().any(|value| !value.is_finite()) {
        return Err(NumericsError::Domain {
            msg: format!("ODE method `rk45` derivative returned a non-finite value at t={t:e}"),
        });
    }
    Ok(result)
}

fn combine(base: &[f64], h: f64, terms: &[(&[f64], f64)]) -> Vec<f64> {
    (0..base.len())
        .map(|index| {
            base[index]
                + h * terms
                    .iter()
                    .map(|(values, coefficient)| coefficient * values[index])
                    .sum::<f64>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{dae_backward_euler, ode_backward_euler, ode_rk45, NumericsError};

    #[test]
    fn typed_input_and_budget_failures() {
        assert!(matches!(
            ode_rk45(|_, y| Ok(y.to_vec()), 0.0, &[], 1.0, 1e-9, 1e-12, 10),
            Err(NumericsError::Domain { .. })
        ));
        assert!(matches!(
            ode_rk45(
                |_, y| Ok(vec![-1e6 * y[0]]),
                0.0,
                &[1.0],
                10.0,
                1e-12,
                1e-15,
                4
            ),
            Err(NumericsError::Resource { .. })
        ));
    }

    #[test]
    fn backward_euler_tracks_a_stiff_forced_solution() {
        let solution = ode_backward_euler(
            |t, y| Ok(vec![-1000.0 * (y[0] - t.cos()) - t.sin()]),
            0.0,
            &[1.0],
            1.0,
            1e-5,
            1e-8,
            100_000,
        )
        .unwrap();
        assert!((solution.y[0] - 1.0_f64.cos()).abs() < 2e-4);
        assert!(solution.steps_accepted > 0);
    }

    #[test]
    fn residual_dae_preserves_an_algebraic_constraint() {
        let solution = dae_backward_euler(
            |_, y, ydot| Ok(vec![ydot[0] + y[0], y[1] - y[0] * y[0]]),
            0.0,
            &[1.0, 1.0],
            &[-1.0, -2.0],
            1.0,
            1e-5,
            1e-8,
            100_000,
        )
        .unwrap();
        assert!((solution.y[0] - (-1.0_f64).exp()).abs() < 5e-4);
        assert!((solution.y[1] - solution.y[0] * solution.y[0]).abs() < 1e-6);
    }
}
