use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{mixed_integer_program, nonlinear_program, quadratic_program, ProgramStatus};

mod common;

const CASES: usize = 64;
const TIMEOUT: Duration = Duration::from_secs(60);
const ORACLE: &str = r#"
import sys
import numpy as np
import scipy
from scipy import optimize
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
print(f"NUMPY|{np.__version__}|SCIPY|{scipy.__version__}")

def vector(text):
    return np.asarray(text.split(","), dtype=np.float64)

for line in open(sys.argv[1], encoding="utf-8"):
    fields = line.strip().split("|")
    index, dimension = fields[0], int(fields[1])
    q = vector(fields[2]).reshape((dimension, dimension))
    c = vector(fields[3])
    a = vector(fields[4]).reshape((-1, dimension))
    b = vector(fields[5])
    weights = vector(fields[6])
    center = vector(fields[7])
    lower = vector(fields[8])
    upper = vector(fields[9])
    initial = vector(fields[10])
    mip_objective = vector(fields[11])
    mip_a = vector(fields[12]).reshape((-1, dimension))
    mip_b = vector(fields[13])
    qp = optimize.minimize(
        lambda x: 0.5 * x @ q @ x + c @ x,
        np.minimum(np.maximum(-np.linalg.solve(q, c), 0), b[:dimension]),
        jac=lambda x: q @ x + c,
        bounds=optimize.Bounds(np.zeros(dimension), np.full(dimension, np.inf)),
        constraints=[optimize.LinearConstraint(a, -np.inf, b)],
        method="SLSQP",
        options={"ftol": 1e-12, "maxiter": 2000},
    )
    assert qp.success, (index, qp.message)
    nlp = optimize.minimize(
        lambda x: np.sum(weights * (x - center) ** 2 + 0.05 * (x - center) ** 4),
        initial,
        jac=lambda x: 2 * weights * (x - center) + 0.2 * (x - center) ** 3,
        bounds=optimize.Bounds(lower, upper),
        method="L-BFGS-B",
        options={"ftol": 1e-15, "gtol": 1e-11, "maxiter": 2000},
    )
    assert nlp.success, (index, nlp.message)
    mip = optimize.milp(
        -mip_objective,
        integrality=np.ones(dimension),
        bounds=optimize.Bounds(np.zeros(dimension), np.full(dimension, np.inf)),
        constraints=optimize.LinearConstraint(mip_a, -np.inf, mip_b),
        options={"presolve": True},
    )
    assert mip.success, (index, mip.message)
    print(
        index + "|" + f"{float(qp.fun):.17g}" + "|" +
        ",".join(f"{float(value):.17g}" for value in qp.x) + "|" +
        f"{float(nlp.fun):.17g}" + "|" +
        ",".join(f"{float(value):.17g}" for value in nlp.x) + "|" +
        f"{float(-mip.fun):.17g}"
    )
"#;

struct Case {
    dimension: usize,
    quadratic: Vec<f64>,
    linear: Vec<f64>,
    coefficients: Vec<f64>,
    rhs: Vec<f64>,
    nlp_weights: Vec<f64>,
    nlp_center: Vec<f64>,
    lower: Vec<f64>,
    upper: Vec<f64>,
    initial: Vec<f64>,
    mip_objective: Vec<f64>,
    mip_coefficients: Vec<f64>,
    mip_rhs: Vec<f64>,
}

fn next(state: &mut u64) -> f64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    ((*state).wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1_u64 << 53) as f64
}

