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
    (
        apply,
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    )
        .hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("ledger")
        .join(format!("l{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), APP).unwrap();
    fs::write(
        root.join("sema.toml"),
        format!(
            "[package]\nname = \"l\"\n[heal]\napply = \"{apply}\"\n[journal]\nlevel = \"audit\"\n"
        ),
    )
    .unwrap();
    root
}

/// Reload the project (simulating a restart) and read `greeting` after any
/// ledger replay at load.
fn greeting_after_reload(root: &PathBuf) -> String {
    let mut s = sema_runtime::Session::load(root).expect("reload");
    s.call_str("main", "greeting", "x").expect("call greeting")
}

fn persisted_paths(root: &PathBuf) -> (PathBuf, PathBuf) {
    sema_runtime::run_project(root).expect("persist patch");
    let dir = root.join(".sema/patches");
    let source = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.extension()
                .is_some_and(|extension| extension == "sema")
        })
        .expect("patch source");
    (dir.join("ledger.jsonl"), source)
}

fn load_error(root: &PathBuf) -> String {
    match sema_runtime::Session::load(root) {
        Ok(_) => panic!("corrupt patch overlay loaded"),
        Err(error) => error,
    }
}

#[test]
fn persistent_patch_survives_restart() {
    let root = project("persistent");
    // Run 1: main hot-patches greeting → v2 and it is written to the ledger.
    sema_runtime::run_project(&root).expect("run 1");
    assert!(
        root.join(".sema/patches/ledger.jsonl").exists(),
        "a durable ledger was written"
    );
    // Restart (fresh load): the ledger replays, so greeting is v2 from the start.
    assert_eq!(
        greeting_after_reload(&root),
        "v2",
        "patch survived the restart"
    );
}

