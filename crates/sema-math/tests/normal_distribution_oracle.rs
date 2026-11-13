use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    normal_cdf, normal_logcdf, normal_logpdf, normal_logppf, normal_logsf, normal_pdf, normal_ppf,
    normal_sf, MathError,
};

const CASES: usize = 1_024;
const PPF_CASES: usize = 1_024;
const LOG_PPF_CASES: usize = 1_024;
const OUTCOMES: usize = CASES * 6 + PPF_CASES + LOG_PPF_CASES + 6;
const TIMEOUT: Duration = Duration::from_secs(120);
const ORACLE: &str = r#"
import mpmath as mp, numpy as np, scipy, sys
from scipy.special import ndtri_exp
from scipy.stats import norm
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
assert mp.__version__ == "1.3.0", mp.__version__
print(f"SCIPY|{scipy.__version__}|NUMPY|{np.__version__}|MPMATH|{mp.__version__}")
maximum = float.fromhex("0x1.fffffffffffffp+1023")
print("STABLE|" + ",".join(format(float(value), ".17g") for value in (
    norm.pdf(2.0) / maximum,
    norm.logpdf(2.0) - np.log(maximum),
    norm.cdf(2.0),
    norm.sf(2.0),
    norm.logcdf(2.0),
    norm.logsf(2.0),
)))
for line in open(sys.argv[1], encoding="utf-8"):
    x, loc, scale = map(float, line.split(","))
    print(",".join(format(float(value), ".17g") for value in (
        norm.pdf(x, loc=loc, scale=scale),
        norm.logpdf(x, loc=loc, scale=scale),
        norm.cdf(x, loc=loc, scale=scale),
        norm.sf(x, loc=loc, scale=scale),
        norm.logcdf(x, loc=loc, scale=scale),
        norm.logsf(x, loc=loc, scale=scale),
    )))
for line in open(sys.argv[2], encoding="utf-8"):
    p, loc, scale = map(float, line.split(","))
    print("PPF|" + format(float(norm.ppf(p, loc=loc, scale=scale)), ".17g"))
for line in open(sys.argv[3], encoding="utf-8"):
    log_p, loc, scale = map(float, line.split(","))
    anchor = -247499.27764849126
    anchors = {anchor, np.nextafter(anchor, -np.inf), np.nextafter(anchor, np.inf)}
    standard = ndtri_exp(log_p)
    if log_p in anchors:
        mp.mp.dps = 100
        target = mp.mpf(log_p)
        objective = lambda z: mp.log(mp.erfc(-z / mp.sqrt(2)) / 2) - target
        standard = float(mp.findroot(objective, mp.mpf(float(standard))))
    print("LOGPPF|" + format(float(standard * scale + loc), ".17g"))
"#;

fn next(state: &mut u64) -> f64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    ((*state).wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1_u64 << 53) as f64
}

fn corpus() -> Vec<(f64, f64, f64)> {
    let min = f64::MIN_POSITIVE;
    let mut cases = vec![
        (0.0, 0.0, 1.0),
        (-0.0, 0.0, 1.0),
        (1.0, 0.0, 1.0),
        (-1.0, 0.0, 1.0),
        (8.0, 0.0, 1.0),
        (-8.0, 0.0, 1.0),
        (9.0, 0.0, 1.0),
        (-9.0, 0.0, 1.0),
        (-31.999_999, 0.0, 1.0),
        (-32.0, 0.0, 1.0),
        (-32.000_001, 0.0, 1.0),
        (40.0, 0.0, 1.0),
        (-40.0, 0.0, 1.0),
        (100.0, 0.0, 1.0),
        (-100.0, 0.0, 1.0),
        (1e8, 0.0, 1.0),
        (-1e8, 0.0, 1.0),
        (0.0, 0.0, min),
        (2.0 * min, 0.0, min),
        (0.0, 0.0, 1e200),
        (2e200, 0.0, 1e200),
        (1e200 + 3e190, 1e200, 1e190),
        (-1e200 - 3e190, -1e200, 1e190),
    ];
    let exponents = [-300, -200, -100, -10, 0, 10, 100, 200, 300];
    let mut state = 0x4e4f_524d_414c_3131_u64;
    while cases.len() < CASES {
        let index = cases.len();
        let scale = 10_f64.powi(exponents[index % exponents.len()]);
        let loc = (next(&mut state) - 0.5) * 12.0 * scale;
        let z = if index % 31 == 0 {
            if index % 2 == 0 {
                37.0
            } else {
                -37.0
            }
        } else {
            (next(&mut state) - 0.5) * 20.0
        };
        cases.push((loc + z * scale, loc, scale));
    }
    cases
}

