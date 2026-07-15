//! Bounded polynomial interpolation across the tree-walker and bytecode VM.
//!
//! Equation literals are exact by construction, so the exact lane is driven
//! by literal programs while the strict finite-real lane is driven by float
//! arguments crossing the ordinary-to-equation boundary.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run_program(program: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-interpolation")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), program).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn run(expression: &str, vm: bool) -> Result<String, String> {
    run_program(
        &format!(
            "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
        ),
        vm,
    )
}

#[test]
fn bounded_interpolation_crosses_both_runtime_engines() {
    // (0, 1), (1, 3), (2, 7) lie exactly on x^2 + x + 1; every literal lane
    // stays exact, including rational knots and the deterministic padded
    // coefficient shape for collinear points.
    let expression = "(interpolate([0, 1, 2], [1, 3, 7], 1 / 2), \
                      interpolate((0, 1, 2), (1, 3, 7), 4), \
                      interpolate([1 / 2, 3 / 2, -5 / 2], [1 / 3, 2 / 3, 4 / 3], 3 / 2), \
                      polynomial_interpolate([0, 1, 2], [1, 3, 7]), \
                      polynomial_interpolate([5], [9]), \
                      polynomial_interpolate([0, 1, 2], [1, 2, 3]))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(tree, "(7/4, 21, 2/3, [1, 1, 1], [9], [1, 1, 0])");
}

#[test]
fn float_arguments_select_the_strict_finite_real_lane_in_both_engines() {
    let program = "equation probe(xs: any, ys: any, x: any) -> any:\n    return (interpolate(xs, ys, x), polynomial_interpolate(xs, ys), interpolate([0, 1], [1, 3], x), interpolate(convolve([1.0], [1.0, 2.0]), ys, x))\n\ndef main() -> any !{}:\n    return probe([0.0, 1.0], [1.0, 3.0], 0.5)\n";
    let tree = run_program(program, false).unwrap();
    let vm = run_program(program, true).unwrap();
    assert_eq!(tree, vm);
    // One float anywhere selects the f64 lane; the convolve knots exercise the
    // rank-1 vector axis (line through (1, 1) and (2, 3) evaluated at 0.5).
    assert_eq!(tree, "(2.0, [1.0, 2.0], 2.0, 0.0)");
}

#[test]
fn piecewise_spline_resample_and_rbf_surfaces_cross_both_engines() {
    let expression = "(linear_interpolate([0.0, 1.0], [1.0, 3.0], 0.5) == 2.0, nearest_interpolate([0.0, 1.0], [1.0, 3.0], 0.5) == 1.0, spline([0.0, 1.0], [1.0, 3.0], 0.5) == 2.0, cubic_spline([0.0, 1.0], [1.0, 3.0], 0.5) == 2.0, abs(bspline([0.0, 1.0, 2.0], 1, 0.5) - 1.0) < 1e-15, mean(resample([0.0, 2.0], 5)) == 1.0, rbf_interpolate([[0.0], [1.0]], [0.0, 1.0], [0.5], 1.0) > 0.0, rbf_interpolate([[0.0], [1.0]], [0.0, 1.0], [0.5], 1.0) < 1.0)";
    for vm in [false, true] {
        assert_eq!(
            run(expression, vm).unwrap(),
            "(true, true, true, true, true, true, true, true)",
            "vm={vm}"
        );
        assert_eq!(
            run("resample([0.0, 2.0], 5)", vm).unwrap(),
            "Tensor[5]([0, 0.5, 1, 1.5, 2])",
            "vm={vm}"
        );
    }
}

#[test]
fn interpolation_failures_are_typed_and_preflighted() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("interpolate([0, 0], [1, 2], 1)", "DomainError:"),
            ("interpolate([], [], 1)", "DomainError:"),
            ("interpolate([0, 1], [1], 1)", "ShapeError:"),
            ("interpolate(5, [1, 3], 1)", "ShapeError:"),
            ("interpolate([0, 1], [1, 3], true)", "DTypeError:"),
            ("interpolate([0, true], [1, 3], 1)", "DTypeError:"),
            ("polynomial_interpolate([0, 1], [1, true])", "DTypeError:"),
            (
                "interpolate([0, 1 / 2 ^ 8000], [0, 2 ^ 8000], 2 ^ 8000)",
                "ResourceLimit:",
            ),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
        }

        // The shared 64-point ceiling is preflighted before any element work.
        let knots = (0..65)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let error = run(&format!("polynomial_interpolate([{knots}], [{knots}])"), vm).unwrap_err();
        assert!(error.starts_with("ResourceLimit:"), "vm={vm}: {error}");

        // Arity is rejected before arguments are evaluated.
        for expression in [
            "interpolate(missing, [1], 1, 4)",
            "interpolate([0, 1], [1, 3])",
            "polynomial_interpolate(missing)",
            "polynomial_interpolate([0], [1], extra)",
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(
                error.starts_with("ShapeError:"),
                "{expression}, vm={vm}: {error}"
            );
            assert!(
                !error.contains("Undefined"),
                "{expression}, vm={vm}: {error}"
            );
        }

        // Strict finite-real boundaries: non-finite query, duplicate float
        // knots, and finite inputs whose coefficients overflow f64.
        for (arguments, kind) in [
            ("[0.0, 1.0], [1.0, 3.0], math.nan", "NonFinite:"),
            ("[0.5, 0.5], [1.0, 3.0], 0.25", "DomainError:"),
            (
                "[0.0, 1e-300, 2e-300], [0.0, 1e300, -1e300], 0.5",
                "NonFinite:",
            ),
        ] {
            let program = format!(
                "import math\n\nequation probe(xs: any, ys: any, x: any) -> any:\n    return interpolate(xs, ys, x)\n\ndef main() -> any !{{}}:\n    return probe({arguments})\n"
            );
            let error = run_program(&program, vm).unwrap_err();
            assert!(error.starts_with(kind), "{arguments}, vm={vm}: {error}");
        }
    }
}
