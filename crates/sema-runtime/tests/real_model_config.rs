//! Explicit real-model configuration is fail-closed before user code runs.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "real-model")]
const TOKENIZER: &[u8] = br#"{"version":"1.0","truncation":null,"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":null,"post_processor":null,"decoder":null,"model":{"type":"WordLevel","vocab":{"<unk>":0},"unk_token":"<unk>"}}"#;

fn project(name: &str, config: &str) -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("real-model-config")
        .join(format!("{name}-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "fs.write(\"executed.txt\", \"yes\")\ndef main() -> str !{}:\n    return \"ok\"\n",
    )
    .unwrap();
    fs::write(root.join("sema.toml"), config).unwrap();
    root
}

fn load_error(root: &PathBuf) -> String {
    match sema_runtime::run_project(root) {
        Ok(_) => panic!("invalid real-model configuration loaded"),
        Err(error) => error,
    }
}

#[cfg(feature = "real-model")]
fn deep_failure_project(name: &str, source: &str) -> PathBuf {
    let root = project(
        name,
        "[models]\ngenerate = \"model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
    );
    fs::write(root.join("src/main.sema"), source).unwrap();
    fs::write(root.join("model.gguf"), b"GGUF\x03\0\0\0").unwrap();
    fs::write(root.join("tokenizer.json"), TOKENIZER).unwrap();
    root
}

#[test]
fn absent_model_config_fails_loud_without_a_mock_default() {
    let root = project("absent", "[journal]\nlevel = \"off\"\n");
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
    )
    .unwrap();
    // No configured model and no [engine] deterministic opt-in: generation is a
    // loud ModelUnavailable, never a silent mock default.
    let error = load_error(&root);
    assert!(error.contains("ModelUnavailable"), "{error}");
}

#[test]
fn model_request_bounds_precede_numeric_narrowing_and_mock_dispatch() {
    for (name, max_tokens, kind) in [
        ("negative", "-1", "ModelArgumentError"),
        ("fractional", "1.5", "ModelArgumentError"),
        ("oversized", "65537", "ModelResourceError"),
        (
            "unrepresentable",
            "10000000000000000000000000000000000000000",
            "ModelResourceError",
        ),
    ] {
        let root = project(name, "[journal]\nlevel = \"off\"\n");
        fs::write(
            root.join("src/main.sema"),
            format!(
                "def main() -> str !{{model.invoke}}:\n    return generate(\"hello\", {max_tokens})\n"
            ),
        )
        .unwrap();
        let error = load_error(&root);
        assert!(error.contains(kind), "{name}: {error}");
    }
}

#[test]
fn explicit_non_text_capabilities_never_select_unconfigured_fallbacks() {
    for (name, capability, call) in [
        ("embed-unavailable", "embed", "str(embed(\"hello\"))"),
        ("vision-unavailable", "vision", "caption(\"missing.png\")"),
        ("vqa-unavailable", "vqa", "vqa(\"missing.png\", \"what?\")"),
        ("ocr-unavailable", "ocr", "ocr(\"missing.png\")"),
        ("stt-unavailable", "stt", "transcribe(\"missing.wav\")"),
        (
            "stt-stream-unavailable",
            "stt",
            "str(transcribe_stream(\"missing.wav\"))",
        ),
    ] {
        let root = project(name, &format!("[models]\n{capability} = \"\"\n"));
        fs::write(root.join("missing.png"), b"input").unwrap();
        fs::write(root.join("missing.wav"), b"input").unwrap();
        fs::write(
            root.join("src/main.sema"),
            format!(
                "def main() -> str !{{model.invoke, model.embed, fs.read}}:\n    return {call}\n"
            ),
        )
        .unwrap();
        let error = load_error(&root);
        assert!(error.contains("ModelUnavailable"), "{name}: {error}");
    }
}

