//! Bounded finite-real descriptive and information statistics.

use crate::MathError;

pub const MAX_STATISTIC_SAMPLES: usize = 1_000_000;
const SIMPLEX_TOLERANCE: f64 = 1e-12;

fn checked_series<'a>(name: &str, values: &'a [f64]) -> Result<&'a [f64], MathError> {
    if values.is_empty() {
        return Err(MathError::DomainError {
            msg: format!("{name} expects a non-empty sample"),
        });
    }
    if values.len() > MAX_STATISTIC_SAMPLES {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "{name} sample length {} exceeds {MAX_STATISTIC_SAMPLES}",
                values.len()
            ),
        });
    }
    if values.iter().any(|value| !value.is_finite()) {
        return Err(MathError::NonFinite {
            what: format!("{name} input"),
        });
    }
    Ok(values)
}

fn checked_pair<'a>(
    name: &str,
    left: &'a [f64],
    right: &'a [f64],
) -> Result<(&'a [f64], &'a [f64]), MathError> {
    let left = checked_series(name, left)?;
    let right = checked_series(name, right)?;
    if left.len() != right.len() {
        return Err(MathError::ShapeError {
            expected: "equal-length non-empty samples".into(),
            got: format!("lengths {} and {}", left.len(), right.len()),
        });
    }
    Ok((left, right))
}

fn compensated_sum(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, correction) = values.fold((0.0, 0.0), |(sum, correction), value| {
        let next = sum + value;
        let correction = if sum.abs() >= value.abs() {
            correction + (sum - next) + value
        } else {
            correction + (value - next) + sum
        };
        (next, correction)
    });
    sum + correction
}

fn scale(values: &[f64]) -> f64 {
    values.iter().map(|value| value.abs()).fold(0.0, f64::max)
}

fn checked_result(name: &str, value: f64) -> Result<f64, MathError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::NonFinite {
            what: format!("{name} result"),
        })
    }
}

/// Empirical mean with deterministic scaled compensated summation.
pub fn mean(values: &[f64]) -> Result<f64, MathError> {
    let values = checked_series("mean", values)?;
    checked_result("mean", finite_mean(values))
}

fn finite_mean(values: &[f64]) -> f64 {
    let direct = compensated_sum(values.iter().copied());
    if direct.is_finite() {
        return direct / values.len() as f64;
    }
    let scale = scale(values);
    if scale == 0.0 {
        return 0.0;
    }
    let normalized =
        compensated_sum(values.iter().map(|value| value / scale)) / values.len() as f64;
    normalized.clamp(-1.0, 1.0) * scale
}

fn scaled_population_moments(values: &[f64]) -> (f64, f64) {
    let mean = finite_mean(values);
    let deviation_scale = values
        .iter()
        .map(|value| (value - mean).abs())
        .fold(0.0, f64::max);
    if deviation_scale == 0.0 {
        return (0.0, 0.0);
    }
    if deviation_scale.is_finite() {
        let sum_squares = compensated_sum(
            values
                .iter()
                .map(|value| ((value - mean) / deviation_scale).powi(2)),
        );
        return (
            deviation_scale,
            (sum_squares / values.len() as f64).max(0.0),
        );
    }
    let scale = scale(values);
    let normalized_mean =
        compensated_sum(values.iter().map(|value| value / scale)) / values.len() as f64;
    let sum_squares = compensated_sum(
        values
            .iter()
            .map(|value| (value / scale - normalized_mean).powi(2)),
    );
    (scale, (sum_squares / values.len() as f64).max(0.0))
}

/// Population variance (`ddof=0`) over a finite non-empty sample.
pub fn variance(values: &[f64]) -> Result<f64, MathError> {
    let values = checked_series("variance", values)?;
    let (scale, normalized_variance) = scaled_population_moments(values);
    let standard_deviation = normalized_variance.sqrt() * scale;
    checked_result("variance", standard_deviation * standard_deviation)
}

/// Population standard deviation (`ddof=0`).
pub fn standard_deviation(values: &[f64]) -> Result<f64, MathError> {
    let values = checked_series("std", values)?;
    let (scale, normalized_variance) = scaled_population_moments(values);
    checked_result("std", normalized_variance.sqrt() * scale)
}

