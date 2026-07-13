use std::hint::black_box;
use std::time::Instant;

use sema_math::normal_logppf;

const INPUTS: [f64; 8] = [
    -f64::from_bits(1),
    -1e-20,
    -std::f64::consts::LN_2,
    -1.0,
    -100.0,
    -800.0,
    -247_499.277_648_491_26,
    -1e100,
];
const ROUNDS: usize = 250_000;

fn main() {
    for _ in 0..1_000 {
        for input in INPUTS {
            black_box(normal_logppf(black_box(input), 0.0, 1.0).unwrap());
        }
    }
    let started = Instant::now();
    let mut checksum = 0.0;
    for _ in 0..ROUNDS {
        for input in INPUTS {
            checksum += black_box(normal_logppf(black_box(input), 0.0, 1.0).unwrap());
        }
    }
    let elapsed = started.elapsed();
    let calls = ROUNDS * INPUTS.len();
    println!(
        "{{\"calls\":{calls},\"elapsed_ns\":{},\"ns_per_call\":{:.3},\"checksum\":{checksum:.17e}}}",
        elapsed.as_nanos(),
        elapsed.as_nanos() as f64 / calls as f64,
    );
}
