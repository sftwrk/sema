//! End-to-end gate: every example project must load and type-resolve. Projects
//! run `main()` under the deterministic engine except that the hybrid C-source
//! bridge must fail closed on platforms where source compilation is unqualified.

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
            Ok(_) if *proj == "hybrid-interop" && !cfg!(target_os = "macos") => failures.push(
                format!("{proj}: unqualified C source unexpectedly executed"),
            ),
            Ok(outcome) => {
                assert_eq!(&outcome.project, &proj.replace('-', "_"));
                assert!(outcome.journal_path.exists(), "{proj}: journal not written");
            }
            Err(error) if *proj == "hybrid-interop" && !cfg!(target_os = "macos") => {
                assert!(
                    error.contains("C source compilation is only qualified on macOS"),
                    "{proj}: unexpected platform rejection: {error}"
                );
            }
            Err(error) => failures.push(format!("{proj}: {error}")),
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

#[test]
fn scientific_domains_runs_and_passes_silver_assurance() {
    let dir = examples_root().join("scientific-domains");
    let outcome = sema_runtime::run_project(&dir).expect("scientific-domains run");
    assert_eq!(outcome.project, "scientific_domains");
    let report = sema_runtime::run_assure(&dir, "silver").expect("scientific-domains assure");
    assert_eq!(report.grade, "silver");
    assert_eq!(report.tests.len(), 21);
    assert!(report.pass, "tests: {:?}", report.tests);
}
