//! Equation-level dense linear algebra contracts across both runtime engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-linalg")
        .join(std::process::id().to_string())
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run(source: &str, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(&project(source), vm).map(|outcome| outcome.main_result.display())
}

fn top_level_equation(expression: &str) -> String {
    format!(
        "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
    )
}

#[test]
fn checked_linalg_results_cross_the_equation_runtime_boundary() {
    let source = r#"def main() -> any !{}:
    equation:
        result := (det([[1.0, 2.0], [3.0, 4.0]]), solve([[2.0, 0.0], [0.0, 4.0]], [2.0, 8.0]), inv([[4.0, 7.0], [2.0, 6.0]]), qr([[1.0, 0.0], [0.0, 2.0]]), svd([[3.0, 0.0], [0.0, 2.0]]), rank([[1e-12]]), eigh([[2.0, 1.0], [1.0, 2.0]]))
    return result
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(
        tree.starts_with("(-2.0, Tensor[2]([1, 2]), Tensor[2, 2]"),
        "{tree}"
    );
    assert!(tree.contains("Tensor[2]([1, 3])"), "{tree}");
    assert!(tree.contains("Tensor[2]([3, 2]), Tensor[2, 2]"), "{tree}");
    assert!(tree.contains("), 1, (Tensor[2]([1, 3])"), "{tree}");
}

#[test]
fn svd_derived_solvers_and_aliases_match_across_both_engines() {
    let source = r#"equation derived_solvers() -> any:
    a := [[2.0, 0.0, 0.0], [0.0, 4.0, 0.0]]
    b := [[1.0], [1.0]]
    rhs := [1.0, 3.0]
    return (pinv(a), pseudoinverse(a), cond(a), condition_number(a), lstsq(b, rhs), least_squares(b, rhs))

def main() -> any !{}:
    output = derived_solvers()
    fit = output[4]
    return (all(output[0] == output[1]), output[2] == output[3], output[4] == output[5], shape(output[0]), fit[2], abs(output[2] - 2.0) < 1e-12, abs(fit[0][0] - 2.0) < 1e-12, abs(fit[1] * fit[1] - 2.0) < 1e-12, abs(fit[3][0] * fit[3][0] - 2.0) < 1e-12)
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(
        tree,
        "(true, true, true, [3, 2], 1, true, true, true, true)"
    );
}

#[test]
fn descriptive_and_symbolic_linalg_spellings_cross_both_engines() {
    let source = r#"equation spellings() -> any:
    a := [[1.0, 2.0], [3.0, 4.0]]
    b := [[2.0, 0.0], [1.0, 2.0]]
    return (
        determinant(a) == -2.0,
        inverse([[2.0, 0.0], [0.0, 4.0]]) == inv([[2.0, 0.0], [0.0, 4.0]]),
        linalg.solve([[2.0, 0.0], [0.0, 4.0]], [2.0, 8.0]) == solve([[2.0, 0.0], [0.0, 4.0]], [2.0, 8.0]),
        trace(a) == 5.0,
        transpose(a) == a^T,
        adjoint(a) == a^T,
        norm([3.0, 4.0]) == 5.0,
        norm([3.0, -4.0], 1) == 7.0,
        inner([1.0, 2.0], [3.0, 4.0]) == 11.0,
        outer([1.0, 2.0], [3.0, 4.0])[0][0] == 3.0,
        outer([1.0, 2.0], [3.0, 4.0])[1][1] == 8.0,
        kron([[1.0, 2.0]], [[3.0], [4.0]]) == [[1.0, 2.0]] ⊗ [[3.0], [4.0]],
        hadamard(a, b) == a ⊙ b,
        ‖[3.0, 4.0]‖_2 == 5.0,
        ⟨[1.0, 2.0], [3.0, 4.0]⟩ == 11.0,
    )

def main() -> any !{}:
    return spellings()
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(tree, format!("({})", ["true"; 15].join(", ")));
}

