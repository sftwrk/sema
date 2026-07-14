//! Bounded finite-real regression and classical hypothesis tests.
//!
//! Every public result is finite and includes its two-sided p-value where the
//! statistic has one. Degenerate data fails typed instead of leaking NaN.

use crate::{normal_cdf, MathError};

const MAX_OBSERVATIONS: usize = 1_000_000;
const MAX_RANK_OBSERVATIONS: usize = 100_000;
const MAX_SPECIAL_ITERATIONS: usize = 10_000;
const SPECIAL_EPSILON: f64 = 3.0e-14;
const SPECIAL_FLOOR: f64 = 1.0e-300;

type R<T> = Result<T, MathError>;

#[derive(Default)]
struct Compensated {
    sum: f64,
    correction: f64,
}

impl Compensated {
    fn add(&mut self, value: f64, operation: &str) -> R<()> {
        finite(value, operation)?;
        let next = self.sum + value;
        if self.sum.abs() >= value.abs() {
            self.correction += (self.sum - next) + value;
        } else {
            self.correction += (value - next) + self.sum;
        }
        self.sum = next;
        if self.sum.is_finite() && self.correction.is_finite() {
            Ok(())
        } else {
            Err(nonfinite(operation))
        }
    }

    fn finish(self, operation: &str) -> R<f64> {
        finite(self.sum + self.correction, operation)
    }
}

fn finite(value: f64, operation: &str) -> R<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(nonfinite(operation))
    }
}

fn nonfinite(operation: &str) -> MathError {
    MathError::NonFinite {
        what: format!("{operation} produced or received a non-finite value"),
    }
}

fn samples<'a>(values: &'a [f64], minimum: usize, operation: &str) -> R<&'a [f64]> {
    if values.len() < minimum {
        return Err(MathError::ShapeError {
            expected: format!("at least {minimum} observations"),
            got: values.len().to_string(),
        });
    }
    if values.len() > MAX_OBSERVATIONS {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} exceeds {MAX_OBSERVATIONS} observations"),
        });
    }
    if values.iter().any(|value| !value.is_finite()) {
        return Err(nonfinite(operation));
    }
    Ok(values)
}

fn paired<'a>(
    left: &'a [f64],
    right: &'a [f64],
    minimum: usize,
    operation: &str,
) -> R<(&'a [f64], &'a [f64])> {
    samples(left, minimum, operation)?;
    samples(right, minimum, operation)?;
    if left.len() != right.len() {
        return Err(MathError::ShapeError {
            expected: "equal-length observation vectors".into(),
            got: format!("{} and {}", left.len(), right.len()),
        });
    }
    Ok((left, right))
}

fn mean(values: &[f64], operation: &str) -> R<f64> {
    let mut sum = Compensated::default();
    for value in values {
        sum.add(*value, operation)?;
    }
    finite(sum.finish(operation)? / values.len() as f64, operation)
}

fn mean_sample_variance(values: &[f64], operation: &str) -> R<(f64, f64)> {
    samples(values, 2, operation)?;
    let average = mean(values, operation)?;
    let mut squared = Compensated::default();
    for value in values {
        let delta = *value - average;
        squared.add(finite(delta * delta, operation)?, operation)?;
    }
    let variance = finite(
        squared.finish(operation)? / (values.len() - 1) as f64,
        operation,
    )?;
    Ok((average, variance))
}

fn positive_variance(variance: f64, operation: &str) -> R<f64> {
    if variance > 0.0 {
        Ok(variance)
    } else {
        Err(MathError::DomainError {
            msg: format!("{operation} requires positive sample variance"),
        })
    }
}

fn bounded_probability(value: f64, operation: &str) -> R<f64> {
    finite(value, operation).map(|value| value.clamp(0.0, 1.0))
}

