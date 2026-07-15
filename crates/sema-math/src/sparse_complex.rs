//! Equation-value glue for bounded public sparse CSR and dense complex linear
//! algebra. Sparse products, transpose, pivoted LU, solves, least squares, and
//! dominant-eigen iteration preserve sparse storage and fail with typed limits.

use std::rc::Rc;

use num_traits::ToPrimitive;

use crate::approx_domains::Complex64;
use crate::complex_linalg::{
    complex_cholesky, complex_determinant, complex_hermitian_eigen, complex_inverse,
    complex_lu_decomposition, complex_matmul, complex_matrix_exponential, complex_matrix_logarithm,
    complex_matrix_sqrt, complex_matvec, complex_qr, complex_solve, complex_svd, ComplexSvdFactor,
};
use crate::matrix::{checked_matrix, checked_vector};
use crate::sparse::CsrMatrix;
use crate::value::{MathError, MathValue};
use crate::LinalgError;

type R<T> = Result<T, MathError>;

const SPARSE_ATLAS: &str = "§30 sparse linear algebra";
const DENSE_ATLAS: &str = "§30 dense linear algebra";

fn linalg_error(operation: &str, atlas: &str, error: LinalgError) -> MathError {
    match error {
        LinalgError::Shape { detail } => MathError::ShapeError {
            expected: format!("valid {operation} dimensions"),
            got: detail,
        },
        LinalgError::Singular { detail } => MathError::SingularMatrix { detail },
        LinalgError::IllConditioned {
            condition,
            residual,
            detail,
        } => MathError::IllConditioned {
            condition,
            residual,
            detail,
        },
        LinalgError::NonSymmetric { max_asymmetry } => MathError::NonSymmetric { max_asymmetry },
        LinalgError::NonFinite { what } => MathError::NonFinite { what },
        LinalgError::Unsupported { what } => MathError::NotImplemented {
            atlas: atlas.into(),
            symbol: what,
        },
        LinalgError::Resource { detail } => MathError::ResourceLimit {
            msg: format!("{operation}: {detail}"),
        },
    }
}

fn dtype(expected: &str, got: &MathValue) -> MathError {
    MathError::DTypeError {
        expected: expected.into(),
        got: got.type_name().into(),
    }
}

fn shape_err(expected: &str, got: &MathValue) -> MathError {
    MathError::ShapeError {
        expected: expected.into(),
        got: got.type_name().into(),
    }
}

// ---- exact-index extraction ------------------------------------------------

fn exact_usize(value: &MathValue, what: &str) -> R<usize> {
    let rational = value
        .exact_rational()
        .ok_or_else(|| MathError::DTypeError {
            expected: format!("exact integer {what}"),
            got: value.type_name().into(),
        })?;
    if !num_traits::One::is_one(rational.denom()) {
        return Err(MathError::DTypeError {
            expected: format!("exact integer {what}"),
            got: format!("rational {rational}"),
        });
    }
    rational
        .numer()
        .to_usize()
        .ok_or_else(|| MathError::DomainError {
            msg: format!("{what} must be a non-negative machine-sized integer"),
        })
}

fn exact_usize_list(value: &MathValue, what: &str) -> R<Vec<usize>> {
    let MathValue::List(items) = value else {
        return Err(MathError::DTypeError {
            expected: format!("list of exact integer {what}"),
            got: value.type_name().into(),
        });
    };
    items
        .iter()
        .map(|item| exact_usize(item, what))
        .collect::<R<Vec<_>>>()
}

// ---- complex conversions -----------------------------------------------------

fn promote_real(value: f64, what: &str) -> R<Complex64> {
    Complex64::new(value, 0.0).map_err(|_| MathError::NonFinite { what: what.into() })
}

/// Interpret `v` as a rank-2 complex matrix: complex matrices pass through,
/// finite real matrices promote exactly. `Ok(None)` means "not matrix-shaped".
fn as_complex_matrix(v: &MathValue, operation: &str) -> R<Option<(usize, usize, Vec<Complex64>)>> {
    if let MathValue::ComplexMatrix { rows, cols, data } = v {
        return Ok(Some((*rows, *cols, data.clone())));
    }
    if matches!(v, MathValue::ComplexVector(_) | MathValue::SparseMatrix(_)) {
        return Ok(None);
    }
    let Some((rows, cols, data)) = checked_matrix(v, operation)? else {
        return Ok(None);
    };
    let promoted = data
        .into_iter()
        .enumerate()
        .map(|(index, value)| promote_real(value, &format!("{operation} matrix element {index}")))
        .collect::<R<Vec<_>>>()?;
    Ok(Some((rows, cols, promoted)))
}

