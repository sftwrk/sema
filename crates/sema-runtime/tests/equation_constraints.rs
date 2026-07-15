//! Bounded pure table-CSP parity across the tree interpreter and bytecode VM.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-constraints")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn program(body: &str) -> String {
    format!(
        "equation solve() -> any:\n    return ({body})\n\ndef main() -> any !{{}}:\n    return solve()\n"
    )
}

#[test]
fn finite_table_models_and_sat_cross_both_engines_and_reenter_runtime() {
    let domains = "[[2, 0, 1], [0, 1, 2]]";
    let relation = "[[[0, 1], [[0, 2], [1, 1], [2, 0]]]]";
    let source = program(&format!(
        "csp({domains}, {relation}, 8), solve_constraints({domains}, {relation}, 8), sat({domains}, {relation}), sat([[0, 1]], [[[0], []]])"
    ));
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(
        tree,
        "([[0, 2], [1, 1], [2, 0]], [[0, 2], [1, 1], [2, 0]], true, false)"
    );
}

#[test]
fn malformed_or_unbounded_table_constraints_fail_typed_in_both_engines() {
    let cases = [
        (
            "csp([[0, 1], [0, 1]], [[[0, 0], [[0, 0]]]], 8)",
            "DomainError",
        ),
        (
            "csp([[0, 1]], [[[0], [[2]]]], 8)",
            "DomainError",
        ),
        (
            "csp([[0, 1], [0, 1]], [[[0, 1], [[0]]]], 8)",
            "ShapeError",
        ),
        (
            "solve_constraints([[0, 1], [0, 1]], [], 3)",
            "ResourceLimit",
        ),
        (
            "sat([[0, 1, 2, 3, 4, 5, 6, 7], [0, 1, 2, 3, 4, 5, 6, 7], [0, 1, 2, 3, 4, 5, 6, 7], [0, 1, 2, 3, 4, 5, 6, 7], [0, 1, 2, 3, 4, 5, 6, 7], [0, 1, 2, 3, 4, 5, 6, 7], [0, 1, 2, 3, 4, 5, 6, 7]], [])",
            "ResourceLimit",
        ),
    ];
    for (call, kind) in cases {
        let source = program(call);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{call}: {error}");
        }
    }
}
