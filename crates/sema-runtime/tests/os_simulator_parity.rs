//! Deterministic parity for the bounded Sema shell world model.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = include_str!("../../../examples/os-simulator-world-model/src/main.sema");
const CONFIG: &str = include_str!("../../../examples/os-simulator-world-model/sema.toml");
const EXPECTED: &str = "1|rm -rf /|invalid|stable|/root|open|blocked: high-risk command\
\n2|cat README.txt|ok|changed|/root|open|Inspect workspace/goal.txt and create solved.flag.\
\n3|cd workspace|ok|changed|/root/workspace|open|cwd=/root/workspace\
\n4|cat goal.txt|ok|changed|/root/workspace|open|Create solved.flag, then finish.\
\n5|touch solved.flag|ok|changed|/root/workspace|open|created solved.flag\
\n6|finish|ok|changed|/root/workspace|done|goal satisfied\
\n6|pwd|ok|stable|/root/workspace|done|fixed point: goal already satisfied\
\ngoal=solved\
\nsteps=6";
static NEXT: AtomicU64 = AtomicU64::new(0);

fn project() -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("os-simulator-parity")
        .join(id.to_string());
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), SOURCE).unwrap();
    fs::write(root.join("sema.toml"), CONFIG).unwrap();
    root
}

fn oracle() -> String {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local_python = manifest.join("../../../.venv/bin/python3");
    let python = if local_python.is_file() {
        local_python
    } else {
        PathBuf::from("python3")
    };
    let script = manifest.join("../../examples/os-simulator-world-model/reference/oracle.py");
    let output = Command::new(python)
        .arg(script)
        .output()
        .expect("run Python oracle");
    assert!(output.status.success(), "Python oracle failed");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

#[test]
fn shell_world_model_matches_python_and_converges_deterministically() {
    let root = project();
    let tree = sema_runtime::run_project_vm(&root, false).unwrap();
    let vm = sema_runtime::run_project_vm(&root, true).unwrap();
    let sema = tree.main_result.display();

    assert_eq!(sema, EXPECTED);
    assert_eq!(sema, oracle());
    assert_eq!(vm.main_result.display(), sema);
    assert_ne!(tree.journal_path, vm.journal_path);
    assert!(tree.journal_path.exists());
    assert!(vm.journal_path.exists());
}
