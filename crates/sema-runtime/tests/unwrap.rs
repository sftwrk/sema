//! `x.unwrap()` on Option/Result (LANGUAGE §5.20, D30) in both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(body: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("unwrap")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!("def main() -> any !{{}}:\n    return {body}\n"),
    )
    .unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn unwrap_yields_payloads_and_aborts_on_none_or_err() {
    for vm in [false, true] {
        assert_eq!(run("Some(7).unwrap()", vm).unwrap(), "7", "vm={vm}");
        assert_eq!(run("Ok(\"done\").unwrap()", vm).unwrap(), "done", "vm={vm}");
        for (body, message) in [
            ("None.unwrap()", "unwrap() on None"),
            ("Err(\"bad\").unwrap()", "unwrap() on Err(bad)"),
        ] {
            let error = run(body, vm).unwrap_err();
            assert!(
                error.starts_with("UnwrapFailed:") && error.contains(message),
                "{body}, vm={vm}: {error}"
            );
        }
        let error = run("Some(1).unwrap(2)", vm).unwrap_err();
        assert!(error.starts_with("TypeError:"), "vm={vm}: {error}");
    }
}
