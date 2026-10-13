//! Native kernels (LANGUAGE §5.28 "Native kernels", D159): compiled ==
//! IR-interpreted == equation-interpreted, bit for bit; fragment rejection;
//! symbolic derivatives; thread safety; the semantic-hash cache; and an
//! ignored micro-benchmark (`cargo test -p sema-kernel --release -- --ignored
//! --nocapture bench`).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use sema_core::ast::DeclKind;
use sema_core::math_ast::EquationDef;
use sema_core::parser;
use sema_kernel::{Kernel, KernelError, LaneParam, ResultShape};
use sema_math::{func_val, EvalCtx, FuncTable, FuncVal, MathValue};

/// A parsed program: its equations as the interpreter's function table.
struct Prog {
    defs: BTreeMap<String, Rc<EquationDef>>,
    table: Rc<FuncTable>,
    src: String,
}

impl Prog {
    fn new(src: &str) -> Prog {
        let module = parser::parse(src).unwrap_or_else(|e| panic!("parse: {e:?}\n{src}"));
        let mut defs = BTreeMap::new();
        for d in module.decls {
            if let DeclKind::Equation(eq) = d.kind {
                defs.insert(eq.name.clone(), Rc::new(*eq));
            }
        }
        let table: FuncTable = defs.iter().map(|(n, d)| (n.clone(), func_val(d))).collect();
        Prog {
            defs,
            table: Rc::new(table),
            src: src.to_string(),
        }
    }

    fn f(&self, name: &str) -> Rc<FuncVal> {
        self.table
            .get(name)
            .cloned()
            .unwrap_or_else(|| panic!("no equation {name}"))
    }

    fn kernel(&self, name: &str) -> Result<Kernel, KernelError> {
        let table = self.table.clone();
        Kernel::compile(&self.f(name), &move |n: &str| table.get(n).cloned())
    }

    fn ctx(&self) -> EvalCtx {
        EvalCtx::with_funcs(self.table.clone())
    }

    /// Source text at a kernel error's span.
    fn at(&self, error: &KernelError) -> String {
        let span = error.span().expect("error has a span");
        self.src[span.start as usize..span.end as usize].to_string()
    }
}

fn numbers(value: MathValue) -> Vec<f64> {
    match value {
        MathValue::Num(x) => vec![x],
        MathValue::Vector(v) => v,
        MathValue::List(items) => items.into_iter().flat_map(numbers).collect(),
        other => panic!("non-numeric result {other:?}"),
    }
}

/// Deterministic xorshift64* stream.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Mix of edge values, plain ranges and wide magnitudes.
    fn value(&mut self) -> f64 {
        const EDGES: [f64; 14] = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            1e-300,
            -1e300,
            f64::MAX,
            f64::MIN_POSITIVE,
            5e-324,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            2.0,
        ];
        match self.next() % 8 {
            0 => EDGES[(self.next() % EDGES.len() as u64) as usize],
            1 | 2 => self.unit() * 20.0 - 10.0,
            3 => {
                let sign = if self.next() % 2 == 0 { 1.0 } else { -1.0 };
                sign * 10f64.powf(self.unit() * 600.0 - 300.0)
            }
            4 => f64::from_bits(self.next()),
            _ => self.unit() * 4.0 + 0.1,
        }
    }
}

fn same_bits(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
}

