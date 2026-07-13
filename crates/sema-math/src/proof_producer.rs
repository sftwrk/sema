//! Untrusted certificate producer. Only the checker may return `Proved`.

use num_bigint::BigInt;
use num_traits::{One, Signed, Zero};

use crate::proof::{
    normalize, terms, validate_bezout_input, BezoutCertificate, PolynomialCertificate,
    MAX_BEZOUT_STEPS,
};
use sema_core::math_ast::MathExpr;

pub fn produce_polynomial_certificate(
    lhs: &MathExpr,
    rhs: &MathExpr,
) -> Result<PolynomialCertificate, String> {
    Ok(PolynomialCertificate {
        version: 1,
        domain: "ZZ".into(),
        lhs: terms(&normalize(lhs)?),
        rhs: terms(&normalize(rhs)?),
    })
}

/// Untrusted bounded extended-Euclid producer. Acceptance requires replay by
/// the independent checker.
pub fn produce_bezout_certificate(
    left: &BigInt,
    right: &BigInt,
) -> Result<BezoutCertificate, String> {
    validate_bezout_input(left)?;
    validate_bezout_input(right)?;
    let (mut old_remainder, mut remainder) = (left.abs(), right.abs());
    let (mut old_left, mut current_left) = (BigInt::one(), BigInt::zero());
    let (mut old_right, mut current_right) = (BigInt::zero(), BigInt::one());
    let mut steps = 0;
    while !remainder.is_zero() {
        steps += 1;
        if steps > MAX_BEZOUT_STEPS {
            return Err(format!(
                "Bézout producer exceeds {MAX_BEZOUT_STEPS} Euclidean steps"
            ));
        }
        let quotient = &old_remainder / &remainder;
        (old_remainder, remainder) = (remainder.clone(), old_remainder - &quotient * &remainder);
        (old_left, current_left) = (current_left.clone(), old_left - &quotient * &current_left);
        (old_right, current_right) = (current_right.clone(), old_right - quotient * &current_right);
    }
    if left.is_negative() {
        old_left = -old_left;
    }
    if right.is_negative() {
        old_right = -old_right;
    }
    Ok(BezoutCertificate {
        version: 1,
        domain: "ZZ".into(),
        left: left.clone(),
        right: right.clone(),
        gcd: old_remainder,
        left_coefficient: old_left,
        right_coefficient: old_right,
    })
}
