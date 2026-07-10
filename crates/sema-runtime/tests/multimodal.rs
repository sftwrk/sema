//! Multimodal messages (§5.49): image/audio/attachment parts compose into a
//! debuggable text Prompt; file parts are read inline; unresolved modalities
//! become labelled placeholders (no models needed for the test).

use std::fs;
use std::path::PathBuf;

#[test]
fn compose_resolves_parts_to_prompt() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mm");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("notes.txt"), "file body here").unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{model.invoke, fs.read}:\n    msgs = [\n        message(\"system\", [\"sys prompt\"]),\n        message(\"user\", [\"look:\", image(\"a.png\"), audio(\"b.wav\"), attachment(\"notes.txt\")]),\n    ]\n    p = compose(msgs)\n    return p.text\n",
    )
    .unwrap();
    let out = sema_runtime::run_project(&root)
        .unwrap()
        .main_result
        .display();
    assert!(out.contains("[system] sys prompt"), "{out}");
    assert!(out.contains("[user] look:"), "{out}");
    // Image/audio become labelled placeholders (no models configured).
    assert!(out.contains("image: a.png"), "{out}");
    assert!(out.contains("audio: b.wav"), "{out}");
    // File is read inline.
    assert!(out.contains("file body here"), "{out}");
}

#[test]
fn content_builders_are_typed() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mm_content");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{}:\n    c = image(\"x.png\")\n    return c.kind + \":\" + c.src\n",
    )
    .unwrap();
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "image:x.png"
    );
}