/// Run `cases` random argument vectors through the equation interpreter, the
/// compiled kernel, and the IR interpreter; demand bit equality.
fn differential(prog: &Prog, name: &str, cases: usize, seed: u64) {
    let f = prog.f(name);
    let kernel = prog
        .kernel(name)
        .unwrap_or_else(|e| panic!("{name} must compile: {e}"));
    let mut rng = Rng(seed);
    let mut ctx = prog.ctx();
    for case in 0..cases {
        let mut scalars = Vec::new();
        let mut vectors: Vec<Vec<f64>> = Vec::new();
        let mut args = Vec::new();
        for (lane, need) in kernel.params().iter().zip(std::iter::repeat(())) {
            let _ = need;
            match lane {
                LaneParam::Scalar => {
                    let x = rng.value();
                    scalars.push(x);
                    args.push(MathValue::Num(x));
                }
                LaneParam::Vector => {
                    let len = kernel.min_vector_lens()[vectors.len()];
                    let v: Vec<f64> = (0..len).map(|_| rng.value()).collect();
                    args.push(MathValue::Vector(v.clone()));
                    vectors.push(v);
                }
            }
        }
        let expected = numbers(
            ctx.call(name, args)
                .unwrap_or_else(|e| panic!("{name} interpreted: {e}")),
        );
        let views: Vec<&[f64]> = vectors.iter().map(|v| v.as_slice()).collect();
        let mut jit = vec![0.0; kernel.result_shape().len()];
        kernel
            .call(&scalars, &views, &mut jit)
            .expect("kernel call");
        let mut ir = vec![0.0; jit.len()];
        kernel.call_ir(&scalars, &views, &mut ir).expect("ir call");
        assert_eq!(expected.len(), jit.len(), "{name}: result length");
        for (slot, ((e, j), i)) in expected.iter().zip(&jit).zip(&ir).enumerate() {
            assert!(
                same_bits(*e, *j) && same_bits(*e, *i),
                "{name} case {case} slot {slot}: interpreted {e:e} ({:#x}) compiled {j:e} ({:#x}) ir {i:e} ({:#x}); scalars {scalars:?} vectors {vectors:?}",
                e.to_bits(),
                j.to_bits(),
                i.to_bits()
            );
        }
        let _ = f.params.len();
    }
}

const PHYSICS: &str = r#"
equation lj(r: f64, eps: f64, sigma: f64) -> f64:
    sr6 := (sigma / r)^6
    return 4.0 * eps * (sr6^2 - sr6)

equation wca(r: f64, eps: f64, sigma: f64) -> f64:
    return min(lj(r, eps, sigma) + eps, 1.0e12)

equation debye_huckel(r: f64, q1: f64, q2: f64, bjerrum: f64, kappa: f64) -> f64:
    return bjerrum * q1 * q2 * exp(-kappa * r) / r

equation hh_alpha_n(v: f64) -> f64:
    return 0.01 * (v + 55.0) / (1.0 - exp(-(v + 55.0) / 10.0))

equation hh_n(v: f64, n: f64) -> f64:
    beta := 0.125 * exp(-(v + 65.0) / 80.0)
    return hh_alpha_n(v) * (1.0 - n) - beta * n

equation hh_m_inf(v: f64) -> f64:
    am := 0.1 * (v + 40.0) / (1.0 - exp(-(v + 40.0) / 10.0))
    bm := 4.0 * exp(-(v + 65.0) / 18.0)
    return am / (am + bm)

equation elementary(x: f64, y: f64) -> f64:
    a := sin(x) + cos(y) + tan(x * 0.5) + atan(y) + sinh(x / 8.0) + cosh(y / 8.0) + tanh(x)
    b := ln(abs(x) + 1.0) + log2(abs(y) + 2.0) + log10(abs(x * y) + 3.0) + log1p(abs(y)) + expm1(x / 9.0) + exp2(y / 7.0)
    c := sqrt(abs(x)) + √(abs(y) + 1.0) + cbrt(x) + |y| + atan2(y, x) + hypot(x, y) + erf(x) + erfc(y) + sign(x)
    d := floor(x) + ceil(y) + round(x * 2.5) + trunc(y * 1.5) + max(x, y, 0.25) - min(x, y) + gamma(abs(x) + 0.5) + lgamma(abs(y) + 1.0)
    e := x^y + x^2 + y^(-3) + 2^x + x / y + π * e + τ - recip(x) + degrees(y) + radians(x)
    g(u) := u * u - 3.0 * u
    return a + b + c + d + e + g(x - y) + x / ∞

equation literals(x: f64) -> f64:
    return (0.1 + 0.2) * x + 1/3 + 1e-7 + 123456789012345678901234567890 + 2.5e3
