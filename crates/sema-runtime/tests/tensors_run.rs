//! End-to-end gate for native tensors (§5.32): elementwise ops, matmul,
//! constructors, reductions, the `math` stdlib binding, string embedding, and
//! dimension-safety errors all run in one program.

use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tensors")
}

#[test]
fn tensors_program_runs() {
    let outcome = sema_runtime::run_project(&fixture()).expect("tensor program runs");
    assert_eq!(outcome.project, "tensors");
    assert!(outcome.journal_path.exists());
}
