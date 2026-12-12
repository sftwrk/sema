use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::loader::{
    LOADER_MAX_AGGREGATE_SOURCE_BYTES, LOADER_MAX_DIRECTORIES, LOADER_MAX_DIRECTORY_DEPTH,
    LOADER_MAX_ENTRIES, LOADER_MAX_MODULES, LOADER_MAX_SOURCE_BYTES,
};

static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(label: &str) -> Self {
        let unique = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("loader-{label}-{}-{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        Self { root }
    }

    fn package_name(&self) -> String {
        self.root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace('-', "_")
    }

    fn write(&self, relative: impl AsRef<Path>, source: impl AsRef<[u8]>) {
        let relative = relative.as_ref();
        let path = self.root.join(relative);
        #[cfg(unix)]
        if relative.starts_with(".sema") {
            use std::os::unix::fs::DirBuilderExt;

            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path.parent().unwrap())
                .unwrap();
        } else {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        #[cfg(not(unix))]
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }

    fn check_error(&self) -> String {
        match sema_runtime::check::check_project(&self.root) {
            Err(error) => error,
            Ok(_) => panic!("project check unexpectedly succeeded"),
        }
    }

    fn run_error(&self) -> String {
        match sema_runtime::run_project(&self.root) {
            Err(error) => error,
            Ok(_) => panic!("project run unexpectedly succeeded"),
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn installed_canonical_sdk_transitive_imports_agree_in_check_run_and_assure() {
    let project = Project::new("sdk-reentry");
    project.write("sema.toml", "[engine]\ndeterministic = true\n");
    // This is the sema-add layout, with the canonical SDK bytes, not a fork.
    project.write(
        ".sema/packages/sema_sdk/src/ai.sema",
        include_str!("../../../sdk/sema/src/ai.sema"),
    );
    project.write(".sema/packages/facade/src/nested/api.sema",
        "from sema_sdk.ai import complete\npub def answer() -> str !{model.invoke, model.load, fs.read}:\n    return complete(\"hello\", 16)\n");
    project.write(
        ".sema/packages/unused/src/broken.sema",
        "deliberately not valid syntax !!!",
    );
    project.write(
        "src/main.sema",
        r#"from facade.api import answer
@provides("generate")
def provider(prompt: str, max_tokens: int) -> str !{}:
    return "sdk-ok"
def main() -> str !{model.invoke, model.load, fs.read}:
    return answer()
test "installed canonical SDK":
    check main() == "sdk-ok"
"#,
    );
    let diagnostics = sema_runtime::check::check_project(&project.root).unwrap();
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.severity != sema_runtime::check::Severity::Error),
        "{:?}",
        diagnostics
            .iter()
            .map(|diagnostic| &diagnostic.message)
            .collect::<Vec<_>>()
    );
    for vm in [false, true] {
        assert_eq!(
            sema_runtime::run_project_vm(&project.root, vm)
                .unwrap()
                .main_result
                .display(),
            "sdk-ok"
        );
    }
    let report =
        sema_runtime::run_assure(&project.root, Some(sema_runtime::Grade::Silver)).unwrap();
    assert!(
        report.pass,
        "tests: {:?}; properties: {:?}",
        report.tests, report.properties
    );
    assert_eq!(report.tests.len(), 1);
    assert!(report.tests[0].outcome.passed());
}

#[test]
fn valid_nested_project_and_installed_package_sources_run() {
    let project = Project::new("valid-nested");
    let package = project.package_name();
    project.write(
        "src/deep/project_value.sema",
        "pub def project_value() -> int !{}:\n    return 40\n",
    );
    project.write(
        ".sema/packages/arithmetic-core/src/deeper/add.sema",
        "pub def add(a: int, b: int) -> int !{}:\n    return a + b\n",
    );
    project.write(
        "src/main.sema",
        format!(
            "from {package}.project_value import project_value\nfrom arithmetic_core.add import add\ndef main() -> int !{{}}:\n    return add(project_value(), 2)\n"
        ),
    );

    let outcome = sema_runtime::run_project(&project.root).unwrap();
    assert_eq!(outcome.main_result.display(), "42");
}

#[test]
fn unimported_installed_syntax_and_top_level_failures_are_ignored() {
    let project = Project::new("unreachable-package-code");
    project.write("src/main.sema", "def main() -> int !{}:\n    return 7\n");
    project.write(
        ".sema/packages/broken/src/malformed.sema",
        "def malformed(:\n",
    );
    project.write(
        ".sema/packages/broken/src/effectful.sema",
        "failure = 1 / 0\n",
    );

    let outcome = sema_runtime::run_project(&project.root).unwrap();
    assert_eq!(outcome.main_result.display(), "7");
}

#[test]
fn session_json_encoding_failure_is_typed_instead_of_panicking() {
    let project = Project::new("session-json-error");
    project.write(
        "src/main.sema",
        "import math\ndef return_module(value: any) -> any !{}:\n    return math\n",
    );
    let mut session = sema_runtime::Session::load(&project.root).unwrap();

    let error = session
        .call_json("main", "return_module", "null")
        .unwrap_err();
    assert!(error.starts_with("JsonError:"), "{error}");
    assert!(error.contains("output JSON encoding failed"), "{error}");
    assert!(error.contains("module"), "{error}");
}

#[test]
fn direct_and_transitive_package_imports_execute_each_module_once() {
    let project = Project::new("transitive-package");
    project.write(
        ".sema/packages/chain/src/leaf.sema",
        "mut leaf_runs = 0\nleaf_runs = leaf_runs + 1\npub def leaf_count() -> int !{}:\n    return leaf_runs\n",
    );
    project.write(
        ".sema/packages/chain/src/mid.sema",
        "from chain.leaf import leaf_count\nmut mid_runs = 0\nmid_runs = mid_runs + 1\npub def score() -> int !{}:\n    return mid_runs * 10 + leaf_count()\n",
    );
    project.write(
        "src/main.sema",
        "from chain.mid import score\nfrom chain.leaf import leaf_count\ndef main() -> int !{}:\n    return score() * 10 + leaf_count()\n",
    );

    let outcome = sema_runtime::run_project(&project.root).unwrap();
    assert_eq!(outcome.main_result.display(), "111");
}

/// §5.18 makes a cyclic import a compile error ("unresolvable/cyclic import →
/// compile error with the package graph path"), which is also the only sound
/// reading of its dynamic semantics: module top levels run "once, in dependency
/// order", and a cycle has no such order. What stays testable is that the
/// rejection is *bounded* — the loader returns instead of chasing the cycle —
/// and *deterministic*: the same closed path, byte for byte, on every load.
#[test]
fn cyclic_package_imports_are_rejected_with_a_bounded_deterministic_path() {
    let project = Project::new("package-cycle");
    project.write(
        ".sema/packages/cycle/src/a.sema",
        "from cycle.b import b_count\na_runs = 0\na_runs = a_runs + 1\npub def a_count() -> int !{}:\n    return a_runs\npub def a_score() -> int !{}:\n    return a_runs * 10 + b_count()\n",
    );
    project.write(
        ".sema/packages/cycle/src/b.sema",
        "from cycle.a import a_count\nb_runs = 0\nb_runs = b_runs + 1\npub def b_count() -> int !{}:\n    return b_runs\npub def b_score() -> int !{}:\n    return b_runs * 10 + a_count()\n",
    );
    project.write(
        "src/main.sema",
        "from cycle.a import a_score\nfrom cycle.b import b_score\ndef main() -> int !{}:\n    return a_score() * 100 + b_score()\n",
    );

    let error = project.run_error();
    assert!(error.contains("cyclic import"), "{error}");
    assert!(
        error.contains("cycle.a -> cycle.b -> cycle.a"),
        "the diagnostic must name the closed path: {error}"
    );
    assert_eq!(error, project.run_error(), "cycle report must be stable");
}

#[cfg(unix)]
#[test]
fn outside_source_symlink_is_rejected() {
    use std::os::unix::fs::symlink;

    let project = Project::new("outside-symlink");
    project.write("outside.sema", "def escaped() -> int !{}:\n    return 1\n");
    symlink(
        project.root.join("outside.sema"),
        project.root.join("src/escaped.sema"),
    )
    .unwrap();

    let error = project.check_error();
    assert!(error.contains("symlink is forbidden"), "{error}");
}

#[cfg(unix)]
#[test]
fn symlink_cycle_is_rejected_without_recursing() {
    use std::os::unix::fs::symlink;

    let project = Project::new("symlink-cycle");
    fs::create_dir_all(project.root.join("src/nested")).unwrap();
    symlink(
        project.root.join("src"),
        project.root.join("src/nested/cycle"),
    )
    .unwrap();

    let error = project.check_error();
    assert!(error.contains("symlink is forbidden"), "{error}");
}

#[cfg(unix)]
#[test]
fn installed_package_symlink_is_rejected() {
    use std::os::unix::fs::symlink;

    let project = Project::new("package-symlink");
    project.write("src/main.sema", "def main() -> int !{}:\n    return 0\n");
    project.write(
        "outside-package/src/escape.sema",
        "def escape() -> int !{}:\n    return 1\n",
    );
    fs::create_dir_all(project.root.join(".sema/packages")).unwrap();
    symlink(
        project.root.join("outside-package"),
        project.root.join(".sema/packages/escape"),
    )
    .unwrap();

    let error = project.run_error();
    assert!(
        error.contains("installed-package symlink is forbidden"),
        "{error}"
    );
}

#[test]
fn excessive_directory_depth_is_rejected() {
    let project = Project::new("depth");
    let mut dir = project.root.join("src");
    for index in 0..=LOADER_MAX_DIRECTORY_DEPTH {
        dir.push(format!("d{index}"));
        fs::create_dir(&dir).unwrap();
    }

    let error = project.check_error();
    assert!(error.contains("maximum directory depth"), "{error}");
}

#[test]
fn excessive_module_count_is_rejected() {
    let project = Project::new("module-count");
    for index in 0..=LOADER_MAX_MODULES {
        project.write(format!("src/m{index:04}.sema"), b"");
    }

    let error = project.check_error();
    assert!(error.contains("maximum 1024 Sema modules"), "{error}");
}

#[test]
fn irrelevant_entries_are_bounded_before_collection() {
    let project = Project::new("entry-count");
    for index in 0..=LOADER_MAX_ENTRIES {
        project.write(format!("src/irrelevant-{index:05}.txt"), b"");
    }

    let error = project.check_error();
    assert!(error.contains("filesystem entries"), "{error}");
}

#[test]
fn empty_directory_breadth_is_bounded() {
    let project = Project::new("directory-count");
    for index in 0..=LOADER_MAX_DIRECTORIES {
        fs::create_dir(project.root.join(format!("src/d{index:04}"))).unwrap();
    }

    let error = project.check_error();
    assert!(error.contains("maximum 2048 directories"), "{error}");
}

#[test]
fn oversized_source_is_rejected() {
    let project = Project::new("source-size");
    project.write(
        "src/main.sema",
        vec![b' '; LOADER_MAX_SOURCE_BYTES as usize + 1],
    );

    let error = project.check_error();
    assert!(error.contains("source exceeds maximum"), "{error}");
}

#[test]
fn aggregate_source_size_is_rejected() {
    let project = Project::new("aggregate-size");
    let module_bytes = LOADER_MAX_SOURCE_BYTES as usize;
    let module_count = LOADER_MAX_AGGREGATE_SOURCE_BYTES as usize / module_bytes + 1;
    for index in 0..module_count {
        project.write(format!("src/m{index}.sema"), vec![b' '; module_bytes]);
    }

    let error = project.check_error();
    assert!(error.contains("aggregate source bytes"), "{error}");
}

#[test]
fn repeated_file_identity_is_rejected() {
    let project = Project::new("hard-link");
    project.write("src/first.sema", "def first() -> int !{}:\n    return 1\n");
    fs::hard_link(
        project.root.join("src/first.sema"),
        project.root.join("src/second.sema"),
    )
    .unwrap();

    let error = project.check_error();
    assert!(
        error.contains("filesystem identity visited twice"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn non_regular_source_entry_is_rejected() {
    use std::os::unix::net::UnixListener;

    let project = Project::new("non-regular");
    // A socket path must fit sun_path (108 bytes on Linux), which a long CARGO_TARGET_TMPDIR
    // (the release gate's scientific target) exceeds; bind through a short alias of `src`.
    let alias = std::env::temp_dir().join(format!("sema-sock-{}", std::process::id()));
    let _ = fs::remove_file(&alias);
    std::os::unix::fs::symlink(project.root.join("src"), &alias).unwrap();
    let bound = UnixListener::bind(alias.join("channel.sema"));
    fs::remove_file(&alias).unwrap();
    let _socket = match bound {
        Ok(socket) => socket,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("cannot create Unix socket fixture: {error}"),
    };

    let error = project.check_error();
    assert!(error.contains("not a regular file"), "{error}");
}

#[cfg(unix)]
#[test]
fn unreadable_directory_error_is_propagated_when_permissions_apply() {
    use std::os::unix::fs::PermissionsExt;

    let project = Project::new("unreadable");
    let unreadable = project.root.join("src/private");
    fs::create_dir(&unreadable).unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
    let operating_system_denied_read = fs::read_dir(&unreadable).is_err();
    let result = sema_runtime::check::check_project(&project.root);
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o700)).unwrap();

    if operating_system_denied_read {
        let error = match result {
            Err(error) => error,
            Ok(_) => panic!("loader ignored an unreadable directory"),
        };
        assert!(error.contains("cannot read directory"), "{error}");
    }
}

#[test]
fn nested_project_paths_are_distinct_module_identities() {
    let project = Project::new("nested-identity");
    let package = project.package_name();
    project.write(
        "src/a/shared.sema",
        "pub def value() -> int !{}:\n    return 1\n",
    );
    project.write(
        "src/z/shared.sema",
        "pub def value() -> int !{}:\n    return 2\n",
    );
    project.write(
        "src/main.sema",
        format!(
            "from {package}.a.shared import value as left\nfrom {package}.z.shared import value as right\ndef main() -> int !{{}}:\n    return left() * 10 + right()\n"
        ),
    );

    let outcome = sema_runtime::run_project(&project.root).unwrap();
    assert_eq!(outcome.main_result.display(), "12");
}

#[test]
fn project_and_dependency_namespaces_keep_equal_stems_distinct() {
    let project = Project::new("project-shadow");
    let package = project.package_name();
    project.write(
        ".sema/packages/dependency/src/value.sema",
        "pub def value() -> int !{}:\n    return 1\n",
    );
    project.write(
        "src/nested/value.sema",
        "pub def value() -> int !{}:\n    return 2\n",
    );
    project.write(
        "src/main.sema",
        format!(
            "from {package}.value import value as project_value\nfrom dependency.value import value as dependency_value\ndef main() -> int !{{}}:\n    return project_value() * 10 + dependency_value()\n"
        ),
    );

    let outcome = sema_runtime::run_project(&project.root).unwrap();
    assert_eq!(outcome.main_result.display(), "21");
}

#[test]
fn ambiguous_package_stem_import_is_rejected_with_sorted_candidates() {
    let project = Project::new("package-duplicate");
    project.write(
        ".sema/packages/alpha/src/left/value.sema",
        "def value() -> int !{}:\n    return 1\n",
    );
    project.write(
        ".sema/packages/alpha/src/right/value.sema",
        "def value() -> int !{}:\n    return 2\n",
    );
    project.write(
        "src/main.sema",
        "from alpha.value import value\ndef main() -> int !{}:\n    return value()\n",
    );

    let error = project.run_error();
    assert!(
        error.contains("ambiguous installed import 'alpha.value'"),
        "{error}"
    );
    assert!(error.find("left/value.sema") < error.find("right/value.sema"));
}

#[test]
fn physical_package_paths_disambiguate_equal_stems() {
    let project = Project::new("package-qualified");
    project.write(
        ".sema/packages/alpha/src/left/value.sema",
        "pub def value() -> int !{}:\n    return 1\n",
    );
    project.write(
        ".sema/packages/alpha/src/right/value.sema",
        "pub def value() -> int !{}:\n    return 2\n",
    );
    project.write(
        "src/main.sema",
        "from alpha.left.value import value as left_value\nfrom alpha.right.value import value as right_value\ndef main() -> int !{}:\n    return left_value() * 10 + right_value()\n",
    );

    let outcome = sema_runtime::run_project(&project.root).unwrap();
    assert_eq!(outcome.main_result.display(), "12");
}

#[test]
fn plain_package_import_exposes_a_module_namespace() {
    let project = Project::new("plain-package-import");
    project.write(
        ".sema/packages/alpha/src/nested/value.sema",
        "pub def answer() -> int !{}:\n    return 9\n",
    );
    project.write(
        "src/main.sema",
        "import alpha.value as value_module\ndef main() -> int !{}:\n    return value_module.answer()\n",
    );

    let outcome = sema_runtime::run_project(&project.root).unwrap();
    assert_eq!(outcome.main_result.display(), "9");
}

#[test]
fn unknown_qualified_import_is_a_load_error() {
    let project = Project::new("unknown-package-import");
    project.write(
        "src/main.sema",
        "import absent.module as missing\ndef main() -> int !{}:\n    return 0\n",
    );

    let error = project.run_error();
    assert!(
        error.contains("unresolved import 'absent.module'"),
        "{error}"
    );
}
