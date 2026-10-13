use crate::value::MathError;

type R<T> = Result<T, MathError>;

const LOG_SQRT_2_PI: f64 = 0.918_938_533_204_672_7;
const LOG_MIN_SUBNORMAL: f64 = -744.440_071_921_381_2;

pub fn normal_pdf(x: f64, loc: f64, scale: f64) -> R<f64> {
    let z = normal_z(x, loc, scale)?;
    let log_density = log_density(z, scale);
    if log_density == f64::NEG_INFINITY {
        return Ok(0.0);
    }
    if !log_density.is_finite() {
        return Err(nonfinite("normal_pdf intermediate"));
    }
    let density = log_density.exp();
    if density.is_finite() {
        Ok(density)
    } else {
        Err(nonfinite("normal_pdf result"))
    }
}

pub fn normal_logpdf(x: f64, loc: f64, scale: f64) -> R<f64> {
    let value = log_density(normal_z(x, loc, scale)?, scale);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(nonfinite("normal_logpdf result"))
    }
}

pub fn normal_cdf(x: f64, loc: f64, scale: f64) -> R<f64> {
    normal_tail(x, loc, scale, true)
}

pub fn normal_sf(x: f64, loc: f64, scale: f64) -> R<f64> {
    normal_tail(x, loc, scale, false)
}

pub fn normal_logcdf(x: f64, loc: f64, scale: f64) -> R<f64> {
    normal_log_tail(x, loc, scale, true)
}

pub fn normal_logsf(x: f64, loc: f64, scale: f64) -> R<f64> {
    normal_log_tail(x, loc, scale, false)
}

pub fn normal_ppf(probability: f64, loc: f64, scale: f64) -> R<f64> {
    for (name, value) in [("probability", probability), ("loc", loc), ("scale", scale)] {
        if !value.is_finite() {
            return Err(nonfinite(&format!("normal {name}")));
        }
    }
    if probability <= 0.0 || probability >= 1.0 {
        return Err(MathError::DomainError {
            msg: "normal probability must be strictly between zero and one".into(),
        });
    }
    if scale <= 0.0 {
        return Err(MathError::DomainError {
            msg: "normal scale must be greater than zero".into(),
        });
    }
    let value = standard_normal_ppf(probability)?.mul_add(scale, loc);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(nonfinite("normal_ppf result"))
    }
}

pub fn normal_logppf(log_probability: f64, loc: f64, scale: f64) -> R<f64> {
    for (name, value) in [
        ("log_probability", log_probability),
        ("loc", loc),
        ("scale", scale),
    ] {
        if !value.is_finite() {
            return Err(nonfinite(&format!("normal {name}")));
        }
    }
    if log_probability >= 0.0 {
        return Err(MathError::DomainError {
            msg: "normal log-probability must be strictly less than zero".into(),
        });
    }
    if scale <= 0.0 {
        return Err(MathError::DomainError {
            msg: "normal scale must be greater than zero".into(),
        });
    }
    let value = standard_normal_logppf(log_probability)?.mul_add(scale, loc);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(nonfinite("normal_logppf result"))
    }
}

// The erfc-inverse seed comes from pinned statrs; its Boost-derived algorithm
// and both upstream licenses are recorded in docs/THIRD-PARTY-PROVENANCE.md.
// The median series, log-tail refinement, and affine contract remain Sema code.
fn standard_normal_ppf(probability: f64) -> R<f64> {
    let centered = probability - 0.5;
    let value = if centered.abs() <= 1e-3 {
        let y = (2.0 * std::f64::consts::PI).sqrt() * centered;
        let square = y * y;
        y * (1.0 + square * (1.0 / 6.0 + square * (7.0 / 120.0 + square * (127.0 / 5_040.0))))
    } else if probability < 0.5 {
        // Use the small erfc argument directly: erf_inv(2*p - 1) would
        // round to an endpoint for representable lower-tail probabilities.
        -std::f64::consts::SQRT_2 * statrs::function::erf::erfc_inv(2.0 * probability)
    } else {
        std::f64::consts::SQRT_2 * statrs::function::erf::erfc_inv(2.0 * (1.0 - probability))
    };
    let lower = probability <= 0.5;
    let target = if lower {
        probability.ln()
    } else {
        (-probability).ln_1p()
    };
    refine_log_tail(value, target, lower, "normal_ppf")
}

