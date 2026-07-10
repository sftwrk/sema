//! End-to-end gate for semantic operations + pipelines (§5.30): the `~`
//! subscript/comparison, the `semantic` namespace verbs, and a `with
//! pipeline(...)` with pre/post processors + self-repair-to-exhaustion all run.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/semantic")
}

fn run(src: &str) -> Result<String, String> {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut hash);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("semantic")
        .join(format!("p{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|outcome| outcome.main_result.display())
}

#[test]
fn semantic_program_runs() {
    let outcome = sema_runtime::run_project(&fixture()).expect("semantic program runs");
    assert_eq!(outcome.project, "semantic");
    assert!(outcome.journal_path.exists());
}

#[test]
fn semantic_operations_preserve_text_beyond_diagnostic_limits() {
    let result = run(
        "def main() -> bool !{model.invoke}:\n    s = \"ab\".repeat(40000)\n    out = semantic.combine(s, \"TAIL\")\n    return len(out) == len(s) + 5 and out.endswith(\"TAIL\")\n",
    )
    .unwrap();
    assert_eq!(result, "true");
}

#[test]
fn semantic_operations_reject_inputs_over_their_explicit_limit() {
    let error = run(
        "def main() -> str !{model.invoke}:\n    s = \"x\".repeat(1048577)\n    return semantic.summarize(s, \"briefly\")\n",
    )
    .unwrap_err();
    assert!(error.contains("SemanticInputError"), "{error}");
    assert!(error.contains("1048576-byte"), "{error}");
}
