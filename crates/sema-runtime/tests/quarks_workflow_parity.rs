//! Bounded parity for one Quarks generate-review-repair-checkpoint workflow.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = include_str!("../../../examples/quarks-workflow-engine/src/main.sema");
const CONFIG: &str = include_str!("../../../examples/quarks-workflow-engine/sema.toml");
const MAIN: &str = "def main() -> str !{}:\n    return render(run_workflow(2, false))";
const EXPECTED: &str = "1|generate|draft:v0\
\n2|review|iterate|frontier=repair\
\n3|repair|draft:v1|fix=add evidence\
\n4|checkpoint|cp1@v1\
\n5|review|iterate|frontier=repair\
\n6|repair|draft:v2|fix=add evidence\
\n7|checkpoint|cp2@v2\
\n8|review|approve|v2\
\nstatus=approved\
\nloops=2/2\
\ncheckpoints=cp1@v1,cp2@v2";
static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("quarks-workflow-parity")
        .join(id.to_string());
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    fs::write(root.join("sema.toml"), CONFIG).unwrap();
    root
}

fn oracle(max_loops: u8, invalid_target: bool) -> String {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local_python = manifest.join("../../../.venv/bin/python3");
    let python = if local_python.is_file() {
        local_python
    } else {
        PathBuf::from("python3")
    };
    let script = manifest.join("../../examples/quarks-workflow-engine/reference/oracle.py");
    let mut command = Command::new(python);
    command
        .arg(script)
        .arg("--max-loops")
        .arg(max_loops.to_string());
    if invalid_target {
        command.arg("--invalid-target");
    }
    let output = command.output().expect("run pinned Python oracle");
    assert!(output.status.success(), "Python oracle failed");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn scenario(call: &str) -> String {
    assert_eq!(SOURCE.matches(MAIN).count(), 1);
    SOURCE.replace(
        MAIN,
        &format!("def main() -> str !{{}}:\n    return render({call})"),
    )
}

fn event_count(output: &str) -> usize {
    output
        .lines()
        .filter(|line| {
            line.as_bytes()
                .first()
                .is_some_and(|byte| byte.is_ascii_digit())
        })
        .count()
}

#[test]
fn workflow_matches_pinned_python_tree_walker_and_vm() {
    assert_eq!(oracle(2, false), EXPECTED);
    let root = project(SOURCE);
    let tree = sema_runtime::run_project_vm(&root, false).unwrap();
    let vm = sema_runtime::run_project_vm(&root, true).unwrap();
    assert_eq!(tree.main_result.display(), EXPECTED);
    assert_eq!(vm.main_result.display(), EXPECTED);
    assert_ne!(tree.journal_path, vm.journal_path);
}

#[test]
fn adversarial_budget_and_target_failures_are_bounded_and_loud() {
    let exhausted = sema_runtime::run_project(&project(&scenario("run_workflow(1, false)")))
        .unwrap()
        .main_result
        .display();
    assert!(exhausted.contains("status=budget_exhausted"));
    assert!(exhausted.contains("loops=1/1"));
    assert_eq!(event_count(&exhausted), 5);
    assert_eq!(exhausted, oracle(1, false));

    let invalid = sema_runtime::run_project(&project(&scenario("run_workflow(2, true)")))
        .unwrap()
        .main_result
        .display();
    assert!(invalid.contains("status=failed"));
    assert!(invalid.contains("loops=0/2"));
    assert!(invalid.contains("checkpoints=none"));
    assert_eq!(event_count(&invalid), 2);
    assert_eq!(invalid, oracle(2, true));

    let error = match sema_runtime::run_project(&project(&scenario("run_workflow(9, false)"))) {
        Ok(_) => panic!("out-of-range loop budget unexpectedly ran"),
        Err(error) => error.to_string(),
    };
    assert!(
        error.contains("ContractViolation"),
        "unexpected error: {error}"
    );
}