/// Interpret `v` as a complex vector, promoting finite real vectors exactly.
fn as_complex_vector(v: &MathValue, operation: &str) -> R<Option<Vec<Complex64>>> {
    if let MathValue::ComplexVector(values) = v {
        return Ok(Some(values.clone()));
    }
    if matches!(
        v,
        MathValue::ComplexMatrix { .. } | MathValue::SparseMatrix(_)
    ) {
        return Ok(None);
    }
    let Some(values) = checked_vector(v, operation)? else {
        return Ok(None);
    };
    values
        .into_iter()
        .enumerate()
        .map(|(index, value)| promote_real(value, &format!("{operation} vector element {index}")))
        .collect::<R<Vec<_>>>()
        .map(Some)
}

fn is_complex(v: &MathValue) -> bool {
    matches!(
        v,
        MathValue::ComplexVector(_) | MathValue::ComplexMatrix { .. }
    )
}

fn complex_matrix_value(
    rows: usize,
    cols: usize,
    data: Vec<Complex64>,
    preserve_complex: bool,
) -> MathValue {
    if preserve_complex || data.iter().any(|value| value.imag() != 0.0) {
        MathValue::ComplexMatrix { rows, cols, data }
    } else {
        MathValue::Matrix {
            rows,
            cols,
            data: data.into_iter().map(Complex64::real).collect(),
        }
    }
}

fn square_complex(value: &MathValue, operation: &str) -> R<(usize, Vec<Complex64>, bool)> {
    let preserve_complex = is_complex(value);
    let (rows, cols, data) = as_complex_matrix(value, operation)?
        .ok_or_else(|| shape_err(&format!("square matrix for {operation}"), value))?;
    if rows != cols {
        return Err(MathError::ShapeError {
            expected: format!("square matrix for {operation}"),
            got: format!("{rows}x{cols}"),
        });
    }
    Ok((rows, data, preserve_complex))
}

// ---- checked real kernels for the named matmul/matvec spellings -------------

const MAX_REAL_ELEMENTS: usize = 1_000_000;
const MAX_REAL_WORK: usize = 10_000_000;

fn real_resource(what: &str, value: usize, limit: usize) -> MathError {
    MathError::ResourceLimit {
        msg: format!("{what} {value} exceeds the {limit} limit"),
    }
}

fn real_checked_product(factors: &[usize], limit: usize, what: &str) -> R<usize> {
    let value = factors.iter().try_fold(1usize, |value, factor| {
        value.checked_mul(*factor).ok_or(MathError::ResourceLimit {
            msg: format!("{what} overflows usize"),
        })
    })?;
    if value > limit {
        return Err(real_resource(what, value, limit));
    }
    Ok(value)
}

fn real_finite(value: f64, what: &str) -> R<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::NonFinite { what: what.into() })
    }
}

fn real_matmul(
    a_rows: usize,
    a_cols: usize,
    a: &[f64],
    b_rows: usize,
    b_cols: usize,
    b: &[f64],
) -> R<MathValue> {
    if a_cols != b_rows {
        return Err(MathError::ShapeError {
            expected: "inner dimensions to agree".into(),
            got: format!("({a_rows}x{a_cols}) @ ({b_rows}x{b_cols})"),
        });
    }
    let elements = real_checked_product(
        &[a_rows, b_cols],
        MAX_REAL_ELEMENTS,
        "matmul result element count",
    )?;
    real_checked_product(&[a_rows, a_cols, b_cols], MAX_REAL_WORK, "matmul work")?;
    let mut out = vec![0.0; elements];
    for i in 0..a_rows {
        for j in 0..b_cols {
            let mut sum = 0.0;
            for k in 0..a_cols {
                let product = real_finite(a[i * a_cols + k] * b[k * b_cols + j], "matmul product")?;
                sum = real_finite(sum + product, "matmul accumulation")?;
            }
            out[i * b_cols + j] = sum;
        }
    }
    Ok(MathValue::Matrix {
        rows: a_rows,
        cols: b_cols,
        data: out,
    })
}

fn real_matvec(rows: usize, cols: usize, a: &[f64], x: &[f64]) -> R<MathValue> {
    if x.len() != cols {
        return Err(MathError::ShapeError {
            expected: format!("a length-{cols} vector"),
            got: format!("length {}", x.len()),
        });
    }
    real_checked_product(&[rows, cols], MAX_REAL_WORK, "matvec work")?;
    let mut out = vec![0.0; rows];
    for (row, slot) in out.iter_mut().enumerate() {
        let mut sum = 0.0;
        for (col, value) in x.iter().enumerate() {
            let product = real_finite(a[row * cols + col] * value, "matvec product")?;
            sum = real_finite(sum + product, "matvec accumulation")?;
        }
        *slot = sum;
    }
    Ok(MathValue::Vector(out))
}

