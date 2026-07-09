//! Dense f64 linear-algebra kernels (row-major), via partial-pivot Gaussian
//! elimination. Small matrices only — no blocking/BLAS. Vectors coerce from
//! numeric lists; matrices from lists-of-equal-length-numeric-lists.

use sema_core::math_ast::MathBin;

use crate::value::MathValue;
use crate::value::MathError;

type R<T> = Result<T, MathError>;

/// (rows, cols, row-major data) if `v` is a matrix or a list-of-rows.
pub fn to_matrix(v: &MathValue) -> Option<(usize, usize, Vec<f64>)> {
    match v {
        MathValue::Matrix { rows, cols, data } => Some((*rows, *cols, data.clone())),
        MathValue::List(rows) => {
            let mut data = Vec::new();
            let mut ncols = None;
            for row in rows {
                let rv = row.as_vector()?;
                match ncols {
                    None => ncols = Some(rv.len()),
                    Some(c) if c != rv.len() => return None,
                    _ => {}
                }
                data.extend(rv);
            }
            let c = ncols?;
            if c == 0 {
                return None;
            }
            Some((rows.len(), c, data))
        }
        _ => None,
    }
}

fn mat(rows: usize, cols: usize, data: Vec<f64>) -> MathValue {
    MathValue::Matrix { rows, cols, data }
}

fn shape_err(what: &str) -> MathError {
    MathError::ShapeError { expected: what.into(), got: "incompatible".into() }
}

pub fn transpose(v: &MathValue) -> R<MathValue> {
    if let Some((rows, cols, data)) = to_matrix(v) {
        let mut out = vec![0.0; rows * cols];
        for r in 0..rows {
            for c in 0..cols {
                out[c * rows + r] = data[r * cols + c];
            }
        }
        return Ok(mat(cols, rows, out));
    }
    // A vector transpose is itself for our 1-D purposes.
    if let Some(x) = v.as_vector() {
        return Ok(MathValue::Vector(x));
    }
    Err(shape_err("matrix or vector"))
}

