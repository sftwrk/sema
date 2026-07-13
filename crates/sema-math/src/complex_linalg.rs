//! Bounded dense complex (`Complex64`) linear algebra: matmul, matvec, and a
//! partial-pivot LU solve.
//!
//! These kernels mirror the checked dense-real contracts in `linalg.rs`:
//! nonempty rank-2 shapes, exact preflighted element/work ceilings, per-step
//! finite validation, scale-aware singularity thresholds, and a normalized
//! residual gate on `solve`. Complex work is preflighted with an explicit
//! 4x multiplier because one complex multiply-add is four real ones.
//! Everything outside this slice (complex determinant/inverse/QR/eig/SVD,
//! batching, mixed precision) is a typed `Unsupported` outcome elsewhere,
//! never a silent fallback.

use crate::approx_domains::{ApproxDomainError, Complex64};
use crate::LinalgError;

/// Maximum dense complex elements per operand or result.
pub const MAX_COMPLEX_ELEMENTS: usize = 1_000_000;
/// Maximum checked real multiply-add work for one complex operation.
pub const MAX_COMPLEX_WORK: usize = 10_000_000;
/// Real multiply-adds per complex multiply-add.
const COMPLEX_FLOP_FACTOR: usize = 4;
/// Normalized residual gate shared with the dense-real solver.
const RESIDUAL_TOLERANCE: f64 = 1e-10;

fn resource(detail: impl Into<String>) -> LinalgError {
    LinalgError::Resource {
        detail: detail.into(),
    }
}

fn shape(detail: impl Into<String>) -> LinalgError {
    LinalgError::Shape {
        detail: detail.into(),
    }
}

fn non_finite(what: impl Into<String>) -> LinalgError {
    LinalgError::NonFinite { what: what.into() }
}

fn checked(
    value: Result<Complex64, ApproxDomainError>,
    what: &str,
) -> Result<Complex64, LinalgError> {
    value.map_err(|_| non_finite(what.to_string()))
}

fn checked_product(factors: &[usize], limit: usize, what: &str) -> Result<usize, LinalgError> {
    let value = factors.iter().try_fold(1usize, |value, factor| {
        value
            .checked_mul(*factor)
            .ok_or_else(|| resource(format!("{what} overflows usize")))
    })?;
    if value > limit {
        return Err(resource(format!(
            "{what} {value} exceeds the {limit} limit"
        )));
    }
    Ok(value)
}

fn checked_operand(
    rows: usize,
    cols: usize,
    data: &[Complex64],
    what: &str,
) -> Result<usize, LinalgError> {
    if rows == 0 || cols == 0 {
        return Err(shape(format!("{what} requires a nonempty matrix")));
    }
    let elements = checked_product(&[rows, cols], MAX_COMPLEX_ELEMENTS, "complex element count")?;
    if data.len() != elements {
        return Err(shape(format!(
            "expected {rows}x{cols} row-major complex data, got {} elements",
            data.len()
        )));
    }
    Ok(elements)
}

/// Overflow-safe magnitude proxy: `max(|re|, |im|)` is within a factor of
/// sqrt(2) of `|z|` and never overflows for finite components.
fn magnitude(value: Complex64) -> f64 {
    value.real().abs().max(value.imag().abs())
}

fn norm_inf(n: usize, data: &[Complex64]) -> f64 {
    let mut maximum = 0.0_f64;
    for row in data.chunks(n) {
        let scale = row.iter().map(|z| magnitude(*z)).fold(0.0_f64, f64::max);
        if scale == 0.0 {
            continue;
        }
        let scaled: f64 = row.iter().map(|z| magnitude(*z) / scale).sum();
        maximum = maximum.max(scale * scaled);
    }
    maximum
}

const ZERO: Complex64 = Complex64::ZERO;

fn fused(sum: Complex64, a: Complex64, b: Complex64, what: &str) -> Result<Complex64, LinalgError> {
    let product = checked(a.checked_mul(b), what)?;
    checked(sum.checked_add(product), what)
}

