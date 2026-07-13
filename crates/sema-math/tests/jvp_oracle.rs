//! Upstream-first public JVP parity against pinned PyTorch 2.12.1.

use std::ffi::OsString;
use std::fs::File;
use std::io::Write;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, EquationDef};
use sema_core::parser;
use sema_math::{EvalCtx, MathError, MathValue};

const CASES: usize = 256;
const SEED: u64 = 0x5345_4D41_4A56_5031;
const TIMEOUT: Duration = Duration::from_secs(20);
const PINNED_TORCH: &str = "2.12.1";

const ORACLE: &str = r#"
import math,sys,time
started=time.perf_counter()
import torch
if torch.__version__.split("+", 1)[0] != "2.12.1":
    raise SystemExit(f"expected PyTorch 2.12.1, got {torch.__version__}")
print("TORCH\t"+torch.__version__+"\t"+sys.executable,flush=True)
for line in open(sys.argv[1],encoding="utf-8"):
    case,points,tangent,source=line.rstrip("\n").split("\t",3)
    try:
        x=torch.tensor([float(v) for v in points.split(",")],dtype=torch.float64)
        v=torch.tensor([float(v) for v in tangent.split(",")],dtype=torch.float64)
        def function(x): return eval(source,{"torch":torch},{"x":x})
        _,result=torch.autograd.functional.jvp(function,x,v,strict=True)
        if not torch.isfinite(result).all().item(): raise ValueError("non-finite")
        print(case+"\tOK\t"+",".join(format(v,".17g") for v in result.tolist()),flush=True)
    except Exception as error:
        print(case+"\tERROR\t"+(type(error).__name__+":"+str(error)).replace("\t"," "),flush=True)
print("TIMING\t"+format(time.perf_counter()-started,".9f"),flush=True)
"#;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn signed(&mut self) -> f64 {
        2.0 * (self.next() >> 11) as f64 / (1_u64 << 53) as f64 - 1.0
    }
}

struct Case {
    points: Vec<f64>,
    tangent: Vec<f64>,
    sema_target: String,
    torch_target: String,
    outputs: usize,
}

fn corpus() -> Vec<Case> {
    let mut rng = SplitMix64(SEED);
    (0..CASES)
        .map(|case| {
            let inputs = 1 + case % 4;
            let outputs = 1 + (case / 4) % 4;
            let points = (0..inputs).map(|_| rng.signed()).collect::<Vec<_>>();
            let tangent = (0..inputs).map(|_| rng.signed()).collect::<Vec<_>>();
            let sema_anchor = (0..inputs)
                .map(|input| format!("0.01*x{input}"))
                .collect::<Vec<_>>()
                .join(" + ");
            let torch_anchor = (0..inputs)
                .map(|input| format!("0.01*x[{input}]"))
                .collect::<Vec<_>>()
                .join(" + ");
            let sema = (0..outputs)
                .map(|output| {
                    let a = (case + output) % inputs;
                    let b = (case + 2 * output + 1) % inputs;
                    let c = (case + 3 * output + 2) % inputs;
                    format!("sin(x{a}) + x{b}*x{c} + exp(0.1*x{a}) + {sema_anchor}")
                })
                .collect::<Vec<_>>();
            let torch = (0..outputs)
                .map(|output| {
                    let a = (case + output) % inputs;
                    let b = (case + 2 * output + 1) % inputs;
                    let c = (case + 3 * output + 2) % inputs;
                    format!("torch.sin(x[{a}]) + x[{b}]*x[{c}] + torch.exp(0.1*x[{a}]) + {torch_anchor}")
                })
                .collect::<Vec<_>>();
            Case {
                points,
                tangent,
                sema_target: if outputs == 1 {
                    sema[0].clone()
                } else {
                    format!("[{}]", sema.join(", "))
                },
                torch_target: format!("torch.stack([{}])", torch.join(",")),
                outputs,
            }
        })
        .collect()
}

