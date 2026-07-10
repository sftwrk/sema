//! §3.9 static conformance at trait-object slots and bounded-generic call sites
//! (the `typecheck` evolution). `sema check` flags an evident concrete type that
//! definitively does not conform to a trait slot — in a `list[Trait]`/`Trait`
//! parameter, a trait-typed binding, a trait return, or a `[T: Trait]` argument —
//! while never false-positing on conforming types or unknowable expressions.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use sema_runtime::check::{check_project, Diagnostic, Severity};

fn check(src: &str) -> Vec<Diagnostic> {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("tcconf")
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

const BASE: &str = "\
trait Shape:
    def area(self) -> int
struct Sq (Shape):
    s: int
    def area(self) -> int:
        return self.s * self.s
struct Blob:
    n: int
";

#[test]
fn nonconforming_element_in_trait_list_param_errors() {
    let src = format!(
        "{BASE}\ndef total(xs: list[Shape]) -> int !{{}}:\n    return 0\ndef main() -> None:\n    print(total([Sq(s=1), Blob(n=2)]))\n"
    );
    let d = check(&src);
    let errs = errors(&d);
    assert_eq!(errs.len(), 1, "exactly the Blob element, got {errs:?}");
    assert!(
        errs[0].contains("`Blob` does not conform to trait `Shape`"),
        "{errs:?}"
    );
    assert!(
        errs[0].contains("total"),
        "names the parameter site: {errs:?}"
    );
}

#[test]
fn conforming_elements_are_clean() {
    let src = format!(
        "{BASE}\ndef total(xs: list[Shape]) -> int !{{}}:\n    return 0\ndef main() -> None:\n    print(total([Sq(s=1), Sq(s=2)]))\n"
    );
    let d = check(&src);
    assert!(errors(&d).is_empty(), "all Sq conform: {:?}", errors(&d));
}

#[test]
fn trait_typed_binding_nonconform_errors() {
    let src = format!("{BASE}\ndef main() -> None:\n    x: Shape = Blob(n=1)\n    print(x)\n");
    let d = check(&src);
    let errs = errors(&d);
    assert!(
        errs.iter().any(
            |e| e.contains("`Blob` does not conform to trait `Shape`") && e.contains("binding")
        ),
        "{errs:?}"
    );
}

#[test]
fn trait_return_nonconform_errors() {
    let src = format!("{BASE}\ndef make() -> Shape !{{}}:\n    return Blob(n=1)\ndef main() -> None:\n    print(make())\n");
    let d = check(&src);
    let errs = errors(&d);
    assert!(errs.iter().any(|e| e.contains("`Blob` does not conform to trait `Shape`") && e.contains("return")), "{errs:?}");
}

#[test]
fn bounded_generic_call_nonconform_errors() {
    let src = format!(
        "{BASE}\ndef pick[T: Shape](a: T) -> T !{{}}:\n    return a\ndef main() -> None:\n    print(pick(Blob(n=1)))\n"
    );
    let d = check(&src);
    let errs = errors(&d);
    assert!(
        errs.iter()
            .any(|e| e.contains("`Blob` does not conform to trait `Shape`") && e.contains("pick")),
        "{errs:?}"
    );
}

#[test]
fn bounded_generic_call_conforming_is_clean() {
    let src = format!(
        "{BASE}\ndef pick[T: Shape](a: T) -> T !{{}}:\n    return a\ndef main() -> None:\n    print(pick(Sq(s=3)).area())\n"
    );
    let d = check(&src);
    assert!(
        errors(&d).is_empty(),
        "Sq conforms to Shape: {:?}",
        errors(&d)
    );
}

#[test]
fn supertrait_conformance_satisfies_slot() {
    // A type conforming to Ord (which has supertrait Eq) fills an `Eq` slot.
    let src = "\
trait Eq:
    def eq(self, other: Self) -> bool
trait Ord (Eq):
    def compare(self, other: Self) -> int
    def eq(self, other: Self) -> bool:
        return self.compare(other) == 0
struct Ver (Ord):
    v: int
    def compare(self, other: Ver) -> int:
        return self.v - other.v
def needs_eq(x: Eq) -> bool !{}:
    return x.eq(x)
def main() -> None:
    print(needs_eq(Ver(v=1)))
";
    assert!(
        errors(&check(src)).is_empty(),
        "Ver is Eq via Ord: {:?}",
        errors(&check(src))
    );
}

#[test]
fn enum_value_in_trait_slot_checked() {
    // A non-conforming enum value in a trait slot is flagged; a conforming one is not.
    let bad = "\
trait Shape:
    def area(self) -> int
enum Color:
    red
    green
def paint(xs: list[Shape]) -> int !{}:
    return 0
def main() -> None:
    print(paint([Color.red]))
";
    let d = check(bad);
    let errs = errors(&d);
    assert!(
        errs.iter()
            .any(|e| e.contains("`Color` does not conform to trait `Shape`")),
        "{errs:?}"
    );
}

#[test]
fn unknowable_value_never_false_positives() {
    // A non-constructor expression (variable, call result) is left alone — the
    // checker only flags evident concrete types.
    let src = format!(
        "{BASE}\ndef mk() -> Blob !{{}}:\n    return Blob(n=1)\ndef total(xs: list[Shape]) -> int !{{}}:\n    return 0\ndef main() -> None:\n    b = mk()\n    print(total([b]))\n"
    );
    // `b` is a bare name (unknown concrete type to this pass) → no finding.
    let d = check(&src);
    assert!(
        errors(&d).is_empty(),
        "conservative on non-evident values: {:?}",
        errors(&d)
    );
}