#[test]
fn typed_linalg_failures_survive_top_level_equation_calls() {
    for (expression, kind) in [
        ("det([[true]])", "DTypeError:"),
        ("inv([[1.0, 2.0], [2.0, 4.0]])", "SingularMatrix:"),
        ("eigh([[1.0, 2.0], [0.0, 1.0]])", "NonSymmetric:"),
        ("svd([[true]])", "DTypeError:"),
        ("svd([])", "ShapeError:"),
        ("pinv([[true]])", "DTypeError:"),
        ("cond([1.0])", "ShapeError:"),
        ("lstsq([[1.0]], [1.0, 2.0])", "ShapeError:"),
        ("lstsq([[1.0]], [inf])", "NonFinite:"),
    ] {
        let source = top_level_equation(expression);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
        }
    }
}

#[test]
fn symbolic_solve_is_not_checked_against_the_matrix_solve_signature() {
    let errors = |source: &str| -> Vec<String> {
        sema_runtime::check::check_project(&project(source))
            .unwrap()
            .into_iter()
            .filter(|diagnostic| diagnostic.severity == sema_runtime::check::Severity::Error)
            .map(|diagnostic| diagnostic.message)
            .collect()
    };
    let symbolic = "equation roots() -> list[QQ]:\n    return solve(\"x\"^2 - 5*\"x\" + 6, \"x\")\n\ndef main() -> any !{}:\n    return roots()\n";
    assert_eq!(errors(symbolic), Vec::<String>::new());
    for vm in [false, true] {
        assert_eq!(run(symbolic, vm).unwrap(), "[2, 3]", "vm={vm}");
    }
    for (name, matrix) in [
        ("x", "equation x() -> str:\n    return solve([[2.0, 0.0], [0.0, 4.0]], [2.0, 8.0])\n\ndef main() -> any !{}:\n    return x()\n"),
        ("f", "equation f(M) -> str:\n    return det(M)\n\ndef main() -> any !{}:\n    return f([[1.0]])\n"),
    ] {
        let rejected = errors(matrix);
        let expected = format!("but equation `{name}` declares `str`");
        assert!(
            rejected.iter().any(|message| message.contains(&expected)),
            "{rejected:?}"
        );
    }
}

#[test]
fn empty_dense_tensor_matrices_fail_in_both_engines() {
    for name in [
        "det",
        "solve",
        "inv",
        "qr",
        "svd",
        "rank",
        "eigh",
        "pinv",
        "pseudoinverse",
        "cond",
        "condition_number",
        "lstsq",
        "least_squares",
    ] {
        let call = match name {
            "solve" | "lstsq" | "least_squares" => format!("{name}(empty, [])"),
            _ => format!("{name}(empty)"),
        };
        let source = format!(
            "def main() -> any !{{}}:\n    empty = zeros([0, 0])\n    equation:\n        result := {call}\n    return result\n"
        );
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with("ShapeError:"), "{name}, vm={vm}: {error}");
        }
    }
}

#[test]
fn linalg_arity_fails_before_argument_evaluation() {
    for name in [
        "det",
        "svd",
        "rank",
        "pinv",
        "pseudoinverse",
        "cond",
        "condition_number",
    ] {
        let source = top_level_equation(&format!("{name}([[1.0]], missing)"));
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(
                error.contains(&format!("expected 1 argument(s) for {name}")),
                "vm={vm}: {error}"
            );
            assert!(!error.contains("Undefined"), "vm={vm}: {error}");
        }
    }
    for name in ["lstsq", "least_squares"] {
        let source = top_level_equation(&format!("{name}([[1.0]], [1.0], missing)"));
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(
                error.contains(&format!("expected 2 argument(s) for {name}")),
                "vm={vm}: {error}"
            );
            assert!(!error.contains("Undefined"), "vm={vm}: {error}");
        }
    }
}

#[test]
fn svd_derived_work_limit_is_typed_in_both_engines() {
    let source = r#"equation expensive(matrix: any) -> any:
    return pinv(matrix)

def main() -> any !{}:
    return expensive(zeros([28, 28]))
"#;
    for vm in [false, true] {
        let error = run(source, vm).unwrap_err();
        assert!(
            error.starts_with("ResourceLimit:") && error.contains("pseudoinverse worst-case work"),
            "vm={vm}: {error}"
        );
    }
}