"#;

#[test]
fn physics_corpus_compiled_equals_interpreted_bit_for_bit() {
    let prog = Prog::new(PHYSICS);
    for (i, name) in [
        "lj",
        "wca",
        "debye_huckel",
        "hh_alpha_n",
        "hh_n",
        "hh_m_inf",
        "elementary",
        "literals",
    ]
    .iter()
    .enumerate()
    {
        differential(&prog, name, 4000, 0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1));
    }
}

#[test]
fn f64_lane_literals_are_nearest_doubles_and_division_is_ieee() {
    let prog = Prog::new(PHYSICS);
    let mut ctx = prog.ctx();
    // (0.1 + 0.2) is the IEEE sum, not exact 3/10.
    let k = prog.kernel("literals").unwrap();
    let got = k.eval_scalar(&[1.0]).unwrap();
    let want = (0.1f64 + 0.2) * 1.0 + 1.0 / 3.0 + 1e-7 + 123456789012345678901234567890f64 + 2.5e3;
    assert!(same_bits(got, want), "{got} vs {want}");
    assert!(same_bits(
        numbers(ctx.call("literals", vec![MathValue::Num(1.0)]).unwrap())[0],
        want
    ));
    // x/0 and exp overflow propagate instead of raising.
    let dh = prog.kernel("debye_huckel").unwrap();
    assert_eq!(
        dh.eval_scalar(&[0.0, 1.0, 1.0, 1.0, 1.0]).unwrap(),
        f64::INFINITY
    );
    let interpreted = numbers(
        ctx.call(
            "debye_huckel",
            [0.0, 1.0, 1.0, 1.0, 1.0]
                .iter()
                .map(|x| MathValue::Num(*x))
                .collect(),
        )
        .unwrap(),
    );
    assert_eq!(interpreted, vec![f64::INFINITY]);
    assert!(prog
        .kernel("lj")
        .unwrap()
        .eval_scalar(&[f64::NAN, 1.0, 1.0])
        .unwrap()
        .is_nan());
}

/// A 20-state right-hand side with many locals, constant-index reads and a
/// list result — the ODE layout `(t, y: Vec[f64], params...)`.
fn rhs20_source() -> String {
    let mut src =
        String::from("equation rhs20(t: f64, y: Vec[f64], k1: f64, k2: f64, k3: f64) -> any:\n");
    for i in 0..20 {
        let next = (i + 1) % 20;
        src.push_str(&format!(
            "    f{i} := k1 * y[{i}] * y[{next}] / (1.0 + y[{i}]^2) + exp(-k2 * y[{i}]^2) * {}\n",
            0.05 * (i as f64 + 1.0)
        ));
    }
    src.push_str("    return [\n");
    for i in 0..20 {
        let prev = (i + 19) % 20;
        src.push_str(&format!(
            "        f{prev} - f{i} - k2 * {}.0 * y[{i}] + k3 * sin(t + {i}.0),\n",
            i + 1
        ));
    }
    src.push_str("    ]\n");
    src
}

#[test]
fn twenty_state_rhs_compiled_equals_interpreted() {
    let prog = Prog::new(&rhs20_source());
    let kernel = prog.kernel("rhs20").unwrap();
    assert_eq!(
        kernel.params(),
        &[
            LaneParam::Scalar,
            LaneParam::Vector,
            LaneParam::Scalar,
            LaneParam::Scalar,
            LaneParam::Scalar
        ]
    );
    assert_eq!(kernel.min_vector_lens(), &[20]);
    assert_eq!(kernel.result_shape(), ResultShape::List(20));
    differential(&prog, "rhs20", 1500, 7);
    // The RhsFn hot path agrees with the checked call.
    let rhs = kernel.rhs_fn(20, 3).unwrap();
    let y: Vec<f64> = (0..20).map(|i| 0.1 * i as f64 - 0.7).collect();
    let mut a = vec![0.0; 20];
    let mut b = vec![0.0; 20];
    rhs.call(0.3, &y, &[1.5, 0.25, 0.75], &mut a);
    kernel.call(&[0.3, 1.5, 0.25, 0.75], &[&y], &mut b).unwrap();
    assert!(a.iter().zip(&b).all(|(x, z)| same_bits(*x, *z)));
    // Layout misuse is a typed error, not UB.
    assert!(matches!(
        kernel.rhs_fn(19, 3),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        kernel.call(&[0.0], &[&y], &mut b),
        Err(KernelError::Shape { .. })
    ));
    assert!(matches!(
        kernel.call(&[0.0, 1.0, 1.0, 1.0], &[&y[..5]], &mut b),
        Err(KernelError::Shape { .. })
    ));
}

