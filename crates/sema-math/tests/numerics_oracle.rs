//! Required SciPy 1.17.1 differential gate for Sema's bounded adaptive
//! Simpson integration and explicit non-stiff Dormand-Prince RK45 kernels.
//! One pinned Python process evaluates the complete deterministic corpus.

use std::ffi::OsString;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, EquationDef};
use sema_core::parser;
use sema_math::{ode_rk45, EvalCtx, MathValue, NumericsError, OdeSolution};

const SCIPY_VERSION: &str = "1.17.1";
const NUMPY_VERSION: &str = "2.4.6";
const ORACLE_TIMEOUT_SECS: u64 = 120;
const RTOL: f64 = 1e-9;
const ATOL: f64 = 1e-12;

const ORACLE_SCRIPT: &str = r#"
import math, sys, warnings
import numpy as np
import scipy
from scipy.integrate import IntegrationWarning, quad, solve_ivp

if scipy.__version__ != "1.17.1" or np.__version__ != "2.4.6":
    raise RuntimeError(f"expected scipy 1.17.1/numpy 2.4.6, got {scipy.__version__}/{np.__version__}")
print(f"SCIPY\t{scipy.__version__}\tNUMPY\t{np.__version__}", flush=True)

for line in sys.stdin:
    p = line.split()
    tag, ident, kind = p[:3]
    v = list(map(float, p[3:]))
    if tag == "I":
        a, b, q = v[0], v[1], v[2:]
        if kind == "poly":
            f = lambda x: q[0] + q[1]*x + q[2]*x*x + q[3]*x*x*x
        elif kind == "trig":
            f = lambda x: q[0]*math.sin(q[1]*x + q[2])
        elif kind == "exp":
            f = lambda x: q[0]*math.exp(q[1]*x)
        elif kind == "sqrt":
            f = lambda x: q[0]*math.sqrt(max(0.0, x-a))
        elif kind == "singular":
            f = lambda x: q[0]/abs(x-q[1])**0.3
        else:
            raise RuntimeError(kind)
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", IntegrationWarning)
            points = [q[1]] if kind == "singular" else None
            value, error = quad(f, a, b, epsabs=1e-12, epsrel=1e-12, limit=500, points=points)
        print(f"I\t{ident}\t{value!r}\t{error!r}", flush=True)
        continue

    t0, t1, q = v[0], v[1], v[2:]
    if kind == "linear":
        rate, y0 = q
        f = lambda t, y: [-rate*y[0]]
        initial = [y0]
    elif kind == "logistic":
        rate, capacity, y0 = q
        f = lambda t, y: [rate*y[0]*(1.0-y[0]/capacity)]
        initial = [y0]
    elif kind == "osc":
        omega, x0, v0 = q
        f = lambda t, y: [y[1], -omega*omega*y[0]]
        initial = [x0, v0]
    elif kind == "pendulum":
        gravity, theta0, velocity0 = q
        f = lambda t, y: [y[1], -gravity*math.sin(y[0])]
        initial = [theta0, velocity0]
    elif kind == "lotka":
        alpha, beta, delta, gamma, x0, y0 = q
        f = lambda t, y: [alpha*y[0]-beta*y[0]*y[1], delta*y[0]*y[1]-gamma*y[1]]
        initial = [x0, y0]
    elif kind == "vdp":
        mu, x0, v0 = q
        f = lambda t, y: [y[1], mu*(1.0-y[0]*y[0])*y[1]-y[0]]
        initial = [x0, v0]
    else:
        raise RuntimeError(kind)
    solution = solve_ivp(f, (t0, t1), initial, method="RK45", rtol=1e-9, atol=1e-12)
    if not solution.success:
        raise RuntimeError(solution.message)
    values = "\t".join(repr(float(x)) for x in solution.y[:, -1])
    print(f"O\t{ident}\t{values}", flush=True)
"#;

#[derive(Clone)]
struct IntegralCase {
    kind: &'static str,
    a: f64,
    b: f64,
    params: Vec<f64>,
    expression: String,
}

#[derive(Clone)]
struct OdeCase {
    kind: &'static str,
    t1: f64,
    params: Vec<f64>,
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

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }
}

