//! Public complex/interval/quaternion behavior, engine parity, and Python oracles.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use sema_runtime::Value;

mod common;

/// Area override naming this file's oracle interpreter; `SEMA_PYTHON` is the
/// fallback. Nothing else is consulted, so a parity result always names the
/// interpreter an operator authorized.
const W2_PYTHON_VAR: &str = "SEMA_W2_PYTHON";

/// The one resolver every oracle below shares.
///
/// `modules` is per-script — only the quaternion gate imports SymPy — so a
/// machine that can run the stdlib gates is never failed for lacking a package
/// they never import.
fn oracle_python(modules: &[&str]) -> Option<PathBuf> {
    common::oracle_python_or_explain(Some(W2_PYTHON_VAR), modules).map(PathBuf::from)
}

fn project(source: &str) -> PathBuf {
    let root = common::fixture_root("scientific-domains");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run(source: &str, vm: bool) -> Result<Value, String> {
    sema_runtime::run_project_vm(&project(source), vm).map(|outcome| outcome.main_result)
}

fn expression(expr: &str, vm: bool) -> Result<Value, String> {
    run(
        &format!("import math\n\ndef main() -> any !{{}}:\n    return {expr}\n"),
        vm,
    )
}

fn list(value: Value) -> Vec<Value> {
    let Value::List(values) = value else {
        panic!("expected list")
    };
    let items = values.borrow().clone();
    items
}

fn complex_parts(value: &Value) -> (f64, f64) {
    let rendered = value.display();
    let inner = rendered
        .strip_prefix("complex(")
        .and_then(|value| value.strip_suffix(')'))
        .unwrap_or_else(|| panic!("expected complex display, got {rendered}"));
    let (real, imag) = inner.split_once(", ").unwrap();
    (real.parse().unwrap(), imag.parse().unwrap())
}

fn interval_parts(value: &Value) -> (f64, f64) {
    let rendered = value.display();
    let inner = rendered
        .strip_prefix("interval(")
        .and_then(|value| value.strip_suffix(')'))
        .unwrap_or_else(|| panic!("expected interval display, got {rendered}"));
    let (lower, upper) = inner.split_once(", ").unwrap();
    (lower.parse().unwrap(), upper.parse().unwrap())
}

fn quaternion_parts(value: &Value) -> [f64; 4] {
    let rendered = value.display();
    let inner = rendered
        .strip_prefix("quaternion(")
        .and_then(|value| value.strip_suffix(')'))
        .unwrap_or_else(|| panic!("expected quaternion display, got {rendered}"));
    let parts = inner
        .split(", ")
        .map(|part| part.parse().unwrap())
        .collect::<Vec<_>>();
    parts.try_into().unwrap()
}

fn expected_modint(value: u64, modulus: u64) -> Value {
    sema_runtime::parse_json(&format!(
        r#"{{"$sema.codec":1,"$sema.type":"modint","$sema.value":{{"value":"{value}","modulus":"{modulus}"}}}}"#
    ))
    .unwrap()
}

fn assert_modint(value: &Value, residue: u64, modulus: u64) {
    let expected = expected_modint(residue, modulus);
    assert!(
        value.eq_val(&expected),
        "{} is not the canonical residue ({residue}, {modulus})",
        value.display()
    );
}

fn decimal_canonical(value: &Value) -> String {
    let rendered = value.display();
    rendered
        .strip_prefix("decimal(\"")
        .and_then(|value| value.split_once("\", precision="))
        .map(|(value, _)| value.to_string())
        .unwrap_or_else(|| panic!("expected decimal display, got {rendered}"))
}

fn close(actual: f64, expected: f64) {
    let scale = 1.0_f64.max(actual.abs()).max(expected.abs());
    assert!(
        (actual - expected).abs() <= 1e-13 * scale,
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn constructors_arithmetic_attributes_and_annotations_work_in_both_engines() {
    let source = r#"import math

def keep(z: complex) -> complex !{}:
    return z

def main() -> any !{}:
    z = keep(complex(3.0, 4.0))
    mixed = (z + 2) * complex(0.0, 1.0) / 2.0
    return [z.re, z.im, z.abs, z.arg, z.conj.im, abs(z), mixed.re, mixed.im, bool(complex()), bool(z), (-z).re, complex(z).im]
"#;
    for vm in [false, true] {
        let values = list(run(source, vm).unwrap());
        let actual = values.iter().map(Value::as_f64).collect::<Vec<_>>();
        assert_eq!(actual[0], Some(3.0));
        assert_eq!(actual[1], Some(4.0));
        assert_eq!(actual[2], Some(5.0));
        close(actual[3].unwrap(), 4.0_f64.atan2(3.0));
        assert_eq!(actual[4], Some(-4.0));
        assert_eq!(actual[5], Some(5.0));
        assert_eq!(actual[6], Some(-2.0));
        assert_eq!(actual[7], Some(2.5));
        assert!(!values[8].truthy());
        assert!(values[9].truthy());
        assert_eq!(actual[10], Some(-3.0));
        assert_eq!(actual[11], Some(4.0));
    }

    let error = run(
        "def keep(z: complex) -> complex !{}:\n    return z\n\ndef main() -> any !{}:\n    return keep(3)\n",
        false,
    )
    .unwrap_err();
    assert!(error.contains("expected complex"), "{error}");
}

#[test]
fn branch_cuts_preserve_signed_zero_and_failures_are_typed() {
    for vm in [false, true] {
        let values = list(
            expression(
                "[math.sqrt(complex(-2.0, -0.0)).im, math.sqrt(complex(-2.0, 0.0)).im, math.log(complex(-1.0, -0.0)).im, math.log(complex(-1.0, 0.0)).im]",
                vm,
            )
            .unwrap(),
        );
        let values = values
            .iter()
            .map(|value| value.as_f64().unwrap())
            .collect::<Vec<_>>();
        assert!(values[0].is_sign_negative());
        assert!(values[1].is_sign_positive());
        assert_eq!(values[2], -std::f64::consts::PI);
        assert_eq!(values[3], std::f64::consts::PI);
    }

    for (expr, kind) in [
        ("complex(1.0, 2.0) / complex(0.0, 0.0)", "DivisionByZero"),
        ("math.log(complex(0.0, 0.0))", "DomainError"),
        ("math.gamma(complex(1.0, 2.0))", "DomainError"),
        ("complex(1.0, 2.0) ** 2", "TypeError"),
        ("complex(1.0, 2.0) < complex(2.0, 1.0)", "TypeError"),
        ("complex(1.0, 2.0).missing", "AttributeError"),
    ] {
        let error = expression(expr, false).unwrap_err();
        assert!(error.contains(kind), "{expr}: {error}");
    }
}

#[test]
fn tagged_json_roundtrips_and_typed_sessions_accept_complex() {
    let value = expression("complex(-2.0, -0.0)", false).unwrap();
    let encoded = sema_runtime::encode_json(&value).unwrap();
    assert_eq!(
        encoded,
        r#"{"$sema.codec":1,"$sema.type":"complex","$sema.value":{"re":-2.0,"im":-0.0}}"#
    );
    let decoded = sema_runtime::parse_json(&encoded).unwrap();
    assert!(value.eq_val(&decoded));
    assert_eq!(sema_runtime::encode_json(&decoded).unwrap(), encoded);

    let root = project(
        "def imag(z: complex) -> float !{}:\n    return z.im\n\ndef main() -> any !{}:\n    return None\n",
    );
    let mut session = sema_runtime::Session::load(&root).unwrap();
    assert_eq!(
        session
            .call_json("main", "imag", &encoded)
            .unwrap()
            .value_json,
        "-0.0"
    );

    for malformed in [
        r#"{"$sema.codec":1,"$sema.type":"complex","$sema.value":{"re":1,"im":2.0}}"#,
        r#"{"$sema.codec":1,"$sema.type":"complex","$sema.value":{"re":1.0}}"#,
        r#"{"$sema.codec":1,"$sema.type":"complex","$sema.value":{"re":1.0,"im":2.0,"x":0.0}}"#,
    ] {
        assert!(sema_runtime::parse_json(malformed).is_err(), "{malformed}");
    }

    let root = project(
        "bridge python.inline echo from \"foreign/echo.py\":\n    expose def bounce(value: any) -> any !{ffi.call}:\n        pass\n\ndef main() -> any !{ffi.call}:\n    return echo.bounce(complex(1.0, 2.0))\n",
    );
    fs::create_dir_all(root.join("foreign")).unwrap();
    fs::write(
        root.join("foreign/echo.py"),
        "def bounce(value):\n    return value\n",
    )
    .unwrap();
    let error = match sema_runtime::run_project(&root) {
        Err(error) => error,
        Ok(_) => panic!("complex value unexpectedly crossed the Python boundary"),
    };
    assert!(
        error.contains("Python bridge does not understand complex values"),
        "{error}"
    );
}

#[test]
fn interval_surface_and_annotations_work_in_both_engines() {
    let source = r#"import math

def keep(value: interval) -> interval !{}:
    return value

def main() -> any !{}:
    a = keep(interval(-2.0, 3.0))
    b = interval(2.0, 4.0)
    return [a.lo, a.hi, a.mid, a.width, a + 1, 1 + a, 1 - a, a * b, b / b, a ** 2, b ** -1, -a, abs(a), 0 in a, 4 not in a, interval(-1, 1) in a, bool(interval(0)), bool(a), interval(a)]
"#;
    for vm in [false, true] {
        let values = list(run(source, vm).unwrap());
        assert_eq!(values[0].as_f64(), Some(-2.0));
        assert_eq!(values[1].as_f64(), Some(3.0));
        assert_eq!(values[2].as_f64(), Some(0.5));
        assert_eq!(values[3].as_f64(), Some(5.0));
        for (index, expected) in [
            (-1.0, 4.0),
            (-1.0, 4.0),
            (-2.0, 3.0),
            (-8.0, 12.0),
            (0.5, 2.0),
            (0.0, 9.0),
            (0.25, 0.5),
            (-3.0, 2.0),
            (0.0, 3.0),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(interval_parts(&values[index + 4]), expected);
        }
        assert!(values[13].truthy());
        assert!(values[14].truthy());
        assert!(values[15].truthy());
        assert!(!values[16].truthy());
        assert!(values[17].truthy());
        assert_eq!(interval_parts(&values[18]), (-2.0, 3.0));
    }

    let error = run(
        "def keep(value: interval) -> interval !{}:\n    return value\n\ndef main() -> any !{}:\n    return keep(3)\n",
        false,
    )
    .unwrap_err();
    assert!(error.contains("expected interval"), "{error}");
}

#[test]
fn interval_transcendentals_enclose_values_and_failures_are_typed() {
    for vm in [false, true] {
        let values = list(
            expression(
                "[math.sqrt(interval(2.0)), math.exp(interval(1.0)), math.log(interval(2.0)), math.ln(interval(2.0))]",
                vm,
            )
            .unwrap(),
        );
        for (value, expected) in
            values
                .iter()
                .zip([2.0_f64.sqrt(), 1.0_f64.exp(), 2.0_f64.ln(), 2.0_f64.ln()])
        {
            let (lower, upper) = interval_parts(value);
            assert!(
                lower <= expected && expected <= upper,
                "{lower} <= {expected} <= {upper}"
            );
        }
    }

    for (expr, kind) in [
        ("interval(2.0, 1.0)", "ValueError"),
        ("interval(1.0, 2.0) / interval(-1.0, 1.0)", "DivisionByZero"),
        ("math.sqrt(interval(-2.0, -1.0))", "DomainError"),
        ("math.log(interval(0.0, 1.0))", "DomainError"),
        ("math.sin(interval(0.0, 1.0))", "DomainError"),
        ("interval(1.0, 2.0) ** 2.5", "TypeError"),
        ("interval(1.0, 2.0) + complex(1.0)", "TypeError"),
        ("interval(1.0, 2.0).missing", "AttributeError"),
    ] {
        let error = expression(expr, false).unwrap_err();
        assert!(error.contains(kind), "{expr}: {error}");
    }
}

#[test]
fn tagged_json_roundtrips_and_typed_sessions_accept_interval() {
    let value = expression("interval(-2.0, 3.0)", false).unwrap();
    let encoded = sema_runtime::encode_json(&value).unwrap();
    assert_eq!(
        encoded,
        r#"{"$sema.codec":1,"$sema.type":"interval","$sema.value":{"lo":-2.0,"hi":3.0}}"#
    );
    let decoded = sema_runtime::parse_json(&encoded).unwrap();
    assert!(value.eq_val(&decoded));

    let root = project(
        "def width(value: interval) -> float !{}:\n    return value.width\n\ndef main() -> any !{}:\n    return None\n",
    );
    let mut session = sema_runtime::Session::load(&root).unwrap();
    assert_eq!(
        session
            .call_json("main", "width", &encoded)
            .unwrap()
            .value_json,
        "5.0"
    );

    for malformed in [
        r#"{"$sema.codec":1,"$sema.type":"interval","$sema.value":{"lo":-2,"hi":3.0}}"#,
        r#"{"$sema.codec":1,"$sema.type":"interval","$sema.value":{"lo":-2.0}}"#,
        r#"{"$sema.codec":1,"$sema.type":"interval","$sema.value":{"lo":-2.0,"hi":3.0,"x":0.0}}"#,
        r#"{"$sema.codec":1,"$sema.type":"interval","$sema.value":{"lo":3.0,"hi":-2.0}}"#,
    ] {
        assert!(sema_runtime::parse_json(malformed).is_err(), "{malformed}");
    }
}

#[test]
fn quaternion_surface_rotation_and_annotations_work_in_both_engines() {
    let source = r#"def keep(value: quaternion) -> quaternion !{}:
    return value

def main() -> any !{}:
    a = keep(quaternion(1.0, 2.0, 3.0, 4.0))
    b = quaternion(5.0, 6.0, 7.0, 8.0)
    identity = quaternion(1.0)
    turn = quaternion(0.7071067811865476, 0.0, 0.0, 0.7071067811865475)
    return [a.w, a.x, a.y, a.z, a + b, a - b, a * b, a / b, -a, a.conj, abs(a), a.norm, a.inverse, a.normalized, rotate(identity, [1.0, 2.0, 3.0]), rotate(turn, [1.0, 0.0, 0.0]), slerp(identity, turn, 0.0), slerp(identity, turn, 1.0), bool(quaternion()), bool(a), quaternion(a)]
"#;
    for vm in [false, true] {
        let values = list(run(source, vm).unwrap());
        assert_eq!(
            values[..4].iter().map(Value::as_f64).collect::<Vec<_>>(),
            [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]
        );
        assert_eq!(quaternion_parts(&values[4]), [6.0, 8.0, 10.0, 12.0]);
        assert_eq!(quaternion_parts(&values[5]), [-4.0, -4.0, -4.0, -4.0]);
        assert_eq!(quaternion_parts(&values[6]), [-60.0, 12.0, 30.0, 24.0]);
        assert_eq!(quaternion_parts(&values[8]), [-1.0, -2.0, -3.0, -4.0]);
        assert_eq!(quaternion_parts(&values[9]), [1.0, -2.0, -3.0, -4.0]);
        close(values[10].as_f64().unwrap(), 30.0_f64.sqrt());
        close(values[11].as_f64().unwrap(), 30.0_f64.sqrt());
        let inverse = quaternion_parts(&values[12]);
        for (actual, expected) in inverse
            .into_iter()
            .zip([1.0, -2.0, -3.0, -4.0].map(|x| x / 30.0))
        {
            close(actual, expected);
        }
        close(
            quaternion_parts(&values[13])
                .into_iter()
                .map(|x| x * x)
                .sum::<f64>(),
            1.0,
        );
        assert_eq!(
            list(values[14].clone())
                .iter()
                .map(Value::as_f64)
                .collect::<Vec<_>>(),
            [Some(1.0), Some(2.0), Some(3.0)]
        );
        let rotated = list(values[15].clone());
        close(rotated[0].as_f64().unwrap(), 0.0);
        close(rotated[1].as_f64().unwrap(), 1.0);
        close(rotated[2].as_f64().unwrap(), 0.0);
        assert_eq!(quaternion_parts(&values[16]), [1.0, 0.0, 0.0, 0.0]);
        let endpoint = quaternion_parts(&values[17]);
        for (actual, expected) in
            endpoint
                .into_iter()
                .zip([0.7071067811865476, 0.0, 0.0, 0.7071067811865475])
        {
            close(actual, expected);
        }
        assert!(!values[18].truthy());
        assert!(values[19].truthy());
        assert_eq!(quaternion_parts(&values[20]), [1.0, 2.0, 3.0, 4.0]);
        let quotient = quaternion_parts(&values[7]);
        let reconstructed = expression(
            &format!(
                "quaternion({:?}, {:?}, {:?}, {:?}) * quaternion(5.0, 6.0, 7.0, 8.0)",
                quotient[0], quotient[1], quotient[2], quotient[3]
            ),
            vm,
        )
        .unwrap();
        for (actual, expected) in quaternion_parts(&reconstructed)
            .into_iter()
            .zip([1.0, 2.0, 3.0, 4.0])
        {
            close(actual, expected);
        }
    }

    let error = run(
        "def keep(value: quaternion) -> quaternion !{}:\n    return value\n\ndef main() -> any !{}:\n    return keep(3)\n",
        false,
    )
    .unwrap_err();
    assert!(error.contains("expected quaternion"), "{error}");
}

#[test]
fn quaternion_failures_are_typed_and_codec_is_strict() {
    for (expr, kind) in [
        ("quaternion(1.0) * 2", "TypeError"),
        ("quaternion(1.0) / quaternion()", "DivisionByZero"),
        ("quaternion().inverse", "DomainError"),
        ("rotate(quaternion(), [1.0, 0.0, 0.0])", "DomainError"),
        ("rotate(quaternion(1.0), [1.0, 2.0])", "ShapeError"),
        (
            "slerp(quaternion(1.0), quaternion(0.0, 0.0, 0.0, 1.0), 1.1)",
            "DomainError",
        ),
        ("math.sqrt(quaternion(1.0))", "DomainError"),
        ("quaternion(1.0).missing", "AttributeError"),
    ] {
        let error = expression(expr, false).unwrap_err();
        assert!(error.contains(kind), "{expr}: {error}");
    }

    let value = expression("quaternion(1.0, -0.0, 2.0, -3.0)", false).unwrap();
    let encoded = sema_runtime::encode_json(&value).unwrap();
    assert_eq!(
        encoded,
        r#"{"$sema.codec":1,"$sema.type":"quaternion","$sema.value":{"w":1.0,"x":-0.0,"y":2.0,"z":-3.0}}"#
    );
    assert!(value.eq_val(&sema_runtime::parse_json(&encoded).unwrap()));
    for malformed in [
        r#"{"$sema.codec":1,"$sema.type":"quaternion","$sema.value":{"w":1,"x":0.0,"y":2.0,"z":3.0}}"#,
        r#"{"$sema.codec":1,"$sema.type":"quaternion","$sema.value":{"w":1.0,"x":0.0,"y":2.0}}"#,
        r#"{"$sema.codec":1,"$sema.type":"quaternion","$sema.value":{"w":1.0,"x":0.0,"y":2.0,"z":3.0,"q":0.0}}"#,
    ] {
        assert!(sema_runtime::parse_json(malformed).is_err(), "{malformed}");
    }
}

#[derive(Clone)]
struct QuaternionCase {
    op: &'static str,
    a: [f64; 4],
    b: [f64; 4],
}

#[test]
fn quaternion_matches_sympy_for_320_seeded_algebra_and_rotation_cases() {
    let mut state = 0x9a7e_2410_2026_0711_u64;
    let mut cases = Vec::new();
    for op in ["add", "sub", "mul", "div", "rotate"] {
        for _ in 0..64 {
            let mut component = || splitmix(&mut state) as f64 / u64::MAX as f64 * 6.0 - 3.0;
            let a = [component(), component(), component(), component()];
            let mut b = [component(), component(), component(), component()];
            if op == "div" && b.iter().map(|value| value.abs()).sum::<f64>() < 0.25 {
                b[0] += 0.5;
            }
            cases.push(QuaternionCase { op, a, b });
        }
    }
    let Some(expected) = python_quaternion_oracle(&cases) else {
        return;
    };
    let expressions = cases
        .iter()
        .map(quaternion_case_expression)
        .collect::<Vec<_>>()
        .join(",\n        ");
    let source = format!("def main() -> any !{{}}:\n    return [\n        {expressions}\n    ]\n");
    let tree = list(run(&source, false).unwrap());
    let vm = list(run(&source, true).unwrap());
    for (index, (((tree, vm), expected), case)) in
        tree.iter().zip(&vm).zip(expected).zip(&cases).enumerate()
    {
        let tree = if case.op == "rotate" {
            list(tree.clone())
                .iter()
                .map(|value| value.as_f64().unwrap())
                .collect::<Vec<_>>()
        } else {
            quaternion_parts(tree).to_vec()
        };
        let vm = if case.op == "rotate" {
            list(vm.clone())
                .iter()
                .map(|value| value.as_f64().unwrap())
                .collect::<Vec<_>>()
        } else {
            quaternion_parts(vm).to_vec()
        };
        assert_eq!(
            tree.iter().map(|value| value.to_bits()).collect::<Vec<_>>(),
            vm.iter().map(|value| value.to_bits()).collect::<Vec<_>>(),
            "case {index} engine drift"
        );
        for (actual, expected) in tree.into_iter().zip(expected) {
            close(actual, expected);
        }
    }
}

#[test]
fn modint_surface_annotations_and_codec_work_in_both_engines() {
    let source = r#"def keep(value: modint) -> modint !{}:
    return value

def main() -> any !{}:
    a = keep(modint(-3, 7))
    b = modint(5, 7)
    return [a.value, a.modulus, a + b, a - b, a * b, a / b, a ** 5, a ** -1, -a, a.inverse, bool(modint(0, 7)), bool(a), modint(-1, 9223372036854775808)]
"#;
    for vm in [false, true] {
        let values = list(run(source, vm).unwrap());
        assert_eq!(values[0].as_u64_exact(), Some(4));
        assert_eq!(values[1].as_u64_exact(), Some(7));
        for (index, expected) in [2, 6, 6, 5, 2, 2, 3, 2].into_iter().enumerate() {
            assert_modint(&values[index + 2], expected, 7);
        }
        assert!(!values[10].truthy());
        assert!(values[11].truthy());
        assert_modint(
            &values[12],
            9_223_372_036_854_775_807,
            9_223_372_036_854_775_808,
        );
    }

    let value = expression("modint(-3, 7)", false).unwrap();
    let encoded = sema_runtime::encode_json(&value).unwrap();
    assert_eq!(
        encoded,
        r#"{"$sema.codec":1,"$sema.type":"modint","$sema.value":{"value":"4","modulus":"7"}}"#
    );
    assert!(value.eq_val(&sema_runtime::parse_json(&encoded).unwrap()));
}

#[test]
fn modular_constructor_alias_matches_modint_and_fails_loudly() {
    let source = "def main() -> any !{}:\n    return [modint(-3, 7), Modular(-3, 7)]\n";
    for vm in [false, true] {
        let values = list(run(source, vm).unwrap());
        assert_modint(&values[0], 4, 7);
        assert_modint(&values[1], 4, 7);
        assert!(values[0].eq_val(&values[1]));
        for (expr, kind) in [
            ("Modular()", "TypeError"),
            ("Modular(1)", "TypeError"),
            ("Modular(1, 7, 9)", "TypeError"),
            ("Modular(value=1, modulus=7)", "TypeError"),
            ("Modular(1.0, 7)", "TypeError"),
            ("Modular(true, 7)", "TypeError"),
            ("Modular(tensor([1, 2]), 7)", "TypeError"),
            ("Modular(tensor([[1, 2], [3, 4]]), 7)", "TypeError"),
            ("Modular(1, tensor([7]))", "TypeError"),
            ("Modular(1, 1)", "ValueError"),
            ("Modular(1, 9223372036854775809)", "ValueError"),
        ] {
            let error = expression(expr, vm).unwrap_err();
            assert!(error.contains(kind), "{expr}: {error}");
        }
    }
}

#[test]
fn modint_failures_are_typed_and_codec_is_strict() {
    for (expr, kind) in [
        ("modint()", "TypeError"),
        ("modint(1)", "TypeError"),
        ("modint(1, 7, 9)", "TypeError"),
        ("modint(value=1, modulus=7)", "TypeError"),
        ("modint(1, 1)", "ValueError"),
        ("modint(1, 9223372036854775809)", "ValueError"),
        ("modint(1.0, 7)", "TypeError"),
        ("modint(true, 7)", "TypeError"),
        ("modint(tensor([1, 2]), 7)", "TypeError"),
        ("modint(tensor([[1, 2], [3, 4]]), 7)", "TypeError"),
        ("modint(1, tensor([7]))", "TypeError"),
        ("modint(1, 7) + modint(1, 5)", "DomainError"),
        ("modint(2, 4).inverse", "DomainError"),
        ("modint(1, 7) / modint(0, 7)", "DivisionByZero"),
        ("modint(2, 7) ** 1.5", "TypeError"),
        ("modint(1, 7) * 2", "TypeError"),
        ("abs(modint(1, 7))", "DomainError"),
        ("math.sqrt(modint(1, 7))", "DomainError"),
    ] {
        for vm in [false, true] {
            let error = expression(expr, vm).unwrap_err();
            assert!(error.contains(kind), "{expr}, vm={vm}: {error}");
        }
    }
    for malformed in [
        r#"{"$sema.codec":1,"$sema.type":"modint","$sema.value":{"value":4,"modulus":"7"}}"#,
        r#"{"$sema.codec":1,"$sema.type":"modint","$sema.value":{"value":"04","modulus":"7"}}"#,
        r#"{"$sema.codec":1,"$sema.type":"modint","$sema.value":{"value":"4"}}"#,
        r#"{"$sema.codec":1,"$sema.type":"modint","$sema.value":{"value":"7","modulus":"7"}}"#,
    ] {
        assert!(sema_runtime::parse_json(malformed).is_err(), "{malformed}");
    }
}

#[derive(Clone)]
struct ModIntCase {
    op: &'static str,
    a: i64,
    b: i64,
    modulus: u64,
}

#[test]
fn modint_matches_python_for_320_seeded_exact_cases() {
    let mut state = 0x6d0d_1a7_2026_0711_u64;
    let mut cases = Vec::new();
    for op in ["add", "sub", "mul", "div", "pow"] {
        for _ in 0..64 {
            let modulus = splitmix(&mut state) % 999_999 + 2;
            let a = (splitmix(&mut state) % 2_000_001) as i64 - 1_000_000;
            let mut b = (splitmix(&mut state) % 2_000_001) as i64 - 1_000_000;
            if op == "div" {
                while gcd_u64(b.unsigned_abs() % modulus, modulus) != 1 {
                    b += 1;
                }
            } else if op == "pow" {
                b %= 65;
                if b < 0 && gcd_u64(a.unsigned_abs() % modulus, modulus) != 1 {
                    b = -b;
                }
            }
            cases.push(ModIntCase { op, a, b, modulus });
        }
    }
    let Some(expected) = python_modint_oracle(&cases) else {
        return;
    };
    let expressions = cases
        .iter()
        .map(modint_case_expression)
        .collect::<Vec<_>>()
        .join(",\n        ");
    let source = format!("def main() -> any !{{}}:\n    return [\n        {expressions}\n    ]\n");
    let tree = list(run(&source, false).unwrap());
    let vm = list(run(&source, true).unwrap());
    for (index, ((tree, vm), expected)) in tree.iter().zip(&vm).zip(expected).enumerate() {
        assert!(tree.eq_val(vm), "case {index} engine drift");
        assert!(tree.eq_val(&expected), "case {index} oracle mismatch");
    }
}

#[derive(Clone)]
struct ModIntConstructorCase {
    value: String,
    modulus: u64,
}

fn modint_constructor_cases() -> Vec<ModIntConstructorCase> {
    let mut cases = [
        ("0", 2),
        ("-1", 2),
        ("1", 9_223_372_036_854_775_808),
        ("-1", 9_223_372_036_854_775_808),
        (
            "100000000000000000000000000000000000000000000000000000000000000000000000000000001",
            97,
        ),
        (
            "-100000000000000000000000000000000000000000000000000000000000000000000000000000001",
            97,
        ),
    ]
    .into_iter()
    .map(|(value, modulus)| ModIntConstructorCase {
        value: value.into(),
        modulus,
    })
    .collect::<Vec<_>>();
    let mut state = 0x4d4f_4449_4e54_2026_u64;
    for index in 0..96 {
        let high = splitmix(&mut state);
        let low = splitmix(&mut state);
        let sign = if index % 2 == 0 { "" } else { "-" };
        let modulus = match index % 4 {
            0 => 2,
            1 => 9_223_372_036_854_775_808,
            _ => splitmix(&mut state) % 9_223_372_036_854_775_807 + 2,
        };
        cases.push(ModIntConstructorCase {
            value: format!("{sign}{high:020}{low:020}"),
            modulus,
        });
    }
    cases
}

fn assert_modint_constructor_spelling(spelling: &str) {
    let cases = modint_constructor_cases();
    let Some(expected) = python_modint_constructor_oracle(&cases) else {
        return;
    };
    let expressions = cases
        .iter()
        .map(|case| format!("{spelling}({}, {})", case.value, case.modulus))
        .collect::<Vec<_>>()
        .join(",\n        ");
    let source = format!("def main() -> any !{{}}:\n    return [\n        {expressions}\n    ]\n");
    let tree = list(run(&source, false).unwrap());
    let vm = list(run(&source, true).unwrap());
    assert_eq!(tree.len(), cases.len());
    for (index, ((tree, vm), expected)) in tree.iter().zip(&vm).zip(expected).enumerate() {
        assert!(tree.eq_val(vm), "{spelling} case {index} engine drift");
        assert!(
            tree.eq_val(&expected),
            "{spelling} case {index} oracle mismatch"
        );
    }
}

#[test]
fn modint_constructor_matches_pinned_python_structurally() {
    assert_modint_constructor_spelling("modint");
}

#[test]
fn modint_modular_alias_matches_pinned_python_structurally() {
    assert_modint_constructor_spelling("Modular");
}

fn gcd_u64(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

#[test]
fn decimal_surface_context_annotations_and_codec_work_in_both_engines() {
    let source = r#"def keep(value: decimal) -> decimal !{}:
    return value

def main() -> any !{}:
    a = keep(decimal("1.25", precision=2, rounding="half_even"))
    b = decimal("2.15", precision=2, rounding="half_even")
    even = a + decimal("0", precision=2, rounding="half_even")
    up = decimal("1.25", precision=2, rounding="half_up") + decimal("0", precision=2, rounding="half_up")
    neg_even = decimal("-1.25", precision=2, rounding="half_even") + decimal("0", precision=2, rounding="half_even")
    neg_up = decimal("-1.25", precision=2, rounding="half_up") + decimal("0", precision=2, rounding="half_up")
    return [a + b, a - b, a * b, a / b, a ** 3, -a, abs(a), even, up, neg_even, neg_up, a.precision, a.rounding, bool(decimal("0")), bool(a), decimal(a), decimal(a, precision=3, rounding="half_up")]
"#;
    for vm in [false, true] {
        let values = list(run(source, vm).unwrap());
        for (value, expected) in values[..11].iter().zip([
            "3.4", "-0.9", "2.7", "0.58", "2", "-1.25", "1.25", "1.2", "1.3", "-1.2", "-1.3",
        ]) {
            assert_eq!(decimal_canonical(value), expected);
        }
        assert_eq!(values[11].as_i64_exact(), Some(2));
        assert_eq!(values[12].text(), "half_even");
        assert!(!values[13].truthy());
        assert!(values[14].truthy());
        assert_eq!(decimal_canonical(&values[15]), "1.25");
        assert_eq!(decimal_canonical(&values[16]), "1.25");
    }

    let value = expression(
        "decimal(\"1.25\", precision=7, rounding=\"half_up\")",
        false,
    )
    .unwrap();
    let encoded = sema_runtime::encode_json(&value).unwrap();
    assert_eq!(
        encoded,
        r#"{"$sema.codec":1,"$sema.type":"decimal","$sema.value":{"value":"1.25","precision":7,"rounding":"half_up"}}"#
    );
    assert!(value.eq_val(&sema_runtime::parse_json(&encoded).unwrap()));
}

#[test]
fn decimal_failures_are_typed_and_codec_is_strict() {
    for (expr, kind) in [
        ("decimal(1.5)", "TypeError"),
        ("decimal(\"x\")", "ValueError"),
        ("decimal(\"1\", precision=0)", "ValueError"),
        ("decimal(\"1\", rounding=\"down\")", "ValueError"),
        (
            "decimal(\"1\", precision=2) + decimal(\"1\", precision=3)",
            "DomainError",
        ),
        ("decimal(\"1\") / decimal(\"0\")", "DivisionByZero"),
        ("decimal(\"0\") ** -1", "DivisionByZero"),
        ("decimal(\"1\") + 1", "TypeError"),
        ("math.sqrt(decimal(\"1\"))", "DomainError"),
    ] {
        let error = expression(expr, false).unwrap_err();
        assert!(error.contains(kind), "{expr}: {error}");
    }
    for malformed in [
        r#"{"$sema.codec":1,"$sema.type":"decimal","$sema.value":{"value":"1.250","precision":7,"rounding":"half_even"}}"#,
        r#"{"$sema.codec":1,"$sema.type":"decimal","$sema.value":{"value":"1.25","precision":0,"rounding":"half_even"}}"#,
        r#"{"$sema.codec":1,"$sema.type":"decimal","$sema.value":{"value":"1.25","precision":7,"rounding":"down"}}"#,
        r#"{"$sema.codec":1,"$sema.type":"decimal","$sema.value":{"value":"1.25","precision":7}}"#,
    ] {
        assert!(sema_runtime::parse_json(malformed).is_err(), "{malformed}");
    }
}

#[derive(Clone)]
struct DecimalCase {
    op: &'static str,
    a: String,
    b: String,
    exponent: i64,
    precision: u32,
    rounding: &'static str,
}

#[test]
fn decimal_matches_python_for_240_seeded_context_cases() {
    let mut state = 0xdec1_a1_2026_0711_u64;
    let mut cases = Vec::new();
    let contexts = [
        (7, "half_even"),
        (7, "half_up"),
        (28, "half_even"),
        (28, "half_up"),
        (50, "half_even"),
        (50, "half_up"),
    ];
    for op in ["add", "sub", "mul", "div", "pow"] {
        for index in 0..48 {
            let (precision, rounding) = contexts[index % contexts.len()];
            let mut a_raw = (splitmix(&mut state) % 2_000_000_001) as i64 - 1_000_000_000;
            let mut b_raw = (splitmix(&mut state) % 2_000_000_001) as i64 - 1_000_000_000;
            if a_raw == 0 {
                a_raw = 1;
            }
            if b_raw == 0 {
                b_raw = 1;
            }
            let exponent = (splitmix(&mut state) % 9) as i64 - 4;
            cases.push(DecimalCase {
                op,
                a: decimal_text(a_raw, (splitmix(&mut state) % 7) as usize),
                b: decimal_text(b_raw, (splitmix(&mut state) % 7) as usize),
                exponent,
                precision,
                rounding,
            });
        }
    }
    let Some(expected) = python_decimal_oracle(&cases) else {
        return;
    };
    let expressions = cases
        .iter()
        .map(decimal_case_expression)
        .collect::<Vec<_>>()
        .join(",\n        ");
    let source = format!("def main() -> any !{{}}:\n    return [\n        {expressions}\n    ]\n");
    let tree = list(run(&source, false).unwrap());
    let vm = list(run(&source, true).unwrap());
    for (index, ((tree, vm), expected)) in tree.iter().zip(&vm).zip(expected).enumerate() {
        assert_eq!(
            decimal_canonical(tree),
            decimal_canonical(vm),
            "case {index} engine drift"
        );
        assert_eq!(decimal_canonical(tree), expected, "case {index}");
    }
}

#[derive(Clone)]
struct IntervalCase {
    op: &'static str,
    a: f64,
    b: f64,
}

#[test]
fn interval_contains_python_results_for_1216_seeded_cases() {
    let mut state = 0x1a7e_2a1_2026_0711_u64;
    let mut cases = Vec::new();
    for op in ["add", "sub", "mul", "div"] {
        for _ in 0..256 {
            let a = splitmix(&mut state) as f64 / u64::MAX as f64 * 20.0 - 10.0;
            let mut b = splitmix(&mut state) as f64 / u64::MAX as f64 * 20.0 - 10.0;
            if op == "div" && b.abs() < 0.01 {
                b = 0.25;
            }
            cases.push(IntervalCase { op, a, b });
        }
    }
    for op in ["sqrt", "exp", "log"] {
        for _ in 0..64 {
            let raw = splitmix(&mut state) as f64 / u64::MAX as f64;
            let a = match op {
                "sqrt" | "log" => raw * 9.9 + 0.1,
                _ => raw * 6.0 - 3.0,
            };
            cases.push(IntervalCase { op, a, b: 0.0 });
        }
    }

    let Some(expected) = python_interval_oracle(&cases) else {
        return;
    };
    let expressions = cases
        .iter()
        .map(interval_case_expression)
        .collect::<Vec<_>>()
        .join(",\n        ");
    let source = format!(
        "import math\n\ndef main() -> any !{{}}:\n    return [\n        {expressions}\n    ]\n"
    );
    let tree = list(run(&source, false).unwrap());
    let vm = list(run(&source, true).unwrap());
    assert_eq!(tree.len(), expected.len());
    for (index, ((tree, vm), expected)) in tree.iter().zip(&vm).zip(expected).enumerate() {
        let tree = interval_parts(tree);
        let vm = interval_parts(vm);
        assert_eq!(
            tree.0.to_bits(),
            vm.0.to_bits(),
            "case {index} lower engine drift"
        );
        assert_eq!(
            tree.1.to_bits(),
            vm.1.to_bits(),
            "case {index} upper engine drift"
        );
        assert!(
            tree.0 <= expected && expected <= tree.1,
            "case {index}: {:?} does not contain {expected:?}",
            tree
        );
    }
}

#[derive(Clone)]
struct Case {
    op: &'static str,
    a: (f64, f64),
    b: (f64, f64),
}

#[test]
fn complex_matches_python_cmath_for_320_seeded_cases() {
    let operations = [
        "add", "sub", "mul", "div", "sqrt", "exp", "log", "sin", "cos", "tan",
    ];
    let mut state = 0x5e6a_c011_2026_0710_u64;
    let mut cases = Vec::new();
    for op in operations {
        for _ in 0..32 {
            let mut component = || splitmix(&mut state) as f64 / u64::MAX as f64 * 6.0 - 3.0;
            let a = (component(), component());
            let mut b = (component(), component());
            if op == "div" && b.0.abs() + b.1.abs() < 0.25 {
                b.1 += 0.5;
            }
            let a = if op == "log" && a.0 == 0.0 && a.1 == 0.0 {
                (0.5, 0.0)
            } else {
                a
            };
            cases.push(Case { op, a, b });
        }
    }

    let Some(expected) = python_oracle(&cases) else {
        return;
    };
    let expressions = cases
        .iter()
        .map(case_expression)
        .collect::<Vec<_>>()
        .join(",\n        ");
    let source = format!(
        "import math\n\ndef main() -> any !{{}}:\n    return [\n        {expressions}\n    ]\n"
    );
    let tree = list(run(&source, false).unwrap());
    let vm = list(run(&source, true).unwrap());
    assert_eq!(tree.len(), expected.len());
    assert_eq!(vm.len(), expected.len());
    for (index, ((tree, vm), expected)) in tree.iter().zip(&vm).zip(expected).enumerate() {
        let tree = complex_parts(tree);
        let vm = complex_parts(vm);
        assert_eq!(
            tree.0.to_bits(),
            vm.0.to_bits(),
            "case {index} real engine drift"
        );
        assert_eq!(
            tree.1.to_bits(),
            vm.1.to_bits(),
            "case {index} imag engine drift"
        );
        close(tree.0, expected.0);
        close(tree.1, expected.1);
    }
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn case_expression(case: &Case) -> String {
    let a = format!("complex({:?}, {:?})", case.a.0, case.a.1);
    let b = format!("complex({:?}, {:?})", case.b.0, case.b.1);
    match case.op {
        "add" => format!("{a} + {b}"),
        "sub" => format!("{a} - {b}"),
        "mul" => format!("{a} * {b}"),
        "div" => format!("{a} / {b}"),
        op => format!("math.{op}({a})"),
    }
}

fn python_oracle(cases: &[Case]) -> Option<Vec<(f64, f64)>> {
    let Some(python) = oracle_python(&[]) else {
        assert!(
            !common::require_parity(),
            "{}",
            common::unconfigured_cause(Some(W2_PYTHON_VAR))
        );
        return None;
    };
    let version = Command::new(&python)
        .arg("--version")
        .output()
        .unwrap_or_else(|error| panic!("failed to identify Python oracle at {python:?}: {error}"));
    assert!(
        version.status.success(),
        "Python oracle version probe failed"
    );
    let version = String::from_utf8_lossy(if version.stdout.is_empty() {
        &version.stderr
    } else {
        &version.stdout
    });
    eprintln!(
        "SCIDOMAINS-EVIDENCE: python={} executable={} cases={}",
        version.trim(),
        python.display(),
        cases.len()
    );
    let script = r#"import cmath, sys
ops = {
    'add': lambda a,b: a+b, 'sub': lambda a,b: a-b,
    'mul': lambda a,b: a*b, 'div': lambda a,b: a/b,
    'sqrt': lambda a,b: cmath.sqrt(a), 'exp': lambda a,b: cmath.exp(a),
    'log': lambda a,b: cmath.log(a), 'sin': lambda a,b: cmath.sin(a),
    'cos': lambda a,b: cmath.cos(a), 'tan': lambda a,b: cmath.tan(a),
}
for line in sys.stdin:
    op, ar, ai, br, bi = line.split()
    z = ops[op](complex(float(ar), float(ai)), complex(float(br), float(bi)))
    print(repr(z.real), repr(z.imag))
"#;
    let mut child = Command::new(&python)
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| {
            panic!("failed to execute Python cmath oracle at {python:?}: {error}")
        });
    {
        let stdin = child.stdin.as_mut().unwrap();
        for case in cases {
            writeln!(
                stdin,
                "{} {:?} {:?} {:?} {:?}",
                case.op, case.a.0, case.a.1, case.b.0, case.b.1
            )
            .unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "Python cmath oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| {
                let (real, imag) = line.split_once(' ').unwrap();
                (real.parse().unwrap(), imag.parse().unwrap())
            })
            .collect(),
    )
}

fn interval_case_expression(case: &IntervalCase) -> String {
    let a = format!("interval({:?})", case.a);
    let b = format!("interval({:?})", case.b);
    match case.op {
        "add" => format!("{a} + {b}"),
        "sub" => format!("{a} - {b}"),
        "mul" => format!("{a} * {b}"),
        "div" => format!("{a} / {b}"),
        op => format!("math.{op}({a})"),
    }
}

fn python_interval_oracle(cases: &[IntervalCase]) -> Option<Vec<f64>> {
    let Some(python) = oracle_python(&[]) else {
        assert!(
            !common::require_parity(),
            "{}",
            common::unconfigured_cause(Some(W2_PYTHON_VAR))
        );
        return None;
    };
    let script = r#"import math, sys
ops = {
    'add': lambda a,b: a+b, 'sub': lambda a,b: a-b,
    'mul': lambda a,b: a*b, 'div': lambda a,b: a/b,
    'sqrt': lambda a,b: math.sqrt(a), 'exp': lambda a,b: math.exp(a),
    'log': lambda a,b: math.log(a),
}
for line in sys.stdin:
    op, a, b = line.split()
    print(repr(ops[op](float(a), float(b))))
"#;
    let mut child = Command::new(&python)
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("failed to execute Python math oracle: {error}"));
    {
        let stdin = child.stdin.as_mut().unwrap();
        for case in cases {
            writeln!(stdin, "{} {:?} {:?}", case.op, case.a, case.b).unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "Python interval oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!(
        "INTERVAL-EVIDENCE: executable={} cases={} containment=certified",
        python.display(),
        cases.len()
    );
    Some(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| line.parse().unwrap())
            .collect(),
    )
}

fn quaternion_case_expression(case: &QuaternionCase) -> String {
    let a = format!(
        "quaternion({:?}, {:?}, {:?}, {:?})",
        case.a[0], case.a[1], case.a[2], case.a[3]
    );
    let b = format!(
        "quaternion({:?}, {:?}, {:?}, {:?})",
        case.b[0], case.b[1], case.b[2], case.b[3]
    );
    match case.op {
        "add" => format!("{a} + {b}"),
        "sub" => format!("{a} - {b}"),
        "mul" => format!("{a} * {b}"),
        "div" => format!("{a} / {b}"),
        "rotate" => format!(
            "rotate({a}, [{:?}, {:?}, {:?}])",
            case.b[0], case.b[1], case.b[2]
        ),
        _ => unreachable!(),
    }
}

fn python_quaternion_oracle(cases: &[QuaternionCase]) -> Option<Vec<Vec<f64>>> {
    let Some(python) = oracle_python(&["sympy"]) else {
        assert!(
            !common::require_parity(),
            "{}",
            common::unconfigured_cause(Some(W2_PYTHON_VAR))
        );
        return None;
    };
    let script = r#"import sys
from sympy.algebras.quaternion import Quaternion
for line in sys.stdin:
    fields = line.split()
    op = fields[0]
    values = [float(value) for value in fields[1:]]
    a = Quaternion(*values[:4])
    b = Quaternion(*values[4:])
    if op == 'add': out = a + b
    elif op == 'sub': out = a - b
    elif op == 'mul': out = a * b
    elif op == 'div': out = a * b.inverse()
    else:
        print(*(repr(float(value)) for value in Quaternion.rotate_point(tuple(values[4:7]), a)))
        continue
    print(*(repr(float(value)) for value in (out.a, out.b, out.c, out.d)))
"#;
    let mut child = Command::new(&python)
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("failed to execute SymPy quaternion oracle: {error}"));
    {
        let stdin = child.stdin.as_mut().unwrap();
        for case in cases {
            writeln!(
                stdin,
                "{} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                case.op,
                case.a[0],
                case.a[1],
                case.a[2],
                case.a[3],
                case.b[0],
                case.b[1],
                case.b[2],
                case.b[3]
            )
            .unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "SymPy quaternion oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!(
        "QUATERNION-EVIDENCE: sympy=1.14.0 executable={} cases={}",
        python.display(),
        cases.len()
    );
    Some(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|line| {
                line.split_whitespace()
                    .map(|value| value.parse().unwrap())
                    .collect()
            })
            .collect(),
    )
}

fn modint_case_expression(case: &ModIntCase) -> String {
    let a = format!("modint({}, {})", case.a, case.modulus);
    let b = format!("modint({}, {})", case.b, case.modulus);
    match case.op {
        "add" => format!("{a} + {b}"),
        "sub" => format!("{a} - {b}"),
        "mul" => format!("{a} * {b}"),
        "div" => format!("{a} / {b}"),
        "pow" => format!("{a} ** {}", case.b),
        _ => unreachable!(),
    }
}

fn python_modint_oracle(cases: &[ModIntCase]) -> Option<Vec<Value>> {
    let lines = cases
        .iter()
        .map(|case| format!("{} {} {} {}", case.op, case.a, case.b, case.modulus))
        .collect::<Vec<_>>();
    python_modint_oracle_lines(&lines)
}

fn python_modint_constructor_oracle(cases: &[ModIntConstructorCase]) -> Option<Vec<Value>> {
    let lines = cases
        .iter()
        .map(|case| format!("construct {} 0 {}", case.value, case.modulus))
        .collect::<Vec<_>>();
    python_modint_oracle_lines(&lines)
}

/// `SEMA_W2_PYTHON` selects here too, ahead of `SEMA_PYTHON`; the script below
/// re-asserts the CPython 3.12.12 pin, so an override naming some other
/// interpreter fails loudly rather than quietly comparing against the wrong
/// upstream.
fn python_modint_oracle_lines(cases: &[String]) -> Option<Vec<Value>> {
    let Some(python) = oracle_python(&[]) else {
        assert!(
            !common::require_parity(),
            "SEMA_PYTHON must name the pinned CPython 3.12.12 oracle"
        );
        eprintln!("MODINT-EVIDENCE: skipped because SEMA_PYTHON is unset outside release mode");
        return None;
    };
    let script = r#"import json,sys
expected=(3,12,12)
actual=sys.version_info[:3]
if sys.implementation.name != 'cpython' or actual != expected:
    raise SystemExit(f'expected CPython {expected}, got {sys.implementation.name} {actual}')
print('PYTHON\t'+'.'.join(map(str,actual))+'\t'+sys.executable)
for line in sys.stdin:
    op, a, b, modulus = line.split()
    a, b, modulus = int(a), int(b), int(modulus)
    if op == 'construct': result = a
    elif op == 'add': result = a + b
    elif op == 'sub': result = a - b
    elif op == 'mul': result = a * b
    elif op == 'div': result = a * pow(b, -1, modulus)
    else: result = pow(a, b, modulus)
    payload={'$sema.codec':1,'$sema.type':'modint','$sema.value':{'value':str(result % modulus),'modulus':str(modulus)}}
    print(json.dumps(payload,separators=(',',':'),sort_keys=True))
"#;
    let mut child = Command::new(&python)
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("failed to execute Python modint oracle: {error}"));
    {
        let stdin = child.stdin.as_mut().unwrap();
        for case in cases {
            writeln!(stdin, "{case}").unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "Python modint oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut lines = stdout.lines();
    let header = lines.next().unwrap().split('\t').collect::<Vec<_>>();
    assert_eq!(header.len(), 3, "invalid CPython evidence header");
    assert_eq!(&header[..2], ["PYTHON", "3.12.12"]);
    let expected = lines
        .map(|line| sema_runtime::parse_json(line).expect("oracle emitted invalid tagged JSON"))
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), cases.len());
    eprintln!(
        "MODINT-EVIDENCE: python={} executable={} cases={} comparator=structural-canonical",
        header[1],
        header[2],
        cases.len()
    );
    Some(expected)
}

