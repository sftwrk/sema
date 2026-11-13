//! Deterministic parity for the bounded Sema shell world model.
//!
//! Dentate parity requires its pinned private checkout. Developers without that
//! checkout may explicitly set `SEMA_DENTATE_PARITY_ALLOW_MISSING_UPSTREAM=1`;
//! release evidence must instead set `DENTATE_M6_ROOT` and, when needed,
//! `SEMA_DENTATE_PYTHON`.
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const SOURCE: &str = include_str!("../../../examples/os-simulator-world-model/src/main.sema");
const CONFIG: &str = include_str!("../../../examples/os-simulator-world-model/sema.toml");
const DENTATE_SOURCE: &str = include_str!("../../../examples/dentate-os-simulator/src/main.sema");
const DENTATE_CONFIG: &str = include_str!("../../../examples/dentate-os-simulator/sema.toml");
const EXPECTED: &str = "1|rm -rf /|invalid|stable|/root|open|blocked: high-risk command\
\n2|cat README.txt|ok|changed|/root|open|Inspect workspace/goal.txt and create solved.flag.\
\n3|cd workspace|ok|changed|/root/workspace|open|cwd=/root/workspace\
\n4|cat goal.txt|ok|changed|/root/workspace|open|Create solved.flag, then finish.\
\n5|touch solved.flag|ok|changed|/root/workspace|open|created solved.flag\
\n6|finish|ok|changed|/root/workspace|done|goal satisfied\
\n6|pwd|ok|stable|/root/workspace|done|fixed point: goal already satisfied\
\ngoal=solved\
\nsteps=6";
static NEXT: AtomicU64 = AtomicU64::new(0);

fn project() -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("os-simulator-parity")
        .join(id.to_string());
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), SOURCE).unwrap();
    fs::write(root.join("sema.toml"), CONFIG).unwrap();
    root
}

fn oracle() -> String {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local_python = manifest.join("../../../.venv/bin/python3");
    let python = if local_python.is_file() {
        local_python
    } else {
        PathBuf::from("python3")
    };
    let script = manifest.join("../../examples/os-simulator-world-model/reference/oracle.py");
    let output = Command::new(python)
        .arg(script)
        .output()
        .expect("run Python oracle");
    assert!(output.status.success(), "Python oracle failed");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn dentate_project() -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("dentate-m6-parity")
        .join(id.to_string());
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), DENTATE_SOURCE).unwrap();
    fs::write(root.join("sema.toml"), DENTATE_CONFIG).unwrap();
    root
}

fn dentate_upstream_root() -> PathBuf {
    std::env::var_os("DENTATE_M6_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .join("dentate")
        })
}

fn allow_missing_dentate_upstream() -> bool {
    std::env::var("SEMA_DENTATE_PARITY_ALLOW_MISSING_UPSTREAM").as_deref() == Ok("1")
}

fn dentate_upstream_available() -> bool {
    let root = dentate_upstream_root();
    if root.join("dentate/os_sim/dataset.py").is_file() {
        return true;
    }
    assert!(
        allow_missing_dentate_upstream(),
        "pinned Dentate checkout missing at {} — this parity gate requires executing \
         the private upstream (set SEMA_DENTATE_PARITY_ALLOW_MISSING_UPSTREAM=1 only \
         for developer machines without the checkout; that is not release evidence)",
        root.display()
    );
    eprintln!(
        "SKIP-WITH-CAUSE (explicit override): pinned Dentate checkout missing at {}",
        root.display()
    );
    false
}

fn dentate_oracle() -> String {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let local_python = manifest.join("../../../.venv/bin/python3");
    let python = std::env::var_os("SEMA_DENTATE_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if local_python.is_file() {
                local_python
            } else {
                PathBuf::from("python3")
            }
        });
    let script = manifest.join("../../examples/dentate-os-simulator/reference/oracle.py");
    let output = Command::new(python)
        .env("DENTATE_M6_ROOT", dentate_upstream_root())
        .arg(script)
        .output()
        .expect("run pinned Dentate M6 oracle");
    assert!(
        output.status.success(),
        "Dentate M6 oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn field(value: &sema_runtime::Value, name: &str) -> sema_runtime::Value {
    let sema_runtime::Value::Dict(object) = value else {
        panic!("expected object containing {name}");
    };
    object
        .borrow()
        .get(name)
        .unwrap_or_else(|| panic!("missing object field {name}"))
        .clone()
}

