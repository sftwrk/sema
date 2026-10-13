//! Non-TTY byte-stability gate for the Cortex restyle of the CLI's
//! human-facing surfaces. Every invocation here runs the real binary with
//! piped stdio (never a terminal), so styling must stay fully disabled and
//! each byte stream must equal the pre-restyle fixtures captured before the
//! styling landed. The forced-style cases prove the TTY path exists without
//! ever leaking into a default pipe, and that `NO_COLOR`/`SEMA_NO_COLOR`
//! outrank the force override.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

mod common;

const STYLE_VARS: [&str; 4] = ["NO_COLOR", "SEMA_NO_COLOR", "SEMA_FORCE_STYLE", "COLUMNS"];

/// Run the CLI with piped stdio and a scrubbed styling environment.
fn sema(args: &[&str], env: &[(&str, &str)], stdin: Option<&str>) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sema"));
    cmd.args(args);
    for var in STYLE_VARS {
        cmd.env_remove(var);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn sema");
    if let Some(text) = stdin {
        child
            .stdin
            .as_mut()
            .expect("stdin piped")
            .write_all(text.as_bytes())
            .expect("write stdin");
    }
    drop(child.stdin.take());
    child.wait_with_output().expect("wait sema")
}

fn project(name: &str, main_sema: &str) -> PathBuf {
    let root = common::fixture_root("human-output-bytes").join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), main_sema).unwrap();
    root.canonicalize().unwrap()
}

// `ensure`, not `assert`: `assert` is not a Sema construct and is rejected at
// parse time with a fix-it, so this "clean project" fixture must not use it.
const OK_PROJECT: &str =
    "def main() -> int !{}:\n    return 42\n\ntest \"answer\":\n    ensure main() == 42\n";
const WARN_PROJECT: &str = "def main() -> int !{*}:\n    return 7\n";

const USAGE: &str = "usage: sema <tokens|parse|check|lint|run|vm|circuit|debug|lean|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>\n";

fn assert_no_sgr(stream: &str, bytes: &[u8]) {
    assert!(
        !bytes.contains(&0x1b),
        "{stream} leaked an escape byte into a pipe: {:?}",
        String::from_utf8_lossy(bytes)
    );
}

#[test]
fn usage_bytes_are_stable_when_piped() {
    for args in [&[] as &[&str], &["--help"], &["frobnicate"]] {
        let out = sema(args, &[], None);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(out.stdout, b"", "{args:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), USAGE, "{args:?}");
    }
}

#[test]
fn check_ok_bytes_are_stable_when_piped() {
    let proj = project("style-check-ok", OK_PROJECT);
    let out = sema(&["check", proj.to_str().unwrap()], &[], None);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(out.stdout, b"");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "[sema] check: no problems found\n"
    );
}

#[test]
fn check_warning_bytes_are_stable_when_piped() {
    let proj = project("style-check-warn", WARN_PROJECT);
    let out = sema(&["check", proj.to_str().unwrap()], &[], None);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_no_sgr("stderr", &out.stderr);
    let file = proj.join("src/main.sema");
    let mut lines = stderr.lines();
    let diag = lines.next().expect("diagnostic line");
    assert!(
        diag.starts_with(&format!("{}:1:1: warning: ", file.display())),
        "plain severity label expected: {diag}"
    );
    assert_eq!(
        lines.next(),
        Some("[sema] check: 1 warning(s), no errors"),
        "{stderr}"
    );
    assert_eq!(lines.next(), None, "{stderr}");
}

#[test]
fn run_bytes_are_stable_when_piped() {
    let proj = project("style-run-ok", OK_PROJECT);
    // `run_project` reports the module-safe project name (dashes → underscores).
    let name = "style_run_ok";
    let out = sema(&["run", proj.to_str().unwrap()], &[], None);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_no_sgr("stderr", &out.stderr);
    if sema_runtime::JOURNAL_AVAILABLE {
        // The run directory is freshly minted; recover it and demand the
        // exact historical line around it.
        let runs = proj.join(".sema/runs");
        let run_dir = fs::read_dir(&runs)
            .expect("runs dir")
            .filter_map(Result::ok)
            .find(|e| e.path().is_dir())
            .expect("one run dir")
            .path();
        assert_eq!(
            stderr,
            format!(
                "\n[sema] {name} completed; journal at {}\n",
                run_dir.join("journal.jsonl").display()
            )
        );
    } else {
        assert_eq!(
            stderr,
            format!("\n[sema] {name} completed; journaling disabled at compile time\n")
        );
    }
}

#[test]
fn assure_bytes_are_stable_when_piped() {
    let proj = project("style-assure-ok", OK_PROJECT);
    let out = sema(&["assure", proj.to_str().unwrap()], &[], None);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "[sema assure] grade: silver\n  tests: 1/1 passed\n  properties: 0/0 held\n[sema assure] PASS (silver)\n"
    );
    assert_no_sgr("stderr", &out.stderr);
}

