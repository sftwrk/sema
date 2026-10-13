use std::fs;
use std::path::PathBuf;

mod common;

fn project(name: &str, source: &str, config: Option<&str>) -> PathBuf {
    let root = common::fixture_root("declarative").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    if let Some(config) = config {
        fs::write(root.join("sema.toml"), config).unwrap();
    }
    root
}

fn runtime_error(name: &str, source: &str, config: Option<&str>) -> String {
    match sema_runtime::run_project(&project(name, source, config)) {
        Ok(_) => panic!("invalid declarative body must fail"),
        Err(error) => error,
    }
}

#[test]
fn simulate_runtime_rejects_an_executable_tail_without_a_prior_check() {
    let error = runtime_error(
        "simulate-executable-tail",
        "model fixture_model = model(\"fixture_model\")\nsimulate def fake(value: int) -> int by fixture_model:\n    copied = value\n    ensure false\n\ndef main() -> int !{model.invoke}:\n    return fake(7)\n",
        Some("[engine]\ndeterministic = true\n"),
    );
    assert!(error.contains("DefinitionError"), "{error}");
    assert!(error.contains("simulate bodies are declarative"), "{error}");
}

#[test]
fn ported_runtime_rejects_an_executable_tail_without_a_prior_check() {
    let error = runtime_error(
        "ported-executable-tail",
        "ported def fake(value: int) -> int from \"missing.py\":\n    return value\n\ndef main() -> int !{ffi.call}:\n    return fake(7)\n",
        None,
    );
    assert!(error.contains("DefinitionError"), "{error}");
    assert!(error.contains("ported bodies are declarative"), "{error}");
}

#[test]
fn bridge_runtime_rejects_an_executable_tail_without_a_prior_check() {
    let error = runtime_error(
        "bridge-executable-tail",
        "bridge custom foreign:\n    expose def fake(value: int) -> int !{ffi.call}:\n        return value\n\ndef main() -> int !{ffi.call}:\n    return foreign.fake(7)\n",
        None,
    );
    assert!(error.contains("DefinitionError"), "{error}");
    assert!(error.contains("bridge bodies are declarative"), "{error}");
}

#[test]
fn bodyless_bridge_signature_fails_without_a_live_adapter() {
    let error = runtime_error(
        "bridge-bodyless-signature",
        "bridge fixture foreign:\n    expose def fake(value: int) -> int !{ffi.call}\n\ndef main() -> int !{ffi.call}:\n    return foreign.fake(7)\n",
        None,
    );
    assert!(error.contains("BridgeError"), "{error}");
    assert!(error.contains("fixture adapter"), "{error}");
    assert!(
        error.contains("never synthesizes foreign results"),
        "{error}"
    );
}

#[test]
fn simulate_runtime_accepts_a_lone_pass_placeholder() {
    let outcome = sema_runtime::run_project(&project(
        "simulate-pass-placeholder",
        "model fixture_model = model(\"fixture_model\")\nsimulate def fake(value: int) -> int by fixture_model:\n    pass\n\ndef main() -> int !{model.invoke}:\n    return fake(7)\n",
        Some("[engine]\ndeterministic = true\n"),
    ))
    .expect("lone pass is a valid declarative signature placeholder");
    assert_eq!(outcome.main_result.display(), "7");
}

#[test]
fn by_bound_def_uses_the_model_backed_runtime_boundary() {
    let outcome = sema_runtime::run_project(&project(
        "by-bound-def",
        "model fixture_model = model(\"fixture_model\")\ndef fake(value: int) -> int by fixture_model:\n    pass\n\ndef main() -> int !{model.invoke}:\n    return fake(7)\n",
        Some("[engine]\ndeterministic = true\n"),
    ))
    .expect("a by-bound def is model-backed, as the grammar and checker declare");
    assert_eq!(outcome.main_result.display(), "7");
}

#[test]
fn runtime_rejects_conflicting_model_and_foreign_implementations() {
    let error = runtime_error(
        "conflicting-implementation",
        "model fixture_model = model(\"fixture_model\")\nported def fake(value: int) -> int from \"missing.py\" by fixture_model:\n    pass\n\ndef main() -> int !{ffi.call, model.invoke}:\n    return fake(7)\n",
        Some("[engine]\ndeterministic = true\n"),
    );
    assert!(error.contains("DefinitionError"), "{error}");
    assert!(
        error.contains("conflicting model-backed and foreign implementations"),
        "{error}"
    );
}

#[test]
fn runtime_rejects_conflicting_foreign_implementations() {
    let error = runtime_error(
        "conflicting-foreign-implementation",
        "bridge fixture foreign:\n    expose def fake(value: int) -> int !{ffi.call} from \"other.py\":\n        pass\n\ndef main() -> int !{ffi.call}:\n    return foreign.fake(7)\n",
        None,
    );
    assert!(error.contains("DefinitionError"), "{error}");
    assert!(
        error.contains("conflicting foreign implementations"),
        "{error}"
    );
}
