//! Native OCR builtin (§5.43): without a configured [models] ocr model it errors
//! gracefully (OcrError), never crashes. The happy path (real candle TrOCR) is
//! verified on-device.

use std::fs;
use std::path::PathBuf;

#[test]
fn ocr_errors_gracefully_without_model() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ocrnative");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("x.png"), b"input").unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{fs.read, model.invoke}:\n    return ocr(\"x.png\")\n",
    )
    .unwrap();
    let err = sema_runtime::run_project(&root)
        .map(|o| o.main_result.display())
        .unwrap_err();
    assert!(err.contains("OcrError"), "{err}");
}
