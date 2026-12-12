//! Checked dense-f64 linear algebra shared by equation matrices and tensor APIs.

const MAX_ELEMENTS: usize = 1_000_000;
const MAX_DIMENSION: usize = MAX_ELEMENTS;
const MAX_WORK: usize = 10_000_000;
const RESIDUAL_TOLERANCE: f64 = 1e-10;

#[derive(Clone, Debug, PartialEq)]
pub enum LinalgError {
    Shape {
        detail: String,
    },
    Singular {
        detail: String,
    },
    IllConditioned {
        condition: f64,
        residual: f64,
        detail: String,
    },
    NonSymmetric {
        max_asymmetry: f64,
    },
    NonFinite {
        what: String,
    },
    Unsupported {
        what: String,
    },
    Resource {
        detail: String,
    },
}

#[derive(Clone, Debug)]
pub struct QrFactor {
    pub rows: usize,
    pub cols: usize,
    pub q: Vec<f64>,
    pub r: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct SymmetricEigen {
    pub dimension: usize,
    pub values: Vec<f64>,
    /// Row-major matrix whose columns are normalized eigenvectors.
    pub vectors: Vec<f64>,
}

struct LuFactor {
    n: usize,
    data: Vec<f64>,
    swaps: Vec<usize>,
    sign: f64,
    norm: f64,
}

fn resource(detail: impl Into<String>) -> LinalgError {
    LinalgError::Resource {
        detail: detail.into(),
    }
}

fn non_finite(what: impl Into<String>) -> LinalgError {
    LinalgError::NonFinite { what: what.into() }
}

fn checked_product(factors: &[usize], limit: usize, what: &str) -> Result<usize, LinalgError> {
    let value = factors.iter().try_fold(1usize, |value, factor| {
        value
            .checked_mul(*factor)
            .ok_or_else(|| resource(format!("{what} overflows usize")))
    })?;
    if value > limit {
        return Err(LinalgError::Resource {
            detail: format!("{what} {value} exceeds the {limit} limit"),
        });
    }
    Ok(value)
}

fn checked_dimensions(rows: usize, cols: usize) -> Result<(), LinalgError> {
    if rows > MAX_DIMENSION || cols > MAX_DIMENSION {
        return Err(resource(format!(
            "matrix dimensions {rows}x{cols} exceed the {MAX_DIMENSION}-dimension limit"
        )));
    }
    Ok(())
}

fn checked_matrix(
    rows: usize,
    cols: usize,
    data: &[f64],
    work_factors: &[usize],
) -> Result<usize, LinalgError> {
    checked_dimensions(rows, cols)?;
    if rows == 0 || cols == 0 {
        return Err(LinalgError::Shape {
            detail: "dense linear algebra requires a nonempty matrix".into(),
        });
    }
    let elements = checked_product(&[rows, cols], MAX_ELEMENTS, "matrix element count")?;
    if data.len() != elements {
        return Err(LinalgError::Shape {
            detail: format!(
                "expected {rows}x{cols} row-major data, got {} elements",
                data.len()
            ),
        });
    }
    checked_product(work_factors, MAX_WORK, "linear-algebra work")?;
    if let Some((index, _)) = data
        .iter()
        .enumerate()
        .find(|(_, value)| !value.is_finite())
    {
        return Err(non_finite(format!("matrix element {index}")));
    }
    Ok(elements)
}

fn checked_square(n: usize, data: &[f64], work_factor: usize) -> Result<usize, LinalgError> {
    checked_matrix(n, n, data, &[n, n, n, work_factor])
}

fn finite(value: f64, what: &str) -> Result<f64, LinalgError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(non_finite(what))
    }
}

fn checked_sum(values: impl IntoIterator<Item = f64>, what: &str) -> Result<f64, LinalgError> {
    values.into_iter().try_fold(0.0, |sum, value| {
        finite(value, what).and_then(|value| finite(sum + value, what))
    })
}

fn checked_linear(
    left_factor: f64,
    left: f64,
    right_factor: f64,
    right: f64,
    what: &str,
) -> Result<f64, LinalgError> {
    let left = finite(left_factor * left, what)?;
    let right = finite(right_factor * right, what)?;
    finite(left + right, what)
}

