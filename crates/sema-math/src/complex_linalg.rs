//! Bounded dense complex (`Complex64`) linear algebra.
//!
//! Products, pivoted LU solve/inverse/determinant/factors, phase-correct
//! Householder QR, Hermitian eigendecomposition, reduced SVD, Cholesky, and
//! principal matrix exp/sqrt/log kernels share exact shape, finite,
//! aggregate-work, residual, and convergence gates. Complex work is counted
//! as four real multiply-adds. Iterative matrix functions fail typed when the
//! bounded algorithm cannot establish convergence; they never return a partial
//! approximation.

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

const MATRIX_FUNCTION_TOLERANCE: f64 = 1e-12;
const MAX_MATRIX_FUNCTION_ITERATIONS: usize = 64;
const MAX_MATRIX_SQRT_ITERATIONS: usize = 32;

#[derive(Clone, Debug)]
pub struct ComplexQrFactor {
    pub rows: usize,
    pub cols: usize,
    pub q: Vec<Complex64>,
    pub r: Vec<Complex64>,
}

#[derive(Clone, Debug)]
pub struct ComplexLuDecomposition {
    pub dimension: usize,
    pub lower: Vec<Complex64>,
    pub upper: Vec<Complex64>,
    pub permutation: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct ComplexHermitianEigen {
    pub dimension: usize,
    pub values: Vec<f64>,
    /// Row-major matrix whose columns are normalized complex eigenvectors.
    pub vectors: Vec<Complex64>,
}

#[derive(Clone, Debug)]
pub struct ComplexSvdFactor {
    pub rows: usize,
    pub cols: usize,
    pub rank: usize,
    /// Reduced `rows x rank` left singular vectors.
    pub u: Vec<Complex64>,
    pub singular_values: Vec<f64>,
    /// Reduced `rank x cols` conjugate-transposed right singular vectors.
    pub vh: Vec<Complex64>,
}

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
        // Largest magnitude in the column, the later row on ties (as `max_by`).
        let pivot = (column + 1..n).fold(column, |best, row| {
            let best_magnitude = magnitude(factor.data[best * n + column]);
            if best_magnitude
                .total_cmp(&magnitude(factor.data[row * n + column]))
                .is_gt()
            {
                best
            } else {
                row
            }
        });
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

fn real(value: f64, what: &str) -> Result<Complex64, LinalgError> {
    checked(Complex64::from_real(value), what)
}

fn norm2(values: &[Complex64], what: &str) -> Result<f64, LinalgError> {
    let scale = values
        .iter()
        .map(|value| magnitude(*value))
        .fold(0.0, f64::max);
    if scale == 0.0 {
        return Ok(0.0);
    }
    let sum = values.iter().try_fold(0.0, |sum, value| {
        let real = value.real() / scale;
        let imag = value.imag() / scale;
        let next = sum + real * real + imag * imag;
        if next.is_finite() {
            Ok(next)
        } else {
            Err(non_finite(what))
        }
    })?;
    let norm = scale * sum.sqrt();
    if norm.is_finite() {
        Ok(norm)
    } else {
        Err(non_finite(what))
    }
}

fn matrix_norm_inf(n: usize, matrix: &[Complex64], what: &str) -> Result<f64, LinalgError> {
    let mut norm = 0.0_f64;
    for row in 0..n {
        let mut row_sum = 0.0_f64;
        for value in &matrix[row * n..(row + 1) * n] {
            row_sum += value.abs().map_err(|_| non_finite(what))?;
            if !row_sum.is_finite() {
                return Err(non_finite(what));
            }
        }
        norm = norm.max(row_sum);
    }
    Ok(norm)
}

fn identity(n: usize) -> Result<Vec<Complex64>, LinalgError> {
    let one = real(1.0, "complex identity")?;
    let mut result = vec![ZERO; n * n];
    for index in 0..n {
        result[index * n + index] = one;
    }
    Ok(result)
}

fn matrix_scale(
    matrix: &[Complex64],
    scalar: f64,
    what: &str,
) -> Result<Vec<Complex64>, LinalgError> {
    let scalar = real(scalar, what)?;
    matrix
        .iter()
        .map(|value| checked(value.checked_mul(scalar), what))
        .collect()
}

fn matrix_add(
    left: &[Complex64],
    right: &[Complex64],
    subtract: bool,
    what: &str,
) -> Result<Vec<Complex64>, LinalgError> {
    if left.len() != right.len() {
        return Err(shape(format!(
            "{what} operands must have equal lengths, got {} and {}",
            left.len(),
            right.len()
        )));
    }
    left.iter()
        .zip(right)
        .map(|(left, right)| {
            if subtract {
                checked(left.checked_sub(*right), what)
            } else {
                checked(left.checked_add(*right), what)
            }
        })
        .collect()
}

fn matrix_residual(
    actual: &[Complex64],
    expected: &[Complex64],
    scale: f64,
    what: &str,
) -> Result<f64, LinalgError> {
    let mut residual = 0.0_f64;
    for (actual, expected) in actual.iter().zip(expected) {
        let difference = checked(actual.checked_sub(*expected), what)?;
        residual = residual.max(magnitude(difference) / scale.max(f64::MIN_POSITIVE));
    }
    if residual.is_finite() {
        Ok(residual)
    } else {
        Err(non_finite(what))
    }
}

/// Complex determinant from the checked pivoted LU factorization.
pub fn complex_determinant(n: usize, matrix: &[Complex64]) -> Result<Complex64, LinalgError> {
    let factor = match complex_lu(n, matrix, 1) {
        Ok(factor) => factor,
        Err(LinalgError::Singular { .. }) => return Ok(ZERO),
        Err(error) => return Err(error),
    };
    let mut determinant = real(1.0, "complex determinant identity")?;
    for index in 0..n {
        determinant = checked(
            determinant.checked_mul(factor.data[index * n + index]),
            "complex determinant product",
        )?;
        if factor.swaps[index] != index {
            determinant = checked(
                determinant.checked_mul(real(-1.0, "complex determinant sign")?),
                "complex determinant sign",
            )?;
        }
    }
    Ok(determinant)
}

/// Checked inverse with a normalized residual gate for every output column.
pub fn complex_inverse(n: usize, matrix: &[Complex64]) -> Result<Vec<Complex64>, LinalgError> {
    let factor = complex_lu(n, matrix, 4)?;
    let inverse = factor.inverse()?;
    let product = complex_matmul(n, n, matrix, n, n, &inverse)?;
    let expected = identity(n)?;
    let residual = matrix_residual(
        &product,
        &expected,
        matrix_norm_inf(n, matrix, "complex inverse scale")?
            * matrix_norm_inf(n, &inverse, "complex inverse scale")?,
        "complex inverse residual",
    )?;
    if residual > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: factor.norm * norm_inf(n, &inverse),
            residual,
            detail: "normalized complex inverse residual exceeds tolerance".into(),
        });
    }
    Ok(inverse)
}

