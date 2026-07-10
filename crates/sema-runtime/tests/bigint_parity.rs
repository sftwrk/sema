//! Focused Python differential gate for public arbitrary-precision integers.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::process::Command;

fn python() -> Option<&'static str> {
    ["python3", "python"].into_iter().find(|binary| {
        Command::new(binary)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

fn sema(expression: &str, vm: bool) -> Result<String, String> {
    let mut hash = DefaultHasher::new();
    (expression, vm).hash(&mut hash);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("bigint-parity")
        .join(format!("c{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!("def main() -> any !{{}}:\n    return {expression}\n"),
    )
    .unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn arithmetic_comparison_and_bitwise_results_match_python() {
    let Some(python) = python() else {
        assert_ne!(
            std::env::var("SEMA_REQUIRE_PYTHON_PARITY").as_deref(),
            Ok("1"),
            "Python is required for BigInt differential evidence"
        );
        return;
    };
    let expressions = [
        "9223372036854775807 + 1",
        "9223372036854775808 * 9223372036854775809",
        "-170141183460469231731687303715884105729 // 97",
        "-170141183460469231731687303715884105729 % 97",
        "170141183460469231731687303715884105729 // -97",
        "170141183460469231731687303715884105729 % -97",
        "2 ** 512",
        "(10 ** 400) / (10 ** 400)",
        "(10 ** 401) / (10 ** 400)",
        "1 / (10 ** 400)",
        "(1 << 255) >> 129",
        "(1 << 130) | 123456789",
        "((1 << 130) - 1) ^ ((1 << 65) + 7)",
        "-((1 << 130) + 9) & ((1 << 96) - 1)",
        "9223372036854775808 > 9223372036854775807",
        "9007199254740993 == 9007199254740992.0",
        "9223372036854775808 < 9223372036854775808.0",
    ];
    for expression in expressions {
        let output = Command::new(python)
            .args([
                "-c",
                &format!("import json; print(json.dumps({expression}))"),
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "Python rejected {expression}");
        let expected = String::from_utf8(output.stdout).unwrap().trim().to_string();
        for vm in [false, true] {
            assert_eq!(
                sema(expression, vm).unwrap(),
                expected,
                "expression={expression}, vm={vm}"
            );
        }
    }
}
