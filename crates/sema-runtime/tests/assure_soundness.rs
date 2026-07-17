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

    let report = run_assure(&root, "silver").unwrap();

    assert_eq!(report.grade, "gold");
    assert!(report.mutation.is_some(), "module Gold must run mutation");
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
    let manifest_report = run_assure(&manifest_root, "silver").unwrap();
    assert_eq!(manifest_report.grade, "gold");
    assert!(manifest_report.mutation.is_some());

    let function_root = project(&[(
        "main.sema",
        "@assure(gold)\ndef identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    let function_report = run_assure(&function_root, "silver").unwrap();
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

    let report = run_assure(&root, "silver").unwrap();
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

    let report = run_assure(&root, "silver").unwrap();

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
        "agent broken_agent(value: int) -> str by fixture_model:\n    budget model_calls=1, tokens=16\n    ensure false\n\ncircuit broken_circuit(value: int) -> int !{}:\n    ensure false\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

    assert!(property(&report, "broken").2.is_some());
    assert!(!report.pass);
}

#[test]
fn short_circuiting_decorator_cannot_bypass_the_inner_contract() {
    let root = project(&[(
        "main.sema",
        "def ShortCircuit(fn, args) -> any !{}:\n    return 0\n\n@ShortCircuit\ndef broken(value: int) -> int !{}:\n    ensure false\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, "silver").unwrap();

    assert!(property(&report, "broken").2.is_some());
    assert!(!report.pass);
}

#[test]
fn decorated_self_referential_function_contracts_pass_all_cases() {
    let root = project(&[(
        "main.sema",
        "def PassThrough(fn, args) -> any !{}:\n    return call(fn, args)\n\n@PassThrough\ndef identity(value: int) -> int !{}:\n    require value == identity(value)\n    ensure result == identity(value)\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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
        "simulate def broken(value: int) -> int by fixture_model:\n    sem \"return an integer\"\n    ensure false\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

    assert!(property(&report, "operator +").2.is_some());
    assert!(property(&report, "template broken_template").2.is_some());
    assert!(!report.pass);
}

#[test]
fn simulate_operator_direct_preconditions_filter_generated_inputs() {
    let root = project(&[(
        "main.sema",
        "simulate operator +(left: int, right: int) -> int by fixture_model:\n    require left >= 0\n    ensure true\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, "silver").unwrap();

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
            "    model fixture_model\n",
            "    state idle | done\n",
            "    transition idle -> done on advance(value: int):\n",
            "        ensure true\n\n",
            "simulate operator +(left: int, right: int) -> int by fixture_model:\n",
            "    use context WorkflowContext.advance(left)\n",
            "    ensure true\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, "silver").unwrap();

    assert_eq!(property(&report, "operator +").1, 64);
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
}

#[test]
fn context_coverage_is_independent_of_module_discovery_order() {
    let root = project(&[
        (
            "alpha.sema",
            concat!(
                "context WorkflowContext:\n",
                "    model fixture_model\n",
                "    state idle | done\n",
                "    transition idle -> done on advance(value: int):\n",
                "        ensure true\n",
            ),
        ),
        (
            "zeta.sema",
            concat!(
                "from alpha import WorkflowContext\n\n",
                "simulate operator +(left: int, right: int) -> int by fixture_model:\n",
                "    use context WorkflowContext.advance(left)\n",
                "    ensure true\n",
            ),
        ),
        ("main.sema", "def main() -> None !{}:\n    pass\n"),
    ]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, "silver").unwrap();

    assert_eq!(property(&report, "operator +").1, 64);
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
}

#[test]
fn unreferenced_context_transition_remains_inadequate() {
    let root = project(&[(
        "main.sema",
        concat!(
            "context WorkflowContext:\n",
            "    model fixture_model\n",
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

    let report = run_assure(&root, "silver").unwrap();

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
            "    model fixture_model\n",
            "    state idle | active | done\n",
            "    transition idle -> active on advance(value: int):\n",
            "        ensure true\n",
            "    transition active -> done on advance(value: int):\n",
            "        ensure true\n\n",
            "simulate operator +(left: int, right: int) -> int by fixture_model:\n",
            "    use context WorkflowContext.advance(left)\n",
            "    ensure true\n\n",
            "def main() -> None !{}:\n",
            "    pass\n",
        ),
    )]);
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

    assert_eq!(property(&report, "imported_value").2, None);
    assert!(report.pass, "properties: {:?}", report.properties);
}

#[test]
fn contracts_are_not_counted_as_mutation_sites() {
    let root = project(&[(
        "main.sema",
        "def identity(x: int) -> int !{}:\n    ensure true\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, "gold").unwrap();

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

    let report = run_assure(&root, "gold").unwrap();

    assert_eq!(report.mutation, Some((2, 2)));
    assert!(report.pass, "properties: {:?}", report.properties);
}

#[test]
fn maximum_integer_mutation_never_panics() {
    let root = project(&[(
        "main.sema",
        "def maximum() -> int !{}:\n    ensure result == 9223372036854775807\n    return 9223372036854775807\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let outcome = catch_unwind(AssertUnwindSafe(|| run_assure(&root, "gold")));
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

    let report = run_assure(&root, "gold").unwrap();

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

    let report = run_assure(&root, "gold").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

        let report = run_assure(&root, "silver").unwrap();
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
    let cli_report = run_assure(&cli_root, "gold").unwrap();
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

    let report = run_assure(&root, "silver").unwrap();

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
        "ported def imported(value: int) -> int from \"missing.py\":\n    ensure result == value\n    differential against source\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();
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

    let assurance_error = match run_assure(&root, "silver") {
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

    let report = run_assure(&root, "silver").unwrap();

    assert_eq!(report.status, "amber");
    assert!(report.inadequacies.iter().any(|(name, detail)| {
        name == "component Worker.checked" && detail.contains("suite method")
    }));
}

#[test]
fn cli_gold_effect_enforcement_reaches_enum_methods() {
    let root = project(&[(
        "main.sema",
        "enum Mode:\n    on\n    def missing_row(self) -> int:\n        return 1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let error = run_assure(&root, "gold").err().expect("Gold must reject");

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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
        "def after_return() -> int !{}:\n    return 1\n    ensure false\n\ndef staged(value: int) -> int !{}:\n    copied = value\n    ensure copied == value\n    copied = copied + 1\n    return copied\n\ndef assertion_failure(value: int) -> int !{}:\n    copied = value\n    ensure false\n    return copied\n\ndef outer(value: int) -> int !{}:\n    ensure assertion_failure(value) == value\n    return value\n\ntest \"statement positions\":\n    ensure after_return() == 1\n    ensure staged(4) == 5\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let report = run_assure(&root, "silver").unwrap();

    assert!(report.tests.iter().all(|(_, passed, _)| *passed));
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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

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

    let report = run_assure(&root, "silver").unwrap();

    assert_eq!(report.grade, "gold");
    assert!(!report.pass);
}

#[test]
fn cli_gold_effect_enforcement_enters_provide_bodies() {
    let root = project(&[(
        "main.sema",
        "provide make() -> int lifetime singleton:\n    def hidden() -> int:\n        return 1\n    return hidden()\n\ntest \"provider\":\n    ensure make() == 1\n\ndef main() -> None !{}:\n    pass\n",
    )]);

    let error = run_assure(&root, "gold").err().expect("Gold must reject");

    assert!(error.contains("hidden() has no effect row"), "{error}");

    let operator_root = project(&[(
        "main.sema",
        "operator +(left: int, right: int) -> int !{}:\n    def hidden(value: int) -> int:\n        return value\n    return hidden(left + right)\n\ntest \"operator\":\n    ensure 1 + 2 == 3\n\ndef main() -> None !{}:\n    pass\n",
    )]);
    let operator_error = run_assure(&operator_root, "gold")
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

    let report = run_assure(&root, "silver").unwrap();
    let operator = report
        .mutation_targets
        .iter()
        .find(|(name, _, _, _)| name.contains(".operator +@"))
        .expect("operator target score");

    assert_eq!((operator.1, operator.2, operator.3), (0, 1, 1));
    assert_eq!(report.status, "red");
}
