//! Prompt-composition debugging (§5.14): a rendered `Prompt` exposes its roles,
//! token estimate, composition warnings, and a debug view — so wrong/duplicated
//! prompts are caught before a model call.

use std::fs;
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("prompt{}", src.len()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn prompt_exposes_roles_and_validity() {
    let out = run(
        "template p(q: str) -> Prompt[str]:\n    role system:\n        text \"You are helpful.\"\n    role user:\n        text f\"Q: {q}\"\n\ndef main() -> str !{}:\n    x = p(\"hi\")\n    return str(x.roles) + \" valid=\" + str(x.valid)\n",
    )
    .unwrap();
    assert!(out.contains("system"), "{out}");
    assert!(out.contains("user"), "{out}");
    assert!(out.contains("valid=true"), "{out}");
}

#[test]
fn split_system_block_is_flagged() {
    let out = run(
        "template p() -> Prompt[str]:\n    role system:\n        text \"a\"\n    role user:\n        text \"b\"\n    role system:\n        text \"c\"\n\ndef main() -> str !{}:\n    x = p()\n    return \"valid=\" + str(x.valid) + \" warns=\" + str(len(x.warnings))\n",
    )
    .unwrap();
    assert!(out.contains("valid=false"), "{out}");
    assert!(out.contains("warns=1"), "{out}");
}
