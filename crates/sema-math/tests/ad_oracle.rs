//! Deterministic forward-AD differential gate against pinned PyTorch 2.12.1.
//! A fixed 900-candidate depth-3 corpus is rendered independently as equation
//! source, a `Sym` tree, and PyTorch source. PyTorch classifies every candidate
//! first; Sema must then match every acceptance/error class and provide at
//! least 500 numeric first-derivative and 100 second-derivative comparisons.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::File;
use std::io::Write;
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, EquationDef};
use sema_core::parser;
use sema_math::{EvalCtx, MathError, MathValue, Sym};

const PINNED_TORCH: &str = "2.12.1";
const SEED: u64 = 0x5345_4D41_4144_3530;
const CANDIDATES: usize = 900;
const SMOOTH_SECOND_CASES: usize = 120;
const MIN_VALID_CASES: usize = 500;
const MIN_SECOND_DERIVATIVE_CASES: usize = 100;
const TOLERANCE: f64 = 1e-9;
const ORACLE_TIMEOUT: Duration = Duration::from_secs(20);

const ORACLE: &str = r#"
import math, sys, time
started=time.perf_counter()
try:
    import torch
except Exception as error:
    raise SystemExit(f"PyTorch import failed: {error}")
if torch.__version__.split("+", 1)[0] != "2.12.1":
    raise SystemExit(f"expected PyTorch 2.12.1, got {torch.__version__}")
class DomainFailure(Exception): pass
def checked(value):
    if not torch.isfinite(value).all().item():
        raise DomainFailure("non-finite intermediate")
    return value
def strict_abs(value):
    if value.requires_grad and (value == 0).any().item():
        raise ValueError("abs is not differentiable at zero")
    return checked(torch.abs(value))
def strict_sign(value):
    if value.requires_grad and (value == 0).any().item():
        raise ValueError("sign is not differentiable at zero")
    return checked(torch.sign(value))
print("TORCH\t"+torch.__version__+"\t"+sys.executable, flush=True)
for line in open(sys.argv[1], encoding="utf-8"):
    case, second, point, source=line.rstrip("\n").split("\t", 3)
    try:
        x=torch.tensor(float(point), dtype=torch.float64, requires_grad=True)
        value=eval(source, {"torch":torch,"checked":checked,
                            "strict_abs":strict_abs,"strict_sign":strict_sign}, {"x":x})
        first=(torch.autograd.grad(value,x,create_graph=second=="1")[0]
               if value.requires_grad else torch.zeros_like(x))
        values=[value,first]
        if second == "1":
            second_value=(torch.autograd.grad(first,x)[0]
                          if first.requires_grad else torch.zeros_like(x))
            values.append(second_value)
        if all(math.isfinite(item.item()) for item in values):
            print(case+"\tOK\t"+"\t".join(format(item.item(),".17g") for item in values),flush=True)
        else:
            print(case+"\tDOMAIN\tnon-finite",flush=True)
    except DomainFailure as error:
        print(case+"\tDOMAIN\t"+str(error),flush=True)
    except Exception as error:
        detail=(type(error).__name__+":"+str(error)).replace("\t"," ").replace("\n"," ")
        print(case+"\tERROR\t"+detail,flush=True)
print("TIMING\t"+format(time.perf_counter()-started,".9f"),flush=True)
"#;

#[derive(Clone, Copy)]
enum Fun {
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Exp,
    Exp2,
    Expm1,
    Ln,
    Log2,
    Log10,
    Log1p,
    Sqrt,
    Cbrt,
    Abs,
    Sign,
    Recip,
    Degrees,
    Radians,
    Erf,
    Erfc,
}

const FUNCTIONS: [Fun; 28] = [
    Fun::Sin,
    Fun::Cos,
    Fun::Tan,
    Fun::Asin,
    Fun::Acos,
    Fun::Atan,
    Fun::Sinh,
    Fun::Cosh,
    Fun::Tanh,
    Fun::Asinh,
    Fun::Acosh,
    Fun::Atanh,
    Fun::Exp,
    Fun::Exp2,
    Fun::Expm1,
    Fun::Ln,
    Fun::Log2,
    Fun::Log10,
    Fun::Log1p,
    Fun::Sqrt,
    Fun::Cbrt,
    Fun::Abs,
    Fun::Sign,
    Fun::Recip,
    Fun::Degrees,
    Fun::Radians,
    Fun::Erf,
    Fun::Erfc,
];

