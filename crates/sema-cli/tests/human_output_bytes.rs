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
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), main_sema).unwrap();
    root.canonicalize().unwrap()
}

const OK_PROJECT: &str =
    "def main() -> int !{}:\n    return 42\n\ntest \"answer\":\n    assert main() == 42\n";
const WARN_PROJECT: &str = "def main() -> int !{*}:\n    return 7\n";

const USAGE: &str = "usage: sema <tokens|parse|check|run|vm|circuit|debug|lean|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>\n";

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
    assert!(stderr.contains("sema <tokens|parse|check|run|vm|circuit|debug|lean|infer|doc|assure|repl|dap|add|remove|list|lsp> <args>"));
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
