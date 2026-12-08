//! Bounded reduced dense-real singular-value decomposition.

use crate::LinalgError;

const MAX_ELEMENTS: usize = 1_000_000;
const MAX_WORK: usize = 10_000_000;
const MAX_SWEEPS: usize = 64;

#[derive(Clone, Debug)]
pub struct SvdFactor {
    pub rows: usize,
    pub cols: usize,
    pub u: Vec<f64>,
    pub singular_values: Vec<f64>,
    pub vt: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct LeastSquaresResult {
    pub solution: Vec<f64>,
    pub residual_norm: f64,
    pub rank: usize,
    pub singular_values: Vec<f64>,
}

fn resource(detail: impl Into<String>) -> LinalgError {
    LinalgError::Resource {
        detail: detail.into(),
    }
}

fn finite(value: f64, what: &str) -> Result<f64, LinalgError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(LinalgError::NonFinite { what: what.into() })
    }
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

fn checked_sum(values: impl IntoIterator<Item = f64>, what: &str) -> Result<f64, LinalgError> {
    values.into_iter().try_fold(0.0, |sum, value| {
        finite(value, what).and_then(|value| finite(sum + value, what))
    })
}

fn compensated_sum(values: impl IntoIterator<Item = f64>, what: &str) -> Result<f64, LinalgError> {
    let mut sum = 0.0_f64;
    let mut correction = 0.0_f64;
    for value in values {
        let value = finite(value, what)?;
        let updated = finite(sum + value, what)?;
        let error = if sum.abs() >= value.abs() {
            (sum - updated) + value
        } else {
            (value - updated) + sum
        };
        correction = finite(correction + error, what)?;
        sum = updated;
    }
    finite(sum + correction, what)
}

fn scaled_norm(values: impl Iterator<Item = f64>, what: &str) -> Result<(f64, f64), LinalgError> {
    let values = values
        .map(|value| finite(value, what))
        .collect::<Result<Vec<_>, _>>()?;
    let scale = values
        .iter()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max);
    if scale == 0.0 {
        return Ok((0.0, 0.0));
    }
    let squares = compensated_sum(
        values.iter().map(|value| {
            let value = value / scale;
            value * value
        }),
        what,
    )?;
    Ok((scale, squares.sqrt()))
}

fn norm(values: impl Iterator<Item = f64>, what: &str) -> Result<f64, LinalgError> {
    let (scale, normalized) = scaled_norm(values, what)?;
    finite(scale * normalized, what)
}

fn norm_log(values: impl Iterator<Item = f64>, what: &str) -> Result<f64, LinalgError> {
    let (scale, normalized) = scaled_norm(values, what)?;
    Ok(if scale == 0.0 {
        f64::NEG_INFINITY
    } else {
        scale.ln() + normalized.ln()
    })
}

fn scaled_product(
    value: f64,
    left_scale: f64,
    right_scale: f64,
    what: &str,
) -> Result<f64, LinalgError> {
    if value == 0.0 || left_scale == 0.0 || right_scale == 0.0 {
        return Ok(0.0_f64.copysign(value));
    }
    let direct = value * left_scale * right_scale;
    if direct.is_finite() && direct != 0.0 {
        return Ok(direct);
    }
    let magnitude = (value.abs().ln() + left_scale.ln() + right_scale.ln()).exp();
    finite(magnitude.copysign(value), what)
}

fn scaled_ratio(
    numerator: f64,
    numerator_scale: f64,
    denominator: f64,
    denominator_scale: f64,
    what: &str,
) -> Result<f64, LinalgError> {
    if numerator == 0.0 || numerator_scale == 0.0 {
        return Ok(0.0_f64.copysign(numerator));
    }
    if denominator <= 0.0 || denominator_scale <= 0.0 {
        return Err(LinalgError::IllConditioned {
            condition: f64::INFINITY,
            residual: f64::INFINITY,
            detail: format!("{what} has no representable normalized denominator"),
        });
    }
    let direct = (numerator / denominator) * (numerator_scale / denominator_scale);
    if direct.is_finite() && direct != 0.0 {
        return Ok(direct);
    }
    let magnitude =
        (numerator.abs().ln() + numerator_scale.ln() - denominator.ln() - denominator_scale.ln())
            .exp();
    finite(magnitude.copysign(numerator), what)
}

