//! Public exact, float, symbolic, and tensor rounding across both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-rounding")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn probe(expression: &str) -> String {
    format!(
        "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
    )
}

#[test]
fn public_rounding_is_exact_symbolic_shape_preserving_and_engine_equivalent() {
    let source = r#"equation probe(values: any, matrix: any) -> any:
    return (floor(7 / 2), ceil(0 - 7 / 2), round([3 / 2, 5 / 2, 0 - 5 / 2]), trunc((0 - 7 / 2, 7 / 2)), fract([7 / 2, 0 - 7 / 2]), floor(values), round(matrix), floor("x"), subst(fract("x"), "x", 0 - 7 / 2))

def main() -> any !{}:
    return probe(tensor([1.9, -1.1]), tensor([[1.5, 2.5], [-1.5, -2.5]]))
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree, vm);
    assert!(
        tree.starts_with("(3, -3, [2, 2, -2], (-3, 3), [1/2, -1/2]"),
        "{tree}"
    );
    assert!(tree.contains("Tensor[2]([1, -2])"), "{tree}");
    assert!(tree.contains("Tensor[2, 2]([2, 2, -2, -2])"), "{tree}");
    assert!(tree.contains("floor(x)"), "{tree}");
    assert!(tree.ends_with("-1/2)"), "{tree}");
}

#[test]
fn public_rounding_failures_are_typed_and_arity_precedes_evaluation() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("floor([1.0, inf])", "NonFinite:"),
            ("ceil([1, true])", "ShapeError:"),
            ("trunc({1, 2})", "ShapeError:"),
        ] {
            let error = run(&probe(expression), vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
        }
        let error = run(&probe("fract(1, missing)"), vm).unwrap_err();
        assert!(
            error.contains("expected 1 argument(s) for fract"),
            "vm={vm}: {error}"
        );
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");
        let error = run(&probe("round(1, 1 / 0)"), vm).unwrap_err();
        assert!(
            error.contains("expected 1 argument(s) for round"),
            "vm={vm}: {error}"
        );
        assert!(!error.contains("division by zero"), "vm={vm}: {error}");
    }
}

#[test]
fn equation_return_annotations_coerce_or_reject_rounding_results() {
    let float_source = "equation probe() -> f64:\n    return round(5 / 2)\n\ndef main() -> any !{}:\n    return probe()\n";
    for vm in [false, true] {
        assert_eq!(run(float_source, vm).unwrap(), "2.0");
        let bool_source = "equation probe() -> bool:\n    return floor(1)\n\ndef main() -> any !{}:\n    return probe()\n";
        let error = run(bool_source, vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(error.contains("bool return value"), "vm={vm}: {error}");
        let approximate_source = "equation probe() -> Approx[Vec]:\n    return [1, 2]\n\ndef main() -> any !{}:\n    return probe()\n";
        let error = run(approximate_source, vm).unwrap_err();
        assert!(error.starts_with("ShapeError:"), "vm={vm}: {error}");
        assert!(error.contains("Approx return value"), "vm={vm}: {error}");
    }
}