pub fn matrix_binop(op: MathBin, l: &MathValue, r: &MathValue) -> R<MathValue> {
    use MathBin::*;
    // scalar * matrix / matrix * scalar / matrix / scalar
    if let (Some(s), Some((rr, cc, d))) = (l.as_f64(), to_matrix(r)) {
        if matches!(op, Mul) {
            return Ok(mat(rr, cc, d.iter().map(|x| s * x).collect()));
        }
    }
    if let (Some((rr, cc, d)), Some(s)) = (to_matrix(l), r.as_f64()) {
        if matches!(op, Mul | Div) {
            let f = if matches!(op, Mul) { s } else { 1.0 / s };
            return Ok(mat(rr, cc, d.iter().map(|x| x * f).collect()));
        }
    }
    // matrix * vector
    if let (Some((rr, cc, d)), Some(x)) = (to_matrix(l), r.as_vector()) {
        if matches!(op, Mul) {
            if cc != x.len() {
                return Err(shape_err(&format!("matrix cols {cc} == vector len {}", x.len())));
            }
            let mut out = vec![0.0; rr];
            for i in 0..rr {
                out[i] = (0..cc).map(|j| d[i * cc + j] * x[j]).sum();
            }
            return Ok(MathValue::Vector(out));
        }
    }
    // matrix OP matrix
    if let (Some((r1, c1, a)), Some((r2, c2, b))) = (to_matrix(l), to_matrix(r)) {
        match op {
            Mul => {
                if c1 != r2 {
                    return Err(shape_err(&format!("({r1}x{c1}) * ({r2}x{c2})")));
                }
                let mut out = vec![0.0; r1 * c2];
                for i in 0..r1 {
                    for j in 0..c2 {
                        out[i * c2 + j] = (0..c1).map(|k| a[i * c1 + k] * b[k * c2 + j]).sum();
                    }
                }
                return Ok(mat(r1, c2, out));
            }
            Add | Sub | Hadamard => {
                if (r1, c1) != (r2, c2) {
                    return Err(shape_err("same-shape matrices"));
                }
                let f: fn(f64, f64) -> f64 = match op {
                    Add => |x, y| x + y,
                    Sub => |x, y| x - y,
                    _ => |x, y| x * y,
                };
                let out = a.iter().zip(&b).map(|(x, y)| f(*x, *y)).collect();
                return Ok(mat(r1, c1, out));
            }
            Kron => {
                let mut out = vec![0.0; r1 * c1 * r2 * c2];
                let (rows, cols) = (r1 * r2, c1 * c2);
                for i in 0..r1 {
                    for j in 0..c1 {
                        for p in 0..r2 {
                            for q in 0..c2 {
                                let rr = i * r2 + p;
                                let cq = j * c2 + q;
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

fn square(v: &MathValue) -> R<(usize, Vec<f64>)> {
    let (r, c, d) = to_matrix(v).ok_or(shape_err("matrix"))?;
    if r != c {
        return Err(shape_err("square matrix"));
    }
    Ok((r, d))
}

pub fn determinant(v: &MathValue) -> R<f64> {
    let (n, mut a) = square(v)?;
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
    let (n, d) = square(v)?;
    Ok((0..n).map(|i| d[i * n + i]).sum())
}

pub fn matrix_rank(v: &MathValue) -> R<usize> {
    let (rows, cols, mut a) = to_matrix(v).ok_or(shape_err("matrix"))?;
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
    let (n, mut m) = square(a)?;
    let mut rhs = b.as_vector().ok_or(shape_err("vector b"))?;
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
            return Err(MathError::DomainError { msg: "singular matrix in solve".into() });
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
    let (n, m) = square(a)?;
    let mut out = vec![0.0; n * n];
    for j in 0..n {
        let mut e = vec![0.0; n];
        e[j] = 1.0;
        let col = solve(&MathValue::Matrix { rows: n, cols: n, data: m.clone() }, &MathValue::Vector(e))?;
        let cv = col.as_vector().unwrap();
        for i in 0..n {
            out[i * n + j] = cv[i];
        }
    }
    Ok(mat(n, n, out))
}

pub fn outer(a: &MathValue, b: &MathValue) -> R<MathValue> {
    let (x, y) = (a.as_vector().ok_or(shape_err("vector"))?, b.as_vector().ok_or(shape_err("vector"))?);
    let mut out = vec![0.0; x.len() * y.len()];
    for i in 0..x.len() {
        for j in 0..y.len() {
            out[i * y.len() + j] = x[i] * y[j];
        }
    }
    Ok(mat(x.len(), y.len(), out))
}

/// Projection of v onto u: (⟨v,u⟩/⟨u,u⟩) u.
pub fn projection(v: &MathValue, u: &MathValue) -> R<MathValue> {
    let (v, u) = (v.as_vector().ok_or(shape_err("vector"))?, u.as_vector().ok_or(shape_err("vector"))?);
    if v.len() != u.len() {
        return Err(shape_err("equal-length vectors"));
    }
    let dot: f64 = v.iter().zip(&u).map(|(a, b)| a * b).sum();
    let uu: f64 = u.iter().map(|x| x * x).sum();
    if uu == 0.0 {
        return Err(MathError::DomainError { msg: "projection onto the zero vector".into() });
    }
    let s = dot / uu;
    Ok(MathValue::Vector(u.iter().map(|x| s * x).collect()))
}

pub fn convolution(a: &MathValue, b: &MathValue) -> R<MathValue> {
    let (x, y) = (a.as_vector().ok_or(shape_err("vector"))?, b.as_vector().ok_or(shape_err("vector"))?);
    if x.is_empty() || y.is_empty() {
        return Ok(MathValue::Vector(Vec::new()));
    }
    let mut out = vec![0.0; x.len() + y.len() - 1];
    for (i, xi) in x.iter().enumerate() {
        for (j, yj) in y.iter().enumerate() {
            out[i + j] += xi * yj;
        }
    }
    Ok(MathValue::Vector(out))
}