#[test]
fn snapshot_provenance_pins_replayed_patch_lineage_without_claiming_an_ast_digest() {
    let root = project("persistent");
    sema_runtime::run_project(&root).expect("persist patch");
    let config = fs::read_to_string(root.join("sema.toml")).unwrap();
    fs::write(
        root.join("sema.toml"),
        config.replace(
            "[journal]\nlevel = \"audit\"\n",
            "[journal]\nlevel = \"audit\"\nsource_capture = true\n",
        ),
    )
    .unwrap();

    let mut session = sema_runtime::Session::load(&root).expect("replay with snapshot");
    assert_eq!(session.call_str("main", "greeting", "x").unwrap(), "v2");
    session.close().unwrap();
    let manifest_path = fs::read_dir(root.join(".sema/runs"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("manifest.json"))
        .find(|path| {
            fs::read_to_string(path)
                .map(|manifest| manifest.contains("\"source_snapshot\""))
                .unwrap_or(false)
        })
        .expect("snapshot manifest");
    let manifest = fs::read_to_string(&manifest_path).unwrap();
    assert!(manifest.contains("\"availability\":\"verified_at_publication\""));
    assert!(manifest.contains("\"count\":1,\"patch_ids\":[\"p0001-"));
    assert!(manifest.contains("\"availability\":\"unavailable_after_patch_overlay\""));
    assert!(manifest
        .contains("\"base_ast\":{\"availability\":\"unavailable_no_canonical_serialization\""));
    // The effective overlay is captured as its own entry: `patch:<id>` origin
    // under a `<module>@<id>` label, alongside the base `file` text.
    let index = fs::read_to_string(
        manifest_path
            .parent()
            .unwrap()
            .join("sources/index.json"),
    )
    .unwrap();
    assert!(index.contains("\"origin\":\"patch:p0001-"), "{index}");
    assert!(index.contains("\"module_id\":\"main@p0001-"), "{index}");
    assert!(index.contains("\"origin\":\"file\""), "{index}");
    assert!(index.contains("\"origin\":\"stdlib\""), "{index}");
}

#[test]
fn live_is_ephemeral_no_ledger() {
    let root = project("live");
    sema_runtime::run_project(&root).expect("run");
    // In-process only: nothing persisted.
    assert!(
        !root.join(".sema/patches").exists(),
        "live writes no ledger"
    );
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
    assert!(line.contains("\"format\":\"sema.patch-ledger/v1\""));
    assert!(line.contains("\"kind\":\"patch\""));
    assert!(line.contains("\"id\":\"p0001-"), "stable, ordered patch id");
    assert!(line.contains("\"module\":\"main\"") && line.contains("\"functions\":[\"greeting\"]"));
    assert!(line.contains("\"source_sha256\":\"") && line.contains("\"source_bytes\":"));
    assert_eq!(line.matches("\"hash\":\"").count(), 1);
    assert!(line.contains("\"prev\":\""), "tamper-evident SHA-256 chain");
}

#[test]
fn staged_default_never_persists() {
    let root = project("staged");
    // Hot-patching is denied under staged, so the run errors and nothing persists.
    let _ = sema_runtime::run_project(&root);
    assert!(
        !root.join(".sema/patches").exists(),
        "staged writes no ledger"
    );
}

#[test]
fn mutated_patch_source_fails_digest_verification() {
    let root = project("persistent");
    let (_, source) = persisted_paths(&root);
    let original = fs::read_to_string(&source).unwrap();
    let changed = original.replace("v2", "v3");
    assert_eq!(changed.len(), original.len());
    fs::write(source, changed).unwrap();
    assert!(load_error(&root).contains("source SHA-256 mismatch"));
}

#[test]
fn mutated_chain_hash_aborts_replay() {
    let root = project("persistent");
    let (ledger, _) = persisted_paths(&root);
    let mut index = fs::read_to_string(&ledger).unwrap();
    let start = index.find("\"hash\":\"").unwrap() + "\"hash\":\"".len();
    index.replace_range(
        start..start + 1,
        if &index[start..start + 1] == "0" {
            "1"
        } else {
            "0"
        },
    );
    fs::write(ledger, index).unwrap();
    assert!(load_error(&root).contains("SHA-256 mismatch"));
}

#[test]
fn truncated_ledger_aborts_replay() {
    let root = project("persistent");
    let (ledger, _) = persisted_paths(&root);
    let mut index = fs::read(&ledger).unwrap();
    assert_eq!(index.pop(), Some(b'\n'));
    fs::write(ledger, index).unwrap();
    assert!(load_error(&root).contains("truncated"));
}

#[test]
fn sequence_gap_aborts_replay() {
    let root = project("persistent");
    let (ledger, _) = persisted_paths(&root);
    let index = fs::read_to_string(&ledger)
        .unwrap()
        .replace("\"seq\":1", "\"seq\":2");
    fs::write(ledger, index).unwrap();
    assert!(load_error(&root).contains("sequence gap"));
}

#[test]
fn oversized_ledger_aborts_before_parsing() {
    let root = project("persistent");
    let (ledger, _) = persisted_paths(&root);
    fs::write(ledger, vec![b' '; 4 * 1024 * 1024 + 1]).unwrap();
    assert!(load_error(&root).contains("4194304-byte limit"));
}

#[test]
fn legacy_unverifiable_ledger_is_rejected() {
    let root = project("persistent");
    let (ledger, _) = persisted_paths(&root);
    fs::write(
        ledger,
        b"{\"seq\":1,\"kind\":\"patch\",\"hash\":\"0000000000000000\"}\n",
    )
    .unwrap();
    let error = load_error(&root);
    assert!(error.contains("64 lowercase hex digits") || error.contains("missing field"));
}

#[cfg(unix)]
#[test]
fn external_symlink_patch_source_is_rejected() {
    use std::os::unix::fs::symlink;

    let root = project("persistent");
    let (_, source) = persisted_paths(&root);
    let external = root.join("external.sema");
    fs::write(&external, fs::read(&source).unwrap()).unwrap();
    fs::remove_file(&source).unwrap();
    symlink(&external, &source).unwrap();
    assert!(load_error(&root).contains("regular file"));
}

#[cfg(unix)]
#[test]
fn external_hardlink_patch_source_is_rejected() {
    let root = project("persistent");
    let (_, source) = persisted_paths(&root);
    let external = root.join("external.sema");
    fs::write(&external, fs::read(&source).unwrap()).unwrap();
    fs::remove_file(&source).unwrap();
    fs::hard_link(&external, &source).unwrap();
    assert!(load_error(&root).contains("unexpected hard links"));
}