fn ppf_corpus() -> Vec<(f64, f64, f64)> {
    let low = 0.024_25_f64;
    let half = 0.5_f64;
    let high = 1.0 - low;
    let mut cases = vec![
        (f64::from_bits(1), 0.0, 1.0),
        (f64::MIN_POSITIVE, 0.0, 1.0),
        (1e-320, 0.0, 1.0),
        (1e-300, 0.0, 1.0),
        (1e-100, 0.0, 1.0),
        (1e-20, 0.0, 1.0),
        (1e-10, 0.0, 1.0),
        (0.001, 0.0, 1.0),
        (f64::from_bits(low.to_bits() - 1), 0.0, 1.0),
        (low, 0.0, 1.0),
        (f64::from_bits(low.to_bits() + 1), 0.0, 1.0),
        (half - 1e-6, 0.0, 1.0),
        (f64::from_bits(half.to_bits() - 1), 0.0, 1.0),
        (half, 0.0, 1.0),
        (f64::from_bits(half.to_bits() + 1), 0.0, 1.0),
        (half + 1e-6, 0.0, 1.0),
        (f64::from_bits(high.to_bits() - 1), 0.0, 1.0),
        (high, 0.0, 1.0),
        (f64::from_bits(high.to_bits() + 1), 0.0, 1.0),
        (0.999, 0.0, 1.0),
        (1.0 - f64::EPSILON, 0.0, 1.0),
        (f64::from_bits(1.0_f64.to_bits() - 1), 0.0, 1.0),
        (0.5, 3.0, 2.0),
        (0.001, -1e100, 1e99),
    ];
    let mut state = 0x5050_465f_4e4f_524d_u64;
    while cases.len() < PPF_CASES {
        let index = cases.len();
        let probability = match index % 8 {
            0 => 10_f64.powi(-((index % 300) as i32 + 1)),
            1 => 1.0 - 10_f64.powi(-((index % 15) as i32 + 1)),
            _ => next(&mut state).clamp(f64::EPSILON, 1.0 - f64::EPSILON),
        };
        let scale = 10_f64.powi([-200, -20, 0, 20, 200][cases.len() % 5]);
        let loc = (next(&mut state) - 0.5) * 8.0 * scale;
        cases.push((probability, loc, scale));
    }
    cases
}

