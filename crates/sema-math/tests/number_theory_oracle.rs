use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use num_bigint::BigInt;
use sema_math::{
    crt, divisor_count, divisors, factorint, is_prime, mobius, mod_inverse, next_prime, prev_prime,
    prime_count, prime_nth, totient, MAX_FACTOR_INPUT, MAX_PRIME_COUNT_INPUT, MAX_PRIME_INDEX,
};

const TIMEOUT: Duration = Duration::from_secs(20);
const FACTOR_CASES: usize = 512;
const INVERSE_CASES: usize = 256;
const CRT_CASES: usize = 256;
const PRIME_CASES: usize = 128;
const ORACLE: &str = r#"
import sympy, sys
from sympy.ntheory.modular import crt
assert sympy.__version__ == "1.14.0", sympy.__version__
print(f"SYMPY|{sympy.__version__}")
for line in open(sys.argv[1], encoding="utf-8"):
    fields = line.strip().split("|")
    if fields[0] == "F":
        n = int(fields[1])
        factors = ",".join(f"{p}:{e}" for p, e in sorted(sympy.factorint(n).items()))
        ds = ",".join(map(str, sympy.divisors(n)))
        previous = sympy.prevprime(n) if n > 2 else "ERR"
        print(f"F|{n}|{int(sympy.isprime(n))}|{factors}|{sympy.nextprime(n)}|{previous}|{sympy.totient(n)}|{sympy.mobius(n)}|{ds}|{sympy.divisor_count(n)}")
    elif fields[0] == "I":
        value, modulus = map(int, fields[1:])
        try:
            result = str(sympy.mod_inverse(value, modulus))
        except ValueError:
            result = "ERR"
        print(f"I|{value}|{modulus}|{result}")
    elif fields[0] == "C":
        moduli = list(map(int, fields[1].split(","))) if fields[1] else []
        residues = list(map(int, fields[2].split(","))) if fields[2] else []
        result = crt(moduli, residues, check=True)
        rendered = "NONE" if result is None else f"{result[0]},{result[1]}"
        print(f"C|{fields[1]}|{fields[2]}|{rendered}")
    elif fields[0] == "P":
        index, value = map(int, fields[1:])
        print(f"P|{index}|{value}|{sympy.prime(index)}|{sympy.primepi(value)}")
    else:
        raise ValueError(fields[0])
"#;

fn corpus() -> Vec<u64> {
    let mut values = vec![1, 2, 3, 4, 97, 65_537, 4_294_967_291, MAX_FACTOR_INPUT];
    let mut state = 0x5345_4d41_4e54_3230_u64;
    while values.len() < FACTOR_CASES {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        values.push((state.wrapping_mul(0x2545_f491_4f6c_dd1d) as u32).max(1) as u64);
    }
    values
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state >> 12;
    *state ^= *state << 25;
    *state ^= *state >> 27;
    state.wrapping_mul(0x2545_f491_4f6c_dd1d)
}