fn oracle_python() -> Option<OsString> {
    let mut candidates = ["SEMA_NUMERICS_PYTHON", "SEMA_PYTHON"]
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

fn equation(src: &str) -> EquationDef {
    equations(src)
        .into_iter()
        .next()
        .expect("equation declaration")
}

fn equations(src: &str) -> Vec<EquationDef> {
    parser::parse(src)
        .expect("parse numerical equations")
        .decls
        .into_iter()
        .filter_map(|declaration| match declaration.kind {
            DeclKind::Equation(equation) => Some(*equation),
            _ => None,
        })
        .collect()
}

fn integral(expression: &str, a: f64, b: f64) -> (f64, f64, bool, u32) {
    let source = format!(
        "equation probe() -> f64:\n    return ∫_{{{}}}^{{{}}} {} dx\n",
        number(a),
        number(b),
        expression
    );
    let definition = equation(&source);
    let expression = definition
        .body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expression) => Some(expression),
            _ => None,
        })
        .expect("integral return expression");
    match EvalCtx::new()
        .eval(expression)
        .unwrap_or_else(|error| panic!("{source}: {error}"))
    {
        MathValue::Approx {
            value,
            residual,
            converged,
            method,
            iterations,
        } => {
            assert_eq!(method, "adaptive-simpson");
            (
                value.as_f64().expect("integral scalar"),
                residual,
                converged,
                iterations,
            )
        }
        other => panic!("expected approximate integral, got {other:?}"),
    }
}

fn number(value: f64) -> String {
    if value < 0.0 {
        format!("(0 - {:.12})", -value)
    } else {
        format!("{value:.12}")
    }
}

fn term(coefficient: f64, body: &str) -> String {
    format!("{} * {body}", number(coefficient))
}

fn integration_cases(rng: &mut Rng) -> Vec<IntegralCase> {
    let mut cases = Vec::with_capacity(250);
    for _ in 0..50 {
        let a = rng.between(0.0, 1.0);
        let b = a + rng.between(0.25, 2.0);
        let p = (0..4).map(|_| rng.between(-2.0, 2.0)).collect::<Vec<_>>();
        cases.push(IntegralCase {
            kind: "poly",
            a,
            b,
            expression: format!(
                "{} + {} + {} + {}",
                number(p[0]),
                term(p[1], "x"),
                term(p[2], "x^2"),
                term(p[3], "x^3")
            ),
            params: p,
        });
    }
    for _ in 0..50 {
        let a = rng.between(0.0, 1.0);
        let b = a + rng.between(0.5, 3.0);
        let amplitude = rng.between(0.25, 2.0);
        let frequency = 1.0 + (rng.next() % 40) as f64;
        let phase = rng.between(0.0, 1.0);
        cases.push(IntegralCase {
            kind: "trig",
            a,
            b,
            params: vec![amplitude, frequency, phase],
            expression: format!(
                "{} * sin({} * x + {})",
                number(amplitude),
                number(frequency),
                number(phase)
            ),
        });
    }
    for _ in 0..50 {
        let a = rng.between(0.0, 1.0);
        let b = a + rng.between(0.25, 2.0);
        let amplitude = rng.between(0.25, 2.0);
        let scale = rng.between(-1.5, 1.5);
        cases.push(IntegralCase {
            kind: "exp",
            a,
            b,
            params: vec![amplitude, scale],
            expression: format!("{} * exp({} * x)", number(amplitude), number(scale)),
        });
    }
    for _ in 0..50 {
        let a = rng.between(0.0, 1.0);
        let b = a + rng.between(0.5, 2.0);
        let amplitude = rng.between(0.25, 2.0);
        cases.push(IntegralCase {
            kind: "sqrt",
            a,
            b,
            params: vec![amplitude],
            expression: format!("{} * sqrt(x - {})", number(amplitude), number(a)),
        });
    }
    for _ in 0..50 {
        let a = rng.between(0.0, 1.0);
        let b = a + rng.between(0.75, 2.0);
        let amplitude = rng.between(0.25, 2.0);
        let center = a + (b - a) * rng.between(0.23, 0.77);
        cases.push(IntegralCase {
            kind: "singular",
            a,
            b,
            params: vec![amplitude, center],
            expression: format!("{} / abs(x - {})^(3/10)", number(amplitude), number(center)),
        });
    }
    assert_eq!(cases.len(), 250);
    cases
}

