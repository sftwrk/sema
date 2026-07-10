//! Independent containment tests for the finite binary64 interval kernel.

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::Signed;
use sema_math::{checked_next_down, checked_next_up, Interval64, IntervalError};

fn exact(value: f64) -> BigRational {
    BigRational::from_float(value).unwrap()
}

fn contains_exact(interval: Interval64, value: &BigRational) -> bool {
    exact(interval.lower()) <= *value && *value <= exact(interval.upper())
}

fn decimal(numerator: i128, denominator: i128) -> BigRational {
    BigRational::new(BigInt::from(numerator), BigInt::from(denominator))
}

#[test]
fn construction_set_operations_and_accessors_are_closed() {
    assert!(matches!(
        Interval64::new(2.0, 1.0),
        Err(IntervalError::InvalidBounds { .. })
    ));
    assert!(matches!(
        Interval64::point(f64::NAN),
        Err(IntervalError::NonFiniteInput { .. })
    ));

    let left = Interval64::new(-2.0, 1.0).unwrap();
    let right = Interval64::new(0.5, 3.0).unwrap();
    assert_eq!(left.hull(right), Interval64::new(-2.0, 3.0).unwrap());
    assert_eq!(
        left.intersection(right),
        Some(Interval64::new(0.5, 1.0).unwrap())
    );
    assert!(left
        .intersection(Interval64::new(2.0, 3.0).unwrap())
        .is_none());
    assert!(left.contains(-0.0));
    assert!(!left.contains(f64::NAN));
    assert!(left.is_subset_of(left.hull(right)));
    assert!(left.hull(right).contains_interval(right));
    assert_eq!(left.width().unwrap(), 3.0);
    assert_eq!(left.midpoint(), -0.5);
    let minimum = f64::from_bits(1);
    assert_eq!(Interval64::point(minimum).unwrap().midpoint(), minimum);
    assert_eq!(Interval64::point(-minimum).unwrap().midpoint(), -minimum);
}

#[test]
fn adjacent_helpers_cover_ieee_boundaries_without_nan() {
    let minimum = f64::from_bits(1);
    assert_eq!(checked_next_up(0.0).unwrap(), minimum);
    assert_eq!(checked_next_up(-0.0).unwrap(), minimum);
    assert_eq!(checked_next_down(0.0).unwrap(), -minimum);
    assert_eq!(checked_next_down(-0.0).unwrap(), -minimum);
    let positive_zero = checked_next_down(minimum).unwrap();
    assert_eq!(positive_zero, 0.0);
    assert!(positive_zero.is_sign_positive());
    let negative_zero = checked_next_up(-minimum).unwrap();
    assert_eq!(negative_zero, 0.0);
    assert!(negative_zero.is_sign_negative());
    assert_eq!(
        checked_next_down(f64::MAX).unwrap(),
        f64::from_bits(f64::MAX.to_bits() - 1)
    );
    assert_eq!(
        checked_next_up(-f64::MAX).unwrap(),
        -f64::from_bits(f64::MAX.to_bits() - 1)
    );
    assert!(matches!(
        checked_next_up(f64::MAX),
        Err(IntervalError::Overflow { .. })
    ));
    assert!(matches!(
        checked_next_down(-f64::MAX),
        Err(IntervalError::Overflow { .. })
    ));
    assert!(matches!(
        checked_next_up(f64::NAN),
        Err(IntervalError::NonFiniteInput { .. })
    ));
}

