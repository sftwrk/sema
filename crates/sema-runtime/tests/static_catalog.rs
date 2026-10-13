//! Non-executing catalog consumers exercise identity, overlays and cache budgets.
use sema_runtime::loader::{self, StaticSourceCache};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .join(format!(
                "sema-static-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ))
            .join("app");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("sema.toml"), "").unwrap();
        Self(fs::canonicalize(root).unwrap())
    }
    fn put(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn physical_module_prefix_is_not_stripped_twice_by_checking() {
    let f = Fixture::new();
    f.put("src/helper.sema", "pub def f() -> int !{}:\n    return 0\n");
    f.put(
        "src/app/helper.sema",
        "pub def f() -> str !{fs.read}:\n    return fs.read(\"input\")\n",
    );
    f.put(
        "src/main.sema",
        "from app.app.helper import f\ndef caller() -> str:\n    return f()\n",
    );
    let catalog =
        loader::static_catalog(&f.0, &BTreeMap::new(), &mut StaticSourceCache::default()).unwrap();
    let analysis = sema_runtime::check::analyze_catalog(&catalog).unwrap();
    assert!(
        analysis.effects["main"]
            .values()
            .any(|row| row.contains("fs.read")),
        "wrong physical provider made caller appear pure"
    );
    assert!(
        !analysis
            .diagnostics
            .iter()
            .any(|d| d.message.contains("return") && d.message.contains("int")),
        "checker selected the other helper"
    );
}

#[test]
fn unsaved_exact_modules_and_ambiguous_stems_replace_old_aliases() {
    let f = Fixture::new();
    f.put(
        "src/nested/util.sema",
        "pub def f() -> int !{}:\n    return 1\n",
    );
    let mut cache = StaticSourceCache::default();
    let mut overlays = BTreeMap::from([(
        f.0.join("src/util.sema"),
        "pub def f() -> int !{}:\n    return 2\n".to_owned(),
    )]);
    let exact = loader::static_catalog(&f.0, &overlays, &mut cache).unwrap();
    assert_eq!(
        loader::import_identity(&["util".into()], &exact.package, &exact.aliases),
        "util"
    );
    overlays.clear();
    overlays.insert(
        f.0.join("src/other/util.sema"),
        "pub def f() -> int !{}:\n    return 3\n".into(),
    );
    let ambiguous = loader::static_catalog(&f.0, &overlays, &mut cache).unwrap();
    assert!(
        !ambiguous.aliases.contains_key("util"),
        "a formerly unique disk alias survived an overlay homonym"
    );
}

#[test]
fn overlay_only_sources_obey_exclusions_and_depth() {
    let f = Fixture::new();
    f.put("src/main.sema", "pass\n");
    let mut cache = StaticSourceCache::default();
    for directory in ["node_modules", ".cache", ".git", ".venv", "__pycache__"] {
        let overlays = BTreeMap::from([(
            f.0.join(format!("src/{directory}/bad.sema")),
            "def forbidden() -> int !{}:\n    return 1\n".into(),
        )]);
        let catalog = loader::static_catalog(&f.0, &overlays, &mut cache).unwrap();
        assert!(
            !catalog.sources.iter().any(|s| s.name.ends_with("bad")),
            "excluded overlay {directory} was admitted"
        );
    }
    let path =
        f.0.join("src")
            .join("deep/".repeat(loader::LOADER_MAX_DIRECTORY_DEPTH + 1))
            .join("bad.sema");
    let result =
        loader::static_catalog(&f.0, &BTreeMap::from([(path, "pass\n".into())]), &mut cache);
    assert!(
        result.is_err(),
        "an unsaved source deeper than the disk limit was admitted"
    );
}

#[test]
fn overlays_share_total_module_and_path_budgets_with_installed_catalog() {
    let f = Fixture::new();
    f.put("src/main.sema", "from pkg.m0 import leaf\n");
    for index in 0..loader::LOADER_MAX_MODULES - 1 {
        let text = if index == loader::LOADER_MAX_MODULES - 2 {
            "pub def leaf() -> int !{}:\n    return 1\n".into()
        } else {
            format!("pub from pkg.m{} import leaf\n", index + 1)
        };
        f.put(&format!(".sema/packages/pkg/src/m{index}.sema"), &text);
    }
    let overlays = BTreeMap::from([(f.0.join("src/extra.sema"), "pass\n".into())]);
    assert!(
        loader::static_catalog(&f.0, &overlays, &mut StaticSourceCache::default()).is_err(),
        "installed+project+overlay module limit was not shared"
    );
    let f = Fixture::new();
    f.put("src/main.sema", "pass\n");
    let long_component = "a".repeat(loader::LOADER_MAX_PATH_BYTES / 20);
    let path =
        f.0.join("src")
            .join(format!("{long_component}/").repeat(21))
            .join("bad.sema");
    assert!(
        loader::static_catalog(
            &f.0,
            &BTreeMap::from([(path, "pass\n".into())]),
            &mut StaticSourceCache::default()
        )
        .is_err(),
        "overlay path bytes bypassed catalog accounting"
    );
}

#[test]
fn failed_generations_cannot_accumulate_unbounded_source_cache() {
    let f = Fixture::new();
    f.put("src/main.sema", "from pkg.tools import f\n");
    for path in ["a", "b"] {
        f.put(
            &format!(".sema/packages/pkg/src/{path}/tools.sema"),
            "pub def f() -> int !{}:\n    return 1\n",
        );
    }
    let text = "#".to_owned() + &"x".repeat(loader::LOADER_MAX_SOURCE_BYTES as usize - 2) + "\n";
    let mut cache = StaticSourceCache::default();
    for index in 0..10 {
        let overlays =
            BTreeMap::from([(f.0.join(format!("src/unsaved{index}.sema")), text.clone())]);
        assert!(loader::static_catalog(&f.0, &overlays, &mut cache).is_err());
        assert!(
            cache.retained_source_bytes() as u64 <= loader::LOADER_MAX_AGGREGATE_SOURCE_BYTES,
            "failed generations retained stale buffers outside the aggregate budget"
        );
    }
}

#[test]
fn single_file_check_cannot_bypass_project_lint_policy() {
    let f = Fixture::new();
    f.put(
        "sema.toml",
        "[lint]\nenforce = true\nselect = [\"FMT001\"]\n",
    );
    f.put("src/main.sema", "def main() -> int !{}:\n    return 1   \n");
    assert!(sema_runtime::check::check_file(&f.0.join("src/main.sema"))
        .iter()
        .any(
            |d| d.severity == sema_runtime::check::Severity::Error && d.message.contains("FMT001")
        ));
}

#[test]
fn single_file_check_reports_invalid_enclosing_lint_configuration() {
    let f = Fixture::new();
    f.put("sema.toml", "[lint]\nignore = [\"NOT_A_RULE\"]\n");
    f.put("src/main.sema", "def main() -> int !{}:\n    return 1\n");
    assert!(sema_runtime::check::check_file(&f.0.join("src/main.sema"))
        .iter()
        .any(|d| d.message.contains("LINT001")));
}
