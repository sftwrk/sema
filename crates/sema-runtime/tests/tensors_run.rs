//! End-to-end gate for native tensors (§5.32): elementwise ops, matmul,
//! constructors, reductions, the `math` stdlib binding, string embedding, and
//! dimension-safety errors all run in one program.

use std::{fs, path::PathBuf};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tensors")
}

#[test]
fn tensors_program_runs() {
    let outcome = sema_runtime::run_project(&fixture()).expect("tensor program runs");
    assert_eq!(outcome.project, "tensors");
    assert!(outcome.journal_path.exists());
}

#[test]
fn einsum_rejects_more_than_two_operands() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("einsum-too-many-operands");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> any !{}:\n    return einsum(\"i,i,i->i\", tensor([1.0]), tensor([1.0]), tensor([1.0]))\n",
    )
    .unwrap();
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("three operands must be rejected");
    assert!(
        error.contains("TypeError: einsum expects a specification and one or two tensors"),
        "{error}"
    );
}
