use std::fs;
use std::path::PathBuf;

#[test]
fn config_sources_reject_typed_maps_recursively() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("config-typed-map");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "config Settings:\n    source json \"settings.json\"\n\ncontainer App:\n    config Settings\n\ndef main() -> any !{fs.read}:\n    with App:\n        cfg = inject Settings\n        return cfg\n",
    )
    .unwrap();
    fs::write(
        root.join("settings.json"),
        r#"{"ordinary":{"$sema.codec":2,"$sema.type":"map","$sema.value":[[["int",1],"value"]]}}"#,
    )
    .unwrap();
    let error = match sema_runtime::run_project(&root) {
        Ok(_) => panic!("typed config map unexpectedly loaded"),
        Err(error) => error,
    };
    assert!(error.contains("ConfigError"), "{error}");
    assert!(error.contains("string-keyed"), "{error}");
}
