//! Dense f64 linear-algebra kernels (row-major), via partial-pivot Gaussian
//! elimination. Small matrices only — no blocking/BLAS. Vectors coerce from
//! numeric lists; matrices from lists-of-equal-length-numeric-lists.

use sema_core::math_ast::MathBin;

use crate::value::MathError;
use crate::value::MathValue;

type R<T> = Result<T, MathError>;

const MAX_MATRIX_DIMENSION: usize = 1_000_000;
const MAX_MATRIX_ELEMENTS: usize = 1_000_000;
const MAX_MATRIX_WORK: usize = 10_000_000;

fn resource_limit(operation: &str, metric: &str, limit: usize) -> MathError {
    MathError::ResourceLimit {
        msg: format!("{operation} exceeds matrix {metric} limit ({limit})"),
    }
}

fn checked_product(factors: &[usize], limit: usize, operation: &str, metric: &str) -> R<usize> {
    let value = factors
        .iter()
        .try_fold(1usize, |value, factor| value.checked_mul(*factor))
        .ok_or_else(|| resource_limit(operation, metric, limit))?;
    if value > limit {
        return Err(resource_limit(operation, metric, limit));
    }
    Ok(value)
}

fn checked_dimension(value: usize, operation: &str) -> R<()> {
    if value > MAX_MATRIX_DIMENSION {
        return Err(resource_limit(operation, "dimension", MAX_MATRIX_DIMENSION));
    }
    Ok(())
}

fn checked_elements(operation: &str, factors: &[usize]) -> R<usize> {
    checked_product(factors, MAX_MATRIX_ELEMENTS, operation, "element")
}

fn checked_shape(rows: usize, cols: usize, operation: &str) -> R<usize> {
    checked_dimension(rows, operation)?;
    checked_dimension(cols, operation)?;
    checked_elements(operation, &[rows, cols])
}

fn checked_work(operation: &str, factors: &[usize]) -> R<()> {
    checked_product(factors, MAX_MATRIX_WORK, operation, "work")?;
    Ok(())
}

fn vector_shape(v: &MathValue) -> Option<usize> {
    match v {
        MathValue::Vector(values) => Some(values.len()),
        MathValue::List(values) => Some(values.len()),
        MathValue::Approx { value, .. } => vector_shape(value),
        _ => None,
    }
}

fn contains_bool(v: &MathValue) -> bool {
    match v {
        MathValue::Bool(_) => true,
        MathValue::List(values) => values.iter().any(contains_bool),
        MathValue::Approx { value, .. } => contains_bool(value),
        _ => false,
    }
}

fn numeric_vector(v: &MathValue) -> Option<Vec<f64>> {
    match v {
        MathValue::Vector(values) => Some(values.clone()),
        MathValue::List(values) if !contains_bool(v) => {
            values.iter().map(MathValue::as_f64).collect()
        }
        MathValue::Approx { value, .. } => numeric_vector(value),
        _ => None,
    }
}

fn dtype_error(expected: &str, got: &str) -> MathError {
    MathError::DTypeError {
        expected: expected.into(),
        got: got.into(),
    }
}

/// Whether `v` has the structural shape accepted by the matrix kernels.
pub fn is_matrix(v: &MathValue) -> bool {
    match v {
        MathValue::Matrix { .. } => true,
        MathValue::List(rows) => rows
            .first()
            .and_then(vector_shape)
            .is_some_and(|cols| cols != 0),
        _ => false,
    }
}

pub(crate) fn checked_vector(v: &MathValue, operation: &str) -> R<Option<Vec<f64>>> {
    reject_outside_dense_real(v, operation)?;
    let Some(len) = vector_shape(v) else {
        return Ok(None);
    };
    checked_dimension(len, operation)?;
    if contains_bool(v) {
        return Err(dtype_error("real-valued vector", "bool-valued vector"));
    }
    Ok(numeric_vector(v))
}

