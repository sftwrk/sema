//! §3.6 static discipline via `sema check`: an omitted row is *inferred*
//! (`sema_runtime::effect_infer`), so `assure silver`+ demands a written one
//! only where the omission hides something — a non-empty inferred row, a public
//! name, or a row inference could not prove. The `!{*}` all-effects wildcard
//! warns at `bronze` and is an error above it.

use std::fs;
use std::path::PathBuf;

use sema_runtime::check::{check_file, check_project, Severity};

mod common;

fn project_root(name: &str, module_src: &str, manifest: Option<&str>) -> PathBuf {
    let root = common::fixture_root("effect-rows-check").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), module_src).unwrap();
    if let Some(manifest) = manifest {
        fs::write(root.join("sema.toml"), manifest).unwrap();
    }
    root
}

fn project(name: &str, module_src: &str) -> Vec<sema_runtime::check::Diagnostic> {
    let root = project_root(name, module_src, None);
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
fn silver_requires_a_row_for_an_inferred_capability() {
    let diags = project(
        "erow_silver_omitted",
        "assure silver\n\ndef f(p: str) -> str:\n    return fs.read(p)\n",
    );
    let errs = errors(&diags);
    assert_eq!(errs.len(), 1, "one error, got {errs:?}");
    assert!(errs[0].contains("no effect row"));
    assert!(errs[0].contains("fs.read"));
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
        "assure gold\n\nmodel writer = model(\"writer\")\nsimulate def summarize(a: str) -> str by writer:\n    sem \"summarize\"\n",
    );
    assert!(
        errors(&diags).is_empty(),
        "simulate is exempt: {:?}",
        errors(&diags)
    );
}

#[test]
fn manifest_grade_is_a_floor_not_a_downgrade() {
    let root = project_root(
        "erow_manifest_floor",
        "assure bronze\n\npub def f(x: int) -> int:\n    return x\n",
        Some("[assurance]\ndefault = \"gold\"\n"),
    );
    let diags = check_project(&root).expect("check runs");
    let errs = errors(&diags);
    assert_eq!(errs.len(), 1, "manifest Gold remains effective: {errs:?}");
    assert!(errs[0].contains("assure gold"));
    assert!(errs[0].contains("no effect row"));
}

#[test]
fn per_function_grade_applies_to_methods() {
    let diags = project(
        "erow_method_floor",
        concat!(
            "assure bronze\n\n",
            "pub struct Box:\n",
            "    value: int\n",
            "    @assure(gold)\n",
            "    def get(self) -> int:\n",
            "        return self.value\n",
        ),
    );
    let errs = errors(&diags);
    assert!(
        errs.iter().any(|error| error.contains("get()")
            && error.contains("assure gold")
            && error.contains("no effect row")),
        "method decorator must enforce its own grade: {errs:?}"
    );
}

#[test]
fn per_agent_grade_requires_a_model_call_budget() {
    let diags = project(
        "erow_agent_floor",
        concat!(
            "assure bronze\n\n",
            "model research_model = model(\"research_model\")\n",
            "@assure(gold)\n",
            "agent researcher(question: str) -> str by research_model:\n",
            "    sem \"answer\"\n",
            "    ensure len(result) > 0\n",
        ),
    );
    let errs = errors(&diags);
    assert!(
        errs.iter()
            .any(|error| error.contains("model_calls") && error.contains("assure gold")),
        "agent decorator must enforce its own grade: {errs:?}"
    );
}

#[test]
fn invalid_manifest_and_module_grades_fail_loudly() {
    let root = project_root(
        "erow_bad_manifest",
        "def f() -> int !{}:\n    return 1\n",
        Some("[assurance]\ndefault = \"platinum\"\n"),
    );
    let error = match check_project(&root) {
        Ok(_) => panic!("invalid manifest grade must fail"),
        Err(error) => error,
    };
    assert!(error.contains("invalid sema.toml [assurance] default"));

    let diags = project(
        "erow_bad_module",
        "assure platinum\n\ndef f() -> int !{}:\n    return 1\n",
    );
    assert!(errors(&diags)
        .iter()
        .any(|error| error.contains("invalid assurance grade")));
}

