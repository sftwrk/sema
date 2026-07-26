//! Kernel correctness against analytic ground truth (LANGUAGE §5.28).

use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use sema_core::ast::DeclKind;
use sema_core::math_ast::{DiffKind, EqItemKind, EquationDef, MathExpr, MathKind};
use sema_core::parser;
use sema_math::{convolution, cross_correlation, EvalCtx, MathError, MathTruth, MathValue};

/// Parse a single `equation` declaration from source.
fn equation(src: &str) -> Rc<EquationDef> {
    let module = parser::parse(src).expect("parse");
    for d in module.decls {
        if let DeclKind::Equation(eq) = d.kind {
            return Rc::new(*eq);
        }
    }
    panic!("no equation in source");
}

/// Evaluate the `return` expression of a one-line equation body under `ctx`.
fn eval_return(ctx: &mut EvalCtx, eq: &EquationDef) -> Result<MathValue, MathError> {
    for item in &eq.body {
        if let EqItemKind::Return(e) = &item.kind {
            return ctx.eval(e);
        }
    }
    panic!("equation has no return");
}

/// Parse `equation probe(): return <expr>` and evaluate it, seeding vars first.
fn eval_expr(vars: &[(&str, MathValue)], expr_src: &str) -> Result<MathValue, MathError> {
    let eq = equation(&format!(
        "equation probe() -> f64:\n    return {expr_src}\n"
    ));
    let mut ctx = EvalCtx::new();
    for (n, v) in vars {
        ctx.set_var(n, v.clone());
    }
    eval_return(&mut ctx, &eq)
}

fn return_expr(expr_src: &str) -> MathExpr {
    let eq = equation(&format!(
        "equation probe() -> f64:\n    return {expr_src}\n"
    ));
    eq.body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expr) => Some(expr.clone()),
            _ => None,
        })
        .expect("return expression")
}

fn num(v: Result<MathValue, MathError>) -> f64 {
    v.expect("value").as_f64().expect("scalar")
}

fn truth(expr: &str) -> MathTruth {
    match eval_expr(&[], expr).expect("truth value") {
        MathValue::Truth(value) => value,
        other => panic!("expected Truth, got {other:?}"),
    }
}

fn boolean(expr: &str) -> bool {
    match eval_expr(&[], expr).expect("boolean value") {
        MathValue::Bool(value) => value,
        other => panic!("expected bool, got {other:?}"),
    }
}

fn approx_inner(v: MathValue) -> MathValue {
    match v {
        MathValue::Approx { value, .. } => *value,
        other => other,
    }
}

fn assert_close(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() < tol, "{what}: {a} != {b}");
}

fn dense_square(side: usize) -> MathValue {
    MathValue::Matrix {
        rows: side,
        cols: side,
        data: vec![0.0; side * side],
    }
}

fn assert_resource_limited(result: Result<MathValue, MathError>, operation: &str) {
    match result {
        Err(MathError::ResourceLimit { msg }) => {
            assert!(msg.contains(operation), "{msg}");
        }
        other => panic!("expected {operation} ResourceLimit, got {other:?}"),
    }
}

// ---- big operators + quantifiers -----------------------------------------

#[test]
fn sum_and_prod() {
    assert_eq!(num(eval_expr(&[], "sum(i in 0..5) i")), 10.0); // 0+1+2+3+4
    assert_eq!(num(eval_expr(&[], "prod(i in 1..5) i")), 24.0); // 1*2*3*4
    assert_eq!(num(eval_expr(&[], "Σ_{i ∈ 0..4} i^2")), 14.0); // 0+1+4+9
}

#[test]
fn quantifiers() {
    assert_eq!(truth("∀ x ∈ 1..5 : x > 0"), MathTruth::True);
    assert_eq!(truth("∀ x ∈ 0..5 : x > 0"), MathTruth::False);
    assert_eq!(truth("∃ x ∈ 0..5 : x == 3"), MathTruth::True);
    assert_eq!(truth("exists! x in 0..5 : x == 3"), MathTruth::True);
}

#[test]
fn unbounded_quantifier_errors() {
    let err = eval_expr(&[], "∀ x ∈ Reals(2) : x > 0");
    assert!(matches!(
        err,
        Err(MathError::UnboundedDomain) | Err(MathError::DomainError { .. })
    ));
}

