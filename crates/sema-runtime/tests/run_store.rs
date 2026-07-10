use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn project() -> PathBuf {
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("run-store")
        .join(format!("parallel-{unique}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        concat!(
            "@provides(\"agent.execute\")\n",
            "def execute(packet: dict[str, any]) -> str !{memory.read, memory.write}:\n",
            "    count = memory.get(\"count\")\n",
            "    if count == None:\n",
            "        count = 0\n",
            "    memory.set(\"count\", count + 1)\n",
            "    return str(count + 1)\n",
            "agent worker(input: str) -> str by remote_model:\n",
            "    sem \"Return isolated work\"\n",
            "    budget model_calls=1, tokens=64\n",
            "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:\n",
            "    budget agents=3, spawn_depth=0, model_calls=3, tokens=512\n",
            "    return parallel [worker(input) for input in inputs]\n",
            "def main() -> str !{model.invoke}:\n",
            "    return str(fan_out([\"a\", \"b\", \"c\"]))\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join("sema.toml"),
        "[scheduler]\nmax_agent_parallel = 3\n[journal]\nsource_snapshot = true\n",
    )
    .unwrap();
    root
}

fn manifest_field(text: &str, name: &str) -> Option<String> {
    let prefix = format!("\"{name}\":\"");
    let value = text.get(text.find(&prefix)? + prefix.len()..)?;
    Some(value.get(..value.find('"')?)?.to_string())
}

fn run_manifests(root: &Path) -> Vec<PathBuf> {
    let mut manifests = fs::read_dir(root.join(".sema/runs"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join("manifest.json"))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    manifests.sort();
    manifests
}

#[test]
fn parallel_children_get_distinct_parent_linked_run_stores() {
    let root = project();
    let outcome = sema_runtime::run_project(&root).expect("parallel run");
    assert_eq!(outcome.main_result.display(), "[\"1\", \"1\", \"1\"]");
    assert!(!root.join(".sema/journal.jsonl").exists());

    let root_run_id = outcome
        .journal_path
        .parent()
        .and_then(Path::file_name)
        .unwrap()
        .to_string_lossy()
        .to_string();
    let manifests = run_manifests(&root);
    assert_eq!(manifests.len(), 4, "one root plus three child sessions");

    let mut journals = BTreeSet::new();
    let mut child_tracks = BTreeSet::new();
    for manifest_path in manifests {
        let manifest = fs::read_to_string(&manifest_path).unwrap();
        let run_id = manifest_field(&manifest, "run_id").unwrap();
        assert_eq!(
            manifest_field(&manifest, "schema").as_deref(),
            Some("sema.run-manifest/v1")
        );
        assert_eq!(
            manifest_field(&manifest, "event_schema").as_deref(),
            Some("sema.journal-event/v0")
        );
        assert_eq!(
            manifest_field(&manifest, "journal_path").as_deref(),
            Some("journal.jsonl")
        );
        assert!(manifest_field(&manifest, "started_at").is_some());
        assert!(!manifest.contains("\"value\"") && !manifest.contains("\"payload\""));
        assert_eq!(
            manifest_path
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy(),
            run_id
        );

        let journal_path = manifest_path.parent().unwrap().join("journal.jsonl");
        assert!(
            journals.insert(journal_path.clone()),
            "journal paths are unique"
        );
        let journal = fs::read_to_string(journal_path).unwrap();
        assert!(journal.contains("\"kind\":\"run.start\""));
        assert_eq!(journal.matches("\"kind\":\"run.end\"").count(), 1);
        assert!(journal.contains(&format!("\"run_id\":\"{run_id}\"")));

        if run_id == root_run_id {
            assert!(manifest_field(&manifest, "parent_run_id").is_none());
            assert!(manifest_field(&manifest, "track_id").is_none());
            assert!(manifest.contains("\"source_snapshot\""));
            assert!(manifest_path
                .parent()
                .unwrap()
                .join("sources/index.json")
                .is_file());
        } else {
            assert_eq!(
                manifest_field(&manifest, "parent_run_id").as_deref(),
                Some(root_run_id.as_str())
            );
            child_tracks.insert(manifest_field(&manifest, "track_id").unwrap());
            assert!(!manifest.contains("\"source_snapshot\""));
            assert!(!manifest_path.parent().unwrap().join("sources").exists());
        }
    }
    assert_eq!(journals.len(), 4);
    assert_eq!(
        child_tracks.len(),
        3,
        "each child keeps its stable work identity"
    );

    let circuit_runs = sema_runtime::list_circuit_runs(&root).unwrap();
    assert_eq!(circuit_runs.len(), 1, "run journals are not circuit runs");
    let circuit_journal = fs::read_to_string(
        root.join(".sema/runs")
            .join(&circuit_runs[0])
            .join("journal/0000.jsonl"),
    )
    .unwrap();
    for track_id in child_tracks {
        assert!(circuit_journal.contains(&format!("\"key\":\"{track_id}\"")));
    }
}

#[test]
fn run_store_creation_failure_aborts_load() {
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("run-store")
        .join(format!("blocked-{unique}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> None !{}:\n    pass\n",
    )
    .unwrap();
    fs::write(root.join(".sema"), "not a directory").unwrap();

    let error = sema_runtime::run_project(&root)
        .err()
        .expect("load must fail");
    assert!(
        error.contains(".sema") && error.contains("not a directory"),
        "{error}"
    );
}
