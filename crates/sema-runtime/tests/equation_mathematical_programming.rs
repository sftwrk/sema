//! Bounded QP/NLP/MIP results and failures across both equation engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-mathematical-programming")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn program(body: &str) -> String {
    format!(
        "equation objective(point) -> any:\n    return (point[0] - 1.5)^2 + 2 * (point[1] + 0.5)^2\n\nequation solve() -> any:\n    return {body}\n\ndef main() -> any !{{}}:\n    results = solve()\n    return (results[0].status, results[0].scope, results[0].solution[0], results[1].status, results[1].scope, results[1].objective, results[2].status, results[2].relative_gap, results[2].solution[0])\n"
    )
}

#[test]
fn qp_nlp_and_mip_results_reenter_runtime_fields_in_both_engines() {
    let body = r#"(quadratic_program([[2, 0], [0, 2]], [-2, -4], [[1, 1], [1, 0], [0, 1]], [2.5, 2, 2]), nonlinear_program(objective, [0, 0], [-2, -2], [2, 2], 1000, 0.0000001, "projected_gradient_fd"), mixed_integer_program([5, 4], [[6, 4], [1, 2], [-1, 1]], [24, 6, 1], [0, 1]))"#;
    let source = program(body);
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("Optimal"), "{tree}");
    assert!(tree.contains("LocallyOptimal"), "{tree}");
    assert!(tree.contains("global-convex"), "{tree}");
    assert!(tree.contains("local-first-order"), "{tree}");
    assert!(tree.ends_with(", 4.0)"), "{tree}");
}

#[test]
fn compact_solver_aliases_share_status_and_scope() {
    let body = r#"(qp([[2, 0], [0, 2]], [-2, -4], [[1, 1], [1, 0], [0, 1]], [2.5, 2, 2]), nlp(objective, [0, 0], [-2, -2], [2, 2], 1000, 0.0000001, "projected_gradient_fd"), mip([5, 4], [[6, 4], [1, 2], [-1, 1]], [24, 6, 1], [0, 1]))"#;
    let source = program(body);
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("Optimal"), "{tree}");
    assert!(tree.contains("LocallyOptimal"), "{tree}");
}

#[test]
fn solver_limits_classifications_and_callback_failures_stay_explicit() {
    let cases = [
        (
            "equation solve() -> any:\n    return quadratic_program([[0]], [1], [[1]], [1])\n\ndef main() -> any !{}:\n    return solve()\n",
            "DomainError:",
        ),
        (
            "equation solve() -> any:\n    return quadratic_program([[2, 0], [0, 2]], [-2, -4], [[1, 1], [1, 0], [0, 1]], [2.5, 2, 2], 1)\n\ndef main() -> any !{}:\n    return solve()\n",
            "ResourceLimit:",
        ),
        (
            "equation solve() -> any:\n    return nonlinear_program(missing, [0], [-1], [1], 10, 0.000001, \"bad\")\n\ndef main() -> any !{}:\n    return solve()\n",
            "DomainError:",
        ),
        (
            "equation bad(point) -> any:\n    return true\n\nequation solve() -> any:\n    return nonlinear_program(bad, [0], [-1], [1], 10, 0.000001, \"projected_gradient_fd\")\n\ndef main() -> any !{}:\n    return solve()\n",
            "DTypeError:",
        ),
        (
            "equation solve() -> any:\n    return mixed_integer_program([1], [[1]], [2], [1])\n\ndef main() -> any !{}:\n    return solve()\n",
            "DTypeError:",
        ),
        (
            "equation solve() -> any:\n    return mixed_integer_program([1], missing)\n\ndef main() -> any !{}:\n    return solve()\n",
            "ShapeError:",
        ),
    ];
    for vm in [false, true] {
        for (source, kind) in cases {
            let error = run(source, vm).unwrap_err();
            assert!(error.starts_with(kind), "vm={vm}: {error}");
            if source.contains("missing") {
                assert!(!error.contains("Undefined"), "vm={vm}: {error}");
            }
        }
        let classified = run(
            "equation solve() -> any:\n    return (quadratic_program([[2]], [0], [[1]], [-1]), mixed_integer_program([1], [[-1]], [0], [0]))\n\ndef main() -> any !{}:\n    results = solve()\n    return (results[0].status, results[1].status)\n",
            vm,
        )
        .unwrap();
        assert_eq!(classified, "(\"Infeasible\", \"RelaxationUnbounded\")");
        let limited = run(
            "equation solve() -> any:\n    return mixed_integer_program([1, 1], [[2, 1]], [2.5], [0, 1], 1)\n\ndef main() -> any !{}:\n    return solve().status\n",
            vm,
        )
        .unwrap();
        assert_eq!(limited, "NodeLimit");
    }
}
