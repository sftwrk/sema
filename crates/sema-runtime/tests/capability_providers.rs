//! User-defined capability providers (§5.52): a `@provides("cap")` Sema function
//! overrides the default backend for embed/generate/ocr/…; `~=` routes through a
//! custom embed; a provider that calls its own capability falls through (guard).

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run_outcome(src: &str) -> Result<sema_runtime::RunOutcome, String> {
    // Content-hash the dir name so same-length sources don't collide in parallel.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cap{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("x.png"), b"input").unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    sema_runtime::run_project(&root)
}

fn run(src: &str) -> Result<String, String> {
    run_outcome(src).map(|outcome| outcome.main_result.display())
}

#[test]
fn generate_provider_overrides_default() {
    let out = run(
        "@provides(\"generate\")\ndef g(prompt: str, max_tokens: int) -> str !{}:\n    return \"CUSTOM:\" + prompt\n\ndef main() -> str !{model.invoke}:\n    return generate(\"hi\", 8)\n",
    )
    .unwrap();
    assert_eq!(out, "CUSTOM:hi");
}

#[test]
fn generate_provider_overrides_streaming_default() {
    let outcome = run_outcome(
        "@provides(\"generate\")\ndef g(prompt: str, max_tokens: int) -> str !{}:\n    return \"STREAM:\" + prompt\n\ndef main() -> str !{model.invoke}:\n    return \"\".join(generate_stream(\"hi\", 8))\n",
    )
    .unwrap();
    assert_eq!(outcome.main_result.display(), "STREAM:hi");
    let journal = fs::read_to_string(outcome.journal_path).unwrap();
    assert!(
        journal.contains("\"backend\":\"sema-provider\""),
        "{journal}"
    );
    assert!(
        journal.contains("\"model_identity\":\"provider:"),
        "{journal}"
    );
    assert!(!journal.contains("\"model_identity\":\"builtin-mock\""));
}

#[test]
fn ocr_provider_overrides_default() {
    let out = run(
        "@provides(\"ocr\")\ndef o(path: str) -> str !{fs.read}:\n    return fs.read(path)\n\ndef main() -> str !{fs.read, model.invoke}:\n    return ocr(\"x.png\")\n",
    )
    .unwrap();
    assert_eq!(out, "input");
}

#[test]
fn similarity_routes_through_custom_embed() {
    // A custom embed keyed on length: equal-length strings embed identically
    // (cosine ~1), unequal-length less so — proving `~=` uses the provider.
    let out = run(
        "@provides(\"embed\")\ndef e(text: str) -> list[f64] !{}:\n    return [len(text) * 1.0, 1.0]\n\ndef main() -> str !{model.embed}:\n    eq = (\"ab\" ~= \"cd\").score\n    diff = (\"ab\" ~= \"cde\").score\n    return \"routed:\" + str(eq > diff)\n",
    )
    .unwrap();
    assert_eq!(
        out, "routed:true",
        "custom embed should make equal-length strings more similar"
    );
}

#[test]
fn provider_calling_own_capability_does_not_recurse() {
    let out = run(
        "@provides(\"generate\")\ndef g(prompt: str, max_tokens: int) -> str !{model.invoke}:\n    return \"wrap[\" + generate(prompt, max_tokens) + \"]\"\n\ndef main() -> str !{model.invoke}:\n    return generate(\"hi\", 4)\n",
    )
    .unwrap();
    assert!(out.starts_with("wrap[") && out.ends_with("]"), "{out}");
}

#[test]
fn invalid_configured_provider_is_terminal_without_native_fallback_authority() {
    let src = "@provides(\"embed\")\ndef e(text: str) -> any !{}:\n    return tensor([true, false])\n\ndef main() -> any !{model.embed}:\n    return \"a\" ~= \"b\"\n";
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cap-invalid-{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    fs::write(root.join("sema.toml"), "[models]\nembed = \"org/model\"\n").unwrap();
    let error = sema_runtime::run_project(&root)
        .err()
        .expect("invalid provider must fail");
    assert!(error.contains("ModelProviderError"), "{error}");
    assert!(!error.contains("model.load"), "{error}");
}

#[test]
fn invalid_text_provider_result_is_terminal() {
    for call in ["generate(\"hi\", 4)", "str(generate_stream(\"hi\", 4))"] {
        let source = format!(
            "@provides(\"generate\")\ndef g(prompt: str, max_tokens: int) -> any !{{}}:\n    return 7\n\ndef main() -> any !{{model.invoke}}:\n    return {call}\n"
        );
        let error = run(&source).unwrap_err();
        assert!(error.contains("ModelProviderError"), "{call}: {error}");
        assert!(error.contains("must return str"), "{call}: {error}");
    }
}
