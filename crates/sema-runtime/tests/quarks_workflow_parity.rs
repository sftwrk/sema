//! Executable-upstream parity for the Quarks 15-phase RunService vertical slice.
//!
//! The oracle (`examples/quarks-workflow-engine/oracle/quarks_upstream_oracle.py`)
//! IMPORTS AND DRIVES the pinned Quarks checkout — `RunService`, the frozen
//! research-default graph, the scripted fake harness, and the in-memory stores of
//! upstream's own hermetic composition — and emits one canonical JSON line per
//! scenario. The Sema port must reproduce those lines byte-for-byte for the
//! default (upstream-matching, best-effort settle) profile, and its `strict`
//! profile must fail closed on the same fixtures. The checkout is named by
//! `QUARKS_UPSTREAM_DIR`; there is no compiled-in default, because a parity
//! claim only means something when the operator can name the tree that was
//! executed. An unset variable, a missing checkout, or a missing oracle
//! interpreter FAILS this test (skips would void the release gate); the
//! explicit `SEMA_QUARKS_PARITY_ALLOW_MISSING_UPSTREAM=1` developer override is
//! the only skip path and is never set in CI for this wave.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

mod common;

const SOURCE: &str = include_str!("../../../examples/quarks-workflow-engine/src/main.sema");
const CONFIG: &str = include_str!("../../../examples/quarks-workflow-engine/sema.toml");
const PINNED_SHA: &str = "6ec748e25c00d89a2a66ff4d6228a0cb333c32c1";
const UPSTREAM_DIR_ENV: &str = "QUARKS_UPSTREAM_DIR";
const SCENARIOS: [&str; 5] = [
    "happy_path",
    "redrive_after_invalidation",
    "snapshot_restart_rehydrate",
    "best_effort_budget_exhausted",
    "best_effort_no_target",
];
/// Total agent-leaf executions across the seven scenarios in `run_suite`:
/// 15 + 25 + 15 + 25 + 15 (default profile) + 24 + 14 (strict profile).
const TOTAL_AGENT_CALLS: usize = 133;
fn project(source: &str) -> PathBuf {
    let root = common::fixture_root("quarks-workflow-parity");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    fs::write(root.join("sema.toml"), CONFIG).unwrap();
    root
}

/// The pinned upstream checkout. `None` when `QUARKS_UPSTREAM_DIR` is unset —
/// deliberately not defaulted to any filesystem location, so the gate can never
/// silently measure parity against whatever happens to sit at a hardcoded path.
fn upstream_dir() -> Option<PathBuf> {
    std::env::var_os(UPSTREAM_DIR_ENV).map(PathBuf::from)
}

fn oracle_python() -> PathBuf {
    if let Ok(explicit) = std::env::var("QUARKS_ORACLE_PYTHON") {
        return PathBuf::from(explicit);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".cache/sema-quarks-oracle/venv/bin/python3")
}

fn allow_missing_upstream() -> bool {
    std::env::var("SEMA_QUARKS_PARITY_ALLOW_MISSING_UPSTREAM").as_deref() == Ok("1")
}

