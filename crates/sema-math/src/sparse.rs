//! Bounded sparse linear algebra over canonical compressed sparse row (CSR)
//! storage. Construction, sparse products, pivoted sparse LU, solves, normal-
//! equation least squares, and dominant-eigen iteration all enforce explicit
//! shape, fill, work, finiteness, and residual gates. No sparse operation
//! silently densifies.

use crate::LinalgError;
use std::collections::BTreeMap;

/// Maximum rows or columns of a sparse matrix.
pub const MAX_SPARSE_DIMENSION: usize = 1_000_000;
/// Maximum stored (structurally nonzero) entries.
pub const MAX_SPARSE_NNZ: usize = 1_000_000;
/// Maximum checked multiply-add work for one sparse product.
pub const MAX_SPARSE_WORK: usize = 10_000_000;
/// Maximum dense elements a sparse product may materialize.
pub const MAX_SPARSE_RESULT_ELEMENTS: usize = 1_000_000;
/// Maximum combined structural entries admitted while building sparse LU.
pub const MAX_SPARSE_FACTOR_NNZ: usize = 2_000_000;
/// Maximum iterations for bounded sparse iterative kernels.
pub const MAX_SPARSE_ITERATIONS: usize = 10_000;
const SPARSE_RESIDUAL_TOLERANCE: f64 = 1e-9;

/// A validated, canonical (row-major sorted, duplicate-free) CSR matrix.
#[derive(Clone, Debug, PartialEq)]
pub struct CsrMatrix {
    rows: usize,
    cols: usize,
    indptr: Vec<usize>,
    indices: Vec<usize>,
    values: Vec<f64>,
}

/// Pivoted sparse LU factorization satisfying `P A = L U`.
#[derive(Clone, Debug, PartialEq)]
pub struct SparseLuFactor {
    lower: CsrMatrix,
    upper: CsrMatrix,
    permutation: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SparseEigen {
    pub value: f64,
    pub vector: Vec<f64>,
    pub residual: f64,
    pub iterations: usize,
    pub converged: bool,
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

fn checked_sparse_work(
    current: usize,
    additional: usize,
    operation: &str,
) -> Result<usize, LinalgError> {
    let work = current
        .checked_add(additional)
        .ok_or_else(|| resource(format!("{operation} work overflowed")))?;
    if work > MAX_SPARSE_WORK {
        return Err(resource(format!(
            "{operation} work {work} exceeds {MAX_SPARSE_WORK}"
        )));
    }
    Ok(work)
}

fn finite(value: f64, what: &str) -> Result<f64, LinalgError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(non_finite(what.to_string()))
    }
}