#[test]
fn multimodal_inputs_require_effects_and_project_confinement() {
    for (name, effects, path, expected) in [
        (
            "missing-model-effect",
            "fs.read",
            "image.bin",
            "model.invoke",
        ),
        (
            "missing-read-effect",
            "model.invoke",
            "image.bin",
            "fs.read",
        ),
        (
            "parent-input",
            "model.invoke, fs.read",
            "../image.bin",
            "ModelPathError",
        ),
        (
            "absolute-input",
            "model.invoke, fs.read",
            "/tmp/image.bin",
            "ModelPathError",
        ),
    ] {
        let root = project(name, "[journal]\nlevel = \"off\"\n");
        fs::write(root.join("image.bin"), b"input").unwrap();
        fs::write(
            root.join("src/main.sema"),
            format!("def main() -> str !{{{effects}}}:\n    return caption(\"{path}\")\n"),
        )
        .unwrap();
        let error = load_error(&root);
        assert!(error.contains(expected), "{name}: {error}");
    }

    let root = project("unbound-repository", "[models]\nvision = \"org/model\"\n");
    fs::write(root.join("image.bin"), b"input").unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke, model.load, fs.read}:\n    return caption(\"image.bin\")\n",
    )
    .unwrap();
    let error = load_error(&root);
    assert!(error.starts_with("ModelConfigError:"), "{error}");
    assert!(error.contains("manifest-bound"), "{error}");

    let root = project("oversized-image", "[journal]\nlevel = \"off\"\n");
    fs::File::create(root.join("image.bin"))
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke, fs.read}:\n    return caption(\"image.bin\")\n",
    )
    .unwrap();
    let error = load_error(&root);
    assert!(error.contains("ModelResourceError"), "{error}");
}

#[test]
fn providers_still_precede_explicit_capability_configuration() {
    let root = project("explicit-provider", "[models]\nembed = \"\"\n");
    fs::write(
        root.join("src/main.sema"),
        "@provides(\"embed\")\ndef custom(text: str) -> list[f64] !{}:\n    return [1.0, 0.0]\n\ndef main() -> str !{model.embed}:\n    return str(embed(\"hello\"))\n",
    )
    .unwrap();
    let output = sema_runtime::run_project(&root)
        .unwrap()
        .main_result
        .display();
    assert!(
        output.contains("Tensor") && output.contains('1'),
        "{output}"
    );

    let root = project("semantic-provider", "[models]\nembed = \"org/model\"\n");
    fs::write(
        root.join("src/main.sema"),
        "@provides(\"embed\")\ndef custom(text: str) -> list[f64] !{}:\n    return [1.0, 0.0]\n\ndef main() -> bool !{model.embed}:\n    return (\"a\" ~= \"b\").score == 1.0\n",
    )
    .unwrap();
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "true"
    );
}

#[test]
fn configured_embed_cannot_bypass_manifest_binding_through_similarity() {
    let root = project(
        "semantic-unbound-embed",
        "[models]\nembed = \"org/model\"\n",
    );
    fs::write(
        root.join("src/main.sema"),
        "def main() -> any !{model.embed}:\n    return \"a\" ~= \"b\"\n",
    )
    .unwrap();
    let error = load_error(&root);
    assert!(error.starts_with("ModelConfigError:"), "{error}");
    assert!(error.contains("manifest-bound"), "{error}");
    assert!(!root.join("executed.txt").exists());
}

#[test]
fn explicit_builtin_embedding_remains_local_and_authority_free() {
    let root = project(
        "explicit-builtin-embed",
        "[models]\nembed = \"builtin-hash-embed\"\n",
    );
    fs::write(
        root.join("src/main.sema"),
        "def main() -> bool !{model.embed}:\n    direct = str(embed(\"a\")) != \"\"\n    similar = (\"a\" ~= \"a\").score == 1.0\n    return direct and similar\n",
    )
    .unwrap();
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "true"
    );
}