fn standard_normal_logppf(log_probability: f64) -> R<f64> {
    if log_probability == -std::f64::consts::LN_2 {
        return Ok(0.0);
    }
    if log_probability > -std::f64::consts::LN_2 {
        return standard_normal_ppf(-log_probability.exp_m1()).map(|value| -value);
    }
    if log_probability >= LOG_MIN_SUBNORMAL {
        let value = standard_normal_ppf(log_probability.exp())?;
        return refine_log_tail(value, log_probability, true, "normal_logppf");
    }
    let q = sqrt_twice(-log_probability);
    let leading_correction = q.ln() / q;
    let half_ulp = 0.5 * (f64::from_bits(q.to_bits() + 1) - q);
    if leading_correction <= half_ulp {
        return Ok(-q);
    }
    let mills = mills_correction(q);
    let magnitude = -(log_probability + q.ln() + LOG_SQRT_2_PI - mills.ln());
    let value = -sqrt_twice(magnitude);
    refine_log_tail(value, log_probability, true, "normal_logppf")
}

fn refine_log_tail(mut value: f64, target: f64, lower: bool, operation: &str) -> R<f64> {
    let mut best_residual = f64::INFINITY;
    for _ in 0..2 {
        let tail = log_standard_cdf(if lower { value } else { -value });
        let residual = tail - target;
        let inverse_derivative = if value < -32.0 {
            mills_correction(-value) / -value
        } else {
            (tail - log_density(value, 1.0)).exp()
        };
        if !tail.is_finite() || !inverse_derivative.is_finite() {
            return Err(nonfinite(&format!("{operation} refinement")));
        }
        if residual == 0.0 {
            break;
        }
        let candidate = value - residual * inverse_derivative * if lower { 1.0 } else { -1.0 };
        if !candidate.is_finite() {
            return Err(nonfinite(&format!("{operation} refinement")));
        }
        if candidate == value {
            break;
        }
        let candidate_tail = log_standard_cdf(if lower { candidate } else { -candidate });
        let candidate_residual = (candidate_tail - target).abs();
        if !candidate_residual.is_finite() {
            return Err(nonfinite(&format!("{operation} refinement")));
        }
        if candidate_residual > residual.abs().min(best_residual) {
            break;
        }
        value = candidate;
        best_residual = candidate_residual;
    }
    if value.is_finite() {
        Ok(value)
    } else {
        Err(nonfinite(&format!("{operation} intermediate")))
    }
}

fn sqrt_twice(value: f64) -> f64 {
    if value <= 0.5 * f64::MAX {
        (2.0 * value).sqrt()
    } else {
        std::f64::consts::SQRT_2 * value.sqrt()
    }
}

fn mills_correction(value: f64) -> f64 {
    let inverse_square = value.recip().powi(2);
    let mut polynomial = 10_395.0;
    for coefficient in [-945.0, 105.0, -15.0, 3.0, -1.0] {
        polynomial = coefficient + inverse_square * polynomial;
    }
    1.0 + inverse_square * polynomial
}

fn normal_tail(x: f64, loc: f64, scale: f64, lower: bool) -> R<f64> {
    let z = normal_z(x, loc, scale)?;
    let argument = if lower { -z } else { z } * std::f64::consts::FRAC_1_SQRT_2;
    let value = 0.5 * libm::erfc(argument);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(nonfinite(if lower {
            "normal_cdf result"
        } else {
            "normal_sf result"
        }))
    }
}

fn normal_log_tail(x: f64, loc: f64, scale: f64, lower: bool) -> R<f64> {
    let z = normal_z(x, loc, scale)?;
    let value = log_standard_cdf(if lower { z } else { -z });
    if value.is_finite() {
        Ok(value)
    } else {
        Err(nonfinite(if lower {
            "normal_logcdf result"
        } else {
            "normal_logsf result"
        }))
    }
}

