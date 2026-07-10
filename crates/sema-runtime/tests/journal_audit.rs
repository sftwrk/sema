//! §6.5 audit journal: configurable presets, ISO-8601 timestamps, run-boundary
//! (period-of-use) records, structured decision records, tamper-evident hash
//! chaining, and the supervision/heal escalation trail (restart → heal gauntlet
//! → fallback). Grounds the EU AI Act Art. 12 record-keeping story end-to-end.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Run a project (given `main.sema` + a journal level) and return the journal
/// lines. `main` must recover (fallback) so the run completes. Each call gets a
/// unique dir so parallel tests never share a project root.
fn run_with(level: &str, main: &str) -> Vec<String> {
    let mut h = DefaultHasher::new();
    (level, main).hash(&mut h);
    let uniq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("journal")
        .join(format!("j{:x}_{uniq}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), main).unwrap();
    fs::write(
        root.join("sema.toml"),
        format!("[package]\nname = \"j\"\n[journal]\nlevel = \"{level}\"\n"),
    )
    .unwrap();
    let outcome = sema_runtime::run_project(&root).expect("run");
    fs::read_to_string(&outcome.journal_path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn has(lines: &[String], needle: &str) -> bool {
    lines.iter().any(|l| l.contains(needle))
}
fn count(lines: &[String], needle: &str) -> usize {
    lines.iter().filter(|l| l.contains(needle)).count()
}

const HELLO: &str = "def main() -> None:\n    print(\"hi\")\n";

// A supervised region that fails deterministically (division by zero), restarts,
// runs the heal gauntlet, then recovers via fallback.
const SUPERVISED: &str = "\
def risky() -> int !{code.patch}:
    return 1 / (3 - 3)
def main() -> None !{code.patch}:
    supervise batch:
        restart limit=2, window=\"120s\"
        fallback 0
        heal budget=1, window=\"24h\", scope=patch:
            require passes(pre_patch_assure)
            require replay(failing_trace)
            rollout shadow -> canary -> full
        print(risky())
    print(\"recovered\")
";

// Same, but with gates that hold — the patch is accepted.
const SUPERVISED_OK: &str = "\
def risky() -> int !{code.patch}:
    return 1 / (3 - 3)
def main() -> None !{code.patch}:
    supervise batch:
        restart limit=1, window=\"60s\"
        fallback 0
        heal budget=1, window=\"24h\", scope=patch:
            require true
            require 1 < 2
            rollout shadow -> canary -> full
        print(risky())
    print(\"recovered\")
";

// ---- presets --------------------------------------------------------------

#[test]
fn off_writes_nothing() {
    let lines = run_with("off", HELLO);
    assert!(lines.is_empty(), "off writes no records, got {lines:?}");
}

#[test]
fn minimal_has_base_events_and_integrity_but_no_decisions_or_boundaries() {
    let lines = run_with("minimal", HELLO);
    assert!(!lines.is_empty(), "minimal still records the base trail");
    assert!(
        has(&lines, "\"seq\":"),
        "every record carries a monotonic seq"
    );
    assert!(
        !has(&lines, "\"kind\":\"decision\""),
        "no decision records at minimal"
    );
    assert!(
        !has(&lines, "\"kind\":\"run.start\""),
        "no run boundaries at minimal"
    );
    assert!(
        has(&lines, "\"hash\":"),
        "integrity is mandatory at every emitted level"
    );
}

#[test]
fn standard_adds_boundaries_iso_time_and_mandatory_integrity() {
    let lines = run_with("standard", HELLO);
    assert!(has(&lines, "\"kind\":\"run.start\""), "period-of-use start");
    assert!(has(&lines, "\"kind\":\"run.end\""), "period-of-use end");
    assert!(has(&lines, "\"outcome\":\"ok\""));
    assert!(
        has(&lines, "\"time\":\"20"),
        "ISO-8601 timestamp present (20xx-...)"
    );
    assert!(
        has(&lines, "\"hash\":"),
        "standard records remain tamper-evident"
    );
}

#[test]
fn audit_adds_full_header_on_the_mandatory_hash_chain() {
    let lines = run_with("audit", HELLO);
    assert!(has(&lines, "\"hash\":"), "audit hash-chains every record");
    // The run.start doubles as the compliance header.
    let start = lines
        .iter()
        .find(|l| l.contains("\"kind\":\"run.start\""))
        .expect("run.start");
    assert!(start.contains("\"level\":\"audit\""));
    assert!(
        start.contains("\"retention_days\":186"),
        "EU AI Act Art. 26(6) >= 6 months: {start}"
    );
    assert!(start.contains("\"run_id\":\"run-"));
    assert!(start.contains("\"sema_version\":"));
}

#[test]
fn hash_chain_links_each_record_to_the_prior() {
    let lines = run_with("audit", HELLO);
    // Every record after the first must name the previous record's hash.
    let mut prev: Option<String> = None;
    for l in &lines {
        let hash = extract(l, "\"hash\":\"");
        let p = extract(l, "\"prev\":\"");
        if let (Some(prev_hash), Some(p)) = (&prev, &p) {
            assert_eq!(prev_hash, p, "prev must equal the prior record's hash");
        }
        prev = hash;
    }
    assert!(prev.is_some(), "at least one hashed record");
}

// ---- decision records -----------------------------------------------------

#[test]
fn model_invocation_is_a_decision() {
    // The heal step invokes the model; the invocation is journaled as a decision.
    let lines = run_with("standard", SUPERVISED);
    assert!(
        has(&lines, "\"decision\":\"model.invoke\""),
        "model call recorded as a decision"
    );
    assert!(has(&lines, "\"model\":"), "with the model id");
}

#[test]
fn restart_heal_fallback_escalation_trail() {
    let lines = run_with("standard", SUPERVISED);
    // Restart-first: two restart decisions before escalating.
    assert_eq!(
        count(&lines, "\"decision\":\"restart\""),
        2,
        "restart limit=2 → two restarts"
    );
    // Heal gauntlet ran: attempt + each gate + a verdict.
    assert!(has(&lines, "\"decision\":\"heal\""), "heal attempt");
    assert!(has(&lines, "\"decision\":\"heal.gate\""), "gates evaluated");
    assert!(
        has(&lines, "passes(pre_patch_assure)"),
        "the gate expression is recorded"
    );
    // These gates fail (extern stub) → patch rejected → safe fallback.
    assert!(
        has(&lines, "\"verdict\":\"rejected\""),
        "unproven patch is rejected"
    );
    assert!(
        has(&lines, "\"decision\":\"fallback\""),
        "recovered via fallback"
    );
    assert!(
        !has(&lines, "\"kind\":\"modification\""),
        "no modification when the gauntlet fails"
    );
}

#[test]
fn accepted_heal_records_a_substantial_modification() {
    let lines = run_with("audit", SUPERVISED_OK);
    // All gates hold → the patch is an accepted substantial modification (Art. 12(a)).
    let m = lines
        .iter()
        .find(|l| l.contains("\"kind\":\"modification\""))
        .expect("modification record");
    assert!(m.contains("\"what\":\"heal.patch\""));
    assert!(m.contains("\"verdict\":\"accepted\""));
    assert!(
        m.contains("\"status\":\"staged\""),
        "staged for the external apply path"
    );
    // Rollout is staged shadow → canary → full.
    assert!(has(&lines, "\"stage\":\"shadow\""));
    assert!(has(&lines, "\"stage\":\"canary\""));
    assert!(has(&lines, "\"stage\":\"full\""));
}

fn extract(line: &str, key: &str) -> Option<String> {
    let i = line.find(key)? + key.len();
    let rest = &line[i..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}
