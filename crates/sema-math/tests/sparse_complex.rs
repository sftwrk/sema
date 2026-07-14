//! Kernel contracts for canonical sparse CSR and dense complex linear algebra:
//! validation, sparse products/factorization/solvers, and explicit ceilings.

use sema_math::{
    complex_cholesky, complex_determinant, complex_hermitian_eigen, complex_inverse,
    complex_lu_decomposition, complex_matmul, complex_matrix_exponential, complex_matrix_logarithm,
    complex_matrix_sqrt, complex_matvec, complex_qr, complex_solve, complex_svd, Complex64,
    CsrMatrix, LinalgError, MAX_SPARSE_NNZ,
};

fn z(real: f64, imag: f64) -> Complex64 {
    Complex64::new(real, imag).unwrap()
}

fn close(actual: Complex64, expected: Complex64, tolerance: f64) {
    assert!((actual.real() - expected.real()).abs() <= tolerance);
    assert!((actual.imag() - expected.imag()).abs() <= tolerance);
}

// ---- CSR construction --------------------------------------------------------

#[test]
fn coo_triplets_canonicalize_to_sorted_csr() {
    // Deliberately unsorted triplets; canonical CSR must sort them row-major.
    let matrix = CsrMatrix::from_coo(3, 4, &[2, 0, 0, 1], &[3, 2, 0, 1], &[4.0, 2.0, 1.0, 3.0])
        .expect("valid triplets");
    assert_eq!(matrix.rows(), 3);
    assert_eq!(matrix.cols(), 4);
    assert_eq!(matrix.nnz(), 4);
    assert_eq!(matrix.indptr(), &[0, 2, 3, 4]);
    assert_eq!(matrix.indices(), &[0, 2, 1, 3]);
    assert_eq!(matrix.values(), &[1.0, 2.0, 3.0, 4.0]);
}

#[test]
fn empty_pattern_is_a_valid_zero_matrix() {
    let matrix = CsrMatrix::from_coo(2, 3, &[], &[], &[]).expect("zero matrix");
    assert_eq!(matrix.nnz(), 0);
    assert_eq!(matrix.indptr(), &[0, 0, 0]);
    assert_eq!(matrix.matvec(&[1.0, 2.0, 3.0]).unwrap(), vec![0.0, 0.0]);
}

#[test]
fn construction_rejects_malformed_triplets_with_typed_errors() {
    // Duplicate coordinate: rejected, never summed.
    assert!(matches!(
        CsrMatrix::from_coo(2, 2, &[0, 0], &[1, 1], &[1.0, 2.0]),
        Err(LinalgError::Shape { detail }) if detail.contains("duplicate sparse coordinate (0, 1)")
    ));
    // Out-of-bounds indices name the offending triplet.
    assert!(matches!(
        CsrMatrix::from_coo(2, 2, &[0, 2], &[0, 0], &[1.0, 2.0]),
        Err(LinalgError::Shape { detail }) if detail.contains("triplet 1 at (2, 0)")
    ));
    assert!(matches!(
        CsrMatrix::from_coo(2, 2, &[0], &[5], &[1.0]),
        Err(LinalgError::Shape { detail }) if detail.contains("(0, 5)")
    ));
    // Mismatched triplet array lengths.
    assert!(matches!(
        CsrMatrix::from_coo(2, 2, &[0, 1], &[0], &[1.0, 2.0]),
        Err(LinalgError::Shape { detail }) if detail.contains("must agree")
    ));
    // Empty shapes are refused (matching the dense kernels).
    assert!(matches!(
        CsrMatrix::from_coo(0, 2, &[], &[], &[]),
        Err(LinalgError::Shape { .. })
    ));
    // Non-finite values are typed, never stored.
    assert!(matches!(
        CsrMatrix::from_coo(1, 1, &[0], &[0], &[f64::NAN]),
        Err(LinalgError::NonFinite { what }) if what.contains("sparse value 0")
    ));
}

