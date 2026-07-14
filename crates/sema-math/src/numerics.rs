//! Bounded numerical initial-value solvers.
//!
//! `ode_rk45` implements the explicit Dormand-Prince 5(4) pair. It is a
//! non-stiff solver: exhausting the caller's step budget is a typed resource
//! failure, never a claim that stiffness was diagnosed.

use std::fmt;
use std::rc::Rc;

use num_traits::ToPrimitive;
use sema_core::math_ast::{MathExpr, MathKind};

use crate::eval::{EvalCtx, R};
use crate::value::{FuncVal, MathError, MathValue};

const MAX_ODE_DIMENSION: usize = 256;
const MAX_ODE_STEPS: u32 = 1_000_000;
const MAX_ODE_PARAMETERS: usize = 64;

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
        if method != "rk45" {
            return Err(MathError::DomainError {
                msg: format!("unsupported ODE method `{method}`; supported methods: `rk45`"),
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
        let max_steps = max_steps_value
            .exact_rational()
            .filter(|value| value.is_integer())
            .and_then(|value| value.to_u32())
            .ok_or_else(|| MathError::ShapeError {
                expected: "max_steps as an exact integer in the supported u32 range".into(),
                got: max_steps_value.type_name().into(),
            })?;

        let mut callback_error = None;
        let solution = ode_rk45(
            |t, y| {
                let mut callback_args = Vec::with_capacity(callback_arity);
                callback_args.push(MathValue::Num(t));
                callback_args.push(MathValue::Vector(y.to_vec()));
                callback_args.extend(parameters.iter().copied().map(MathValue::Num));
                let value = match self.apply(&callback, callback_args) {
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
            },
            t0,
            &y0,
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
                method: "ode:rk45:dormand-prince-5(4)".into(),
                iterations,
            },
            MathValue::Int(i64::from(solution.steps_accepted)),
            MathValue::Int(i64::from(solution.steps_rejected)),
        ]))
    }
}

fn ode_callback(context: &mut EvalCtx, expression: &MathExpr) -> R<Rc<FuncVal>> {
    match &expression.kind {
        MathKind::Name(name) => context.funcs.get(name).cloned(),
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
    validate_inputs(t0, y0, t1, rtol, atol, max_steps)?;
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

fn validate_inputs(
    t0: f64,
    y0: &[f64],
    t1: f64,
    rtol: f64,
    atol: f64,
    max_steps: u32,
) -> Result<(), NumericsError> {
    if !t0.is_finite() || !t1.is_finite() || y0.iter().any(|value| !value.is_finite()) {
        return Err(NumericsError::Domain {
            msg: "ODE method `rk45` requires finite times and initial state".into(),
        });
    }
    if y0.is_empty() || y0.len() > MAX_ODE_DIMENSION {
        return Err(NumericsError::Domain {
            msg: format!("ODE method `rk45` state dimension must be in 1..={MAX_ODE_DIMENSION}"),
        });
    }
    if !rtol.is_finite() || rtol <= 0.0 || !atol.is_finite() || atol < 0.0 {
        return Err(NumericsError::Domain {
            msg: "ODE method `rk45` requires finite rtol > 0 and atol >= 0".into(),
        });
    }
    if max_steps == 0 || max_steps > MAX_ODE_STEPS {
        return Err(NumericsError::Domain {
            msg: format!("ODE method `rk45` max_steps must be in 1..={MAX_ODE_STEPS}"),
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
    use super::{ode_rk45, NumericsError};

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
}
