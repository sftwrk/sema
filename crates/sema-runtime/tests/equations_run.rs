//! End-to-end gate for equation execution (LANGUAGE §5.28): a project that
//! calls top-level equations and runs an inline `equation:` block must load and
//! run to completion. Numeric correctness of the kernels is covered by
//! `sema-math`'s own tests; this proves the interpreter bridge is wired.

use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/equations")
}

#[test]
fn equation_program_runs() {
    let outcome = sema_runtime::run_project(&fixture()).expect("equation program runs");
    assert_eq!(outcome.project, "equations");
    assert!(outcome.journal_path.exists());
}
