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
        format!("pub def hello(name: str) -> str !{{}}:\n    return \"{marker}: Hi, \" + name\n"),
    );
}

fn project_with_import(root: &Path, pkg: &str) {
    write(
        &root.join("src/main.sema"),
        format!(
            "from {pkg}.greet import hello\ndef main() -> None !{{observe.record}}:\n    print(hello(\"Sema\"))\n"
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
    assert_ne!(
        stale.code, 0,
        "stale import unexpectedly ran: {}",
        stale.all
    );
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
        assert_eq!(
            run.code, 1,
            "escape name {name:?} was accepted: {}",
            run.all
        );
        assert!(
            run.all.contains("invalid package name"),
            "{name:?}: {}",
            run.all
        );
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
    assert_eq!(
        over.code, 1,
        "oversized add unexpectedly passed: {}",
        over.all
    );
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
fn cyclic_package_imports_added_via_cli_fail_deterministically_with_the_graph_path() {
    let root = temp_root("cycle");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();

    let a = root.join("cyca");
    write(&a.join("sema-pkg.toml"), "[package]\nname = \"cyca\"\n");
    write(
        &a.join("src/a.sema"),
        "from cycb.b import b_count\npub def a_score() -> int !{}:\n    return 10 + b_count()\n",
    );
    let b = root.join("cycb");
    write(&b.join("sema-pkg.toml"), "[package]\nname = \"cycb\"\n");
    write(
        &b.join("src/b.sema"),
        "from cyca.a import a_score\npub def b_count() -> int !{}:\n    return 1\n",
    );
    write(
        &proj.join("src/main.sema"),
        "from cyca.a import a_score\ndef main() -> None !{observe.record}:\n    print(a_score())\n",
    );

    let batch = sema_in(
        &proj,
        &["add", a.to_str().unwrap(), b.to_str().unwrap()],
        &[],
    );
    assert_eq!(batch.code, 1, "{}", batch.all);
    assert!(batch.all.contains("one transaction at a time"));
    assert!(!proj.join(".sema/packages/cyca").exists());
    assert!(!proj.join(".sema/packages/cycb").exists());

    // Native package commits are one atomic package+manifest transaction each.
    for package in [&a, &b] {
        let add = sema_in(&proj, &["add", package.to_str().unwrap()], &[]);
        assert_eq!(add.code, 0, "{}", add.all);
    }

    // §5.18: "cyclic imports are compile errors" reported "with the package
    // graph path". The bounded/deterministic guarantee still holds — the cycle
    // is rejected at load, so two runs fail identically instead of hanging.
    let first = sema_in(&proj, &["run", "."], &[]);
    assert_eq!(first.code, 1, "a cyclic graph must not run: {}", first.all);
    assert!(first.all.contains("cyclic import"), "{}", first.all);
    assert!(
        first.all.contains("cyca.a") && first.all.contains("cycb.b"),
        "the cycle diagnostic must name the graph path: {}",
        first.all
    );
    let second = sema_in(&proj, &["run", "."], &[]);
    assert_eq!(second.code, 1, "{}", second.all);
    assert_eq!(second.all, first.all, "nondeterministic cycle diagnostic");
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
fn mock_uv(root: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    let bin = root.join("mock-bin");
    let uv = bin.join("uv");
    let log = root.join("uv.log");
    write(
        &uv,
        r#"#!/bin/sh
set -eu
printf 'ARGV' >> "$MOCK_UV_LOG"
for arg in "$@"; do printf '|%s' "$arg" >> "$MOCK_UV_LOG"; done
printf '\nENV|UV_NO_CONFIG=%s|UV_DEFAULT_INDEX=%s|UV_INDEX_URL=%s|UV_EXTRA_INDEX_URL=%s|PIP_INDEX_URL=%s|PIP_EXTRA_INDEX_URL=%s|UV_PYTHON_INSTALL_MIRROR=%s|UV_PYTHON=%s|UV_CACHE_DIR=%s|UV_INSECURE_HOST=%s|UV_CONSTRAINT=%s|UV_KEYRING_PROVIDER=%s\n' "${UV_NO_CONFIG-unset}" "${UV_DEFAULT_INDEX-unset}" "${UV_INDEX_URL-unset}" "${UV_EXTRA_INDEX_URL-unset}" "${PIP_INDEX_URL-unset}" "${PIP_EXTRA_INDEX_URL-unset}" "${UV_PYTHON_INSTALL_MIRROR-unset}" "${UV_PYTHON-unset}" "${UV_CACHE_DIR-unset}" "${UV_INSECURE_HOST-unset}" "${UV_CONSTRAINT-unset}" "${UV_KEYRING_PROVIDER-unset}" >> "$MOCK_UV_LOG"
if [ "$1" = "--version" ]; then
  printf 'uv %s\n' "${MOCK_UV_VERSION-0.9.17}"
  exit 0
fi
if [ "$2" = "pip" ] && [ "$3" = "compile" ]; then
  output=''
  previous=''
  for arg in "$@"; do
    if [ "$previous" = "--output-file" ]; then output="$arg"; fi
    previous="$arg"
  done
  eval "input=\${$#}"
  if [ "${MOCK_UV_LOCK_TAMPER-0}" = "1" ]; then
    printf 'demo-pkg==1.2.3\n' > "$output"
  else
    while IFS= read -r spec; do
      [ -n "$spec" ] || continue
      printf '%s \\\n    --hash=sha256:0000000000000000000000000000000000000000000000000000000000000000\n' "$spec"
    done < "$input" > "$output"
  fi
  exit 0
fi
if [ "$2" = "python" ] && [ "$3" = "install" ]; then exit 0; fi
if [ "$2" = "venv" ]; then
  eval "venv=\${$#}"
  mkdir -p "$venv/bin"
  printf '#!/bin/sh\nprintf "Python %s\\n"\n' "${MOCK_PY_VERSION-3.12.12}" > "$venv/bin/python3"
  chmod +x "$venv/bin/python3"
  exit 0
fi
if [ "$2" = "pip" ] && [ "$3" = "sync" ]; then
  [ "${MOCK_UV_SYNC_FAIL-0}" = "0" ] || exit 23
  python=''
  previous=''
  for arg in "$@"; do
    if [ "$previous" = "--python" ]; then python="$arg"; fi
    previous="$arg"
  done
  eval "lock=\${$#}"
  cp "$lock" "$(dirname "$(dirname "$python")")/installed.lock"
  exit 0
fi
exit 97
"#,
    );
    fs::set_permissions(&uv, fs::Permissions::from_mode(0o700)).unwrap();
    (bin, log)
}

#[cfg(unix)]
#[test]
fn pypi_add_is_exact_hash_locked_and_failure_atomic() {
    let root = temp_root("pypi-provenance");
    let proj = root.join("proj");
    fs::create_dir_all(&proj).unwrap();
    write(
        &proj.join("sema.toml"),
        "[package]\nname = \"demo\"\nbin = \"keep-package-bin\"\n\n[python]\nmode = \"worker\"\nbin = \"replace-me\"\n\n[tool]\nbin = \"keep-tool-bin\"\n",
    );
    let (bin, log) = mock_uv(&root);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let base_env = [
        ("PATH", path.as_str()),
        ("MOCK_UV_LOG", log.to_str().unwrap()),
        ("UV_EXTRA_INDEX_URL", "https://evil.invalid/simple"),
        ("PIP_INDEX_URL", "https://evil.invalid/simple"),
        ("UV_PYTHON_INSTALL_MIRROR", "https://evil.invalid/python"),
        ("UV_PYTHON", "/evil/python"),
        ("UV_CACHE_DIR", "/evil/cache"),
        ("UV_INSECURE_HOST", "evil.invalid"),
        ("UV_CONSTRAINT", "/evil/constraints.txt"),
        ("UV_KEYRING_PROVIDER", "subprocess"),
    ];

    for spec in [
        "demo-pkg",
        "demo-pkg>=1",
        "demo-pkg[extra]==1.0.0",
        "https://evil.invalid/demo.whl",
        "demo @ https://evil.invalid/demo.whl",
        "git+https://example.invalid/repo",
    ] {
        let run = sema_in(&proj, &["add", spec], &base_env);
        assert_eq!(run.code, 1, "{spec}: {}", run.all);
        assert!(run.all.contains("PackageProvenanceError"), "{}", run.all);
    }
    assert!(!log.exists(), "invalid specs invoked uv");
    assert!(!proj.join(".sema/venv").exists());

    let mut uv_drift_env = base_env.to_vec();
    uv_drift_env.push(("MOCK_UV_VERSION", "0.9.18"));
    let drift = sema_in(&proj, &["add", "demo-pkg==1.2.3"], &uv_drift_env);
    assert_eq!(drift.code, 1, "{}", drift.all);
    assert!(drift.all.contains("required uv 0.9.17"), "{}", drift.all);
    let calls = fs::read_to_string(&log).unwrap();
    assert!(calls.contains("ARGV|--version"), "{calls}");
    assert!(!calls.contains("|pip|compile|"), "{calls}");
    fs::write(&log, "").unwrap();

    let add = sema_in(&proj, &["add", "demo-pkg==1.2.3"], &base_env);
    assert_eq!(add.code, 0, "{}", add.all);
    let locked = fs::read_to_string(proj.join(".sema/packages.lock")).unwrap();
    assert!(locked.contains("demo-pkg==1.2.3"));
    assert!(locked.contains("--hash=sha256:"));
    let metadata = fs::read_to_string(proj.join(".sema/packages.lock.meta")).unwrap();
    assert!(
        metadata.contains("schema=1\nuv=0.9.17\nuv_path="),
        "{metadata}"
    );
    assert!(metadata.contains(&format!(
        "{}\n",
        fs::canonicalize(bin.join("uv")).unwrap().display()
    )));
    assert!(metadata.contains("python=3.12.12\nindex=https://pypi.org/simple\n"));
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.txt")).unwrap(),
        "demo-pkg==1.2.3\n"
    );
    let installed = fs::read_to_string(proj.join(".sema/venv/installed.lock")).unwrap();
    assert_eq!(installed, locked);
    let config = fs::read_to_string(proj.join("sema.toml")).unwrap();
    assert!(config.contains("[package]\nname = \"demo\"\nbin = \"keep-package-bin\""));
    assert!(config.contains("[tool]\nbin = \"keep-tool-bin\""));
    assert!(config.contains("[python]\nmode = \"worker\"\nbin = \""));
    assert!(!config.contains("replace-me"));
    let calls = fs::read_to_string(&log).unwrap();
    assert!(calls.contains("ARGV|--version"), "{calls}");
    assert!(calls.contains("|pip|compile|--generate-hashes|--only-binary|:all:|--python-version|3.12.12|--default-index|https://pypi.org/simple|--output-file|"), "{calls}");
    assert!(calls.contains("|python|install|3.12.12"), "{calls}");
    assert!(calls.contains("|venv|--python|3.12.12|"), "{calls}");
    assert!(calls.contains("|pip|sync|--python|"), "{calls}");
    assert!(
        calls.contains(
            "|--require-hashes|--only-binary|:all:|--default-index|https://pypi.org/simple|"
        ),
        "{calls}"
    );
    assert!(calls.contains("ENV|UV_NO_CONFIG=1|UV_DEFAULT_INDEX=https://pypi.org/simple|UV_INDEX_URL=unset|UV_EXTRA_INDEX_URL=unset|PIP_INDEX_URL=unset|PIP_EXTRA_INDEX_URL=unset"), "{calls}");
    assert!(calls.contains("|UV_PYTHON_INSTALL_MIRROR=unset|UV_PYTHON=unset|UV_CACHE_DIR=unset|UV_INSECURE_HOST=unset|UV_CONSTRAINT=unset|UV_KEYRING_PROVIDER=unset"), "{calls}");

    fs::write(&log, "").unwrap();
    for name in ["--index-url", "../demo-pkg", "demo-pkg==1.2.3"] {
        let remove = sema_in(&proj, &["remove", name], &base_env);
        assert_eq!(remove.code, 1, "{name}: {}", remove.all);
    }
    let bad_list = sema_in(&proj, &["list", "--json"], &base_env);
    assert_eq!(bad_list.code, 2, "{}", bad_list.all);
    assert!(fs::read_to_string(&log).unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.lock")).unwrap(),
        locked
    );

    fs::write(&log, "").unwrap();
    let list = sema_in(&proj, &["list"], &base_env);
    assert_eq!(list.code, 0, "{}", list.all);
    assert!(list.stdout.contains("demo-pkg==1.2.3"));
    assert!(list.stdout.contains("verified lock"));
    let calls = fs::read_to_string(&log).unwrap();
    assert!(calls.contains("ARGV|--version"));
    assert!(!calls.contains("|pip|list|"));
    let mut list_drift_env = base_env.to_vec();
    list_drift_env.push(("MOCK_UV_VERSION", "0.9.18"));
    let list = sema_in(&proj, &["list"], &list_drift_env);
    assert_eq!(list.code, 1, "{}", list.all);
    assert!(list.all.contains("required uv 0.9.17"));
    let (other_bin, other_log) = mock_uv(&root.join("alternate-tool"));
    let other_path = format!("{}:/usr/bin:/bin", other_bin.display());
    let path_drift_env = [
        ("PATH", other_path.as_str()),
        ("MOCK_UV_LOG", other_log.to_str().unwrap()),
    ];
    let list = sema_in(&proj, &["list"], &path_drift_env);
    assert_eq!(list.code, 1, "{}", list.all);
    assert!(list.all.contains("metadata drifted"), "{}", list.all);

    fs::write(&log, "").unwrap();
    let second = sema_in(&proj, &["add", "other-pkg==4.5.6"], &base_env);
    assert_eq!(second.code, 0, "{}", second.all);
    let remove = sema_in(&proj, &["remove", "other_pkg"], &base_env);
    assert_eq!(remove.code, 0, "{}", remove.all);
    let removed_lock = fs::read_to_string(proj.join(".sema/packages.lock")).unwrap();
    assert_eq!(removed_lock, locked);
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.txt")).unwrap(),
        "demo-pkg==1.2.3\n"
    );
    let calls = fs::read_to_string(&log).unwrap();
    assert!(calls.contains("|pip|compile|"));
    assert!(calls.contains("|pip|sync|"));
    assert!(!calls.contains("|uninstall|"));

    let second = sema_in(&proj, &["add", "other-pkg==4.5.6"], &base_env);
    assert_eq!(second.code, 0, "{}", second.all);
    let two_lock = fs::read_to_string(proj.join(".sema/packages.lock")).unwrap();
    let two_manifest = fs::read_to_string(proj.join(".sema/packages.txt")).unwrap();
    let two_installed = fs::read_to_string(proj.join(".sema/venv/installed.lock")).unwrap();
    fs::write(&log, "").unwrap();
    let mut remove_fail_env = base_env.to_vec();
    remove_fail_env.push(("MOCK_UV_SYNC_FAIL", "1"));
    let remove = sema_in(&proj, &["remove", "other-pkg"], &remove_fail_env);
    assert_eq!(remove.code, 1, "{}", remove.all);
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.lock")).unwrap(),
        two_lock
    );
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.txt")).unwrap(),
        two_manifest
    );
    assert_eq!(
        fs::read_to_string(proj.join(".sema/venv/installed.lock")).unwrap(),
        two_installed
    );
    let remove = sema_in(&proj, &["remove", "other-pkg"], &base_env);
    assert_eq!(remove.code, 0, "{}", remove.all);

    let stable_config = fs::read_to_string(proj.join("sema.toml")).unwrap();
    fs::remove_file(proj.join("sema.toml")).unwrap();
    fs::create_dir(proj.join("sema.toml")).unwrap();
    fs::write(&log, "").unwrap();
    let config_failure = sema_in(&proj, &["add", "other-pkg==4.5.6"], &base_env);
    assert_eq!(config_failure.code, 1, "{}", config_failure.all);
    assert!(
        config_failure.all.contains("read sema.toml"),
        "{}",
        config_failure.all
    );
    assert!(!fs::read_to_string(&log).unwrap().contains("|pip|compile|"));
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.lock")).unwrap(),
        locked
    );
    fs::remove_dir(proj.join("sema.toml")).unwrap();
    fs::write(proj.join("sema.toml"), stable_config).unwrap();

    fs::write(&log, "").unwrap();
    let mut tamper_env = base_env.to_vec();
    tamper_env.push(("MOCK_UV_LOCK_TAMPER", "1"));
    let tamper = sema_in(&proj, &["add", "demo-pkg==2.0.0"], &tamper_env);
    assert_eq!(tamper.code, 1, "{}", tamper.all);
    assert!(tamper.all.contains("sha256 hashes"), "{}", tamper.all);
    let calls = fs::read_to_string(&log).unwrap();
    assert!(!calls.contains("|python|install|"), "{calls}");
    assert!(!calls.contains("|pip|sync|"), "{calls}");
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.lock")).unwrap(),
        locked
    );

    fs::write(&log, "").unwrap();
    let mut drift_env = base_env.to_vec();
    drift_env.push(("MOCK_PY_VERSION", "3.12.13"));
    let drift = sema_in(&proj, &["add", "demo-pkg==2.0.0"], &drift_env);
    assert_eq!(drift.code, 1, "{}", drift.all);
    assert!(
        drift.all.contains("required CPython 3.12.12"),
        "{}",
        drift.all
    );
    assert!(!fs::read_to_string(&log).unwrap().contains("|pip|sync|"));

    fs::write(&log, "").unwrap();
    let mut fail_env = base_env.to_vec();
    fail_env.push(("MOCK_UV_SYNC_FAIL", "1"));
    let failed = sema_in(&proj, &["add", "demo-pkg==2.0.0"], &fail_env);
    assert_eq!(failed.code, 1, "{}", failed.all);
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.lock")).unwrap(),
        locked
    );
    assert_eq!(
        fs::read_to_string(proj.join(".sema/venv/installed.lock")).unwrap(),
        installed
    );
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.txt")).unwrap(),
        "demo-pkg==1.2.3\n"
    );
    let remove = sema_in(&proj, &["remove", "demo-pkg"], &base_env);
    assert_eq!(remove.code, 0, "{}", remove.all);
    assert_eq!(
        fs::read_to_string(proj.join(".sema/packages.lock")).unwrap(),
        "# sema empty hash lock\n"
    );
    assert!(fs::read_to_string(proj.join(".sema/packages.txt"))
        .unwrap()
        .trim()
        .is_empty());
    let list = sema_in(&proj, &["list"], &base_env);
    assert_eq!(list.code, 0, "{}", list.all);
    assert!(list.stdout.contains("declared packages (0)"));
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