fn log_ppf_corpus() -> Vec<(f64, f64, f64)> {
    let half = -std::f64::consts::LN_2;
    let min_log = -744.440_071_921_381_2_f64;
    let anchor = -247_499.277_648_491_26_f64;
    let mut cases = vec![
        (-f64::from_bits(1), 0.0, 1.0),
        (-1e-320, 0.0, 1.0),
        (-1e-300, 0.0, 1.0),
        (-1e-20, 0.0, 1.0),
        (-1e-10, 0.0, 1.0),
        (f64::from_bits(half.to_bits() - 1), 0.0, 1.0),
        (half, 0.0, 1.0),
        (f64::from_bits(half.to_bits() + 1), 0.0, 1.0),
        (-1.0, 0.0, 1.0),
        (-10.0, 0.0, 1.0),
        (-100.0, 0.0, 1.0),
        (f64::from_bits(min_log.to_bits() - 1), 0.0, 1.0),
        (min_log, 0.0, 1.0),
        (f64::from_bits(min_log.to_bits() + 1), 0.0, 1.0),
        (-745.0, 0.0, 1.0),
        (-800.0, 0.0, 1.0),
        (-1_000.0, 0.0, 1.0),
        (-1e4, 0.0, 1.0),
        (-1e10, 0.0, 1.0),
        (-1e100, 0.0, 1.0),
        (-1e300, 0.0, 1.0),
        (-f64::MAX, 0.0, 1.0),
        (f64::from_bits(anchor.to_bits() + 1), 0.0, 1.0),
        (anchor, 0.0, 1.0),
        (f64::from_bits(anchor.to_bits() - 1), 0.0, 1.0),
        (-std::f64::consts::LN_2, 3.0, 2.0),
        (-10.0, -1e100, 1e99),
    ];
    let mut state = 0x4c4f_4750_5046_3139_u64;
    while cases.len() < LOG_PPF_CASES {
        let index = cases.len();
        let log_probability = match index % 6 {
            0 => -10_f64.powi((index % 308) as i32),
            1 => -10_f64.powi(-((index % 307) as i32 + 1)),
            2 => -0.5 - next(&mut state) * 4.0,
            3 => -4.0 - next(&mut state) * 740.0,
            4 => -10_f64.powf(next(&mut state) * 307.0),
            _ => -next(&mut state).max(f64::from_bits(1)),
        };
        let extreme = log_probability < -1e20;
        let scale = if extreme {
            1.0
        } else {
            10_f64.powi([-200, -20, 0, 20, 200][index % 5])
        };
        let loc = if extreme {
            0.0
        } else {
            (next(&mut state) - 0.5) * 8.0 * scale
        };
        cases.push((log_probability, loc, scale));
    }
    cases
}

fn python() -> Option<OsString> {
    std::env::var_os("SEMA_PYTHON").or_else(|| {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3");
        path.is_file().then(|| path.into_os_string())
    })
}

fn close(actual: f64, expected: f64, conditioning: f64) -> bool {
    let scale = actual.abs().max(expected.abs()).max(f64::from_bits(1));
    let tolerance = 64.0 * f64::EPSILON * conditioning.max(1.0) * scale + 16.0 * f64::from_bits(1);
    (actual - expected).abs() <= tolerance
}

fn log_ppf_close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 128.0 * f64::EPSILON * actual.abs().max(expected.abs()).max(1.0)
}

fn ulps(actual: f64, expected: f64) -> u64 {
    if actual == expected {
        0
    } else {
        assert_eq!(actual.is_sign_negative(), expected.is_sign_negative());
        actual.to_bits().abs_diff(expected.to_bits())
    }
}

fn assert_normal_logppf_matches_pinned_scipy(
    corpus: &[(f64, f64, f64)],
    rows: &mut std::str::Lines<'_>,
) {
    for (case, ((log_probability, loc, scale), row)) in corpus.iter().zip(rows.by_ref()).enumerate()
    {
        let expected = row.strip_prefix("LOGPPF|").unwrap().parse::<f64>().unwrap();
        let actual = normal_logppf(*log_probability, *loc, *scale).unwrap();
        assert!(
            log_ppf_close(actual, expected),
            "logppf case={case} log_p={log_probability:.17e} actual={actual:.17e} expected={expected:.17e}"
        );
        if *loc == 0.0 && *scale == 1.0 && *log_probability >= -1_000.0 && expected.abs() >= 1e-12 {
            assert!(
                ulps(actual, expected) <= 4,
                "logppf case={case} exceeded four ulp: log_p={log_probability:.17e} actual={actual:.17e} expected={expected:.17e}"
            );
        }
        let standard = normal_logppf(*log_probability, 0.0, 1.0).unwrap();
        let (roundtrip, roundtrip_scale) = if *log_probability > -std::f64::consts::LN_2 {
            let log_survival = (-log_probability.exp_m1()).ln();
            (
                normal_logsf(standard, 0.0, 1.0).unwrap() - log_survival,
                log_survival.abs(),
            )
        } else if *log_probability > -0.5 * f64::MAX {
            (
                normal_logcdf(standard, 0.0, 1.0).unwrap() - log_probability,
                log_probability.abs(),
            )
        } else {
            (0.0, 1.0)
        };
        assert!(
            roundtrip.abs() <= 512.0 * f64::EPSILON * roundtrip_scale.max(1.0),
            "logppf case={case} log_p={log_probability:.17e} actual={actual:.17e} log round-trip residual={roundtrip:.17e}"
        );
    }
}

