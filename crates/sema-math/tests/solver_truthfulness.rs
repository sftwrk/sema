use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, EquationDef};
use sema_core::parser;
use sema_math::{EvalCtx, MathValue};

fn equation(src: &str) -> EquationDef {
    let module = parser::parse(src).expect("parse");
    module
        .decls
        .into_iter()
        .find_map(|decl| match decl.kind {
            DeclKind::Equation(equation) => Some(*equation),
            _ => None,
        })
        .expect("equation")
}

fn eval_expr(expr: &str) -> MathValue {
    let equation = equation(&format!("equation probe() -> f64:\n    return {expr}\n"));
    let expression = equation
        .body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expression) => Some(expression),
            _ => None,
        })
        .expect("return expression");
    EvalCtx::new().eval(expression).expect("evaluation")
}

fn approximation(value: MathValue) -> (MathValue, f64, bool, u32) {
    match value {
        MathValue::Approx {
            value,
            residual,
            converged,
            iterations,
            ..
        } => (*value, residual, converged, iterations),
        other => panic!("expected Approx, got {other:?}"),
    }
}

#[test]
fn smooth_integral_reports_its_estimated_error() {
    let (value, residual, converged, _) = approximation(eval_expr("∫_{0.0}^{1.0} sin(x) dx"));

    assert!(converged);
    assert!(residual.is_finite() && residual > 0.0 && residual < 1e-9);
    assert!((value.as_f64().expect("number") - (1.0 - 1.0_f64.cos())).abs() < 1e-9);
}

#[test]
fn singular_integral_does_not_claim_convergence_at_the_depth_bound() {
    let (_, residual, converged, iterations) = approximation(eval_expr(
        "∫_{0.0}^{1.0} (1.0 / sqrt(abs(x - 0.3141592653589793))) dx",
    ));

    assert!(!converged);
    assert!(residual > 1e-9);
    assert!(iterations > 40);
}

#[test]
fn unbounded_linear_optimization_does_not_claim_convergence() {
    let (_, residual, converged, iterations) =
        approximation(eval_expr("argmin_{x ∈ Reals(1)} -x[0]"));

    assert!(!converged);
    assert!(residual >= 1.0);
    assert_eq!(iterations, 4_000);
}

#[test]
fn infeasible_strict_constraint_does_not_claim_convergence() {
    let (_, residual, converged, _) = approximation(eval_expr(
        "argmin_{x ∈ Reals(1)} (x[0] - 1.0)^2 s.t. x[0] < x[0]",
    ));

    assert!(!converged);
    assert!(residual >= 1.0);
}

#[test]
fn stationary_maximum_does_not_claim_argmin_convergence() {
    let (_, residual, converged, _) = approximation(eval_expr("argmin_{x ∈ Reals(1)} -(x[0]^2)"));

    assert!(!converged);
    assert!(residual > 1.0);
}

#[test]
fn saddle_does_not_claim_argmin_convergence() {
    let (_, residual, converged, _) =
        approximation(eval_expr("argmin_{x ∈ Reals(2)} (x[0]^2 - x[1]^2)"));

    assert!(!converged);
    assert!(residual > 1.0);
}

#[test]
fn correlated_three_dimensional_saddle_does_not_claim_convergence() {
    let (_, residual, converged, _) = approximation(eval_expr(
        "argmin_{x ∈ Reals(3)} (x[0]^2 + x[1]^2 + x[2]^2 - 1.5 * (x[0]*x[1] + x[0]*x[2] + x[1]*x[2]))",
    ));

    assert!(!converged);
    assert!(residual > 0.9);
}

#[test]
fn oscillating_limit_does_not_claim_convergence() {
    let (_, residual, converged, iterations) =
        approximation(eval_expr("lim(x -> 0.0) cos(1.0 / x)"));

    assert!(!converged);
    assert!(residual > 1e-3);
    assert_eq!(iterations, 20);
}

#[test]
fn fractional_optimization_dimension_is_rejected() {
    let equation =
        equation("equation probe() -> f64:\n    return argmin_{x ∈ Reals(1.9)} x[0]^2\n");
    let expression = equation
        .body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expression) => Some(expression),
            _ => None,
        })
        .unwrap();

    assert!(EvalCtx::new()
        .eval(expression)
        .unwrap_err()
        .to_string()
        .contains("exact positive integer"));
}

#[test]
fn fixed_point_non_finite_iterate_is_a_domain_error() {
    let equation = equation("equation probe() -> f64:\n    return Fix(sqrt, -1.0)\n");
    let expression = equation
        .body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expression) => Some(expression),
            _ => None,
        })
        .unwrap();

    assert!(EvalCtx::new()
        .eval(expression)
        .unwrap_err()
        .to_string()
        .contains("non-finite"));
}

#[test]
fn equation_vectors_and_matrices_share_floor_division_semantics() {
    assert_eq!(
        eval_expr("[7.0, -7.0] // [3.0, 3.0]").as_vector().unwrap(),
        vec![2.0, -3.0]
    );
    assert_eq!(
        eval_expr("[[7.0, -7.0], [8.0, -8.0]] % 3.0").display(),
        "[[1, 2], [2, 1]]"
    );
}

#[test]
fn equation_collection_division_by_zero_is_typed() {
    let equation = equation("equation probe() -> Vec:\n    return [1.0, 2.0] // [1.0, 0.0]\n");
    let expression = equation
        .body
        .iter()
        .find_map(|item| match &item.kind {
            EqItemKind::Return(expression) => Some(expression),
            _ => None,
        })
        .unwrap();

    assert!(EvalCtx::new()
        .eval(expression)
        .unwrap_err()
        .to_string()
        .contains("division by zero"));
}
