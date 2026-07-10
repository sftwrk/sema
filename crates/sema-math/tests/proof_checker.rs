use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, MathExpr};
use sema_core::parser;
use sema_math::{
    check_polynomial_certificate, produce_polynomial_certificate, prove_polynomial_identity,
    ProofResult,
};

fn claim(lhs: &str, rhs: &str) -> (MathExpr, MathExpr) {
    let module = parser::parse(&format!(
        "equation proof() -> Proof:\n    return prove_identity({lhs}, {rhs})\n"
    ))
    .unwrap();
    let equation = module
        .decls
        .into_iter()
        .find_map(|decl| match decl.kind {
            DeclKind::Equation(equation) => Some(*equation),
            _ => None,
        })
        .unwrap();
    let call = equation
        .body
        .into_iter()
        .find_map(|item| match item.kind {
            EqItemKind::Return(expression) => Some(expression),
            _ => None,
        })
        .unwrap();
    let sema_core::math_ast::MathKind::Call { args, .. } = call.kind else {
        panic!("expected prove_identity call")
    };
    let mut args = args.into_iter();
    (args.next().unwrap(), args.next().unwrap())
}

#[test]
fn exact_integer_polynomial_identity_is_proved_by_replay() {
    let (lhs, rhs) = claim(
        "(\"x\" + \"y\")^3",
        "\"x\"^3 + 3*\"x\"^2*\"y\" + 3*\"x\"*\"y\"^2 + \"y\"^3",
    );
    let certificate = produce_polynomial_certificate(&lhs, &rhs).unwrap();

    let ProofResult::Proved {
        proof_ref,
        certificate: checked,
    } = check_polynomial_certificate(&lhs, &rhs, &certificate).unwrap()
    else {
        panic!("valid identity was not proved")
    };
    assert!(proof_ref.starts_with("sema:proof:polynomial-identity:v1:"));
    assert_eq!(checked, certificate);
}

#[test]
fn false_identity_returns_a_checked_counterexample() {
    let (lhs, rhs) = claim("\"x\"^2", "\"x\"");
    let result = prove_polynomial_identity(&lhs, &rhs);

    let ProofResult::Disproved { counterexample } = result else {
        panic!("false identity was not disproved")
    };
    assert_eq!(counterexample.len(), 1);
    assert!(![0, 1].contains(&counterexample[0].1));
}

#[test]
fn corrupt_certificate_is_rejected() {
    let (lhs, rhs) = claim("\"x\" + 1", "1 + \"x\"");
    let mut certificate = produce_polynomial_certificate(&lhs, &rhs).unwrap();
    certificate.lhs[0].coefficient += 1;

    assert!(check_polynomial_certificate(&lhs, &rhs, &certificate)
        .unwrap_err()
        .contains("does not replay"));
}

#[test]
fn unsupported_non_polynomial_claim_stays_unknown() {
    let (lhs, rhs) = claim("sin(\"x\")", "0");
    let ProofResult::Unknown { reason } = prove_polynomial_identity(&lhs, &rhs) else {
        panic!("unsupported claim received a verdict")
    };
    assert!(reason.contains("outside exact polynomial proofs"));
}

#[test]
fn division_cannot_be_simplified_into_a_false_proof() {
    let (lhs, rhs) = claim("\"x\" / \"x\"", "1");
    let ProofResult::Unknown { reason } = prove_polynomial_identity(&lhs, &rhs) else {
        panic!("domain-sensitive division received a proof")
    };
    assert!(reason.contains("Div"));
}

#[test]
fn integer_literals_remain_exact_across_the_i64_domain() {
    let (lhs, rhs) = claim("9223372036854775807", "9223372036854775807");
    assert!(matches!(
        prove_polynomial_identity(&lhs, &rhs),
        ProofResult::Proved { .. }
    ));
}
