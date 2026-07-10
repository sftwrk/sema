//! The verification engine `sema assure` (§5.7): runs test blocks, fuzzes
//! ensure-properties (with counterexamples), and mutation-tests at gold.

use std::fs;
use std::path::PathBuf;

fn project(src: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("assure{}", src.len()));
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
        "provide answer() -> int lifetime singleton:\n    return 42\n\ndef main() -> None !{}:\n    pass\n",
    );
    assert!(sema_runtime::run_assure(&root, "silver").unwrap().pass);
}