/// Typed refusal for values the dense-real kernels can never accept: the
/// bounded complex slice only covers `matmul`/`matvec`/`solve` (routed before
/// these conversions), and sparse matrices only their `sparse.*` spellings.
fn reject_outside_dense_real(v: &MathValue, operation: &str) -> R<()> {
    match v {
        MathValue::ComplexVector(_) | MathValue::ComplexMatrix { .. } => {
            Err(MathError::NotImplemented {
                atlas: "§30 dense linear algebra".into(),
                symbol: format!("complex {operation}"),
            })
        }
        MathValue::SparseMatrix(_) => Err(MathError::NotImplemented {
            atlas: "§30 sparse linear algebra".into(),
            symbol: format!("sparse {operation}"),
        }),
        _ => Ok(()),
    }
}

/// Checked `(rows, cols, row-major data)` conversion for matrix kernels.
pub(crate) fn checked_matrix(
    v: &MathValue,
    operation: &str,
) -> R<Option<(usize, usize, Vec<f64>)>> {
    reject_outside_dense_real(v, operation)?;
    match v {
        MathValue::Matrix { rows, cols, data } => {
            let elements = checked_shape(*rows, *cols, operation)?;
            if data.len() != elements {
                return Err(MathError::ShapeError {
                    expected: format!("{elements} row-major matrix elements"),
                    got: format!("{} elements", data.len()),
                });
            }
            Ok(Some((*rows, *cols, data.clone())))
        }
        MathValue::List(rows) => {
            checked_dimension(rows.len(), operation)?;
            let Some(cols) = rows.first().and_then(vector_shape) else {
                return Ok(None);
            };
            if cols == 0 {
                return Ok(None);
            }
            let elements = checked_shape(rows.len(), cols, operation)?;
            if rows.iter().any(|row| vector_shape(row) != Some(cols)) {
                return Ok(None);
            }
            if rows.iter().any(contains_bool) {
                return Err(dtype_error("real-valued matrix", "bool-valued matrix"));
            }
            let mut data = Vec::with_capacity(elements);
            for row in rows {
                let Some(rv) = numeric_vector(row) else {
                    return Ok(None);
                };
                data.extend(rv);
            }
            Ok(Some((rows.len(), cols, data)))
        }
        _ => Ok(None),
    }
}

fn mat(rows: usize, cols: usize, data: Vec<f64>) -> MathValue {
    MathValue::Matrix { rows, cols, data }
}

fn shape_err(what: &str) -> MathError {
    MathError::ShapeError {
        expected: what.into(),
        got: "incompatible".into(),
    }
}

pub fn transpose(v: &MathValue) -> R<MathValue> {
    if let Some((rows, cols, data)) = checked_matrix(v, "transpose")? {
        let elements = checked_shape(cols, rows, "transpose")?;
        let mut out = vec![0.0; elements];
        for r in 0..rows {
            for c in 0..cols {
                out[c * rows + r] = data[r * cols + c];
            }
        }
        return Ok(mat(cols, rows, out));
    }
    // A vector transpose is itself for our 1-D purposes.
    if let Some(x) = checked_vector(v, "transpose")? {
        return Ok(MathValue::Vector(x));
    }
    Err(shape_err("matrix or vector"))
}