/// Full phase-correct Householder QR satisfying `A = Q R` and `QᴴQ = I`.
pub fn complex_qr(
    rows: usize,
    cols: usize,
    matrix: &[Complex64],
) -> Result<ComplexQrFactor, LinalgError> {
    let r_elements = checked_operand(rows, cols, matrix, "complex QR matrix")?;
    checked_product(
        &[rows, rows, cols, 6, COMPLEX_FLOP_FACTOR],
        MAX_COMPLEX_WORK,
        "complex QR work",
    )?;
    let q_elements = checked_product(
        &[rows, rows],
        MAX_COMPLEX_ELEMENTS,
        "complex QR Q output elements",
    )?;
    if q_elements
        .checked_add(r_elements)
        .ok_or_else(|| resource("complex QR output element count overflows usize"))?
        > MAX_COMPLEX_ELEMENTS
    {
        return Err(resource("complex QR output exceeds the element limit"));
    }
    let mut q = identity(rows)?;
    let mut r = matrix.to_vec();
    for column in 0..rows.min(cols) {
        let mut reflector = (column..rows)
            .map(|row| r[row * cols + column])
            .collect::<Vec<_>>();
        let norm = norm2(&reflector, "complex QR column norm")?;
        if norm == 0.0 {
            continue;
        }
        let head_abs = reflector[0]
            .abs()
            .map_err(|_| non_finite("complex QR reflector head"))?;
        let phase = if head_abs == 0.0 {
            real(1.0, "complex QR reflector phase")?
        } else {
            reflector[0]
                .checked_div(real(head_abs, "complex QR reflector phase")?)
                .map_err(|_| non_finite("complex QR reflector phase"))?
        };
        let alpha = checked(
            phase.checked_mul(real(-norm, "complex QR diagonal")?),
            "complex QR diagonal",
        )?;
        reflector[0] = checked(reflector[0].checked_sub(alpha), "complex QR reflector head")?;
        let reflector_norm = norm2(&reflector, "complex QR reflector norm")?;
        let inverse_norm = real(1.0 / reflector_norm, "complex QR reflector normalization")?;
        for value in &mut reflector {
            *value = checked(
                value.checked_mul(inverse_norm),
                "complex QR reflector normalization",
            )?;
        }
        for target in column..cols {
            let mut projection = ZERO;
            for (offset, value) in reflector.iter().enumerate() {
                projection = fused(
                    projection,
                    value.conjugate(),
                    r[(column + offset) * cols + target],
                    "complex QR R projection",
                )?;
            }
            let twice = checked(
                projection.checked_mul(real(2.0, "complex QR reflection")?),
                "complex QR reflection",
            )?;
            for (offset, value) in reflector.iter().enumerate() {
                let update = checked(value.checked_mul(twice), "complex QR R reflector product")?;
                let index = (column + offset) * cols + target;
                r[index] = checked(
                    r[index].checked_sub(update),
                    "complex QR R reflector update",
                )?;
            }
        }
        for row in 0..rows {
            let mut projection = ZERO;
            for (offset, value) in reflector.iter().enumerate() {
                projection = fused(
                    projection,
                    q[row * rows + column + offset],
                    *value,
                    "complex QR Q projection",
                )?;
            }
            let twice = checked(
                projection.checked_mul(real(2.0, "complex QR reflection")?),
                "complex QR reflection",
            )?;
            for (offset, value) in reflector.iter().enumerate() {
                let update = checked(
                    twice.checked_mul(value.conjugate()),
                    "complex QR Q reflector product",
                )?;
                let index = row * rows + column + offset;
                q[index] = checked(
                    q[index].checked_sub(update),
                    "complex QR Q reflector update",
                )?;
            }
        }
        r[column * cols + column] = alpha;
        for row in column + 1..rows {
            r[row * cols + column] = ZERO;
        }
    }
    let mut orthogonality = 0.0_f64;
    for left in 0..rows {
        for right in 0..rows {
            let mut product = ZERO;
            for row in 0..rows {
                product = fused(
                    product,
                    q[row * rows + left].conjugate(),
                    q[row * rows + right],
                    "complex QR orthogonality",
                )?;
            }
            let expected = if left == right {
                real(1.0, "complex QR orthogonality")?
            } else {
                ZERO
            };
            orthogonality = orthogonality.max(magnitude(checked(
                product.checked_sub(expected),
                "complex QR orthogonality",
            )?));
        }
    }
    let reconstructed = complex_matmul(rows, rows, &q, rows, cols, &r)?;
    let residual = matrix_residual(
        &reconstructed,
        matrix,
        matrix
            .iter()
            .map(|value| magnitude(*value))
            .fold(0.0, f64::max),
        "complex QR reconstruction",
    )?;
    let self_check = residual.max(orthogonality);
    if self_check > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual: self_check,
            detail: "complex QR self-check exceeds tolerance".into(),
        });
    }
    Ok(ComplexQrFactor { rows, cols, q, r })
}

