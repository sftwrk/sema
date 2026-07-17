//! Required SymPy parity gate for Sema's bounded exact polynomial CAS fragment.

use std::ffi::OsString;
use std::fmt;
use std::io::{Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, ToPrimitive, Zero};
use sema_math::{limit_rational, taylor_series_rational, LimitSide, LimitVerdict, Sym};

const REQUIRED_SYMPY: &str = "1.14.0";
const POLYNOMIAL_CASES: usize = 10_000;
const LIMIT_CASES: usize = 500;
const SERIES_CASES: usize = 500;
const CASE_COUNT: usize = POLYNOMIAL_CASES + LIMIT_CASES + SERIES_CASES;
const SEED: u64 = 0xCA5C_A1C0_2026_0711;
const ORACLE_TIMEOUT_SECS: u64 = 600;

const ORACLE_SCRIPT: &str = r#"
import sys
import sympy as sp

x = sp.Symbol("x")
print(f"SYMPY\t{sp.__version__}\tPYTHON\t{sys.version.split()[0]}", flush=True)

def poly(encoded):
    return sum((sp.Rational(value) * x**degree
                for degree, value in enumerate(encoded.split(","))), sp.S.Zero)

def coefficients(expression):
    values = sp.Poly(sp.expand(expression), x, domain=sp.QQ).all_coeffs()[::-1]
    return ",".join(str(value) for value in values)

def factor_signature(expression):
    polynomial = sp.Poly(expression, x, domain=sp.QQ)
    roots = sp.roots(polynomial.as_expr(), x)
    if sum(roots.values()) != 2 or any(root.is_Rational is not True for root in roots):
        raise ValueError(f"expected a split rational quadratic: {polynomial.as_expr()}")
    entries = sorted(((sp.Rational(root), multiplicity)
                      for root, multiplicity in roots.items()), key=lambda item: item[0])
    return f"{polynomial.LC()}|" + ",".join(f"{root}:{multiplicity}"
                                             for root, multiplicity in entries)

def limit_signature(expression, point, side):
    def encode(value):
        if value == sp.oo: return "POS_INF"
        if value == -sp.oo: return "NEG_INF"
        if value.is_Rational is True: return f"FINITE:{value}"
        raise ValueError(f"unsupported limit verdict: {value}")
    if side == "left": return encode(sp.limit(expression, x, point, dir="-"))
    if side == "right": return encode(sp.limit(expression, x, point, dir="+"))
    left = encode(sp.limit(expression, x, point, dir="-"))
    right = encode(sp.limit(expression, x, point, dir="+"))
    return left if left == right else "DNE"

for line in sys.stdin:
    operation, encoded_p, encoded_q, encoded_point, side, encoded_order = line.rstrip("\n").split("|")
    p = poly(encoded_p)
    q = poly(encoded_q)
    if operation == "expand":
        result = p * q
    elif operation == "diff":
        result = sp.diff(p, x)
    elif operation == "subst":
        result = p.subs(x, q)
    elif operation == "factor":
        print(factor_signature(p), flush=True)
        continue
    elif operation == "limit":
        print(limit_signature(p / q, sp.Rational(encoded_point), side), flush=True)
        continue
    elif operation == "series":
        result = sp.series(p / q, x, sp.Rational(encoded_point), int(encoded_order) + 1).removeO()
    else:
        raise ValueError(f"unknown operation: {operation}")
    print(coefficients(result), flush=True)
"#;

#[derive(Debug)]
enum GateFailure {
    OracleMissing {
        searched: &'static str,
    },
    OracleIo {
        stage: &'static str,
        detail: String,
    },
    OracleExit {
        detail: String,
    },
    OracleDeadline {
        seconds: u64,
    },
    OracleProtocol {
        detail: String,
    },
    Kernel {
        case_index: usize,
        operation: &'static str,
        stage: &'static str,
        detail: String,
    },
    Parity {
        case_index: usize,
        operation: &'static str,
        engine: String,
        oracle: String,
    },
}

