//! Real pinned AutoGen arithmetic-team parity.
//!
//! The oracle runs under the interpreter an operator names; there is no
//! compiled-in interpreter path. Unconfigured SKIPS with a printed cause, a
//! configured-but-unusable interpreter FAILS loudly, and
//! `SEMA_REQUIRE_PYTHON_PARITY=1` refuses the skip. See `tests/common/mod.rs`.

use std::fmt;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sema_runtime::{parse_json, Value};

#[macro_use]
mod common;

const SOURCE: &str = include_str!("../../../examples/autogen-arithmetic-agent/src/main.sema");
const CONFIG: &str = include_str!("../../../examples/autogen-arithmetic-agent/sema.toml");
const PIN: &str = "0.7.5";
const ORACLE_LIMITS: OracleLimits = OracleLimits {
    timeout: Duration::from_secs(15),
    max_bytes: 1 << 20,
    poll_interval: Duration::from_millis(10),
};
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct OracleLimits {
    timeout: Duration,
    max_bytes: u64,
    poll_interval: Duration,
}

#[derive(Debug, PartialEq, Eq)]
enum OracleFailureKind {
    Spawn,
    Wait,
    Timeout,
    LiveOutputLimit,
    PostExitOutputLimit,
}

#[derive(Debug)]
struct OracleFailure {
    kind: OracleFailureKind,
    detail: String,
    kill: Option<String>,
    reap: Option<String>,
    stdout_bytes: u64,
    stderr_bytes: u64,
}

impl fmt::Display for OracleFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:?}: {}; kill={:?}; reap={:?}; stdout={}; stderr={}",
            self.kind, self.detail, self.kill, self.reap, self.stdout_bytes, self.stderr_bytes
        )
    }
}

fn project() -> PathBuf {
    let root = common::fixture_root("autogen-arithmetic-parity");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), SOURCE).unwrap();
    fs::write(root.join("sema.toml"), CONFIG).unwrap();
    root
}

fn remove_capture(paths: &[&Path]) {
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

fn stop_child(child: &mut Child) -> (String, String) {
    let kill = child
        .kill()
        .map(|()| "ok".to_string())
        .unwrap_or_else(|error| format!("error:{error}"));
    let reap = child
        .wait()
        .map(|status| format!("ok:{status}"))
        .unwrap_or_else(|error| format!("error:{error}"));
    (kill, reap)
}

fn capture_bytes(stdout_path: &Path, stderr_path: &Path) -> (u64, u64) {
    (
        fs::metadata(stdout_path).unwrap().len(),
        fs::metadata(stderr_path).unwrap().len(),
    )
}

/// Fresh capture file for one oracle stream; panics when it cannot be created.
fn capture_file(path: &Path) -> File {
    File::create(path).unwrap()
}

/// A finished oracle stream; panics when the capture is unreadable or not UTF-8.
fn read_capture(path: &Path, stream: &str) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("AutoGen oracle {stream} is UTF-8: {error}"))
}

fn run_oracle_process_with_limits(
    python: &Path,
    script: &Path,
    limits: OracleLimits,
    base: &Path,
) -> Result<(bool, String, String), OracleFailure> {
    let stdout_path = base.with_extension("stdout");
    let stderr_path = base.with_extension("stderr");
    let captures = [stdout_path.as_path(), stderr_path.as_path()];
    let mut child = match Command::new(python)
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::from(capture_file(&stdout_path)))
        .stderr(Stdio::from(capture_file(&stderr_path)))
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            remove_capture(&captures);
            return Err(OracleFailure {
                kind: OracleFailureKind::Spawn,
                detail: error.to_string(),
                kill: None,
                reap: None,
                stdout_bytes: 0,
                stderr_bytes: 0,
            });
        }
    };
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                let (kill, reap) = stop_child(&mut child);
                remove_capture(&captures);
                return Err(OracleFailure {
                    kind: OracleFailureKind::Wait,
                    detail: error.to_string(),
                    kill: Some(kill),
                    reap: Some(reap),
                    stdout_bytes: 0,
                    stderr_bytes: 0,
                });
            }
        }
        let (stdout_bytes, stderr_bytes) = capture_bytes(&stdout_path, &stderr_path);
        if stdout_bytes > limits.max_bytes || stderr_bytes > limits.max_bytes {
            let (kill, reap) = stop_child(&mut child);
            remove_capture(&captures);
            return Err(OracleFailure {
                kind: OracleFailureKind::LiveOutputLimit,
                detail: "output limit exceeded while child was running".to_string(),
                kill: Some(kill),
                reap: Some(reap),
                stdout_bytes,
                stderr_bytes,
            });
        }
        if started.elapsed() >= limits.timeout {
            let (kill, reap) = stop_child(&mut child);
            remove_capture(&captures);
            return Err(OracleFailure {
                kind: OracleFailureKind::Timeout,
                detail: "deadline exceeded".to_string(),
                kill: Some(kill),
                reap: Some(reap),
                stdout_bytes,
                stderr_bytes,
            });
        }
        thread::sleep(limits.poll_interval);
    };
    let (stdout_bytes, stderr_bytes) = capture_bytes(&stdout_path, &stderr_path);
    if stdout_bytes > limits.max_bytes || stderr_bytes > limits.max_bytes {
        remove_capture(&captures);
        return Err(OracleFailure {
            kind: OracleFailureKind::PostExitOutputLimit,
            detail: "output limit exceeded after child exit".to_string(),
            kill: None,
            reap: Some(format!("ok:{status}")),
            stdout_bytes,
            stderr_bytes,
        });
    }
    let stdout = read_capture(&stdout_path, "stdout");
    let stderr = read_capture(&stderr_path, "stderr");
    remove_capture(&captures);
    Ok((status.success(), stdout, stderr))
}

