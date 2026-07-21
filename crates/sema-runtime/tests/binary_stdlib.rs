use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(source: &str) -> Result<String, String> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("binary-stdlib-{:x}", hasher.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project(&root).map(|output| output.main_result.display())
}

#[test]
fn digest_verified_binary_arrays_decode() {
    let source = r#"
from std.binary import decode_bytes, decode_f32_le, decode_u16_le


def main() -> str !{}:
    bytes_ = decode_bytes("AAECA/8=", "ff5d8507b6a72bee2debce2c0054798deaccdc5d8a1b945b6280ce8aa9cba52e", 5)
    u16s = decode_u16_le("AQAAAf//", "0824342f8155317e03eeb663feaa843da53b0f58582e92c2a4b878def41f17b4", 3)
    f32s = decode_f32_le("AADAPwAAEMAAAAAA", "0c02fba61230ebb10beadbb2cb18348e0387fdcdf0f6eee5386e2f5f95de8d33", 3)
    return str(bytes_) + "/" + str(u16s) + "/" + str(f32s)
"#;
    assert_eq!(
        run(source).unwrap(),
        "[0, 1, 2, 3, 255]/[1, 256, 65535]/[1.5, -2.25, 0.0]"
    );
}

#[test]
fn binary_decode_fails_closed_on_digest_or_size() {
    let digest_error = run(
        r#"
from std.binary import decode_bytes


def main() -> list[int] !{}:
    return decode_bytes("AAECA/8=", "0000000000000000000000000000000000000000000000000000000000000000", 5)
"#,
    )
    .unwrap_err();
    assert!(digest_error.contains("BinaryDecodeError"), "{digest_error}");
    assert!(digest_error.contains("SHA-256 differs"), "{digest_error}");

    let size_error = run(
        r#"
from std.binary import decode_bytes


def main() -> list[int] !{}:
    return decode_bytes("AAECA/8=", "ff5d8507b6a72bee2debce2c0054798deaccdc5d8a1b945b6280ce8aa9cba52e", 4)
"#,
    )
    .unwrap_err();
    assert!(size_error.contains("BinaryDecodeError"), "{size_error}");
    assert!(size_error.contains("operation limit"), "{size_error}");
}