#[test]
fn rank_is_invariant_under_nonzero_scaling_and_svd_shapes_are_reduced() {
    let source = top_level_equation(
        "(rank([[1e-200, 0.0], [0.0, 5e-201], [0.0, 0.0]]), rank([[1e200, 0.0], [0.0, 5e199], [0.0, 0.0]]), svd([[1.0, 0.0, 0.0], [0.0, 0.5, 0.0]]))",
    );
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.starts_with("(2, 2, (Tensor[2, 2]"), "{tree}");
    assert!(tree.contains("Tensor[2]([1, 0.5])"), "{tree}");
    assert!(tree.contains("Tensor[2, 3]"), "{tree}");
}

#[test]
fn least_squares_accepts_representable_extreme_finite_scale() {
    let source = r#"equation extreme_fit() -> any:
    return lstsq([[1e200]], [1e200])

def main() -> any !{}:
    fit = extreme_fit()
    return (fit[0][0] == 1.0, fit[1] == 0.0, fit[2] == 1)
"#;
    for vm in [false, true] {
        assert_eq!(run(source, vm).unwrap(), "(true, true, true)", "vm={vm}");
    }
}

#[test]
fn least_squares_preserves_subnormal_projection_cancellation_and_cutoff_rank() {
    let source = r#"equation extreme_fits() -> any:
    return (lstsq([[5e-324], [5e-324]], [5e-324, 0.0]), lstsq([[8e307], [8e307]], [4.0, -4.0]))

equation cutoff_profile() -> any:
    base := [[1e-323, 1e-323], [1e-323, 1.5e-323]]
    scaled := [[2e-323, 2e-323], [2e-323, 3e-323]]
    return (lstsq(base, [5e-324, 0.0]), lstsq(scaled, [5e-324, 0.0]), rank(base), rank(scaled), cond(base), cond(scaled))

def main() -> any !{}:
    fits = extreme_fits()
    subnormal = fits[0]
    cancelling = fits[1]
    cutoff = cutoff_profile()
    base = cutoff[0]
    scaled = cutoff[1]
    return (abs(subnormal[0][0] - 0.5) < 1e-15, subnormal[1] == 5e-324, subnormal[2] == 1, abs(cancelling[0][0]) < 1e-322, abs(cancelling[1] * cancelling[1] - 32.0) < 1e-12, cancelling[2] == 1, abs(base[0][0] - 1.5) < 1e-14, abs(base[0][1] + 1.0) < 1e-14, base[1] == 0.0, base[2] == 2, abs(scaled[0][0] - 0.75) < 1e-14, abs(scaled[0][1] + 0.5) < 1e-14, scaled[1] == 0.0, scaled[2] == 2, cutoff[2] == 2, cutoff[3] == 2, abs(cutoff[4] - cutoff[5]) < 1e-12)
"#;
    for vm in [false, true] {
        assert_eq!(
            run(source, vm).unwrap(),
            "(true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true, true)",
            "vm={vm}"
        );
    }
}

#[test]
fn subspace_and_hermitian_eigen_spellings_cross_both_engines() {
    let source = r#"equation subspaces() -> any:
    singular := [[1.0, 2.0], [2.0, 4.0]]
    diagonal := [[2.0, 0.0], [0.0, 3.0]]
    return (rank(image(singular)), rank(im(singular)), rank(span(singular)), rank(nullspace(singular)), rank(ker(singular)), eigenvalues(diagonal), spectrum(diagonal), spec(diagonal), eig(diagonal)[0], rank(eigenvectors(diagonal)))

def main() -> any !{}:
    return subspaces()
"#;
    for vm in [false, true] {
        assert_eq!(
            run(source, vm).unwrap(),
            "(1, 1, 1, 1, 1, Tensor[2]([2, 3]), Tensor[2]([2, 3]), Tensor[2]([2, 3]), Tensor[2]([2, 3]), 2)",
            "vm={vm}"
        );
    }

    let wide = top_level_equation("nullspace([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]])");
    for vm in [false, true] {
        let error = run(&wide, vm).unwrap_err();
        assert!(error.contains("full-SVD"), "vm={vm}: {error}");
    }
}