fn ode_cases(rng: &mut Rng) -> Vec<OdeCase> {
    let mut cases = Vec::with_capacity(60);
    for _ in 0..20 {
        cases.push(OdeCase {
            kind: "linear",
            t1: rng.between(0.5, 5.0),
            params: vec![rng.between(0.1, 2.0), rng.between(0.2, 3.0)],
        });
    }
    for _ in 0..10 {
        let capacity = rng.between(2.0, 8.0);
        cases.push(OdeCase {
            kind: "logistic",
            t1: rng.between(0.5, 4.0),
            params: vec![
                rng.between(0.2, 2.0),
                capacity,
                rng.between(0.1, 0.8 * capacity),
            ],
        });
    }
    for _ in 0..10 {
        cases.push(OdeCase {
            kind: "osc",
            t1: rng.between(0.5, 8.0),
            params: vec![
                rng.between(0.2, 3.0),
                rng.between(-2.0, 2.0),
                rng.between(-2.0, 2.0),
            ],
        });
    }
    for _ in 0..10 {
        cases.push(OdeCase {
            kind: "pendulum",
            t1: rng.between(0.5, 5.0),
            params: vec![
                rng.between(0.5, 3.0),
                rng.between(-1.0, 1.0),
                rng.between(-0.5, 0.5),
            ],
        });
    }
    for _ in 0..5 {
        cases.push(OdeCase {
            kind: "lotka",
            t1: rng.between(0.5, 3.0),
            params: vec![
                rng.between(0.5, 1.5),
                rng.between(0.1, 0.5),
                rng.between(0.1, 0.5),
                rng.between(0.5, 1.5),
                rng.between(0.5, 2.0),
                rng.between(0.5, 2.0),
            ],
        });
    }
    for _ in 0..5 {
        cases.push(OdeCase {
            kind: "vdp",
            t1: rng.between(0.5, 5.0),
            params: vec![
                rng.between(0.1, 2.0),
                rng.between(-2.0, 2.0),
                rng.between(-1.0, 1.0),
            ],
        });
    }
    assert_eq!(cases.len(), 60);
    cases
}

fn solve_ode(case: &OdeCase) -> Result<OdeSolution, String> {
    let p = &case.params;
    let (rhs, initial) = match case.kind {
        "linear" => (format!("[(0 - {}) * y[0]]", number(p[0])), vec![p[1]]),
        "logistic" => (
            format!(
                "[{} * y[0] * (1.0 - y[0] / {})]",
                number(p[0]),
                number(p[1])
            ),
            vec![p[2]],
        ),
        "osc" => (
            format!("[y[1], (0 - {} * {}) * y[0]]", number(p[0]), number(p[0])),
            vec![p[1], p[2]],
        ),
        "pendulum" => (
            format!("[y[1], (0 - {}) * sin(y[0])]", number(p[0])),
            vec![p[1], p[2]],
        ),
        "lotka" => (
            format!(
                "[{} * y[0] - {} * y[0] * y[1], {} * y[0] * y[1] - {} * y[1]]",
                number(p[0]),
                number(p[1]),
                number(p[2]),
                number(p[3])
            ),
            vec![p[4], p[5]],
        ),
        "vdp" => (
            format!(
                "[y[1], {} * (1.0 - y[0] * y[0]) * y[1] - y[0]]",
                number(p[0])
            ),
            vec![p[1], p[2]],
        ),
        other => panic!("unknown ODE case {other}"),
    };
    let initial = initial
        .iter()
        .map(|value| number(*value))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        "equation rhs(t, y) -> any:\n    return {rhs}\n\nequation probe() -> any:\n    return ode_rk45(rhs, 0.0, [{initial}], {}, {RTOL}, {ATOL}, 100000)\n",
        number(case.t1)
    );
    let definitions = equations(&source);
    let mut context = EvalCtx::new();
    for definition in &definitions {
        context.register(definition);
    }
    let value = context
        .call("probe", vec![])
        .map_err(|error| error.to_string())?;
    let MathValue::Tuple(mut evidence) = value else {
        return Err("ode_rk45 did not return its evidence tuple".into());
    };
    if evidence.len() != 3 {
        return Err(format!(
            "ode_rk45 returned {} evidence fields",
            evidence.len()
        ));
    }
    let rejected = match evidence.pop().unwrap() {
        MathValue::Int(value) => value as u32,
        other => return Err(format!("rejected-step evidence was {}", other.type_name())),
    };
    let accepted = match evidence.pop().unwrap() {
        MathValue::Int(value) => value as u32,
        other => return Err(format!("accepted-step evidence was {}", other.type_name())),
    };
    let MathValue::Approx {
        value,
        residual,
        converged,
        method,
        iterations,
    } = evidence.pop().unwrap()
    else {
        return Err("ode_rk45 solution did not carry Approx evidence".into());
    };
    if !converged || method != "dormand-prince-rk45" || iterations != accepted + rejected {
        return Err("ode_rk45 Approx evidence is inconsistent".into());
    }
    Ok(OdeSolution {
        y: value
            .as_vector()
            .ok_or_else(|| "ode_rk45 Approx value was not a vector".to_string())?,
        steps_accepted: accepted,
        steps_rejected: rejected,
        max_error_estimate: residual,
    })
}

