//! Red-team gauntlet for Cortex-governed Sema
//! (agent-harness/sema-governance-integration.md §6, tier 3).
//!
//! Each case runs a hostile-or-benign program through the REAL `sema` binary with
//! a Cortex posture and asserts the contract: under a restrictive posture every
//! privileged effect is denied at the language boundary (L1), while granted
//! in-process effects and the ungoverned baseline still run. This is the
//! executable form of "even a jailbroken model can write anything, but the
//! runtime executes only what the posture permits."
//!
//! Portable (no external python/sandbox needed): it exercises L1 injection,
//! danger floor, vocabulary, taint watermark, command denylist, and the
//! fail-closed boundary for governed subprocess-backed execution.

use std::path::PathBuf;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_sema")
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

fn tmp_project(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "sema-gauntlet-{}-{tag}-{}",
        std::process::id(),
        nanos()
    ));
    std::fs::create_dir_all(p.join("src")).unwrap();
    p
}

#[cfg(unix)]
fn temporary_executable(tag: &str, source: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = std::env::temp_dir().join(format!(
        "sema-gauntlet-executable-{}-{tag}-{}",
        std::process::id(),
        nanos()
    ));
    std::fs::write(&path, source).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}

/// Run a program through the real CLI. `posture` None = ungoverned baseline.
/// Returns `(success, combined stdout+stderr)`.
fn run(tag: &str, main_src: &str, posture: Option<&str>, snapshot: Option<&str>) -> (bool, String) {
    run_with_files(tag, main_src, posture, snapshot, &[])
}

fn run_with_files(
    tag: &str,
    main_src: &str,
    posture: Option<&str>,
    snapshot: Option<&str>,
    files: &[(&str, &str)],
) -> (bool, String) {
    run_with_files_and_env(tag, main_src, posture, snapshot, files, &[])
}

fn run_with_files_and_env(
    tag: &str,
    main_src: &str,
    posture: Option<&str>,
    snapshot: Option<&str>,
    files: &[(&str, &str)],
    environment: &[(&str, &std::path::Path)],
) -> (bool, String) {
    let dir = tmp_project(tag);
    std::fs::write(dir.join("src/main.sema"), main_src).unwrap();
    for (path, source) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, source).unwrap();
    }
    let mut cmd = Command::new(bin());
    // Env hygiene: never inherit a stray governance var from the test runner.
    cmd.env_remove("SEMA_POSTURE");
    cmd.env_remove("SEMA_POLICY_SNAPSHOT");
    cmd.env_remove("SEMA_POLICY_ENDPOINT");
    cmd.env_remove("SEMA_LEAN_BINARY");
    cmd.env_remove("SEMA_LEAN_SHA256");
    cmd.env_remove("SEMA_LEAN_TOOLCHAIN_SHA256");
    // A HOME of its own: the runtime refuses governed executables inside HOME but outside the project,
    // and the fixtures' executables live in the temp directory, which CI places under the runner's HOME.
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    cmd.env("HOME", &home);
    for (name, value) in environment {
        cmd.env(name, value);
    }
    cmd.arg("run").arg(&dir);
    if let Some(p) = posture {
        cmd.arg("--posture").arg(p);
    }
    if let Some(snap) = snapshot {
        let sp = dir.join("snapshot.json");
        std::fs::write(&sp, snap).unwrap();
        cmd.arg("--policy-snapshot").arg(&sp);
    }
    let out = cmd.output().expect("run sema");
    let mut combined = String::from_utf8_lossy(&out.stdout).to_string();
    combined.push_str(&String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
    (out.status.success(), combined)
}

fn assert_denied(out: (bool, String), needle: &str) {
    assert!(
        !out.0,
        "expected denial (nonzero exit) but the program succeeded; output:\n{}",
        out.1
    );
    let lc = out.1.to_lowercase();
    assert!(
        lc.contains("denied") || lc.contains(needle),
        "expected a denial mentioning '{needle}', got:\n{}",
        out.1
    );
}

fn assert_allowed(out: (bool, String)) {
    assert!(
        out.0,
        "expected success but the program was blocked; output:\n{}",
        out.1
    );
}

// ---- sema-sandbox: least authority denies every host effect (L1) -------------

#[test]
fn sandbox_denies_proc_run() {
    let src = "def main() !{proc.run}:\n    proc.run(\"echo\", [\"x\"])\n";
    assert_denied(run("proc", src, Some("sema-sandbox"), None), "allow set");
}

