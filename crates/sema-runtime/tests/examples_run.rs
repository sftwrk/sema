//! End-to-end gate: every example project must load, type-resolve, and run
//! `main()` to completion under the deterministic mock engine. This is the
//! milestone M-D exit criterion and must not regress.

use std::path::PathBuf;

fn examples_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

const PROJECTS: &[&str] = &[
    "crisis-logistics",
    "finops-ledger",
    "hybrid-interop",
    "robotics-cell",
    "semantic-library",
    "trial-safety",
    "graphrag",
    "sdk-demo",
    "polymorphism",
    "ai-console",
];

#[test]
fn all_examples_run_to_completion() {
    let mut failures = Vec::new();
    for proj in PROJECTS {
        let dir = examples_root().join(proj);
        match sema_runtime::run_project(&dir) {
            Ok(outcome) => {
                assert_eq!(&outcome.project, &proj.replace('-', "_"));
                assert!(outcome.journal_path.exists(), "{proj}: journal not written");
            }
            Err(e) => failures.push(format!("{proj}: {e}")),
        }
    }
    assert!(
        failures.is_empty(),
        "example run failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn determinism_same_result_twice() {
    // The mock engine is seeded, so a project's main result is stable.
    let dir = examples_root().join("semantic-library");
    let a = sema_runtime::run_project(&dir).expect("run 1");
    let b = sema_runtime::run_project(&dir).expect("run 2");
    assert_eq!(a.main_result.display(), b.main_result.display());
}
