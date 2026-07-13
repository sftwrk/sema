//! Public equation forward-AD contracts across tree-walker and bytecode VM.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(expression: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-ad")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!(
            "equation probe(x: f64, y: f64) -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe(2.0, 3.0)\n"
        ),
    )
    .unwrap();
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
