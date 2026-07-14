//! §5.11 frontier — live in-process code hot-swapping. Because the runtime is a
//! tree-walking interpreter that resolves functions by name on each call, an
//! accepted patch can replace a function's body in the running module and the
//! next call executes the new code. Gated hard behind `[heal] apply = "live"`;
//! off by default (a denied, journaled decision).

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Build + run a project; return (main-result-or-error, journal lines).
fn run(toml: &str, main: &str) -> (Result<String, String>, Vec<String>) {
    let mut h = DefaultHasher::new();
    (toml, main).hash(&mut h);
    let uniq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("livepatch")
        .join(format!("p{:x}_{uniq}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), main).unwrap();
    fs::write(root.join("sema.toml"), toml).unwrap();
    let outcome = sema_runtime::run_project(&root);
    let journal_path = outcome
        .as_ref()
        .ok()
        .map(|outcome| outcome.journal_path.clone())
        .or_else(|| {
            fs::read_dir(root.join(".sema/runs"))
                .ok()?
                .flatten()
                .map(|entry| entry.path())
                .find(|path| path.join("manifest.json").is_file())
                .map(|path| path.join("journal.jsonl"))
        });
    let res = outcome.map(|outcome| outcome.main_result.display());
    let lines = journal_path
        .and_then(|path| fs::read_to_string(path).ok())
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    (res, lines)
}

const LIVE: &str =
    "[package]\nname = \"lp\"\n[heal]\napply = \"live\"\n[journal]\nlevel = \"audit\"\n";
const STAGED: &str = "[package]\nname = \"lp\"\n[journal]\nlevel = \"audit\"\n"; // default = staged

// A program that rewrites one of its own functions at runtime.
const HOTPATCH: &str = "\
def v() -> int !{}:
    return 1
def main() -> int !{code.patch}:
    before = v()
    code.hotpatch(\"def v() -> int:\\n    return 2\")
    return v() * 10 + before
";

#[test]
fn hotpatch_swaps_running_code_when_enabled() {
    let (res, _) = run(LIVE, HOTPATCH);
    // before = 1 (old body), after = 2 (rewritten body) → 2*10 + 1 = 21.
    assert_eq!(
        res.unwrap(),
        "21",
        "the next call runs the hot-swapped body"
    );
}

#[test]
fn hotpatch_denied_by_default() {
    let (res, lines) = run(STAGED, HOTPATCH);
    let err = res.unwrap_err();
    assert!(
        err.contains("Denied") || err.contains("disabled"),
        "off by default: {err}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("\"decision\":\"hotpatch\"") && l.contains("denied")),
        "denial is journaled"
    );
}

// A buggy function + a provider that returns a corrected version, so the heal
// gauntlet can apply a real fix and the re-run succeeds.
const HEAL_LIVE: &str = "\
@provides(\"generate\")
def repair(prompt: str, max_tokens: int) -> str !{}:
    return \"def risky() -> int:\\n    return 42\"
def risky() -> int !{code.patch}:
    return 1 / (7 - 7)
def main() -> None !{code.patch, model.invoke}:
    supervise batch:
        restart limit=1, window=\"60s\"
        fallback 0
        heal budget=1, window=\"24h\", scope=patch:
            require true
            rollout shadow -> canary -> full
        print(risky())
    print(\"complete\")
";

#[test]
fn heal_live_applies_patch_and_reruns() {
    let (res, lines) = run(LIVE, HEAL_LIVE);
    assert!(res.is_ok(), "the run recovers by self-repair: {res:?}");
    // The patch was accepted AND applied live, then the work retried.
    assert!(
        lines.iter().any(
            |l| l.contains("\"kind\":\"modification\"") && l.contains("\"status\":\"applied\"")
        ),
        "substantial modification applied"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("\"verdict\":\"applied\"") && l.contains("\"action\":\"retry\"")),
        "re-ran with the patched code"
    );
    // Because the patch fixed it, no fallback was needed.
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("\"decision\":\"fallback\"")),
        "no fallback — heal resolved it"
    );
}

#[test]
fn heal_stays_staged_when_live_disabled() {
    let (res, lines) = run(STAGED, HEAL_LIVE);
    assert!(res.is_ok(), "still recovers, but via fallback");
    // Gates hold, but with live off the patch is only staged, not applied.
    assert!(lines.iter().any(|l| l.contains("\"kind\":\"modification\"") && l.contains("\"status\":\"staged\"")), "staged, not applied");
    assert!(
        !lines.iter().any(|l| l.contains("\"status\":\"applied\"")),
        "nothing applied live"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("\"decision\":\"fallback\"")),
        "recovered via fallback"
    );
}

// A provider whose "fix" still fails, so a live-applied patch fails again and
// the gauntlet re-enters — proving `heal budget=N` bounds the attempts.
const HEAL_BUDGET_TWO: &str = "\
@provides(\"generate\")
def repair(prompt: str, max_tokens: int) -> str !{}:
    return \"def boom() -> int:\\n    ensure false\\n    return 1\"
def boom() -> int !{code.patch}:
    ensure false
    return 1
def main() -> None !{code.patch, model.invoke}:
    supervise s:
        restart limit=0
        fallback 7
        heal budget=2:
            require true
        print(boom())
    print(\"recovered\")
";

#[test]
fn heal_budget_bounds_gauntlet_attempts() {
    let (res, lines) = run(LIVE, HEAL_BUDGET_TWO);
    assert!(
        res.is_ok(),
        "recovers via fallback after the budget: {res:?}"
    );
    // Exactly two gauntlet attempts (budget=2), numbered in the journal.
    let attempts: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("\"decision\":\"heal\"") && l.contains("\"verdict\":\"attempt\""))
        .collect();
    assert_eq!(
        attempts.len(),
        2,
        "budget=2 allows exactly two gauntlet attempts: {attempts:?}"
    );
    assert!(attempts[0].contains("\"attempt\":\"1\""));
    assert!(attempts[1].contains("\"attempt\":\"2\""));
    // The budget exhausted → the scope recovered via fallback.
    assert!(
        lines
            .iter()
            .any(|l| l.contains("\"decision\":\"fallback\"")),
        "fallback after budget exhaustion"
    );
}

const HEAL_BUDGET_INVALID: &str = "\
def boom() -> int !{}:
    ensure false
    return 1
def main() -> None !{code.patch, model.invoke}:
    supervise s:
        restart limit=0
        fallback 7
        heal budget=0:
            require true
        print(boom())
    print(\"recovered\")
";

#[test]
fn heal_budget_is_fail_closed() {
    // `budget=0` (or any non-positive/non-integer) is a typed error at the
    // first gauntlet attempt — never a silent default.
    let (res, _) = run(STAGED, HEAL_BUDGET_INVALID);
    let err = res.unwrap_err();
    assert!(
        err.contains("HealConfigError") && err.contains("positive integer"),
        "fail-closed budget parse: {err}"
    );
}