impl Fun {
    fn sema(self) -> &'static str {
        match self {
            Self::Sin => "sin",
            Self::Cos => "cos",
            Self::Tan => "tan",
            Self::Asin => "asin",
            Self::Acos => "acos",
            Self::Atan => "atan",
            Self::Sinh => "sinh",
            Self::Cosh => "cosh",
            Self::Tanh => "tanh",
            Self::Asinh => "asinh",
            Self::Acosh => "acosh",
            Self::Atanh => "atanh",
            Self::Exp => "exp",
            Self::Exp2 => "exp2",
            Self::Expm1 => "expm1",
            Self::Ln => "ln",
            Self::Log2 => "log2",
            Self::Log10 => "log10",
            Self::Log1p => "log1p",
            Self::Sqrt => "sqrt",
            Self::Cbrt => "cbrt",
            Self::Abs => "abs",
            Self::Sign => "sign",
            Self::Recip => "recip",
            Self::Degrees => "degrees",
            Self::Radians => "radians",
            Self::Erf => "erf",
            Self::Erfc => "erfc",
        }
    }

    fn torch(self) -> &'static str {
        match self {
            Self::Ln => "log",
            Self::Recip => "reciprocal",
            Self::Degrees => "rad2deg",
            Self::Radians => "deg2rad",
            other => other.sema(),
        }
    }

    fn symbolic_diff(self) -> bool {
        !matches!(
            self,
            Self::Abs | Self::Sign | Self::Degrees | Self::Radians | Self::Erf | Self::Erfc
        )
    }
}

#[derive(Clone)]
enum Expr {
    X,
    Constant(i32),
    Neg(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Pow(Box<Expr>, u32),
    Fun(Fun, Box<Expr>),
}

impl Expr {
    fn sema(&self) -> String {
        match self {
            Self::X => "x".into(),
            Self::Constant(value) => format!("({value})"),
            Self::Neg(value) => format!("(0 - {})", value.sema()),
            Self::Add(left, right) => format!("({} + {})", left.sema(), right.sema()),
            Self::Sub(left, right) => format!("({} - {})", left.sema(), right.sema()),
            Self::Mul(left, right) => format!("({} * {})", left.sema(), right.sema()),
            Self::Div(left, right) => format!("({} / {})", left.sema(), right.sema()),
            Self::Pow(base, exponent) => format!("({} ^ {exponent})", base.sema()),
            Self::Fun(function, argument) => format!("{}({})", function.sema(), argument.sema()),
        }
    }

    fn torch(&self) -> String {
        match self {
            Self::X => "x".into(),
            Self::Constant(value) => format!("x.new_tensor({value}.0)"),
            Self::Neg(value) => format!("checked(-{})", value.torch()),
            Self::Add(left, right) => format!("checked({}+{})", left.torch(), right.torch()),
            Self::Sub(left, right) => format!("checked({}-{})", left.torch(), right.torch()),
            Self::Mul(left, right) => format!("checked({}*{})", left.torch(), right.torch()),
            Self::Div(left, right) => format!("checked({}/{})", left.torch(), right.torch()),
            Self::Pow(base, exponent) => format!("checked({}**{exponent})", base.torch()),
            Self::Fun(Fun::Abs, argument) => format!("strict_abs({})", argument.torch()),
            Self::Fun(Fun::Sign, argument) => format!("strict_sign({})", argument.torch()),
            Self::Fun(Fun::Cbrt, argument) => {
                let argument = argument.torch();
                format!("checked(torch.sign({argument})*torch.abs({argument}).pow(1.0/3.0))")
            }
            Self::Fun(function, argument) => {
                format!("checked(torch.{}({}))", function.torch(), argument.torch())
            }
        }
    }

    fn sym(&self) -> Sym {
        match self {
            Self::X => Sym::var("x"),
            Self::Constant(value) => Sym::int(i64::from(*value)),
            Self::Neg(value) => Sym::neg(value.sym()),
            Self::Add(left, right) => Sym::add(left.sym(), right.sym()),
            Self::Sub(left, right) => Sym::sub(left.sym(), right.sym()),
            Self::Mul(left, right) => Sym::mul(left.sym(), right.sym()),
            Self::Div(left, right) => Sym::div(left.sym(), right.sym()).expect("formal division"),
            Self::Pow(base, exponent) => Sym::pow(base.sym(), Sym::int(i64::from(*exponent))),
            Self::Fun(function, argument) => Sym::func(function.sema(), argument.sym()),
        }
    }

