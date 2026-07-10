//! Fixed-size numerical-domain checks against independent reference values.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use sema_math::{ApproxDomainError, Complex64, Quaternion64};

fn close(actual: f64, expected: f64) {
    let tolerance = 2.0e-14 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual:.17e} != {expected:.17e}"
    );
}

fn complex_close(actual: Complex64, real: f64, imag: f64) {
    close(actual.real(), real);
    close(actual.imag(), imag);
}

fn quaternion_close(actual: Quaternion64, expected: [f64; 4]) {
    close(actual.w(), expected[0]);
    close(actual.x(), expected[1]);
    close(actual.y(), expected[2]);
    close(actual.z(), expected[3]);
}

#[test]
fn complex_arithmetic_and_polar_invariants() {
    let left = Complex64::new(3.0, 4.0).unwrap();
    let right = Complex64::new(1.0, -2.0).unwrap();
    complex_close(left.checked_add(right).unwrap(), 4.0, 2.0);
    complex_close(left.checked_sub(right).unwrap(), 2.0, 6.0);
    complex_close(left.checked_mul(right).unwrap(), 11.0, -2.0);
    complex_close(left.checked_div(right).unwrap(), -1.0, 2.0);
    complex_close(left.checked_mul(left.conjugate()).unwrap(), 25.0, 0.0);
    close(left.abs().unwrap(), 5.0);

    let polar = Complex64::from_polar(2.0, FRAC_PI_2).unwrap();
    complex_close(polar, 0.0, 2.0);
    let (radius, angle) = polar.to_polar().unwrap();
    close(radius, 2.0);
    close(angle, FRAC_PI_2);
}

#[test]
fn complex_functions_match_python_cmath_goldens() {
    // Values generated independently with Python 3 `cmath` for z = 1+2j.
    let value = Complex64::new(1.0, 2.0).unwrap();
    complex_close(
        value.exp().unwrap(),
        -1.131_204_383_756_813_5,
        2.471_726_672_004_818_8,
    );
    complex_close(
        value.log().unwrap(),
        0.804_718_956_217_050_3,
        1.107_148_717_794_090_4,
    );
    complex_close(
        value.sin().unwrap(),
        3.165_778_513_216_168,
        1.959_601_041_421_606_3,
    );
    complex_close(
        value.cos().unwrap(),
        2.032_723_007_019_665_6,
        -3.051_897_799_151_8,
    );
    complex_close(
        value.tan().unwrap(),
        0.033_812_826_079_896_7,
        1.014_793_616_146_633_5,
    );
    complex_close(Complex64::new(3.0, 4.0).unwrap().sqrt().unwrap(), 2.0, 1.0);
}

#[test]
fn complex_branch_cuts_follow_cmath_signed_zero() {
    let above = Complex64::new(-4.0, 0.0).unwrap();
    let below = Complex64::new(-4.0, -0.0).unwrap();
    let sqrt_above = above.sqrt().unwrap();
    let sqrt_below = below.sqrt().unwrap();
    complex_close(sqrt_above, 0.0, 2.0);
    complex_close(sqrt_below, 0.0, -2.0);
    assert!(sqrt_above.imag().is_sign_positive());
    assert!(sqrt_below.imag().is_sign_negative());

    let log_above = Complex64::new(-2.0, 0.0).unwrap().log().unwrap();
    let log_below = Complex64::new(-2.0, -0.0).unwrap().log().unwrap();
    complex_close(log_above, 2.0_f64.ln(), PI);
    complex_close(log_below, 2.0_f64.ln(), -PI);
    assert!(log_above.imag().is_sign_positive());
    assert!(log_below.imag().is_sign_negative());

    let zero_below = Complex64::new(-0.0, -0.0).unwrap().sqrt().unwrap();
    assert_eq!(zero_below.real(), 0.0);
    assert!(zero_below.imag().is_sign_negative());
}

#[test]
fn complex_domain_and_finite_failures_are_typed() {
    let one = Complex64::from_real(1.0).unwrap();
    let zero = Complex64::new(0.0, -0.0).unwrap();
    assert!(matches!(
        one.checked_div(zero),
        Err(ApproxDomainError::ZeroDenominator { .. })
    ));
    assert!(matches!(
        zero.log(),
        Err(ApproxDomainError::ZeroMagnitude { .. })
    ));
    assert!(matches!(
        Complex64::from_polar(-1.0, 0.0),
        Err(ApproxDomainError::InvalidRadius { .. })
    ));
    assert!(matches!(
        Complex64::new(f64::NAN, 0.0),
        Err(ApproxDomainError::NonFiniteInput { .. })
    ));
    let maximum = Complex64::from_real(f64::MAX).unwrap();
    assert!(matches!(
        maximum.checked_add(maximum),
        Err(ApproxDomainError::NonFiniteOutput { .. })
    ));
    assert!(matches!(
        Complex64::new(710.0, 0.0).unwrap().exp(),
        Err(ApproxDomainError::NonFiniteOutput { .. })
    ));
    let extreme_sqrt = Complex64::new(f64::MAX, f64::MAX).unwrap().sqrt().unwrap();
    complex_close(
        extreme_sqrt,
        1.473_094_556_905_565_5e154,
        6.101_757_441_282_702e153,
    );
    complex_close(
        Complex64::new(0.25, 1_000.0).unwrap().tan().unwrap(),
        0.0,
        1.0,
    );
}

