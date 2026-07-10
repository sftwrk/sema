//! Equation scientific-unary parity: numeric shapes, checked real domains,
//! exact/formal symbolic values, and forward-mode derivatives.

use std::process::Command;

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, MathExpr};
use sema_math::{EvalCtx, MathError, MathValue};

const UNARY_NAMES: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "asinh", "acosh", "atanh",
    "exp", "exp2", "expm1", "log", "ln", "log2", "log10", "log1p", "sqrt", "cbrt", "abs", "fabs",
    "sign", "sgn", "recip", "degrees", "rad2deg", "radians", "deg2rad", "erf", "erfc", "gamma",
    "lgamma",
];

fn expression(source: &str) -> MathExpr {
    let module =
        sema_core::parser::parse(&format!("equation probe() -> f64:\n    return {source}\n"))
            .expect("parse equation expression");
    let equation = module
        .decls
        .into_iter()
        .find_map(|declaration| match declaration.kind {
            DeclKind::Equation(equation) => Some(*equation),
            _ => None,
        })
        .expect("equation declaration");
    equation
        .body
        .into_iter()
        .find_map(|item| match item.kind {
            EqItemKind::Return(expression) => Some(expression),
            _ => None,
        })
        .expect("return expression")
}

fn eval(source: &str, variables: &[(&str, MathValue)]) -> Result<MathValue, MathError> {
    let mut context = EvalCtx::new();
    for (name, value) in variables {
        context.set_var(name, value.clone());
    }
    context.eval(&expression(source))
}

fn expect_error(result: Result<MathValue, MathError>) -> MathError {
    match result {
        Err(error) => error,
        Ok(value) => panic!("expected error, got {}", value.display()),
    }
}

fn number(source: &str, x: f64) -> f64 {
    eval(source, &[("x", MathValue::Num(x))])
        .expect("numeric equation result")
        .as_f64()
        .expect("scalar")
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    let scale = actual.abs().max(expected.abs()).max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance * scale,
        "{actual} != {expected} (tolerance {tolerance})"
    );
}