// ---- linear algebra ------------------------------------------------------

#[test]
fn matrix_kernels() {
    let m = "[[1.0, 2.0], [3.0, 4.0]]";
    assert_close(num(eval_expr(&[], &format!("det({m})"))), -2.0, 1e-9, "det");
    assert_close(num(eval_expr(&[], &format!("tr({m})"))), 5.0, 1e-9, "trace");
    assert_eq!(num(eval_expr(&[], &format!("rank({m})"))), 2.0);
    // solve [[2,0],[0,4]] x = [2,8] -> [1,2]
    let sol = eval_expr(&[], "solve([[2.0, 0.0], [0.0, 4.0]], [2.0, 8.0])").unwrap();
    assert_eq!(sol.as_vector(), Some(vec![1.0, 2.0]));
    let inv = eval_expr(&[], "inv([[4.0, 7.0], [2.0, 6.0]])").unwrap();
    let MathValue::Matrix { data, .. } = inv else {
        panic!("inverse did not return a matrix");
    };
    for (actual, expected) in data.iter().zip([0.6, -0.7, -0.2, 0.4]) {
        assert_close(*actual, expected, 1e-12, "inverse");
    }
    assert_eq!(
        eval_expr(&[], "proj([2.0, 3.0], [1.0, 0.0])")
            .unwrap()
            .as_vector(),
        Some(vec![2.0, 0.0])
    );
    assert_eq!(
        eval_expr(&[], "convolution([1.0, 2.0], [1.0, 1.0])")
            .unwrap()
            .as_vector(),
        Some(vec![1.0, 3.0, 2.0])
    );
    assert_eq!(
        eval_expr(&[], "cross_correlation([1.0, 2.0, 3.0], [4.0, 5.0])")
            .unwrap()
            .as_vector(),
        Some(vec![5.0, 14.0, 23.0, 12.0])
    );
    // inner + norms
    assert_close(
        num(eval_expr(&[], "⟨[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]⟩")),
        32.0,
        1e-9,
        "inner",
    );
    assert_close(num(eval_expr(&[], "‖[3.0, 4.0]‖_2")), 5.0, 1e-9, "norm2");
    assert_close(num(eval_expr(&[], "‖[3.0, -4.0]‖_1")), 7.0, 1e-9, "norm1");
}

#[test]
fn checked_decompositions_are_public_and_exact_arity() {
    let qr = eval_expr(&[], "qr([[1.0, 2.0], [3.0, 4.0]])").unwrap();
    let MathValue::Tuple(parts) = qr else {
        panic!("qr did not return (Q, R)")
    };
    assert!(matches!(
        parts.as_slice(),
        [MathValue::Matrix { .. }, MathValue::Matrix { .. }]
    ));

    let decomposition = eval_expr(&[], "eigh([[2.0, 1.0], [1.0, 2.0]])").unwrap();
    let MathValue::Tuple(parts) = decomposition else {
        panic!("eigh did not return (eigenvalues, eigenvectors)")
    };
    let values = parts[0].as_vector().unwrap();
    assert_close(values[0], 1.0, 1e-12, "first eigenvalue");
    assert_close(values[1], 3.0, 1e-12, "second eigenvalue");
    assert!(matches!(
        eval_expr(&[], "eigh([[1.0, 2.0], [0.0, 1.0]])"),
        Err(MathError::NonSymmetric { .. })
    ));
    // `eig`/`eigenvalues`/`eigenvectors` were once unimplemented and this loop
    // asserted that. They now return real spectra, so what needs defending is
    // the shape contract: `eig` yields the (values, vectors) pair while the two
    // narrow spellings yield one half each.
    let MathValue::Tuple(parts) = eval_expr(&[], "eig([[2.0, 0.0], [0.0, 3.0]])").unwrap() else {
        panic!("eig did not return (eigenvalues, eigenvectors)")
    };
    assert_eq!(parts.len(), 2, "eig returns exactly (values, vectors)");
    let values = parts[0].as_vector().unwrap();
    assert_close(values[0], 2.0, 1e-12, "eig first eigenvalue");
    assert_close(values[1], 3.0, 1e-12, "eig second eigenvalue");
    let only_values = eval_expr(&[], "eigenvalues([[2.0, 0.0], [0.0, 3.0]])").unwrap();
    let only_values = only_values.as_vector().unwrap();
    assert_close(only_values[0], 2.0, 1e-12, "eigenvalues first");
    assert_close(only_values[1], 3.0, 1e-12, "eigenvalues second");
    assert!(eval_expr(&[], "eigenvectors([[2.0, 0.0], [0.0, 3.0]])").is_ok());
    for expression in [
        "det()",
        "inv([[1.0]], [[2.0]])",
        "solve([[1.0]])",
        "qr()",
        "eigh([[1.0]], missing)",
        "eig([[1.0]], missing)",
    ] {
        assert!(matches!(
            eval_expr(&[], expression),
            Err(MathError::ShapeError { .. })
        ));
    }
}