/// Principal matrix exponential by scaling, bounded Taylor evaluation, and
/// squaring. The aggregate work ceiling includes every possible iteration.
pub fn complex_matrix_exponential(
    n: usize,
    matrix: &[Complex64],
) -> Result<Vec<Complex64>, LinalgError> {
    checked_operand(n, n, matrix, "complex matrix exponential")?;
    if n == 1 {
        return Ok(vec![checked(
            matrix[0].exp(),
            "complex matrix exponential",
        )?]);
    }
    let norm = matrix_norm_inf(n, matrix, "complex matrix exponential norm")?;
    let squarings = if norm <= 0.5 {
        0
    } else {
        (norm / 0.5).log2().ceil().max(0.0) as usize
    };
    if squarings > MAX_MATRIX_FUNCTION_ITERATIONS {
        return Err(resource(format!(
            "complex matrix exponential requires {squarings} scaling steps, exceeding the {} limit",
            MAX_MATRIX_FUNCTION_ITERATIONS
        )));
    }
    checked_product(
        &[
            n,
            n,
            n,
            MAX_MATRIX_FUNCTION_ITERATIONS + squarings,
            COMPLEX_FLOP_FACTOR,
        ],
        MAX_COMPLEX_WORK,
        "complex matrix exponential aggregate work",
    )?;
    let divisor = 2.0_f64.powi(squarings as i32);
    let scaled = matrix_scale(matrix, 1.0 / divisor, "complex matrix exponential scaling")?;
    let mut sum = identity(n)?;
    let mut term = sum.clone();
    let mut converged = false;
    for order in 1..=MAX_MATRIX_FUNCTION_ITERATIONS {
        term = complex_matmul(n, n, &term, n, n, &scaled)?;
        term = matrix_scale(
            &term,
            1.0 / order as f64,
            "complex matrix exponential series",
        )?;
        sum = matrix_add(&sum, &term, false, "complex matrix exponential series")?;
        let term_norm = matrix_norm_inf(n, &term, "complex matrix exponential term")?;
        let sum_norm = matrix_norm_inf(n, &sum, "complex matrix exponential sum")?;
        if term_norm <= MATRIX_FUNCTION_TOLERANCE * sum_norm.max(1.0) {
            converged = true;
            break;
        }
    }
    if !converged {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual: matrix_norm_inf(n, &term, "complex matrix exponential residual")?,
            detail: "complex matrix exponential series did not converge within its bounded order"
                .into(),
        });
    }
    for _ in 0..squarings {
        sum = complex_matmul(n, n, &sum, n, n, &sum)?;
    }
    Ok(sum)
}

