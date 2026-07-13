//! Equation exact-integer/rational acceptance gate (PRODUCTION-READINESS §2:
//! equation `MathKind::Int` arbitrary precision, exact decimal literals,
//! exact rounding). Oracle: CPython `int`/`fractions.Fraction` via one pinned
//! interpreter subprocess (`.venv/bin/python3`, python 3.x + sympy 1.14.0
//! environment; only the standard library is imported). A run that skips the
//! oracle is NOT green — the test fails closed when the interpreter is absent.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, EquationDef};
use sema_core::parser;
use sema_math::{EvalCtx, MathError, MathValue};

fn equation(src: &str) -> EquationDef {
    let module = parser::parse(src).expect("parse");
    for d in module.decls {
        if let DeclKind::Equation(eq) = d.kind {
            return *eq;
        }
    }
    panic!("no equation in source");
}

fn eval_expr(expr_src: &str) -> Result<MathValue, MathError> {
    let eq = equation(&format!(
        "equation probe() -> f64:\n    return {expr_src}\n"
    ));
    let mut ctx = EvalCtx::new();
    for item in &eq.body {
        if let EqItemKind::Return(e) = &item.kind {
            return ctx.eval(e);
        }
    }
    panic!("equation has no return");
}

/// Canonical `numerator/denominator` rendering of an exact result.
fn exact_string(value: &MathValue) -> String {
    match value {
        MathValue::Int(i) => format!("{i}/1"),
        MathValue::Exact(q) => format!("{}/{}", q.numer(), q.denom()),
        MathValue::Sym(_) => {
            // Symbolic exacts (expand/subst results) still carry QQ values.
            let q = value_rational(value);
            format!("{}/{}", q.numer(), q.denom())
        }
        other => panic!("expected an exact value, got {other:?}"),
    }
}

fn value_rational(value: &MathValue) -> num_rational::BigRational {
    match value {
        MathValue::Int(i) => num_rational::BigRational::from_integer((*i).into()),
        MathValue::Exact(q) => q.clone(),
        MathValue::Sym(_) => match value {
            MathValue::Sym(s) => match &**s {
                sema_math::Sym::Exact(q) => q.clone(),
                other => panic!("expected exact symbolic value, got {other:?}"),
            },
            _ => unreachable!(),
        },
        other => panic!("expected an exact value, got {other:?}"),
    }
}

fn assert_true(expr: &str) {
    match eval_expr(expr).expect(expr) {
        MathValue::Bool(true) => {}
        other => panic!("{expr}: expected true, got {other:?}"),
    }
}

// ---- arbitrary-precision equation integers --------------------------------

#[test]
fn power_2_100_is_exact_through_eval_expand_substitute() {
    let expected = num_bigint::BigInt::from(2).pow(100);
    let expected_str = expected.to_string();
    assert_eq!(expected_str, "1267650600228229401496703205376");

    let direct = eval_expr("2^100").unwrap();
    assert_eq!(direct.display(), expected_str);
    assert_eq!(exact_string(&direct), format!("{expected_str}/1"));

    let expanded = eval_expr("expand(2^100)").unwrap();
    assert_eq!(value_rational(&expanded).numer().to_string(), expected_str);

    // Substitute x := 2^50 into x*x — exact through the symbolic pipeline.
    let substituted = eval_expr("subst(\"x\" * \"x\", \"x\", 2^50)").unwrap();
    assert_eq!(
        value_rational(&substituted).numer().to_string(),
        expected_str
    );
}

#[test]
fn i64_boundary_promotes_inside_equations() {
    // i64::MAX + 1 promotes exactly instead of wrapping or rounding.
    let promoted = eval_expr("9223372036854775807 + 1").unwrap();
    assert_eq!(promoted.display(), "9223372036854775808");
    assert!(matches!(promoted, MathValue::Exact(_)));

    // Oversized literals parse into the equation BigInt lane directly.
    let literal = eval_expr("9223372036854775808 - 1").unwrap();
    assert_eq!(literal.display(), "9223372036854775807");
    assert!(matches!(literal, MathValue::Int(_)));

    // The single overflowing i64 floor division promotes exactly.
    let min_div = eval_expr("(0 - 9223372036854775808) // (0 - 1)").unwrap();
    assert_eq!(min_div.display(), "9223372036854775808");

    // Multiplication promotes through the checked fast path.
    let product = eval_expr("3037000500 * 3037000500").unwrap();
    assert_eq!(product.display(), "9223372037000250000");
}