/// Run the upstream-executing oracle; returns one canonical JSON line per
/// scenario. `None` only under the explicit developer override.
fn oracle_lines() -> Option<Vec<String>> {
    let Some(upstream) = upstream_dir() else {
        assert!(
            allow_missing_upstream(),
            "{UPSTREAM_DIR_ENV} is unset — the Quarks parity gate REQUIRES executing the \
             pinned upstream checkout ({PINNED_SHA}); point {UPSTREAM_DIR_ENV} at it, or set \
             SEMA_QUARKS_PARITY_ALLOW_MISSING_UPSTREAM=1 only on machines without the \
             checkout (that is a wave failure, not a pass)"
        );
        eprintln!("SKIP-WITH-CAUSE (explicit override): {UPSTREAM_DIR_ENV} unset");
        return None;
    };
    let python = oracle_python();
    for (what, path) in [("upstream checkout", &upstream), ("oracle python", &python)] {
        if !path.exists() {
            assert!(
                allow_missing_upstream(),
                "pinned {what} missing at {} — the Quarks parity gate REQUIRES executing \
                 the pinned upstream (set SEMA_QUARKS_PARITY_ALLOW_MISSING_UPSTREAM=1 only \
                 for machines without the checkout; that is a wave failure, not a pass)",
                path.display()
            );
            eprintln!(
                "SKIP-WITH-CAUSE (explicit override): {what} missing at {}",
                path.display()
            );
            return None;
        }
    }
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/quarks-workflow-engine/oracle/quarks_upstream_oracle.py");
    let output = Command::new(&python)
        .arg(&script)
        .arg("--quarks-root")
        .arg(&upstream)
        .output()
        .expect("run the upstream-executing oracle");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "upstream oracle failed (exit {:?}):\n{stderr}",
        output.status.code()
    );
    // The oracle verifies `git rev-parse HEAD` against the pin and records it in
    // its provenance line; assert the executed engine really was the pinned SHA.
    assert!(
        stderr.contains(&format!("\"sha\":\"{PINNED_SHA}\"")),
        "oracle provenance does not carry the pinned upstream SHA:\n{stderr}"
    );
    assert!(
        stderr.contains("\"engine\":\"quarks-upstream\""),
        "oracle provenance missing engine identity:\n{stderr}"
    );
    let lines: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        lines.len(),
        SCENARIOS.len(),
        "one canonical line per scenario"
    );
    Some(lines)
}

fn sema_suite_lines(root: &Path) -> Vec<String> {
    let outcome = sema_runtime::run_project(root).unwrap();
    outcome
        .main_result
        .display()
        .lines()
        .map(str::to_string)
        .collect()
}