fn python() -> Option<OsString> {
    for variable in ["SEMA_AD_PYTHON", "SEMA_PYTHON"] {
        if let Some(path) = std::env::var_os(variable) {
            return Some(path);
        }
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3");
    path.is_file().then(|| path.into_os_string())
}

fn csv(values: &[f64]) -> String {
    values
        .iter()
        .map(|value| format!("{value:.17}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn run_oracle(python: &OsString, cases: &[Case]) -> (String, Duration) {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = std::env::temp_dir().join(format!("sema-jvp-{}-{unique}", std::process::id()));
    let input_path = base.with_extension("input");
    let output_path = base.with_extension("output");
    let error_path = base.with_extension("error");
    let mut input = File::create(&input_path).unwrap();
    for (index, case) in cases.iter().enumerate() {
        writeln!(
            input,
            "{index}\t{}\t{}\t{}",
            csv(&case.points),
            csv(&case.tangent),
            case.torch_target
        )
        .unwrap();
    }
    drop(input);
    let started = Instant::now();
    let mut child = Command::new(python)
        .args(["-c", ORACLE])
        .arg(&input_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(File::create(&output_path).unwrap()))
        .stderr(Stdio::from(File::create(&error_path).unwrap()))
        .spawn()
        .unwrap();
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Ok(status);
        }
        if Instant::now() >= deadline {
            let kill_error = child.kill().err();
            let status = child.wait().expect("reap timed-out JVP oracle");
            break Err(format!("timeout; kill={kill_error:?}; status={status}"));
        }
        thread::sleep(Duration::from_millis(10));
    };
    let wall = started.elapsed();
    let output = std::fs::read_to_string(&output_path).unwrap();
    let error = std::fs::read_to_string(&error_path).unwrap();
    for path in [input_path, output_path, error_path] {
        std::fs::remove_file(path).unwrap();
    }
    let status = status.unwrap_or_else(|reason| panic!("PyTorch JVP oracle {reason}: {error}"));
    assert!(status.success(), "PyTorch JVP oracle failed: {error}");
    (output, wall)
}

fn equation(expression: &str) -> EquationDef {
    let module = parser::parse(&format!(
        "equation probe() -> any:\n    return {expression}\n"
    ))
    .unwrap();
    module
        .decls
        .into_iter()
        .find_map(|declaration| match declaration.kind {
            DeclKind::Equation(equation) => Some(*equation),
            _ => None,
        })
        .unwrap()
}

fn engine(case: &Case) -> Result<Vec<f64>, MathError> {
    let tangent = format!(
        "[{}]",
        case.tangent
            .iter()
            .map(|value| format!("{value:.17}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let equation = equation(&format!("jvp({}, {tangent})", case.sema_target));
    let mut context = EvalCtx::new();
    for (index, value) in case.points.iter().enumerate() {
        context.set_var(&format!("x{index}"), MathValue::Num(*value));
    }
    let value = equation
        .body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expression) => Some(context.eval(expression)),
            _ => None,
        })
        .unwrap()?;
    Ok(match value {
        MathValue::Num(value) => vec![value],
        MathValue::Vector(values) => values,
        other => panic!("unexpected JVP result {other:?}"),
    })
}

#[test]
fn public_jvp_matches_pinned_pytorch() {
    let Some(python) = python() else {
        assert!(
            std::env::var_os("SEMA_REQUIRE_PYTHON_PARITY") != Some("1".into()),
            "pinned PyTorch JVP oracle is required"
        );
        return;
    };
    let started = Instant::now();
    let cases = corpus();
    let (output, oracle_wall) = run_oracle(&python, &cases);
    let mut lines = output.lines();
    let header = lines.next().unwrap().split('\t').collect::<Vec<_>>();
    assert_eq!(header[0], "TORCH");
    assert_eq!(header[1].split('+').next(), Some(PINNED_TORCH));
    let mut checked = 0;
    let mut torch_timing = None;
    for line in lines {
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields[0] == "TIMING" {
            torch_timing = Some(fields[1].parse::<f64>().unwrap());
            continue;
        }
        let index = fields[0].parse::<usize>().unwrap();
        assert_eq!(index, checked);
        assert_eq!(fields[1], "OK", "upstream rejected fixed case {line}");
        let expected = fields[2]
            .split(',')
            .map(|value| value.parse::<f64>().unwrap())
            .collect::<Vec<_>>();
        let actual = engine(&cases[index]).unwrap();
        assert_eq!(actual.len(), cases[index].outputs);
        for (actual, expected) in actual.iter().zip(expected) {
            let scale = actual.abs().max(expected.abs()).max(1.0);
            assert!((actual - expected).abs() <= 1e-11 * scale, "case {index}");
        }
        checked += 1;
    }
    assert_eq!(checked, CASES);
    eprintln!(
        "JVP-EVIDENCE attempted={CASES} scalar=64 vector=192 inputs=1..4 outputs=1..4 torch={PINNED_TORCH} divergences=0"
    );
    eprintln!(
        "JVP-TIMING oracle_wall_ms={} torch_reported_ms={:.3} timeout_ms={} total_ms={}",
        oracle_wall.as_millis(),
        torch_timing.unwrap() * 1_000.0,
        TIMEOUT.as_millis(),
        started.elapsed().as_millis()
    );
}

#[test]
fn public_jvp_preflights_oversized_tangent() {
    let equation = equation("jvp(x, tangent)");
    let mut context = EvalCtx::new();
    context.set_var("x", MathValue::Num(1.0));
    context.set_var("tangent", MathValue::Vector(vec![0.0; 1_000_001]));
    let error = equation
        .body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expression) => Some(context.eval(expression)),
            _ => None,
        })
        .unwrap()
        .unwrap_err();
    assert!(matches!(error, MathError::ResourceLimit { .. }), "{error}");
}
