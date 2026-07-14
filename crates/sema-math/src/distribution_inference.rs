//! Explicit-seed sampling and bounded scalar inference for common distributions.
//!
//! Every sampler is deterministic for `(parameters, count, seed)`: no ambient
//! RNG, process state, or platform entropy enters an equation.

use crate::{normal_logpdf, MathError};

const MAX_SAMPLES: usize = 1_000_000;
const MAX_SAMPLE_WORK: usize = 32_000_000;
const MAX_POISSON_RATE: f64 = 64.0;
const MAX_POISSON_STEPS: usize = 1_000_000;

type R<T> = Result<T, MathError>;

#[derive(Default)]
struct Compensated {
    sum: f64,
    correction: f64,
}

impl Compensated {
    fn add(&mut self, value: f64, operation: &str) -> R<()> {
        if !value.is_finite() {
            return Err(nonfinite(operation));
        }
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

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn open_unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1_u64 << 53) as f64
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

fn strict_probability(value: f64, operation: &str) -> R<f64> {
    finite(value, operation)?;
    if value > 0.0 && value < 1.0 {
        Ok(value)
    } else {
        Err(MathError::DomainError {
            msg: format!("{operation} probability must satisfy 0 < p < 1, got {value}"),
        })
    }
}

fn positive(value: f64, name: &str, operation: &str) -> R<f64> {
    finite(value, operation)?;
    if value > 0.0 {
        Ok(value)
    } else {
        Err(MathError::DomainError {
            msg: format!("{operation} requires {name} > 0, got {value}"),
        })
    }
}

fn location_scale(location: f64, scale: f64, operation: &str) -> R<(f64, f64)> {
    Ok((
        finite(location, operation)?,
        positive(scale, "scale", operation)?,
    ))
}

fn uniform_bounds(low: f64, high: f64, operation: &str) -> R<(f64, f64, f64)> {
    finite(low, operation)?;
    finite(high, operation)?;
    if high <= low {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires high > low, got low={low}, high={high}"),
        });
    }
    Ok((low, high, finite(high - low, operation)?))
}

fn poisson_rate(rate: f64, operation: &str) -> R<f64> {
    let rate = positive(rate, "rate", operation)?;
    if rate <= MAX_POISSON_RATE {
        Ok(rate)
    } else {
        Err(MathError::ResourceLimit {
            msg: format!("{operation} rate exceeds bounded Poisson profile {MAX_POISSON_RATE}"),
        })
    }
}

fn sample_buffer<T>(count: usize, operation: &str) -> R<Vec<T>> {
    if count == 0 || count > MAX_SAMPLES {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} sample count must be in 1..={MAX_SAMPLES}, got {count}"),
        });
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(count)
        .map_err(|_| MathError::ResourceLimit {
            msg: format!("{operation} could not allocate {count} samples"),
        })?;
    Ok(output)
}

fn real_samples<'a>(samples: &'a [f64], operation: &str) -> R<&'a [f64]> {
    if samples.is_empty() || samples.len() > MAX_SAMPLES {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "{operation} sample count must be in 1..={MAX_SAMPLES}, got {}",
                samples.len()
            ),
        });
    }
    if samples.iter().any(|value| !value.is_finite()) {
        return Err(nonfinite(operation));
    }
    Ok(samples)
}

fn integer_samples<'a>(samples: &'a [i64], operation: &str) -> R<&'a [i64]> {
    if samples.is_empty() || samples.len() > MAX_SAMPLES {
        return Err(MathError::ResourceLimit {
            msg: format!(
                "{operation} sample count must be in 1..={MAX_SAMPLES}, got {}",
                samples.len()
            ),
        });
    }
    Ok(samples)
}

fn mean_variance(samples: &[f64], operation: &str) -> R<(f64, f64)> {
    real_samples(samples, operation)?;
    let mut mean = 0.0;
    let mut sum_squared = 0.0;
    for (index, value) in samples.iter().enumerate() {
        let count = (index + 1) as f64;
        let delta = *value - mean;
        mean = finite(mean + delta / count, operation)?;
        sum_squared = finite(sum_squared + delta * (*value - mean), operation)?;
    }
    Ok((
        mean,
        finite(sum_squared.max(0.0) / samples.len() as f64, operation)?,
    ))
}

