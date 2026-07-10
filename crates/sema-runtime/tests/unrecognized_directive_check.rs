//! `sema check` surfaces the permissive parser's silent-no-op footgun (§5.9): a
//! directive-shaped statement in a `def` body that no runtime handler recognizes
//! (a typo, or a misplaced suite clause) parses but does nothing — now a warning.

use std::fs;
use std::path::PathBuf;

use sema_runtime::check::{check_project, Severity};

fn warnings(name: &str, src: &str) -> Vec<String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    check_project(&root)
        .expect("check runs")
        .into_iter()
        .filter(|d| d.severity == Severity::Warning && d.message.contains("unrecognized statement"))
        .map(|d| d.message)
        .collect()
}

#[test]
fn typo_of_a_contract_keyword_is_flagged() {
    // `esnure false` parses as an inert directive and silently does nothing.
    let w = warnings(
        "chk_typo",
        "def f() -> int !{}:\n    esnure false\n    return 1\n",
    );
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("esnure"), "{w:?}");
}

#[test]
fn misplaced_suite_clause_is_flagged() {
    // `allow:` is policy-only; in a def body it has no effect.
    let w = warnings(
        "chk_misplaced",
        "def g() -> None !{}:\n    allow:\n        model.invoke\n",
    );
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("allow"), "{w:?}");
}

#[test]
fn legitimate_directives_are_not_flagged() {
    // supervise/scope + a heal block with rollout are all recognized.
    let src = "def work() -> int !{}:\n    supervise restart=2:\n        heal budget=1:\n            rollout shadow -> canary -> full\n        return 1\n    return 0\n";
    assert!(warnings("chk_ok", src).is_empty());
}
