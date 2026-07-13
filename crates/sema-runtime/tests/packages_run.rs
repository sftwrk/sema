//! Native Sema packages (§5.46): modules installed under `.sema/packages/*/src/`
//! resolve for `from <pkg>.<module> import ...`. Built in a temp dir (the
//! `.sema/` layout is gitignored, so the test materializes it).

use std::fs;
use std::path::PathBuf;

fn write(path: &PathBuf, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn imports_resolve_from_installed_package() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("pkgproj");
    let _ = fs::remove_dir_all(&root);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;

        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(root.join(".sema"))
            .unwrap();
    }
    #[cfg(not(unix))]
    fs::create_dir_all(root.join(".sema")).unwrap();
    // An installed Sema package under .sema/packages/greetings.
    write(
        &root.join(".sema/packages/greetings/src/greet.sema"),
        "def hello(name: str) -> str !{}:\n    return \"Hi, \" + name\n",
    );
    // A project that imports from it.
    write(
        &root.join("src/main.sema"),
        "from greetings.greet import hello\ndef main() -> str !{}:\n    return hello(\"Sema\")\n",
    );
    let out = sema_runtime::run_project(&root).expect("project with a package runs");
    assert_eq!(out.main_result.display(), "Hi, Sema");
}
