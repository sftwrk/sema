//! `sema doc` emits reflected native-module signatures (release contract §W3):
//! the registry-driven pages must appear beside the project's own module docs
//! and carry the rendered signatures the checker/LSP agree on.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn project() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "sema-doc-native-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "\"\"\"Fixture module.\"\"\"\n\nimport math\n\ndef main() -> any !{}:\n    return math.sqrt(2.0)\n",
    )
    .unwrap();
    root
}

#[test]
fn doc_emits_native_registry_pages() {
    let root = project();
    let out = root.join("docs/api");
    let status = Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("doc")
        .arg(&root)
        .status()
        .unwrap();
    assert!(status.success(), "sema doc failed: {status}");

    let math = fs::read_to_string(out.join("native-math.md")).unwrap();
    for expected in [
        "### `math.atan2(y, x) -> float | Tensor`",
        "### `math.log(x, base?) -> float | Tensor`",
        "### `math.gcd(values...) -> int`",
        "### `math.pi: float`",
        "- domain: x >= 0",
        "- example: `math.factorial(12)`",
    ] {
        assert!(math.contains(expected), "native-math.md missing {expected:?}");
    }

    let builtins = fs::read_to_string(out.join("native-builtins.md")).unwrap();
    for expected in [
        "### `QQ(value, denominator?) -> rational`",
        "### `embed(text) -> Tensor`",
        "- effects: `model.embed`",
        "### `shape(value) -> list[int]`",
    ] {
        assert!(
            builtins.contains(expected),
            "native-builtins.md missing {expected:?}"
        );
    }

    let equation = fs::read_to_string(out.join("native-equation.md")).unwrap();
    for expected in [
        "### `jacobian(target) -> Matrix`",
        "### `hessian(target) -> Matrix`",
        "equation:` blocks",
    ] {
        assert!(
            equation.contains(expected),
            "native-equation.md missing {expected:?}"
        );
    }

    // The index links the native pages beside the project's own modules.
    let index = fs::read_to_string(out.join("index.md")).unwrap();
    assert!(index.contains("(main.md)"), "index missing project module");
    assert!(
        index.contains("## Native modules") && index.contains("(native-math.md)"),
        "index missing native section: {index}"
    );

    let _ = fs::remove_dir_all(&root);
}
