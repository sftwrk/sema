//! Explicit-seed distribution sampling and bounded inference across both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run_source(source: String, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-distribution-inference")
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
fn sampling_moments_fit_and_likelihood_cross_both_runtime_engines() {
    let expression = r#"(normal_sample(0, 1, 4, 42), normal_moments(2, 3), normal_fit([-1, 1]), normal_log_likelihood([-1, 1], 0, 1), bernoulli_pmf(1, 0.25), bernoulli_cdf(0, 0.25), bernoulli_ppf(0.8, 0.25), bernoulli_sample(0.25, 4, 42), bernoulli_moments(0.25), bernoulli_fit([0, 1, 1, 0]), bernoulli_log_likelihood([0, 1], 0.5), uniform_pdf(0, -1, 1), uniform_cdf(0, -1, 1), uniform_ppf(0.75, -1, 1), uniform_sample(-1, 1, 4, 42), uniform_moments(-1, 1), uniform_fit([-2, 1, 4]), uniform_log_likelihood([-1, 1], -2, 2), exponential_pdf(1, 2), exponential_cdf(1, 2), exponential_ppf(0.8, 2), exponential_sample(2, 4, 42), exponential_moments(2), exponential_fit([0.25, 0.75]), exponential_log_likelihood([0.25, 0.75], 2), poisson_pmf(4, 4), poisson_cdf(4, 4), poisson_ppf(0.5, 4), poisson_sample(4, 4, 42), poisson_moments(4), poisson_fit([2, 4, 6]), poisson_log_likelihood([2, 4, 6], 4))"#;
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("Tensor[4]"), "{tree}");
    assert!(tree.contains("[0, ") || tree.contains("[1, "), "{tree}");
    assert!(tree.contains("Tensor[2]"), "{tree}");
}

#[test]
fn sampled_and_fitted_results_reenter_runtime_indexing() {
    let source = r#"equation inference() -> any:
    return (normal_sample(0, 1, 4, 42), bernoulli_sample(0.25, 4, 42), normal_fit([-1, 1]), uniform_fit([-2, 1, 4]))

def main() -> any !{}:
    values = inference()
    return (values[0][0], values[1][-1], values[2][1], values[3][0])
"#;
    let tree = run_source(source.into(), false).unwrap();
    let vm = run_source(source.into(), true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.starts_with('(') && tree.ends_with(')'), "{tree}");
}

#[test]
fn distribution_failures_are_typed_and_arity_is_preflighted() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("normal_sample(0, 0, 1, 0)", "DomainError:"),
            ("normal_sample(0, 1, 0, 0)", "ResourceLimit:"),
            ("uniform_sample(1, 1, 1, 0)", "DomainError:"),
            ("poisson_sample(65, 1, 0)", "ResourceLimit:"),
            ("bernoulli_fit([0, 2])", "DomainError:"),
            ("exponential_fit([-1])", "DomainError:"),
            ("uniform_log_likelihood([3], 0, 2)", "DomainError:"),
            ("normal_sample(0, missing, 1)", "ShapeError:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
            if expression.contains("missing") {
                assert!(!error.contains("Undefined"), "vm={vm}: {error}");
            }
        }
    }
}