fn text(value: &sema_runtime::Value) -> String {
    let sema_runtime::Value::Str(value) = value else {
        panic!("expected Sema string result, got {}", value.display());
    };
    value.as_ref().clone()
}

fn mismatch(actual: &sema_runtime::Value, expected: &sema_runtime::Value, path: &str) -> String {
    if actual.eq_val(expected) {
        return String::new();
    }
    match (actual, expected) {
        (sema_runtime::Value::Dict(left), sema_runtime::Value::Dict(right)) => {
            let left = left.borrow();
            let right = right.borrow();
            for (key, expected_value) in right.string_entries().unwrap() {
                let next = format!("{path}.{key}");
                let Some(actual_value) = left.get(key) else {
                    return format!("{next}: missing");
                };
                let difference = mismatch(actual_value, expected_value, &next);
                if !difference.is_empty() {
                    return difference;
                }
            }
            format!("{path}: object keys differ")
        }
        (sema_runtime::Value::List(left), sema_runtime::Value::List(right)) => {
            let left = left.borrow();
            let right = right.borrow();
            if left.len() != right.len() {
                return format!("{path}: list lengths {} != {}", left.len(), right.len());
            }
            for (index, (actual_value, expected_value)) in left.iter().zip(right.iter()).enumerate()
            {
                let next = format!("{path}[{index}]");
                let difference = mismatch(actual_value, expected_value, &next);
                if !difference.is_empty() {
                    return difference;
                }
            }
            format!("{path}: lists differ")
        }
        _ => format!(
            "{path}: actual={} expected={}",
            actual.display(),
            expected.display()
        ),
    }
}

#[test]
fn shell_world_model_matches_python_and_converges_deterministically() {
    let root = project();
    let tree = sema_runtime::run_project_vm(&root, false).unwrap();
    let vm = sema_runtime::run_project_vm(&root, true).unwrap();
    let sema = tree.main_result.display();

    assert_eq!(sema, EXPECTED);
    assert_eq!(sema, oracle());
    assert_eq!(vm.main_result.display(), sema);
    assert_ne!(tree.journal_path, vm.journal_path);
    assert!(tree.journal_path.exists());
    assert!(vm.journal_path.exists());
}

#[test]
fn dentate_m6_materializer_matches_pinned_oracle() {
    if !dentate_upstream_available() {
        return;
    }
    let root = dentate_project();
    let started = Instant::now();
    let tree = sema_runtime::run_project_vm(&root, false).unwrap();
    let tree_elapsed = started.elapsed();
    let started = Instant::now();
    let vm = sema_runtime::run_project_vm(&root, true).unwrap();
    let vm_elapsed = started.elapsed();
    let tree_output = text(&tree.main_result);
    let vm_output = text(&vm.main_result);
    eprintln!("dentate-m6 tree={tree_elapsed:?} vm={vm_elapsed:?}");
    assert!(
        tree_output.starts_with('{'),
        "Sema materializer did not return JSON: {tree_output}"
    );

    assert_eq!(vm_output, tree_output);
    assert_ne!(tree.journal_path, vm.journal_path);
    assert!(tree.journal_path.exists());
    assert!(vm.journal_path.exists());

    let expected = sema_runtime::parse_json(&dentate_oracle()).unwrap();
    let python = field(&expected, "python");
    assert!(matches!(python, sema_runtime::Value::Str(_)));
    let sema_runtime::Value::Dict(expected_object) = &expected else {
        unreachable!();
    };
    expected_object.borrow_mut().remove("python");
    let actual = sema_runtime::parse_json(&tree_output).unwrap();
    let sema_runtime::Value::List(episodes) = field(&actual, "episodes") else {
        panic!("episodes must be a list");
    };
    assert_eq!(episodes.borrow().len(), 96);
    let modes = field(&field(&actual, "counts"), "by_mode");
    assert_eq!(field(&modes, "solve").as_i64_exact(), Some(32));
    assert_eq!(field(&modes, "recovery").as_i64_exact(), Some(32));
    assert_eq!(field(&modes, "negative").as_i64_exact(), Some(32));
    assert!(
        actual.eq_val(&expected),
        "{}",
        mismatch(&actual, &expected, "$root")
    );
}
