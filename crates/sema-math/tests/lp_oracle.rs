//! Required SciPy 1.17.1 differential gate for the bounded dense-real LP slice.
//! One pinned process classifies and solves 500 deterministic standard-form
//! problems; Sema independently checks every returned primal residual.

use std::ffi::OsString;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use sema_math::{linear_program, LpStatus};

const SCIPY_VERSION: &str = "1.17.1";
const NUMPY_VERSION: &str = "2.4.6";
const ORACLE_TIMEOUT_SECS: u64 = 120;
const OPTIMAL_CASES: usize = 420;
const INFEASIBLE_CASES: usize = 40;
const UNBOUNDED_CASES: usize = 40;

const ORACLE_SCRIPT: &str = r#"
import sys
import numpy as np
import scipy
from scipy.optimize import linprog

if scipy.__version__ != "1.17.1" or np.__version__ != "2.4.6":
    raise RuntimeError(f"expected scipy 1.17.1/numpy 2.4.6, got {scipy.__version__}/{np.__version__}")
print(f"SCIPY\t{scipy.__version__}\tNUMPY\t{np.__version__}", flush=True)

for line in sys.stdin:
    p = line.split()
    ident, n, m = int(p[0]), int(p[1]), int(p[2])
    values = list(map(float, p[3:]))
    c = np.array(values[:n], dtype=np.float64)
    a = np.array(values[n:n+n*m], dtype=np.float64).reshape((m, n))
    b = np.array(values[n+n*m:], dtype=np.float64)
    result = linprog(-c, A_ub=a, b_ub=b, bounds=(0.0, None), method="highs")
    if result.status == 0:
        residual = max(0.0, float(np.max(a @ result.x - b)), float(np.max(-result.x)))
        print(f"{ident}\tOptimal\t{-float(result.fun)!r}\t{residual!r}", flush=True)
    elif result.status == 2:
        print(f"{ident}\tInfeasible", flush=True)
    elif result.status == 3:
        print(f"{ident}\tUnbounded", flush=True)
    else:
        raise RuntimeError(f"case {ident}: unexpected HiGHS status {result.status}: {result.message}")
"#;

#[derive(Clone)]
struct Case {
    objective: Vec<f64>,
    coefficients: Vec<f64>,
    rhs: Vec<f64>,
    expected: LpStatus,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }
}

