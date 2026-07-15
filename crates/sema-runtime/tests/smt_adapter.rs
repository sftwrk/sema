//! Public SMT boundary: validation precedes authority, solver absence is typed,
//! and no external `unsat` result crosses the proved boundary.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::Value;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("smt-adapter")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn assert_unproved_smt_result(value: Value) {
    let Value::Struct(result) = value else {
        panic!("SMT adapter must return SmtResult")
    };
    let fields = result.fields.borrow();
    assert_eq!(result.ty, "SmtResult");
    assert!(matches!(fields.get("accepted"), Some(Value::Bool(false))));
    assert!(matches!(fields.get("verified"), Some(Value::Bool(false))));
    assert!(matches!(fields.get("proof_ref"), Some(Value::None)));
    assert!(matches!(fields.get("proof_object"), Some(Value::None)));
    assert!(
        matches!(fields.get("status"), Some(Value::Str(status)) if matches!(status.as_str(), "disproved" | "unknown"))
    );
}

#[test]
fn smt_validation_precedes_the_resource_gate_and_valid_calls_require_authority() {
    let invalid = project(
        "import smt\n\ndef main() -> any !{}:\n    return smt.check(\"x < 2\", \"QF_NIA\")\n",
    );
    let error = sema_runtime::run_project(&invalid)
        .err()
        .expect("unsupported theory must fail");
    assert!(error.contains("UnsupportedTheory"), "{error}");
    assert!(!error.contains("Denied"), "{error}");
    fs::remove_dir_all(invalid).unwrap();

    let denied = project(
        "import smt\n\ndef main() -> any !{}:\n    return smt.check(\"x < 2\", \"QF_LIA\")\n",
    );
    let error = sema_runtime::run_project(&denied)
        .err()
        .expect("missing proc.run must deny solver access");
    assert!(error.contains("Denied"), "{error}");
    assert!(error.contains("proc.run"), "{error}");
    fs::remove_dir_all(denied).unwrap();
}

#[test]
fn public_smt_result_is_disproved_or_typed_unknown_but_never_proved() {
    for member in ["solve", "check"] {
        for vm in [false, true] {
            let source = format!(
                "import smt\n\ndef main() -> any !{{proc.run}}:\n    return smt.{member}(\"x < x\", \"QF_LIA\")\n"
            );
            let root = project(&source);
            let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
            assert_unproved_smt_result(outcome.main_result);
            fs::remove_dir_all(root).unwrap();
        }
    }
}

#[test]
fn checked_native_smt_proof_and_replay_are_public_and_solver_independent() {
    let source = r#"import smt

def main() -> any !{}:
    proof = smt.prove("\"x\" < 0 or \"x\" >= 0", "QF_LRA")
    return smt.verify("\"x\" < 0 or \"x\" >= 0", proof.proof_object)
"#;
    for vm in [false, true] {
        let root = project(source);
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        let Value::Struct(result) = outcome.main_result else {
            panic!("checked SMT replay must return SmtResult")
        };
        let fields = result.fields.borrow();
        assert_eq!(result.ty, "SmtResult");
        assert!(matches!(fields.get("accepted"), Some(Value::Bool(true))));
        assert!(matches!(fields.get("verified"), Some(Value::Bool(true))));
        assert!(
            matches!(fields.get("status"), Some(Value::Str(status)) if status.as_str() == "proved")
        );
        let Some(Value::Tuple(core)) = fields.get("unsat_core") else {
            panic!("checked proof core must be an immutable tuple")
        };
        assert_eq!(core.len(), 1);
        let Some(Value::Struct(proof)) = fields.get("proof_object") else {
            panic!("proved result must contain SmtProofObject")
        };
        assert_eq!(proof.ty, "SmtProofObject");
        let proof_fields = proof.fields.borrow();
        assert!(matches!(
            proof_fields.get("assignments_checked"),
            Some(Value::Int(2))
        ));
        assert!(
            matches!(proof_fields.get("atom_digests"), Some(Value::Tuple(atoms)) if atoms.len() == 1)
        );
        assert_eq!(
            fields.get("proof_ref").unwrap().display(),
            proof_fields.get("proof_ref").unwrap().display()
        );
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn checked_smt_proofs_are_claim_bound_and_immutable() {
    for vm in [false, true] {
        let mismatch = project(
            r#"import smt

def main() -> any !{}:
    proof = smt.prove("\"x\" = \"x\"", "QF_LIA")
    return smt.verify("\"x\" = 0", proof.proof_object)
"#,
        );
        let outcome = sema_runtime::run_project_vm(&mismatch, vm).unwrap();
        let Value::Struct(result) = outcome.main_result else {
            panic!("rejected replay must return SmtResult")
        };
        let fields = result.fields.borrow();
        assert!(matches!(fields.get("accepted"), Some(Value::Bool(false))));
        assert!(matches!(fields.get("verified"), Some(Value::Bool(false))));
        assert!(
            matches!(fields.get("reason"), Some(Value::Str(reason)) if reason.contains("replay rejected"))
        );
        fs::remove_dir_all(mismatch).unwrap();

        for mutation in [
            "proof.accepted = false",
            "proof.proof_object.kernel = \"forged\"",
        ] {
            let source = format!(
                "import smt\n\ndef main() -> any !{{}}:\n    proof = smt.prove(\"\\\"x\\\" = \\\"x\\\"\", \"QF_LIA\")\n    {mutation}\n    return proof\n"
            );
            let root = project(&source);
            let error = sema_runtime::run_project_vm(&root, vm)
                .err()
                .expect("checked proof mutation must fail");
            assert!(error.contains("immutable proof evidence"), "{error}");
            fs::remove_dir_all(root).unwrap();
        }
    }
}
