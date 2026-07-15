//! Stiff ODE, residual DAE, and bounded PDE parity across both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-differential-equations")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn stiff_ode_and_residual_dae_cross_both_engines_with_evidence() {
    let source = "equation stiff_rhs(t, y) -> any:\n    return [-1000.0 * (y[0] - cos(t)) - sin(t)]\n\nequation residual(t, y, ydot) -> any:\n    return [ydot[0] + y[0], y[1] - y[0]^2]\n\nequation solve() -> any:\n    return (ode(stiff_rhs, 0.0, [1.0], 1.0, 0.00001, 0.00000001, 100000, [], \"backward_euler\"), dae(residual, 0.0, [1.0, 1.0], [-1.0, -2.0], 1.0, 0.00001, 0.00000001, 100000, [], \"backward_euler\"))\n\ndef main() -> any !{}:\n    results = solve()\n    ode_result = results[0][0]\n    dae_result = results[1][0]\n    return (ode_result.value[0], ode_result.method, ode_result.residual, dae_result.value[0], dae_result.value[1], dae_result.method)\n";
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("0.5403"), "{tree}");
    assert!(tree.contains("0.3682"), "{tree}");
    assert!(tree.contains("0.1356"), "{tree}");
    assert!(tree.contains("ode:backward-euler:step-doubling"), "{tree}");
    assert!(
        tree.contains("dae:backward-euler:residual-step-doubling"),
        "{tree}"
    );
}

#[test]
fn poisson_heat_and_wave_results_reenter_runtime_code() {
    let source = "equation solve() -> any:\n    return (poisson([2.0, 2.0, 2.0], 0.0, 1.0, 0.0, 0.0), heat_equation([0.0, 1.0, 0.0], 0.1, 0.5, 0.01, 10, 0.0, 0.0), wave_equation([0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 1.0, 0.5, 0.01, 10, 0.0, 0.0))\n\ndef main() -> any !{}:\n    results = solve()\n    return (results[0].value[1], results[0].value[2], results[0].method, results[1].value[1], results[1].method, results[2].value[1], results[2].method)\n";
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("0.1875"), "{tree}");
    assert!(tree.contains("0.2499"), "{tree}");
    assert!(tree.contains("pde:poisson-1d"), "{tree}");
    assert!(tree.contains("pde:heat-1d"), "{tree}");
    assert!(tree.contains("pde:wave-1d"), "{tree}");
}

#[test]
fn differential_solver_preflights_and_failures_remain_typed() {
    let cases = [
        (
            "equation residual(t, y, ydot) -> any:\n    return [ydot[0] + y[0]]\n\nequation solve() -> any:\n    return dae(residual, 0.0, [1.0], [0.0], 1.0, 0.00001, 0.00000001, 100, [], \"backward_euler\")\n\ndef main() -> any !{}:\n    return solve()\n",
            "DomainError:",
            "inconsistent",
        ),
        (
            "equation solve() -> any:\n    return wave_equation([0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 2.0, 0.1, 0.1, 1, 0.0, 0.0)\n\ndef main() -> any !{}:\n    return solve()\n",
            "DomainError:",
            "CFL",
        ),
        (
            "equation solve() -> any:\n    return heat_equation([1.0, 1.0, 0.0], 0.1, 0.5, 0.01, 1, 0.0, 0.0)\n\ndef main() -> any !{}:\n    return solve()\n",
            "DomainError:",
            "endpoints",
        ),
        (
            "equation solve() -> any:\n    return poisson([], 0.0, 1.0, 0.0, 0.0)\n\ndef main() -> any !{}:\n    return solve()\n",
            "DomainError:",
            "point count",
        ),
        (
            "equation solve() -> any:\n    return heat_equation(missing)\n\ndef main() -> any !{}:\n    return solve()\n",
            "ShapeError:",
            "7 arguments",
        ),
    ];
    for vm in [false, true] {
        for (source, kind, detail) in cases {
            let error = run(source, vm).unwrap_err();
            assert!(error.starts_with(kind), "vm={vm}: {error}");
            assert!(error.contains(detail), "vm={vm}: {error}");
            if detail == "7 arguments" {
                assert!(!error.contains("Undefined"), "vm={vm}: {error}");
            }
        }
    }
}
