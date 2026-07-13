use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[test]
fn cli_reports_the_runtime_dependency_journal_capability() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-journal-availability");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> int !{}:\n    return 42\n",
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_sema"))
        .args(["run", root.to_str().unwrap()])
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    if sema_runtime::JOURNAL_AVAILABLE {
        assert!(stderr.contains("completed; journal at "), "{stderr}");
        assert!(root.join(".sema/runs").is_dir());
    } else {
        assert!(
            stderr.contains("completed; journaling disabled at compile time"),
            "{stderr}"
        );
        assert!(!root.join(".sema").exists());
    }
}
