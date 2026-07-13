use std::ffi::OsString;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    dense_determinant, dense_eigh, dense_inverse, dense_matrix_exponential, dense_qr, dense_solve,
    LinalgError,
};

const PINNED_NUMPY: &str = "2.4.6";
const SEED: u64 = 0x5345_4D41_4C49_4E41;
const CONDITIONED_CASES: usize = 1_000;
const QR_CASES: usize = 200;
const EIGH_CASES: usize = 200;
const SINGULAR_CASES: usize = 100;

fn oracle_python() -> Option<OsString> {
    for variable in ["SEMA_LINALG_PYTHON", "SEMA_PYTHON"] {
        if let Some(path) = std::env::var_os(variable) {
            return Some(path);
        }
    }
    let candidate =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3");
    candidate.is_file().then(|| candidate.into_os_string())
}

fn require_oracle() -> bool {
    std::env::var_os("SEMA_REQUIRE_PYTHON_PARITY").is_some_and(|value| value == "1")
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn new(stream: u64) -> Self {
        Self(SEED ^ stream.wrapping_mul(0xD134_2543_DE82_EF95))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn signed_unit(&mut self) -> f64 {
        let fraction = (self.next() >> 11) as f64 * (1.0 / (1_u64 << 53) as f64);
        2.0 * fraction - 1.0
    }
}

#[derive(Clone)]
struct MatrixCase {
    n: usize,
    condition: f64,
    matrix: Vec<f64>,
    rhs: Vec<f64>,
}

fn dot(left: &[f64], right: &[f64]) -> f64 {
    left.iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum()
}

fn orthogonal(n: usize, rng: &mut SplitMix64) -> Vec<f64> {
    let mut columns = Vec::<Vec<f64>>::with_capacity(n);
    for column in 0..n {
        let mut vector = (0..n).map(|_| rng.signed_unit()).collect::<Vec<_>>();
        for _ in 0..2 {
            for basis in &columns {
                let projection = dot(&vector, basis);
                for (value, basis_value) in vector.iter_mut().zip(basis) {
                    *value -= projection * basis_value;
                }
            }
        }
        let mut norm = dot(&vector, &vector).sqrt();
        if norm <= 1e-12 {
            vector.fill(0.0);
            vector[column] = 1.0;
            for basis in &columns {
                let projection = dot(&vector, basis);
                for (value, basis_value) in vector.iter_mut().zip(basis) {
                    *value -= projection * basis_value;
                }
            }
            norm = dot(&vector, &vector).sqrt();
        }
        for value in &mut vector {
            *value /= norm;
        }
        columns.push(vector);
    }
    (0..n * n)
        .map(|index| columns[index % n][index / n])
        .collect()
}

fn singular_values(n: usize, condition: f64) -> Vec<f64> {
    if n == 1 {
        return vec![1.0];
    }
    (0..n)
        .map(|index| condition.powf(index as f64 / (n - 1) as f64))
        .collect()
}

fn compose(n: usize, left: &[f64], diagonal: &[f64], right: &[f64]) -> Vec<f64> {
    (0..n * n)
        .map(|index| {
            let row = index / n;
            let column = index % n;
            (0..n)
                .map(|inner| left[row * n + inner] * diagonal[inner] * right[column * n + inner])
                .sum()
        })
        .collect()
}

fn conditioned_case(case: usize) -> MatrixCase {
    let n = case % 16 + 1;
    let condition = if n == 1 {
        1.0
    } else {
        10_f64.powf(6.0 * (case % 101) as f64 / 100.0)
    };
    let mut rng = SplitMix64::new(case as u64);
    let left = orthogonal(n, &mut rng);
    let right = orthogonal(n, &mut rng);
    let matrix = compose(n, &left, &singular_values(n, condition), &right);
    let rhs = (0..n).map(|_| rng.signed_unit()).collect();
    MatrixCase {
        n,
        condition,
        matrix,
        rhs,
    }
}

fn symmetric_case(case: usize) -> MatrixCase {
    let n = case % 16 + 1;
    let condition = if n == 1 {
        1.0
    } else {
        10_f64.powf(6.0 * (case % 101) as f64 / 100.0)
    };
    let mut rng = SplitMix64::new(10_000 + case as u64);
    let basis = orthogonal(n, &mut rng);
    let matrix = compose(n, &basis, &singular_values(n, condition), &basis);
    MatrixCase {
        n,
        condition,
        matrix,
        rhs: Vec::new(),
    }
}

fn singular_case(case: usize) -> MatrixCase {
    let mut value = conditioned_case(CONDITIONED_CASES + case);
    value.n = case % 15 + 2;
    let mut rng = SplitMix64::new(20_000 + case as u64);
    let left = orthogonal(value.n, &mut rng);
    let right = orthogonal(value.n, &mut rng);
    value.matrix = compose(value.n, &left, &singular_values(value.n, 1e3), &right);
    let first_row = value.matrix[..value.n].to_vec();
    value.matrix[(value.n - 1) * value.n..].copy_from_slice(&first_row);
    value.rhs = (0..value.n).map(|_| rng.signed_unit()).collect();
    value.condition = f64::INFINITY;
    value
}

fn write_values(output: &mut String, values: &[f64]) {
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        write!(output, "{value:.17e}").unwrap();
    }
}

