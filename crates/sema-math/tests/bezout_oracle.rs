use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use num_bigint::BigInt;
use num_traits::One;
use sema_math::{
    check_bezout_certificate, produce_bezout_certificate, verify_bezout, ProofResult,
    MAX_BEZOUT_INPUT_BITS,
};

const CASES: usize = 512;
const TIMEOUT: Duration = Duration::from_secs(20);
const ORACLE: &str = r#"
import sympy, sys
assert sympy.__version__ == "1.14.0", sympy.__version__
print(f"SYMPY|{sympy.__version__}")
for line in open(sys.argv[1], encoding="utf-8"):
    left, right = map(int, line.split("|"))
    x, y, gcd = sympy.gcdex(left, right)
    assert left*x + right*y == gcd
    assert gcd == sympy.gcd(left, right)
    print(f"B|{left}|{right}|{x}|{y}|{gcd}")
"#;

fn next(state: &mut u64) -> u64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    state.wrapping_mul(0x2545_f491_4f6c_dd1d)
}

fn corpus() -> Vec<(BigInt, BigInt)> {
    let edge = BigInt::one() << (MAX_BEZOUT_INPUT_BITS - 1);
    let mut pairs = vec![
        (BigInt::from(0), BigInt::from(0)),
        (BigInt::from(0), BigInt::from(7)),
        (BigInt::from(7), BigInt::from(0)),
        (BigInt::from(240), BigInt::from(46)),
        (BigInt::from(-240), BigInt::from(46)),
        (BigInt::from(240), BigInt::from(-46)),
        (-edge.clone(), &edge - 1),
        (edge.clone(), edge - 1),
    ];
    let mut state = 0x4245_5a4f_5554_3236_u64;
    while pairs.len() < CASES {
        pairs.push((
            BigInt::from(next(&mut state) as i64),
            BigInt::from(next(&mut state) as i64),
        ));
    }
    pairs
}

fn python() -> Option<OsString> {
    for variable in ["SEMA_BEZOUT_PYTHON", "SEMA_PYTHON"] {
        if let Some(path) = std::env::var_os(variable) {
            return Some(path);
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3");
    path.is_file().then(|| path.into_os_string())
}

#[test]
fn replayable_bezout_certificates_match_pinned_sympy() {
    let python = python().expect("missing pinned Bézout Python oracle");
    let cases = corpus();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("sema-bezout-{}-{unique}", std::process::id()));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    fs::write(
        &input,
        cases
            .iter()
            .map(|(left, right)| format!("{left}|{right}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();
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
            panic!("SymPy Bézout oracle exceeded {TIMEOUT:?}; reaped with {status}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(
        status.success(),
        "oracle failed: {status}: {}",
        fs::read_to_string(&error).unwrap()
    );
    let rows = fs::read_to_string(&output).unwrap();
    let mut rows = rows.lines();
    assert_eq!(rows.next(), Some("SYMPY|1.14.0"));
    for (expected_left, expected_right) in &cases {
        let mut fields = rows.next().expect("Bézout oracle row").split('|');
        assert_eq!(fields.next(), Some("B"));
        let left = fields.next().unwrap().parse::<BigInt>().unwrap();
        let right = fields.next().unwrap().parse::<BigInt>().unwrap();
        assert_eq!((&left, &right), (expected_left, expected_right));
        let oracle_left = fields.next().unwrap().parse::<BigInt>().unwrap();
        let oracle_right = fields.next().unwrap().parse::<BigInt>().unwrap();
        let oracle_gcd = fields.next().unwrap().parse::<BigInt>().unwrap();
        assert_eq!(&left * oracle_left + &right * oracle_right, oracle_gcd);

        let certificate = produce_bezout_certificate(&left, &right).unwrap();
        assert_eq!(certificate.gcd, oracle_gcd);
        assert_eq!(
            &left * &certificate.left_coefficient + &right * &certificate.right_coefficient,
            oracle_gcd
        );
        assert!(matches!(
            check_bezout_certificate(&left, &right, &certificate).unwrap(),
            ProofResult::ProvedBezout { .. }
        ));
        assert!(matches!(
            verify_bezout(
                &left,
                &right,
                &certificate.gcd,
                &certificate.left_coefficient,
                &certificate.right_coefficient,
            ),
            ProofResult::ProvedBezout { .. }
        ));
        assert!(matches!(
            verify_bezout(
                &left,
                &right,
                &(&certificate.gcd + 1),
                &certificate.left_coefficient,
                &certificate.right_coefficient,
            ),
            ProofResult::Unknown { .. }
        ));
    }
    assert!(rows.next().is_none(), "unexpected extra oracle row");
    println!(
        "BEZOUT-EVIDENCE sympy=1.14.0 cases={} exact_checks={} replay_checks={} divergences=0 wall_ms={}",
        cases.len(),
        cases.len() * 4,
        cases.len(),
        started.elapsed().as_millis()
    );
    for path in [input, output, error] {
        fs::remove_file(path).unwrap();
    }
}