#[test]
fn checked_linalg_rejects_bool_inputs_and_preserves_typed_errors() {
    for expression in ["det([[true]])", "solve([[true]], [1.0])"] {
        assert!(matches!(
            eval_expr(&[], expression),
            Err(MathError::DTypeError { .. })
        ));
    }
    assert!(matches!(
        eval_expr(&[], "inv([[1.0, 2.0], [2.0, 4.0]])"),
        Err(MathError::SingularMatrix { .. })
    ));
}

#[test]
fn matmul_and_transpose() {
    // ([[1,2],[3,4]]^T * [1,1]) = [[1,3],[2,4]]*[1,1] = [4,6]
    let v = eval_expr(&[], "[[1.0, 2.0], [3.0, 4.0]]^T * [1.0, 1.0]").unwrap();
    assert_eq!(v.as_vector(), Some(vec![4.0, 6.0]));
}

#[test]
fn matrix_resource_caps_preflight_allocations_and_cubic_work() {
    let impossible = MathValue::Matrix {
        rows: usize::MAX,
        cols: 0,
        data: Vec::new(),
    };
    assert_resource_limited(eval_expr(&[("a", impossible)], "a^T"), "transpose");

    let expensive = dense_square(220);
    let rhs = MathValue::Vector(vec![0.0; 220]);
    for (expression, operation) in [
        ("a * a", "matrix multiplication"),
        ("det(a)", "determinant"),
        ("rank(a)", "matrix rank"),
        ("solve(a, b)", "linear solve"),
        ("inv(a)", "matrix inverse"),
    ] {
        assert_resource_limited(
            eval_expr(&[("a", expensive.clone()), ("b", rhs.clone())], expression),
            operation,
        );
    }

    let kron_input = dense_square(32);
    assert_resource_limited(
        eval_expr(&[("a", kron_input.clone()), ("b", kron_input)], "a ⊗ b"),
        "Kronecker product",
    );
    assert_resource_limited(
        eval_expr(
            &[
                ("a", MathValue::Vector(vec![0.0; 1_001])),
                ("b", MathValue::Vector(vec![0.0; 1_001])),
            ],
            "outer(a, b)",
        ),
        "outer product",
    );
}

#[test]
fn vector_linalg_resource_caps_preflight_projection_and_convolution() {
    assert_resource_limited(
        eval_expr(
            &[("v", MathValue::Vector(vec![0.0; 1_000_001]))],
            "proj(v, v)",
        ),
        "projection",
    );

    let mut output_heavy = vec![0.0; 500_001];
    output_heavy[0] = f64::INFINITY;
    let output_heavy = MathValue::Vector(output_heavy);
    assert_resource_limited(
        eval_expr(
            &[("a", output_heavy.clone()), ("b", output_heavy)],
            "convolution(a, b)",
        ),
        "convolution",
    );
    let mut output_heavy = vec![0.0; 500_001];
    output_heavy[0] = f64::INFINITY;
    let output_heavy = MathValue::Vector(output_heavy);
    assert_resource_limited(
        eval_expr(
            &[("a", output_heavy.clone()), ("b", output_heavy)],
            "correlate(a, b)",
        ),
        "cross-correlation",
    );

    let work_heavy = MathValue::Vector(vec![0.0; 4_000]);
    assert_resource_limited(
        eval_expr(
            &[("a", work_heavy.clone()), ("b", work_heavy)],
            "convolution(a, b)",
        ),
        "convolution",
    );
    let work_heavy = MathValue::Vector(vec![0.0; 4_000]);
    assert_resource_limited(
        eval_expr(
            &[("a", work_heavy.clone()), ("b", work_heavy)],
            "cross_correlation(a, b)",
        ),
        "cross-correlation",
    );

    let huge = MathValue::exact(BigRational::from_integer(
        BigInt::from(1_u8) << 20_000_usize,
    ));
    let mut lossy = vec![MathValue::Num(0.0); 4_000];
    lossy[0] = huge;
    let lossy = MathValue::List(lossy);
    let finite = MathValue::List(vec![MathValue::Num(0.0); 4_000]);
    for (kernel, operation) in [
        (
            convolution as fn(&MathValue, &MathValue) -> Result<MathValue, MathError>,
            "convolution",
        ),
        (cross_correlation, "cross-correlation"),
    ] {
        assert_resource_limited(kernel(&lossy, &finite), operation);
    }
}