#[test]
fn partial_model_configuration_is_typed() {
    let root = project("partial", "[models]\ngenerate = \"model.gguf\"\n");
    let error = load_error(&root);
    assert!(error.starts_with("ModelConfigError:"), "{error}");
    assert!(!root.join("executed.txt").exists());
}

#[cfg(not(feature = "real-model"))]
#[test]
fn portable_build_rejects_explicit_real_model_without_affecting_defaults() {
    let root = project(
        "portable",
        "[models]\ngenerate = \"model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
    );
    let error = load_error(&root);
    assert!(error.starts_with("ModelUnavailable:"), "{error}");
    assert!(!root.join("executed.txt").exists());
}

#[cfg(feature = "real-model")]
#[test]
fn unused_legacy_paths_do_not_materialize_artifacts() {
    let root = project(
        "unused-legacy",
        "[models]\ngenerate = \"missing.gguf\"\ntokenizer = \"missing.json\"\n",
    );
    let outcome = sema_runtime::run_project(&root).unwrap();
    assert_eq!(outcome.main_result.display(), "ok");
    assert!(root.join("executed.txt").exists());
}

#[cfg(feature = "real-model")]
#[test]
fn missing_and_corrupt_artifacts_are_typed_on_authorized_selection() {
    let missing = project(
        "missing",
        "[models]\ngenerate = \"model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
    );
    fs::write(
        missing.join("src/main.sema"),
        "def main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
    )
    .unwrap();
    let error = load_error(&missing);
    assert!(error.contains("ModelNotFound:"), "{error}");

    let corrupt = project(
        "corrupt",
        "[models]\ngenerate = \"model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
    );
    fs::write(corrupt.join("model.gguf"), b"not-gguf").unwrap();
    fs::write(corrupt.join("tokenizer.json"), b"{}").unwrap();
    fs::write(
        corrupt.join("src/main.sema"),
        "def main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
    )
    .unwrap();
    let error = load_error(&corrupt);
    assert!(error.contains("ModelCorrupt:"), "{error}");

    let tokenizer = project(
        "corrupt-tokenizer",
        "[models]\ngenerate = \"model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
    );
    fs::write(tokenizer.join("model.gguf"), b"GGUF\x03\0\0\0").unwrap();
    fs::write(tokenizer.join("tokenizer.json"), b"{}").unwrap();
    fs::write(
        tokenizer.join("src/main.sema"),
        "def main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
    )
    .unwrap();
    let error = load_error(&tokenizer);
    assert!(error.contains("ModelCorrupt:"), "{error}");
}

#[cfg(feature = "real-model")]
#[test]
fn project_model_paths_cannot_escape_or_follow_symlinks() {
    for (name, path) in [("parent", "../model.gguf"), ("absolute", "/tmp/model.gguf")] {
        let root = project(
            name,
            &format!("[models]\ngenerate = \"{path}\"\ntokenizer = \"tokenizer.json\"\n"),
        );
        let error = load_error(&root);
        assert!(error.starts_with("ModelPathError:"), "{name}: {error}");
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let root = project(
            "symlink",
            "[models]\ngenerate = \"model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
        );
        fs::write(root.join("real.gguf"), b"GGUF\x03\0\0\0").unwrap();
        fs::write(root.join("tokenizer.json"), TOKENIZER).unwrap();
        symlink(root.join("real.gguf"), root.join("model.gguf")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            "def main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
        )
        .unwrap();
        let error = load_error(&root);
        assert!(error.starts_with("ModelPathError:"), "{error}");

        let root = project(
            "parent-symlink",
            "[models]\ngenerate = \"linked/model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
        );
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("model.gguf"), b"GGUF\x03\0\0\0").unwrap();
        fs::write(root.join("tokenizer.json"), TOKENIZER).unwrap();
        symlink(outside.path(), root.join("linked")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            "def main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
        )
        .unwrap();
        let error = load_error(&root);
        assert!(error.starts_with("ModelPathError:"), "{error}");
    }
}