#[test]
fn fragment_rejections_are_typed_with_construct_and_span() {
    let prog = Prog::new(
        r#"
equation untyped(x, y: f64) -> f64:
    return x + y

equation matrix_param(m: Matrix[f64], y: f64) -> f64:
    return y

equation sums(x: f64) -> f64:
    return Σ_{i ∈ 0..4} x^i

equation compare(x: f64) -> f64:
    return x > 0.0

equation symbolic(x: f64) -> any:
    return x * "z"

equation recursive(x: f64) -> f64:
    return recursive(x - 1.0)

equation exact_helper(x) -> any:
    return x * 2

equation calls_exact(x: f64) -> f64:
    return exact_helper(x)

equation vector_math(y: Vec[f64], s: f64) -> any:
    return y * s

equation whole_vector(y: Vec[f64]) -> any:
    return y

equation dynamic_index(y: Vec[f64], i: f64) -> f64:
    return y[i]

equation solver(x: f64) -> any:
    return ode(untyped, 0.0, [x], 1.0, 0.001, 0.001, 10, [], "rk45")
"#,
    );
    let cases: &[(&str, &str, &str)] = &[
        ("sums", "big operator", "Σ_{i ∈ 0..4} x^i"),
        ("compare", "comparison", "x > 0.0"),
        ("symbolic", "symbolic variable", "\"z\""),
        ("recursive", "recursive call", "recursive(x - 1.0)"),
        ("calls_exact", "call to `exact_helper`", "exact_helper(x)"),
        ("vector_math", "vector operand", "y"),
        ("whole_vector", "whole-vector result", ""),
        ("dynamic_index", "non-literal index", "i"),
        ("solver", "call to `ode`", ""),
    ];
    for (name, construct, at) in cases {
        let error = prog.kernel(name).expect_err(name);
        assert!(error.is_fragment(), "{name}: {error}");
        let text = error.to_string();
        assert!(text.contains(construct), "{name}: {text}");
        if !at.is_empty() {
            assert_eq!(prog.at(&error), *at, "{name} span");
        }
    }
    match prog.kernel("untyped").expect_err("untyped") {
        KernelError::NotF64Lane { param: Some(p), .. } => assert_eq!(p, "x"),
        other => panic!("untyped: {other}"),
    }
    assert!(matches!(
        prog.kernel("matrix_param"),
        Err(KernelError::NotF64Lane { .. })
    ));
    // The static checker hook agrees with compilation.
    let table = prog.table.clone();
    let resolve = move |n: &str| table.get(n).cloned();
    assert!(sema_kernel::check(&prog.defs["sums"], &resolve).is_err());
}