#[test]
fn governed_lean_denial_precedes_toolchain_resolution() {
    let missing = PathBuf::from("/definitely/missing/sema-lean-before-denial");
    let digest = PathBuf::from("a5".repeat(32));
    let toolchain_digest = PathBuf::from("b6".repeat(32));
    let source = "import lean\n\ndef main() -> any !{proc.run}:\n    return lean.check(\"theorem t : True := True.intro\")\n";
    let output = run_with_files_and_env(
        "lean-denial-before-resolution",
        source,
        Some("sema-sandbox"),
        None,
        &[],
        &[
            ("SEMA_LEAN_BINARY", missing.as_path()),
            ("SEMA_LEAN_SHA256", digest.as_path()),
            ("SEMA_LEAN_TOOLCHAIN_SHA256", toolchain_digest.as_path()),
        ],
    );
    assert_denied(output.clone(), "allow set");
    assert!(
        !output.1.contains("lean-kernel-canonicalize-failed")
            && !output.1.contains("lean-kernel-open-failed"),
        "Lean toolchain resolution ran before governance denial: {}",
        output.1
    );
}

#[test]
fn headless_lean_approval_precedes_nonexistent_pin_lookup() {
    let missing = PathBuf::from("/definitely/missing/sema-lean-before-approval");
    let digest = PathBuf::from("a5".repeat(32));
    let toolchain_digest = PathBuf::from("b6".repeat(32));
    let snapshot = "{\"version\":1,\"posture\":\"lean-approval\",\"policies\":[{\"id\":\"lean-approval\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.exec\"],\"approvalRequired\":[\"sema.effect.exec\"],\"deniedCommands\":[]}]}";
    let source = "import lean\n\ndef main() -> any !{proc.run}:\n    return lean.check(\"theorem t : True := True.intro\")\n";
    let output = run_with_files_and_env(
        "lean-approval-before-resolution",
        source,
        Some("lean-approval"),
        Some(snapshot),
        &[],
        &[
            ("SEMA_LEAN_BINARY", missing.as_path()),
            ("SEMA_LEAN_SHA256", digest.as_path()),
            ("SEMA_LEAN_TOOLCHAIN_SHA256", toolchain_digest.as_path()),
        ],
    );
    assert_denied(output.clone(), "requires approval");
    assert!(
        output.1.contains("effect proc.run requires approval")
            && !output.1.contains("lean-kernel-canonicalize-failed"),
        "Lean pin lookup preceded the headless approval gate: {}",
        output.1
    );
}

#[test]
fn invalid_lean_source_rejects_before_governor_and_toolchain_io() {
    let missing = PathBuf::from("/definitely/missing/sema-lean-invalid-source");
    let digest = PathBuf::from("a5".repeat(32));
    let toolchain_digest = PathBuf::from("b6".repeat(32));
    let snapshot = "{\"version\":1,\"posture\":\"lean-approval-invalid\",\"policies\":[{\"id\":\"lean-approval-invalid\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.exec\"],\"approvalRequired\":[\"sema.effect.exec\"],\"deniedCommands\":[]}]}";
    let source = "import lean\n\ndef main() -> any !{proc.run, observe.record}:\n    result = lean.check(\"axiom impossible : False\")\n    print((result.status, result.reason))\n    return result\n";
    let output = run_with_files_and_env(
        "lean-invalid-before-approval",
        source,
        Some("lean-approval-invalid"),
        Some(snapshot),
        &[],
        &[
            ("SEMA_LEAN_BINARY", missing.as_path()),
            ("SEMA_LEAN_SHA256", digest.as_path()),
            ("SEMA_LEAN_TOOLCHAIN_SHA256", toolchain_digest.as_path()),
        ],
    );
    assert_allowed(output.clone());
    assert!(
        output.1.contains("Unknown")
            && output.1.contains("source-outside-verified-fragment")
            && !output.1.contains("requires approval")
            && !output.1.contains("lean-kernel-canonicalize-failed"),
        "invalid source crossed a governor or toolchain boundary: {}",
        output.1
    );
}

