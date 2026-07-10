//! Untrusted certificate producer. Only the checker may return `Proved`.

use crate::proof::{normalize, terms, PolynomialCertificate};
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