// ---- public equation entry points -------------------------------------------

/// `matmul(a, b)`: strict rank-2 x rank-2 product over real or complex dense
/// matrices; mixed operands promote the real side exactly.
pub(crate) fn dense_matmul_value(a: &MathValue, b: &MathValue) -> R<MathValue> {
    if matches!(a, MathValue::SparseMatrix(_)) || matches!(b, MathValue::SparseMatrix(_)) {
        return Err(MathError::NotImplemented {
            atlas: DENSE_ATLAS.into(),
            symbol: "matmul on a sparse matrix (use sparse.matmul)".into(),
        });
    }
    if is_complex(a) || is_complex(b) {
        let left = as_complex_matrix(a, "matmul")?
            .ok_or_else(|| shape_err("rank-2 matrix left operand for matmul", a))?;
        let right = as_complex_matrix(b, "matmul")?
            .ok_or_else(|| shape_err("rank-2 matrix right operand for matmul", b))?;
        let data = complex_matmul(left.0, left.1, &left.2, right.0, right.1, &right.2)
            .map_err(|error| linalg_error("complex matmul", DENSE_ATLAS, error))?;
        return Ok(MathValue::ComplexMatrix {
            rows: left.0,
            cols: right.1,
            data,
        });
    }
    let left = checked_matrix(a, "matmul")?
        .ok_or_else(|| shape_err("rank-2 matrix left operand for matmul", a))?;
    let right = checked_matrix(b, "matmul")?
        .ok_or_else(|| shape_err("rank-2 matrix right operand for matmul", b))?;
    real_matmul(left.0, left.1, &left.2, right.0, right.1, &right.2)
}

/// `matvec(a, x)`: strict rank-2 x rank-1 product over real or complex dense
/// operands; mixed operands promote the real side exactly.
pub(crate) fn dense_matvec_value(a: &MathValue, x: &MathValue) -> R<MathValue> {
    if matches!(a, MathValue::SparseMatrix(_)) || matches!(x, MathValue::SparseMatrix(_)) {
        return Err(MathError::NotImplemented {
            atlas: DENSE_ATLAS.into(),
            symbol: "matvec on a sparse matrix (use sparse.matmul)".into(),
        });
    }
    if is_complex(a) || is_complex(x) {
        let matrix = as_complex_matrix(a, "matvec")?
            .ok_or_else(|| shape_err("rank-2 matrix left operand for matvec", a))?;
        let vector = as_complex_vector(x, "matvec")?
            .ok_or_else(|| shape_err("rank-1 vector right operand for matvec", x))?;
        let data = complex_matvec(matrix.0, matrix.1, &matrix.2, &vector)
            .map_err(|error| linalg_error("complex matvec", DENSE_ATLAS, error))?;
        return Ok(MathValue::ComplexVector(data));
    }
    let matrix = checked_matrix(a, "matvec")?
        .ok_or_else(|| shape_err("rank-2 matrix left operand for matvec", a))?;
    let vector = checked_vector(x, "matvec")?
        .ok_or_else(|| shape_err("rank-1 vector right operand for matvec", x))?;
    real_matvec(matrix.0, matrix.1, &matrix.2, &vector)
}

/// `solve(a, b)` routing: sparse matrices direct to `sparse.solve`; complex
/// operands use the complex LU; real operands stay on the dense-real path.
pub(crate) fn solve_dispatch(a: &MathValue, b: &MathValue) -> R<MathValue> {
    if matches!(a, MathValue::SparseMatrix(_)) {
        return Err(MathError::NotImplemented {
            atlas: SPARSE_ATLAS.into(),
            symbol: "solve on a sparse matrix (use sparse.solve)".into(),
        });
    }
    if is_complex(a) || is_complex(b) {
        let matrix = as_complex_matrix(a, "complex solve")?
            .ok_or_else(|| shape_err("square complex matrix for solve", a))?;
        if matrix.0 != matrix.1 {
            return Err(MathError::ShapeError {
                expected: "square matrix".into(),
                got: format!("{}x{}", matrix.0, matrix.1),
            });
        }
        let rhs = as_complex_vector(b, "complex solve")?
            .ok_or_else(|| shape_err("rank-1 right-hand side for solve", b))?;
        if rhs.len() != matrix.0 {
            return Err(MathError::ShapeError {
                expected: format!("b length {}", matrix.0),
                got: format!("length {}", rhs.len()),
            });
        }
        let data = complex_solve(matrix.0, &matrix.2, &rhs)
            .map_err(|error| linalg_error("complex solve", DENSE_ATLAS, error))?;
        return Ok(MathValue::ComplexVector(data));
    }
    crate::matrix::solve(a, b)
}