    fn symbolic_diff(&self) -> bool {
        match self {
            Self::Fun(function, value) => function.symbolic_diff() && value.symbolic_diff(),
            Self::Neg(value) | Self::Pow(value, _) => value.symbolic_diff(),
            Self::Add(left, right)
            | Self::Sub(left, right)
            | Self::Mul(left, right)
            | Self::Div(left, right) => left.symbolic_diff() && right.symbolic_diff(),
            Self::X | Self::Constant(_) => true,
        }
    }

    fn operations(&self, output: &mut BTreeSet<&'static str>) {
        match self {
            Self::X | Self::Constant(_) => {}
            Self::Neg(value) => {
                output.insert("neg");
                value.operations(output);
            }
            Self::Add(left, right)
            | Self::Sub(left, right)
            | Self::Mul(left, right)
            | Self::Div(left, right) => {
                output.insert(match self {
                    Self::Add(_, _) => "add",
                    Self::Sub(_, _) => "sub",
                    Self::Mul(_, _) => "mul",
                    _ => "div",
                });
                left.operations(output);
                right.operations(output);
            }
            Self::Pow(value, _) => {
                output.insert("pow-int");
                value.operations(output);
            }
            Self::Fun(function, value) => {
                output.insert(function.sema());
                value.operations(output);
            }
        }
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    fn index(&mut self, length: usize) -> usize {
        (self.next() % length as u64) as usize
    }

    fn point(&mut self) -> f64 {
        let unit = (self.next() >> 11) as f64 * (1.0 / (1_u64 << 53) as f64);
        let point = 3.5 * unit - 1.75;
        if point.abs() < 0.025 {
            point + 0.125
        } else {
            point
        }
    }
}

fn generated(rng: &mut SplitMix64, depth: usize) -> Expr {
    if depth == 0 {
        return if rng.index(4) < 3 {
            Expr::X
        } else {
            Expr::Constant(rng.index(7) as i32 - 3)
        };
    }
    match rng.index(16) {
        0 => Expr::Neg(Box::new(generated(rng, depth - 1))),
        1..=3 => Expr::Add(
            Box::new(generated(rng, depth - 1)),
            Box::new(generated(rng, depth - 1)),
        ),
        4..=5 => Expr::Sub(
            Box::new(generated(rng, depth - 1)),
            Box::new(generated(rng, depth - 1)),
        ),
        6..=8 => Expr::Mul(
            Box::new(generated(rng, depth - 1)),
            Box::new(generated(rng, depth - 1)),
        ),
        9 => Expr::Div(
            Box::new(generated(rng, depth - 1)),
            Box::new(generated(rng, depth - 1)),
        ),
        10..=11 => Expr::Pow(Box::new(generated(rng, depth - 1)), 2 + rng.index(2) as u32),
        _ => Expr::Fun(
            FUNCTIONS[rng.index(FUNCTIONS.len())],
            Box::new(generated(rng, depth - 1)),
        ),
    }
}

fn equation(source: &str) -> EquationDef {
    let module = parser::parse(source).expect("parse generated equation");
    module
        .decls
        .into_iter()
        .find_map(|declaration| match declaration.kind {
            DeclKind::Equation(equation) => Some(*equation),
            _ => None,
        })
        .expect("equation declaration")
}

fn evaluate(source: &str, point: f64) -> Result<f64, MathError> {
    let equation = equation(&format!("equation probe() -> f64:\n    return {source}\n"));
    let mut context = EvalCtx::new();
    context.set_var("x", MathValue::Num(point));
    equation
        .body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expression) => Some(context.eval(expression)),
            _ => None,
        })
        .expect("return expression")?
        .as_f64()
        .ok_or_else(|| MathError::NotDifferentiable {
            at: "generated scalar did not evaluate to f64".into(),
        })
}

fn close(actual: f64, expected: f64, case: usize, quantity: &str) {
    let scale = actual.abs().max(expected.abs()).max(1.0);
    assert!(
        (actual - expected).abs() <= TOLERANCE * scale,
        "case {case} {quantity}: {actual:.17e} != {expected:.17e}"
    );
}

fn oracle_python() -> Option<OsString> {
    for variable in ["SEMA_AD_PYTHON", "SEMA_PYTHON"] {
        if let Some(path) = std::env::var_os(variable) {
            return Some(path);
        }
    }
    let candidate =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.venv/bin/python3");
    candidate.is_file().then(|| candidate.into_os_string())
}

fn require_oracle() -> bool {
    std::env::var_os("SEMA_REQUIRE_PYTHON_PARITY").is_some_and(|value| value == "1")
}

