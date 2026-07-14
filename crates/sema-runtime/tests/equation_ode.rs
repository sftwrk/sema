//! Public parameterized ODE contracts across tree-walker and VM execution.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-ode")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run(source: &str, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(&project(source), vm).map(|outcome| outcome.main_result.display())
}

fn program(rhs: &str, call: &str) -> String {
    format!(
        "equation rhs(t, y) -> any:\n    return {rhs}\n\nequation solve() -> any:\n    return {call}\n\ndef main() -> any !{{}}:\n    result = solve()\n    approx = result[0]\n    return (approx.value, approx.method, approx.converged, approx.iterations, approx.residual, result[1], result[2])\n"
    )
}

#[test]
fn rk45_result_and_evidence_cross_both_runtime_engines() {
    let source = program(
        "[0 - y[0]]",
        "ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], \"rk45\")",
    );
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("Tensor[1]([0.367879"), "{tree}");
    assert!(tree.contains("ode:rk45:dormand-prince-5(4)"), "{tree}");
    assert!(tree.contains("true"), "{tree}");
}

#[test]
fn rk45_parameter_vector_crosses_both_runtime_engines() {
    let source = "equation rhs(t, y, rate) -> any:\n    return [rate * y[0]]\n\nequation solve() -> any:\n    return ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [-1.0], \"rk45\")\n\ndef main() -> any !{}:\n    result = solve()\n    return result[0].value\n";
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("Tensor[1]([0.367879"), "{tree}");
}

#[test]
fn callback_shape_and_domain_failures_are_typed() {
    for (rhs, kind, detail) in [
        ("1.0", "ShapeError:", "callback derivative"),
        ("[1.0, 2.0]", "DomainError:", "returned dimension 2"),
        ("[0.0 / 0.0]", "DomainError:", "division by zero"),
        ("missing", "Undefined:", "undefined `missing`"),
        ("[(2^100000) * y[0]]", "ResourceLimit:", "16384"),
    ] {
        let source = program(
            rhs,
            "ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], \"rk45\")",
        );
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with(kind), "vm={vm}: {error}");
            assert!(error.contains(detail), "vm={vm}: {error}");
        }
    }
}

#[test]
fn rk45_bounds_and_preflights_are_typed() {
    let resource = program(
        "[(0 - 1000000.0) * y[0]]",
        "ode(rhs, 0.0, [1.0], 10.0, 1e-12, 1e-15, 4, [], \"rk45\")",
    );
    for vm in [false, true] {
        let error = run(&resource, vm).unwrap_err();
        assert!(error.starts_with("ResourceLimit:"), "vm={vm}: {error}");
        assert!(error.contains("exhausted 4 steps"), "vm={vm}: {error}");

        let arity = program("[0 - y[0]]", "ode(rhs, missing)");
        let error = run(&arity, vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(error.contains("9 arguments"), "vm={vm}: {error}");
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");

        let callback_arity = program(
            "[0 - t]",
            "ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 100, [], \"rk45\")",
        )
        .replacen("rhs(t, y)", "rhs(t)", 1);
        let error = run(&callback_arity, vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(error.contains("exactly 2 arguments"), "vm={vm}: {error}");

        let parameter_arity = program(
            "[0 - y[0]]",
            "ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 100, [-1.0], \"rk45\")",
        );
        let error = run(&parameter_arity, vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(error.contains("exactly 3 arguments"), "vm={vm}: {error}");

        let empty = program(
            "[]",
            "ode(rhs, 0.0, [], 1.0, 1e-9, 1e-12, 100, [], \"rk45\")",
        );
        let error = run(&empty, vm).unwrap_err();
        assert!(error.starts_with("DomainError:"), "vm={vm}: {error}");
        assert!(
            error.contains("dimension must be in 1..=256"),
            "vm={vm}: {error}"
        );

        let non_finite_params = program(
            "[0 - y[0]]",
            "ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 100, [1.0 / 0.0], \"rk45\")",
        );
        let error = run(&non_finite_params, vm).unwrap_err();
        assert!(error.starts_with("DomainError:"), "vm={vm}: {error}");

        let oversized_params = vec!["0.0"; 65].join(", ");
        let oversized = program(
            "[0 - y[0]]",
            &format!("ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 100, [{oversized_params}], \"rk45\")"),
        );
        let error = run(&oversized, vm).unwrap_err();
        assert!(error.starts_with("ResourceLimit:"), "vm={vm}: {error}");
        assert!(error.contains("maximum 64"), "vm={vm}: {error}");

        let unsupported = program(
            "[0 - y[0]]",
            "ode(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 100, [], \"adams\")",
        );
        let error = run(&unsupported, vm).unwrap_err();
        assert!(error.starts_with("DomainError:"), "vm={vm}: {error}");
        assert!(
            error.contains("unsupported ODE method `adams`"),
            "vm={vm}: {error}"
        );

        let removed = program(
            "[0 - y[0]]",
            "ode_rk45(rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 100, [])",
        );
        let error = run(&removed, vm).unwrap_err();
        assert!(error.starts_with("Undefined:"), "vm={vm}: {error}");
    }
}
