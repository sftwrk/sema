//! End-to-end coverage for explicit scientific domain constructors,
//! conversions, and predicates in tree-walker and bytecode-VM modes.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

const DOMAIN_SOURCE: &str = r#"import math

equation symbolic_probe() -> any:
    return x + 1

def main() -> bool !{}:
    algebraic_value = Algebraic([-2, 0, 1], 1, 2)
    dense = DenseTensor([[1.0, 2.0]])
    sparse_value = SparseTensor(2, 2, [0, 1], [0, 1], [1.0, 2.0])
    return all([
        machine_int(QQ(4, 2)) == 2,
        to_machine_int(3.0) == 3,
        ZZ("12345678901234567890") == BigInt("12345678901234567890"),
        to_ZZ(QQ(9, 1)) == 9,
        to_QQ(0.5) == QQ(1, 2),
        Real(QQ(1, 2)) == 0.5 and to_real(2) == 2.0,
        Complex(1.0, 2.0) == to_complex(1.0, 2.0),
        Interval(-1.0, 1.0) == to_interval(-1.0, 1.0),
        Quaternion(1.0) == to_quaternion(1.0),
        to_modular(10, 7) == Modular(3, 7),
        Decimal("1.25") == to_decimal("1.25"),
        all(to_dense_tensor([[1.0, 2.0]]) == dense),
        to_sparse_tensor(sparse_value) == sparse_value,
        to_sparse_tensor(1, 1, [0], [0], [3.0]) == sparse(1, 1, [0], [0], [3.0]),
        domain_of(1) == "machine_int",
        domain_of(ZZ("9223372036854775808")) == "ZZ",
        domain_of(QQ(1, 3)) == "QQ",
        domain_of(decimal("1.0")) == "decimal",
        domain_of(dense) == "dense_tensor",
        domain_of(sparse_value) == "sparse_tensor",
        is_integer(QQ(4, 2)) and not is_integer(QQ(3, 2)),
        is_integer(decimal("2.0")) and not is_integer(algebraic_value),
        is_rational(0.5) and not is_rational(algebraic_value),
        is_decimal(decimal("1.0")) and is_algebraic(algebraic_value),
        is_real(complex(2.0, 0.0)) and not is_real(complex(2.0, 1.0)),
        is_complex(complex(2.0, 1.0)) and is_finite(dense),
        is_nan(math.nan) and is_infinite(math.inf),
        is_exact(QQ(1, 3)) and is_exact(interval(1.0)),
        is_symbolic(symbolic_probe) and is_tensor(dense) and is_tensor(sparse_value),
        is_quantity(Quantity(1.0, "m")) and is_quantity(to_quantity(1.0, "m")),
    ])
"#;

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("domain-operations")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn expression(expression: &str, vm: bool) -> Result<String, String> {
    run(
        &format!("import math\n\ndef main() -> any !{{}}:\n    return {expression}\n"),
        vm,
    )
}

#[test]
fn explicit_domain_operations_cross_tree_and_vm() {
    for vm in [false, true] {
        assert_eq!(run(DOMAIN_SOURCE, vm).unwrap(), "true", "vm={vm}");
    }
}

#[test]
fn domain_conversions_reject_loss_and_invalid_shapes() {
    for vm in [false, true] {
        for (source, kind) in [
            ("machine_int(QQ(3, 2))", "ValueError:"),
            ("to_ZZ(1.5)", "ValueError:"),
            ("to_machine_int(9223372036854775808)", "OverflowError:"),
            ("to_complex()", "TypeError:"),
            ("to_quaternion()", "TypeError:"),
            ("to_sparse_tensor([1.0])", "TypeError:"),
            ("domain_of()", "TypeError:"),
            ("is_integer()", "TypeError:"),
            ("to_real(math.inf)", "ValueError:"),
        ] {
            let error = expression(source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{source}, vm={vm}: {error}");
        }
    }
}