struct Candidate {
    expression: Expr,
    point: f64,
    second: bool,
}

enum Verdict {
    Ok {
        value: f64,
        first: f64,
        second: Option<f64>,
    },
    Domain(String),
    Error(String),
}

impl Verdict {
    fn class(&self) -> &'static str {
        match self {
            Self::Ok { .. } => "OK",
            Self::Domain(_) => "DOMAIN",
            Self::Error(_) => "ERROR",
        }
    }

    fn detail(&self) -> &str {
        match self {
            Self::Ok { .. } => "numeric",
            Self::Domain(detail) | Self::Error(detail) => detail,
        }
    }
}

fn smooth_second(case: usize) -> Expr {
    let functions = [
        Fun::Sin,
        Fun::Cos,
        Fun::Atan,
        Fun::Sinh,
        Fun::Cosh,
        Fun::Tanh,
        Fun::Asinh,
        Fun::Exp,
        Fun::Exp2,
        Fun::Expm1,
    ];
    Expr::Add(
        Box::new(Expr::Pow(Box::new(Expr::X), 2 + (case % 2) as u32)),
        Box::new(Expr::Fun(
            functions[case % functions.len()],
            Box::new(Expr::X),
        )),
    )
}

fn candidates() -> Vec<Candidate> {
    let mut rng = SplitMix64(SEED);
    let smooth_end = FUNCTIONS.len() + SMOOTH_SECOND_CASES;
    (0..CANDIDATES)
        .map(|case| {
            let expression = if case < FUNCTIONS.len() {
                Expr::Fun(FUNCTIONS[case], Box::new(Expr::X))
            } else if case < smooth_end {
                smooth_second(case - FUNCTIONS.len())
            } else {
                generated(&mut rng, 3)
            };
            let point = if case < FUNCTIONS.len() {
                match &expression {
                    Expr::Fun(Fun::Acosh, _) => 1.5,
                    Expr::Fun(Fun::Ln | Fun::Log2 | Fun::Log10 | Fun::Sqrt, _) => 1.25,
                    _ => 0.4,
                }
            } else {
                rng.point()
            };
            let second = if case < FUNCTIONS.len() {
                expression.symbolic_diff()
            } else {
                case < smooth_end
            };
            Candidate {
                expression,
                point,
                second,
            }
        })
        .collect()
}

fn classify_error(error: MathError) -> Verdict {
    match error {
        MathError::DomainError { msg } => Verdict::Domain(msg),
        other => Verdict::Error(other.to_string()),
    }
}

fn engine_verdict(candidate: &Candidate, case: usize) -> Verdict {
    let source = candidate.expression.sema();
    let value = match evaluate(&source, candidate.point) {
        Ok(value) if value.is_finite() => value,
        Ok(_) => return Verdict::Domain("non-finite value".into()),
        Err(error) => return classify_error(error),
    };
    let first = match evaluate(&format!("d/dx ({source})"), candidate.point) {
        Ok(first) if first.is_finite() => first,
        Ok(_) => return Verdict::Domain("non-finite first derivative".into()),
        Err(error) => return classify_error(error),
    };
    let symbolic = candidate.expression.sym();
    if !candidate.second {
        return Verdict::Ok {
            value,
            first,
            second: None,
        };
    }
    let environment = BTreeMap::from([("x".to_string(), candidate.point)]);
    let Some(symbolic_value) = symbolic.eval(&environment) else {
        return Verdict::Error("symbolic value did not evaluate".into());
    };
    if !symbolic_value.is_finite() {
        return Verdict::Domain("non-finite symbolic value".into());
    }
    close(
        symbolic_value,
        value,
        case,
        &format!("Sym/equation value source={source}"),
    );
    let first_symbolic = match symbolic.diff("x") {
        Ok(value) => value,
        Err(error) => return Verdict::Error(error),
    };
    let second_symbolic = match first_symbolic.diff("x") {
        Ok(value) => value,
        Err(error) => return Verdict::Error(error),
    };
    let Some(symbolic_first) = first_symbolic.eval(&environment) else {
        return Verdict::Error("symbolic first derivative did not evaluate".into());
    };
    let Some(symbolic_second) = second_symbolic.eval(&environment) else {
        return Verdict::Error("symbolic second derivative did not evaluate".into());
    };
    if !symbolic_first.is_finite() || !symbolic_second.is_finite() {
        return Verdict::Domain("non-finite symbolic derivative".into());
    }
    close(
        symbolic_first,
        first,
        case,
        "symbolic/forward first derivative",
    );
    Verdict::Ok {
        value,
        first,
        second: Some(symbolic_second),
    }
}