#[test]
fn construction_ceilings_are_exact_and_preflighted() {
    // Dimension ceiling.
    assert!(matches!(
        CsrMatrix::from_coo(1_000_001, 1, &[], &[], &[]),
        Err(LinalgError::Resource { detail }) if detail.contains("1000000-dimension limit")
    ));
    // A shape at the ceiling with a huge implied dense size is fine: sparse
    // admission is by nnz, not rows * cols.
    let wide = CsrMatrix::from_coo(1_000_000, 1_000_000, &[999_999], &[999_999], &[1.0]).unwrap();
    assert_eq!(wide.nnz(), 1);
    // nnz ceiling fails fast before any O(nnz log nnz) canonicalization.
    let over = MAX_SPARSE_NNZ + 1;
    assert!(matches!(
        CsrMatrix::from_coo(1_000_000, 1_000_000, &vec![0; over], &vec![0; over], &vec![1.0; over]),
        Err(LinalgError::Resource { detail }) if detail.contains("1000000-entry limit")
    ));
}

// ---- sparse products ---------------------------------------------------------

#[test]
fn sparse_matvec_matches_dense_reference_and_checks_operands() {
    let matrix =
        CsrMatrix::from_coo(3, 3, &[0, 0, 1, 2], &[0, 2, 1, 0], &[2.0, -1.0, 3.0, 0.5]).unwrap();
    assert_eq!(
        matrix.matvec(&[1.0, 2.0, 4.0]).unwrap(),
        vec![2.0 - 4.0, 6.0, 0.5]
    );
    assert!(matches!(
        matrix.matvec(&[1.0, 2.0]),
        Err(LinalgError::Shape { detail }) if detail.contains("length-3")
    ));
    assert!(matches!(
        matrix.matvec(&[1.0, f64::INFINITY, 0.0]),
        Err(LinalgError::NonFinite { what }) if what.contains("matvec vector element 1")
    ));
    // Accumulation overflow is a typed NonFinite, not a silent inf.
    let big = CsrMatrix::from_coo(1, 2, &[0, 0], &[0, 1], &[1e308, 1e308]).unwrap();
    assert!(matches!(
        big.matvec(&[2.0, 0.0]),
        Err(LinalgError::NonFinite { .. })
    ));
}