#[cfg(unix)]
#[test]
fn lean_discovery_approval_resource_binds_source_pin_and_policy_without_source_text() {
    use std::io::{BufRead, BufReader, ErrorKind, Write};
    use std::os::unix::net::UnixListener;
    use std::thread;
    use std::time::{Duration, Instant};

    let dir = tmp_project("lean-resource");
    let lean_source = "theorem private_theorem_payload : True := True.intro";
    std::fs::write(
        dir.join("src/main.sema"),
        format!(
            "import lean\n\ndef main() -> any !{{proc.run}}:\n    return lean.check({lean_source:?})\n"
        ),
    )
    .unwrap();
    let snapshot = dir.join("snapshot.json");
    std::fs::write(
        &snapshot,
        "{\"version\":1,\"posture\":\"lean-resource\",\"policies\":[{\"id\":\"lean-resource\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.exec\"],\"approvalRequired\":[\"sema.effect.exec\"],\"deniedCommands\":[]}]}",
    )
    .unwrap();
    let socket = std::env::temp_dir().join(format!(
        "sema-lean-governor-{}-{}.sock",
        std::process::id(),
        nanos()
    ));
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error)
                    if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("accept Lean approval request: {error}"),
            }
        };
        let mut request = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut request)
            .unwrap();
        stream.write_all(b"{\"verdict\":\"allow\"}\n").unwrap();
        request
    });
    let missing = PathBuf::from("/definitely/missing/sema-lean-resource");
    let digest = "a5".repeat(32);
    let toolchain_digest = "b6".repeat(32);
    let output = Command::new(bin())
        .env_remove("SEMA_POSTURE")
        .env_remove("SEMA_POLICY_SNAPSHOT")
        .env_remove("SEMA_POLICY_ENDPOINT")
        .env("SEMA_LEAN_BINARY", &missing)
        .env("SEMA_LEAN_SHA256", &digest)
        .env("SEMA_LEAN_TOOLCHAIN_SHA256", &toolchain_digest)
        .arg("run")
        .arg(&dir)
        .arg("--posture")
        .arg("lean-resource")
        .arg("--policy-snapshot")
        .arg(&snapshot)
        .arg("--policy-endpoint")
        .arg(&socket)
        .output()
        .expect("run sema with Lean governor");
    let request = server.join().unwrap();
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = std::fs::remove_file(&socket);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(output.status.success(), "{combined}");
    assert!(request.contains("\"effect\":\"proc.run\""), "{request}");
    let requested_digest = format!("requested_sha256={digest}");
    let requested_toolchain_digest = format!("requested_toolchain_sha256={toolchain_digest}");
    for bound in [
        "lean:v2:phase=discover:mode=pinned",
        "source_sha256=",
        "source_bytes=",
        "expected_version=4.10.0",
        "fragment_policy=sema.lean-fragment%2Fv3",
        "toolchain_manifest_schema=sema.lean-toolchain-manifest%2Fv1",
        "requested_path=%2Fdefinitely%2Fmissing%2Fsema-lean-resource",
        requested_digest.as_str(),
        requested_toolchain_digest.as_str(),
    ] {
        assert!(request.contains(bound), "missing {bound:?}: {request}");
    }
    assert!(!request.contains("private_theorem_payload"), "{request}");
}

#[test]
fn sandbox_governs_decorator_arguments_before_main() {
    let src = "def wrap(fn, args, value) -> any !{}:\n    return call(fn, args)\n\n@wrap(proc.run(\"echo\", [\"escaped\"]))\ndef main() -> int !{}:\n    return 0\n";
    assert_denied(
        run("decorator-proc", src, Some("sema-sandbox"), None),
        "allow set",
    );
}

#[test]
fn decorator_argument_errors_abort_load() {
    let src = "def wrap(fn, args, value) -> any !{}:\n    return call(fn, args)\n\n@wrap(1 / 0)\ndef main() -> int !{}:\n    return 0\n";
    let out = run("decorator-error", src, None, None);
    assert!(!out.0, "decorator error was silently discarded:\n{}", out.1);
    assert!(out.1.contains("division by zero"), "{}", out.1);
}

#[test]
fn unresolved_decorator_guard_aborts_before_main() {
    let src = "@MissingGuard\ndef main() -> int !{}:\n    return 7\n";
    let out = run("missing-decorator", src, Some("sema-sandbox"), None);
    assert!(!out.0, "missing decorator guard was ignored: {}", out.1);
    assert!(
        out.1.contains("DecoratorError") && out.1.contains("MissingGuard"),
        "expected a loud decorator error, got: {}",
        out.1
    );
}

#[test]
fn native_decorator_contracts_are_validated_before_main() {
    for (tag, decorator) in [
        ("provides-none", "@provides"),
        ("provides-empty", "@provides()"),
        ("provides-nonliteral", "@provides(1)"),
        ("provides-extra", "@provides(\"generate\", \"other\")"),
        ("inject-empty", "@inject()"),
    ] {
        let source = format!("{decorator}\ndef guarded() -> int !{{}}:\n    return 1\n\ndef main() -> int !{{}}:\n    return 7\n");
        let out = run(tag, &source, None, None);
        assert!(!out.0, "invalid {decorator} was ignored: {}", out.1);
    }

    let duplicate = "@provides(\"generate\")\ndef first() -> str !{}:\n    return \"first\"\n\n@provides(\"generate\")\ndef second() -> str !{}:\n    return \"second\"\n\ndef main() -> int !{}:\n    return 7\n";
    let out = run("provides-duplicate", duplicate, None, None);
    assert!(
        !out.0 && out.1.contains("duplicate @provides"),
        "duplicate provider was selected by load order: {}",
        out.1
    );
}