fn log_standard_cdf(z: f64) -> f64 {
    if z < -32.0 {
        let negative_half_square = (-0.5 * z) * z;
        if !negative_half_square.is_finite() {
            return f64::NEG_INFINITY;
        }
        negative_half_square - (-z).ln() - LOG_SQRT_2_PI + mills_correction(-z).ln()
    } else if z > 0.0 {
        let upper = 0.5 * libm::erfc(z * std::f64::consts::FRAC_1_SQRT_2);
        (-upper).ln_1p()
    } else {
        (0.5 * libm::erfc(-z * std::f64::consts::FRAC_1_SQRT_2)).ln()
    }
}

fn normal_z(x: f64, loc: f64, scale: f64) -> R<f64> {
    for (name, value) in [("x", x), ("loc", loc), ("scale", scale)] {
        if !value.is_finite() {
            return Err(nonfinite(&format!("normal {name}")));
        }
    }
    if scale <= 0.0 {
        return Err(MathError::DomainError {
            msg: "normal scale must be greater than zero".into(),
        });
    }
    let difference = x - loc;
    let z = if difference.is_finite() {
        difference / scale
    } else {
        x / scale - loc / scale
    };
    debug_assert!(!z.is_nan());
    Ok(z)
}

fn log_density(z: f64, scale: f64) -> f64 {
    -0.5 * z * z - scale.ln() - LOG_SQRT_2_PI
}

