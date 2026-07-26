use std::ffi::OsString;
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_math::{
    dae_backward_euler, heat_crank_nicolson, ode_backward_euler, poisson_dirichlet, wave_leapfrog,
};

mod common;

const CASES: usize = 16;
const TIMEOUT: Duration = Duration::from_secs(60);
const ORACLE: &str = r#"
import numpy as np
import scipy
from scipy import integrate, linalg
assert np.__version__ == "2.4.6", np.__version__
assert scipy.__version__ == "1.17.1", scipy.__version__
print(f"NUMPY|{np.__version__}|SCIPY|{scipy.__version__}")

def emit(kind, index, values):
    print(kind + "|" + str(index) + "|" + ",".join(f"{float(value):.17g}" for value in values))

for index in range(16):
    rate = 10.0 ** (1 + index % 4)
    final_time = 0.1 + 0.05 * (index % 10)
    stiff = integrate.solve_ivp(
        lambda t, y: [-rate * (y[0] - np.cos(t)) - np.sin(t)],
        (0.0, final_time), [1.0], method="Radau", rtol=1e-11, atol=1e-13,
    )
    assert stiff.success
    emit("S", index, [stiff.y[0, -1]])

for index in range(16):
    rate = 0.5 + 0.1 * index
    final_time = 0.2 + 0.03 * (index % 8)
    reduced = integrate.solve_ivp(
        lambda t, y: [-rate * y[0]], (0.0, final_time), [1.0],
        method="Radau", rtol=1e-12, atol=1e-14,
    )
    assert reduced.success
    x = reduced.y[0, -1]
    emit("D", index, [x, x * x])

for index in range(16):
    intervals = 8 + 4 * (index % 4)
    count = intervals - 1
    source = 0.5 + 0.1 * index
    left = 0.05 * (index % 3)
    right = -0.03 * (index % 4)
    dx = 1.0 / intervals
    rhs = np.full(count, dx * dx * source)
    rhs[0] += left
    rhs[-1] += right
    bands = np.zeros((3, count))
    bands[0, 1:] = -1.0
    bands[1, :] = 2.0
    bands[2, :-1] = -1.0
    interior = linalg.solve_banded((1, 1), bands, rhs)
    emit("P", index, np.concatenate(([left], interior, [right])))

for index in range(16):
    intervals = 8 + 4 * (index % 4)
    dx = 1.0 / intervals
    diffusivity = 0.05 + 0.01 * (index % 5)
    dt = 0.0005 * (1 + index % 3)
    steps = 20 + index
    state = np.sin(np.pi * np.arange(intervals + 1) / intervals)
    ratio = diffusivity * dt / (dx * dx)
    count = intervals - 1
    bands = np.zeros((3, count))
    bands[0, 1:] = -0.5 * ratio
    bands[1, :] = 1.0 + ratio
    bands[2, :-1] = -0.5 * ratio
    for _ in range(steps):
        rhs = (1.0 - ratio) * state[1:-1] + 0.5 * ratio * (state[:-2] + state[2:])
        state[1:-1] = linalg.solve_banded((1, 1), bands, rhs)
    emit("H", index, state)

for index in range(16):
    intervals = 8 + 4 * (index % 4)
    dx = 1.0 / intervals
    speed = 0.5 + 0.05 * (index % 4)
    dt = 0.2 * dx / speed
    steps = 20 + index
    initial = np.sin(np.pi * np.arange(intervals + 1) / intervals)
    previous = initial.copy()
    ratio = (speed * dt / dx) ** 2
    current = initial.copy()
    current[1:-1] = initial[1:-1] + 0.5 * ratio * (initial[:-2] - 2 * initial[1:-1] + initial[2:])
    for _ in range(1, steps):
        next_state = np.zeros_like(initial)
        next_state[1:-1] = 2 * current[1:-1] - previous[1:-1] + ratio * (current[:-2] - 2 * current[1:-1] + current[2:])
        previous, current = current, next_state
    emit("W", index, current)
"#;

fn python() -> Option<OsString> {
    common::oracle_python_or_explain(None, &["numpy", "scipy"])
}

fn vector(text: &str) -> Vec<f64> {
    text.split(',')
        .map(|value| value.parse::<f64>().unwrap())
        .collect()
}

fn assert_vector(kind: &str, index: usize, actual: &[f64], expected: &[f64], tolerance: f64) {
    assert_eq!(actual.len(), expected.len(), "{kind} case {index}");
    for (position, (&actual, &expected)) in actual.iter().zip(expected).enumerate() {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{kind} case={index} position={position} actual={actual:.17e} expected={expected:.17e}"
        );
    }
}

