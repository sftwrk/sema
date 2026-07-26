//! Pinned-oracle gate for the D122 slice: nth-prime / prime-count against
//! SymPy 1.14.0 and Newton polynomial interpolation against exact SymPy
//! rationals (QQ lane) plus SciPy 1.17.1 / NumPy 2.4.6 (finite-real lane).
//! One batched subprocess runs every case; comparisons are exact for exact
//! lanes and bounded-forward-error for the f64 lane; zero divergence is
//! required.

use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use num_bigint::BigInt;
use num_rational::BigRational;
use sema_math::{
    interpolate_exact, interpolate_real, polynomial_interpolate_exact, polynomial_interpolate_real,
    prime_count, prime_nth,
};

mod common;

const TIMEOUT: Duration = Duration::from_secs(60);
const PRIME_NTH_CASES: usize = 260;
const PRIME_COUNT_CASES: usize = 260;
const EXACT_INTERPOLATION_CASES: usize = 260;
const REAL_INTERPOLATION_CASES: usize = 260;
const REAL_VALUE_TOLERANCE: f64 = 1e-9;
const REAL_UPSTREAM_TOLERANCE: f64 = 2e-9;
const REAL_FIT_TOLERANCE: f64 = 1e-6;
const ORACLE: &str = r#"
import sys
from fractions import Fraction

import numpy as np
import scipy
import sympy
from numpy.polynomial import polynomial as npoly
from scipy.interpolate import BarycentricInterpolator

assert sympy.__version__ == "1.14.0", sympy.__version__
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
print(f"VERSIONS|{sympy.__version__}|{np.__version__}|{scipy.__version__}")

symbol = sympy.Symbol("x")

def rational(text):
    value = Fraction(text)
    return sympy.Rational(value.numerator, value.denominator)

def render(value):
    return f"{value.p}/{value.q}"

for line in open(sys.argv[1], encoding="utf-8"):
    fields = line.strip().split("|")
    if fields[0] == "P":
        print(f"P|{fields[1]}|{sympy.prime(int(fields[1]))}")
    elif fields[0] == "Q":
        print(f"Q|{fields[1]}|{sympy.primepi(int(fields[1]))}")
    elif fields[0] == "E":
        knots = [rational(text) for text in fields[1].split(",")]
        values = [rational(text) for text in fields[2].split(",")]
        query = rational(fields[3])
        expression = sympy.interpolate(list(zip(knots, values)), symbol)
        value = sympy.Rational(sympy.simplify(expression.subs(symbol, query)))
        descending = sympy.Poly(expression, symbol).all_coeffs()
        ascending = list(reversed(descending)) + [sympy.Integer(0)] * (
            len(knots) - len(descending)
        )
        coefficients = ",".join(render(sympy.Rational(c)) for c in ascending)
        print(f"E|{render(value)}|{coefficients}")
    elif fields[0] == "F":
        knots = [float(text) for text in fields[1].split(",")]
        values = [float(text) for text in fields[2].split(",")]
        query = float(fields[3])
        bary = float(BarycentricInterpolator(np.array(knots), np.array(values))(query))
        exact_knots = [Fraction(value) for value in knots]
        exact_values = [Fraction(value) for value in values]
        coefficients = list(exact_values)
        for order in range(1, len(coefficients)):
            for index in range(len(coefficients) - 1, order - 1, -1):
                coefficients[index] = (
                    coefficients[index] - coefficients[index - 1]
                ) / (exact_knots[index] - exact_knots[index - order])
        monomial = [Fraction(0)] * len(coefficients)
        monomial[0] = coefficients[-1]
        degree = 0
        for index in range(len(coefficients) - 2, -1, -1):
            for term in range(degree, -1, -1):
                monomial[term + 1] += monomial[term]
                monomial[term] = monomial[term] * (-exact_knots[index])
            degree += 1
            monomial[0] += coefficients[index]
        exact_value = coefficients[-1]
        for index in range(len(coefficients) - 2, -1, -1):
            exact_value = exact_value * (Fraction(query) - exact_knots[index]) + coefficients[index]
        scale = max(
            1.0,
            abs(float(exact_value)),
            max(abs(float(c)) for c in monomial),
        )
        # The exact Fraction reference must itself agree with the pinned
        # upstream barycentric evaluation, so the tight lane is grounded.
        assert abs(bary - float(exact_value)) <= 2e-9 * scale, (bary, float(exact_value))
        fit = npoly.polyfit(np.array(knots), np.array(values), len(knots) - 1)
        exact_rendered = ",".join(format(float(c), ".17g") for c in monomial)
        fit_rendered = ",".join(format(float(c), ".17g") for c in fit)
        print(
            f"F|{format(bary, '.17g')}|{format(float(exact_value), '.17g')}"
            f"|{format(scale, '.17g')}|{exact_rendered}|{fit_rendered}"
        )
    else:
        raise ValueError(fields[0])