fn paired_moments(left: &[f64], right: &[f64]) -> (f64, f64, f64, f64, f64) {
    let left_mean = finite_mean(left);
    let right_mean = finite_mean(right);
    let mut left_scale = left
        .iter()
        .map(|value| (value - left_mean).abs())
        .fold(0.0, f64::max);
    let mut right_scale = right
        .iter()
        .map(|value| (value - right_mean).abs())
        .fold(0.0, f64::max);
    let use_input_scale = !left_scale.is_finite() || !right_scale.is_finite();
    if use_input_scale {
        left_scale = scale(left);
        right_scale = scale(right);
    }
    let normalized_left = |value: f64| {
        if left_scale == 0.0 {
            0.0
        } else if use_input_scale {
            value / left_scale
        } else {
            (value - left_mean) / left_scale
        }
    };
    let normalized_right = |value: f64| {
        if right_scale == 0.0 {
            0.0
        } else if use_input_scale {
            value / right_scale
        } else {
            (value - right_mean) / right_scale
        }
    };
    let left_mean = if use_input_scale {
        compensated_sum(left.iter().copied().map(normalized_left)) / left.len() as f64
    } else {
        0.0
    };
    let right_mean = if use_input_scale {
        compensated_sum(right.iter().copied().map(normalized_right)) / right.len() as f64
    } else {
        0.0
    };
    let left_squares = compensated_sum(
        left.iter()
            .map(|value| (normalized_left(*value) - left_mean).powi(2)),
    );
    let right_squares = compensated_sum(
        right
            .iter()
            .map(|value| (normalized_right(*value) - right_mean).powi(2)),
    );
    let co_moment = compensated_sum(left.iter().zip(right).map(|(left, right)| {
        (normalized_left(*left) - left_mean) * (normalized_right(*right) - right_mean)
    }));
    (
        left_scale,
        right_scale,
        left_squares.max(0.0),
        right_squares.max(0.0),
        co_moment,
    )
}

/// Population covariance (`ddof=0`) for equal-length samples.
pub fn covariance(left: &[f64], right: &[f64]) -> Result<f64, MathError> {
    let (left, right) = checked_pair("covariance", left, right)?;
    let (left_scale, right_scale, _, _, co_moment) = paired_moments(left, right);
    let normalized = co_moment / left.len() as f64;
    checked_result("covariance", normalized * left_scale * right_scale)
}

/// Pearson population correlation; constant samples are undefined.
pub fn correlation(left: &[f64], right: &[f64]) -> Result<f64, MathError> {
    let (left, right) = checked_pair("correlation", left, right)?;
    let (_, _, left_squares, right_squares, co_moment) = paired_moments(left, right);
    if left_squares == 0.0 || right_squares == 0.0 {
        return Err(MathError::DomainError {
            msg: "correlation is undefined for a zero-variance sample".into(),
        });
    }
    checked_result(
        "correlation",
        (co_moment / (left_squares.sqrt() * right_squares.sqrt())).clamp(-1.0, 1.0),
    )
}

fn checked_simplex<'a>(name: &str, values: &'a [f64]) -> Result<&'a [f64], MathError> {
    let values = checked_series(name, values)?;
    let total = compensated_sum(values.iter().copied());
    if values.iter().any(|value| *value < 0.0)
        || !total.is_finite()
        || (total - 1.0).abs() > SIMPLEX_TOLERANCE
    {
        return Err(MathError::DomainError {
            msg: format!(
                "{name} expects a nonnegative probability simplex summing to 1 within {SIMPLEX_TOLERANCE:e}"
            ),
        });
    }
    Ok(values)
}

/// Shannon entropy in nats under a strict probability-simplex contract.
pub fn entropy(probabilities: &[f64]) -> Result<f64, MathError> {
    let probabilities = checked_simplex("entropy", probabilities)?;
    checked_result(
        "entropy",
        -compensated_sum(
            probabilities
                .iter()
                .filter(|probability| **probability > 0.0)
                .map(|probability| probability * probability.ln()),
        ),
    )
}

/// Cross entropy in nats; finite-result profile rejects positive mass over zero support.
pub fn cross_entropy(left: &[f64], right: &[f64]) -> Result<f64, MathError> {
    let (left, right) = checked_pair("cross_entropy", left, right)?;
    let left = checked_simplex("cross_entropy left", left)?;
    let right = checked_simplex("cross_entropy right", right)?;
    if left
        .iter()
        .zip(right)
        .any(|(left, right)| *left > 0.0 && *right == 0.0)
    {
        return Err(MathError::DomainError {
            msg: "cross_entropy is infinite where positive mass has zero support".into(),
        });
    }
    checked_result(
        "cross_entropy",
        compensated_sum(
            left.iter()
                .zip(right)
                .filter(|(left, _)| **left > 0.0)
                .map(|(left, right)| -left * right.ln()),
        ),
    )
}

