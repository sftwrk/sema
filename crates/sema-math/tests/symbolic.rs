//! Symbolic algebra correctness (§5.31): simplify, expand, diff, solve, factor,
//! subst — via the `Sym` API and end-to-end through the equation engine.

use std::process::Command;
use std::rc::Rc;

use num_bigint::BigInt;
use num_traits::One;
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
    let t = Sym::add(
        Sym::mul(Sym::int(2), x.clone()),
        Sym::mul(Sym::int(3), x.clone()),
    );
    assert_eq!(r(&t), "5*x");
    // x + 0 -> x ; x*1 -> x ; x*0 -> 0
    assert_eq!(r(&Sym::add(x.clone(), Sym::int(0))), "x");
    assert_eq!(r(&Sym::mul(x.clone(), Sym::int(1))), "x");
    assert_eq!(r(&Sym::mul(x.clone(), Sym::int(0))), "0");
    let operator_name = Sym::var("x*y");
    let product = Sym::mul(Sym::var("x"), Sym::var("y"));
    assert_eq!(r(&Sym::add(operator_name, product)), "x*y + x*y");
}

#[test]
fn power_combination() {
    let x = Sym::var("x");
    // x * x -> x^2
    assert_eq!(r(&Sym::mul(x.clone(), x.clone())), "x^2");
    // x^2 * x^3 -> x^5
    let t = Sym::mul(
        Sym::pow(x.clone(), Sym::int(2)),
        Sym::pow(x.clone(), Sym::int(3)),
    );
    assert_eq!(r(&t), "x^5");
}

#[test]
fn exact_rational_powers_reduce_only_for_perfect_roots() {
    assert_eq!(
        r(&Sym::checked_pow(Sym::int(8), Sym::ratio(1, 3).unwrap()).unwrap()),
        "2"
    );
    assert_eq!(
        r(&Sym::checked_pow(Sym::int(-8), Sym::ratio(1, 3).unwrap()).unwrap()),
        "-2"
    );
    assert_eq!(
        r(&Sym::checked_pow(Sym::ratio(16, 81).unwrap(), Sym::ratio(3, 4).unwrap(),).unwrap()),
        "8/27"
    );
    assert_eq!(
        r(&Sym::checked_pow(Sym::int(-16), Sym::ratio(1, 4).unwrap()).unwrap()),
        "(-16)^(1/4)"
    );
    assert_eq!(
        r(&Sym::checked_pow(Sym::int(2), Sym::ratio(1, 3).unwrap()).unwrap()),
        "2^(1/3)"
    );
    assert_eq!(
        r(&Sym::checked_pow(Sym::int(-8), Sym::ratio(-1, 3).unwrap()).unwrap()),
        "-1/2"
    );
    assert!(Sym::checked_pow(Sym::int(0), Sym::ratio(-1, 2).unwrap()).is_err());
    assert!(matches!(
        Sym::checked_pow(Sym::int(8), Sym::ratio(20_000, 3).unwrap()),
        Err(sema_math::MathError::ResourceLimit { .. })
    ));
}

#[test]
fn differentiation() {
    let x = Sym::var("x");
    // d/dx x^2 = 2*x
    assert_eq!(
        r(&Sym::pow(x.clone(), Sym::int(2)).diff("x").unwrap()),
        "2*x"
    );
    // d/dx (x^3 + 2*x) = 3*x^2 + 2
    let f = Sym::add(
        Sym::pow(x.clone(), Sym::int(3)),
        Sym::mul(Sym::int(2), x.clone()),
    );
    assert_eq!(r(&f.diff("x").unwrap()), "3*x^2 + 2");
    // d/dx sin(x) = cos(x)
    assert_eq!(r(&Sym::func("sin", x.clone()).diff("x").unwrap()), "cos(x)");
    // product rule: d/dx (x * sin(x)) = sin(x) + x*cos(x)  (order-normalized)
    let g = Sym::mul(x.clone(), Sym::func("sin", x.clone()))
        .diff("x")
        .unwrap();
    let rg = r(&g);
    assert!(
        rg.contains("sin(x)") && rg.contains("cos(x)"),
        "product rule: {rg}"
    );
}

