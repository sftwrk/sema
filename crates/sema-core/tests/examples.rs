//! Golden gate: every example file in the corpus must lex and parse.
//! This is the M-A/M-B exit criterion and must never regress.

use std::path::PathBuf;

fn examples_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn collect_sema_files(dir: &PathBuf, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("examples dir readable") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_sema_files(&path, out);
        } else if path.extension().map(|e| e == "sema").unwrap_or(false) {
            out.push(path);
        }
    }
}

#[test]
fn all_examples_lex() {
    let mut files = Vec::new();
    collect_sema_files(&examples_root(), &mut files);
    assert!(
        files.len() >= 47,
        "expected the full example corpus, found {}",
        files.len()
    );
    let mut failures = Vec::new();
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        if let Err(e) = sema_core::lexer::lex(&src) {
            failures.push(format!("{}: {}", f.display(), e.message));
        }
    }
    assert!(
        failures.is_empty(),
        "lex failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn all_examples_parse() {
    let mut files = Vec::new();
    collect_sema_files(&examples_root(), &mut files);
    let mut failures = Vec::new();
    for f in &files {
        let src = std::fs::read_to_string(f).unwrap();
        if let Err(e) = sema_core::parser::parse(&src) {
            failures.push(format!("{}: {}", f.display(), e.message));
        }
    }
    assert!(
        failures.is_empty(),
        "parse failures:\n{}",
        failures.join("\n")
    );
}
