//! Bounded dense-complex tensor gate: construction, pointwise kernels, VM parity,
//! typed failures, and pinned NumPy/PyTorch differential evidence.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

use sema_runtime::Value;

mod common;

/// The one resolver both pinned oracles share.
///
/// Only an operator-named interpreter is authorized; the NumPy preflight
/// names a broken install here instead of letting it surface as an
/// unattributed traceback from inside the oracle script.
fn oracle_python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy"])
}

const OPS: [&str; 12] = [
    "add", "sub", "mul", "div", "neg", "abs", "sqrt", "exp", "log", "sin", "cos", "tan",
];

fn run(source: &str, vm: bool) -> Result<Value, String> {
    let root = common::fixture_root("complex-tensor");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result)
}

fn expression(expr: &str, vm: bool) -> Result<Value, String> {
    run(
        &format!("import math\n\ndef main() -> any !{{}}:\n    return {expr}\n"),
        vm,
    )
}

fn complex_parts(value: &Value) -> (f64, f64) {
    let rendered = value.display();
    let inner = rendered
        .strip_prefix("complex(")
        .and_then(|value| value.strip_suffix(')'))
        .unwrap_or_else(|| panic!("expected complex, got {rendered}"));
    let (real, imag) = inner.split_once(", ").unwrap();
    (real.parse().unwrap(), imag.parse().unwrap())
}

fn tensor(value: &Value) -> (&[usize], &str, Vec<(f64, f64)>) {
    let Value::Tensor(tensor) = value else {
        panic!("expected Tensor, got {}", value.type_name())
    };
    let dtype = tensor.dtype().name();
    let values = tensor
        .flat_values()
        .iter()
        .map(|value| match value {
            Value::Float(value) => (*value, 0.0),
            value => complex_parts(value),
        })
        .collect();
    (&tensor.shape, dtype, values)
}

fn complex_result(value: &Value) -> (Vec<usize>, Vec<(f64, f64)>) {
    match value {
        Value::Tensor(_) => {
            let (shape, dtype, values) = tensor(value);
            assert_eq!(dtype, "complex");
            (shape.to_vec(), values)
        }
        _ => (Vec::new(), vec![complex_parts(value)]),
    }
}

fn close(actual: f64, expected: f64) {
    let scale = 1.0_f64.max(actual.abs()).max(expected.abs());
    assert!(
        (actual - expected).abs() <= 2e-12 * scale,
        "{actual} != {expected}"
    );
}

fn z(value: (f64, f64)) -> String {
    format!("complex({:?}, {:?})", value.0, value.1)
}

#[derive(Clone)]
struct Case {
    op: &'static str,
    a: [(f64, f64); 4],
    b: [(f64, f64); 4],
}

fn cases() -> Vec<Case> {
    let mut state = 0x5e6a_c071_2026_0711_u64;
    OPS.into_iter()
        .flat_map(|op| {
            (0..8).map(move |_| {
                let mut component = || {
                    state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                    let mut value = state;
                    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                    (value ^ (value >> 31)) as f64 / u64::MAX as f64 * 4.0 - 2.0
                };
                let mut values = || std::array::from_fn(|_| (component(), component()));
                let a = values();
                let mut b = values();
                if op == "div" {
                    for value in &mut b {
                        if value.0.abs() + value.1.abs() < 0.2 {
                            value.1 += 0.5;
                        }
                    }
                }
                Case { op, a, b }
            })
        })
        .collect()
}

fn sema_expression(case: &Case) -> String {
    let unary = format!(
        "tensor([[{}, {}], [{}, {}]], dtype=\"complex\")",
        z(case.a[0]),
        z(case.a[1]),
        z(case.a[2]),
        z(case.a[3])
    );
    if matches!(
        case.op,
        "neg" | "abs" | "sqrt" | "exp" | "log" | "sin" | "cos" | "tan"
    ) {
        return match case.op {
            "neg" => format!("-{unary}"),
            "abs" => format!("abs({unary})"),
            op => format!("math.{op}({unary})"),
        };
    }
    let left = format!(
        "tensor([[{}], [{}]], dtype=\"complex\")",
        z(case.a[0]),
        z(case.a[1])
    );
    let right = format!(
        "tensor([[{}, {}]], dtype=\"complex\")",
        z(case.b[0]),
        z(case.b[1])
    );
    let op = match case.op {
        "add" => "+",
        "sub" => "-",
        "mul" => "*",
        "div" => "/",
        _ => unreachable!(),
    };
    format!("{left} {op} {right}")
}

