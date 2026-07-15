//! End-to-end coverage for the bounded dense tensor construction, transform,
//! contraction, device/dtype, and method surfaces across both runtime modes.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

const CORE_SOURCE: &str = r#"def main() -> any !{}:
    base = reshape(arange(6), [2, 3])
    check shape(zeros([2, 3])) == [2, 3]
    check all(ones([2, 3]) == full([2, 3], 1.0))
    check all(flatten(base) == arange(6))
    check shape(squeeze(zeros([1, 2, 1]))) == [2]
    check shape(unsqueeze(arange(3), 0)) == [1, 3]
    transposed = transpose_axes(base, [1, 0])
    check shape(transposed) == [3, 2]
    check all(transposed == tensor([[0.0, 3.0], [1.0, 4.0], [2.0, 5.0]]))
    broadcasted = broadcast_to(tensor([1.0, 2.0]), [2, 2])
    check all(broadcasted == tensor([[1.0, 2.0], [1.0, 2.0]]))
    arrays = broadcast_arrays(tensor([[1.0], [2.0]]), tensor([3.0, 4.0]))
    check len(arrays) == 2 and shape(arrays[0]) == [2, 2] and shape(arrays[1]) == [2, 2]
    joined = concatenate([base, base], axis=0)
    check shape(joined) == [4, 3]
    check shape(stack([base, base], axis=1)) == [2, 2, 3]
    parts = split(base, 3, axis=1)
    check len(parts) == 3 and shape(parts[0]) == [2, 1]
    check all(slice(base, 0, 3, step=2, axis=1) == tensor([[0.0, 2.0], [3.0, 5.0]]))
    check index(base, [1, 2]) == 5.0
    check all(gather(base, [2, 0], axis=1) == tensor([[2.0, 0.0], [5.0, 3.0]]))
    updates = tensor([[9.0], [8.0]])
    check all(scatter(base, [1], updates, axis=1) == tensor([[0.0, 9.0, 2.0], [3.0, 8.0, 5.0]]))
    product = einsum("ij,jk->ik", base, transpose_axes(base, [1, 0]))
    check all(product == tensor([[5.0, 14.0], [14.0, 50.0]]))
    check all(tensordot(base, transpose_axes(base, [1, 0]), axes=1) == product)
    check all(contiguous(base) == base)
    check device(base) == "cpu" and all(to_device(base, "auto") == base)
    check dtype(to_dtype(tensor([0.0, 2.0]), "bool")) == "bool"
    check all(to_dtype(tensor([0.0, 2.0]), "bool") == tensor([false, true]))
    check shape(base.sum(axis=0, keepdims=true)) == [1, 3]
    check shape(base.sum(axis=None, keepdims=true)) == [1, 1]
    check all(base.map(lambda value: value + 1.0) == base + 1.0)
    check base.mean() == 2.5
    check (base + 1.0).product() == 720.0
    check base.min() == 0.0 and base.max() == 5.0
    check base.argmin() == 0 and base.argmax() == 5
    check (base >= 0.0).all() and (base == 5.0).any()
    return [shape(base), dtype(base), device(base)]
"#;

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("tensor-core")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn expression(expression: &str, vm: bool) -> Result<String, String> {
    run(
        &format!("def main() -> any !{{}}:\n    return {expression}\n"),
        vm,
    )
}

#[test]
fn bounded_tensor_core_crosses_tree_and_vm() {
    for vm in [false, true] {
        assert_eq!(
            run(CORE_SOURCE, vm).unwrap(),
            "[[2, 3], \"f64\", \"cpu\"]",
            "vm={vm}",
        );
    }
}

#[test]
fn tensor_core_failures_are_typed_in_both_runtime_modes() {
    for vm in [false, true] {
        for (source, kind) in [
            ("reshape(arange(5), [2, 3])", "ShapeError:"),
            ("broadcast_to(tensor([1.0, 2.0]), [3])", "ShapeError:"),
            ("einsum(\"ij,jk\", eye(2), eye(2))", "ValueError:"),
            ("to_device(arange(3), \"cuda\")", "UnsupportedError:"),
            (
                "to_dtype(tensor([complex(1.0, 1.0)]), \"f64\")",
                "DTypeError:",
            ),
            ("map(lambda value: \"bad\", tensor([1.0]))", "DTypeError:"),
        ] {
            let error = expression(source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{source}, vm={vm}: {error}");
        }
    }
}
