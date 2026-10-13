//! Every exact manifest-admitted example/pilot/benchmark/package source lexes
//! and parses; discovery reconciliation rejects missing/stale/unknown entries.
#[path = "common/examples_manifest.rs"]
mod examples_manifest;

#[test]
fn all_examples_lex() {
    let mut failures = Vec::new();
    for path in examples_manifest::sources() {
        let source = std::fs::read_to_string(&path).unwrap();
        if let Err(error) = sema_core::lexer::lex(&source) {
            failures.push(format!("{}: {}", path.display(), error.message));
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
    let mut failures = Vec::new();
    for path in examples_manifest::sources() {
        let source = std::fs::read_to_string(&path).unwrap();
        if let Err(error) = sema_core::parser::parse(&source) {
            failures.push(format!("{}: {}", path.display(), error.message));
        }
    }
    assert!(
        failures.is_empty(),
        "parse failures:\n{}",
        failures.join("\n")
    );
}