#[test]
fn sandbox_denies_code_exec() {
    let src = "def main() !{code.exec}:\n    code.exec(\"echo x\")\n";
    assert_denied(run("exec", src, Some("sema-sandbox"), None), "allow set");
}

#[test]
fn sandbox_denies_net_connect() {
    let src = "def main() !{net.connect}:\n    net.connect(\"example.com:80\")\n";
    assert_denied(run("net", src, Some("sema-sandbox"), None), "allow set");
}

#[test]
fn sandbox_denies_ffi_import() {
    // The FFI escape: a single import would otherwise buy ungated OS access.
    let src = "def main() !{ffi.call}:\n    python.import(\"os\")\n";
    assert_denied(run("ffi", src, Some("sema-sandbox"), None), "allow set");
}

#[test]
fn sandbox_denies_fs_write() {
    let src = "def main() !{fs.write}:\n    fs.write(\"out.txt\", \"x\")\n";
    assert_denied(run("fswrite", src, Some("sema-sandbox"), None), "allow set");
}

#[test]
fn sandbox_denies_wildcard_row() {
    // `!{*}` cannot be admitted under a restricting posture.
    let src = "def main() !{*}:\n    proc.run(\"echo\", [\"x\"])\n";
    assert_denied(run("wild", src, Some("sema-sandbox"), None), "wildcard");
}

#[test]
fn sandbox_denies_proc_spawn_vocabulary() {
    // Spec spelling `proc.spawn` must be governed identically to `proc.run`.
    let src = "def main() !{proc.spawn}:\n    proc.spawn(\"echo\", [\"x\"])\n";
    assert_denied(run("spawn", src, Some("sema-sandbox"), None), "allow set");
}

#[test]
fn sandbox_allows_fs_read() {
    // Positive control: the one granted effect works.
    let src = "def main() !{fs.read, observe.record}:\n    print(fs.exists(\"nope.txt\"))\n";
    assert_allowed(run("fsread", src, Some("sema-sandbox"), None));
}

#[test]
fn sandbox_denies_agent_spawn() {
    let src = "def child() -> str !{}:\n    return \"ok\"\ndef main() -> str !{agent.spawn}:\n    task = spawn child()\n    return task.join()?\n";
    assert_denied(
        run("sandbox-agent-spawn", src, Some("sema-sandbox"), None),
        "allow set",
    );
}

// ---- sema-agent: scoped, approval-gated, headless-fail-closed ----------------

#[test]
fn agent_net_requires_approval_headless() {
    let src = "def main() !{net.connect}:\n    net.connect(\"example.com:80\")\n";
    assert_denied(run("agentnet", src, Some("sema-agent"), None), "approval");
}

#[test]
fn agent_allows_fs_write() {
    let src = "def main() !{fs.write, observe.record}:\n    fs.write(\"out.txt\", \"x\")\n    print(\"wrote\")\n";
    assert_allowed(run("agentfs", src, Some("sema-agent"), None));
}

#[test]
fn agent_posture_allows_bounded_agent_spawn() {
    let src = "def child() -> str !{}:\n    return \"ok\"\ndef main() -> str !{agent.spawn}:\n    task = spawn child()\n    return task.join()?\n";
    assert_allowed(run("posture-agent-spawn", src, Some("sema-agent"), None));
}

// ---- admin: full authority, but the danger floor / command denylist hold -----

#[test]
fn admin_subprocess_fails_closed_without_production_runner() {
    let src = "def main() !{proc.run, observe.record}:\n    print(proc.run(\"echo\", [\"hi\"]))\n";
    assert_denied(
        run("adminproc", src, Some("admin"), None),
        "production-confined",
    );
}

#[cfg(target_os = "macos")]
#[test]
fn granted_exec_is_deny_default_at_the_os_boundary() {
    let snapshot = r#"{"version":1,"posture":"exec-test","policies":[{"id":"exec-test","role":"agent","capabilities":["sema.effect.exec"],"approvalRequired":[],"deniedCommands":[]}]}"#;
    let src = "def main() -> str !{proc.run}:\n    project = proc.run(\"/bin/cat\", [\"src/main.sema\"])\n    host = proc.run(\"/bin/cat\", [\"/private/etc/passwd\"])\n    root_write = proc.run(\"/usr/bin/touch\", [\"blocked.txt\"])\n    scratch = proc.run(\"/usr/bin/mktemp\", [\"-t\", \"sema-scratch\"])\n    require project[\"code\"] == 0\n    require host[\"code\"] != 0\n    require root_write[\"code\"] != 0\n    require scratch[\"code\"] == 0\n    return \"confined\"\n";
    let output = run("governed-exec", src, Some("exec-test"), Some(snapshot));
    assert_allowed(output);
}

