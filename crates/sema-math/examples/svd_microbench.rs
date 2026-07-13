use std::hint::black_box;
use std::time::Instant;

use sema_math::dense_svd;

const SIZES: [usize; 3] = [4, 8, 16];
const ROUNDS: usize = 5_000;

fn matrix(size: usize) -> Vec<f64> {
    (0..size * size)
        .map(|index| {
            let row = index / size;
            let col = index % size;
            if row == col {
                2.0 + row as f64 / size as f64
            } else {
                ((row * 17 + col * 31 + 7) % 19) as f64 / 97.0
            }
        })
        .collect()
}

fn main() {
    let matrices = SIZES.map(matrix);
    for _ in 0..100 {
        for (size, matrix) in SIZES.into_iter().zip(&matrices) {
            black_box(dense_svd(size, size, black_box(matrix)).unwrap());
        }
    }
    let started = Instant::now();
    let mut checksum = 0.0;
    for _ in 0..ROUNDS {
        for (size, matrix) in SIZES.into_iter().zip(&matrices) {
            checksum += black_box(dense_svd(size, size, black_box(matrix)).unwrap())
                .singular_values
                .iter()
                .sum::<f64>();
        }
    }
    let elapsed = started.elapsed();
    let calls = ROUNDS * SIZES.len();
    println!(
        "{{\"calls\":{calls},\"sizes\":[4,8,16],\"elapsed_ns\":{},\"ns_per_decomposition\":{:.3},\"checksum\":{checksum:.17e}}}",
        elapsed.as_nanos(),
        elapsed.as_nanos() as f64 / calls as f64,
    );
}