#[test]
fn expansion() {
    let x = Sym::var("x");
    // (x + 1)*(x + 2) -> x^2 + 3*x + 2
    let e = Sym::mul(
        Sym::add(x.clone(), Sym::int(1)),
        Sym::add(x.clone(), Sym::int(2)),
    );
    assert_eq!(r(&e.expand().unwrap()), "x^2 + 3*x + 2");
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
        Sym::sub(
            Sym::pow(x.clone(), Sym::int(2)),
            Sym::mul(Sym::int(5), x.clone()),
        ),
        Sym::int(6),
    );
    let mut rr: Vec<f64> = quad
        .solve("x")
        .unwrap()
        .iter()
        .map(|s| s.eval(&Default::default()).unwrap())
        .collect();
    rr.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(rr, vec![2.0, 3.0]);
}

#[test]
fn factoring_and_subst() {
    let x = Sym::var("x");
    let quad = Sym::add(
        Sym::sub(
            Sym::pow(x.clone(), Sym::int(2)),
            Sym::mul(Sym::int(5), x.clone()),
        ),
        Sym::int(6),
    );
    // factor -> (x - 2)*(x - 3) in some order
    let factored = quad.factor("x").unwrap();
    let f = r(&factored);
    assert!(f.contains("x + -2") && f.contains("x + -3"), "factor: {f}");
    assert_eq!(factored.expand().unwrap(), quad.expand().unwrap());
    // subst x := 4 into x^2 - 5x + 6 -> 16 - 20 + 6 = 2
    let v = quad
        .subst("x", &Sym::int(4))
        .eval(&Default::default())
        .unwrap();
    assert_eq!(v, 2.0);

    let rational_quadratic = Sym::mul(
        Sym::sub(x.clone(), Sym::ratio(1, 3).unwrap()),
        Sym::add(x, Sym::ratio(2, 5).unwrap()),
    )
    .expand()
    .unwrap();
    let coefficients: Vec<String> = rational_quadratic
        .exact_poly_coeffs("x")
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(coefficients, ["-2/15", "1/15", "1"]);
    assert_eq!(
        rational_quadratic.factor("x").unwrap().expand().unwrap(),
        rational_quadratic
    );
}

#[test]
fn exact_rationals_and_large_integers_match_python_fraction() {
    let half = Sym::add(
        Sym::div(Sym::int(1), Sym::int(3)).unwrap(),
        Sym::div(Sym::int(1), Sym::int(6)).unwrap(),
    );
    let large = Sym::add(Sym::int(9_007_199_254_740_993), Sym::int(1));
    assert_eq!(r(&half), "1/2");
    assert_eq!(r(&large), "9007199254740994");

    let output = Command::new("python3")
        .args([
            "-c",
            "from fractions import Fraction; print(Fraction(1, 3) + Fraction(1, 6)); print(9007199254740993 + 1)",
        ])
        .output()
        .expect("python3 Fraction oracle");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "1/2\n9007199254740994\n"
    );
}

#[test]
fn exact_equality_and_membership_do_not_round_through_f64() {
    let large = MathValue::Sym(Rc::new(Sym::int(9_007_199_254_740_993)));
    let neighbor = MathValue::Sym(Rc::new(Sym::int(9_007_199_254_740_992)));
    assert!(!large.eq_val(&neighbor));
    assert!(!MathValue::Int(9_007_199_254_740_993).eq_val(&MathValue::Num(9_007_199_254_740_992.0)));
    assert!(MathValue::Sym(Rc::new(Sym::ratio(1, 2).unwrap())).eq_val(&MathValue::Num(0.5)));

    let x = Sym::var("x");
    let doubled = MathValue::Sym(Rc::new(Sym::add(x.clone(), x.clone())));
    let scaled = MathValue::Sym(Rc::new(Sym::mul(Sym::int(2), x)));
    assert!(doubled.eq_val(&scaled));
    assert!(
        MathValue::Set(vec![large, neighbor.clone()]).eq_val(&MathValue::Set(vec![
            neighbor,
            MathValue::Sym(Rc::new(Sym::int(9_007_199_254_740_993)))
        ]))
    );
}