#[test]
fn derivatives_match_hand_forms_and_finite_differences_and_compile_identically() {
    let prog = Prog::new(PHYSICS);
    let table = prog.table.clone();
    let resolve = move |n: &str| table.get(n).cloned();
    let (lj_d, lj_dk) = sema_kernel::derive(&prog.f("lj"), "r", &resolve).unwrap();
    let (dh_d, dh_dk) = sema_kernel::derive(&prog.f("debye_huckel"), "r", &resolve).unwrap();
    let (hh_d, hh_dk) = sema_kernel::derive(&prog.f("hh_n"), "v", &resolve).unwrap();
    let mut ctx = prog.ctx();
    let mut rng = Rng(42);
    for _ in 0..2000 {
        let r = 0.8 + rng.unit() * 2.5;
        let (eps, sigma) = (0.5 + rng.unit(), 0.9 + rng.unit() * 0.3);
        // Hand-derived: dU/dr = 24 eps / r * ((σ/r)^6 - 2 (σ/r)^12).
        let sr6 = (sigma / r).powi(6);
        let hand = 24.0 * eps / r * (sr6 - 2.0 * sr6 * sr6);
        let got = lj_dk.eval_scalar(&[r, eps, sigma]).unwrap();
        assert!(
            (got - hand).abs() <= 1e-12 * hand.abs().max(1.0),
            "lj' {got} vs {hand}"
        );
        let h = 1e-6 * r;
        let u = |x: f64| {
            prog.kernel("lj")
                .unwrap()
                .eval_scalar(&[x, eps, sigma])
                .unwrap()
        };
        let fd = (u(r + h) - u(r - h)) / (2.0 * h);
        assert!(
            (got - fd).abs() <= 1e-5 * fd.abs().max(1.0),
            "lj' {got} vs fd {fd}"
        );
        // Interpreting the derived equation gives the same bits.
        let interp = numbers(
            ctx.call_def(
                &lj_d,
                vec![
                    MathValue::Num(r),
                    MathValue::Num(eps),
                    MathValue::Num(sigma),
                ],
            )
            .unwrap(),
        )[0];
        assert!(same_bits(interp, got));

        let (q1, q2, lb, kappa) = (1.0 + rng.unit(), -1.0 - rng.unit(), 0.7, 0.3 + rng.unit());
        let hand = -lb * q1 * q2 * (-kappa * r).exp() * (kappa * r + 1.0) / (r * r);
        let got = dh_dk.eval_scalar(&[r, q1, q2, lb, kappa]).unwrap();
        assert!(
            (got - hand).abs() <= 1e-12 * hand.abs().max(1e-300),
            "dh' {got} vs {hand}"
        );
        let args: Vec<MathValue> = [r, q1, q2, lb, kappa]
            .iter()
            .map(|x| MathValue::Num(*x))
            .collect();
        assert!(same_bits(
            numbers(ctx.call_def(&dh_d, args).unwrap())[0],
            got
        ));

        let (v, n) = (-80.0 + rng.unit() * 60.0, rng.unit());
        let got = hh_dk.eval_scalar(&[v, n]).unwrap();
        let hk = prog.kernel("hh_n").unwrap();
        let h = 1e-5;
        let fd = (hk.eval_scalar(&[v + h, n]).unwrap() - hk.eval_scalar(&[v - h, n]).unwrap())
            / (2.0 * h);
        assert!(
            (got - fd).abs() <= 1e-6 * fd.abs().max(1e-3),
            "hh' {got} vs fd {fd}"
        );
        assert!(same_bits(
            numbers(
                ctx.call_def(&hh_d, vec![MathValue::Num(v), MathValue::Num(n)])
                    .unwrap()
            )[0],
            got
        ));
    }
    // The equation-language spelling `diff(eq, "r")` returns the same equation.
    let prog2 = Prog::new(&format!(
        "{PHYSICS}\nequation force(r: f64, eps: f64, sigma: f64) -> f64:\n    du := diff(lj, \"r\")\n    return -du(r, eps, sigma)\n"
    ));
    let mut ctx2 = prog2.ctx();
    let f = numbers(
        ctx2.call(
            "force",
            vec![
                MathValue::Num(1.1),
                MathValue::Num(1.0),
                MathValue::Num(1.0),
            ],
        )
        .unwrap(),
    )[0];
    assert!(same_bits(f, -lj_dk.eval_scalar(&[1.1, 1.0, 1.0]).unwrap()));
    // `force` itself calls `diff`, which is not a kernel construct.
    assert!(prog2.kernel("force").is_err());
    // Not a parameter / not differentiable → typed error.
    assert!(matches!(
        sema_kernel::derive(&prog.f("lj"), "q", &resolve),
        Err(KernelError::Derivative { .. })
    ));
    assert!(matches!(
        sema_kernel::derive(&prog.f("wca"), "r", &resolve),
        Err(KernelError::Derivative { .. })
    ));
}

