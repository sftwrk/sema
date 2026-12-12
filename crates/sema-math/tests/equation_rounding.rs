//! Equation rounding gate. Oracle: CPython `Fraction`/f64 bit patterns via one
//! operator-named interpreter subprocess (`SEMA_PYTHON`). There is no
//! compiled-in interpreter path: the gate skips when none is named and fails
//! when one is named but unusable. `SEMA_REQUIRE_PYTHON_PARITY=1`, which the
//! release gate sets, refuses the skip.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, MathExpr};
use sema_core::parser;
use sema_math::{EvalCtx, MathError, MathValue};

#[macro_use]
mod common;

/// The probe calling `name(input)`; panics when the fixture does not parse.
fn probe_expression(name: &str) -> MathExpr {
    let module = parser::parse(&format!(
        "equation probe() -> any:\n    return {name}(input)\n"
    ))
    .expect("parse rounding probe");
    module
        .decls
        .into_iter()
        .find_map(|declaration| match declaration.kind {
            DeclKind::Equation(equation) => {
                equation.body.into_iter().find_map(|item| match item.kind {
                    EqItemKind::Return(expression) => Some(expression),
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("rounding probe return")
}

fn call(name: &str, value: MathValue) -> Result<MathValue, MathError> {
    let expression = probe_expression(name);
    let mut context = EvalCtx::new();
    context.set_var("input", value);
    context.eval(&expression)
}

fn rational(numerator: i64, denominator: i64) -> MathValue {
    MathValue::exact(num_rational::BigRational::new(
        numerator.into(),
        denominator.into(),
    ))
}

fn canonical_exact(value: &MathValue) -> String {
    match value {
        MathValue::Int(value) => format!("{value}/1"),
        MathValue::Exact(value) => format!("{}/{}", value.numer(), value.denom()),
        other => panic!("expected exact rounding result, got {other:?}"),
    }
}

const ORACLE_SCRIPT: &str = r#"
import math
import struct
import sys
from fractions import Fraction

print("PYTHON " + sys.version.split()[0], flush=True)
for line in sys.stdin:
    kind, op, *fields = line.split()
    if kind == "Q":
        value = Fraction(int(fields[0]), int(fields[1]))
        if op == "floor": result = Fraction(math.floor(value))
        elif op == "ceil": result = Fraction(math.ceil(value))
        elif op == "round": result = Fraction(round(value))
        elif op == "trunc": result = Fraction(math.trunc(value))
        elif op == "fract": result = value - math.trunc(value)
        print(f"Q {result.numerator}/{result.denominator}", flush=True)
    else:
        value = struct.unpack(">d", int(fields[0], 16).to_bytes(8, "big"))[0]
        if op == "fract":
            result = math.modf(value)[0]
            bits = int.from_bytes(struct.pack(">d", result), "big")
            print(f"B {bits:016x}", flush=True)
        elif op == "floor": print(f"I {math.floor(value)}", flush=True)
        elif op == "ceil": print(f"I {math.ceil(value)}", flush=True)
        elif op == "round": print(f"I {round(value)}", flush=True)
        elif op == "trunc": print(f"I {math.trunc(value)}", flush=True)
"#;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D049BB133111EB);
        value ^ (value >> 31)
    }
}

#[test]
fn rounding_preserves_containers_and_tensor_shapes() {
    let list = MathValue::List(vec![
        rational(7, 2),
        MathValue::Tuple(vec![rational(-5, 2), MathValue::Num(3.5)]),
        MathValue::List(Vec::new()),
    ]);
    assert_eq!(call("round", list).unwrap().display(), "[4, (-2, 4), []]");

    let vector = call("floor", MathValue::Vector(vec![1.9, -1.1])).unwrap();
    assert!(matches!(vector, MathValue::Vector(ref values) if values == &[1.0, -2.0]));

    let matrix = call(
        "fract",
        MathValue::Matrix {
            rows: 2,
            cols: 2,
            data: vec![1.25, -1.25, 2.5, -2.5],
        },
    )
    .unwrap();
    assert!(matches!(
        matrix,
        MathValue::Matrix { rows: 2, cols: 2, ref data }
            if data == &[0.25, -0.25, 0.5, -0.5]
    ));
}

#[test]
fn float_fractional_part_preserves_signed_zero() {
    let MathValue::Num(value) = call("fract", MathValue::Num(-0.0)).unwrap() else {
        panic!("fract(-0.0) must stay a float");
    };
    assert_eq!(value.to_bits(), (-0.0f64).to_bits());
    let MathValue::Vector(values) = call("fract", MathValue::Vector(vec![-0.0])).unwrap() else {
        panic!("tensor-style fract(-0.0) must stay a vector");
    };
    assert_eq!(values[0].to_bits(), (-0.0f64).to_bits());
}

#[test]
fn rounding_preserves_solver_evidence_and_records_the_transform() {
    let result = call(
        "ceil",
        MathValue::Approx {
            value: Box::new(MathValue::Num(1.25)),
            residual: 1e-9,
            converged: true,
            method: "rk45".into(),
            iterations: 7,
        },
    )
    .unwrap();
    let MathValue::Approx {
        value,
        residual,
        converged,
        method,
        iterations,
    } = result
    else {
        panic!("rounded Approx must retain evidence");
    };
    assert!(matches!(*value, MathValue::Int(2)));
    assert_eq!(residual, 1e-9);
    assert!(converged);
    assert_eq!(method, "rk45->ceil");
    assert_eq!(iterations, 7);
}

#[test]
fn nonfinite_shape_and_work_failures_are_typed() {
    let error = call("floor", MathValue::Vector(vec![1.0, f64::INFINITY])).unwrap_err();
    assert!(matches!(error, MathError::NonFinite { ref what } if what.contains("floor[1]")));

    let error = call(
        "round",
        MathValue::Matrix {
            rows: 2,
            cols: 2,
            data: vec![1.0],
        },
    )
    .unwrap_err();
    assert!(matches!(error, MathError::ShapeError { .. }));

    let error = call("trunc", MathValue::Vector(vec![0.0; 1_000_000])).unwrap_err();
    assert!(matches!(error, MathError::ResourceLimit { .. }));

    let boundary = call("trunc", MathValue::Vector(vec![0.0; 999_999])).unwrap();
    assert!(matches!(boundary, MathValue::Vector(ref values) if values.len() == 999_999));

    let mut nested = MathValue::Int(1);
    for _ in 0..128 {
        nested = MathValue::List(vec![nested]);
    }
    assert!(call("fract", nested.clone()).is_ok());
    let error = call("fract", MathValue::List(vec![nested])).unwrap_err();
    assert!(matches!(error, MathError::ResourceLimit { .. }));

    let oversized = num_rational::BigRational::from_integer(num_bigint::BigInt::from(1) << 16_384);
    let error = call("floor", MathValue::Exact(oversized)).unwrap_err();
    assert!(matches!(error, MathError::ResourceLimit { .. }));
}

#[test]
fn pinned_cpython_fraction_and_f64_bit_oracle() {
    let python = PathBuf::from(oracle_or_skip!(None, &[]));
    let operations = ["floor", "ceil", "round", "trunc", "fract"];
    let mut rng = Rng(0x5EED_2026_0712);
    let mut exacts = vec![
        num_rational::BigRational::new(1.into(), 2.into()),
        num_rational::BigRational::new((-1).into(), 2.into()),
        num_rational::BigRational::new(9_007_199_254_740_993i64.into(), 2.into()),
        num_rational::BigRational::new(i64::MAX.into(), 97.into()),
        num_rational::BigRational::new(i64::MIN.into(), 97.into()),
    ];
    while exacts.len() < 64 {
        let numerator = rng.next() as i64;
        let denominator = (rng.next() % 1_000_003 + 1) as i64;
        exacts.push(num_rational::BigRational::new(
            numerator.into(),
            denominator.into(),
        ));
    }
    let mut floats = vec![
        0.0,
        -0.0,
        f64::from_bits(1),
        f64::from_bits((1u64 << 63) | 1),
        0.5,
        -0.5,
        1.5,
        2.5,
        -1.5,
        -2.5,
        (1u64 << 52) as f64 + 0.5,
        (1u64 << 53) as f64,
        f64::MAX,
        -f64::MAX,
    ];
    while floats.len() < 64 {
        let value = f64::from_bits(rng.next());
        if value.is_finite() {
            floats.push(value);
        }
    }

    let mut child = Command::new(&python)
        .arg("-c")
        .arg(ORACLE_SCRIPT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pinned CPython rounding oracle");
    {
        let input = child.stdin.as_mut().expect("oracle stdin");
        for operation in operations {
            for value in &exacts {
                writeln!(input, "Q {operation} {} {}", value.numer(), value.denom()).unwrap();
            }
            for value in &floats {
                writeln!(input, "F {operation} {:016x}", value.to_bits()).unwrap();
            }
        }
    }
    let output = child.wait_with_output().expect("rounding oracle output");
    assert!(
        output.status.success(),
        "rounding oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("oracle UTF-8");
    let mut lines = stdout.lines();
    let version = lines.next().expect("oracle version");
    assert!(
        version.starts_with("PYTHON 3.12."),
        "rounding oracle requires CPython 3.12.x, got {version}"
    );
    let verdicts = lines.collect::<Vec<_>>();
    assert_eq!(
        verdicts.len(),
        operations.len() * (exacts.len() + floats.len())
    );

    let mut verdict = 0;
    for operation in operations {
        for value in &exacts {
            let expected = verdicts[verdict]
                .strip_prefix("Q ")
                .expect("exact oracle verdict");
            verdict += 1;
            let actual = call(operation, MathValue::exact(value.clone())).unwrap();
            assert_eq!(canonical_exact(&actual), expected, "{operation}({value})");
        }
        for value in &floats {
            let expected = verdicts[verdict];
            verdict += 1;
            let actual = call(operation, MathValue::Num(*value)).unwrap();
            if operation == "fract" {
                let MathValue::Num(actual) = actual else {
                    panic!("fract({value:?}) did not return float");
                };
                let expected = u64::from_str_radix(
                    expected.strip_prefix("B ").expect("float-bit verdict"),
                    16,
                )
                .unwrap();
                assert_eq!(actual.to_bits(), expected, "fract({value:?})");
            } else {
                let expected = format!(
                    "{}/1",
                    expected.strip_prefix("I ").expect("integer oracle verdict")
                );
                assert_eq!(canonical_exact(&actual), expected, "{operation}({value:?})");
            }
        }
    }
    assert_eq!(verdict, 640);
}
