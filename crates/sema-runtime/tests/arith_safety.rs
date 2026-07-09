//! Arithmetic/collection safety (bug-fix pass, §5.40): operations that used to
//! silently wrap, return NaN/0, or panic now raise typed errors — Sema surfaces
//! errors, never hides them.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(body: &str) -> Result<String, String> {
    // Unique dir per body (tests run in parallel; length alone collides).
    let mut h = DefaultHasher::new();
    body.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("arith").join(format!("c{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), format!("def main() -> int !{{}}:\n    return {body}\n")).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn integer_overflow_raises_not_wraps() {
    assert!(run("9999999999 * 9999999999").unwrap_err().contains("OverflowError"));
    assert!(run("9223372036854775807 + 1").unwrap_err().contains("OverflowError"));
    assert!(run("2 ** 100").unwrap_err().contains("OverflowError"));
}

#[test]
fn division_forms_by_zero_raise() {
    assert!(run("5 / 0").unwrap_err().contains("DivisionByZero"));
    assert!(run("5 % 0").unwrap_err().contains("DivisionByZero"));
}

#[test]
fn shift_out_of_range_raises() {
    assert!(run("1 << 64").unwrap_err().contains("ValueError"));
}

#[test]
fn normal_arithmetic_still_works() {
    assert_eq!(run("2 ** 10").unwrap(), "1024");
    assert_eq!(run("17 % 5").unwrap(), "2");
    assert_eq!(run("1 << 10").unwrap(), "1024");
    assert_eq!(run("2 + 3 * 4").unwrap(), "14");
}

#[test]
fn math_domain_errors_raise_not_nan() {
    let cases = ["math.sqrt(-4.0)", "math.log(0.0)", "math.log(-1.0)", "math.exp(1000.0)"];
    for (i, expr) in cases.iter().enumerate() {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mathdom{i}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.sema"), format!("import math\ndef main() -> float !{{}}:\n    return {expr}\n")).unwrap();
        let err = sema_runtime::run_project(&root).map(|o| o.main_result.display()).unwrap_err();
        assert!(err.contains("ValueError"), "{expr} should raise, got {err}");
    }
    // Valid math still works.
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mathok");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), "import math\ndef main() -> float !{}:\n    return math.sqrt(16.0)\n").unwrap();
    assert_eq!(sema_runtime::run_project(&root).unwrap().main_result.display(), "4.0");
}

#[test]
fn len_of_unsized_type_raises() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("arith_len");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), "def main() -> int !{}:\n    return len(42)\n").unwrap();
    let err = sema_runtime::run_project(&root).map(|o| o.main_result.display()).unwrap_err();
    assert!(err.contains("TypeError"), "{err}");
}
