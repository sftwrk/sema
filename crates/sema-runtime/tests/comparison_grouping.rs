//! Comparison chains must not consume explicitly parenthesized boolean results.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(source: &str, vm: bool) -> Result<String, String> {
    let mut hash = DefaultHasher::new();
    (source, vm).hash(&mut hash);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("comparison-grouping")
        .join(format!("case-{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn grouped_results_and_true_chains_have_distinct_semantics() {
    let source = "def main() -> any !{}:\n    a = QQ(1, 2)\n    b = QQ(2, 3)\n    expected = true\n    return ((true != true) == false, (a != b) == expected, (a != b) != expected, ((a != b) == expected) == true, 0 < 1 < 2, not (0 < 2 < 1), 1 == 1 == 1, 1 == 1 != 1)\n";
    for vm in [false, true] {
        assert_eq!(
            run(source, vm).unwrap(),
            "(true, true, false, true, true, true, true, false)",
            "vm={vm}"
        );
    }
}