fn python_values(expressions: &[&str]) -> Vec<f64> {
    let script = format!(
        "import math\n{}",
        expressions
            .iter()
            .map(|expression| format!("print(repr({expression}))"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let output = Command::new("python3")
        .args(["-c", &script])
        .output()
        .expect("python3 math oracle");
    assert!(
        output.status.success(),
        "Python oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("UTF-8 Python output")
        .lines()
        .map(|line| line.parse().expect("Python float"))
        .collect()
}

#[test]
fn constants_nested_parentheses_and_python_math_oracle_match() {
    close(
        eval(
            "sin((pi / 2.0)) + ln(exp(sqrt(((81.0))))) + cos(tau) + ln(e)",
            &[],
        )
        .unwrap()
        .as_f64()
        .unwrap(),
        12.0,
        2e-14,
    );

    let cases = [
        ("sin(0.25)", "math.sin(0.25)"),
        ("cos(0.25)", "math.cos(0.25)"),
        ("tan(0.25)", "math.tan(0.25)"),
        ("asin(0.25)", "math.asin(0.25)"),
        ("acos(0.25)", "math.acos(0.25)"),
        ("atan(0.25)", "math.atan(0.25)"),
        ("sinh(0.25)", "math.sinh(0.25)"),
        ("cosh(0.25)", "math.cosh(0.25)"),
        ("tanh(0.25)", "math.tanh(0.25)"),
        ("asinh(0.25)", "math.asinh(0.25)"),
        ("acosh(1.25)", "math.acosh(1.25)"),
        ("atanh(0.25)", "math.atanh(0.25)"),
        ("exp(0.25)", "math.exp(0.25)"),
        ("exp2(0.25)", "2.0 ** 0.25"),
        ("expm1(0.25)", "math.expm1(0.25)"),
        ("ln(1.25)", "math.log(1.25)"),
        ("log2(1.25)", "math.log2(1.25)"),
        ("log10(1.25)", "math.log10(1.25)"),
        ("log1p(0.25)", "math.log1p(0.25)"),
        ("sqrt(1.25)", "math.sqrt(1.25)"),
        (
            "cbrt(-8.0)",
            "math.copysign(abs(-8.0) ** (1.0 / 3.0), -8.0)",
        ),
        ("abs(-1.25)", "abs(-1.25)"),
        ("sign(-1.25)", "math.copysign(1.0, -1.25)"),
        ("recip(4.0)", "1.0 / 4.0"),
        ("degrees(0.25)", "math.degrees(0.25)"),
        ("radians(0.25)", "math.radians(0.25)"),
        ("erf(0.25)", "math.erf(0.25)"),
        ("erfc(0.25)", "math.erfc(0.25)"),
        ("gamma(4.5)", "math.gamma(4.5)"),
        ("lgamma(4.5)", "math.lgamma(4.5)"),
    ];
    let oracle_expressions = cases.iter().map(|(_, oracle)| *oracle).collect::<Vec<_>>();
    let expected = python_values(&oracle_expressions);
    for ((source, _), expected) in cases.into_iter().zip(expected) {
        close(
            eval(source, &[]).unwrap().as_f64().unwrap(),
            expected,
            3e-13,
        );
    }

    close(eval("log(e)", &[]).unwrap().as_f64().unwrap(), 1.0, 2e-14);
    close(eval("fabs(-2.0)", &[]).unwrap().as_f64().unwrap(), 2.0, 0.0);
    close(eval("sgn(-2.0)", &[]).unwrap().as_f64().unwrap(), -1.0, 0.0);
    close(
        eval("rad2deg(pi)", &[]).unwrap().as_f64().unwrap(),
        180.0,
        2e-14,
    );
    close(
        eval("deg2rad(180.0)", &[]).unwrap().as_f64().unwrap(),
        std::f64::consts::PI,
        2e-14,
    );
}

#[test]
fn vectors_and_matrices_preserve_shape_and_report_failing_index() {
    let vector = eval(
        "sin(v)",
        &[(
            "v",
            MathValue::Vector(vec![0.0, std::f64::consts::FRAC_PI_2]),
        )],
    )
    .unwrap();
    assert_eq!(vector.as_vector(), Some(vec![0.0, 1.0]));

    let matrix = eval(
        "expm1(m)",
        &[(
            "m",
            MathValue::Matrix {
                rows: 2,
                cols: 2,
                data: vec![0.0, 1.0, 2.0, 3.0],
            },
        )],
    )
    .unwrap();
    match matrix {
        MathValue::Matrix { rows, cols, data } => {
            assert_eq!((rows, cols), (2, 2));
            for (actual, input) in data.into_iter().zip([0.0_f64, 1.0, 2.0, 3.0]) {
                close(actual, input.exp_m1(), 2e-14);
            }
        }
        other => panic!("expected matrix, got {}", other.type_name()),
    }

    let error = expect_error(eval(
        "sqrt(v)",
        &[("v", MathValue::Vector(vec![4.0, -1.0, 9.0]))],
    ));
    assert!(matches!(error, MathError::DomainError { .. }));
    assert!(error.to_string().contains("element 1"), "{error}");

    let error = expect_error(eval(
        "recip(m)",
        &[(
            "m",
            MathValue::Matrix {
                rows: 1,
                cols: 2,
                data: vec![2.0, 0.0],
            },
        )],
    ));
    assert!(error.to_string().contains("element 1"), "{error}");
}

#[test]
fn arity_and_real_domain_fail_loudly() {
    for name in UNARY_NAMES {
        for source in [format!("{name}()"), format!("{name}(1.0, 2.0)")] {
            let error = expect_error(eval(&source, &[]));
            assert!(
                matches!(error, MathError::DomainError { .. }),
                "{source}: {error}"
            );
            assert!(
                error.to_string().contains("exactly one"),
                "{source}: {error}"
            );
        }
    }

    for source in [
        "sqrt(-1.0)",
        "ln(0.0)",
        "log2(-1.0)",
        "log10(0.0)",
        "log1p(-1.0)",
        "asin(2.0)",
        "acos(-2.0)",
        "acosh(0.5)",
        "atanh(1.0)",
        "recip(0.0)",
        "exp(1000.0)",
        "gamma(0.0)",
        "lgamma(-1.0)",
    ] {
        assert!(
            matches!(eval(source, &[]), Err(MathError::DomainError { .. })),
            "{source} must be a typed real-domain error"
        );
    }
}

#[test]
fn symbolic_inputs_stay_exact_or_formal() {
    for name in UNARY_NAMES {
        let value = eval(&format!("{name}(\"x\")"), &[]).unwrap();
        assert!(
            matches!(value, MathValue::Sym(_)),
            "{name}: {}",
            value.display()
        );
    }
    assert_eq!(eval("log(\"x\")", &[]).unwrap().display(), "ln(x)");
    assert_eq!(eval("fabs(\"x\")", &[]).unwrap().display(), "abs(x)");
    assert_eq!(eval("sqrt(sym(4))", &[]).unwrap().display(), "2");
    let exact_sine = eval("sin(sym(1))", &[]).unwrap();
    assert!(matches!(exact_sine, MathValue::Sym(_)));
    assert_eq!(exact_sine.display(), "sin(1)");
    let cbrt_derivative = eval("diff(cbrt(\"x\"), \"x\")", &[]).unwrap();
    match cbrt_derivative {
        MathValue::Sym(value) => close(
            value
                .eval(&[("x".to_string(), -8.0)].into_iter().collect())
                .unwrap(),
            1.0 / 12.0,
            2e-14,
        ),
        other => panic!("expected formal cbrt derivative, got {}", other.type_name()),
    }
    assert!(matches!(
        eval("asin(sym(2))", &[]),
        Err(MathError::DomainError { .. })
    ));
}

#[test]
fn supported_symbolic_derivatives_match_forward_ad() {
    let cases = [
        ("sin", 0.3),
        ("cos", 0.3),
        ("tan", 0.3),
        ("asin", 0.3),
        ("acos", 0.3),
        ("atan", 0.3),
        ("sinh", 0.3),
        ("cosh", 0.3),
        ("tanh", 0.3),
        ("asinh", 0.3),
        ("acosh", 1.5),
        ("atanh", 0.3),
        ("exp", 0.3),
        ("exp2", 0.3),
        ("expm1", 0.3),
        ("ln", 1.3),
        ("log2", 1.3),
        ("log10", 1.3),
        ("log1p", 0.3),
        ("sqrt", 1.3),
        ("cbrt", -8.0),
        ("recip", 1.3),
    ];
    for (name, point) in cases {
        let symbolic = eval(&format!("diff({name}(\"x\"), \"x\")"), &[]).unwrap();
        let MathValue::Sym(symbolic) = symbolic else {
            panic!("{name} derivative did not stay symbolic")
        };
        let actual = symbolic
            .eval(&[("x".to_string(), point)].into_iter().collect())
            .unwrap();
        close(actual, number(&format!("d/dx {name}(x)"), point), 2e-13);
    }
}

#[test]
fn forward_ad_matches_central_finite_differences() {
    let cases = [
        ("sin(x)", 0.3),
        ("cos(x)", 0.3),
        ("tan(x)", 0.3),
        ("asin(x)", 0.3),
        ("acos(x)", 0.3),
        ("atan(x)", 0.3),
        ("sinh(x)", 0.3),
        ("cosh(x)", 0.3),
        ("tanh(x)", 0.3),
        ("asinh(x)", 0.3),
        ("acosh(x)", 1.5),
        ("atanh(x)", 0.3),
        ("exp(x)", 0.3),
        ("exp2(x)", 0.3),
        ("expm1(x)", 0.3),
        ("ln(x)", 1.3),
        ("log2(x)", 1.3),
        ("log10(x)", 1.3),
        ("log1p(x)", 0.3),
        ("sqrt(x)", 1.3),
        ("cbrt(x)", 1.3),
        ("abs(x)", -1.3),
        ("sign(x)", 1.3),
        ("recip(x)", 1.3),
        ("degrees(x)", 0.3),
        ("radians(x)", 0.3),
        ("erf(x)", 0.3),
        ("erfc(x)", 0.3),
    ];
    let step = 1e-6;
    for (source, point) in cases {
        let derivative = number(&format!("d/dx ({source})"), point);
        let finite_difference =
            (number(source, point + step) - number(source, point - step)) / (2.0 * step);
        close(derivative, finite_difference, 3e-6);
    }
    close(number("∇sin(x)", 0.3), 0.3_f64.cos(), 2e-14);
}

#[test]
fn unsupported_or_singular_derivatives_are_typed() {
    for source in [
        "d/dx gamma(x)",
        "d/dx lgamma(x)",
        "d/dx abs(x)",
        "d/dx sign(x)",
        "d/dx sqrt(x)",
        "d/dx cbrt(x)",
    ] {
        let point = if source.contains("gamma") { 2.5 } else { 0.0 };
        assert!(
            matches!(
                eval(source, &[("x", MathValue::Num(point))]),
                Err(MathError::NotDifferentiable { .. })
            ),
            "{source} must fail as NotDifferentiable"
        );
    }
    assert!(matches!(
        eval("d/dx sin(x, x)", &[("x", MathValue::Num(0.3))]),
        Err(MathError::DomainError { .. })
    ));
}