fn oracle(python: &OsStr, cases: &[Case]) -> Vec<(String, Vec<usize>, Vec<(f64, f64)>)> {
    const SCRIPT: &str = r#"
import numpy as np, torch, sys
assert np.__version__ == '2.4.6', np.__version__
assert torch.__version__.split('+', 1)[0] == '2.14.1', torch.__version__
print('VERSIONS|' + np.__version__ + '|' + torch.__version__)
for line in sys.stdin:
    fields = line.split()
    op, raw = fields[0], list(map(float, fields[1:]))
    a = [complex(raw[i], raw[i+1]) for i in range(0, 8, 2)]
    b = [complex(raw[i], raw[i+1]) for i in range(8, 16, 2)]
    if op in ('add','sub','mul','div'):
        na, nb = np.array(a[:2], np.complex128).reshape(2,1), np.array(b[:2], np.complex128).reshape(1,2)
        ta, tb = torch.tensor(a[:2], dtype=torch.complex128).reshape(2,1), torch.tensor(b[:2], dtype=torch.complex128).reshape(1,2)
        n = {'add': na+nb, 'sub': na-nb, 'mul': na*nb, 'div': na/nb}[op]
        t = {'add': ta+tb, 'sub': ta-tb, 'mul': ta*tb, 'div': ta/tb}[op]
    else:
        na, ta = np.array(a, np.complex128).reshape(2,2), torch.tensor(a, dtype=torch.complex128).reshape(2,2)
        n = {'neg': -na, 'abs': np.abs(na), 'sqrt': np.sqrt(na), 'exp': np.exp(na), 'log': np.log(na), 'sin': np.sin(na), 'cos': np.cos(na), 'tan': np.tan(na)}[op]
        t = {'neg': -ta, 'abs': torch.abs(ta), 'sqrt': torch.sqrt(ta), 'exp': torch.exp(ta), 'log': torch.log(ta), 'sin': torch.sin(ta), 'cos': torch.cos(ta), 'tan': torch.tan(ta)}[op]
    assert np.allclose(n, t.numpy(), rtol=2e-12, atol=2e-12)
    flat = np.asarray(n).ravel().tolist()
    print(('f64' if op == 'abs' else 'complex') + '|' + ','.join(map(str, n.shape)) + '|' + ';'.join(repr(float(x.real))+','+repr(float(x.imag)) for x in flat))
"#;
    let mut child = Command::new(python)
        .args(["-c", SCRIPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("cannot launch pinned tensor oracle {python:?}: {error}"));
    for case in cases {
        let fields = case
            .a
            .iter()
            .chain(&case.b)
            .flat_map(|value| [value.0, value.1]);
        writeln!(
            child.stdin.as_mut().unwrap(),
            "{} {}",
            case.op,
            fields
                .map(|value| format!("{value:?}"))
                .collect::<Vec<_>>()
                .join(" ")
        )
        .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "tensor oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut lines = stdout.lines();
    let versions = lines.next().unwrap().split('|').collect::<Vec<_>>();
    assert_eq!(versions[..2], ["VERSIONS", "2.4.6"]);
    assert_eq!(versions[2].split('+').next(), Some("2.14.1"));
    lines
        .map(|line| {
            let mut fields = line.split('|');
            let dtype = fields.next().unwrap().to_string();
            let shape = fields
                .next()
                .unwrap()
                .split(',')
                .map(|value| value.parse().unwrap())
                .collect();
            let values = fields
                .next()
                .unwrap()
                .split(';')
                .map(|value| {
                    let (real, imag) = value.split_once(',').unwrap();
                    (real.parse().unwrap(), imag.parse().unwrap())
                })
                .collect();
            (dtype, shape, values)
        })
        .collect()
}

#[test]
fn complex_tensor_kernels_match_pinned_numpy_and_pytorch_in_tree_and_vm() {
    let cases = cases();
    let expressions = cases
        .iter()
        .map(sema_expression)
        .collect::<Vec<_>>()
        .join(",\n        ");
    let source = format!(
        "import math\n\ndef main() -> any !{{}}:\n    return [\n        {expressions}\n    ]\n"
    );
    let Value::List(tree) = run(&source, false).unwrap() else {
        panic!("expected list")
    };
    let Value::List(vm) = run(&source, true).unwrap() else {
        panic!("expected list")
    };
    let (tree, vm) = (tree.borrow(), vm.borrow());
    assert_eq!(tree.len(), 96);
    let Some(python) = oracle_python() else {
        assert!(
            !common::require_parity(),
            "{}",
            common::unconfigured_cause(None)
        );
        return;
    };
    let expected = oracle(&python, &cases);
    for (index, ((tree, vm), (expected_dtype, expected_shape, expected_values))) in
        tree.iter().zip(vm.iter()).zip(expected).enumerate()
    {
        assert!(tree.eq_val(vm), "case {index} tree/VM drift");
        let (shape, dtype, values) = tensor(tree);
        assert_eq!(shape, expected_shape);
        assert_eq!(dtype, expected_dtype);
        for (actual, expected) in values.into_iter().zip(expected_values) {
            close(actual.0, expected.0);
            close(actual.1, expected.1);
        }
    }
}

fn reduction_oracle(
    python: &OsStr,
    matrices: &[[(f64, f64); 4]],
) -> Vec<(Vec<usize>, Vec<(f64, f64)>)> {
    const SCRIPT: &str = r#"
import numpy as np, torch, sys
assert np.__version__ == '2.4.6', np.__version__
assert torch.__version__.split('+', 1)[0] == '2.14.1', torch.__version__
print('VERSIONS|' + np.__version__ + '|' + torch.__version__)
for line in sys.stdin:
    raw = list(map(float, line.split()))
    values = [complex(raw[i], raw[i+1]) for i in range(0, 8, 2)]
    n = np.array(values, np.complex128).reshape(2, 2)
    t = torch.tensor(values, dtype=torch.complex128).reshape(2, 2)
    for op in ('sum', 'mean', 'prod'):
        for axis in (None, 0, -1):
            for keepdims in (False, True):
                no = getattr(np, op)(n, axis=axis, keepdims=keepdims)
                if axis is None:
                    flat = t.reshape(-1)
                    to = getattr(torch, op)(flat)
                    if keepdims:
                        to = to.reshape((1,) * t.ndim)
                else:
                    to = getattr(torch, op)(t, dim=axis, keepdim=keepdims)
                assert np.allclose(no, to.numpy(), rtol=2e-12, atol=2e-12)
                flat = np.asarray(no).ravel().tolist()
                print(','.join(map(str, np.shape(no))) + '|' + ';'.join(repr(float(x.real))+','+repr(float(x.imag)) for x in flat))
mask = np.array([[True], [False]])
ntrue = np.array([1+2j, -3+0.5j], np.complex128).reshape(1, 2)
nfalse = np.array(0.25-0.75j, np.complex128)
nout = np.where(mask, ntrue, nfalse)
tout = torch.where(torch.tensor(mask), torch.tensor(ntrue), torch.tensor(nfalse))
assert np.array_equal(nout, tout.numpy())
print(','.join(map(str, nout.shape)) + '|' + ';'.join(repr(float(x.real))+','+repr(float(x.imag)) for x in nout.ravel().tolist()))
"#;
    let mut child = Command::new(python)
        .args(["-c", SCRIPT])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| {
            panic!("cannot launch pinned reduction oracle {python:?}: {error}")
        });
    for matrix in matrices {
        writeln!(
            child.stdin.as_mut().unwrap(),
            "{}",
            matrix
                .iter()
                .flat_map(|value| [value.0, value.1])
                .map(|value| format!("{value:?}"))
                .collect::<Vec<_>>()
                .join(" ")
        )
        .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "reduction oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut lines = stdout.lines();
    let versions = lines.next().unwrap().split('|').collect::<Vec<_>>();
    assert_eq!(versions[..2], ["VERSIONS", "2.4.6"]);
    assert_eq!(versions[2].split('+').next(), Some("2.14.1"));
    lines
        .map(|line| {
            let (shape, values) = line.split_once('|').unwrap();
            let shape = if shape.is_empty() {
                Vec::new()
            } else {
                shape
                    .split(',')
                    .map(|value| value.parse().unwrap())
                    .collect()
            };
            let values = values
                .split(';')
                .map(|value| {
                    let (real, imag) = value.split_once(',').unwrap();
                    (real.parse().unwrap(), imag.parse().unwrap())
                })
                .collect();
            (shape, values)
        })
        .collect()
}

#[test]
fn complex_reductions_and_where_match_pinned_numpy_and_pytorch_in_tree_and_vm() {
    let matrices = cases()
        .into_iter()
        .take(8)
        .map(|case| case.a)
        .collect::<Vec<_>>();
    let mut expressions = Vec::new();
    for matrix in &matrices {
        let value = format!(
            "tensor([[{}, {}], [{}, {}]], dtype=\"complex\")",
            z(matrix[0]),
            z(matrix[1]),
            z(matrix[2]),
            z(matrix[3])
        );
        for op in ["sum", "mean", "prod"] {
            for axis in ["", ", axis=0", ", axis=-1"] {
                for keepdims in ["false", "true"] {
                    expressions.push(format!("{op}({value}{axis}, keepdims={keepdims})"));
                }
            }
        }
    }
    expressions.push("where(tensor([[true], [false]], dtype=\"bool\"), tensor([[complex(1, 2), complex(-3, 0.5)]], dtype=\"complex\"), complex(0.25, -0.75))".into());
    assert_eq!(expressions.len(), 145);
    let Some(python) = oracle_python() else {
        assert!(
            !common::require_parity(),
            "{}",
            common::unconfigured_cause(None)
        );
        return;
    };
    let expected = reduction_oracle(&python, &matrices);
    assert_eq!(expected.len(), expressions.len());
    let source = format!(
        "def main() -> any !{{}}:\n    return [\n        {}\n    ]\n",
        expressions.join(",\n        ")
    );
    let Value::List(tree) = run(&source, false).unwrap() else {
        panic!("expected list")
    };
    let Value::List(vm) = run(&source, true).unwrap() else {
        panic!("expected list")
    };
    for (index, ((tree, vm), (expected_shape, expected_values))) in tree
        .borrow()
        .iter()
        .zip(vm.borrow().iter())
        .zip(expected)
        .enumerate()
    {
        assert!(tree.eq_val(vm), "case {index} tree/VM drift");
        let (actual_shape, actual_values) = complex_result(tree);
        assert_eq!(actual_shape, expected_shape, "case {index} shape drift");
        for (actual, expected) in actual_values.into_iter().zip(expected_values) {
            close(actual.0, expected.0);
            close(actual.1, expected.1);
        }
    }
}

#[test]
fn construction_promotion_and_failures_have_explicit_contracts() {
    for vm in [false, true] {
        let value = expression("(dtype(tensor([], dtype=\"complex\")), shape(tensor([], dtype=\"complex\")), dtype(tensor([complex(1, 2)]) + tensor([3.0])), tensor([complex(1, 2)]) + 3.0)", vm).unwrap();
        assert_eq!(
            value.display(),
            "(\"complex\", [0], \"complex\", Tensor[complex; 1]([complex(4, 2)]))"
        );
        for (expr, kind) in [
            ("tensor([complex(1, 2), 3.0])", "DTypeError"),
            ("tensor([complex(1, 2)], dtype=\"f64\")", "DTypeError"),
            ("tensor([complex(1, 2)]) / complex(0, 0)", "DivisionByZero"),
            ("tensor([complex(1, 2)]) // 2", "DTypeError"),
            ("tensor([complex(1, 2)]) ** 2", "DTypeError"),
            ("min(tensor([complex(1, 2)]))", "DTypeError"),
            ("mean(tensor([], dtype=\"complex\"))", "DomainError"),
            ("sum(tensor([complex(1, 2)]), axis=1)", "ShapeError"),
            (
                "where(tensor([true]), tensor([complex(1, 2)]), tensor([2.0]))",
                "DTypeError",
            ),
            (
                "sum(tensor([complex(1e308, 1e308), complex(1e308, 1e308)]))",
                "OverflowError",
            ),
            (
                "prod(tensor([complex(1e308, 1e308), complex(1e308, 1e308)]))",
                "OverflowError",
            ),
            ("math.floor(tensor([complex(1, 2)]))", "DTypeError"),
        ] {
            let error = expression(expr, vm).unwrap_err();
            assert!(error.contains(kind), "vm={vm}, expr={expr}: {error}");
        }
        assert_eq!(
            expression("(sum(tensor([], dtype=\"complex\")), prod(tensor([], dtype=\"complex\")), shape(sum(tensor([[complex(1, 2)]], dtype=\"complex\"), axis=-1, keepdims=true)))", vm).unwrap().display(),
            "(complex(0.0, 0.0), complex(1.0, 0.0), [1, 1])"
        );
    }
}

#[test]
fn first_axis_indexing_preserves_zero_tails_and_bounds_copy_work_in_both_engines() {
    let source = "def main() -> any !{}:\n    real = zeros([2, 0])\n    flags = zeros([2, 0, 3]) == 0.0\n    values = zeros([2, 0, 3]) + complex(0, 0)\n    return (real[1], flags[0], values[-1])\n";
    let expected = "(Tensor[0]([]), Tensor[bool; 0, 3]([]), Tensor[complex; 0, 3]([]))";
    for vm in [false, true] {
        assert_eq!(run(source, vm).unwrap().display(), expected, "vm={vm}");
        for source_expression in [
            "zeros([2, 100001])[0]",
            "(zeros([2, 100001]) == 0.0)[0]",
            "(zeros([2, 100001]) + complex(0, 0))[0]",
        ] {
            let error = expression(source_expression, vm).unwrap_err();
            assert!(
                error.starts_with("ResourceLimit:"),
                "{source_expression}, vm={vm}: {error}"
            );
            assert!(
                error.contains("100001"),
                "{source_expression}, vm={vm}: {error}"
            );
        }
    }
}
