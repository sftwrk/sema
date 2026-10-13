//! Black-box regressions for assurance verdict soundness.

use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::{run_assure, AssureReport};

static PROJECT_ID: AtomicU64 = AtomicU64::new(0);

fn project(files: &[(&str, &str)]) -> PathBuf {
    let id = PROJECT_ID.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("assure-soundness-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    for (name, source) in files {
        fs::write(root.join("src").join(name), source).unwrap();
    }
    root
}

fn property<'a>(report: &'a AssureReport, name: &str) -> &'a (String, usize, Option<String>) {
    report
        .properties
        .iter()
        .find(|(function, _, _)| function == name)
        .unwrap_or_else(|| panic!("missing assurance property for `{name}`"))
}

#[test]
fn module_gold_cannot_silently_run_as_cli_silver() {
    let root = project(&[(
        "main.sema",
        "assure gold\n\ndef identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, None).unwrap();

    assert_eq!(report.grade, "gold");
    assert!(report.mutation.is_some(), "module Gold must run mutation");
}

#[test]
fn falsified_mutant_does_not_require_refuzzing_its_impossible_domain() {
    let root = project(&[(
        "main.sema",
        r#"
assure gold

@assure(gold)
def admitted(x: int) -> bool !{}:
    return x == 0 or x == 1

def identity(x: int) -> int !{}:
    require admitted(x)
    ensure result == x
    return x

test "accepted inputs and their immediate neighbors":
    ensure admitted(0)
    ensure admitted(1)
    ensure not admitted(-1)
    ensure not admitted(2)

def main() -> None !{}:
    pass
"#,
    )]);
    let report = run_assure(&root, None).unwrap();
    assert!(report.pass, "{:?}", report.inadequacies);
    assert_eq!(property(&report, "identity").1, 64);
    let target = report
        .mutation_targets
        .iter()
        .find(|(name, _, _, _)| name.contains("admitted@"))
        .unwrap();
    assert!(target.2 > 0);
    assert_eq!(
        target.1, target.2,
        "every changed admission rule has a real counterexample"
    );
}

#[test]
fn manifest_and_function_gold_cannot_silently_run_as_cli_silver() {
    let manifest_root = project(&[(
        "main.sema",
        "def identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(
        manifest_root.join("sema.toml"),
        "[package]\nname = \"manifest-grade\"\n\n[assurance]\ndefault = \"gold\"\n",
    )
    .unwrap();
    let manifest_report = run_assure(&manifest_root, None).unwrap();
    assert_eq!(manifest_report.grade, "gold");
    assert!(manifest_report.mutation.is_some());

    let function_root = project(&[(
        "main.sema",
        "@assure(gold)\ndef identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    let function_report = run_assure(&function_root, None).unwrap();
    assert_eq!(function_report.grade, "gold");
    assert_eq!(function_report.mutation_targets.len(), 1);
    assert_eq!(
        (
            function_report.mutation_targets[0].1,
            function_report.mutation_targets[0].2,
            function_report.mutation_targets[0].3,
        ),
        (0, 0, 0)
    );
    assert_eq!(function_report.status, "amber");
    assert!(!function_report.pass);
}

#[test]
fn nested_helper_require_failure_is_a_counterexample() {
    let root = project(&[(
        "main.sema",
        "def positive_only(x: int) -> int !{}:\n    require x > 0\n    return x\n\ndef broken(x: int) -> int !{}:\n    ensure true\n    return positive_only(x)\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();
    let counterexample = property(&report, "broken")
        .2
        .as_deref()
        .expect("a nested helper precondition failure must falsify the total caller");

    assert!(
        counterexample.contains("require failed"),
        "{counterexample}"
    );
    assert!(!report.pass);
}

#[test]
fn nested_statement_ensure_does_not_launder_property_coverage() {
    let root = project(&[(
        "main.sema",
        "def identity(x: int) -> int !{}:\n    if false:\n        ensure false\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(report.properties.is_empty());
    assert_eq!(report.status, "amber");
    assert!(report
        .inadequacies
        .iter()
        .any(|(name, _)| { name == "project assurance coverage" }));
}

#[test]
fn agent_and_circuit_contracts_are_discovered_and_fuzzed() {
    let root = project(&[(
        "main.sema",
        "model fixture_model = model(\"fixture_model\")\nagent broken_agent(value: int) -> str by fixture_model:\n    budget model_calls=1, tokens=16\n    ensure false\n\ncircuit broken_circuit(value: int) -> int !{}:\n    ensure false\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(property(&report, "broken_agent").2.is_some());
    assert!(property(&report, "broken_circuit").2.is_some());
    assert!(!report.pass);
}

#[test]
fn user_decorated_function_contract_is_discovered_and_fuzzed() {
    let root = project(&[(
        "main.sema",
        "def PassThrough(fn, args) -> any !{}:\n    return call(fn, args)\n\n@PassThrough\ndef broken(value: int) -> int !{}:\n    ensure false\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(property(&report, "broken").2.is_some());
    assert!(!report.pass);
}

#[test]
fn short_circuiting_decorator_cannot_bypass_the_inner_contract() {
    let root = project(&[(
        "main.sema",
        "def ShortCircuit(fn, args) -> any !{}:\n    return 0\n\n@ShortCircuit\ndef broken(value: int) -> int !{}:\n    ensure false\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(property(&report, "broken").2.is_some());
    assert!(!report.pass);
}

#[test]
fn decorated_self_referential_function_contracts_pass_all_cases() {
    let root = project(&[(
        "main.sema",
        "def PassThrough(fn, args) -> any !{}:\n    return call(fn, args)\n\n@PassThrough\ndef identity(value: int) -> int !{}:\n    require value == identity(value)\n    ensure result == identity(value)\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "identity").1, 64);
    assert_eq!(property(&report, "identity").2, None);
    assert!(report.pass, "properties: {:?}", report.properties);
}

#[test]
fn decorated_self_referential_method_contracts_pass_all_cases() {
    let root = project(&[(
        "main.sema",
        "def PassThrough(fn, args) -> any !{}:\n    return call(fn, args)\n\nstruct Box:\n    value: int\n    @PassThrough\n    def identity(self, input: int) -> int !{}:\n        require input == self.identity(input)\n        ensure result == self.identity(input)\n        return input\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "Box.identity").1, 64);
    assert_eq!(property(&report, "Box.identity").2, None);
    assert!(report.pass, "properties: {:?}", report.properties);
}

#[test]
fn struct_enum_and_impl_method_contracts_are_discovered() {
    let root = project(&[(
        "main.sema",
        concat!(
            "struct Box:\n",
            "    value: int\n",
            "    def broken(self, input: int) -> int !{}:\n",
            "        ensure false\n",
            "        return input\n\n",
            "enum Mode:\n",
            "    on\n",
            "    off\n",
            "    def broken(self, input: int) -> int !{}:\n",
            "        ensure false\n",
            "        return input\n\n",
            "impl Box:\n",
            "    def broken_impl(self, input: int) -> int !{}:\n",
            "        ensure false\n",
            "        return input\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    for name in ["Box.broken", "Mode.broken", "Box.broken_impl"] {
        assert!(
            property(&report, name).2.is_some(),
            "missing failure for {name}"
        );
    }
    assert!(!report.pass);
}

#[test]
fn simulate_function_contract_is_executed_when_a_backend_is_configured() {
    let root = project(&[(
        "main.sema",
        "model fixture_model = model(\"fixture_model\")\nsimulate def broken(value: int) -> int by fixture_model:\n    sem \"return an integer\"\n    ensure false\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(property(&report, "broken").2.is_some());
    assert!(!report.pass);
}

#[test]
fn operator_and_template_contracts_are_discovered() {
    let root = project(&[(
        "main.sema",
        concat!(
            "operator +(left: int, right: int) -> int !{}:\n",
            "    ensure false\n",
            "    return left + right\n\n",
            "template broken_template() -> Prompt[str]:\n",
            "    role user:\n",
            "        text \"hello\"\n",
            "    ensure false\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(property(&report, "operator +").2.is_some());
    assert!(property(&report, "template broken_template").2.is_some());
    assert!(!report.pass);
}

#[test]
fn simulate_operator_direct_preconditions_filter_generated_inputs() {
    let root = project(&[(
        "main.sema",
        "model fixture_model = model(\"fixture_model\")\nsimulate operator +(left: int, right: int) -> int by fixture_model:\n    require left >= 0\n    ensure true\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "operator +").1, 64);
    assert_eq!(property(&report, "operator +").2, None);
    assert!(report.pass, "properties: {:?}", report.properties);
}

#[test]
fn property_fuzzed_context_transition_supplies_contract_evidence() {
    let root = project(&[(
        "main.sema",
        concat!(
            "context WorkflowContext:\n",
            "    state idle | done\n",
            "    transition idle -> done on advance(value: int):\n",
            "        ensure true\n\n",
            "model fixture_model = model(\"fixture_model\")\nsimulate operator +(left: int, right: int) -> int by fixture_model:\n",
            "    use context WorkflowContext.advance(left)\n",
            "    ensure true\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "operator +").1, 64);
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
}

#[test]
fn context_coverage_is_independent_of_module_discovery_order() {
    let root = project(&[
        (
            "alpha.sema",
            concat!(
                "pub context WorkflowContext:\n",
                    "    state idle | done\n",
                "    transition idle -> done on advance(value: int):\n",
                "        ensure true\n",
            ),
        ),
        (
            "zeta.sema",
            concat!(
                "from alpha import WorkflowContext\n\n",
                "model fixture_model = model(\"fixture_model\")\nsimulate operator +(left: int, right: int) -> int by fixture_model:\n",
                "    use context WorkflowContext.advance(left)\n",
                "    ensure true\n",
            ),
        ),
        ("main.sema", "def main() -> None !{}:\n    pass\n"),
    ]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "operator +").1, 64);
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
}

#[test]
fn unreferenced_context_transition_remains_inadequate() {
    let root = project(&[(
        "main.sema",
        concat!(
            "context WorkflowContext:\n",
            "    state idle | done\n",
            "    transition idle -> done on advance(value: int):\n",
            "        ensure true\n\n",
            "def identity(value: int) -> int !{}:\n",
            "    ensure result == value\n",
            "    return value\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(report.status, "amber");
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name == "context WorkflowContext.advance (idle -> done)"
            && detail.contains("not referenced by any complete property fuzz run")
    }));
}

#[test]
fn duplicate_context_events_remain_ambiguous_after_property_fuzzing() {
    let root = project(&[(
        "main.sema",
        concat!(
            "context WorkflowContext:\n",
            "    state idle | active | done\n",
            "    transition idle -> active on advance(value: int):\n",
            "        ensure true\n",
            "    transition active -> done on advance(value: int):\n",
            "        ensure true\n\n",
            "model fixture_model = model(\"fixture_model\")\nsimulate operator +(left: int, right: int) -> int by fixture_model:\n",
            "    use context WorkflowContext.advance(left)\n",
            "    ensure true\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "operator +").1, 64);
    assert_eq!(report.status, "amber");
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name.starts_with("context WorkflowContext.advance")
            && detail.contains("ambiguous or unreachable")
    }));
}

#[test]
fn unsupported_nested_property_is_explicitly_amber_not_silently_absent() {
    let root = project(&[(
        "main.sema",
        "def outer(value: int) -> int !{}:\n    def inner(item: int) -> int !{}:\n        ensure false\n        return item\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(report.status, "amber");
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name == "outer.inner" && detail.contains("lexical capture environment")
    }));
    assert!(!report.pass);
}

#[test]
fn nested_test_property_is_explicitly_amber_not_silently_absent() {
    let root = project(&[(
        "main.sema",
        "test \"definition\":\n    def broken(value: int) -> int !{}:\n        ensure false\n        return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(report.status, "amber");
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name == "test definition.broken" && detail.contains("lexical capture environment")
    }));
}

#[test]
fn duplicate_module_local_type_names_use_the_declaring_module() {
    let root = project(&[
        (
            "alpha.sema",
            "struct Sample:\n    value: int\n    invariant value == 0\n\ndef alpha_value(sample: Sample) -> int !{}:\n    ensure result == 0\n    return sample.value\n",
        ),
        (
            "beta.sema",
            "struct Sample:\n    value: int\n    invariant value == 1\n\ndef beta_value(sample: Sample) -> int !{}:\n    ensure result == 1\n    return sample.value\n",
        ),
        ("main.sema", "def main() -> None !{}:\n    pass\n"),
    ]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "alpha_value").2, None);
    assert_eq!(property(&report, "beta_value").2, None);
    assert!(report.pass, "properties: {:?}", report.properties);
}

#[test]
fn struct_generators_honor_simple_length_and_numeric_refinements() {
    let root = project(&[(
        "main.sema",
        concat!(
            "struct Evidence:\n",
            "    digest: str\n",
            "    year: int where 1400 <= value <= 2200\n",
            "    invariant len(digest) == 64\n\n",
            "def validate(item: Evidence) -> bool !{}:\n",
            "    ensure result\n",
            "    return len(item.digest) == 64 and 1400 <= item.year <= 2200\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "validate").1, 64);
    assert_eq!(property(&report, "validate").2, None);
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
}

#[test]
fn embedding_inputs_have_a_bounded_nonempty_generator() {
    let root = project(&[(
        "main.sema",
        "def accepts_embedding(value: Embedding) -> bool !{}:\n    ensure result\n    return true\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(
        property(&report, "accepts_embedding").2,
        None,
        "property: {:?}",
        property(&report, "accepts_embedding")
    );
    assert_eq!(property(&report, "accepts_embedding").1, 64);
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
}

#[test]
fn import_alias_wins_over_a_colliding_physical_module_name() {
    let root = project(&[
        (
            "alpha.sema",
            "import beta as collision\n\ndef imported_value(sample: collision.Sample) -> int !{}:\n    ensure result == 1\n    return sample.value\n",
        ),
        (
            "beta.sema",
            "struct Sample:\n    value: int\n    invariant value == 1\n",
        ),
        (
            "collision.sema",
            "struct Sample:\n    value: int\n    invariant value == 2\n",
        ),
        ("main.sema", "def main() -> None !{}:\n    pass\n"),
    ]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(property(&report, "imported_value").2, None);
    assert!(report.pass, "properties: {:?}", report.properties);
}

#[test]
fn contracts_are_not_counted_as_mutation_sites() {
    let root = project(&[(
        "main.sema",
        "def identity(x: int) -> int !{}:\n    ensure true\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Gold)).unwrap();

    assert_eq!(report.mutation, Some((0, 0)));
    assert!(
        !report.pass,
        "Gold cannot pass without implementation mutants"
    );
}

#[test]
fn constructor_keyword_arguments_are_mutated_as_implementation() {
    let root = project(&[(
        "main.sema",
        "struct Boxed:\n    value: int\n\ndef increment(x: int) -> Boxed !{}:\n    ensure result.value == x + 1\n    return Boxed(value=x + 1)\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Gold)).unwrap();

    assert_eq!(report.mutation, Some((2, 2)));
    assert!(report.pass, "properties: {:?}", report.properties);
}

#[test]
fn maximum_integer_mutation_never_panics() {
    let root = project(&[(
        "main.sema",
        "def maximum() -> int !{}:\n    ensure result == 9223372036854775807\n    return 9223372036854775807\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        run_assure(&root, Some(sema_runtime::Grade::Gold))
    }));
    let report = outcome
        .expect("assurance must not panic while mutating i64::MAX")
        .expect("assurance should return a report");

    assert!(report.pass, "mutation: {:?}", report.mutation);
}

#[test]
fn capped_mutation_reports_the_full_eligible_population() {
    let mut source = "def many_sites(value: int) -> int !{}:\n    mut result = value\n".to_string();
    for _ in 0..80 {
        source.push_str("    result = result + 1\n");
    }
    source.push_str(
        "    return result\n\ntest \"all increments\":\n    ensure many_sites(0) == 80\n\ndef main() -> None !{}:\n    pass\n",
    );
    let root = project(&[("main.sema", &source)]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Gold)).unwrap();

    let (_, sampled) = report.mutation.expect("Gold sampled mutants");
    let eligible = report.mutation_eligible.expect("eligible population");
    assert_eq!(sampled, 120);
    assert!(eligible > sampled, "eligible={eligible}, sampled={sampled}");
    assert!(report.pass, "mutation: {:?}", report.mutation);
}

#[test]
fn nested_function_defaults_and_bodies_share_one_mutation_order() {
    let root = project(&[(
        "main.sema",
        "def outer() -> int !{}:\n    def inner(ignored: int = 7) -> int !{}:\n        return 1\n    return inner()\n\ntest \"body result\":\n    ensure outer() == 1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Gold)).unwrap();

    assert_eq!(report.mutation_eligible, Some(2));
    assert_eq!(report.mutation, Some((1, 2)));
    assert!(report.pass, "mutation: {:?}", report.mutation);
}

#[test]
fn function_gold_cannot_borrow_mutation_adequacy_from_other_functions() {
    let root = project(&[(
        "main.sema",
        concat!(
            "@assure(gold)\n",
            "def weak(value: int) -> int !{}:\n",
            "    ensure true\n",
            "    return value + 1\n\n",
            "def strong(value: int) -> int !{}:\n",
            "    ensure result == value * 2\n",
            "    return value * 2\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);

    let report = run_assure(&root, None).unwrap();

    assert_eq!(report.grade, "gold");
    let target = report
        .mutation_targets
        .iter()
        .find(|(name, _, _, _)| name.contains(".weak@"))
        .expect("weak function target score");
    assert_eq!((target.1, target.2, target.3), (0, 2, 2));
    assert!(report
        .mutation
        .is_some_and(|(killed, total)| total > 0 && killed * 2 >= total));
    assert_eq!(report.status, "red");
    assert!(!report.pass);
}

#[test]
fn inherited_gold_cannot_borrow_mutation_adequacy_from_other_functions() {
    for source in ["assure gold\n\n", ""] {
        let root = project(&[(
            "main.sema",
            &format!(
                "{source}def weak(value: int) -> int !{{}}:\n    ensure true\n    return value + 1\n\ndef strong(value: int) -> int !{{}}:\n    ensure result == value * 2\n    return value * 2\n\ndef main() -> None !{{}}:\n    pass\n"
            ),
        )]);
        if source.is_empty() {
            fs::write(root.join("sema.toml"), "[assurance]\ndefault = \"gold\"\n").unwrap();
        }

        let report = run_assure(&root, None).unwrap();
        let weak = report
            .mutation_targets
            .iter()
            .find(|(name, _, _, _)| name.contains(".weak@"))
            .expect("inherited Gold weak target");

        assert_eq!((weak.1, weak.2, weak.3), (0, 2, 2));
        assert_eq!(report.status, "red");
    }

    let cli_root = project(&[(
        "main.sema",
        "def weak(value: int) -> int !{}:\n    ensure true\n    return value + 1\n\ndef strong(value: int) -> int !{}:\n    ensure result == value * 2\n    return value * 2\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    let cli_report = run_assure(&cli_root, Some(sema_runtime::Grade::Gold)).unwrap();
    assert!(cli_report
        .mutation_targets
        .iter()
        .any(|(name, killed, sampled, _)| name.contains(".weak@")
            && *killed == 0
            && *sampled == 2));
    assert_eq!(cli_report.status, "red");
}

#[test]
fn decorator_public_result_must_satisfy_the_declared_postcondition() {
    let root = project(&[(
        "main.sema",
        "def Replace(fn, args) -> any !{}:\n    return -999\n\n@Replace\ndef identity(value: int) -> int !{}:\n    ensure result == value\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(property(&report, "identity")
        .2
        .as_deref()
        .is_some_and(|detail| detail.contains("public postcondition failed")));
    assert_eq!(report.status, "red");
}

#[test]
fn plain_ported_output_is_not_accepted_as_property_evidence() {
    let root = project(&[(
        "main.sema",
        "ported def imported(value: int) -> int from \"missing.py\":\n    ensure result == value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(report.status, "amber");
    assert!(report
        .properties
        .iter()
        .all(|(name, _, _)| name != "imported"));
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name == "imported" && detail.contains("current-source differential evidence")
    }));
}

#[test]
fn zero_argument_bridge_property_runs_once() {
    if Command::new("python3").arg("--version").output().is_err() {
        eprintln!("skipping zero-argument bridge assurance: no python3");
        return;
    }
    let root = project(&[(
        "main.sema",
        "assure silver\n\nbridge python.isolated probe:\n    expose def once() -> int !{ffi.call}:\n        ensure result == 1\n    begin python\n        _calls = 0\n        def once():\n            global _calls\n            _calls += 1\n            if _calls > 1:\n                raise RuntimeError(\"bridge called more than once\")\n            return 1\n    end python\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();
    let bridge_property = property(&report, "probe.once");

    assert_eq!(bridge_property.1, 1);
    assert!(bridge_property.2.is_none());
}

#[test]
fn executable_bridge_body_cannot_be_laundered_as_strict_evidence() {
    let root = project(&[(
        "main.sema",
        "bridge python.isolated foreign:\n    expose def fake(value: int) -> int !{ffi.call}:\n        ensure result == value\n        return value\n    begin python\n        def fake(value):\n            return value\n    end python\n\ndef main() -> int !{ffi.call}:\n    return foreign.fake(7)\n",
    )]);

    let assurance_error = match run_assure(&root, Some(sema_runtime::Grade::Silver)) {
        Err(error) => error,
        Ok(_) => panic!("invalid bridge body must not produce assurance evidence"),
    };
    assert!(
        assurance_error.contains("static check failed before assurance")
            && assurance_error.contains("bridge expose fake")
            && assurance_error.contains("executable statement"),
        "{assurance_error}"
    );

    let runtime_error = match sema_runtime::run_project(&root) {
        Err(error) => error,
        Ok(_) => panic!("bridge expose body must not execute as Sema"),
    };
    assert!(
        (runtime_error.contains("DefinitionError")
            && runtime_error.contains("bridge bodies are declarative"))
            || (runtime_error.contains("BridgeSourceError")
                && runtime_error.contains("has no executable source")),
        "{runtime_error}"
    );
}

#[test]
fn contract_bearing_generic_suite_methods_are_explicitly_incomplete() {
    let root = project(&[(
        "main.sema",
        "component Worker:\n    lifetime singleton\n    def checked(value: int) -> int !{}:\n        ensure result == value\n        return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(report.status, "amber");
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name == "component Worker.checked" && detail.contains("suite method")
    }));
}

#[test]
fn cli_gold_effect_enforcement_reaches_enum_methods() {
    let root = project(&[(
        "main.sema",
        "pub enum Mode:\n    on\n    def missing_row(self) -> int:\n        return 1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let error = run_assure(&root, Some(sema_runtime::Grade::Gold))
        .err()
        .expect("Gold must reject");

    assert!(error.contains("missing_row() has no effect row"), "{error}");
}

#[test]
fn completed_mutation_failure_stays_red_when_later_evidence_is_incomplete() {
    let root = project(&[(
        "main.sema",
        "@assure(gold)\ndef weak(value: int) -> int !{}:\n    ensure true\n    return value + 1\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(
        root.join("sema.toml"),
        "[assurance]\nmax_executions = 150\n",
    )
    .unwrap();

    let report = run_assure(&root, None).unwrap();

    assert_eq!(report.status, "red");
    assert!(report
        .mutation_targets
        .iter()
        .any(|(_, killed, sampled, _)| *killed == 0 && *sampled > 0));
    assert!(!report.inadequacies.is_empty());
}

#[test]
fn silver_without_tests_or_properties_is_incomplete() {
    let root = project(&[("main.sema", "def main() -> None !{}:\n    pass\n")]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert_eq!(report.status, "amber");
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name == "project assurance coverage" && detail.contains("at least one executable")
    }));
}

#[test]
fn leading_postcondition_is_enforced_after_early_return() {
    let root = project(&[(
        "main.sema",
        "def broken() -> int !{}:\n    ensure result == 2\n    return 1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(property(&report, "broken")
        .2
        .as_deref()
        .is_some_and(|detail| detail.contains("ensure failed")));
    assert_eq!(report.status, "red");
}

#[test]
fn statement_assertions_keep_control_flow_and_contract_depth_semantics() {
    let root = project(&[(
        "main.sema",
        "def after_return() -> int !{}:\n    return 1\n    ensure false\n\ndef staged(value: int) -> int !{}:\n    mut copied = value\n    ensure copied == value\n    copied = copied + 1\n    return copied\n\ndef assertion_failure(value: int) -> int !{}:\n    copied = value\n    ensure false\n    return copied\n\ndef outer(value: int) -> int !{}:\n    ensure assertion_failure(value) == value\n    return value\n\ntest \"statement positions\":\n    ensure after_return() == 1\n    ensure staged(4) == 5\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(report.tests.iter().all(|t| t.outcome.passed()));
    assert!(property(&report, "outer")
        .2
        .as_deref()
        .is_some_and(|detail| detail.contains("ensure failed")));
    assert!(!report
        .properties
        .iter()
        .any(|(name, _, _)| name == "after_return" || name == "staged"));
    assert_eq!(report.status, "red");
}

#[test]
fn decorated_method_public_result_is_the_property_surface() {
    let root = project(&[(
        "main.sema",
        "def Replace(fn, args) -> any !{}:\n    return -999\n\nstruct Box:\n    value: int\n    @Replace\n    def identity(self, value: int) -> int !{}:\n        ensure result == value\n        return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Silver)).unwrap();

    assert!(property(&report, "Box.identity")
        .2
        .as_deref()
        .is_some_and(|detail| detail.contains("public postcondition failed")));
    assert_eq!(report.status, "red");
}

#[test]
fn nested_test_function_gold_grade_is_not_ignored() {
    let root = project(&[(
        "main.sema",
        "test \"definition\":\n    @assure(gold)\n    def weak(value: int) -> int !{}:\n        ensure true\n        return value + 1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, None).unwrap();

    assert_eq!(report.grade, "gold");
    assert!(report.mutation_targets.is_empty());
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name == "test definition.weak" && detail.contains("lexical capture environment")
    }));
    assert_eq!(report.status, "amber");
}

#[test]
fn nested_operator_function_gold_grade_is_not_ignored() {
    let root = project(&[(
        "main.sema",
        "operator +(left: int, right: int) -> int !{}:\n    @assure(gold)\n    def weak(value: int) -> int !{}:\n        ensure true\n        return value + 1\n    return weak(left + right)\n\ntest \"operator\":\n    ensure 1 + 2 == 4\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, None).unwrap();

    assert_eq!(report.grade, "gold");
    assert!(!report.pass);
}

#[test]
fn cli_gold_effect_enforcement_enters_provide_bodies() {
    let root = project(&[(
        "main.sema",
        "provide make() -> int lifetime singleton:\n    def hidden() -> int:\n        return len(fs.read(\"a.txt\"))\n    return hidden()\n\ntest \"provider\":\n    ensure make() == 1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let error = run_assure(&root, Some(sema_runtime::Grade::Gold))
        .err()
        .expect("Gold must reject");

    assert!(error.contains("hidden() has no effect row"), "{error}");

    let operator_root = project(&[(
        "main.sema",
        "operator +(left: int, right: int) -> int !{}:\n    def hidden(value: int) -> int:\n        return value + len(fs.read(\"a.txt\"))\n    return hidden(left + right)\n\ntest \"operator\":\n    ensure 1 + 2 == 3\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    let operator_error = run_assure(&operator_root, Some(sema_runtime::Grade::Gold))
        .err()
        .expect("Gold must inspect operator bodies");
    assert!(
        operator_error.contains("hidden() has no effect row"),
        "{operator_error}"
    );
}

#[test]
fn inherited_gold_operator_has_a_callable_local_mutation_score() {
    let root = project(&[(
        "main.sema",
        concat!(
            "assure gold\n\n",
            "struct Cell:\n",
            "    value: int\n\n",
            "operator +(left: Cell, right: Cell) -> Cell !{}:\n",
            "    ensure true\n",
            "    return Cell(value=left.value + right.value)\n\n",
            "def strong(value: int) -> int !{}:\n",
            "    ensure result == value * 2\n",
            "    return value * 2\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);

    let report = run_assure(&root, None).unwrap();
    let operator = report
        .mutation_targets
        .iter()
        .find(|(name, _, _, _)| name.contains(".operator +@"))
        .expect("operator target score");

    assert_eq!((operator.1, operator.2, operator.3), (0, 1, 1));
    assert_eq!(report.status, "red");
}

// ---------------------------------------------------------------------------
// Fail-closed test classification.
//
// `check` records its verdict and keeps going, so a falsified `check` leaves
// the block returning `Ok`. Assurance used to read that `Ok` as a pass and
// report `tests: 1/1 passed`, PASS, exit 0 for a program whose test provably
// failed. Each case below pins one way a test can fail to "not passed".
// ---------------------------------------------------------------------------

/// The original repro: a lone `check false` must be a failure, not a pass.
#[test]
fn failing_check_is_not_a_passing_test() {
    let root = project(&[(
        "main.sema",
        "def main() -> int !{}:\n    return 1\n\ntest \"this test must fail\":\n    check false\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Bronze)).unwrap();

    assert_eq!(report.tests.len(), 1);
    assert_eq!(
        report.tests[0].outcome,
        sema_runtime::TestOutcome::ContractFailed
    );
    assert!(!report.tests[0].outcome.passed());
    // A CI log needs the reason, not just a count.
    assert!(
        report.tests[0].detail.contains("check") && report.tests[0].detail.contains("ok=false"),
        "detail must surface the journal evidence: {:?}",
        report.tests[0].detail
    );
    assert_eq!(report.status, "red");
    assert!(!report.pass);
}

/// A `check` reached through a called function still falsifies its test.
#[test]
fn failing_check_inside_a_called_function_fails_the_test() {
    let root = project(&[(
        "main.sema",
        "def audited(value: int) -> int !{}:\n    check value > 0\n    return value\n\ntest \"indirect\":\n    ensure audited(-1) == -1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Bronze)).unwrap();

    assert_eq!(report.tests.len(), 1);
    assert!(!report.tests[0].outcome.passed(), "{:?}", report.tests);
    assert!(!report.pass);
}

#[test]
fn failing_require_is_not_a_passing_test() {
    let root = project(&[(
        "main.sema",
        "def guarded(value: int) -> int !{}:\n    require value > 0\n    return value\n\ntest \"require must fail\":\n    ensure guarded(-1) == -1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Bronze)).unwrap();

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].outcome, sema_runtime::TestOutcome::Errored);
    assert!(!report.pass);
}

#[test]
fn failing_ensure_is_not_a_passing_test() {
    let root = project(&[(
        "main.sema",
        "test \"ensure must fail\":\n    ensure 1 == 2\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Bronze)).unwrap();

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].outcome, sema_runtime::TestOutcome::Errored);
    assert!(!report.pass);
}

#[test]
fn uncaught_runtime_error_is_not_a_passing_test() {
    let root = project(&[(
        "main.sema",
        "def divide(numerator: int, denominator: int) -> int !{}:\n    return numerator / denominator\n\ntest \"runtime error must fail\":\n    ensure divide(1, 0) == 0\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Bronze)).unwrap();

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].outcome, sema_runtime::TestOutcome::Errored);
    assert!(!report.tests[0].detail.is_empty());
    assert!(!report.pass);
}

/// The other half of the contract: no false negatives. A genuinely passing
/// test must still be green, or the fix would just be a blanket FAIL.
#[test]
fn passing_test_still_passes() {
    let root = project(&[(
        "main.sema",
        "def main() -> int !{}:\n    return 1\n\ntest \"this test must pass\":\n    check true\n    ensure 1 == 1\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Bronze)).unwrap();

    assert_eq!(report.tests.len(), 1);
    assert_eq!(report.tests[0].outcome, sema_runtime::TestOutcome::Passed);
    assert!(report.tests[0].detail.is_empty());
    assert_eq!(report.status, "green");
    assert!(report.pass);
}

/// A falsified `check` inside a fuzzed function is a counterexample. Same hole
/// as the test channel, same fail-closed answer.
#[test]
fn failing_check_falsifies_a_property() {
    let root = project(&[(
        "main.sema",
        "def checked(value: int) -> int !{}:\n    check false\n    ensure result == value\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, Some(sema_runtime::Grade::Bronze)).unwrap();

    assert!(
        property(&report, "checked").2.is_some(),
        "a recorded contract failure must falsify the property: {:?}",
        report.properties
    );
    assert!(!report.pass);
}

// ---------------------------------------------------------------------------
// Grade precedence (§5.18): manifest < module < @assure, flag overrides all.
// ---------------------------------------------------------------------------

/// The manifest floor must survive a run with no `--grade`. This is the second
/// half of the reported bug: the CLI substituted a literal "silver" for the
/// absent flag, which then outranked `default = "bronze"`.
#[test]
fn manifest_bronze_runs_bronze_when_no_grade_flag_is_given() {
    let root = project(&[(
        "main.sema",
        "def main() -> int !{}:\n    return 1\n\ntest \"passes\":\n    check true\n",
    )]);
    fs::write(
        root.join("sema.toml"),
        "[package]\nname = \"manifest-bronze\"\n\n[assurance]\ndefault = \"bronze\"\n",
    )
    .unwrap();

    let report = run_assure(&root, None).unwrap();

    assert_eq!(report.grade, "bronze");
    assert!(report.pass);
}

#[test]
fn explicit_grade_flag_overrides_the_manifest() {
    let root = project(&[(
        "main.sema",
        "def identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ntest \"passes\":\n    check true\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(
        root.join("sema.toml"),
        "[package]\nname = \"flag-overrides\"\n\n[assurance]\ndefault = \"bronze\"\n",
    )
    .unwrap();

    let report = run_assure(&root, Some(sema_runtime::Grade::Gold)).unwrap();

    assert_eq!(report.grade, "gold");
    assert!(
        report.mutation.is_some(),
        "gold must actually run mutation, not just be labelled gold"
    );
}

/// With no flag and nothing declared, the run keeps its historical default.
/// Deferring to the project must not quietly weaken undeclared projects.
#[test]
fn absent_flag_and_silent_manifest_keeps_the_default_grade() {
    let root = project(&[(
        "main.sema",
        "def identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, None).unwrap();

    assert_eq!(report.grade, sema_runtime::DEFAULT_ASSURE_GRADE.label());
    assert_eq!(report.grade, "silver");
}

/// A module declaration raises the manifest floor; it can never lower it.
/// Consistent with `check.rs`, so `sema check` and `sema assure` agree.
#[test]
fn module_declaration_raises_but_cannot_lower_the_manifest_floor() {
    let raised = project(&[(
        "main.sema",
        "assure gold\n\ndef identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(
        raised.join("sema.toml"),
        "[package]\nname = \"raised\"\n\n[assurance]\ndefault = \"bronze\"\n",
    )
    .unwrap();
    assert_eq!(run_assure(&raised, None).unwrap().grade, "gold");

    let lowered = project(&[(
        "main.sema",
        "assure bronze\n\ndef identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(
        lowered.join("sema.toml"),
        "[package]\nname = \"lowered\"\n\n[assurance]\ndefault = \"gold\"\n",
    )
    .unwrap();
    assert_eq!(run_assure(&lowered, None).unwrap().grade, "gold");
}

#[test]
fn unknown_grade_is_rejected_naming_the_valid_grades() {
    let error =
        sema_runtime::Grade::parse_flag("wibble").expect_err("unknown grade must not parse");

    for name in sema_runtime::GRADE_NAMES {
        assert!(error.contains(name), "{error} must name {name}");
    }
}