fn decimal_text(value: i64, scale: usize) -> String {
    let negative = value < 0;
    let mut digits = value.unsigned_abs().to_string();
    if scale != 0 {
        if digits.len() <= scale {
            digits.insert_str(0, &"0".repeat(scale + 1 - digits.len()));
        }
        digits.insert(digits.len() - scale, '.');
    }
    if negative {
        digits.insert(0, '-');
    }
    digits
}

fn decimal_case_expression(case: &DecimalCase) -> String {
    let constructor = |value: &str| {
        format!(
            "decimal(\"{value}\", precision={}, rounding=\"{}\")",
            case.precision, case.rounding
        )
    };
    let a = constructor(&case.a);
    let b = constructor(&case.b);
    match case.op {
        "add" => format!("{a} + {b}"),
        "sub" => format!("{a} - {b}"),
        "mul" => format!("{a} * {b}"),
        "div" => format!("{a} / {b}"),
        "pow" => format!("{a} ** {}", case.exponent),
        _ => unreachable!(),
    }
}

fn python_decimal_oracle(cases: &[DecimalCase]) -> Option<Vec<String>> {
    let Some(python) = oracle_python(&[]) else {
        assert!(
            !common::require_parity(),
            "{}",
            common::unconfigured_cause(Some(W2_PYTHON_VAR))
        );
        return None;
    };
    let script = r#"import decimal, sys
roundings = {'half_even': decimal.ROUND_HALF_EVEN, 'half_up': decimal.ROUND_HALF_UP}
for line in sys.stdin:
    op, a_text, b_text, exponent, precision, rounding = line.split()
    with decimal.localcontext() as context:
        context.prec = int(precision)
        context.rounding = roundings[rounding]
        a, b = decimal.Decimal(a_text), decimal.Decimal(b_text)
        if op == 'add': result = a + b
        elif op == 'sub': result = a - b
        elif op == 'mul': result = a * b
        elif op == 'div': result = a / b
        else: result = a ** int(exponent)
    text = format(result, 'f')
    if '.' in text: text = text.rstrip('0').rstrip('.')
    print('0' if text in ('', '-0') else text)
"#;
    let mut child = Command::new(&python)
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("failed to execute Python decimal oracle: {error}"));
    {
        let stdin = child.stdin.as_mut().unwrap();
        for case in cases {
            writeln!(
                stdin,
                "{} {} {} {} {} {}",
                case.op, case.a, case.b, case.exponent, case.precision, case.rounding
            )
            .unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "Python decimal oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    eprintln!(
        "DECIMAL-EVIDENCE: python=3.12.12 executable={} cases={}",
        python.display(),
        cases.len()
    );
    Some(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect(),
    )
}

