//! Pinned differential oracle for the bounded sparse (CSR f64) and dense
//! complex linear-algebra slices: one subprocess executes SciPy 1.17.1
//! (`scipy.sparse`) and NumPy 2.4.6 (complex128 dense) over 1,060 seeded
//! cases. Sparse construction is compared structurally (exact indptr/indices
//! and bit-exact values); every numeric lane is compared under explicit
//! forward-error bounds. Zero divergence is required.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use sema_math::{complex_matmul, complex_matvec, complex_solve, Complex64, CsrMatrix};

const PINNED_PYTHON: &str = "3.12.12";
const PINNED_NUMPY: &str = "2.4.6";
const PINNED_SCIPY: &str = "1.17.1";
const SPARSE_CASES: usize = 400;
const SPARSE_SOLVE_CASES: usize = 300;
const COMPLEX_CASES: usize = 360;
const CASES: usize = SPARSE_CASES + SPARSE_SOLVE_CASES + COMPLEX_CASES;
const SEED: u64 = 0x5345_4D41_5350_4358;

fn oracle_python() -> Option<OsString> {
    for variable in ["SEMA_SPARSE_COMPLEX_PYTHON", "SEMA_PYTHON"] {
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

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }

    fn signed_unit(&mut self) -> f64 {
        let fraction = (self.next() >> 11) as f64 * (1.0 / (1_u64 << 53) as f64);
        2.0 * fraction - 1.0
    }

    fn scaled(&mut self, decades: i32) -> f64 {
        let exponent = self.below(2 * decades as usize + 1) as i32 - decades;
        let mut value = self.signed_unit() * 10_f64.powi(exponent);
        if value == 0.0 {
            value = 10_f64.powi(exponent);
        }
        value
    }
}

// ---- case shapes -------------------------------------------------------------

struct SparseCase {
    rows: usize,
    cols: usize,
    row_indices: Vec<usize>,
    col_indices: Vec<usize>,
    values: Vec<f64>,
    x: Vec<f64>,
    b_cols: usize,
    b: Vec<f64>,
}

struct SparseSolveCase {
    n: usize,
    row_indices: Vec<usize>,
    col_indices: Vec<usize>,
    values: Vec<f64>,
    rhs: Vec<f64>,
}

enum ComplexOp {
    Matmul,
    Matvec,
    Solve,
}

struct ComplexCase {
    op: ComplexOp,
    a_rows: usize,
    a_cols: usize,
    a: Vec<Complex64>,
    b_cols: usize,
    b: Vec<Complex64>,
}

fn unique_pattern(
    rng: &mut SplitMix64,
    rows: usize,
    cols: usize,
    target: usize,
) -> (Vec<usize>, Vec<usize>) {
    let mut seen = std::collections::BTreeSet::new();
    let mut row_indices = Vec::with_capacity(target);
    let mut col_indices = Vec::with_capacity(target);
    let mut attempts = 0usize;
    while seen.len() < target && attempts < target * 8 + 32 {
        attempts += 1;
        let row = rng.below(rows);
        let col = rng.below(cols);
        if seen.insert((row, col)) {
            row_indices.push(row);
            col_indices.push(col);
        }
    }
    (row_indices, col_indices)
}

fn sparse_case(index: usize) -> SparseCase {
    let mut rng = SplitMix64::new(index as u64);
    let rows = rng.below(24) + 1;
    let cols = rng.below(24) + 1;
    let (row_indices, col_indices) = if index % 29 == 0 {
        (Vec::new(), Vec::new())
    } else if index % 17 == 0 && rows * cols <= 48 {
        // Structurally full matrix through the sparse path.
        let mut r = Vec::with_capacity(rows * cols);
        let mut c = Vec::with_capacity(rows * cols);
        for row in 0..rows {
            for col in 0..cols {
                r.push(row);
                c.push(col);
            }
        }
        (r, c)
    } else {
        let target = rng.below((rows * cols).min(48)) + 1;
        unique_pattern(&mut rng, rows, cols, target)
    };
    let values = (0..row_indices.len()).map(|_| rng.scaled(6)).collect();
    let x = (0..cols).map(|_| rng.scaled(3)).collect();
    let b_cols = rng.below(6) + 1;
    let b = (0..cols * b_cols).map(|_| rng.scaled(3)).collect();
    SparseCase {
        rows,
        cols,
        row_indices,
        col_indices,
        values,
        x,
        b_cols,
        b,
    }
}