fn normalized_normal_residual(
    gradient_log: f64,
    matrix_log: f64,
    solution_log: f64,
    rhs_log: f64,
) -> f64 {
    if gradient_log == f64::NEG_INFINITY {
        return 0.0;
    }
    if matrix_log == f64::NEG_INFINITY {
        return f64::MAX;
    }
    let product_log = if solution_log == f64::NEG_INFINITY {
        f64::NEG_INFINITY
    } else {
        matrix_log + solution_log
    };
    let scale_log = product_log.max(rhs_log);
    if scale_log == f64::NEG_INFINITY {
        return f64::MAX;
    }
    let denominator_log = matrix_log
        + scale_log
        + ((product_log - scale_log).exp() + (rhs_log - scale_log).exp()).ln();
    let residual_log = gradient_log - denominator_log;
    if residual_log >= f64::MAX.ln() {
        f64::MAX
    } else if residual_log <= f64::from_bits(1).ln() {
        0.0
    } else {
        residual_log.exp()
    }
}

fn normalized_singular_values(
    rows: usize,
    cols: usize,
    matrix: &[f64],
    factor: &SvdFactor,
) -> Result<(f64, Vec<f64>), LinalgError> {
    let matrix_scale = matrix
        .iter()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max);
    let k = factor.singular_values.len();
    if matrix_scale == 0.0 {
        return Ok((0.0, vec![0.0; k]));
    }
    let singular_values = factor
        .singular_values
        .iter()
        .enumerate()
        .map(|(inner, value)| {
            let normalized = *value / matrix_scale;
            if !value.is_subnormal() && normalized != 0.0 {
                return Ok(normalized);
            }
            let column = (0..rows)
                .map(|row| {
                    compensated_sum(
                        (0..cols).map(|col| {
                            (matrix[row * cols + col] / matrix_scale)
                                * factor.vt[inner * cols + col]
                        }),
                        "normalized singular projection",
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            norm(column.into_iter(), "normalized singular value")
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((matrix_scale, singular_values))
}

fn validate(rows: usize, cols: usize, matrix: &[f64]) -> Result<(), LinalgError> {
    if rows == 0 || cols == 0 {
        return Err(LinalgError::Shape {
            detail: "SVD requires a nonempty rank-2 matrix".into(),
        });
    }
    let elements = checked_product(&[rows, cols], MAX_ELEMENTS, "SVD input element count")?;
    if matrix.len() != elements {
        return Err(LinalgError::Shape {
            detail: format!(
                "expected {rows}x{cols} row-major data, got {} elements",
                matrix.len()
            ),
        });
    }
    if let Some((index, _)) = matrix
        .iter()
        .enumerate()
        .find(|(_, value)| !value.is_finite())
    {
        return Err(LinalgError::NonFinite {
            what: format!("SVD matrix element {index}"),
        });
    }
    let k = rows.min(cols);
    let output = rows
        .checked_mul(k)
        .and_then(|value| value.checked_add(k))
        .and_then(|value| value.checked_add(k.checked_mul(cols)?))
        .ok_or_else(|| resource("SVD output element count overflows usize"))?;
    if output > MAX_ELEMENTS {
        return Err(resource(format!(
            "SVD output element count {output} exceeds the {MAX_ELEMENTS} limit"
        )));
    }
    checked_product(
        &[rows.max(cols), k, k, MAX_SWEEPS, 8],
        MAX_WORK,
        "SVD worst-case work",
    )?;
    Ok(())
}

fn transpose(rows: usize, cols: usize, matrix: &[f64]) -> Vec<f64> {
    let mut output = vec![0.0; matrix.len()];
    for row in 0..rows {
        for col in 0..cols {
            output[col * rows + row] = matrix[row * cols + col];
        }
    }
    output
}

fn zero_factor(rows: usize, cols: usize) -> SvdFactor {
    let mut u = vec![0.0; rows * cols];
    let mut vt = vec![0.0; cols * cols];
    for index in 0..cols {
        u[index * cols + index] = 1.0;
        vt[index * cols + index] = 1.0;
    }
    SvdFactor {
        rows,
        cols,
        u,
        singular_values: vec![0.0; cols],
        vt,
    }
}

fn column_dot(
    matrix: &[f64],
    rows: usize,
    cols: usize,
    left: usize,
    right: usize,
) -> Result<f64, LinalgError> {
    checked_sum(
        (0..rows).map(|row| matrix[row * cols + left] * matrix[row * cols + right]),
        "SVD column inner product",
    )
}

fn rotate_columns(
    matrix: &mut [f64],
    rows: usize,
    cols: usize,
    left: usize,
    right: usize,
    cosine: f64,
    sine: f64,
    what: &str,
) -> Result<(), LinalgError> {
    for row in 0..rows {
        let first = matrix[row * cols + left];
        let second = matrix[row * cols + right];
        matrix[row * cols + left] = finite(cosine * first - sine * second, what)?;
        matrix[row * cols + right] = finite(sine * first + cosine * second, what)?;
    }
    Ok(())
}

fn correlation(
    matrix: &[f64],
    rows: usize,
    cols: usize,
    left: usize,
    right: usize,
) -> Result<(f64, f64, f64, f64), LinalgError> {
    let alpha = column_dot(matrix, rows, cols, left, left)?;
    let beta = column_dot(matrix, rows, cols, right, right)?;
    let gamma = column_dot(matrix, rows, cols, left, right)?;
    let denominator = finite(alpha.sqrt() * beta.sqrt(), "SVD correlation norm")?;
    let relative = if denominator == 0.0 {
        0.0
    } else {
        finite(gamma.abs() / denominator, "SVD relative correlation")?
    };
    Ok((alpha, beta, gamma, relative))
}

fn orthogonal_completion(
    u: &mut [f64],
    rows: usize,
    cols: usize,
    column: usize,
) -> Result<(), LinalgError> {
    let mut best = Vec::new();
    let mut best_norm = -1.0_f64;
    for basis in 0..=column {
        let mut candidate = vec![0.0; rows];
        candidate[basis] = 1.0;
        for previous in 0..column {
            let projection = checked_sum(
                (0..rows).map(|row| candidate[row] * u[row * cols + previous]),
                "SVD completion projection",
            )?;
            for row in 0..rows {
                candidate[row] = finite(
                    candidate[row] - projection * u[row * cols + previous],
                    "SVD completion update",
                )?;
            }
        }
        let candidate_norm = norm(candidate.iter().copied(), "SVD completion norm")?;
        if candidate_norm > best_norm {
            best = candidate;
            best_norm = candidate_norm;
        }
    }
    if best_norm <= 64.0 * f64::EPSILON {
        return Err(LinalgError::IllConditioned {
            condition: f64::INFINITY,
            residual: f64::INFINITY,
            detail: "SVD could not complete an orthonormal singular-vector basis".into(),
        });
    }
    for row in 0..rows {
        u[row * cols + column] = finite(best[row] / best_norm, "SVD completed singular vector")?;
    }
    Ok(())
}

fn normalize_signs(factor: &mut SvdFactor) {
    let k = factor.singular_values.len();
    for column in 0..k {
        let pivot = (0..factor.rows)
            .max_by(|left, right| {
                factor.u[*left * k + column]
                    .abs()
                    .total_cmp(&factor.u[*right * k + column].abs())
            })
            .expect("SVD rows are nonempty");
        if factor.u[pivot * k + column].is_sign_negative() {
            for row in 0..factor.rows {
                factor.u[row * k + column] = -factor.u[row * k + column];
            }
            for col in 0..factor.cols {
                factor.vt[column * factor.cols + col] = -factor.vt[column * factor.cols + col];
            }
        }
    }
}

fn tall_svd(rows: usize, cols: usize, matrix: &[f64]) -> Result<SvdFactor, LinalgError> {
    debug_assert!(rows >= cols && cols > 0);
    let scale = matrix
        .iter()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max);
    if scale == 0.0 {
        return Ok(zero_factor(rows, cols));
    }
    let mut work = matrix.iter().map(|value| value / scale).collect::<Vec<_>>();
    let mut vectors = vec![0.0; cols * cols];
    for index in 0..cols {
        vectors[index * cols + index] = 1.0;
    }
    let tolerance = 64.0 * f64::EPSILON * rows.max(cols) as f64;
    let mut converged = cols < 2;
    let mut residual = 0.0_f64;
    for _ in 0..MAX_SWEEPS {
        residual = 0.0;
        for left in 0..cols {
            for right in left + 1..cols {
                let (alpha, beta, gamma, relative) = correlation(&work, rows, cols, left, right)?;
                residual = residual.max(relative);
                if relative <= tolerance || gamma == 0.0 {
                    continue;
                }
                let zeta = finite((beta - alpha) / (2.0 * gamma), "SVD Jacobi ratio")?;
                let tangent = if zeta == 0.0 {
                    1.0
                } else {
                    zeta.signum() / finite(zeta.abs() + zeta.hypot(1.0), "SVD Jacobi denominator")?
                };
                let cosine = finite(1.0 / tangent.hypot(1.0), "SVD Jacobi cosine")?;
                let sine = finite(tangent * cosine, "SVD Jacobi sine")?;
                rotate_columns(
                    &mut work,
                    rows,
                    cols,
                    left,
                    right,
                    cosine,
                    sine,
                    "SVD Jacobi matrix update",
                )?;
                rotate_columns(
                    &mut vectors,
                    cols,
                    cols,
                    left,
                    right,
                    cosine,
                    sine,
                    "SVD Jacobi vector update",
                )?;
            }
        }
        if residual <= tolerance {
            converged = true;
            break;
        }
    }
    if !converged {
        return Err(LinalgError::IllConditioned {
            condition: f64::NAN,
            residual,
            detail: format!("SVD did not converge within {MAX_SWEEPS} sweeps"),
        });
    }
    let norms = (0..cols)
        .map(|column| {
            norm(
                (0..rows).map(|row| work[row * cols + column]),
                "SVD singular value",
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut order = (0..cols).collect::<Vec<_>>();
    order.sort_by(|left, right| norms[*right].total_cmp(&norms[*left]));
    let largest = norms.iter().copied().fold(0.0_f64, f64::max);
    let null_threshold = largest * rows.max(cols) as f64 * f64::EPSILON;
    let singular_values = order
        .iter()
        .map(|index| finite(norms[*index] * scale, "SVD singular-value output"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut u = vec![0.0; rows * cols];
    for (output, source) in order.iter().copied().enumerate() {
        if norms[source] > null_threshold {
            for row in 0..rows {
                u[row * cols + output] = finite(
                    work[row * cols + source] / norms[source],
                    "SVD left singular vector",
                )?;
            }
        } else {
            orthogonal_completion(&mut u, rows, cols, output)?;
        }
    }
    let mut vt = vec![0.0; cols * cols];
    for (output, source) in order.iter().copied().enumerate() {
        for col in 0..cols {
            vt[output * cols + col] = vectors[col * cols + source];
        }
    }
    let mut factor = SvdFactor {
        rows,
        cols,
        u,
        singular_values,
        vt,
    };
    normalize_signs(&mut factor);
    Ok(factor)
}

fn self_check(matrix: &[f64], factor: &SvdFactor) -> Result<(), LinalgError> {
    let k = factor.singular_values.len();
    let scale = matrix
        .iter()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max)
        .max(f64::MIN_POSITIVE);
    let mut residual = 0.0_f64;
    for row in 0..factor.rows {
        for col in 0..factor.cols {
            let actual = checked_sum(
                (0..k).map(|inner| {
                    factor.u[row * k + inner]
                        * factor.singular_values[inner]
                        * factor.vt[inner * factor.cols + col]
                }),
                "SVD reconstruction product",
            )?;
            residual = residual.max(finite(
                (actual - matrix[row * factor.cols + col]).abs() / scale,
                "SVD reconstruction residual",
            )?);
        }
    }
    for left in 0..k {
        for right in 0..k {
            let u_product = checked_sum(
                (0..factor.rows).map(|row| factor.u[row * k + left] * factor.u[row * k + right]),
                "SVD U orthogonality product",
            )?;
            let v_product = checked_sum(
                (0..factor.cols).map(|col| {
                    factor.vt[left * factor.cols + col] * factor.vt[right * factor.cols + col]
                }),
                "SVD V orthogonality product",
            )?;
            let expected = f64::from(left == right);
            residual = residual.max((u_product - expected).abs());
            residual = residual.max((v_product - expected).abs());
        }
    }
    let tolerance = 4096.0 * f64::EPSILON * factor.rows.max(factor.cols) as f64;
    if residual > tolerance {
        let smallest = factor.singular_values.last().copied().unwrap_or(0.0);
        let condition = if smallest == 0.0 {
            f64::INFINITY
        } else {
            factor.singular_values[0] / smallest
        };
        return Err(LinalgError::IllConditioned {
            condition,
            residual,
            detail: "SVD reconstruction or orthogonality self-check failed".into(),
        });
    }
    Ok(())
}

pub fn svd(rows: usize, cols: usize, matrix: &[f64]) -> Result<SvdFactor, LinalgError> {
    validate(rows, cols, matrix)?;
    let mut factor = if rows >= cols {
        tall_svd(rows, cols, matrix)?
    } else {
        let transposed = transpose(rows, cols, matrix);
        let transposed_factor = tall_svd(cols, rows, &transposed)?;
        let k = rows;
        let mut u = vec![0.0; rows * k];
        for row in 0..rows {
            for col in 0..k {
                u[row * k + col] = transposed_factor.vt[col * rows + row];
            }
        }
        let mut vt = vec![0.0; k * cols];
        for row in 0..k {
            for col in 0..cols {
                vt[row * cols + col] = transposed_factor.u[col * k + row];
            }
        }
        SvdFactor {
            rows,
            cols,
            u,
            singular_values: transposed_factor.singular_values,
            vt,
        }
    };
    normalize_signs(&mut factor);
    self_check(matrix, &factor)?;
    Ok(factor)
}

pub fn rank(rows: usize, cols: usize, matrix: &[f64]) -> Result<usize, LinalgError> {
    let factor = svd(rows, cols, matrix)?;
    let (_, singular_values) = normalized_singular_values(rows, cols, matrix, &factor)?;
    let threshold = singular_threshold(rows, cols, &singular_values);
    Ok(singular_values
        .iter()
        .filter(|value| **value > threshold)
        .count())
}

fn singular_threshold(rows: usize, cols: usize, singular_values: &[f64]) -> f64 {
    singular_values[0] * (rows.max(cols) as f64 * f64::EPSILON)
}

fn validate_derived_work(rows: usize, cols: usize, operation: &str) -> Result<(), LinalgError> {
    let k = rows.min(cols);
    checked_product(
        &[rows.max(cols), k, k, MAX_SWEEPS, 16],
        MAX_WORK,
        &format!("{operation} worst-case work"),
    )?;
    Ok(())
}

pub fn pseudoinverse(rows: usize, cols: usize, matrix: &[f64]) -> Result<Vec<f64>, LinalgError> {
    validate_derived_work(rows, cols, "pseudoinverse")?;
    let factor = svd(rows, cols, matrix)?;
    let (matrix_scale, singular_values) = normalized_singular_values(rows, cols, matrix, &factor)?;
    let threshold = singular_threshold(rows, cols, &singular_values);
    let k = factor.singular_values.len();
    let mut output = vec![0.0; cols * rows];
    for row in 0..cols {
        for col in 0..rows {
            let normalized = compensated_sum(
                (0..k).map(|inner| {
                    if singular_values[inner] <= threshold {
                        0.0
                    } else {
                        factor.vt[inner * cols + row] * factor.u[col * k + inner]
                            / singular_values[inner]
                    }
                }),
                "pseudoinverse normalized product",
            )?;
            output[row * rows + col] =
                scaled_ratio(normalized, 1.0, 1.0, matrix_scale, "pseudoinverse product")?;
        }
    }
    Ok(output)
}

pub fn condition_number(rows: usize, cols: usize, matrix: &[f64]) -> Result<f64, LinalgError> {
    validate_derived_work(rows, cols, "condition number")?;
    let factor = svd(rows, cols, matrix)?;
    let (_, singular_values) = normalized_singular_values(rows, cols, matrix, &factor)?;
    let threshold = singular_threshold(rows, cols, &singular_values);
    let (Some(&largest), Some(&smallest)) = (singular_values.first(), singular_values.last())
    else {
        return Err(LinalgError::Shape {
            detail: "SVD requires a nonempty rank-2 matrix".into(),
        });
    };
    if largest == 0.0 || smallest <= threshold {
        return Ok(f64::INFINITY);
    }
    Ok(largest / smallest)
}

pub fn least_squares(
    rows: usize,
    cols: usize,
    matrix: &[f64],
    rhs: &[f64],
) -> Result<LeastSquaresResult, LinalgError> {
    validate_derived_work(rows, cols, "least squares")?;
    if rhs.len() != rows {
        return Err(LinalgError::Shape {
            detail: format!("least-squares right-hand side must contain {rows} values"),
        });
    }
    if let Some((index, _)) = rhs.iter().enumerate().find(|(_, value)| !value.is_finite()) {
        return Err(LinalgError::NonFinite {
            what: format!("least-squares right-hand-side element {index}"),
        });
    }
    let factor = svd(rows, cols, matrix)?;
    let (matrix_scale, normalized_singular_values) =
        normalized_singular_values(rows, cols, matrix, &factor)?;
    let threshold = singular_threshold(rows, cols, &normalized_singular_values);
    let k = factor.singular_values.len();
    let rhs_scale = rhs.iter().map(|value| value.abs()).fold(0.0_f64, f64::max);
    let coefficients = (0..k)
        .map(|inner| {
            if normalized_singular_values[inner] <= threshold || rhs_scale == 0.0 {
                return Ok(0.0);
            }
            let projection = compensated_sum(
                (0..rows).map(|row| factor.u[row * k + inner] * (rhs[row] / rhs_scale)),
                "least-squares normalized projection",
            )?;
            scaled_ratio(
                projection,
                rhs_scale,
                normalized_singular_values[inner],
                matrix_scale,
                "least-squares coefficient",
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let coefficient_scale = coefficients
        .iter()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max);
    let solution = (0..cols)
        .map(|col| {
            if coefficient_scale == 0.0 {
                return Ok(0.0);
            }
            let normalized = compensated_sum(
                (0..k).map(|inner| {
                    factor.vt[inner * cols + col] * (coefficients[inner] / coefficient_scale)
                }),
                "least-squares normalized solution",
            )?;
            scaled_product(normalized, coefficient_scale, 1.0, "least-squares solution")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let solution_scale = solution
        .iter()
        .map(|value| value.abs())
        .fold(0.0_f64, f64::max);
    let prediction_scale_log = if matrix_scale == 0.0 || solution_scale == 0.0 {
        f64::NEG_INFINITY
    } else {
        matrix_scale.ln() + solution_scale.ln()
    };
    let rhs_scale_log = if rhs_scale == 0.0 {
        f64::NEG_INFINITY
    } else {
        rhs_scale.ln()
    };
    let residual_scale_log = prediction_scale_log.max(rhs_scale_log);
    let (prediction_weight, rhs_weight) = if residual_scale_log == f64::NEG_INFINITY {
        (0.0, 0.0)
    } else {
        (
            (prediction_scale_log - residual_scale_log).exp(),
            (rhs_scale_log - residual_scale_log).exp(),
        )
    };
    let normalized_residual = if residual_scale_log == f64::NEG_INFINITY {
        vec![0.0; rows]
    } else {
        (0..rows)
            .map(|row| {
                let prediction = if prediction_scale_log == f64::NEG_INFINITY {
                    0.0
                } else {
                    compensated_sum(
                        (0..cols).map(|col| {
                            (matrix[row * cols + col] / matrix_scale)
                                * (solution[col] / solution_scale)
                        }),
                        "least-squares normalized prediction",
                    )?
                };
                let expected = if rhs_scale == 0.0 {
                    0.0
                } else {
                    rhs[row] / rhs_scale
                };
                compensated_sum(
                    [prediction * prediction_weight, -expected * rhs_weight],
                    "least-squares normalized residual",
                )
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let normalized_residual_norm = norm(
        normalized_residual.iter().copied(),
        "least-squares normalized residual norm",
    )?;
    let residual_norm = if prediction_scale_log >= rhs_scale_log {
        scaled_product(
            normalized_residual_norm,
            matrix_scale,
            solution_scale,
            "least-squares residual norm",
        )?
    } else {
        scaled_product(
            normalized_residual_norm,
            rhs_scale,
            1.0,
            "least-squares residual norm",
        )?
    };
    let normalized_gradient = if matrix_scale == 0.0 || normalized_residual_norm == 0.0 {
        vec![0.0; cols]
    } else {
        (0..cols)
            .map(|col| {
                compensated_sum(
                    (0..rows).map(|row| {
                        (matrix[row * cols + col] / matrix_scale) * normalized_residual[row]
                    }),
                    "least-squares normalized normal-equation residual",
                )
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    let normalized_gradient_norm = norm(
        normalized_gradient.into_iter(),
        "least-squares normalized normal-equation norm",
    )?;
    let gradient_log = if normalized_gradient_norm == 0.0 {
        f64::NEG_INFINITY
    } else {
        matrix_scale.ln() + residual_scale_log + normalized_gradient_norm.ln()
    };
    let matrix_log = norm_log(matrix.iter().copied(), "least-squares matrix norm")?;
    let solution_log = norm_log(solution.iter().copied(), "least-squares solution norm")?;
    let rhs_log = norm_log(rhs.iter().copied(), "least-squares right-hand-side norm")?;
    let normal_residual =
        normalized_normal_residual(gradient_log, matrix_log, solution_log, rhs_log);
    let tolerance = 65_536.0 * f64::EPSILON * rows.max(cols) as f64;
    if normal_residual > tolerance {
        return Err(LinalgError::IllConditioned {
            condition: condition_number(rows, cols, matrix)?,
            residual: normal_residual,
            detail: "least-squares normal-equation self-check failed".into(),
        });
    }
    let rank = normalized_singular_values
        .iter()
        .filter(|value| **value > threshold)
        .count();
    Ok(LeastSquaresResult {
        solution,
        residual_norm,
        rank,
        singular_values: factor.singular_values,
    })
}