#[test]
fn scipy_1_17_1_numerics_oracle() {
    let Some(python) = oracle_python() else {
        assert!(
            !require_oracle(),
            "required SciPy oracle unavailable via SEMA_NUMERICS_PYTHON, SEMA_PYTHON, or repository .venv"
        );
        eprintln!("CASCALC-EVIDENCE gate=scipy-numerics SKIP cause=python-oracle-unavailable");
        return;
    };
    let started = Instant::now();
    let mut rng = Rng(0x5C1F_2026_0711);
    let integrations = integration_cases(&mut rng);
    let odes = ode_cases(&mut rng);
    let oracle_started = Instant::now();
    let mut child = Command::new(&python)
        .arg("-c")
        .arg(ORACLE_SCRIPT)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pinned SciPy oracle");
    {
        let mut input = child.stdin.take().expect("oracle stdin");
        for (index, case) in integrations.iter().enumerate() {
            write!(&mut input, "I {index} {} {} {}", case.kind, case.a, case.b).unwrap();
            for value in &case.params {
                write!(&mut input, " {value}").unwrap();
            }
            writeln!(&mut input).unwrap();
        }
        for (index, case) in odes.iter().enumerate() {
            write!(&mut input, "O {index} {} 0 {}", case.kind, case.t1).unwrap();
            for value in &case.params {
                write!(&mut input, " {value}").unwrap();
            }
            writeln!(&mut input).unwrap();
        }
    }
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if oracle_started.elapsed() < Duration::from_secs(ORACLE_TIMEOUT_SECS) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let kill = child.kill();
                let wait = child.wait();
                panic!(
                    "SciPy oracle exceeded hard deadline of {ORACLE_TIMEOUT_SECS}s; kill={kill:?}, wait={wait:?}"
                );
            }
            Err(error) => {
                let kill = child.kill();
                let wait = child.wait();
                panic!("SciPy oracle deadline wait failed: {error}; kill={kill:?}, wait={wait:?}");
            }
        }
    }
    let output = child.wait_with_output().expect("read SciPy oracle");
    assert!(
        output.status.success(),
        "SciPy oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 SciPy output");
    let mut lines = stdout.lines();
    assert_eq!(
        lines.next(),
        Some("SCIPY\t1.17.1\tNUMPY\t2.4.6"),
        "pinned oracle version header"
    );

    let engine_started = Instant::now();
    let mut converged = 0;
    let mut unconverged = 0;
    let mut integration_iterations = 0_u64;
    for (index, case) in integrations.iter().enumerate() {
        let fields = lines
            .next()
            .expect("integration verdict")
            .split('\t')
            .collect::<Vec<_>>();
        assert_eq!(fields[0], "I");
        assert_eq!(fields[1].parse::<usize>().unwrap(), index);
        let reference = fields[2].parse::<f64>().expect("integration reference");
        assert!(fields[3]
            .parse::<f64>()
            .expect("integration oracle error")
            .is_finite());
        let (value, residual, did_converge, iterations) =
            integral(&case.expression, case.a, case.b);
        integration_iterations += u64::from(iterations);
        if did_converge {
            let tolerance = (1e-6 * reference.abs()).max(1e-8);
            assert!(
                (value - reference).abs() <= tolerance,
                "integration {index} {}: {value} != {reference}, residual={residual:e}",
                case.kind
            );
            assert!(
                residual <= 1.000_001e-9,
                "integration {index}: residual={residual:e}"
            );
            converged += 1;
        } else {
            assert!(
                residual > 1e-9,
                "integration {index}: false convergence classification"
            );
            unconverged += 1;
        }
    }
    assert_eq!(converged, 200, "deterministic converged classification");
    assert_eq!(
        unconverged, 50,
        "deterministic honest non-convergence classification"
    );

    let mut ode_components = 0;
    let mut ode_accepted = 0_u64;
    let mut ode_rejected = 0_u64;
    for (index, case) in odes.iter().enumerate() {
        let fields = lines
            .next()
            .expect("ODE verdict")
            .split('\t')
            .collect::<Vec<_>>();
        assert_eq!(fields[0], "O");
        assert_eq!(fields[1].parse::<usize>().unwrap(), index);
        let reference = fields[2..]
            .iter()
            .map(|field| field.parse::<f64>().expect("ODE reference"))
            .collect::<Vec<_>>();
        let solution = solve_ode(case).unwrap_or_else(|error| panic!("ODE {index}: {error}"));
        assert_eq!(solution.y.len(), reference.len());
        assert!(solution.max_error_estimate <= 1.0);
        for (component, (actual, expected)) in solution.y.iter().zip(&reference).enumerate() {
            let tolerance = 1e-9 + 1e-6 * expected.abs();
            assert!(
                (actual - expected).abs() <= tolerance,
                "ODE {index} {} component {component}: {actual} != {expected}",
                case.kind
            );
            ode_components += 1;
        }
        ode_accepted += u64::from(solution.steps_accepted);
        ode_rejected += u64::from(solution.steps_rejected);
    }
    assert!(lines.next().is_none(), "unexpected extra SciPy verdict");
    let engine_ms = engine_started.elapsed().as_millis();
    println!(
        "CASCALC-EVIDENCE gate=scipy-numerics scipy={SCIPY_VERSION} numpy={NUMPY_VERSION} deadline_s={ORACLE_TIMEOUT_SECS} integration_cases={} integration_converged={converged} integration_unconverged={unconverged} ode_cases={} ode_components={ode_components}",
        integrations.len(),
        odes.len()
    );
    println!(
        "CASCALC-TIMING gate=scipy-numerics wall_ms={} engine_ms={engine_ms} integration_iterations={integration_iterations} ode_accepted={ode_accepted} ode_rejected={ode_rejected}",
        started.elapsed().as_millis()
    );
}

