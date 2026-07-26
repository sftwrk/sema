use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{cross_correlation, MathValue};

mod common;

const CASES: usize = 512;
const OUTCOMES: usize = 32_552;
const TIMEOUT: Duration = Duration::from_secs(20);
const ORACLE: &str = r#"
import numpy as np, sys
assert np.__version__ == "2.4.6", np.__version__
print(f"NUMPY|{np.__version__}")
for line in open(sys.argv[1], encoding="utf-8"):
    left, right = line.strip().split("|")
    left = np.array([float(x) for x in left.split(",")], dtype=np.float64)
    right = np.array([float(x) for x in right.split(",")], dtype=np.float64)
    result = np.correlate(left, right, mode="full")
    print(",".join(format(float(value), ".17g") for value in result))
"#;

fn next(state: &mut u64) -> f64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    ((*state).wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1_u64 << 53) as f64
}

fn corpus() -> Vec<(Vec<f64>, Vec<f64>)> {
    let tiny = f64::from_bits(1);
    let mut cases = vec![
        (vec![1.0, 2.0, 3.0], vec![4.0, 5.0]),
        (vec![0.0, 0.0, 1.0, 0.0], vec![2.0, -3.0, 4.0]),
        (vec![2.0, -3.0, 4.0], vec![0.0, 1.0, 0.0, 0.0]),
        (vec![0.0; 5], vec![0.0; 3]),
        (vec![1e16, 1.0, -1e16, 2.0], vec![1.0, -1.0, 1.0]),
        (vec![tiny, -tiny, tiny], vec![1.0, -1.0]),
        (vec![1.0], vec![tiny, -tiny]),
        (vec![-3.0, 0.5, 8.0, 2.0, -1.0], vec![4.0]),
    ];
    let mut state = 0x434f_5252_454c_4154_u64;
    while cases.len() < CASES {
        let index = cases.len();
        let left_len = index % 64 + 1;
        let right_len = index.wrapping_mul(17) % 64 + 1;
        let scale = 10_f64.powi((index % 7) as i32 - 3);
        let mut values = |length| {
            (0..length)
                .map(|position| {
                    if (position + index) % 13 == 0 {
                        0.0
                    } else {
                        (next(&mut state) - 0.5) * 20.0 * scale
                    }
                })
                .collect::<Vec<_>>()
        };
        cases.push((values(left_len), values(right_len)));
    }
    cases
}

fn render(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format!("{value:.17e}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy"])
}

#[test]
fn full_cross_correlation_matches_pinned_numpy_for_512_cases() {
    let Some(python) = python() else {
        // Unconfigured oracle: `oracle_python_or_explain` already printed the
        // cause, so skip rather than fail. A CONFIGURED-but-unusable
        // interpreter panics inside that helper and never reaches here.
        return;
    };
    let corpus = corpus();
    assert_eq!(corpus.len(), CASES);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("sema-correlation-{}-{unique}", std::process::id()));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let payload = corpus
        .iter()
        .map(|(left, right)| format!("{}|{}", render(left), render(right)))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&input, payload + "\n").unwrap();
    let mut child = Command::new(&python)
        .args(["-c", ORACLE])
        .arg(&input)
        .stdout(Stdio::from(File::create(&output).unwrap()))
        .stderr(Stdio::from(File::create(&error).unwrap()))
        .spawn()
        .unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() >= TIMEOUT {
            child.kill().unwrap();
            let status = child.wait().unwrap();
            panic!("cross-correlation oracle exceeded {TIMEOUT:?}; reaped with {status}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "oracle failed: {status}: {}",
        fs::read_to_string(&error).unwrap()
    );
    let oracle = fs::read_to_string(&output).unwrap();
    let mut rows = oracle.lines();
    assert_eq!(rows.next(), Some("NUMPY|2.4.6"));
    let mut outcomes = 0;
    for (case, (left, right)) in corpus.iter().enumerate() {
        let expected = rows
            .next()
            .unwrap()
            .split(',')
            .map(|value| value.parse::<f64>().unwrap())
            .collect::<Vec<_>>();
        let actual = cross_correlation(
            &MathValue::Vector(left.clone()),
            &MathValue::Vector(right.clone()),
        )
        .unwrap()
        .as_vector()
        .unwrap();
        assert_eq!(actual.len(), expected.len());
        let reversed = right.iter().rev().copied().collect::<Vec<_>>();
        for (position, (actual, expected)) in actual.iter().zip(expected).enumerate() {
            let first = position.saturating_sub(reversed.len() - 1);
            let last = position.min(left.len() - 1);
            let terms = last - first + 1;
            let sum_abs_products = (first..=last)
                .map(|left_index| (left[left_index] * reversed[position - left_index]).abs())
                .sum::<f64>();
            let scaled_epsilon = terms as f64 * f64::EPSILON;
            let gamma = scaled_epsilon / (1.0 - scaled_epsilon);
            let underflow = 8.0 * terms as f64 * f64::from_bits(1);
            let tolerance = 8.0 * gamma * sum_abs_products + underflow;
            assert!(
                (actual - expected).abs() <= tolerance,
                "case={case} position={position} actual={actual:.17e} expected={expected:.17e} tolerance={tolerance:.3e}"
            );
            outcomes += 1;
        }
    }
    assert!(rows.next().is_none());
    assert_eq!(outcomes, OUTCOMES);
    for path in [&input, &output, &error] {
        fs::remove_file(path).unwrap();
    }
}