impl CsrMatrix {
    /// Build a canonical CSR matrix from COO triplets.
    ///
    /// Validation order is deliberate and fail-fast: shape ceilings, triplet
    /// length agreement, the nnz ceiling, per-entry index bounds and value
    /// finiteness, then canonical sorting with duplicate rejection. No
    /// allocation proportional to `nnz log nnz` happens before the ceilings
    /// pass.
    pub fn from_coo(
        rows: usize,
        cols: usize,
        row_indices: &[usize],
        col_indices: &[usize],
        values: &[f64],
    ) -> Result<Self, LinalgError> {
        if rows == 0 || cols == 0 {
            return Err(shape("sparse matrices require a nonempty shape"));
        }
        if rows > MAX_SPARSE_DIMENSION || cols > MAX_SPARSE_DIMENSION {
            return Err(resource(format!(
                "sparse dimensions {rows}x{cols} exceed the {MAX_SPARSE_DIMENSION}-dimension limit"
            )));
        }
        if row_indices.len() != values.len() || col_indices.len() != values.len() {
            return Err(shape(format!(
                "COO triplet arrays must agree: {} row indices, {} column indices, {} values",
                row_indices.len(),
                col_indices.len(),
                values.len()
            )));
        }
        let nnz = values.len();
        if nnz > MAX_SPARSE_NNZ {
            return Err(resource(format!(
                "sparse entry count {nnz} exceeds the {MAX_SPARSE_NNZ}-entry limit"
            )));
        }
        for (position, (&row, &col)) in row_indices.iter().zip(col_indices).enumerate() {
            if row >= rows || col >= cols {
                return Err(shape(format!(
                    "triplet {position} at ({row}, {col}) is outside the {rows}x{cols} shape"
                )));
            }
        }
        if let Some((position, _)) = values
            .iter()
            .enumerate()
            .find(|(_, value)| !value.is_finite())
        {
            return Err(non_finite(format!("sparse value {position}")));
        }
        let mut order: Vec<usize> = (0..nnz).collect();
        order.sort_by_key(|&position| (row_indices[position], col_indices[position]));
        for pair in order.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if row_indices[a] == row_indices[b] && col_indices[a] == col_indices[b] {
                return Err(shape(format!(
                    "duplicate sparse coordinate ({}, {}); duplicates are rejected, never summed",
                    row_indices[a], col_indices[a]
                )));
            }
        }
        let mut indptr = vec![0usize; rows + 1];
        for &row in row_indices {
            indptr[row + 1] += 1;
        }
        for row in 0..rows {
            indptr[row + 1] += indptr[row];
        }
        let mut indices = Vec::with_capacity(nnz);
        let mut sorted_values = Vec::with_capacity(nnz);
        for &position in &order {
            indices.push(col_indices[position]);
            sorted_values.push(values[position]);
        }
        Ok(Self {
            rows,
            cols,
            indptr,
            indices,
            values: sorted_values,
        })
    }

    /// Import already canonical CSR storage without converting through COO or
    /// copying its arrays. This validates the same shape/finite/storage bounds.
    pub fn from_csr(
        rows: usize,
        cols: usize,
        indptr: Vec<usize>,
        indices: Vec<usize>,
        values: Vec<f64>,
    ) -> Result<Self, LinalgError> {
        if rows == 0 || cols == 0 {
            return Err(shape("sparse matrices require a nonempty shape"));
        }
        if rows > MAX_SPARSE_DIMENSION
            || cols > MAX_SPARSE_DIMENSION
            || values.len() > MAX_SPARSE_NNZ
        {
            return Err(resource(
                "CSR shape or entry count exceeds the sparse limit",
            ));
        }
        if indptr.len() != rows + 1
            || indptr.first() != Some(&0)
            || indptr.last() != Some(&values.len())
            || indices.len() != values.len()
            || indptr.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err(shape(
                "invalid CSR row pointers or mismatched storage lengths",
            ));
        }
        for row in indptr.windows(2) {
            let columns = &indices[row[0]..row[1]];
            if columns.iter().any(|column| *column >= cols)
                || columns.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err(shape(
                    "CSR column indices must be in range and strictly increasing per row",
                ));
            }
        }
        if values.iter().any(|value| !value.is_finite()) {
            return Err(non_finite("CSR values"));
        }
        Ok(Self {
            rows,
            cols,
            indptr,
            indices,
            values,
        })
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn nnz(&self) -> usize {
        self.values.len()
    }

    /// Row pointer array of length `rows + 1` (canonical CSR).
    pub fn indptr(&self) -> &[usize] {
        &self.indptr
    }

    /// Column indices, sorted and unique within each row.
    pub fn indices(&self) -> &[usize] {
        &self.indices
    }

    pub fn values(&self) -> &[f64] {
        &self.values
    }

    fn checked_dense_rhs(&self, x: &[f64], what: &str) -> Result<(), LinalgError> {
        if let Some((index, _)) = x.iter().enumerate().find(|(_, value)| !value.is_finite()) {
            return Err(non_finite(format!("{what} element {index}")));
        }
        Ok(())
    }

    /// `A x` against a dense vector with checked finite accumulation.
    pub fn matvec(&self, x: &[f64]) -> Result<Vec<f64>, LinalgError> {
        if x.len() != self.cols {
            return Err(shape(format!(
                "matvec requires a length-{} vector, got {}",
                self.cols,
                x.len()
            )));
        }
        self.checked_dense_rhs(x, "matvec vector")?;
        checked_product(&[self.nnz().max(1)], MAX_SPARSE_WORK, "sparse matvec work")?;
        let mut out = vec![0.0; self.rows];
        for row in 0..self.rows {
            let mut sum = 0.0;
            for position in self.indptr[row]..self.indptr[row + 1] {
                let product = finite(
                    self.values[position] * x[self.indices[position]],
                    "sparse matvec product",
                )?;
                sum = finite(sum + product, "sparse matvec accumulation")?;
            }
            out[row] = sum;
        }
        Ok(out)
    }

    /// `A B` against a dense row-major matrix, producing a dense row-major
    /// result. Work (`nnz * b_cols`) and result size are preflighted.
    pub fn matmul_dense(
        &self,
        b_rows: usize,
        b_cols: usize,
        b: &[f64],
    ) -> Result<Vec<f64>, LinalgError> {
        if b_rows == 0 || b_cols == 0 {
            return Err(shape("sparse matmul requires a nonempty dense operand"));
        }
        let b_elements = checked_product(
            &[b_rows, b_cols],
            MAX_SPARSE_RESULT_ELEMENTS,
            "dense operand element count",
        )?;
        if b.len() != b_elements {
            return Err(shape(format!(
                "expected {b_rows}x{b_cols} row-major data, got {} elements",
                b.len()
            )));
        }
        if self.cols != b_rows {
            return Err(shape(format!(
                "sparse matmul shape mismatch: ({}x{}) @ ({}x{})",
                self.rows, self.cols, b_rows, b_cols
            )));
        }
        self.checked_dense_rhs(b, "matmul dense operand")?;
        let elements = checked_product(
            &[self.rows, b_cols],
            MAX_SPARSE_RESULT_ELEMENTS,
            "sparse matmul result element count",
        )?;
        checked_product(
            &[self.nnz().max(1), b_cols],
            MAX_SPARSE_WORK,
            "sparse matmul work",
        )?;
        let mut out = vec![0.0; elements];
        for row in 0..self.rows {
            for position in self.indptr[row]..self.indptr[row + 1] {
                let value = self.values[position];
                let inner = self.indices[position];
                for column in 0..b_cols {
                    let product =
                        finite(value * b[inner * b_cols + column], "sparse matmul product")?;
                    out[row * b_cols + column] = finite(
                        out[row * b_cols + column] + product,
                        "sparse matmul accumulation",
                    )?;
                }
            }
        }
        Ok(out)
    }

    /// Sparse × sparse product with exact work and fill-in ceilings.
    pub fn matmul_sparse(&self, other: &CsrMatrix) -> Result<CsrMatrix, LinalgError> {
        if self.cols != other.rows {
            return Err(shape(format!(
                "sparse matmul shape mismatch: ({}x{}) @ ({}x{})",
                self.rows, self.cols, other.rows, other.cols
            )));
        }
        let mut rows = vec![BTreeMap::new(); self.rows];
        let mut work = 0_usize;
        let mut result_nnz = 0_usize;
        for (row, output) in rows.iter_mut().enumerate() {
            for left_position in self.indptr[row]..self.indptr[row + 1] {
                let inner = self.indices[left_position];
                let left = self.values[left_position];
                for right_position in other.indptr[inner]..other.indptr[inner + 1] {
                    work = checked_sparse_work(work, 1, "sparse matmul")?;
                    let column = other.indices[right_position];
                    let product =
                        finite(left * other.values[right_position], "sparse-sparse product")?;
                    let updated = finite(
                        output.get(&column).copied().unwrap_or(0.0) + product,
                        "sparse-sparse accumulation",
                    )?;
                    if updated == 0.0 {
                        output.remove(&column);
                    } else {
                        output.insert(column, updated);
                    }
                }
            }
            result_nnz = result_nnz
                .checked_add(output.len())
                .ok_or_else(|| resource("sparse matmul fill count overflowed"))?;
            if result_nnz > MAX_SPARSE_NNZ {
                return Err(resource(format!(
                    "sparse matmul fill-in exceeds {MAX_SPARSE_NNZ} entries"
                )));
            }
        }
        Self::from_rows(self.rows, other.cols, &rows)
    }

    /// Bounded dense form of this matrix (documented densification helper).
    pub fn to_dense(&self) -> Result<Vec<f64>, LinalgError> {
        let elements = checked_product(
            &[self.rows, self.cols],
            MAX_SPARSE_RESULT_ELEMENTS,
            "sparse densification element count",
        )?;
        let mut dense = vec![0.0; elements];
        for row in 0..self.rows {
            for position in self.indptr[row]..self.indptr[row + 1] {
                dense[row * self.cols + self.indices[position]] = self.values[position];
            }
        }
        Ok(dense)
    }

    pub fn transpose(&self) -> Result<CsrMatrix, LinalgError> {
        let mut row_indices = Vec::with_capacity(self.nnz());
        let mut col_indices = Vec::with_capacity(self.nnz());
        let mut values = Vec::with_capacity(self.nnz());
        for row in 0..self.rows {
            for position in self.indptr[row]..self.indptr[row + 1] {
                row_indices.push(self.indices[position]);
                col_indices.push(row);
                values.push(self.values[position]);
            }
        }
        Self::from_coo(self.cols, self.rows, &row_indices, &col_indices, &values)
    }

    /// Pivoted sparse LU satisfying `P A = L U`, with bounded fill and work.
    pub fn lu_factor(&self) -> Result<SparseLuFactor, LinalgError> {
        if self.rows != self.cols {
            return Err(shape(format!(
                "sparse LU requires a square matrix, got {}x{}",
                self.rows, self.cols
            )));
        }
        let dimension = self.rows;
        checked_product(
            &[dimension, dimension],
            MAX_SPARSE_WORK,
            "sparse LU pivot-search work",
        )?;
        let mut upper_rows = self.to_rows();
        let mut lower_rows = vec![BTreeMap::new(); dimension];
        let mut permutation = (0..dimension).collect::<Vec<_>>();
        let mut factor_nnz = self
            .nnz()
            .checked_add(dimension)
            .ok_or_else(|| resource("sparse LU fill count overflowed"))?;
        if factor_nnz > MAX_SPARSE_FACTOR_NNZ {
            return Err(resource(format!(
                "sparse LU factors exceed {MAX_SPARSE_FACTOR_NNZ} entries"
            )));
        }
        let mut work = 0_usize;
        for column in 0..dimension {
            let mut pivot_row = column;
            let mut pivot_abs = 0.0_f64;
            for (row, candidate_row) in upper_rows.iter().enumerate().skip(column) {
                work = checked_sparse_work(work, 1, "sparse LU pivot search")?;
                let candidate = candidate_row.get(&column).copied().unwrap_or(0.0).abs();
                if candidate > pivot_abs {
                    pivot_abs = candidate;
                    pivot_row = row;
                }
            }
            if pivot_abs == 0.0 {
                return Err(LinalgError::Singular {
                    detail: format!("zero pivot in sparse LU column {column}"),
                });
            }
            if pivot_row != column {
                upper_rows.swap(column, pivot_row);
                lower_rows.swap(column, pivot_row);
                permutation.swap(column, pivot_row);
            }
            lower_rows[column].insert(column, 1.0);
            let pivot = upper_rows[column][&column];
            let pivot_entries = upper_rows[column]
                .range((column + 1)..)
                .map(|(index, value)| (*index, *value))
                .collect::<Vec<_>>();
            for row in column + 1..dimension {
                let Some(entry) = upper_rows[row].remove(&column) else {
                    continue;
                };
                factor_nnz -= 1;
                let multiplier = finite(entry / pivot, "sparse LU multiplier")?;
                if multiplier != 0.0 {
                    lower_rows[row].insert(column, multiplier);
                    factor_nnz = factor_nnz
                        .checked_add(1)
                        .ok_or_else(|| resource("sparse LU fill count overflowed"))?;
                }
                for (target_column, pivot_value) in &pivot_entries {
                    work = checked_sparse_work(work, 1, "sparse LU elimination")?;
                    let previous = upper_rows[row].get(target_column).copied().unwrap_or(0.0);
                    let updated =
                        finite(previous - multiplier * pivot_value, "sparse LU elimination")?;
                    let existed = upper_rows[row].contains_key(target_column);
                    if updated == 0.0 {
                        if existed {
                            upper_rows[row].remove(target_column);
                            factor_nnz -= 1;
                        }
                    } else {
                        upper_rows[row].insert(*target_column, updated);
                        if !existed {
                            factor_nnz = factor_nnz
                                .checked_add(1)
                                .ok_or_else(|| resource("sparse LU fill count overflowed"))?;
                        }
                    }
                    if factor_nnz > MAX_SPARSE_FACTOR_NNZ {
                        return Err(resource(format!(
                            "sparse LU fill-in exceeds {MAX_SPARSE_FACTOR_NNZ} entries"
                        )));
                    }
                }
            }
        }
        Ok(SparseLuFactor {
            lower: Self::from_rows(dimension, dimension, &lower_rows)?,
            upper: Self::from_rows(dimension, dimension, &upper_rows)?,
            permutation,
        })
    }

    /// Solve without densification through the bounded sparse LU path.
    pub fn solve(&self, rhs: &[f64]) -> Result<Vec<f64>, LinalgError> {
        let factor = self.lu_factor()?;
        let solution = factor.solve(rhs)?;
        let reconstructed = self.matvec(&solution)?;
        let residual = reconstructed
            .iter()
            .zip(rhs)
            .map(|(actual, expected)| (actual - expected).abs())
            .fold(0.0_f64, f64::max);
        let scale = rhs.iter().map(|value| value.abs()).fold(1.0_f64, f64::max);
        if residual > SPARSE_RESIDUAL_TOLERANCE * scale {
            return Err(LinalgError::IllConditioned {
                condition: f64::INFINITY,
                residual,
                detail: "sparse LU solution failed the backward-residual gate".into(),
            });
        }
        Ok(solution)
    }

    /// Normal-equation least squares, remaining sparse throughout.
    pub fn least_squares(&self, rhs: &[f64]) -> Result<Vec<f64>, LinalgError> {
        if rhs.len() != self.rows {
            return Err(shape(format!(
                "sparse least squares requires a length-{} right-hand side, got {}",
                self.rows,
                rhs.len()
            )));
        }
        let transpose = self.transpose()?;
        let normal = transpose.matmul_sparse(self)?;
        let projected = transpose.matvec(rhs)?;
        normal.solve(&projected)
    }

    /// Bounded power iteration for the dominant-magnitude eigenpair.
    pub fn dominant_eigen(
        &self,
        max_iterations: usize,
        tolerance: f64,
    ) -> Result<SparseEigen, LinalgError> {
        if self.rows != self.cols {
            return Err(shape(format!(
                "sparse eigs requires a square matrix, got {}x{}",
                self.rows, self.cols
            )));
        }
        if max_iterations == 0 || max_iterations > MAX_SPARSE_ITERATIONS {
            return Err(resource(format!(
                "sparse eigs iterations must be in 1..={MAX_SPARSE_ITERATIONS}"
            )));
        }
        if !tolerance.is_finite() || tolerance <= 0.0 {
            return Err(shape("sparse eigs tolerance must be finite and positive"));
        }
        let scale = (self.cols as f64).sqrt().recip();
        let mut vector = vec![scale; self.cols];
        let mut value = 0.0;
        let mut residual = f64::INFINITY;
        for iteration in 1..=max_iterations {
            let product = self.matvec(&vector)?;
            let norm = product
                .iter()
                .map(|entry| entry * entry)
                .sum::<f64>()
                .sqrt();
            if !norm.is_finite() || norm == 0.0 {
                return Err(LinalgError::Singular {
                    detail: "sparse eigs encountered a zero or non-finite iterate".into(),
                });
            }
            for (target, source) in vector.iter_mut().zip(&product) {
                *target = *source / norm;
            }
            let transformed = self.matvec(&vector)?;
            value = vector
                .iter()
                .zip(&transformed)
                .map(|(left, right)| left * right)
                .sum();
            residual = transformed
                .iter()
                .zip(&vector)
                .map(|(actual, direction)| (actual - value * direction).abs())
                .fold(0.0_f64, f64::max);
            if residual <= tolerance {
                return Ok(SparseEigen {
                    value,
                    vector,
                    residual,
                    iterations: iteration,
                    converged: true,
                });
            }
        }
        Ok(SparseEigen {
            value,
            vector,
            residual,
            iterations: max_iterations,
            converged: false,
        })
    }

    fn to_rows(&self) -> Vec<BTreeMap<usize, f64>> {
        (0..self.rows)
            .map(|row| {
                (self.indptr[row]..self.indptr[row + 1])
                    .map(|position| (self.indices[position], self.values[position]))
                    .collect()
            })
            .collect()
    }

    fn from_rows(
        rows: usize,
        cols: usize,
        entries: &[BTreeMap<usize, f64>],
    ) -> Result<Self, LinalgError> {
        let nnz = entries.iter().map(BTreeMap::len).sum::<usize>();
        if nnz > MAX_SPARSE_NNZ {
            return Err(resource(format!(
                "sparse matrix has {nnz} entries, exceeding {MAX_SPARSE_NNZ}"
            )));
        }
        let mut row_indices = Vec::with_capacity(nnz);
        let mut col_indices = Vec::with_capacity(nnz);
        let mut values = Vec::with_capacity(nnz);
        for (row, entries) in entries.iter().enumerate() {
            for (column, value) in entries {
                if *value != 0.0 {
                    row_indices.push(row);
                    col_indices.push(*column);
                    values.push(*value);
                }
            }
        }
        Self::from_coo(rows, cols, &row_indices, &col_indices, &values)
    }
}

