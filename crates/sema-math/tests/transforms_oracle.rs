use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    autocorrelation_value, dft_value, fft_value, haar_wavelet_value, hilbert_transform_value,
    ifft_value, stft_value, Complex64, MathValue,
};

mod common;

const CASES: usize = 128;
const TIMEOUT: Duration = Duration::from_secs(30);
const ORACLE: &str = r#"
import math, sys
import numpy as np
import scipy
from scipy.signal import hilbert
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
print(f"NUMPY|{np.__version__}|SCIPY|{scipy.__version__}")

def encode(values):
    return ";".join(f"{float(value.real):.17g},{float(value.imag):.17g}" for value in np.asarray(values).flat)

def haar(values, levels):
    result = values.astype(np.complex128)
    active = len(result)
    scale = 1 / math.sqrt(2)
    for _ in range(levels):
        half = active // 2
        scratch = result.copy()
        scratch[:half] = (result[:active:2] + result[1:active:2]) * scale
        scratch[half:active] = (result[:active:2] - result[1:active:2]) * scale
        result[:active] = scratch[:active]
        active = half
    return result

for line in open(sys.argv[1], encoding="utf-8"):
    case, window, hop, levels, payload = line.strip().split("|")
    values = np.array([float(value) for value in payload.split(",")], dtype=np.float64)
    spectrum = np.fft.fft(values)
    inverse = np.fft.ifft(spectrum)
    autocorrelation = np.correlate(values, values, mode="full")
    analytic = hilbert(values)
    window = int(window)
    hop = int(hop)
    weights = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(window) / window) if window > 1 else np.ones(1)
    frames = np.stack([
        np.fft.fft(values[start:start + window] * weights)
        for start in range(0, len(values) - window + 1, hop)
    ])
    wavelet = haar(values, int(levels)) if int(levels) else np.array([], dtype=np.complex128)
    print("|".join([case, encode(spectrum), encode(inverse), encode(autocorrelation), encode(analytic), encode(frames), encode(wavelet)]))
"#;

struct Case {
    values: Vec<f64>,
    window: usize,
    hop: usize,
    levels: usize,
}

fn next(state: &mut u64) -> f64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    ((*state).wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1_u64 << 53) as f64
}

fn corpus() -> Vec<Case> {
    let mut state = 0x5452_414e_5346_4f52_u64;
    (0..CASES)
        .map(|index| {
            let len = index % 63 + 2;
            let scale = 10_f64.powi((index % 7) as i32 - 3);
            let values = (0..len)
                .map(|position| {
                    if (position + index) % 17 == 0 {
                        0.0
                    } else {
                        (next(&mut state) - 0.5) * 20.0 * scale
                    }
                })
                .collect::<Vec<_>>();
            let window = len.min(8);
            let hop = (window / 2).max(1);
            let levels = len
                .is_power_of_two()
                .then(|| len.ilog2().min(3) as usize)
                .unwrap_or(0);
            Case {
                values,
                window,
                hop,
                levels,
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

fn parse_complex(values: &str) -> Vec<Complex64> {
    if values.is_empty() {
        return Vec::new();
    }
    values
        .split(';')
        .map(|value| {
            let (real, imag) = value.split_once(',').unwrap();
            Complex64::new(real.parse().unwrap(), imag.parse().unwrap()).unwrap()
        })
        .collect()
}

fn complex_vector(value: MathValue) -> Vec<Complex64> {
    let MathValue::ComplexVector(values) = value else {
        panic!("expected complex vector")
    };
    values
}

fn compare(
    case: usize,
    operation: &str,
    actual: &[Complex64],
    expected: &[Complex64],
    input: &[f64],
) -> usize {
    assert_eq!(
        actual.len(),
        expected.len(),
        "case={case} operation={operation}"
    );
    let input_scale = input.iter().map(|value| value.abs()).sum::<f64>().max(1.0);
    for (position, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        let output_scale = expected.real().abs().max(expected.imag().abs()).max(1.0);
        let tolerance = 256.0 * f64::EPSILON * input.len() as f64 * input_scale.max(output_scale);
        assert!(
            (actual.real() - expected.real()).abs() <= tolerance
                && (actual.imag() - expected.imag()).abs() <= tolerance,
            "case={case} operation={operation} position={position} actual={actual:?} expected={expected:?} tolerance={tolerance:.3e}"
        );
    }
    actual.len()
}

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy", "scipy"])
}

#[test]
fn bounded_transforms_match_pinned_numpy_and_scipy() {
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
    let root =
        std::env::temp_dir().join(format!("sema-transforms-{}-{unique}", std::process::id()));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let payload = corpus
        .iter()
        .enumerate()
        .map(|(index, case)| {
            format!(
                "{index}|{}|{}|{}|{}",
                case.window,
                case.hop,
                case.levels,
                render(&case.values)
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
            panic!("transform oracle exceeded {TIMEOUT:?}; reaped with {status}");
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
        let row = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(row[0].parse::<usize>().unwrap(), index);
        let input = MathValue::Vector(case.values.clone());
        let direct = complex_vector(dft_value(&input).unwrap());
        outcomes += compare(index, "dft", &direct, &parse_complex(row[1]), &case.values);
        let spectrum = complex_vector(fft_value(&input).unwrap());
        outcomes += compare(
            index,
            "fft",
            &spectrum,
            &parse_complex(row[1]),
            &case.values,
        );
        let inverse = complex_vector(ifft_value(&MathValue::ComplexVector(spectrum)).unwrap());
        outcomes += compare(
            index,
            "ifft",
            &inverse,
            &parse_complex(row[2]),
            &case.values,
        );
        let autocorrelation = complex_vector(autocorrelation_value(&input).unwrap());
        outcomes += compare(
            index,
            "autocorrelation",
            &autocorrelation,
            &parse_complex(row[3]),
            &case.values,
        );
        let analytic = complex_vector(hilbert_transform_value(&input).unwrap());
        outcomes += compare(
            index,
            "hilbert",
            &analytic,
            &parse_complex(row[4]),
            &case.values,
        );
        let MathValue::ComplexMatrix { data: frames, .. } =
            stft_value(&input, case.window, case.hop).unwrap()
        else {
            panic!("expected complex STFT matrix")
        };
        outcomes += compare(index, "stft", &frames, &parse_complex(row[5]), &case.values);
        if case.levels != 0 {
            let MathValue::Vector(actual) = haar_wavelet_value(&input, case.levels).unwrap() else {
                panic!("expected real Haar output")
            };
            let actual = actual
                .into_iter()
                .map(|value| Complex64::from_real(value).unwrap())
                .collect::<Vec<_>>();
            outcomes += compare(
                index,
                "wavelet",
                &actual,
                &parse_complex(row[6]),
                &case.values,
            );
        }
    }
    assert!(rows.next().is_none());
    let expected_outcomes = corpus
        .iter()
        .map(|case| {
            let len = case.values.len();
            let frames = 1 + (len - case.window) / case.hop;
            6 * len - 1 + frames * case.window + usize::from(case.levels != 0) * len
        })
        .sum::<usize>();
    assert_eq!(outcomes, expected_outcomes);
    for path in [&input, &output, &error] {
        fs::remove_file(path).unwrap();
    }
    println!(
        "TRANSFORM-EVIDENCE numpy=2.4.6 scipy=1.17.1 cases={CASES} outcomes={outcomes} divergences=0 wall_ms={}",
        started.elapsed().as_millis()
    );
}
