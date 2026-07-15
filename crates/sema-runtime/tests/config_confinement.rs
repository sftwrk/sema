use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn project(name: &str, source: &str) -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("config-confinement")
        .join(format!("{name}-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn plain_project(name: &str) -> PathBuf {
    project(name, "def main() -> str !{}:\n    return \"ok\"\n")
}

fn load_error(root: &PathBuf) -> String {
    match sema_runtime::run_project(root) {
        Ok(_) => panic!("invalid project config loaded"),
        Err(error) => error,
    }
}

#[test]
fn missing_defaults_and_valid_config_are_regressions() {
    let missing = plain_project("missing");
    assert_eq!(
        sema_runtime::run_project(&missing)
            .unwrap()
            .main_result
            .display(),
        "ok"
    );

    let valid = project(
        "valid",
        "def main() -> str !{config.read}:\n    return config.get(\"journal.level\") + \"/\" + config.get(\"journal.source_capture\") + \"/\" + config.get(\"heal.apply\")\n",
    );
    fs::write(
        valid.join("sema.toml"),
        "[package]\nname = \"valid\"\n[journal]\nlevel = \"audit\"\nsource_capture = true\nretention_days = 186\n[heal]\napply = \"staged\"\n[future]\nsetting = true\n",
    )
    .unwrap();
    let outcome = sema_runtime::run_project(&valid).unwrap();
    assert_eq!(outcome.main_result.display(), "audit/true/staged");
    assert!(fs::read_to_string(outcome.journal_path)
        .unwrap()
        .contains("\"level\":\"audit\""));
}

#[cfg(unix)]
#[test]
fn outside_symlink_is_rejected_without_observing_target() {
    use std::os::unix::fs::symlink;

    let root = plain_project("outside-symlink");
    let outside = root.with_extension("outside.toml");
    fs::write(&outside, vec![b'x'; 256 * 1024 + 1]).unwrap();
    symlink(&outside, root.join("sema.toml")).unwrap();

    let error = load_error(&root);
    assert!(error.contains("must not be a symlink"), "{error}");
    assert!(
        !error.contains("exceeds"),
        "target metadata was observed: {error}"
    );
    fs::remove_file(outside).unwrap();
}

#[test]
fn oversized_config_is_rejected() {
    let root = plain_project("oversized");
    fs::write(root.join("sema.toml"), vec![b'#'; 256 * 1024 + 1]).unwrap();
    let error = load_error(&root);
    assert!(error.contains("exceeds 262144 bytes"), "{error}");
}

#[cfg(unix)]
#[test]
fn unreadable_config_is_not_treated_as_missing() {
    use std::os::unix::fs::PermissionsExt;

    let root = plain_project("unreadable");
    let path = root.join("sema.toml");
    fs::write(&path, "[journal]\nlevel = \"audit\"\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let result = sema_runtime::run_project(&root);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let error = match result {
        Ok(_) => panic!("unreadable config loaded"),
        Err(error) => error,
    };
    assert!(error.contains("cannot open project config"), "{error}");
}

#[test]
fn malformed_duplicate_and_unknown_security_settings_fail_closed() {
    for (name, config, expected) in [
        (
            "journal-level",
            "[journal]\nlevel = \"audti\"\n",
            "invalid sema.toml journal.level",
        ),
        (
            "journal-type",
            "[journal]\nretention_days = \"186\"\n",
            "must be a positive integer",
        ),
        (
            "journal-source-capture-type",
            "[journal]\nsource_capture = \"true\"\n",
            "must be a boolean",
        ),
        (
            "journal-unknown",
            "[journal]\nretension_days = 186\n",
            "unknown security-critical sema.toml setting",
        ),
        (
            "journal-duplicate",
            "[journal]\nlevel = \"audit\"\nlevel = \"off\"\n",
            "duplicate key",
        ),
        (
            "heal-value",
            "[heal]\napply = \"persistnt\"\n",
            "invalid sema.toml heal.apply",
        ),
        (
            "heal-unknown",
            "[heal]\nmode = \"persistent\"\n",
            "unknown security-critical sema.toml setting",
        ),
    ] {
        let root = plain_project(name);
        fs::write(root.join("sema.toml"), config).unwrap();
        let error = load_error(&root);
        assert!(error.contains(expected), "{name}: {error}");
    }
}

#[test]
fn config_shape_limits_are_enforced() {
    let entries = plain_project("entries");
    let many = (0..1025)
        .map(|index| format!("key{index} = {index}\n"))
        .collect::<String>();
    fs::write(entries.join("sema.toml"), many).unwrap();
    assert!(load_error(&entries).contains("maximum 1024 entries"));

    let nesting = plain_project("nesting");
    fs::write(
        nesting.join("sema.toml"),
        "[a.b.c.d.e.f.g.h.i]\nvalue = 1\n",
    )
    .unwrap();
    assert!(load_error(&nesting).contains("maximum nesting depth 8"));

    let string = plain_project("string");
    fs::write(
        string.join("sema.toml"),
        format!("[notes]\nvalue = \"{}\"\n", "x".repeat(64 * 1024 + 1)),
    )
    .unwrap();
    assert!(load_error(&string).contains("string 'notes.value' exceeds maximum 65536 bytes"));
}

#[test]
fn config_error_prevents_top_level_user_code() {
    let root = project(
        "before-user-code",
        "fs.write(\"executed.txt\", \"yes\")\ndef main() -> str !{}:\n    return \"unreachable\"\n",
    );
    fs::write(root.join("sema.toml"), "[heal]\napply = \"typo\"\n").unwrap();
    assert!(load_error(&root).contains("invalid sema.toml heal.apply"));
    assert!(!root.join("executed.txt").exists());
}

#[test]
fn runtime_fs_and_code_patch_cannot_modify_config() {
    for (name, body) in [
        (
            "fs-write",
            "def main() -> None !{fs.write}:\n    fs.write(\"sema.toml\", \"[journal]\\nlevel = \\\"off\\\"\\n\")\n",
        ),
        (
            "code-patch",
            "def main() -> None !{code.patch, fs.read, fs.write}:\n    code.patch(\"sema.toml\", \"audit\", \"off\")\n",
        ),
    ] {
        let root = project(name, body);
        let original = "[journal]\nlevel = \"audit\"\n";
        fs::write(root.join("sema.toml"), original).unwrap();
        let error = load_error(&root);
        assert!(error.contains("danger floor"), "{name}: {error}");
        assert_eq!(fs::read_to_string(root.join("sema.toml")).unwrap(), original);
    }
}

#[test]
fn code_patch_uses_its_declared_resource_scope() {
    let root = project(
        "code-patch-scope",
        "def main() -> None !{code.patch(\"allowed.txt\")}:\n    code.patch(\"allowed.txt\", \"old\", \"new\")\n    code.patch(\"blocked.txt\", \"old\", \"new\")\n",
    );
    fs::write(root.join("allowed.txt"), "old").unwrap();
    fs::write(root.join("blocked.txt"), "old").unwrap();

    let error = load_error(&root);
    assert!(error.contains("code.patch(\"blocked.txt\")"), "{error}");
    assert_eq!(fs::read_to_string(root.join("allowed.txt")).unwrap(), "new");
    assert_eq!(fs::read_to_string(root.join("blocked.txt")).unwrap(), "old");
}