fn beta_fraction(a: f64, b: f64, x: f64, operation: &str) -> R<f64> {
    let mut qab = a + b;
    let mut qap = a + 1.0;
    let mut qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < SPECIAL_FLOOR {
        d = SPECIAL_FLOOR;
    }
    d = 1.0 / d;
    let mut result = d;
    for iteration in 1..=MAX_SPECIAL_ITERATIONS {
        let m = iteration as f64;
        let m2 = 2.0 * m;
        let mut coefficient = m * (b - m) * x / ((qam + m2) * (a + m2));
        d = 1.0 + coefficient * d;
        if d.abs() < SPECIAL_FLOOR {
            d = SPECIAL_FLOOR;
        }
        c = 1.0 + coefficient / c;
        if c.abs() < SPECIAL_FLOOR {
            c = SPECIAL_FLOOR;
        }
        d = 1.0 / d;
        result *= d * c;
        coefficient = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2));
        d = 1.0 + coefficient * d;
        if d.abs() < SPECIAL_FLOOR {
            d = SPECIAL_FLOOR;
        }
        c = 1.0 + coefficient / c;
        if c.abs() < SPECIAL_FLOOR {
            c = SPECIAL_FLOOR;
        }
        d = 1.0 / d;
        let delta = d * c;
        result = finite(result * delta, operation)?;
        if (delta - 1.0).abs() <= SPECIAL_EPSILON {
            return Ok(result);
        }
        qab = finite(qab, operation)?;
        qap = finite(qap, operation)?;
        qam = finite(qam, operation)?;
    }
    Err(MathError::Diverged {
        residual: SPECIAL_EPSILON,
    })
}

fn regularized_beta(x: f64, a: f64, b: f64, operation: &str) -> R<f64> {
    if !(a > 0.0 && b > 0.0 && (0.0..=1.0).contains(&x)) {
        return Err(MathError::DomainError {
            msg: format!("{operation} received invalid incomplete-beta parameters"),
        });
    }
    if x == 0.0 || x == 1.0 {
        return Ok(x);
    }
    let front = finite(
        (libm::lgamma(a + b) - libm::lgamma(a) - libm::lgamma(b) + a * x.ln() + b * (-x).ln_1p())
            .exp(),
        operation,
    )?;
    let value = if x < (a + 1.0) / (a + b + 2.0) {
        front * beta_fraction(a, b, x, operation)? / a
    } else {
        1.0 - front * beta_fraction(b, a, 1.0 - x, operation)? / b
    };
    bounded_probability(value, operation)
}

fn regularized_gamma_q(a: f64, x: f64, operation: &str) -> R<f64> {
    if !(a > 0.0 && x >= 0.0) {
        return Err(MathError::DomainError {
            msg: format!("{operation} received invalid incomplete-gamma parameters"),
        });
    }
    if x == 0.0 {
        return Ok(1.0);
    }
    let front = finite((-x + a * x.ln() - libm::lgamma(a)).exp(), operation)?;
    if x < a + 1.0 {
        let mut term = 1.0 / a;
        let mut sum = term;
        let mut denominator = a;
        for _ in 1..=MAX_SPECIAL_ITERATIONS {
            denominator += 1.0;
            term *= x / denominator;
            sum = finite(sum + term, operation)?;
            if term.abs() <= sum.abs() * SPECIAL_EPSILON {
                return bounded_probability(1.0 - sum * front, operation);
            }
        }
    } else {
        let mut b = x + 1.0 - a;
        let mut c = 1.0 / SPECIAL_FLOOR;
        let mut d = 1.0 / b;
        let mut result = d;
        for iteration in 1..=MAX_SPECIAL_ITERATIONS {
            let index = iteration as f64;
            let coefficient = -index * (index - a);
            b += 2.0;
            d = coefficient * d + b;
            if d.abs() < SPECIAL_FLOOR {
                d = SPECIAL_FLOOR;
            }
            c = b + coefficient / c;
            if c.abs() < SPECIAL_FLOOR {
                c = SPECIAL_FLOOR;
            }
            d = 1.0 / d;
            let delta = d * c;
            result = finite(result * delta, operation)?;
            if (delta - 1.0).abs() <= SPECIAL_EPSILON {
                return bounded_probability(result * front, operation);
            }
        }
    }
    Err(MathError::Diverged {
        residual: SPECIAL_EPSILON,
    })
}

