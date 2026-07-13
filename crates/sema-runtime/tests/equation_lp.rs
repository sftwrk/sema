//! Public bounded linear-program contracts across tree and VM execution.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-lp")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run(source: &str, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(&project(source), vm).map(|outcome| outcome.main_result.display())
}

fn program(call: &str) -> String {
    format!(
        "equation solve_lp() -> any:\n    return {call}\n\ndef main() -> any !{{}}:\n    result = solve_lp()\n    return (result.status, result.solution, result.objective, result.primal_residual, result.iterations, result.method)\n"
    )
}

#[test]
fn bounded_lp_result_and_alias_cross_both_runtime_engines() {
    for call in [
        "linear_program([3.0, 2.0], [[1.0, 1.0], [1.0, 0.0], [0.0, 1.0]], [4.0, 2.0, 3.0])",
        "lp([3.0, 2.0], [[1.0, 1.0], [1.0, 0.0], [0.0, 1.0]], [4.0, 2.0, 3.0])",
    ] {
        let source = program(call);
        let tree = run(&source, false).unwrap();
        let vm = run(&source, true).unwrap();
        assert_eq!(tree, vm);
        assert!(tree.contains("Optimal"), "{tree}");
        assert!(tree.contains("Tensor[2]([2, 2])"), "{tree}");
        assert!(tree.contains("10.0"), "{tree}");
        assert!(tree.contains("two-phase-simplex-bland"), "{tree}");
    }
}

#[test]
fn nonoptimal_statuses_never_fabricate_optima() {
    for (call, status) in [
        (
            "linear_program([1.0], [[1.0], [-1.0]], [0.0, -1.0])",
            "Infeasible",
        ),
        ("linear_program([1.0], [[-1.0]], [0.0])", "Unbounded"),
        (
            "linear_program([1e308], [[1.0]], [2.0])",
            "NumericalFailure",
        ),
    ] {
        let source = program(call);
        for vm in [false, true] {
            let output = run(&source, vm).unwrap();
            assert!(output.contains(status), "vm={vm}: {output}");
            assert!(output.matches("None").count() >= 3, "vm={vm}: {output}");
        }
    }

    let source = program(
        "linear_program([3.0, 2.0], [[1.0, 1.0], [1.0, 0.0], [0.0, 1.0]], [4.0, 2.0, 3.0], 1)",
    );
    for vm in [false, true] {
        let output = run(&source, vm).unwrap();
        assert!(output.contains("IterationLimit"), "vm={vm}: {output}");
        assert!(output.contains(", 1,"), "vm={vm}: {output}");
    }
}

#[test]
fn lp_rejects_arity_shape_dtype_nonfinite_and_resource_errors() {
    for (call, kind, detail) in [
        (
            "linear_program([1.0], missing)",
            "ShapeError:",
            "3 or 4 arguments",
        ),
        (
            "linear_program([1.0, 2.0], [[1.0]], [1.0])",
            "ShapeError:",
            "A shape",
        ),
        (
            "linear_program([true], [[1.0]], [1.0])",
            "DTypeError:",
            "dense-real",
        ),
        (
            "linear_program([inf], [[1.0]], [1.0])",
            "NonFinite:",
            "not finite",
        ),
        (
            "linear_program([1.0], [[1.0]], [1.0], 0)",
            "ResourceLimit:",
            "max_iterations",
        ),
    ] {
        let source = program(call);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{call}, vm={vm}: {error}");
            assert!(error.contains(detail), "{call}, vm={vm}: {error}");
            if call.contains("missing") {
                assert!(!error.contains("Undefined"), "vm={vm}: {error}");
            }
        }
    }
}
