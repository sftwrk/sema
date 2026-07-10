//! §3.6 static discipline via `sema check`: an omitted row is inferred (never a
//! wildcard) but must be explicit at `assure silver`+; the `!{*}` all-effects
//! wildcard warns at `bronze` and is an error above it.

use std::fs;
use std::path::PathBuf;

use sema_runtime::check::{check_project, Severity};

fn project(name: &str, module_src: &str) -> Vec<sema_runtime::check::Diagnostic> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), module_src).unwrap();
    check_project(&root).expect("check runs")
}

fn errors(diags: &[sema_runtime::check::Diagnostic]) -> Vec<&str> {
    diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.as_str())
        .collect()
}

fn warnings(diags: &[sema_runtime::check::Diagnostic]) -> Vec<&str> {
    diags
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.message.as_str())
        .collect()
}

#[test]
fn silver_requires_explicit_row() {
    let diags = project(
        "erow_silver_omitted",
        "assure silver\n\ndef f(x: int) -> int:\n    return x\n",
    );
    let errs = errors(&diags);
    assert_eq!(errs.len(), 1, "one error, got {errs:?}");
    assert!(errs[0].contains("no effect row"));
    assert!(errs[0].contains("never a wildcard"));
}

#[test]
fn bronze_allows_omitted_row() {
    let diags = project(
        "erow_bronze_omitted",
        "assure bronze\n\ndef f(x: int) -> int:\n    return x\n",
    );
    assert!(
        errors(&diags).is_empty(),
        "bronze infers the row: {:?}",
        errors(&diags)
    );
    assert!(warnings(&diags).is_empty());
}

#[test]
fn default_grade_is_bronze_permissive() {
    // No `assure` line at all → manifest default (bronze), omission allowed.
    let diags = project("erow_default", "def f(x: int) -> int:\n    return x\n");
    assert!(errors(&diags).is_empty());
}

#[test]
fn wildcard_warns_at_bronze_errors_above() {
    let bronze = project(
        "erow_wild_bronze",
        "assure bronze\n\ndef f(x: int) -> int !{*}:\n    return x\n",
    );
    assert!(
        errors(&bronze).is_empty(),
        "bronze wildcard is only a warning"
    );
    let warns = warnings(&bronze);
    assert_eq!(warns.len(), 1);
    assert!(warns[0].contains("!{*}"));

    let gold = project(
        "erow_wild_gold",
        "assure gold\n\ndef f(x: int) -> int !{*}:\n    return x\n",
    );
    let errs = errors(&gold);
    assert_eq!(errs.len(), 1, "gold wildcard is an error, got {errs:?}");
    assert!(errs[0].contains("not allowed"));
}

#[test]
fn explicit_rows_pass_at_gold() {
    let diags = project(
        "erow_gold_ok",
        concat!(
            "assure gold\n\n",
            "def pure(x: int) -> int !{}:\n    return x\n\n",
            "def io(p: str) -> str !{fs.read}:\n    return p\n\n",
            "ported def lev(a: str, b: str) -> int from \"vendor/lev.py\":\n    ensure result >= 0\n",
        ),
    );
    assert!(
        errors(&diags).is_empty(),
        "clean gold module: {:?}",
        errors(&diags)
    );
    assert!(warnings(&diags).is_empty());
}

#[test]
fn simulate_def_is_exempt_at_gold() {
    // A `simulate def` derives its row from the body — no explicit row needed.
    let diags = project(
        "erow_simulate",
        "assure gold\n\nsimulate def summarize(a: str) -> str by writer:\n    sem \"summarize\"\n",
    );
    assert!(
        errors(&diags).is_empty(),
        "simulate is exempt: {:?}",
        errors(&diags)
    );
}