#[test]
fn full_convolution_is_finite_nonempty_and_compensated() {
    assert_eq!(
        eval_expr(&[], "convolution([1.0, 2.0], [3.0, 4.0])")
            .unwrap()
            .as_vector()
            .unwrap(),
        vec![3.0, 10.0, 8.0]
    );
    for (expression, kind) in [
        ("convolution([], [1.0])", "DomainError:"),
        ("convolve([1.0], [inf])", "NonFinite:"),
        ("convolution([true], [1.0])", "DTypeError:"),
        ("convolve([[1.0]], [1.0])", "ShapeError:"),
        ("convolution([1e308], [1e308])", "NonFinite:"),
    ] {
        let error = eval_expr(&[], expression).unwrap_err().to_string();
        assert!(error.starts_with(kind), "{expression}: {error}");
    }
}

#[test]
fn full_cross_correlation_is_finite_nonempty_and_compensated() {
    for name in ["cross_correlation", "correlate"] {
        assert_eq!(
            eval_expr(&[], &format!("{name}([1.0, 2.0, 3.0], [4.0, 5.0])"))
                .unwrap()
                .as_vector()
                .unwrap(),
            vec![5.0, 14.0, 23.0, 12.0]
        );
    }
    for (expression, kind) in [
        ("cross_correlation([], [1.0])", "DomainError:"),
        ("correlate([1.0], [inf])", "NonFinite:"),
        ("cross_correlation([true], [1.0])", "DTypeError:"),
        ("correlate([[1.0]], [1.0])", "ShapeError:"),
        ("cross_correlation([1e308], [1e308])", "NonFinite:"),
        ("correlate([1.0])", "ShapeError:"),
    ] {
        let error = eval_expr(&[], expression).unwrap_err().to_string();
        assert!(error.starts_with(kind), "{expression}: {error}");
    }
}

// ---- autodiff ------------------------------------------------------------

#[test]
fn gradient_polynomial() {
    // ∇(x^2 + 3*y) at (1,1) == (2, 3)   [sorted vars: x, y]
    let g = eval_expr(
        &[("x", MathValue::Num(1.0)), ("y", MathValue::Num(1.0))],
        "∇(x^2 + 3*y)",
    )
    .unwrap();
    assert_eq!(g.as_vector(), Some(vec![2.0, 3.0]));
}

#[test]
fn partial_and_deriv() {
    let p = num(eval_expr(
        &[("x", MathValue::Num(3.0)), ("t", MathValue::Num(2.0))],
        "∂(x^2 + t)/∂x",
    ));
    assert_close(p, 6.0, 1e-9, "partial x");
    let d = num(eval_expr(&[("x", MathValue::Num(2.0))], "d/dx (x^3)"));
    assert_close(d, 12.0, 1e-9, "deriv x^3 at 2");
}

#[test]
fn hessian_quadratic() {
    // ∇²(x^2 + y^2) == [[2,0],[0,2]]
    let h = eval_expr(
        &[("x", MathValue::Num(1.0)), ("y", MathValue::Num(1.0))],
        "∇^2 (x^2 + y^2)",
    )
    .unwrap();
    if let MathValue::Matrix { rows, cols, data } = h {
        assert_eq!((rows, cols), (2, 2));
        assert_close(data[0], 2.0, 1e-3, "h00");
        assert_close(data[1], 0.0, 1e-3, "h01");
        assert_close(data[3], 2.0, 1e-3, "h11");
    } else {
        panic!("hessian not a matrix");
    }
}

