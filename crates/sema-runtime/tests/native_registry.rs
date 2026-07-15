//! Native signature registry consistency (release contract §W3: "runtime
//! dispatch is not sufficient language support" — and the registry is not
//! sufficient either unless it provably matches the dispatch tables).
//!
//! Direction 1 (registry → runtime): every `Runtime` row's canonical example
//! dispatches successfully in a scratch session, under the exact spelling the
//! row documents (`math.<name>` or the free builtin).
//!
//! Direction 2 (runtime → registry): the names the runtime actually serves
//! under the `math.` namespace — enumerated from the dispatch tables
//! themselves via `runtime_math_dispatch_names` — are exactly the registry's
//! math rows. A new dispatch arm without a registry row (or vice versa) fails
//! here, loudly.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::native_registry::{self, Availability, MemberKind, NativeModule};

static NEXT: AtomicU64 = AtomicU64::new(0);
fn pinned_python() -> Option<PathBuf> {
    std::env::var_os("SEMA_PYTHON")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3");
            path.is_file().then_some(path)
        })
        .or_else(|| {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../.github/science-oracles/.venv/bin/python3");
            path.is_file().then_some(path)
        })
}

fn run_program(source: &str) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("native-registry")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    if let Some(python) = pinned_python() {
        let escaped = python
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        fs::write(
            root.join("sema.toml"),
            format!("[python]\nbin = \"{escaped}\"\n"),
        )
        .unwrap();
    }
    sema_runtime::run_project(&root).map(|outcome| outcome.main_result.display())
}

/// Evaluate one expression with the native stdlib modules imported and the
/// given effect row.
fn run_expression(expression: &str, effects: &[&str]) -> Result<String, String> {
    let row = effects.join(", ");
    run_program(&format!(
        "import math\nimport lean\nimport smt\nimport cas\nimport latex\nimport python\n\ndef main() -> any !{{{row}}}:\n    return {expression}\n"
    ))
}

#[test]
fn every_runtime_row_dispatches_via_its_canonical_example() {
    let mut failures = Vec::new();
    let cas_available = pinned_python().is_some();
    let require_cas = std::env::var("SEMA_REQUIRE_SCIENCE_ORACLES")
        .ok()
        .as_deref()
        == Some("1");
    for signature in native_registry::all() {
        if signature.availability != Availability::Runtime {
            continue;
        }
        if signature.module == NativeModule::Cas && !cas_available {
            if require_cas {
                failures.push(format!(
                    "{}: required pinned CPython 3.12.12 / SymPy 1.14.0 is unavailable",
                    signature.qualified_name()
                ));
            }
            continue;
        }
        if let Err(error) = run_expression(signature.example, signature.effects) {
            failures.push(format!(
                "{} (example `{}`): {error}",
                signature.qualified_name(),
                signature.example
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} registry row(s) do not dispatch at runtime:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn registry_math_rows_are_exactly_the_runtime_dispatch_surface() {
    let dispatch: BTreeSet<&str> = native_registry::runtime_math_dispatch_names()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let registry: BTreeSet<&str> = native_registry::members(NativeModule::Math)
        .map(|signature| signature.name)
        .collect();
    let undocumented: Vec<&&str> = dispatch.difference(&registry).collect();
    let phantom: Vec<&&str> = registry.difference(&dispatch).collect();
    assert!(
        undocumented.is_empty() && phantom.is_empty(),
        "math dispatch/registry drift — dispatched but unregistered: {undocumented:?}; \
         registered but not dispatched: {phantom:?}"
    );
}

#[test]
fn rational_constructor_rows_are_exactly_the_runtime_spellings() {
    let dispatch: BTreeSet<&str> = native_registry::runtime_rational_constructor_names()
        .iter()
        .copied()
        .collect();
    let registry: BTreeSet<&str> = native_registry::members(NativeModule::Builtin)
        .filter(|signature| signature.family == "rational")
        .map(|signature| signature.name)
        .collect();
    assert_eq!(
        dispatch, registry,
        "rational constructor spellings drifted between dispatch and registry"
    );
}

#[test]
fn every_builtin_row_names_a_registered_prelude_builtin() {
    for signature in native_registry::members(NativeModule::Builtin) {
        assert!(
            native_registry::is_free_builtin_name(signature.name),
            "registry row `{}` is not a prelude builtin",
            signature.name
        );
    }
}

#[test]
fn equation_rows_dispatch_inside_equation_blocks() {
    for signature in native_registry::members(NativeModule::Equation) {
        assert_eq!(signature.availability, Availability::EquationOnly);
        let source = format!(
            "equation ode_rhs(t, y) -> any:\n    return [0 - y[0]]\n\nequation dae_residual_system(t, y, ydot) -> any:\n    return [ydot[0] + y[0], y[1] - y[0]^2]\n\nequation optimization_objective(point) -> any:\n    return (point[0] - 1.5)^2 + 2 * (point[1] + 0.5)^2\n\nequation scalar_field(point) -> any:\n    return point[0]^2 + point[1]^2 + point[2]^2\n\nequation vector_field(point) -> any:\n    return [0 - point[1], point[0], point[2]]\n\nequation discrete_update(state) -> any:\n    return [0.5 * state[0] + 1.0]\n\ndef main() -> any !{{}}:\n    x = 2.0\n    y = 3.0\n    equation:\n        result := {}\n    return result\n",
            signature.example
        );
        let rendered = run_program(&source).unwrap_or_else(|error| {
            panic!(
                "equation row `{}` (example `{}`) failed: {error}",
                signature.name, signature.example
            )
        });
        assert_ne!(
            rendered, "None",
            "equation row `{}` produced no runtime value",
            signature.name,
        );
    }
}

#[test]
fn constants_resolve_as_attribute_reads_not_calls() {
    for signature in native_registry::members(NativeModule::Math) {
        if signature.kind != MemberKind::Constant {
            continue;
        }
        // Reading the constant succeeds (direction 1 covers the value read);
        // calling it must fail loudly, never silently succeed.
        let called = run_expression(&format!("math.{}()", signature.name), &[]);
        assert!(
            called.is_err(),
            "calling constant `math.{}` should fail, got {called:?}",
            signature.name
        );
    }
}

#[test]
fn unknown_members_and_wrong_arity_fail_loudly() {
    // Unknown member: typed NameError, not a silent no-op or stub.
    let unknown = run_expression("math.frobnicate(1.0)", &[]);
    assert!(
        unknown.is_err(),
        "unknown math member must fail: {unknown:?}"
    );
    assert!(
        unknown
            .as_ref()
            .unwrap_err()
            .contains("unknown math.frobnicate"),
        "{unknown:?}"
    );
    // Wrong arity on a registered row: typed TypeError.
    let arity = run_expression("math.atan2(1.0)", &[]);
    assert!(arity.is_err(), "wrong arity must fail: {arity:?}");
    // Rejected keywords on a registered row: typed TypeError.
    let keyword = run_expression("math.sqrt(4.0, precision=8)", &[]);
    assert!(keyword.is_err(), "rejected keyword must fail: {keyword:?}");
}
