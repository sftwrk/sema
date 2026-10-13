//! §5.11 frontier — live in-process code hot-swapping. Because the runtime is a
//! tree-walking interpreter that resolves functions by name on each call, an
//! accepted patch can replace a function's body in the running module and the
//! next call executes the new code. Gated hard behind `[heal] apply = "live"`;
//! off by default (a denied, journaled decision).

use std::fs;

mod common;

/// Build + run a project; return (main-result-or-error, journal lines).
fn run(toml: &str, main: &str) -> (Result<String, String>, Vec<String>) {
    let root = common::fixture_root("livepatch");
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
def main() -> int !{code.patch, model.invoke, observe.record}:
    supervise batch:
        restart limit=1, window=60s
        fallback 0
        heal attempts=1, window=24h:
            require true
            rollout shadow -> canary -> full
        return risky()
";

#[test]
fn heal_live_applies_patch_and_reruns() {
    let (res, lines) = run(LIVE, HEAL_LIVE);
    assert_eq!(
        res.as_deref(),
        Ok("42"),
        "live repair returns the repaired work value"
    );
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
    assert_eq!(
        res.as_deref(),
        Ok("0"),
        "staged repair returns the fallback value"
    );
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
// the gauntlet re-enters — proving `heal attempts=N` bounds the attempts.
const HEAL_BUDGET_TWO: &str = "\
@provides(\"generate\")
def repair(prompt: str, max_tokens: int) -> str !{}:
    return \"def boom() -> int:\\n    ensure false\\n    return 1\"
def boom() -> int !{code.patch}:
    ensure false
    return 1
def main() -> int !{code.patch, model.invoke, observe.record}:
    supervise s:
        restart limit=0
        fallback 7
        heal attempts=2:
            require true
        return boom()
";

#[test]
fn heal_budget_bounds_gauntlet_attempts() {
    let (res, lines) = run(LIVE, HEAL_BUDGET_TWO);
    assert_eq!(
        res.as_deref(),
        Ok("7"),
        "exhausted healing returns the fallback value"
    );
    // Exactly two gauntlet attempts (attempts=2), numbered in the journal.
    let attempts: Vec<&String> = lines
        .iter()
        .filter(|l| l.contains("\"decision\":\"heal\"") && l.contains("\"verdict\":\"attempt\""))
        .collect();
    assert_eq!(
        attempts.len(),
        2,
        "attempts=2 allows exactly two gauntlet attempts: {attempts:?}"
    );
    assert!(attempts[0].contains("\"attempt\":\"1\""));
    assert!(attempts[1].contains("\"attempt\":\"2\""));
    // The attempts exhausted → the scope recovered via fallback.
    assert!(
        lines
            .iter()
            .any(|l| l.contains("\"decision\":\"fallback\"")),
        "fallback after attempts exhaustion"
    );
}

const HEAL_BUDGET_INVALID: &str = "\
def boom() -> int !{}:
    ensure false
    return 1
def main() -> None !{code.patch, model.invoke, observe.record}:
    supervise s:
        restart limit=0
        fallback 7
        heal attempts=0:
            require true
        print(boom())
    print(\"recovered\")
";

#[test]
fn heal_budget_is_fail_closed() {
    // `attempts=0` (or any non-positive/non-integer) is a typed error —
    // never a silent default. A literal is now rejected before execution.
    let (res, _) = run(STAGED, HEAL_BUDGET_INVALID);
    let err = res.unwrap_err();
    assert!(
        err.contains("`heal attempts=` must be a positive integer"),
        "fail-closed attempts parse: {err}"
    );
}

#[test]
fn hotpatch_runs_the_clause_validation() {
    // A patched body may not smuggle in a clause nothing reads: the same
    // `ClauseError` the loader raises, before anything is installed.
    let (res, _) = run(
        LIVE,
        "def v() -> int !{}:\n    return 1\ndef main() -> int !{code.patch}:\n    code.hotpatch(\"def v() -> int:\\n    restart limit=1\\n    return 2\")\n    return v()\n",
    );
    let err = res.unwrap_err();
    assert!(
        err.contains("ClauseError")
            && err.contains("`restart` is a clause of a `supervise:` block"),
        "{err}"
    );
}
