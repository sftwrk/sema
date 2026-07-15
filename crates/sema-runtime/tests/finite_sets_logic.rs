//! Bounded FiniteSet / reason-carrying three-valued logic release slice.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sema_runtime::{run_project_vm, TruthValue, Value};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("finite-sets-logic")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run(source: &str, vm: bool) -> Result<Value, String> {
    run_project_vm(&project(source), vm).map(|outcome| outcome.main_result)
}

fn expression(expression: &str, vm: bool) -> Result<Value, String> {
    run(
        &format!("import math\n\ndef main() -> any !{{}}:\n    return {expression}\n"),
        vm,
    )
}

fn values(value: &Value) -> Vec<Value> {
    match value {
        Value::List(values) => values.borrow().clone(),
        Value::FiniteSet(values) => values.values().cloned().collect(),
        other => panic!("expected collection, got {}", other.type_name()),
    }
}

#[test]
fn exact_set_algebra_unicode_aliases_and_truth_are_tree_vm_identical() {
    let source = r#"def classify(x) -> any !{}:
    if x == 2:
        return Truth.unknown("x=2 is undecided")
    return x > 0

def main() -> any !{}:
    a = {3, 1, 2, 2}
    b = {2, 4}
    return [
        a == {1, 2, 3},
        2 in a,
        2 ∈ a,
        9 ∉ a,
        a ⊆ (a ∪ b),
        {1} ⊂ a,
        (a ∪ b) ⊇ a,
        subset(a, a ∪ b),
        proper_subset({1}, a),
        superset(a ∪ b, a),
        (a ∪ b) == union(a, b),
        (a ∩ b) == intersection(a, b),
        (a ∖ b) == set_difference(a, b),
        (a △ b) == symmetric_difference(a, b),
        cartesian_product({1, 2}, {3}) == {(1, 3), (2, 3)},
        power_set({1, 2}) == {FiniteSet(), {1}, {2}, {1, 2}},
        indexed_union([{1}, {2}]) == {1, 2},
        indexed_intersection([{1, 2}, {2, 3}]) == {2},
        indicator({1, 2}, 2) == 1,
        {1} != {2},
        Truth.true != Truth.false,
        logical_not(Truth.unknown("left")),
        logical_or(false, true),
        logical_xor(false, true),
        implies(true, true),
        iff(true, true),
        logical_and(Truth.unknown("left"), false),
        Truth.unknown("left") ∧ true,
        Truth.unknown("left") ∨ true,
        Truth.unknown("left") ⇒ false,
        Truth.unknown("left") ⇔ Truth.unknown("left"),
        forall(a, classify),
        exists(a, classify),
        exists_unique({2}, classify),
    ]
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree.display(), vm.display());
    let output = values(&tree);
    assert!(output[..21]
        .iter()
        .all(|value| value.eq_val(&Value::Bool(true))));
    assert!(
        matches!(output[21], Value::Truth(TruthValue::Unknown(ref reason)) if &**reason == "left")
    );
    assert!(output[22..26]
        .iter()
        .all(|value| value.eq_val(&Value::Truth(TruthValue::True))));
    assert!(matches!(output[26], Value::Truth(TruthValue::False)));
    assert!(
        matches!(output[27], Value::Truth(TruthValue::Unknown(ref reason)) if &**reason == "left")
    );
    assert!(matches!(output[28], Value::Truth(TruthValue::True)));
    assert!(
        matches!(output[29], Value::Truth(TruthValue::Unknown(ref reason)) if &**reason == "left")
    );
    assert!(
        matches!(output[30], Value::Truth(TruthValue::Unknown(ref reason)) if &**reason == "left")
    );
    assert!(
        matches!(output[31], Value::Truth(TruthValue::Unknown(ref reason)) if &**reason == "x=2 is undecided")
    );
    assert!(matches!(output[32], Value::Truth(TruthValue::True)));
    assert!(
        matches!(output[33], Value::Truth(TruthValue::Unknown(ref reason)) if &**reason == "x=2 is undecided")
    );
}

#[test]
fn indexed_quantified_and_keyword_logic_spellings_cross_both_engines() {
    let source = r#"equation spellings() -> any:
    return [
        (⋃_{s ∈ {1, 2}} {s}) = {1, 2},
        (⋂_{s ∈ {{1, 2}, {2, 3}}} s) = {2},
        not false,
        true and true,
        false or true,
        true xor false,
        ∀ x ∈ 0..3 : x >= 0,
        ∃ x ∈ 0..3 : x = 2,
        ∃! x ∈ 0..3 : x = 2,
        1 = 1,
        1 ≠ 2,
        1 <= 1,
        1 ≤ 1,
        2 > 1,
        2 >= 2,
        2 ≥ 2,
        min(3, 1, 2) = 1,
        max(3, 1, 2) = 3,
    ]

def main() -> any !{}:
    return spellings()
"#;
    let tree = run(source, false).unwrap();
    let vm = run(source, true).unwrap();
    assert_eq!(tree.display(), vm.display());
    for value in values(&tree) {
        assert!(
            value.eq_val(&Value::Bool(true)) || value.eq_val(&Value::Truth(TruthValue::True)),
            "{}",
            value.display()
        );
    }
}

