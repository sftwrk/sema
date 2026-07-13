//! Trusted bounded checker for exact polynomial-identity certificates.

use std::collections::{BTreeMap, BTreeSet};

use num_bigint::BigInt;
use num_traits::{Signed, Zero};

use crate::proof::{
    normalize, terms, validate_bezout_input, BezoutCertificate, Polynomial, PolynomialCertificate,
    ProofResult, MAX_BEZOUT_INPUT_BITS, MAX_BEZOUT_STEPS,
};
use sema_core::math_ast::MathExpr;

const MAX_COUNTEREXAMPLE_ATTEMPTS: u64 = 100_000;

pub fn check_polynomial_certificate(
    lhs: &MathExpr,
    rhs: &MathExpr,
    certificate: &PolynomialCertificate,
) -> Result<ProofResult, String> {
    if certificate.version != 1 || certificate.domain != "ZZ" {
        return Err("unsupported polynomial certificate version or domain".into());
    }
    let lhs_polynomial = normalize(lhs)?;
    let rhs_polynomial = normalize(rhs)?;
    if certificate.lhs != terms(&lhs_polynomial) || certificate.rhs != terms(&rhs_polynomial) {
        return Err("polynomial certificate does not replay against the claim".into());
    }
    if lhs_polynomial == rhs_polynomial {
        return Ok(ProofResult::Proved {
            proof_ref: certificate.proof_ref(),
            certificate: certificate.clone(),
        });
    }
    match counterexample(&lhs_polynomial, &rhs_polynomial) {
        Some(counterexample) => Ok(ProofResult::Disproved { counterexample }),
        None => Ok(ProofResult::Unknown {
            reason: format!(
                "no checked counterexample found within {MAX_COUNTEREXAMPLE_ATTEMPTS} assignments"
            ),
        }),
    }
}

/// Independently replay a bounded Bézout certificate. The checker does not
/// trust the producer's Euclidean trace: it recomputes only the canonical gcd
/// and verifies the exact linear identity itself.
pub fn check_bezout_certificate(
    left: &BigInt,
    right: &BigInt,
    certificate: &BezoutCertificate,
) -> Result<ProofResult, String> {
    if certificate.version != 1 || certificate.domain != "ZZ" {
        return Err("unsupported Bézout certificate version or domain".into());
    }
    validate_bezout_input(left)?;
    validate_bezout_input(right)?;
    if certificate.left != *left || certificate.right != *right {
        return Err("Bézout certificate does not bind the claimed inputs".into());
    }
    for (name, component) in [
        ("gcd", &certificate.gcd),
        ("left coefficient", &certificate.left_coefficient),
        ("right coefficient", &certificate.right_coefficient),
    ] {
        if component.bits() > MAX_BEZOUT_INPUT_BITS {
            return Err(format!(
                "Bézout certificate {name} exceeds the {MAX_BEZOUT_INPUT_BITS}-bit bound"
            ));
        }
    }
    let gcd = checked_gcd(left, right)?;
    if certificate.gcd != gcd {
        return Err("Bézout certificate gcd does not match independent Euclidean replay".into());
    }
    let identity = left * &certificate.left_coefficient + right * &certificate.right_coefficient;
    if identity != gcd {
        return Err("Bézout certificate linear identity does not replay".into());
    }
    Ok(ProofResult::ProvedBezout {
        proof_ref: certificate.proof_ref(),
        certificate: certificate.clone(),
    })
}

fn checked_gcd(left: &BigInt, right: &BigInt) -> Result<BigInt, String> {
    let (mut left, mut right) = (left.abs(), right.abs());
    let mut steps = 0;
    while !right.is_zero() {
        steps += 1;
        if steps > MAX_BEZOUT_STEPS {
            return Err(format!(
                "Bézout checker exceeds {MAX_BEZOUT_STEPS} Euclidean steps"
            ));
        }
        (left, right) = (right.clone(), left % right);
    }
    Ok(left)
}

fn counterexample(lhs: &Polynomial, rhs: &Polynomial) -> Option<Vec<(String, i64)>> {
    let variables = lhs
        .keys()
        .chain(rhs.keys())
        .flat_map(|monomial| monomial.iter().map(|(variable, _)| variable.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    for attempt in 0..MAX_COUNTEREXAMPLE_ATTEMPTS {
        let mut state = attempt ^ 0x5e6a_2026_0710_5eed;
        let assignment = variables
            .iter()
            .map(|variable| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                (variable.clone(), (state % 11) as i64 - 5)
            })
            .collect::<Vec<_>>();
        let values = assignment
            .iter()
            .map(|(variable, value)| (variable.clone(), i128::from(*value)))
            .collect::<BTreeMap<_, _>>();
        let (Some(lhs_value), Some(rhs_value)) = (evaluate(lhs, &values), evaluate(rhs, &values))
        else {
            continue;
        };
        if lhs_value != rhs_value {
            return Some(assignment);
        }
    }
    None
}

fn evaluate(polynomial: &Polynomial, values: &BTreeMap<String, i128>) -> Option<i128> {
    let mut sum = 0_i128;
    for (monomial, coefficient) in polynomial {
        let mut term = *coefficient;
        for (variable, exponent) in monomial {
            term = term.checked_mul(values.get(variable)?.checked_pow(u32::from(*exponent))?)?;
        }
        sum = sum.checked_add(term)?;
    }
    Some(sum)
}