fn finite_max(values: impl IntoIterator<Item = f64>, what: &str) -> Result<f64, LinalgError> {
    values.into_iter().try_fold(0.0_f64, |maximum, value| {
        finite(value, what).map(|value| maximum.max(value))
    })
}

fn scaled_abs_sum(values: &[f64], what: &str) -> Result<f64, LinalgError> {
    let scale = finite_max(values.iter().map(|value| value.abs()), what)?;
    if scale == 0.0 {
        return Ok(0.0);
    }
    let scaled = checked_sum(values.iter().map(|value| value.abs() / scale), what)?;
    finite(scale * scaled, what)
}

fn scaled_norm2(values: &[f64], what: &str) -> Result<f64, LinalgError> {
    let scale = finite_max(values.iter().map(|value| value.abs()), what)?;
    if scale == 0.0 {
        return Ok(0.0);
    }
    let squares = checked_sum(
        values.iter().map(|value| {
            let scaled = value / scale;
            scaled * scaled
        }),
        what,
    )?;
    finite(scale * squares.sqrt(), what)
}

fn norm_inf(n: usize, data: &[f64], what: &str) -> Result<f64, LinalgError> {
    if n == 0 {
        return Ok(0.0);
    }
    let mut maximum = 0.0_f64;
    for row in data.chunks(n) {
        maximum = maximum.max(scaled_abs_sum(row, what)?);
    }
    Ok(maximum)
}

fn lu_factor(n: usize, data: &[f64], work_factor: usize) -> Result<LuFactor, LinalgError> {
    checked_square(n, data, work_factor)?;
    let norm = norm_inf(n, data, "matrix infinity norm")?;
    let threshold = finite(f64::EPSILON * n as f64 * norm, "LU singularity threshold")?;
    let mut factor = LuFactor {
        n,
        data: data.to_vec(),
        swaps: Vec::with_capacity(n),
        sign: 1.0,
        norm,
    };
    for column in 0..n {
        // Largest magnitude in the column, the later row on ties (as `max_by`).
        let pivot = (column + 1..n).fold(column, |best, row| {
            let best_magnitude = factor.data[best * n + column].abs();
            if best_magnitude
                .total_cmp(&factor.data[row * n + column].abs())
                .is_gt()
            {
                best
            } else {
                row
            }
        });
        if factor.data[pivot * n + column].abs() <= threshold {
            return Err(LinalgError::Singular {
                detail: format!("pivot {column} is below the scale-aware threshold {threshold:e}"),
            });
        }
        factor.swaps.push(pivot);
        if pivot != column {
            for index in 0..n {
                factor.data.swap(column * n + index, pivot * n + index);
            }
            factor.sign = -factor.sign;
        }
        for row in column + 1..n {
            let multiplier = finite(
                factor.data[row * n + column] / factor.data[column * n + column],
                "LU multiplier",
            )?;
            factor.data[row * n + column] = multiplier;
            for index in column + 1..n {
                let product = finite(
                    multiplier * factor.data[column * n + index],
                    "LU elimination product",
                )?;
                factor.data[row * n + index] = finite(
                    factor.data[row * n + index] - product,
                    "LU elimination update",
                )?;
            }
        }
    }
    Ok(factor)
}