#[test]
fn coercions_nonfinite_unknown_and_resource_failures_are_typed() {
    for vm in [false, true] {
        for (source_expression, expected) in [
            ("1 in 1", "right operand of 'in' is not a container"),
            ("union([1], {1})", "expects FiniteSet, got list"),
            ("subset(1, {1})", "expects FiniteSet, got int"),
            (
                "FiniteSet([1])",
                "unhashable finite-set element of type 'list'",
            ),
            ("FiniteSet(math.inf)", "finite-set elements must be finite"),
            ("FiniteSet(math.nan)", "finite-set elements must be finite"),
            ("FiniteSet((math.inf,))", "nested NaN and infinity"),
            ("union({1}, {1.0})", "equal int and float representations"),
            ("union({1.0}, {1})", "equal float and int representations"),
            (
                "intersection({1}, {1.0})",
                "equal int and float representations",
            ),
            (
                "intersection({1.0}, {1})",
                "equal float and int representations",
            ),
            (
                "{x for x in [1, 1.0]}",
                "mathematically equal but use different representations",
            ),
            ("{x for x in range(4097)}", "4096-element"),
            ("indexed_intersection([])", "UnknownUniverse"),
            (
                "power_set(FiniteSet(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12))",
                "at most 12",
            ),
            (
                "cartesian_product(set(range(65)), set(range(65)))",
                "4096-element",
            ),
            ("bool(Truth.unknown(\"reason\"))", "no implicit bool value"),
            ("FiniteSet(x=1)", "does not accept keyword arguments"),
            ("FiniteSet(1) \\ FiniteSet(2)", "unexpected character"),
        ] {
            let error = expression(source_expression, vm).unwrap_err();
            assert!(error.contains(expected), "{source_expression}: {error}");
        }
    }
    let oversized_reason = format!("Truth.unknown({:?})", "x".repeat(257));
    assert!(expression(&oversized_reason, false)
        .unwrap_err()
        .contains("256-byte limit"));
    for vm in [false, true] {
        let error = run(
            "def main() -> any !{}:\n    constructor = FiniteSet\n    return constructor(x=1)\n",
            vm,
        )
        .unwrap_err();
        assert!(
            error.contains("does not accept keyword arguments"),
            "{error}"
        );
        let source = r#"def keep_set(value: set[int]) -> FiniteSet !{}:
    return value

def keep_truth(value: Truth) -> Truth !{}:
    return value

def main() -> any !{}:
    return [keep_set({1, 2}) == {1, 2}, keep_truth(Truth.unknown("typed"))]
"#;
        let output = values(&run(source, vm).unwrap());
        assert!(output[0].eq_val(&Value::Bool(true)));
        assert_eq!(output[1].display(), "Truth.unknown(\"typed\")");
        for (argument, expected) in [
            ("[1, 2]", "expected set, got list"),
            ("true", "expected Truth, got bool"),
        ] {
            let source = format!(
                "def accept(value: {}) -> any !{{}}:\n    return value\n\ndef main() -> any !{{}}:\n    return accept({argument})\n",
                if argument == "true" { "Truth" } else { "set[int]" }
            );
            let error = run(&source, vm).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }
    let retained = (0..4_096)
        .map(|index| {
            Value::tuple(vec![Value::str(format!(
                "{index:04}-{}",
                "x".repeat(2_044)
            ))])
        })
        .collect();
    let error = match Value::finite_set(retained) {
        Err(error) => error,
        Ok(_) => panic!("oversized retained finite set unexpectedly succeeded"),
    };
    assert!(
        error.message.contains("retained limit"),
        "{}",
        error.message
    );
}

#[test]
fn boundary_idempotence_spread_chains_and_unknown_reasons_are_canonical() {
    let full = Value::finite_set((0..4_096).map(Value::Int).collect()).unwrap();
    let Value::FiniteSet(full) = full else {
        unreachable!()
    };
    assert_eq!(full.union(&full).unwrap().len(), 4_096);
    let left = sema_runtime::FiniteSetVal::new((0..2_049).map(Value::Int).collect()).unwrap();
    let right = sema_runtime::FiniteSetVal::new((2_049..4_097).map(Value::Int).collect()).unwrap();
    let error = match left.union(&right) {
        Err(error) => error,
        Ok(_) => panic!("4097-element union unexpectedly succeeded"),
    };
    assert!(error.message.contains("4096-element"));

    let output = values(&run(
        "def main() -> any !{}:\n    a = {1}\n    b = {1, 2}\n    c = {1, 2, 3}\n    return [{... [3, 1, 3]} == {1, 3}, 9 not in a ∪ b, a ⊂ b ⊆ c, ¬Truth.unknown(\"fallback\")]\n",
        false,
    ).unwrap());
    assert!(output[..3]
        .iter()
        .all(|value| value.eq_val(&Value::Bool(true))));
    assert_eq!(output[3].display(), "Truth.unknown(\"fallback\")");

    let source = r#"def unknown_for(x) -> any !{}:
    if x == 1:
        return Truth.unknown("z")
    if x == 2:
        return Truth.unknown("a")
    return Truth.unknown("b")

def main() -> any !{}:
    z = Truth.unknown("z")
    a = Truth.unknown("a")
    b = Truth.unknown("b")
    left = logical_and(logical_and(z, a), b)
    right = logical_and(z, logical_and(b, a))
    swapped = logical_and(b, logical_and(a, z))
    ors = logical_or(logical_or(z, a), b)
    ors_swapped = logical_or(b, logical_or(a, z))
    xors = logical_xor(logical_xor(z, a), b)
    xors_swapped = logical_xor(b, logical_xor(a, z))
    iffs = iff(iff(z, a), b)
    iffs_swapped = iff(b, iff(a, z))
    return [
        left == right,
        right == swapped,
        ors == ors_swapped,
        xors == xors_swapped,
        iffs == iffs_swapped,
        left,
        ors,
        xors,
        iffs,
        forall({3, 1, 2}, unknown_for),
    ]
"#;
    for vm in [false, true] {
        let output = values(&run(source, vm).unwrap());
        assert!(output[0].eq_val(&Value::Bool(true)));
        assert!(output[1].eq_val(&Value::Bool(true)));
        assert!(output[2].eq_val(&Value::Bool(true)));
        assert!(output[3].eq_val(&Value::Bool(true)));
        assert!(output[4].eq_val(&Value::Bool(true)));
        for value in &output[5..] {
            assert_eq!(value.display(), "Truth.unknown(\"a | b | z\")");
        }
    }
}

#[test]
fn equation_sets_are_explicit_and_unknown_is_not_false() {
    let source = r#"equation combine() -> any:
    return {1, 2} ∪ {2, 3}

equation decide(value: Truth) -> Truth:
    return value ∧ true

def main() -> any !{}:
    return [combine(), decide(Truth.unknown("equation input"))]
"#;
    for vm in [false, true] {
        let output = values(&run(source, vm).unwrap());
        assert_eq!(output[0].display(), "FiniteSet({1, 2, 3})");
        assert!(
            matches!(output[1], Value::Truth(TruthValue::Unknown(ref reason)) if &**reason == "equation input")
        );
    }

    let error = run(
        "equation bad() -> any:\n    return 1 ∈ [1, 2]\n\ndef main() -> any !{}:\n    return bad()\n",
        false,
    )
    .unwrap_err();
    assert!(error.contains("expected FiniteSet, got list"), "{error}");

    let source = "equation mixed(left: any, right: any) -> any:\n    return {left, right}\n\ndef main() -> any !{}:\n    return mixed(1, 1.0)\n";
    for vm in [false, true] {
        let error = run(source, vm).unwrap_err();
        assert!(error.contains("canonical representation"), "{error}");
    }

    for (body, expected) in [("⋃_{i ∈ 0..4097} {i}", "4096-set limit")] {
        let source = format!(
            "equation bad() -> any:\n    return {body}\n\ndef main() -> any !{{}}:\n    return bad()\n"
        );
        for vm in [false, true] {
            let error = match run(&source, vm) {
                Err(error) => error,
                Ok(value) => panic!("{body} unexpectedly succeeded as {}", value.display()),
            };
            assert!(error.contains(expected), "{body}: {error}");
        }
    }
    let wide = (0..1_024)
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let source = format!(
        "equation expensive(family: any) -> any:\n    return ⋃_{{s ∈ family}} s\n\ndef main() -> any !{{}}:\n    values = {{{wide}}}\n    return expensive([values, values])\n"
    );
    let error = run(&source, false).unwrap_err();
    assert!(error.contains("comparison work limit"), "{error}");

    let left = (0..2_049)
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let right = (2_049..4_097)
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let source = format!(
        "equation too_wide() -> any:\n    return {{{left}}} ∪ {{{right}}}\n\ndef main() -> any !{{}}:\n    return too_wide()\n"
    );
    let error = run(&source, false).unwrap_err();
    assert!(error.contains("4096-element limit"), "{error}");
}

fn python() -> OsString {
    std::env::var_os("SEMA_PYTHON").unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.venv/bin/python3")
            .into_os_string()
    })
}

