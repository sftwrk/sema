//! Deterministic bounded univariate polynomial interpolation.
//!
//! Newton divided differences over the unique degree `<= n-1` interpolating
//! polynomial, in two lanes that never mix silently: the exact lane keeps
//! `BigRational` arithmetic under the shared exact-scalar bit ceiling, and the
//! finite-real lane keeps strict `f64` semantics where any non-finite input or
//! intermediate is a typed failure. All work and allocation ceilings are
//! preflighted before the first divided difference.

use num_rational::BigRational;
use num_traits::Zero;

use crate::MathError;

/// Most sample points one interpolation call may carry (degree `<= 63`).
pub const MAX_INTERPOLATION_POINTS: usize = 64;

/// Shared arity/shape/resource preflight, run before any per-element work.
pub(crate) fn validate_samples(
    operation: &str,
    knots: usize,
    values: usize,
) -> Result<(), MathError> {
    if knots == 0 || values == 0 {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires at least one sample point"),
        });
    }
    if knots != values {
        return Err(MathError::ShapeError {
            expected: "equal-length knot and value lists".into(),
            got: format!("{knots} knots and {values} values"),
        });
    }
    if knots > MAX_INTERPOLATION_POINTS {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "{operation} received {knots} points, exceeding the \
                 {MAX_INTERPOLATION_POINTS}-point limit"
            ),
        });
    }
    Ok(())
}

fn guard_exact(operation: &str, value: &BigRational) -> Result<(), MathError> {
    let bits = value.numer().bits().max(value.denom().bits());
    if bits > crate::symbolic::MAX_EXACT_SCALAR_BITS as u64 {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "{operation} exceeds the {}-bit exact-scalar ceiling",
                crate::symbolic::MAX_EXACT_SCALAR_BITS
            ),
        });
    }
    Ok(())
}

