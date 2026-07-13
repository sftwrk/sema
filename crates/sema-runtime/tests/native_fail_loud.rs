//! Foreign declarations execute a real registered bridge or fail loudly.
//! Neither engine may fabricate a result for a missing port/adapter.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);

fn project(name: &str, source: &str) -> PathBuf {
    let id = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "native-fail-loud-{name}-{}-{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn errors(root: &Path) -> [String; 2] {
    [false, true].map(|vm| match sema_runtime::run_project_vm(root, vm) {
        Ok(outcome) => panic!(
            "vm={vm} execution unexpectedly returned {}",
            outcome.main_result.display()
        ),
        Err(error) => error,
    })
}

fn results(root: &Path) -> [String; 2] {
    [false, true].map(|vm| {
        sema_runtime::run_project_vm(root, vm)
            .unwrap_or_else(|error| panic!("vm={vm}: {error}"))
            .main_result
            .display()
    })
}

fn python_present() -> bool {
    Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn plain_ported_def_never_uses_a_named_kernel_or_synthesized_result() {
    let root = project(
        "missing-port",
        "ported def haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 from \"missing.py\":\n    ensure result >= 0.0\n    differential against source\n\ndef main() -> f64 !{ffi.call}:\n    return haversine_km(0.0, 0.0, 0.0, 1.0)\n",
    );
    for error in errors(&root) {
        assert!(error.contains("PortedError"), "{error}");
        assert!(error.contains("haversine_km"), "{error}");
        assert!(error.contains("missing.py"), "{error}");
        assert!(error.contains("differential-verification gate"), "{error}");
        assert!(
            error.contains("never synthesizes ported results"),
            "{error}"
        );
    }
}

#[test]
fn unsupported_bridge_adapter_never_uses_a_named_kernel_or_synthesis() {
    let root = project(
        "missing-bridge",
        "bridge fixture text:\n    expose def normalize_title(raw: str) -> str !{ffi.call}:\n        ensure len(result) > 0\n\ndef main() -> str !{ffi.call}:\n    return text.normalize_title(\"  fabricated title  \" )\n",
    );
    for error in errors(&root) {
        assert!(error.contains("BridgeError"), "{error}");
        assert!(error.contains("fixture adapter"), "{error}");
        assert!(
            error.contains("install and configure its runtime"),
            "{error}"
        );
        assert!(
            error.contains("never synthesizes foreign results"),
            "{error}"
        );
    }
}

#[test]
fn unavailable_registered_adapter_is_terminal_even_without_strict_mode() {
    let root = project(
        "unavailable-python",
        "bridge python.isolated calc:\n    expose def fabricate(value: int) -> int !{ffi.call}:\n        ensure result == value\n    begin python\n        def fabricate(value):\n            return value\n    end python\n\ndef main() -> int !{ffi.call}:\n    return calc.fabricate(41)\n",
    );
    fs::write(
        root.join("sema.toml"),
        "[python]\nbin = \"/sema-test/missing-python\"\n",
    )
    .unwrap();
    for error in errors(&root) {
        assert!(
            error.contains("BridgeError") || error.contains("BridgeClosed"),
            "{error}"
        );
        assert!(
            error.contains("python.isolated adapter")
                || error.contains("/sema-test/missing-python"),
            "{error}"
        );
    }
}

#[test]
fn registered_python_adapter_dispatches_real_result_in_tree_and_vm() {
    if !python_present() {
        eprintln!("skipping registered Python adapter test: python3 unavailable");
        return;
    }
    let root = project(
        "valid-python",
        "bridge python.isolated calc:\n    expose def transform(value: int) -> int !{ffi.call}:\n        ensure result > value\n    begin python\n        def transform(value):\n            return value * 3 + 2\n    end python\n\ndef main() -> int !{ffi.call}:\n    return calc.transform(7)\n",
    );
    assert_eq!(results(&root), ["23", "23"]);
}

#[test]
fn registered_adapter_malformed_return_is_typed_in_tree_and_vm() {
    if !python_present() {
        eprintln!("skipping malformed Python return test: python3 unavailable");
        return;
    }
    let root = project(
        "malformed-python",
        "bridge python.isolated calc:\n    expose def malformed() -> int !{ffi.call}:\n        pass\n    begin python\n        def malformed():\n            return \"not an integer\"\n    end python\n\ndef main() -> int !{ffi.call}:\n    return calc.malformed()\n",
    );
    for error in errors(&root) {
        assert!(error.contains("BridgeTypeError"), "{error}");
        assert!(error.contains("returned an invalid int"), "{error}");
        assert!(
            error.contains("expected exact integral int, got not an integer"),
            "{error}"
        );
    }
}

#[test]
fn conflicting_foreign_implementation_identity_fails_in_tree_and_vm() {
    let root = project(
        "conflicting-identity",
        "bridge fixture foreign:\n    expose def ambiguous(value: int) -> int !{ffi.call} from \"other.py\":\n        pass\n\ndef main() -> int !{ffi.call}:\n    return foreign.ambiguous(7)\n",
    );
    for error in errors(&root) {
        assert!(error.contains("DefinitionError"), "{error}");
        assert!(error.contains("ambiguous()"), "{error}");
        assert!(
            error.contains("conflicting foreign implementations"),
            "{error}"
        );
    }
}