fn wait_with_deadline(child: &mut std::process::Child) -> Result<ExitStatus, String> {
    let deadline = Instant::now() + ORACLE_TIMEOUT;
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("poll failed: {error}"))?
        {
            return Ok(status);
        }
        if Instant::now() >= deadline {
            let kill_error = child.kill().err();
            let status = child
                .wait()
                .map_err(|error| format!("timeout reap failed: {error}"))?;
            if let Some(error) = kill_error {
                return Err(format!(
                    "PyTorch oracle exceeded {ORACLE_TIMEOUT:?}; kill failed: {error}; reaped with {status}"
                ));
            }
            return Err(format!(
                "PyTorch oracle exceeded {ORACLE_TIMEOUT:?}; killed and reaped with {status}"
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn run_oracle(python: &OsString, candidates: &[Candidate]) -> (String, Duration) {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_nanos();
    let base = std::env::temp_dir().join(format!("sema-ad-{}-{unique}", std::process::id()));
    let input_path = base.with_extension("input");
    let stdout_path = base.with_extension("stdout");
    let stderr_path = base.with_extension("stderr");
    let mut input_file = File::create(&input_path).expect("create oracle input");
    for (case, candidate) in candidates.iter().enumerate() {
        writeln!(
            input_file,
            "{case}\t{}\t{:.17}\t{}",
            usize::from(candidate.second),
            candidate.point,
            candidate.expression.torch()
        )
        .expect("write oracle candidate");
    }
    drop(input_file);
    let stdout_file = File::create(&stdout_path).expect("create oracle stdout");
    let stderr_file = File::create(&stderr_path).expect("create oracle stderr");
    let started = Instant::now();
    let mut child = Command::new(python)
        .args(["-c", ORACLE])
        .arg(&input_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file))
        .spawn()
        .unwrap_or_else(|error| panic!("failed to launch PyTorch oracle {python:?}: {error}"));
    let status = wait_with_deadline(&mut child);
    let wall = started.elapsed();
    let stdout = std::fs::read_to_string(&stdout_path).expect("read oracle stdout");
    let stderr = std::fs::read_to_string(&stderr_path).expect("read oracle stderr");
    std::fs::remove_file(input_path).expect("remove oracle input");
    std::fs::remove_file(stdout_path).expect("remove oracle stdout");
    std::fs::remove_file(stderr_path).expect("remove oracle stderr");
    let status = status.unwrap_or_else(|error| panic!("{error}; stderr={stderr}"));
    assert!(status.success(), "PyTorch oracle failed: {stderr}");
    (stdout, wall)
}

fn parse_oracle(stdout: &str, candidates: &[Candidate]) -> (Vec<Verdict>, f64) {
    let mut lines = stdout.lines();
    let header = lines.next().expect("PyTorch version header");
    let fields = header.split('\t').collect::<Vec<_>>();
    assert_eq!(fields[0], "TORCH");
    assert_eq!(fields[1].split('+').next(), Some(PINNED_TORCH));
    let mut verdicts = Vec::with_capacity(candidates.len());
    let mut timing = None;
    for line in lines {
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields[0] == "TIMING" {
            timing = Some(fields[1].parse::<f64>().expect("torch timing"));
            continue;
        }
        let case = fields[0].parse::<usize>().expect("case index");
        assert_eq!(case, verdicts.len(), "oracle row order");
        let verdict = match fields[1] {
            "OK" => Verdict::Ok {
                value: fields[2].parse().expect("oracle value"),
                first: fields[3].parse().expect("oracle first derivative"),
                second: candidates[case]
                    .second
                    .then(|| fields[4].parse().expect("oracle second derivative")),
            },
            "DOMAIN" => Verdict::Domain(fields[2].into()),
            "ERROR" => Verdict::Error(fields[2].into()),
            other => panic!("unknown oracle verdict {other}"),
        };
        verdicts.push(verdict);
    }
    assert_eq!(verdicts.len(), candidates.len(), "PyTorch verdict count");
    (verdicts, timing.expect("torch timing"))
}

#[derive(Default)]
struct Counts {
    valid: usize,
    second: usize,
    domain: usize,
    error: usize,
}

fn count(counts: &mut Counts, verdict: &Verdict) {
    match verdict {
        Verdict::Ok { second, .. } => {
            counts.valid += 1;
            counts.second += usize::from(second.is_some());
        }
        Verdict::Domain(_) => counts.domain += 1,
        Verdict::Error(_) => counts.error += 1,
    }
}

#[test]
fn forward_ad_matches_pinned_pytorch_corpus() {
    let Some(python) = oracle_python() else {
        assert!(
            !require_oracle(),
            "pinned PyTorch oracle is required but unavailable"
        );
        eprintln!("CASCALC-EVIDENCE gate=pytorch-ad SKIP cause=pinned-python-unavailable");
        return;
    };
    let started = Instant::now();
    let candidates = candidates();
    let mut operations = BTreeSet::new();
    for candidate in &candidates {
        candidate.expression.operations(&mut operations);
    }
    for required in ["neg", "add", "sub", "mul", "div", "pow-int"]
        .into_iter()
        .chain(FUNCTIONS.into_iter().map(Fun::sema))
    {
        assert!(
            operations.contains(required),
            "corpus misses operation {required}"
        );
    }

    // The upstream oracle completes and classifies the entire fixed corpus
    // before Sema evaluates any candidate, preventing Sema-biased selection.
    let (stdout, oracle_wall) = run_oracle(&python, &candidates);
    let (oracle, torch_timing) = parse_oracle(&stdout, &candidates);
    let mut torch_counts = Counts::default();
    let mut sema_counts = Counts::default();
    for (case, (candidate, oracle)) in candidates.iter().zip(&oracle).enumerate() {
        count(&mut torch_counts, oracle);
        let engine = engine_verdict(candidate, case);
        count(&mut sema_counts, &engine);
        match (oracle, &engine) {
            (
                Verdict::Ok {
                    value: oracle_value,
                    first: oracle_first,
                    second: oracle_second,
                },
                Verdict::Ok {
                    value,
                    first,
                    second,
                },
            ) => {
                close(*value, *oracle_value, case, "value");
                close(*first, *oracle_first, case, "first derivative");
                match (second, oracle_second) {
                    (Some(value), Some(oracle)) => {
                        close(*value, *oracle, case, "second derivative")
                    }
                    (None, None) => {}
                    _ => panic!("case {case} second-derivative presence mismatch"),
                }
            }
            (
                Verdict::Domain(_) | Verdict::Error(_),
                Verdict::Domain(_) | Verdict::Error(_),
            ) => {}
            _ => panic!(
                "case {case} classification mismatch: torch={} ({}) sema={} ({}); source={}; point={:.17}; d2={}",
                oracle.class(),
                oracle.detail(),
                engine.class(),
                engine.detail(),
                candidate.expression.sema(),
                candidate.point,
                candidate.second
            ),
        }
    }
    assert!(
        sema_counts.valid >= MIN_VALID_CASES,
        "need at least {MIN_VALID_CASES} jointly valid comparisons, got {}",
        sema_counts.valid
    );
    assert!(
        sema_counts.second >= MIN_SECOND_DERIVATIVE_CASES,
        "need at least {MIN_SECOND_DERIVATIVE_CASES} jointly valid d2 comparisons, got {}",
        sema_counts.second
    );
    eprintln!(
        "CASCALC-EVIDENCE gate=pytorch-ad attempted={CANDIDATES} joint_valid={} joint_d2={} torch_rejected={} torch_domain={} torch_error={} sema_rejected={} sema_domain={} sema_error={} depth_max=3 seed=0x{SEED:016X} torch={PINNED_TORCH} divergences=0",
        sema_counts.valid,
        sema_counts.second,
        CANDIDATES - torch_counts.valid,
        torch_counts.domain,
        torch_counts.error,
        CANDIDATES - sema_counts.valid,
        sema_counts.domain,
        sema_counts.error
    );
    eprintln!(
        "CASCALC-TIMING gate=pytorch-ad oracle_wall_ms={} torch_reported_ms={:.3} timeout_ms={} total_ms={}",
        oracle_wall.as_millis(),
        torch_timing * 1_000.0,
        ORACLE_TIMEOUT.as_millis(),
        started.elapsed().as_millis()
    );
}

#[test]
fn nondifferentiable_scientific_paths_are_typed() {
    for (source, point) in [
        ("abs(x)", 0.0),
        ("sign(x)", 0.0),
        ("gamma(x)", 2.5),
        ("lgamma(x)", 2.5),
    ] {
        assert!(
            matches!(
                evaluate(&format!("d/dx ({source})"), point),
                Err(MathError::NotDifferentiable { .. })
            ),
            "{source} must fail with typed NotDifferentiable"
        );
    }
}