#[test]
fn sparse_matmul_dense_matches_reference_and_bounds_work() {
    let matrix = CsrMatrix::from_coo(2, 3, &[0, 0, 1], &[0, 2, 1], &[1.0, 2.0, 3.0]).unwrap();
    // [[1, 0, 2], [0, 3, 0]] @ [[1, 2], [3, 4], [5, 6]] = [[11, 14], [9, 12]]
    let product = matrix
        .matmul_dense(3, 2, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
        .unwrap();
    assert_eq!(product, vec![11.0, 14.0, 9.0, 12.0]);
    assert!(matches!(
        matrix.matmul_dense(2, 2, &[1.0, 2.0, 3.0, 4.0]),
        Err(LinalgError::Shape { detail }) if detail.contains("(2x3) @ (2x2)")
    ));
    // Result-size ceiling: 2 x 1_000_000 result exceeds the element limit.
    let tall = CsrMatrix::from_coo(2, 1, &[0, 1], &[0, 0], &[1.0, 1.0]).unwrap();
    assert!(matches!(
        tall.matmul_dense(1, 1_000_000, &vec![1.0; 1_000_000]),
        Err(LinalgError::Resource { detail }) if detail.contains("result element count")
    ));
    // Work ceiling: nnz * b_cols = 20_000 * 5_000 = 1e8 > 1e7.
    let mut rows = Vec::with_capacity(20_000);
    let mut cols = Vec::with_capacity(20_000);
    for index in 0..20_000usize {
        rows.push(index / 200);
        cols.push(index % 200);
    }
    let dense_ish = CsrMatrix::from_coo(100, 200, &rows, &cols, &vec![1.0; 20_000]).unwrap();
    assert!(matches!(
        dense_ish.matmul_dense(200, 5_000, &vec![0.0; 1_000_000]),
        Err(LinalgError::Resource { detail }) if detail.contains("sparse matmul work")
    ));
}

#[test]
fn sparse_sparse_products_preserve_csr_and_drop_cancellation_zeros() {
    let a = CsrMatrix::from_coo(2, 3, &[0, 0, 1], &[0, 2, 1], &[1.0, 2.0, 3.0]).unwrap();
    let b = CsrMatrix::from_coo(3, 2, &[0, 1, 2], &[0, 1, 0], &[4.0, 5.0, -2.0]).unwrap();
    let product = a.matmul_sparse(&b).unwrap();
    assert_eq!(product.indptr(), &[0, 0, 1]);
    assert_eq!(product.indices(), &[1]);
    assert_eq!(product.values(), &[15.0]);
    assert_eq!(product.to_dense().unwrap(), vec![0.0, 0.0, 0.0, 15.0]);
}

// ---- sparse factorization and solves ----------------------------------------

#[test]
fn pivoted_sparse_lu_solves_without_densification() {
    let matrix = CsrMatrix::from_coo(
        3,
        3,
        &[0, 0, 1, 1, 2, 2],
        &[1, 2, 0, 1, 0, 2],
        &[2.0, 1.0, 1.0, 1.0, 2.0, 1.0],
    )
    .unwrap();
    let factor = matrix.lu_factor().unwrap();
    assert_eq!(factor.permutation(), &[2, 0, 1]);
    assert_eq!(matrix.solve(&[7.0, 3.0, 5.0]).unwrap(), vec![1.0, 2.0, 3.0]);
    assert_eq!(factor.lower().nnz(), 5);
    assert_eq!(factor.upper().nnz(), 5);

    let singular = CsrMatrix::from_coo(2, 2, &[0], &[0], &[1.0]).unwrap();
    assert!(matches!(
        singular.solve(&[1.0, 1.0]),
        Err(LinalgError::Singular { .. })
    ));
    assert!(matches!(
        matrix.solve(&[1.0, 2.0]),
        Err(LinalgError::Shape { detail }) if detail.contains("length-3")
    ));
    let rect = CsrMatrix::from_coo(2, 3, &[0], &[0], &[1.0]).unwrap();
    assert!(matches!(
        rect.solve(&[1.0, 1.0]),
        Err(LinalgError::Shape { detail }) if detail.contains("square")
    ));
}

#[test]
fn sparse_factorization_crosses_the_removed_dense_ceiling() {
    let dimension = 129;
    let diagonal = (0..dimension).collect::<Vec<_>>();
    let matrix = CsrMatrix::from_coo(
        dimension,
        dimension,
        &diagonal,
        &diagonal,
        &vec![2.0; dimension],
    )
    .unwrap();
    let solution = matrix.solve(&vec![4.0; dimension]).unwrap();
    assert!(solution.iter().all(|value| *value == 2.0));
}

#[test]
fn sparse_transpose_least_squares_and_dominant_eigen_are_bounded() {
    let design =
        CsrMatrix::from_coo(3, 2, &[0, 1, 2, 2], &[0, 1, 0, 1], &[1.0, 1.0, 1.0, 1.0]).unwrap();
    assert_eq!(
        design.transpose().unwrap().to_dense().unwrap(),
        vec![1.0, 0.0, 1.0, 0.0, 1.0, 1.0]
    );
    let fit = design.least_squares(&[1.0, 2.0, 3.0]).unwrap();
    assert!((fit[0] - 1.0).abs() < 1e-12);
    assert!((fit[1] - 2.0).abs() < 1e-12);

    let diagonal = CsrMatrix::from_coo(2, 2, &[0, 1], &[0, 1], &[4.0, 1.0]).unwrap();
    let eigen = diagonal.dominant_eigen(100, 1e-10).unwrap();
    assert!(eigen.converged);
    assert!((eigen.value - 4.0).abs() < 1e-9);
    assert!(eigen.residual <= 1e-10);
}

// ---- complex dense kernels -----------------------------------------------------

#[test]
fn complex_matmul_and_matvec_match_hand_computed_products() {
    // [[i, 0], [0, 1]] @ [[i, 0], [0, 1]] = [[-1, 0], [0, 1]]
    let i = z(0.0, 1.0);
    let one = z(1.0, 0.0);
    let zero = z(0.0, 0.0);
    let a = vec![i, zero, zero, one];
    let product = complex_matmul(2, 2, &a, 2, 2, &a).unwrap();
    assert_eq!(product[0], z(-1.0, 0.0));
    assert_eq!(product[1], zero);
    assert_eq!(product[3], one);
    // (1+2i, 3-i) . (1, i) componentwise matvec of a 1x2 matrix.
    let row = vec![z(1.0, 2.0), z(3.0, -1.0)];
    let x = vec![one, i];
    let result = complex_matvec(1, 2, &row, &x).unwrap();
    // (1+2i)*1 + (3-i)*i = 1+2i + 3i+1 = 2+5i
    assert_eq!(result[0], z(2.0, 5.0));
    assert!(matches!(
        complex_matmul(2, 2, &a, 1, 1, &[one]),
        Err(LinalgError::Shape { detail }) if detail.contains("(2x2) @ (1x1)")
    ));
    assert!(matches!(
        complex_matvec(1, 2, &row, &[one]),
        Err(LinalgError::Shape { detail }) if detail.contains("length-2")
    ));
    // Overflowing accumulation is typed.
    let huge = vec![z(1e308, 0.0), z(1e308, 0.0)];
    assert!(matches!(
        complex_matvec(1, 2, &huge, &[z(2.0, 0.0), z(2.0, 0.0)]),
        Err(LinalgError::NonFinite { .. })
    ));
}

#[test]
fn complex_solve_solves_and_gates_singular_systems() {
    // Diagonal system: exact recovery.
    let a = vec![z(2.0, 1.0), z(0.0, 0.0), z(0.0, 0.0), z(1.0, -1.0)];
    let rhs = vec![z(2.0, 1.0), z(1.0, 1.0)];
    let solution = complex_solve(2, &a, &rhs).unwrap();
    assert_eq!(solution[0], z(1.0, 0.0));
    assert_eq!(solution[1], z(0.0, 1.0));
    // Exactly singular: typed Singular with the scale-aware threshold.
    let singular = vec![z(1.0, 1.0), z(2.0, 2.0), z(2.0, 2.0), z(4.0, 4.0)];
    assert!(matches!(
        complex_solve(2, &singular, &rhs),
        Err(LinalgError::Singular { detail }) if detail.contains("scale-aware threshold")
    ));
    // Wrong rhs length.
    assert!(matches!(
        complex_solve(2, &a, &[z(1.0, 0.0)]),
        Err(LinalgError::Shape { .. })
    ));
}

#[test]
fn complex_determinant_inverse_and_qr_are_checked() {
    let zero = Complex64::ZERO;
    let matrix = vec![z(2.0, 1.0), zero, zero, z(1.0, -1.0)];
    close(
        complex_determinant(2, &matrix).unwrap(),
        z(3.0, -1.0),
        1e-12,
    );
    let inverse = complex_inverse(2, &matrix).unwrap();
    close(inverse[0], z(0.4, -0.2), 1e-12);
    close(inverse[3], z(0.5, 0.5), 1e-12);

    let singular = vec![z(1.0, 1.0), z(2.0, 2.0), z(2.0, 2.0), z(4.0, 4.0)];
    assert_eq!(complex_determinant(2, &singular).unwrap(), Complex64::ZERO);

    let rectangular = vec![
        z(1.0, 1.0),
        z(2.0, 0.0),
        z(0.0, -1.0),
        z(1.0, 2.0),
        z(3.0, 0.5),
        z(-1.0, 1.0),
    ];
    let factor = complex_qr(3, 2, &rectangular).unwrap();
    assert_eq!((factor.rows, factor.cols), (3, 2));
    let reconstructed = complex_matmul(3, 3, &factor.q, 3, 2, &factor.r).unwrap();
    for (actual, expected) in reconstructed.into_iter().zip(rectangular) {
        close(actual, expected, 1e-10);
    }
}

#[test]
fn complex_lu_cholesky_and_hermitian_eigen_cover_nondiagonal_and_repeated_spectra() {
    let matrix = vec![z(2.0, 0.0), z(1.0, 1.0), z(1.0, -1.0), z(3.0, 0.0)];
    let factor = complex_lu_decomposition(2, &matrix).unwrap();
    assert_eq!(factor.permutation.len(), 2);
    let eigen = complex_hermitian_eigen(2, &matrix).unwrap();
    assert!((eigen.values[0] - 1.0).abs() < 1e-10);
    assert!((eigen.values[1] - 4.0).abs() < 1e-10);

    let repeated = vec![
        z(2.0, 0.0),
        z(0.0, 0.0),
        z(0.0, 0.0),
        z(0.0, 0.0),
        z(2.0, 0.0),
        z(0.0, 0.0),
        z(0.0, 0.0),
        z(0.0, 0.0),
        z(2.0, 0.0),
    ];
    let repeated_eigen = complex_hermitian_eigen(3, &repeated).unwrap();
    assert_eq!(repeated_eigen.values, vec![2.0; 3]);
    assert_eq!(repeated_eigen.vectors.len(), 9);

    let positive = vec![z(4.0, 0.0), z(2.0, -2.0), z(2.0, 2.0), z(11.0, 0.0)];
    let lower = complex_cholesky(2, &positive).unwrap();
    close(lower[0], z(2.0, 0.0), 1e-12);
    close(lower[2], z(1.0, 1.0), 1e-12);
    close(lower[3], z(3.0, 0.0), 1e-12);
}

#[test]
fn rank_deficient_rectangular_complex_svd_completes_zero_singular_lane() {
    let first = [z(1.0, 1.0), z(2.0, -1.0), z(-1.0, 0.5)];
    let matrix = vec![
        first[0],
        z(2.0, 2.0),
        first[1],
        z(4.0, -2.0),
        first[2],
        z(-2.0, 1.0),
    ];
    let factor = complex_svd(3, 2, &matrix).unwrap();
    assert_eq!((factor.rows, factor.cols, factor.rank), (3, 2, 2));
    assert!(factor.singular_values[0] > 0.0);
    assert!(factor.singular_values[1] < 1e-10);
    let mut scaled_u = factor.u.clone();
    for row in 0..factor.rows {
        for column in 0..factor.rank {
            scaled_u[row * factor.rank + column] = scaled_u[row * factor.rank + column]
                .checked_mul(z(factor.singular_values[column], 0.0))
                .unwrap();
        }
    }
    let reconstructed = complex_matmul(
        factor.rows,
        factor.rank,
        &scaled_u,
        factor.rank,
        factor.cols,
        &factor.vh,
    )
    .unwrap();
    for (actual, expected) in reconstructed.into_iter().zip(matrix) {
        close(actual, expected, 1e-9);
    }
}

#[test]
fn principal_complex_matrix_functions_round_trip_diagonal_inputs() {
    let zero = Complex64::ZERO;
    let matrix = vec![z(0.0, 1.0), zero, zero, z(2.0_f64.ln(), 0.0)];
    let exponential = complex_matrix_exponential(2, &matrix).unwrap();
    close(exponential[0], z(1.0_f64.cos(), 1.0_f64.sin()), 1e-11);
    close(exponential[3], z(2.0, 0.0), 1e-11);

    let positive = vec![z(4.0, 0.0), zero, zero, z(9.0, 0.0)];
    let square_root = complex_matrix_sqrt(2, &positive).unwrap();
    close(square_root[0], z(2.0, 0.0), 1e-11);
    close(square_root[3], z(3.0, 0.0), 1e-11);

    let logarithm = complex_matrix_logarithm(2, &positive).unwrap();
    let round_trip = complex_matrix_exponential(2, &logarithm).unwrap();
    for (actual, expected) in round_trip.into_iter().zip(positive) {
        close(actual, expected, 1e-9);
    }
    close(
        complex_matrix_logarithm(1, &[z(-1.0, 0.0)]).unwrap()[0],
        z(0.0, std::f64::consts::PI),
        1e-12,
    );
}

#[test]
fn complex_work_ceilings_are_preflighted() {
    let zero = Complex64::ZERO;
    // Solve: n^3 * 3 * 4 flops; n = 100 -> 1.2e7 > 1e7.
    let matrix = vec![zero; 100 * 100];
    let rhs = vec![zero; 100];
    assert!(matches!(
        complex_solve(100, &matrix, &rhs),
        Err(LinalgError::Resource { detail }) if detail.contains("complex LU work")
    ));
    // Matmul: 150^3 * 4 = 1.35e7 > 1e7.
    let square = vec![zero; 150 * 150];
    assert!(matches!(
        complex_matmul(150, 150, &square, 150, 150, &square),
        Err(LinalgError::Resource { detail }) if detail.contains("complex matmul work")
    ));
    // Deterministic: two identical bounded solves agree bit-for-bit.
    let a = vec![z(3.0, 1.0), z(1.0, 0.0), z(0.0, 2.0), z(4.0, -1.0)];
    let b = vec![z(1.0, 1.0), z(2.0, -1.0)];
    let first = complex_solve(2, &a, &b).unwrap();
    let second = complex_solve(2, &a, &b).unwrap();
    assert_eq!(first, second);
}
