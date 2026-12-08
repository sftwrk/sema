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

use crate::{MathError, MathValue};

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

fn ordered_real_samples(operation: &str, knots: &[f64], values: &[f64]) -> Result<(), MathError> {
    validate_samples(operation, knots.len(), values.len())?;
    guard_real_inputs(operation, knots, values)?;
    for index in 1..knots.len() {
        if knots[index] <= knots[index - 1] {
            return Err(MathError::DomainError {
                msg: format!("{operation} requires strictly increasing knots"),
            });
        }
    }
    Ok(())
}

fn interpolation_segment(operation: &str, knots: &[f64], query: f64) -> Result<usize, MathError> {
    if !query.is_finite() {
        return Err(MathError::NonFinite {
            what: format!("{operation} query"),
        });
    }
    if query < knots[0] || query > knots[knots.len() - 1] {
        return Err(MathError::DomainError {
            msg: format!("{operation} does not extrapolate outside the closed knot range"),
        });
    }
    if query == knots[knots.len() - 1] {
        return Ok(knots.len() - 2);
    }
    Ok(knots.partition_point(|knot| *knot <= query) - 1)
}

/// Evaluate bounded piecewise-linear interpolation without extrapolation.
pub fn linear_interpolate(knots: &[f64], values: &[f64], query: f64) -> Result<f64, MathError> {
    const OPERATION: &str = "linear_interpolate";
    ordered_real_samples(OPERATION, knots, values)?;
    if knots.len() == 1 {
        return (query == knots[0])
            .then_some(values[0])
            .ok_or_else(|| MathError::DomainError {
                msg: "linear_interpolate with one sample is defined only at its knot".into(),
            });
    }
    let segment = interpolation_segment(OPERATION, knots, query)?;
    let weight = (query - knots[segment]) / (knots[segment + 1] - knots[segment]);
    guard_real(
        OPERATION,
        values[segment] + weight * (values[segment + 1] - values[segment]),
    )
}

/// Evaluate nearest-neighbor interpolation; exact midpoints choose the lower knot.
pub fn nearest_interpolate(knots: &[f64], values: &[f64], query: f64) -> Result<f64, MathError> {
    const OPERATION: &str = "nearest_interpolate";
    ordered_real_samples(OPERATION, knots, values)?;
    if knots.len() == 1 {
        return (query == knots[0])
            .then_some(values[0])
            .ok_or_else(|| MathError::DomainError {
                msg: "nearest_interpolate with one sample is defined only at its knot".into(),
            });
    }
    let segment = interpolation_segment(OPERATION, knots, query)?;
    let midpoint = knots[segment] + (knots[segment + 1] - knots[segment]) * 0.5;
    Ok(if query <= midpoint {
        values[segment]
    } else {
        values[segment + 1]
    })
}