#[cfg(feature = "real-model")]
#[test]
fn oversized_model_is_a_typed_resource_failure() {
    let root = project(
        "oversized",
        "[models]\ngenerate = \"model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
    );
    fs::File::create(root.join("model.gguf"))
        .unwrap()
        .set_len(sema_model::MAX_GGUF_BYTES + 1)
        .unwrap();
    fs::write(root.join("tokenizer.json"), b"{}").unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
    )
    .unwrap();
    let error = load_error(&root);
    assert!(error.contains("ModelResourceError:"), "{error}");
}

#[cfg(feature = "real-model")]
#[test]
fn post_preflight_load_failures_never_fall_back_to_mock() {
    for (name, call) in [
        ("deep-generate", "generate(\"hello\", 4)"),
        ("deep-stream", "str(generate_stream(\"hello\", 4))"),
        ("deep-batch", "str(generate_batch([\"hello\"], 4))"),
    ] {
        let root = deep_failure_project(
            name,
            &format!("def main() -> str !{{model.invoke, model.load}}:\n    return {call}\n"),
        );
        let error = load_error(&root);
        assert!(error.contains("ModelCorrupt"), "{name}: {error}");
        assert!(!error.contains("mock:"), "{name}: {error}");
    }

    let simulated = deep_failure_project(
        "deep-simulate",
        "simulate def decide(text: str) -> str !{model.invoke, model.load} by local:\n    sem \"Return a short answer\"\n    budget tokens=4\n\ndef main() -> str !{model.invoke, model.load}:\n    return decide(\"hello\")\n",
    );
    let error = load_error(&simulated);
    assert!(error.contains("ModelCorrupt"), "simulate: {error}");

    let tool = deep_failure_project(
        "deep-tool",
        "import tools\n\ndef noop(value: str) -> str !{}:\n    sem \"Return the value\"\n    return value\n\ndef main() -> str !{ffi.call, model.invoke, model.load}:\n    return str(tools.run(\"hello\", [noop], max_steps=1))\n",
    );
    let error = load_error(&tool);
    assert!(error.contains("ModelCorrupt"), "tool: {error}");

    let heal = deep_failure_project(
        "deep-heal",
        "def risky() -> int !{code.patch}:\n    return 1 / (3 - 3)\n\ndef main() -> None !{code.patch, model.invoke, model.load}:\n    supervise batch:\n        restart limit=2, window=\"120s\"\n        fallback 0\n        heal budget=1, window=\"24h\", scope=patch:\n            require passes(pre_patch_assure)\n            require replay(failing_trace)\n            rollout shadow -> canary -> full\n        print(risky())\n    print(\"recovered\")\n",
    );
    let error = load_error(&heal);
    assert!(error.contains("ModelCorrupt"), "heal: {error}");
}

#[cfg(feature = "real-model")]
#[test]
fn configured_generation_requires_model_load_but_not_network() {
    let root = deep_failure_project(
        "generation-load-authority",
        "def main() -> str !{model.invoke}:\n    return generate(\"hello\", 4)\n",
    );
    let denied = load_error(&root);
    assert!(denied.contains("model.load"), "{denied}");

    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
    )
    .unwrap();
    let load = load_error(&root);
    assert!(load.contains("ModelCorrupt"), "{load}");
    assert!(!load.contains("net.connect"), "{load}");
}

#[cfg(feature = "real-model")]
#[test]
fn artifact_changes_before_authorized_load_are_rejected() {
    let root = deep_failure_project(
        "toctou-missing",
        "fs.write(\"model.gguf\", \"not-gguf-and-now-larger\")\nfs.write(\"tokenizer.json\", \"{}\")\ndef main() -> str !{model.invoke, model.load}:\n    return generate(\"hello\", 4)\n",
    );
    let error = load_error(&root);
    assert!(error.contains("ModelCorrupt"), "{error}");
    assert!(!error.contains("mock:"), "{error}");
}