#[test]
fn kernels_are_send_sync_and_agree_across_rayon_threads() {
    use rayon::prelude::*;
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Kernel>();
    assert_send_sync::<sema_kernel::ScalarFn>();
    assert_send_sync::<sema_kernel::RhsFn>();
    let prog = Prog::new(PHYSICS);
    let lj = prog.kernel("lj").unwrap().scalar_fn().unwrap();
    let inputs: Vec<f64> = (0..200_000).map(|i| 0.8 + i as f64 * 1e-5).collect();
    let serial: Vec<f64> = inputs.iter().map(|r| lj.call(&[*r, 1.0, 1.0])).collect();
    let parallel: Vec<f64> = inputs
        .par_iter()
        .map(|r| lj.call(&[*r, 1.0, 1.0]))
        .collect();
    assert!(serial.iter().zip(&parallel).all(|(a, b)| same_bits(*a, *b)));
    // Compiling concurrently from many threads is safe and converges on one
    // cached kernel per semantic hash.
    let src = PHYSICS.to_string();
    let hashes: Vec<String> = (0..32)
        .into_par_iter()
        .map(|_| {
            let prog = Prog::new(&src);
            prog.kernel("hh_m_inf").unwrap().semantic_hash().to_string()
        })
        .collect();
    assert!(hashes.windows(2).all(|w| w[0] == w[1]));
}

#[test]
fn compiled_kernels_are_cached_by_semantic_hash() {
    let prog = Prog::new(
        r#"
equation cache_a(x: f64, k: f64) -> f64:
    return k * x^3 - 17.25 * x

equation cache_b(z: f64, q: f64) -> f64:
    return q * z^3 - 17.25 * z

equation cache_c(x: f64, k: f64) -> f64:
    return k * x^3 - 17.5 * x
"#,
    );
    let a = prog.kernel("cache_a").unwrap();
    let before = sema_kernel::cache_len();
    let a2 = prog.kernel("cache_a").unwrap();
    let b = prog.kernel("cache_b").unwrap();
    assert_eq!(
        sema_kernel::cache_len(),
        before,
        "same semantics → no new code"
    );
    assert_eq!(a.semantic_hash(), a2.semantic_hash());
    assert_eq!(
        a.semantic_hash(),
        b.semantic_hash(),
        "names do not enter the hash"
    );
    assert_eq!(b.name(), "cache_b");
    let c = prog.kernel("cache_c").unwrap();
    assert_ne!(a.semantic_hash(), c.semantic_hash());
    assert_eq!(a.eval_scalar(&[2.0, 3.0]).unwrap(), 3.0 * 8.0 - 34.5);
}

/// The ODE solver uses the compiled right-hand side transparently and gets
/// bit-identical trajectories.
#[test]
fn ode_with_native_rhs_is_bit_identical_to_interpreted() {
    let src = format!(
        "{}\nequation drive20() -> any:\n    return ode(rhs20, 0.0, [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 1.9, 2.0], 2.0, 0.000001, 0.000000001, 100000, [1.5, 0.25, 0.75], \"rk45\")\n",
        rhs20_source()
    );
    let prog = Prog::new(&src);
    let (plain, native) = run_both(&prog, "drive20");
    assert_eq!(format!("{plain:?}"), format!("{native:?}"));
}

fn run_both(prog: &Prog, driver: &str) -> (MathValue, MathValue) {
    let mut plain = prog.ctx();
    let mut native = prog.ctx();
    native.set_kernel_provider(Rc::new(sema_kernel::NativeKernels));
    let a = plain.call(driver, vec![]).expect("interpreted ode");
    let b = native.call(driver, vec![]).expect("native ode");
    (a, b)
}

