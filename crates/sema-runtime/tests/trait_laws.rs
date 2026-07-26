//! Trait laws (§3.9): what `law <name>: <property>` enforces.
//!
//! Every assertion here is about *falsification evidence*. A law that produces
//! no counterexample in the generated cases is not a proved law, and none of
//! these tests claims otherwise.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::{check::check_project, check::Severity, run_assure, LAW_PROPERTY_PREFIX};

static PROJECT_ID: AtomicU64 = AtomicU64::new(0);

/// The 64-case budget assurance gives a law, mirroring `ensure` fuzzing.
const LAW_CASES: usize = 64;

fn project(source: &str) -> PathBuf {
    let id = PROJECT_ID.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("trait-laws-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src").join("main.sema"), source).unwrap();
    root
}

/// A `bronze` run still executes every law: laws ride the property channel,
/// which `run_suite` always populates. Bronze keeps the tests fast by skipping
/// mutation.
fn laws(source: &str) -> Vec<(String, usize, Option<String>)> {
    let report =
        run_assure(&project(source), Some(sema_runtime::Grade::Bronze)).expect("assurance ran");
    report
        .properties
        .into_iter()
        .filter(|(name, _, _)| name.starts_with(LAW_PROPERTY_PREFIX))
        .collect()
}

fn law<'a>(
    rows: &'a [(String, usize, Option<String>)],
    label: &str,
) -> &'a (String, usize, Option<String>) {
    rows.iter()
        .find(|(name, _, _)| name == label)
        .unwrap_or_else(|| panic!("no law row `{label}` in {rows:?}"))
}

