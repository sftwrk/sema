//! Bounded finite signal/image transforms across both execution engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run_source(source: String, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-transforms")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn run(expression: &str, vm: bool) -> Result<String, String> {
    run_source(
        format!(
            "equation probe() -> any:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return probe()\n"
        ),
        vm,
    )
}

#[test]
fn spectral_and_geometric_transforms_cross_both_runtime_engines() {
    let expression = r#"(dft([1, 0, -1, 0]), FFT([1, 0, -1, 0]), IFFT(FFT([1, 2, 3, 4])), autocorrelation([1, 2, 3]), STFT([1, 2, 3, 4], 2, 1), hilbert_transform([1, 0, -1, 0]), wavelet([1, 1, -1, -1], 2), radon_transform([[1, 0], [0, 1]], [0, 1.5707963267948966]))"#;
    let tree = run(expression, false).unwrap();
    let vm = run(expression, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("Tensor[complex; 4]"), "{tree}");
    assert!(tree.contains("Tensor[complex; 5]"), "{tree}");
    assert!(tree.contains("Tensor[complex; 3, 2]"), "{tree}");
    assert!(tree.contains("Tensor[2, 3]"), "{tree}");
}

#[test]
fn transform_results_reenter_runtime_indexing() {
    let source = r#"equation spectral() -> any:
    return (fft([1, 0, -1, 0]), stft([1, 2, 3, 4], 2, 1))

def main() -> any !{}:
    values = spectral()
    spectrum = values[0]
    frames = values[1]
    return (spectrum[1], frames[0][1])
"#;
    let tree = run_source(source.into(), false).unwrap();
    let vm = run_source(source.into(), true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("complex(2"), "{tree}");
}

#[test]
fn transform_failures_are_typed_and_arity_preflighted() {
    for vm in [false, true] {
        for (expression, kind) in [
            ("fft(missing, extra)", "ShapeError:"),
            ("stft([1], missing)", "ShapeError:"),
            ("wavelet([1], missing, extra)", "ShapeError:"),
            ("radon_transform(missing)", "ShapeError:"),
            ("fft([])", "DomainError:"),
            ("dft([true])", "DTypeError:"),
            ("stft([1, 2], 3, 1)", "DomainError:"),
            ("wavelet([1, 2, 3], 1)", "ShapeError:"),
            ("radon_transform([[1]], [])", "DomainError:"),
        ] {
            let error = run(expression, vm).unwrap_err();
            assert!(error.starts_with(kind), "{expression}, vm={vm}: {error}");
            if expression.contains("missing") {
                assert!(!error.contains("Undefined"), "vm={vm}: {error}");
            }
        }
    }
}