fn ensure_distinct_exact(operation: &str, knots: &[BigRational]) -> Result<(), MathError> {
    for right in 1..knots.len() {
        for left in 0..right {
            if knots[left] == knots[right] {
                return Err(MathError::DomainError {
                    msg: format!(
                        "{operation} requires distinct knots; knots {left} and {right} \
                         are both {}",
                        knots[right]
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Newton divided-difference coefficients in the exact lane. Every input and
/// every intermediate stays under the shared exact-scalar bit ceiling.
fn newton_coefficients_exact(
    operation: &str,
    knots: &[BigRational],
    values: &[BigRational],
) -> Result<Vec<BigRational>, MathError> {
    validate_samples(operation, knots.len(), values.len())?;
    for value in knots.iter().chain(values) {
        guard_exact(operation, value)?;
    }
    ensure_distinct_exact(operation, knots)?;
    let mut coefficients = values.to_vec();
    for order in 1..coefficients.len() {
        for index in (order..coefficients.len()).rev() {
            let numerator = &coefficients[index] - &coefficients[index - 1];
            let denominator = &knots[index] - &knots[index - order];
            coefficients[index] = numerator / denominator;
            guard_exact(operation, &coefficients[index])?;
        }
    }
    Ok(coefficients)
}

/// Evaluate the exact interpolating polynomial at `query` (nested Newton form).
pub fn interpolate_exact(
    knots: &[BigRational],
    values: &[BigRational],
    query: &BigRational,
) -> Result<BigRational, MathError> {
    let coefficients = newton_coefficients_exact("interpolate", knots, values)?;
    guard_exact("interpolate", query)?;
    let mut result = coefficients[coefficients.len() - 1].clone();
    for index in (0..coefficients.len() - 1).rev() {
        result = result * (query - &knots[index]) + &coefficients[index];
        guard_exact("interpolate", &result)?;
    }
    Ok(result)
}

/// Exact ascending monomial coefficients of the interpolating polynomial.
/// The result always has exactly `knots.len()` entries; entry `i` multiplies
/// `x^i`, and trailing zeros are kept so the shape is deterministic.
pub fn polynomial_interpolate_exact(
    knots: &[BigRational],
    values: &[BigRational],
) -> Result<Vec<BigRational>, MathError> {
    let coefficients = newton_coefficients_exact("polynomial_interpolate", knots, values)?;
    let count = coefficients.len();
    let mut monomial = vec![BigRational::zero(); count];
    monomial[0] = coefficients[count - 1].clone();
    let mut degree = 0_usize;
    for index in (0..count - 1).rev() {
        // monomial <- monomial * (x - knots[index]) + coefficients[index]
        for term in (0..=degree).rev() {
            let source = monomial[term].clone();
            monomial[term + 1] += &source;
            monomial[term] = source * -&knots[index];
            guard_exact("polynomial_interpolate", &monomial[term + 1])?;
            guard_exact("polynomial_interpolate", &monomial[term])?;
        }
        degree += 1;
        monomial[0] += &coefficients[index];
        guard_exact("polynomial_interpolate", &monomial[0])?;
    }
    Ok(monomial)
}

fn guard_real_inputs(operation: &str, knots: &[f64], values: &[f64]) -> Result<(), MathError> {
    for value in knots.iter().chain(values) {
        if !value.is_finite() {
            return Err(MathError::NonFinite {
                what: format!("{operation} input"),
            });
        }
    }
    for right in 1..knots.len() {
        for left in 0..right {
            if knots[left] == knots[right] {
                return Err(MathError::DomainError {
                    msg: format!(
                        "{operation} requires distinct knots; knots {left} and {right} \
                         are both {}",
                        knots[right]
                    ),
                });
            }
        }
    }
    Ok(())
}

fn guard_real(operation: &str, value: f64) -> Result<f64, MathError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::NonFinite {
            what: format!("{operation} produced a non-finite intermediate"),
        })
    }
}

/// Newton divided-difference coefficients in the strict finite-real lane.
fn newton_coefficients_real(
    operation: &str,
    knots: &[f64],
    values: &[f64],
) -> Result<Vec<f64>, MathError> {
    validate_samples(operation, knots.len(), values.len())?;
    guard_real_inputs(operation, knots, values)?;
    let mut coefficients = values.to_vec();
    for order in 1..coefficients.len() {
        for index in (order..coefficients.len()).rev() {
            let difference = coefficients[index] - coefficients[index - 1];
            coefficients[index] = guard_real(
                operation,
                difference / (knots[index] - knots[index - order]),
            )?;
        }
    }
    Ok(coefficients)
}

/// Evaluate the finite-real interpolating polynomial at `query`.
pub fn interpolate_real(knots: &[f64], values: &[f64], query: f64) -> Result<f64, MathError> {
    let coefficients = newton_coefficients_real("interpolate", knots, values)?;
    if !query.is_finite() {
        return Err(MathError::NonFinite {
            what: "interpolate query".into(),
        });
    }
    let mut result = coefficients[coefficients.len() - 1];
    for index in (0..coefficients.len() - 1).rev() {
        result = guard_real(
            "interpolate",
            result * (query - knots[index]) + coefficients[index],
        )?;
    }
    Ok(result)
}

/// Finite-real ascending monomial coefficients; same deterministic shape rule
/// as the exact lane (`knots.len()` entries, entry `i` multiplies `x^i`).
pub fn polynomial_interpolate_real(knots: &[f64], values: &[f64]) -> Result<Vec<f64>, MathError> {
    let coefficients = newton_coefficients_real("polynomial_interpolate", knots, values)?;
    let count = coefficients.len();
    let mut monomial = vec![0.0_f64; count];
    monomial[0] = coefficients[count - 1];
    let mut degree = 0_usize;
    for index in (0..count - 1).rev() {
        for term in (0..=degree).rev() {
            let source = monomial[term];
            monomial[term + 1] = guard_real("polynomial_interpolate", monomial[term + 1] + source)?;
            monomial[term] = guard_real("polynomial_interpolate", source * -knots[index])?;
        }
        degree += 1;
        monomial[0] = guard_real("polynomial_interpolate", monomial[0] + coefficients[index])?;
    }
    Ok(monomial)
}

#[cfg(test)]
mod tests {
    use super::*;
    use num_bigint::BigInt;

    fn rational(numerator: i64, denominator: i64) -> BigRational {
        BigRational::new(BigInt::from(numerator), BigInt::from(denominator))
    }

    fn integers(values: &[i64]) -> Vec<BigRational> {
        values
            .iter()
            .map(|value| BigRational::from_integer(BigInt::from(*value)))
            .collect()
    }

    #[test]
    fn exact_interpolation_matches_the_unique_polynomial() {
        // (0, 1), (1, 3), (2, 7) lie on x^2 + x + 1.
        let knots = integers(&[0, 1, 2]);
        let values = integers(&[1, 3, 7]);
        assert_eq!(
            interpolate_exact(&knots, &values, &rational(1, 2)).unwrap(),
            rational(7, 4)
        );
        assert_eq!(
            polynomial_interpolate_exact(&knots, &values).unwrap(),
            integers(&[1, 1, 1])
        );
        // A single point is the constant polynomial, padded shape included.
        assert_eq!(
            polynomial_interpolate_exact(&integers(&[5]), &integers(&[9])).unwrap(),
            integers(&[9])
        );
        // Collinear points keep the deterministic padded length.
        assert_eq!(
            polynomial_interpolate_exact(&integers(&[0, 1, 2]), &integers(&[1, 2, 3])).unwrap(),
            integers(&[1, 1, 0])
        );
        // Rational knots stay exact end to end.
        let knots = vec![rational(1, 2), rational(3, 2), rational(-5, 2)];
        let values = vec![rational(1, 3), rational(2, 3), rational(4, 3)];
        let coefficients = polynomial_interpolate_exact(&knots, &values).unwrap();
        for (knot, value) in knots.iter().zip(&values) {
            let mut total = BigRational::zero();
            for coefficient in coefficients.iter().rev() {
                total = total * knot.clone() + coefficient.clone();
            }
            assert_eq!(&total, value);
            assert_eq!(&interpolate_exact(&knots, &values, knot).unwrap(), value);
        }
    }

    #[test]
    fn typed_boundaries_cover_shape_domain_resource_and_nonfinite() {
        let knots = integers(&[0, 1]);
        assert!(matches!(
            interpolate_exact(&[], &[], &rational(1, 2)),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            interpolate_exact(&knots, &integers(&[1]), &rational(1, 2)),
            Err(MathError::ShapeError { .. })
        ));
        assert!(matches!(
            polynomial_interpolate_exact(&integers(&[3, 3]), &integers(&[1, 2])),
            Err(MathError::DomainError { .. })
        ));
        let oversized = integers(&vec![0; MAX_INTERPOLATION_POINTS + 1]);
        assert!(matches!(
            polynomial_interpolate_exact(&oversized, &oversized),
            Err(MathError::ResourceLimit { .. })
        ));
        let huge = BigRational::from_integer(BigInt::from(2).pow(20_000));
        assert!(matches!(
            interpolate_exact(&integers(&[0, 1]), &[huge.clone(), huge], &rational(1, 2)),
            Err(MathError::ResourceLimit { .. })
        ));
        assert!(matches!(
            interpolate_real(&[0.0, 1.0], &[1.0, f64::NAN], 0.5),
            Err(MathError::NonFinite { .. })
        ));
        assert!(matches!(
            interpolate_real(&[0.0, 1.0], &[1.0, 3.0], f64::INFINITY),
            Err(MathError::NonFinite { .. })
        ));
        assert!(matches!(
            interpolate_real(&[0.0, 0.0], &[1.0, 3.0], 0.5),
            Err(MathError::DomainError { .. })
        ));
        // Finite inputs whose polynomial overflows f64 fail typed, not silently.
        assert!(matches!(
            polynomial_interpolate_real(&[0.0, 1e-300, 2e-300], &[0.0, 1e300, -1e300]),
            Err(MathError::NonFinite { .. })
        ));
    }

    #[test]
    fn real_lane_matches_the_exact_lane_on_exactly_representable_data() {
        let knots = [0.0, 0.5, 1.0, 2.0];
        let values = [1.0, 0.25, -3.0, 8.0];
        let exact_knots: Vec<BigRational> = knots
            .iter()
            .map(|value| BigRational::from_float(*value).unwrap())
            .collect();
        let exact_values: Vec<BigRational> = values
            .iter()
            .map(|value| BigRational::from_float(*value).unwrap())
            .collect();
        let coefficients = polynomial_interpolate_real(&knots, &values).unwrap();
        let exact = polynomial_interpolate_exact(&exact_knots, &exact_values).unwrap();
        for (actual, expected) in coefficients.iter().zip(&exact) {
            let expected = crate::symbolic::rational_to_f64(expected);
            assert!(
                (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0),
                "coefficient {actual} vs {expected}"
            );
        }
        let value = interpolate_real(&knots, &values, 0.75).unwrap();
        let expected = interpolate_exact(
            &exact_knots,
            &exact_values,
            &BigRational::from_float(0.75).unwrap(),
        )
        .unwrap();
        let expected = crate::symbolic::rational_to_f64(&expected);
        assert!((value - expected).abs() <= 1e-9 * expected.abs().max(1.0));
    }
}