pub(crate) fn determinant_dispatch(value: &MathValue) -> R<MathValue> {
    if !is_complex(value) {
        return crate::matrix::determinant(value).map(MathValue::Num);
    }
    let (dimension, matrix, _) = square_complex(value, "determinant")?;
    complex_determinant(dimension, &matrix)
        .map(MathValue::Complex)
        .map_err(|error| linalg_error("complex determinant", DENSE_ATLAS, error))
}

pub(crate) fn trace_dispatch(value: &MathValue) -> R<MathValue> {
    if !is_complex(value) {
        return crate::matrix::trace(value).map(MathValue::Num);
    }
    let (dimension, matrix, _) = square_complex(value, "trace")?;
    let mut trace = promote_real(0.0, "complex trace")?;
    for index in 0..dimension {
        trace = trace
            .checked_add(matrix[index * dimension + index])
            .map_err(|_| MathError::NonFinite {
                what: "complex trace".into(),
            })?;
    }
    Ok(MathValue::Complex(trace))
}

pub(crate) fn inverse_dispatch(value: &MathValue) -> R<MathValue> {
    if !is_complex(value) {
        return crate::matrix::inverse(value);
    }
    let (dimension, matrix, preserve_complex) = square_complex(value, "matrix inverse")?;
    complex_inverse(dimension, &matrix)
        .map(|data| complex_matrix_value(dimension, dimension, data, preserve_complex))
        .map_err(|error| linalg_error("complex matrix inverse", DENSE_ATLAS, error))
}

pub(crate) fn qr_dispatch(value: &MathValue) -> R<MathValue> {
    if !is_complex(value) {
        return crate::matrix::qr_decomposition(value);
    }
    let (rows, cols, matrix) = as_complex_matrix(value, "QR decomposition")?
        .ok_or_else(|| shape_err("rank-2 matrix for QR decomposition", value))?;
    complex_qr(rows, cols, &matrix)
        .map(|factor| {
            MathValue::Tuple(vec![
                complex_matrix_value(factor.rows, factor.rows, factor.q, true),
                complex_matrix_value(factor.rows, factor.cols, factor.r, true),
            ])
        })
        .map_err(|error| linalg_error("complex QR decomposition", DENSE_ATLAS, error))
}

pub(crate) fn lu_dispatch(value: &MathValue) -> R<MathValue> {
    let (dimension, matrix, preserve_complex) = square_complex(value, "LU decomposition")?;
    complex_lu_decomposition(dimension, &matrix)
        .map(|factor| {
            MathValue::Tuple(vec![
                complex_matrix_value(
                    factor.dimension,
                    factor.dimension,
                    factor.lower,
                    preserve_complex,
                ),
                complex_matrix_value(
                    factor.dimension,
                    factor.dimension,
                    factor.upper,
                    preserve_complex,
                ),
                MathValue::List(
                    factor
                        .permutation
                        .into_iter()
                        .map(|index| MathValue::Int(index as i64))
                        .collect(),
                ),
            ])
        })
        .map_err(|error| linalg_error("complex-aware LU decomposition", DENSE_ATLAS, error))
}

pub(crate) fn cholesky_dispatch(value: &MathValue) -> R<MathValue> {
    let (dimension, matrix, preserve_complex) = square_complex(value, "Cholesky decomposition")?;
    complex_cholesky(dimension, &matrix)
        .map(|data| complex_matrix_value(dimension, dimension, data, preserve_complex))
        .map_err(|error| linalg_error("complex-aware Cholesky decomposition", DENSE_ATLAS, error))
}

pub(crate) fn eigh_dispatch(value: &MathValue) -> R<MathValue> {
    if !is_complex(value) {
        return crate::matrix::symmetric_eigen(value).map(|result| {
            MathValue::Tuple(vec![
                MathValue::Vector(result.values),
                MathValue::Matrix {
                    rows: result.dimension,
                    cols: result.dimension,
                    data: result.vectors,
                },
            ])
        });
    }
    let (dimension, matrix, _) = square_complex(value, "Hermitian eigen decomposition")?;
    complex_hermitian_eigen(dimension, &matrix)
        .map(|result| {
            MathValue::Tuple(vec![
                MathValue::Vector(result.values),
                complex_matrix_value(result.dimension, result.dimension, result.vectors, true),
            ])
        })
        .map_err(|error| linalg_error("complex Hermitian eigen decomposition", DENSE_ATLAS, error))
}

