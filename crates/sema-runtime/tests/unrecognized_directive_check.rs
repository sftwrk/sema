//! `sema check` closes the permissive parser's silent-no-op footgun (§3.6,
//! D152): a directive-shaped statement in a `def` body that nothing reads (a
//! typo, or a misplaced suite clause) parses but would do nothing — so it is
//! an error, at check and at load.

use std::fs;

use sema_runtime::check::{check_project, Severity};

mod common;

fn errors(name: &str, src: &str) -> Vec<String> {
    let root = common::fixture_root("unrecognized-directive-check").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    check_project(&root)
        .expect("check runs")
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.message)
        .collect()
}

#[test]
fn typo_of_a_contract_keyword_is_an_error() {
    // `esnure false` parses as a directive nothing reads.
    let e = errors(
        "chk_typo",
        "def f() -> int !{}:\n    esnure false\n    return 1\n",
    );
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].contains("unknown statement `esnure`"), "{e:?}");
    assert!(e[0].contains("did you mean `ensure`"), "{e:?}");
}

#[test]
fn misplaced_suite_clause_is_an_error() {
    // `allow:` is policy-only; in a def body it has no effect.
    let e = errors(
        "chk_misplaced",
        "def g() -> None !{}:\n    allow:\n        model.invoke\n",
    );
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(
        e[0].contains("`allow` is a clause of `policy` declarations"),
        "{e:?}"
    );
}

#[test]
fn legitimate_directives_are_not_flagged() {
    // supervise + a heal block with rollout are all read.
    let src = "def work() -> int !{}:\n    supervise work:\n        restart limit=2\n        heal attempts=1:\n            rollout shadow -> canary -> full\n        return 1\n    return 0\n";
    assert!(
        errors("chk_ok", src).is_empty(),
        "{:?}",
        errors("chk_ok", src)
    );
}