fn corpus() -> Vec<Case> {
    let mut state = 0x5150_4e4c_504d_4950_u64;
    (0..CASES)
        .map(|index| {
            let dimension = index % 4 + 2;
            let coupling = (0..dimension)
                .map(|_| (next(&mut state) - 0.5) * 0.8)
                .collect::<Vec<_>>();
            let diagonal = (0..dimension)
                .map(|_| 1.0 + next(&mut state) * 3.0)
                .collect::<Vec<_>>();
            let quadratic = (0..dimension)
                .flat_map(|row| {
                    let coupling = &coupling;
                    let diagonal = &diagonal;
                    (0..dimension).map(move |column| {
                        0.2 * coupling[row] * coupling[column]
                            + if row == column { diagonal[row] } else { 0.0 }
                    })
                })
                .collect::<Vec<_>>();
            let center = (0..dimension)
                .map(|_| 0.25 + next(&mut state) * 2.75)
                .collect::<Vec<_>>();
            let linear = (0..dimension)
                .map(|row| {
                    -(0..dimension)
                        .map(|column| quadratic[row * dimension + column] * center[column])
                        .sum::<f64>()
                })
                .collect::<Vec<_>>();
            let variable_upper = (0..dimension)
                .map(|_| 0.75 + next(&mut state) * 2.5)
                .collect::<Vec<_>>();
            let sum_weights = (0..dimension)
                .map(|_| 0.5 + next(&mut state) * 1.5)
                .collect::<Vec<_>>();
            let mut coefficients = vec![0.0; dimension * (dimension + 1)];
            for variable in 0..dimension {
                coefficients[variable * dimension + variable] = 1.0;
            }
            coefficients[dimension * dimension..].copy_from_slice(&sum_weights);
            let mut rhs = variable_upper.clone();
            rhs.push(
                variable_upper
                    .iter()
                    .zip(&sum_weights)
                    .map(|(bound, weight)| bound * weight)
                    .sum::<f64>()
                    * (0.45 + next(&mut state) * 0.35),
            );
            let nlp_weights = (0..dimension)
                .map(|_| 0.75 + next(&mut state) * 2.0)
                .collect::<Vec<_>>();
            let lower = (0..dimension)
                .map(|_| -2.0 + next(&mut state) * 0.5)
                .collect::<Vec<_>>();
            let upper = (0..dimension)
                .map(|_| 1.5 + next(&mut state) * 0.5)
                .collect::<Vec<_>>();
            let nlp_center = (0..dimension)
                .map(|position| {
                    lower[position] - 0.5
                        + next(&mut state) * (upper[position] - lower[position] + 1.0)
                })
                .collect::<Vec<_>>();
            let initial = lower
                .iter()
                .zip(&upper)
                .map(|(low, high)| low + next(&mut state) * (high - low))
                .collect::<Vec<_>>();
            let mip_objective = (0..dimension)
                .map(|_| 1.0 + (next(&mut state) * 12.0).floor())
                .collect::<Vec<_>>();
            let mip_weights = (0..dimension)
                .map(|_| 1.0 + (next(&mut state) * 8.0).floor())
                .collect::<Vec<_>>();
            let mip_upper = (0..dimension)
                .map(|_| 1.0 + (next(&mut state) * 4.0).floor())
                .collect::<Vec<_>>();
            let mut mip_coefficients = vec![0.0; dimension * (dimension + 1)];
            for variable in 0..dimension {
                mip_coefficients[variable * dimension + variable] = 1.0;
            }
            mip_coefficients[dimension * dimension..].copy_from_slice(&mip_weights);
            let mut mip_rhs = mip_upper.clone();
            mip_rhs.push(
                (mip_upper
                    .iter()
                    .zip(&mip_weights)
                    .map(|(bound, weight)| bound * weight)
                    .sum::<f64>()
                    * (0.35 + next(&mut state) * 0.4))
                    .floor()
                    .max(1.0),
            );
            Case {
                dimension,
                quadratic,
                linear,
                coefficients,
                rhs,
                nlp_weights,
                nlp_center,
                lower,
                upper,
                initial,
                mip_objective,
                mip_coefficients,
                mip_rhs,
            }
        })
        .collect()
}

fn render(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format!("{value:.17e}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy", "scipy"])
}