pub(crate) fn svd_dispatch(value: &MathValue) -> R<MathValue> {
    if !is_complex(value) {
        return crate::matrix::singular_value_decomposition(value);
    }
    let (rows, cols, matrix) = as_complex_matrix(value, "SVD")?
        .ok_or_else(|| shape_err("rank-2 matrix for SVD", value))?;
    complex_svd(rows, cols, &matrix)
        .map(|factor| {
            MathValue::Tuple(vec![
                complex_matrix_value(factor.rows, factor.rank, factor.u, true),
                MathValue::Vector(factor.singular_values),
                complex_matrix_value(factor.rank, factor.cols, factor.vh, true),
            ])
        })
        .map_err(|error| linalg_error("complex SVD", DENSE_ATLAS, error))
}

fn svd_subspace_parts(value: &MathValue) -> R<(MathValue, Vec<f64>, MathValue, usize, usize)> {
    let MathValue::Tuple(mut parts) = svd_dispatch(value)? else {
        unreachable!("SVD dispatch returns a tuple")
    };
    let right = parts.pop().expect("SVD has a right factor");
    let MathValue::Vector(singular_values) = parts.pop().expect("SVD has singular values") else {
        unreachable!("SVD singular values are a real vector")
    };
    let left = parts.pop().expect("SVD has a left factor");
    let rows = match &left {
        MathValue::Matrix { rows, .. } | MathValue::ComplexMatrix { rows, .. } => *rows,
        _ => unreachable!("SVD left factor is a matrix"),
    };
    let cols = match &right {
        MathValue::Matrix { cols, .. } | MathValue::ComplexMatrix { cols, .. } => *cols,
        _ => unreachable!("SVD right factor is a matrix"),
    };
    Ok((left, singular_values, right, rows, cols))
}

fn subspace_threshold(rows: usize, cols: usize, singular_values: &[f64]) -> f64 {
    singular_values[0] * rows.max(cols) as f64 * f64::EPSILON
}

/// Orthonormal column-space basis from the checked reduced real/complex SVD.
pub(crate) fn image_dispatch(value: &MathValue) -> R<MathValue> {
    let (left, singular_values, _, rows, cols) = svd_subspace_parts(value)?;
    let threshold = subspace_threshold(rows, cols, &singular_values);
    let retained = singular_values
        .iter()
        .enumerate()
        .filter_map(|(index, value)| (*value > threshold).then_some(index))
        .collect::<Vec<_>>();
    match left {
        MathValue::Matrix {
            cols: source_cols,
            data,
            ..
        } => {
            let mut basis = Vec::with_capacity(rows * retained.len());
            for row in 0..rows {
                for column in &retained {
                    basis.push(data[row * source_cols + column]);
                }
            }
            Ok(MathValue::Matrix {
                rows,
                cols: retained.len(),
                data: basis,
            })
        }
        MathValue::ComplexMatrix {
            cols: source_cols,
            data,
            ..
        } => {
            let mut basis = Vec::with_capacity(rows * retained.len());
            for row in 0..rows {
                for column in &retained {
                    basis.push(data[row * source_cols + column]);
                }
            }
            Ok(MathValue::ComplexMatrix {
                rows,
                cols: retained.len(),
                data: basis,
            })
        }
        _ => unreachable!("SVD left factor is a matrix"),
    }
}

/// Orthonormal null-space basis for square/tall matrices. Reduced SVD cannot
/// recover the structural null directions of wide matrices, so those fail
/// explicitly instead of returning an incomplete basis.
pub(crate) fn nullspace_dispatch(value: &MathValue) -> R<MathValue> {
    let (_, singular_values, right, rows, cols) = svd_subspace_parts(value)?;
    if rows < cols {
        return Err(MathError::NotImplemented {
            atlas: DENSE_ATLAS.into(),
            symbol: "nullspace of a wide matrix requires a full-SVD kernel".into(),
        });
    }
    let threshold = subspace_threshold(rows, cols, &singular_values);
    let retained = singular_values
        .iter()
        .enumerate()
        .filter_map(|(index, value)| (*value <= threshold).then_some(index))
        .collect::<Vec<_>>();
    match right {
        MathValue::Matrix { data, .. } => {
            let mut basis = Vec::with_capacity(cols * retained.len());
            for row in 0..cols {
                for vector in &retained {
                    basis.push(data[vector * cols + row]);
                }
            }
            Ok(MathValue::Matrix {
                rows: cols,
                cols: retained.len(),
                data: basis,
            })
        }
        MathValue::ComplexMatrix { data, .. } => {
            let mut basis = Vec::with_capacity(cols * retained.len());
            for row in 0..cols {
                for vector in &retained {
                    basis.push(data[vector * cols + row].conjugate());
                }
            }
            Ok(MathValue::ComplexMatrix {
                rows: cols,
                cols: retained.len(),
                data: basis,
            })
        }
        _ => unreachable!("SVD right factor is a matrix"),
    }
}

