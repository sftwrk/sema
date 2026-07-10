//! Trusted bounded checker for exact polynomial-identity certificates.

use std::collections::{BTreeMap, BTreeSet};

use crate::proof::{normalize, terms, Polynomial, PolynomialCertificate, ProofResult};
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