impl SparseLuFactor {
    pub fn lower(&self) -> &CsrMatrix {
        &self.lower
    }

    pub fn upper(&self) -> &CsrMatrix {
        &self.upper
    }

    pub fn permutation(&self) -> &[usize] {
        &self.permutation
    }

    pub fn solve(&self, rhs: &[f64]) -> Result<Vec<f64>, LinalgError> {
        let dimension = self.permutation.len();
        if rhs.len() != dimension {
            return Err(shape(format!(
                "sparse LU solve requires a length-{dimension} right-hand side, got {}",
                rhs.len()
            )));
        }
        if rhs.iter().any(|value| !value.is_finite()) {
            return Err(non_finite("sparse LU right-hand side"));
        }
        let mut work = 0_usize;
        let mut forward = vec![0.0; dimension];
        for row in 0..dimension {
            let mut value = rhs[self.permutation[row]];
            for position in self.lower.indptr[row]..self.lower.indptr[row + 1] {
                let column = self.lower.indices[position];
                if column < row {
                    work = checked_sparse_work(work, 1, "sparse LU forward substitution")?;
                    value = finite(
                        value - self.lower.values[position] * forward[column],
                        "sparse LU forward substitution",
                    )?;
                }
            }
            forward[row] = value;
        }
        let mut solution = vec![0.0; dimension];
        for row in (0..dimension).rev() {
            let mut value = forward[row];
            let mut pivot = None;
            for position in self.upper.indptr[row]..self.upper.indptr[row + 1] {
                let column = self.upper.indices[position];
                if column == row {
                    pivot = Some(self.upper.values[position]);
                } else if column > row {
                    work = checked_sparse_work(work, 1, "sparse LU back substitution")?;
                    value = finite(
                        value - self.upper.values[position] * solution[column],
                        "sparse LU back substitution",
                    )?;
                }
            }
            let pivot = pivot.ok_or_else(|| LinalgError::Singular {
                detail: format!("missing sparse LU pivot in row {row}"),
            })?;
            solution[row] = finite(value / pivot, "sparse LU back substitution")?;
        }
        Ok(solution)
    }
}