#[test]
fn deterministic_grid_basic_operations_contain_exact_rationals() {
    let intervals = [
        Interval64::new(-3.0, -0.5).unwrap(),
        Interval64::new(-1.0, 2.0).unwrap(),
        Interval64::new(f64::from_bits(1), f64::from_bits(3)).unwrap(),
        Interval64::new(0.25, 4.0).unwrap(),
    ];
    for left in intervals {
        for right in intervals {
            let left_samples = [left.lower(), left.midpoint(), left.upper()];
            let right_samples = [right.lower(), right.midpoint(), right.upper()];
            let sum = left.checked_add(right).unwrap();
            let difference = left.checked_sub(right).unwrap();
            let product = left.checked_mul(right).unwrap();
            let quotient = (!right.contains(0.0)).then(|| left.checked_div(right));
            for left_sample in left_samples {
                for right_sample in right_samples {
                    let left_exact = exact(left_sample);
                    let right_exact = exact(right_sample);
                    assert!(contains_exact(sum, &(&left_exact + &right_exact)));
                    assert!(contains_exact(difference, &(&left_exact - &right_exact)));
                    assert!(contains_exact(product, &(&left_exact * &right_exact)));
                    if let Some(Ok(quotient)) = quotient {
                        assert!(contains_exact(quotient, &(&left_exact / &right_exact)));
                    }
                }
            }
            if let Some(Err(IntervalError::Overflow { .. })) = quotient {
                let finite_limit = exact(f64::MAX);
                let endpoint_quotients = [
                    exact(left.lower()) / exact(right.lower()),
                    exact(left.lower()) / exact(right.upper()),
                    exact(left.upper()) / exact(right.lower()),
                    exact(left.upper()) / exact(right.upper()),
                ];
                assert!(endpoint_quotients
                    .iter()
                    .any(|value| value.abs() > finite_limit));
            } else if let Some(Err(error)) = quotient {
                panic!("unexpected division error: {error}");
            }
        }
    }
}

#[test]
fn negative_products_near_zero_division_and_zero_rejection_are_sound() {
    let product = Interval64::new(-5.0, -2.0)
        .unwrap()
        .checked_mul(Interval64::new(3.0, 7.0).unwrap())
        .unwrap();
    assert!(contains_exact(
        product,
        &BigRational::from_integer((-35).into())
    ));
    assert!(contains_exact(
        product,
        &BigRational::from_integer((-6).into())
    ));

    let tiny = Interval64::new(f64::MIN_POSITIVE, 2.0 * f64::MIN_POSITIVE).unwrap();
    let reciprocal = tiny.checked_reciprocal().unwrap();
    assert!(contains_exact(
        reciprocal,
        &(BigRational::from_integer(1.into()) / exact(f64::MIN_POSITIVE))
    ));
    let across_zero = Interval64::new(-f64::from_bits(1), f64::from_bits(1)).unwrap();
    assert!(matches!(
        across_zero.checked_reciprocal(),
        Err(IntervalError::ZeroInDenominator { .. })
    ));
    assert!(matches!(
        Interval64::point(1.0).unwrap().checked_div(across_zero),
        Err(IntervalError::ZeroInDenominator { .. })
    ));
}

#[test]
fn square_abs_and_integer_powers_obey_exact_subset_properties() {
    let across_zero = Interval64::new(-3.0, 2.0).unwrap();
    let square = across_zero.checked_square().unwrap();
    assert_eq!(square.lower(), -0.0);
    assert!(square.lower().is_sign_negative());
    assert!(contains_exact(square, &BigRational::from_integer(0.into())));
    assert!(contains_exact(square, &BigRational::from_integer(9.into())));
    assert_eq!(
        across_zero.checked_abs().unwrap(),
        Interval64::new(0.0, 3.0).unwrap()
    );

    let base = Interval64::new(-2.0, -1.0).unwrap();
    for exponent in 1..=7 {
        let power = base.checked_powi(exponent).unwrap();
        for sample in [base.lower(), base.midpoint(), base.upper()] {
            let mut expected = BigRational::from_integer(1.into());
            for _ in 0..exponent {
                expected *= exact(sample);
            }
            assert!(contains_exact(power, &expected));
        }
    }
    let inverse_power = Interval64::new(2.0, 4.0).unwrap().checked_powi(-3).unwrap();
    assert!(contains_exact(inverse_power, &decimal(1, 8)));
    assert!(contains_exact(inverse_power, &decimal(1, 64)));
    assert!(matches!(
        across_zero.checked_powi(-1),
        Err(IntervalError::ZeroInDenominator { .. })
    ));
}

