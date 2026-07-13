//! Public exact-rational (`QQ`) semantics and Python `fractions.Fraction` parity.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::process::Command;

fn project(name: &str, source: &str, files: &[(&str, &str)]) -> PathBuf {
    let mut hash = DefaultHasher::new();
    (name, source, files).hash(&mut hash);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("rational-parity")
        .join(format!("{name}-{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    root
}

fn run_source(source: &str, vm: bool) -> Result<String, String> {
    let root = project("source", source, &[]);
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn eval(expression: &str, vm: bool) -> Result<String, String> {
    run_source(
        &format!("def main() -> any !{{}}:\n    return {expression}\n"),
        vm,
    )
}

fn tool_present(binary: &str) -> bool {
    Command::new(binary)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn constructors_canonicalize_but_preserve_the_rational_domain() {
    for vm in [false, true] {
        assert_eq!(
            eval(
                "(QQ(2, 4), Rational(1, -2), rational(-1, -2), QQ(7), QQ(QQ(3, 5)), QQ(7, 1).numerator, QQ(7, 1).denominator)",
                vm,
            )
            .unwrap(),
            "(1/2, -1/2, 1/2, 7/1, 3/5, 7, 1)"
        );
        assert_eq!(eval("QQ(7, 1) is rational", vm).unwrap(), "true");
    }
}

#[test]
fn rational_annotations_widen_integers_and_reject_implicit_floats() {
    let accepted = "def identity(value: QQ) -> QQ !{}:\n    ensure result is rational\n    return value\n\ndef main() -> any !{}:\n    value = identity(2)\n    return (value, value is rational)\n";
    let bad_argument = "def identity(value: QQ) -> QQ !{}:\n    return value\n\ndef main() -> any !{}:\n    return identity(0.5)\n";
    let bad_return =
        "def wrong() -> QQ !{}:\n    return 0.5\n\ndef main() -> any !{}:\n    return wrong()\n";
    let bad_calls = [
        (
            "def identity(value: QQ) -> QQ !{}:\n    return value\n\ndef main() -> any !{}:\n    return identity(QQ(1, 2), 0.5)\n",
            "takes at most 1 positional",
        ),
        (
            "def identity(value: QQ) -> QQ !{}:\n    return value\n\ndef main() -> any !{}:\n    return identity(QQ(1, 2), value=QQ(1, 3))\n",
            "multiple values for argument 'value'",
        ),
        (
            "def identity(value: QQ) -> QQ !{}:\n    return value\n\ndef main() -> any !{}:\n    return identity(QQ(1, 2), typo=0.5)\n",
            "unexpected keyword argument 'typo'",
        ),
    ];
    for vm in [false, true] {
        assert_eq!(run_source(accepted, vm).unwrap(), "(2/1, true)");
        let error = run_source(bad_argument, vm).unwrap_err();
        assert!(error.contains("TypeError"), "vm={vm}: {error}");
        assert!(error.contains("requires rational"), "vm={vm}: {error}");
        let error = run_source(bad_return, vm).unwrap_err();
        assert!(error.contains("TypeError"), "vm={vm}: {error}");
        assert!(error.contains("return type rational"), "vm={vm}: {error}");
        for (source, expected) in bad_calls {
            let error = run_source(source, vm).unwrap_err();
            assert!(error.contains("TypeError"), "vm={vm}: {error}");
            assert!(error.contains(expected), "vm={vm}: {error}");
        }
    }
}

#[test]
fn decorators_cannot_bypass_public_rational_signatures() {
    let widened = "def short(fn, args) -> any !{}:\n    return 1\n\n@short\ndef value() -> QQ !{}:\n    return QQ(2, 3)\n\ndef main() -> any !{}:\n    return value()\n";
    let bad_return = "def short(fn, args) -> any !{}:\n    return 0.5\n\n@short\ndef value() -> QQ !{}:\n    return QQ(2, 3)\n\ndef main() -> any !{}:\n    return value()\n";
    let bad_argument = "def forward(fn, args) -> any !{}:\n    return call(fn, args)\n\n@forward\ndef identity(value: QQ) -> QQ !{}:\n    return value\n\ndef main() -> any !{}:\n    return identity(0.5)\n";
    let bad_keyword = "def forward(fn, args) -> any !{}:\n    return call(fn, args)\n\n@forward\ndef identity(value: QQ) -> QQ !{}:\n    return value\n\ndef main() -> any !{}:\n    return identity(typo=QQ(1, 2))\n";
    for vm in [false, true] {
        assert_eq!(run_source(widened, vm).unwrap(), "1/1");
        for invalid in [bad_return, bad_argument, bad_keyword] {
            let error = run_source(invalid, vm).unwrap_err();
            assert!(error.contains("TypeError"), "vm={vm}: {error}");
        }
    }
}

#[test]
fn reductions_and_tensor_shapes_never_drop_or_truncate_exact_values() {
    let expression = "huge = QQ(2 ** 2000, 1)\n    return (sum([QQ(1, 2)], QQ(1, 2)), sum([QQ(1, 2)], start=QQ(1, 2)), mean([huge]) == huge, mean([huge, 1]) == (huge + 1) / 2, max_abs(-huge) == huge, clamp(huge, QQ(1, 2), QQ(3, 2)), shape(zeros([QQ(2, 1), 3])), max_abs(tensor([-3.0, 2.0])), sum(clamp(tensor([-2.0, 0.5, 3.0]), -1.0, 1.0)) == 0.5)";
    let source = format!("def main() -> any !{{}}:\n    {expression}\n");
    let failures = [
        ("sum(QQ(1, 2))", "TypeError"),
        ("sum([QQ(1, 2)], 1, 2)", "TypeError"),
        ("mean([])", "DomainError"),
        ("zeros([QQ(3, 2)])", "ShapeError"),
        ("zeros([QQ(2 ** 2000, 1)])", "ResourceLimit"),
        ("zeros([1001, 1000])", "ResourceLimit"),
        ("eye(QQ(2 ** 2000, 1))", "ResourceLimit"),
        ("eye(1001)", "ResourceLimit"),
        ("arange(QQ(3, 2))", "TypeError"),
        ("arange(QQ(2 ** 2000, 1))", "ResourceLimit"),
        ("shape(zeros([2]), QQ(1, 2))", "TypeError"),
        ("tensor([1, 2], bogus=QQ(1, 2))", "TypeError"),
        ("tensor([1, [2]])", "ShapeError"),
        ("tensor([10 ** 400])", "OverflowError"),
        (
            "matmul(zeros([2, 1]), zeros([1, 2]), QQ(1, 2))",
            "TypeError",
        ),
        ("dot(zeros([2]), zeros([2]), QQ(1, 2))", "TypeError"),
        ("dot(eye(2), eye(2))", "ShapeError"),
        ("dot(zeros([2, 2]), zeros([4]))", "ShapeError"),
        ("tensor([1.0, 2.0]) + tensor([2.0, 3.0, 4.0])", "ShapeError"),
        (
            "tensor([1.0, 2.0]) / tensor([[0.0, 1.0, 2.0]])",
            "ShapeError",
        ),
        ("tensor([1e308]) * tensor([1e308])", "OverflowError"),
        ("zeros([1000, 1]) + zeros([1, 1001])", "ResourceLimit"),
        ("sum(zeros([2, 3]), axis=2)", "ShapeError"),
        ("mean(zeros([2, 0]), axis=1)", "DomainError"),
        ("min(zeros([2, 0]), axis=1)", "DomainError"),
        ("max(zeros([2, 0]), axis=1)", "DomainError"),
        ("argmin(zeros([2, 0]), axis=1)", "DomainError"),
        ("argmax(zeros([2, 0]), axis=1)", "DomainError"),
        ("prod(tensor([1e308, 2.0]))", "OverflowError"),
        ("min(tensor([float(\"NaN\")]))", "DomainError"),
        ("prod([1, 2, 3])", "TypeError"),
        ("sum([1, 2], axis=0)", "TypeError"),
        ("tensor([[0.0] * 1001] * 1000)", "ResourceLimit"),
        ("max_abs(tensor([]))", "DomainError"),
        (
            "clamp(tensor([1.0]), QQ(-(2 ** 2000), 1), QQ(2 ** 2000, 1))",
            "OverflowError",
        ),
        (
            "matmul(zeros([1001, 1]), zeros([1, 1001]))",
            "ResourceLimit",
        ),
        (
            "matmul(zeros([1000000, 0]), zeros([0, 1000000]))",
            "ResourceLimit",
        ),
        (
            "matmul(zeros([1000, 100]), zeros([100, 1000]))",
            "ResourceLimit",
        ),
    ];
    for vm in [false, true] {
        assert_eq!(
            run_source(&source, vm).unwrap(),
            "(1/1, 1/1, true, true, true, 3/2, [2, 3], 3.0, true)"
        );
        for (expression, kind) in failures {
            let error = eval(expression, vm).unwrap_err();
            assert!(error.contains(kind), "{expression}, vm={vm}: {error}");
        }
        assert_eq!(eval("max_abs(QQ(1, 1), 1.0)", vm).unwrap(), "1.0");
        assert_eq!(eval("max_abs(1.0, QQ(1, 1))", vm).unwrap(), "1.0");
        assert_eq!(
            eval(
                "(shape(tensor([[10.0], [20.0]]) + tensor([[1.0, 2.0, 3.0]])), sum(tensor([[10.0], [20.0]]) + tensor([[1.0, 2.0, 3.0]])))",
                vm,
            )
            .unwrap(),
            "([2, 3], 102.0)"
        );
        let math_broadcast = "import math\n\ndef main() -> any !{}:\n    value = math.copysign(tensor([[1.0], [2.0]]), tensor([[-1.0, 1.0, 1.0]]))\n    return (shape(value), sum(value))\n";
        assert_eq!(run_source(math_broadcast, vm).unwrap(), "([2, 3], 3.0)");
        assert_eq!(
            eval(
                "(sum(tensor([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]), axis=0), sum(tensor([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]), axis=1, keepdims=true), mean(tensor([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]), axis=-1), shape(sum(tensor([[1.0, 2.0], [3.0, 4.0]]), keepdims=true)))",
                vm,
            )
            .unwrap(),
            "(Tensor[3]([5, 7, 9]), Tensor[2, 1]([6, 15]), Tensor[2]([2, 5]), [1, 1])"
        );
        assert_eq!(
            eval(
                "(prod(tensor([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]), axis=0), min(tensor([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]), axis=1), max(tensor([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]), axis=0, keepdims=true), argmin(tensor([[3.0, 1.0, 2.0], [6.0, 4.0, 5.0]]), axis=-1), argmax(tensor([[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]), axis=0), argmin(tensor([2.0, 1.0, 1.0])), prod(zeros([2, 0]), axis=1))",
                vm,
            )
            .unwrap(),
            "(Tensor[3]([4, 10, 18]), Tensor[2]([1, 4]), Tensor[1, 3]([4, 5, 6]), Tensor[2]([1, 1]), Tensor[3]([1, 1, 1]), 1, Tensor[2]([1, 1]))"
        );
    }
}

#[test]
fn exact_arithmetic_attributes_rounding_and_sum_are_closed() {
    let cases = [
        ("QQ(1, 3) + QQ(1, 6)", "1/2"),
        ("QQ(7, 5) - 2", "-3/5"),
        ("9223372036854775808 * QQ(3, 2)", "13835058055282163712/1"),
        ("QQ(2, 3) / QQ(-4, 5)", "-5/6"),
        ("QQ(2, 3) ** -3", "27/8"),
        ("QQ(-1, 1) ** 9223372036854775808", "1/1"),
        ("sum([QQ(1, 3), 1, QQ(1, 6)])", "3/2"),
        ("floor(QQ(-5, 2))", "-3"),
        ("ceil(QQ(-5, 2))", "-2"),
        ("round(QQ(5, 2))", "2"),
        ("round(QQ(7, 2))", "4"),
        ("round(QQ(-5, 2))", "-2"),
    ];
    for (expression, expected) in cases {
        for vm in [false, true] {
            assert_eq!(
                eval(expression, vm).unwrap(),
                expected,
                "{expression}, vm={vm}"
            );
        }
    }
}

#[test]
fn equality_order_and_hash_share_one_exact_numeric_identity() {
    let expression = "QQ(9223372036854775808, 1) == 9223372036854775808 and hash(QQ(9223372036854775808, 1)) == hash(9223372036854775808) and QQ(1, 2) == 0.5 and hash(QQ(1, 2)) == hash(0.5) and QQ(0.1) == 0.1 and QQ(0.1) == QQ(3602879701896397, 36028797018963968) and QQ(0.1) != QQ(1, 10) and QQ(1, 1) != true and QQ(9007199254740993, 1) > 9007199254740992.0";
    for vm in [false, true] {
        assert_eq!(eval(expression, vm).unwrap(), "true");
    }
}

#[test]
fn floor_division_and_modulo_preserve_the_python_identity_for_all_signs() {
    for (left, right) in [
        ("QQ(-7, 3)", "QQ(2, 5)"),
        ("QQ(7, 3)", "QQ(-2, 5)"),
        ("QQ(-7, 3)", "QQ(-2, 5)"),
        ("QQ(7, 3)", "QQ(2, 5)"),
    ] {
        let expression = format!(
            "(({left} // {right}) * {right} + ({left} % {right}) == {left}, {left} // {right}, {left} % {right})"
        );
        for vm in [false, true] {
            let result = eval(&expression, vm).unwrap();
            assert!(
                result.starts_with("(true, "),
                "{expression}, vm={vm}: {result}"
            );
        }
    }
}

#[test]
fn mixed_float_arithmetic_is_explicitly_approximate_and_finite() {
    for vm in [false, true] {
        assert_eq!(eval("QQ(1, 2) + 0.25", vm).unwrap(), "0.75");
        assert_eq!(eval("QQ(1, 2) / 0.25", vm).unwrap(), "2.0");
        let source = "import math\ndef main() -> any !{}:\n    return QQ(1, 2) + math.inf\n";
        assert!(run_source(source, vm).unwrap_err().contains("DomainError"));
        let source = "import math\ndef main() -> any !{}:\n    return QQ(math.inf)\n";
        assert!(run_source(source, vm).unwrap_err().contains("DomainError"));
    }
}

#[test]
fn invalid_domains_and_unbounded_work_fail_loudly() {
    for vm in [false, true] {
        for expression in ["QQ(1, 0)", "QQ(0, 1) ** -1"] {
            assert!(eval(expression, vm).unwrap_err().contains("DivisionByZero"));
        }
        assert!(eval("QQ(2, 3) ** QQ(1, 2)", vm)
            .unwrap_err()
            .contains("DomainError"));
        assert!(eval("QQ(2, 3) ** 20000", vm)
            .unwrap_err()
            .contains("ResourceLimit"));
        assert!(eval("QQ(2 ** 9000, 1) * QQ(2 ** 9000, 1)", vm)
            .unwrap_err()
            .contains("ResourceLimit"));
        assert!(eval("QQ(1.0, 2)", vm).unwrap_err().contains("TypeError"));
    }
}

#[test]
fn sum_caps_pairwise_coprime_denominators_before_float_conversion() {
    let expression = "sum([QQ(1, 2 ** 9000), QQ(1, (2 ** 9000) + 1), 0.5])";
    for vm in [false, true] {
        let error = eval(expression, vm).unwrap_err();
        assert!(error.contains("ResourceLimit"), "vm={vm}: {error}");
        assert!(error.contains("denominator"), "vm={vm}: {error}");
    }
}

#[test]
fn numeric_formatting_never_silently_replaces_a_rational_with_zero() {
    for vm in [false, true] {
        assert_eq!(eval("f\"{QQ(3, 2):.2f}\"", vm).unwrap(), "1.50");
        assert_eq!(eval("f\"{QQ(7, 1):d}\"", vm).unwrap(), "7");
        assert!(eval("f\"{QQ(3, 2):d}\"", vm)
            .unwrap_err()
            .contains("FormatError"));
        let error = eval("f\"{QQ(2 ** 9000, 1):.2f}\"", vm).unwrap_err();
        assert!(error.contains("FormatError"), "vm={vm}: {error}");
        assert!(error.contains("cannot represent"), "vm={vm}: {error}");

        for expression in [
            "f\"{QQ(1, 2):1048577f}\"",
            "f\"{QQ(1, 2):.1048577f}\"",
            "f\"{QQ(1, 2):99999999999999999999999999999999999999999999999999f}\"",
            "f\"{QQ(1, 2):🧪>1048576}\"",
        ] {
            let error = eval(expression, vm).unwrap_err();
            assert!(
                error.contains("FormatError"),
                "{expression}, vm={vm}: {error}"
            );
            assert!(error.contains("limit"), "{expression}, vm={vm}: {error}");
        }

        let error = eval(r#"f"{\"x\".repeat(1048577)}""#, vm).unwrap_err();
        assert!(error.contains("FormatError"), "vm={vm}: {error}");
        assert!(error.contains("limit"), "vm={vm}: {error}");

        assert_eq!(eval("f\"{QQ(-7, 1):05d}\"", vm).unwrap(), "-0007");
        for expression in [
            "f\"{QQ(3, 2):+f}\"",
            "f\"{QQ(3, 2):q}\"",
            "f\"{QQ(3, 2):.2fgarbage}\"",
            "f\"{QQ(7, 1):#x}\"",
            "f\"{QQ(7, 1):,d}\"",
            "f\"{QQ(7, 1):.d}\"",
            "f\"{QQ(7, 1):=5d}\"",
        ] {
            let error = eval(expression, vm).unwrap_err();
            assert!(
                error.contains("FormatError"),
                "{expression}, vm={vm}: {error}"
            );
        }
    }
}

#[test]
fn equation_calls_keep_exact_rationals_in_the_symbolic_lane() {
    let source = "equation twice(x: QQ) -> QQ:\n    return x * 2\n\ndef main() -> QQ !{}:\n    return twice(QQ(1, 3))\n";
    let extra = "equation twice(x: QQ) -> QQ:\n    return x * 2\n\ndef main() -> QQ !{}:\n    return twice(QQ(1, 3), QQ(9, 1))\n";
    let missing = "equation twice(x: QQ) -> QQ:\n    return x * 2\n\ndef main() -> QQ !{}:\n    return twice()\n";
    let keyword = "equation twice(x: QQ) -> QQ:\n    return x * 2\n\ndef main() -> QQ !{}:\n    return twice(x=QQ(1, 3))\n";
    let bool_argument = "equation twice(x: QQ) -> QQ:\n    return x * 2\n\ndef main() -> any !{}:\n    return twice(true)\n";
    let exact_return =
        "equation exact() -> QQ:\n    return 0.5\n\ndef main() -> any !{}:\n    return exact()\n";
    let mixed = "equation add(x: QQ, y: f64) -> f64:\n    return x + y\n\ndef main() -> f64 !{}:\n    return add(QQ(1, 2), 0.25)\n";
    for vm in [false, true] {
        assert_eq!(run_source(source, vm).unwrap(), "2/3");
        for invalid in [extra, missing] {
            let error = run_source(invalid, vm).unwrap_err();
            assert!(error.contains("ShapeError"), "vm={vm}: {error}");
            assert!(
                error.contains("expected 1 equation arguments"),
                "vm={vm}: {error}"
            );
        }
        for invalid in [keyword, bool_argument] {
            let error = run_source(invalid, vm).unwrap_err();
            assert!(error.contains("TypeError"), "vm={vm}: {error}");
        }
        // Equation decimal literals are exact rationals (§5.28): `0.5` is a
        // valid QQ return and round-trips as canonical 1/2.
        assert_eq!(run_source(exact_return, vm).unwrap(), "1/2");
        assert_eq!(run_source(mixed, vm).unwrap(), "0.75");
    }
}

#[test]
fn equation_exact_powers_preflight_the_runtime_component_limit() {
    let source = "equation blowup(x: QQ) -> QQ:\n    return x ^ 1024\n\ndef main() -> QQ !{}:\n    return blowup(QQ(2 ** 16000, 1))\n";
    for vm in [false, true] {
        let error = run_source(source, vm).unwrap_err();
        assert!(error.contains("ResourceLimit"), "vm={vm}: {error}");
        assert!(error.contains("16384-bit"), "vm={vm}: {error}");
    }
}

#[test]
fn arithmetic_matches_python_fraction() {
    let Some(python) = ["python3", "python"]
        .into_iter()
        .find(|binary| tool_present(binary))
    else {
        assert_ne!(
            std::env::var("SEMA_REQUIRE_PYTHON_PARITY").as_deref(),
            Ok("1"),
            "Python is required for QQ differential evidence"
        );
        return;
    };
    let expressions = [
        "QQ(-7, 3) + QQ(5, 11)",
        "QQ(0.1)",
        "QQ(9007199254740993, 7) * QQ(-13, 17)",
        "QQ(7, 3) / QQ(-2, 5)",
        "QQ(-7, 3) % QQ(2, 5)",
        "QQ(7, 3) % QQ(-2, 5)",
        "QQ(-2, 3) ** -9",
        "QQ(7, 3) // QQ(-2, 5)",
    ];
    for expression in expressions {
        let output = Command::new(python)
            .args([
                "-c",
                &format!(
                    "from fractions import Fraction as QQ\nv={expression}\nprint(f'{{v.numerator}}/{{v.denominator}}' if isinstance(v, QQ) else v)"
                ),
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "Python rejected {expression}");
        let expected = String::from_utf8(output.stdout).unwrap().trim().to_string();
        for vm in [false, true] {
            assert_eq!(
                eval(expression, vm).unwrap(),
                expected,
                "{expression}, vm={vm}"
            );
        }
    }
}

#[test]
fn python_and_javascript_bridges_round_trip_native_exact_representations() {
    if tool_present("python3") {
        let source = "bridge python.isolated exact:\n    expose def shift(value: rational) -> rational !{ffi.call}:\n        pass\n    begin python\n        from fractions import Fraction\n        def shift(value):\n            assert isinstance(value, Fraction)\n            return value + Fraction(5, 7)\n    end python\n\ndef main() -> rational !{ffi.call}:\n    return exact.shift(QQ(1, 3))\n";
        let root = project("python", source, &[]);
        for vm in [false, true] {
            assert_eq!(
                sema_runtime::run_project_vm(&root, vm)
                    .unwrap()
                    .main_result
                    .display(),
                "22/21",
                "python bridge, vm={vm}"
            );
        }
    }

    if tool_present("node") {
        let source = "bridge js.component exact from \"foreign/exact.mjs\":\n    expose def echo(value: rational) -> rational !{ffi.call}:\n        pass\n\ndef main() -> rational !{ffi.call}:\n    return exact.echo(QQ(9007199254740993, 7))\n";
        let javascript = "export function echo(value) {\n  if (!Object.isFrozen(value)) throw new Error('rational is mutable');\n  if (value[Symbol.for('sema.rational')] !== true) throw new Error('missing rational brand');\n  if (typeof value.numerator !== 'bigint' || typeof value.denominator !== 'bigint') throw new Error('components are not bigint');\n  return value;\n}\n";
        let root = project("javascript", source, &[("foreign/exact.mjs", javascript)]);
        for vm in [false, true] {
            assert_eq!(
                sema_runtime::run_project_vm(&root, vm)
                    .unwrap()
                    .main_result
                    .display(),
                "9007199254740993/7",
                "javascript bridge, vm={vm}"
            );
        }
    }
}

#[test]
fn unaware_http_sqlite_and_c_boundaries_reject_rationals() {
    let http = "def main() -> any !{net.connect}:\n    return net.post(\"http://127.0.0.1:9\", QQ(1, 3))\n";
    let error = run_source(http, false).unwrap_err();
    assert!(error.contains("NetTypeError"), "{error}");
    assert!(
        error.contains("does not understand exact rational"),
        "{error}"
    );

    let sqlite = "def main() -> any !{db.read}:\n    return db.query(\"SELECT ?\", [QQ(1, 3)])\n";
    let error = run_source(sqlite, false).unwrap_err();
    assert!(error.contains("DbError"), "{error}");
    assert!(error.contains("no exact rational storage class"), "{error}");

    if tool_present("cc") {
        let source = "bridge c.abi exact from \"foreign/exact.c\":\n    expose def echo(value: f64) -> f64 !{ffi.call}:\n        symbol \"echo\"\n\ndef main() -> any !{ffi.call}:\n    return exact.echo(QQ(1, 3))\n";
        let root = project(
            "c",
            source,
            &[(
                "foreign/exact.c",
                "double echo(double value) { return value; }\n",
            )],
        );
        let error = match sema_runtime::run_project(&root) {
            Ok(_) => panic!("C boundary accepted an exact rational"),
            Err(error) => error,
        };
        // The declared bridge signature now rejects QQ before the native
        // marshaller can observe it; this is a stricter fail-closed boundary.
        assert!(error.contains("TypeError"), "{error}");
        assert!(error.contains("expected f64, got rational"), "{error}");
    }
}

#[test]
fn boolean_tensor_comparisons_where_and_reductions_match_in_tree_and_vm() {
    let source = "def main() -> any !{}:\n    values = tensor([[1.0, 2.0], [3.0, 4.0]], dtype=\"f64\")\n    mask = values > 2.0\n    return (dtype(values), dtype(mask), mask, where(mask, values, 0.0), any(mask), all(mask), any(mask, axis=0), all(mask, axis=-1, keepdims=true), tensor([true, false], dtype=\"bool\") == false)\n";
    let expected = "(\"f64\", \"bool\", Tensor[bool; 2, 2]([false, false, true, true]), Tensor[2, 2]([0, 0, 3, 4]), true, false, Tensor[bool; 2]([true, true]), Tensor[bool; 2, 1]([false, true]), Tensor[bool; 2]([false, true]))";
    for vm in [false, true] {
        assert_eq!(run_source(source, vm).unwrap(), expected, "vm={vm}");
    }
}

#[test]
fn boolean_tensor_truth_empty_ordering_and_identity_are_stable_in_tree_and_vm() {
    let source = "def main() -> any !{}:\n    left = tensor([false, true], dtype=\"bool\")\n    right = tensor([true, false], dtype=\"bool\")\n    empty = tensor([], dtype=\"bool\")\n    return (dtype(empty), empty, left < right, left >= right, where(left, right, true), left in [left], [left].contains(left), [left].count(left), shape(zeros([0, 1000000, 1000000, 1000000, 1000000]) == 0.0))\n";
    let expected = "(\"bool\", Tensor[bool; 0]([]), Tensor[bool; 2]([true, false]), Tensor[bool; 2]([false, true]), Tensor[bool; 2]([true, false]), true, true, 1, [0, 1000000, 1000000, 1000000, 1000000])";
    for vm in [false, true] {
        assert_eq!(run_source(source, vm).unwrap(), expected, "vm={vm}");
    }
}

#[test]
fn boolean_tensor_truth_contexts_require_explicit_reduction_in_tree_and_vm() {
    let expressions = [
        "1 if tensor([false]) else 0",
        "1 if tensor([true, false]) else 0",
        "1 if tensor([1.0]) == tensor([2.0]) else 0",
        "not tensor([false])",
        "bool(tensor([false]))",
        "tensor([false]) and true",
        "false or tensor([false])",
        "tensor([false]) xor false",
        "tensor([false]) ~and true",
        "~not tensor([false])",
        "any([tensor([false])])",
        "all([tensor([true])])",
    ];
    let filter = "def predicate(value: any) -> any !{}:\n    return tensor([true, false])\n\ndef main() -> any !{}:\n    return filter(predicate, [1])\n";
    for vm in [false, true] {
        for expression in expressions {
            let error = eval(expression, vm).unwrap_err();
            assert!(
                error.contains("DTypeError"),
                "{expression}, vm={vm}: {error}"
            );
            assert!(
                error.contains("any(tensor)"),
                "{expression}, vm={vm}: {error}"
            );
            assert!(
                error.contains("all(tensor)"),
                "{expression}, vm={vm}: {error}"
            );
        }
        let error = run_source(filter, vm).unwrap_err();
        assert!(error.contains("DTypeError"), "filter, vm={vm}: {error}");
        assert!(error.contains("any(tensor)"), "filter, vm={vm}: {error}");
        assert!(error.contains("all(tensor)"), "filter, vm={vm}: {error}");
    }
}

#[test]
fn boolean_tensor_contracts_and_large_reduction_fail_closed_in_tree_and_vm() {
    let false_contract =
        "def main() -> int !{}:\n    ensure tensor([1.0]) == tensor([2.0])\n    return 7\n";
    let mixed_contract = "def main() -> int !{}:\n    ensure tensor([1.0, 2.0]) == tensor([1.0, 3.0])\n    return 7\n";
    let explicit_true_contract = "def main() -> int !{}:\n    ensure all(tensor([1.0, 2.0]) == tensor([1.0, 2.0]))\n    return 7\n";
    let explicit_mixed_contract = "def main() -> int !{}:\n    ensure all(tensor([1.0, 2.0]) == tensor([1.0, 3.0]))\n    return 7\n";
    let reduction =
        "def main() -> any !{}:\n    return any(zeros([1001, 0, 1001]) == 0.0, axis=1)\n";
    for vm in [false, true] {
        for contract in [false_contract, mixed_contract] {
            let error = run_source(contract, vm).unwrap_err();
            assert!(error.contains("DTypeError"), "vm={vm}: {error}");
            assert!(error.contains("any(tensor)"), "vm={vm}: {error}");
            assert!(error.contains("all(tensor)"), "vm={vm}: {error}");
        }
        assert_eq!(run_source(explicit_true_contract, vm).unwrap(), "7");
        let error = run_source(explicit_mixed_contract, vm).unwrap_err();
        assert!(error.contains("ContractViolation"), "vm={vm}: {error}");
        let error = run_source(reduction, vm).unwrap_err();
        assert!(error.contains("ResourceLimit"), "vm={vm}: {error}");
    }
}

#[test]
fn boolean_tensor_domain_failures_are_typed_in_tree_and_vm() {
    let failures = [
        ("tensor([true, 1.0])", "DTypeError"),
        ("tensor([true]) + tensor([false])", "DTypeError"),
        (
            "where(tensor([1.0]), tensor([2.0]), tensor([3.0]))",
            "DTypeError",
        ),
        (
            "where(tensor([true]), tensor([2.0]), tensor([false]))",
            "DTypeError",
        ),
        (
            "where(tensor([true, false]), tensor([2.0, 3.0, 4.0]), 0.0)",
            "ShapeError",
        ),
        ("any(tensor([1.0, 0.0]))", "DTypeError"),
        ("all(tensor([true]), axis=1)", "ShapeError"),
        ("dtype(1.0)", "TypeError"),
        ("tensor([true], dtype=\"f64\")", "DTypeError"),
        ("tensor([1.0], dtype=\"bool\")", "DTypeError"),
        ("tensor([1.0], dtype=\"f32\")", "UnsupportedError"),
        ("tensor([1.0], dtype=\"mystery\")", "ValueError"),
    ];
    for vm in [false, true] {
        for (expression, kind) in failures {
            let error = eval(expression, vm).unwrap_err();
            assert!(error.contains(kind), "{expression}, vm={vm}: {error}");
        }
    }
}