fn run_oracle_process(
    python: &Path,
    script: &Path,
) -> Result<(bool, String, String), OracleFailure> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let base =
        std::env::temp_dir().join(format!("sema-autogen-oracle-{}-{id}", std::process::id()));
    run_oracle_process_with_limits(python, script, ORACLE_LIMITS, &base)
}

/// Area override naming this gate's interpreter; falls back to `SEMA_PYTHON`.
const AUTOGEN_PYTHON_VAR: &str = "SEMA_AUTOGEN_PYTHON";

/// The variable that selected the bound interpreter, asked of the same
/// resolver that chose it so a failure cites the operator's actual decision
/// rather than re-deriving the precedence rule here.
fn selecting_var() -> &'static str {
    match common::oracle_python(Some(AUTOGEN_PYTHON_VAR)) {
        common::OracleChoice::Configured { variable, .. } => variable,
        // Callers only run after `oracle_or_skip!` bound an interpreter.
        common::OracleChoice::Unconfigured { .. } => unreachable!("interpreter already bound"),
    }
}

fn oracle(python: &Path) -> Value {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/autogen-arithmetic-agent/reference/oracle.py");
    let origin = common::oracle_origin(python.as_os_str(), selecting_var());
    let (success, stdout, stderr) = run_oracle_process(python, &script)
        .unwrap_or_else(|error| panic!("AutoGen oracle failed: {origin}: {error}"));
    if success {
        return parse_json(stdout.trim()).expect("oracle emits JSON");
    }
    // Exactly one interpreter is authorized, so a missing or mismatched pin
    // means *that* interpreter is unusable, never a reason to try another.
    if stderr.contains("pinned AutoGen packages unavailable")
        || stderr.contains("pinned oracle mismatch")
        || stderr.contains("No module named")
        || stderr.contains("ModuleNotFoundError")
    {
        panic!("oracle interpreter lacks the pinned AutoGen packages ({PIN}): {origin}\n{stderr}");
    }
    panic!("AutoGen oracle failed: {origin}\n{stderr}");
}

fn field(value: &Value, name: &str) -> Value {
    let Value::Dict(object) = value else {
        panic!("expected object containing {name}");
    };
    object
        .borrow()
        .get(name)
        .unwrap_or_else(|| panic!("missing object field {name}"))
        .clone()
}

fn text(value: &Value) -> String {
    let Value::Str(value) = value else {
        panic!("expected Sema JSON string, got {}", value.display());
    };
    value.as_ref().clone()
}

fn adversarial_failure(
    python: &Path,
    label: &str,
    script: &str,
    limits: OracleLimits,
) -> OracleFailure {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let base =
        std::env::temp_dir().join(format!("sema-autogen-{label}-{}-{id}", std::process::id()));
    let script_path = base.with_extension("py");
    fs::write(&script_path, script).unwrap();
    let failure = run_oracle_process_with_limits(python, &script_path, limits, &base)
        .expect_err("adversarial oracle must fail");
    fs::remove_file(&script_path).unwrap();
    assert!(!base.with_extension("stdout").exists());
    assert!(!base.with_extension("stderr").exists());
    failure
}

