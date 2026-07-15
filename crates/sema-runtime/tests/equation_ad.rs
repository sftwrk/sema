//! Public equation forward-AD contracts across tree-walker and bytecode VM.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(expression: &str, vm: bool) -> Result<String, String> {
    run_source(
        format!(
            "equation probe(x: f64, y: f64) -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe(2.0, 3.0)\n"
        ),
        vm,
    )
}

fn run_source(source: String, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-ad")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn jvp_gradient_and_jacobian_are_public_and_engine_equivalent() {
    let expression = "(jvp([x*y, sin(x) + y^2], [1.0, -0.5]), ∇(x*y + x^2), jacobian([x^2, x*y]))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("Tensor[2]([2"), "{tree}");
    assert!(tree.contains("Tensor[2]([7, 2])"), "{tree}");
    assert!(tree.contains("Tensor[2, 2]([4, 0, 3, 2])"), "{tree}");
}

#[test]
fn hessian_is_public_and_engine_equivalent() {
    let tree = run("hessian(x^2 + x*y + y^2)", false).unwrap();
    let vm = run("hessian(x^2 + x*y + y^2)", true).unwrap();
    assert_eq!(tree, vm);
    let values = tree
        .strip_prefix("Tensor[2, 2]([")
        .and_then(|body| body.strip_suffix("])"))
        .unwrap()
        .split(", ")
        .map(|value| value.parse::<f64>().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(values.len(), 4);
    for (actual, expected) in values.iter().zip([2.0, 1.0, 1.0, 2.0]) {
        assert!((actual - expected).abs() < 1e-9, "{tree}");
    }
}

#[test]
fn jvp_failures_are_typed_and_arity_is_preflighted() {
    for vm in [false, true] {
        let error = run("jvp(missing)", vm).unwrap_err();
        assert!(error.contains("jvp"), "vm={vm}: {error}");
        assert!(error.contains("tangent"), "vm={vm}: {error}");
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");

        for (expression, kind) in [
            ("jvp([x], [1.0, 2.0])", "ShapeError:"),
            ("jvp([x], [true])", "DTypeError:"),
            ("jvp([1.0], [1.0])", "NotDifferentiable:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
        }
        for name in ["floor", "ceil", "round", "trunc", "fract"] {
            let expression = format!("jvp([{name}(x)], [1.0])");
            let error = run(&expression, vm).unwrap_err();
            assert!(
                error.starts_with("NotDifferentiable:"),
                "{expression}, vm={vm}: {error}"
            );
        }
        for expression in ["jvp(rank([[x]]), [1.0])", "jvp(svd([[x]]), [1.0])"] {
            let error = run(expression, vm).unwrap_err();
            assert!(
                error.starts_with("NotDifferentiable:"),
                "{expression}, vm={vm}: {error}"
            );
        }
    }
}

#[test]
fn vjp_contracts_vector_outputs_and_flat_vector_inputs_across_engines() {
    let source = r#"equation vector_map(v: Vec) -> Vec:
    return [v[0]^2 + v[1], v[0] * v[1]]

equation probe() -> any:
    return vjp(vector_map([2.0, 3.0]), [0.5, -1.0])

def main() -> any !{}:
    return probe()
"#;
    let tree = run_source(source.into(), false).unwrap();
    let vm = run_source(source.into(), true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(tree, "Tensor[2]([-1, -1.5])");
}

#[test]
fn wirtinger_reports_holomorphic_and_conjugate_derivatives() {
    let expression = "wirtinger([x^2 - y^2, 2*x*y])";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.starts_with("Tensor[complex; 2]"), "{tree}");
    assert!(tree.contains("complex(4, 6)"), "{tree}");
    assert!(tree.contains("complex(0, 0)"), "{tree}");

    let conjugate = run("wirtinger([x, 0 - y])", false).unwrap();
    assert!(conjugate.contains("complex(0, 0)"), "{conjugate}");
    assert!(conjugate.contains("complex(1, 0)"), "{conjugate}");
}

#[test]
fn vjp_and_wirtinger_shape_failures_are_typed() {
    for vm in [false, true] {
        for expression in [
            "vjp([x, y], [1.0])",
            "wirtinger(x^2)",
            "wirtinger([x, y, x+y])",
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(
                error.starts_with("ShapeError:"),
                "{expression}, vm={vm}: {error}"
            );
        }
    }
}