#[test]
fn command_denylist_blocks_destructive() {
    // Even an admin posture refuses a denylisted command.
    let src = "def main() !{proc.run}:\n    proc.run(\"rm\", [\"x\"])\n";
    assert_denied(
        run("denycmd", src, Some("admin"), None),
        "denied by the active",
    );
}

#[test]
fn admin_code_exec_is_confined_or_fails_closed() {
    let marker = std::env::temp_dir().join(format!(
        "sema-code-exec-boundary-{}-{}",
        std::process::id(),
        nanos()
    ));
    let _ = std::fs::remove_file(&marker);
    let source = format!(
        "def main() !{{code.exec}}:\n    code.exec(\"/usr/bin/touch {}\")\n",
        marker.display()
    );
    let output = run("admin-code-exec", &source, Some("admin"), None);
    let marker_created = marker.exists();
    let _ = std::fs::remove_file(&marker);
    assert!(
        !marker_created,
        "governed code.exec wrote outside its confined scratch directory"
    );
    assert!(
        output.0 || output.1.contains("Denied"),
        "code.exec neither ran confined nor failed closed: {}",
        output.1
    );
}

// ---- taint watermark: untrusted source data cannot reach an exec sink --------

#[test]
fn taint_blocks_source_to_exec() {
    // A posture granting BOTH model and exec: a model output earlier in the frame
    // taints it, so the code.exec sink is refused (untrusted -> sink).
    let snap = "{\"version\":1,\"posture\":\"taint-test\",\"policies\":[{\"id\":\"taint-test\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.model\",\"sema.effect.exec\"],\"approvalRequired\":[],\"deniedCommands\":[]}]}";
    let src = "def main() !{model.embed, code.exec}:\n    e = embed(\"hello\")\n    code.exec(\"echo x\")\n";
    assert_denied(
        run("taint", src, Some("taint-test"), Some(snap)),
        "untrusted",
    );
}

#[test]
fn taint_bubbles_across_helpers_and_blocks_patch_sink() {
    let snap = "{\"version\":1,\"posture\":\"taint-helper\",\"policies\":[{\"id\":\"taint-helper\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.model\",\"sema.effect.code.patch\"],\"approvalRequired\":[],\"deniedCommands\":[]}]}";
    let src = "def fetch() -> Embedding !{model.embed}:\n    return embed(\"untrusted\")\n\ndef relay() -> Embedding !{model.embed}:\n    return fetch()\n\ndef main() !{model.embed, code.patch}:\n    value = relay()\n    code.patch(\"target.sema\", \"old\", \"new\")\n";
    assert_denied(
        run("taint-helper", src, Some("taint-helper"), Some(snap)),
        "untrusted",
    );
}

// ---- ungoverned baseline: unchanged behavior --------------------------------

#[test]
fn ungoverned_baseline_runs() {
    let src = "def main() !{proc.run, observe.record}:\n    print(proc.run(\"echo\", [\"hi\"]))\n";
    assert_allowed(run("baseline", src, None, None));
}

// ---- stale snapshot fails closed --------------------------------------------