fn oracle_payload(
    conditioned: &[MatrixCase],
    symmetric: &[MatrixCase],
    singular: &[MatrixCase],
) -> String {
    let mut payload =
        format!("SEMA-LINALG\t{CONDITIONED_CASES}\t{QR_CASES}\t{EIGH_CASES}\t{SINGULAR_CASES}\n");
    for (case, value) in conditioned.iter().enumerate() {
        write!(
            payload,
            "L\t{case}\t{}\t{:.17e}\t",
            value.n, value.condition
        )
        .unwrap();
        write_values(&mut payload, &value.matrix);
        payload.push('\t');
        write_values(&mut payload, &value.rhs);
        payload.push('\n');
    }
    for (case, value) in symmetric.iter().enumerate() {
        write!(
            payload,
            "E\t{case}\t{}\t{:.17e}\t",
            value.n, value.condition
        )
        .unwrap();
        write_values(&mut payload, &value.matrix);
        payload.push('\n');
    }
    for (case, value) in singular.iter().enumerate() {
        write!(payload, "S\t{case}\t{}\t", value.n).unwrap();
        write_values(&mut payload, &value.matrix);
        payload.push('\t');
        write_values(&mut payload, &value.rhs);
        payload.push('\n');
    }
    payload
}

fn parse_values(text: &str) -> Vec<f64> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(',')
            .map(|value| value.parse().unwrap())
            .collect()
    }
}

fn assert_close(actual: &[f64], expected: &[f64], tolerance: f64, case: usize) {
    assert_eq!(actual.len(), expected.len(), "case {case}");
    for (actual, expected) in actual.iter().zip(expected) {
        let scale = 1.0_f64.max(actual.abs()).max(expected.abs());
        assert!(
            (actual - expected).abs() <= tolerance * scale,
            "case {case}: {actual} != {expected}; tolerance={tolerance:e}"
        );
    }
}

fn norm_inf(n: usize, matrix: &[f64]) -> f64 {
    matrix
        .chunks(n)
        .map(|row| row.iter().map(|value| value.abs()).sum::<f64>())
        .fold(0.0, f64::max)
}

fn solve_residual(n: usize, matrix: &[f64], solution: &[f64], rhs: &[f64]) -> f64 {
    let numerator = (0..n)
        .map(|row| {
            ((0..n)
                .map(|column| matrix[row * n + column] * solution[column])
                .sum::<f64>()
                - rhs[row])
                .abs()
        })
        .fold(0.0, f64::max);
    let x_norm = solution.iter().map(|value| value.abs()).fold(0.0, f64::max);
    let b_norm = rhs.iter().map(|value| value.abs()).fold(0.0, f64::max);
    numerator / (norm_inf(n, matrix) * x_norm + b_norm).max(f64::MIN_POSITIVE)
}

