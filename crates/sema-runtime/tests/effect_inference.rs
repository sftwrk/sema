//! §3.6 effect-row *inference*: an omitted `!{...}` is derived and checked, not
//! waved through.
//!
//! These exercise the observable contract end to end through `sema check`:
//! what a caller is held to when its callee wrote no row, what happens when a
//! row cannot be derived at all, and which callables still owe an annotation at
//! `assure gold`. The lattice itself (SCCs, the fixed point, `Unknown`
//! propagation) is unit-tested in `sema_runtime::effect_infer`.

use std::fs;

use sema_runtime::check::{check_project, Severity};

mod common;

fn errors(source: &str, name: &str) -> Vec<String> {
    let root = common::fixture_root("effect-inference").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    check_project(&root)
        .expect("check runs")
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

/// `a` calls `b` calls `fs.read`, and neither `a` nor `b` wrote a row. The
/// demand has to reach `a`'s declared caller — the whole point of the pass.
#[test]
fn demand_is_transitive_through_omitted_rows() {
    let errs = errors(
        concat!(
            "assure bronze\n\n",
            "def b(p: str) -> str:\n    return fs.read(p)\n\n",
            "def a(p: str) -> str:\n    return b(p)\n\n",
            "def caller(p: str) -> str !{}:\n    return a(p)\n",
        ),
        "einfer_transitive",
    );
    assert_eq!(errs.len(), 1, "one error, got {errs:?}");
    assert!(
        errs[0].contains("call to `a`") && errs[0].contains("`fs.read`"),
        "{errs:?}"
    );
}

/// A row that grants the transitively required effect is accepted, so the
/// inference is a narrowing assertion and not a blanket refusal.
#[test]
fn a_row_that_covers_the_inferred_demand_passes() {
    let errs = errors(
        concat!(
            "assure bronze\n\n",
            "def b(p: str) -> str:\n    return fs.read(p)\n\n",
            "def a(p: str) -> str:\n    return b(p)\n\n",
            "def caller(p: str) -> str !{fs.read}:\n    return a(p)\n",
        ),
        "einfer_transitive_ok",
    );
    assert!(errs.is_empty(), "{errs:?}");
}

/// Direct and mutual recursion are real, so the fixed point has to terminate on
/// them and still carry every member's demand to every other member.
#[test]
fn recursion_reaches_a_fixed_point() {
    let errs = errors(
        concat!(
            "assure bronze\n\n",
            "def ping(n: int) -> int:\n",
            "    if n <= 0:\n        return len(fs.read(\"a.txt\"))\n",
            "    return pong(n - 1)\n\n",
            "def pong(n: int) -> int:\n",
            "    if n <= 0:\n        return pong(n - 1)\n",
            "    return ping(n - 1)\n\n",
            "def caller(n: int) -> int !{}:\n    return ping(n)\n",
        ),
        "einfer_recursion",
    );
    assert_eq!(errs.len(), 1, "one error, got {errs:?}");
    assert!(
        errs[0].contains("call to `ping`") && errs[0].contains("`fs.read`"),
        "{errs:?}"
    );
}

/// A call through a function-typed parameter cannot be resolved, so the row is
/// undetermined — and undetermined propagates to the caller. Neither may be
/// read as pure, which is what the `assure gold` refusal below shows.
#[test]
fn a_higher_order_call_is_undetermined_and_propagates() {
    let errs = errors(
        concat!(
            "assure gold\n\n",
            "def apply(f: (int) -> int, x: int) -> int:\n    return f(x)\n\n",
            "def caller(x: int) -> int:\n    return apply(double, x)\n\n",
            "def double(x: int) -> int !{}:\n    return x * 2\n",
        ),
        "einfer_higher_order",
    );
    for name in ["apply()", "caller()"] {
        assert!(
            errs.iter().any(|error| error.contains(name)
                && error.contains("cannot determine one")
                && error.contains("function-typed value")),
            "{name} must stay undetermined: {errs:?}"
        );
    }
}

/// A `ported def` body is foreign. With no row there is nothing to infer
/// through, so it is undetermined — never pure — and a caller of it is too.
#[test]
fn a_ported_boundary_is_undetermined_not_pure() {
    let errs = errors(
        concat!(
            "assure gold\n\n",
            "ported def lev(a: str, b: str) -> int from \"vendor/lev.py\":\n",
            "    ensure result >= 0\n\n",
            "def distance(a: str, b: str) -> int:\n    return lev(a, b)\n",
        ),
        "einfer_ported",
    );
    assert!(
        errs.iter().any(|error| error.contains("distance()")
            && error.contains("cannot determine one")
            && error.contains("foreign boundary")),
        "{errs:?}"
    );
}

/// A declared row is a narrowing assertion: a body that needs an effect the row
/// does not grant is rejected by name, at the call that needs it.
#[test]
fn a_row_narrower_than_the_body_names_the_missing_effect() {
    let errs = errors(
        concat!(
            "assure bronze\n\n",
            "def report(p: str) -> str !{fs.read}:\n",
            "    log.info(\"reading\")\n",
            "    return fs.read(p)\n",
        ),
        "einfer_narrow_row",
    );
    assert_eq!(errs.len(), 1, "one error, got {errs:?}");
    assert!(
        errs[0].contains("call to `log.info`") && errs[0].contains("`observe.record`"),
        "{errs:?}"
    );
}

/// The relaxation, and its three exceptions, at `assure gold` in one module.
#[test]
fn gold_demands_a_row_only_where_the_omission_hides_something() {
    let errs = errors(
        concat!(
            "assure gold\n\n",
            // Module-private and provably pure: no annotation needed.
            "def private_pure(x: int) -> int:\n    return x + 1\n\n",
            // Public: the row is part of a contract other modules import.
            "pub def public_pure(x: int) -> int:\n    return x + 1\n\n",
            // A real capability boundary a reviewer should see at the signature.
            "def effectful(p: str) -> str:\n    return fs.read(p)\n\n",
            "def main() -> int !{fs.read}:\n",
            "    return private_pure(len(effectful(\"a.txt\"))) + public_pure(1)\n",
        ),
        "einfer_gold_mandate",
    );
    assert!(
        !errs.iter().any(|error| error.contains("private_pure()")),
        "a module-private provably pure def needs no row: {errs:?}"
    );
    assert!(
        errs.iter()
            .any(|error| error.contains("public_pure()") && error.contains("public surface")),
        "{errs:?}"
    );
    assert!(
        errs.iter().any(|error| error.contains("effectful()")
            && error.contains("inference derives `!{fs.read}`")),
        "{errs:?}"
    );
    assert_eq!(errs.len(), 2, "exactly those two, got {errs:?}");
}

/// Two modules declaring the same private name cannot be told apart by the
/// name-keyed registry the checker resolves callees with, so neither row is
/// attributed to the other's definition: the call is undetermined instead.
#[test]
fn a_name_two_modules_declare_is_undetermined() {
    let root = common::fixture_root("einfer_ambiguous");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "assure gold\n\ndef helper(x: int) -> int:\n    return x\n\ndef use_it(x: int) -> int:\n    return helper(x)\n",
    )
    .unwrap();
    fs::write(
        root.join("src/other.sema"),
        "def helper(x: int) -> int !{}:\n    return x\n",
    )
    .unwrap();
    let errs: Vec<String> = check_project(&root)
        .expect("check runs")
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect();
    assert!(
        errs.iter().any(|error| error.contains("use_it()")
            && error.contains("cannot determine one")
            && error.contains("could not be resolved statically")),
        "{errs:?}"
    );
}
