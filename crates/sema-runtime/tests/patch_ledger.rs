//! §5.11 durable patch ledger — the three-way `[heal] apply` switch and the
//! versioned overlay that makes self-heal patches survive a restart.
//!
//! - `staged`     — no live patching (denied).
//! - `live`       — in-process hot-swap, EPHEMERAL: no ledger, a fresh load runs
//!                  the base source (so tests/programs are never perturbed).
//! - `persistent` — hot-swap + durable ledger under `.sema/patches/`, replayed
//!                  at every subsequent load (survives restart). `code.revert()`
//!                  durably clears the overlay.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A greeting whose body a run rewrites, plus a `main` that patches it once.
const APP: &str = "\
def greeting(tag: str) -> str !{}:
    return \"v1\"
def main() -> None !{code.patch}:
    if greeting(\"\") == \"v1\":
        code.hotpatch(\"def greeting(tag: str) -> str:\\n    return \\\"v2\\\"\")
";

fn project(apply: &str) -> PathBuf {
    let mut h = DefaultHasher::new();
    (apply, NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ledger").join(format!("l{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), APP).unwrap();
    fs::write(root.join("sema.toml"), format!("[package]\nname = \"l\"\n[heal]\napply = \"{apply}\"\n[journal]\nlevel = \"audit\"\n")).unwrap();
    root
}

/// Reload the project (simulating a restart) and read `greeting` after any
/// ledger replay at load.
fn greeting_after_reload(root: &PathBuf) -> String {
    let mut s = sema_runtime::Session::load(root).expect("reload");
    s.call_str("main", "greeting", "x").expect("call greeting")
}

#[test]
fn persistent_patch_survives_restart() {
    let root = project("persistent");
    // Run 1: main hot-patches greeting → v2 and it is written to the ledger.
    sema_runtime::run_project(&root).expect("run 1");
    assert!(root.join(".sema/patches/ledger.jsonl").exists(), "a durable ledger was written");
    // Restart (fresh load): the ledger replays, so greeting is v2 from the start.
    assert_eq!(greeting_after_reload(&root), "v2", "patch survived the restart");
}

#[test]
fn live_is_ephemeral_no_ledger() {
    let root = project("live");
    sema_runtime::run_project(&root).expect("run");
    // In-process only: nothing persisted.
    assert!(!root.join(".sema/patches").exists(), "live writes no ledger");
    // A fresh load runs the base source — the patch did not survive.
    assert_eq!(greeting_after_reload(&root), "v1", "live is not durable");
}

#[test]
fn revert_durably_clears_the_overlay() {
    let root = project("persistent");
    sema_runtime::run_project(&root).expect("run 1 (persist)");
    assert_eq!(greeting_after_reload(&root), "v2");
    // A run that calls code.revert() appends a revert marker to the ledger.
    fs::write(
        root.join("src/main.sema"),
        "def greeting(tag: str) -> str !{}:\n    return \"v1\"\ndef main() -> None !{code.patch}:\n    code.revert()\n",
    )
    .unwrap();
    sema_runtime::run_project(&root).expect("run 2 (revert)");
    // Next load runs the base source again.
    assert_eq!(greeting_after_reload(&root), "v1", "revert restores base");
}

#[test]
fn ledger_is_hash_chained() {
    let root = project("persistent");
    sema_runtime::run_project(&root).expect("run");
    let index = fs::read_to_string(root.join(".sema/patches/ledger.jsonl")).unwrap();
    let line = index.lines().next().expect("one ledger record");
    assert!(line.contains("\"kind\":\"patch\""));
    assert!(line.contains("\"id\":\"p0001-"), "stable, ordered patch id");
    assert!(line.contains("\"module\":\"main\"") && line.contains("\"functions\":\"greeting\""));
    assert!(line.contains("\"hash\":\"") && line.contains("\"prev\":\""), "tamper-evident chain");
}

#[test]
fn staged_default_never_persists() {
    let root = project("staged");
    // Hot-patching is denied under staged, so the run errors and nothing persists.
    let _ = sema_runtime::run_project(&root);
    assert!(!root.join(".sema/patches").exists(), "staged writes no ledger");
}
