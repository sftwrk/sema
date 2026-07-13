use num_bigint::BigInt;
use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, MathExpr};
use sema_core::parser;
use sema_math::{
    check_bezout_certificate, check_polynomial_certificate, produce_bezout_certificate,
    produce_polynomial_certificate, prove_bezout, prove_polynomial_identity, verify_bezout,
    ProofResult, MAX_BEZOUT_INPUT_BITS,
};
use sha2::{Digest, Sha256};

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

#[test]
fn bezout_certificate_is_independently_replayed() {
    let (left, right) = (BigInt::from(-240), BigInt::from(46));
    let certificate = produce_bezout_certificate(&left, &right).unwrap();
    let ProofResult::ProvedBezout {
        proof_ref,
        certificate: checked,
    } = check_bezout_certificate(&left, &right, &certificate).unwrap()
    else {
        panic!("valid Bézout certificate was not proved")
    };
    assert!(proof_ref.starts_with("sema:proof:bezout:v1:sha256:"));
    assert_eq!(
        proof_ref,
        "sema:proof:bezout:v1:sha256:dfd59e52e7396f3921d79a1ad47a4827c266cbad98fe7af1613fb6a9f335b537"
    );
    assert_eq!(proof_ref.rsplit(':').next().unwrap().len(), 64);
    assert!(proof_ref
        .rsplit(':')
        .next()
        .unwrap()
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit()));
    assert_ne!(
        proof_ref.rsplit(':').next().unwrap(),
        format!("{:x}", Sha256::digest(certificate.render())).as_str(),
        "proof identity must be domain-separated, not a raw certificate hash"
    );
    assert!(certificate
        .legacy_proof_ref()
        .starts_with("sema:proof:bezout:v1:"));
    assert_eq!(
        certificate.legacy_proof_ref(),
        "sema:proof:bezout:v1:c751c670a4c5fe79"
    );
    assert_eq!(checked, certificate);
    assert_eq!(
        &left * &checked.left_coefficient + &right * &checked.right_coefficient,
        checked.gcd
    );
    assert_eq!(checked.gcd, BigInt::from(2));
}

#[test]
fn corrupt_or_rebound_bezout_certificates_are_rejected() {
    let (left, right) = (BigInt::from(240), BigInt::from(46));
    let mut certificate = produce_bezout_certificate(&left, &right).unwrap();
    certificate.left_coefficient += 1;
    assert!(check_bezout_certificate(&left, &right, &certificate)
        .unwrap_err()
        .contains("identity"));

    let certificate = produce_bezout_certificate(&left, &right).unwrap();
    assert!(
        check_bezout_certificate(&BigInt::from(241), &right, &certificate)
            .unwrap_err()
            .contains("bind")
    );
}

#[test]
fn bezout_bound_violations_stay_unknown() {
    let oversized = BigInt::from(1) << MAX_BEZOUT_INPUT_BITS;
    let ProofResult::Unknown { reason } = prove_bezout(&oversized, &BigInt::from(1)) else {
        panic!("oversized Bézout claim received a verdict")
    };
    assert!(reason.contains("4096-bit"));
}

#[test]
fn public_bezout_replay_accepts_only_checked_fields() {
    assert!(matches!(
        verify_bezout(
            &BigInt::from(-240),
            &BigInt::from(46),
            &BigInt::from(2),
            &BigInt::from(9),
            &BigInt::from(47),
        ),
        ProofResult::ProvedBezout { .. }
    ));
    let ProofResult::Unknown { reason } = verify_bezout(
        &BigInt::from(-240),
        &BigInt::from(46),
        &BigInt::from(2),
        &BigInt::from(10),
        &BigInt::from(47),
    ) else {
        panic!("corrupt caller-supplied certificate was accepted")
    };
    assert!(reason.contains("identity"));

    let oversized = BigInt::from(1) << MAX_BEZOUT_INPUT_BITS;
    let ProofResult::Unknown { reason } = verify_bezout(
        &BigInt::from(1),
        &BigInt::from(1),
        &BigInt::from(1),
        &oversized,
        &BigInt::from(0),
    ) else {
        panic!("oversized certificate component was accepted")
    };
    assert!(reason.contains("4096-bit"));
}