impl fmt::Display for GateFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OracleMissing { searched } => {
                write!(
                    formatter,
                    "required Python oracle is unavailable: {searched}"
                )
            }
            Self::OracleIo { stage, detail } => {
                write!(formatter, "oracle {stage} failed: {detail}")
            }
            Self::OracleExit { detail } => {
                write!(formatter, "oracle exited unsuccessfully: {detail}")
            }
            Self::OracleDeadline { seconds } => {
                write!(formatter, "oracle exceeded hard deadline of {seconds}s")
            }
            Self::OracleProtocol { detail } => write!(formatter, "oracle protocol error: {detail}"),
            Self::Kernel {
                case_index,
                operation,
                stage,
                detail,
            } => write!(
                formatter,
                "case {case_index} {operation} failed during {stage}: {detail}"
            ),
            Self::Parity {
                case_index,
                operation,
                engine,
                oracle,
            } => write!(
                formatter,
                "case {case_index} {operation} diverged: engine={engine}, oracle={oracle}"
            ),
        }
    }
}

impl std::error::Error for GateFailure {}

fn oracle_python() -> Option<OsString> {
    let mut candidates = ["SEMA_CAS_PYTHON", "SEMA_PYTHON"]
        .into_iter()
        .filter_map(std::env::var_os)
        .collect::<Vec<_>>();
    candidates.push(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.venv/bin/python3")
            .into_os_string(),
    );
    candidates.into_iter().find(|candidate| {
        Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    })
}

fn require_oracle() -> bool {
    std::env::var_os("SEMA_REQUIRE_PYTHON_PARITY").is_some_and(|value| value == "1")
}

#[derive(Clone)]
struct Case {
    operation: &'static str,
    p: Vec<BigRational>,
    q: Vec<BigRational>,
    point: BigRational,
    side: &'static str,
    order: usize,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn rational(&mut self, nonzero: bool) -> BigRational {
        let numerator = loop {
            let value = (self.next() % 19) as i64 - 9;
            if !nonzero || value != 0 {
                break value;
            }
        };
        const DENOMINATORS: [i64; 5] = [1, 2, 3, 5, 7];
        let denominator = DENOMINATORS[(self.next() % DENOMINATORS.len() as u64) as usize];
        BigRational::new(BigInt::from(numerator), BigInt::from(denominator))
    }

    fn polynomial(&mut self, max_degree: usize, binomial: bool) -> Vec<BigRational> {
        let degree = (self.next() % (max_degree + 1) as u64) as usize;
        let mut coefficients = (0..=degree)
            .map(|index| self.rational(index == degree))
            .collect::<Vec<_>>();
        if binomial && degree == 2 {
            coefficients[1] = BigRational::zero();
        }
        coefficients
    }

    fn factorable_quadratic(&mut self, repeated_root: bool) -> Vec<BigRational> {
        let leading = self.rational(true);
        let root_a = self.rational(true);
        let root_b = if repeated_root {
            root_a.clone()
        } else {
            loop {
                let candidate = self.rational(true);
                if candidate != root_a && !(&candidate + &root_a).is_zero() {
                    break candidate;
                }
            }
        };
        let root_sum = &root_a + &root_b;
        vec![
            &leading * &root_a * &root_b,
            -(&leading * root_sum),
            leading,
        ]
    }
}

fn multiply_coefficients(left: &[BigRational], right: &[BigRational]) -> Vec<BigRational> {
    let mut result = vec![BigRational::zero(); left.len() + right.len() - 1];
    for (left_degree, left_value) in left.iter().enumerate() {
        for (right_degree, right_value) in right.iter().enumerate() {
            result[left_degree + right_degree] += left_value * right_value;
        }
    }
    while result.len() > 1 && result.last().is_some_and(Zero::is_zero) {
        result.pop();
    }
    result
}

fn shifted_power(point: &BigRational, exponent: usize) -> Vec<BigRational> {
    let factor = vec![-point, BigRational::one()];
    (0..exponent).fold(vec![BigRational::one()], |value, _| {
        multiply_coefficients(&value, &factor)
    })
}

