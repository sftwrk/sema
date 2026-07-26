use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    bernoulli_cdf, bernoulli_fit, bernoulli_log_likelihood, bernoulli_moments, bernoulli_pmf,
    bernoulli_ppf, exponential_cdf, exponential_fit, exponential_log_likelihood,
    exponential_moments, exponential_pdf, exponential_ppf, normal_cdf, normal_fit,
    normal_log_likelihood, normal_moments, normal_pdf, normal_ppf, poisson_cdf, poisson_fit,
    poisson_log_likelihood, poisson_moments, poisson_pmf, poisson_ppf, uniform_cdf, uniform_fit,
    uniform_log_likelihood, uniform_moments, uniform_pdf, uniform_ppf,
};

mod common;

const CASES: usize = 64;
const OUTCOMES_PER_CASE: usize = 47;
const TIMEOUT: Duration = Duration::from_secs(30);
const ORACLE: &str = r#"
import sys
import numpy as np
import scipy
from scipy import stats
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
print(f"NUMPY|{np.__version__}|SCIPY|{scipy.__version__}")

def values(text, integer=False):
    kind = np.int64 if integer else np.float64
    return np.asarray(text.split(","), dtype=kind)

def emit(index, output):
    print(index + "|" + ",".join(f"{float(value):.17g}" for value in output))

for line in open(sys.argv[1], encoding="utf-8"):
    fields = line.strip().split("|")
    index, x, loc, scale, quantile, probability, low, high, rate, outcome = fields[:10]
    x, loc, scale, quantile, probability, low, high, rate = map(float, fields[1:9])
    outcome = int(outcome)
    normal_samples = values(fields[10])
    bernoulli_samples = values(fields[11], True)
    uniform_samples = values(fields[12])
    exponential_samples = values(fields[13])
    poisson_samples = values(fields[14], True)
    normal_fit = stats.norm.fit(normal_samples)
    uniform_fit = stats.uniform.fit(uniform_samples)
    exponential_fit = stats.expon.fit(exponential_samples, floc=0)
    output = [
        stats.norm.pdf(x, loc=loc, scale=scale),
        stats.norm.cdf(x, loc=loc, scale=scale),
        stats.norm.ppf(quantile, loc=loc, scale=scale),
        *stats.norm.stats(loc=loc, scale=scale, moments="mvsk"),
        *normal_fit,
        np.sum(stats.norm.logpdf(normal_samples, loc=loc, scale=scale)),
        stats.bernoulli.pmf(outcome % 2, probability),
        stats.bernoulli.cdf(outcome % 2, probability),
        stats.bernoulli.ppf(quantile, probability),
        *stats.bernoulli.stats(probability, moments="mvsk"),
        np.mean(bernoulli_samples),
        np.sum(stats.bernoulli.logpmf(bernoulli_samples, probability)),
        stats.uniform.pdf(x, loc=low, scale=high-low),
        stats.uniform.cdf(x, loc=low, scale=high-low),
        stats.uniform.ppf(quantile, loc=low, scale=high-low),
        *stats.uniform.stats(loc=low, scale=high-low, moments="mvsk"),
        uniform_fit[0], uniform_fit[0] + uniform_fit[1],
        np.sum(stats.uniform.logpdf(uniform_samples, loc=low, scale=high-low)),
        stats.expon.pdf(x, scale=1/rate),
        stats.expon.cdf(x, scale=1/rate),
        stats.expon.ppf(quantile, scale=1/rate),
        *stats.expon.stats(scale=1/rate, moments="mvsk"),
        1/exponential_fit[1],
        np.sum(stats.expon.logpdf(exponential_samples, scale=1/rate)),
        stats.poisson.pmf(outcome, rate),
        stats.poisson.cdf(outcome, rate),
        stats.poisson.ppf(quantile, rate),
        *stats.poisson.stats(rate, moments="mvsk"),
        np.mean(poisson_samples),
        np.sum(stats.poisson.logpmf(poisson_samples, rate)),
    ]
    emit(index, output)
"#;

struct Case {
    x: f64,
    location: f64,
    scale: f64,
    quantile: f64,
    probability: f64,
    low: f64,
    high: f64,
    rate: f64,
    outcome: i64,
    normal_samples: Vec<f64>,
    bernoulli_samples: Vec<i64>,
    uniform_samples: Vec<f64>,
    exponential_samples: Vec<f64>,
    poisson_samples: Vec<i64>,
}

fn next(state: &mut u64) -> f64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    ((*state).wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1_u64 << 53) as f64
}

fn corpus() -> Vec<Case> {
    let mut state = 0x4449_5354_5249_4255_u64;
    (0..CASES)
        .map(|index| {
            let location = (next(&mut state) - 0.5) * 4.0;
            let scale = 0.2 + next(&mut state) * 2.8;
            let quantile = 0.01 + next(&mut state) * 0.98;
            let probability = 0.05 + next(&mut state) * 0.9;
            let low = -3.0 + next(&mut state) * 3.0;
            let high = low + 0.2 + next(&mut state) * 4.8;
            let rate = 0.2 + next(&mut state) * 7.8;
            let x = location + (next(&mut state) - 0.5) * 8.0 * scale;
            let len = index % 15 + 3;
            let normal_samples = (0..len)
                .map(|_| location + (next(&mut state) - 0.5) * 6.0 * scale)
                .collect();
            let bernoulli_samples = (0..len)
                .map(|position| i64::from((position + index) % 3 != 0))
                .collect();
            let mut uniform_samples = vec![low, high];
            uniform_samples.extend((2..len).map(|_| low + next(&mut state) * (high - low)));
            let exponential_samples = (0..len)
                .map(|_| 0.01 + next(&mut state) * 6.0 / rate)
                .collect();
            let poisson_samples = (0..len)
                .map(|_| (next(&mut state) * (rate * 2.0 + 4.0)).floor() as i64)
                .collect();
            Case {
                x,
                location,
                scale,
                quantile,
                probability,
                low,
                high,
                rate,
                outcome: (index % 17) as i64,
                normal_samples,
                bernoulli_samples,
                uniform_samples,
                exponential_samples,
                poisson_samples,
            }
        })
        .collect()
}