fn complex_svd_threshold(factor: &ComplexSvdFactor) -> f64 {
    factor.singular_values[0] * factor.rows.max(factor.cols) as f64 * f64::EPSILON
}

pub(crate) fn rank_dispatch(value: &MathValue) -> R<usize> {
    if !is_complex(value) {
        return crate::matrix::matrix_rank(value);
    }
    let (rows, cols, matrix) = as_complex_matrix(value, "matrix rank")?
        .ok_or_else(|| shape_err("rank-2 matrix for matrix rank", value))?;
    let factor = complex_svd(rows, cols, &matrix)
        .map_err(|error| linalg_error("complex matrix rank", DENSE_ATLAS, error))?;
    let threshold = complex_svd_threshold(&factor);
    Ok(factor
        .singular_values
        .iter()
        .filter(|value| **value > threshold)
        .count())
}

pub(crate) fn pseudoinverse_dispatch(value: &MathValue) -> R<MathValue> {
    if !is_complex(value) {
        return crate::matrix::pseudoinverse(value);
    }
    let (rows, cols, matrix) = as_complex_matrix(value, "pseudoinverse")?
        .ok_or_else(|| shape_err("rank-2 matrix for pseudoinverse", value))?;
    let factor = complex_svd(rows, cols, &matrix)
        .map_err(|error| linalg_error("complex pseudoinverse", DENSE_ATLAS, error))?;
    let threshold = complex_svd_threshold(&factor);
    let mut output = vec![Complex64::ZERO; cols * rows];
    for row in 0..cols {
        for column in 0..rows {
            let mut value = Complex64::ZERO;
            for inner in 0..factor.rank {
                if factor.singular_values[inner] <= threshold {
                    continue;
                }
                let right = factor.vh[inner * cols + row].conjugate();
                let left = factor.u[column * factor.rank + inner].conjugate();
                let scaled = right
                    .checked_mul(left)
                    .and_then(|product| {
                        product.checked_div(
                            Complex64::from_real(factor.singular_values[inner])
                                .expect("finite positive singular value"),
                        )
                    })
                    .map_err(|_| MathError::NonFinite {
                        what: "complex pseudoinverse product".into(),
                    })?;
                value = value
                    .checked_add(scaled)
                    .map_err(|_| MathError::NonFinite {
                        what: "complex pseudoinverse sum".into(),
                    })?;
            }
            output[row * rows + column] = value;
        }
    }
    Ok(complex_matrix_value(cols, rows, output, true))
}

pub(crate) fn condition_number_dispatch(value: &MathValue) -> R<f64> {
    if !is_complex(value) {
        return crate::matrix::condition_number(value);
    }
    let (rows, cols, matrix) = as_complex_matrix(value, "condition number")?
        .ok_or_else(|| shape_err("rank-2 matrix for condition number", value))?;
    let factor = complex_svd(rows, cols, &matrix)
        .map_err(|error| linalg_error("complex condition number", DENSE_ATLAS, error))?;
    let largest = factor.singular_values[0];
    let smallest = *factor
        .singular_values
        .last()
        .expect("complex SVD is nonempty");
    if largest == 0.0 || smallest <= complex_svd_threshold(&factor) {
        Ok(f64::INFINITY)
    } else {
        Ok(largest / smallest)
    }
}