#[test]
fn bounded_qp_nlp_and_mip_match_pinned_scipy() {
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
        "sema-mathematical-programming-{}-{unique}",
        std::process::id()
    ));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let payload = corpus
        .iter()
        .enumerate()
        .map(|(index, case)| {
            format!(
                "{index}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                case.dimension,
                render(&case.quadratic),
                render(&case.linear),
                render(&case.coefficients),
                render(&case.rhs),
                render(&case.nlp_weights),
                render(&case.nlp_center),
                render(&case.lower),
                render(&case.upper),
                render(&case.initial),
                render(&case.mip_objective),
                render(&case.mip_coefficients),
                render(&case.mip_rhs),
            )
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
            panic!("optimization oracle exceeded {TIMEOUT:?}; reaped with {status}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "oracle failed: {status}: {}",
        fs::read_to_string(&error).unwrap()
    );
    let oracle = fs::read_to_string(&output).unwrap();
    let mut rows = oracle.lines();
    assert_eq!(rows.next(), Some("NUMPY|2.4.6|SCIPY|1.17.1"));
    let mut outcomes = 0usize;
    for (index, case) in corpus.iter().enumerate() {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0].parse::<usize>().unwrap(), index);
        let expected_qp_objective = fields[1].parse::<f64>().unwrap();
        let expected_qp_solution = fields[2]
            .split(',')
            .map(|value| value.parse::<f64>().unwrap())
            .collect::<Vec<_>>();
        let expected_nlp_objective = fields[3].parse::<f64>().unwrap();
        let expected_nlp_solution = fields[4]
            .split(',')
            .map(|value| value.parse::<f64>().unwrap())
            .collect::<Vec<_>>();
        let expected_mip_objective = fields[5].parse::<f64>().unwrap();
        let qp = quadratic_program(
            &case.quadratic,
            &case.linear,
            &case.coefficients,
            &case.rhs,
            100_000,
        )
        .unwrap();
        assert_eq!(qp.status, ProgramStatus::Optimal, "QP case {index}");
        assert!((qp.objective.unwrap() - expected_qp_objective).abs() <= 2e-7);
        for (actual, expected) in qp.solution.unwrap().iter().zip(expected_qp_solution) {
            assert!(
                (actual - expected).abs() <= 3e-5,
                "QP case={index} actual={actual:.17e} expected={expected:.17e}"
            );
            outcomes += 1;
        }
        outcomes += 1;
        let mut objective = |point: &[f64]| {
            Ok(point
                .iter()
                .zip(&case.nlp_center)
                .zip(&case.nlp_weights)
                .map(|((value, center), weight)| {
                    let delta = value - center;
                    weight * delta * delta + 0.05 * delta.powi(4)
                })
                .sum())
        };
        let nlp = nonlinear_program(
            &mut objective,
            &case.initial,
            &case.lower,
            &case.upper,
            5_000,
            1e-7,
        )
        .unwrap();
        assert_eq!(
            nlp.status,
            ProgramStatus::LocallyOptimal,
            "NLP case {index}: {nlp:?}"
        );
        assert!((nlp.objective.unwrap() - expected_nlp_objective).abs() <= 2e-7);
        for (actual, expected) in nlp.solution.unwrap().iter().zip(expected_nlp_solution) {
            assert!(
                (actual - expected).abs() <= 2e-4,
                "NLP case={index} actual={actual:.17e} expected={expected:.17e}"
            );
            outcomes += 1;
        }
        outcomes += 1;
        let integer_indices = (0..case.dimension).collect::<Vec<_>>();
        let mip = mixed_integer_program(
            &case.mip_objective,
            &case.mip_coefficients,
            &case.mip_rhs,
            &integer_indices,
            10_000,
        )
        .unwrap();
        assert_eq!(
            mip.status,
            ProgramStatus::Optimal,
            "MIP case {index}: {mip:?}"
        );
        assert!((mip.objective.unwrap() - expected_mip_objective).abs() <= 1e-8);
        assert_eq!(mip.relative_gap, Some(0.0));
        outcomes += 1;
    }
    assert!(rows.next().is_none());
    for path in [&input, &output, &error] {
        fs::remove_file(path).unwrap();
    }
    println!(
        "MATHEMATICAL-PROGRAMMING-EVIDENCE numpy=2.4.6 scipy=1.17.1 cases={CASES} outcomes={outcomes} divergences=0 wall_ms={}",
        started.elapsed().as_millis()
    );
}
