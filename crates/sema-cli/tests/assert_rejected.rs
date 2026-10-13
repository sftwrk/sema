//! `assert` is reserved and rejected with a fix-it (LANGUAGE §2, §5.4, D35).
//! It used to parse as an unknown directive, only warn in `sema check`, and
//! run as a silent no-op even under `SEMA_STRICT=1`; every entry point now
//! fails at parse time with the same message.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

mod common;

const FIX_IT: &str = "`assert` is reserved and not a Sema statement: use `ensure <cond>` for a hard contract (raises ContractViolation) or `check <cond>` for a soft monitored check";

const SOURCE: &str = "def main() -> int !{}:\n    assert 1 == 2\n    return 0\n";

fn project() -> PathBuf {
    let root = common::fixture_root("assert-rejected").join("assert_project");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("sema.toml"),
        "[package]\nname = \"assert_project\"\nedition = \"2026\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(root.join("src/main.sema"), SOURCE).unwrap();
    root
}

fn sema(args: &[&str], strict: bool) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sema"));
    cmd.args(args).env_remove("SEMA_STRICT");
    if strict {
        cmd.env("SEMA_STRICT", "1");
    }
    cmd.output().expect("spawn sema")
}

fn assert_rejected(args: &[&str], strict: bool) {
    let out = sema(args, strict);
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !out.status.success(),
        "{args:?} (strict={strict}) accepted `assert`: {all}"
    );
    assert!(
        all.contains(FIX_IT),
        "{args:?} (strict={strict}) did not print the fix-it: {all}"
    );
}

#[test]
fn assert_fails_check_in_project_and_file_mode() {
    let root = project();
    assert_rejected(&["check", root.to_str().unwrap()], false);
    let file = root.join("src/main.sema");
    assert_rejected(&["check", file.to_str().unwrap()], false);
}

#[test]
fn assert_fails_run_with_and_without_strict() {
    let root = project();
    assert_rejected(&["run", root.to_str().unwrap()], false);
    assert_rejected(&["run", root.to_str().unwrap()], true);
}