fn shifted_polynomial(coefficients: &[BigRational], point: &BigRational) -> Vec<BigRational> {
    let mut result = vec![BigRational::zero()];
    for (degree, coefficient) in coefficients.iter().enumerate() {
        let power = shifted_power(point, degree);
        if result.len() < power.len() {
            result.resize(power.len(), BigRational::zero());
        }
        for (index, value) in power.into_iter().enumerate() {
            result[index] += coefficient * value;
        }
    }
    while result.len() > 1 && result.last().is_some_and(Zero::is_zero) {
        result.pop();
    }
    result
}

fn generate_cases() -> Vec<Case> {
    let operations = ["expand", "diff", "subst", "factor"];
    let mut rng = Rng(SEED);
    let mut cases = (0..POLYNOMIAL_CASES)
        .map(|index| {
            let operation = operations[index % operations.len()];
            Case {
                operation,
                p: if operation == "factor" {
                    rng.factorable_quadratic((index / operations.len()) % 2 == 0)
                } else {
                    rng.polynomial(8, false)
                },
                q: rng.polynomial(2, true),
                point: BigRational::zero(),
                side: "both",
                order: 0,
            }
        })
        .collect::<Vec<_>>();
    for index in 0..LIMIT_CASES {
        let point = rng.rational(false);
        let (numerator_order, denominator_order) = match index % 5 {
            0 => (0, 0),
            1 => (1, 1),
            2 => (2, 1),
            3 => (0, 1),
            _ => (0, 2),
        };
        let numerator_scale = rng.rational(true);
        let denominator_scale = rng.rational(true);
        let numerator = shifted_power(&point, numerator_order)
            .into_iter()
            .map(|value| value * &numerator_scale)
            .collect();
        let denominator = shifted_power(&point, denominator_order)
            .into_iter()
            .map(|value| value * &denominator_scale)
            .collect();
        cases.push(Case {
            operation: "limit",
            p: numerator,
            q: denominator,
            point,
            side: ["both", "left", "right"][index % 3],
            order: 0,
        });
    }
    for index in 0..SERIES_CASES {
        let point = rng.rational(false);
        let common = shifted_power(&point, usize::from(index % 3 == 0));
        let numerator = multiply_coefficients(
            &shifted_polynomial(&rng.polynomial(3, false), &point),
            &common,
        );
        let denominator = multiply_coefficients(
            &shifted_polynomial(
                &[BigRational::one(), rng.rational(false), rng.rational(false)],
                &point,
            ),
            &common,
        );
        cases.push(Case {
            operation: "series",
            p: numerator,
            q: denominator,
            point,
            side: "both",
            order: (rng.next() % 9) as usize,
        });
    }
    cases
}