#[test]
fn sqrt_enclosure_is_certified_by_exact_squares() {
    for value in [0.0, f64::from_bits(1), 0.5, 2.0, 3.0, 1.0e300] {
        let root = Interval64::point(value).unwrap().checked_sqrt().unwrap();
        let input = exact(value);
        assert!(&exact(root.lower()) * &exact(root.lower()) <= input);
        assert!(&exact(root.upper()) * &exact(root.upper()) >= input);
    }
    assert!(matches!(
        Interval64::new(-1.0, 4.0).unwrap().checked_sqrt(),
        Err(IntervalError::Domain { .. })
    ));
}

#[test]
fn exp_and_log_contain_independent_rational_constant_bounds() {
    let e = Interval64::point(1.0).unwrap().checked_exp().unwrap();
    assert!(contains_exact(
        e,
        &decimal(2_718_281_828_459_045_235, 1_000_000_000_000_000_000)
    ));
    assert!(contains_exact(
        e,
        &decimal(2_718_281_828_459_045_236, 1_000_000_000_000_000_000)
    ));

    let ln_two = Interval64::point(2.0).unwrap().checked_log().unwrap();
    assert!(contains_exact(
        ln_two,
        &decimal(693_147_180_559_945_309, 1_000_000_000_000_000_000)
    ));
    assert!(contains_exact(
        ln_two,
        &decimal(693_147_180_559_945_310, 1_000_000_000_000_000_000)
    ));

    for value in [0.125, 0.5, 1.0, 2.0, 8.0, 100.0] {
        let input = Interval64::point(value).unwrap();
        let round_trip = input.checked_log().unwrap().checked_exp().unwrap();
        assert!(round_trip.contains_interval(input));
    }
    assert!(matches!(
        Interval64::new(0.0, 1.0).unwrap().checked_log(),
        Err(IntervalError::Domain { .. })
    ));
    assert!(matches!(
        Interval64::point(1_000.0).unwrap().checked_exp(),
        Err(IntervalError::Overflow { .. })
    ));
    let underflow = Interval64::point(-1_000.0).unwrap().checked_exp().unwrap();
    assert_eq!(underflow.lower(), -0.0);
    assert_eq!(underflow.upper(), f64::from_bits(1));
}

#[test]
fn exp_and_log_enclosures_are_monotone_on_a_deterministic_grid() {
    let exp_inputs = [-1_000.0, -10.0, -1.0, 0.0, 1.0, 10.0, 700.0];
    for pair in exp_inputs.windows(2) {
        let lower = Interval64::point(pair[0]).unwrap().checked_exp().unwrap();
        let upper = Interval64::point(pair[1]).unwrap().checked_exp().unwrap();
        assert!(lower.upper() <= upper.lower());
        let range = Interval64::new(pair[0], pair[1])
            .unwrap()
            .checked_exp()
            .unwrap();
        assert!(range.contains_interval(lower));
        assert!(range.contains_interval(upper));
    }

    let log_inputs = [f64::from_bits(1), 0.125, 0.5, 1.0, 2.0, 8.0, f64::MAX];
    for pair in log_inputs.windows(2) {
        let lower = Interval64::point(pair[0]).unwrap().checked_log().unwrap();
        let upper = Interval64::point(pair[1]).unwrap().checked_log().unwrap();
        assert!(lower.upper() <= upper.lower());
        let range = Interval64::new(pair[0], pair[1])
            .unwrap()
            .checked_log()
            .unwrap();
        assert!(range.contains_interval(lower));
        assert!(range.contains_interval(upper));
    }
}

#[test]
fn overflow_is_explicit_and_display_is_stable_and_bounded() {
    let maximum = Interval64::point(f64::MAX).unwrap();
    assert!(matches!(
        maximum.checked_add(maximum),
        Err(IntervalError::Overflow { .. })
    ));
    assert!(matches!(
        Interval64::new(-f64::MAX, f64::MAX).unwrap().width(),
        Err(IntervalError::Overflow { .. })
    ));
    let display = Interval64::new(-0.0, f64::MAX).unwrap().to_string();
    assert_eq!(
        display,
        "Interval64[-0.00000000000000000e0, 1.79769313486231571e308]"
    );
    assert!(display.len() <= 80);
}