/// Dense complex matrix product with preflighted 4x-work ceilings.
pub fn complex_matmul(
    a_rows: usize,
    a_cols: usize,
    a: &[Complex64],
    b_rows: usize,
    b_cols: usize,
    b: &[Complex64],
) -> Result<Vec<Complex64>, LinalgError> {
    checked_operand(a_rows, a_cols, a, "complex matmul left operand")?;
    checked_operand(b_rows, b_cols, b, "complex matmul right operand")?;
    if a_cols != b_rows {
        return Err(shape(format!(
            "complex matmul shape mismatch: ({a_rows}x{a_cols}) @ ({b_rows}x{b_cols})"
        )));
    }
    let elements = checked_product(
        &[a_rows, b_cols],
        MAX_COMPLEX_ELEMENTS,
        "complex matmul result element count",
    )?;
    checked_product(
        &[a_rows, a_cols, b_cols, COMPLEX_FLOP_FACTOR],
        MAX_COMPLEX_WORK,
        "complex matmul work",
    )?;
    let mut out = vec![ZERO; elements];
    for i in 0..a_rows {
        for j in 0..b_cols {
            let mut sum = ZERO;
            for k in 0..a_cols {
                sum = fused(sum, a[i * a_cols + k], b[k * b_cols + j], "complex matmul")?;
            }
            out[i * b_cols + j] = sum;
        }
    }
    Ok(out)
}

/// Dense complex matrix-vector product with preflighted 4x-work ceilings.
pub fn complex_matvec(
    rows: usize,
    cols: usize,
    a: &[Complex64],
    x: &[Complex64],
) -> Result<Vec<Complex64>, LinalgError> {
    checked_operand(rows, cols, a, "complex matvec matrix")?;
    if x.len() != cols {
        return Err(shape(format!(
            "complex matvec requires a length-{cols} vector, got {}",
            x.len()
        )));
    }
    checked_product(
        &[rows, cols, COMPLEX_FLOP_FACTOR],
        MAX_COMPLEX_WORK,
        "complex matvec work",
    )?;
    let mut out = vec![ZERO; rows];
    for (row, slot) in out.iter_mut().enumerate() {
        let mut sum = ZERO;
        for (col, value) in x.iter().enumerate() {
            sum = fused(sum, a[row * cols + col], *value, "complex matvec")?;
        }
        *slot = sum;
    }
    Ok(out)
}

struct ComplexLu {
    n: usize,
    data: Vec<Complex64>,
    swaps: Vec<usize>,
    norm: f64,
}

fn complex_lu(n: usize, data: &[Complex64], work_factor: usize) -> Result<ComplexLu, LinalgError> {
    checked_operand(n, n, data, "complex solve matrix")?;
    checked_product(
        &[n, n, n, work_factor, COMPLEX_FLOP_FACTOR],
        MAX_COMPLEX_WORK,
        "complex LU work",
    )?;
    let norm = norm_inf(n, data);
    let threshold = f64::EPSILON * n as f64 * norm;
    if !threshold.is_finite() {
        return Err(non_finite("complex LU singularity threshold"));
    }
    let mut factor = ComplexLu {
        n,
        data: data.to_vec(),
        swaps: Vec::with_capacity(n),
        norm,
    };
    for column in 0..n {
        let pivot = (column..n)
            .max_by(|left, right| {
                magnitude(factor.data[*left * n + column])
                    .total_cmp(&magnitude(factor.data[*right * n + column]))
            })
            .expect("non-empty pivot range");
        if magnitude(factor.data[pivot * n + column]) <= threshold {
            return Err(LinalgError::Singular {
                detail: format!("pivot {column} is below the scale-aware threshold {threshold:e}"),
            });
        }
        factor.swaps.push(pivot);
        if pivot != column {
            for index in 0..n {
                factor.data.swap(column * n + index, pivot * n + index);
            }
        }
        for row in column + 1..n {
            let multiplier = checked(
                factor.data[row * n + column].checked_div(factor.data[column * n + column]),
                "complex LU multiplier",
            )?;
            factor.data[row * n + column] = multiplier;
            for index in column + 1..n {
                let product = checked(
                    multiplier.checked_mul(factor.data[column * n + index]),
                    "complex LU elimination product",
                )?;
                factor.data[row * n + index] = checked(
                    factor.data[row * n + index].checked_sub(product),
                    "complex LU elimination update",
                )?;
            }
        }
    }
    Ok(factor)
}