const INSULIN: &str = r#"
equation insulin_signal_rhs(t: f64, state: Vec[f64], association_rate: f64, dissociation_rate: f64, cellular_gain: f64, molecular_integrity: f64, cellular_decay: f64, tissue_gain: f64, tissue_decay: f64) -> any:
    association_flux := association_rate * state[0]^2
    dissociation_flux := dissociation_rate * state[1]
    molecular_mass := state[0] + 2.0 * state[1]
    dimer_fraction := state[1] / molecular_mass
    return [
        0.0 - 2.0 * association_flux + 2.0 * dissociation_flux,
        association_flux - dissociation_flux,
        cellular_gain * molecular_integrity * dimer_fraction - cellular_decay * state[2],
        tissue_gain * state[2] - tissue_decay * state[3],
    ]

equation drive_insulin() -> any:
    return ode(insulin_signal_rhs, 0.0, [1.0, 0.2, 0.0, 0.0], 50.0, 0.000000001, 0.000000000001, 100000, [0.8, 0.05, 2.0, 1.0, 0.3, 0.6, 0.2], "rk45")
"#;

/// A stiff-ish 20-state chain: decay rates spanning three decades force many
/// small RK45 steps.
fn stiff20_source() -> String {
    let mut src = String::from(
        "equation stiff20(t: f64, y: Vec[f64], a: f64, b: f64) -> any:\n    return [\n",
    );
    for i in 0..20 {
        let k = 10f64.powf(i as f64 * 3.0 / 19.0);
        let feed = if i == 0 {
            "a * cos(t)".to_string()
        } else {
            format!(
                "{:.6} * y[{}]",
                10f64.powf((i - 1) as f64 * 3.0 / 19.0),
                i - 1
            )
        };
        src.push_str(&format!(
            "        {feed} - {k:.6} * y[{i}] - b * y[{i}]^3,\n"
        ));
    }
    src.push_str("    ]\n\nequation drive_stiff() -> any:\n    return ode(stiff20, 0.0, [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 3.0, 0.000001, 0.000000001, 1000000, [1.0, 0.01], \"rk45\")\n");
    src
}

#[test]
fn insulin_and_stiff_ode_native_equal_interpreted() {
    for (src, driver) in [
        (INSULIN.to_string(), "drive_insulin"),
        (stiff20_source(), "drive_stiff"),
    ] {
        let prog = Prog::new(&src);
        let (plain, native) = run_both(&prog, driver);
        assert_eq!(format!("{plain:?}"), format!("{native:?}"), "{driver}");
    }
}

fn time<F: FnMut() -> f64>(iterations: usize, mut f: F) -> (f64, f64) {
    let start = Instant::now();
    let mut acc = 0.0;
    for _ in 0..iterations {
        acc += f();
    }
    (start.elapsed().as_nanos() as f64 / iterations as f64, acc)
}

