//! Bounded sparse linear algebra over one canonical format: compressed sparse
//! row (CSR) with `f64` values.
//!
//! Public contract (mirrors the dense kernels in `linalg.rs`):
//! - Construction is from COO triplets and is fully validated: in-bounds
//!   indices, finite values, and exact preflighted ceilings on shape and nnz.
//!   Triplets are canonicalized by sorting; duplicate coordinates are a typed
//!   `Shape` error, never a silent merge.
//! - `matvec`/`matmul_dense` multiply against dense operands with checked
//!   finite accumulation and preflighted work ceilings.
//! - `solve` is a *documented bounded densification*: a square CSR matrix
//!   whose dense form stays within `MAX_SPARSE_SOLVE_DENSE_ELEMENTS` is
//!   densified and solved by the proven dense LU path (same singularity,
//!   conditioning, and residual gates). Anything larger is a typed
//!   `Resource` error; a true sparse factorization is not yet public.
//! - Sparse × sparse products, least squares, eigensolvers, and sparse LU are
//!   typed `Unsupported`/`NotImplemented` outcomes, never silent fallbacks.

use crate::LinalgError;

/// Maximum rows or columns of a sparse matrix.
pub const MAX_SPARSE_DIMENSION: usize = 1_000_000;
/// Maximum stored (structurally nonzero) entries.
pub const MAX_SPARSE_NNZ: usize = 1_000_000;
/// Maximum checked multiply-add work for one sparse product.
pub const MAX_SPARSE_WORK: usize = 10_000_000;
/// Maximum dense elements a sparse product may materialize.
pub const MAX_SPARSE_RESULT_ELEMENTS: usize = 1_000_000;
/// Densification ceiling for `solve`: `rows * cols` of the square system may
/// not exceed this (128 x 128) before the bounded dense LU path is refused.
/// This nests strictly inside the dense LU work admission (`n^3 * 2 <= 1e7`),
/// so every admitted densified system is also admitted by the dense kernel.
pub const MAX_SPARSE_SOLVE_DENSE_ELEMENTS: usize = 16_384;

/// A validated, canonical (row-major sorted, duplicate-free) CSR matrix.
#[derive(Clone, Debug, PartialEq)]
pub struct CsrMatrix {
    rows: usize,
    cols: usize,
    indptr: Vec<usize>,
    indices: Vec<usize>,
    values: Vec<f64>,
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

    /// Sparse × sparse products are outside the bounded public slice: fill-in
    /// is unbounded without structural analysis, so this is a typed refusal.
    pub fn matmul_sparse(&self, _other: &CsrMatrix) -> Result<Vec<f64>, LinalgError> {
        Err(LinalgError::Unsupported {
            what: "sparse.matmul with a sparse right operand (fill-in is unbounded; \
                   multiply against a dense vector or matrix)"
                .into(),
        })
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

    /// Solve `A x = b` for square `A` via *documented bounded densification*:
    /// systems within `MAX_SPARSE_SOLVE_DENSE_ELEMENTS` dense elements reuse
    /// the checked dense LU (same singularity/conditioning/residual gates);
    /// larger systems are a typed `Resource` refusal, never a silent fallback.
    pub fn solve(&self, rhs: &[f64]) -> Result<Vec<f64>, LinalgError> {
        if self.rows != self.cols {
            return Err(shape(format!(
                "sparse solve requires a square matrix, got {}x{}",
                self.rows, self.cols
            )));
        }
        if rhs.len() != self.rows {
            return Err(shape(format!(
                "sparse solve requires a length-{} right-hand side, got {}",
                self.rows,
                rhs.len()
            )));
        }
        let elements = checked_product(
            &[self.rows, self.cols],
            MAX_SPARSE_RESULT_ELEMENTS,
            "sparse solve element count",
        )?;
        if elements > MAX_SPARSE_SOLVE_DENSE_ELEMENTS {
            return Err(resource(format!(
                "sparse solve densifies under an explicit ceiling: {}x{} needs {elements} dense \
                 elements, above the {MAX_SPARSE_SOLVE_DENSE_ELEMENTS} densification limit \
                 (a true sparse factorization is not yet public)",
                self.rows, self.cols
            )));
        }
        let dense = self.to_dense()?;
        crate::dense_solve(self.rows, &dense, rhs)
    }
}
