//! Native long-stream processing (§5.37): fold/compaction, search, map run and
//! produce bounded, deterministic results — under both engines.

use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stream")
}

#[test]
fn stream_ops_run_and_bound() {
    // main() returns 3 iff: digest is bounded by the budget, search returns k
    // windows, and map produced per-window results.
    let out = sema_runtime::run_project(&fixture()).expect("stream program runs");
    assert_eq!(out.main_result.display(), "3");
}

#[test]
fn stream_vm_parity() {
    let tree = sema_runtime::run_project_vm(&fixture(), false).expect("tree");
    let vm = sema_runtime::run_project_vm(&fixture(), true).expect("vm");
    assert_eq!(tree.main_result.display(), vm.main_result.display());
}