pub(crate) fn least_squares_dispatch(matrix: &MathValue, rhs: &MathValue) -> R<MathValue> {
    if !is_complex(matrix) && !is_complex(rhs) {
        return crate::matrix::least_squares(matrix, rhs);
    }
    let (rows, cols, matrix) = as_complex_matrix(matrix, "least squares")?
        .ok_or_else(|| shape_err("rank-2 matrix for least squares", matrix))?;
    let rhs = as_complex_vector(rhs, "least squares")?
        .ok_or_else(|| shape_err("rank-1 vector for least squares", rhs))?;
    if rhs.len() != rows {
        return Err(MathError::ShapeError {
            expected: format!("least-squares right-hand side length {rows}"),
            got: format!("length {}", rhs.len()),
        });
    }
    let factor = complex_svd(rows, cols, &matrix)
        .map_err(|error| linalg_error("complex least squares", DENSE_ATLAS, error))?;
    let threshold = complex_svd_threshold(&factor);
    let mut coefficients = vec![Complex64::ZERO; factor.rank];
    let mut numerical_rank = 0;
    for inner in 0..factor.rank {
        if factor.singular_values[inner] <= threshold {
            continue;
        }
        numerical_rank += 1;
        let mut projection = Complex64::ZERO;
        for row in 0..rows {
            projection = projection
                .checked_add(
                    factor.u[row * factor.rank + inner]
                        .conjugate()
                        .checked_mul(rhs[row])
                        .map_err(|_| MathError::NonFinite {
                            what: "complex least-squares projection".into(),
                        })?,
                )
                .map_err(|_| MathError::NonFinite {
                    what: "complex least-squares projection".into(),
                })?;
        }
        coefficients[inner] = projection
            .checked_div(
                Complex64::from_real(factor.singular_values[inner])
                    .expect("finite positive singular value"),
            )
            .map_err(|_| MathError::NonFinite {
                what: "complex least-squares coefficient".into(),
            })?;
    }
    let mut solution = vec![Complex64::ZERO; cols];
    for column in 0..cols {
        for inner in 0..factor.rank {
            solution[column] = solution[column]
                .checked_add(
                    factor.vh[inner * cols + column]
                        .conjugate()
                        .checked_mul(coefficients[inner])
                        .map_err(|_| MathError::NonFinite {
                            what: "complex least-squares solution".into(),
                        })?,
                )
                .map_err(|_| MathError::NonFinite {
                    what: "complex least-squares solution".into(),
                })?;
        }
    }
    let prediction = complex_matvec(rows, cols, &matrix, &solution)
        .map_err(|error| linalg_error("complex least squares", DENSE_ATLAS, error))?;
    let residual = prediction
        .iter()
        .zip(&rhs)
        .map(|(actual, expected)| {
            actual
                .checked_sub(*expected)
                .and_then(Complex64::abs)
                .map(|value| value * value)
                .map_err(|_| MathError::NonFinite {
                    what: "complex least-squares residual".into(),
                })
        })
        .collect::<R<Vec<_>>>()?
        .into_iter()
        .sum::<f64>()
        .sqrt();
    if !residual.is_finite() {
        return Err(MathError::NonFinite {
            what: "complex least-squares residual".into(),
        });
    }
    Ok(MathValue::Tuple(vec![
        MathValue::ComplexVector(solution),
        MathValue::Num(residual),
        MathValue::Int(numerical_rank as i64),
        MathValue::Vector(factor.singular_values),
    ]))
}

fn matrix_function_dispatch(
    value: &MathValue,
    operation: &str,
    kernel: fn(usize, &[Complex64]) -> Result<Vec<Complex64>, LinalgError>,
) -> R<MathValue> {
    let (dimension, matrix, preserve_complex) = square_complex(value, operation)?;
    kernel(dimension, &matrix)
        .map(|data| complex_matrix_value(dimension, dimension, data, preserve_complex))
        .map_err(|error| linalg_error(operation, DENSE_ATLAS, error))
}

pub(crate) fn matrix_exponential_dispatch(value: &MathValue) -> R<MathValue> {
    matrix_function_dispatch(value, "matrix exponential", complex_matrix_exponential)
}

pub(crate) fn matrix_sqrt_dispatch(value: &MathValue) -> R<MathValue> {
    matrix_function_dispatch(value, "matrix square root", complex_matrix_sqrt)
}

pub(crate) fn matrix_logarithm_dispatch(value: &MathValue) -> R<MathValue> {
    matrix_function_dispatch(value, "matrix logarithm", complex_matrix_logarithm)
}

/// `sparse(rows, cols, row_indices, col_indices, values)`: validated COO
/// construction of the canonical CSR value.
pub fn sparse_construct(args: &[MathValue]) -> R<MathValue> {
    let rows = exact_usize(&args[0], "sparse row count")?;
    let cols = exact_usize(&args[1], "sparse column count")?;
    let row_indices = exact_usize_list(&args[2], "sparse row indices")?;
    let col_indices = exact_usize_list(&args[3], "sparse column indices")?;
    let values = checked_vector(&args[4], "sparse construction")?
        .ok_or_else(|| dtype("numeric sparse value vector", &args[4]))?;
    CsrMatrix::from_coo(rows, cols, &row_indices, &col_indices, &values)
        .map(|matrix| MathValue::SparseMatrix(Rc::new(matrix)))
        .map_err(|error| linalg_error("sparse construction", SPARSE_ATLAS, error))
}

fn expect_sparse<'v>(v: &'v MathValue, operation: &str) -> R<&'v CsrMatrix> {
    match v {
        MathValue::SparseMatrix(matrix) => Ok(matrix),
        other => Err(MathError::DTypeError {
            expected: format!("sparse matrix (from `sparse(...)`) for {operation}"),
            got: other.type_name().into(),
        }),
    }
}

