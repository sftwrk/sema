//! VM-requested behavior agrees with tree behavior; report actual fallbacks.
use std::fs;

use tempfile::TempDir;

mod common;
#[path = "common/examples_manifest.rs"]
mod examples_manifest;

fn assert_callable_parity(source: &str, expected: &str, bytecode_functions: &[&str]) {
    let scratch = TempDir::new().unwrap();
    for (engine, use_vm) in [("tree", false), ("vm", true)] {
        let project = scratch.path().join(engine);
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(project.join("src/main.sema"), source).unwrap();
        fs::write(project.join("sema.toml"), "[journal]\nlevel = 'off'\n").unwrap();
        let outcome = sema_runtime::run_project_vm(&project, use_vm).unwrap();
        assert_eq!(outcome.main_result.display(), expected, "{engine}");
        if use_vm {
            for name in bytecode_functions {
                let measured = outcome
                    .execution_coverage
                    .functions
                    .iter()
                    .find(|row| row.function == *name)
                    .unwrap();
                assert!(
                    measured.bytecode_calls > 0,
                    "{name} never exercised bytecode"
                );
            }
        }
    }
}

#[test]
fn nested_operator_calls_keep_their_own_parameters_and_return_values() {
    assert_callable_parity(
        r#"struct Vec3:
    x: f64
    y: f64
    z: f64

operator +(a: Vec3, b: Vec3) -> Vec3 !{}:
    return Vec3(x=a.x + b.x, y=a.y + b.y, z=a.z + b.z)

operator *(a: Vec3, scale: f64) -> Vec3 !{}:
    return Vec3(x=a.x * scale, y=a.y * scale, z=a.z * scale)

def main() -> f64 !{}:
    mut total = 0.0
    for index in range(64):
        left = Vec3(x=f64(index), y=2.0, z=3.0)
        right = Vec3(x=4.0, y=5.0, z=6.0)
        combined = (left + right) * 2.0
        total += combined.x + combined.y + combined.z
    return total
"#,
        "6592.0",
        &["operator+", "operator*"],
    );
}

#[test]
fn transient_function_definitions_remain_correct_across_cache_eviction() {
    // More than one cache generation: nested definitions must never inherit
    // another callable's parameter slots or code after their owner returns.
    assert_callable_parity(
        r#"def first(value: int) -> int !{}:
    def delta(left: int) -> int !{}:
        return left + 7
    return delta(value)

def second(value: int) -> int !{}:
    def delta(right: int) -> int !{}:
        return right * 3
    return delta(value)

def main() -> int !{}:
    mut total = 0
    for index in range(4200):
        total += first(index) + second(index)
    return total
"#,
        "35301000",
        &["delta"],
    );
}

#[test]
fn vm_matches_tree_walker_on_calc() {
    let source =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vm_calc");
    let scratch = common::fixture_root("vm-calc-private");
    let mut results = Vec::new();
    for (engine, use_vm) in [("tree", false), ("vm", true)] {
        let project = scratch.join(engine).join("vm_calc");
        std::fs::create_dir_all(project.join("src")).unwrap();
        for entry in std::fs::read_dir(source.join("src")).unwrap() {
            let path = entry.unwrap().path();
            assert!(path.is_file());
            std::fs::copy(&path, project.join("src").join(path.file_name().unwrap())).unwrap();
        }
        if source.join("sema.toml").is_file() {
            std::fs::copy(source.join("sema.toml"), project.join("sema.toml")).unwrap();
        }
        let outcome = sema_runtime::run_project_vm(&project, use_vm).unwrap();
        assert_eq!(outcome.main_result.display(), "328493");
        results.push(outcome.main_result.display());
    }
    assert_eq!(results[0], results[1]);
    std::fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn vm_matches_tree_on_manifest_results_and_artifacts() {
    examples_manifest::run_manifest(true);
}

#[test]
#[ignore = "owned subprocess helper; invoked by the manifest gate for both engines"]
fn manifest_probe() {
    examples_manifest::probe();
}