#[test]
fn ascii_jacobian_and_hessian_evaluate() {
    let vars = &[("x", MathValue::Num(2.0)), ("y", MathValue::Num(3.0))];
    let j = eval_expr(vars, "jacobian([x^2, x*y])").unwrap();
    let MathValue::Matrix { rows, cols, data } = j else {
        panic!("jacobian not a matrix");
    };
    assert_eq!((rows, cols), (2, 2));
    assert_close(data[0], 4.0, 1e-9, "j00");
    assert_close(data[1], 0.0, 1e-9, "j01");
    assert_close(data[2], 3.0, 1e-9, "j10");
    assert_close(data[3], 2.0, 1e-9, "j11");

    let h = eval_expr(vars, "hessian(x^2 + y^2)").unwrap();
    let MathValue::Matrix { rows, cols, data } = h else {
        panic!("hessian not a matrix");
    };
    assert_eq!((rows, cols), (2, 2));
    assert_close(data[0], 2.0, 1e-3, "h00");
    assert_close(data[1], 0.0, 1e-3, "h01");
    assert_close(data[3], 2.0, 1e-3, "h11");
}

#[test]
fn not_differentiable_abs_at_zero() {
    let e = eval_expr(&[("x", MathValue::Num(0.0))], "d/dx |x|");
    assert!(matches!(e, Err(MathError::NotDifferentiable { .. })));
}

#[test]
fn gradient_preflights_quadratic_seed_storage() {
    let definition = equation("equation first(w: Vec) -> f64:\n    return w[0]\n");
    let mut ctx = EvalCtx::new();
    ctx.register(&definition);
    ctx.set_var("w", MathValue::Vector(vec![0.0; 1_001]));

    assert_resource_limited(ctx.eval(&return_expr("∇first(w)")), "gradient");
}

#[test]
fn jacobian_preflights_output_elements_before_dual_seeding() {
    let names: Vec<String> = (0..1_000).map(|index| format!("x{index}")).collect();
    let mut outputs = names.clone();
    outputs.push(names[0].clone());
    let mut ctx = EvalCtx::new();
    for name in &names {
        ctx.set_var(name, MathValue::Num(1.0));
    }

    let output = return_expr(&format!("[{}]", outputs.join(", ")));
    let target = MathExpr {
        span: output.span,
        kind: MathKind::Diff {
            op: DiffKind::Jacobian,
            target: Box::new(output),
        },
    };
    assert_resource_limited(ctx.eval(&target), "jacobian");
}

#[test]
fn hessian_preflights_cubic_work() {
    let names: Vec<String> = (0..171).map(|index| format!("x{index}")).collect();
    let mut ctx = EvalCtx::new();
    for name in &names {
        ctx.set_var(name, MathValue::Num(1.0));
    }
    let terms = names
        .iter()
        .map(|name| format!("{name}^2"))
        .collect::<Vec<_>>()
        .join(" + ");

    assert_resource_limited(ctx.eval(&return_expr(&format!("∇^2 ({terms})"))), "hessian");
}

#[test]
fn differentiated_calls_enforce_arity_and_isolate_stale_scope() {
    let pair = equation("equation pair(w: Vec, scale: f64) -> f64:\n    return w[0] * scale\n");
    let nested = equation("equation nested(w: Vec) -> f64:\n    return pair(w)\n");
    let scaled = equation("equation scaled(w: Vec) -> f64:\n    return pair(w, 4.0)\n");
    let leaked = equation("equation leaked(w: Vec) -> f64:\n    return w[0] * secret\n");
    let mut ctx = EvalCtx::new();
    for definition in [&pair, &nested, &scaled, &leaked] {
        ctx.register(definition);
    }
    ctx.set_var("w", MathValue::Vector(vec![2.0]));
    ctx.set_var("scale", MathValue::Num(3.0));
    ctx.set_var("secret", MathValue::Num(7.0));

    for expression in ["∇pair(w)", "∇pair(w, scale, secret)", "∇nested(w)"] {
        assert!(matches!(
            ctx.eval(&return_expr(expression)),
            Err(MathError::ShapeError { .. })
        ));
    }
    assert!(matches!(
        ctx.eval(&return_expr("∇leaked(w)")),
        Err(MathError::Undefined { name }) if name == "secret"
    ));
    assert_eq!(
        ctx.eval(&return_expr("∇scaled(w)")).unwrap().as_f64(),
        Some(4.0)
    );
}