/// Evaluate the natural cubic spline through strictly increasing finite samples.
pub fn cubic_spline(knots: &[f64], values: &[f64], query: f64) -> Result<f64, MathError> {
    const OPERATION: &str = "cubic_spline";
    ordered_real_samples(OPERATION, knots, values)?;
    if knots.len() < 2 {
        return Err(MathError::DomainError {
            msg: "cubic_spline requires at least two samples".into(),
        });
    }
    let segment = interpolation_segment(OPERATION, knots, query)?;
    if knots.len() == 2 {
        return linear_interpolate(knots, values, query);
    }

    let count = knots.len();
    let intervals = knots
        .windows(2)
        .map(|window| window[1] - window[0])
        .collect::<Vec<_>>();
    let mut lower_factor = vec![0.0; count];
    let mut diagonal = vec![0.0; count];
    for index in 1..count - 1 {
        let slope_right = (values[index + 1] - values[index]) / intervals[index];
        let slope_left = (values[index] - values[index - 1]) / intervals[index - 1];
        let pivot = 2.0 * (knots[index + 1] - knots[index - 1])
            - intervals[index - 1] * lower_factor[index - 1];
        if !pivot.is_finite() || pivot == 0.0 {
            return Err(MathError::DomainError {
                msg: "cubic_spline encountered a singular finite tridiagonal system".into(),
            });
        }
        lower_factor[index] = intervals[index] / pivot;
        diagonal[index] = guard_real(
            OPERATION,
            (6.0 * (slope_right - slope_left) - intervals[index - 1] * diagonal[index - 1]) / pivot,
        )?;
    }
    let mut second_derivatives = vec![0.0; count];
    for index in (0..count - 1).rev() {
        second_derivatives[index] = guard_real(
            OPERATION,
            diagonal[index] - lower_factor[index] * second_derivatives[index + 1],
        )?;
    }

    let width = intervals[segment];
    let left_weight = (knots[segment + 1] - query) / width;
    let right_weight = (query - knots[segment]) / width;
    guard_real(
        OPERATION,
        left_weight * values[segment]
            + right_weight * values[segment + 1]
            + ((left_weight.powi(3) - left_weight) * second_derivatives[segment]
                + (right_weight.powi(3) - right_weight) * second_derivatives[segment + 1])
                * width
                * width
                / 6.0,
    )
}

/// Evaluate an open-uniform scalar B-spline with de Boor's bounded algorithm.
pub fn bspline(control_points: &[f64], degree: i64, parameter: f64) -> Result<f64, MathError> {
    const OPERATION: &str = "bspline";
    if control_points.is_empty() || control_points.len() > MAX_INTERPOLATION_POINTS {
        return Err(MathError::ResourceLimit {
            msg: format!("bspline requires 1..={MAX_INTERPOLATION_POINTS} control points"),
        });
    }
    if control_points.iter().any(|value| !value.is_finite()) || !parameter.is_finite() {
        return Err(MathError::NonFinite {
            what: "bspline input".into(),
        });
    }
    let degree = usize::try_from(degree)
        .ok()
        .filter(|degree| *degree < control_points.len())
        .ok_or_else(|| MathError::DomainError {
            msg: "bspline degree must be in 0..control_points.len()".into(),
        })?;
    if !(0.0..=1.0).contains(&parameter) {
        return Err(MathError::DomainError {
            msg: "bspline parameter must be in the closed interval [0, 1]".into(),
        });
    }

    let last_control = control_points.len() - 1;
    let last_knot = last_control + degree + 1;
    let mut knots = vec![0.0; last_knot + 1];
    for (index, knot) in knots.iter_mut().enumerate() {
        if index > last_control {
            *knot = 1.0;
        } else if index > degree {
            *knot = (index - degree) as f64 / (last_control - degree + 1) as f64;
        }
    }
    let span = if parameter == 1.0 {
        last_control
    } else {
        (degree..=last_control)
            .find(|index| knots[*index] <= parameter && parameter < knots[*index + 1])
            .ok_or_else(|| MathError::DomainError {
                msg: format!("bspline parameter {parameter} has no open-uniform knot span"),
            })?
    };
    let mut work = (0..=degree)
        .map(|index| control_points[span - degree + index])
        .collect::<Vec<_>>();
    for level in 1..=degree {
        for index in (level..=degree).rev() {
            let knot_index = span - degree + index;
            let denominator = knots[knot_index + degree - level + 1] - knots[knot_index];
            let weight = if denominator == 0.0 {
                0.0
            } else {
                (parameter - knots[knot_index]) / denominator
            };
            work[index] = guard_real(
                OPERATION,
                (1.0 - weight) * work[index - 1] + weight * work[index],
            )?;
        }
    }
    Ok(work[degree])
}