#[test]
fn exact_derivatives_and_irrational_roots_stay_symbolic() {
    let x = Sym::var("x");
    let cubic_third = Sym::mul(Sym::ratio(1, 3).unwrap(), Sym::pow(x.clone(), Sym::int(3)));
    assert_eq!(r(&cubic_third.diff("x").unwrap()), "x^2");
    let sqrt_derivative = Sym::func("sqrt", x.clone()).diff("x").unwrap();
    assert_eq!(
        sqrt_derivative
            .eval(&[("x".to_string(), 4.0)].into_iter().collect())
            .unwrap(),
        0.25
    );

    let quadratic = Sym::sub(Sym::pow(x, Sym::int(2)), Sym::int(2));
    let roots = quadratic.solve("x").unwrap();
    assert_eq!(roots.len(), 2);
    assert!(roots.iter().all(|root| root.render().contains("sqrt(8)")));
    assert!(roots.iter().all(|root| !matches!(root, Sym::Approx(_))));
}

#[test]
fn approximate_elementary_functions_are_separate_from_exact_forms() {
    assert!(matches!(
        Sym::checked_func("sin", Sym::int(1)).unwrap(),
        Sym::Fun(_, _)
    ));
    assert!(matches!(
        Sym::checked_func("sin", Sym::approx(1.0)).unwrap(),
        Sym::Approx(_)
    ));
    assert_eq!(r(&Sym::checked_func("sqrt", Sym::int(4)).unwrap()), "2");
}

#[test]
fn exact_domain_errors_and_work_bounds_fail_loudly() {
    assert!(Sym::ratio(1, 0).unwrap_err().contains("division by zero"));
    assert!(Sym::div(Sym::int(1), Sym::int(0))
        .unwrap_err()
        .contains("division by zero"));
    assert!(Sym::checked_pow(Sym::int(0), Sym::int(-1))
        .unwrap_err()
        .to_string()
        .contains("negative power"));
    assert!(Sym::checked_pow(Sym::int(2), Sym::int(i64::MIN))
        .unwrap_err()
        .to_string()
        .contains("ResourceLimit"));
    let near_limit = Sym::bigint(BigInt::one() << 16_000);
    let error = Sym::checked_pow(near_limit, Sym::int(1_024)).unwrap_err();
    assert!(error.to_string().contains("16384-bit resource limit"));
    let wide = Sym::bigint(BigInt::one() << 9_000);
    for error in [
        Sym::checked_mul(wide.clone(), wide.clone()).unwrap_err(),
        Sym::checked_div(
            wide.clone(),
            Sym::rational(BigInt::one(), BigInt::one() << 9_000).unwrap(),
        )
        .unwrap_err(),
        Sym::checked_add(
            Sym::rational(BigInt::one(), BigInt::one() << 9_000).unwrap(),
            Sym::rational(BigInt::one(), (BigInt::one() << 9_000) + 1).unwrap(),
        )
        .unwrap_err(),
    ] {
        assert!(error.to_string().contains("ResourceLimit"), "{error}");
    }
    assert!(
        Sym::checked_add(Sym::ratio(1, 2).unwrap(), Sym::approx(f64::INFINITY))
            .unwrap_err()
            .to_string()
            .contains("non-finite")
    );
    let power = BigInt::one() << 16_383usize;
    assert_eq!(
        Sym::checked_mul(
            Sym::rational(power.clone(), BigInt::from(3)).unwrap(),
            Sym::rational(BigInt::from(3), power).unwrap(),
        )
        .unwrap()
        .render(),
        "1"
    );
    assert_eq!(
        Sym::checked_add(
            Sym::rational(BigInt::one(), BigInt::one() << 16_382).unwrap(),
            Sym::rational(BigInt::one(), BigInt::from(3) * (BigInt::one() << 16_380),).unwrap(),
        )
        .unwrap()
        .exact_value()
        .unwrap()
        .numer(),
        &BigInt::from(7)
    );
    assert!(Sym::checked_func("sqrt", Sym::int(-1))
        .unwrap_err()
        .contains("negative"));
    assert!(Sym::checked_func("ln", Sym::int(0))
        .unwrap_err()
        .contains("non-positive"));
    assert!(Sym::func("mystery", Sym::var("x"))
        .diff("x")
        .unwrap_err()
        .contains("unsupported"));

    let quotient = Sym::div(Sym::var("x"), Sym::var("x")).unwrap();
    assert_ne!(quotient.render(), "1");
    assert!(quotient
        .eval(&[("x".to_string(), 0.0)].into_iter().collect())
        .unwrap()
        .is_nan());

    let zero_quotient = Sym::div(Sym::int(0), Sym::var("x")).unwrap();
    assert_ne!(zero_quotient.render(), "0");
    assert!(zero_quotient
        .eval(&[("x".to_string(), 0.0)].into_iter().collect())
        .unwrap()
        .is_nan());
    let zero_log = Sym::mul(Sym::int(0), Sym::func("ln", Sym::var("x")));
    assert_ne!(zero_log.render(), "0");
    assert!(zero_log
        .eval(&[("x".to_string(), -1.0)].into_iter().collect())
        .unwrap()
        .is_nan());

    let x_plus_one = Sym::Add(vec![Sym::var("x"), Sym::int(1)]);
    let explosive = Sym::Mul(vec![x_plus_one; 13]);
    assert!(explosive.expand().unwrap_err().contains("limit is 4096"));
    assert!(Sym::pow(Sym::var("x"), Sym::int(65))
        .exact_poly_coeffs("x")
        .unwrap_err()
        .contains("degree 65"));
}