// ---- numeric solvers -----------------------------------------------------

#[test]
fn integral_simpson() {
    let v = approx_inner(eval_expr(&[], "∫_{0.0}^{1.0} x^2 dx").unwrap());
    assert_close(v.as_f64().unwrap(), 1.0 / 3.0, 1e-6, "∫x²");
}

#[test]
fn fixed_point_cos() {
    // Fix(cos, 1.0) -> Dottie number ~0.739085
    let eq = equation("equation probe() -> f64:\n    return Fix(cos, 1.0)\n");
    let mut ctx = EvalCtx::new();
    let r = eval_return(&mut ctx, &eq).unwrap();
    if let MathValue::Approx {
        value, converged, ..
    } = r
    {
        assert!(converged, "fixed point should converge");
        assert_close(value.as_f64().unwrap(), 0.739085, 1e-4, "dottie");
    } else {
        panic!("Fix should return Approx");
    }
}

#[test]
fn argmin_interval() {
    // argmin_{x ∈ [0.0, 4.0]} (x-2)^2 ~ 2
    let r = approx_inner(eval_expr(&[], "argmin_{x ∈ [0.0, 4.0]} (x - 2.0)^2").unwrap());
    assert_close(r.as_f64().unwrap(), 2.0, 1e-4, "argmin interval");
}

#[test]
fn argmin_discrete_exact() {
    // discrete domain -> exact point, not Approx
    let r = eval_expr(&[], "argmin_{x ∈ 0..10} (x - 3) * (x - 3)").unwrap();
    assert_eq!(r.as_f64(), Some(3.0));
    assert!(
        !matches!(r, MathValue::Approx { .. }),
        "discrete argmin is exact"
    );
}

#[test]
fn argmin_reals_quadratic() {
    // argmin over R^2 of ‖w - [1,2]‖² ~ [1,2]
    let eq = equation(
        "equation fit() -> f64:\n    return argmin_{w ∈ Reals(2)} ((w[0] - 1.0)^2 + (w[1] - 2.0)^2)\n",
    );
    let mut ctx = EvalCtx::new();
    let r = approx_inner(eval_return(&mut ctx, &eq).unwrap());
    let v = r.as_vector().expect("vector");
    assert_close(v[0], 1.0, 1e-2, "w0");
    assert_close(v[1], 2.0, 1e-2, "w1");
}

// ---- probability / information -------------------------------------------

#[test]
fn probability_kernels() {
    assert_close(
        num(eval_expr(&[], "E([1.0, 2.0, 3.0, 4.0])")),
        2.5,
        1e-9,
        "mean",
    );
    assert_close(
        num(eval_expr(&[], "H([0.5, 0.5])")),
        2.0_f64.ln() * 1.0,
        1e-9,
        "entropy uniform-2",
    );
    // KL(p||p) == 0
    assert_close(
        num(eval_expr(&[], "D_KL([0.5, 0.5], [0.5, 0.5])")),
        0.0,
        1e-12,
        "kl self",
    );
    // KL positive when different
    assert!(num(eval_expr(&[], "D_KL([0.9, 0.1], [0.5, 0.5])")) > 0.0);
}

#[test]
fn factorial_and_binomial() {
    assert_eq!(num(eval_expr(&[], "5!")), 120.0);
    assert_eq!(num(eval_expr(&[], "C(5, 2)")), 10.0);
}

#[test]
fn floor_division_matches_python_sign_rules() {
    assert_eq!(num(eval_expr(&[], "7 // 3")), 2.0);
    assert_eq!(num(eval_expr(&[], "-7 // 3")), -3.0);
    assert_eq!(num(eval_expr(&[], "7 // -3")), -3.0);
    assert_eq!(num(eval_expr(&[], "-7 % 3")), 2.0);
    assert_eq!(num(eval_expr(&[], "7 % -3")), -2.0);
    assert_eq!(num(eval_expr(&[], "(-7 // 3) * 3 + (-7 % 3)")), -7.0);
    assert!(matches!(
        eval_expr(&[], "1 // 0"),
        Err(MathError::DomainError { .. })
    ));
}