fn t_two_sided(statistic: f64, degrees_of_freedom: f64, operation: &str) -> R<f64> {
    if statistic.is_infinite() {
        return Ok(0.0);
    }
    let squared = finite(statistic * statistic, operation)?;
    regularized_beta(
        degrees_of_freedom / (degrees_of_freedom + squared),
        degrees_of_freedom * 0.5,
        0.5,
        operation,
    )
}

fn chi_square_survival(statistic: f64, degrees_of_freedom: f64, operation: &str) -> R<f64> {
    regularized_gamma_q(degrees_of_freedom * 0.5, statistic * 0.5, operation)
}

fn f_survival(statistic: f64, numerator_df: f64, denominator_df: f64, operation: &str) -> R<f64> {
    regularized_beta(
        denominator_df / (denominator_df + numerator_df * statistic),
        denominator_df * 0.5,
        numerator_df * 0.5,
        operation,
    )
}

/// `[slope, intercept, r, two_sided_p, slope_stderr, intercept_stderr]`.
pub fn linear_regression(xs: &[f64], ys: &[f64]) -> R<[f64; 6]> {
    let operation = "linear_regression";
    let (xs, ys) = paired(xs, ys, 3, operation)?;
    let x_mean = mean(xs, operation)?;
    let y_mean = mean(ys, operation)?;
    let mut xx = Compensated::default();
    let mut yy = Compensated::default();
    let mut xy = Compensated::default();
    for (x, y) in xs.iter().zip(ys) {
        let dx = *x - x_mean;
        let dy = *y - y_mean;
        xx.add(finite(dx * dx, operation)?, operation)?;
        yy.add(finite(dy * dy, operation)?, operation)?;
        xy.add(finite(dx * dy, operation)?, operation)?;
    }
    let xx = positive_variance(xx.finish(operation)?, operation)?;
    let yy = yy.finish(operation)?.max(0.0);
    let xy = xy.finish(operation)?;
    let slope = finite(xy / xx, operation)?;
    let intercept = finite(y_mean - slope * x_mean, operation)?;
    let correlation = if yy == 0.0 {
        0.0
    } else {
        finite(xy / finite((xx * yy).sqrt(), operation)?, operation)?.clamp(-1.0, 1.0)
    };
    let degrees_of_freedom = (xs.len() - 2) as f64;
    let complement = (1.0 - correlation) * (1.0 + correlation);
    let statistic = if complement == 0.0 {
        correlation.signum() * f64::INFINITY
    } else {
        correlation * (degrees_of_freedom / complement).sqrt()
    };
    let p_value = t_two_sided(statistic, degrees_of_freedom, operation)?;
    let slope_stderr = finite(
        (complement.max(0.0) * yy / xx / degrees_of_freedom).sqrt(),
        operation,
    )?;
    let intercept_stderr = finite(
        slope_stderr * (xx / xs.len() as f64 + x_mean * x_mean).sqrt(),
        operation,
    )?;
    Ok([
        slope,
        intercept,
        correlation,
        p_value,
        slope_stderr,
        intercept_stderr,
    ])
}