pub fn matrix_binop(op: MathBin, l: &MathValue, r: &MathValue) -> R<MathValue> {
    use MathBin::*;
    let operation = match op {
        Mul => "matrix multiplication",
        Kron => "Kronecker product",
        _ => "matrix element-wise operation",
    };
    let lm = checked_matrix(l, operation)?;
    let rm = checked_matrix(r, operation)?;
    // Scalar/matrix broadcasting.
    if let (Some(s), Some((rr, cc, d))) = (l.as_f64(), rm.as_ref()) {
        if matches!(op, Div | FloorDiv | Mod) && d.iter().any(|value| *value == 0.0) {
            return Err(MathError::DomainError {
                msg: "matrix division by zero".into(),
            });
        }
        let f: Option<fn(f64, f64) -> f64> = match op {
            Add => Some(|a, b| a + b),
            Sub => Some(|a, b| a - b),
            Mul => Some(|a, b| a * b),
            Div => Some(|a, b| a / b),
            FloorDiv => Some(|a, b| crate::python_float_divmod(a, b).0),
            Mod => Some(|a, b| crate::python_float_divmod(a, b).1),
            Pow => Some(|a, b| a.powf(b)),
            _ => None,
        };
        if let Some(f) = f {
            return Ok(mat(*rr, *cc, d.iter().map(|value| f(s, *value)).collect()));
        }
    }
    if let (Some((rr, cc, d)), Some(s)) = (lm.as_ref(), r.as_f64()) {
        if matches!(op, Div | FloorDiv | Mod) && s == 0.0 {
            return Err(MathError::DomainError {
                msg: "matrix division by zero".into(),
            });
        }
        let f: Option<fn(f64, f64) -> f64> = match op {
            Add => Some(|a, b| a + b),
            Sub => Some(|a, b| a - b),
            Mul => Some(|a, b| a * b),
            Div => Some(|a, b| a / b),
            FloorDiv => Some(|a, b| crate::python_float_divmod(a, b).0),
            Mod => Some(|a, b| crate::python_float_divmod(a, b).1),
            Pow => Some(|a, b| a.powf(b)),
            _ => None,
        };
        if let Some(f) = f {
            return Ok(mat(*rr, *cc, d.iter().map(|value| f(*value, s)).collect()));
        }
    }
    // matrix * vector
    if let (Some((rr, cc, d)), Some(x)) = (lm.as_ref(), checked_vector(r, "matrix-vector product")?)
    {
        if matches!(op, Mul) {
            if *cc != x.len() {
                return Err(shape_err(&format!(
                    "matrix cols {cc} == vector len {}",
                    x.len()
                )));
            }
            checked_work("matrix-vector product", &[*rr, *cc])?;
            let mut out = vec![0.0; *rr];
            for i in 0..*rr {
                out[i] = (0..*cc).map(|j| d[i * *cc + j] * x[j]).sum();
            }
            return Ok(MathValue::Vector(out));
        }
    }
    // matrix OP matrix
    if let (Some((r1, c1, a)), Some((r2, c2, b))) = (lm.as_ref(), rm.as_ref()) {
        match op {
            Mul => {
                if c1 != r2 {
                    return Err(shape_err(&format!("({r1}x{c1}) * ({r2}x{c2})")));
                }
                let elements = checked_shape(*r1, *c2, operation)?;
                checked_work(operation, &[*r1, *c1, *c2])?;
                let mut out = vec![0.0; elements];
                for i in 0..*r1 {
                    for j in 0..*c2 {
                        out[i * *c2 + j] = (0..*c1).map(|k| a[i * *c1 + k] * b[k * *c2 + j]).sum();
                    }
                }
                return Ok(mat(*r1, *c2, out));
            }
            Add | Sub | Hadamard | Div | FloorDiv | Mod => {
                if (r1, c1) != (r2, c2) {
                    return Err(shape_err("same-shape matrices"));
                }
                if matches!(op, Div | FloorDiv | Mod) && b.iter().any(|value| *value == 0.0) {
                    return Err(MathError::DomainError {
                        msg: "matrix division by zero".into(),
                    });
                }
                let f: fn(f64, f64) -> f64 = match op {
                    Add => |x, y| x + y,
                    Sub => |x, y| x - y,
                    Hadamard => |x, y| x * y,
                    Div => |x, y| x / y,
                    FloorDiv => |x, y| crate::python_float_divmod(x, y).0,
                    Mod => |x, y| crate::python_float_divmod(x, y).1,
                    _ => unreachable!(),
                };
                let out = a.iter().zip(b).map(|(x, y)| f(*x, *y)).collect();
                return Ok(mat(*r1, *c1, out));
            }
            Kron => {
                let rows =
                    checked_product(&[*r1, *r2], MAX_MATRIX_DIMENSION, operation, "dimension")?;
                let cols =
                    checked_product(&[*c1, *c2], MAX_MATRIX_DIMENSION, operation, "dimension")?;
                let elements = checked_shape(rows, cols, operation)?;
                checked_work(operation, &[elements])?;
                let mut out = vec![0.0; elements];
                for i in 0..*r1 {
                    for j in 0..*c1 {
                        for p in 0..*r2 {
                            for q in 0..*c2 {
                                let rr = i * *r2 + p;
                                let cq = j * *c2 + q;
                                out[rr * cols + cq] = a[i * c1 + j] * b[p * c2 + q];
                            }
                        }
                    }
                }
                return Ok(mat(rows, cols, out));
            }
            _ => {}
        }
    }
    Err(shape_err("matrix-compatible operands"))
}