pub fn normal_sample(location: f64, scale: f64, count: usize, seed: u64) -> R<Vec<f64>> {
    let operation = "normal_sample";
    let (location, scale) = location_scale(location, scale, operation)?;
    let mut output = sample_buffer(count, operation)?;
    let mut rng = SplitMix64::new(seed);
    while output.len() < count {
        let radius = (-2.0 * rng.open_unit().ln()).sqrt();
        let angle = std::f64::consts::TAU * rng.open_unit();
        let (sin, cos) = angle.sin_cos();
        output.push(finite(location + scale * radius * cos, operation)?);
        if output.len() < count {
            output.push(finite(location + scale * radius * sin, operation)?);
        }
    }
    Ok(output)
}

pub fn normal_moments(location: f64, scale: f64) -> R<[f64; 4]> {
    let operation = "normal_moments";
    let (location, scale) = location_scale(location, scale, operation)?;
    Ok([location, finite(scale * scale, operation)?, 0.0, 0.0])
}

pub fn normal_fit(samples: &[f64]) -> R<[f64; 2]> {
    let operation = "normal_fit";
    if samples.len() < 2 {
        return Err(MathError::DomainError {
            msg: "normal_fit requires at least two finite samples".into(),
        });
    }
    let (mean, variance) = mean_variance(samples, operation)?;
    if variance == 0.0 {
        return Err(MathError::DomainError {
            msg: "normal_fit requires positive sample variance".into(),
        });
    }
    Ok([mean, finite(variance.sqrt(), operation)?])
}

pub fn normal_log_likelihood(samples: &[f64], location: f64, scale: f64) -> R<f64> {
    let operation = "normal_log_likelihood";
    real_samples(samples, operation)?;
    location_scale(location, scale, operation)?;
    let mut result = Compensated::default();
    for sample in samples {
        result.add(normal_logpdf(*sample, location, scale)?, operation)?;
    }
    result.finish(operation)
}

pub fn bernoulli_pmf(outcome: i64, probability: f64) -> R<f64> {
    let probability = strict_probability(probability, "bernoulli_pmf")?;
    Ok(match outcome {
        0 => 1.0 - probability,
        1 => probability,
        _ => 0.0,
    })
}

pub fn bernoulli_cdf(outcome: i64, probability: f64) -> R<f64> {
    let probability = strict_probability(probability, "bernoulli_cdf")?;
    Ok(if outcome < 0 {
        0.0
    } else if outcome == 0 {
        1.0 - probability
    } else {
        1.0
    })
}

pub fn bernoulli_ppf(quantile: f64, probability: f64) -> R<i64> {
    let quantile = strict_probability(quantile, "bernoulli_ppf")?;
    let probability = strict_probability(probability, "bernoulli_ppf")?;
    Ok(i64::from(quantile > 1.0 - probability))
}

pub fn bernoulli_sample(probability: f64, count: usize, seed: u64) -> R<Vec<i64>> {
    let operation = "bernoulli_sample";
    let probability = strict_probability(probability, operation)?;
    let mut output = sample_buffer(count, operation)?;
    let mut rng = SplitMix64::new(seed);
    for _ in 0..count {
        output.push(i64::from(rng.open_unit() < probability));
    }
    Ok(output)
}

pub fn bernoulli_moments(probability: f64) -> R<[f64; 4]> {
    let operation = "bernoulli_moments";
    let probability = strict_probability(probability, operation)?;
    let variance = probability * (1.0 - probability);
    Ok([
        probability,
        variance,
        finite((1.0 - 2.0 * probability) / variance.sqrt(), operation)?,
        finite((1.0 - 6.0 * variance) / variance, operation)?,
    ])
}