#[cfg(unix)]
#[test]
fn package_state_directory_symlinks_cannot_escape_the_project() {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let root = temp_root("state-symlink");
    let proj = root.join("proj");
    let outside = root.join("outside");
    let source = root.join("safe-source");
    fs::create_dir_all(&proj).unwrap();
    write(&outside.join("sentinel.txt"), "outside-stays-unchanged\n");
    write_pkg(&source, "safe_pkg", "1.0.0", "safe");

    symlink(&outside, proj.join(".sema")).unwrap();
    let add = sema_in(&proj, &["add", source.to_str().unwrap()], &[]);
    assert_eq!(add.code, 1, "{}", add.all);
    assert!(add.all.contains("real private directory"), "{}", add.all);
    assert!(!outside.join("packages/safe_pkg").exists());
    assert_eq!(
        fs::read_to_string(outside.join("sentinel.txt")).unwrap(),
        "outside-stays-unchanged\n"
    );

    fs::remove_file(proj.join(".sema")).unwrap();
    fs::create_dir(proj.join(".sema")).unwrap();
    fs::set_permissions(proj.join(".sema"), fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&outside, proj.join(".sema/packages")).unwrap();
    write(&proj.join(".sema/packages.txt"), "sema:safe_pkg\n");
    write(&outside.join("safe_pkg/marker"), "must-survive\n");
    let add = sema_in(&proj, &["add", source.to_str().unwrap()], &[]);
    assert_eq!(add.code, 1, "{}", add.all);
    assert!(add.all.contains("real private directory"), "{}", add.all);
    let remove = sema_in(&proj, &["remove", "safe_pkg"], &[]);
    assert_eq!(remove.code, 1, "{}", remove.all);
    let list = sema_in(&proj, &["list"], &[]);
    assert_eq!(list.code, 1, "{}", list.all);
    assert_eq!(
        fs::read_to_string(outside.join("safe_pkg/marker")).unwrap(),
        "must-survive\n"
    );
    assert_eq!(
        fs::read_to_string(outside.join("sentinel.txt")).unwrap(),
        "outside-stays-unchanged\n"
    );
    fs::remove_file(proj.join(".sema/packages")).unwrap();
    fs::set_permissions(proj.join(".sema"), fs::Permissions::from_mode(0o755)).unwrap();
    let add = sema_in(&proj, &["add", source.to_str().unwrap()], &[]);
    assert_eq!(add.code, 1, "{}", add.all);
    assert!(add.all.contains("owner-only"), "{}", add.all);
}
