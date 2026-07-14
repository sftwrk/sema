//! Bounded dense complex (`Complex64`) linear algebra.
//!
//! Products, pivoted LU solve/inverse/determinant, phase-correct Householder
//! QR, and principal matrix exp/sqrt/log kernels share exact shape, finite,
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
