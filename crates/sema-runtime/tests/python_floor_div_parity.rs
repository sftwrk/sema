//! Differential gate for Python-compatible `//` and `%` semantics (D83).

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn python() -> Option<&'static str> {
    ["python3", "python"].into_iter().find(|bin| {
        Command::new(bin)
            .arg("--version")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    })
}

fn require_python() -> bool {
    std::env::var("SEMA_REQUIRE_PYTHON_PARITY").as_deref() == Ok("1")
}

fn cases(count: usize) -> Vec<(i64, i64)> {
    let mut out = vec![
        (i64::MIN, 1),
        (i64::MAX, -1),
        ((1_i64 << 53) - 1, 7),
        (1_i64 << 53, -7),
        ((1_i64 << 53) + 1, 7),
        (-7, 3),
        (7, -3),
        (-7, -3),
        (7, 3),
    ];
    let mut state = 0x5e6a_2026_0710_u64;
    while out.len() < count {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let a = state as i64;
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let mut b = state as i64;
        if b == 0 || (a == i64::MIN && b == -1) {
            b = 1;
        }
        out.push((a, b));
    }
    out
}

fn pair(json: &str) -> (i64, i64) {
    let values = json
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|value| value.trim().parse::<i64>().unwrap())
        .collect::<Vec<_>>();
    (values[0], values[1])
}

fn float_cases(count: usize) -> Vec<(f64, f64)> {
    let mut out = vec![
        (-7.0, 3.0),
        (7.0, -3.0),
        (-0.0, 3.0),
        (f64::MIN_POSITIVE, 3.0),
        (f64::from_bits(1), 1.0),
        (f64::MAX, 3.0),
    ];
    let mut state = 0x5e6a_2026_0710_u64;
    while out.len() < count {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let a = f64::from_bits(state);
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let b = f64::from_bits(state);
        if a.is_finite() && b.is_finite() && b != 0.0 {
            out.push((a, b));
        }
    }
    out
}

fn float_pair(json: &str) -> (f64, f64) {
    let sema_runtime::Value::List(values) = sema_runtime::parse_json(json).unwrap() else {
        panic!("expected JSON float pair, got {json}");
    };
    let values = values.borrow();
    let [sema_runtime::Value::Float(left), sema_runtime::Value::Float(right)] = values.as_slice()
    else {
        panic!("expected two tagged floats, got {json}");
    };
    (*left, *right)
}

#[test]
fn floor_division_and_modulo_match_python() {
    let Some(python) = python() else {
        assert!(
            !require_python(),
            "pinned Python parity interpreter is required"
        );
        eprintln!("python floor-division parity skipped: no Python interpreter");
        return;
    };
    let count = std::env::var("SEMA_PYTHON_PARITY_CASES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10_000);
    let cases = cases(count.clamp(6, 100_000));
    let input = format!(
        "[{}]",
        cases
            .iter()
            .map(|(a, b)| format!("[{a},{b}]"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut child = Command::new(python)
        .args([
            "-c",
            "import json,sys; print('\\n'.join(f'{a//b},{a%b}' for a,b in json.load(sys.stdin)))",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let expected = String::from_utf8(output.stdout).unwrap();

    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("python_floor_div_parity");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def quotient(item: list[int]) -> list[int] !{}:\n    a = item[0]\n    b = item[1]\n    return [a // b, a % b]\n\ndef remainder(item: list[int]) -> int !{}:\n    return item[0] % item[1]\n\ndef quotient_float(item: list[float]) -> list[float] !{}:\n    a = item[0]\n    b = item[1]\n    return [a // b, a % b]\n\ndef main() -> int !{}:\n    return 0\n",
    )
    .unwrap();
    let mut session = sema_runtime::Session::load(&root).unwrap();
    assert_eq!(
        session
            .call_json("main", "remainder", "[-9223372036854775808,-1]")
            .unwrap()
            .value_json,
        "0"
    );
    assert_eq!(expected.lines().count(), cases.len());
    for ((a, b), expected) in cases.iter().zip(expected.lines()) {
        let got = session
            .call_json("main", "quotient", &format!("[{a},{b}]"))
            .unwrap();
        assert_eq!(
            pair(&got.value_json),
            pair(expected),
            "Python parity for {a} // {b}"
        );
    }

    let cases = float_cases(count.clamp(6, 100_000));
    let input = format!(
        "[{}]",
        cases
            .iter()
            .map(|(a, b)| format!("[{a:?},{b:?}]"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut child = Command::new(python)
        .args([
            "-c",
            "import json,struct,sys; bits=lambda x:int.from_bytes(struct.pack('>d',x),'big'); print('\\n'.join(f'{bits(a//b)},{bits(a%b)}' for a,b in json.load(sys.stdin)))",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let expected = String::from_utf8(output.stdout).unwrap();
    assert_eq!(expected.lines().count(), cases.len());
    for ((a, b), expected) in cases.iter().zip(expected.lines()) {
        let got = session
            .call_json("main", "quotient_float", &format!("[{a:?},{b:?}]"))
            .unwrap();
        let (quotient, remainder) = float_pair(&got.value_json);
        let bits = expected
            .split(',')
            .map(|value| value.parse::<u64>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            quotient.to_bits(),
            bits[0],
            "Python float parity for {a:?} // {b:?}"
        );
        assert_eq!(
            remainder.to_bits(),
            bits[1],
            "Python float parity for {a:?} % {b:?}"
        );
    }
}
