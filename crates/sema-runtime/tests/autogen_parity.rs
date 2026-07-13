//! Real pinned AutoGen arithmetic-team parity.

use std::fmt;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sema_runtime::{parse_json, Value};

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
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("autogen-arithmetic-parity")
        .join(id.to_string());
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
        .stdout(Stdio::from(File::create(&stdout_path).unwrap()))
        .stderr(Stdio::from(File::create(&stderr_path).unwrap()))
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
    let stdout = fs::read_to_string(&stdout_path).expect("AutoGen oracle stdout is UTF-8");
    let stderr = fs::read_to_string(&stderr_path).expect("AutoGen oracle stderr is UTF-8");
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

fn oracle() -> Value {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/autogen-arithmetic-agent/reference/oracle.py");
    let mut candidates = Vec::new();
    if let Ok(explicit) = std::env::var("SEMA_AUTOGEN_PYTHON") {
        candidates.push(PathBuf::from(explicit));
    }
    let home = std::env::var("HOME").unwrap_or_default();
    candidates.push(PathBuf::from(home).join(".cache/sema-autogen-oracle/venv/bin/python3"));
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3"));
    candidates.push(PathBuf::from("python3"));

    let mut causes = Vec::new();
    for python in candidates {
        let (success, stdout, stderr) = match run_oracle_process(&python, &script) {
            Ok(output) => output,
            Err(error) if error.kind == OracleFailureKind::Spawn => {
                causes.push(format!("{}: {error}", python.display()));
                continue;
            }
            Err(error) => panic!("AutoGen oracle failed under {}: {error}", python.display()),
        };
        if success {
            return parse_json(stdout.trim()).expect("oracle emits JSON");
        }
        if stderr.contains("pinned AutoGen packages unavailable")
            || stderr.contains("pinned oracle mismatch")
            || stderr.contains("No module named")
        {
            causes.push(format!(
                "{}: {}",
                python.display(),
                stderr.lines().last().unwrap_or_default()
            ));
            continue;
        }
        panic!(
            "AutoGen oracle failed under {}:\n{stderr}",
            python.display()
        );
    }
    panic!(
        "no interpreter executes the pinned AutoGen oracle ({PIN}); set \
         SEMA_AUTOGEN_PYTHON or install the exact pins. Causes:\n{}",
        causes.join("\n")
    )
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

fn adversarial_python() -> PathBuf {
    if let Ok(explicit) = std::env::var("SEMA_AUTOGEN_PYTHON") {
        return PathBuf::from(explicit);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let cached = PathBuf::from(home).join(".cache/sema-autogen-oracle/venv/bin/python3");
    if cached.is_file() {
        return cached;
    }
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3");
    if repo.is_file() {
        return repo;
    }
    PathBuf::from("python3")
}

fn adversarial_failure(label: &str, script: &str, limits: OracleLimits) -> OracleFailure {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let base =
        std::env::temp_dir().join(format!("sema-autogen-{label}-{}-{id}", std::process::id()));
    let script_path = base.with_extension("py");
    fs::write(&script_path, script).unwrap();
    let failure =
        run_oracle_process_with_limits(&adversarial_python(), &script_path, limits, &base)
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
    let expected = oracle();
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
    let failure = adversarial_failure(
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
    let failure = adversarial_failure(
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
    let failure = adversarial_failure(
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