#[test]
fn bounded_stiff_ode_dae_and_pde_match_pinned_scipy() {
    let Some(python) = python() else {
        // Unconfigured oracle: `oracle_python_or_explain` already printed the
        // cause, so skip rather than fail. A CONFIGURED-but-unusable
        // interpreter panics inside that helper and never reaches here.
        return;
    };
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "sema-differential-equations-{}-{unique}",
        std::process::id()
    ));
    let output = root.with_extension("output");
    let error = root.with_extension("error");
    let mut child = Command::new(&python)
        .args(["-c", ORACLE])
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
            panic!("differential oracle exceeded {TIMEOUT:?}; reaped with {status}");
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

    for index in 0..CASES {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0], "S");
        assert_eq!(fields[1].parse::<usize>().unwrap(), index);
        let expected = fields[2].parse::<f64>().unwrap();
        let rate = 10.0_f64.powi(1 + (index % 4) as i32);
        let final_time = 0.1 + 0.05 * (index % 10) as f64;
        let actual = ode_backward_euler(
            |time, state| Ok(vec![-rate * (state[0] - time.cos()) - time.sin()]),
            0.0,
            &[1.0],
            final_time,
            1e-5,
            1e-8,
            100_000,
        )
        .unwrap();
        assert!((actual.y[0] - expected).abs() <= 8e-4, "stiff case {index}");
        outcomes += 1;
    }

    for index in 0..CASES {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0], "D");
        assert_eq!(fields[1].parse::<usize>().unwrap(), index);
        let expected = vector(fields[2]);
        let rate = 0.5 + 0.1 * index as f64;
        let final_time = 0.2 + 0.03 * (index % 8) as f64;
        let actual = dae_backward_euler(
            |_, state, derivative| {
                Ok(vec![
                    derivative[0] + rate * state[0],
                    state[1] - state[0] * state[0],
                ])
            },
            0.0,
            &[1.0, 1.0],
            &[-rate, -2.0 * rate],
            final_time,
            1e-5,
            1e-8,
            100_000,
        )
        .unwrap();
        assert_vector("DAE", index, &actual.y, &expected, 9e-4);
        outcomes += actual.y.len();
    }

    for index in 0..CASES {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0], "P");
        assert_eq!(fields[1].parse::<usize>().unwrap(), index);
        let expected = vector(fields[2]);
        let intervals = 8 + 4 * (index % 4);
        let source = 0.5 + 0.1 * index as f64;
        let left = 0.05 * (index % 3) as f64;
        let right = -0.03 * (index % 4) as f64;
        let actual =
            poisson_dirichlet(&vec![source; intervals - 1], 0.0, 1.0, left, right).unwrap();
        assert_vector("Poisson", index, &actual.values, &expected, 2e-13);
        outcomes += actual.values.len();
    }

    for index in 0..CASES {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0], "H");
        assert_eq!(fields[1].parse::<usize>().unwrap(), index);
        let expected = vector(fields[2]);
        let intervals = 8 + 4 * (index % 4);
        let dx = 1.0 / intervals as f64;
        let diffusivity = 0.05 + 0.01 * (index % 5) as f64;
        let dt = 0.0005 * (1 + index % 3) as f64;
        let steps = 20 + index;
        let initial = (0..=intervals)
            .map(|point| (std::f64::consts::PI * point as f64 / intervals as f64).sin())
            .collect::<Vec<_>>();
        let actual = heat_crank_nicolson(&initial, diffusivity, dx, dt, steps, 0.0, 0.0).unwrap();
        assert_vector("Heat", index, &actual.values, &expected, 3e-13);
        outcomes += actual.values.len();
    }

    for index in 0..CASES {
        let fields = rows.next().unwrap().split('|').collect::<Vec<_>>();
        assert_eq!(fields[0], "W");
        assert_eq!(fields[1].parse::<usize>().unwrap(), index);
        let expected = vector(fields[2]);
        let intervals = 8 + 4 * (index % 4);
        let dx = 1.0 / intervals as f64;
        let speed = 0.5 + 0.05 * (index % 4) as f64;
        let dt = 0.2 * dx / speed;
        let steps = 20 + index;
        let initial = (0..=intervals)
            .map(|point| (std::f64::consts::PI * point as f64 / intervals as f64).sin())
            .collect::<Vec<_>>();
        let actual = wave_leapfrog(
            &initial,
            &vec![0.0; initial.len()],
            speed,
            dx,
            dt,
            steps,
            0.0,
            0.0,
        )
        .unwrap();
        assert_vector("Wave", index, &actual.values, &expected, 3e-13);
        outcomes += actual.values.len();
    }
    assert!(rows.next().is_none());
    for path in [&output, &error] {
        fs::remove_file(path).unwrap();
    }
    println!(
        "DIFFERENTIAL-EQUATION-EVIDENCE numpy=2.4.6 scipy=1.17.1 cases={} outcomes={outcomes} divergences=0 wall_ms={}",
        CASES * 5,
        started.elapsed().as_millis()
    );
}
