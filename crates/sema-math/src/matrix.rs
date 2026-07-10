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

fn checked_vector(v: &MathValue, operation: &str) -> R<Option<Vec<f64>>> {
    let Some(len) = vector_shape(v) else {
        return Ok(None);
    };
    checked_dimension(len, operation)?;
    Ok(v.as_vector())
}

/// Checked `(rows, cols, row-major data)` conversion for matrix kernels.
fn checked_matrix(v: &MathValue, operation: &str) -> R<Option<(usize, usize, Vec<f64>)>> {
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
            let mut data = Vec::with_capacity(elements);
            for row in rows {
                let Some(rv) = row.as_vector() else {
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

pub fn determinant(v: &MathValue) -> R<f64> {
    let (n, mut a) = square(v, "determinant")?;
    checked_work("determinant", &[n, n, n])?;
    let mut det = 1.0;
    for col in 0..n {
        // partial pivot
        let mut piv = col;
        for r in (col + 1)..n {
            if a[r * n + col].abs() > a[piv * n + col].abs() {
                piv = r;
            }
        }
        if a[piv * n + col].abs() < 1e-14 {
            return Ok(0.0);
        }
        if piv != col {
            for k in 0..n {
                a.swap(piv * n + k, col * n + k);
            }
            det = -det;
        }
        det *= a[col * n + col];
        for r in (col + 1)..n {
            let f = a[r * n + col] / a[col * n + col];
            for k in col..n {
                a[r * n + k] -= f * a[col * n + k];
            }
        }
    }
    Ok(det)
}

pub fn trace(v: &MathValue) -> R<f64> {
    let (n, d) = square(v, "trace")?;
    Ok((0..n).map(|i| d[i * n + i]).sum())
}

pub fn matrix_rank(v: &MathValue) -> R<usize> {
    let (rows, cols, mut a) = checked_matrix(v, "matrix rank")?.ok_or(shape_err("matrix"))?;
    checked_work("matrix rank", &[rows, cols, rows.min(cols)])?;
    let mut rank = 0;
    let mut row = 0;
    for col in 0..cols {
        if row >= rows {
            break;
        }
        let mut piv = row;
        for r in (row + 1)..rows {
            if a[r * cols + col].abs() > a[piv * cols + col].abs() {
                piv = r;
            }
        }
        if a[piv * cols + col].abs() < 1e-10 {
            continue;
        }
        for k in 0..cols {
            a.swap(piv * cols + k, row * cols + k);
        }
        let pivval = a[row * cols + col];
        for r in 0..rows {
            if r != row {
                let f = a[r * cols + col] / pivval;
                for k in 0..cols {
                    a[r * cols + k] -= f * a[row * cols + k];
                }
            }
        }
        row += 1;
        rank += 1;
    }
    Ok(rank)
}

/// Solve `A x = b` by Gauss-Jordan with partial pivoting.
pub fn solve(a: &MathValue, b: &MathValue) -> R<MathValue> {
    let (n, mut m) = square(a, "linear solve")?;
    checked_work("linear solve", &[n, n, n])?;
    let mut rhs = checked_vector(b, "linear solve")?.ok_or(shape_err("vector b"))?;
    if rhs.len() != n {
        return Err(shape_err(&format!("b length {n}")));
    }
    for col in 0..n {
        let mut piv = col;
        for r in (col + 1)..n {
            if m[r * n + col].abs() > m[piv * n + col].abs() {
                piv = r;
            }
        }
        if m[piv * n + col].abs() < 1e-14 {
            return Err(MathError::DomainError {
                msg: "singular matrix in solve".into(),
            });
        }
        for k in 0..n {
            m.swap(piv * n + k, col * n + k);
        }
        rhs.swap(piv, col);
        let pivval = m[col * n + col];
        for r in 0..n {
            if r != col {
                let f = m[r * n + col] / pivval;
                for k in col..n {
                    m[r * n + k] -= f * m[col * n + k];
                }
                rhs[r] -= f * rhs[col];
            }
        }
    }
    for i in 0..n {
        rhs[i] /= m[i * n + i];
    }
    Ok(MathValue::Vector(rhs))
}

pub fn inverse(a: &MathValue) -> R<MathValue> {
    let (n, mut m) = square(a, "matrix inverse")?;
    let elements = checked_shape(n, n, "matrix inverse")?;
    checked_work("matrix inverse", &[2, n, n, n])?;
    let mut out = vec![0.0; elements];
    for i in 0..n {
        out[i * n + i] = 1.0;
    }
    for col in 0..n {
        let mut piv = col;
        for r in (col + 1)..n {
            if m[r * n + col].abs() > m[piv * n + col].abs() {
                piv = r;
            }
        }
        if m[piv * n + col].abs() < 1e-14 {
            return Err(MathError::DomainError {
                msg: "singular matrix in inverse".into(),
            });
        }
        if piv != col {
            for k in 0..n {
                m.swap(piv * n + k, col * n + k);
                out.swap(piv * n + k, col * n + k);
            }
        }
        let pivval = m[col * n + col];
        for k in 0..n {
            m[col * n + k] /= pivval;
            out[col * n + k] /= pivval;
        }
        for r in 0..n {
            if r == col {
                continue;
            }
            let factor = m[r * n + col];
            for k in 0..n {
                m[r * n + k] -= factor * m[col * n + k];
                out[r * n + k] -= factor * out[col * n + k];
            }
        }
    }
    Ok(mat(n, n, out))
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
    let operation = "convolution";
    let (x, y) = (
        checked_vector(a, operation)?.ok_or(shape_err("vector"))?,
        checked_vector(b, operation)?.ok_or(shape_err("vector"))?,
    );
    if x.is_empty() || y.is_empty() {
        return Ok(MathValue::Vector(Vec::new()));
    }
    let output_len = x
        .len()
        .checked_add(y.len())
        .and_then(|length| length.checked_sub(1))
        .ok_or_else(|| resource_limit(operation, "element", MAX_MATRIX_ELEMENTS))?;
    checked_dimension(output_len, operation)?;
    let elements = checked_elements(operation, &[output_len])?;
    checked_work(operation, &[x.len(), y.len()])?;
    let mut out = vec![0.0; elements];
    for (i, xi) in x.iter().enumerate() {
        for (j, yj) in y.iter().enumerate() {
            out[i + j] += xi * yj;
        }
    }
    Ok(MathValue::Vector(out))
}