fn assert_killed_and_reaped(failure: &OracleFailure) {
    assert_eq!(failure.kill.as_deref(), Some("ok"));
    assert!(failure
        .reap
        .as_deref()
        .is_some_and(|value| value.starts_with("ok:")));
}

#[test]
fn arithmetic_team_matches_real_pinned_autogen_with_state_recovery() {
    let python = PathBuf::from(oracle_or_skip!(Some(AUTOGEN_PYTHON_VAR), &[]));
    let expected = oracle(&python);
    assert!(matches!(
        field(&expected, "executes_autogen"),
        Value::Bool(true)
    ));
    let versions = field(&expected, "versions");
    for package in ["autogen-agentchat", "autogen-core", "autogen-ext"] {
        assert_eq!(field(&versions, package).display(), PIN);
    }

    let root = project();
    let started = Instant::now();
    let tree = sema_runtime::run_project_vm(&root, false).unwrap();
    let tree_elapsed = started.elapsed();
    let started = Instant::now();
    let vm = sema_runtime::run_project_vm(&root, true).unwrap();
    let vm_elapsed = started.elapsed();
    let tree_output = text(&tree.main_result);
    let vm_output = text(&vm.main_result);
    assert_eq!(vm_output, tree_output);

    let actual = parse_json(&tree_output).expect("Sema emits JSON");
    assert_eq!(
        field(&actual, "schema").display(),
        "autogen-arithmetic-parity/v1"
    );
    let Value::List(cases) = field(&actual, "cases") else {
        panic!("cases must be a list");
    };
    assert_eq!(cases.borrow().len(), 6);
    assert!(field(&actual, "cases").eq_val(&field(&expected, "cases")));
    assert_ne!(tree.journal_path, vm.journal_path);
    assert!(tree.journal_path.exists());
    assert!(vm.journal_path.exists());
    eprintln!("autogen arithmetic tree={tree_elapsed:?} vm={vm_elapsed:?}");
}

#[test]
fn sleeping_oracle_is_killed_reaped_and_cleaned_on_deadline() {
    let python = PathBuf::from(oracle_or_skip!(Some(AUTOGEN_PYTHON_VAR), &[]));
    let failure = adversarial_failure(
        &python,
        "timeout",
        "import time\ntime.sleep(2)\n",
        OracleLimits {
            timeout: Duration::from_millis(50),
            max_bytes: 128,
            poll_interval: Duration::from_millis(5),
        },
    );
    assert_eq!(failure.kind, OracleFailureKind::Timeout);
    assert_eq!(failure.detail, "deadline exceeded");
    assert_killed_and_reaped(&failure);
}

#[test]
fn live_stdout_overflow_is_killed_reaped_and_cleaned() {
    let python = PathBuf::from(oracle_or_skip!(Some(AUTOGEN_PYTHON_VAR), &[]));
    let failure = adversarial_failure(
        &python,
        "live-overflow",
        "import os,time\nos.write(1, b'x' * 4096)\ntime.sleep(2)\n",
        OracleLimits {
            timeout: Duration::from_secs(1),
            max_bytes: 128,
            poll_interval: Duration::from_millis(5),
        },
    );
    assert_eq!(failure.kind, OracleFailureKind::LiveOutputLimit);
    assert!(failure.stdout_bytes > 128);
    assert_killed_and_reaped(&failure);
}

#[test]
fn exited_stdout_and_stderr_overflow_is_rejected_and_cleaned() {
    let python = PathBuf::from(oracle_or_skip!(Some(AUTOGEN_PYTHON_VAR), &[]));
    let failure = adversarial_failure(
        &python,
        "post-exit-overflow",
        "import os,time\ntime.sleep(0.02)\nos.write(1, b'x' * 256)\nos.write(2, b'e' * 256)\nos._exit(0)\n",
        OracleLimits {
            timeout: Duration::from_secs(1),
            max_bytes: 64,
            poll_interval: Duration::from_millis(100),
        },
    );
    assert_eq!(failure.kind, OracleFailureKind::PostExitOutputLimit);
    assert_eq!(failure.kill, None);
    assert!(failure
        .reap
        .as_deref()
        .is_some_and(|value| value.starts_with("ok:")));
    assert!(failure.stdout_bytes > 64);
    assert!(failure.stderr_bytes > 64);
}