/// Principal matrix square root by bounded Denman-Beavers iteration.
pub fn complex_matrix_sqrt(n: usize, matrix: &[Complex64]) -> Result<Vec<Complex64>, LinalgError> {
    checked_operand(n, n, matrix, "complex matrix square root")?;
    if n == 1 {
        return Ok(vec![checked(
            matrix[0].sqrt(),
            "complex matrix square root",
        )?]);
    }
    checked_product(
        &[n, n, n, MAX_MATRIX_SQRT_ITERATIONS, 16, COMPLEX_FLOP_FACTOR],
        MAX_COMPLEX_WORK,
        "complex matrix square-root aggregate work",
    )?;
    let mut y = matrix.to_vec();
    let mut z = identity(n)?;
    let mut converged = false;
    for _ in 0..MAX_MATRIX_SQRT_ITERATIONS {
        let inverse_y = complex_inverse(n, &y)?;
        let inverse_z = complex_inverse(n, &z)?;
        let next_y = matrix_scale(
            &matrix_add(&y, &inverse_z, false, "complex matrix square root")?,
            0.5,
            "complex matrix square root",
        )?;
        let next_z = matrix_scale(
            &matrix_add(&z, &inverse_y, false, "complex matrix square root")?,
            0.5,
            "complex matrix square root",
        )?;
        let delta = matrix_residual(
            &next_y,
            &y,
            matrix_norm_inf(n, &next_y, "complex matrix square-root scale")?,
            "complex matrix square-root convergence",
        )?;
        y = next_y;
        z = next_z;
        if delta <= MATRIX_FUNCTION_TOLERANCE {
            converged = true;
            break;
        }
    }
    let squared = complex_matmul(n, n, &y, n, n, &y)?;
    let residual = matrix_residual(
        &squared,
        matrix,
        matrix_norm_inf(n, matrix, "complex matrix square-root residual scale")?,
        "complex matrix square-root residual",
    )?;
    if !converged || residual > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual,
            detail:
                "principal complex matrix square root did not converge within its bounded iteration"
                    .into(),
        });
    }
    Ok(y)
}

/// Principal matrix logarithm using repeated principal square roots followed
/// by the matrix atanh series `log(A) = 2 * atanh((A-I)(A+I)^-1)`.
pub fn complex_matrix_logarithm(
    n: usize,
    matrix: &[Complex64],
) -> Result<Vec<Complex64>, LinalgError> {
    checked_operand(n, n, matrix, "complex matrix logarithm")?;
    if n == 1 {
        return Ok(vec![checked(matrix[0].log(), "complex matrix logarithm")?]);
    }
    checked_product(
        &[
            n,
            n,
            n,
            MAX_MATRIX_FUNCTION_ITERATIONS,
            20,
            COMPLEX_FLOP_FACTOR,
        ],
        MAX_COMPLEX_WORK,
        "complex matrix logarithm aggregate work",
    )?;
    let identity = identity(n)?;
    let mut reduced = matrix.to_vec();
    let mut roots = 0_usize;
    loop {
        let distance = matrix_norm_inf(
            n,
            &matrix_add(
                &reduced,
                &identity,
                true,
                "complex matrix logarithm reduction",
            )?,
            "complex matrix logarithm reduction",
        )?;
        if distance <= 0.5 {
            break;
        }
        if roots == 8 {
            return Err(LinalgError::IllConditioned {
                condition: f64::NAN,
                residual: distance,
                detail: "complex matrix logarithm did not enter its convergent series domain after 8 principal square roots"
                    .into(),
            });
        }
        reduced = complex_matrix_sqrt(n, &reduced)?;
        roots += 1;
    }
    let numerator = matrix_add(
        &reduced,
        &identity,
        true,
        "complex matrix logarithm numerator",
    )?;
    let denominator = matrix_add(
        &reduced,
        &identity,
        false,
        "complex matrix logarithm denominator",
    )?;
    let denominator_inverse = complex_inverse(n, &denominator)?;
    let y = complex_matmul(n, n, &numerator, n, n, &denominator_inverse)?;
    let y_squared = complex_matmul(n, n, &y, n, n, &y)?;
    let mut term = y.clone();
    let mut sum = y;
    let mut converged = false;
    for order in 1..=MAX_MATRIX_FUNCTION_ITERATIONS {
        term = complex_matmul(n, n, &term, n, n, &y_squared)?;
        let scaled = matrix_scale(
            &term,
            1.0 / (2 * order + 1) as f64,
            "complex matrix logarithm series",
        )?;
        sum = matrix_add(&sum, &scaled, false, "complex matrix logarithm series")?;
        if matrix_norm_inf(n, &scaled, "complex matrix logarithm term")?
            <= MATRIX_FUNCTION_TOLERANCE
                * matrix_norm_inf(n, &sum, "complex matrix logarithm sum")?.max(1.0)
        {
            converged = true;
            break;
        }
    }
    if !converged {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual: matrix_norm_inf(n, &term, "complex matrix logarithm residual")?,
            detail: "complex matrix logarithm series did not converge within its bounded order"
                .into(),
        });
    }
    matrix_scale(
        &sum,
        2.0_f64.powi(roots as i32 + 1),
        "complex matrix logarithm rescaling",
    )
}