fn encode_coefficients(coefficients: &[BigRational]) -> String {
    coefficients
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn polynomial(coefficients: &[BigRational]) -> Sym {
    let x = Sym::var("x");
    let terms = coefficients
        .iter()
        .enumerate()
        .filter(|(_, coefficient)| !coefficient.is_zero())
        .map(|(degree, coefficient)| {
            if degree == 0 {
                return Sym::Exact(coefficient.clone());
            }
            let power = if degree == 1 {
                x.clone()
            } else {
                Sym::pow(x.clone(), Sym::bigint(BigInt::from(degree)))
            };
            Sym::mul(Sym::Exact(coefficient.clone()), power)
        })
        .collect::<Vec<_>>();
    match terms.len() {
        0 => Sym::int(0),
        1 => terms.into_iter().next().expect("one polynomial term"),
        _ => Sym::Add(terms).simplify(),
    }
}

fn collect_factor_roots(
    value: &Sym,
    multiplicity: usize,
    roots: &mut Vec<(BigRational, usize)>,
) -> Result<(), String> {
    match value {
        Sym::Exact(_) => Ok(()),
        Sym::Mul(factors) => factors
            .iter()
            .try_for_each(|factor| collect_factor_roots(factor, multiplicity, roots)),
        Sym::Pow(base, exponent) => {
            let Sym::Exact(exponent) = &**exponent else {
                return Err("factor exponent is not exact".into());
            };
            if !exponent.denom().is_one() {
                return Err("factor exponent is not an integer".into());
            }
            let power = exponent
                .numer()
                .to_usize()
                .filter(|power| *power > 0)
                .ok_or_else(|| "factor multiplicity is not a positive usize".to_string())?;
            collect_factor_roots(
                base,
                multiplicity
                    .checked_mul(power)
                    .ok_or_else(|| "factor multiplicity overflow".to_string())?,
                roots,
            )
        }
        factor => {
            let coefficients = factor.exact_poly_coeffs("x")?;
            if coefficients.len() != 2 || coefficients[1].is_zero() {
                return Err(format!(
                    "expected a linear factor, received {}",
                    factor.render()
                ));
            }
            roots.push((-&coefficients[0] / &coefficients[1], multiplicity));
            Ok(())
        }
    }
}

fn factor_signature(p: &Sym, leading: &BigRational) -> Result<String, String> {
    let factored = p.factor("x")?;
    if &factored == p {
        return Err("factor returned the expanded input unchanged".into());
    }
    let mut roots = Vec::new();
    collect_factor_roots(&factored, 1, &mut roots)?;
    roots.sort_by(|left, right| left.0.cmp(&right.0));
    let mut groups = Vec::<(BigRational, usize)>::new();
    for (root, multiplicity) in roots {
        if let Some((last_root, last_multiplicity)) = groups.last_mut() {
            if *last_root == root {
                *last_multiplicity = last_multiplicity
                    .checked_add(multiplicity)
                    .ok_or_else(|| "factor multiplicity overflow".to_string())?;
                continue;
            }
        }
        groups.push((root, multiplicity));
    }
    if groups
        .iter()
        .map(|(_, multiplicity)| multiplicity)
        .sum::<usize>()
        != 2
    {
        return Err(format!(
            "expected two linear factors, received {}",
            factored.render()
        ));
    }
    Ok(format!(
        "{leading}|{}",
        groups
            .iter()
            .map(|(root, multiplicity)| format!("{root}:{multiplicity}"))
            .collect::<Vec<_>>()
            .join(",")
    ))
}

fn kernel_verdict(case: &Case, case_index: usize) -> Result<String, GateFailure> {
    let p = polynomial(&case.p);
    if case.operation == "factor" {
        return factor_signature(&p, case.p.last().expect("quadratic leading coefficient"))
            .map_err(|detail| GateFailure::Kernel {
                case_index,
                operation: case.operation,
                stage: "canonical factor structure",
                detail,
            });
    }
    let q = polynomial(&case.q);
    if matches!(case.operation, "limit" | "series") {
        let expression = Sym::div(p, q).map_err(|detail| GateFailure::Kernel {
            case_index,
            operation: case.operation,
            stage: "rational-expression construction",
            detail,
        })?;
        if case.operation == "limit" {
            let side = match case.side {
                "both" => LimitSide::Both,
                "left" => LimitSide::Left,
                "right" => LimitSide::Right,
                side => {
                    return Err(GateFailure::OracleProtocol {
                        detail: format!("unknown generated limit side {side}"),
                    })
                }
            };
            let result = limit_rational(&expression, "x", &case.point, side).map_err(|error| {
                GateFailure::Kernel {
                    case_index,
                    operation: case.operation,
                    stage: "exact rational limit",
                    detail: error.to_string(),
                }
            })?;
            if case.q.len() > 1 && result.conditions.is_empty() {
                return Err(GateFailure::Kernel {
                    case_index,
                    operation: case.operation,
                    stage: "source-domain preservation",
                    detail: "rational denominator condition was discarded".into(),
                });
            }
            return Ok(match result.verdict {
                LimitVerdict::Finite(value) => format!("FINITE:{}", value.render()),
                LimitVerdict::PosInf => "POS_INF".into(),
                LimitVerdict::NegInf => "NEG_INF".into(),
                LimitVerdict::DoesNotExist { .. } => "DNE".into(),
                LimitVerdict::Unknown { reason } => {
                    return Err(GateFailure::Kernel {
                        case_index,
                        operation: case.operation,
                        stage: "exact rational limit",
                        detail: format!("unexpected Unknown verdict: {reason}"),
                    })
                }
            });
        }
        let result =
            taylor_series_rational(&expression, "x", &case.point, case.order).map_err(|error| {
                GateFailure::Kernel {
                    case_index,
                    operation: case.operation,
                    stage: "exact rational series",
                    detail: error.to_string(),
                }
            })?;
        if case.q.len() > 1 && result.conditions.is_empty() {
            return Err(GateFailure::Kernel {
                case_index,
                operation: case.operation,
                stage: "source-domain preservation",
                detail: "rational denominator condition was discarded".into(),
            });
        }
        return result
            .expr
            .exact_poly_coeffs("x")
            .map(|coefficients| encode_coefficients(&coefficients))
            .map_err(|detail| GateFailure::Kernel {
                case_index,
                operation: case.operation,
                stage: "series coefficient extraction",
                detail,
            });
    }
    let expression = match case.operation {
        "expand" => Sym::mul(p.clone(), q)
            .expand()
            .map_err(|detail| GateFailure::Kernel {
                case_index,
                operation: case.operation,
                stage: "expand",
                detail,
            })?,
        "diff" => p.diff("x").map_err(|detail| GateFailure::Kernel {
            case_index,
            operation: case.operation,
            stage: "differentiate",
            detail,
        })?,
        "subst" => p.subst("x", &q),
        operation => {
            return Err(GateFailure::OracleProtocol {
                detail: format!("unknown generated operation {operation}"),
            })
        }
    };
    expression
        .exact_poly_coeffs("x")
        .map(|coefficients| encode_coefficients(&coefficients))
        .map_err(|detail| GateFailure::Kernel {
            case_index,
            operation: case.operation,
            stage: "coefficient extraction",
            detail,
        })
}

fn check_factor_identity(case: &Case, case_index: usize) -> Result<(), GateFailure> {
    let p = polynomial(&case.p);
    let roundtrip = p
        .factor("x")
        .and_then(|value| value.expand())
        .and_then(|value| value.exact_poly_coeffs("x"))
        .map_err(|detail| GateFailure::Kernel {
            case_index,
            operation: case.operation,
            stage: "universal factor identity",
            detail,
        })?;
    let engine = encode_coefficients(&roundtrip);
    let expected = encode_coefficients(&case.p);
    if engine != expected {
        return Err(GateFailure::Parity {
            case_index,
            operation: "factor-identity",
            engine,
            oracle: expected,
        });
    }
    Ok(())
}

fn run_oracle(
    python: OsString,
    payload: String,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), GateFailure> {
    let mut child = Command::new(python)
        .arg("-c")
        .arg(ORACLE_SCRIPT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| GateFailure::OracleIo {
            stage: "spawn",
            detail: error.to_string(),
        })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| GateFailure::OracleProtocol {
            detail: "child stdin was not piped".into(),
        })?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| GateFailure::OracleProtocol {
            detail: "child stdout was not piped".into(),
        })?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| GateFailure::OracleProtocol {
            detail: "child stderr was not piped".into(),
        })?;
    let writer = std::thread::spawn(move || stdin.write_all(payload.as_bytes()));
    let stdout_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).map(|_| bytes)
    });

    enum WaitOutcome {
        Completed(ExitStatus),
        Deadline,
        Failed(String),
    }
    let waiting_started = Instant::now();
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) => break WaitOutcome::Completed(status),
            Ok(None) if waiting_started.elapsed() < Duration::from_secs(ORACLE_TIMEOUT_SECS) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => break WaitOutcome::Deadline,
            Err(error) => break WaitOutcome::Failed(error.to_string()),
        }
    };
    if !matches!(&outcome, WaitOutcome::Completed(_)) {
        let _ = child.kill();
        let _ = child.wait();
    }
    let writer_result = writer.join();
    let stdout_result = stdout_reader.join();
    let stderr_result = stderr_reader.join();
    let status = match outcome {
        WaitOutcome::Completed(status) => status,
        WaitOutcome::Deadline => {
            return Err(GateFailure::OracleDeadline {
                seconds: ORACLE_TIMEOUT_SECS,
            })
        }
        WaitOutcome::Failed(detail) => {
            return Err(GateFailure::OracleIo {
                stage: "deadline wait",
                detail,
            })
        }
    };
    writer_result
        .map_err(|_| GateFailure::OracleProtocol {
            detail: "oracle writer thread panicked".into(),
        })?
        .map_err(|error| GateFailure::OracleIo {
            stage: "stdin write",
            detail: error.to_string(),
        })?;
    let stdout = stdout_result
        .map_err(|_| GateFailure::OracleProtocol {
            detail: "oracle stdout reader thread panicked".into(),
        })?
        .map_err(|error| GateFailure::OracleIo {
            stage: "stdout read",
            detail: error.to_string(),
        })?;
    let stderr = stderr_result
        .map_err(|_| GateFailure::OracleProtocol {
            detail: "oracle stderr reader thread panicked".into(),
        })?
        .map_err(|error| GateFailure::OracleIo {
            stage: "stderr read",
            detail: error.to_string(),
        })?;
    Ok((status, stdout, stderr))
}