fn inverse_residual(n: usize, matrix: &[f64], inverse: &[f64]) -> f64 {
    let numerator = (0..n)
        .map(|row| {
            (0..n)
                .map(|column| {
                    ((0..n)
                        .map(|inner| matrix[row * n + inner] * inverse[inner * n + column])
                        .sum::<f64>()
                        - f64::from(row == column))
                    .abs()
                })
                .sum::<f64>()
        })
        .fold(0.0, f64::max);
    numerator / (norm_inf(n, matrix) * norm_inf(n, inverse) + 1.0)
}

const ORACLE: &str = r#"
import pathlib, sys, time
started=time.perf_counter()
try:
    import numpy as np
except Exception as error:
    raise SystemExit(f"NumPy import failed: {error}")
if np.__version__ != "2.4.6":
    raise SystemExit(f"expected NumPy 2.4.6, got {np.__version__}")
lines=pathlib.Path(sys.argv[1]).read_text().splitlines()
header=lines.pop(0).split("\t")
assert header == ["SEMA-LINALG", "1000", "200", "200", "100"]
print("META|"+np.__version__+"|"+sys.executable)
counts={"L":0,"E":0,"S":0}
for line in lines:
    fields=line.split("\t"); kind=fields[0]; case=int(fields[1]); n=int(fields[2])
    counts[kind]+=1
    if kind == "L":
        condition=float(fields[3]); a=np.fromstring(fields[4],sep=",").reshape(n,n); b=np.fromstring(fields[5],sep=",")
        measured=float(np.linalg.cond(a,2))
        assert measured <= 1.000001e6, (case,condition,measured)
        det=float(np.linalg.det(a)); solution=np.linalg.solve(a,b); inverse=np.linalg.inv(a)
        qr=""
        if case < 200:
            _,r=np.linalg.qr(a); qr=",".join(map(repr,np.abs(np.diag(r)).tolist()))
        print("L|%d|%s|%s|%s|%s"%(case,repr(det),",".join(map(repr,solution.tolist())),",".join(map(repr,inverse.ravel().tolist())),qr))
    elif kind == "E":
        condition=float(fields[3]); a=np.fromstring(fields[4],sep=",").reshape(n,n)
        measured=float(np.linalg.cond(a,2))
        assert measured <= 1.000001e6, (case,condition,measured)
        values=np.linalg.eigvalsh(a)
        print("E|%d|%s"%(case,",".join(map(repr,values.tolist()))))
    else:
        a=np.fromstring(fields[3],sep=",").reshape(n,n)
        assert np.linalg.matrix_rank(a) < n, case
        print("S|%d"%case)
assert counts == {"L":1000,"E":200,"S":100}
print("TIMING|%.9f"%(time.perf_counter()-started))
"#;

