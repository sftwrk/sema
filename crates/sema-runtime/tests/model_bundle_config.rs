//! Installed model bundles bind configuration to exact local bytes before code runs.

use std::fs;
use std::path::Path;

#[cfg(feature = "real-model")]
use std::path::PathBuf;

#[cfg(feature = "real-model")]
use sha2::{Digest, Sha256};

#[cfg(feature = "real-model")]
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
#[cfg(feature = "real-model")]
const GGUF: &[u8] = b"GGUF\x03\0\0\0";
#[cfg(feature = "real-model")]
const TOKENIZER: &[u8] = br#"{"version":"1.0","truncation":null,"padding":null,"added_tokens":[],"normalizer":null,"pre_tokenizer":null,"post_processor":null,"decoder":null,"model":{"type":"WordLevel","vocab":{"<unk>":0},"unk_token":"<unk>"}}"#;

#[cfg(feature = "real-model")]
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(feature = "real-model")]
fn manifest_payload() -> Vec<u8> {
    format!(
        concat!(
            r#"{{"schema":"sema-model-bundle-v1","bundle":"runtime-test","version":1,"release_complete":false,"gaps":["embed","ocr","stt","tts","vision","vqa"],"artifacts":["#,
            r#"{{"id":"model","capability":"generate","config_key":"generate","backend":"candle-quantized-llama","serialization":"gguf","repository":"owner/model","revision":"{r}","filename":"model.gguf","target":"model.gguf","source":"https://huggingface.co/owner/model/resolve/{r}/model.gguf","size":{gs},"sha256":"{gh}","license":"Apache-2.0","license_source":"https://huggingface.co/owner/model/blob/{r}/README.md","provenance":"https://huggingface.co/owner/model/blob/{r}/model.gguf"}},"#,
            r#"{{"id":"tokenizer","capability":"generate","config_key":"tokenizer","backend":"candle-quantized-llama","serialization":"json","repository":"owner/tokenizer","revision":"{r}","filename":"tokenizer.json","target":"tokenizer.json","source":"https://huggingface.co/owner/tokenizer/resolve/{r}/tokenizer.json","size":{ts},"sha256":"{th}","license":"Apache-2.0","license_source":"https://huggingface.co/owner/tokenizer/blob/{r}/README.md","provenance":"https://huggingface.co/owner/tokenizer/blob/{r}/tokenizer.json"}}]}}"#
        ),
        r = REVISION,
        gs = GGUF.len(),
        gh = digest(GGUF),
        ts = TOKENIZER.len(),
        th = digest(TOKENIZER),
    )
    .into_bytes()
}

fn project(config: &str) -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    fs::create_dir(project.path().join("src")).unwrap();
    fs::write(
        project.path().join("src/main.sema"),
        "fs.write(\"executed.txt\", \"yes\")\ndef main() -> str !{}:\n    return \"ok\"\n",
    )
    .unwrap();
    fs::write(project.path().join("sema.toml"), config).unwrap();
    project
}

#[cfg(feature = "real-model")]
fn install_bundle(root: &Path) -> PathBuf {
    let payload = manifest_payload();
    let generation = format!("runtime-test-v1-{}", digest(&payload));
    let directory = root.join("models/bundles").join(generation);
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("model.gguf"), GGUF).unwrap();
    fs::write(directory.join("tokenizer.json"), TOKENIZER).unwrap();
    fs::write(directory.join("manifest.json"), payload).unwrap();
    directory
}

fn error(root: &Path) -> String {
    sema_runtime::run_project(root)
        .err()
        .expect("configuration must fail")
}

#[cfg(feature = "real-model")]
fn failure_journal(root: &Path, needle: &str) -> String {
    fs::read_dir(root.join(".sema/runs"))
        .unwrap()
        .flatten()
        .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
        .find(|journal| journal.contains(needle))
        .expect("failed model call must remain in its run journal")
}

