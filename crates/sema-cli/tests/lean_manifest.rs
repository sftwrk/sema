//! Offline Lean toolchain-manifest CLI contract.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_sema")
}

#[test]
fn lean_manifest_usage_is_fail_closed() {
    for args in [vec!["lean"], vec!["lean", "unknown", "/tmp/lean"]] {
        let output = Command::new(bin()).args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "usage: sema lean manifest <canonical-toolchain-bin/lean>\n"
        );
    }
}

#[cfg(unix)]
#[test]
fn lean_manifest_never_emits_pins_for_untrusted_toolchain() {
    use std::os::unix::fs::PermissionsExt;

    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("lean-manifest-cli")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let binary = root.join("bin/lean");
    fs::create_dir_all(binary.parent().unwrap()).unwrap();
    fs::write(&binary, "not an executable Lean distribution").unwrap();
    let mut permissions = fs::metadata(&binary).unwrap().permissions();
    permissions.set_mode(0o700);
    fs::set_permissions(&binary, permissions).unwrap();
    let binary = fs::canonicalize(binary).unwrap();

    let output = Command::new(bin())
        .args(["lean", "manifest", binary.to_str().unwrap()])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        output.stdout.is_empty(),
        "pins must never be emitted: {output:?}"
    );
    assert!(
        stderr.contains("[sema] lean manifest: lean-trusted-path-"),
        "{stderr}"
    );
    fs::remove_dir_all(root).unwrap();
}