fn scenario_field(line: &str) -> String {
    let prefix = "\"scenario\":\"";
    let start = line.find(prefix).expect("scenario key present") + prefix.len();
    let rest = &line[start..];
    rest[..rest.find('"').unwrap()].to_string()
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

fn circuit_journal(root: &Path, run_id: &str) -> String {
    fs::read_to_string(
        root.join(".sema/runs")
            .join(run_id)
            .join("journal/0000.jsonl"),
    )
    .unwrap()
}

#[test]
fn default_profile_matches_the_executed_pinned_upstream_engine() {
    let Some(oracle) = oracle_lines() else { return };
    let root = project(SOURCE);
    let lines = sema_suite_lines(&root);
    assert_eq!(
        lines.len(),
        7,
        "five upstream-parity lines plus two strict lines"
    );
    for (index, scenario) in SCENARIOS.iter().enumerate() {
        assert_eq!(scenario_field(&lines[index]), *scenario);
        assert_eq!(
            lines[index], oracle[index],
            "Sema `{scenario}` trace diverges from the executed pinned upstream engine"
        );
    }
}

#[test]
fn snapshot_restart_rehydrates_without_duplicating_committed_phases() {
    let Some(oracle) = oracle_lines() else { return };
    let snapshot = &oracle[2];
    assert_eq!(scenario_field(snapshot), "snapshot_restart_rehydrate");
    // The upstream engine recorded a checkpoint after EVERY passed phase, and the
    // restarted service rehydrated segment 2 from the segment-1 tail checkpoint.
    assert_eq!(
        count(snapshot, "\"segment\":1"),
        7,
        "exactly the first seven executions belong to segment 1"
    );
    assert_eq!(
        count(snapshot, "\"segment\":2"),
        9,
        "eight segment-2 executions plus the rehydration record"
    );
    assert_eq!(
        count(snapshot, "@"),
        15 + 1,
        "one checkpoint per passed phase plus the rehydration pointer"
    );
    assert!(snapshot.contains(
        "\"rehydrations\":[{\"checkpoint\":\"7@derive_math_methodology\",\"segment\":2}]"
    ));
    // Zero duplicated committed phases: every phase executes exactly once.
    for phase in [
        "user_input",
        "derive_math_methodology",
        "experiment_design",
        "packaging_release",
    ] {
        assert_eq!(
            count(snapshot, &format!("\"phase\":\"{phase}\"")),
            1,
            "{phase} must execute exactly once across the restart boundary"
        );
    }
    // The Sema port emits the identical line (asserted byte-for-byte in the
    // parity test above); here we pin the boundary shape itself.
    let root = project(SOURCE);
    let lines = sema_suite_lines(&root);
    assert_eq!(lines[2], *snapshot);
}

#[test]
fn strict_profile_fails_closed_where_upstream_settles_best_effort() {
    let root = project(SOURCE);
    let lines = sema_suite_lines(&root);
    // Default profile on the SAME fixtures: upstream best-effort settle COMPLETES.
    let exhausted = &lines[3];
    assert!(
        exhausted.contains("\"settle\":{\"kind\":\"best_effort\",\"reason\":\"budget_exhausted\"}")
    );
    assert!(exhausted.contains("\"status\":\"completed\""));
    assert_eq!(count(exhausted, "\"phase\":\"packaging_release\""), 1);
    let untargeted = &lines[4];
    assert!(untargeted
        .contains("\"settle\":{\"kind\":\"best_effort\",\"reason\":\"no_usable_target\"}"));
    assert!(untargeted.contains("\"status\":\"completed\""));

    // Strict profile: the same two conditions are typed terminal failures; the
    // review is never committed and packaging never runs.
    let strict_exhausted = &lines[5];
    assert_eq!(scenario_field(strict_exhausted), "strict_budget_exhausted");
    assert!(strict_exhausted
        .contains("\"settle\":{\"kind\":\"fail_closed\",\"reason\":\"budget_exhausted\"}"));
    assert!(strict_exhausted.contains("\"status\":\"failed\""));
    assert_eq!(
        count(strict_exhausted, "\"phase\":\"review_feedback\""),
        2,
        "review executed twice"
    );
    assert_eq!(
        count(strict_exhausted, "\"phase\":\"packaging_release\""),
        0,
        "packaging never runs"
    );
    assert!(
        strict_exhausted.contains("\"revision\"],\"executions\":"),
        "the committed set must END at revision — review_feedback is never committed"
    );

    let strict_untargeted = &lines[6];
    assert_eq!(scenario_field(strict_untargeted), "strict_no_target");
    assert!(strict_untargeted
        .contains("\"settle\":{\"kind\":\"fail_closed\",\"reason\":\"no_usable_target\"}"));
    assert!(strict_untargeted.contains("\"status\":\"failed\""));
    assert_eq!(count(strict_untargeted, "\"phase\":\"review_feedback\""), 1);
    assert_eq!(
        count(strict_untargeted, "\"phase\":\"packaging_release\""),
        0
    );
}

#[test]
fn durable_checkpoint_fork_replays_the_whole_suite_without_reexecution() {
    let root = project(SOURCE);
    let first = sema_runtime::run_project(&root).unwrap();
    let baseline = first.main_result.display();

    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let journal = circuit_journal(&root, &run_id);
    assert_eq!(
        count(&journal, "\"kind\":\"work.started\""),
        TOTAL_AGENT_CALLS
    );
    assert_eq!(count(&journal, "\"kind\":\"work.memo_hit\""), 0);

    // Process-restart analog: fork the immutable terminal run from its final
    // checkpoint. The new run replays every committed phase from its
    // content-keyed memo — byte-identical output, ZERO re-executed leaves.
    let before = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .into_iter()
        .collect::<BTreeSet<_>>();
    let checkpoint = sema_runtime::list_circuit_checkpoints(&root, &run_id)
        .unwrap()
        .pop()
        .expect("completed suite publishes a checkpoint");
    let forked = sema_runtime::fork_circuit_project(&root, &run_id, &checkpoint.key).unwrap();
    assert_eq!(forked.main_result.display(), baseline);
    let after = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .into_iter()
        .collect::<BTreeSet<_>>();
    let mut added = after.difference(&before);
    let forked_run_id = added.next().expect("fork publishes one circuit run");
    assert!(
        added.next().is_none(),
        "fork publishes exactly one circuit run"
    );
    let journal = circuit_journal(&root, forked_run_id);
    assert_eq!(
        count(&journal, "\"kind\":\"work.started\""),
        0,
        "fork must not re-execute any committed phase"
    );
    assert_eq!(
        count(&journal, "\"kind\":\"work.memo_hit\""),
        TOTAL_AGENT_CALLS
    );
}
