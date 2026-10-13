//! Shared manifest-driven runtime corpus admission and behavior probes.
//! Each profile executes in an owned child: no process-global model/env races.
use sema_runtime::Value;
use serde_json::{json, Value as Json};
use std::path::PathBuf;
use std::process::Command;

const MANIFEST: &str = include_str!("../../../../scripts/examples-manifest.json");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Project results may contain real tensors/nonfinite numerical diagnostics.
/// Preserve them structurally; never erase unsupported values into null/repr.
pub(super) fn snapshot(value: &Value) -> Json {
    match value {
        Value::None => Json::Null,
        Value::Float(value) if !value.is_finite() => {
            json!({"$float": if value.is_nan() {"nan"} else if *value > 0.0 {"inf"} else {"-inf"}})
        }
        Value::Float(value) => json!(value),
        Value::Tensor(tensor) => {
            let (dtype, data) = if let Some(values) = tensor.f64s() {
                (
                    "f64",
                    values
                        .iter()
                        .map(|v| snapshot(&Value::Float(*v)))
                        .collect::<Vec<_>>(),
                )
            } else if let Some(values) = tensor.bools() {
                (
                    "bool",
                    values
                        .iter()
                        .map(|v| Json::Bool(*v != 0))
                        .collect::<Vec<_>>(),
                )
            } else {
                let values = tensor.complexes().expect("declared complex tensor data");
                (
                    "complex",
                    values
                        .iter()
                        .map(|v| json!({"re":v.real(),"im":v.imag()}))
                        .collect::<Vec<_>>(),
                )
            };
            json!({"$tensor":{"dtype":dtype,"shape":tensor.shape,"data":data}})
        }
        Value::List(values) => Json::Array(values.borrow().iter().map(snapshot).collect()),
        Value::Tuple(values) => Json::Array(values.iter().map(snapshot).collect()),
        Value::Struct(record) => Json::Object(
            record
                .fields
                .borrow()
                .iter()
                .map(|(k, v)| (k.clone(), snapshot(v)))
                .collect(),
        ),
        Value::Dict(values) => Json::Object(
            values
                .borrow()
                .entries()
                .map(|(key, value)| {
                    let Value::Str(key) = key else {
                        panic!("manifest example returned a non-string JSON record key")
                    };
                    ((**key).clone(), snapshot(value))
                })
                .collect(),
        ),
        Value::Enum(value) if value.payload.is_empty() => json!(value.variant),
        Value::Enum(value) => {
            let mut fields = serde_json::Map::new();
            fields.insert(
                value.variant.clone(),
                Json::Array(value.payload.iter().map(snapshot).collect()),
            );
            Json::Object(fields)
        }
        _ => serde_json::from_str(
            &sema_runtime::encode_json(value)
                .unwrap_or_else(|e| panic!("unsupported actual example result: {e}")),
        )
        .expect("runtime JSON codec returned valid JSON"),
    }
}

