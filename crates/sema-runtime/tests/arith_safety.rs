//! Arithmetic/collection safety (§5.40): public ints promote past i64 while
//! unbounded work, invalid domains, and division by zero still fail loudly.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(body: &str) -> Result<String, String> {
    run_typed_with_vm(body, "int", false)
}

fn run_with_vm(body: &str, vm: bool) -> Result<String, String> {
    run_typed_with_vm(body, "int", vm)
}

fn run_typed(body: &str, return_type: &str) -> Result<String, String> {
    run_typed_with_vm(body, return_type, false)
}

fn run_typed_with_vm(body: &str, return_type: &str, vm: bool) -> Result<String, String> {
    let source = format!("def main() -> {return_type} !{{}}:\n    return {body}\n");
    // Unique per process and source so concurrent Cargo invocations cannot share fixtures.
    let mut h = DefaultHasher::new();
    source.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("arith")
        .join(format!("p{}-c{:x}", std::process::id(), h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|o| o.main_result.display())
}

#[test]
fn integers_promote_past_i64_until_the_resource_ceiling() {
    assert_eq!(
        run("9999999999 * 9999999999").unwrap(),
        "99999999980000000001"
    );
    assert_eq!(
        run("9223372036854775807 + 1").unwrap(),
        "9223372036854775808"
    );
    for vm in [false, true] {
        assert_eq!(
            run_with_vm("-(-9223372036854775807 - 1)", vm).unwrap(),
            "9223372036854775808"
        );
    }
    assert_eq!(run("2 ** 100").unwrap(), "1267650600228229401496703205376");
    assert!(run("2 ** 20000").unwrap_err().contains("ResourceLimit"));
}

#[test]
fn division_forms_by_zero_raise() {
    assert!(run("5 / 0").unwrap_err().contains("DivisionByZero"));
    assert!(run("5 // 0").unwrap_err().contains("DivisionByZero"));
    assert!(run("5 % 0").unwrap_err().contains("DivisionByZero"));
}

#[test]
fn true_division_uses_the_exact_bigint_ratio_before_rounding() {
    assert_eq!(
        run_typed("(10 ** 400) / (10 ** 400)", "float").unwrap(),
        "1.0"
    );
    assert_eq!(
        run_typed("(10 ** 401) / (10 ** 400)", "float").unwrap(),
        "10.0"
    );
    assert_eq!(run_typed("1 / (10 ** 400)", "float").unwrap(), "0.0");
    assert!(run_typed("(10 ** 400) / 1", "float")
        .unwrap_err()
        .contains("OverflowError"));
    assert!(run_typed("(10 ** 400) / 1.0", "float")
        .unwrap_err()
        .contains("OverflowError"));
    assert!(run_typed("1.0 / (10 ** 400)", "float")
        .unwrap_err()
        .contains("OverflowError"));
}

#[test]
fn exponentiation_never_leaks_non_finite_real_results() {
    for vm in [false, true] {
        assert!(run_with_vm("0 ** -1", vm)
            .unwrap_err()
            .contains("DivisionByZero"));
        assert!(run_with_vm("(-2.0) ** 0.5", vm)
            .unwrap_err()
            .contains("DomainError"));
        assert!(run_with_vm("1e308 ** 2.0", vm)
            .unwrap_err()
            .contains("OverflowError"));
        assert!(run_with_vm("(10 ** 400) ** -1", vm)
            .unwrap_err()
            .contains("OverflowError"));
    }
}

#[test]
fn minimum_integer_modulo_negative_one_is_zero_without_panicking() {
    assert_eq!(
        run("-9223372036854775807 - 1 % -1").unwrap(),
        "-9223372036854775807"
    );
    assert_eq!(run("(-9223372036854775807 - 1) % -1").unwrap(), "0");
    assert_eq!(
        run("(-9223372036854775807 - 1) // -1").unwrap(),
        "9223372036854775808"
    );
}

#[test]
fn arbitrary_shifts_work_but_invalid_or_unbounded_shifts_fail() {
    assert_eq!(run("1 << 64").unwrap(), "18446744073709551616");
    assert!(run("1 << -1").unwrap_err().contains("ValueError"));
    assert!(run("1 << 20000").unwrap_err().contains("ResourceLimit"));
    assert_eq!(run("0 << 9223372036854775808").unwrap(), "0");
    assert_eq!(run("1 >> 9223372036854775808").unwrap(), "0");
    assert_eq!(run("-1 >> 9223372036854775808").unwrap(), "-1");
}

#[test]
fn normal_arithmetic_still_works() {
    assert_eq!(run("2 ** 10").unwrap(), "1024");
    assert_eq!(run("17 % 5").unwrap(), "2");
    assert_eq!(run("7 // 3").unwrap(), "2");
    assert_eq!(run("-7 // 3").unwrap(), "-3");
    assert_eq!(run("7 // -3").unwrap(), "-3");
    assert_eq!(run("-7 // -3").unwrap(), "2");
    assert_eq!(run("1 << 10").unwrap(), "1024");
    assert_eq!(run("2 + 3 * 4").unwrap(), "14");
    assert_eq!(run("0 ** 0").unwrap(), "1");
}

#[test]
fn aliases_fixed_width_narrowing_and_numeric_hashes_are_coherent() {
    assert!(run("true")
        .unwrap_err()
        .contains("expected exact integral int"));
    assert_eq!(
        run("ZZ(9223372036854775808) + Int(1)").unwrap(),
        "9223372036854775809"
    );
    assert_eq!(
        run("i64(9223372036854775808)").unwrap(),
        "-9223372036854775808"
    );
    assert_eq!(run("u64(-1)").unwrap(), "18446744073709551615");
    assert_eq!(run_typed("hash(1) == hash(1.0)", "bool").unwrap(), "true");
    assert_eq!(
        run("sum([9223372036854775808, 2])").unwrap(),
        "9223372036854775810"
    );
    assert_eq!(
        run("sorted([9223372036854775809, 9223372036854775808])[0]").unwrap(),
        "9223372036854775808"
    );
    assert_eq!(
        run("abs(-9223372036854775809)").unwrap(),
        "9223372036854775809"
    );
    assert_eq!(
        run_typed("\"x\" * -9223372036854775809", "str").unwrap(),
        ""
    );
    assert!(run_typed("\"x\" * 9223372036854775808", "str")
        .unwrap_err()
        .contains("ResourceLimit"));
}

#[test]
fn large_integer_equality_and_order_never_round_through_f64() {
    for vm in [false, true] {
        assert_eq!(
            run_typed_with_vm("9007199254740993 == 9007199254740992.0", "bool", vm).unwrap(),
            "false"
        );
        assert_eq!(
            run_typed_with_vm("9007199254740993 > 9007199254740992", "bool", vm).unwrap(),
            "true"
        );
        assert_eq!(
            run_typed_with_vm("9223372036854775807 == 9223372036854775808.0", "bool", vm).unwrap(),
            "false"
        );
        assert_eq!(
            run_typed_with_vm(
                "(-9223372036854775807 - 1) == -9223372036854775808.0",
                "bool",
                vm,
            )
            .unwrap(),
            "true"
        );
        assert_eq!(
            run_typed_with_vm("9007199254740992.0 in [9007199254740993]", "bool", vm).unwrap(),
            "false"
        );
    }
}

#[test]
fn floor_division_and_modulo_obey_python_identity() {
    for (a, b) in [(-7, 3), (7, -3), (-7, -3), (7, 3)] {
        let expr = format!("({a} // {b}) * {b} + ({a} % {b})");
        assert_eq!(
            run(&expr).unwrap(),
            a.to_string(),
            "a = (a // b) * b + a % b"
        );
    }
}

#[test]
fn math_domain_errors_raise_not_nan() {
    let cases = [
        "math.sqrt(-4.0)",
        "math.log(0.0)",
        "math.log(-1.0)",
        "math.exp(1000.0)",
    ];
    for (i, expr) in cases.iter().enumerate() {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mathdom{i}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            format!("import math\ndef main() -> float !{{}}:\n    return {expr}\n"),
        )
        .unwrap();
        let err = sema_runtime::run_project(&root)
            .map(|o| o.main_result.display())
            .unwrap_err();
        assert!(
            err.contains("DomainError"),
            "{expr} should raise, got {err}"
        );
    }
    // Valid math still works.
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mathok");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "import math\ndef main() -> float !{}:\n    return math.sqrt(16.0)\n",
    )
    .unwrap();
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "4.0"
    );
}

#[test]
fn len_of_unsized_type_raises() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("arith_len");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> int !{}:\n    return len(42)\n",
    )
    .unwrap();
    let err = sema_runtime::run_project(&root)
        .map(|o| o.main_result.display())
        .unwrap_err();
    assert!(err.contains("TypeError"), "{err}");
}
