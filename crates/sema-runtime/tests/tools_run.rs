//! Native tool calling (§5.41): schema introspection + the agentic loop execute
//! real Sema functions and return a final answer with a trace. Deterministic
//! (mock policy), and identical under both engines.

use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tools")
}

#[test]
fn tool_calling_loop() {
    // main() returns 4 iff: schema has 2 tools, the loop ends "final", the answer
    // reflects the real tool result, and exactly one tool call was traced.
    let out = sema_runtime::run_project(&fixture()).expect("tools program runs");
    assert_eq!(out.main_result.display(), "4");
}

#[test]
fn tool_calling_vm_parity() {
    let tree = sema_runtime::run_project_vm(&fixture(), false).expect("tree");
    let vm = sema_runtime::run_project_vm(&fixture(), true).expect("vm");
    assert_eq!(tree.main_result.display(), vm.main_result.display());
}
