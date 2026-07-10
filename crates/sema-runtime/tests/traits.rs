//! §3.9 polymorphism trio: trait default (provided) methods, supertraits, and
//! bounded generics — plus the conditional expression (`a if c else b`) that
//! default-method bodies lean on. Runtime behavior is asserted end-to-end and
//! the static conformance obligations are asserted via `sema check`.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use sema_runtime::check::{check_project, Diagnostic, Severity};

/// Run a whole `main.sema` and return `main()`'s displayed result.
fn run(src: &str) -> Result<String, String> {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("traits")
        .join(format!("r{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

/// Static-check a whole `main.sema`, returning its diagnostics.
fn check(src: &str) -> Vec<Diagnostic> {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("traits-chk")
        .join(format!("c{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    check_project(&root).expect("check runs")
}

fn errors(diags: &[Diagnostic]) -> Vec<&str> {
    diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message.as_str())
        .collect()
}
fn warnings(diags: &[Diagnostic]) -> Vec<&str> {
    diags
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.message.as_str())
        .collect()
}

const ORD: &str = "\
trait Eq:
    def eq(self, other: Self) -> bool

trait Ord (Eq):
    def compare(self, other: Self) -> int
    def less(self, other: Self) -> bool:
        return self.compare(other) < 0
    def eq(self, other: Self) -> bool:
        return self.compare(other) == 0
    def max2(self, other: Self) -> Self:
        return other if self.less(other) else self

struct Ver (Ord):
    major: int
    def compare(self, other: Ver) -> int:
        return self.major - other.major
";

#[test]
fn default_method_dispatches() {
    // `less` is a default method derived from the required `compare`.
    let src =
        format!("{ORD}\ndef main() -> bool !{{}}:\n    return Ver(major=2).less(Ver(major=5))\n");
    assert_eq!(run(&src).unwrap(), "true");
}

#[test]
fn own_method_overrides_default() {
    // A type may override a default; its own definition wins over the graft.
    let src = format!(
        "{ORD}\nstruct Rev (Ord):\n    n: int\n    def compare(self, other: Rev) -> int:\n        return self.n - other.n\n    def less(self, other: Rev) -> bool:\n        return false\n\ndef main() -> bool !{{}}:\n    return Rev(n=1).less(Rev(n=9))\n"
    );
    assert_eq!(
        run(&src).unwrap(),
        "false",
        "overridden `less` returns False"
    );
}

#[test]
fn default_calls_default() {
    // `max2` (default) calls `less` (default) which calls `compare` (required).
    let src = format!(
        "{ORD}\ndef main() -> int !{{}}:\n    return Ver(major=2).max2(Ver(major=7)).major\n"
    );
    assert_eq!(run(&src).unwrap(), "7");
}

#[test]
fn supertrait_default_is_grafted() {
    // `eq` is required by supertrait Eq but defaulted in Ord — Ver never
    // defines it, yet the default is grafted through the supertrait chain.
    let src =
        format!("{ORD}\ndef main() -> bool !{{}}:\n    return Ver(major=4).eq(Ver(major=4))\n");
    assert_eq!(run(&src).unwrap(), "true");
}

#[test]
fn bounded_generic_runs() {
    // `[T: Ord]` is erased at runtime but the body uses the bound's methods.
    let src = format!(
        "{ORD}\ndef pick_max[T: Ord](a: T, b: T) -> T !{{}}:\n    return a.max2(b)\n\ndef main() -> int !{{}}:\n    return pick_max(Ver(major=3), Ver(major=8)).major\n"
    );
    assert_eq!(run(&src).unwrap(), "8");
}

#[test]
fn out_of_line_impl_conforms() {
    // `impl Ord for Ver` (retrofit) grafts the same defaults as a header list.
    let src = "\
trait Eq:
    def eq(self, other: Self) -> bool
trait Ord (Eq):
    def compare(self, other: Self) -> int
    def less(self, other: Self) -> bool:
        return self.compare(other) < 0
struct Ver:
    major: int
impl Ord for Ver:
    def compare(self, other: Ver) -> int:
        return self.major - other.major
def main() -> bool !{}:
    return Ver(major=1).less(Ver(major=2))
";
    assert_eq!(run(src).unwrap(), "true");
}

#[test]
fn enum_conforms_with_defaults() {
    let src = "\
trait Ord:
    def compare(self, other: Self) -> int
    def less(self, other: Self) -> bool:
        return self.compare(other) < 0
enum Level (Ord):
    low
    high
    def rank(self) -> int:
        return 0 if self == Level.low else 1
    def compare(self, other: Level) -> int:
        return self.rank() - other.rank()
def main() -> bool !{}:
    return Level.low.less(Level.high)
";
    assert_eq!(run(src).unwrap(), "true");
}

#[test]
fn conditional_expression_evaluates_one_branch() {
    assert_eq!(
        run("def main() -> int !{}:\n    return 1 if true else 2\n").unwrap(),
        "1"
    );
    assert_eq!(
        run("def main() -> int !{}:\n    return 1 if false else 2\n").unwrap(),
        "2"
    );
    // Chained (right-associative) conditional.
    assert_eq!(
        run("def main() -> str !{}:\n    x = 5\n    return \"lo\" if x < 0 else \"mid\" if x < 10 else \"hi\"\n").unwrap(),
        "mid"
    );
}

// ---- static conformance (`sema check`) --------------------------------------

#[test]
fn missing_required_method_is_error() {
    let src = "\
trait Ord:
    def compare(self, other: Self) -> int
    def less(self, other: Self) -> bool:
        return self.compare(other) < 0
struct Bad (Ord):
    x: int
def main() -> None:
    print(\"hi\")
";
    let diags = check(src);
    let errs = errors(&diags);
    assert_eq!(errs.len(), 1, "one conformance error, got {errs:?}");
    assert!(errs[0].contains("does not implement trait `Ord`"));
    assert!(
        errs[0].contains("compare"),
        "names the missing required method"
    );
    assert!(
        !errs[0].contains("less"),
        "defaulted method is not required"
    );
}

#[test]
fn supertrait_requirement_flows_down() {
    // Eq's required `eq` has no default → conforming to Ord obliges `eq` too.
    let src = "\
trait Eq:
    def eq(self, other: Self) -> bool
trait Ord (Eq):
    def compare(self, other: Self) -> int
struct Bad (Ord):
    x: int
    def compare(self, other: Bad) -> int:
        return self.x - other.x
def main() -> None:
    print(\"hi\")
";
    let errs_owned: Vec<String> = errors(&check(src)).iter().map(|s| s.to_string()).collect();
    assert_eq!(errs_owned.len(), 1, "got {errs_owned:?}");
    assert!(
        errs_owned[0].contains("`eq`"),
        "supertrait requirement surfaces: {errs_owned:?}"
    );
}

#[test]
fn satisfied_conformance_is_clean() {
    let src = format!("{ORD}\ndef main() -> None:\n    print(\"ok\")\n");
    let diags = check(&src);
    assert!(errors(&diags).is_empty(), "clean: {:?}", errors(&diags));
    assert!(warnings(&diags).is_empty(), "clean: {:?}", warnings(&diags));
}

#[test]
fn unknown_bound_warns() {
    let src = "\
def f[T: Nonexistent](x: T) -> T !{}:
    return x
def main() -> None:
    print(\"hi\")
";
    let diags = check(src);
    let warns = warnings(&diags);
    assert_eq!(warns.len(), 1, "got {warns:?}");
    assert!(warns[0].contains("Nonexistent"));
}

#[test]
fn prelude_trait_conformance_needs_no_methods() {
    // Conforming to a prelude trait (derived) is never a missing-method error.
    let src = "\
struct Money (Semantic, Mergeable):
    minor: int
def main() -> None:
    print(\"ok\")
";
    let diags = check(src);
    assert!(
        errors(&diags).is_empty(),
        "prelude conformance clean: {:?}",
        errors(&diags)
    );
    assert!(
        warnings(&diags).is_empty(),
        "no unknown-trait warning: {:?}",
        warnings(&diags)
    );
}