impl LuFactor {
    fn solve(&self, rhs: &[f64]) -> Result<Vec<f64>, LinalgError> {
        if rhs.len() != self.n {
            return Err(LinalgError::Shape {
                detail: format!("right-hand side must contain {} values", self.n),
            });
        }
        if let Some((index, _)) = rhs.iter().enumerate().find(|(_, value)| !value.is_finite()) {
            return Err(LinalgError::NonFinite {
                what: format!("right-hand-side element {index}"),
            });
        }
        let mut result = rhs.to_vec();
        for (row, pivot) in self.swaps.iter().copied().enumerate() {
            result.swap(row, pivot);
        }
        for row in 0..self.n {
            for column in 0..row {
                let product = finite(
                    self.data[row * self.n + column] * result[column],
                    "LU forward-substitution product",
                )?;
                result[row] = finite(result[row] - product, "LU forward-substitution update")?;
            }
        }
        for row in (0..self.n).rev() {
            for column in row + 1..self.n {
                let product = finite(
                    self.data[row * self.n + column] * result[column],
                    "LU back-substitution product",
                )?;
                result[row] = finite(result[row] - product, "LU back-substitution update")?;
            }
            let value = result[row] / self.data[row * self.n + row];
            if !value.is_finite() {
                return Err(LinalgError::IllConditioned {
                    condition: f64::INFINITY,
                    residual: f64::INFINITY,
                    detail: format!("back substitution produced a non-finite value at row {row}"),
                });
            }
            result[row] = value;
        }
        Ok(result)
    }

    fn inverse(&self) -> Result<Vec<f64>, LinalgError> {
        let mut inverse = vec![0.0; self.n * self.n];
        let mut basis = vec![0.0; self.n];
        for column in 0..self.n {
            basis[column] = 1.0;
            let solution = self.solve(&basis)?;
            basis[column] = 0.0;
            for row in 0..self.n {
                inverse[row * self.n + column] = solution[row];
            }
        }
        Ok(inverse)
    }
}

fn relative_residual(
    n: usize,
    matrix: &[f64],
    solution: &[f64],
    rhs: &[f64],
) -> Result<f64, LinalgError> {
    let mut residual = 0.0_f64;
    for row in 0..n {
        let actual = checked_sum(
            (0..n).map(|column| matrix[row * n + column] * solution[column]),
            "residual dot product",
        )?;
        let difference = finite(actual - rhs[row], "residual difference")?.abs();
        residual = residual.max(difference);
    }
    let solution_norm = finite_max(
        solution.iter().map(|value| value.abs()),
        "solution infinity norm",
    )?;
    let rhs_norm = finite_max(
        rhs.iter().map(|value| value.abs()),
        "right-hand-side infinity norm",
    )?;
    let matrix_norm = norm_inf(n, matrix, "matrix infinity norm")?;
    let denominator = finite(
        finite(
            matrix_norm * solution_norm,
            "normalized residual denominator",
        )? + rhs_norm,
        "normalized residual denominator",
    )?;
    finite(
        residual / denominator.max(f64::MIN_POSITIVE),
        "normalized residual",
    )
}

fn condition_inf(factor: &LuFactor, inverse: &[f64]) -> Result<f64, LinalgError> {
    finite(
        factor.norm * norm_inf(factor.n, inverse, "inverse infinity norm")?,
        "condition estimate",
    )
}

pub fn determinant(n: usize, matrix: &[f64]) -> Result<f64, LinalgError> {
    match lu_factor(n, matrix, 1) {
        Ok(factor) => {
            let mut value = factor.sign;
            for index in 0..n {
                value = finite(
                    value * factor.data[index * n + index],
                    "determinant product",
                )?;
            }
            Ok(value)
        }
        Err(LinalgError::Singular { .. }) => Ok(0.0),
        Err(error) => Err(error),
    }
}

pub fn solve(n: usize, matrix: &[f64], rhs: &[f64]) -> Result<Vec<f64>, LinalgError> {
    let factor = lu_factor(n, matrix, 2)?;
    let solution = factor.solve(rhs)?;
    let inverse = factor.inverse()?;
    let residual = relative_residual(n, matrix, &solution, rhs)?;
    let condition = condition_inf(&factor, &inverse)?;
    if residual > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition,
            residual,
            detail: "normalized solve residual exceeds tolerance".into(),
        });
    }
    Ok(solution)
}

pub fn inverse(n: usize, matrix: &[f64]) -> Result<Vec<f64>, LinalgError> {
    let factor = lu_factor(n, matrix, 3)?;
    let inverse = factor.inverse()?;
    let mut worst = 0.0_f64;
    for column in 0..n {
        let mut basis = vec![0.0; n];
        basis[column] = 1.0;
        let solution = (0..n)
            .map(|row| inverse[row * n + column])
            .collect::<Vec<_>>();
        worst = worst.max(relative_residual(n, matrix, &solution, &basis)?);
    }
    let condition = condition_inf(&factor, &inverse)?;
    if worst > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition,
            residual: worst,
            detail: "normalized inverse residual exceeds tolerance".into(),
        });
    }
    Ok(inverse)
}