#[test]
fn repl_bytes_are_stable_when_piped() {
    let out = sema(&["repl"], &[], Some("1 + 1\n"));
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "sema repl — expressions print their value; `:help` for commands, Ctrl-D to exit.\nsema> 2\nsema> \n"
    );
}

#[test]
fn repl_snippets_run_the_clause_validation() {
    // A bodiless `solve` used to hit a debug_assert panic; clause lines the
    // REPL cannot read used to be accepted silently.
    let out = sema(
        &["repl"],
        &[],
        Some("solve all\nrestart limit=1\nbudget model_calls=1\nx = 2\nx\n"),
    );
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("ClauseError: `solve` takes a block"),
        "{stderr}"
    );
    assert!(
        stderr.contains("ClauseError: `restart` is a clause of a `supervise:` block"),
        "{stderr}"
    );
    assert!(
        stderr.contains("ClauseError: `budget` caps a model-backed callable"),
        "{stderr}"
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("sema> 2"));
}

#[test]
fn no_color_outranks_the_force_override() {
    let proj = project("style-no-color", OK_PROJECT);
    for gate in ["NO_COLOR", "SEMA_NO_COLOR"] {
        let out = sema(
            &["check", proj.to_str().unwrap()],
            &[(gate, "1"), ("SEMA_FORCE_STYLE", "1")],
            None,
        );
        assert_eq!(out.status.code(), Some(0), "{gate}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "[sema] check: no problems found\n",
            "{gate} must defeat SEMA_FORCE_STYLE"
        );
    }
}

#[test]
fn forced_style_paints_check_and_assure() {
    let proj = project("style-forced", OK_PROJECT);
    let check = sema(
        &["check", proj.to_str().unwrap()],
        &[("SEMA_FORCE_STYLE", "1")],
        None,
    );
    assert_eq!(check.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(stderr.contains('\u{1b}'), "expected SGR under force");
    assert!(stderr.contains('✓'), "expected the OK glyph: {stderr}");
    assert!(stderr.contains("[sema] check: no problems found"));

    let assure = sema(
        &["assure", proj.to_str().unwrap()],
        &[("SEMA_FORCE_STYLE", "1")],
        None,
    );
    assert_eq!(assure.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&assure.stdout);
    assert!(
        stdout.contains('╭') && stdout.contains('╰'),
        "boxed verdict"
    );
    assert!(stdout.contains("[sema assure] PASS (silver)"));
}

#[test]
fn forced_style_usage_shows_the_mascot_and_keeps_the_exit_code() {
    let out = sema(&[], &[("SEMA_FORCE_STYLE", "1")], None);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains('█'), "mascot pixels expected: {stderr}");
    assert!(stderr.contains("sema <tokens|parse|check|lint|run|vm|circuit|debug|lean|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>"));
}

#[test]
fn forced_style_repl_prepends_the_splash_only() {
    let plain = sema(&["repl"], &[], Some("1 + 1\n"));
    let styled = sema(&["repl"], &[("SEMA_FORCE_STYLE", "1")], Some("1 + 1\n"));
    assert_eq!(styled.status.code(), Some(0));
    let plain_out = String::from_utf8_lossy(&plain.stdout).into_owned();
    let styled_out = String::from_utf8_lossy(&styled.stdout).into_owned();
    assert!(
        styled_out.ends_with(&plain_out),
        "the splash must strictly prepend; REPL bytes may not change"
    );
    let splash = &styled_out[..styled_out.len() - plain_out.len()];
    assert!(splash.contains('█'), "splash mascot expected");
    assert!(splash.contains("· S E M A ·  neurosymbolic language"));
    assert!(splash.contains(concat!("v", env!("CARGO_PKG_VERSION"))));
}

// ---------------------------------------------------------------------------
// `sema assure` gate surface: a failing test must be visible AND non-zero, and
// `--grade` must be a real flag rather than a substituted default. Regression
// for the run that printed `tests: 1/1 passed` / PASS / exit 0 for a project
// whose only test was `check false`.
// ---------------------------------------------------------------------------

const FAILING_CHECK_PROJECT: &str =
    "def main() -> int !{}:\n    return 1\n\ntest \"this test must fail\":\n    check false\n";

/// Write `sema.toml` into a project built by [`project`].
fn with_manifest(root: &PathBuf, body: &str) -> PathBuf {
    fs::write(root.join("sema.toml"), body).unwrap();
    root.clone()
}

