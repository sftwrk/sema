//! Streaming STT (§5.25): `transcribe_stream` is a builtin returning per-window
//! segments. Without a configured model it errors gracefully (SttError), never
//! crashes — the happy path (real Whisper, multi-window) is verified on-device.

use std::fs;
use std::path::PathBuf;

#[test]
fn transcribe_stream_errors_gracefully_without_model() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sttstream");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("nope.wav"), b"input").unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> list[str] !{model.invoke, fs.read}:\n    return transcribe_stream(\"nope.wav\")\n",
    )
    .unwrap();
    let err = sema_runtime::run_project(&root)
        .map(|o| o.main_result.display())
        .unwrap_err();
    assert!(err.contains("SttError"), "{err}");
}