/// Pearson product-moment correlation and two-sided p-value.
pub fn pearson_test(left: &[f64], right: &[f64]) -> R<[f64; 2]> {
    let operation = "pearson_test";
    let (left, right) = paired(left, right, 3, operation)?;
    let left_mean = mean(left, operation)?;
    let right_mean = mean(right, operation)?;
    let mut left_squared = Compensated::default();
    let mut right_squared = Compensated::default();
    let mut products = Compensated::default();
    for (left, right) in left.iter().zip(right) {
        let left = *left - left_mean;
        let right = *right - right_mean;
        left_squared.add(finite(left * left, operation)?, operation)?;
        right_squared.add(finite(right * right, operation)?, operation)?;
        products.add(finite(left * right, operation)?, operation)?;
    }
    let left_squared = positive_variance(left_squared.finish(operation)?, operation)?;
    let right_squared = positive_variance(right_squared.finish(operation)?, operation)?;
    let correlation = finite(
        products.finish(operation)? / (left_squared * right_squared).sqrt(),
        operation,
    )?
    .clamp(-1.0, 1.0);
    let degrees_of_freedom = (left.len() - 2) as f64;
    let complement = (1.0 - correlation) * (1.0 + correlation);
    let statistic = if complement == 0.0 {
        correlation.signum() * f64::INFINITY
    } else {
        correlation * (degrees_of_freedom / complement).sqrt()
    };
    Ok([
        correlation,
        t_two_sided(statistic, degrees_of_freedom, operation)?,
    ])
}

fn ranks(values: &[f64], operation: &str) -> R<Vec<f64>> {
    samples(values, 3, operation)?;
    if values.len() > MAX_RANK_OBSERVATIONS {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} exceeds {MAX_RANK_OBSERVATIONS} sortable observations"),
        });
    }
    let mut order = values.iter().copied().enumerate().collect::<Vec<_>>();
    order.sort_unstable_by(|left, right| left.1.total_cmp(&right.1));
    let mut output = vec![0.0; values.len()];
    let mut start = 0usize;
    while start < order.len() {
        let mut end = start + 1;
        while end < order.len() && order[end].1 == order[start].1 {
            end += 1;
        }
        let rank = (start + end + 1) as f64 * 0.5;
        for (index, _) in &order[start..end] {
            output[*index] = rank;
        }
        start = end;
    }
    Ok(output)
}

/// Spearman rank correlation with average ties and asymptotic two-sided p-value.
pub fn spearman_test(left: &[f64], right: &[f64]) -> R<[f64; 2]> {
    let operation = "spearman_test";
    paired(left, right, 3, operation)?;
    pearson_test(&ranks(left, operation)?, &ranks(right, operation)?)
}

/// One-sample Student t statistic, two-sided p-value, and degrees of freedom.
pub fn t_test_1samp(values: &[f64], expected_mean: f64) -> R<[f64; 3]> {
    let operation = "t_test_1samp";
    finite(expected_mean, operation)?;
    let (average, variance) = mean_sample_variance(values, operation)?;
    let variance = positive_variance(variance, operation)?;
    let degrees_of_freedom = (values.len() - 1) as f64;
    let statistic = finite(
        (average - expected_mean) / (variance / values.len() as f64).sqrt(),
        operation,
    )?;
    Ok([
        statistic,
        t_two_sided(statistic, degrees_of_freedom, operation)?,
        degrees_of_freedom,
    ])
}

/// Welch independent-samples t statistic, two-sided p-value, and effective dof.
pub fn t_test_ind(left: &[f64], right: &[f64]) -> R<[f64; 3]> {
    let operation = "t_test_ind";
    let (left_mean, left_variance) = mean_sample_variance(left, operation)?;
    let (right_mean, right_variance) = mean_sample_variance(right, operation)?;
    let left_scaled = left_variance / left.len() as f64;
    let right_scaled = right_variance / right.len() as f64;
    let total = positive_variance(finite(left_scaled + right_scaled, operation)?, operation)?;
    let denominator = left_scaled * left_scaled / (left.len() - 1) as f64
        + right_scaled * right_scaled / (right.len() - 1) as f64;
    let degrees_of_freedom = finite(
        total * total / positive_variance(denominator, operation)?,
        operation,
    )?;
    let statistic = finite((left_mean - right_mean) / total.sqrt(), operation)?;
    Ok([
        statistic,
        t_two_sided(statistic, degrees_of_freedom, operation)?,
        degrees_of_freedom,
    ])
}

