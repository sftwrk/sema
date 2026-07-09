//! Equation-block parsing (LANGUAGE §5.28): Unicode and ASCII forms.

use sema_core::ast::{DeclKind, StmtKind};
use sema_core::parser::parse;

fn parses(src: &str) {
    if let Err(e) = parse(src) {
        panic!("failed to parse:\n{src}\nerror: {}", e.message);
    }
}

#[test]
fn ridge_loss_unicode() {
    parses(
        "equation ridge_loss(w: Vec[f64], X: Matrix[f64], y: Vec[f64], lam: f64) -> f64:\n\
         \x20   n := rows(X)\n\
         \x20   L(w) := (1/n) * Σ_{i ∈ 0..n} (⟨X[i], w⟩ - y[i])^2 + lam * ‖w‖_2^2\n\
         \x20   return L(w)\n",
    );
}

#[test]
fn argmin_with_constraints() {
    parses(
        "equation fit(X: Matrix[f64], y: Vec[f64]) -> Vec[f64]:\n\
         \x20   return argmin_{w ∈ Reals(cols(X))} loss(w, X, y) s.t. ‖w‖_1 ≤ 10.0, w[0] = 0.0\n",
    );
}

#[test]
fn quantifiers_unicode_and_ascii() {
    parses(
        "equation feasible(plan: list[Route], cap: f64) -> bool:\n\
         \x20   return ∀ r ∈ plan : load(r) ≤ cap ∧ ∃ d ∈ r.drivers : certified(d)\n",
    );
    parses(
        "equation feasible2(plan: list[Route], cap: f64) -> bool:\n\
         \x20   return forall r in plan : load(r) <= cap and exists d in r.drivers : certified(d)\n",
    );
}

#[test]
fn integral_gradient_and_inline_block() {
    parses(
        "def step(w: Vec[f64], lr: f64) -> Vec[f64] !{}:\n\
         \x20   equation:\n\
         \x20       g := ∇loss(w)\n\
         \x20       area := ∫_{0.0}^{1.0} f(x) dx\n\
         \x20   return w - lr * g\n",
    );
}

#[test]
fn ascii_sum_partial_deriv_limit() {
    parses(
        "equation misc(xs: list[f64], n: int) -> f64:\n\
         \x20   s := sum(i in 0..n) xs[i]^2\n\
         \x20   p := ∂energy/∂t\n\
         \x20   dv := d/dt position(t)\n\
         \x20   l := lim(h -> 0.0) (f(x + h) - f(x)) / h\n\
         \x20   return s + p + dv + l\n",
    );
}

#[test]
fn sets_logic_and_extractors() {
    parses(
        "equation sets(A: set[int], B: set[int]) -> bool:\n\
         \x20   C := { x ∈ A : x % 2 = 0 } ∪ (A ∩ B)\n\
         \x20   ok := A ⊆ B ⇒ (C ≠ B ⇔ ¬(B ⊂ C))\n\
         \x20   k := rank(M) + tr(M) + det(M)\n\
         \x20   e := E[X] + Var(X) + D_KL(p ‖ q)\n\
         \x20   f := (n! / (k! * (n - k)!)) + C2(n, k)\n\
         \x20   t := (M^T * M)^-1\n\
         \x20   return ok ∧ ∃! z ∈ C : z = 0\n",
    );
}

#[test]
fn equation_ast_shape() {
    let m = parse(
        "equation f(x: f64) -> f64:\n\
         \x20   return x^2\n",
    )
    .unwrap();
    assert!(matches!(m.decls[0].kind, DeclKind::Equation(_)));
    let m = parse(
        "def g(x: f64) -> f64 !{}:\n\
         \x20   equation:\n\
         \x20       y := x^3\n\
         \x20   return y\n",
    )
    .unwrap();
    let DeclKind::Def(d) = &m.decls[0].kind else {
        panic!("expected def");
    };
    assert!(matches!(d.body[0].kind, StmtKind::EquationBlock(_)));
}

#[test]
fn examples_still_parse_with_math_tokens_active() {
    // ≤/≥/≠ alias into ordinary code everywhere.
    parses("def cmp(a: int, b: int) -> bool !{}:\n    return a ≤ b and a ≠ b\n");
}