pub fn qr(rows: usize, cols: usize, matrix: &[f64]) -> Result<QrFactor, LinalgError> {
    let r_elements = checked_matrix(rows, cols, matrix, &[rows, rows, cols, 4])?;
    let q_elements = checked_product(&[rows, rows], MAX_ELEMENTS, "QR Q output elements")?;
    let output_elements = q_elements
        .checked_add(r_elements)
        .ok_or_else(|| resource("QR output element count overflows usize"))?;
    if output_elements > MAX_ELEMENTS {
        return Err(resource(format!(
            "QR output element count {output_elements} exceeds the {MAX_ELEMENTS} limit"
        )));
    }
    let mut q = vec![0.0_f64; q_elements];
    for index in 0..rows {
        q[index * rows + index] = 1.0;
    }
    let mut r = matrix.to_vec();
    for column in 0..rows.min(cols) {
        let mut vector = (column..rows)
            .map(|row| r[row * cols + column])
            .collect::<Vec<_>>();
        let norm = scaled_norm2(&vector, "QR column norm")?;
        if norm == 0.0 {
            continue;
        }
        let sign = 1.0_f64.copysign(vector[0]);
        let alpha = finite(-sign * norm, "QR diagonal")?;
        for value in &mut vector {
            *value = finite(*value / norm, "QR reflector scaling")?;
        }
        vector[0] = finite(vector[0] + sign, "QR reflector head")?;
        let vector_norm = scaled_norm2(&vector, "QR reflector norm")?;
        for value in &mut vector {
            *value = finite(*value / vector_norm, "QR reflector normalization")?;
        }
        for target in column..cols {
            let scale = finite_max(
                (column..rows).map(|row| r[row * cols + target].abs()),
                "QR R reflector scale",
            )?;
            if scale == 0.0 {
                continue;
            }
            let projection = checked_sum(
                vector
                    .iter()
                    .enumerate()
                    .map(|(offset, value)| value * (r[(column + offset) * cols + target] / scale)),
                "QR R reflector projection",
            )?;
            for (offset, value) in vector.iter().copied().enumerate() {
                let index = (column + offset) * cols + target;
                let reflected = finite(
                    r[index] / scale - 2.0 * value * projection,
                    "QR R reflector update",
                )?;
                r[index] = finite(scale * reflected, "QR R reflector result")?;
            }
        }
        for row in 0..rows {
            let scale = finite_max(
                (column..rows).map(|target| q[row * rows + target].abs()),
                "QR Q reflector scale",
            )?;
            if scale == 0.0 {
                continue;
            }
            let projection = checked_sum(
                vector
                    .iter()
                    .enumerate()
                    .map(|(offset, value)| q[row * rows + column + offset] / scale * value),
                "QR Q reflector projection",
            )?;
            for (offset, value) in vector.iter().copied().enumerate() {
                let index = row * rows + column + offset;
                let reflected = finite(
                    q[index] / scale - 2.0 * projection * value,
                    "QR Q reflector update",
                )?;
                q[index] = finite(scale * reflected, "QR Q reflector result")?;
            }
        }
        r[column * cols + column] = alpha;
        for row in column + 1..rows {
            r[row * cols + column] = 0.0;
        }
    }
    finite_max(q.iter().map(|value| value.abs()), "QR Q output")?;
    finite_max(r.iter().map(|value| value.abs()), "QR R output")?;
    let mut orthogonal_error = 0.0_f64;
    for left in 0..rows {
        for right in 0..rows {
            let product = checked_sum(
                (0..rows).map(|row| q[row * rows + left] * q[row * rows + right]),
                "QR orthogonality product",
            )?;
            orthogonal_error = orthogonal_error.max(
                finite(
                    product - f64::from(left == right),
                    "QR orthogonality residual",
                )?
                .abs(),
            );
        }
    }
    let scale = norm_inf_rect(rows, cols, matrix, "QR input infinity norm")?.max(f64::MIN_POSITIVE);
    let mut reconstruction_error = 0.0_f64;
    for row in 0..rows {
        for column in 0..cols {
            let product = checked_sum(
                (0..rows).map(|inner| q[row * rows + inner] * r[inner * cols + column]),
                "QR reconstruction product",
            )?;
            reconstruction_error = reconstruction_error.max(
                finite(
                    finite(
                        product - matrix[row * cols + column],
                        "QR reconstruction difference",
                    )? / scale,
                    "QR reconstruction residual",
                )?
                .abs(),
            );
        }
    }
    let mut triangular_error = 0.0_f64;
    for column in 0..rows.min(cols) {
        for row in column + 1..rows {
            triangular_error = triangular_error.max(finite(
                r[row * cols + column].abs() / scale,
                "QR triangular residual",
            )?);
        }
    }
    let residual = orthogonal_error
        .max(reconstruction_error)
        .max(triangular_error);
    if residual > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual,
            detail: "QR self-check failed".into(),
        });
    }
    Ok(QrFactor { rows, cols, q, r })
}