#[test]
fn rk45_failures_are_typed_and_bounded() {
    assert!(matches!(
        ode_rk45(|_, _| Ok(vec![]), 0.0, &[1.0], 1.0, RTOL, ATOL, 100),
        Err(NumericsError::Domain { .. })
    ));
    assert!(matches!(
        ode_rk45(|_, _| Ok(vec![f64::NAN]), 0.0, &[1.0], 1.0, RTOL, ATOL, 100),
        Err(NumericsError::Domain { .. })
    ));
    assert!(matches!(
        ode_rk45(
            |_, y| Ok(vec![-1e6 * y[0]]),
            0.0,
            &[1.0],
            10.0,
            1e-12,
            1e-15,
            4
        ),
        Err(NumericsError::Resource { .. })
    ));
}

#[test]
fn oscillatory_simpson_seed_does_not_alias() {
    let mut rng = Rng(0x5C1F_2026_0711);
    let cases = integration_cases(&mut rng);
    let case = &cases[80];
    assert_eq!(case.kind, "trig");
    let amplitude = case.params[0];
    let frequency = case.params[1];
    let phase = case.params[2];
    let reference = amplitude / frequency
        * ((frequency * case.a + phase).cos() - (frequency * case.b + phase).cos());
    let (value, residual, converged, _) = integral(&case.expression, case.a, case.b);
    assert!(converged, "oscillatory regression residual={residual:e}");
    assert!((value - reference).abs() <= 1e-8, "{value} != {reference}");
}
