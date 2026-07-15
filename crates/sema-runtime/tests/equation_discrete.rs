//! Bounded combinatorics, graph, and discrete-dynamics parity across both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-discrete")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn program(body: &str) -> String {
    format!(
        "equation update(state) -> any:\n    return [0.5 * state[0] + 1.0]\n\nequation bad_update(state) -> any:\n    return [state[0], 1.0]\n\nequation solve() -> any:\n    return ({body})\n\ndef main() -> any !{{}}:\n    return solve()\n"
    )
}

#[test]
fn discrete_results_cross_both_engines_and_reenter_runtime() {
    let source = program(
        "finite_difference([1, 4, 9, 16], 2), recurrence([0, 1], [1, 1], 8), combinations([1, 2, 3], 2), permutations([1, 2, 3], 2), integer_partitions(5), stirling_numbers(5, 2, 2), mobius_inversion([1, 3, 4, 7]), shortest_path([[0.0, 2.0, 5.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]], 0, 2), connected_components([[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]]), max_flow([[0.0, 3.0, 2.0, 0.0], [0.0, 0.0, 1.0, 2.0], [0.0, 0.0, 0.0, 3.0], [0.0, 0.0, 0.0, 0.0]], 0, 3), matching([[1.0, 1.0, 0.0], [0.0, 1.0, 1.0]]), coloring([[0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 0.0]]), graph_laplacian([[0.0, 2.0], [2.0, 0.0]]), orbit(update, [0.0], 3)",
    );
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    for expected in [
        "[2, 2]",
        "[0, 1, 1, 2, 3, 5, 8, 13]",
        "[[1, 2], [1, 3], [2, 3]]",
        "[[5], [4, 1]",
        "15",
        "[1, 2, 3, 4]",
        "(3.0, [0, 1, 2])",
        "[[0, 1], [2]]",
        "5.0",
        "[[0, 0], [1, 1]]",
        "[0, 1, 2]",
        "Tensor[2, 2]",
        "Tensor[4, 1]",
    ] {
        assert!(tree.contains(expected), "missing {expected}: {tree}");
    }
}

#[test]
fn discrete_limits_domains_and_shapes_fail_typed_in_both_engines() {
    let cases = [
        ("finite_difference([1, 2], 2)", "DomainError"),
        ("recurrence([0, 1], [1], 4)", "ShapeError"),
        (
            "permutations([0, 1, 2, 3, 4, 5, 6, 7, 8], 9)",
            "ResourceLimit",
        ),
        (
            "shortest_path([[0.0, 0.0], [0.0, 0.0]], 0, 1)",
            "DomainError",
        ),
        ("graph_laplacian([[0.0, 1.0], [0.0, 0.0]])", "DomainError"),
        ("orbit(bad_update, [0.0], 1)", "ShapeError"),
        ("max_flow([[0.0]], 0, 0)", "DomainError"),
    ];
    for (call, kind) in cases {
        let source = program(call);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{call}: {error}");
        }
    }
}

#[test]
fn discrete_arity_is_rejected_before_operand_evaluation() {
    let source = program("shortest_path(undefined_graph, 0)");
    for vm in [false, true] {
        let error = run(&source, vm).unwrap_err();
        assert!(error.starts_with("ShapeError"), "{error}");
        assert!(error.contains("3 arguments"), "{error}");
    }
}