#[test]
fn equation_integer_arithmetic_has_no_f64_roundtrip() {
    // 2^53 + 1 is not representable in f64; exactness must survive +, *, //.
    assert_true("(9007199254740993 + 0) == 9007199254740993");
    assert_true("(2^53 + 1) == 9007199254740993");
    assert_true("(2^100 + 1) - 2^100 == 1");
    assert_true("(2^100) // (2^50) == 2^50");
    assert_true("(2^100) % 7 == 2"); // pow(2,100,7) == 2
    assert_true("2^(0 - 3) == 1/8"); // exact rational, ordinary-runtime parity
}

// ---- exact rationals and decimal literals ---------------------------------

#[test]
fn exact_rational_identities() {
    assert_true("(1/3 + 1/6) == 1/2");
    assert_true("0.1 + 0.2 == 3/10");
    assert_true("0.1 + 0.2 == 0.3");
    let sum = eval_expr("0.1 + 0.2").unwrap();
    assert_eq!(exact_string(&sum), "3/10");
    // Scientific notation is exact: 1.5e3 is the integer 1500.
    let sci = eval_expr("1.5e3").unwrap();
    assert!(matches!(sci, MathValue::Int(1500)));
    assert_true("1.5e3 == 1500");
    assert_true("2.50 == 5/2");
    assert_true("1e-2 == 1/100");
    // Division of exact integers forms an exact rational, never an f64.
    assert_eq!(exact_string(&eval_expr("1/3").unwrap()), "1/3");
    assert_eq!(exact_string(&eval_expr("10/4").unwrap()), "5/2");
}

// ---- rounding table (Python semantics) ------------------------------------

#[test]
fn rounding_matches_python_including_negative_halves() {
    // (expr, python: floor, ceil, trunc, round) — round is banker's.
    let table: &[(&str, i64, i64, i64, i64)] = &[
        ("7/2", 3, 4, 3, 4), // 3.5
        ("5/2", 2, 3, 2, 2), // 2.5 → even
        ("0 - 5/2", -3, -2, -2, -2),
        ("0 - 7/2", -4, -3, -3, -4),
        ("1/2", 0, 1, 0, 0),
        ("0 - 1/2", -1, 0, 0, 0),
        ("0 - 3/2", -2, -1, -1, -2),
        ("9/4", 2, 3, 2, 2),
        ("0.5", 0, 1, 0, 0),
        ("2.5", 2, 3, 2, 2),
        ("3.5", 3, 4, 3, 4),
        ("0 - 0.5", -1, 0, 0, 0),
    ];
    for (expr, floor, ceil, trunc, round) in table {
        for (name, expected) in [
            ("floor", floor),
            ("ceil", ceil),
            ("trunc", trunc),
            ("round", round),
        ] {
            let out = eval_expr(&format!("{name}({expr})")).unwrap();
            assert_eq!(out.display(), expected.to_string(), "{name}({expr})");
        }
    }
    // fract keeps the sign of the input and stays exact.
    assert_true("fract(7/2) == 1/2");
    assert_true("fract(0 - 7/2) == 0 - 1/2");
    assert_true("fract(3) == 0");
    // Rounding of big exact values stays exact (Python round(2**100+1/2)).
    assert_true("floor(2^100 + 1/2) == 2^100");
    assert_true("round(2^100 + 1/2) == 2^100"); // ties to even
    assert_true("ceil(2^100 + 1/2) == 2^100 + 1");
    // `1e300` is the EXACT integer 10^300 in equations (not the f64 value),
    // so rounding it is the identity.
    assert_true("floor(1e300) == 1e300");
    let big_literal = eval_expr("floor(1e300)").unwrap();
    assert_eq!(
        value_rational(&big_literal),
        num_rational::BigRational::from_integer(num_bigint::BigInt::from(10).pow(300))
    );
    // Float lane (constants like pi are IEEE f64): Python semantics.
    assert_true("floor(pi) == 3");
    assert_true("ceil(pi) == 4");
    assert_true("trunc(0 - pi) == 0 - 3");
    assert_true("round(pi) == 3");
    match eval_expr("subst(round(\"x\"), \"x\", inf)") {
        Err(MathError::DomainError { msg }) => assert!(msg.contains("non-finite"), "{msg}"),
        other => panic!("non-finite symbolic substitution must fail, got {other:?}"),
    }
}