fn sparse_solve_case(index: usize) -> SparseSolveCase {
    let mut rng = SplitMix64::new(0x1000 + index as u64);
    let n = rng.below(32) + 1;
    let mut row_indices = Vec::new();
    let mut col_indices = Vec::new();
    let mut values = Vec::new();
    for row in 0..n {
        let mut off_sum = 0.0;
        let mut used = std::collections::BTreeSet::new();
        used.insert(row);
        for _ in 0..rng.below(4) {
            let col = rng.below(n);
            if used.insert(col) {
                let value = rng.scaled(2);
                off_sum += value.abs();
                row_indices.push(row);
                col_indices.push(col);
                values.push(value);
            }
        }
        // Strict diagonal dominance keeps every system well-conditioned.
        let sign = if rng.next() % 2 == 0 { 1.0 } else { -1.0 };
        row_indices.push(row);
        col_indices.push(row);
        values.push(sign * (1.0 + 1.5 * off_sum));
    }
    let rhs = (0..n).map(|_| rng.scaled(2)).collect();
    SparseSolveCase {
        n,
        row_indices,
        col_indices,
        values,
        rhs,
    }
}

fn complex_case(index: usize) -> ComplexCase {
    let mut rng = SplitMix64::new(0x2000 + index as u64);
    let z = |rng: &mut SplitMix64| {
        Complex64::new(rng.scaled(3), rng.scaled(3)).expect("finite seeded component")
    };
    match index % 3 {
        0 => {
            let a_rows = rng.below(8) + 1;
            let a_cols = rng.below(8) + 1;
            let b_cols = rng.below(8) + 1;
            ComplexCase {
                op: ComplexOp::Matmul,
                a_rows,
                a_cols,
                a: (0..a_rows * a_cols).map(|_| z(&mut rng)).collect(),
                b_cols,
                b: (0..a_cols * b_cols).map(|_| z(&mut rng)).collect(),
            }
        }
        1 => {
            let a_rows = rng.below(12) + 1;
            let a_cols = rng.below(12) + 1;
            ComplexCase {
                op: ComplexOp::Matvec,
                a_rows,
                a_cols,
                a: (0..a_rows * a_cols).map(|_| z(&mut rng)).collect(),
                b_cols: 1,
                b: (0..a_cols).map(|_| z(&mut rng)).collect(),
            }
        }
        _ => {
            let n = rng.below(12) + 1;
            let mut a = vec![Complex64::ZERO; n * n];
            for row in 0..n {
                let mut off_sum = 0.0;
                for col in 0..n {
                    if col != row {
                        let value = z(&mut rng);
                        off_sum += value.real().abs().max(value.imag().abs());
                        a[row * n + col] = value;
                    }
                }
                a[row * n + row] =
                    Complex64::new(1.0 + 1.5 * off_sum, 0.5 * (1.0 + off_sum)).expect("finite");
            }
            ComplexCase {
                op: ComplexOp::Solve,
                a_rows: n,
                a_cols: n,
                a,
                b_cols: 1,
                b: (0..n).map(|_| z(&mut rng)).collect(),
            }
        }
    }
}

// ---- payload -------------------------------------------------------------------