#[test]
fn hamilton_product_conjugate_norm_and_inverse() {
    let i = Quaternion64::new(0.0, 1.0, 0.0, 0.0).unwrap();
    let j = Quaternion64::new(0.0, 0.0, 1.0, 0.0).unwrap();
    quaternion_close(i.hamilton_product(j).unwrap(), [0.0, 0.0, 0.0, 1.0]);
    quaternion_close(j.hamilton_product(i).unwrap(), [0.0, 0.0, 0.0, -1.0]);

    // Hamilton-product golden values agree with SymPy Quaternion arithmetic.
    let left = Quaternion64::new(1.0, 2.0, 3.0, 4.0).unwrap();
    let right = Quaternion64::new(5.0, 6.0, 7.0, 8.0).unwrap();
    quaternion_close(
        left.hamilton_product(right).unwrap(),
        [-60.0, 12.0, 30.0, 24.0],
    );
    quaternion_close(left.conjugate(), [1.0, -2.0, -3.0, -4.0]);
    close(left.norm().unwrap(), 30.0_f64.sqrt());
    close(left.normalized().unwrap().norm().unwrap(), 1.0);
    quaternion_close(
        left.inverse().unwrap(),
        [1.0 / 30.0, -2.0 / 30.0, -3.0 / 30.0, -4.0 / 30.0],
    );
    quaternion_close(
        left.hamilton_product(left.inverse().unwrap()).unwrap(),
        [1.0, 0.0, 0.0, 0.0],
    );
}

#[test]
fn axis_angle_rotation_and_slerp_are_geometric() {
    let identity = Quaternion64::new(1.0, 0.0, 0.0, 0.0).unwrap();
    let quarter_turn = Quaternion64::from_axis_angle([0.0, 0.0, 7.0], FRAC_PI_2).unwrap();
    quaternion_close(quarter_turn, [FRAC_PI_4.cos(), 0.0, 0.0, FRAC_PI_4.sin()]);
    let rotated = quarter_turn.rotate_vector([1.0, 0.0, 0.0]).unwrap();
    close(rotated[0], 0.0);
    close(rotated[1], 1.0);
    close(rotated[2], 0.0);

    let half_turn = Quaternion64::from_axis_angle([0.0, 0.0, 1.0], PI).unwrap();
    quaternion_close(
        identity.slerp_shortest(half_turn, 0.0).unwrap(),
        [1.0, 0.0, 0.0, 0.0],
    );
    quaternion_close(
        identity.slerp_shortest(half_turn, 1.0).unwrap(),
        [half_turn.w(), half_turn.x(), half_turn.y(), half_turn.z()],
    );
    let midpoint = identity.slerp_shortest(half_turn, 0.5).unwrap();
    quaternion_close(midpoint, [FRAC_PI_4.cos(), 0.0, 0.0, FRAC_PI_4.sin()]);
    let midpoint_rotation = midpoint.rotate_vector([1.0, 0.0, 0.0]).unwrap();
    close(midpoint_rotation[0], 0.0);
    close(midpoint_rotation[1], 1.0);

    let negative_quarter_turn = Quaternion64::new(
        -quarter_turn.w(),
        -quarter_turn.x(),
        -quarter_turn.y(),
        -quarter_turn.z(),
    )
    .unwrap();
    let shortest_midpoint = identity.slerp_shortest(negative_quarter_turn, 0.5).unwrap();
    quaternion_close(
        shortest_midpoint,
        [(FRAC_PI_4 * 0.5).cos(), 0.0, 0.0, (FRAC_PI_4 * 0.5).sin()],
    );
}

#[test]
fn quaternion_domain_and_finite_failures_are_typed() {
    let zero = Quaternion64::new(0.0, -0.0, 0.0, 0.0).unwrap();
    assert!(matches!(
        zero.normalized(),
        Err(ApproxDomainError::ZeroMagnitude { .. })
    ));
    assert!(matches!(
        zero.inverse(),
        Err(ApproxDomainError::ZeroMagnitude { .. })
    ));
    assert!(matches!(
        Quaternion64::from_axis_angle([0.0, 0.0, 0.0], 1.0),
        Err(ApproxDomainError::ZeroMagnitude { .. })
    ));
    assert!(matches!(
        Quaternion64::new(1.0, 0.0, 0.0, 0.0)
            .unwrap()
            .rotate_vector([f64::INFINITY, 0.0, 0.0]),
        Err(ApproxDomainError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        Quaternion64::new(1.0, f64::NAN, 0.0, 0.0),
        Err(ApproxDomainError::NonFiniteInput { .. })
    ));
    assert!(matches!(
        Quaternion64::new(1.0, 0.0, 0.0, 0.0)
            .unwrap()
            .slerp_shortest(Quaternion64::new(0.0, 0.0, 0.0, 1.0).unwrap(), 1.01),
        Err(ApproxDomainError::InterpolationOutOfRange { .. })
    ));
    let maximum = Quaternion64::new(f64::MAX, f64::MAX, 0.0, 0.0).unwrap();
    assert!(matches!(
        maximum.norm(),
        Err(ApproxDomainError::NonFiniteOutput { .. })
    ));
    assert!(matches!(
        maximum.hamilton_product(maximum),
        Err(ApproxDomainError::NonFiniteOutput { .. })
    ));
}

#[test]
fn displays_are_stable_bounded_and_keep_signed_zero() {
    let complex = Complex64::new(1.0, -0.0).unwrap().to_string();
    assert_eq!(
        complex,
        "Complex64(1.00000000000000000e0, -0.00000000000000000e0i)"
    );
    assert!(complex.len() <= 72);

    let quaternion = Quaternion64::new(1.0, -0.0, 2.0, -3.0).unwrap().to_string();
    assert_eq!(
        quaternion,
        "Quaternion64(1.00000000000000000e0, -0.00000000000000000e0i, +2.00000000000000000e0j, -3.00000000000000000e0k)"
    );
    assert!(quaternion.len() <= 128);
}