/// Resample finite values onto an endpoint-preserving uniform index grid.
pub fn resample(values: &[f64], output_count: i64) -> Result<Vec<f64>, MathError> {
    const MAX_RESAMPLE_OUTPUT: usize = 1_000_000;
    if values.is_empty() || values.len() > MAX_RESAMPLE_OUTPUT {
        return Err(MathError::ResourceLimit {
            msg: format!("resample requires 1..={MAX_RESAMPLE_OUTPUT} input values"),
        });
    }
    if values.iter().any(|value| !value.is_finite()) {
        return Err(MathError::NonFinite {
            what: "resample input".into(),
        });
    }
    let output_count = usize::try_from(output_count)
        .ok()
        .filter(|count| (1..=MAX_RESAMPLE_OUTPUT).contains(count))
        .ok_or_else(|| MathError::ResourceLimit {
            msg: format!("resample output count must be in 1..={MAX_RESAMPLE_OUTPUT}"),
        })?;
    if output_count == 1 || values.len() == 1 {
        return Ok(vec![values[0]; output_count]);
    }
    (0..output_count)
        .map(|index| {
            let position = index as f64 * (values.len() - 1) as f64 / (output_count - 1) as f64;
            let left = position.floor() as usize;
            if left == values.len() - 1 {
                return Ok(values[left]);
            }
            let weight = position - left as f64;
            guard_real(
                "resample",
                values[left] + weight * (values[left + 1] - values[left]),
            )
        })
        .collect()
}

/// Interpolate scattered finite points with a Gaussian radial-basis system.
pub fn rbf_interpolate(
    points: &[Vec<f64>],
    values: &[f64],
    query: &[f64],
    epsilon: f64,
) -> Result<f64, MathError> {
    const OPERATION: &str = "rbf_interpolate";
    validate_samples(OPERATION, points.len(), values.len())?;
    let dimension = query.len();
    if dimension == 0 || dimension > MAX_INTERPOLATION_POINTS {
        return Err(MathError::ResourceLimit {
            msg: format!("rbf_interpolate dimension must be in 1..={MAX_INTERPOLATION_POINTS}"),
        });
    }
    if !epsilon.is_finite() || epsilon <= 0.0 {
        return Err(MathError::DomainError {
            msg: "rbf_interpolate epsilon must be positive and finite".into(),
        });
    }
    if query.iter().chain(values).any(|value| !value.is_finite())
        || points
            .iter()
            .any(|point| point.len() != dimension || point.iter().any(|value| !value.is_finite()))
    {
        return Err(MathError::ShapeError {
            expected: "matching nonempty finite-real point dimensions and finite values".into(),
            got: "invalid scattered samples".into(),
        });
    }
    for right in 1..points.len() {
        if points[..right].contains(&points[right]) {
            return Err(MathError::DomainError {
                msg: "rbf_interpolate requires distinct sample points".into(),
            });
        }
    }
    let kernel = |left: &[f64], right: &[f64]| -> Result<f64, MathError> {
        let squared_distance = left
            .iter()
            .zip(right)
            .map(|(left, right)| (left - right).powi(2))
            .sum::<f64>();
        guard_real(OPERATION, (-(epsilon * epsilon) * squared_distance).exp())
    };
    let mut matrix = Vec::with_capacity(points.len() * points.len());
    for left in points {
        for right in points {
            matrix.push(kernel(left, right)?);
        }
    }
    let solution = crate::matrix::solve(
        &MathValue::Matrix {
            rows: points.len(),
            cols: points.len(),
            data: matrix,
        },
        &MathValue::Vector(values.to_vec()),
    )?;
    let MathValue::Vector(weights) = solution else {
        unreachable!("dense real solve returns a vector for a vector right-hand side")
    };
    let mut result = 0.0;
    let mut compensation = 0.0;
    for (weight, point) in weights.iter().zip(points) {
        let term = weight * kernel(point, query)?;
        let adjusted = term - compensation;
        let next = result + adjusted;
        compensation = (next - result) - adjusted;
        result = next;
    }
    guard_real(OPERATION, result)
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
