//! Bounded scalar Normal-distribution evaluation across both execution engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(expression: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-normal-distribution")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!(
            "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
        ),
    )
    .unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn normal_functions_cross_both_runtime_engines() {
    let expression = "(normal_pdf(0, 0, 1), normal_logpdf(0, 0, 1), normal_cdf(0, 0, 1), normal_sf(0, 0, 1), normal_logcdf(0, 0, 1), normal_logsf(0, 0, 1), normal_ppf(0.5, 0, 1), normal_logppf(-0.6931471805599453, 0, 1), normal_ppf(0.5, 3, 2), normal_logppf(-0.6931471805599453, 3, 2), normal_pdf(3, 1, 2), normal_cdf(3, 1, 2), normal_sf(3, 1, 2))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(
        tree,
        "(0.3989422804014327, -0.9189385332046727, 0.5, 0.5, -0.6931471805599453, -0.6931471805599453, 0.0, 0.0, 3.0, 3.0, 0.12098536225957167, 0.841344746068543, 0.15865525393145702)"
    );
}

#[test]
fn normal_extreme_finite_tails_are_stable_and_typed() {
    let expression = "(normal_pdf(40, 0, 1), normal_logpdf(40, 0, 1), normal_cdf(9, 0, 1), normal_sf(9, 0, 1), normal_logcdf(9, 0, 1), normal_logsf(9, 0, 1), normal_cdf(-40, 0, 1), normal_sf(-40, 0, 1), normal_logcdf(-40, 0, 1), normal_logsf(-40, 0, 1), normal_logppf(-800, 0, 1), normal_logppf(-0.00000000000000000001, 0, 1))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(
        tree,
        "(0.0, -800.9189385332047, 1.0, 0.00000000000000000011285884059538295, -0.00000000000000000011285884059538295, -43.62814911333213, 0.0, 1.0, -804.6084420137538, -0.0, -39.88469483825668, 9.262340089798407)"
    );
}

#[test]
fn normal_logppf_crosses_both_runtime_engines() {
    let expression = "(normal_logppf(-0.6931471805599453, 0, 1), normal_logppf(-800, 0, 1), normal_logppf(-0.00000000000000000001, 0, 1))";
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(tree, "(0.0, -39.88469483825668, 9.262340089798407)");
}

#[test]
fn normal_failures_are_typed_and_arity_preflighted() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("normal_pdf()", "ShapeError:"),
            ("normal_sf(0, 0, 1, missing)", "ShapeError:"),
            ("normal_pdf(true, 0, 1)", "DTypeError:"),
            ("normal_pdf(sym(\"x\"), 0, 1)", "DTypeError:"),
            ("normal_logpdf([0], 0, 1)", "DTypeError:"),
            ("normal_cdf([[0]], 0, 1)", "DTypeError:"),
            ("normal_sf(inf, 0, 1)", "NonFinite:"),
            ("normal_pdf(0, inf, 1)", "NonFinite:"),
            ("normal_cdf(0, 0, inf)", "NonFinite:"),
            ("normal_pdf(0, 0, 0)", "DomainError:"),
            ("normal_sf(0, 0, -1)", "DomainError:"),
            ("normal_logcdf(0, 0, 0)", "DomainError:"),
            ("normal_logsf(true, 0, 1)", "DTypeError:"),
            ("normal_ppf(0, 0, 1)", "DomainError:"),
            ("normal_ppf(1, 0, 1)", "DomainError:"),
            ("normal_ppf(0.5, 0)", "ShapeError:"),
            ("normal_ppf([0.5], 0, 1)", "DTypeError:"),
            ("normal_logppf(0, 0, 1)", "DomainError:"),
            ("normal_logppf(1, 0, 1)", "DomainError:"),
            ("normal_logppf(-1, 0)", "ShapeError:"),
            ("normal_logppf([-1], 0, 1)", "DTypeError:"),
            ("normal_logppf(-inf, 0, 1)", "NonFinite:"),
            ("normal_logppf(-1, inf, 1)", "NonFinite:"),
            ("normal_logppf(-1, 0, inf)", "NonFinite:"),
            ("normal_logppf(-1, 0, 0)", "DomainError:"),
            ("normal_logppf(-1, 0, -1)", "DomainError:"),
            ("normal_logppf(-1e308, 0, 1e308)", "NonFinite:"),
            ("normal_logpdf(1e308, -1e308, 1e-308)", "NonFinite:"),
            ("normal_logsf(1e308, -1e308, 1e-308)", "NonFinite:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
            if expression.contains("missing") {
                assert!(!error.contains("Undefined"), "vm={vm}: {error}");
            }
        }
    }
}
