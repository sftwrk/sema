//! Kernel correctness against analytic ground truth (LANGUAGE §5.28).

use sema_core::parser;
use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, EquationDef, MathExpr};
use sema_math::{EvalCtx, MathError, MathValue};

/// Parse a single `equation` declaration from source.
fn equation(src: &str) -> EquationDef {
    let module = parser::parse(src).expect("parse");
    for d in module.decls {
        if let DeclKind::Equation(eq) = d.kind {
            return *eq;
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
    let eq = equation(&format!("equation probe() -> f64:\n    return {expr_src}\n"));
    let mut ctx = EvalCtx::new();
    for (n, v) in vars {
        ctx.set_var(n, v.clone());
    }
    eval_return(&mut ctx, &eq)
}

fn num(v: Result<MathValue, MathError>) -> f64 {
    v.expect("value").as_f64().expect("scalar")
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

// ---- big operators + quantifiers -----------------------------------------

#[test]
fn sum_and_prod() {
    assert_eq!(num(eval_expr(&[], "sum(i in 0..5) i")), 10.0); // 0+1+2+3+4
    assert_eq!(num(eval_expr(&[], "prod(i in 1..5) i")), 24.0); // 1*2*3*4
    assert_eq!(num(eval_expr(&[], "Σ_{i ∈ 0..4} i^2")), 14.0); // 0+1+4+9
}

#[test]
fn quantifiers() {
    assert_eq!(eval_expr(&[], "∀ x ∈ 1..5 : x > 0").unwrap().as_f64(), Some(1.0));
    assert_eq!(eval_expr(&[], "∀ x ∈ 0..5 : x > 0").unwrap().as_f64(), Some(0.0));
    assert_eq!(eval_expr(&[], "∃ x ∈ 0..5 : x == 3").unwrap().as_f64(), Some(1.0));
    assert_eq!(eval_expr(&[], "exists! x in 0..5 : x == 3").unwrap().as_f64(), Some(1.0));
}

#[test]
fn unbounded_quantifier_errors() {
    let err = eval_expr(&[], "∀ x ∈ Reals(2) : x > 0");
    assert!(matches!(err, Err(MathError::UnboundedDomain) | Err(MathError::DomainError { .. })));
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
    // inner + norms
    assert_close(num(eval_expr(&[], "⟨[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]⟩")), 32.0, 1e-9, "inner");
    assert_close(num(eval_expr(&[], "‖[3.0, 4.0]‖_2")), 5.0, 1e-9, "norm2");
    assert_close(num(eval_expr(&[], "‖[3.0, -4.0]‖_1")), 7.0, 1e-9, "norm1");
}

#[test]
fn matmul_and_transpose() {
    // ([[1,2],[3,4]]^T * [1,1]) = [[1,3],[2,4]]*[1,1] = [4,6]
    let v = eval_expr(&[], "[[1.0, 2.0], [3.0, 4.0]]^T * [1.0, 1.0]").unwrap();
    assert_eq!(v.as_vector(), Some(vec![4.0, 6.0]));
}

// ---- autodiff ------------------------------------------------------------

#[test]
fn gradient_polynomial() {
    // ∇(x^2 + 3*y) at (1,1) == (2, 3)   [sorted vars: x, y]
    let g = eval_expr(&[("x", MathValue::Num(1.0)), ("y", MathValue::Num(1.0))], "∇(x^2 + 3*y)").unwrap();
    assert_eq!(g.as_vector(), Some(vec![2.0, 3.0]));
}

#[test]
fn partial_and_deriv() {
    let p = num(eval_expr(&[("x", MathValue::Num(3.0)), ("t", MathValue::Num(2.0))], "∂(x^2 + t)/∂x"));
    assert_close(p, 6.0, 1e-9, "partial x");
    let d = num(eval_expr(&[("x", MathValue::Num(2.0))], "d/dx (x^3)"));
    assert_close(d, 12.0, 1e-9, "deriv x^3 at 2");
}

#[test]
fn hessian_quadratic() {
    // ∇²(x^2 + y^2) == [[2,0],[0,2]]
    let h = eval_expr(&[("x", MathValue::Num(1.0)), ("y", MathValue::Num(1.0))], "∇^2 (x^2 + y^2)").unwrap();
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
fn not_differentiable_abs_at_zero() {
    let e = eval_expr(&[("x", MathValue::Num(0.0))], "d/dx |x|");
    assert!(matches!(e, Err(MathError::NotDifferentiable { .. })));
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
    if let MathValue::Approx { value, converged, .. } = r {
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
    assert!(!matches!(r, MathValue::Approx { .. }), "discrete argmin is exact");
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
    assert_close(num(eval_expr(&[], "E([1.0, 2.0, 3.0, 4.0])")), 2.5, 1e-9, "mean");
    assert_close(num(eval_expr(&[], "H([0.5, 0.5])")), 2.0_f64.ln() * 1.0, 1e-9, "entropy uniform-2");
    // KL(p||p) == 0
    assert_close(num(eval_expr(&[], "D_KL([0.5, 0.5], [0.5, 0.5])")), 0.0, 1e-12, "kl self");
    // KL positive when different
    assert!(num(eval_expr(&[], "D_KL([0.9, 0.1], [0.5, 0.5])")) > 0.0);
}

#[test]
fn factorial_and_binomial() {
    assert_eq!(num(eval_expr(&[], "5!")), 120.0);
    assert_eq!(num(eval_expr(&[], "C(5, 2)")), 10.0);
}

// ---- sets / logic --------------------------------------------------------

#[test]
fn sets_and_logic() {
    assert_eq!(eval_expr(&[], "3 ∈ {1, 2, 3}").unwrap().as_f64(), Some(1.0));
    assert_eq!(eval_expr(&[], "5 ∈ {1, 2, 3}").unwrap().as_f64(), Some(0.0));
    assert_eq!(eval_expr(&[], "{1, 2} ⊆ {1, 2, 3}").unwrap().as_f64(), Some(1.0));
    assert_eq!(eval_expr(&[], "true ⇒ false").unwrap().as_f64(), Some(0.0));
    assert_eq!(eval_expr(&[], "(1 < 2) ∧ (2 < 3)").unwrap().as_f64(), Some(1.0));
}

// ---- not-implemented (honestly partial) ----------------------------------

#[test]
fn spectrum_not_implemented() {
    let e = eval_expr(&[], "spectrum([[1.0, 0.0], [0.0, 2.0]])");
    assert!(matches!(e, Err(MathError::NotImplemented { .. })));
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
    ctx.eval(&expr).unwrap().as_vector().expect("gradient vector")
}

/// Build the AST for `∇ridge_loss(w, X, y, lam)` by parsing an equation.
fn grad_call_expr() -> MathExpr {
    let eq = equation("equation probe() -> f64:\n    return ∇ridge_loss(w, X, y, lam)\n");
    for item in eq.body {
        if let EqItemKind::Return(e) = item.kind {
            return e;
        }
    }
    unreachable!()
}
