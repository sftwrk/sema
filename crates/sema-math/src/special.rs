//! Bounded finite-real special-function kernels.
//!
//! These deliberately expose only domains with deterministic `f64` behavior.
//! Unsupported orders/domains fail typed instead of returning NaN or an
//! unconverged approximation.

use crate::MathError;

const MAX_POLYNOMIAL_ORDER: i64 = 10_000;
const MAX_POLYLOG_TERMS: usize = 100_000;
const POLYLOG_RELATIVE_TOLERANCE: f64 = 8.0 * f64::EPSILON;

fn finite_input(name: &str, value: f64) -> Result<f64, MathError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::DomainError {
            msg: format!("{name} requires finite real inputs"),
        })
    }
}

fn finite_output(name: &str, value: f64) -> Result<f64, MathError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::DomainError {
            msg: format!("{name} produced a non-finite result in its supported domain"),
        })
    }
}

pub(crate) fn beta(left: f64, right: f64) -> Result<f64, MathError> {
    let left = finite_input("beta", left)?;
    let right = finite_input("beta", right)?;
    if left <= 0.0 || right <= 0.0 {
        return Err(MathError::DomainError {
            msg: "beta currently requires two positive finite real arguments".into(),
        });
    }
    finite_output(
        "beta",
        (libm::lgamma(left) + libm::lgamma(right) - libm::lgamma(left + right)).exp(),
    )
}

pub(crate) fn bessel_j(order: i64, value: f64) -> Result<f64, MathError> {
    let value = finite_input("bessel_j", value)?;
    let order = i32::try_from(order).map_err(|_| MathError::ResourceLimit {
        msg: "bessel_j integer order must fit i32".into(),
    })?;
    finite_output("bessel_j", libm::jn(order, value))
}

pub(crate) fn bessel_y(order: i64, value: f64) -> Result<f64, MathError> {
    let value = finite_input("bessel_y", value)?;
    if value <= 0.0 {
        return Err(MathError::DomainError {
            msg: "bessel_y currently requires a positive finite real argument".into(),
        });
    }
    let order = i32::try_from(order).map_err(|_| MathError::ResourceLimit {
        msg: "bessel_y integer order must fit i32".into(),
    })?;
    finite_output("bessel_y", libm::yn(order, value))
}

pub(crate) fn riemann_zeta(value: f64) -> Result<f64, MathError> {
    let value = finite_input("zeta", value)?;
    if value <= 0.0 || value == 1.0 {
        return Err(MathError::DomainError {
            msg: "zeta currently supports finite real s > 0 except the pole at s = 1".into(),
        });
    }

    // Euler-Maclaurin with a fixed 32-term head and eight Bernoulli corrections.
    const HEAD: usize = 32;
    const COEFFICIENTS: [f64; 8] = [
        1.0 / 12.0,
        -1.0 / 720.0,
        1.0 / 30_240.0,
        -1.0 / 1_209_600.0,
        1.0 / 47_900_160.0,
        -691.0 / 1_307_674_368_000.0,
        7.0 / 523_069_747_200.0,
        -3617.0 / 10_670_622_842_880_000.0,
    ];
    let head = (1..HEAD)
        .map(|term| (term as f64).powf(-value))
        .sum::<f64>();
    let boundary = HEAD as f64;
    let mut result =
        head + boundary.powf(1.0 - value) / (value - 1.0) + 0.5 * boundary.powf(-value);
    let mut rising = value;
    for (index, coefficient) in COEFFICIENTS.into_iter().enumerate() {
        if index > 0 {
            let base = 2 * index - 1;
            rising *= (value + base as f64) * (value + (base + 1) as f64);
        }
        result += coefficient * rising * boundary.powf(-value - (2 * index + 1) as f64);
    }
    finite_output("zeta", result)
}

pub(crate) fn polylog(order: f64, argument: f64) -> Result<f64, MathError> {
    let order = finite_input("polylog", order)?;
    let argument = finite_input("polylog", argument)?;
    if argument.abs() >= 1.0 {
        return Err(MathError::DomainError {
            msg: "polylog currently requires a finite real argument with |z| < 1".into(),
        });
    }
    if argument == 0.0 {
        return Ok(0.0);
    }

    let mut power = argument;
    let mut sum = 0.0;
    let mut compensation = 0.0;
    for term_index in 1..=MAX_POLYLOG_TERMS {
        let term = power / (term_index as f64).powf(order);
        let adjusted = term - compensation;
        let next = sum + adjusted;
        compensation = (next - sum) - adjusted;
        sum = next;
        if term.abs() <= POLYLOG_RELATIVE_TOLERANCE * sum.abs().max(1.0) {
            return finite_output("polylog", sum);
        }
        power *= argument;
        if !power.is_finite() || !sum.is_finite() {
            return Err(MathError::DomainError {
                msg: "polylog left the finite real domain".into(),
            });
        }
    }
    Err(MathError::ResourceLimit {
        msg: format!(
            "polylog did not meet its finite-real tolerance within {MAX_POLYLOG_TERMS} terms"
        ),
    })
}

fn checked_order(name: &str, order: i64) -> Result<usize, MathError> {
    if !(0..=MAX_POLYNOMIAL_ORDER).contains(&order) {
        return Err(MathError::ResourceLimit {
            msg: format!("{name} order must be in 0..={MAX_POLYNOMIAL_ORDER}"),
        });
    }
    Ok(order as usize)
}

pub(crate) fn legendre(order: i64, value: f64) -> Result<f64, MathError> {
    let order = checked_order("legendre", order)?;
    let value = finite_input("legendre", value)?;
    if order == 0 {
        return Ok(1.0);
    }
    let mut previous = 1.0;
    let mut current = value;
    for degree in 2..=order {
        let degree = degree as f64;
        let next = ((2.0 * degree - 1.0) * value * current - (degree - 1.0) * previous) / degree;
        previous = current;
        current = finite_output("legendre", next)?;
    }
    Ok(current)
}

pub(crate) fn hermite(order: i64, value: f64) -> Result<f64, MathError> {
    let order = checked_order("hermite", order)?;
    let value = finite_input("hermite", value)?;
    if order == 0 {
        return Ok(1.0);
    }
    let mut previous = 1.0;
    let mut current = 2.0 * value;
    for degree in 2..=order {
        let next = 2.0 * value * current - 2.0 * (degree - 1) as f64 * previous;
        previous = current;
        current = finite_output("hermite", next)?;
    }
    Ok(current)
}