/// Pivoted complex LU factors satisfying `P A = L U`.
pub fn complex_lu_decomposition(
    n: usize,
    matrix: &[Complex64],
) -> Result<ComplexLuDecomposition, LinalgError> {
    let factor = complex_lu(n, matrix, 2)?;
    let mut lower = vec![ZERO; n * n];
    let mut upper = vec![ZERO; n * n];
    let one = real(1.0, "complex LU identity")?;
    for row in 0..n {
        lower[row * n + row] = one;
        for column in 0..n {
            if row > column {
                lower[row * n + column] = factor.data[row * n + column];
            } else {
                upper[row * n + column] = factor.data[row * n + column];
            }
        }
    }
    let mut permutation = (0..n).collect::<Vec<_>>();
    for (row, pivot) in factor.swaps.iter().copied().enumerate() {
        permutation.swap(row, pivot);
    }
    let reconstructed = complex_matmul(n, n, &lower, n, n, &upper)?;
    let mut permuted = Vec::with_capacity(n * n);
    for source_row in &permutation {
        permuted.extend_from_slice(&matrix[*source_row * n..(*source_row + 1) * n]);
    }
    let residual = matrix_residual(
        &reconstructed,
        &permuted,
        matrix_norm_inf(n, matrix, "complex LU residual scale")?,
        "complex LU reconstruction",
    )?;
    if residual > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual,
            detail: "complex LU reconstruction residual exceeds tolerance".into(),
        });
    }
    Ok(ComplexLuDecomposition {
        dimension: n,
        lower,
        upper,
        permutation,
    })
}

/// Lower-triangular complex Cholesky factor satisfying `A = L Lᴴ`.
pub fn complex_cholesky(n: usize, matrix: &[Complex64]) -> Result<Vec<Complex64>, LinalgError> {
    checked_operand(n, n, matrix, "complex Cholesky matrix")?;
    checked_product(
        &[n, n, n, 3, COMPLEX_FLOP_FACTOR],
        MAX_COMPLEX_WORK,
        "complex Cholesky work",
    )?;
    let scale = matrix_norm_inf(n, matrix, "complex Cholesky scale")?;
    let tolerance = f64::EPSILON * n as f64 * scale.max(1.0);
    for row in 0..n {
        for column in 0..row {
            let difference = checked(
                matrix[row * n + column].checked_sub(matrix[column * n + row].conjugate()),
                "complex Cholesky Hermitian check",
            )?;
            if magnitude(difference) > tolerance {
                return Err(LinalgError::NonSymmetric {
                    max_asymmetry: magnitude(difference),
                });
            }
        }
    }
    let mut lower = vec![ZERO; n * n];
    for row in 0..n {
        for column in 0..=row {
            let mut sum = matrix[row * n + column];
            for inner in 0..column {
                let product = checked(
                    lower[row * n + inner].checked_mul(lower[column * n + inner].conjugate()),
                    "complex Cholesky product",
                )?;
                sum = checked(sum.checked_sub(product), "complex Cholesky update")?;
            }
            if row == column {
                if sum.imag().abs() > tolerance || sum.real() <= tolerance {
                    return Err(LinalgError::Singular {
                        detail: format!(
                            "complex Cholesky pivot {row} is not positive real within tolerance"
                        ),
                    });
                }
                lower[row * n + column] = real(sum.real().sqrt(), "complex Cholesky diagonal")?;
            } else {
                lower[row * n + column] = checked(
                    sum.checked_div(lower[column * n + column]),
                    "complex Cholesky division",
                )?;
            }
        }
    }
    let mut reconstructed = vec![ZERO; n * n];
    for row in 0..n {
        for column in 0..n {
            let mut value = ZERO;
            for inner in 0..n {
                value = fused(
                    value,
                    lower[row * n + inner],
                    lower[column * n + inner].conjugate(),
                    "complex Cholesky reconstruction",
                )?;
            }
            reconstructed[row * n + column] = value;
        }
    }
    let residual = matrix_residual(&reconstructed, matrix, scale, "complex Cholesky residual")?;
    if residual > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual,
            detail: "complex Cholesky reconstruction residual exceeds tolerance".into(),
        });
    }
    Ok(lower)
}

