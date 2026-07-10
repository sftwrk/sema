//! Full native-package lifecycle through the `sema` CLI (§5.45/§5.46, W7):
//! add a local package → import + run it → upgrade → rollback (re-add the old
//! source) → remove → the stale import fails loud. Adversarial installs —
//! corrupt manifest, path-escape names, oversized payload — fail closed with
//! explicit exit codes, and every successful run leaves journal evidence
//! (`.sema/runs/<run-id>/journal.jsonl` with `run.start`/`run.end` records).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
    all: String,
}

fn temp_root(label: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("pkg-lifecycle")
        .join(format!(
            "{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// Run `sema <args>` from `cwd` with extra env, capturing the explicit exit
/// code (a signal death is a test failure) and both output streams.
fn sema_in(cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sema"));
    cmd.args(args).current_dir(cwd);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    Run {
        code: out.status.code().expect("sema terminated by signal"),
        all: format!("{stdout}{stderr}"),
        stdout,
        stderr,
    }
}

/// A minimal installable package: `sema-pkg.toml` + one module exporting `hello`.
fn write_pkg(dir: &Path, name: &str, version: &str, marker: &str) {
    write(
        &dir.join("sema-pkg.toml"),
        format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\n"),
    );
    write(
        &dir.join("src/greet.sema"),
        format!("def hello(name: str) -> str !{{}}:\n    return \"{marker}: Hi, \" + name\n"),
    );
}

fn project_with_import(root: &Path, pkg: &str) {
    write(
        &root.join("src/main.sema"),
        format!(
            "from {pkg}.greet import hello\ndef main() -> None !{{}}:\n    print(hello(\"Sema\"))\n"
        ),
    );
}

/// Parse the `journal at <path>` line `sema run` prints on success and load
/// the journal file (the path may be project-relative).
fn journal_of(proj: &Path, stderr: &str) -> String {
    let path = stderr
        .lines()
        .find_map(|l| l.split("journal at ").nth(1))
        .unwrap_or_else(|| panic!("no journal line in: {stderr}"))
        .trim();
    let path = PathBuf::from(path);
    let path = if path.is_relative() {
        proj.join(path)
    } else {
        path
    };
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("journal {} unreadable: {e}", path.display()))
}

#[test]
fn full_lifecycle_add_run_upgrade_rollback_remove_stale_import_fails() {
    let root = temp_root("lifecycle");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();
    project_with_import(&proj, "greetpkg");
    let v1 = root.join("greetpkg-v1");
    let v2 = root.join("greetpkg-v2");
    write_pkg(&v1, "greetpkg", "0.1.0", "v1");
    write_pkg(&v2, "greetpkg", "0.2.0", "v2");

    // Add v1 from a local path source.
    let add = sema_in(&proj, &["add", v1.to_str().unwrap()], &[]);
    assert_eq!(add.code, 0, "add v1 failed: {}", add.all);
    assert!(
        add.stdout.contains("added Sema package 'greetpkg'"),
        "{}",
        add.all
    );
    assert!(proj.join(".sema/packages/greetpkg/sema-pkg.toml").is_file());
    let manifest = fs::read_to_string(proj.join(".sema/packages.txt")).unwrap();
    assert_eq!(
        manifest.lines().filter(|l| *l == "sema:greetpkg").count(),
        1,
        "{manifest}"
    );

    // Import + use it, with journal evidence for the run.
    let run = sema_in(&proj, &["run", "."], &[]);
    assert_eq!(run.code, 0, "run v1 failed: {}", run.all);
    assert!(run.stdout.contains("v1: Hi, Sema"), "{}", run.all);
    let journal = journal_of(&proj, &run.stderr);
    assert!(journal.contains("\"kind\":\"run.start\""), "{journal}");
    assert!(journal.contains("\"kind\":\"run.end\""), "{journal}");
    assert!(journal.contains("\"outcome\":\"ok\""), "{journal}");

    // Upgrade: same name, new version/content → new behavior, no manifest dup.
    let up = sema_in(&proj, &["add", v2.to_str().unwrap()], &[]);
    assert_eq!(up.code, 0, "add v2 failed: {}", up.all);
    let run = sema_in(&proj, &["run", "."], &[]);
    assert_eq!(run.code, 0, "run v2 failed: {}", run.all);
    assert!(run.stdout.contains("v2: Hi, Sema"), "{}", run.all);
    let manifest = fs::read_to_string(proj.join(".sema/packages.txt")).unwrap();
    assert_eq!(
        manifest.lines().filter(|l| *l == "sema:greetpkg").count(),
        1,
        "{manifest}"
    );

    // Rollback: re-adding the previous source restores the old behavior.
    let back = sema_in(&proj, &["add", v1.to_str().unwrap()], &[]);
    assert_eq!(back.code, 0, "rollback add failed: {}", back.all);
    let run = sema_in(&proj, &["run", "."], &[]);
    assert_eq!(run.code, 0, "run after rollback failed: {}", run.all);
    assert!(run.stdout.contains("v1: Hi, Sema"), "{}", run.all);

    // Discovery.
    let list = sema_in(&proj, &["list"], &[]);
    assert_eq!(list.code, 0, "list failed: {}", list.all);
    assert!(list.stdout.contains("sema:greetpkg"), "{}", list.all);

    // Remove: install dir gone, manifest entry gone.
    let rm = sema_in(&proj, &["remove", "greetpkg"], &[]);
    assert_eq!(rm.code, 0, "remove failed: {}", rm.all);
    assert!(
        rm.stdout.contains("removed Sema package 'greetpkg'"),
        "{}",
        rm.all
    );
    assert!(!proj.join(".sema/packages/greetpkg").exists());
    let manifest = fs::read_to_string(proj.join(".sema/packages.txt")).unwrap();
    assert!(!manifest.contains("sema:greetpkg"), "{manifest}");

    // The stale import now fails LOUD: nonzero exit + typed unresolved import.
    let stale = sema_in(&proj, &["run", "."], &[]);
    assert_ne!(stale.code, 0, "stale import unexpectedly ran: {}", stale.all);
    assert!(stale.all.contains("run failed"), "{}", stale.all);
    assert!(
        stale.all.contains("unresolved import") && stale.all.contains("greetpkg"),
        "{}",
        stale.all
    );
}

#[test]
fn corrupt_manifests_fail_closed() {
    let root = temp_root("corrupt");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();

    // (a) A manifest without a name key.
    let noname = root.join("noname");
    write(
        &noname.join("sema-pkg.toml"),
        "[package]\ndescription = \"nameless\"\n",
    );
    write(&noname.join("src/mod.sema"), "x = 1\n");
    let run = sema_in(&proj, &["add", noname.to_str().unwrap()], &[]);
    assert_eq!(run.code, 1, "{}", run.all);
    assert!(run.all.contains("missing name"), "{}", run.all);

    // (b) An empty name.
    let empty = root.join("empty");
    write(&empty.join("sema-pkg.toml"), "[package]\nname = \"\"\n");
    let run = sema_in(&proj, &["add", empty.to_str().unwrap()], &[]);
    assert_eq!(run.code, 1, "{}", run.all);
    assert!(run.all.contains("invalid package name"), "{}", run.all);

    // (c) Binary garbage (invalid UTF-8) is unreadable, not silently skipped.
    let garbage = root.join("garbage");
    write(
        &garbage.join("sema-pkg.toml"),
        [0xFFu8, 0xFE, 0x00, 0x9F, 0x92].as_slice(),
    );
    let run = sema_in(&proj, &["add", garbage.to_str().unwrap()], &[]);
    assert_eq!(run.code, 1, "{}", run.all);
    assert!(run.all.contains("unreadable sema-pkg.toml"), "{}", run.all);

    // Nothing was installed by any of the failures.
    let installed = proj.join(".sema/packages");
    if installed.exists() {
        let names: Vec<_> = fs::read_dir(&installed)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(names.is_empty(), "unexpected installs: {names:?}");
    }
}

#[test]
fn path_escape_names_fail_closed() {
    let root = temp_root("escape");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();
    // A canary OUTSIDE `.sema/packages/` that an absolute-name install would
    // have clobbered through `Path::join` base replacement.
    let canary = root.join("canary");
    write(&canary.join("keep.txt"), "survives\n");

    let abs_name = canary.to_str().unwrap().to_string();
    for name in ["../evil", "..", "a/b", "a\\b", ".hidden", abs_name.as_str()] {
        let src = root.join(format!("src-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        write(
            &src.join("sema-pkg.toml"),
            format!("[package]\nname = \"{name}\"\n"),
        );
        write(&src.join("src/mod.sema"), "x = 1\n");
        let run = sema_in(&proj, &["add", src.to_str().unwrap()], &[]);
        assert_eq!(run.code, 1, "escape name {name:?} was accepted: {}", run.all);
        assert!(run.all.contains("invalid package name"), "{name:?}: {}", run.all);
    }

    // Fail closed: no escape artifacts anywhere near the project…
    assert!(!proj.join(".sema/evil").exists());
    assert!(!proj.join("evil").exists());
    assert!(!root.join("evil").exists());
    assert!(!proj.join(".sema/packages/a").exists());
    // …and the canary is intact.
    assert_eq!(
        fs::read_to_string(canary.join("keep.txt")).unwrap(),
        "survives\n"
    );
}

#[test]
fn oversized_install_is_bounded_and_preserves_previous_version() {
    let root = temp_root("oversize");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();
    project_with_import(&proj, "greetpkg");

    // A generous budget: v1 installs.
    let v1 = root.join("v1");
    write_pkg(&v1, "greetpkg", "0.1.0", "v1");
    let add = sema_in(
        &proj,
        &["add", v1.to_str().unwrap()],
        &[("SEMA_PKG_MAX_BYTES", "65536")],
    );
    assert_eq!(add.code, 0, "{}", add.all);

    // Oversized v2: an 8 KiB payload against a 512-byte budget → typed failure.
    let v2 = root.join("v2");
    write_pkg(&v2, "greetpkg", "0.2.0", "v2");
    write(&v2.join("src/blob.bin"), vec![0u8; 8192]);
    let over = sema_in(
        &proj,
        &["add", v2.to_str().unwrap()],
        &[("SEMA_PKG_MAX_BYTES", "512")],
    );
    assert_eq!(over.code, 1, "oversized add unexpectedly passed: {}", over.all);
    assert!(over.all.contains("install budget"), "{}", over.all);

    // The failed upgrade left NO partial state: no stage residue, and v1 is
    // intact and still runs.
    let leftovers: Vec<String> = fs::read_dir(proj.join(".sema/packages"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".stage") || n.starts_with(".old"))
        .collect();
    assert!(leftovers.is_empty(), "stage/backup residue: {leftovers:?}");
    let run = sema_in(&proj, &["run", "."], &[]);
    assert_eq!(
        run.code, 0,
        "v1 was damaged by the failed upgrade: {}",
        run.all
    );
    assert!(run.stdout.contains("v1: Hi, Sema"), "{}", run.all);
}

#[test]
fn cyclic_package_imports_added_via_cli_stay_bounded_and_deterministic() {
    let root = temp_root("cycle");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();

    let a = root.join("cyca");
    write(&a.join("sema-pkg.toml"), "[package]\nname = \"cyca\"\n");
    write(
        &a.join("src/a.sema"),
        "from cycb.b import b_count\na_runs = 0\na_runs = a_runs + 1\ndef a_score() -> int !{}:\n    return a_runs * 10 + b_count()\n",
    );
    let b = root.join("cycb");
    write(&b.join("sema-pkg.toml"), "[package]\nname = \"cycb\"\n");
    write(
        &b.join("src/b.sema"),
        "from cyca.a import a_score\nb_runs = 0\nb_runs = b_runs + 1\ndef b_count() -> int !{}:\n    return b_runs\n",
    );
    write(
        &proj.join("src/main.sema"),
        "from cyca.a import a_score\ndef main() -> None !{}:\n    print(a_score())\n",
    );

    // Both directions of the cycle install through one `sema add`.
    let add = sema_in(
        &proj,
        &["add", a.to_str().unwrap(), b.to_str().unwrap()],
        &[],
    );
    assert_eq!(add.code, 0, "{}", add.all);

    // The cyclic import graph loads bounded (each module executes once) and
    // deterministically: two runs, identical output, no hang.
    let first = sema_in(&proj, &["run", "."], &[]);
    assert_eq!(first.code, 0, "cyclic packages failed to run: {}", first.all);
    assert_eq!(first.stdout.trim(), "11", "{}", first.all);
    let second = sema_in(&proj, &["run", "."], &[]);
    assert_eq!(second.code, 0, "{}", second.all);
    assert_eq!(second.stdout, first.stdout, "nondeterministic cycle output");
}

#[test]
fn removing_unknown_packages_and_bad_usage_fail_loud() {
    let root = temp_root("rm-unknown");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();

    // Unknown package, no venv, no native install → loud typed failure.
    let rm = sema_in(&proj, &["remove", "nosuchpkg"], &[]);
    assert_eq!(rm.code, 1, "{}", rm.all);
    assert!(rm.all.contains("not installed"), "{}", rm.all);

    // Usage errors are their own explicit exit code.
    let rm = sema_in(&proj, &["remove"], &[]);
    assert_eq!(rm.code, 2, "{}", rm.all);
    assert!(rm.all.contains("usage: sema remove"), "{}", rm.all);
    let add = sema_in(&proj, &["add"], &[]);
    assert_eq!(add.code, 2, "{}", add.all);
    assert!(add.all.contains("usage: sema add"), "{}", add.all);
}

/// No entry (other than dotfile staging residue, which also must not exist)
/// may appear under `.sema/packages` after a failed install.
fn assert_no_installs(proj: &Path) {
    let installed = proj.join(".sema/packages");
    if installed.exists() {
        let names: Vec<_> = fs::read_dir(&installed)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert!(names.is_empty(), "unexpected installs: {names:?}");
    }
}

#[cfg(unix)]
#[test]
fn symlinked_package_content_is_rejected_at_install() {
    use std::os::unix::fs::symlink;

    let root = temp_root("symlink");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();
    // A secret OUTSIDE the package source that a dereferencing copy would have
    // smuggled into the install tree.
    let secret = root.join("secret.txt");
    write(&secret, "do-not-install\n");

    let src = root.join("linky");
    write(&src.join("sema-pkg.toml"), "[package]\nname = \"linky\"\n");
    write(&src.join("src/mod.sema"), "x = 1\n");
    symlink(&secret, src.join("src/stolen.sema")).unwrap();

    let run = sema_in(&proj, &["add", src.to_str().unwrap()], &[]);
    assert_eq!(run.code, 1, "symlinked package was accepted: {}", run.all);
    assert!(run.all.contains("symlink"), "{}", run.all);
    assert_no_installs(&proj);
}
