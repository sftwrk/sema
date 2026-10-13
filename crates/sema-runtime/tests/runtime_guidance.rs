//! Runtime advice must come from actual callable dispatch, not a fabricated profile.

use std::fs;

use sema_runtime::guidance::analyze_execution;
use sema_runtime::run_project_vm;
use tempfile::TempDir;

fn project(source: &str, manifest: &str) -> TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("src")).unwrap();
    fs::write(root.path().join("src/main.sema"), source).unwrap();
    fs::write(root.path().join("sema.toml"), manifest).unwrap();
    root
}

#[test]
fn measured_fallback_advice_respects_vm_request_reason_and_threshold() {
    let source = "\"\"\"Exercise a contract-preserving callable boundary.\"\"\"\ndef guarded(value: int) -> int !{}:\n    require value >= 0\n    return value + 1\ndef main() -> int !{}:\n    mut total = 0\n    for item in range(100):\n        total += guarded(item)\n    return total\n";
    let root = project(source, "[journal]\nlevel = 'off'\n");
    let interpreted = run_project_vm(root.path(), false).unwrap();
    assert_eq!(interpreted.main_result.display(), "5050");
    assert!(analyze_execution(&interpreted.execution_coverage, 100).is_empty());

    let vm = run_project_vm(root.path(), true).unwrap();
    assert_eq!(vm.main_result.display(), "5050");
    let actual = vm
        .execution_coverage
        .functions
        .iter()
        .find(|row| row.function == "guarded")
        .unwrap();
    assert_eq!(actual.tree_walker_calls, 100);
    assert_eq!(actual.vm_fallback_calls, 100);
    assert_eq!(
        actual.interpreter_only_reason.as_deref(),
        Some("statement.contract")
    );
    let advice = analyze_execution(&vm.execution_coverage, 100);
    let fallback = advice
        .iter()
        .find(|item| item.code == "RUN001" && item.function == "guarded")
        .unwrap();
    assert_eq!(fallback.observed_dispatches, actual.vm_fallback_calls);
    assert_eq!(
        fallback.interpreter_only_reason,
        actual.interpreter_only_reason
    );
    assert!(analyze_execution(&vm.execution_coverage, 101)
        .iter()
        .all(|item| item.function != "guarded"));

    fs::write(
        root.path().join("src/main.sema"),
        source.replace("    require value >= 0\n", ""),
    )
    .unwrap();
    let compiled = run_project_vm(root.path(), true).unwrap();
    assert_eq!(compiled.main_result.display(), "5050");
    assert_eq!(
        compiled
            .execution_coverage
            .functions
            .iter()
            .find(|row| row.function == "guarded")
            .unwrap()
            .bytecode_calls,
        100
    );
    assert!(analyze_execution(&compiled.execution_coverage, 100)
        .iter()
        .all(|item| item.function != "guarded"));
}

#[test]
fn explicit_deterministic_model_dispatch_is_measured_not_claimed_provider_traffic() {
    let root = project(
        "\"\"\"Exercise explicit model-backed callable dispatch accounting.\"\"\"\nmodel backend = model(\"fixture\")\nsimulate def answer(input: str) -> str by backend:\n    sem \"Return the supplied input as text\"\n    budget model_calls=1, tokens=128\ndef main() -> list[str] !{model.invoke}:\n    return [answer(\"alpha\"), answer(\"beta\")]\n",
        "[engine]\ndeterministic = true\nseed = 42\n[journal]\nlevel = 'off'\n",
    );
    let outcome = run_project_vm(root.path(), false).unwrap();
    let measured = outcome
        .execution_coverage
        .functions
        .iter()
        .find(|row| row.function == "answer")
        .unwrap();
    assert_eq!(measured.model_calls, 2);
    let findings = analyze_execution(&outcome.execution_coverage, 2);
    let repeated = findings
        .iter()
        .find(|item| item.code == "RUN002" && item.function == "answer")
        .unwrap();
    assert_eq!(repeated.observed_dispatches, measured.model_calls);
    assert!(analyze_execution(&outcome.execution_coverage, 3)
        .iter()
        .all(|item| item.code != "RUN002"));
}

#[test]
fn initialization_calls_do_not_inflate_actual_vm_fallback_frequency() {
    let root = project(
        "\"\"\"Initialization is not a VM-requested fallback.\"\"\"\ndef guarded(value: int) -> int !{}:\n    require value >= 0\n    return value + 1\nwarm = [guarded(value) for value in range(100)]\ndef main() -> int !{}:\n    ensure result == 1\n    return guarded(0)\n",
        "[journal]\nlevel = 'off'\n",
    );
    let outcome = run_project_vm(root.path(), true).unwrap();
    assert_eq!(outcome.main_result.display(), "1");
    let measured = outcome
        .execution_coverage
        .functions
        .iter()
        .find(|row| row.function == "guarded")
        .unwrap();
    assert_eq!(measured.tree_walker_calls, 101);
    assert_eq!(measured.vm_fallback_calls, 1);
    assert_eq!(
        outcome.execution_coverage.interpreter_only_constructs(),
        "statement.contract:2"
    );
    assert!(analyze_execution(&outcome.execution_coverage, 100).is_empty());
    let findings = analyze_execution(&outcome.execution_coverage, 1);
    assert_eq!(
        findings
            .iter()
            .find(|item| item.function == "guarded")
            .unwrap()
            .observed_dispatches,
        1
    );
}