pub fn bernoulli_fit(samples: &[i64]) -> R<f64> {
    let operation = "bernoulli_fit";
    integer_samples(samples, operation)?;
    let mut ones = 0usize;
    for sample in samples {
        if !matches!(sample, 0 | 1) {
            return Err(MathError::DomainError {
                msg: format!("{operation} samples must be 0 or 1, got {sample}"),
            });
        }
        ones += usize::from(*sample == 1);
    }
    Ok(ones as f64 / samples.len() as f64)
}

pub fn bernoulli_log_likelihood(samples: &[i64], probability: f64) -> R<f64> {
    let operation = "bernoulli_log_likelihood";
    let probability = strict_probability(probability, operation)?;
    integer_samples(samples, operation)?;
    let estimate = bernoulli_fit(samples)?;
    finite(
        samples.len() as f64
            * (estimate * probability.ln() + (1.0 - estimate) * (-probability).ln_1p()),
        operation,
    )
}

pub fn uniform_pdf(value: f64, low: f64, high: f64) -> R<f64> {
    let operation = "uniform_pdf";
    let value = finite(value, operation)?;
    let (low, high, width) = uniform_bounds(low, high, operation)?;
    Ok(if value >= low && value <= high {
        1.0 / width
    } else {
        0.0
    })
}

pub fn uniform_cdf(value: f64, low: f64, high: f64) -> R<f64> {
    let operation = "uniform_cdf";
    let value = finite(value, operation)?;
    let (low, high, width) = uniform_bounds(low, high, operation)?;
    Ok(if value <= low {
        0.0
    } else if value >= high {
        1.0
    } else {
        (value - low) / width
    })
}

pub fn uniform_ppf(quantile: f64, low: f64, high: f64) -> R<f64> {
    let operation = "uniform_ppf";
    let quantile = strict_probability(quantile, operation)?;
    let (low, _, width) = uniform_bounds(low, high, operation)?;
    finite(low + quantile * width, operation)
}

pub fn uniform_sample(low: f64, high: f64, count: usize, seed: u64) -> R<Vec<f64>> {
    let operation = "uniform_sample";
    let (low, _, width) = uniform_bounds(low, high, operation)?;
    let mut output = sample_buffer(count, operation)?;
    let mut rng = SplitMix64::new(seed);
    for _ in 0..count {
        output.push(finite(low + width * rng.open_unit(), operation)?);
    }
    Ok(output)
}

pub fn uniform_moments(low: f64, high: f64) -> R<[f64; 4]> {
    let operation = "uniform_moments";
    let (low, _, width) = uniform_bounds(low, high, operation)?;
    Ok([
        finite(low + width * 0.5, operation)?,
        finite(width * width / 12.0, operation)?,
        0.0,
        -1.2,
    ])
}

pub fn uniform_fit(samples: &[f64]) -> R<[f64; 2]> {
    let operation = "uniform_fit";
    real_samples(samples, operation)?;
    let low = samples.iter().copied().reduce(f64::min).unwrap();
    let high = samples.iter().copied().reduce(f64::max).unwrap();
    uniform_bounds(low, high, operation)?;
    Ok([low, high])
}

pub fn uniform_log_likelihood(samples: &[f64], low: f64, high: f64) -> R<f64> {
    let operation = "uniform_log_likelihood";
    real_samples(samples, operation)?;
    let (low, high, width) = uniform_bounds(low, high, operation)?;
    if samples.iter().any(|value| *value < low || *value > high) {
        return Err(MathError::DomainError {
            msg: format!("{operation} sample lies outside [{low}, {high}]"),
        });
    }
    finite(-(samples.len() as f64) * width.ln(), operation)
}

pub fn exponential_pdf(value: f64, rate: f64) -> R<f64> {
    let operation = "exponential_pdf";
    let value = finite(value, operation)?;
    let rate = positive(rate, "rate", operation)?;
    if value < 0.0 {
        Ok(0.0)
    } else {
        finite(rate * (-rate * value).exp(), operation)
    }
}