/// Kullback-Leibler divergence in nats under the same finite-result profile.
pub fn kl_divergence(left: &[f64], right: &[f64]) -> Result<f64, MathError> {
    let (left, right) = checked_pair("kl_divergence", left, right)?;
    let left = checked_simplex("kl_divergence left", left)?;
    let right = checked_simplex("kl_divergence right", right)?;
    if left
        .iter()
        .zip(right)
        .any(|(left, right)| *left > 0.0 && *right == 0.0)
    {
        return Err(MathError::DomainError {
            msg: "kl_divergence is infinite where positive mass has zero support".into(),
        });
    }
    checked_result(
        "kl_divergence",
        compensated_sum(
            left.iter()
                .zip(right)
                .filter(|(left, _)| **left > 0.0)
                .map(|(left, right)| left * (left / right).ln()),
        )
        .max(0.0),
    )
}

/// Jensen-Shannon divergence in nats, defined through the shared KL kernel.
pub fn js_divergence(left: &[f64], right: &[f64]) -> Result<f64, MathError> {
    let (left, right) = checked_pair("js_divergence", left, right)?;
    let left = checked_simplex("js_divergence left", left)?;
    let right = checked_simplex("js_divergence right", right)?;
    let midpoint = left
        .iter()
        .zip(right)
        .map(|(left, right)| (left + right) * 0.5)
        .collect::<Vec<_>>();
    checked_result(
        "js_divergence",
        (kl_divergence(left, &midpoint)? + kl_divergence(right, &midpoint)?) * 0.5,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptive_contract_is_population_and_typed() {
        assert_eq!(mean(&[1.0, 2.0, 3.0]).unwrap(), 2.0);
        assert_eq!(variance(&[1.0, 2.0, 3.0]).unwrap(), 2.0 / 3.0);
        assert_eq!(covariance(&[1.0, 2.0], &[2.0, 4.0]).unwrap(), 0.5);
        assert!((correlation(&[1.0, 2.0], &[2.0, 4.0]).unwrap() - 1.0).abs() < 1e-15);
        assert!(matches!(mean(&[]), Err(MathError::DomainError { .. })));
        assert!(matches!(
            correlation(&[1.0, 1.0], &[2.0, 3.0]),
            Err(MathError::DomainError { .. })
        ));
    }

    #[test]
    fn information_contract_is_strict_and_finite() {
        let p = [0.25, 0.75];
        let q = [0.5, 0.5];
        assert!(entropy(&p).unwrap() > 0.0);
        assert!(cross_entropy(&p, &q).unwrap() > 0.0);
        assert!(kl_divergence(&p, &q).unwrap() > 0.0);
        assert!(js_divergence(&p, &q).unwrap() > 0.0);
        assert!(matches!(
            entropy(&[f64::NAN]),
            Err(MathError::NonFinite { .. })
        ));
        assert!(matches!(
            kl_divergence(&[1.0, 0.0], &[0.0, 1.0]),
            Err(MathError::DomainError { .. })
        ));
        for invalid in [[f64::MAX, f64::MAX], [1e308, 1e308]] {
            assert!(matches!(
                checked_simplex("test", &invalid),
                Err(MathError::DomainError { .. })
            ));
            assert!(matches!(
                cross_entropy(&[1.0, 0.0], &invalid),
                Err(MathError::DomainError { .. })
            ));
            assert!(matches!(
                kl_divergence(&[1.0, 0.0], &invalid),
                Err(MathError::DomainError { .. })
            ));
        }
    }

    #[test]
    fn work_and_overflow_boundaries_fail_closed() {
        assert_eq!(mean(&[f64::MAX, f64::MAX]).unwrap(), f64::MAX);
        assert!(matches!(
            variance(&[-f64::MAX, f64::MAX]),
            Err(MathError::NonFinite { .. })
        ));
        let oversized = vec![0.0; MAX_STATISTIC_SAMPLES + 1];
        assert!(matches!(
            mean(&oversized),
            Err(MathError::ResourceLimit { .. })
        ));
    }
}