/// Micro-benchmark: ns/call compiled vs interpreted, and ODE wall-time
/// speed-ups. Run with `--release -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_kernels_and_ode() {
    let prog = Prog::new(PHYSICS);
    println!("backend: {:?}", sema_kernel::backend());
    for (name, args) in [
        ("lj", vec![1.1, 1.0, 1.0]),
        ("debye_huckel", vec![1.3, 1.0, -1.0, 0.7, 0.5]),
        ("hh_n", vec![-60.0, 0.3]),
        ("hh_m_inf", vec![-60.0]),
    ] {
        let k = prog.kernel(name).unwrap().scalar_fn().unwrap();
        let (native, acc) = time(5_000_000, || k.call(&args));
        let mut ctx = prog.ctx();
        let margs: Vec<MathValue> = args.iter().map(|x| MathValue::Num(*x)).collect();
        let (interp, _) = time(20_000, || {
            numbers(ctx.call(name, margs.clone()).unwrap())[0]
        });
        println!("{name:>14}: native {native:7.2} ns/call  interpreted {interp:9.1} ns/call  ({:.0}x)  [{acc:e}]", interp / native);
    }
    let table = prog.table.clone();
    let resolve = move |n: &str| table.get(n).cloned();
    let (_, dlj) = sema_kernel::derive(&prog.f("lj"), "r", &resolve).unwrap();
    let dlj = dlj.scalar_fn().unwrap();
    let (native, _) = time(5_000_000, || dlj.call(&[1.1, 1.0, 1.0]));
    println!("{:>14}: native {native:7.2} ns/call", "dlj/dr");

    let rhs_prog = Prog::new(&rhs20_source());
    let rk = rhs_prog.kernel("rhs20").unwrap().rhs_fn(20, 3).unwrap();
    let y: Vec<f64> = (0..20).map(|i| 0.05 * i as f64).collect();
    let mut dy = vec![0.0; 20];
    let (native, _) = time(2_000_000, || {
        rk.call(0.1, &y, &[1.5, 0.25, 0.75], &mut dy);
        dy[3]
    });
    let mut ctx = rhs_prog.ctx();
    let margs = vec![
        MathValue::Num(0.1),
        MathValue::Vector(y.clone()),
        MathValue::Num(1.5),
        MathValue::Num(0.25),
        MathValue::Num(0.75),
    ];
    let (interp, _) = time(5_000, || {
        numbers(ctx.call("rhs20", margs.clone()).unwrap())[3]
    });
    println!(
        "{:>14}: native {native:7.2} ns/call  interpreted {interp:9.1} ns/call  ({:.0}x)",
        "rhs20",
        interp / native
    );

    for (src, driver) in [
        (INSULIN.to_string(), "drive_insulin"),
        (stiff20_source(), "drive_stiff"),
        (
            format!(
                "{}\nequation drive20() -> any:\n    return ode(rhs20, 0.0, [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 1.9, 2.0], 5.0, 0.000001, 0.000000001, 100000, [1.5, 0.25, 0.75], \"rk45\")\n",
                rhs20_source()
            ),
            "drive20",
        ),
    ] {
        let prog = Prog::new(&src);
        let mut plain = prog.ctx();
        let mut native = prog.ctx();
        native.set_kernel_provider(Rc::new(sema_kernel::NativeKernels));
        let start = Instant::now();
        let a = plain.call(driver, vec![]).unwrap();
        let t_plain = start.elapsed();
        let start = Instant::now();
        let b = native.call(driver, vec![]).unwrap();
        let t_native = start.elapsed();
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        let steps = match &a {
            MathValue::Tuple(items) => format!("{:?}/{:?}", items[1], items[2]),
            _ => String::new(),
        };
        println!(
            "{driver:>14}: interpreted {:9.2} ms  native {:8.2} ms  speed-up {:6.1}x  (steps accepted/rejected {steps})",
            t_plain.as_secs_f64() * 1e3,
            t_native.as_secs_f64() * 1e3,
            t_plain.as_secs_f64() / t_native.as_secs_f64()
        );
    }
}

#[test]
fn sibling_local_energy_and_native_force_derivatives_share_lexical_scope() {
    for global in ["", "equation helper(x: f64) -> f64:\n    return 100 * x\n"] {
        let prog = Prog::new(&format!("{global}equation energy(r: f64) -> f64:\n    helper(x) := x^2\n    local(x) := helper(x)\n    return local(r)\n"));
        let table = prog.table.clone();
        let resolve = move |name: &str| table.get(name).cloned();
        let (derived, kernel) = sema_kernel::derive(&prog.f("energy"), "r", &resolve).unwrap();
        assert_eq!(
            prog.kernel("energy").unwrap().eval_scalar(&[3.0]).unwrap(),
            9.0
        );
        assert_eq!(kernel.eval_scalar(&[3.0]).unwrap(), 6.0);
        assert_eq!(
            numbers(
                prog.ctx()
                    .call_def(&derived, vec![MathValue::Num(3.0)])
                    .unwrap()
            ),
            vec![6.0]
        );
        assert_eq!(-kernel.scalar_fn().unwrap().call(&[3.0]), -6.0);
    }
}