#[test]
fn assure_fails_loudly_when_a_check_fails() {
    let proj = project("assure-failing-check", FAILING_CHECK_PROJECT);
    let out = sema(&["assure", proj.to_str().unwrap()], &[], None);
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert_eq!(
        out.status.code(),
        Some(1),
        "a failed gate must exit non-zero"
    );
    assert!(stdout.contains("tests: 0/1 passed"), "{stdout}");
    assert!(stdout.contains("[sema assure] FAIL"), "{stdout}");
    // A bare 0/1 is not enough for a CI log: name the test and the reason.
    assert!(stdout.contains("this test must fail"), "{stdout}");
    assert!(stdout.contains("ok=false"), "{stdout}");
    assert_no_sgr("stdout", &out.stdout);
}

#[test]
fn assure_honours_the_manifest_grade_when_no_flag_is_given() {
    let proj = with_manifest(
        &project("assure-manifest-bronze", OK_PROJECT),
        "[package]\nname = \"assure-manifest-bronze\"\n\n[assurance]\ndefault = \"bronze\"\n",
    );
    let out = sema(&["assure", proj.to_str().unwrap()], &[], None);
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert_eq!(out.status.code(), Some(0), "{stdout}");
    assert!(stdout.contains("[sema assure] grade: bronze"), "{stdout}");
    assert!(stdout.contains("PASS (bronze)"), "{stdout}");
}

#[test]
fn explicit_grade_flag_beats_the_manifest() {
    let proj = with_manifest(
        &project("assure-flag-over-manifest", OK_PROJECT),
        "[package]\nname = \"assure-flag-over-manifest\"\n\n[assurance]\ndefault = \"bronze\"\n",
    );
    let out = sema(
        &["assure", proj.to_str().unwrap(), "--grade", "gold"],
        &[],
        None,
    );
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert!(stdout.contains("[sema assure] grade: gold"), "{stdout}");
}

/// `--grade` must consume its value: the flag may precede the project dir
/// without the grade being mistaken for the directory.
#[test]
fn grade_flag_may_precede_the_project_directory() {
    let proj = project("assure-flag-first", OK_PROJECT);
    let out = sema(
        &["assure", "--grade", "bronze", proj.to_str().unwrap()],
        &[],
        None,
    );
    let stdout = String::from_utf8_lossy(&out.stdout);

    assert_eq!(out.status.code(), Some(0), "{stdout}");
    assert!(stdout.contains("[sema assure] grade: bronze"), "{stdout}");
}

#[test]
fn unknown_grade_is_a_usage_error() {
    let proj = project("assure-bad-grade", OK_PROJECT);
    let out = sema(
        &["assure", proj.to_str().unwrap(), "--grade", "wibble"],
        &[],
        None,
    );
    let stderr = String::from_utf8_lossy(&out.stderr);

    assert_eq!(out.status.code(), Some(2), "usage errors exit 2: {stderr}");
    assert!(stderr.contains("wibble"), "{stderr}");
    for grade in ["bronze", "silver", "gold"] {
        assert!(stderr.contains(grade), "{stderr} must name {grade}");
    }
}

#[test]
fn grade_flag_without_a_value_is_a_usage_error() {
    let proj = project("assure-dangling-grade", OK_PROJECT);
    let out = sema(&["assure", proj.to_str().unwrap(), "--grade"], &[], None);

    assert_eq!(out.status.code(), Some(2));
}

/// Every way a test can fail must reach CI the same way: a named failing test,
/// a `0/1` count, a FAIL verdict and a non-zero exit. Exercised through the
/// real binary because the exit code is the only part CI actually reads.
#[test]
fn every_test_failure_mode_exits_non_zero() {
    let cases = [
        (
            "assure-exit-check",
            "def main() -> int !{}:\n    return 1\n\ntest \"boom\":\n    check false\n",
        ),
        (
            "assure-exit-require",
            "def guarded(value: int) -> int !{}:\n    require value > 0\n    return value\n\ntest \"boom\":\n    ensure guarded(-1) == -1\n\ndef main() -> None !{}:\n    pass\n",
        ),
        (
            "assure-exit-ensure",
            "test \"boom\":\n    ensure 1 == 2\n\ndef main() -> None !{}:\n    pass\n",
        ),
        (
            "assure-exit-runtime-error",
            "def divide(numerator: int, denominator: int) -> int !{}:\n    return numerator / denominator\n\ntest \"boom\":\n    ensure divide(1, 0) == 0\n\ndef main() -> None !{}:\n    pass\n",
        ),
    ];

    for (name, source) in cases {
        let proj = project(name, source);
        let out = sema(&["assure", proj.to_str().unwrap()], &[], None);
        let stdout = String::from_utf8_lossy(&out.stdout);

        assert_eq!(out.status.code(), Some(1), "{name}: {stdout}");
        assert!(stdout.contains("tests: 0/1 passed"), "{name}: {stdout}");
        assert!(stdout.contains("[sema assure] FAIL"), "{name}: {stdout}");
        assert!(
            stdout.contains("boom"),
            "{name} must name the test: {stdout}"
        );
    }
}
