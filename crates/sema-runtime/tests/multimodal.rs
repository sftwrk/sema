//! Multimodal messages (§5.49): image/audio/attachment parts compose into a
//! debuggable text Prompt; file parts are read inline; image/audio parts resolve
//! through the caption/transcribe seams (here via @provides), never fabricated.

use std::fs;
use std::path::PathBuf;

#[test]
fn compose_resolves_parts_to_prompt() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mm");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("notes.txt"), "file body here").unwrap();
    fs::write(root.join("a.png"), b"input").unwrap();
    fs::write(root.join("b.wav"), b"input").unwrap();
    fs::write(
        root.join("src/main.sema"),
        "@provides(\"caption\")\ndef cap(path: str) -> str !{}:\n    return \"a test image\"\n\n@provides(\"transcribe\")\ndef tr(path: str) -> str !{}:\n    return \"a test transcript\"\n\ndef main() -> str !{model.invoke, fs.read}:\n    msgs = [\n        message(\"system\", [\"sys prompt\"]),\n        message(\"user\", [\"look:\", image(\"a.png\"), audio(\"b.wav\"), attachment(\"notes.txt\")]),\n    ]\n    p = compose(msgs)\n    return p.text\n",
    )
    .unwrap();
    let out = sema_runtime::run_project(&root)
        .unwrap()
        .main_result
        .display();
    assert!(out.contains("[system] sys prompt"), "{out}");
    assert!(out.contains("[user] look:"), "{out}");
    // Image/audio resolve via @provides caption/transcribe seams (never fabricated).
    assert!(out.contains("[image description] a test image"), "{out}");
    assert!(
        out.contains("[audio transcript] a test transcript"),
        "{out}"
    );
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
