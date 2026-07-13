#![cfg(feature = "no-journal")]

use std::fs;
use std::path::PathBuf;

fn project(label: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("no-journal-{label}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("sema.toml"),
        "[journal]\nlevel = \"audit\"\nsource_capture = true\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> int !{}:\n    x = 6 * 7\n    return x\n",
    )
    .unwrap();
    root
}

#[test]
fn compile_time_elision_preserves_tree_vm_results_without_artifacts() {
    let root = project("parity");
    let tree = sema_runtime::run_project_vm(&root, false).unwrap();
    let vm = sema_runtime::run_project_vm(&root, true).unwrap();

    assert_eq!(tree.main_result.display(), "42");
    assert_eq!(vm.main_result.display(), tree.main_result.display());
    assert!(!sema_runtime::JOURNAL_AVAILABLE);
    assert!(tree.journal_path().is_none());
    assert!(vm.journal_path().is_none());
    assert!(!root.join(".sema").exists());
}

#[test]
fn journal_dependent_live_debug_and_replay_fail_closed() {
    let root = project("debug");
    let debug_error = sema_runtime::debug_run_project(&root, 0).unwrap_err();
    assert!(debug_error.contains("JournalUnavailable"), "{debug_error}");

    let replay_error = sema_runtime::replay_project_against(&root, &root).unwrap_err();
    assert!(
        replay_error.contains("JournalUnavailable"),
        "{replay_error}"
    );
    assert!(!root.join(".sema").exists());
}

#[test]
fn post_construction_load_failure_leaves_no_journal_artifacts() {
    let root = project("load-failure");
    fs::write(
        root.join("src/main.sema"),
        "FAIL_DURING_LOAD = 1 // 0\n\ndef main() -> int !{}:\n    return 42\n",
    )
    .unwrap();

    let error = sema_runtime::run_project(&root)
        .err()
        .expect("top-level division by zero must fail during project loading");
    assert!(error.to_ascii_lowercase().contains("zero"), "{error}");
    assert!(!root.join(".sema").exists());
}

#[test]
fn persistent_revert_denies_before_reading_patch_storage() {
    let root = project("revert");
    fs::write(
        root.join("src/main.sema"),
        "def main() -> None !{code.patch}:\n    code.revert()\n",
    )
    .unwrap();
    let patches = root.join(".sema/patches");
    fs::create_dir_all(&patches).unwrap();
    let ledger = patches.join("ledger.jsonl");
    fs::write(&ledger, b"not valid ledger JSON\n").unwrap();

    let error = sema_runtime::run_project(&root)
        .err()
        .expect("revert must require journal identity");
    assert!(error.contains("JournalUnavailable"), "{error}");
    assert_eq!(fs::read(&ledger).unwrap(), b"not valid ledger JSON\n");
}

#[test]
fn isolated_agent_fanout_denies_before_evaluating_effectful_inputs() {
    let root = project("agent-input");
    fs::write(
        root.join("src/main.sema"),
        concat!(
            "def inputs() -> list[str] !{fs.write}:\n",
            "    fs.write(\"fanout-ran.txt\", \"unexpected\")\n",
            "    return [\"work\"]\n",
            "agent worker(input: str) -> str by bounded:\n",
            "    sem \"Return the input\"\n",
            "    budget model_calls=1, tokens=64\n",
            "circuit fan_out() -> list[str] !{model.invoke, fs.write}:\n",
            "    budget agents=1, spawn_depth=0, model_calls=1, tokens=64\n",
            "    return parallel [worker(input) for input in inputs()]\n",
            "def main() -> list[str] !{model.invoke, fs.write}:\n",
            "    return fan_out()\n",
        ),
    )
    .unwrap();

    let error = sema_runtime::run_project(&root)
        .err()
        .expect("isolated fan-out must require journal identity");
    assert!(error.contains("JournalUnavailable"), "{error}");
    assert!(!root.join("fanout-ran.txt").exists());
    assert!(!root.join(".sema").exists());
}

#[test]
fn circuit_denies_before_creating_private_run_storage() {
    let root = project("circuit-boundary");
    fs::write(
        root.join("src/main.sema"),
        concat!(
            "circuit compute() -> int !{}:\n",
            "    budget agents=0, spawn_depth=0\n",
            "    return 42\n",
            "def main() -> int !{}:\n",
            "    return compute()\n",
        ),
    )
    .unwrap();

    let error = sema_runtime::run_project(&root)
        .err()
        .expect("durable circuits require run identity");
    assert!(error.contains("JournalUnavailable"), "{error}");
    assert!(!root.join(".sema").exists());
}