/// Invoked ONLY by an owned subprocess with --ignored --exact manifest_probe.
/// The parent keeps the scratch tree alive until the process is fully reaped.
pub fn probe() {
    let id = std::env::var("SEMA_EXAMPLE_ID").expect("owned probe entry id");
    let project = PathBuf::from(std::env::var_os("SEMA_EXAMPLE_PROJECT").expect("owned project"));
    let vm = std::env::var("SEMA_EXAMPLE_VM").expect("explicit engine") == "1";
    let destination =
        PathBuf::from(std::env::var_os("SEMA_EXAMPLE_RESULT").expect("result evidence path"));
    let manifest: Json = serde_json::from_str(MANIFEST).expect("canonical manifest JSON");
    let row = manifest["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .expect("classified entry");
    let profile_id = std::env::var("SEMA_EXAMPLE_PROFILE").expect("explicit manifest profile");
    let profile = row["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| {
            p["id"] == profile_id
                && matches!(p["lane"].as_str(), Some("portable" | "managed-formal"))
        })
        .expect("exact executable profile");
    let case_id = std::env::var("SEMA_EXAMPLE_CASE").unwrap_or_default();
    let arguments = if case_id.is_empty() {
        &profile["args"]
    } else {
        let case = profile["cases"]
            .as_array()
            .expect("classified consumer cases")
            .iter()
            .find(|case| case["id"] == case_id)
            .expect("exact requested consumer case");
        case.get("args").unwrap_or(&profile["args"])
    };
    let args = arguments
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let outcome = sema_runtime::run_project_vm_with_args(&project, vm, &args)
        .unwrap_or_else(|e| panic!("{id} engine={vm}: {e}"));
    assert_eq!(outcome.project, row["namespace"].as_str().unwrap());
    assert_eq!(outcome.execution_coverage.vm_requested, vm);
    let mut calls = serde_json::Map::new();
    if let Some(probes) = profile["calls"].as_array() {
        let mut session =
            sema_runtime::Session::load(&project).expect("load genuine callable consumer");
        for probe in probes {
            let output = session
                .call_json(
                    probe["module"].as_str().unwrap(),
                    probe["function"].as_str().unwrap(),
                    &serde_json::to_string(&probe["input"]).unwrap(),
                )
                .unwrap_or_else(|e| panic!("actual exported callable probe failed: {e}"));
            calls.insert(
                probe["name"].as_str().unwrap().to_owned(),
                serde_json::from_str(&output.value_json).expect("actual callable JSON value"),
            );
        }
        session.close().expect("settle actual callable session");
    }
    let evidence = json!({
        "project":outcome.project,
        "result":snapshot(&outcome.main_result),
        "calls":calls,
        "vm_requested":outcome.execution_coverage.vm_requested,
        "journal_path":outcome.journal_path().map(|path| path.to_string_lossy().to_string()),
        "bytecode_calls":outcome.execution_coverage.bytecode_calls,
        "tree_walker_calls":outcome.execution_coverage.tree_walker_calls,
        "interpreter_only_constructs":outcome.execution_coverage.interpreter_only_constructs(),
    });
    std::fs::write(destination, serde_json::to_vec(&evidence).unwrap())
        .expect("persist actual structured result");
}

struct Scratch(PathBuf, bool);
impl Drop for Scratch {
    fn drop(&mut self) {
        if self.1 {
            let _ = std::fs::remove_dir_all(&self.0);
        } else {
            eprintln!("manifest failure evidence retained: {}", self.0.display());
        }
    }
}

pub fn run_manifest(parity: bool) {
    let repo = root();
    let mut scratch = Scratch(
        crate::common::fixture_root(if parity {
            "manifest-vm-parity"
        } else {
            "manifest-examples"
        }),
        false,
    );
    let python = std::env::var_os("SEMA_EXAMPLES_PYTHON")
        .or_else(|| std::env::var_os("SEMA_PYTHON"))
        .unwrap_or_else(|| "python3".into());
    let binary = std::env::var_os("SEMA_RELEASE_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("target/debug/sema"));
    let binary = if binary.is_absolute() {
        binary
    } else {
        repo.join(binary)
    };
    assert!(
        binary.is_file(),
        "build the actual CLI before the manifest runtime gate: {}",
        binary.display()
    );
    let mut command = Command::new(python);
    command
        .arg(repo.join("scripts/examples_manifest.py"))
        .arg("runtime")
        .arg("--root")
        .arg(&repo)
        .arg("--binary")
        .arg(binary)
        .arg("--runtime-probe")
        .arg(std::env::current_exe().unwrap())
        .arg("--work")
        .arg(&scratch.0);
    if parity {
        command.arg("--parity");
    }
    let output = command
        .output()
        .expect("execute shared manifest inventory/behavior gate");
    assert!(
        output.status.success(),
        "manifest gate failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Json = serde_json::from_slice(&output.stdout).expect("manifest evidence report");
    assert_eq!(report["portable_status"], "PASS");
    assert!(report["results"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["status"] == "PASS"));
    scratch.1 = true;
    // External lanes remain explicitly UNEXERCISED in the report. This test's
    // success is portable typed behavior, never hardware/model/performance.
}
