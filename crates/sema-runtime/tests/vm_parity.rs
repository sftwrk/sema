//! The bytecode VM must produce results identical to the tree-walker (§5.36).
//! The VM is an optimization, never a semantics change — this gates that.

use std::path::PathBuf;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

#[test]
fn vm_matches_tree_walker_on_calc() {
    let dir = fixtures().join("vm_calc");
    let tree = sema_runtime::run_project_vm(&dir, false).expect("tree-walker run");
    let vm = sema_runtime::run_project_vm(&dir, true).expect("vm run");
    assert_eq!(
        tree.main_result.display(),
        vm.main_result.display(),
        "VM diverged from tree-walker"
    );
    // And the known-correct value: 111 (collatz 27) + 328350 (sum_squares 100) + 32 (dot).
    assert_eq!(vm.main_result.display(), "328493");
}

#[test]
fn vm_matches_tree_walker_on_examples() {
    // Whole real programs must produce the same main result under both engines.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for proj in ["graphrag", "semantic-library", "finops-ledger"] {
        let dir = root.join(proj);
        let tree = sema_runtime::run_project_vm(&dir, false)
            .unwrap_or_else(|e| panic!("{proj} tree: {e}"));
        let vm =
            sema_runtime::run_project_vm(&dir, true).unwrap_or_else(|e| panic!("{proj} vm: {e}"));
        assert_eq!(
            tree.main_result.display(),
            vm.main_result.display(),
            "{proj}: VM diverged"
        );
    }
}
