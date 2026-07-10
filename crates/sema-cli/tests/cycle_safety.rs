//! Mutable aggregate graphs stay acyclic, so every observer can remain bounded.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cycle-safety")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run(source: &str) -> (bool, String) {
    let root = project(source);
    let output = Command::new(env!("CARGO_BIN_EXE_sema"))
        .env("SEMA_STRICT", "1")
        .arg("run")
        .arg(&root)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = fs::remove_dir_all(root);
    (output.status.success(), text)
}

#[test]
fn direct_and_indirect_cycles_fail_with_typed_errors() {
    for source in [
        "def main() -> int !{}:\n    mut xs = []\n    xs.append(xs)\n    return 1\n",
        "def main() -> int !{}:\n    mut xs = [None]\n    xs[0] = xs\n    return 1\n",
        "def main() -> int !{}:\n    d = dict([])\n    d.set(\"self\", d)\n    return 1\n",
        "struct Box:\n    value: any\n\ndef main() -> int !{}:\n    b = Box(value=None)\n    b.value = b\n    return 1\n",
        "def main() -> int !{}:\n    mut xs = []\n    d = dict([])\n    xs.append(d)\n    d.set(\"back\", xs)\n    return 1\n",
    ] {
        let (success, output) = run(source);
        assert!(!success, "cyclic value graph was accepted: {output}");
        assert!(output.contains("CycleError"), "expected CycleError: {output}");
    }
}

#[test]
fn shared_acyclic_subgraphs_remain_valid() {
    let source = "def main() -> None !{}:\n    child = [1]\n    mut xs = []\n    xs.append(child)\n    xs.append(child)\n    if len(xs) == 2:\n        print(\"shared-dag-ok\")\n";
    let (success, output) = run(source);
    assert!(success, "shared DAG was rejected: {output}");
    assert!(
        output.contains("shared-dag-ok"),
        "unexpected result: {output}"
    );
}
