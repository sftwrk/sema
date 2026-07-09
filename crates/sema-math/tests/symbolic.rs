//! Symbolic algebra correctness (§5.31): simplify, expand, diff, solve, factor,
//! subst — via the `Sym` API and end-to-end through the equation engine.

use sema_math::Sym;

fn r(s: &Sym) -> String {
    s.render()
}

#[test]
fn simplify_like_terms() {
    // x + x -> 2*x
    let x = Sym::var("x");
    assert_eq!(r(&Sym::add(x.clone(), x.clone())), "2*x");
    // 2*x + 3*x -> 5*x
    let t = Sym::add(Sym::mul(Sym::int(2), x.clone()), Sym::mul(Sym::int(3), x.clone()));
    assert_eq!(r(&t), "5*x");
    // x + 0 -> x ; x*1 -> x ; x*0 -> 0
    assert_eq!(r(&Sym::add(x.clone(), Sym::int(0))), "x");
    assert_eq!(r(&Sym::mul(x.clone(), Sym::int(1))), "x");
    assert_eq!(r(&Sym::mul(x.clone(), Sym::int(0))), "0");
}

#[test]
fn power_combination() {
    let x = Sym::var("x");
    // x * x -> x^2
    assert_eq!(r(&Sym::mul(x.clone(), x.clone())), "x^2");
    // x^2 * x^3 -> x^5
    let t = Sym::mul(Sym::pow(x.clone(), Sym::int(2)), Sym::pow(x.clone(), Sym::int(3)));
    assert_eq!(r(&t), "x^5");
}

#[test]
fn differentiation() {
    let x = Sym::var("x");
    // d/dx x^2 = 2*x
    assert_eq!(r(&Sym::pow(x.clone(), Sym::int(2)).diff("x")), "2*x");
    // d/dx (x^3 + 2*x) = 3*x^2 + 2
    let f = Sym::add(Sym::pow(x.clone(), Sym::int(3)), Sym::mul(Sym::int(2), x.clone()));
    assert_eq!(r(&f.diff("x")), "3*x^2 + 2");
    // d/dx sin(x) = cos(x)
    assert_eq!(r(&Sym::func("sin", x.clone()).diff("x")), "cos(x)");
    // product rule: d/dx (x * sin(x)) = sin(x) + x*cos(x)  (order-normalized)
    let g = Sym::mul(x.clone(), Sym::func("sin", x.clone())).diff("x");
    let rg = r(&g);
    assert!(rg.contains("sin(x)") && rg.contains("cos(x)"), "product rule: {rg}");
}

#[test]
fn expansion() {
    let x = Sym::var("x");
    // (x + 1)*(x + 2) -> x^2 + 3*x + 2
    let e = Sym::mul(Sym::add(x.clone(), Sym::int(1)), Sym::add(x.clone(), Sym::int(2)));
    assert_eq!(r(&e.expand()), "x^2 + 3*x + 2");
}

#[test]
fn solving() {
    let x = Sym::var("x");
    // linear: 2x - 6 = 0 -> x = 3
    let lin = Sym::sub(Sym::mul(Sym::int(2), x.clone()), Sym::int(6));
    let roots = lin.solve("x").unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(r(&roots[0]), "3");
    // quadratic: x^2 - 5x + 6 = 0 -> {3, 2}
    let quad = Sym::add(
        Sym::sub(Sym::pow(x.clone(), Sym::int(2)), Sym::mul(Sym::int(5), x.clone())),
        Sym::int(6),
    );
    let mut rr: Vec<f64> = quad.solve("x").unwrap().iter().map(|s| s.eval(&Default::default()).unwrap()).collect();
    rr.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(rr, vec![2.0, 3.0]);
}

#[test]
fn factoring_and_subst() {
    let x = Sym::var("x");
    let quad = Sym::add(
        Sym::sub(Sym::pow(x.clone(), Sym::int(2)), Sym::mul(Sym::int(5), x.clone())),
        Sym::int(6),
    );
    // factor -> (x - 2)*(x - 3) in some order
    let f = r(&quad.factor("x"));
    assert!(f.contains("x + -2") || f.contains("x + -3") || f.contains("-2") && f.contains("-3"), "factor: {f}");
    // subst x := 4 into x^2 - 5x + 6 -> 16 - 20 + 6 = 2
    let v = quad.subst("x", &Sym::int(4)).eval(&Default::default()).unwrap();
    assert_eq!(v, 2.0);
}

// ---- end-to-end through the equation engine -------------------------------

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, EquationDef};
use sema_math::{EvalCtx, MathValue};

fn equation(src: &str) -> EquationDef {
    for d in sema_core::parser::parse(src).expect("parse").decls {
        if let DeclKind::Equation(eq) = d.kind {
            return *eq;
        }
    }
    panic!("no equation");
}

fn eval_ret(src: &str) -> MathValue {
    let eq = equation(src);
    let mut ctx = EvalCtx::new();
    for item in &eq.body {
        if let EqItemKind::Return(e) = &item.kind {
            return ctx.eval(e).expect("eval");
        }
    }
    panic!("no return");
}

#[test]
fn equation_symbolic_diff_and_solve() {
    // A string literal in an equation is a symbol; arithmetic builds symbolic
    // forms; `diff`/`solve` manipulate them (§5.31).
    let d = eval_ret("equation f() -> str:\n    return diff(\"x\"^2 + 3*\"x\", \"x\")\n");
    assert_eq!(d.display(), "2*x + 3");

    let s = eval_ret("equation g() -> str:\n    return simplify(\"x\" + \"x\" + \"x\")\n");
    assert_eq!(s.display(), "3*x");

    let e = eval_ret("equation h() -> str:\n    return expand((\"x\" + 1) * (\"x\" + 2))\n");
    assert_eq!(e.display(), "x^2 + 3*x + 2");
}
