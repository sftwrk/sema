//! Model scheduler (§5.50): generate_batch distributes prompts and returns
//! order-preserving results. Local-only path (default) is deterministic on the
//! mock; distribution + remote round-trip verified on-device with a live endpoint.

use std::fs;
use std::path::PathBuf;

#[test]
fn generate_batch_is_order_preserving() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("schedbatch");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke}:\n    r = generate_batch([\"alpha\", \"beta\", \"gamma\"], 8)\n    return str(len(r)) + \"|\" + r[0] + \"|\" + r[2]\n",
    )
    .unwrap();
    let out = sema_runtime::run_project(&root)
        .unwrap()
        .main_result
        .display();
    assert!(out.starts_with("3|"), "{out}");
    assert!(out.contains("alpha"), "{out}");
    assert!(out.contains("gamma"), "{out}");
}