"#;

fn next(state: &mut u64) -> u64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    state.wrapping_mul(0x2545_f491_4f6c_dd1d)
}

fn next_f64(state: &mut u64) -> f64 {
    (next(state) >> 11) as f64 / (1_u64 << 53) as f64
}

fn prime_nth_corpus() -> Vec<u64> {
    let mut indexes = vec![1, 2, 5, 6, 25, 100_000];
    let mut state = 0x5052_494d_454e_5448_u64;
    while indexes.len() < PRIME_NTH_CASES {
        indexes.push(next(&mut state) % 100_000 + 1);
    }
    indexes
}

fn prime_count_corpus() -> Vec<u64> {
    let mut values = vec![0, 1, 2, 3, 541, 2_000_000];
    let mut state = 0x5052_494d_4550_4931_u64;
    while values.len() < PRIME_COUNT_CASES {
        values.push(next(&mut state) % 2_000_001);
    }
    values
}

fn rational(numerator: i64, denominator: i64) -> BigRational {
    BigRational::new(BigInt::from(numerator), BigInt::from(denominator))
}

fn seeded_rational(state: &mut u64) -> BigRational {
    let numerator = (next(state) % 4_001) as i64 - 2_000;
    let denominator = [1, 2, 3, 4, 8, 16][(next(state) % 6) as usize];
    rational(numerator, denominator)
}

type ExactCase = (Vec<BigRational>, Vec<BigRational>, BigRational);

fn exact_interpolation_corpus() -> Vec<ExactCase> {
    let mut cases: Vec<ExactCase> = vec![
        (
            vec![rational(0, 1), rational(1, 1), rational(2, 1)],
            vec![rational(1, 1), rational(3, 1), rational(7, 1)],
            rational(1, 2),
        ),
        (vec![rational(5, 1)], vec![rational(9, 1)], rational(7, 2)),
        (
            vec![rational(0, 1), rational(1, 1), rational(2, 1)],
            vec![rational(1, 1), rational(2, 1), rational(3, 1)],
            rational(10, 1),
        ),
    ];
    let mut state = 0x4558_4143_5451_5131_u64;
    for index in 0..EXACT_INTERPOLATION_CASES - 3 {
        let count = index % 8 + 1;
        let mut knots: Vec<BigRational> = Vec::with_capacity(count);
        while knots.len() < count {
            let candidate = seeded_rational(&mut state);
            if !knots.contains(&candidate) {
                knots.push(candidate);
            }
        }
        let values = (0..count)
            .map(|_| seeded_rational(&mut state))
            .collect::<Vec<_>>();
        let query = if index % 4 == 0 {
            knots[index % count].clone()
        } else {
            seeded_rational(&mut state)
        };
        cases.push((knots, values, query));
    }
    cases
}

type RealCase = (Vec<f64>, Vec<f64>, f64);