#[cfg(feature = "real-model")]
#[test]
fn exact_bundle_is_deferred_until_authorized_native_selection() {
    let project = project("");
    let generation = install_bundle(project.path());
    let manifest = generation.join("manifest.json");
    let relative = manifest
        .strip_prefix(project.path())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    fs::write(
        project.path().join("sema.toml"),
        format!("[models]\nbundle = \"{relative}\"\n"),
    )
    .unwrap();
    assert_eq!(
        sema_runtime::run_project(project.path())
            .unwrap()
            .main_result
            .display(),
        "ok"
    );

    fs::write(generation.join("model.gguf"), b"corrupt").unwrap();
    assert_eq!(
        sema_runtime::run_project(project.path())
            .unwrap()
            .main_result
            .display(),
        "ok"
    );
    fs::write(generation.join("model.gguf"), GGUF).unwrap();

    fs::write(
        project.path().join("src/main.sema"),
        "@provides(\"generate\")\ndef custom(prompt: str, max_tokens: int) -> str !{}:\n    return \"provider\"\n\ndef main() -> str !{model.invoke}:\n    return generate(\"hello\", 4)\n",
    )
    .unwrap();
    assert_eq!(
        sema_runtime::run_project(project.path())
            .unwrap()
            .main_result
            .display(),
        "provider"
    );

    fs::write(
        project.path().join("src/main.sema"),
        "simulate def decide(text: str) -> str !{model.invoke, model.load} by local:\n    sem \"Return a short answer\"\n    budget tokens=4\n\ndef main() -> str !{model.invoke, model.load}:\n    return decide(\"hello\")\n",
    )
    .unwrap();
    let simulation = error(project.path());
    assert!(simulation.contains("ModelCorrupt"), "{simulation}");
    assert!(!simulation.contains("mock:"), "{simulation}");
    let journal = failure_journal(project.path(), "ModelCorrupt");
    let identity = digest(&manifest_payload());
    assert!(
        journal.contains(&format!("\"model_identity\":\"{identity}\"")),
        "{journal}"
    );
    assert!(
        journal.contains("\"backend\":\"candle-quantized-llama\""),
        "{journal}"
    );
    assert!(!journal.contains("\"model_identity\":\"builtin-mock\""));

    fs::remove_file(project.path().join("executed.txt")).unwrap();
    fs::write(generation.join("model.gguf"), b"GGUF\x02\0\0\0").unwrap();
    let failure = error(project.path());
    assert!(failure.starts_with("ModelIntegrityError:"), "{failure}");
    assert!(!project.path().join("executed.txt").exists());
}

#[cfg(not(feature = "real-model"))]
#[test]
fn portable_build_rejects_bundle_before_user_code() {
    let project = project("[models]\nbundle = \"models/bundles/missing/manifest.json\"\n");
    let failure = error(project.path());
    assert!(failure.starts_with("ModelUnavailable:"), "{failure}");
    assert!(!project.path().join("executed.txt").exists());
}

#[test]
fn bundle_and_legacy_paths_cannot_be_mixed() {
    let project = project(
        "[models]\nbundle = \"models/bundles/x/manifest.json\"\ngenerate = \"model.gguf\"\ntokenizer = \"tokenizer.json\"\n",
    );
    let failure = error(project.path());
    assert!(failure.starts_with("ModelConfigError:"), "{failure}");
    assert!(!project.path().join("executed.txt").exists());
}

#[test]
fn malformed_model_settings_are_config_errors_in_every_build() {
    for (name, config) in [
        ("numeric-bundle", "[models]\nbundle = 1\n"),
        ("numeric-legacy", "[models]\ngenerate = 1\ntokenizer = 2\n"),
        ("empty-bundle", "[models]\nbundle = \"\"\n"),
    ] {
        let project = project(config);
        let failure = error(project.path());
        assert!(
            failure.starts_with("ModelConfigError:"),
            "{name}: {failure}"
        );
        assert!(!project.path().join("executed.txt").exists());
    }
}