pub fn exponential_cdf(value: f64, rate: f64) -> R<f64> {
    let operation = "exponential_cdf";
    let value = finite(value, operation)?;
    let rate = positive(rate, "rate", operation)?;
    if value <= 0.0 {
        Ok(0.0)
    } else {
        Ok(-(-rate * value).exp_m1())
    }
}

pub fn exponential_ppf(quantile: f64, rate: f64) -> R<f64> {
    let operation = "exponential_ppf";
    let quantile = strict_probability(quantile, operation)?;
    let rate = positive(rate, "rate", operation)?;
    finite(-(-quantile).ln_1p() / rate, operation)
}

pub fn exponential_sample(rate: f64, count: usize, seed: u64) -> R<Vec<f64>> {
    let operation = "exponential_sample";
    let rate = positive(rate, "rate", operation)?;
    let mut output = sample_buffer(count, operation)?;
    let mut rng = SplitMix64::new(seed);
    for _ in 0..count {
        output.push(finite(-rng.open_unit().ln() / rate, operation)?);
    }
    Ok(output)
}

pub fn exponential_moments(rate: f64) -> R<[f64; 4]> {
    let operation = "exponential_moments";
    let rate = positive(rate, "rate", operation)?;
    let mean = finite(1.0 / rate, operation)?;
    Ok([mean, finite(mean * mean, operation)?, 2.0, 6.0])
}

pub fn exponential_fit(samples: &[f64]) -> R<f64> {
    let operation = "exponential_fit";
    real_samples(samples, operation)?;
    if samples.iter().any(|value| *value < 0.0) {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires nonnegative samples"),
        });
    }
    let mut sum = Compensated::default();
    for sample in samples {
        sum.add(*sample, operation)?;
    }
    positive(
        samples.len() as f64 / sum.finish(operation)?,
        "fitted rate",
        operation,
    )
}

pub fn exponential_log_likelihood(samples: &[f64], rate: f64) -> R<f64> {
    let operation = "exponential_log_likelihood";
    let rate = positive(rate, "rate", operation)?;
    real_samples(samples, operation)?;
    if samples.iter().any(|value| *value < 0.0) {
        return Err(MathError::DomainError {
            msg: format!("{operation} requires nonnegative samples"),
        });
    }
    let mut sum = Compensated::default();
    for sample in samples {
        sum.add(*sample, operation)?;
    }
    finite(
        samples.len() as f64 * rate.ln() - rate * sum.finish(operation)?,
        operation,
    )
}

pub fn poisson_pmf(outcome: i64, rate: f64) -> R<f64> {
    let operation = "poisson_pmf";
    let rate = poisson_rate(rate, operation)?;
    if outcome < 0 {
        return Ok(0.0);
    }
    Ok((outcome as f64 * rate.ln() - rate - libm::lgamma(outcome as f64 + 1.0)).exp())
}

pub fn poisson_cdf(outcome: i64, rate: f64) -> R<f64> {
    let operation = "poisson_cdf";
    let rate = poisson_rate(rate, operation)?;
    if outcome < 0 {
        return Ok(0.0);
    }
    let steps = usize::try_from(outcome).map_err(|_| MathError::ResourceLimit {
        msg: format!("{operation} outcome exceeds bounded iteration profile"),
    })?;
    if steps > MAX_POISSON_STEPS {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} outcome exceeds {MAX_POISSON_STEPS} recurrence steps"),
        });
    }
    let mut term = (-rate).exp();
    let mut sum = Compensated::default();
    sum.add(term, operation)?;
    for index in 1..=steps {
        term = finite(term * rate / index as f64, operation)?;
        sum.add(term, operation)?;
    }
    Ok(sum.finish(operation)?.clamp(0.0, 1.0))
}

