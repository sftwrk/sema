//! End-to-end gate for the §5.29 ergonomics: `lambda`, `*args`/`**kwargs`,
//! `...` spread, and erased generics all execute in one program.

use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/language")
}

#[test]
fn language_features_run() {
    for vm in [false, true] {
        let outcome =
            sema_runtime::run_project_vm(&fixture(), vm).expect("language-features program runs");
        assert_eq!(outcome.project, "language");
        assert!(outcome.journal_path.exists());
    }
}