/// Paired-samples t statistic, two-sided p-value, and degrees of freedom.
pub fn t_test_rel(left: &[f64], right: &[f64]) -> R<[f64; 3]> {
    let operation = "t_test_rel";
    let (left, right) = paired(left, right, 2, operation)?;
    let differences = left
        .iter()
        .zip(right)
        .map(|(left, right)| finite(left - right, operation))
        .collect::<R<Vec<_>>>()?;
    t_test_1samp(&differences, 0.0)
}

/// Pearson chi-square goodness-of-fit statistic, survival probability, and dof.
pub fn chi_square_test(observed: &[f64], expected: &[f64]) -> R<[f64; 3]> {
    let operation = "chi_square_test";
    let (observed, expected) = paired(observed, expected, 2, operation)?;
    if observed.iter().any(|value| *value < 0.0) || expected.iter().any(|value| *value <= 0.0) {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires observed >= 0 and expected > 0"),
        });
    }
    let observed_sum = mean(observed, operation)? * observed.len() as f64;
    let expected_sum = mean(expected, operation)? * expected.len() as f64;
    let sum_tolerance = 64.0 * f64::EPSILON * observed_sum.abs().max(expected_sum.abs()).max(1.0);
    if (observed_sum - expected_sum).abs() > sum_tolerance {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires equal observed and expected totals"),
        });
    }
    let mut statistic = Compensated::default();
    for (observed, expected) in observed.iter().zip(expected) {
        let residual = observed - expected;
        statistic.add(
            finite(residual * residual / expected, operation)?,
            operation,
        )?;
    }
    let statistic = statistic.finish(operation)?;
    let degrees_of_freedom = (observed.len() - 1) as f64;
    Ok([
        statistic,
        chi_square_survival(statistic, degrees_of_freedom, operation)?,
        degrees_of_freedom,
    ])
}

/// Classical one-way ANOVA F statistic, survival probability, and both dof.
pub fn anova_oneway(groups: &[Vec<f64>]) -> R<[f64; 4]> {
    let operation = "anova_oneway";
    if groups.len() < 2 {
        return Err(MathError::ShapeError {
            expected: "at least two nonempty groups".into(),
            got: groups.len().to_string(),
        });
    }
    let total_count = groups.iter().try_fold(0usize, |total, group| {
        samples(group, 1, operation)?;
        total
            .checked_add(group.len())
            .ok_or_else(|| MathError::ResourceLimit {
                msg: format!("{operation} observation count overflow"),
            })
    })?;
    if total_count > MAX_OBSERVATIONS {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} exceeds {MAX_OBSERVATIONS} observations"),
        });
    }
    if total_count <= groups.len() {
        return Err(MathError::ShapeError {
            expected: "more observations than groups".into(),
            got: total_count.to_string(),
        });
    }
    let mut total = Compensated::default();
    for group in groups {
        for value in group {
            total.add(*value, operation)?;
        }
    }
    let grand_mean = total.finish(operation)? / total_count as f64;
    let mut between = Compensated::default();
    let mut within = Compensated::default();
    for group in groups {
        let group_mean = mean(group, operation)?;
        between.add(
            finite(
                group.len() as f64 * (group_mean - grand_mean).powi(2),
                operation,
            )?,
            operation,
        )?;
        for value in group {
            within.add(finite((value - group_mean).powi(2), operation)?, operation)?;
        }
    }
    let numerator_df = (groups.len() - 1) as f64;
    let denominator_df = (total_count - groups.len()) as f64;
    let within_mean = positive_variance(within.finish(operation)? / denominator_df, operation)?;
    let statistic = finite(
        between.finish(operation)? / numerator_df / within_mean,
        operation,
    )?;
    Ok([
        statistic,
        f_survival(statistic, numerator_df, denominator_df, operation)?,
        numerator_df,
        denominator_df,
    ])
}