fn square(v: &MathValue, operation: &str) -> R<(usize, Vec<f64>)> {
    let (r, c, d) = checked_matrix(v, operation)?.ok_or(shape_err("matrix"))?;
    if r != c {
        return Err(shape_err("square matrix"));
    }
    Ok((r, d))
}

fn linalg_error(operation: &str, error: crate::LinalgError) -> MathError {
    match error {
        crate::LinalgError::Shape { detail } => MathError::ShapeError {
            expected: "valid dense matrix dimensions".into(),
            got: detail,
        },
        crate::LinalgError::Singular { detail } => MathError::SingularMatrix { detail },
        crate::LinalgError::IllConditioned {
            condition,
            residual,
            detail,
        } => MathError::IllConditioned {
            condition,
            residual,
            detail,
        },
        crate::LinalgError::NonSymmetric { max_asymmetry } => {
            MathError::NonSymmetric { max_asymmetry }
        }
        crate::LinalgError::NonFinite { what } => MathError::NonFinite { what },
        crate::LinalgError::Unsupported { what } => MathError::NotImplemented {
            atlas: "§30 dense linear algebra".into(),
            symbol: what,
        },
        crate::LinalgError::Resource { detail } => MathError::ResourceLimit {
            msg: format!("{operation}: {detail}"),
        },
    }
}

pub fn determinant(v: &MathValue) -> R<f64> {
    let (n, data) = square(v, "determinant")?;
    crate::dense_determinant(n, &data).map_err(|error| linalg_error("determinant", error))
}

pub fn trace(v: &MathValue) -> R<f64> {
    let (n, d) = square(v, "trace")?;
    Ok((0..n).map(|i| d[i * n + i]).sum())
}

pub fn matrix_rank(v: &MathValue) -> R<usize> {
    let (rows, cols, matrix) =
        checked_matrix(v, "matrix rank")?.ok_or_else(|| shape_err("matrix"))?;
    crate::dense_rank(rows, cols, &matrix).map_err(|error| linalg_error("matrix rank", error))
}

pub fn pseudoinverse(value: &MathValue) -> R<MathValue> {
    let (rows, cols, matrix) =
        checked_matrix(value, "pseudoinverse")?.ok_or_else(|| shape_err("matrix"))?;
    crate::dense_pseudoinverse(rows, cols, &matrix)
        .map(|data| mat(cols, rows, data))
        .map_err(|error| linalg_error("pseudoinverse", error))
}

pub fn condition_number(value: &MathValue) -> R<f64> {
    let (rows, cols, matrix) =
        checked_matrix(value, "condition number")?.ok_or_else(|| shape_err("matrix"))?;
    crate::dense_condition_number(rows, cols, &matrix)
        .map_err(|error| linalg_error("condition number", error))
}

