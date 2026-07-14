//! Bounded regression and classical hypothesis tests across both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run_source(source: String, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-statistical-inference")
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
fn regression_and_hypothesis_tests_cross_both_runtime_engines() {
    let expression = r#"(linear_regression([1, 2, 3, 4], [2, 4, 5, 8]), pearson_test([1, 2, 3, 4], [1, 2, 4, 3]), spearman_test([1, 2, 2, 4], [4, 1, 2, 3]), t_test_1samp([1, 2, 4], 2), t_test_ind([1, 2, 3], [3, 4, 6]), t_test_rel([1, 2, 4], [1.5, 1.5, 2]), chi_square_test([12, 18, 30], [15, 15, 30]), anova_oneway([[1, 2, 3], [3, 4, 6], [2, 5, 7]]), mann_whitney_u([1, 2, 3], [3, 4, 6]), ks_normal_test([-1, 0, 1], 0, 1))"#;
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("Tensor[6]"), "{tree}");
    assert!(tree.contains("Tensor[4]"), "{tree}");
    assert_eq!(tree.matches("Tensor[3]").count(), 4, "{tree}");
    assert_eq!(tree.matches("Tensor[2]").count(), 4, "{tree}");
}

#[test]
fn statistical_results_reenter_runtime_indexing() {
    let source = r#"equation inference() -> any:
    return (linear_regression([1, 2, 3], [2, 4, 5]), anova_oneway([[1, 2, 3], [3, 4, 6]]), mann_whitney_u([1, 2], [3, 4]))

def main() -> any !{}:
    values = inference()
    return (values[0][0], values[0][-1], values[1][1], values[2][0])
"#;
    let tree = run_source(source.into(), false).unwrap();
    let vm = run_source(source.into(), true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.starts_with('(') && tree.ends_with(')'), "{tree}");
}

#[test]
fn statistical_failures_are_typed_and_arity_is_preflighted() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("linear_regression([1, 2, 3], [1, 2])", "ShapeError:"),
            ("linear_regression([1, 1, 1], [1, 2, 3])", "DomainError:"),
            ("pearson_test([1, 2, 3], [1, 1, 1])", "DomainError:"),
            ("spearman_test([1, 2], [2, 1])", "ShapeError:"),
            ("t_test_1samp([1, 1], 1)", "DomainError:"),
            ("t_test_rel([1, 2], [1, 2, 3])", "ShapeError:"),
            ("chi_square_test([10, 20], [10, 10])", "DomainError:"),
            ("anova_oneway([[1, 2, 3]])", "ShapeError:"),
            ("mann_whitney_u([1], [1])", "DomainError:"),
            ("ks_normal_test([0], 0, 0)", "DomainError:"),
            ("ks_normal_test([missing], 0)", "ShapeError:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
            if expression.contains("missing") {
                assert!(!error.contains("Undefined"), "vm={vm}: {error}");
            }
        }
    }
}
