use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    correlation, covariance, cross_entropy, entropy, js_divergence, kl_divergence, mean,
    standard_deviation, variance,
};

mod common;

const TIMEOUT: Duration = Duration::from_secs(20);
const DESCRIPTIVE_CASES: usize = 128;
const PAIRED_CASES: usize = 96;
const INFORMATION_CASES: usize = 96;
const OUTCOMES: usize = DESCRIPTIVE_CASES * 3 + PAIRED_CASES * 2 + INFORMATION_CASES * 4;
const ORACLE: &str = r#"
import numpy as np, scipy, sys
from scipy import special, stats
from scipy.spatial.distance import jensenshannon
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
print(f"VERSIONS|{np.__version__}|{scipy.__version__}")
def values(field): return np.array([float(x) for x in field.split(",")], dtype=np.float64)
for line in open(sys.argv[1], encoding="utf-8"):
    fields = line.strip().split("|")
    left = values(fields[1])
    if fields[0] == "D":
        results = (np.mean(left), np.var(left, ddof=0), np.std(left, ddof=0))
    elif fields[0] == "C":
        right = values(fields[2])
        results = (np.mean((left - np.mean(left)) * (right - np.mean(right))), np.corrcoef(left, right)[0, 1])
    elif fields[0] == "I":
        right = values(fields[2])
        results = (stats.entropy(left), -np.sum(special.xlogy(left, right)), stats.entropy(left, right), jensenshannon(left, right) ** 2)
    else: raise ValueError(fields[0])
    print(fields[0] + "|" + "|".join(format(float(value), ".17g") for value in results))
"#;

fn next(state: &mut u64) -> f64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    ((*state).wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1_u64 << 53) as f64
}

fn sample(state: &mut u64, index: usize) -> Vec<f64> {
    let length = index % 31 + 2;
    let offset = if index % 4 == 0 { 1e9 } else { 0.0 };
    (0..length)
        .map(|_| offset + (next(state) - 0.5) * 200.0)
        .collect()
}

fn simplex(state: &mut u64, index: usize) -> Vec<f64> {
    let mut values = (0..index % 23 + 2)
        .map(|_| next(state) + 1e-6)
        .collect::<Vec<_>>();
    let sum = values.iter().sum::<f64>();
    values.iter_mut().for_each(|value| *value /= sum);
    values
}

fn render(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format!("{value:.17e}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy", "scipy"])
}

fn assert_close(actual: f64, expected: f64, label: &str) {
    let relative = if matches!(
        label,
        "mean" | "variance" | "std" | "covariance" | "correlation"
    ) {
        2e-9
    } else {
        2e-12
    };
    let tolerance = relative * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "{label}: actual={actual:.17e}, expected={expected:.17e}, tolerance={tolerance:.3e}"
    );
}

#[test]
fn bounded_statistics_match_pinned_numpy_and_scipy() {
    let Some(python) = python() else {
        // Unconfigured oracle: `oracle_python_or_explain` already printed the
        // cause, so skip rather than fail. A CONFIGURED-but-unusable
        // interpreter panics inside that helper and never reaches here.
        return;
    };
    let mut state = 0x5354_4154_4953_5449_u64;
    let descriptive = (0..DESCRIPTIVE_CASES)
        .map(|index| sample(&mut state, index))
        .collect::<Vec<_>>();
    let paired = (0..PAIRED_CASES)
        .map(|index| {
            let left = sample(&mut state, index);
            let offset = if index % 5 == 0 { -1e9 } else { 0.0 };
            let right = (0..left.len())
                .map(|_| offset + (next(&mut state) - 0.5) * 300.0)
                .collect::<Vec<_>>();
            (left, right)
        })
        .collect::<Vec<_>>();
    let information = (0..INFORMATION_CASES)
        .map(|index| {
            let left = simplex(&mut state, index);
            let mut right = (0..left.len())
                .map(|_| next(&mut state) + 1e-6)
                .collect::<Vec<_>>();
            let sum = right.iter().sum::<f64>();
            right.iter_mut().for_each(|value| *value /= sum);
            (left, right)
        })
        .collect::<Vec<_>>();
    let mut payload = descriptive
        .iter()
        .map(|values| format!("D|{}", render(values)))
        .collect::<Vec<_>>();
    payload.extend(
        paired
            .iter()
            .map(|(left, right)| format!("C|{}|{}", render(left), render(right))),
    );
    payload.extend(
        information
            .iter()
            .map(|(left, right)| format!("I|{}|{}", render(left), render(right))),
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("sema-statistics-{}-{unique}", std::process::id()));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    fs::write(&input, payload.join("\n") + "\n").unwrap();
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
            panic!("statistics oracle exceeded {TIMEOUT:?}; reaped with {status}");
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
    assert_eq!(rows.next(), Some("VERSIONS|2.4.6|1.17.1"));
    let mut outcomes = 0;
    for values in &descriptive {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0], "D");
        for (label, actual, expected) in [
            ("mean", mean(values).unwrap(), fields[1].parse().unwrap()),
            (
                "variance",
                variance(values).unwrap(),
                fields[2].parse().unwrap(),
            ),
            (
                "std",
                standard_deviation(values).unwrap(),
                fields[3].parse().unwrap(),
            ),
        ] {
            assert_close(actual, expected, label);
            outcomes += 1;
        }
    }
    for (left, right) in &paired {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0], "C");
        assert_close(
            covariance(left, right).unwrap(),
            fields[1].parse().unwrap(),
            "covariance",
        );
        assert_close(
            correlation(left, right).unwrap(),
            fields[2].parse().unwrap(),
            "correlation",
        );
        outcomes += 2;
    }
    for (left, right) in &information {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0], "I");
        for (label, actual, expected) in [
            (
                "entropy",
                entropy(left).unwrap(),
                fields[1].parse().unwrap(),
            ),
            (
                "cross_entropy",
                cross_entropy(left, right).unwrap(),
                fields[2].parse().unwrap(),
            ),
            (
                "kl_divergence",
                kl_divergence(left, right).unwrap(),
                fields[3].parse().unwrap(),
            ),
            (
                "js_divergence",
                js_divergence(left, right).unwrap(),
                fields[4].parse().unwrap(),
            ),
        ] {
            assert_close(actual, expected, label);
            outcomes += 1;
        }
    }
    assert_eq!(outcomes, OUTCOMES);
    assert!(rows.next().is_none());
    for path in [&input, &output, &error] {
        fs::remove_file(path).unwrap();
    }
}
