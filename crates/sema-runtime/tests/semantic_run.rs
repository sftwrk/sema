//! End-to-end gate for semantic operations + pipelines (§5.30): the `~`
//! subscript/comparison, the `semantic` namespace verbs, and a `with
//! pipeline(...)` with pre/post processors + self-repair-to-exhaustion all run.

use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/semantic")
}

#[test]
fn semantic_program_runs() {
    let outcome = sema_runtime::run_project(&fixture()).expect("semantic program runs");
    assert_eq!(outcome.project, "semantic");
    assert!(outcome.journal_path.exists());
}