fn norm_inf_rect(rows: usize, cols: usize, data: &[f64], what: &str) -> Result<f64, LinalgError> {
    let mut maximum = 0.0_f64;
    for row in 0..rows {
        maximum = maximum.max(scaled_abs_sum(&data[row * cols..(row + 1) * cols], what)?);
    }
    Ok(maximum)
}

fn off_diagonal_max(n: usize, values: &[f64]) -> Result<f64, LinalgError> {
    let mut maximum = 0.0_f64;
    for row in 0..n {
        for column in row + 1..n {
            maximum = maximum.max(finite(
                values[row * n + column].abs(),
                "eigen off-diagonal residual",
            )?);
        }
    }
    Ok(maximum)
}

pub fn eigh(n: usize, matrix: &[f64]) -> Result<SymmetricEigen, LinalgError> {
    let matrix_elements = checked_square(n, matrix, 64)?;
    let output_elements = matrix_elements
        .checked_add(n)
        .ok_or_else(|| resource("eigen output element count overflows usize"))?;
    if output_elements > MAX_ELEMENTS {
        return Err(resource(format!(
            "eigen output element count {output_elements} exceeds the {MAX_ELEMENTS} limit"
        )));
    }
    let scale = norm_inf(n, matrix, "eigen input infinity norm")?.max(f64::MIN_POSITIVE);
    let mut max_asymmetry = 0.0_f64;
    for row in 0..n {
        for column in row + 1..n {
            max_asymmetry = max_asymmetry.max(
                finite(
                    matrix[row * n + column] - matrix[column * n + row],
                    "eigen symmetry difference",
                )?
                .abs(),
            );
        }
    }
    if max_asymmetry > 1e-12 * scale {
        return Err(LinalgError::NonSymmetric { max_asymmetry });
    }
    let mut values = matrix.to_vec();
    let mut vectors = vec![0.0; matrix_elements];
    for index in 0..n {
        vectors[index * n + index] = 1.0;
    }
    let tolerance = finite(
        f64::EPSILON * n.max(1) as f64 * scale,
        "eigen convergence tolerance",
    )?;
    let mut converged = n < 2;
    for _ in 0..64 {
        for left in 0..n {
            for right in left + 1..n {
                let cross = values[left * n + right];
                if cross.abs() <= tolerance {
                    continue;
                }
                let left_diag = values[left * n + left];
                let right_diag = values[right * n + right];
                let delta = finite(
                    finite(
                        0.5 * right_diag - 0.5 * left_diag,
                        "eigen Jacobi diagonal difference",
                    )? / cross,
                    "eigen Jacobi ratio",
                )?;
                let tangent = if delta == 0.0 {
                    1.0
                } else {
                    let denominator = finite(
                        delta.abs() + delta.hypot(1.0),
                        "eigen Jacobi tangent denominator",
                    )?;
                    delta.signum() / denominator
                };
                let cosine = finite(1.0 / tangent.hypot(1.0), "eigen Jacobi cosine")?;
                let sine = finite(tangent * cosine, "eigen Jacobi sine")?;
                let diagonal_shift = finite(tangent * cross, "eigen Jacobi shift")?;
                values[left * n + left] =
                    finite(left_diag - diagonal_shift, "eigen Jacobi left diagonal")?;
                values[right * n + right] =
                    finite(right_diag + diagonal_shift, "eigen Jacobi right diagonal")?;
                values[left * n + right] = 0.0;
                values[right * n + left] = 0.0;
                for index in 0..n {
                    if index != left && index != right {
                        let first = values[index * n + left];
                        let second = values[index * n + right];
                        values[index * n + left] = checked_linear(
                            cosine,
                            first,
                            -sine,
                            second,
                            "eigen Jacobi matrix update",
                        )?;
                        values[left * n + index] = values[index * n + left];
                        values[index * n + right] = checked_linear(
                            sine,
                            first,
                            cosine,
                            second,
                            "eigen Jacobi matrix update",
                        )?;
                        values[right * n + index] = values[index * n + right];
                    }
                    let first = vectors[index * n + left];
                    let second = vectors[index * n + right];
                    vectors[index * n + left] =
                        checked_linear(cosine, first, -sine, second, "eigenvector Jacobi update")?;
                    vectors[index * n + right] =
                        checked_linear(sine, first, cosine, second, "eigenvector Jacobi update")?;
                }
            }
        }
        let maximum = off_diagonal_max(n, &values)?;
        if maximum <= tolerance {
            converged = true;
            break;
        }
    }
    if !converged {
        let residual = off_diagonal_max(n, &values)?;
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual,
            detail: "symmetric eigensolver did not converge within 64 sweeps".into(),
        });
    }
    let mut order = (0..n).collect::<Vec<_>>();
    order.sort_by(|left, right| values[*left * n + *left].total_cmp(&values[*right * n + *right]));
    let eigenvalues = order
        .iter()
        .map(|index| values[*index * n + *index])
        .collect::<Vec<_>>();
    finite_max(
        eigenvalues.iter().map(|value| value.abs()),
        "eigenvalue output",
    )?;
    let mut eigenvectors = Vec::with_capacity(matrix_elements);
    for row in 0..n {
        for column in &order {
            eigenvectors.push(vectors[row * n + *column]);
        }
    }
    finite_max(
        eigenvectors.iter().map(|value| value.abs()),
        "eigenvector output",
    )?;
    let mut residual = 0.0_f64;
    for column in 0..n {
        for row in 0..n {
            let actual = checked_sum(
                (0..n).map(|inner| matrix[row * n + inner] * eigenvectors[inner * n + column]),
                "eigen residual product",
            )?;
            let expected = finite(
                eigenvalues[column] * eigenvectors[row * n + column],
                "eigen residual expected value",
            )?;
            residual = residual.max(
                finite(
                    finite(actual - expected, "eigen residual difference")? / scale,
                    "normalized eigen residual",
                )?
                .abs(),
            );
        }
    }
    let mut orthogonal_error = 0.0_f64;
    for left in 0..n {
        for right in 0..n {
            let product = checked_sum(
                (0..n).map(|row| eigenvectors[row * n + left] * eigenvectors[row * n + right]),
                "eigenvector orthogonality product",
            )?;
            orthogonal_error = orthogonal_error.max(
                finite(
                    product - f64::from(left == right),
                    "eigenvector orthogonality residual",
                )?
                .abs(),
            );
        }
    }
    let self_check = residual.max(orthogonal_error);
    if self_check > RESIDUAL_TOLERANCE {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual: self_check,
            detail: "symmetric eigen self-check exceeds tolerance".into(),
        });
    }
    Ok(SymmetricEigen {
        dimension: n,
        values: eigenvalues,
        vectors: eigenvectors,
    })
}

pub fn matrix_exponential(_n: usize, _matrix: &[f64]) -> Result<Vec<f64>, LinalgError> {
    Err(LinalgError::Unsupported {
        what: "matrix exponential".into(),
    })
}
