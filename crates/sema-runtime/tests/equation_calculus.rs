//! Equation-level conditional CAS contracts across both runtime engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(expression: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-calculus")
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
fn conditional_cancel_and_integration_cross_the_runtime_boundary() {
    let expression =
        "(cancel(\"x\" / \"x\"), integrate(\"x\"^2, \"x\"), integrate(\"x\"^-1, \"x\", 1, 2))";
    for vm in [false, true] {
        let output = run(expression, vm).unwrap();
        assert!(output.contains("nonzero(x)"), "vm={vm}: {output}");
        assert!(output.contains("(1/3)*x^3"), "vm={vm}: {output}");
        assert!(output.contains("ln(2)"), "vm={vm}: {output}");
    }
}

#[test]
fn conditional_calculus_failures_are_typed_and_preflighted() {
    for vm in [false, true] {
        let error = run("cancel(\"x\", missing)", vm).unwrap_err();
        assert!(error.contains("1 argument for cancel"), "vm={vm}: {error}");
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");

        let error = run("integrate(sin(\"x\"), \"x\")", vm).unwrap_err();
        assert!(error.contains("NotImplemented"), "vm={vm}: {error}");

        let error = run("integrate(\"x\"^-1, \"x\", -1, 1)", vm).unwrap_err();
        assert!(error.contains("DomainError"), "vm={vm}: {error}");
    }
}

#[test]
fn exact_limits_and_series_cross_both_runtime_engines() {
    let expression =
        "(limit((\"x\"^2 - 1) / (\"x\" - 1), \"x\", 1), series(1 / (1 - \"x\"), \"x\", 0, 4))";
    for vm in [false, true] {
        let output = run(expression, vm).unwrap();
        assert!(output.contains("nonzero(x + -1)"), "vm={vm}: {output}");
        assert!(output.contains("x^4"), "vm={vm}: {output}");
        assert!(output.contains("x^3"), "vm={vm}: {output}");
    }
}

#[test]
fn limit_and_series_failures_are_typed_and_preflighted() {
    for vm in [false, true] {
        let error = run("limit(1 / \"x\", \"x\", 0, \"right\")", vm).unwrap_err();
        assert!(error.contains("+infinity"), "vm={vm}: {error}");

        let error = run("limit(sin(\"x\"), \"x\", 0)", vm).unwrap_err();
        assert!(error.contains("NotImplemented"), "vm={vm}: {error}");
        assert!(error.contains("Unknown"), "vm={vm}: {error}");

        let error = run("series(1 / \"x\", \"x\", 0, 3)", vm).unwrap_err();
        assert!(error.contains("NotImplemented"), "vm={vm}: {error}");

        let error = run("series(\"x\", \"x\", 0, 3, missing)", vm).unwrap_err();
        assert!(error.contains("4 arguments for series"), "vm={vm}: {error}");
        assert!(!error.contains("Undefined"), "vm={vm}: {error}");
    }
}