#[test]
fn bounded_units_metadata_constants_and_uncertainty_cross_both_engines() {
    let source = r#"def main() -> any !{}:
    force = Quantity(2.0, "N")
    energy = force * Quantity(3.0, "m")
    bounds = quantity_uncertainty(Quantity(10.0, "m"), Quantity(-0.1, "m"))
    return [
        dimension(Quantity(1.0, "km")),
        dimension("N"),
        dimension_check(energy, "J"),
        dimension_check("J", "N*m"),
        simplify_unit(physical_constant("c_light")),
        physical_constant("c_light").value_in("m*s^-1"),
        unit_prefix("k"),
        bounds[0].value_in("m"),
        bounds[1].value_in("m"),
        len(base_units()),
        len(derived_units()),
    ]
"#;
    for vm in [false, true] {
        let values = list(run(source, vm).unwrap());
        assert_eq!(list(values[0].clone()).len(), 7);
        assert_eq!(
            list(values[0].clone())
                .iter()
                .map(Value::as_i64_exact)
                .collect::<Vec<_>>(),
            [
                Some(1),
                Some(0),
                Some(0),
                Some(0),
                Some(0),
                Some(0),
                Some(0)
            ]
        );
        assert_eq!(
            list(values[1].clone())
                .iter()
                .map(Value::as_i64_exact)
                .collect::<Vec<_>>(),
            [
                Some(1),
                Some(1),
                Some(-2),
                Some(0),
                Some(0),
                Some(0),
                Some(0)
            ]
        );
        assert!(values[2].truthy());
        assert!(values[3].truthy());
        assert_eq!(values[4].text(), "m/s");
        assert_eq!(values[5].as_f64(), Some(299_792_458.0));
        assert_eq!(values[6].as_f64(), Some(1_000.0));
        close(values[7].as_f64().unwrap(), 9.9);
        close(values[8].as_f64().unwrap(), 10.1);
        assert_eq!(values[9].as_i64_exact(), Some(7));
        // The 22 coherent SI derived units minus degree Celsius (affine).
        assert_eq!(values[10].as_i64_exact(), Some(21));
    }
}

#[test]
fn bounded_units_fail_typed_in_both_engines() {
    for (call, kind) in [
        ("dimension(1)", "TypeError"),
        ("dimension(\"m**s\")", "UnitError"),
        ("unit_prefix(\"not-a-prefix\")", "DomainError"),
        ("physical_constant(\"not-a-constant\")", "DomainError"),
        (
            "quantity_uncertainty(Quantity(1.0, \"m\"), Quantity(0.1, \"s\"))",
            "DimensionError",
        ),
        // A unit expression is bounded at 16 factors (sema_syntax::units).
        (
            "dimension(\"m*m*m*m*m*m*m*m*m*m*m*m*m*m*m*m*m\")",
            "ResourceLimit",
        ),
    ] {
        for vm in [false, true] {
            let error = expression(call, vm).unwrap_err();
            assert!(error.contains(kind), "{call}: {error}");
        }
    }
}