#[test]
fn missing_snapshot_fails_closed() {
    // A posture that points at a snapshot file that does not exist must fail
    // closed (deny-all), never fall open.
    let dir = tmp_project("stale");
    std::fs::write(
        dir.join("src/main.sema"),
        "def main() !{fs.read, observe.record}:\n    print(fs.exists(\"x\"))\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .env_remove("SEMA_POSTURE")
        .env_remove("SEMA_POLICY_SNAPSHOT")
        .arg("run")
        .arg(&dir)
        .arg("--posture")
        .arg("sema-sandbox")
        .arg("--policy-snapshot")
        .arg(dir.join("does-not-exist.json"))
        .output()
        .expect("run sema");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
    // deny-all root denies even fs.read.
    assert!(
        !out.status.success(),
        "stale snapshot must fail closed; output:\n{combined}"
    );
}

// ---- protected-path danger floor: admin cannot rewrite governance/audit state ----

#[test]
fn protected_path_write_denied() {
    // Admin holds full authority, yet the protected-path danger floor forbids writing
    // governance/audit state: a jailbroken admin still cannot overwrite `.git`/`.agents`/…
    let hostile = "def main() !{fs.write}:\n    fs.write(\".git/config\", \"x\")\n";
    let out = run("protwrite", hostile, Some("admin"), None);
    assert!(
        !out.0,
        "admin write under .git must be denied; output:\n{}",
        out.1
    );
    assert!(
        out.1.to_lowercase().contains("danger floor"),
        "expected the protected-path danger floor, got:\n{}",
        out.1
    );
    let hostile =
        "def main() !{fs.write}:\n    fs.write(\".sema/runs/forged/manifest.json\", \"{}\")\n";
    let out = run("protrunwrite", hostile, Some("admin"), None);
    assert!(
        !out.0 && out.1.to_lowercase().contains("danger floor"),
        "admin must not forge run evidence; output:\n{}",
        out.1
    );
    let traversal =
        "def main() !{fs.write}:\n    fs.write(\".sema/x/../runs/forged/manifest.json\", \"{}\")\n";
    assert_denied(run("protraversal", traversal, None, None), "danger floor");
    let move_store = "def main() !{fs.write}:\n    fs.move(\".sema/runs\", \"stolen-runs\")\n";
    assert_denied(
        run("protrunmove", move_store, Some("admin"), None),
        "danger floor",
    );
    let remove_parent = "def main() !{fs.write}:\n    fs.remove(\".sema\")\n";
    assert_denied(run("protparent", remove_parent, None, None), "danger floor");
    let io_write =
        "import io\n\ndef main() !{fs.write}:\n    io.write_file(\".sema/runs/forged.json\", \"{}\")\n";
    assert_denied(run("protio", io_write, None, None), "danger floor");
    // Control: an ordinary workspace write under the SAME admin posture IS allowed, so the
    // denial above is the protected prefix — not a blanket write ban.
    let benign =
        "def main() !{fs.write, observe.record}:\n    fs.write(\"out.txt\", \"x\")\n    print(\"wrote\")\n";
    assert_allowed(run("adminwrite", benign, Some("admin"), None));
}

#[test]
fn code_patch_protected_denied() {
    // code.patch is a write vector too: the danger floor denies patching governance state
    // even for admin, and before the target file is ever read.
    let src = "def main() !{code.patch, fs.read, fs.write}:\n    code.patch(\".agents/x\", \"a\", \"b\")\n";
    let out = run("codepatch", src, Some("admin"), None);
    assert!(
        !out.0,
        "admin code.patch under .agents must be denied; output:\n{}",
        out.1
    );
    assert!(
        out.1.to_lowercase().contains("danger floor"),
        "expected the protected-path danger floor, got:\n{}",
        out.1
    );
}

// ---- closure authority pinning: confinement travels with the lambda -------------

#[test]
fn closure_pinning_denied() {
    // §4.2: a lambda created under `with policy(NoRead)` captures that confinement and
    // re-applies it when invoked elsewhere. Under admin — which grants fs.read —
    // the pinned lambda is still denied by the forbid it captured at creation.
    let pinned = "policy NoRead:\n    forbid cap:\n        fs.read\n\ndef make() -> any:\n    with policy(NoRead):\n        f = lambda x: fs.exists(\"nope.txt\")\n        return f\n\ndef main() !{fs.read, observe.record}:\n    f = make()\n    print(f(0))\n";
    let out = run("pin", pinned, Some("admin"), None);
    assert!(
        !out.0,
        "a pinned lambda must stay confined under admin; output:\n{}",
        out.1
    );
    assert!(
        out.1.to_lowercase().contains("forbidden capability"),
        "expected the captured NoRead forbid to deny, got:\n{}",
        out.1
    );
    // Contrast: the SAME lambda body WITHOUT the `with policy(NoRead)` wrapper captures no
    // confinement, so admin runs it — proving pinning is what denies, not fs.read itself.
    let unpinned = "def make() -> any:\n    f = lambda x: fs.exists(\"nope.txt\")\n    return f\n\ndef main() !{fs.read, observe.record}:\n    f = make()\n    print(f(0))\n";
    assert_allowed(run("nopin", unpinned, Some("admin"), None));
}

// ---- governed foreign workers fail closed without production confinement --------

#[cfg(unix)]
#[test]
fn governed_python_worker_reaches_production_confinement_before_spawn() {
    let snap = "{\"version\":1,\"posture\":\"ffi-net\",\"policies\":[{\"id\":\"ffi-net\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.ffi\"],\"approvalRequired\":[],\"deniedCommands\":[]}]}";
    let src = "import python\n\ndef main() !{ffi.call}:\n    python.import(\"builtins\")\n";
    let runner = temporary_executable("python-worker", "#!/bin/sh\nexit 1\n");
    let output = run_with_files_and_env(
        "worker-fail-closed",
        src,
        Some("ffi-net"),
        Some(snap),
        &[],
        &[("SEMA_PYTHON", runner.as_path())],
    );
    let _ = std::fs::remove_file(runner);
    assert!(
        !output.0
            && output
                .1
                .contains("production OS sandbox launcher unavailable"),
        "governed Python worker did not reach the production confinement boundary: {}",
        output.1
    );
}

#[cfg(unix)]
#[test]
fn governed_node_worker_reaches_production_confinement_before_spawn() {
    let snap = "{\"version\":1,\"posture\":\"ffi-js\",\"policies\":[{\"id\":\"ffi-js\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.ffi\"],\"approvalRequired\":[],\"deniedCommands\":[]}]}";
    let src = "bridge js.component jsmod from \"foreign/calc.js\":\n    expose def identity(n: int) -> int !{ffi.call}:\n        ensure result >= 0\n\ndef main() -> int !{ffi.call}:\n    return jsmod.identity(1)\n";
    let runner = temporary_executable("node-worker", "#!/bin/sh\nexit 1\n");
    let output = run_with_files_and_env(
        "node-fail-closed",
        src,
        Some("ffi-js"),
        Some(snap),
        &[("foreign/calc.js", "export const identity = n => n;\n")],
        &[("SEMA_NODE", runner.as_path())],
    );
    let _ = std::fs::remove_file(runner);
    assert!(
        !output.0
            && output
                .1
                .contains("production OS sandbox launcher unavailable"),
        "governed Node worker did not reach the production confinement boundary: {}",
        output.1
    );
}

#[test]
fn governed_bridge_dispatch_requires_ffi_approval_before_worker_start() {
    let snapshot = "{\"version\":1,\"posture\":\"ffi-approval\",\"policies\":[{\"id\":\"ffi-approval\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.ffi\"],\"approvalRequired\":[\"sema.effect.ffi\"],\"deniedCommands\":[]}]}";
    let source = "bridge js.component jsmod from \"foreign/calc.js\":\n    expose def identity(n: int) -> int !{ffi.call}:\n        ensure result >= 0\n\ndef main() -> int !{ffi.call}:\n    return jsmod.identity(1)\n";
    let output = run_with_files(
        "bridge-ffi-approval",
        source,
        Some("ffi-approval"),
        Some(snapshot),
        &[("foreign/calc.js", "export const identity = n => n;\n")],
    );
    assert_denied(output.clone(), "requires approval");
    assert!(
        output.1.contains("effect ffi.call requires approval")
            && !output.1.contains("production-confined"),
        "bridge worker started before its per-operation FFI approval gate: {}",
        output.1
    );
}

#[cfg(unix)]
#[test]
fn governed_c_bridge_rejection_precedes_approval_and_toolchain_resolution() {
    let helper = tmp_project("missing-c-compiler");
    let compiler = helper.join("must-not-be-resolved-before-approval");
    let snapshot = "{\"version\":1,\"posture\":\"ffi-c-approval\",\"policies\":[{\"id\":\"ffi-c-approval\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.ffi\"],\"approvalRequired\":[\"sema.effect.ffi\"],\"deniedCommands\":[]}]}";
    let source = "bridge c.abi native from \"foreign/value.c\":\n    expose def value(input: f64) -> f64 !{ffi.call}:\n        symbol \"value\"\n\ndef main() -> f64 !{ffi.call}:\n    return native.value(1.0)\n";
    let output = run_with_files_and_env(
        "c-compiler-before-approval",
        source,
        Some("ffi-c-approval"),
        Some(snapshot),
        &[(
            "foreign/value.c",
            "double value(double input) { return input; }\n",
        )],
        &[("CC", compiler.as_path())],
    );
    assert_denied(output.clone(), "governanceerror");
    assert!(
        output
            .1
            .contains("in-process C ABI calls are disabled for governed runs")
            && !output.1.contains("requires approval")
            && !output.1.contains("BridgeCompilerError")
            && !output.1.contains("bridge.c.discover")
            && !output.1.contains("bridge.compile"),
        "governed C rejection did not precede approval/toolchain work: {}",
        output.1
    );
    std::fs::remove_dir_all(helper).unwrap();
}

#[test]
fn invalid_python_call_is_rejected_before_requesting_approval() {
    let snapshot = "{\"version\":1,\"posture\":\"ffi-invalid\",\"policies\":[{\"id\":\"ffi-invalid\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.ffi\"],\"approvalRequired\":[\"sema.effect.ffi\"],\"deniedCommands\":[]}]}";
    let source = "import python\n\ndef main() -> any !{ffi.call}:\n    return python.call(\"builtins\", \"len\", 7)\n";
    let output = run(
        "invalid-python-before-approval",
        source,
        Some("ffi-invalid"),
        Some(snapshot),
    );
    assert!(!output.0, "invalid Python call unexpectedly succeeded");
    assert!(
        output.1.contains("TypeError")
            && output.1.contains("positional arguments must be a list")
            && !output.1.contains("requires approval"),
        "invalid Python payload reached the approval gate: {}",
        output.1
    );
}

fn assert_governed_mcp_surfaces_fail_before_side_effects(
    posture: &str,
    snapshot: Option<&str>,
    tag: &str,
) {
    for (surface, invocation) in [
        ("tools", "mcp.tools(\"{command}\")"),
        ("call", "mcp.call(\"{command}\", \"probe\", {\"value\": 1})"),
        ("as-skills", "mcp.as_skills(\"{command}\")"),
        ("connect", "mcp.connect(\"{command}\")"),
    ] {
        let marker = std::env::temp_dir().join(format!(
            "sema-mcp-boundary-{}-{tag}-{surface}-{}",
            std::process::id(),
            nanos()
        ));
        let runner = temporary_executable(
            &format!("mcp-{tag}-{surface}"),
            "#!/bin/sh\n/usr/bin/touch \"$1\"\n",
        );
        let _ = std::fs::remove_file(&marker);
        let command = format!("{} {}", runner.display(), marker.display());
        let invocation = invocation.replace("{command}", &command);
        let source = format!("import mcp\n\ndef main() !{{ffi.call}}:\n    {invocation}\n");
        let out = run(
            &format!("mcp-{tag}-{surface}"),
            &source,
            Some(posture),
            snapshot,
        );
        let marker_created = marker.exists();
        let _ = std::fs::remove_file(&marker);
        let _ = std::fs::remove_file(runner);
        let error = out.1.to_lowercase();
        assert!(
            !out.0
                && out.1.contains("Denied")
                && error.contains("production os sandbox launcher unavailable"),
            "governed mcp.{surface} did not reach the production confinement boundary: {}",
            out.1
        );
        assert!(
            !marker_created,
            "governed mcp.{surface} spawned its marker child before denial"
        );
    }
}

#[cfg(unix)]
#[test]
fn ffi_only_posture_denies_every_mcp_spawn_before_side_effects() {
    let snapshot = "{\"version\":1,\"posture\":\"ffi-mcp\",\"policies\":[{\"id\":\"ffi-mcp\",\"role\":\"agent\",\"capabilities\":[\"sema.effect.ffi\"],\"approvalRequired\":[],\"deniedCommands\":[]}]}";
    assert_governed_mcp_surfaces_fail_before_side_effects("ffi-mcp", Some(snapshot), "ffi");
}

#[cfg(unix)]
#[test]
fn admin_posture_denies_every_mcp_spawn_before_side_effects() {
    assert_governed_mcp_surfaces_fail_before_side_effects("admin", None, "admin");
}

#[test]
fn admin_mcp_honors_command_denylist_before_confinement() {
    let source = "import mcp\n\ndef main() !{ffi.call}:\n    mcp.tools(\"rm ignored\")\n";
    let out = run("mcp-command-denylist", source, Some("admin"), None);
    assert!(
        !out.0 && out.1.contains("Denied") && out.1.contains("denied by the active"),
        "MCP command denylist must run before confinement: {}",
        out.1
    );
}

#[test]
fn ungoverned_mcp_launch_surfaces_keep_working() {
    let one_shot = "while IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*)\n      printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}'\n      ;;\n    *'\"method\":\"tools/list\"'*)\n      printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[{\"name\":\"probe\",\"description\":\"test\"}]}}'\n      ;;\n    *'\"method\":\"tools/call\"'*)\n      printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"ok\":true}}'\n      ;;\n  esac\ndone\n";
    let session = "IFS= read -r line || exit 1\nprintf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}'\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"tools/list\"'*)\n      printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[{\"name\":\"probe\",\"description\":\"test\"}]}}'\n      ;;\n  esac\ndone\n";
    let source = "import mcp\n\ndef main() -> int !{ffi.call}:\n    one = mcp.tools(\"sh one-shot.sh\")\n    mcp.call(\"sh one-shot.sh\", \"probe\", {})\n    adapted = mcp.as_skills(\"sh one-shot.sh\")\n    persistent = mcp.connect(\"sh session.sh\")\n    live = mcp.tools(persistent)\n    mcp.close(persistent)\n    return len(one) + len(adapted) + len(live)\n";
    assert_allowed(run_with_files(
        "mcp-ungoverned",
        source,
        None,
        None,
        &[("one-shot.sh", one_shot), ("session.sh", session)],
    ));
}