pub fn least_squares(matrix: &MathValue, rhs: &MathValue) -> R<MathValue> {
    let (rows, cols, matrix) =
        checked_matrix(matrix, "least squares")?.ok_or_else(|| shape_err("matrix"))?;
    let rhs = checked_vector(rhs, "least squares")?.ok_or_else(|| shape_err("vector"))?;
    crate::dense_least_squares(rows, cols, &matrix, &rhs)
        .map(|result| {
            MathValue::Tuple(vec![
                MathValue::Vector(result.solution),
                MathValue::Num(result.residual_norm),
                MathValue::Int(result.rank as i64),
                MathValue::Vector(result.singular_values),
            ])
        })
        .map_err(|error| linalg_error("least squares", error))
}

pub fn solve(a: &MathValue, b: &MathValue) -> R<MathValue> {
    let (n, matrix) = square(a, "linear solve")?;
    let rhs = checked_vector(b, "linear solve")?.ok_or(shape_err("vector b"))?;
    if rhs.len() != n {
        return Err(shape_err(&format!("b length {n}")));
    }
    crate::dense_solve(n, &matrix, &rhs)
        .map(MathValue::Vector)
        .map_err(|error| linalg_error("linear solve", error))
}

pub fn inverse(a: &MathValue) -> R<MathValue> {
    let (n, matrix) = square(a, "matrix inverse")?;
    crate::dense_inverse(n, &matrix)
        .map(|data| mat(n, n, data))
        .map_err(|error| linalg_error("matrix inverse", error))
}

pub fn qr_decomposition(value: &MathValue) -> R<MathValue> {
    let (rows, cols, matrix) =
        checked_matrix(value, "QR decomposition")?.ok_or_else(|| shape_err("matrix"))?;
    crate::dense_qr(rows, cols, &matrix)
        .map(|factor| MathValue::Tuple(vec![mat(rows, rows, factor.q), mat(rows, cols, factor.r)]))
        .map_err(|error| linalg_error("QR decomposition", error))
}

pub fn singular_value_decomposition(value: &MathValue) -> R<MathValue> {
    let (rows, cols, matrix) = checked_matrix(value, "SVD")?.ok_or_else(|| shape_err("matrix"))?;
    crate::dense_svd(rows, cols, &matrix)
        .map(|factor| {
            let k = factor.singular_values.len();
            MathValue::Tuple(vec![
                mat(rows, k, factor.u),
                MathValue::Vector(factor.singular_values),
                mat(k, cols, factor.vt),
            ])
        })
        .map_err(|error| linalg_error("SVD", error))
}

pub fn symmetric_eigen(value: &MathValue) -> R<crate::SymmetricEigen> {
    let (dimension, matrix) = square(value, "symmetric eigen decomposition")?;
    crate::dense_eigh(dimension, &matrix)
        .map_err(|error| linalg_error("symmetric eigen decomposition", error))
}

pub fn outer(a: &MathValue, b: &MathValue) -> R<MathValue> {
    let (x, y) = (
        checked_vector(a, "outer product")?.ok_or(shape_err("vector"))?,
        checked_vector(b, "outer product")?.ok_or(shape_err("vector"))?,
    );
    let elements = checked_shape(x.len(), y.len(), "outer product")?;
    checked_work("outer product", &[elements])?;
    let mut out = vec![0.0; elements];
    for i in 0..x.len() {
        for j in 0..y.len() {
            out[i * y.len() + j] = x[i] * y[j];
        }
    }
    Ok(mat(x.len(), y.len(), out))
}

/// Projection of v onto u: (⟨v,u⟩/⟨u,u⟩) u.
pub fn projection(v: &MathValue, u: &MathValue) -> R<MathValue> {
    let operation = "projection";
    let (v, u) = (
        checked_vector(v, operation)?.ok_or(shape_err("vector"))?,
        checked_vector(u, operation)?.ok_or(shape_err("vector"))?,
    );
    if v.len() != u.len() {
        return Err(shape_err("equal-length vectors"));
    }
    checked_elements(operation, &[u.len()])?;
    checked_work(operation, &[3, u.len()])?;
    let dot: f64 = v.iter().zip(&u).map(|(a, b)| a * b).sum();
    let uu: f64 = u.iter().map(|x| x * x).sum();
    if uu == 0.0 {
        return Err(MathError::DomainError {
            msg: "projection onto the zero vector".into(),
        });
    }
    let s = dot / uu;
    Ok(MathValue::Vector(u.iter().map(|x| s * x).collect()))
}