// ---- sets / logic --------------------------------------------------------

#[test]
fn sets_and_logic() {
    assert!(boolean("3 ∈ {1, 2, 3}"));
    assert!(!boolean("5 ∈ {1, 2, 3}"));
    assert!(boolean("{1, 2} ⊆ {1, 2, 3}"));
    assert_eq!(truth("true ⇒ false"), MathTruth::False);
    assert_eq!(truth("(1 < 2) ∧ (2 < 3)"), MathTruth::True);
}

// ---- spectrum ------------------------------------------------------------

/// `spectrum` used to be a declared-but-unimplemented kernel and this test
/// asserted `NotImplemented`. It is implemented now, so the test defends the
/// actual contract: the eigenvalues of a diagonal matrix, in ascending order.
#[test]
fn spectrum_returns_ascending_eigenvalues() {
    let spectrum = eval_expr(&[], "spectrum([[1.0, 0.0], [0.0, 2.0]])").unwrap();
    let values = spectrum.as_vector().unwrap();
    assert_eq!(values.len(), 2);
    assert_close(values[0], 1.0, 1e-12, "first eigenvalue");
    assert_close(values[1], 2.0, 1e-12, "second eigenvalue");
}

// ---- end-to-end: ridge regression loss + gradient ------------------------

#[test]
fn ridge_loss_end_to_end() {
    let src = concat!(
        "equation ridge_loss(w: Vec, X: Matrix, y: Vec, lam: f64) -> f64:\n",
        "    n := 2\n",
        "    return (1.0 / n) * (Σ_{i ∈ 0..n} (⟨X[i], w⟩ - y[i])^2) + lam * ‖w‖_2^2\n",
    );
    let eq = equation(src);
    let mut ctx = EvalCtx::new();
    ctx.register(&eq);
    // X = [[1,0],[0,1]], y=[1,1], w=[0,0], lam=0 -> loss = (1/2)(1+1) = 1.0
    let args = vec![
        MathValue::Vector(vec![0.0, 0.0]),
        MathValue::List(vec![
            MathValue::Vector(vec![1.0, 0.0]),
            MathValue::Vector(vec![0.0, 1.0]),
        ]),
        MathValue::Vector(vec![1.0, 1.0]),
        MathValue::Num(0.0),
    ];
    let loss = ctx.call("ridge_loss", args).unwrap();
    assert_close(loss.as_f64().unwrap(), 1.0, 1e-9, "ridge loss at w=0");

    // Gradient of ridge_loss w.r.t. w at w=0: d/dw (1/2)Σ(x_i·w - y_i)² = -[1,1]
    let g = eval_grad_ridge(&mut ctx);
    assert_close(g[0], -1.0, 1e-6, "grad0");
    assert_close(g[1], -1.0, 1e-6, "grad1");
}

fn eval_grad_ridge(ctx: &mut EvalCtx) -> Vec<f64> {
    // Seed the call arguments as vars, then differentiate ∇ridge_loss(w,X,y,lam).
    ctx.set_var("w", MathValue::Vector(vec![0.0, 0.0]));
    ctx.set_var(
        "X",
        MathValue::List(vec![
            MathValue::Vector(vec![1.0, 0.0]),
            MathValue::Vector(vec![0.0, 1.0]),
        ]),
    );
    ctx.set_var("y", MathValue::Vector(vec![1.0, 1.0]));
    ctx.set_var("lam", MathValue::Num(0.0));
    let expr = grad_call_expr();
    ctx.eval(&expr)
        .unwrap()
        .as_vector()
        .expect("gradient vector")
}

/// Build the AST for `∇ridge_loss(w, X, y, lam)` by parsing an equation.
fn grad_call_expr() -> MathExpr {
    let eq = equation("equation probe() -> f64:\n    return ∇ridge_loss(w, X, y, lam)\n");
    for item in &eq.body {
        if let EqItemKind::Return(e) = &item.kind {
            return e.clone();
        }
    }
    unreachable!()
}
