//! Self-healing supervision (§5.11): `supervise` retries on failure up to
//! `restart limit=N`, then recovers via `fallback` or re-raises.

use std::fs;

mod common;

fn run(src: &str) -> Result<String, String> {
    let root = common::fixture_root("heal");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn failed_attempts_roll_back_mutations_before_fallback() {
    // Every failed attempt restores the local environment, so n never leaks
    // into a later attempt and remains zero when the bounded retries exhaust.
    let out = run(
        "def flaky(a: int) -> int !{}:\n    require a >= 2\n    return a\n\ndef main() -> int !{}:\n    mut n = 0\n    supervise s:\n        restart limit=3\n        fallback 0\n        n = n + 1\n        r = flaky(n)\n    return n\n",
    )
    .unwrap();
    assert_eq!(out, "0");
}

#[test]
fn falls_back_after_exhausting_retries() {
    // Always fails: fallback returns its value from the enclosing callable.
    let out = run(
        "def boom() -> int !{}:\n    require false\n    return 1\n\ndef main() -> str !{}:\n    supervise s:\n        restart limit=2\n        fallback \"recovered\"\n        x = boom()\n    return \"unreached\"\n",
    )
    .unwrap();
    assert_eq!(out, "recovered");
}

#[test]
fn reraises_without_fallback() {
    // No fallback and retries exhausted → the error propagates.
    let err = run(
        "def boom() -> int !{}:\n    require false\n    return 1\n\ndef main() -> str !{}:\n    supervise s:\n        restart limit=1\n        x = boom()\n    return \"unreached\"\n",
    )
    .unwrap_err();
    assert!(err.contains("ContractViolation"), "{err}");
}