/// Hermitian complex eigendecomposition. The checked real self-adjoint
/// embedding is reduced back to one complex basis vector from each conjugate
/// pair, then independently checked under the complex inner product.
pub fn complex_hermitian_eigen(
    n: usize,
    matrix: &[Complex64],
) -> Result<ComplexHermitianEigen, LinalgError> {
    checked_operand(n, n, matrix, "complex Hermitian eigen matrix")?;
    let doubled = n
        .checked_mul(2)
        .ok_or_else(|| resource("complex Hermitian embedding dimension overflows usize"))?;
    checked_product(
        &[doubled, doubled],
        MAX_COMPLEX_ELEMENTS,
        "complex Hermitian embedding elements",
    )?;
    let scale = matrix_norm_inf(n, matrix, "complex Hermitian eigen scale")?;
    let tolerance = f64::EPSILON * n as f64 * scale.max(1.0) * 8.0;
    let mut asymmetry = 0.0_f64;
    for row in 0..n {
        for column in 0..n {
            let difference = checked(
                matrix[row * n + column].checked_sub(matrix[column * n + row].conjugate()),
                "complex Hermitian check",
            )?;
            asymmetry = asymmetry.max(magnitude(difference));
        }
    }
    if asymmetry > tolerance {
        return Err(LinalgError::NonSymmetric {
            max_asymmetry: asymmetry,
        });
    }
    let mut embedded = vec![0.0_f64; doubled * doubled];
    for row in 0..n {
        for column in 0..n {
            let value = matrix[row * n + column];
            embedded[row * doubled + column] = value.real();
            embedded[row * doubled + column + n] = -value.imag();
            embedded[(row + n) * doubled + column] = value.imag();
            embedded[(row + n) * doubled + column + n] = value.real();
        }
    }
    let real_eigen = crate::linalg::eigh(doubled, &embedded)?;
    let mut columns = Vec::<Vec<Complex64>>::with_capacity(n);
    let mut values = Vec::with_capacity(n);
    for candidate_index in 0..doubled {
        let mut candidate = (0..n)
            .map(|row| {
                Complex64::new(
                    real_eigen.vectors[row * doubled + candidate_index],
                    real_eigen.vectors[(row + n) * doubled + candidate_index],
                )
                .map_err(|_| non_finite("complex Hermitian eigenvector"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for basis in &columns {
            let mut projection = ZERO;
            for row in 0..n {
                projection = fused(
                    projection,
                    basis[row].conjugate(),
                    candidate[row],
                    "complex Hermitian eigenvector projection",
                )?;
            }
            for row in 0..n {
                let update = checked(
                    basis[row].checked_mul(projection),
                    "complex Hermitian eigenvector projection",
                )?;
                candidate[row] = checked(
                    candidate[row].checked_sub(update),
                    "complex Hermitian eigenvector orthogonalization",
                )?;
            }
        }
        let candidate_norm = norm2(&candidate, "complex Hermitian eigenvector norm")?;
        if candidate_norm <= 1e-8 {
            continue;
        }
        let inverse_norm = real(
            1.0 / candidate_norm,
            "complex Hermitian eigenvector normalization",
        )?;
        for value in &mut candidate {
            *value = checked(
                value.checked_mul(inverse_norm),
                "complex Hermitian eigenvector normalization",
            )?;
        }
        columns.push(candidate);
        values.push(real_eigen.values[candidate_index]);
        if columns.len() == n {
            break;
        }
    }
    if columns.len() != n {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual: f64::INFINITY,
            detail: "complex Hermitian embedding did not yield a complete independent basis".into(),
        });
    }
    let mut vectors = vec![ZERO; n * n];
    for (column, values) in columns.iter().enumerate() {
        for row in 0..n {
            vectors[row * n + column] = values[row];
        }
    }
    let mut residual = 0.0_f64;
    let mut orthogonality = 0.0_f64;
    for column in 0..n {
        for row in 0..n {
            let mut actual = ZERO;
            for inner in 0..n {
                actual = fused(
                    actual,
                    matrix[row * n + inner],
                    vectors[inner * n + column],
                    "complex Hermitian eigen residual",
                )?;
            }
            let expected = checked(
                vectors[row * n + column].checked_mul(real(values[column], "complex eigenvalue")?),
                "complex Hermitian eigen residual",
            )?;
            residual = residual.max(
                magnitude(checked(
                    actual.checked_sub(expected),
                    "complex Hermitian eigen residual",
                )?) / scale.max(f64::MIN_POSITIVE),
            );
        }
        for other in 0..n {
            let mut product = ZERO;
            for row in 0..n {
                product = fused(
                    product,
                    vectors[row * n + column].conjugate(),
                    vectors[row * n + other],
                    "complex Hermitian eigen orthogonality",
                )?;
            }
            let expected = if column == other {
                real(1.0, "complex Hermitian eigen orthogonality")?
            } else {
                ZERO
            };
            orthogonality = orthogonality.max(magnitude(checked(
                product.checked_sub(expected),
                "complex Hermitian eigen orthogonality",
            )?));
        }
    }
    let self_check = residual.max(orthogonality);
    if self_check > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual: self_check,
            detail: "complex Hermitian eigendecomposition self-check exceeds tolerance".into(),
        });
    }
    Ok(ComplexHermitianEigen {
        dimension: n,
        values,
        vectors,
    })
}