#[test]
fn seeded_python_sympy_and_pytorch_oracle_matches_both_engines() {
    const CASES: usize = 128;
    const ORACLE: &str = r#"import sympy, torch, sys
assert sympy.__version__ == "1.14.0", sympy.__version__
assert torch.__version__.split('+', 1)[0] == "2.12.1", torch.__version__
print(f"VERSIONS|{sympy.__version__}|{torch.__version__}")
for line in sys.stdin:
    left, right = (set(map(int, field.split(','))) if field else set() for field in line.strip().split('|'))
    a, b = sympy.FiniteSet(*left), sympy.FiniteSet(*right)
    assert set(a.union(b)) == left | right
    assert set(a.intersect(b)) == left & right
    assert set(a - b) == left - right
    print(';'.join(','.join(map(str, sorted(values))) for values in (left | right, left & right, left - right, left ^ right)))
states = [(False, False), (False, True), (True, False), (True, True)]
for left, right in states:
    a, b = torch.tensor(left), torch.tensor(right)
    print(f"T|{int(torch.logical_and(a,b))}|{int(torch.logical_or(a,b))}|{int(torch.logical_xor(a,b))}")
"#;
    let mut state = 0x5e7_f1a17_2026_0711_u64;
    let mut sets = Vec::new();
    for _ in 0..CASES {
        let mut next_set = || {
            let mut output = Vec::new();
            for value in -8..=8 {
                state ^= state >> 12;
                state ^= state << 25;
                state ^= state >> 27;
                if state.wrapping_mul(0x2545_f491_4f6c_dd1d) & 3 == 0 {
                    output.push(value);
                }
            }
            output
        };
        sets.push((next_set(), next_set()));
    }
    let mut child = Command::new(python())
        .arg("-c")
        .arg(ORACLE)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("missing pinned Python/SymPy/PyTorch oracle");
    {
        let mut input = child.stdin.take().unwrap();
        for (left, right) in &sets {
            writeln!(
                input,
                "{}|{}",
                left.iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
                right
                    .iter()
                    .map(i32::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )
            .unwrap();
        }
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            let _ = child.wait();
            panic!("Python/SymPy/PyTorch finite-logic oracle exceeded 20 seconds");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let oracle = String::from_utf8(output.stdout).unwrap();
    let mut lines = oracle.lines();
    let versions = lines.next().unwrap().split('|').collect::<Vec<_>>();
    assert_eq!(versions[..2], ["VERSIONS", "1.14.0"]);
    assert_eq!(versions[2].split('+').next(), Some("2.12.1"));
    let expected = lines.by_ref().take(CASES).collect::<Vec<_>>();
    let pytorch_expected = lines.collect::<Vec<_>>();
    assert_eq!(pytorch_expected.len(), 4);

    let set_source = |values: &[i32]| {
        if values.is_empty() {
            return "FiniteSet()".to_string();
        }
        format!(
            "{{{}}}",
            values
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let mut expressions = Vec::new();
    for (left, right) in &sets {
        let left = set_source(left);
        let right = set_source(right);
        expressions.push(format!("[union({left}, {right}), intersection({left}, {right}), set_difference({left}, {right}), symmetric_difference({left}, {right})]"));
    }
    let source = format!(
        "def main() -> any !{{}}:\n    return [{}]\n",
        expressions.join(",\n        ")
    );
    for vm in [false, true] {
        let actual = values(&run(&source, vm).unwrap());
        for (case, expected) in actual.iter().zip(&expected) {
            let rendered = values(case)
                .iter()
                .map(|set| {
                    values(set)
                        .iter()
                        .map(Value::display)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .collect::<Vec<_>>()
                .join(";");
            assert_eq!(&rendered, expected);
        }
        let truth = values(
            &expression(
                "[[logical_and(false, false), logical_or(false, false), logical_xor(false, false)], [logical_and(false, true), logical_or(false, true), logical_xor(false, true)], [logical_and(true, false), logical_or(true, false), logical_xor(true, false)], [logical_and(true, true), logical_or(true, true), logical_xor(true, true)]]",
                vm,
            )
            .unwrap(),
        );
        for (actual, expected) in truth.iter().zip(&pytorch_expected) {
            let bits = values(actual)
                .iter()
                .map(|value| match value {
                    Value::Truth(TruthValue::False) => "0",
                    Value::Truth(TruthValue::True) => "1",
                    other => panic!(
                        "PyTorch bool oracle produced unexpected {}",
                        other.display()
                    ),
                })
                .collect::<Vec<_>>()
                .join("|");
            assert_eq!(format!("T|{bits}"), *expected);
        }
    }
}
