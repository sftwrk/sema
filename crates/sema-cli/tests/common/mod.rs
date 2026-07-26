//! Helpers shared by this crate's integration tests.
//!
//! Mirrors `sema-runtime/tests/common/mod.rs` so the repository has one idiom
//! for "scratch fixture that survives a concurrent `cargo test`", not two.

// Each test binary links only the part of this module it needs.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Scratch root for one test, unique across concurrent processes *and* threads.
///
/// `CARGO_TARGET_TMPDIR` is a single directory shared by every `cargo test`
/// invocation in this project directory, so a fixed fixture name lets one run's
/// `remove_dir_all` delete another run's live project mid-execution. That is
/// the exact cause of the `.sema/runs/*/journal.jsonl` ENOENT failures this
/// helper exists to prevent.
///
/// Two discriminators are required and neither is sufficient alone:
/// [`std::process::id`] separates overlapping `cargo test` processes, and
/// `SERIAL` — one counter per test binary — separates the `#[test]`s that
/// libtest runs on parallel threads.
///
/// `label` only groups one binary's fixtures under a readable parent. Callers
/// whose assertions quote the fixture path append their own leaf to the
/// returned root, which keeps that leaf the last component before `src/`.
///
/// The root is emptied on the way out: pids recycle and `target/tmp` is never
/// swept, so reusing the pid/serial pair across runs is what keeps disk use
/// bounded — which in turn makes clearing the stale directory mandatory.
pub fn fixture_root(label: &str) -> PathBuf {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(label)
        .join(format!(
            "{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&root);
    root
}
