//! Manifest-driven typed result/artifact acceptance in private profile roots.
mod common;
#[path = "common/examples_manifest.rs"]
mod examples_manifest;

use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
fn typed_corpus_evidence_preserves_native_binary64_values() {
    let exact = 3.7015621187164243_f64;
    let scalar = examples_manifest::snapshot(&sema_runtime::Value::Float(exact));
    assert_eq!(scalar.as_f64().unwrap().to_bits(), exact.to_bits());

    let complex = sema_runtime::parse_json(
        r#"{"$sema.codec":1,"$sema.type":"complex","$sema.value":{"re":3.7015621187164243,"im":-0.0}}"#,
    )
    .unwrap();
    let encoded = examples_manifest::snapshot(&complex);
    assert_eq!(
        encoded["$sema.value"]["re"].as_f64().unwrap().to_bits(),
        exact.to_bits()
    );
    assert_eq!(
        encoded["$sema.value"]["im"].as_f64().unwrap().to_bits(),
        (-0.0_f64).to_bits()
    );
}

#[test]
fn all_manifest_portable_entries_have_meaningful_behavior() {
    examples_manifest::run_manifest(false);
}

#[test]
#[ignore = "owned subprocess helper; invoked by the manifest gate for every portable row"]
fn manifest_probe() {
    examples_manifest::probe();
}

fn native_regression(name: &str) {
    let mut command = Command::new(std::env::current_exe().expect("test executable"));
    command
        .args([
            "--ignored",
            "--exact",
            "native_regression_probe",
            "--nocapture",
        ])
        .env("SEMA_NATIVE_CORPUS_REGRESSION", name)
        .env_remove("SEMA_LIBRARY_PROFILE")
        .env_remove("SEMA_DETERMINISTIC")
        .env("SEMA_STRICT", "1");
    if name == "determinism" {
        command
            .env("SEMA_LIBRARY_PROFILE", "consumer-fixture")
            .env("SEMA_DETERMINISTIC", "1");
    }
    let output = command.output().expect("execute owned native regression");
    assert!(
        output.status.success(),
        "native regression {name}:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn isolate(id: &str, work: &Path) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let python = std::env::var_os("SEMA_EXAMPLES_PYTHON")
        .or_else(|| std::env::var_os("SEMA_PYTHON"))
        .unwrap_or_else(|| "python3".into());
    let output = Command::new(python)
        .arg(root.join("scripts/examples_manifest.py"))
        .args(["isolate", "--id", id])
        .arg("--root")
        .arg(&root)
        .arg("--work")
        .arg(work)
        .output()
        .expect("admit native regression source and data");
    assert!(
        output.status.success(),
        "native regression admission: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("admission receipt");
    PathBuf::from(receipt["project"].as_str().expect("admitted project"))
}

#[test]
fn determinism_same_result_twice() {
    native_regression("determinism");
}

#[test]
fn scientific_domains_runs_and_passes_silver_assurance() {
    native_regression("scientific-domains");
}

#[test]
#[ignore = "owned subprocess helper for the preserved native corpus regressions"]
fn native_regression_probe() {
    let name = std::env::var("SEMA_NATIVE_CORPUS_REGRESSION").expect("owned native regression");
    let scratch = common::fixture_root(&format!("native-corpus-{name}"));
    match name.as_str() {
        "determinism" => {
            let first = isolate("semantic-library", &scratch.join("first"));
            let second = isolate("semantic-library", &scratch.join("second"));
            let a = sema_runtime::run_project(&first).expect("run 1");
            let b = sema_runtime::run_project(&second).expect("run 2");
            let a_json: serde_json::Value = serde_json::from_str(
                &sema_runtime::encode_json(&a.main_result).expect("first typed result"),
            )
            .unwrap();
            let b_json: serde_json::Value = serde_json::from_str(
                &sema_runtime::encode_json(&b.main_result).expect("second typed result"),
            )
            .unwrap();
            assert_eq!(a_json, b_json);
        }
        "scientific-domains" => {
            let run = isolate("scientific-domains", &scratch.join("run"));
            let assure = isolate("scientific-domains", &scratch.join("assure"));
            let outcome = sema_runtime::run_project(&run).expect("scientific-domains run");
            assert_eq!(outcome.project, "scientific_domains");
            let report = sema_runtime::run_assure(&assure, Some(sema_runtime::Grade::Silver))
                .expect("scientific-domains assure");
            assert_eq!(report.grade, "silver");
            assert!(report.pass, "tests: {:?}", report.tests);
        }
        other => panic!("unknown native corpus regression {other}"),
    }
    std::fs::remove_dir_all(scratch).expect("remove successful native regression roots");
}
