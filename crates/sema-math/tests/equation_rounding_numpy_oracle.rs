use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, MathExpr};
use sema_core::parser;
use sema_math::{EvalCtx, MathValue};

mod common;

const CASES: usize = 128;
const TIMEOUT: Duration = Duration::from_secs(20);
const OPERATIONS: [&str; 5] = ["floor", "ceil", "round", "trunc", "fract"];
const ORACLE: &str = r#"
import numpy as np
import sys

assert np.__version__ == "2.4.6", np.__version__
print(f"NUMPY|{np.__version__}")
operations = {
    "floor": np.floor,
    "ceil": np.ceil,
    "round": np.rint,
    "trunc": np.trunc,
    "fract": lambda values: np.modf(values)[0],
}
for case, line in enumerate(open(sys.argv[1], encoding="utf-8")):
    values = np.array([int(bits, 16) for bits in line.split()], dtype=np.uint64).view(np.float64)
    for name, operation in operations.items():
        result = operation(values).view(np.uint64)
        print(f"{case}|{name}|" + ",".join(f"{int(bits):016x}" for bits in result))
"#;

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy"])
}

fn expression(operation: &str) -> MathExpr {
    let module = parser::parse(&format!(
        "equation probe() -> any:\n    return {operation}(input)\n"
    ))
    .unwrap();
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
        .unwrap()
}

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E3779B97F4A7C15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D049BB133111EB);
    value ^ (value >> 31)
}

fn corpus() -> Vec<Vec<f64>> {
    let edge = [
        0.0,
        -0.0,
        f64::from_bits(1),
        f64::from_bits((1 << 63) | 1),
        0.5,
        -0.5,
        1.5,
        2.5,
        -1.5,
        -2.5,
        (1u64 << 52) as f64,
        (1u64 << 53) as f64,
        f64::MAX,
        -f64::MAX,
    ];
    let mut state = 0x4E55_4D50_5952_4E44;
    let mut cases = vec![edge.to_vec()];
    while cases.len() < CASES {
        let length = cases.len() % 64 + 1;
        let mut values = Vec::with_capacity(length);
        while values.len() < length {
            let value = f64::from_bits(next(&mut state));
            if value.is_finite() {
                values.push(value);
            }
        }
        cases.push(values);
    }
    cases
}

#[test]
fn rank_one_and_two_rounding_matches_pinned_numpy_bit_for_bit() {
    let Some(python) = python() else {
        // Unconfigured oracle: `oracle_python_or_explain` already printed the
        // cause, so skip rather than fail. A CONFIGURED-but-unusable
        // interpreter panics inside that helper and never reaches here.
        return;
    };
    let corpus = corpus();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "sema-equation-rounding-{}-{unique}",
        std::process::id()
    ));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let payload = corpus
        .iter()
        .map(|values| {
            values
                .iter()
                .map(|value| format!("{:016x}", value.to_bits()))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&input, payload + "\n").unwrap();
    let mut child = Command::new(&python)
        .args(["-c", ORACLE])
        .arg(&input)
        .stdout(Stdio::from(File::create(&output).unwrap()))
        .stderr(Stdio::from(File::create(&error).unwrap()))
        .spawn()
        .unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() >= TIMEOUT {
            child.kill().unwrap();
            let status = child.wait().unwrap();
            panic!("rounding oracle exceeded {TIMEOUT:?}; reaped with {status}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "NumPy rounding oracle failed: {}",
        fs::read_to_string(&error).unwrap()
    );
    let oracle = fs::read_to_string(&output).unwrap();
    let mut rows = oracle.lines();
    assert_eq!(rows.next(), Some("NUMPY|2.4.6"));
    let expressions = OPERATIONS.map(expression);
    let mut outcomes = 0;
    let mut edge_expected = BTreeMap::new();
    for (case, values) in corpus.iter().enumerate() {
        for (operation, expression) in OPERATIONS.iter().zip(&expressions) {
            let row = rows.next().unwrap();
            let mut fields = row.split('|');
            assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), case);
            assert_eq!(fields.next(), Some(*operation));
            let expected = fields
                .next()
                .unwrap()
                .split(',')
                .map(|bits| u64::from_str_radix(bits, 16).unwrap())
                .collect::<Vec<_>>();
            if case == 0 {
                edge_expected.insert(*operation, expected.clone());
            }
            let mut context = EvalCtx::new();
            context.set_var("input", MathValue::Vector(values.clone()));
            let MathValue::Vector(actual) = context.eval(expression).unwrap() else {
                panic!("{operation} case {case} did not preserve rank one");
            };
            assert_eq!(actual.len(), expected.len());
            for (position, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
                assert_eq!(
                    actual.to_bits(),
                    *expected,
                    "case={case} op={operation} lane={position} input={:?}",
                    values[position]
                );
                outcomes += 1;
            }
        }
    }
    assert!(rows.next().is_none());

    let matrix_values = corpus[0][..12].to_vec();
    for (operation, expression) in OPERATIONS.iter().zip(&expressions) {
        let mut context = EvalCtx::new();
        context.set_var(
            "input",
            MathValue::Matrix {
                rows: 3,
                cols: 4,
                data: matrix_values.clone(),
            },
        );
        let MathValue::Matrix { rows, cols, data } = context.eval(expression).unwrap() else {
            panic!("{operation} did not preserve rank two");
        };
        assert_eq!((rows, cols, data.len()), (3, 4, 12));
        for (position, (actual, expected)) in
            data.iter().zip(&edge_expected[operation][..12]).enumerate()
        {
            assert_eq!(
                actual.to_bits(),
                *expected,
                "matrix op={operation} lane={position}"
            );
        }
    }
    assert_eq!(outcomes, 20_865);
    for path in [&input, &output, &error] {
        fs::remove_file(path).unwrap();
    }
}