/// Mann-Whitney U for the first sample and a tie-corrected asymptotic p-value.
pub fn mann_whitney_u(left: &[f64], right: &[f64]) -> R<[f64; 2]> {
    let operation = "mann_whitney_u";
    samples(left, 1, operation)?;
    samples(right, 1, operation)?;
    let total = left
        .len()
        .checked_add(right.len())
        .ok_or_else(|| MathError::ResourceLimit {
            msg: format!("{operation} observation count overflow"),
        })?;
    if total > MAX_RANK_OBSERVATIONS {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} exceeds {MAX_RANK_OBSERVATIONS} sortable observations"),
        });
    }
    let mut combined = left
        .iter()
        .copied()
        .map(|value| (value, true))
        .chain(right.iter().copied().map(|value| (value, false)))
        .collect::<Vec<_>>();
    combined.sort_unstable_by(|left, right| left.0.total_cmp(&right.0));
    let mut rank_sum = 0.0;
    let mut tie_sum = 0.0;
    let mut start = 0usize;
    while start < combined.len() {
        let mut end = start + 1;
        while end < combined.len() && combined[end].0 == combined[start].0 {
            end += 1;
        }
        let rank = (start + end + 1) as f64 * 0.5;
        rank_sum += rank
            * combined[start..end]
                .iter()
                .filter(|(_, is_left)| *is_left)
                .count() as f64;
        let tie = (end - start) as f64;
        tie_sum += tie * tie * tie - tie;
        start = end;
    }
    let left_size = left.len() as f64;
    let right_size = right.len() as f64;
    let u_left = rank_sum - left_size * (left_size + 1.0) * 0.5;
    let mean = left_size * right_size * 0.5;
    let total = total as f64;
    let variance =
        left_size * right_size / 12.0 * ((total + 1.0) - tie_sum / (total * (total - 1.0)));
    let variance = positive_variance(variance, operation)?;
    let u_for_p = u_left.max(left_size * right_size - u_left);
    let z = (u_for_p - mean - 0.5) / variance.sqrt();
    let p_value = bounded_probability(2.0 * (1.0 - normal_cdf(z, 0.0, 1.0)?), operation)?;
    Ok([u_left, p_value])
}

