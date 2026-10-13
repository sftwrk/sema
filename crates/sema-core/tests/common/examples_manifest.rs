//! Shared manifest-driven parser and fuzz source admission.
//! The exact same inventory implementation admits runtime and parser sources.
use std::path::PathBuf;
use std::process::Command;

pub fn sources() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let python = std::env::var_os("SEMA_EXAMPLES_PYTHON")
        .or_else(|| std::env::var_os("SEMA_PYTHON"))
        .unwrap_or_else(|| "python3".into());
    let output = Command::new(python)
        .arg(root.join("scripts/examples_manifest.py"))
        .arg("inventory")
        .arg("--root")
        .arg(&root)
        .output()
        .expect("reconcile canonical manifest");
    assert!(
        output.status.success(),
        "inventory failure: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let inventory: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("manifest inventory JSON");
    let paths = inventory["sources"]
        .as_array()
        .expect("admitted source array");
    assert!(
        !paths.is_empty(),
        "manifest cannot admit an empty parser corpus"
    );
    paths
        .iter()
        .map(|p| root.join(p.as_str().expect("source path")))
        .collect()
}