fn oracle_python() -> Option<OsString> {
    let mut candidates = ["SEMA_LP_PYTHON", "SEMA_PYTHON"]
        .into_iter()
        .filter_map(std::env::var_os)
        .collect::<Vec<_>>();
    candidates.push(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.venv/bin/python3")
            .into_os_string(),
    );
    candidates.into_iter().find(|candidate| {
        Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

fn require_oracle() -> bool {
    std::env::var_os("SEMA_REQUIRE_PYTHON_PARITY").is_some_and(|value| value == "1")
}

fn corpus() -> Vec<Case> {
    let mut rng = Rng(0x1A_2026_0711);
    let mut cases = Vec::with_capacity(OPTIMAL_CASES + INFEASIBLE_CASES + UNBOUNDED_CASES);
    for index in 0..OPTIMAL_CASES {
        let variables = 1 + (rng.next() as usize % 5);
        let extras = rng.next() as usize % 4;
        let bounds = (0..variables)
            .map(|_| rng.between(0.5, 10.0))
            .collect::<Vec<_>>();
        let objective = (0..variables)
            .map(|_| rng.between(0.1, 5.0))
            .collect::<Vec<_>>();
        let mut coefficients = vec![0.0; (variables + extras) * variables];
        let mut rhs = bounds.clone();
        for variable in 0..variables {
            coefficients[variable * variables + variable] = 1.0;
        }
        for extra in 0..extras {
            let row = variables + extra;
            let mut at_bounds = 0.0;
            for variable in 0..variables {
                let coefficient = rng.between(0.05, 2.0);
                coefficients[row * variables + variable] = coefficient;
                at_bounds += coefficient * bounds[variable];
            }
            let factor = if index % 17 == 0 {
                1.0
            } else {
                rng.between(0.35, 1.15)
            };
            rhs.push(at_bounds * factor);
        }
        cases.push(Case {
            objective,
            coefficients,
            rhs,
            expected: LpStatus::Optimal,
        });
    }
    for _ in 0..INFEASIBLE_CASES {
        let variables = 1 + (rng.next() as usize % 4);
        let low = rng.between(0.0, 3.0);
        let high = low + rng.between(0.1, 3.0);
        let objective = (0..variables).map(|_| rng.between(-2.0, 3.0)).collect();
        let mut coefficients = vec![0.0; 2 * variables];
        coefficients[0] = 1.0;
        coefficients[variables] = -1.0;
        cases.push(Case {
            objective,
            coefficients,
            rhs: vec![low, -high],
            expected: LpStatus::Infeasible,
        });
    }
    for _ in 0..UNBOUNDED_CASES {
        let variables = 1 + (rng.next() as usize % 4);
        let mut objective = vec![0.0; variables];
        objective[0] = rng.between(0.1, 5.0);
        let mut coefficients = vec![0.0; variables];
        coefficients[0] = -rng.between(0.1, 2.0);
        cases.push(Case {
            objective,
            coefficients,
            rhs: vec![-rng.between(0.0, 2.0)],
            expected: LpStatus::Unbounded,
        });
    }
    cases
}

#[test]
fn bounded_lp_matches_pinned_scipy_for_500_classified_cases() {
    let Some(python) = oracle_python() else {
        assert!(
            !require_oracle(),
            "required SciPy LP oracle unavailable via SEMA_LP_PYTHON, SEMA_PYTHON, or repository .venv"
        );
        eprintln!("CASCALC-EVIDENCE gate=scipy-lp SKIP cause=python-oracle-unavailable");
        return;
    };
    let cases = corpus();
    assert_eq!(cases.len(), 500);
    let started = Instant::now();
    let mut child = Command::new(&python)
        .arg("-c")
        .arg(ORACLE_SCRIPT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pinned SciPy LP oracle");
    {
        let mut input = child.stdin.take().expect("oracle stdin");
        for (index, case) in cases.iter().enumerate() {
            write!(
                &mut input,
                "{index} {} {}",
                case.objective.len(),
                case.rhs.len()
            )
            .unwrap();
            for value in case
                .objective
                .iter()
                .chain(&case.coefficients)
                .chain(&case.rhs)
            {
                write!(&mut input, " {value:.17}").unwrap();
            }
            writeln!(&mut input).unwrap();
        }
    }
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < Duration::from_secs(ORACLE_TIMEOUT_SECS) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let kill = child.kill();
                let wait = child.wait();
                panic!(
                    "SciPy LP oracle exceeded {ORACLE_TIMEOUT_SECS}s; kill={kill:?}, wait={wait:?}"
                );
            }
            Err(error) => {
                let kill = child.kill();
                let wait = child.wait();
                panic!("SciPy LP oracle wait failed: {error}; kill={kill:?}, wait={wait:?}");
            }
        }
    }
    let output = child.wait_with_output().expect("read SciPy LP oracle");
    assert!(
        output.status.success(),
        "SciPy LP oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 SciPy LP output");
    let mut lines = stdout.lines();
    assert_eq!(lines.next(), Some("SCIPY\t1.17.1\tNUMPY\t2.4.6"));

    let mut optimal = 0;
    let mut infeasible = 0;
    let mut unbounded = 0;
    let mut pivots = 0_u64;
    for (index, case) in cases.iter().enumerate() {
        let fields = lines
            .next()
            .expect("LP oracle verdict")
            .split('\t')
            .collect::<Vec<_>>();
        assert_eq!(fields[0].parse::<usize>().unwrap(), index);
        assert_eq!(fields[1], case.expected.as_str(), "case {index}");
        let result = linear_program(&case.objective, &case.coefficients, &case.rhs, 10_000)
            .unwrap_or_else(|error| panic!("case {index}: {error}"));
        assert_eq!(result.status, case.expected, "case {index}: {result:?}");
        assert_eq!(result.method, "two-phase-simplex-bland");
        pivots += u64::from(result.iterations);
        match result.status {
            LpStatus::Optimal => {
                let reference = fields[2].parse::<f64>().expect("oracle objective");
                let oracle_residual = fields[3].parse::<f64>().expect("oracle residual");
                let actual = result.objective.expect("optimal objective");
                let residual = result.primal_residual.expect("optimal residual");
                let tolerance = 1e-7 * (1.0 + reference.abs());
                assert!(
                    (actual - reference).abs() <= tolerance,
                    "case {index}: {actual} != {reference}"
                );
                assert!(
                    residual <= 1e-7 * (1.0 + actual.abs()),
                    "case {index}: residual={residual:e}"
                );
                assert!(
                    oracle_residual <= 1e-7,
                    "case {index}: oracle residual={oracle_residual:e}"
                );
                optimal += 1;
            }
            LpStatus::Infeasible => {
                assert!(result.solution.is_none() && result.objective.is_none());
                infeasible += 1;
            }
            LpStatus::Unbounded => {
                assert!(result.solution.is_none() && result.objective.is_none());
                unbounded += 1;
            }
            other => panic!("case {index}: unexpected {other:?}"),
        }
    }
    assert!(lines.next().is_none(), "unexpected extra SciPy LP verdict");
    assert_eq!((optimal, infeasible, unbounded), (420, 40, 40));
    println!(
        "CASCALC-EVIDENCE gate=scipy-lp scipy={SCIPY_VERSION} numpy={NUMPY_VERSION} cases={} optimal={optimal} infeasible={infeasible} unbounded={unbounded} pivots={pivots} wall_ms={}",
        cases.len(),
        started.elapsed().as_millis()
    );
}