pub fn convolution(a: &MathValue, b: &MathValue) -> R<MathValue> {
    full_product(a, b, "convolution", false)
}

pub fn cross_correlation(a: &MathValue, b: &MathValue) -> R<MathValue> {
    full_product(a, b, "cross-correlation", true)
}

fn full_product(
    a: &MathValue,
    b: &MathValue,
    operation: &str,
    reverse_right: bool,
) -> R<MathValue> {
    let (x_len, y_len) = (
        convolution_len(a, operation)?,
        convolution_len(b, operation)?,
    );
    if x_len == 0 || y_len == 0 {
        return Err(MathError::DomainError {
            msg: format!("{operation} expects two non-empty vectors"),
        });
    }
    let output_len = x_len
        .checked_add(y_len)
        .and_then(|length| length.checked_sub(1))
        .ok_or_else(|| resource_limit(operation, "element", MAX_MATRIX_ELEMENTS))?;
    checked_dimension(output_len, operation)?;
    let elements = checked_elements(operation, &[output_len])?;
    checked_work(operation, &[x_len, y_len])?;
    let (x, y) = (
        convolution_vector(a, operation)?,
        convolution_vector(b, operation)?,
    );
    debug_assert_eq!(x.len(), x_len);
    debug_assert_eq!(y.len(), y_len);
    for (side, values) in [("left", &x), ("right", &y)] {
        if let Some(index) = values.iter().position(|value| !value.is_finite()) {
            return Err(MathError::NonFinite {
                what: format!("{operation} {side} input at index {index}"),
            });
        }
    }
    let mut out = vec![0.0; elements];
    let mut correction = vec![0.0; elements];
    for (i, xi) in x.iter().enumerate() {
        for j in 0..y.len() {
            let yj = if reverse_right {
                &y[y.len() - 1 - j]
            } else {
                &y[j]
            };
            let index = i + j;
            let term = xi * yj;
            let next = out[index] + term;
            if !term.is_finite() || !next.is_finite() {
                return Err(MathError::NonFinite {
                    what: format!("{operation} result at index {index}"),
                });
            }
            let delta = if out[index].abs() >= term.abs() {
                (out[index] - next) + term
            } else {
                (term - next) + out[index]
            };
            correction[index] += delta;
            if !correction[index].is_finite() {
                return Err(MathError::NonFinite {
                    what: format!("{operation} correction at index {index}"),
                });
            }
            out[index] = next;
        }
    }
    for (index, (value, correction)) in out.iter_mut().zip(correction).enumerate() {
        *value += correction;
        if !value.is_finite() {
            return Err(MathError::NonFinite {
                what: format!("{operation} result at index {index}"),
            });
        }
    }
    Ok(MathValue::Vector(out))
}

fn convolution_len(value: &MathValue, operation: &str) -> R<usize> {
    let len = if let MathValue::Tuple(values) = value {
        values.len()
    } else {
        vector_shape(value).ok_or_else(|| shape_err("vector"))?
    };
    checked_dimension(len, operation)?;
    Ok(len)
}

fn convolution_vector(value: &MathValue, operation: &str) -> R<Vec<f64>> {
    if let MathValue::Tuple(values) = value {
        checked_dimension(values.len(), operation)?;
        if values
            .iter()
            .any(|value| matches!(value, MathValue::Bool(_)))
        {
            return Err(dtype_error("real-valued vector", "bool-valued vector"));
        }
        return values
            .iter()
            .map(MathValue::as_f64)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| shape_err("vector"));
    }
    checked_vector(value, operation)?.ok_or_else(|| shape_err("vector"))
}