/// One-sample Kolmogorov-Smirnov statistic against a Normal CDF and asymptotic p-value.
pub fn ks_normal_test(values: &[f64], location: f64, scale: f64) -> R<[f64; 2]> {
    let operation = "ks_normal_test";
    samples(values, 1, operation)?;
    finite(location, operation)?;
    if !(scale.is_finite() && scale > 0.0) {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires finite scale > 0"),
        });
    }
    if values.len() > MAX_RANK_OBSERVATIONS {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} exceeds {MAX_RANK_OBSERVATIONS} sortable observations"),
        });
    }
    let mut ordered = values.to_vec();
    ordered.sort_unstable_by(f64::total_cmp);
    let count = ordered.len() as f64;
    let mut statistic = 0.0_f64;
    for (index, value) in ordered.iter().enumerate() {
        let cdf = normal_cdf(*value, location, scale)?;
        let upper = (index + 1) as f64 / count - cdf;
        let lower = cdf - index as f64 / count;
        statistic = statistic.max(upper).max(lower);
    }
    let scaled = count.sqrt() * statistic;
    let mut survival = Compensated::default();
    for term in 1..=MAX_SPECIAL_ITERATIONS {
        let term = term as f64;
        let magnitude = 2.0 * (-2.0 * term * term * scaled * scaled).exp();
        survival.add(
            if term as usize % 2 == 1 {
                magnitude
            } else {
                -magnitude
            },
            operation,
        )?;
        if magnitude <= SPECIAL_EPSILON {
            return Ok([
                statistic,
                bounded_probability(survival.finish(operation)?, operation)?,
            ]);
        }
    }
    Err(MathError::Diverged {
        residual: SPECIAL_EPSILON,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probability(value: f64) {
        assert!(value.is_finite() && (0.0..=1.0).contains(&value), "{value}");
    }

    #[test]
    fn regression_and_correlations_preserve_known_invariants() {
        assert_eq!(
            linear_regression(&[1.0, 2.0, 3.0], &[2.0, 4.0, 6.0]).unwrap(),
            [2.0, 0.0, 1.0, 0.0, 0.0, 0.0]
        );
        assert_eq!(
            pearson_test(&[1.0, 2.0, 3.0], &[3.0, 2.0, 1.0]).unwrap(),
            [-1.0, 0.0]
        );
        let spearman = spearman_test(&[1.0, 2.0, 2.0, 4.0], &[4.0, 1.0, 2.0, 3.0]).unwrap();
        assert!((-1.0..=1.0).contains(&spearman[0]));
        probability(spearman[1]);
    }

    #[test]
    fn parametric_and_rank_tests_return_finite_statistics_and_probabilities() {
        for result in [
            t_test_1samp(&[1.0, 2.0, 4.0], 2.0).unwrap(),
            t_test_ind(&[1.0, 2.0, 3.0], &[3.0, 4.0, 6.0]).unwrap(),
            t_test_rel(&[1.0, 2.0, 4.0], &[1.5, 1.5, 2.0]).unwrap(),
        ] {
            assert!(result[0].is_finite());
            probability(result[1]);
            assert!(result[2] > 0.0);
        }
        let chi = chi_square_test(&[10.0, 20.0], &[15.0, 15.0]).unwrap();
        assert!((chi[0] - 10.0 / 3.0).abs() < 1e-14);
        probability(chi[1]);
        assert_eq!(chi[2], 1.0);
        let anova = anova_oneway(&[
            vec![1.0, 2.0, 3.0],
            vec![3.0, 4.0, 6.0],
            vec![2.0, 5.0, 7.0],
        ])
        .unwrap();
        assert!(anova[0] > 0.0);
        probability(anova[1]);
        assert_eq!(&anova[2..], &[2.0, 6.0]);
        let mann = mann_whitney_u(&[1.0, 2.0, 3.0], &[3.0, 4.0, 6.0]).unwrap();
        assert_eq!(mann[0], 0.5);
        probability(mann[1]);
        let ks = ks_normal_test(&[-1.0, 0.0, 1.0], 0.0, 1.0).unwrap();
        assert!((0.0..=1.0).contains(&ks[0]));
        probability(ks[1]);
    }

    #[test]
    fn special_function_tails_obey_distribution_boundaries() {
        assert!((t_two_sided(0.0, 10.0, "test").unwrap() - 1.0).abs() < 1e-14);
        assert!((chi_square_survival(0.0, 4.0, "test").unwrap() - 1.0).abs() < 1e-14);
        assert!((f_survival(0.0, 2.0, 10.0, "test").unwrap() - 1.0).abs() < 1e-14);
        assert_eq!(t_two_sided(f64::INFINITY, 10.0, "test").unwrap(), 0.0);
    }

    #[test]
    fn degenerate_or_oversized_inference_fails_typed() {
        assert!(matches!(
            linear_regression(&[1.0, 2.0], &[2.0, 4.0]),
            Err(MathError::ShapeError { .. })
        ));
        assert!(matches!(
            linear_regression(&[1.0, 1.0, 1.0], &[1.0, 2.0, 3.0]),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            pearson_test(&[1.0, 2.0, 3.0], &[1.0, 1.0, 1.0]),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            t_test_1samp(&[1.0, 1.0], 1.0),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            t_test_rel(&[1.0, 2.0], &[1.0, 2.0, 3.0]),
            Err(MathError::ShapeError { .. })
        ));
        assert!(matches!(
            chi_square_test(&[10.0, 20.0], &[10.0, 10.0]),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            chi_square_test(&[10.0, 0.0], &[10.0, 0.0]),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            anova_oneway(&[vec![1.0, 2.0]]),
            Err(MathError::ShapeError { .. })
        ));
        assert!(matches!(
            mann_whitney_u(&[1.0], &[1.0]),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            ks_normal_test(&[0.0], 0.0, 0.0),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            spearman_test(
                &vec![0.0; MAX_RANK_OBSERVATIONS + 1],
                &vec![1.0; MAX_RANK_OBSERVATIONS + 1]
            ),
            Err(MathError::ResourceLimit { .. })
        ));
    }
}
