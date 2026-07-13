//! Kernel-level contracts for the bounded sparse (CSR f64) and dense complex
//! linear-algebra slices: construction validation, canonical form, checked
//! products/solves, typed refusals, and exact resource ceilings.

use sema_math::{
    complex_matmul, complex_matvec, complex_solve, Complex64, CsrMatrix, LinalgError,
    MAX_SPARSE_NNZ, MAX_SPARSE_SOLVE_DENSE_ELEMENTS,
};

fn z(real: f64, imag: f64) -> Complex64 {
    Complex64::new(real, imag).unwrap()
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
fn sparse_sparse_products_are_typed_refusals() {
    let a = CsrMatrix::from_coo(2, 2, &[0, 1], &[0, 1], &[1.0, 2.0]).unwrap();
    let b = a.clone();
    assert!(matches!(
        a.matmul_sparse(&b),
        Err(LinalgError::Unsupported { what }) if what.contains("fill-in is unbounded")
    ));
}

// ---- sparse solve (documented bounded densification) --------------------------

#[test]
fn sparse_solve_reuses_the_checked_dense_path_inside_the_ceiling() {
    let matrix =
        CsrMatrix::from_coo(3, 3, &[0, 1, 2, 0], &[0, 1, 2, 1], &[2.0, 4.0, 5.0, 1.0]).unwrap();
    // [[2, 1, 0], [0, 4, 0], [0, 0, 5]] x = [4, 8, 10] -> x = [1, 2, 2]
    assert_eq!(
        matrix.solve(&[4.0, 8.0, 10.0]).unwrap(),
        vec![1.0, 2.0, 2.0]
    );
    // Singular sparse systems carry the dense LU's typed verdict.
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
fn sparse_solve_densification_ceiling_is_exact() {
    // 128 x 128 = 16_384 dense elements: exactly at the documented ceiling,
    // and strictly inside the dense LU work admission it delegates to.
    let n = 128usize;
    let idx: Vec<usize> = (0..n).collect();
    let identity = CsrMatrix::from_coo(n, n, &idx, &idx, &vec![2.0; n]).unwrap();
    assert_eq!(n * n, MAX_SPARSE_SOLVE_DENSE_ELEMENTS);
    let solution = identity.solve(&vec![4.0; n]).unwrap();
    assert!(solution.iter().all(|value| *value == 2.0));
    // 129 x 129 is one past the ceiling: a typed Resource refusal that names
    // the densification policy, never a silent dense fallback.
    let n = 129usize;
    let idx: Vec<usize> = (0..n).collect();
    let over = CsrMatrix::from_coo(n, n, &idx, &idx, &vec![1.0; n]).unwrap();
    assert!(matches!(
        over.solve(&vec![1.0; n]),
        Err(LinalgError::Resource { detail })
            if detail.contains("densification limit") && detail.contains("16384")
    ));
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