impl ComplexLu {
    fn solve(&self, rhs: &[Complex64]) -> Result<Vec<Complex64>, LinalgError> {
        if rhs.len() != self.n {
            return Err(shape(format!(
                "right-hand side must contain {} complex values",
                self.n
            )));
        }
        let mut result = rhs.to_vec();
        for (row, pivot) in self.swaps.iter().copied().enumerate() {
            result.swap(row, pivot);
        }
        for row in 0..self.n {
            for column in 0..row {
                let product = checked(
                    self.data[row * self.n + column].checked_mul(result[column]),
                    "complex forward-substitution product",
                )?;
                result[row] = checked(
                    result[row].checked_sub(product),
                    "complex forward-substitution update",
                )?;
            }
        }
        for row in (0..self.n).rev() {
            for column in row + 1..self.n {
                let product = checked(
                    self.data[row * self.n + column].checked_mul(result[column]),
                    "complex back-substitution product",
                )?;
                result[row] = checked(
                    result[row].checked_sub(product),
                    "complex back-substitution update",
                )?;
            }
            result[row] = result[row]
                .checked_div(self.data[row * self.n + row])
                .map_err(|_| LinalgError::IllConditioned {
                    condition: f64::INFINITY,
                    residual: f64::INFINITY,
                    detail: format!("back substitution produced a non-finite value at row {row}"),
                })?;
        }
        Ok(result)
    }

    fn inverse(&self) -> Result<Vec<Complex64>, LinalgError> {
        let mut inverse = vec![ZERO; self.n * self.n];
        let mut basis = vec![ZERO; self.n];
        let one = checked(Complex64::from_real(1.0), "complex identity")?;
        for column in 0..self.n {
            basis[column] = one;
            let solution = self.solve(&basis)?;
            basis[column] = ZERO;
            for row in 0..self.n {
                inverse[row * self.n + column] = solution[row];
            }
        }
        Ok(inverse)
    }
}

fn relative_residual(
    n: usize,
    matrix: &[Complex64],
    solution: &[Complex64],
    rhs: &[Complex64],
) -> Result<f64, LinalgError> {
    let mut residual = 0.0_f64;
    for row in 0..n {
        let mut actual = ZERO;
        for column in 0..n {
            actual = fused(
                actual,
                matrix[row * n + column],
                solution[column],
                "complex residual dot product",
            )?;
        }
        let difference = checked(actual.checked_sub(rhs[row]), "complex residual difference")?;
        residual = residual.max(magnitude(difference));
    }
    let solution_norm = solution.iter().map(|z| magnitude(*z)).fold(0.0, f64::max);
    let rhs_norm = rhs.iter().map(|z| magnitude(*z)).fold(0.0, f64::max);
    let matrix_norm = norm_inf(n, matrix);
    let denominator = matrix_norm * solution_norm + rhs_norm;
    if !denominator.is_finite() {
        return Err(non_finite("complex normalized residual denominator"));
    }
    let normalized = residual / denominator.max(f64::MIN_POSITIVE);
    if !normalized.is_finite() {
        return Err(non_finite("complex normalized residual"));
    }
    Ok(normalized)
}

/// Solve dense complex `A x = b` with checked partial-pivot LU, a condition
/// estimate from the explicit inverse, and the shared residual gate.
pub fn complex_solve(
    n: usize,
    matrix: &[Complex64],
    rhs: &[Complex64],
) -> Result<Vec<Complex64>, LinalgError> {
    let factor = complex_lu(n, matrix, 3)?;
    let solution = factor.solve(rhs)?;
    let inverse = factor.inverse()?;
    let residual = relative_residual(n, matrix, &solution, rhs)?;
    let condition = factor.norm * norm_inf(n, &inverse);
    if !condition.is_finite() {
        return Err(non_finite("complex condition estimate"));
    }
    if residual > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition,
            residual,
            detail: "normalized complex solve residual exceeds tolerance".into(),
        });
    }
    Ok(solution)
}