fn nonfinite(what: &str) -> MathError {
    MathError::NonFinite { what: what.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_standardization_and_tail_contracts() {
        let max = f64::MAX;
        assert!(normal_logpdf(max, -max, max).unwrap().is_finite());
        assert_eq!(normal_pdf(max, -max, 1.0).unwrap(), 0.0);
        assert_eq!(normal_cdf(max, -max, 1.0).unwrap(), 1.0);
        assert_eq!(normal_sf(max, -max, 1.0).unwrap(), 0.0);
        assert_eq!(normal_logcdf(max, -max, 1.0).unwrap(), -0.0);
        assert!(matches!(
            normal_logsf(max, -max, 1.0),
            Err(MathError::NonFinite { .. })
        ));
        assert!(normal_logcdf(-40.0, 0.0, 1.0).unwrap() < -800.0);
        assert_eq!(
            normal_logcdf(-40.0, 0.0, 1.0).unwrap(),
            normal_logsf(40.0, 0.0, 1.0).unwrap()
        );
        assert!(matches!(
            normal_logpdf(max, -max, 1.0),
            Err(MathError::NonFinite { .. })
        ));

        let tiny = f64::from_bits(1);
        assert!(normal_logpdf(0.0, -0.0, tiny).unwrap().is_finite());
        assert!(matches!(
            normal_pdf(0.0, 0.0, tiny),
            Err(MathError::NonFinite { .. })
        ));
    }

    #[test]
    fn log_tail_switch_is_monotone_and_half_square_is_overflow_safe() {
        let switch = -32.0_f64;
        let below = f64::from_bits(switch.to_bits() + 1);
        let above = f64::from_bits(switch.to_bits() - 1);
        let values = [below, switch, above].map(|z| normal_logcdf(z, 0.0, 1.0).unwrap());
        assert!(values[0] < values[1] && values[1] < values[2]);
        assert!(normal_logcdf(-1.8e154, 0.0, 1.0).unwrap().is_finite());
        assert!(matches!(
            normal_logcdf(-1.9e154, 0.0, 1.0),
            Err(MathError::NonFinite { .. })
        ));
    }

    #[test]
    fn invalid_parameters_fail_typed() {
        assert!(matches!(
            normal_pdf(f64::INFINITY, 0.0, 1.0),
            Err(MathError::NonFinite { .. })
        ));
        assert!(matches!(
            normal_cdf(0.0, 0.0, -0.0),
            Err(MathError::DomainError { .. })
        ));
        for probability in [0.0, 1.0, -0.5, 1.5] {
            assert!(matches!(
                normal_ppf(probability, 0.0, 1.0),
                Err(MathError::DomainError { .. })
            ));
        }
        for log_probability in [-0.0, 0.0, 1.0] {
            assert!(matches!(
                normal_logppf(log_probability, 0.0, 1.0),
                Err(MathError::DomainError { .. })
            ));
        }
    }

    #[test]
    fn inverse_normal_is_symmetric_and_affine_scaling_is_checked() {
        assert_eq!(normal_ppf(0.5, 3.0, 2.0).unwrap(), 3.0);
        let lower = normal_ppf(0.001, 0.0, 1.0).unwrap();
        let upper = normal_ppf(0.999, 0.0, 1.0).unwrap();
        assert!((lower + upper).abs() <= 8.0 * f64::EPSILON * upper.abs());
        assert!(normal_ppf(f64::MIN_POSITIVE, 0.0, 1.0).unwrap().is_finite());
        let probability = 0.933_192_798_731_141_9;
        let standard = normal_ppf(probability, 0.0, 1.0).unwrap();
        let expected = standard.mul_add(f64::MAX, -f64::MAX);
        assert!(expected.is_finite() && (standard * f64::MAX).is_infinite());
        assert_eq!(
            normal_ppf(probability, -f64::MAX, f64::MAX).unwrap(),
            expected
        );
        assert!(matches!(
            normal_ppf(f64::from_bits(1), 0.0, f64::MAX),
            Err(MathError::NonFinite { .. })
        ));
        assert_eq!(
            normal_logppf(-std::f64::consts::LN_2, 3.0, 2.0).unwrap(),
            3.0
        );
        assert!(normal_logppf(-800.0, 0.0, 1.0).unwrap() < -39.0);
        assert!(normal_logppf(-f64::MAX, 0.0, 1.0).unwrap().is_finite());
        assert!(normal_logppf(-f64::from_bits(1), 0.0, 1.0).unwrap() > 38.0);
        let log_probability = 0.933_192_798_731_141_9_f64.ln();
        let standard = normal_logppf(log_probability, 0.0, 1.0).unwrap();
        let expected = standard.mul_add(f64::MAX, -f64::MAX);
        assert!(expected.is_finite() && (standard * f64::MAX).is_infinite());
        assert_eq!(
            normal_logppf(log_probability, -f64::MAX, f64::MAX).unwrap(),
            expected
        );
    }

    #[test]
    fn inverse_normal_seed_seams_preserve_log_tail_and_order() {
        // Exercise the erfc-inverse piecewise boundaries through the public
        // probability API, without depending on upstream coefficient values.
        let boundaries = [
            0.25,
            0.125,
            0.5 * (-9.0_f64).exp(),
            0.5 * (-36.0_f64).exp(),
            0.5 * (-324.0_f64).exp(),
        ];
        for boundary in boundaries {
            let probabilities = [boundary * (1.0 - 1e-10), boundary, boundary * (1.0 + 1e-10)];
            let values = probabilities.map(|p| normal_ppf(p, 0.0, 1.0).unwrap());
            assert!(values[0] < values[1] && values[1] < values[2]);
            for (probability, value) in probabilities.into_iter().zip(values) {
                assert!(value.is_finite());
                let target = probability.ln();
                let residual = normal_logcdf(value, 0.0, 1.0).unwrap() - target;
                assert!(residual.abs() <= 64.0 * f64::EPSILON * target.abs().max(1.0));
            }
        }
    }

    #[test]
    fn inverse_log_normal_is_monotone_across_branch_boundaries() {
        let half = -std::f64::consts::LN_2;
        let min_log = LOG_MIN_SUBNORMAL;
        let mut inputs = vec![
            -f64::MAX,
            -1e300,
            -1e100,
            -1e10,
            -1e4,
            f64::from_bits(min_log.to_bits() + 1),
            min_log,
            f64::from_bits(min_log.to_bits() - 1),
            -100.0,
            -1.0,
            f64::from_bits(half.to_bits() + 1),
            half,
            f64::from_bits(half.to_bits() - 1),
            -1e-20,
            -f64::from_bits(1),
        ];
        inputs.sort_by(f64::total_cmp);
        inputs.dedup();
        let values = inputs
            .iter()
            .map(|value| normal_logppf(*value, 0.0, 1.0).unwrap())
            .collect::<Vec<_>>();
        for pair in values.windows(2) {
            assert!(pair[0] <= pair[1], "non-monotone pair: {pair:?}");
        }
        let half_values = [
            f64::from_bits(half.to_bits() + 1),
            half,
            f64::from_bits(half.to_bits() - 1),
        ]
        .map(|value| normal_logppf(value, 0.0, 1.0).unwrap());
        assert!(half_values[0] < half_values[1] && half_values[1] < half_values[2]);
    }
}
