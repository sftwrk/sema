//! Exact replayed Bézout proofs across both equation engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(expression: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-bezout")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!(
            "equation proof() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    result = proof()\n    return (result.status, result.accepted, result.proof_ref, result.legacy_proof_ref, result.certificate, result.certificate_data, result.reason)\n"
        ),
    )
    .unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn replayed_bezout_proof_crosses_both_runtime_engines() {
    let tree = run("prove_bezout(-240, 46)", false).unwrap();
    let vm = run("prove_bezout(-240, 46)", true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("proved") && tree.contains("true"), "{tree}");
    assert!(tree.contains("sema:proof:bezout:v1:sha256:"), "{tree}");
    assert!(
        tree.contains("sema:proof:bezout:v1:") && tree.contains("BezoutCertificate"),
        "{tree}"
    );
    assert!(
        tree.contains("sema.bezout-certificate/v1") && tree.contains("sha256"),
        "{tree}"
    );
    assert!(tree.contains("ZZ:1:-240*9+46*47=2"), "{tree}");
}

#[test]
fn caller_supplied_bezout_fields_are_replayed_not_trusted() {
    let produced = run("prove_bezout(-240, 46)", false).unwrap();
    for vm in [false, true] {
        let verified = run("verify_bezout(-240, 46, 2, 9, 47)", vm).unwrap();
        assert_eq!(verified, produced);
        let corrupt = run("verify_bezout(-240, 46, 2, 10, 47)", vm).unwrap();
        assert!(
            corrupt.contains("unknown") && corrupt.contains("identity"),
            "{corrupt}"
        );
        let bounded = run("verify_bezout(1, 1, 1, 2^4096, 0)", vm).unwrap();
        assert!(
            bounded.contains("unknown") && bounded.contains("4096-bit"),
            "{bounded}"
        );
    }
}

#[test]
fn unsupported_and_invalid_bezout_claims_fail_closed() {
    for vm in [false, true] {
        let unknown = run("prove_bezout(2^4096, 1)", vm).unwrap();
        assert!(
            unknown.contains("unknown") && unknown.contains("4096-bit"),
            "{unknown}"
        );
        for expression in ["prove_bezout(true, 1)", "prove_bezout(1.5, 1)"] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with("DTypeError:"), "{expression}: {error}");
        }
        let error = run("prove_bezout(missing, 1, 2)", vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "{error}");
        assert!(!error.contains("Undefined"), "{error}");
        let error = run("verify_bezout(1, 1, true, 1, 0)", vm).unwrap_err();
        assert!(error.starts_with("DTypeError:"), "{error}");
        let error = run("verify_bezout(missing, 1, 1, 1, 0, 0)", vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "{error}");
        assert!(!error.contains("Undefined"), "{error}");
    }
}