// ---- resource ceilings -----------------------------------------------------

#[test]
fn resource_ceilings_are_typed() {
    for expr in ["2^16385", "2^100000", "(2^16000) * (2^16000)"] {
        match eval_expr(expr) {
            Err(MathError::ResourceLimit { msg }) => {
                assert!(msg.contains("16384"), "{expr}: {msg}");
            }
            other => panic!("{expr}: expected ResourceLimit, got {other:?}"),
        }
    }
    // Decimal literals past the scale ceiling fail typed, not as f64 inf.
    match eval_expr("1e5000") {
        Err(MathError::ResourceLimit { msg }) => {
            assert!(msg.contains("exceed"), "{msg}");
        }
        other => panic!("1e5000: expected ResourceLimit, got {other:?}"),
    }
    // Factorial and binomial share the ceiling.
    assert!(matches!(
        eval_expr("2000!"),
        Err(MathError::ResourceLimit { .. })
    ));
    assert!(matches!(
        eval_expr("C(100000, 50000)"),
        Err(MathError::ResourceLimit { .. })
    ));
    // Just below the ceiling still computes exactly.
    let ok = eval_expr("170!").unwrap();
    assert!(ok.display().ends_with("0000000"), "{}", ok.display());
    assert_true("5! == 120");
    assert_true("20! == 2432902008176640000");
    assert_true("21! == 51090942171709440000");
    assert_true("C(60, 30) == 118264581564861424");
    assert_true("C(100, 50) == 100891344545564193334812497256");
}

// ---- Python int/Fraction differential oracle -------------------------------

fn oracle_python() -> PathBuf {
    if let Some(path) = std::env::var_os("SEMA_PYTHON") {
        return path.into();
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3")
}

const ORACLE_SCRIPT: &str = r#"
import sys
from fractions import Fraction
print("PYTHON " + sys.version.split()[0], flush=True)
for line in sys.stdin:
    parts = line.split()
    if not parts:
        continue
    op, an, ad, bn, bd = parts[0], int(parts[1]), int(parts[2]), int(parts[3]), int(parts[4])
    a = Fraction(an, ad)
    b = Fraction(bn, bd)
    try:
        if op == "add": r = a + b
        elif op == "sub": r = a - b
        elif op == "mul": r = a * b
        elif op == "div": r = a / b
        elif op == "floordiv": r = Fraction(a // b)
        elif op == "mod": r = a % b
        elif op == "pow": r = a ** int(b)
        elif op == "lt": r = Fraction(1 if a < b else 0)
        elif op == "le": r = Fraction(1 if a <= b else 0)
        else: raise ValueError("bad op " + op)
        print(f"{r.numerator}/{r.denominator}", flush=True)
    except ZeroDivisionError:
        print("ZDE", flush=True)
"#;

/// Deterministic PRNG (splitmix64) so the case set is stable and seedable.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    fn pick<'a>(&mut self, options: &'a [String]) -> &'a str {
        &options[(self.next() % options.len() as u64) as usize]
    }
}

/// Spell an exact rational as equation source (exact `/` forms the rational).
fn rational_src(numer: &str, denom: &str) -> String {
    let numer_expr = if let Some(stripped) = numer.strip_prefix('-') {
        format!("(0 - {stripped})")
    } else {
        numer.to_string()
    };
    if denom == "1" {
        format!("({numer_expr})")
    } else {
        format!("(({numer_expr}) / {denom})")
    }
}