/// `sparse.matmul(a, x_or_b)`: CSR × CSR preserves CSR; dense right operands
/// produce the corresponding dense vector or matrix.
pub fn sparse_matmul(a: &MathValue, b: &MathValue) -> R<MathValue> {
    let matrix = expect_sparse(a, "sparse.matmul")?;
    match b {
        MathValue::SparseMatrix(other) => matrix
            .matmul_sparse(other)
            .map(|result| MathValue::SparseMatrix(Rc::new(result)))
            .map_err(|error| linalg_error("sparse matmul", SPARSE_ATLAS, error)),
        MathValue::ComplexVector(_) | MathValue::ComplexMatrix { .. } => {
            Err(MathError::NotImplemented {
                atlas: SPARSE_ATLAS.into(),
                symbol: "sparse.matmul with complex operands".into(),
            })
        }
        other => {
            if let Some(vector) = checked_vector(other, "sparse.matmul")? {
                return matrix
                    .matvec(&vector)
                    .map(MathValue::Vector)
                    .map_err(|error| linalg_error("sparse matvec", SPARSE_ATLAS, error));
            }
            if let Some((rows, cols, data)) = checked_matrix(other, "sparse.matmul")? {
                return matrix
                    .matmul_dense(rows, cols, &data)
                    .map(|data| MathValue::Matrix {
                        rows: matrix.rows(),
                        cols,
                        data,
                    })
                    .map_err(|error| linalg_error("sparse matmul", SPARSE_ATLAS, error));
            }
            Err(dtype(
                "dense vector or matrix right operand for sparse.matmul",
                other,
            ))
        }
    }
}

/// `sparse.solve(a, b)`: square CSR solve through sparse pivoted LU.
pub fn sparse_solve(a: &MathValue, b: &MathValue) -> R<MathValue> {
    let matrix = expect_sparse(a, "sparse.solve")?;
    if matches!(
        b,
        MathValue::ComplexVector(_) | MathValue::ComplexMatrix { .. }
    ) {
        return Err(MathError::NotImplemented {
            atlas: SPARSE_ATLAS.into(),
            symbol: "sparse.solve with a complex right-hand side".into(),
        });
    }
    let rhs = checked_vector(b, "sparse.solve")?
        .ok_or_else(|| dtype("dense vector right-hand side for sparse.solve", b))?;
    matrix
        .solve(&rhs)
        .map(MathValue::Vector)
        .map_err(|error| linalg_error("sparse solve", SPARSE_ATLAS, error))
}

pub fn sparse_transpose(value: &MathValue) -> R<MathValue> {
    expect_sparse(value, "sparse.transpose")?
        .transpose()
        .map(|matrix| MathValue::SparseMatrix(Rc::new(matrix)))
        .map_err(|error| linalg_error("sparse transpose", SPARSE_ATLAS, error))
}

pub fn sparse_lu(value: &MathValue) -> R<MathValue> {
    let factor = expect_sparse(value, "sparse.lu")?
        .lu_factor()
        .map_err(|error| linalg_error("sparse LU", SPARSE_ATLAS, error))?;
    Ok(MathValue::Tuple(vec![
        MathValue::SparseMatrix(Rc::new(factor.lower().clone())),
        MathValue::SparseMatrix(Rc::new(factor.upper().clone())),
        MathValue::List(
            factor
                .permutation()
                .iter()
                .map(|value| MathValue::Int(*value as i64))
                .collect(),
        ),
    ]))
}

pub fn sparse_lstsq(a: &MathValue, b: &MathValue) -> R<MathValue> {
    let matrix = expect_sparse(a, "sparse.lstsq")?;
    let rhs = checked_vector(b, "sparse.lstsq")?
        .ok_or_else(|| dtype("dense vector right-hand side for sparse.lstsq", b))?;
    matrix
        .least_squares(&rhs)
        .map(MathValue::Vector)
        .map_err(|error| linalg_error("sparse least squares", SPARSE_ATLAS, error))
}

pub fn sparse_eigs(value: &MathValue, max_iterations: usize, tolerance: f64) -> R<MathValue> {
    let result = expect_sparse(value, "sparse.eigs")?
        .dominant_eigen(max_iterations, tolerance)
        .map_err(|error| linalg_error("sparse eigs", SPARSE_ATLAS, error))?;
    Ok(MathValue::Tuple(vec![
        MathValue::Num(result.value),
        MathValue::Vector(result.vector),
        MathValue::Num(result.residual),
        MathValue::Int(result.iterations as i64),
        MathValue::Bool(result.converged),
    ]))
}
