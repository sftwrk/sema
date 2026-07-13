//! LLM token streaming (§5.25): `generate_stream` emits the completion in chunks
//! (live) and returns the chunk list; joined it equals `generate`. Exercised on
//! the deterministic mock path (no model needed).

use std::fs;
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("strm{}", src.len()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn stream_chunks_join_to_full_completion() {
    // The streamed chunks, joined, equal the one-shot generation.
    let out = run(
        "def main() -> str !{model.invoke}:\n    chunks = generate_stream(\"hello there world\", 16)\n    full = generate(\"hello there world\", 16)\n    return \"joined==full:\" + str(\"\".join(chunks) == full) + \" n>0:\" + str(len(chunks) > 0)\n",
    )
    .unwrap();
    assert!(out.contains("joined==full:true"), "{out}");
    assert!(out.contains("n>0:true"), "{out}");
}
