//! The verification engine `sema assure` (§5.7): runs test blocks, fuzzes
//! ensure-properties (with counterexamples), and mutation-tests at gold.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static PROJECT_ID: AtomicU64 = AtomicU64::new(0);

fn project(src: &str) -> PathBuf {
    let id = PROJECT_ID.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("assure-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    root
}

#[test]
fn passes_valid_tests_and_properties() {
    let root = project(
        "def abs_val(x: int) -> int !{}:\n    ensure abs_val(x) >= 0\n    if x < 0:\n        return 0 - x\n    return x\n\ntest \"abs neg\":\n    check abs_val(0 - 5) == 5\n\ndef main() -> None !{}:\n    pass\n",
    );
    let r = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(r.tests.iter().all(|(_, ok, _)| *ok), "tests: {:?}", r.tests);
    assert!(
        r.properties.iter().all(|(_, _, cx)| cx.is_none()),
        "props: {:?}",
        r.properties
    );
    assert!(r.pass);
}

#[test]
fn falsifies_a_bad_property_with_counterexample() {
    let root = project(
        "def buggy(x: int) -> int !{}:\n    ensure buggy(x) >= x\n    return x - 1\n\ndef main() -> None !{}:\n    pass\n",
    );
    let r = sema_runtime::run_assure(&root, "silver").unwrap();
    let prop = r
        .properties
        .iter()
        .find(|(f, _, _)| f == "buggy")
        .expect("property present");
    assert!(prop.2.is_some(), "expected a counterexample, got {prop:?}");
    assert!(!r.pass);
}

#[test]
fn runtime_errors_cannot_silently_pass_a_property() {
    let root = project(
        "def broken(x: int) -> int !{}:\n    ensure true\n    return 1 // 0\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    let property = report
        .properties
        .iter()
        .find(|(function, _, _)| function == "broken")
        .expect("property present");
    let counterexample = property.2.as_deref().expect("runtime error captured");
    assert!(
        counterexample.contains("DivisionByZero"),
        "{counterexample}"
    );
    assert!(!report.pass);
}

#[test]
fn generates_bounded_dictionary_inputs_and_membership_preconditions() {
    let root = project(
        "def size(values: dict[str, int]) -> int !{}:\n    ensure result == len(values)\n    return len(values)\n\ndef selected(values: dict[str, int], key: str) -> int !{}:\n    require key in values\n    ensure result == values[key]\n    return values[key]\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
    for name in ["size", "selected"] {
        let property = report
            .properties
            .iter()
            .find(|(function, _, _)| function == name)
            .expect("property present");
        assert_eq!(property.1, 64);
        assert_eq!(property.2, None);
    }
}

#[test]
fn generates_dictionary_inputs_for_properties() {
    let root = project(
        "def identity(values: dict[str, int]) -> dict[str, int] !{}:\n    ensure result == values\n    return values\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
    assert_eq!(report.properties, vec![("identity".into(), 64, None)]);
}

#[test]
fn dictionary_generation_respects_finite_key_capacity_and_exact_length() {
    let root = project(
        "struct Flags:\n    values: dict[bool, int]\n    invariant len(values) == 2\n\ndef count(flags: Flags) -> int !{}:\n    ensure result == 2\n    return len(flags.values)\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
    assert_eq!(report.properties, vec![("count".into(), 64, None)]);
}

#[test]
fn membership_preconditions_shape_bounded_collection_inputs() {
    let root = project(
        "def lookup(values: dict[str, int], key: str) -> int !{}:\n    require key in values\n    require len(values) == 1\n    ensure result == values[key]\n    return values[key]\n\ndef first(values: list[str], member: str) -> str !{}:\n    require member in values\n    require len(values) == 1\n    ensure result == member\n    return values[0]\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
    assert_eq!(
        report.properties,
        vec![("lookup".into(), 64, None), ("first".into(), 64, None)]
    );
}

#[test]
fn multiple_memberships_preserve_each_required_value() {
    let root = project(
        "def both(values: list[str], first: str, second: str) -> bool !{}:\n    require first in values\n    require second in values\n    require len(values) == 2\n    ensure result\n    return first in values and second in values\n\ndef both_keys(values: dict[str, int], first: str, second: str) -> bool !{}:\n    require first in values\n    require second in values\n    require len(values) == 2\n    ensure result\n    return first in values and second in values\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(report.pass, "inadequacies: {:?}", report.inadequacies);
    assert_eq!(
        report.properties,
        vec![("both".into(), 64, None), ("both_keys".into(), 64, None)]
    );
}

#[test]
fn unsupported_property_domains_cannot_silently_skip_assurance() {
    let root = project(
        "def identity(value: None) -> None !{}:\n    ensure true\n    return value\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    let inadequacy = report
        .inadequacies
        .iter()
        .find(|(function, _)| function == "identity")
        .expect("inadequate evidence present");
    assert!(
        inadequacy.1.contains("cannot generate inputs"),
        "{inadequacy:?}"
    );
    assert_eq!(report.status, "amber");
    assert!(!report.pass);
}

#[test]
fn unsupported_dictionary_key_domains_remain_amber() {
    let root = project(
        "def identity(values: dict[list[int], int]) -> dict[list[int], int] !{}:\n    ensure true\n    return values\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    let inadequacy = report
        .inadequacies
        .iter()
        .find(|(function, _)| function == "identity")
        .expect("inadequate evidence present");
    assert!(
        inadequacy.1.contains("unsupported dictionary key domain"),
        "{inadequacy:?}"
    );
    assert_eq!(report.status, "amber");
    assert!(!report.pass);
}

#[test]
fn generates_nested_invariant_checked_struct_inputs() {
    let root = project(
        "enum Kind:\n    alpha | beta\n\nstruct Point:\n    x: f64\n    y: f64\n    invariant -50.0 <= x <= 50.0\n    invariant -50.0 <= y <= 50.0\n\nstruct Incident:\n    id: str\n    kind: Kind\n    points: list[Point]\n    invariant len(id) > 0\n    invariant len(points) >= 1\n\ndef incident_id(incident: Incident) -> str !{}:\n    ensure result == incident.id\n    return incident.id\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(report.pass, "properties: {:?}", report.properties);
    assert_eq!(report.properties, vec![("incident_id".into(), 64, None)]);
}

#[test]
fn generated_struct_fields_satisfy_where_clauses() {
    let root = project(
        "struct Metric:\n    value: int where value >= 0\n\ndef inspect(metric: Metric) -> int !{}:\n    ensure result >= 0\n    return metric.value\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(report.pass, "properties: {:?}", report.properties);
    assert_eq!(report.properties, vec![("inspect".into(), 64, None)]);
}

#[test]
fn rejects_precondition_inputs_without_hiding_the_property() {
    let root = project(
        "def positive(x: int) -> int !{}:\n    require x > 0\n    ensure result > 0\n    return x\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(report.pass, "properties: {:?}", report.properties);
    assert_eq!(report.properties, vec![("positive".into(), 64, None)]);
}

#[test]
fn recursive_struct_input_domain_fails_closed() {
    let root = project(
        "struct Node:\n    value: int\n    next: Node\n\ndef inspect(node: Node) -> int !{}:\n    ensure true\n    return node.value\n\ndef main() -> None !{}:\n    pass\n",
    );
    let report = sema_runtime::run_assure(&root, "silver").unwrap();
    let inadequacy = &report.inadequacies[0];
    assert!(
        inadequacy.1.contains("recursive struct domain"),
        "{inadequacy:?}"
    );
    assert_eq!(report.status, "amber");
    assert!(!report.pass);
}

#[test]
fn whole_run_execution_budget_exhaustion_is_amber() {
    let root = project(
        "test \"first\":\n    ensure true\n\ntest \"second\":\n    ensure true\n\ndef main() -> None !{}:\n    pass\n",
    );
    fs::write(root.join("sema.toml"), "[assurance]\nmax_executions = 1\n").unwrap();

    let report = sema_runtime::run_assure(&root, "bronze").unwrap();

    assert_eq!(report.status, "amber");
    assert_eq!(report.budget.executions_used, 1);
    assert_eq!(report.budget.executions_max, 1);
    assert!(report.budget.exhausted);
    assert!(report
        .inadequacies
        .iter()
        .any(|(_, detail)| detail.contains("whole-assurance execution budget exhausted")));
    assert!(!report.pass);
}

#[test]
fn unexpected_test_control_flow_cannot_silently_pass() {
    let root =
        project("test \"returns early\":\n    return 1\n\ndef main() -> None !{}:\n    pass\n");
    let report = sema_runtime::run_assure(&root, "bronze").unwrap();
    assert_eq!(report.tests.len(), 1);
    assert!(!report.tests[0].1, "{:?}", report.tests);
    assert!(report.tests[0].2.contains("unexpected control flow"));
    assert!(!report.pass);
}

#[test]
fn self_referential_property_does_not_recurse() {
    // `ensure add(a,b) == add(b,a)` must not infinitely recurse (contract-depth
    // guard): contracts are checked only at the outermost call.
    let root = project(
        "def add(a: int, b: int) -> int !{}:\n    ensure add(a, b) == add(b, a)\n    return a + b\n\ntest \"add\":\n    check add(2, 3) == 5\n\ndef main() -> None !{}:\n    pass\n",
    );
    let r = sema_runtime::run_assure(&root, "silver").unwrap();
    assert!(r.pass, "tests {:?} props {:?}", r.tests, r.properties);
}

#[test]
fn mutation_testing_runs_at_gold() {
    let root = project(
        "def dbl(x: int) -> int !{}:\n    ensure dbl(x) == x + x\n    return x * 2\n\ntest \"dbl\":\n    check dbl(3) == 6\n\ndef main() -> None !{}:\n    pass\n",
    );
    let r = sema_runtime::run_assure(&root, "gold").unwrap();
    let (killed, total) = r.mutation.expect("mutation ran at gold");
    assert!(total > 0, "expected mutants");
    assert!(
        killed > 0,
        "expected some mutants killed ({killed}/{total})"
    );
}

#[test]
fn silver_accepts_provide_without_an_effect_row() {
    let root = project(
        "provide answer() -> int lifetime singleton:\n    return 42\n\ntest \"provider result\":\n    ensure answer() == 42\n\ndef main() -> None !{}:\n    pass\n",
    );
    assert!(sema_runtime::run_assure(&root, "silver").unwrap().pass);
}
