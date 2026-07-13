//! Scientific stdlib scalar/tensor dispatch and Python-oracle parity.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(body: &str) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("scientific-stdlib")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!("import math\n\ndef main() -> any !{{}}:\n    return {body}\n"),
    )
    .unwrap();
    sema_runtime::run_project(&root).map(|outcome| outcome.main_result.display())
}

fn close(actual: f64, expected: f64) {
    let scale = 1.0_f64.max(actual.abs()).max(expected.abs());
    assert!(
        (actual - expected).abs() <= 2e-14 * scale,
        "{actual} != {expected}"
    );
}

fn python(expression: &str) -> String {
    let output = Command::new("python3")
        .arg("-c")
        .arg(format!("import math; print({expression})"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "Python oracle failed for {expression}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn python_float(expression: &str) -> f64 {
    python(expression).parse().unwrap()
}

fn assert_tensor_matches(expression: &str, expected: &[f64]) {
    let expected = expected
        .iter()
        .map(|value| format!("{value:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    let residual = run(&format!(
        "sum(({expression} - tensor([{expected}])) ** 2.0)"
    ))
    .unwrap()
    .parse::<f64>()
    .unwrap();
    assert!(residual <= 1e-28, "elementwise residual {residual}");
}

#[test]
fn constants_and_deeply_nested_parentheses_are_correct() {
    let value = run(
        "math.sin((math.pi / 2.0)) + math.log(math.exp(math.sqrt(((81.0))))) + math.cos(math.tau) + math.log(math.e)",
    )
    .unwrap()
    .parse::<f64>()
    .unwrap();
    close(value, 12.0);
}

#[test]
fn elementary_and_special_functions_match_python_math() {
    let cases = [
        ("sin", 0.25),
        ("cosh", 0.25),
        ("asinh", 0.25),
        ("expm1", 0.25),
        ("log1p", 0.25),
        ("cbrt", 8.0),
        ("erf", 0.25),
        ("erfc", 0.25),
        ("gamma", 4.5),
        ("lgamma", 4.5),
        ("degrees", 0.25),
        ("radians", 0.25),
    ];
    for (name, input) in cases {
        let actual = run(&format!("math.{name}({input})"))
            .unwrap()
            .parse::<f64>()
            .unwrap();
        let expected = python_float(&format!("math.{name}({input:?})"));
        close(actual, expected);
    }
}

#[test]
fn binary_functions_match_python_math() {
    let cases = [
        ("atan2", 0.75, -0.25),
        ("atan2", -0.0, -0.0),
        ("hypot", 3.0, 4.0),
        ("copysign", 3.0, -0.0),
        ("copysign", 0.0, -1.0),
        ("pow", 2.0, 10.5),
        ("pow", -2.0, 3.0),
        ("fmod", -7.5, 2.0),
        ("fmod", -0.0, 3.0),
        ("remainder", 7.0, 2.0),
        ("remainder", -6.0, 3.0),
        ("nextafter", 1.0, 2.0),
        ("nextafter", 0.0, -1.0),
        ("log", 81.0, 3.0),
        ("log", 0.5, 2.0),
    ];
    for (name, left, right) in cases {
        let actual = run(&format!("math.{name}({left:?}, {right:?})"))
            .unwrap()
            .parse::<f64>()
            .unwrap();
        let expected = python_float(&format!("math.{name}({left:?}, {right:?})"));
        close(actual, expected);
        assert_eq!(actual.is_sign_negative(), expected.is_sign_negative());
    }
}

#[test]
fn binary_functions_share_numpy_trailing_axis_broadcast() {
    let pairs = [(0.0, 1.0), (1.0, 1.0), (-1.0, -1.0)];
    assert_tensor_matches(
        "math.atan2(tensor([0.0, 1.0, -1.0]), tensor([1.0, 1.0, -1.0]))",
        &pairs
            .iter()
            .map(|(left, right)| python_float(&format!("math.atan2({left}, {right})")))
            .collect::<Vec<_>>(),
    );
    assert_tensor_matches(
        "math.hypot(tensor([3.0, 5.0, 8.0]), 4.0)",
        &[3.0, 5.0, 8.0]
            .iter()
            .map(|left| python_float(&format!("math.hypot({left}, 4.0)")))
            .collect::<Vec<_>>(),
    );
    assert_tensor_matches(
        "math.pow(2.0, tensor([0.0, 1.0, 4.0]))",
        &[0.0, 1.0, 4.0]
            .iter()
            .map(|right| python_float(&format!("math.pow(2.0, {right})")))
            .collect::<Vec<_>>(),
    );
    for (expression, function, pairs) in [
        (
            "math.copysign(tensor([2.0, -3.0]), tensor([-1.0, 1.0]))",
            "copysign",
            vec![(2.0, -1.0), (-3.0, 1.0)],
        ),
        (
            "math.fmod(tensor([-7.5, 7.5]), 2.0)",
            "fmod",
            vec![(-7.5, 2.0), (7.5, 2.0)],
        ),
        (
            "math.remainder(7.0, tensor([2.0, 4.0]))",
            "remainder",
            vec![(7.0, 2.0), (7.0, 4.0)],
        ),
        (
            "math.nextafter(tensor([0.0, 1.0]), tensor([1.0, 0.0]))",
            "nextafter",
            vec![(0.0, 1.0), (1.0, 0.0)],
        ),
        (
            "math.log(tensor([8.0, 81.0]), tensor([2.0, 3.0]))",
            "log",
            vec![(8.0, 2.0), (81.0, 3.0)],
        ),
    ] {
        assert_tensor_matches(
            expression,
            &pairs
                .iter()
                .map(|(left, right)| python_float(&format!("math.{function}({left:?}, {right:?})")))
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(
        run("shape(math.hypot(tensor([[3.0], [4.0]]), 1.0))").unwrap(),
        "[2, 1]"
    );

    assert_eq!(
        run("shape(math.hypot(tensor([[1.0, 2.0]]), tensor([1.0, 2.0])))").unwrap(),
        "[1, 2]"
    );
    let error = run("math.hypot(tensor([[1.0, 2.0, 3.0]]), tensor([1.0, 2.0]))").unwrap_err();
    assert!(error.contains("ShapeError"), "{error}");
    assert!(error.contains("[1, 3]") && error.contains("[2]"), "{error}");
}

#[test]
fn binary_domain_division_and_boundary_semantics_are_explicit() {
    let domain = run("math.pow(tensor([4.0, -1.0]), 0.5)").unwrap_err();
    assert!(domain.contains("DomainError"), "{domain}");
    assert!(domain.contains("element 1"), "{domain}");

    let log_domain = run("math.log(tensor([8.0, 0.0]), 2.0)").unwrap_err();
    assert!(log_domain.contains("DomainError"), "{log_domain}");
    assert!(log_domain.contains("element 1"), "{log_domain}");

    let division = run("math.remainder(tensor([3.0, 4.0]), tensor([2.0, 0.0]))").unwrap_err();
    assert!(division.contains("DivisionByZero"), "{division}");
    assert!(division.contains("element 1"), "{division}");

    let overflow = run("math.hypot(1.7976931348623157e308, 1.7976931348623157e308)").unwrap_err();
    assert!(overflow.contains("DomainError"), "{overflow}");

    let smallest = run("math.nextafter(0.0, 1.0)")
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert_eq!(smallest.to_bits(), 1);
    assert!(run("math.fmod(math.nan, 1.0)")
        .unwrap()
        .parse::<f64>()
        .unwrap()
        .is_nan());
    assert!(run("math.nextafter(1.7976931348623157e308, math.inf)")
        .unwrap()
        .parse::<f64>()
        .unwrap()
        .is_infinite());
}

#[test]
fn checked_integer_math_matches_python_within_i64() {
    let cases = [
        "factorial(20)",
        "comb(66, 33)",
        "comb(3, 4)",
        "perm(20, 19)",
        "perm(10)",
        "perm(3, 4)",
        "gcd(-84, 30)",
        "gcd()",
        "lcm(-21, 6)",
        "lcm()",
        "isqrt(9223372036854775807)",
    ];
    for expression in cases {
        assert_eq!(
            run(&format!("math.{expression}")).unwrap(),
            python(&format!("math.{expression}")),
            "math.{expression}"
        );
    }
    let combinations = (0..=30)
        .flat_map(|n| (0..=n).map(move |k| format!("comb({n}, {k})")))
        .collect::<Vec<_>>();
    let sema_calls = combinations
        .iter()
        .map(|expression| format!("math.{expression}"))
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(
        run(&format!("[{sema_calls}]")).unwrap(),
        python(&format!("[{sema_calls}]"))
    );
    assert_eq!(run("math.lcm(-9223372036854775807 - 1, 0)").unwrap(), "0");
}

#[test]
fn checked_integer_math_rejects_domain_type_arity_and_overflow_errors() {
    for expression in [
        "math.factorial(-1)",
        "math.comb(4, -1)",
        "math.perm(-1)",
        "math.isqrt(-1)",
    ] {
        let error = run(expression).unwrap_err();
        assert!(error.contains("DomainError"), "{expression}: {error}");
    }
    for expression in [
        "math.factorial(21)",
        "math.comb(67, 33)",
        "math.perm(21)",
        "math.lcm(9223372036854775807, 2)",
        "math.gcd(-9223372036854775807 - 1)",
    ] {
        let error = run(expression).unwrap_err();
        assert!(error.contains("OverflowError"), "{expression}: {error}");
    }
    for expression in ["math.factorial()", "math.comb(4)", "math.isqrt(4, 5)"] {
        let error = run(expression).unwrap_err();
        assert!(error.contains("TypeError"), "{expression}: {error}");
    }
    let error = run("math.factorial(3.0)").unwrap_err();
    assert!(error.contains("TypeError"), "{error}");
    let error = run("math.hypot(3.0, \"4\")").unwrap_err();
    assert!(error.contains("TypeError"), "{error}");
}

#[test]
fn scalar_rounding_returns_checked_integers_and_uses_ties_to_even() {
    for (expression, expected) in [
        ("round(2.5)", "2"),
        ("round(3.5)", "4"),
        ("floor(-1.25)", "-2"),
        ("ceil(-1.25)", "-1"),
        ("math.floor(1.75)", "1"),
        ("math.ceil(1.25)", "2"),
        ("math.trunc(-1.75)", "-1"),
        ("math.round(-2.5)", "-2"),
    ] {
        assert_eq!(run(expression).unwrap(), expected, "{expression}");
    }
    assert_tensor_matches(
        "math.round(tensor([2.5, 3.5, -2.5, -3.5]))",
        &[2.0, 4.0, -2.0, -4.0],
    );
    assert!(run("math.floor(math.inf)")
        .unwrap_err()
        .contains("OverflowError"));
    assert!(run("math.round(math.nan)")
        .unwrap_err()
        .contains("DomainError"));
    assert!(run("round(2.0, ignored=1)")
        .unwrap_err()
        .contains("TypeError"));
}

#[test]
fn unary_functions_preserve_tensor_shape_and_apply_elementwise() {
    let input = "math.sin(tensor([[0.0, math.pi / 2.0], [math.pi, -math.pi / 2.0]]))";
    assert_eq!(run(&format!("shape({input})")).unwrap(), "[2, 2]");
    let error = run(&format!(
        "sum(({input} - tensor([[0.0, 1.0], [0.0, -1.0]])) ** 2.0)"
    ))
    .unwrap()
    .parse::<f64>()
    .unwrap();
    assert!(error <= 1e-30, "elementwise residual {error}");
}

#[test]
fn tensor_domain_errors_are_typed_and_indexed() {
    let error = run("math.sqrt(tensor([4.0, -1.0, 9.0]))").unwrap_err();
    assert!(error.contains("DomainError"), "{error}");
    assert!(error.contains("element 1"), "{error}");

    let error = run("max_abs(tensor([1.0, math.nan]))").unwrap_err();
    assert!(error.contains("DomainError"), "{error}");
    assert!(error.contains("element 1"), "{error}");

    let error = run("tensor([-1.0]) ** 0.5").unwrap_err();
    assert!(error.contains("DomainError"), "{error}");
    assert!(error.contains("element 0"), "{error}");

    let error = run("tensor([1e308]) * 1e308").unwrap_err();
    assert!(error.contains("OverflowError"), "{error}");
    assert!(error.contains("element 0"), "{error}");

    let sign = run("math.copysign(1.0, dot(tensor([]), tensor([])))")
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert_eq!(sign, 1.0);
}

#[test]
fn non_finite_domain_errors_do_not_escape_as_nan() {
    for expression in [
        "math.sin(math.inf)",
        "math.sqrt(-math.inf)",
        "math.acos(math.inf)",
        "math.fmod(math.inf, 2.0)",
    ] {
        let error = run(expression).unwrap_err();
        assert!(error.contains("DomainError"), "{expression}: {error}");
    }
    let error = run("math.sin(tensor([0.0, math.inf]))").unwrap_err();
    assert!(error.contains("DomainError"), "{error}");
    assert!(error.contains("element 1"), "{error}");

    assert!(run("math.sin(math.nan)")
        .unwrap()
        .parse::<f64>()
        .unwrap()
        .is_nan());
    assert!(run("clamp(math.nan, 0.0, 1.0)")
        .unwrap()
        .parse::<f64>()
        .unwrap()
        .is_nan());
}

#[test]
fn scientific_functions_reject_wrong_arity() {
    for expression in [
        "math.sin()",
        "math.sin(1.0, 2.0)",
        "math.atan2(1.0)",
        "math.hypot(1.0, 2.0, 3.0)",
        "math.log()",
        "math.log(1.0, 2.0, 3.0)",
    ] {
        let error = run(expression).unwrap_err();
        assert!(error.contains("TypeError"), "{error}");
    }
    let keyword = run("math.sin(1.0, ignored=2.0)").unwrap_err();
    assert!(keyword.contains("TypeError"), "{keyword}");
    assert!(keyword.contains("keyword"), "{keyword}");
}
