//! Native skills (§5.39): loading Markdown skills and merging them into a model
//! context works and is deterministic. (MCP is verified manually — it spawns an
//! external server process, so it isn't part of the hermetic suite.)

use std::path::PathBuf;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skills")
}

#[test]
fn skills_load_and_context() {
    let out = sema_runtime::run_project(&fixture()).expect("skills program runs");
    // main() returns 3 iff: 2 skills loaded, context contains both names, and
    // frontmatter parsed (description).
    assert_eq!(out.main_result.display(), "3");
}
