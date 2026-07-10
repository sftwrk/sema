//! §3.9 trait objects (open-world / dynamic dispatch), the `is` type/conformance
//! test, and the Python-literal fix-it (`True`/`False`/`null`). The tree-walking
//! interpreter dispatches by runtime type, so a heterogeneous `list[Trait]` of
//! different concrete types resolves each call dynamically.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use sema_runtime::check::{check_project, Diagnostic, Severity};

fn run(src: &str) -> Result<String, String> {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("traitobj")
        .join(format!("r{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

fn check(src: &str) -> Vec<Diagnostic> {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("traitobj-chk")
        .join(format!("c{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    check_project(&root).expect("check runs")
}

fn errors(d: &[Diagnostic]) -> Vec<&str> {
    d.iter()
        .filter(|x| x.severity == Severity::Error)
        .map(|x| x.message.as_str())
        .collect()
}

const SHAPES: &str = "\
trait Eq:
    def eq(self, other: Self) -> bool
trait Shape (Eq):
    def area(self) -> int
    def eq(self, other: Self) -> bool:
        return self.area() == other.area()
struct Sq (Shape):
    s: int
    def area(self) -> int:
        return self.s * self.s
struct Circle (Shape):
    r: int
    def area(self) -> int:
        return 3 * self.r * self.r
";

#[test]
fn heterogeneous_collection_dispatches_dynamically() {
    // One `list[Shape]`, two different concrete types, dispatched by runtime type.
    let src = format!(
        "{SHAPES}\ndef total(xs: list[Shape]) -> int !{{}}:\n    mut s = 0\n    for x in xs:\n        s = s + x.area()\n    return s\ndef main() -> int !{{}}:\n    return total([Sq(s=3), Circle(r=2), Sq(s=1)])\n"
    );
    // 9 + 12 + 1 = 22
    assert_eq!(run(&src).unwrap(), "22");
}

#[test]
fn is_tests_concrete_type() {
    let src = format!("{SHAPES}\ndef main() -> bool !{{}}:\n    return Sq(s=1) is Sq\n");
    assert_eq!(run(&src).unwrap(), "true");
    let src = format!("{SHAPES}\ndef main() -> bool !{{}}:\n    return Sq(s=1) is Circle\n");
    assert_eq!(run(&src).unwrap(), "false");
}

#[test]
fn is_tests_trait_conformance_and_supertrait() {
    // Directly-conformed trait and an inherited supertrait both answer true.
    let src = format!("{SHAPES}\ndef main() -> bool !{{}}:\n    return Sq(s=1) is Shape\n");
    assert_eq!(run(&src).unwrap(), "true", "conforms to Shape");
    let src = format!("{SHAPES}\ndef main() -> bool !{{}}:\n    return Sq(s=1) is Eq\n");
    assert_eq!(run(&src).unwrap(), "true", "conforms to supertrait Eq");
}

#[test]
fn is_not_negates() {
    let src = format!("{SHAPES}\ndef main() -> bool !{{}}:\n    return Sq(s=1) is not Circle\n");
    assert_eq!(run(&src).unwrap(), "true");
}

#[test]
fn is_on_primitives_and_nonconformer() {
    assert_eq!(
        run("def main() -> bool !{}:\n    return 3 is int\n").unwrap(),
        "true"
    );
    assert_eq!(
        run("def main() -> bool !{}:\n    return 3 is str\n").unwrap(),
        "false"
    );
}

#[test]
fn is_narrows_in_open_world_loop() {
    // The visitor/strategy shape: dispatch dynamically, ask the concrete type.
    let src = format!(
        "{SHAPES}\ndef squares(xs: list[Shape]) -> int !{{}}:\n    mut n = 0\n    for x in xs:\n        n = n + (1 if x is Sq else 0)\n    return n\ndef main() -> int !{{}}:\n    return squares([Sq(s=1), Circle(r=1), Sq(s=2)])\n"
    );
    assert_eq!(run(&src).unwrap(), "2");
}

// ---- Python-literal fix-it (the boolean gotcha) -----------------------------

#[test]
fn capitalized_boolean_errors_with_fixit_at_runtime() {
    let err = run("def main() -> bool !{}:\n    return True\n").unwrap_err();
    assert!(err.contains("lowercase"), "got: {err}");
    assert!(err.contains("`true`"), "suggests the fix: {err}");
}

#[test]
fn capitalized_boolean_flagged_by_check() {
    let diags = check("def main() -> bool !{}:\n    return False\n");
    let errs = errors(&diags);
    assert!(
        errs.iter()
            .any(|e| e.contains("lowercase") && e.contains("`false`")),
        "got: {errs:?}"
    );
}

#[test]
fn null_suggests_none() {
    let err = run("def main() -> None:\n    x = null\n    print(x)\n").unwrap_err();
    assert!(err.contains("None"), "got: {err}");
}

#[test]
fn lowercase_booleans_are_fine() {
    assert_eq!(
        run("def main() -> bool !{}:\n    return true\n").unwrap(),
        "true"
    );
    assert_eq!(
        run("def main() -> bool !{}:\n    return false\n").unwrap(),
        "false"
    );
}