pub fn poisson_ppf(quantile: f64, rate: f64) -> R<i64> {
    let operation = "poisson_ppf";
    let quantile = strict_probability(quantile, operation)?;
    let rate = poisson_rate(rate, operation)?;
    let mut term = (-rate).exp();
    let mut cumulative = term;
    for outcome in 0..MAX_POISSON_STEPS {
        if cumulative >= quantile {
            return i64::try_from(outcome).map_err(|_| MathError::ResourceLimit {
                msg: format!("{operation} result exceeds i64"),
            });
        }
        let next = outcome + 1;
        term = finite(term * rate / next as f64, operation)?;
        cumulative = finite(cumulative + term, operation)?.min(1.0);
    }
    Err(MathError::ResourceLimit {
        msg: format!("{operation} exceeded {MAX_POISSON_STEPS} recurrence steps"),
    })
}

pub fn poisson_sample(rate: f64, count: usize, seed: u64) -> R<Vec<i64>> {
    let operation = "poisson_sample";
    let rate = poisson_rate(rate, operation)?;
    let estimated = count
        .checked_mul(rate.ceil() as usize + 16)
        .ok_or_else(|| MathError::ResourceLimit {
            msg: format!("{operation} work overflow"),
        })?;
    if estimated > MAX_SAMPLE_WORK {
        return Err(MathError::ResourceLimit {
            msg: format!("{operation} estimated work {estimated} exceeds {MAX_SAMPLE_WORK}"),
        });
    }
    let mut output = sample_buffer(count, operation)?;
    let threshold = (-rate).exp();
    let mut rng = SplitMix64::new(seed);
    let mut total_work = 0usize;
    for _ in 0..count {
        let mut product = 1.0;
        let mut draws = 0i64;
        loop {
            total_work += 1;
            if total_work > MAX_SAMPLE_WORK {
                return Err(MathError::ResourceLimit {
                    msg: format!("{operation} work exceeds {MAX_SAMPLE_WORK}"),
                });
            }
            product *= rng.open_unit();
            if product <= threshold {
                output.push(draws);
                break;
            }
            draws += 1;
        }
    }
    Ok(output)
}

pub fn poisson_moments(rate: f64) -> R<[f64; 4]> {
    let operation = "poisson_moments";
    let rate = poisson_rate(rate, operation)?;
    Ok([rate, rate, 1.0 / rate.sqrt(), 1.0 / rate])
}

pub fn poisson_fit(samples: &[i64]) -> R<f64> {
    let operation = "poisson_fit";
    integer_samples(samples, operation)?;
    let mut sum = 0u128;
    for sample in samples {
        if *sample < 0 {
            return Err(MathError::DomainError {
                msg: format!("{operation} requires nonnegative samples, got {sample}"),
            });
        }
        sum = sum
            .checked_add(*sample as u128)
            .ok_or_else(|| MathError::ResourceLimit {
                msg: format!("{operation} integer sum overflow"),
            })?;
    }
    finite(sum as f64 / samples.len() as f64, operation)
}