#[test]
fn python_fraction_oracle_parity() {
    let oracle_python = oracle_python();
    assert!(
        oracle_python.exists(),
        "pinned Python oracle interpreter missing at {}; \
         a skipped oracle is not a green run (PRODUCTION-READINESS §3.2)",
        oracle_python.display()
    );

    // Seeded numerator/denominator pools: i64 boundaries, >2^53, 30+ digit
    // integers, small rationals, negatives, and decimal-literal fractions.
    let numerators: Vec<String> = [
        "0",
        "1",
        "-1",
        "2",
        "-3",
        "7",
        "10",
        "97",
        "-128",
        "9007199254740992",
        "9007199254740993", // 2^53 boundary
        "9223372036854775807",
        "-9223372036854775808",            // i64 boundary
        "9223372036854775808",             // i64::MAX + 1
        "1267650600228229401496703205376", // 2^100
        "-1267650600228229401496703205377",
        "340282366920938463463374607431768211456", // 2^128
        "123456789012345678901234567890123456789",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let denominators: Vec<String> = ["1", "1", "1", "2", "3", "6", "7", "10", "97", "1000000007"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let ops = [
        "add", "sub", "mul", "div", "floordiv", "mod", "pow", "lt", "le",
    ];

    let mut rng = Rng(0x5EED_2026_0710);
    let mut cases: Vec<(String, String, String, String, String)> = Vec::new();
    while cases.len() < 240 {
        let op = ops[(rng.next() % ops.len() as u64) as usize].to_string();
        let an = rng.pick(&numerators).to_string();
        let ad = rng.pick(&denominators).to_string();
        let (bn, bd) = if op == "pow" {
            // Bounded integer exponents (positive and negative).
            let exp = (rng.next() % 25) as i64 - 8;
            (exp.to_string(), "1".to_string())
        } else {
            (
                rng.pick(&numerators).to_string(),
                rng.pick(&denominators).to_string(),
            )
        };
        // Skip 0^negative (both sides raise; not a parity case).
        if op == "pow" && an == "0" && bn.starts_with('-') {
            continue;
        }
        cases.push((op, an, ad, bn, bd));
    }

    // One batch subprocess: write every case, read every verdict.
    let mut child = Command::new(&oracle_python)
        .arg("-c")
        .arg(ORACLE_SCRIPT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pinned python oracle");
    {
        let stdin = child.stdin.as_mut().expect("oracle stdin");
        for (op, an, ad, bn, bd) in &cases {
            writeln!(stdin, "{op} {an} {ad} {bn} {bd}").expect("write case");
        }
    }
    let output = child.wait_with_output().expect("oracle output");
    assert!(
        output.status.success(),
        "oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8 oracle output");
    let mut lines = stdout.lines();
    let version = lines.next().expect("oracle version header");
    assert!(
        version.starts_with("PYTHON 3.12."),
        "unexpected oracle: {version}"
    );
    println!(
        "oracle interpreter: {version} at {}",
        oracle_python.display()
    );

    let verdicts: Vec<&str> = lines.collect();
    assert_eq!(verdicts.len(), cases.len(), "oracle verdict count");

    let mut checked = 0usize;
    for ((op, an, ad, bn, bd), verdict) in cases.iter().zip(verdicts) {
        let a = rational_src(an, ad);
        let b = rational_src(bn, bd);
        let src = match op.as_str() {
            "add" => format!("{a} + {b}"),
            "sub" => format!("{a} - {b}"),
            "mul" => format!("{a} * {b}"),
            "div" => format!("{a} / {b}"),
            "floordiv" => format!("{a} // {b}"),
            "mod" => format!("{a} % {b}"),
            "pow" => format!("{a} ^ ({b})"),
            "lt" => format!("{a} < {b}"),
            "le" => format!("{a} <= {b}"),
            other => panic!("bad op {other}"),
        };
        let engine = eval_expr(&src);
        if verdict == "ZDE" {
            match engine {
                Err(MathError::DomainError { msg }) => {
                    assert!(msg.contains("division by zero"), "{src}: {msg}");
                }
                other => panic!("{src}: expected division-by-zero, got {other:?}"),
            }
            checked += 1;
            continue;
        }
        let value = engine.unwrap_or_else(|error| panic!("{src}: {error}"));
        let engine_str = match &value {
            MathValue::Bool(flag) => format!("{}/1", i32::from(*flag)),
            exact => exact_string(exact),
        };
        assert_eq!(engine_str, verdict, "{src}");
        checked += 1;
    }
    assert!(checked >= 200, "only {checked} oracle cases checked");
    println!("python fraction oracle parity: {checked} cases");
}