fn real_interpolation_corpus() -> Vec<RealCase> {
    let mut cases: Vec<RealCase> =
        vec![(vec![0.0, 0.5, 1.0, 2.0], vec![1.0, 0.25, -3.0, 8.0], 0.75)];
    let mut state = 0x5245_414c_5155_4152_u64;
    for index in 0..REAL_INTERPOLATION_CASES - 1 {
        let count = index % 7 + 2;
        // Grid knots with spacing >= 1/4 on [-8, 8] keep the Vandermonde
        // conditioning bounded so the forward-error tolerance is meaningful.
        let mut knots: Vec<f64> = Vec::with_capacity(count);
        while knots.len() < count {
            let candidate = ((next(&mut state) % 65) as f64 - 32.0) / 4.0;
            if !knots.contains(&candidate) {
                knots.push(candidate);
            }
        }
        let values = (0..count)
            .map(|_| next_f64(&mut state) * 200.0 - 100.0)
            .collect::<Vec<_>>();
        let query = next_f64(&mut state) * 16.0 - 8.0;
        cases.push((knots, values, query));
    }
    cases
}

fn render_exact(value: &BigRational) -> String {
    format!("{}/{}", value.numer(), value.denom())
}

fn render_exact_list(values: &[BigRational]) -> String {
    values
        .iter()
        .map(render_exact)
        .collect::<Vec<_>>()
        .join(",")
}

fn render_real_list(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format!("{value:.17e}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn parse_real_list(field: &str) -> Vec<f64> {
    field
        .split(',')
        .map(|value| value.parse::<f64>().unwrap())
        .collect()
}

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(Some("SEMA_SCIENTIFIC_PYTHON"), &["numpy", "scipy", "sympy"])
}