fn render_f64(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format!("{value:.17e}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn render_i64(values: &[i64]) -> String {
    values
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn actual(case: &Case) -> Vec<f64> {
    let mut values = Vec::with_capacity(OUTCOMES_PER_CASE);
    values.extend([
        normal_pdf(case.x, case.location, case.scale).unwrap(),
        normal_cdf(case.x, case.location, case.scale).unwrap(),
        normal_ppf(case.quantile, case.location, case.scale).unwrap(),
    ]);
    values.extend(normal_moments(case.location, case.scale).unwrap());
    values.extend(normal_fit(&case.normal_samples).unwrap());
    values.push(normal_log_likelihood(&case.normal_samples, case.location, case.scale).unwrap());
    values.extend([
        bernoulli_pmf(case.outcome % 2, case.probability).unwrap(),
        bernoulli_cdf(case.outcome % 2, case.probability).unwrap(),
        bernoulli_ppf(case.quantile, case.probability).unwrap() as f64,
    ]);
    values.extend(bernoulli_moments(case.probability).unwrap());
    values.push(bernoulli_fit(&case.bernoulli_samples).unwrap());
    values.push(bernoulli_log_likelihood(&case.bernoulli_samples, case.probability).unwrap());
    values.extend([
        uniform_pdf(case.x, case.low, case.high).unwrap(),
        uniform_cdf(case.x, case.low, case.high).unwrap(),
        uniform_ppf(case.quantile, case.low, case.high).unwrap(),
    ]);
    values.extend(uniform_moments(case.low, case.high).unwrap());
    values.extend(uniform_fit(&case.uniform_samples).unwrap());
    values.push(uniform_log_likelihood(&case.uniform_samples, case.low, case.high).unwrap());
    values.extend([
        exponential_pdf(case.x, case.rate).unwrap(),
        exponential_cdf(case.x, case.rate).unwrap(),
        exponential_ppf(case.quantile, case.rate).unwrap(),
    ]);
    values.extend(exponential_moments(case.rate).unwrap());
    values.push(exponential_fit(&case.exponential_samples).unwrap());
    values.push(exponential_log_likelihood(&case.exponential_samples, case.rate).unwrap());
    values.extend([
        poisson_pmf(case.outcome, case.rate).unwrap(),
        poisson_cdf(case.outcome, case.rate).unwrap(),
        poisson_ppf(case.quantile, case.rate).unwrap() as f64,
    ]);
    values.extend(poisson_moments(case.rate).unwrap());
    values.push(poisson_fit(&case.poisson_samples).unwrap());
    values.push(poisson_log_likelihood(&case.poisson_samples, case.rate).unwrap());
    assert_eq!(values.len(), OUTCOMES_PER_CASE);
    values
}

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy", "scipy"])
}

#[test]
fn bounded_distribution_inference_matches_pinned_numpy_and_scipy() {
    let Some(python) = python() else {
        // Unconfigured oracle: `oracle_python_or_explain` already printed the
        // cause, so skip rather than fail. A CONFIGURED-but-unusable
        // interpreter panics inside that helper and never reaches here.
        return;
    };
    let corpus = corpus();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "sema-distributions-{}-{unique}",
        std::process::id()
    ));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let payload = corpus
        .iter()
        .enumerate()
        .map(|(index, case)| format!(
            "{index}|{:.17e}|{:.17e}|{:.17e}|{:.17e}|{:.17e}|{:.17e}|{:.17e}|{:.17e}|{}|{}|{}|{}|{}|{}",
            case.x, case.location, case.scale, case.quantile, case.probability, case.low, case.high,
            case.rate, case.outcome, render_f64(&case.normal_samples), render_i64(&case.bernoulli_samples),
            render_f64(&case.uniform_samples), render_f64(&case.exponential_samples), render_i64(&case.poisson_samples)
        ))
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
            panic!("distribution oracle exceeded {TIMEOUT:?}; reaped with {status}");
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
    assert_eq!(rows.next(), Some("NUMPY|2.4.6|SCIPY|1.17.1"));
    let mut outcomes = 0usize;
    for (index, case) in corpus.iter().enumerate() {
        let (case_index, encoded) = rows.next().unwrap().split_once('|').unwrap();
        assert_eq!(case_index.parse::<usize>().unwrap(), index);
        let expected = encoded
            .split(',')
            .map(|value| value.parse::<f64>().unwrap())
            .collect::<Vec<_>>();
        let actual = actual(case);
        assert_eq!(expected.len(), OUTCOMES_PER_CASE);
        for (position, (actual, expected)) in actual.iter().zip(expected).enumerate() {
            let tolerance = 5.0e-11 * expected.abs().max(1.0);
            assert!(
                (actual - expected).abs() <= tolerance,
                "case={index} outcome={position} actual={actual:.17e} expected={expected:.17e} tolerance={tolerance:.3e}"
            );
            outcomes += 1;
        }
    }
    assert!(rows.next().is_none());
    assert_eq!(outcomes, CASES * OUTCOMES_PER_CASE);
    for path in [&input, &output, &error] {
        fs::remove_file(path).unwrap();
    }
    println!(
        "DISTRIBUTION-EVIDENCE numpy=2.4.6 scipy=1.17.1 cases={CASES} outcomes={outcomes} divergences=0 wall_ms={}",
        started.elapsed().as_millis()
    );
}
