//! LangGraph-style orchestrator-worker parity over native Sema circuits.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = include_str!("../../../examples/langgraph-orchestrator-worker/src/main.sema");
const CONFIG: &str = include_str!("../../../examples/langgraph-orchestrator-worker/sema.toml");
const EXPECTED: &str = "calls=3\nContext: Reliable agent workflows\nMethods: Reliable agent workflows\nRisks: Reliable agent workflows";
static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(source: &str) -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("langgraph-parity")
        .join(id.to_string());
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    fs::write(root.join("sema.toml"), CONFIG).unwrap();
    root
}

fn manifest_field(text: &str, name: &str) -> Option<String> {
    let prefix = format!("\"{name}\":\"");
    let value = text.get(text.find(&prefix)? + prefix.len()..)?;
    Some(value.get(..value.find('"')?)?.to_string())
}

fn manifests(root: &Path) -> Vec<String> {
    fs::read_dir(root.join(".sema/runs"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("manifest.json"))
        .filter(|path| path.is_file())
        .map(|path| fs::read_to_string(path).unwrap())
        .collect()
}

fn circuit_journal(root: &Path, run_id: &str) -> String {
    fs::read_to_string(
        root.join(".sema/runs")
            .join(run_id)
            .join("journal/0000.jsonl"),
    )
    .unwrap()
}

fn assert_python_oracle() {
    let oracle = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/langgraph-orchestrator-worker/reference/oracle.py");
    let output = Command::new("python3")
        .arg(oracle)
        .output()
        .expect("run pinned Python oracle");
    assert!(output.status.success(), "Python oracle failed");
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), EXPECTED);
}

#[test]
fn orchestrator_worker_is_ordered_budgeted_parallel_and_selectively_durable() {
    assert_python_oracle();
    let root = project(SOURCE);
    let first = sema_runtime::run_project(&root).unwrap();
    assert_eq!(first.main_result.display(), EXPECTED);

    let run_id = sema_runtime::list_circuit_runs(&root)
        .unwrap()
        .pop()
        .unwrap();
    let state = sema_runtime::show_circuit_run(&root, &run_id).unwrap();
    assert!(state.contains("\"agents_used\":3"));
    assert!(state.contains("\"agent_limit\":3"));
    let journal = circuit_journal(&root, &run_id);
    assert_eq!(journal.matches("\"kind\":\"work.started\"").count(), 3);
    assert_eq!(journal.matches("\"kind\":\"work.completed\"").count(), 3);
    assert!(!journal.contains("work.memo_hit"));

    let root_run_id = first
        .journal_path
        .parent()
        .and_then(Path::file_name)
        .unwrap()
        .to_string_lossy();
    let initial_manifests = manifests(&root);
    let initial_children = initial_manifests
        .iter()
        .filter(|manifest| {
            manifest_field(manifest, "parent_run_id").as_deref() == Some(root_run_id.as_ref())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        initial_manifests.len(),
        4,
        "one root plus three worker sessions"
    );
    assert_eq!(initial_children.len(), 3);
    assert_eq!(
        initial_children
            .iter()
            .filter_map(|manifest| manifest_field(manifest, "track_id"))
            .collect::<BTreeSet<_>>()
            .len(),
        3,
        "parallel workers keep distinct durable identities"
    );

    let resumed = sema_runtime::resume_circuit_project(&root, &run_id).unwrap();
    assert_eq!(
        resumed.main_result.display(),
        EXPECTED.replacen("calls=3", "calls=0", 1)
    );
    assert_eq!(
        manifests(&root).len(),
        5,
        "memo hits spawn no worker sessions"
    );
    let journal = circuit_journal(&root, &run_id);
    assert_eq!(journal.matches("\"kind\":\"work.started\"").count(), 3);
    assert_eq!(journal.matches("\"kind\":\"work.memo_hit\"").count(), 3);

    let changed = SOURCE.replace("Methods: ", "Results: ");
    assert_eq!(
        changed.len(),
        SOURCE.len(),
        "keep source spans stable for this test"
    );
    fs::write(root.join("src/main.sema"), changed).unwrap();
    let selectively_resumed = sema_runtime::resume_circuit_project(&root, &run_id).unwrap();
    assert_eq!(
        selectively_resumed.main_result.display(),
        "calls=1\nContext: Reliable agent workflows\nResults: Reliable agent workflows\nRisks: Reliable agent workflows"
    );
    assert_eq!(
        manifests(&root).len(),
        7,
        "selective invalidation adds one root and one worker session"
    );
    let journal = circuit_journal(&root, &run_id);
    assert_eq!(journal.matches("\"kind\":\"work.started\"").count(), 4);
    assert_eq!(journal.matches("\"kind\":\"work.completed\"").count(), 4);
    assert_eq!(journal.matches("\"kind\":\"work.memo_hit\"").count(), 5);
}