#[test]
fn bounded_normal_functions_match_pinned_scipy() {
    let python = python().expect("missing pinned Normal-distribution Python oracle");
    let corpus = corpus();
    let ppf_corpus = ppf_corpus();
    let log_ppf_corpus = log_ppf_corpus();
    assert_eq!(corpus.len(), CASES);
    assert_eq!(ppf_corpus.len(), PPF_CASES);
    assert_eq!(log_ppf_corpus.len(), LOG_PPF_CASES);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("sema-normal-{}-{unique}", std::process::id()));
    let input = root.with_extension("input");
    let ppf_input = root.with_extension("ppf-input");
    let log_ppf_input = root.with_extension("log-ppf-input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let payload = corpus
        .iter()
        .map(|(x, loc, scale)| format!("{x:.17e},{loc:.17e},{scale:.17e}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&input, payload + "\n").unwrap();
    let ppf_payload = ppf_corpus
        .iter()
        .map(|(probability, loc, scale)| format!("{probability:.17e},{loc:.17e},{scale:.17e}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&ppf_input, ppf_payload + "\n").unwrap();
    let log_ppf_payload = log_ppf_corpus
        .iter()
        .map(|(log_probability, loc, scale)| {
            format!("{log_probability:.17e},{loc:.17e},{scale:.17e}")
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&log_ppf_input, log_ppf_payload + "\n").unwrap();
    let mut child = Command::new(&python)
        .args(["-c", ORACLE])
        .arg(&input)
        .arg(&ppf_input)
        .arg(&log_ppf_input)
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
            panic!("Normal-distribution oracle exceeded {TIMEOUT:?}; reaped with {status}");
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
    assert_eq!(rows.next(), Some("SCIPY|1.17.1|NUMPY|2.4.6|MPMATH|1.3.0"));
    let stable = rows
        .next()
        .unwrap()
        .strip_prefix("STABLE|")
        .unwrap()
        .split(',')
        .map(|value| value.parse::<f64>().unwrap())
        .collect::<Vec<_>>();
    let maximum = f64::MAX;
    let stable_actual = [
        normal_pdf(maximum, -maximum, maximum).unwrap(),
        normal_logpdf(maximum, -maximum, maximum).unwrap(),
        normal_cdf(maximum, -maximum, maximum).unwrap(),
        normal_sf(maximum, -maximum, maximum).unwrap(),
        normal_logcdf(maximum, -maximum, maximum).unwrap(),
        normal_logsf(maximum, -maximum, maximum).unwrap(),
    ];
    for (operation, (actual, expected)) in stable_actual.into_iter().zip(stable).enumerate() {
        let conditioning = if operation == 0 {
            expected.abs().ln().abs()
        } else {
            4.0
        };
        assert!(
            close(actual, expected, conditioning),
            "stable-overflow operation={operation} actual={actual:.17e} expected={expected:.17e}"
        );
    }
    let mut outcomes = 6;
    for (case, ((x, loc, scale), row)) in corpus.iter().zip(rows.by_ref()).enumerate() {
        let expected = row
            .split(',')
            .map(|value| value.parse::<f64>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(expected.len(), 6);
        let actual = [
            normal_pdf(*x, *loc, *scale).unwrap(),
            normal_logpdf(*x, *loc, *scale).unwrap(),
            normal_cdf(*x, *loc, *scale).unwrap(),
            normal_sf(*x, *loc, *scale).unwrap(),
            normal_logcdf(*x, *loc, *scale).unwrap(),
            normal_logsf(*x, *loc, *scale).unwrap(),
        ];
        let pdf_conditioning = expected[1].abs().max(1.0);
        for (operation, (actual, expected)) in actual.into_iter().zip(expected).enumerate() {
            let conditioning = if operation == 0 {
                pdf_conditioning
            } else if operation >= 2 {
                4.0
            } else {
                1.0
            };
            assert!(
                close(actual, expected, conditioning),
                "case={case} operation={operation} actual={actual:.17e} expected={expected:.17e}"
            );
            outcomes += 1;
        }
        assert!(actual[0] >= 0.0);
        assert!((0.0..=1.0).contains(&actual[2]));
        assert!((0.0..=1.0).contains(&actual[3]));
        assert!((actual[2] + actual[3] - 1.0).abs() <= 8.0 * f64::EPSILON);
        assert!(actual[4] <= 0.0);
        assert!(actual[5] <= 0.0);
        assert!((actual[4].exp() + actual[5].exp() - 1.0).abs() <= 8.0 * f64::EPSILON);
        if actual[0] > 0.0 {
            let density_resolution = (f64::from_bits(1) / actual[0]).min(1.0);
            assert!(
                (actual[0].ln() - actual[1]).abs()
                    <= 256.0 * (f64::EPSILON * actual[1].abs().max(1.0) + density_resolution),
                "case={case} pdf/logpdf invariant failed"
            );
        }
    }
    for (case, ((probability, loc, scale), row)) in ppf_corpus.iter().zip(rows.by_ref()).enumerate()
    {
        let expected = row.strip_prefix("PPF|").unwrap().parse::<f64>().unwrap();
        let actual = normal_ppf(*probability, *loc, *scale).unwrap();
        let affine_scale = loc.abs() + (expected - *loc).abs();
        assert!(
            close(actual, expected, 8.0)
                || (actual - expected).abs() <= 64.0 * f64::EPSILON * affine_scale,
            "ppf case={case} actual={actual:.17e} expected={expected:.17e}"
        );
        if *loc == 0.0 && *scale == 1.0 {
            assert!(
                ulps(actual, expected) <= 4,
                "ppf case={case} exceeded four ulp: actual={actual:.17e} expected={expected:.17e}"
            );
        }
        let standardized = (actual - loc) / scale;
        let log_roundtrip = if *probability <= 0.5 {
            normal_logcdf(standardized, 0.0, 1.0).unwrap() - probability.ln()
        } else {
            normal_logsf(standardized, 0.0, 1.0).unwrap() - (-probability).ln_1p()
        };
        assert!(
            log_roundtrip.abs() <= 512.0 * f64::EPSILON * probability.ln().abs().max(1.0),
            "ppf case={case} log round-trip residual={log_roundtrip:.17e}"
        );
        outcomes += 1;
    }
    assert_normal_logppf_matches_pinned_scipy(&log_ppf_corpus, &mut rows);
    outcomes += LOG_PPF_CASES;
    assert!(rows.next().is_none());
    assert_eq!(outcomes, OUTCOMES);
    for path in [&input, &ppf_input, &log_ppf_input, &output, &error] {
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn normal_extreme_and_invalid_boundaries_are_typed() {
    let tiny = f64::from_bits(1);
    assert!(normal_logpdf(0.0, 0.0, tiny).unwrap().is_finite());
    assert!(matches!(
        normal_pdf(0.0, 0.0, tiny),
        Err(MathError::NonFinite { .. })
    ));
    assert_eq!(normal_pdf(f64::MAX, -f64::MAX, 1.0).unwrap(), 0.0);
    assert_eq!(normal_cdf(f64::MAX, -f64::MAX, 1.0).unwrap(), 1.0);
    assert_eq!(normal_sf(f64::MAX, -f64::MAX, 1.0).unwrap(), 0.0);
    assert_eq!(normal_logcdf(f64::MAX, -f64::MAX, 1.0).unwrap(), -0.0);
    assert!(matches!(
        normal_logsf(f64::MAX, -f64::MAX, 1.0),
        Err(MathError::NonFinite { .. })
    ));
    let preserved_logcdf = normal_logcdf(38.0, 0.0, 1.0).unwrap();
    let preserved_logsf = normal_logsf(-38.0, 0.0, 1.0).unwrap();
    assert!(preserved_logcdf.is_subnormal() && preserved_logcdf.is_sign_negative());
    assert_eq!(preserved_logcdf, preserved_logsf);
    assert_eq!(preserved_logcdf, -normal_sf(38.0, 0.0, 1.0).unwrap());
    assert!(normal_logcdf(-1.8e154, 0.0, 1.0).unwrap().is_finite());
    assert!(matches!(
        normal_logcdf(-1.9e154, 0.0, 1.0),
        Err(MathError::NonFinite { .. })
    ));
    assert!(matches!(
        normal_logpdf(f64::MAX, -f64::MAX, 1.0),
        Err(MathError::NonFinite { .. })
    ));
    for invalid in [(f64::NAN, 0.0, 1.0), (0.0, f64::INFINITY, 1.0)] {
        assert!(matches!(
            normal_pdf(invalid.0, invalid.1, invalid.2),
            Err(MathError::NonFinite { .. })
        ));
        assert!(matches!(
            normal_cdf(invalid.0, invalid.1, invalid.2),
            Err(MathError::NonFinite { .. })
        ));
        assert!(matches!(
            normal_logcdf(invalid.0, invalid.1, invalid.2),
            Err(MathError::NonFinite { .. })
        ));
    }
    for scale in [0.0, -0.0, -1.0] {
        assert!(matches!(
            normal_pdf(0.0, 0.0, scale),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            normal_cdf(0.0, 0.0, scale),
            Err(MathError::DomainError { .. })
        ));
        assert!(matches!(
            normal_logsf(0.0, 0.0, scale),
            Err(MathError::DomainError { .. })
        ));
    }
    for probability in [0.0, 1.0, -1.0, 2.0] {
        assert!(matches!(
            normal_ppf(probability, 0.0, 1.0),
            Err(MathError::DomainError { .. })
        ));
    }
    for log_probability in [-0.0, 0.0, 1.0] {
        assert!(matches!(
            normal_logppf(log_probability, 0.0, 1.0),
            Err(MathError::DomainError { .. })
        ));
    }
    for log_probability in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(
            normal_logppf(log_probability, 0.0, 1.0),
            Err(MathError::NonFinite { .. })
        ));
    }
    assert!(matches!(
        normal_ppf(f64::from_bits(1), 0.0, f64::MAX),
        Err(MathError::NonFinite { .. })
    ));
    assert!(matches!(
        normal_logppf(-f64::MAX, 0.0, f64::MAX),
        Err(MathError::NonFinite { .. })
    ));
}

#[test]
fn normal_logppf_direct_inverse_contract_is_bound() {
    assert_eq!(
        normal_logppf(-std::f64::consts::LN_2, 0.0, 1.0).unwrap(),
        0.0
    );
    assert!(normal_logppf(-800.0, 0.0, 1.0).unwrap() < -39.0);
    assert!(normal_logppf(-f64::from_bits(1), 0.0, 1.0).unwrap() > 38.0);
    assert!(matches!(
        normal_logppf(0.0, 0.0, 1.0),
        Err(MathError::DomainError { .. })
    ));
}
