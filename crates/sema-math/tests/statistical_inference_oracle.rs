use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    anova_oneway, chi_square_test, ks_normal_test, linear_regression, mann_whitney_u, pearson_test,
    spearman_test, t_test_1samp, t_test_ind, t_test_rel,
};

mod common;

const CASES: usize = 128;
const OUTCOMES_PER_CASE: usize = 30;
const TIMEOUT: Duration = Duration::from_secs(30);
const ORACLE: &str = r#"
import sys
import numpy as np
import scipy
from scipy import stats
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
print(f"NUMPY|{np.__version__}|SCIPY|{scipy.__version__}")

def vector(text):
    return np.asarray(text.split(","), dtype=np.float64)

def result_values(result):
    return [result.statistic, result.pvalue]

for line in open(sys.argv[1], encoding="utf-8"):
    fields = line.strip().split("|")
    index = fields[0]
    xs, ys, left, right, observed, expected = map(vector, fields[1:7])
    groups = [vector(group) for group in fields[7].split(";")]
    loc, scale = map(float, fields[8:10])
    normal_samples = vector(fields[10])
    regression = stats.linregress(xs, ys)
    one_sample = stats.ttest_1samp(left, np.mean(right))
    independent = stats.ttest_ind(left, right, equal_var=False)
    paired = stats.ttest_rel(left, right)
    chi = stats.chisquare(observed, expected)
    anova = stats.f_oneway(*groups)
    mann = stats.mannwhitneyu(left, right, alternative="two-sided", method="asymptotic", use_continuity=True)
    ks = stats.kstest(normal_samples, "norm", args=(loc, scale), method="asymp")
    output = [
        regression.slope, regression.intercept, regression.rvalue, regression.pvalue,
        regression.stderr, regression.intercept_stderr,
        *result_values(stats.pearsonr(left, right)),
        *result_values(stats.spearmanr(left, right)),
        one_sample.statistic, one_sample.pvalue, one_sample.df,
        independent.statistic, independent.pvalue, independent.df,
        paired.statistic, paired.pvalue, paired.df,
        chi.statistic, chi.pvalue, len(observed) - 1,
        anova.statistic, anova.pvalue, len(groups) - 1, sum(map(len, groups)) - len(groups),
        *result_values(mann),
        *result_values(ks),
    ]
    print(index + "|" + ",".join(f"{float(value):.17g}" for value in output))
"#;

struct Case {
    xs: Vec<f64>,
    ys: Vec<f64>,
    left: Vec<f64>,
    right: Vec<f64>,
    observed: Vec<f64>,
    expected: Vec<f64>,
    groups: Vec<Vec<f64>>,
    location: f64,
    scale: f64,
    normal_samples: Vec<f64>,
}

fn next(state: &mut u64) -> f64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    ((*state).wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1_u64 << 53) as f64
}

fn corpus() -> Vec<Case> {
    let mut state = 0x5354_4154_4953_5449_u64;
    (0..CASES)
        .map(|index| {
            let len = index % 20 + 5;
            let slope = (next(&mut state) - 0.5) * 6.0;
            let intercept = (next(&mut state) - 0.5) * 4.0;
            let xs = (0..len)
                .map(|position| position as f64 * 0.25 + (next(&mut state) - 0.5) * 0.1)
                .collect::<Vec<_>>();
            let ys = xs
                .iter()
                .map(|x| intercept + slope * x + (next(&mut state) - 0.5) * 1.5)
                .collect::<Vec<_>>();
            let left = (0..len)
                .map(|position| {
                    let value = (next(&mut state) - 0.5) * 8.0 + position as f64 * 0.03;
                    if (position + index) % 7 == 0 {
                        value.round()
                    } else {
                        value
                    }
                })
                .collect::<Vec<_>>();
            let right = left
                .iter()
                .enumerate()
                .map(|(position, value)| {
                    value * 0.35 + (next(&mut state) - 0.5) * 6.0 + position as f64 * 0.02
                })
                .collect::<Vec<_>>();
            let expected = (0..5)
                .map(|_| 8.0 + (next(&mut state) * 20.0).floor())
                .collect::<Vec<_>>();
            let mut deltas = (0..4)
                .map(|_| (next(&mut state) - 0.5) * 4.0)
                .collect::<Vec<_>>();
            deltas.push(-deltas.iter().sum::<f64>());
            let observed = expected
                .iter()
                .zip(deltas)
                .map(|(value, delta)| value + delta)
                .collect();
            let groups = (0..3)
                .map(|group| {
                    (0..(index + group) % 7 + 4)
                        .map(|position| {
                            group as f64 * 0.8
                                + position as f64 * 0.1
                                + (next(&mut state) - 0.5) * 3.0
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            let location = (next(&mut state) - 0.5) * 3.0;
            let scale = 0.5 + next(&mut state) * 2.0;
            let normal_samples = (0..len)
                .map(|position| {
                    let quantile = (position as f64 + 0.75) / (len as f64 + 0.5);
                    location + scale * (quantile - 0.5) * 4.0 + (next(&mut state) - 0.5) * 0.05
                })
                .collect();
            Case {
                xs,
                ys,
                left,
                right,
                observed,
                expected,
                groups,
                location,
                scale,
                normal_samples,
            }
        })
        .collect()
}

fn render(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format!("{value:.17e}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn actual(case: &Case) -> Vec<f64> {
    let mut values = Vec::with_capacity(OUTCOMES_PER_CASE);
    values.extend(linear_regression(&case.xs, &case.ys).unwrap());
    values.extend(pearson_test(&case.left, &case.right).unwrap());
    values.extend(spearman_test(&case.left, &case.right).unwrap());
    values.extend(
        t_test_1samp(
            &case.left,
            case.right.iter().sum::<f64>() / case.right.len() as f64,
        )
        .unwrap(),
    );
    values.extend(t_test_ind(&case.left, &case.right).unwrap());
    values.extend(t_test_rel(&case.left, &case.right).unwrap());
    values.extend(chi_square_test(&case.observed, &case.expected).unwrap());
    values.extend(anova_oneway(&case.groups).unwrap());
    values.extend(mann_whitney_u(&case.left, &case.right).unwrap());
    values.extend(ks_normal_test(&case.normal_samples, case.location, case.scale).unwrap());
    assert_eq!(values.len(), OUTCOMES_PER_CASE);
    values
}

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy", "scipy"])
}

#[test]
fn bounded_statistical_inference_matches_pinned_scipy() {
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
        "sema-statistical-inference-{}-{unique}",
        std::process::id()
    ));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let payload = corpus
        .iter()
        .enumerate()
        .map(|(index, case)| {
            format!(
                "{index}|{}|{}|{}|{}|{}|{}|{}|{:.17e}|{:.17e}|{}",
                render(&case.xs),
                render(&case.ys),
                render(&case.left),
                render(&case.right),
                render(&case.observed),
                render(&case.expected),
                case.groups
                    .iter()
                    .map(|group| render(group))
                    .collect::<Vec<_>>()
                    .join(";"),
                case.location,
                case.scale,
                render(&case.normal_samples)
            )
        })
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
            panic!("statistical oracle exceeded {TIMEOUT:?}; reaped with {status}");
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
            let tolerance = 2.0e-9 * expected.abs().max(1.0);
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
        "STATISTICAL-INFERENCE-EVIDENCE numpy=2.4.6 scipy=1.17.1 cases={CASES} outcomes={outcomes} divergences=0 wall_ms={}",
        started.elapsed().as_millis()
    );
}