/// Reduced complex SVD derived from the checked Hermitian eigensystem of
/// `AᴴA`; zero singular lanes receive a deterministic orthonormal completion.
pub fn complex_svd(
    rows: usize,
    cols: usize,
    matrix: &[Complex64],
) -> Result<ComplexSvdFactor, LinalgError> {
    checked_operand(rows, cols, matrix, "complex SVD matrix")?;
    let rank = rows.min(cols);
    checked_product(
        &[
            rows.max(cols),
            rows.max(cols),
            rows.max(cols),
            32,
            COMPLEX_FLOP_FACTOR,
        ],
        MAX_COMPLEX_WORK,
        "complex SVD aggregate work",
    )?;
    let mut gram = vec![ZERO; cols * cols];
    for left in 0..cols {
        for right in 0..cols {
            let mut value = ZERO;
            for row in 0..rows {
                value = fused(
                    value,
                    matrix[row * cols + left].conjugate(),
                    matrix[row * cols + right],
                    "complex SVD Gram matrix",
                )?;
            }
            gram[left * cols + right] = value;
        }
    }
    let eigen = complex_hermitian_eigen(cols, &gram)?;
    let order = (0..cols).rev().take(rank).collect::<Vec<_>>();
    let largest = eigen.values.last().copied().unwrap_or(0.0).max(0.0).sqrt();
    let threshold = f64::EPSILON * rows.max(cols) as f64 * largest.max(1.0);
    let mut singular_values = Vec::with_capacity(rank);
    let mut right_columns = Vec::with_capacity(rank);
    let mut left_columns = Vec::<Vec<Complex64>>::with_capacity(rank);
    for eigen_index in order {
        let eigenvalue = eigen.values[eigen_index];
        if eigenvalue < -RESIDUAL_TOLERANCE * largest.max(1.0).powi(2) {
            return Err(LinalgError::IllConditioned {
                condition: f64::NAN,
                residual: eigenvalue.abs(),
                detail: "complex SVD Gram matrix produced a materially negative eigenvalue".into(),
            });
        }
        let singular = eigenvalue.max(0.0).sqrt();
        let right = (0..cols)
            .map(|row| eigen.vectors[row * cols + eigen_index])
            .collect::<Vec<_>>();
        let mut left = vec![ZERO; rows];
        if singular > threshold {
            let inverse = real(1.0 / singular, "complex SVD inverse singular value")?;
            for row in 0..rows {
                let mut value = ZERO;
                for column in 0..cols {
                    value = fused(
                        value,
                        matrix[row * cols + column],
                        right[column],
                        "complex SVD left vector",
                    )?;
                }
                left[row] = checked(
                    value.checked_mul(inverse),
                    "complex SVD left vector scaling",
                )?;
            }
        } else {
            let mut completed = false;
            for basis_index in 0..rows {
                left.fill(ZERO);
                left[basis_index] = real(1.0, "complex SVD null basis")?;
                for basis in &left_columns {
                    let mut projection = ZERO;
                    for row in 0..rows {
                        projection = fused(
                            projection,
                            basis[row].conjugate(),
                            left[row],
                            "complex SVD null projection",
                        )?;
                    }
                    for row in 0..rows {
                        let update = checked(
                            basis[row].checked_mul(projection),
                            "complex SVD null projection",
                        )?;
                        left[row] = checked(
                            left[row].checked_sub(update),
                            "complex SVD null orthogonalization",
                        )?;
                    }
                }
                if norm2(&left, "complex SVD null norm")? > 1e-8 {
                    completed = true;
                    break;
                }
            }
            if !completed {
                return Err(LinalgError::IllConditioned {
                    condition: f64::NAN,
                    residual: f64::INFINITY,
                    detail: "complex SVD could not complete the null left-singular basis".into(),
                });
            }
        }
        for basis in &left_columns {
            let mut projection = ZERO;
            for row in 0..rows {
                projection = fused(
                    projection,
                    basis[row].conjugate(),
                    left[row],
                    "complex SVD left orthogonalization",
                )?;
            }
            for row in 0..rows {
                let update = checked(
                    basis[row].checked_mul(projection),
                    "complex SVD left orthogonalization",
                )?;
                left[row] = checked(
                    left[row].checked_sub(update),
                    "complex SVD left orthogonalization",
                )?;
            }
        }
        let left_norm = norm2(&left, "complex SVD left norm")?;
        if left_norm <= 1e-8 {
            return Err(LinalgError::IllConditioned {
                condition: f64::NAN,
                residual: left_norm,
                detail: "complex SVD left singular vector lost numerical independence".into(),
            });
        }
        let inverse_norm = real(1.0 / left_norm, "complex SVD left normalization")?;
        for value in &mut left {
            *value = checked(
                value.checked_mul(inverse_norm),
                "complex SVD left normalization",
            )?;
        }
        singular_values.push(singular);
        right_columns.push(right);
        left_columns.push(left);
    }
    let mut u = vec![ZERO; rows * rank];
    let mut vh = vec![ZERO; rank * cols];
    for column in 0..rank {
        for row in 0..rows {
            u[row * rank + column] = left_columns[column][row];
        }
        for right in 0..cols {
            vh[column * cols + right] = right_columns[column][right].conjugate();
        }
    }
    let mut scaled_u = u.clone();
    for row in 0..rows {
        for column in 0..rank {
            scaled_u[row * rank + column] = checked(
                scaled_u[row * rank + column]
                    .checked_mul(real(singular_values[column], "complex SVD singular value")?),
                "complex SVD scaled left vector",
            )?;
        }
    }
    let reconstructed = complex_matmul(rows, rank, &scaled_u, rank, cols, &vh)?;
    let scale = matrix
        .iter()
        .map(|value| magnitude(*value))
        .fold(0.0, f64::max);
    let mut self_check =
        matrix_residual(&reconstructed, matrix, scale, "complex SVD reconstruction")?;
    for left in 0..rank {
        for right in 0..rank {
            let mut u_product = ZERO;
            let mut v_product = ZERO;
            for row in 0..rows {
                u_product = fused(
                    u_product,
                    u[row * rank + left].conjugate(),
                    u[row * rank + right],
                    "complex SVD U orthogonality",
                )?;
            }
            for column in 0..cols {
                v_product = fused(
                    v_product,
                    vh[left * cols + column],
                    vh[right * cols + column].conjugate(),
                    "complex SVD V orthogonality",
                )?;
            }
            let expected = if left == right {
                real(1.0, "complex SVD orthogonality")?
            } else {
                ZERO
            };
            self_check = self_check.max(magnitude(checked(
                u_product.checked_sub(expected),
                "complex SVD U orthogonality",
            )?));
            self_check = self_check.max(magnitude(checked(
                v_product.checked_sub(expected),
                "complex SVD V orthogonality",
            )?));
        }
    }
    if self_check > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual: self_check,
            detail: "complex SVD self-check exceeds tolerance".into(),
        });
    }
    Ok(ComplexSvdFactor {
        rows,
        cols,
        rank,
        u,
        singular_values,
        vh,
    })
}