/// The mandate must reach `def`s nested in an `operator` body and in a
/// module-level statement body. Their inferred rows are non-empty on purpose:
/// a private helper inference proves pure needs no annotation, so a pure one
/// would prove nothing about reach.
#[test]
fn gold_checker_enters_operator_and_module_statement_bodies() {
    let diags = project(
        "erow_operator_and_stmt_nested",
        concat!(
            "assure gold\n\n",
            "operator +(left: int, right: int) -> int !{}:\n",
            "    def operator_hidden(value: int) -> int:\n",
            "        return value + len(fs.read(\"a.txt\"))\n",
            "    return operator_hidden(left + right)\n\n",
            "if true:\n",
            "    def statement_hidden(value: int) -> int:\n",
            "        return value + len(fs.read(\"b.txt\"))\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    );
    let errs = errors(&diags);

    for name in ["operator_hidden", "statement_hidden"] {
        assert!(
            errs.iter().any(|error| error.contains(&format!("{name}()"))
                && error.contains("no effect row")
                && error.contains("fs.read")),
            "standalone check must inspect {name}: {errs:?}"
        );
    }
}

#[test]
fn require_is_boundary_only_after_signature_metadata() {
    let diags = project(
        "contract_positions",
        concat!(
            "def valid(value: int) -> int !{}:\n",
            "    sem \"identity\"\n",
            "    require value >= 0\n",
            "    ensure result == value\n",
            "    return value\n\n",
            "def invalid(value: int) -> int !{}:\n",
            "    mut copied = value\n",
            "    require copied >= 0\n",
            "    if copied > 0:\n",
            "        require copied < 10\n",
            "    return copied\n",
        ),
    );
    let errs = errors(&diags);

    assert_eq!(
        errs.iter()
            .filter(|error| error.contains("`require` in `invalid` is boundary-only"))
            .count(),
        2,
        "{errs:?}"
    );
    assert!(!errs.iter().any(|error| error.contains("`valid`")));
}

#[test]
fn file_and_project_checks_enforce_identical_contract_positions() {
    let source = concat!(
        "def invalid(value: int) -> int !{}:\n",
        "    copied = value\n",
        "    require copied >= 0\n",
        "    return copied\n",
    );
    let root = project_root("contract_file_project_parity", source, None);
    let file_diags = check_file(&root.join("src/main.sema"));
    let project_diags = check_project(&root).expect("check runs");

    assert_eq!(errors(&file_diags), errors(&project_diags));
    assert_eq!(errors(&file_diags).len(), 1);
}

/// `sema check` and `sema assure --grade silver` must reach the same verdict on
/// the same project.
///
/// The shape that used to split them: `quarters` is module-private and omits
/// `-> T`, and `label`'s row is only provably empty once that return type is
/// inferred — without it the `.lower()` receiver is untyped, the method call is
/// an unresolvable callee, and the row degrades to `Unknown`. `check` ran
/// return-type inference before effect inference and passed; `assure`'s grade
/// gate ran effect inference against an empty return-type map and rejected
/// `label()` for having no effect row. Both now go through the same pipeline.
///
/// The integration path must execute the user's checks rather than only compare
/// checker and grade-gate diagnostic wording.
#[test]
fn check_and_assure_agree_when_a_row_depends_on_an_inferred_return_type() {
    let source = concat!(
        "assure silver\n\n",
        "def quarters():\n",
        "    return [\"Q4\", \"Q2\", \"Q1\"]\n\n",
        "def label(seed: int):\n",
        "    return quarters()[seed].lower()\n\n",
        "pub def main() -> str !{}:\n",
        "    return label(0)\n\n",
        "test \"label lowercases\":\n",
        "    ensure label(0) == \"q4\"\n",
    );
    let root = project_root("erow_check_assure_parity", source, None);

    let check_errors: Vec<String> = check_project(&root)
        .expect("check runs")
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message)
        .collect();
    assert!(check_errors.is_empty(), "check: {check_errors:?}");

    let report = sema_runtime::run_assure(&root, Some(sema_runtime::Grade::Silver))
        .expect("assure must not reject a project check accepted");
    assert!(
        report.pass,
        "assure: status {} inadequacies {:?} tests {:?}",
        report.status, report.inadequacies, report.tests
    );
}

#[test]
fn assure_resolves_package_qualified_import_aliases_before_demanding_rows() {
    let root = project_root(
        "erow_imported_pure",
        concat!(
            "assure silver\n",
            "from erow_imported_pure.helper import increment as increase\n\n",
            "def adjusted(value: int) -> int:\n",
            "    return increase(value) * 2\n\n",
            "pub def main() -> int !{}:\n",
            "    return adjusted(3)\n\n",
            "test \"imported arithmetic keeps its semantics\":\n",
            "    ensure adjusted(3) == 8\n",
            "    ensure adjusted(-2) == -2\n",
        ),
        None,
    );
    fs::write(
        root.join("src/helper.sema"),
        "pub def increment(value: int) -> int !{}:\n    return value + 1\n",
    )
    .unwrap();
    let report = sema_runtime::run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();
    assert!(report.pass, "assure: {} {:?}", report.status, report.tests);
    let outcome = sema_runtime::run_project(&root).unwrap();
    assert_eq!(outcome.main_result.display(), "8");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn imported_effectful_helpers_still_require_an_explicit_caller_row() {
    let root = project_root(
        "erow_imported_effect",
        concat!(
            "assure bronze\n",
            "from erow_imported_effect.helper import read_value as fetch\n\n",
            "def load(path: str) -> str:\n",
            "    return fetch(path)\n\n",
            "pub def main() -> str !{fs.read}:\n",
            "    return load(\"input.txt\")\n",
        ),
        None,
    );
    fs::write(
        root.join("src/helper.sema"),
        "pub def read_value(path: str) -> str !{fs.read}:\n    return fs.read(path)\n",
    )
    .unwrap();
    // The CLI grade upgrade, not the project's preliminary bronze check,
    // must discover and reject the imported capability in the caller's row.
    assert!(errors(&check_project(&root).unwrap()).is_empty());
    let error = sema_runtime::run_assure(&root, Some(sema_runtime::Grade::Silver))
        .err()
        .expect("the caller must declare its imported fs.read capability");
    assert!(error.contains("fs.read"), "{error}");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn noncallable_requires_are_rejected_but_heal_contracts_are_legal() {
    let diags = project(
        "contract_noncallable_require",
        concat!(
            "test \"direct and nested\":\n",
            "    require true\n",
            "    if true:\n",
            "        require true\n\n",
            "if true:\n",
            "    require true\n\n",
            "def supervised() -> int !{}:\n",
            "    supervise batch:\n",
            "        heal attempts=1, window=1h, scope=patch:\n",
            "            require true\n",
            "    return 1\n",
        ),
    );
    let errs = errors(&diags);

    assert_eq!(
        errs.iter()
            .filter(|error| error.contains("has no callable boundary"))
            .count(),
        3,
        "{errs:?}"
    );
    assert!(!errs.iter().any(|error| error.contains("`supervised`")));
}

#[test]
fn signature_result_cannot_be_shadowed() {
    let diags = project(
        "contract_result_shadowing",
        concat!(
            "def require_parameter(result: int) -> int !{}:\n",
            "    require true\n",
            "    return result\n\n",
            "def require_local(value: int) -> int !{}:\n",
            "    require value >= 0\n",
            "    mut result = value\n",
            "    return result\n\n",
            "def constant_post(value: int) -> int !{}:\n",
            "    ensure true\n",
            "    result = value\n",
            "    return result\n\n",
            "def statement_only(value: int) -> int !{}:\n",
            "    result = value\n",
            "    ensure result == value\n",
            "    return result\n",
        ),
    );
    let errs = errors(&diags);

    assert!(errs
        .iter()
        .any(|error| error.contains("`require_parameter`")
            && error.contains("rename this parameter")));
    assert!(errs
        .iter()
        .any(|error| error.contains("`require_local`")
            && error.contains("rename this local binding")));
    assert!(errs
        .iter()
        .any(|error| error.contains("`constant_post`")
            && error.contains("rename this local binding")));
    assert!(!errs.iter().any(|error| error.contains("`statement_only`")));
}

#[test]
fn executable_directive_bodies_preserve_contract_position_rules() {
    let diags = project(
        "contract_directive_body_positions",
        concat!(
            "def scoped(value: int) -> int !{}:\n",
            "    ensure result == value\n",
            "    scope phase:\n",
            "        require value >= 0\n",
            "        result = value\n",
            "    return value\n\n",
            "def supervised(value: int) -> int !{}:\n",
            "    ensure result == value\n",
            "    supervise phase:\n",
            "        restart limit=1\n",
            "        heal attempts=1:\n",
            "            require true\n",
            "        require value >= 0\n",
            "        result = value\n",
            "    return value\n",
        ),
    );
    let errs = errors(&diags);

    for owner in ["scoped", "supervised"] {
        assert!(
            errs.iter().any(|error| {
                error.contains(&format!("`require` in `{owner}` is boundary-only"))
            }),
            "missing nested require diagnostic for {owner}: {errs:?}"
        );
        assert!(
            errs.iter()
                .any(|error| { error.contains(&format!("`result` in `{owner}` is reserved")) }),
            "missing nested result diagnostic for {owner}: {errs:?}"
        );
    }
    assert_eq!(
        errs.iter()
            .filter(|error| error.contains("`require` in `supervised` is boundary-only"))
            .count(),
        1,
        "heal acceptance gates are DSL contracts, not callable requires: {errs:?}"
    );
}

#[test]
fn differential_in_a_ported_def_is_rejected() {
    // `differential` was documented translation metadata that no runtime or
    // assurance path reads (D152): in a ported def's contract preamble it is
    // an error, while the contract after it still checks clean.
    let diags = project(
        "contract_differential_preamble",
        concat!(
            "ported def imported(value: int) -> int from \"vendor/source.py\":\n",
            "    differential against source\n",
            "    ensure result >= 0\n",
        ),
    );
    let errs = errors(&diags);
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(
        errs[0].contains("`differential` is not implemented"),
        "{errs:?}"
    );
}

#[test]
fn external_implementations_reject_executable_sema_bodies() {
    let diags = project(
        "contract_declarative_bodies",
        concat!(
            "model fixture_model = model(\"fixture_model\")\n",
            "simulate def generated(value: int) -> int by fixture_model:\n",
            "    copied = value\n",
            "    ensure true\n\n",
            "simulate operator +(left: int, right: int) -> int by fixture_model:\n",
            "    return left\n\n",
            "ported def translated(value: int) -> int from \"vendor/source.py\":\n",
            "    return value\n\n",
            "bridge python.isolated foreign:\n",
            "    expose def fake(value: int) -> int !{ffi.call}:\n",
            "        copied = value\n",
            "        ensure true\n",
        ),
    );
    let errs = errors(&diags);

    for owner in [
        "simulate def generated",
        "simulate operator +",
        "ported def translated",
        "bridge expose fake",
    ] {
        assert!(
            errs.iter()
                .any(|error| error.contains(owner) && error.contains("executable statement")),
            "missing executable-body diagnostic for {owner}: {errs:?}"
        );
    }
    assert_eq!(
        errs.iter()
            .filter(|error| error.contains("would be ignored"))
            .count(),
        2,
        "contract tails must fail explicitly: {errs:?}"
    );
}

#[test]
fn implementation_identity_is_unambiguous() {
    let diags = project(
        "contract_implementation_identity",
        concat!(
            "ported def translated(value: int) -> int from \"vendor/source.py\" by translator:\n",
            "    pass\n\n",
            "bridge fixture foreign:\n",
            "    expose def generated(value: int) -> int by generator:\n",
            "        pass\n",
        ),
    );
    let errs = errors(&diags);

    assert!(
        errs.iter()
            .any(|error| error.contains("translated") && error.contains("cannot combine")),
        "{errs:?}"
    );
    assert!(
        errs.iter().any(|error| {
            error.contains("bridge expose `generated`") && error.contains("second")
        }),
        "{errs:?}"
    );
}

#[test]
fn bridge_expose_accepts_a_lone_pass_placeholder() {
    let diags = project(
        "contract_bridge_pass",
        concat!(
            "bridge python.isolated foreign:\n",
            "    expose def identity(value: int) -> int !{ffi.call}:\n",
            "        pass\n",
        ),
    );

    assert!(errors(&diags).is_empty(), "{:?}", errors(&diags));
}
