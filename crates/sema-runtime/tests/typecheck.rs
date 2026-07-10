//! Static type checking in `sema check` (§3.1): catches the errors it is certain
//! about (arity, struct fields, literal/return base mismatch) and leaves
//! uncertain/generative code alone.

use std::fs;
use std::path::PathBuf;

fn check(src: &str) -> Vec<String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("tc{}", src.len()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::check::check_project(&root)
        .unwrap()
        .into_iter()
        .filter(|d| d.severity == sema_runtime::check::Severity::Error)
        .map(|d| d.message)
        .collect()
}

#[test]
fn catches_wrong_arg_type() {
    let e = check("def add(a: int, b: int) -> int !{}:\n    return a + b\ndef main() -> None !{}:\n    x = add(1, \"two\")\n");
    assert!(
        e.iter()
            .any(|m| m.contains("argument 2 of `add` expects `int`, got `str`")),
        "{e:?}"
    );
}

#[test]
fn catches_arity() {
    let too_many = check(
        "def f(a: int) -> int !{}:\n    return a\ndef main() -> None !{}:\n    y = f(1, 2)\n",
    );
    assert!(
        too_many.iter().any(|m| m.contains("takes 1 argument")),
        "{too_many:?}"
    );
    let too_few = check(
        "def g(a: int, b: int) -> int !{}:\n    return a\ndef main() -> None !{}:\n    z = g(1)\n",
    );
    assert!(
        too_few
            .iter()
            .any(|m| m.contains("needs 2 required argument")),
        "{too_few:?}"
    );
}

#[test]
fn catches_unknown_struct_field_and_return_mismatch() {
    let field = check("struct P:\n    x: int\ndef main() -> None !{}:\n    p = P(x=1, z=9)\n");
    assert!(
        field
            .iter()
            .any(|m| m.contains("struct `P` has no field `z`")),
        "{field:?}"
    );
    let ret = check("def name() -> str !{}:\n    return 42\ndef main() -> None !{}:\n    pass\n");
    assert!(
        ret.iter().any(|m| m.contains("return type is `str`")),
        "{ret:?}"
    );
}

#[test]
fn accepts_valid_and_uncertain_code() {
    // Valid typed code, numeric int/float interop, and untyped params: no errors.
    let ok = check(
        "def add(a: int, b: float) -> float !{}:\n    return a + b\ndef flex(x) -> int !{}:\n    return 1\ndef main() -> None !{}:\n    r = add(1, 2)\n    s = flex(\"anything\")\n",
    );
    assert!(ok.is_empty(), "expected no errors, got {ok:?}");
}
