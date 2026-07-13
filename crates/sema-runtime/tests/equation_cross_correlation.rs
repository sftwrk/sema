//! Bounded finite-real full cross-correlation across both execution engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run_source(source: String, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-cross-correlation")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn run(expression: &str, vm: bool) -> Result<String, String> {
    run_source(
        format!(
            "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
        ),
        vm,
    )
}

#[test]
fn full_cross_correlation_and_alias_cross_both_runtime_engines() {
    let expression = "(cross_correlation([1, 2, 3], [4, 5]), correlate((1, 2, 3), (4, 5)), correlate((4, 5), (1, 2, 3)))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(
        tree,
        "(Tensor[4]([5, 14, 23, 12]), Tensor[4]([5, 14, 23, 12]), Tensor[4]([12, 23, 14, 5]))"
    );
}

#[test]
fn cross_correlation_tensor_results_support_shared_first_axis_indexing() {
    let source = "equation data() -> any:\n    return correlate([1, 2, 3], [4, 5])\n\ndef main() -> any !{}:\n    values = data()\n    return (values[0], values[-1])\n";
    let tree = run_source(source.into(), false).unwrap();
    let vm = run_source(source.into(), true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(tree, "(5.0, 12.0)");
}

#[test]
fn cross_correlation_failures_are_typed_and_arity_preflighted() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("cross_correlation()", "ShapeError:"),
            ("correlate([1], missing, extra)", "ShapeError:"),
            ("cross_correlation([], [1])", "DomainError:"),
            ("correlate([1], [inf])", "NonFinite:"),
            ("cross_correlation([true], [1])", "DTypeError:"),
            ("correlate([[1]], [1])", "ShapeError:"),
            ("cross_correlation([1e308], [1e308])", "NonFinite:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
            if expression.contains("missing") {
                assert!(!error.contains("Undefined"), "vm={vm}: {error}");
            }
        }
    }
}

#[test]
fn cross_correlation_resource_limit_preflights_direct_work() {
    let values = std::iter::repeat_n("1", 3_163)
        .collect::<Vec<_>>()
        .join(",");
    let expression = format!("correlate([{values}], [{values}])");
    for vm in [false, true] {
        let error = run(&expression, vm).unwrap_err();
        assert!(error.starts_with("ResourceLimit:"), "vm={vm}: {error}");
    }
}