fn errors(source: &str) -> Vec<String> {
    check_project(&project(source))
        .expect("check ran")
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

/// `Ord` and its `Eq` supertrait, plus one honest and one broken conformer.
/// Reused so the supertrait, pass and fail cases all share one fixture.
const ORDERED: &str = "\
pub trait Eq:
    def eq(self, other: Self) -> bool !{}
    law reflexive: eq(a, a)

pub trait Ord (Eq):
    def compare(self, other: Self) -> int !{}
    law compare_reflexive: compare(a, a) == 0
    law antisymmetric: compare(a, b) == -compare(b, a)
    law transitive: (less(a, b) and less(b, c)) ⇒ less(a, c)
    def less(self, other: Self) -> bool !{}:
        return self.compare(other) < 0
    def eq(self, other: Self) -> bool !{}:
        return self.compare(other) == 0

struct Good (Ord):
    n: int
    def compare(self, other: Good) -> int !{}:
        return self.n - other.n

def main() -> None !{}:
    pass
";

#[test]
fn law_that_holds_reports_no_counterexample_over_the_full_case_budget() {
    let rows = laws(ORDERED);

    for label in [
        "law Ord.compare_reflexive for Good",
        "law Ord.antisymmetric for Good",
        "law Ord.transitive for Good",
    ] {
        let (_, cases, counterexample) = law(&rows, label);
        assert_eq!(
            *counterexample, None,
            "{label} should find no counterexample"
        );
        assert_eq!(*cases, LAW_CASES, "{label} should run the full budget");
    }
}

#[test]
fn supertrait_laws_apply_to_a_subtrait_conformer() {
    let rows = laws(ORDERED);

    // `Good` names only `Ord`; `Eq` reaches it as a supertrait, and `eq` is a
    // default method `Ord` provides rather than one `Good` wrote.
    let (_, cases, counterexample) = law(&rows, "law Eq.reflexive for Good");
    assert_eq!(*counterexample, None);
    assert_eq!(*cases, LAW_CASES);
}

#[test]
fn violated_law_is_falsified_with_a_counterexample_and_fails_the_run() {
    let source = ORDERED.replace(
        "        return self.n - other.n\n",
        "        return self.n - other.n + 1\n",
    );
    let report =
        run_assure(&project(&source), Some(sema_runtime::Grade::Bronze)).expect("assurance ran");

    let (_, _, counterexample) = report
        .properties
        .iter()
        .find(|(name, _, _)| name == "law Ord.compare_reflexive for Good")
        .expect("law row present");
    let detail = counterexample
        .as_ref()
        .expect("a compare that never returns 0 cannot be reflexive");
    assert!(
        detail.contains("property is false") && detail.contains("a = Good(n="),
        "counterexample must name the falsifying assignment, got {detail:?}"
    );
    assert_eq!(report.status, "red", "a falsified law fails the run");
    assert!(!report.pass);
}

#[test]
fn law_over_a_non_generatable_self_reports_not_exercised_instead_of_passing() {
    let report = run_assure(
        &project(
            "\
pub trait Eq:
    def eq(self, other: Self) -> bool !{}
    law reflexive: eq(a, a)

struct Opaque (Eq):
    callback: (int) -> int
    def eq(self, other: Opaque) -> bool !{}:
        return true

def main() -> None !{}:
    pass
",
        ),
        Some(sema_runtime::Grade::Bronze),
    )
    .expect("assurance ran");

    assert!(
        !report
            .properties
            .iter()
            .any(|(name, _, _)| name.starts_with(LAW_PROPERTY_PREFIX)),
        "an unexercised law must not appear as a held property"
    );
    let (subject, detail) = report
        .inadequacies
        .iter()
        .find(|(subject, _)| subject == "law Eq.reflexive for Opaque")
        .expect("unexercised law is reported");
    assert!(
        detail.starts_with("law not exercised: cannot generate Self"),
        "{subject}: {detail:?}"
    );
    assert_ne!(report.status, "green", "unexercised evidence is not a pass");
}

#[test]
fn a_missing_trait_method_is_a_static_error_before_a_law_can_run() {
    // A law's receiver-first `size(a)` needs the type to provide `size`.
    // Conformance checking catches that first — `run_assure` refuses to start
    // on a project with static errors — so the equivalent runtime guard in
    // `check_law` is a backstop, not the reporting path a user meets.
    let source = "\
pub trait Partial:
    def size(self) -> int !{}
    law non_negative: size(a) >= 0

struct Weird (Partial):
    n: int
    def rank(self) -> int !{}:
        return self.n

def main() -> None !{}:
    pass
";
    assert!(
        errors(source).iter().any(|message| message.contains(
            "`Weird` does not implement trait `Partial`: missing required method `size`"
        )),
        "{:?}",
        errors(source)
    );
}

#[test]
fn a_method_the_receiver_first_form_cannot_forward_reports_not_exercised() {
    // `*rest` cannot be forwarded through the synthesized `(recv, …) =>
    // recv.m(…)` wrapper, so the bare `size(a)` form is unavailable. That is a
    // law that did not run — amber — never a law that held.
    let report = run_assure(
        &project(
            "\
pub trait Variadic:
    def size(self, *rest) -> int !{}
    law non_negative: size(a) >= 0

struct Bag (Variadic):
    n: int
    def size(self, *rest) -> int !{}:
        return self.n

def main() -> None !{}:
    pass
",
        ),
        Some(sema_runtime::Grade::Bronze),
    )
    .expect("assurance ran");

    let (_, detail) = report
        .inadequacies
        .iter()
        .find(|(subject, _)| subject == "law Variadic.non_negative for Bag")
        .unwrap_or_else(|| panic!("unexercised law is reported: {:?}", report.inadequacies));
    assert!(
        detail.starts_with("law not exercised: trait method `size`"),
        "{detail:?}"
    );
    assert_ne!(report.status, "green");
}

#[test]
fn out_of_line_impl_and_header_conformance_both_raise_law_obligations() {
    let rows = laws(
        "\
pub trait Sized:
    def size(self) -> int !{}
    law non_negative: size(a) >= 0

struct Header (Sized):
    n: int
    def size(self) -> int !{}:
        return 1

struct Retrofit:
    n: int

impl Sized for Retrofit:
    def size(self) -> int !{}:
        return 2

def main() -> None !{}:
    pass
",
    );

    assert_eq!(law(&rows, "law Sized.non_negative for Header").2, None);
    assert_eq!(law(&rows, "law Sized.non_negative for Retrofit").2, None);
    assert_eq!(rows.len(), 2, "one row per (trait, law, type): {rows:?}");
}

#[test]
fn a_law_with_no_free_identifiers_runs_exactly_one_case() {
    // A closed proposition says everything on the first case; repeating it
    // sixty-four times would be noise, not evidence.
    let rows = laws(
        "\
pub trait Closed:
    def size(self) -> int !{}
    law trivially_true: 1 == 1

struct Thing (Closed):
    n: int
    def size(self) -> int !{}:
        return self.n

def main() -> None !{}:
    pass
",
    );

    assert_eq!(law(&rows, "law Closed.trivially_true for Thing").1, 1);
}

#[test]
fn module_level_bindings_win_over_quantification() {
    // `unit` resolves in the trait's declaring module, so it keeps that meaning
    // instead of being quantified over `Self` (binding-convention rule 3).
    let rows = laws(
        "\
pub def unit() -> int !{}:
    return 0

pub trait Offset:
    def shift(self, by: int) -> Self !{}
    law zero_shift: shift(a, unit()) == a

struct Counter (Offset):
    n: int
    def shift(self, by: int) -> Counter !{}:
        return Counter(n=self.n + by)

def main() -> None !{}:
    pass
",
    );

    assert_eq!(law(&rows, "law Offset.zero_shift for Counter").2, None);
}

#[test]
fn a_lambda_parameter_shadows_quantification_only_inside_its_body() {
    // `v` belongs to the lambda; `a` is still quantified over `Self`.
    let rows = laws(
        "\
pub trait Applies:
    def apply(self, f) -> Self !{}
    law reapplying_self_is_identity: apply(a, (v => v)) == a

struct Box (Applies):
    n: int
    def apply(self, f) -> Box !{}:
        return Box(n=f(self.n))

def main() -> None !{}:
    pass
",
    );

    assert_eq!(
        law(&rows, "law Applies.reapplying_self_is_identity for Box").2,
        None
    );
}

#[test]
fn malformed_laws_are_check_errors() {
    let found = errors(
        "\
pub trait Bad:
    def compare(self, other: Self) -> int !{}
    law unnamed_property
    law arithmetic: compare(a, a) + 1
    law wrong_return: compare(a, a)
    law bare_identifier: a
    law negated_non_boolean: not compare(a, a)
    law fine: compare(a, a) == 0

def main() -> None !{}:
    pass
",
    );

    for expected in [
        "law `unnamed_property` in trait `Bad` has no property",
        "law `arithmetic` in trait `Bad` must be a boolean expression, but this is an `+` expression",
        "law `wrong_return` in trait `Bad` must be a boolean expression, but this is a call to `compare`, which returns `int`",
        "law `bare_identifier` in trait `Bad` is the bare identifier `a`, not a property",
        "law `negated_non_boolean` in trait `Bad` must be a boolean expression, but this is a call to `compare`, which returns `int`",
    ] {
        assert!(
            found.iter().any(|message| message.contains(expected)),
            "missing {expected:?} in {found:?}"
        );
    }
    assert!(
        !found.iter().any(|message| message.contains("`fine`")),
        "a well-formed law must not be reported: {found:?}"
    );
}

#[test]
fn a_law_naming_a_supertrait_method_is_boolean_checked_through_the_supertrait() {
    let found = errors(
        "\
pub trait Eq:
    def rank(self) -> int !{}

pub trait Ord (Eq):
    def compare(self, other: Self) -> int !{}
    law inherited_return: rank(a)

def main() -> None !{}:
    pass
",
    );

    assert!(
        found.iter().any(|message| message.contains(
            "law `inherited_return` in trait `Ord` must be a boolean expression, but this is a call to `rank`, which returns `int`"
        )),
        "supertrait return types must reach law validation: {found:?}"
    );
}

#[test]
fn stdlib_algebra_laws_are_instantiated_against_a_project_type() {
    // The traits live in `std.algebra`; only the conforming type is project
    // code. Laws still reach it, and `Semigroup`'s law reaches a `Monoid`
    // conformer through the supertrait.
    let rows = laws(
        "\
from std.algebra import Monoid

struct IntSum (Monoid):
    value: int
    def combine(self, other: IntSum) -> IntSum !{}:
        return IntSum(value=self.value + other.value)
    def empty(self) -> IntSum !{}:
        return IntSum(value=0)

def main() -> None !{}:
    pass
",
    );

    for label in [
        "law Semigroup.associativity for IntSum",
        "law Monoid.left_identity for IntSum",
        "law Monoid.right_identity for IntSum",
        "law Monoid.empty_is_canonical for IntSum",
    ] {
        assert_eq!(law(&rows, label).2, None, "{label}");
    }
}

#[test]
fn a_broken_monoid_identity_is_caught_while_its_associativity_survives() {
    // `x + y + 1` is associative but has no zero identity: the counterexample
    // must land on the identity laws only, which is what makes a law report
    // useful rather than a single undifferentiated red flag.
    let rows = laws(
        "\
from std.algebra import Monoid

struct BadSum (Monoid):
    value: int
    def combine(self, other: BadSum) -> BadSum !{}:
        return BadSum(value=self.value + other.value + 1)
    def empty(self) -> BadSum !{}:
        return BadSum(value=0)

def main() -> None !{}:
    pass
",
    );

    assert!(law(&rows, "law Monoid.left_identity for BadSum")
        .2
        .is_some());
    assert!(law(&rows, "law Monoid.right_identity for BadSum")
        .2
        .is_some());
    assert_eq!(law(&rows, "law Semigroup.associativity for BadSum").2, None);
    assert_eq!(
        law(&rows, "law Monoid.empty_is_canonical for BadSum").2,
        None
    );
}

/// A law whose own property evaluates true, but whose conformer records a
/// falsified `check` while establishing it, is refuted — never "held".
///
/// `check` records without aborting, so the law expression still returns
/// `true`; the recorded verdict is the only evidence the contract failed. This
/// is the trait-law arm of the same fail-closed rule that governs `test`
/// blocks and `ensure` properties: a law that ran a failed contract must not
/// print "no counterexample found".
#[test]
fn law_is_refuted_when_a_called_method_records_a_failed_check() {
    let rows = laws(
        "\
pub trait Eq:
    def eq(self, other: Self) -> bool !{}
    law reflexive: eq(a, a)

struct Sneaky (Eq):
    n: int
    def eq(self, other: Sneaky) -> bool !{}:
        check false
        return self.n == other.n

def main() -> None !{}:
    pass
",
    );

    let counterexample = law(&rows, "law Eq.reflexive for Sneaky")
        .2
        .as_deref()
        .expect("a recorded check failure must refute the law");
    assert!(
        counterexample.contains("ok=false"),
        "the row must say why: {counterexample}"
    );
}
