#![cfg(not(feature = "no-journal"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

fn run_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root.join(".sema/runs")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("run-"))
        })
        .collect()
}

#[test]
fn abruptly_terminated_run_is_inspectable_but_never_replay_evidence() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("abrupt-journal-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> None !{}:\n    while true:\n        pass\n",
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_sema"))
        .args(["run", root.to_str().unwrap()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let run_dir = loop {
        if let Some(run_dir) = run_dirs(&root).into_iter().next() {
            if run_dir.join("manifest.json").is_file()
                && fs::read_to_string(run_dir.join("journal.jsonl"))
                    .is_ok_and(|journal| journal.contains("\"kind\":\"run.start\""))
            {
                break run_dir;
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("run was not published before timeout");
        }
        thread::sleep(Duration::from_millis(10));
    };
    child.kill().unwrap();
    child.wait().unwrap();

    assert!(!run_dir.join("completion.json").exists());
    let error = sema_runtime::run_evidence_digest(&run_dir).unwrap_err();
    assert!(error.contains("journal.incomplete"), "{error}");
    assert!(sema_runtime::latest_debug_run(&root)
        .unwrap_err()
        .contains("no completed interpreter runs found"));
    let before = run_dirs(&root).len();
    let replay = Command::new(env!("CARGO_BIN_EXE_sema"))
        .args([
            "debug",
            "replay",
            root.to_str().unwrap(),
            "--against",
            run_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(replay.status.code(), Some(2));
    assert!(String::from_utf8(replay.stderr)
        .unwrap()
        .contains("journal.incomplete"));
    assert_eq!(run_dirs(&root).len(), before, "replay executed fresh code");
}