fn gcd(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

fn inverse_corpus() -> Vec<(i64, u64)> {
    let mut state = 0x494e_5645_5253_4531_u64;
    (0..INVERSE_CASES)
        .map(|index| {
            let modulus = next(&mut state) % 100_000 + 2;
            if index % 4 == 0 {
                return (modulus as i64, modulus);
            }
            let mut value = (next(&mut state) % 200_001) as i64 - 100_000;
            while gcd(value.unsigned_abs(), modulus) != 1 {
                value += 1;
            }
            (value, modulus)
        })
        .collect()
}

fn crt_corpus() -> Vec<(Vec<i64>, Vec<i64>)> {
    let mut state = 0x4352_5420_5345_4d41_u64;
    (0..CRT_CASES)
        .map(|index| {
            let hidden = (next(&mut state) % 2_000_001) as i64 - 1_000_000;
            if index % 4 == 0 {
                return (
                    vec![6, 8],
                    vec![hidden.rem_euclid(6), (hidden + 1).rem_euclid(8)],
                );
            }
            let count = (next(&mut state) % 3 + 2) as usize;
            let moduli = (0..count)
                .map(|_| (next(&mut state) % 999 + 2) as i64)
                .collect::<Vec<_>>();
            let residues = moduli
                .iter()
                .map(|modulus| hidden.rem_euclid(*modulus))
                .collect();
            (moduli, residues)
        })
        .collect()
}

fn prime_corpus() -> Vec<(u64, u64)> {
    let mut cases = vec![
        (1, 0),
        (2, 1),
        (5, 2),
        (6, 3),
        (25, 100),
        (100, 541),
        (1_000, 10_000),
        (10_000, 1_000_000),
        (MAX_PRIME_INDEX, MAX_PRIME_COUNT_INPUT),
    ];
    let mut state = 0x5052_494d_4520_5049_u64;
    while cases.len() < PRIME_CASES {
        cases.push((
            next(&mut state) % MAX_PRIME_INDEX + 1,
            next(&mut state) % (MAX_PRIME_COUNT_INPUT + 1),
        ));
    }
    cases
}

fn python() -> Option<OsString> {
    for variable in ["SEMA_NUMBER_THEORY_PYTHON", "SEMA_PYTHON"] {
        if let Some(path) = std::env::var_os(variable) {
            return Some(path);
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3");
    path.is_file().then(|| path.into_os_string())
}

#[test]
fn bounded_number_theory_matches_pinned_sympy() {
    let python = python().expect("missing pinned number-theory Python oracle");
    let factor_cases = corpus();
    let inverse_cases = inverse_corpus();
    let crt_cases = crt_corpus();
    let prime_cases = prime_corpus();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "sema-number-theory-{}-{unique}",
        std::process::id()
    ));
    let input = root.with_extension("input");
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let mut payload = factor_cases
        .iter()
        .map(|value| format!("F|{value}"))
        .collect::<Vec<_>>();
    payload.extend(
        inverse_cases
            .iter()
            .map(|(value, modulus)| format!("I|{value}|{modulus}")),
    );
    payload.extend(
        crt_cases
            .iter()
            .map(|(moduli, residues)| format!("C|{}|{}", comma_join(moduli), comma_join(residues))),
    );
    payload.extend(
        prime_cases
            .iter()
            .map(|(index, value)| format!("P|{index}|{value}")),
    );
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
            panic!("SymPy number-theory oracle exceeded {TIMEOUT:?}; reaped with {status}");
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
    for expected_n in &factor_cases {
        let row = rows.next().expect("factor oracle row");
        let mut fields = row.split('|');
        assert_eq!(fields.next(), Some("F"));
        let n: u64 = fields.next().unwrap().parse().unwrap();
        assert_eq!(n, *expected_n);
        let prime = fields.next().unwrap() == "1";
        let expected = fields
            .next()
            .unwrap()
            .split(',')
            .filter(|item| !item.is_empty())
            .map(|item| {
                let (p, e) = item.split_once(':').unwrap();
                (p.parse().unwrap(), e.parse().unwrap())
            })
            .collect::<Vec<(u64, u32)>>();
        assert_eq!(is_prime(&BigInt::from(n)).unwrap(), prime, "n={n}");
        assert_eq!(factorint(&BigInt::from(n)).unwrap(), expected, "n={n}");
        let expected_next = fields.next().unwrap().parse::<u64>().unwrap();
        if expected_next > MAX_FACTOR_INPUT {
            assert!(matches!(
                next_prime(&BigInt::from(n)),
                Err(sema_math::MathError::NotImplemented { .. })
            ));
        } else {
            assert_eq!(
                next_prime(&BigInt::from(n)).unwrap(),
                BigInt::from(expected_next),
                "n={n}"
            );
        }
        let expected_previous = fields.next().unwrap();
        if expected_previous == "ERR" {
            assert!(matches!(
                prev_prime(&BigInt::from(n)),
                Err(sema_math::MathError::DomainError { .. })
            ));
        } else {
            assert_eq!(
                prev_prime(&BigInt::from(n)).unwrap().to_string(),
                expected_previous,
                "n={n}"
            );
        }
        assert_eq!(
            totient(&BigInt::from(n)).unwrap().to_string(),
            fields.next().unwrap(),
            "n={n}"
        );
        assert_eq!(
            mobius(&BigInt::from(n)).unwrap().to_string(),
            fields.next().unwrap(),
            "n={n}"
        );
        let expected_divisors = fields
            .next()
            .unwrap()
            .split(',')
            .map(|value| value.parse().unwrap())
            .collect::<Vec<u64>>();
        assert_eq!(
            divisors(&BigInt::from(n)).unwrap(),
            expected_divisors,
            "n={n}"
        );
        assert_eq!(
            divisor_count(&BigInt::from(n)).unwrap().to_string(),
            fields.next().unwrap(),
            "n={n}"
        );
    }
    for (expected_value, expected_modulus) in &inverse_cases {
        let mut fields = rows.next().expect("inverse oracle row").split('|');
        assert_eq!(fields.next(), Some("I"));
        assert_eq!(
            fields.next().unwrap().parse::<i64>().unwrap(),
            *expected_value
        );
        assert_eq!(
            fields.next().unwrap().parse::<u64>().unwrap(),
            *expected_modulus
        );
        let oracle = fields.next().unwrap();
        let actual = mod_inverse(
            &BigInt::from(*expected_value),
            &BigInt::from(*expected_modulus),
        );
        if oracle == "ERR" {
            assert!(matches!(
                actual,
                Err(sema_math::MathError::DomainError { .. })
            ));
        } else {
            assert_eq!(actual.unwrap().to_string(), oracle);
        }
    }
    for (expected_moduli, expected_residues) in &crt_cases {
        let mut fields = rows.next().expect("CRT oracle row").split('|');
        let expected_moduli_csv = comma_join(expected_moduli);
        let expected_residues_csv = comma_join(expected_residues);
        assert_eq!(fields.next(), Some("C"));
        assert_eq!(fields.next(), Some(expected_moduli_csv.as_str()));
        assert_eq!(fields.next(), Some(expected_residues_csv.as_str()));
        let oracle = fields.next().unwrap();
        let moduli = expected_moduli
            .iter()
            .map(|value| BigInt::from(*value))
            .collect::<Vec<_>>();
        let residues = expected_residues
            .iter()
            .map(|value| BigInt::from(*value))
            .collect::<Vec<_>>();
        let actual = crt(&moduli, &residues);
        if oracle == "NONE" {
            assert!(matches!(
                actual,
                Err(sema_math::MathError::DomainError { .. })
            ));
        } else {
            let (solution, modulus) = actual.unwrap();
            assert_eq!(format!("{solution},{modulus}"), oracle);
        }
    }
    for (expected_index, expected_value) in &prime_cases {
        let mut fields = rows.next().expect("prime oracle row").split('|');
        assert_eq!(fields.next(), Some("P"));
        assert_eq!(
            fields.next().unwrap().parse::<u64>().unwrap(),
            *expected_index
        );
        assert_eq!(
            fields.next().unwrap().parse::<u64>().unwrap(),
            *expected_value
        );
        assert_eq!(
            prime_nth(&BigInt::from(*expected_index))
                .unwrap()
                .to_string(),
            fields.next().unwrap()
        );
        assert_eq!(
            prime_count(&BigInt::from(*expected_value))
                .unwrap()
                .to_string(),
            fields.next().unwrap()
        );
    }
    assert!(rows.next().is_none(), "unexpected extra oracle row");
    println!(
        "NUMBER-THEORY-EVIDENCE sympy=1.14.0 arithmetic_cases={} inverse_cases={} crt_cases={} prime_cases={} input_cases={} exact_checks={} divergences=0 wall_ms={}",
        factor_cases.len(),
        inverse_cases.len(),
        crt_cases.len(),
        prime_cases.len(),
        factor_cases.len() + inverse_cases.len() + crt_cases.len() + prime_cases.len(),
        factor_cases.len() * 8 + inverse_cases.len() + crt_cases.len() + prime_cases.len() * 2,
        started.elapsed().as_millis()
    );
    for path in [input, output, error] {
        fs::remove_file(path).unwrap();
    }
}

fn comma_join(values: &[i64]) -> String {
    values
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",")
}
