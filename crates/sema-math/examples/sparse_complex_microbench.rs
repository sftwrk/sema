//! Local release-mode diagnostic for the bounded sparse/complex linalg slice.
//! NON-QUALIFYING: developer-machine numbers only, never platform evidence.

use std::hint::black_box;
use std::time::Instant;

use sema_math::{complex_matmul, complex_solve, Complex64, CsrMatrix};

const ROUNDS: usize = 2_000;

/// 256x256 CSR with 5 structural nonzeros per row (banded).
fn banded_csr(n: usize) -> CsrMatrix {
    let mut rows = Vec::new();
    let mut cols = Vec::new();
    let mut values = Vec::new();
    for row in 0..n {
        for offset in [-2isize, -1, 0, 1, 2] {
            let col = row as isize + offset;
            if (0..n as isize).contains(&col) {
                rows.push(row);
                cols.push(col as usize);
                values.push(if offset == 0 { 4.0 } else { -0.5 });
            }
        }
    }
    CsrMatrix::from_coo(n, n, &rows, &cols, &values).expect("valid banded pattern")
}

fn complex_square(n: usize) -> Vec<Complex64> {
    (0..n * n)
        .map(|index| {
            let row = index / n;
            let col = index % n;
            let real = if row == col {
                4.0 + row as f64 / n as f64
            } else {
                ((row * 13 + col * 29 + 3) % 17) as f64 / 53.0
            };
            let imag = if row == col {
                1.0
            } else {
                ((row * 7 + col * 11 + 5) % 13) as f64 / 71.0
            };
            Complex64::new(real, imag).expect("finite components")
        })
        .collect()
}

fn bench(label: &str, mut op: impl FnMut() -> f64) {
    let mut checksum = 0.0;
    for _ in 0..100 {
        checksum += black_box(op());
    }
    let started = Instant::now();
    for _ in 0..ROUNDS {
        checksum += black_box(op());
    }
    let elapsed = started.elapsed();
    println!(
        "{{\"diagnostic\":\"sparse-complex-microbench\",\"qualifying\":false,\"op\":\"{label}\",\
         \"rounds\":{ROUNDS},\"elapsed_ns\":{},\"ns_per_op\":{:.3},\"checksum\":{checksum:.17e}}}",
        elapsed.as_nanos(),
        elapsed.as_nanos() as f64 / ROUNDS as f64,
    );
}

fn main() {
    println!(
        "{{\"diagnostic\":\"sparse-complex-microbench\",\"qualifying\":false,\
         \"note\":\"local developer-machine ns/op; never release or platform evidence\"}}"
    );
    let sparse = banded_csr(256);
    let x: Vec<f64> = (0..256).map(|i| 1.0 + (i % 7) as f64 / 7.0).collect();
    bench("csr_matvec_256x256_nnz5_per_row", || {
        sparse.matvec(black_box(&x)).unwrap()[128]
    });
    let solve_matrix = banded_csr(64);
    let rhs: Vec<f64> = (0..64).map(|i| (i % 5) as f64 - 2.0).collect();
    bench("csr_solve_densified_64x64", || {
        solve_matrix.solve(black_box(&rhs)).unwrap()[32]
    });
    let a = complex_square(32);
    bench("complex_matmul_32x32", || {
        complex_matmul(32, 32, black_box(&a), 32, 32, black_box(&a)).unwrap()[17].real()
    });
    let solve_a = complex_square(24);
    let b: Vec<Complex64> = (0..24)
        .map(|i| Complex64::new(1.0, (i % 3) as f64 - 1.0).unwrap())
        .collect();
    bench("complex_solve_24x24", || {
        complex_solve(24, black_box(&solve_a), black_box(&b)).unwrap()[12].imag()
    });
}