pub fn poisson_log_likelihood(samples: &[i64], rate: f64) -> R<f64> {
    let operation = "poisson_log_likelihood";
    let rate = poisson_rate(rate, operation)?;
    integer_samples(samples, operation)?;
    let mut result = Compensated::default();
    for sample in samples {
        if *sample < 0 {
            return Err(MathError::DomainError {
                msg: format!("{operation} requires nonnegative samples, got {sample}"),
            });
        }
        result.add(
            *sample as f64 * rate.ln() - rate - libm::lgamma(*sample as f64 + 1.0),
            operation,
        )?;
    }
    result.finish(operation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_sampling_is_replayable_and_parameter_sensitive() {
        let first = normal_sample(2.0, 3.0, 17, 42).unwrap();
        assert_eq!(first, normal_sample(2.0, 3.0, 17, 42).unwrap());
        assert_ne!(first, normal_sample(2.0, 3.0, 17, 43).unwrap());
        assert_eq!(
            bernoulli_sample(0.25, 32, 9).unwrap(),
            bernoulli_sample(0.25, 32, 9).unwrap()
        );
        assert_eq!(
            uniform_sample(-2.0, 4.0, 32, 9).unwrap(),
            uniform_sample(-2.0, 4.0, 32, 9).unwrap()
        );
        assert_eq!(
            exponential_sample(2.0, 32, 9).unwrap(),
            exponential_sample(2.0, 32, 9).unwrap()
        );
        assert_eq!(
            poisson_sample(4.0, 32, 9).unwrap(),
            poisson_sample(4.0, 32, 9).unwrap()
        );
    }

    #[test]
    fn scalar_distributions_obey_support_and_inverse_contracts() {
        assert_eq!(bernoulli_pmf(1, 0.25).unwrap(), 0.25);
        assert_eq!(bernoulli_cdf(0, 0.25).unwrap(), 0.75);
        assert_eq!(bernoulli_ppf(0.8, 0.25).unwrap(), 1);
        assert_eq!(uniform_pdf(-3.0, -2.0, 4.0).unwrap(), 0.0);
        assert!((uniform_cdf(1.0, -2.0, 4.0).unwrap() - 0.5).abs() < 1e-15);
        assert!((uniform_ppf(0.5, -2.0, 4.0).unwrap() - 1.0).abs() < 1e-15);
        assert_eq!(exponential_pdf(-1.0, 2.0).unwrap(), 0.0);
        let value = exponential_ppf(0.8, 2.0).unwrap();
        assert!((exponential_cdf(value, 2.0).unwrap() - 0.8).abs() < 1e-14);
        for outcome in 0..20 {
            let cumulative = poisson_cdf(outcome, 4.0).unwrap();
            assert!(cumulative >= poisson_pmf(outcome, 4.0).unwrap());
        }
        assert_eq!(poisson_ppf(0.5, 4.0).unwrap(), 4);
    }

    #[test]
    fn moments_fits_and_log_likelihoods_are_consistent() {
        assert_eq!(normal_moments(2.0, 3.0).unwrap(), [2.0, 9.0, 0.0, 0.0]);
        assert_eq!(
            uniform_moments(-1.0, 1.0).unwrap(),
            [0.0, 1.0 / 3.0, 0.0, -1.2]
        );
        assert_eq!(exponential_moments(2.0).unwrap(), [0.5, 0.25, 2.0, 6.0]);
        assert_eq!(poisson_moments(4.0).unwrap(), [4.0, 4.0, 0.5, 0.25]);
        assert_eq!(normal_fit(&[-1.0, 1.0]).unwrap(), [0.0, 1.0]);
        assert_eq!(bernoulli_fit(&[0, 1, 1, 0]).unwrap(), 0.5);
        assert_eq!(uniform_fit(&[-2.0, 1.0, 4.0]).unwrap(), [-2.0, 4.0]);
        assert!((exponential_fit(&[0.25, 0.75]).unwrap() - 2.0).abs() < 1e-15);
        assert_eq!(poisson_fit(&[2, 4, 6]).unwrap(), 4.0);
        assert!(normal_log_likelihood(&[-1.0, 1.0], 0.0, 1.0)
            .unwrap()
            .is_finite());
        assert!(bernoulli_log_likelihood(&[0, 1], 0.5).unwrap().is_finite());
        assert!(uniform_log_likelihood(&[-1.0, 1.0], -2.0, 2.0)
            .unwrap()
            .is_finite());
        assert!(exponential_log_likelihood(&[0.25, 0.75], 2.0)
            .unwrap()
            .is_finite());
        assert!(poisson_log_likelihood(&[2, 4, 6], 4.0).unwrap().is_finite());
    }

    #[test]
    fn invalid_distribution_inputs_fail_typed() {
        assert!(matches!(
            normal_sample(0.0, 0.0, 1, 0),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            uniform_sample(1.0, 1.0, 1, 0),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            poisson_sample(65.0, 1, 0),
            Err(MathError::ResourceLimit { .. })
        ));
        assert!(matches!(
            bernoulli_fit(&[0, 2]),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            exponential_fit(&[-1.0]),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            normal_fit(&[1.0]),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            uniform_log_likelihood(&[3.0], 0.0, 2.0),
            Err(MathError::DomainError { .. })
        ));
    }
}
