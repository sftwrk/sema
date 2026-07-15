//! Public external-CAS boundary: static/runtime validation, safe parsing,
//! pinned producer identity, tree/VM parity, and immutable unverified evidence.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::check::{check_project, Severity};
use sema_runtime::Value;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str, python: Option<&Path>) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cas-adapter")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    if let Some(python) = python {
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
    root
}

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

fn result_output(value: &Value) -> String {
    let Value::Struct(result) = value else {
        panic!("CAS adapter must return CasResult")
    };
    assert_eq!(result.ty, "CasResult");
    let fields = result.fields.borrow();
    assert!(matches!(fields.get("verified"), Some(Value::Bool(false))));
    assert!(matches!(fields.get("accepted"), Some(Value::Bool(false))));
    assert!(
        matches!(fields.get("status"), Some(Value::Str(status)) if status.as_str() == "unverified")
    );
    assert!(matches!(fields.get("producer"), Some(Value::Str(name)) if name.as_str() == "sympy"));
    assert!(
        matches!(fields.get("producer_version"), Some(Value::Str(version)) if version.as_str() == "1.14.0")
    );
    assert!(matches!(fields.get("input_sha256"), Some(Value::Str(digest)) if digest.len() == 64));
    let Some(Value::Str(output)) = fields.get("output") else {
        panic!("CasResult output must be text")
    };
    output.to_string()
}

#[test]
fn native_cas_calls_are_checked_against_the_registry() {
    let root = project(
        "import cas\n\ndef main() -> any !{}:\n    a = cas.simplify(1)\n    b = cas.series(\"x\", \"x\", \"0\")\n    c = cas.missing(\"x\")\n    return [a, b, c]\n",
        None,
    );
    let errors = check_project(&root)
        .unwrap()
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>();
    for expected in [
        "argument 1 of `cas.simplify` expects `str`, got `int`",
        "`cas.series` expects exactly 4 arguments, got 3",
        "`cas` has no member `missing`",
        "call to `cas.simplify` requires undeclared effect(s) `proc.run`",
    ] {
        assert!(
            errors.iter().any(|message| message.contains(expected)),
            "missing {expected:?} in {errors:?}"
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cas_validation_precedes_process_authority() {
    let root = project(
        "import cas\n\ndef main() -> any !{}:\n    return cas.series(\"x\", \"x\", \"0\", \"4\")\n",
        None,
    );
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("invalid order must fail before process authorization");
    assert!(error.contains("DTypeError"), "{error}");
    assert!(!error.contains("Denied"), "{error}");
    fs::remove_dir_all(root).unwrap();

    let root = project(
        "import cas\n\ndef main() -> any !{}:\n    return cas.expand(\"(x + 1)^2\")\n",
        None,
    );
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("valid CAS call without proc.run must be denied");
    assert!(error.contains("Denied"), "{error}");
    assert!(error.contains("proc.run"), "{error}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn pinned_sympy_operations_return_typed_unverified_tree_vm_evidence() {
    let Some(python) = pinned_python() else {
        assert_ne!(
            std::env::var("SEMA_REQUIRE_SCIENCE_ORACLES")
                .ok()
                .as_deref(),
            Some("1"),
            "required pinned CAS Python is unavailable"
        );
        eprintln!("CAS-ADAPTER-EVIDENCE SKIP cause=pinned-python-unavailable");
        return;
    };
    let source = r#"import cas

def main() -> any !{proc.run}:
    return [
        cas.simplify("sin(x)^2 + cos(x)^2"),
        cas.differentiate("exp(x) * sin(x)", "x"),
        cas.limit("sin(x) / x", "x", "0"),
        cas.series("exp(x)", "x", "0", 4),
        cas.summation("k^2", "k", "1", "n"),
        cas.together("1/x + 1/y"),
        cas.apart("(x + 1) / (x * (x - 1))", "x"),
        cas.laplace_transform("exp(-2*x)", "x", "s"),
        cas.inverse_laplace_transform("1 / (s + 2)", "s", "x"),
    ]
"#;
    for vm in [false, true] {
        let root = project(source, Some(&python));
        let outcome = sema_runtime::run_project_vm(&root, vm).unwrap();
        let Value::List(results) = outcome.main_result else {
            panic!("CAS program must return a result list")
        };
        let results = results.borrow();
        assert_eq!(results.len(), 9);
        assert_eq!(result_output(&results[0]), "1");
        assert_eq!(result_output(&results[1]), "exp(x)*sin(x) + exp(x)*cos(x)");
        assert_eq!(result_output(&results[2]), "1");
        assert_eq!(
            result_output(&results[3]),
            "1 + x + x**2/2 + x**3/6 + O(x**4)"
        );
        assert!(!result_output(&results[4]).is_empty());
        assert_eq!(result_output(&results[5]), "(x + y)/(x*y)");
        assert_eq!(result_output(&results[6]), "2/(x - 1) - 1/x");
        assert_eq!(result_output(&results[7]), "(1/(s + 2), -2, True)");
        assert_eq!(result_output(&results[8]), "exp(-2*x)*Heaviside(x)");
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn cas_parser_rejects_code_and_results_are_immutable_non_truthy_evidence() {
    let Some(python) = pinned_python() else {
        return;
    };
    let root = project(
        "import cas\n\ndef main() -> any !{proc.run}:\n    return cas.simplify(\"__import__(1)\")\n",
        Some(&python),
    );
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("non-allowlisted call must fail");
    assert!(error.contains("CasParseError"), "{error}");
    fs::remove_dir_all(root).unwrap();

    for body in [
        "result.output = \"forged\"\n    return result",
        "if result:\n        return 1\n    return 0",
    ] {
        let source = format!(
            "import cas\n\ndef main() -> any !{{proc.run}}:\n    result = cas.expand(\"(x + 1)^2\")\n    {body}\n"
        );
        let root = project(&source, Some(&python));
        let error = sema_runtime::run_project(&root)
            .err()
            .expect("CAS evidence misuse must fail");
        assert!(
            error.contains("immutable external evidence")
                || error.contains("no implicit truth value"),
            "{error}"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
