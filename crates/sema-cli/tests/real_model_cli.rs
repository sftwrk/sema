#![cfg(feature = "real-model")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn temp_dir(name: &str) -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("real-model-cli")
        .join(format!("{name}-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn infer(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sema"))
        .arg("infer")
        .args(args)
        .output()
        .unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn infer_reports_typed_missing_and_corrupt_artifacts() {
    let root = temp_dir("artifacts");
    let gguf = root.join("model.gguf");
    let tokenizer = root.join("tokenizer.json");
    let output = infer(&[
        "--gguf",
        gguf.to_str().unwrap(),
        "--tokenizer",
        tokenizer.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("ModelNotFound:"),
        "{}",
        stderr(&output)
    );

    fs::write(&gguf, b"not-gguf").unwrap();
    fs::write(&tokenizer, b"{}").unwrap();
    let output = infer(&[
        "--gguf",
        gguf.to_str().unwrap(),
        "--tokenizer",
        tokenizer.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("ModelCorrupt:"),
        "{}",
        stderr(&output)
    );

    fs::write(&gguf, b"GGUF\x03\0\0\0").unwrap();
    fs::write(&tokenizer, b"{}").unwrap();
    let output = infer(&[
        "--gguf",
        gguf.to_str().unwrap(),
        "--tokenizer",
        tokenizer.to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("ModelCorrupt: tokenizer"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn infer_rejects_invalid_and_unbounded_sampling_options_before_loading() {
    for (flag, value, expected) in [
        ("--max", "65537", "ModelResourceError:"),
        ("--max", "many", "ModelArgumentError:"),
        ("--temp", "NaN", "ModelArgumentError:"),
        ("--seed", "-1", "ModelArgumentError:"),
    ] {
        let output = infer(&[
            "--gguf",
            "unused.gguf",
            "--tokenizer",
            "unused.json",
            flag,
            value,
        ]);
        assert!(!output.status.success(), "{flag}={value}");
        assert!(stderr(&output).contains(expected), "{}", stderr(&output));
    }
}

#[test]
fn infer_rejects_dangling_unknown_and_duplicate_string_options() {
    for args in [
        vec!["--gguf", "model.gguf", "--tokenizer"],
        vec![
            "--gguf",
            "model.gguf",
            "--tokenizer",
            "tok.json",
            "--prompt",
        ],
        vec!["--gguf", "a", "--gguf", "b", "--tokenizer", "tok.json"],
        vec![
            "--gguf",
            "model.gguf",
            "--tokenizer",
            "tok.json",
            "--other",
            "x",
        ],
    ] {
        let output = infer(&args);
        assert!(!output.status.success());
        assert!(
            stderr(&output).contains("ModelArgumentError:"),
            "{}",
            stderr(&output)
        );
    }
}