// ---- end-to-end through the equation engine -------------------------------

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, EquationDef};
use sema_math::{EvalCtx, MathValue};

fn equation(src: &str) -> Rc<EquationDef> {
    for d in sema_core::parser::parse(src).expect("parse").decls {
        if let DeclKind::Equation(eq) = d.kind {
            return Rc::new(*eq);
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

fn eval_ret_error(src: &str) -> String {
    let eq = equation(src);
    let mut ctx = EvalCtx::new();
    for item in &eq.body {
        if let EqItemKind::Return(expression) = &item.kind {
            return ctx.eval(expression).unwrap_err().to_string();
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

    let exact = eval_ret("equation q() -> str:\n    return simplify(sym(1) / 3 + sym(1) / 6)\n");
    assert_eq!(exact.display(), "1/2");

    let large =
        eval_ret("equation big() -> str:\n    return simplify(sym(9007199254740993) + 1)\n");
    assert_eq!(large.display(), "9007199254740994");
    let unequal = eval_ret(
        "equation neq() -> bool:\n    return sym(9007199254740993) = sym(9007199254740992)\n",
    );
    assert_eq!(unequal.display(), "false");

    let rational_factor = eval_ret(
        "equation rf() -> str:\n    return expand(factor((\"x\" - sym(1) / 3) * (\"x\" + sym(2) / 5), \"x\"))\n",
    );
    assert_eq!(rational_factor.display(), "x^2 + (1/15)*x + -2/15");

    let rational_diff =
        eval_ret("equation rd() -> str:\n    return diff((sym(1) / 3) * \"x\"^3, \"x\")\n");
    assert_eq!(rational_diff.display(), "x^2");
}

#[test]
fn equation_ranges_are_bounded_and_descending_ranges_are_empty() {
    let error = eval_ret_error(
        "equation huge_range() -> any:\n    return -9223372036854775807 - 1..9223372036854775807\n",
    );
    assert!(error.contains("ResourceLimit"), "{error}");
    assert_eq!(
        eval_ret("equation descending() -> any:\n    return 3..1\n").display(),
        "[]"
    );
}

#[test]
fn equation_exact_order_floor_division_and_modulo_do_not_round() {
    let greater =
        equation("equation greater(left: QQ, right: QQ) -> bool:\n    return left > right\n");
    let quotient =
        equation("equation quotient(left: QQ, right: QQ) -> QQ:\n    return left // right\n");
    let remainder =
        equation("equation remainder(left: QQ, right: QQ) -> QQ:\n    return left % right\n");
    let mut ctx = EvalCtx::new();
    for definition in [&greater, &quotient, &remainder] {
        ctx.register(definition);
    }

    let large = MathValue::Sym(Rc::new(Sym::int(9_007_199_254_740_993)));
    let neighbor = MathValue::Sym(Rc::new(Sym::int(9_007_199_254_740_992)));
    assert_eq!(
        ctx.call("greater", vec![large, neighbor])
            .unwrap()
            .display(),
        "true"
    );

    let left = MathValue::Sym(Rc::new(Sym::ratio(-7, 3).unwrap()));
    let right = MathValue::Sym(Rc::new(Sym::ratio(2, 5).unwrap()));
    assert_eq!(
        ctx.call("quotient", vec![left.clone(), right.clone()])
            .unwrap()
            .display(),
        "-6"
    );
    assert_eq!(
        ctx.call("remainder", vec![left, right]).unwrap().display(),
        "1/15"
    );
    let error = ctx
        .call("quotient", vec![MathValue::Bool(true), MathValue::Int(1)])
        .unwrap_err();
    assert!(
        error.to_string().contains("exact rational argument"),
        "{error}"
    );

    let error = match ctx.call(
        "greater",
        vec![MathValue::Int(1), MathValue::Int(0), MathValue::Int(9)],
    ) {
        Err(error) => error,
        Ok(value) => panic!("extra equation argument returned {}", value.display()),
    };
    assert!(error.to_string().contains("expected 2 equation arguments"));

    let broken = equation("equation broken(value: QQ) -> QQ:\n    return missing\n");
    ctx.register(&broken);
    ctx.set_var("outside", MathValue::Int(7));
    assert!(ctx.call("broken", vec![MathValue::Int(1)]).is_err());
    assert_eq!(ctx.get_var("outside").unwrap().display(), "7");

    // Decimal literals are exact rationals (§5.28), so `0.5` now satisfies a
    // QQ return exactly; a float-valued expression still fails closed.
    let exact_return = equation("equation exact_return() -> QQ:\n    return 0.5\n");
    ctx.register(&exact_return);
    assert_eq!(ctx.call("exact_return", vec![]).unwrap().display(), "1/2");
    let bad_return = equation("equation bad_return() -> QQ:\n    return pi\n");
    ctx.register(&bad_return);
    let error = ctx.call("bad_return", vec![]).unwrap_err();
    assert!(
        error.to_string().contains("exact rational return"),
        "{error}"
    );
}

#[test]
fn equation_exact_arithmetic_is_bounded_and_non_finite_mixing_fails() {
    let multiply =
        equation("equation multiply(left: QQ, right: QQ) -> QQ:\n    return left * right\n");
    let add = equation("equation add(left: QQ, right: f64) -> f64:\n    return left + right\n");
    let mut ctx = EvalCtx::new();
    ctx.register(&multiply);
    ctx.register(&add);

    let wide = MathValue::Sym(Rc::new(Sym::bigint(BigInt::one() << 9_000)));
    let error = ctx.call("multiply", vec![wide.clone(), wide]).unwrap_err();
    assert!(error.to_string().contains("ResourceLimit"), "{error}");

    let power = BigInt::one() << 16_383usize;
    assert_eq!(
        ctx.call(
            "multiply",
            vec![
                MathValue::Sym(Rc::new(
                    Sym::rational(power.clone(), BigInt::from(3)).unwrap(),
                )),
                MathValue::Sym(Rc::new(Sym::rational(BigInt::from(3), power).unwrap())),
            ],
        )
        .unwrap()
        .display(),
        "1"
    );

    let half = MathValue::Sym(Rc::new(Sym::ratio(1, 2).unwrap()));
    let error = ctx
        .call("add", vec![half, MathValue::Num(f64::INFINITY)])
        .unwrap_err();
    assert!(error.to_string().contains("non-finite"), "{error}");
}