#[test]
fn dense_linalg_matches_pinned_numpy_conditioned_corpus() {
    let Some(python) = oracle_python() else {
        assert!(
            !require_oracle(),
            "pinned NumPy oracle is required but unavailable"
        );
        eprintln!("W2-EVIDENCE: linalg-oracle SKIP cause=pinned-python-unavailable");
        return;
    };
    let total_started = Instant::now();
    let generation_started = Instant::now();
    let conditioned = (0..CONDITIONED_CASES)
        .map(conditioned_case)
        .collect::<Vec<_>>();
    let symmetric = (0..EIGH_CASES).map(symmetric_case).collect::<Vec<_>>();
    let singular = (0..SINGULAR_CASES).map(singular_case).collect::<Vec<_>>();
    let payload = oracle_payload(&conditioned, &symmetric, &singular);
    let generation_wall = generation_started.elapsed();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let input =
        std::env::temp_dir().join(format!("sema-linalg-{}-{unique}.txt", std::process::id()));
    std::fs::write(&input, payload).unwrap();
    let oracle_started = Instant::now();
    let output = Command::new(&python)
        .args(["-c", ORACLE])
        .arg(&input)
        .output();
    let oracle_wall = oracle_started.elapsed();
    let _ = std::fs::remove_file(&input);
    let output = match output {
        Ok(output) => output,
        Err(error) if !require_oracle() => {
            eprintln!("W2-EVIDENCE: linalg-oracle SKIP cause=python-launch-failed error={error}");
            return;
        }
        Err(error) => panic!("failed to launch NumPy oracle {python:?}: {error}"),
    };
    assert!(
        output.status.success(),
        "NumPy linalg oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    let mut linalg_count = 0;
    let mut eigen_count = 0;
    let mut singular_count = 0;
    let mut numpy_timing = None;
    let kernel_started = Instant::now();
    for row in text.lines() {
        let fields = row.split('|').collect::<Vec<_>>();
        match fields[0] {
            "META" => {
                assert_eq!(fields[1], PINNED_NUMPY);
                eprintln!(
                    "W2-EVIDENCE: linalg-oracle numpy-version={} python-exe={} seed=0x{SEED:016X}",
                    fields[1], fields[2]
                );
            }
            "L" => {
                let case = fields[1].parse::<usize>().unwrap();
                assert_eq!(case, linalg_count);
                let value = &conditioned[case];
                let tolerance =
                    (256.0 * f64::EPSILON * value.n as f64 * value.condition).max(5e-12);
                let determinant = dense_determinant(value.n, &value.matrix).unwrap();
                let solution = dense_solve(value.n, &value.matrix, &value.rhs).unwrap();
                let inverse = dense_inverse(value.n, &value.matrix).unwrap();
                assert_close(
                    &[determinant],
                    &[fields[2].parse().unwrap()],
                    tolerance,
                    case,
                );
                assert_close(&solution, &parse_values(fields[3]), tolerance, case);
                assert_close(&inverse, &parse_values(fields[4]), tolerance, case);
                assert!(
                    solve_residual(value.n, &value.matrix, &solution, &value.rhs) <= 1e-10,
                    "solve residual case {case}"
                );
                assert!(
                    inverse_residual(value.n, &value.matrix, &inverse) <= 1e-10,
                    "inverse residual case {case}"
                );
                if case < QR_CASES {
                    let factor = dense_qr(value.n, value.n, &value.matrix).unwrap();
                    let diagonal = (0..value.n)
                        .map(|index| factor.r[index * value.n + index].abs())
                        .collect::<Vec<_>>();
                    assert_close(&diagonal, &parse_values(fields[5]), tolerance, case);
                }
                linalg_count += 1;
            }
            "E" => {
                let case = fields[1].parse::<usize>().unwrap();
                assert_eq!(case, eigen_count);
                let value = &symmetric[case];
                let result = dense_eigh(value.n, &value.matrix).unwrap();
                let tolerance =
                    (256.0 * f64::EPSILON * value.n as f64 * value.condition).max(1e-10);
                assert_close(&result.values, &parse_values(fields[2]), tolerance, case);
                for column in 0..value.n {
                    let vector = (0..value.n)
                        .map(|row| result.vectors[row * value.n + column])
                        .collect::<Vec<_>>();
                    let residual = solve_residual(
                        value.n,
                        &value.matrix,
                        &vector,
                        &vector
                            .iter()
                            .map(|entry| entry * result.values[column])
                            .collect::<Vec<_>>(),
                    );
                    assert!(
                        residual <= 1e-10,
                        "eigen residual case {case}: {residual:e}"
                    );
                }
                eigen_count += 1;
            }
            "S" => {
                let case = fields[1].parse::<usize>().unwrap();
                assert_eq!(case, singular_count);
                let value = &singular[case];
                assert_eq!(dense_determinant(value.n, &value.matrix).unwrap(), 0.0);
                assert!(matches!(
                    dense_solve(value.n, &value.matrix, &value.rhs),
                    Err(LinalgError::Singular { .. })
                ));
                assert!(matches!(
                    dense_inverse(value.n, &value.matrix),
                    Err(LinalgError::Singular { .. })
                ));
                singular_count += 1;
            }
            "TIMING" => numpy_timing = Some(fields[1].parse::<f64>().unwrap()),
            other => panic!("unknown oracle row {other}"),
        }
    }
    let kernel_wall = kernel_started.elapsed();
    assert_eq!(
        (linalg_count, eigen_count, singular_count),
        (CONDITIONED_CASES, EIGH_CASES, SINGULAR_CASES)
    );
    eprintln!("W2-EVIDENCE: linalg-cases conditioned={linalg_count} qr={QR_CASES} symmetric-eigh={eigen_count} singular={singular_count} max-n=16 max-condition=1e6 divergences=0");
    eprintln!("W2-TIMING: linalg generation={generation_wall:?} oracle-wall={oracle_wall:?} numpy-reported={:.6}s kernels={kernel_wall:?} total={:?}", numpy_timing.unwrap(), total_started.elapsed());
}

#[test]
fn dense_linalg_failures_are_structured_and_bounded() {
    assert!(matches!(
        dense_determinant(0, &[]),
        Err(LinalgError::Shape { .. })
    ));
    assert!(matches!(
        dense_solve(0, &[], &[]),
        Err(LinalgError::Shape { .. })
    ));
    assert!(matches!(
        dense_inverse(0, &[]),
        Err(LinalgError::Shape { .. })
    ));
    assert!(matches!(
        dense_qr(0, 0, &[]),
        Err(LinalgError::Shape { .. })
    ));
    assert!(matches!(dense_eigh(0, &[]), Err(LinalgError::Shape { .. })));
    assert!(matches!(
        dense_qr(2, 2, &[1.0, f64::NAN, 0.0, 1.0]),
        Err(LinalgError::NonFinite { .. })
    ));
    assert!(matches!(
        dense_eigh(2, &[1.0, 2.0, 0.0, 1.0]),
        Err(LinalgError::NonSymmetric { .. })
    ));
    assert!(matches!(
        dense_determinant(220, &vec![0.0; 220 * 220]),
        Err(LinalgError::Resource { .. })
    ));
    assert!(matches!(
        dense_determinant(1001, &[]),
        Err(LinalgError::Resource { .. })
    ));
    assert!(matches!(
        dense_solve(1, &[1.0], &[f64::INFINITY]),
        Err(LinalgError::NonFinite { .. })
    ));
    assert!(matches!(
        dense_matrix_exponential(1, &[1.0]),
        Err(LinalgError::Unsupported { .. })
    ));
}

#[test]
fn dense_linalg_handles_extreme_finite_scales() {
    let large = [1e308, 0.0, 0.0, -1e308];
    let qr = dense_qr(2, 2, &large).unwrap();
    assert!(qr.q.iter().chain(&qr.r).all(|value| value.is_finite()));

    let solution = dense_solve(2, &large, &[1.0, -1.0]).unwrap();
    assert_close(&solution, &[1e-308, 1e-308], 1e-12, 1_001);
    assert!(dense_inverse(2, &large)
        .unwrap()
        .iter()
        .all(|value| value.is_finite()));

    let eigen = dense_eigh(2, &large).unwrap();
    assert_eq!(eigen.values, vec![-1e308, 1e308]);
    for left in 0..2 {
        for right in 0..2 {
            let product = (0..2)
                .map(|row| eigen.vectors[row * 2 + left] * eigen.vectors[row * 2 + right])
                .sum::<f64>();
            assert!((product - f64::from(left == right)).abs() <= 1e-12);
        }
    }

    let tiny = dense_qr(2, 1, &[1e-308, -1e-308]).unwrap();
    assert!(tiny.q.iter().chain(&tiny.r).all(|value| value.is_finite()));
    assert_eq!(tiny.r[1], 0.0, "R must remain upper trapezoidal");
    assert_ne!(tiny.r[0], 0.0, "scaled norm must not underflow to zero");
}

#[test]
fn dense_linalg_rejects_derived_nonfinite_values_before_they_can_hide() {
    assert!(matches!(
        dense_qr(10_000, 0, &[]),
        Err(LinalgError::Shape { .. })
    ));
    assert!(matches!(
        dense_qr(usize::MAX, 0, &[]),
        Err(LinalgError::Resource { .. })
    ));

    let overflowing_norm = [1e308, 1e308, 1e308, -1e308];
    assert!(matches!(
        dense_determinant(2, &overflowing_norm),
        Err(LinalgError::NonFinite { .. })
    ));
    assert!(matches!(
        dense_eigh(2, &[1e308, 1e308, 1e308, 1e308]),
        Err(LinalgError::NonFinite { .. })
    ));
}