#[test]
fn sympy_polynomial_oracle_parity() -> Result<(), GateFailure> {
    let started = Instant::now();
    let Some(python) = oracle_python() else {
        if require_oracle() {
            return Err(GateFailure::OracleMissing {
                searched: "SEMA_CAS_PYTHON, SEMA_PYTHON, and the repository .venv",
            });
        }
        eprintln!(
            "CASCALC-EVIDENCE gate=sympy_polynomial SKIP \
             cause=python-oracle-unavailable"
        );
        return Ok(());
    };
    let cases = generate_cases();
    let mut payload = cases
        .iter()
        .map(|case| {
            format!(
                "{}|{}|{}|{}|{}|{}",
                case.operation,
                encode_coefficients(&case.p),
                encode_coefficients(&case.q),
                case.point,
                case.side,
                case.order,
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    payload.push('\n');
    let (status, stdout, stderr) = run_oracle(python, payload)?;
    if !status.success() {
        return Err(GateFailure::OracleExit {
            detail: String::from_utf8_lossy(&stderr).into_owned(),
        });
    }
    let stdout = String::from_utf8(stdout).map_err(|error| GateFailure::OracleProtocol {
        detail: format!("stdout is not UTF-8: {error}"),
    })?;
    let mut lines = stdout.lines();
    let header = lines.next().ok_or_else(|| GateFailure::OracleProtocol {
        detail: "missing version header".into(),
    })?;
    let expected_header = format!("SYMPY\t{REQUIRED_SYMPY}\tPYTHON\t");
    if !header.starts_with(&expected_header) {
        return Err(GateFailure::OracleProtocol {
            detail: format!("expected {expected_header}*, got {header}"),
        });
    }
    let verdicts = lines.collect::<Vec<_>>();
    if verdicts.len() != CASE_COUNT {
        return Err(GateFailure::OracleProtocol {
            detail: format!(
                "expected {CASE_COUNT} verdicts, received {}",
                verdicts.len()
            ),
        });
    }

    for (case_index, (case, oracle)) in cases.iter().zip(verdicts).enumerate() {
        let engine = kernel_verdict(case, case_index)?;
        if engine != oracle {
            return Err(GateFailure::Parity {
                case_index,
                operation: case.operation,
                engine,
                oracle: oracle.to_string(),
            });
        }
        check_factor_identity(case, case_index)?;
    }

    println!(
        "CASCALC-EVIDENCE gate=sympy_exact cases={CASE_COUNT} seed={SEED:#x} \
         operations=expand:2500,diff:2500,subst:2500,factor:2500 \
         limits={LIMIT_CASES} series={SERIES_CASES} \
         factor_structures=2500 factor_nontrivial=2500 factor_repeated=1250 \
         sympy={REQUIRED_SYMPY} deadline_s={ORACLE_TIMEOUT_SECS} divergences=0 wall_ms={}",
        started.elapsed().as_millis()
    );
    Ok(())
}
