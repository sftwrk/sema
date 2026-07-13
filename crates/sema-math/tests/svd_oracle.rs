use std::ffi::OsString;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    dense_condition_number, dense_least_squares, dense_pseudoinverse, dense_rank, dense_svd,
    LinalgError,
};

const PINNED_PYTHON: &str = "3.12.12";
const PINNED_NUMPY: &str = "2.4.6";
const CASES: usize = 1_000;
const SEED: u64 = 0x5345_4D41_5356_4431;

fn oracle_python() -> Option<OsString> {
    for variable in ["SEMA_SVD_PYTHON", "SEMA_PYTHON"] {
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
struct Case {
    rows: usize,
    cols: usize,
    matrix: Vec<f64>,
}

fn dot(left: &[f64], right: &[f64]) -> f64 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

fn orthonormal(rows: usize, cols: usize, rng: &mut SplitMix64) -> Vec<f64> {
    let mut columns = Vec::<Vec<f64>>::with_capacity(cols);
    for column in 0..cols {
        let mut vector = (0..rows).map(|_| rng.signed_unit()).collect::<Vec<_>>();
        for _ in 0..2 {
            for basis in &columns {
                let projection = dot(&vector, basis);
                for (value, basis_value) in vector.iter_mut().zip(basis) {
                    *value -= projection * basis_value;
                }
            }
        }
        let mut length = dot(&vector, &vector).sqrt();
        if length <= 1e-12 {
            vector.fill(0.0);
            vector[column] = 1.0;
            for basis in &columns {
                let projection = dot(&vector, basis);
                for (value, basis_value) in vector.iter_mut().zip(basis) {
                    *value -= projection * basis_value;
                }
            }
            length = dot(&vector, &vector).sqrt();
        }
        for value in &mut vector {
            *value /= length;
        }
        columns.push(vector);
    }
    (0..rows * cols)
        .map(|index| columns[index % cols][index / cols])
        .collect()
}

fn case(index: usize) -> Case {
    let rows = index % 16 + 1;
    let cols = index.wrapping_mul(7) % 16 + 1;
    let k = rows.min(cols);
    if index % 29 == 0 {
        return Case {
            rows,
            cols,
            matrix: vec![0.0; rows * cols],
        };
    }
    let mut rng = SplitMix64::new(index as u64);
    let left = orthonormal(rows, k, &mut rng);
    let right = orthonormal(cols, k, &mut rng);
    let condition = 10_f64.powf(8.0 * (index % 101) as f64 / 100.0);
    let retained = if index % 5 == 0 {
        (index % k).max(1)
    } else {
        k
    };
    let scale = 10_f64.powi(index as i32 % 41 - 20);
    let singular = (0..k)
        .map(|position| {
            if position >= retained {
                0.0
            } else if index % 7 == 0 {
                scale * (1 + position / 2) as f64 / condition
            } else if k == 1 {
                scale
            } else {
                scale / condition.powf(position as f64 / (k - 1) as f64)
            }
        })
        .collect::<Vec<_>>();
    let matrix = (0..rows * cols)
        .map(|flat| {
            let row = flat / cols;
            let col = flat % cols;
            (0..k)
                .map(|inner| left[row * k + inner] * singular[inner] * right[col * k + inner])
                .sum()
        })
        .collect();
    Case { rows, cols, matrix }
}

fn payload(cases: &[Case]) -> String {
    let mut output = format!("SEMA-SVD\t{CASES}\n");
    for (index, case) in cases.iter().enumerate() {
        write!(output, "{index}\t{}\t{}\t", case.rows, case.cols).unwrap();
        for (position, value) in case.matrix.iter().enumerate() {
            if position > 0 {
                output.push(',');
            }
            write!(output, "{value:.17e}").unwrap();
        }
        output.push('\n');
    }
    output
}

fn parse_values(value: &str) -> Vec<f64> {
    if value.is_empty() {
        Vec::new()
    } else {
        value
            .split(',')
            .map(|value| value.parse().unwrap())
            .collect()
    }
}

fn rhs(case: usize, rows: usize) -> Vec<f64> {
    (0..rows)
        .map(|row| ((case * 17 + row * 13) % 101) as f64 / 17.0 - 3.0)
        .collect()
}

fn assert_close(actual: &[f64], expected: &[f64], tolerance: f64, case: usize, what: &str) {
    assert_eq!(actual.len(), expected.len(), "{what} case {case}");
    let difference = actual
        .iter()
        .zip(expected)
        .map(|(actual, expected)| actual - expected)
        .collect::<Vec<_>>();
    let scale = f64::from_bits(1).max(norm(actual)).max(norm(expected));
    let error = norm(&difference) / scale;
    assert!(
        error <= tolerance,
        "{what} case {case}: relative norm error={error:e}, tolerance={tolerance:e}"
    );
}

fn matmul(rows: usize, inner: usize, cols: usize, left: &[f64], right: &[f64]) -> Vec<f64> {
    (0..rows * cols)
        .map(|index| {
            let row = index / cols;
            let col = index % cols;
            (0..inner)
                .map(|mid| left[row * inner + mid] * right[mid * cols + col])
                .sum()
        })
        .collect()
}

fn transpose(size: usize, matrix: &[f64]) -> Vec<f64> {
    (0..size * size)
        .map(|index| matrix[(index % size) * size + index / size])
        .collect()
}

fn assert_identity(actual: &[f64], expected: &[f64], tolerance: f64, case: usize, what: &str) {
    let difference = actual
        .iter()
        .zip(expected)
        .map(|(actual, expected)| actual - expected)
        .collect::<Vec<_>>();
    let scale = norm(expected).max(f64::from_bits(1));
    let error = norm(&difference) / scale;
    assert!(
        error <= tolerance,
        "{what} case {case}: residual={error:e}, tolerance={tolerance:e}"
    );
}

fn norm(values: &[f64]) -> f64 {
    let scale = values
        .iter()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max);
    if scale == 0.0 {
        0.0
    } else {
        scale
            * values
                .iter()
                .map(|value| (value / scale).powi(2))
                .sum::<f64>()
                .sqrt()
    }
}

fn assert_exact_fit(
    matrix: &[f64],
    solution: &[f64],
    rhs: &[f64],
    residual: f64,
    case: usize,
    what: &str,
) {
    let scale = norm(matrix) * norm(solution) + norm(rhs);
    let backward_error = residual / scale.max(f64::MIN_POSITIVE);
    assert!(
        backward_error <= 2e-7,
        "{what} case {case}: backward residual={backward_error:e}"
    );
}

const ORACLE: &str = r#"
import pathlib, platform, sys, time
started=time.perf_counter()
try:
    import numpy as np
except Exception as error:
    raise SystemExit(f"NumPy import failed: {error}")
if platform.python_version() != "3.12.12":
    raise SystemExit(f"expected CPython 3.12.12, got {platform.python_version()}")
if np.__version__ != "2.4.6":
    raise SystemExit(f"expected NumPy 2.4.6, got {np.__version__}")
lines=pathlib.Path(sys.argv[1]).read_text().splitlines()
assert lines.pop(0).split("\t") == ["SEMA-SVD", "1000"]
print("META|"+platform.python_version()+"|"+np.__version__+"|"+sys.executable)
for line in lines:
    case,rows,cols,values=line.split("\t")
    case=int(case); rows=int(rows); cols=int(cols)
    matrix=np.fromstring(values,sep=",").reshape(rows,cols)
    rhs=np.array([((case*17+row*13)%101)/17.0-3.0 for row in range(rows)])
    cutoff=max(rows,cols)*np.finfo(np.float64).eps
    singular=np.linalg.svd(matrix,full_matrices=False,compute_uv=False)
    rank=np.linalg.matrix_rank(matrix)
    pinv=np.linalg.pinv(matrix,rcond=cutoff)
    solution,_,lstsq_rank,_=np.linalg.lstsq(matrix,rhs,rcond=cutoff)
    residual=np.linalg.norm(matrix@solution-rhs)
    condition=np.inf if rank < min(rows,cols) else np.linalg.cond(matrix)
    print(str(case)+"|"+str(rank)+"|"+",".join(map(repr,singular.tolist()))+"|"+repr(float(condition))+"|"+repr(float(residual))+"|"+",".join(map(repr,pinv.ravel().tolist()))+"|"+",".join(map(repr,solution.tolist()))+"|"+str(lstsq_rank))
smallest=np.nextafter(0.0,1.0)
extremes=[
    ("subnormal",np.array([[smallest],[smallest]]),np.array([smallest,0.0])),
    ("cancelling",np.array([[8e307],[8e307]]),np.array([4.0,-4.0])),
    ("cutoff-base",smallest*np.array([[2.0,2.0],[2.0,3.0]]),np.array([smallest,0.0])),
    ("cutoff-scaled",2.0*smallest*np.array([[2.0,2.0],[2.0,3.0]]),np.array([smallest,0.0])),
]
for label,matrix,rhs in extremes:
    cutoff=max(matrix.shape)*np.finfo(np.float64).eps
    solution,_,rank,singular=np.linalg.lstsq(matrix,rhs,rcond=cutoff)
    residual=np.linalg.norm(matrix@solution-rhs)
    print("EXTREME|"+label+"|"+",".join(map(repr,solution.tolist()))+"|"+repr(float(residual))+"|"+str(rank)+"|"+",".join(map(repr,singular.tolist())))
print("TIMING|%.9f"%(time.perf_counter()-started))
"#;

#[test]
fn reduced_svd_rank_and_solvers_match_pinned_numpy_rectangular_corpus() {
    let Some(python) = oracle_python() else {
        assert!(!require_oracle(), "pinned NumPy SVD oracle is required");
        eprintln!("D121-EVIDENCE gate=svd-numpy SKIP cause=pinned-python-unavailable");
        return;
    };
    let cases = (0..CASES).map(case).collect::<Vec<_>>();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("sema-svd-{}-{unique}.txt", std::process::id()));
    std::fs::write(&path, payload(&cases)).unwrap();
    let oracle_started = Instant::now();
    let output = Command::new(&python)
        .args(["-c", ORACLE])
        .arg(&path)
        .output();
    let oracle_wall = oracle_started.elapsed();
    let _ = std::fs::remove_file(path);
    let output = match output {
        Ok(output) => output,
        Err(error) if !require_oracle() => {
            eprintln!("D121-EVIDENCE gate=svd-numpy SKIP cause=python-launch-failed error={error}");
            return;
        }
        Err(error) => panic!("failed to launch NumPy SVD oracle {python:?}: {error}"),
    };
    assert!(
        output.status.success(),
        "NumPy SVD oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let kernel_started = Instant::now();
    let mut count = 0;
    let mut extreme_count = 0;
    let mut numpy_timing = None;
    for row in String::from_utf8(output.stdout).unwrap().lines() {
        let fields = row.split('|').collect::<Vec<_>>();
        match fields[0] {
            "META" => {
                assert_eq!(fields[1], PINNED_PYTHON);
                assert_eq!(fields[2], PINNED_NUMPY);
            }
            "EXTREME" => {
                let smallest = f64::from_bits(1);
                let (rows, cols, matrix, rhs) = match fields[1] {
                    "subnormal" => (2, 1, vec![smallest, smallest], vec![smallest, 0.0]),
                    "cancelling" => (2, 1, vec![8e307, 8e307], vec![4.0, -4.0]),
                    "cutoff-base" => (
                        2,
                        2,
                        vec![
                            2.0 * smallest,
                            2.0 * smallest,
                            2.0 * smallest,
                            3.0 * smallest,
                        ],
                        vec![smallest, 0.0],
                    ),
                    "cutoff-scaled" => (
                        2,
                        2,
                        vec![
                            4.0 * smallest,
                            4.0 * smallest,
                            4.0 * smallest,
                            6.0 * smallest,
                        ],
                        vec![smallest, 0.0],
                    ),
                    label => panic!("unknown NumPy extreme case {label}"),
                };
                let solution = dense_least_squares(rows, cols, &matrix, &rhs).unwrap();
                let expected_solution = parse_values(fields[2]);
                if fields[1] == "subnormal" {
                    assert_close(
                        &solution.solution,
                        &expected_solution,
                        1e-15,
                        CASES + extreme_count,
                        "subnormal least-squares solution",
                    );
                    assert_eq!(solution.residual_norm, smallest);
                } else {
                    if fields[1] == "cancelling" {
                        assert!(
                            solution.solution[0].abs().max(expected_solution[0].abs())
                                <= f64::from_bits(2),
                            "cancelling least-squares solution: Sema={} NumPy={}",
                            solution.solution[0],
                            expected_solution[0]
                        );
                    } else {
                        assert_close(
                            &solution.solution,
                            &expected_solution,
                            1e-14,
                            CASES + extreme_count,
                            "cutoff least-squares solution",
                        );
                    }
                    assert_close(
                        &[solution.residual_norm],
                        &[fields[3].parse().unwrap()],
                        1e-15,
                        CASES + extreme_count,
                        "extreme least-squares residual norm",
                    );
                }
                assert_eq!(solution.rank, fields[4].parse::<usize>().unwrap());
                assert_close(
                    &solution.singular_values,
                    &parse_values(fields[5]),
                    1e-15,
                    CASES + extreme_count,
                    "extreme least-squares singular value",
                );
                extreme_count += 1;
            }
            "TIMING" => numpy_timing = Some(fields[1].parse::<f64>().unwrap()),
            _ => {
                let index = fields[0].parse::<usize>().unwrap();
                assert_eq!(index, count);
                let case = &cases[index];
                let expected = parse_values(fields[2]);
                let factor =
                    dense_svd(case.rows, case.cols, &case.matrix).unwrap_or_else(|error| {
                        panic!("case {index} {}x{} failed: {error:?}", case.rows, case.cols)
                    });
                assert_eq!(factor.u.len(), case.rows * case.rows.min(case.cols));
                assert_eq!(factor.vt.len(), case.rows.min(case.cols) * case.cols);
                assert_eq!(factor.singular_values.len(), expected.len());
                let largest = expected.first().copied().unwrap_or(0.0);
                for (position, (actual, expected)) in
                    factor.singular_values.iter().zip(&expected).enumerate()
                {
                    let tolerance =
                        largest * 256.0 * f64::EPSILON * case.rows.max(case.cols) as f64
                            + expected.abs() * 5e-10;
                    assert!(
                        (actual - expected).abs() <= tolerance,
                        "case {index} singular {position}: {actual:e} != {expected:e}, tolerance={tolerance:e}"
                    );
                }
                let expected_rank = fields[1].parse::<usize>().unwrap();
                assert_eq!(
                    dense_rank(case.rows, case.cols, &case.matrix).unwrap(),
                    expected_rank,
                    "rank case {index}"
                );
                let retained_condition = if expected_rank <= 1 {
                    1.0
                } else {
                    expected[0] / expected[expected_rank - 1]
                };
                let solver_tolerance = 5e-10 + 1_024.0 * f64::EPSILON * retained_condition;
                let identity_tolerance = 2e-6 + solver_tolerance;
                let pseudoinverse = dense_pseudoinverse(case.rows, case.cols, &case.matrix)
                    .unwrap_or_else(|error| {
                        panic!(
                            "pseudoinverse case {index} {}x{} failed: {error:?}",
                            case.rows, case.cols
                        )
                    });
                assert_close(
                    &pseudoinverse,
                    &parse_values(fields[5]),
                    solver_tolerance,
                    index,
                    "pseudoinverse",
                );
                let left_projector = matmul(
                    case.rows,
                    case.cols,
                    case.rows,
                    &case.matrix,
                    &pseudoinverse,
                );
                let first = matmul(
                    case.rows,
                    case.rows,
                    case.cols,
                    &left_projector,
                    &case.matrix,
                );
                assert_identity(
                    &first,
                    &case.matrix,
                    identity_tolerance,
                    index,
                    "A A+ A = A",
                );
                assert_identity(
                    &left_projector,
                    &transpose(case.rows, &left_projector),
                    identity_tolerance,
                    index,
                    "(A A+)^T = A A+",
                );
                let right_projector = matmul(
                    case.cols,
                    case.rows,
                    case.cols,
                    &pseudoinverse,
                    &case.matrix,
                );
                let second = matmul(
                    case.cols,
                    case.cols,
                    case.rows,
                    &right_projector,
                    &pseudoinverse,
                );
                assert_identity(
                    &second,
                    &pseudoinverse,
                    identity_tolerance,
                    index,
                    "A+ A A+ = A+",
                );
                assert_identity(
                    &right_projector,
                    &transpose(case.cols, &right_projector),
                    identity_tolerance,
                    index,
                    "(A+ A)^T = A+ A",
                );
                let condition = dense_condition_number(case.rows, case.cols, &case.matrix).unwrap();
                let expected_condition = fields[3].parse::<f64>().unwrap();
                if expected_condition.is_infinite() {
                    assert!(
                        condition.is_infinite(),
                        "condition case {index}: {condition}"
                    );
                } else {
                    assert_close(
                        &[condition],
                        &[expected_condition],
                        solver_tolerance,
                        index,
                        "condition number",
                    );
                }
                let solution =
                    dense_least_squares(case.rows, case.cols, &case.matrix, &rhs(index, case.rows))
                        .unwrap_or_else(|error| {
                            panic!(
                                "least-squares case {index} {}x{} failed: {error:?}",
                                case.rows, case.cols
                            )
                        });
                assert_close(
                    &solution.solution,
                    &parse_values(fields[6]),
                    solver_tolerance,
                    index,
                    "least-squares solution",
                );
                assert_eq!(solution.rank, fields[7].parse::<usize>().unwrap());
                let expected_residual = fields[4].parse::<f64>().unwrap();
                if solution.rank == case.rows && case.rows <= case.cols {
                    let rhs = rhs(index, case.rows);
                    assert_exact_fit(
                        &case.matrix,
                        &solution.solution,
                        &rhs,
                        solution.residual_norm,
                        index,
                        "Sema exact fit",
                    );
                    assert_exact_fit(
                        &case.matrix,
                        &parse_values(fields[6]),
                        &rhs,
                        expected_residual,
                        index,
                        "NumPy exact fit",
                    );
                } else {
                    assert_close(
                        &[solution.residual_norm],
                        &[expected_residual],
                        solver_tolerance,
                        index,
                        "least-squares residual norm",
                    );
                }
                assert_eq!(solution.singular_values, factor.singular_values);
                count += 1;
            }
        }
    }
    assert_eq!(count, CASES);
    assert_eq!(extreme_count, 4);
    eprintln!(
        "D121-EVIDENCE gate=svd-numpy cases={count} max-dimension=16 python={PINNED_PYTHON} numpy={PINNED_NUMPY} divergences=0"
    );
    eprintln!(
        "D125-EVIDENCE gate=svd-solvers-numpy cases={count} extremes={extreme_count} max-dimension=16 operations=pinv,lstsq,cond moore-penrose-conditions=4 python={PINNED_PYTHON} numpy={PINNED_NUMPY} divergences=1 acknowledged-divergence=subnormal-residual-norm:numpy-zero,sema-minimum-subnormal"
    );
    eprintln!(
        "D121-TIMING gate=svd-numpy oracle-wall={oracle_wall:?} numpy-reported={:.6}s kernels={:?}",
        numpy_timing.unwrap(),
        kernel_started.elapsed()
    );
}

#[test]
fn svd_contract_is_scale_relative_deterministic_and_bounded() {
    for scale in [1e-200, 1e-12, 1.0, 1e12, 1e200] {
        let matrix = [scale, 0.0, 0.0, 0.5 * scale];
        let first = dense_svd(2, 2, &matrix).unwrap();
        let second = dense_svd(2, 2, &matrix).unwrap();
        assert_eq!(first.u, second.u);
        assert_eq!(first.singular_values, second.singular_values);
        assert_eq!(first.vt, second.vt);
        assert_eq!(dense_rank(2, 2, &matrix).unwrap(), 2);
    }
    assert_eq!(dense_rank(1, 1, &[1e-300]).unwrap(), 1);
    assert_eq!(dense_rank(2, 2, &[1e308, 0.0, 0.0, 5e307]).unwrap(), 2);
    assert_eq!(dense_rank(2, 3, &[0.0; 6]).unwrap(), 0);
    assert!(matches!(
        dense_svd(0, 2, &[]),
        Err(LinalgError::Shape { .. })
    ));
    assert!(matches!(
        dense_svd(2, 2, &[1.0, f64::NAN, 0.0, 1.0]),
        Err(LinalgError::NonFinite { .. })
    ));
    assert!(matches!(
        dense_svd(28, 28, &vec![0.0; 28 * 28]),
        Err(LinalgError::Resource { .. })
    ));
    assert_eq!(dense_pseudoinverse(2, 3, &[0.0; 6]).unwrap(), vec![0.0; 6]);
    assert!(dense_condition_number(2, 3, &[0.0; 6])
        .unwrap()
        .is_infinite());
    let zero_solution = dense_least_squares(2, 3, &[0.0; 6], &[3.0, 4.0]).unwrap();
    assert_eq!(zero_solution.solution, vec![0.0; 3]);
    assert_eq!(zero_solution.residual_norm, 5.0);
    assert_eq!(zero_solution.rank, 0);
    let extreme_solution = dense_least_squares(1, 1, &[1e200], &[1e200]).unwrap();
    assert_eq!(extreme_solution.solution, vec![1.0]);
    assert_eq!(extreme_solution.residual_norm, 0.0);
    assert_eq!(extreme_solution.rank, 1);
    let cancelling_solution = dense_least_squares(2, 1, &[8e307, 8e307], &[4.0, -4.0]).unwrap();
    assert_eq!(cancelling_solution.solution, vec![0.0]);
    assert_eq!(cancelling_solution.residual_norm, 32.0_f64.sqrt());
    assert_eq!(cancelling_solution.rank, 1);
    let smallest = f64::from_bits(1);
    let subnormal_solution =
        dense_least_squares(2, 1, &[smallest, smallest], &[smallest, 0.0]).unwrap();
    assert!((subnormal_solution.solution[0] - 0.5).abs() <= f64::EPSILON);
    assert_eq!(subnormal_solution.residual_norm, smallest);
    assert_eq!(subnormal_solution.rank, 1);
    let cutoff_matrix = [
        2.0 * smallest,
        2.0 * smallest,
        2.0 * smallest,
        3.0 * smallest,
    ];
    let scaled_cutoff_matrix = cutoff_matrix.map(|value| 2.0 * value);
    let cutoff_solution = dense_least_squares(2, 2, &cutoff_matrix, &[smallest, 0.0]).unwrap();
    let scaled_cutoff_solution =
        dense_least_squares(2, 2, &scaled_cutoff_matrix, &[smallest, 0.0]).unwrap();
    assert_eq!(dense_rank(2, 2, &cutoff_matrix).unwrap(), 2);
    assert_eq!(dense_rank(2, 2, &scaled_cutoff_matrix).unwrap(), 2);
    assert_eq!(cutoff_solution.rank, 2);
    assert_eq!(scaled_cutoff_solution.rank, 2);
    assert_close(
        &cutoff_solution.solution,
        &[1.5, -1.0],
        1e-14,
        CASES + 4,
        "subnormal cutoff solution",
    );
    assert_close(
        &scaled_cutoff_solution.solution,
        &[0.75, -0.5],
        1e-14,
        CASES + 5,
        "scaled subnormal cutoff solution",
    );
    assert_eq!(cutoff_solution.residual_norm, 0.0);
    assert_eq!(scaled_cutoff_solution.residual_norm, 0.0);
    let cutoff_condition = dense_condition_number(2, 2, &cutoff_matrix).unwrap();
    let scaled_cutoff_condition = dense_condition_number(2, 2, &scaled_cutoff_matrix).unwrap();
    assert!(cutoff_condition.is_finite());
    assert!(
        (cutoff_condition - scaled_cutoff_condition).abs()
            <= 32.0 * f64::EPSILON * cutoff_condition
    );
    assert!(matches!(
        dense_pseudoinverse(2, 2, &cutoff_matrix),
        Err(LinalgError::NonFinite { .. })
    ));
    assert!(matches!(
        dense_pseudoinverse(2, 2, &scaled_cutoff_matrix),
        Err(LinalgError::NonFinite { .. })
    ));
    let representable_inverse_matrix = [2e-308, 2e-308, 2e-308, 3e-308];
    assert_close(
        &dense_pseudoinverse(2, 2, &representable_inverse_matrix).unwrap(),
        &[1.5e308, -1e308, -1e308, 1e308],
        1e-14,
        CASES + 6,
        "pseudoinverse with unrepresentable intermediate reciprocal",
    );
    assert!(matches!(
        dense_pseudoinverse(2, 2, &[1.0, f64::NAN, 0.0, 1.0]),
        Err(LinalgError::NonFinite { .. })
    ));
    assert!(matches!(
        dense_least_squares(2, 1, &[1.0, 1.0], &[1.0]),
        Err(LinalgError::Shape { .. })
    ));
    assert!(matches!(
        dense_least_squares(2, 2, &[f64::NAN, 0.0, 0.0, 1.0], &[1.0]),
        Err(LinalgError::Shape { .. })
    ));
    assert!(matches!(
        dense_least_squares(2, 1, &[1.0, 1.0], &[1.0, f64::NAN]),
        Err(LinalgError::NonFinite { .. })
    ));
    assert!(matches!(
        dense_condition_number(28, 28, &vec![0.0; 28 * 28]),
        Err(LinalgError::Resource { .. })
    ));
}