#[test]
fn nth_prime_prime_count_and_interpolation_match_pinned_oracles() {
    let Some(python) = python() else {
        // Unconfigured oracle: `oracle_python_or_explain` already printed the
        // cause, so skip rather than fail. A CONFIGURED-but-unusable
        // interpreter panics inside that helper and never reaches here.
        return;
    };
    let prime_nth_cases = prime_nth_corpus();
    let prime_count_cases = prime_count_corpus();
    let exact_cases = exact_interpolation_corpus();
    let real_cases = real_interpolation_corpus();
    let number_theory_cases = prime_nth_cases.len() + prime_count_cases.len();
    let interpolation_cases = exact_cases.len() + real_cases.len();
    assert!(number_theory_cases >= 500, "{number_theory_cases}");
    assert!(interpolation_cases >= 500, "{interpolation_cases}");

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "sema-prime-interpolation-{}-{unique}",
        std::process::id()
    ));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let mut payload = prime_nth_cases
        .iter()
        .map(|index| format!("P|{index}"))
        .collect::<Vec<_>>();
    payload.extend(prime_count_cases.iter().map(|value| format!("Q|{value}")));
    payload.extend(exact_cases.iter().map(|(knots, values, query)| {
        format!(
            "E|{}|{}|{}",
            render_exact_list(knots),
            render_exact_list(values),
            render_exact(query)
        )
    }));
    payload.extend(real_cases.iter().map(|(knots, values, query)| {
        format!(
            "F|{}|{}|{query:.17e}",
            render_real_list(knots),
            render_real_list(values)
        )
    }));
    fs::write(&input, payload.join("\n") + "\n").unwrap();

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
            panic!("scientific oracle exceeded {TIMEOUT:?}; reaped with {status}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "oracle failed: {status}: {}",
        fs::read_to_string(&error).unwrap()
    );

    let rows = fs::read_to_string(&output).unwrap();
    let mut rows = rows.lines();
    assert_eq!(rows.next(), Some("VERSIONS|1.14.0|2.4.6|1.17.1"));

    let mut exact_checks = 0_usize;
    let mut bounded_checks = 0_usize;
    for expected_index in &prime_nth_cases {
        let mut fields = rows.next().expect("prime_nth oracle row").split('|');
        assert_eq!(fields.next(), Some("P"));
        assert_eq!(
            fields.next().unwrap().parse::<u64>().unwrap(),
            *expected_index
        );
        assert_eq!(
            prime_nth(&BigInt::from(*expected_index))
                .unwrap()
                .to_string(),
            fields.next().unwrap(),
            "index={expected_index}"
        );
        exact_checks += 1;
    }
    for expected_value in &prime_count_cases {
        let mut fields = rows.next().expect("prime_count oracle row").split('|');
        assert_eq!(fields.next(), Some("Q"));
        assert_eq!(
            fields.next().unwrap().parse::<u64>().unwrap(),
            *expected_value
        );
        assert_eq!(
            prime_count(&BigInt::from(*expected_value))
                .unwrap()
                .to_string(),
            fields.next().unwrap(),
            "value={expected_value}"
        );
        exact_checks += 1;
    }
    for (case, (knots, values, query)) in exact_cases.iter().enumerate() {
        let mut fields = rows
            .next()
            .expect("exact interpolation oracle row")
            .split('|');
        assert_eq!(fields.next(), Some("E"));
        let expected_value = fields.next().unwrap();
        let expected_coefficients = fields.next().unwrap();
        assert_eq!(
            render_exact(&interpolate_exact(knots, values, query).unwrap()),
            expected_value,
            "case={case}"
        );
        assert_eq!(
            render_exact_list(&polynomial_interpolate_exact(knots, values).unwrap()),
            expected_coefficients,
            "case={case}"
        );
        exact_checks += 1 + knots.len();
    }
    for (case, (knots, values, query)) in real_cases.iter().enumerate() {
        let mut fields = rows
            .next()
            .expect("real interpolation oracle row")
            .split('|');
        assert_eq!(fields.next(), Some("F"));
        let bary: f64 = fields.next().unwrap().parse().unwrap();
        let exact_value: f64 = fields.next().unwrap().parse().unwrap();
        let scale: f64 = fields.next().unwrap().parse().unwrap();
        let exact_coefficients = parse_real_list(fields.next().unwrap());
        let fit_coefficients = parse_real_list(fields.next().unwrap());

        let value = interpolate_real(knots, values, *query).unwrap();
        assert!(
            (value - exact_value).abs() <= REAL_VALUE_TOLERANCE * scale,
            "case={case}: value={value:.17e} exact={exact_value:.17e} scale={scale:.3e}"
        );
        assert!(
            (value - bary).abs() <= REAL_UPSTREAM_TOLERANCE * scale,
            "case={case}: value={value:.17e} scipy={bary:.17e} scale={scale:.3e}"
        );
        let coefficients = polynomial_interpolate_real(knots, values).unwrap();
        assert_eq!(coefficients.len(), exact_coefficients.len(), "case={case}");
        assert_eq!(coefficients.len(), fit_coefficients.len(), "case={case}");
        for (index, coefficient) in coefficients.iter().enumerate() {
            assert!(
                (coefficient - exact_coefficients[index]).abs() <= REAL_VALUE_TOLERANCE * scale,
                "case={case} coefficient {index}: {coefficient:.17e} vs \
                 {:.17e} scale={scale:.3e}",
                exact_coefficients[index]
            );
            assert!(
                (coefficient - fit_coefficients[index]).abs() <= REAL_FIT_TOLERANCE * scale,
                "case={case} coefficient {index}: {coefficient:.17e} vs numpy \
                 {:.17e} scale={scale:.3e}",
                fit_coefficients[index]
            );
        }
        bounded_checks += 2 + 2 * coefficients.len();
    }
    assert!(rows.next().is_none(), "unexpected extra oracle row");

    println!(
        "PRIME-INTERPOLATION-EVIDENCE sympy=1.14.0 numpy=2.4.6 scipy=1.17.1 \
         number_theory_cases={number_theory_cases} interpolation_cases={interpolation_cases} \
         exact_checks={exact_checks} bounded_checks={bounded_checks} divergences=0 wall_ms={}",
        started.elapsed().as_millis()
    );
    for path in [input, output, error] {
        fs::remove_file(path).unwrap();
    }
}