fn csv_f64(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format!("{value:.17e}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn csv_usize(values: &[usize]) -> String {
    values
        .iter()
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn csv_complex(values: &[Complex64]) -> String {
    values
        .iter()
        .flat_map(|value| [value.real(), value.imag()])
        .map(|value| format!("{value:.17e}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn payload(sparse: &[SparseCase], solves: &[SparseSolveCase], complexes: &[ComplexCase]) -> String {
    let mut out = format!("SEMA-SPARSE-COMPLEX\t{CASES}\n");
    for (index, case) in sparse.iter().enumerate() {
        writeln!(
            out,
            "S\t{index}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            case.rows,
            case.cols,
            csv_usize(&case.row_indices),
            csv_usize(&case.col_indices),
            csv_f64(&case.values),
            csv_f64(&case.x),
            case.b_cols,
            csv_f64(&case.b),
        )
        .unwrap();
    }
    for (index, case) in solves.iter().enumerate() {
        writeln!(
            out,
            "V\t{index}\t{}\t{}\t{}\t{}\t{}",
            case.n,
            csv_usize(&case.row_indices),
            csv_usize(&case.col_indices),
            csv_f64(&case.values),
            csv_f64(&case.rhs),
        )
        .unwrap();
    }
    for (index, case) in complexes.iter().enumerate() {
        let op = match case.op {
            ComplexOp::Matmul => "CM",
            ComplexOp::Matvec => "CX",
            ComplexOp::Solve => "CS",
        };
        writeln!(
            out,
            "{op}\t{index}\t{}\t{}\t{}\t{}\t{}",
            case.a_rows,
            case.a_cols,
            case.b_cols,
            csv_complex(&case.a),
            csv_complex(&case.b),
        )
        .unwrap();
    }
    out
}

fn parse_f64s(text: &str) -> Vec<f64> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(',')
            .map(|value| value.parse().unwrap())
            .collect()
    }
}

fn parse_usizes(text: &str) -> Vec<usize> {
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(',')
            .map(|value| value.parse().unwrap())
            .collect()
    }
}

const ORACLE: &str = r#"
import pathlib, platform, sys, time, warnings
started = time.perf_counter()
try:
    import numpy as np
    import scipy
    import scipy.sparse
    from scipy.sparse.linalg import spsolve
except Exception as error:
    raise SystemExit(f"oracle import failed: {error}")
if platform.python_version() != "3.12.12":
    raise SystemExit(f"expected CPython 3.12.12, got {platform.python_version()}")
if np.__version__ != "2.4.6":
    raise SystemExit(f"expected NumPy 2.4.6, got {np.__version__}")
if scipy.__version__ != "1.17.1":
    raise SystemExit(f"expected SciPy 1.17.1, got {scipy.__version__}")
warnings.filterwarnings("ignore")

def floats(text):
    return np.array([float(v) for v in text.split(",")] if text else [], dtype=np.float64)

def ints(text):
    return np.array([int(v) for v in text.split(",")] if text else [], dtype=np.int64)

def complexes(text):
    raw = floats(text)
    return (raw[0::2] + 1j * raw[1::2]).astype(np.complex128)

def csv(values):
    return ",".join(repr(float(v)) for v in np.asarray(values).ravel())

def ccsv(values):
    flat = np.asarray(values).ravel()
    out = []
    for v in flat:
        out.append(repr(float(v.real)))
        out.append(repr(float(v.imag)))
    return ",".join(out)

lines = pathlib.Path(sys.argv[1]).read_text().splitlines()
header = lines.pop(0).split("\t")
assert header[0] == "SEMA-SPARSE-COMPLEX"
print("META|" + platform.python_version() + "|" + np.__version__ + "|" + scipy.__version__)
for line in lines:
    fields = line.split("\t")
    tag, index = fields[0], fields[1]
    if tag == "S":
        rows, cols = int(fields[2]), int(fields[3])
        ri, ci, vals = ints(fields[4]), ints(fields[5]), floats(fields[6])
        x = floats(fields[7])
        b_cols = int(fields[8])
        b = floats(fields[9]).reshape(cols, b_cols)
        a = scipy.sparse.coo_matrix((vals, (ri, ci)), shape=(rows, cols)).tocsr()
        a.sort_indices()
        ax = a @ x
        ab = a @ b
        print("S|%s|%s|%s|%s|%s|%s" % (
            index,
            ",".join(str(int(v)) for v in a.indptr),
            ",".join(str(int(v)) for v in a.indices),
            csv(a.data),
            csv(ax),
            csv(ab),
        ))
    elif tag == "V":
        n = int(fields[2])
        ri, ci, vals = ints(fields[3]), ints(fields[4]), floats(fields[5])
        rhs = floats(fields[6])
        a = scipy.sparse.coo_matrix((vals, (ri, ci)), shape=(n, n)).tocsc()
        solution = np.atleast_1d(spsolve(a, rhs))
        print("V|%s|%s" % (index, csv(solution)))
    else:
        a_rows, a_cols, b_cols = int(fields[2]), int(fields[3]), int(fields[4])
        a = complexes(fields[5]).reshape(a_rows, a_cols)
        if tag == "CM":
            b = complexes(fields[6]).reshape(a_cols, b_cols)
            print("CM|%s|%s" % (index, ccsv(a @ b)))
        elif tag == "CX":
            x = complexes(fields[6])
            print("CX|%s|%s" % (index, ccsv(a @ x)))
        else:
            b = complexes(fields[6])
            print("CS|%s|%s" % (index, ccsv(np.linalg.solve(a, b))))
print("TIMING|%.9f" % (time.perf_counter() - started))
"#;

// ---- comparison ---------------------------------------------------------------

/// Forward-error tolerance for a checked dot product: proportional to the
/// cancellation-free magnitude bound, never to the (possibly cancelled) result.
fn dot_tolerance(bound: f64, terms: usize) -> f64 {
    512.0 * f64::EPSILON * bound * (terms.max(1) as f64) + 1e-290
}

fn assert_close(actual: f64, expected: f64, tolerance: f64, what: &str) -> bool {
    if (actual - expected).abs() <= tolerance {
        return true;
    }
    eprintln!("DIVERGENCE {what}: {actual:e} != {expected:e} (tolerance {tolerance:e})");
    false
}

#[test]
fn sparse_and_complex_linalg_match_pinned_scipy_and_numpy() {
    let Some(python) = oracle_python() else {
        assert!(
            !require_oracle(),
            "pinned SciPy/NumPy sparse-complex oracle is required"
        );
        eprintln!("W2-EVIDENCE gate=sparse-complex-linalg SKIP cause=pinned-python-unavailable");
        return;
    };
    let sparse_cases: Vec<SparseCase> = (0..SPARSE_CASES).map(sparse_case).collect();
    let solve_cases: Vec<SparseSolveCase> =
        (0..SPARSE_SOLVE_CASES).map(sparse_solve_case).collect();
    let complex_cases: Vec<ComplexCase> = (0..COMPLEX_CASES).map(complex_case).collect();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "sema-sparse-complex-{}-{unique}.txt",
        std::process::id()
    ));
    std::fs::write(&path, payload(&sparse_cases, &solve_cases, &complex_cases)).unwrap();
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
            eprintln!(
                "W2-EVIDENCE gate=sparse-complex-linalg SKIP cause=python-launch-failed error={error}"
            );
            return;
        }
        Err(error) => panic!("failed to launch sparse-complex oracle {python:?}: {error}"),
    };
    assert!(
        output.status.success(),
        "sparse-complex oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let kernel_started = Instant::now();
    let mut checked = 0usize;
    let mut divergences = 0usize;
    let mut oracle_timing = None;
    for row in String::from_utf8(output.stdout).unwrap().lines() {
        let fields: Vec<&str> = row.split('|').collect();
        match fields[0] {
            "META" => {
                assert_eq!(fields[1], PINNED_PYTHON);
                assert_eq!(fields[2], PINNED_NUMPY);
                assert_eq!(fields[3], PINNED_SCIPY);
            }
            "TIMING" => oracle_timing = Some(fields[1].parse::<f64>().unwrap()),
            "S" => {
                let index: usize = fields[1].parse().unwrap();
                let case = &sparse_cases[index];
                let matrix = CsrMatrix::from_coo(
                    case.rows,
                    case.cols,
                    &case.row_indices,
                    &case.col_indices,
                    &case.values,
                )
                .unwrap_or_else(|error| panic!("sparse case {index} rejected: {error:?}"));
                // Structural comparison is exact: same canonical CSR.
                assert_eq!(matrix.indptr(), parse_usizes(fields[2]), "S{index} indptr");
                assert_eq!(
                    matrix.indices(),
                    parse_usizes(fields[3]),
                    "S{index} indices"
                );
                let scipy_values = parse_f64s(fields[4]);
                assert_eq!(matrix.values(), scipy_values, "S{index} values (bit-exact)");
                // Numeric lanes under forward-error bounds.
                let expected_ax = parse_f64s(fields[5]);
                let actual_ax = matrix.matvec(&case.x).unwrap();
                for (row_index, (actual, expected)) in
                    actual_ax.iter().zip(&expected_ax).enumerate()
                {
                    let bound: f64 = (matrix.indptr()[row_index]..matrix.indptr()[row_index + 1])
                        .map(|p| (matrix.values()[p] * case.x[matrix.indices()[p]]).abs())
                        .sum();
                    if !assert_close(
                        *actual,
                        *expected,
                        dot_tolerance(bound, case.cols),
                        &format!("S{index} matvec row {row_index}"),
                    ) {
                        divergences += 1;
                    }
                }
                let expected_ab = parse_f64s(fields[6]);
                let actual_ab = matrix
                    .matmul_dense(case.cols, case.b_cols, &case.b)
                    .unwrap();
                for (flat, (actual, expected)) in actual_ab.iter().zip(&expected_ab).enumerate() {
                    let row_index = flat / case.b_cols;
                    let col = flat % case.b_cols;
                    let bound: f64 = (matrix.indptr()[row_index]..matrix.indptr()[row_index + 1])
                        .map(|p| {
                            (matrix.values()[p] * case.b[matrix.indices()[p] * case.b_cols + col])
                                .abs()
                        })
                        .sum();
                    if !assert_close(
                        *actual,
                        *expected,
                        dot_tolerance(bound, case.cols),
                        &format!("S{index} matmul element {flat}"),
                    ) {
                        divergences += 1;
                    }
                }
                checked += 1;
            }
            "V" => {
                let index: usize = fields[1].parse().unwrap();
                let case = &solve_cases[index];
                let matrix = CsrMatrix::from_coo(
                    case.n,
                    case.n,
                    &case.row_indices,
                    &case.col_indices,
                    &case.values,
                )
                .unwrap();
                let expected = parse_f64s(fields[2]);
                let actual = matrix
                    .solve(&case.rhs)
                    .unwrap_or_else(|error| panic!("V{index} solve failed: {error:?}"));
                let scale = expected.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
                for (position, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
                    if !assert_close(
                        *actual,
                        *expected,
                        1e-9 * (scale + 1.0),
                        &format!("V{index} solution {position}"),
                    ) {
                        divergences += 1;
                    }
                }
                checked += 1;
            }
            "CM" | "CX" | "CS" => {
                let index: usize = fields[1].parse().unwrap();
                let case = &complex_cases[index];
                let expected_raw = parse_f64s(fields[2]);
                let actual = match case.op {
                    ComplexOp::Matmul => complex_matmul(
                        case.a_rows,
                        case.a_cols,
                        &case.a,
                        case.a_cols,
                        case.b_cols,
                        &case.b,
                    )
                    .unwrap(),
                    ComplexOp::Matvec => {
                        complex_matvec(case.a_rows, case.a_cols, &case.a, &case.b).unwrap()
                    }
                    ComplexOp::Solve => complex_solve(case.a_rows, &case.a, &case.b)
                        .unwrap_or_else(|error| panic!("CS{index} solve failed: {error:?}")),
                };
                assert_eq!(expected_raw.len(), actual.len() * 2, "{index} result size");
                match case.op {
                    ComplexOp::Solve => {
                        let scale = expected_raw.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
                        for (position, value) in actual.iter().enumerate() {
                            for (component, actual_part) in [(0, value.real()), (1, value.imag())] {
                                if !assert_close(
                                    actual_part,
                                    expected_raw[2 * position + component],
                                    1e-9 * (scale + 1.0),
                                    &format!("CS{index} component {position}.{component}"),
                                ) {
                                    divergences += 1;
                                }
                            }
                        }
                    }
                    _ => {
                        for (position, value) in actual.iter().enumerate() {
                            let (row, col) = (position / case.b_cols, position % case.b_cols);
                            let bound: f64 = (0..case.a_cols)
                                .map(|k| {
                                    let a = case.a[row * case.a_cols + k];
                                    let b = case.b[k * case.b_cols + col];
                                    let am = a.real().abs() + a.imag().abs();
                                    let bm = b.real().abs() + b.imag().abs();
                                    am * bm
                                })
                                .sum();
                            let tolerance = dot_tolerance(bound, case.a_cols);
                            for (component, actual_part) in [(0, value.real()), (1, value.imag())] {
                                if !assert_close(
                                    actual_part,
                                    expected_raw[2 * position + component],
                                    tolerance,
                                    &format!("C{index} element {position}.{component}"),
                                ) {
                                    divergences += 1;
                                }
                            }
                        }
                    }
                }
                checked += 1;
            }
            other => panic!("unexpected oracle row tag {other:?}"),
        }
    }
    assert_eq!(checked, CASES, "oracle must answer every case");
    assert_eq!(divergences, 0, "sparse/complex oracle divergences");
    eprintln!(
        "W2-EVIDENCE gate=sparse-complex-linalg cases={checked} sparse={SPARSE_CASES} \
         sparse-solve={SPARSE_SOLVE_CASES} complex={COMPLEX_CASES} python={PINNED_PYTHON} \
         numpy={PINNED_NUMPY} scipy={PINNED_SCIPY} divergences={divergences}"
    );
    eprintln!(
        "W2-TIMING gate=sparse-complex-linalg oracle-wall={oracle_wall:?} oracle-reported={:.6}s compare={:?}",
        oracle_timing.unwrap(),
        kernel_started.elapsed()
    );
}
