//! Conditional CAS simplification keeps real-domain obligations explicit.

use std::collections::BTreeMap;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::Zero;
use sema_math::{
    conditional_simplify, integrate, integrate_definite, limit_rational, symbolic_product,
    symbolic_sum, taylor_series_rational, CalcError, Condition, LimitSide, LimitVerdict, Sym,
};

#[test]
fn cancellation_and_inverse_composition_return_conditions() {
    let x = Sym::var("x");
    let cancelled = conditional_simplify(&Sym::div(x.clone(), x.clone()).unwrap()).unwrap();
    assert_eq!(cancelled.expr, Sym::int(1));
    assert_eq!(cancelled.conditions, vec![Condition::NonZero(x.clone())]);
    assert_eq!(cancelled.render(), "1 given x != 0");

    let exp_ln = conditional_simplify(&Sym::func("exp", Sym::func("ln", x.clone()))).unwrap();
    assert_eq!(exp_ln.expr, x.clone());
    assert_eq!(exp_ln.conditions, vec![Condition::Positive(x.clone())]);

    let ln_exp = conditional_simplify(&Sym::func("ln", Sym::func("exp", x.clone()))).unwrap();
    assert_eq!(ln_exp.expr, x);
    assert!(ln_exp.conditions.is_empty());
}

#[test]
fn square_root_rewrites_preserve_real_domain() {
    let x = Sym::var("x");
    let root_square =
        conditional_simplify(&Sym::pow(Sym::func("sqrt", x.clone()), Sym::int(2))).unwrap();
    assert_eq!(root_square.expr, x.clone());
    assert_eq!(
        root_square.conditions,
        vec![Condition::NonNegative(x.clone())]
    );

    let square_root =
        conditional_simplify(&Sym::func("sqrt", Sym::pow(x.clone(), Sym::int(2)))).unwrap();
    assert_eq!(square_root.expr, Sym::func("abs", x));
    assert!(square_root.conditions.is_empty());
}

#[test]
fn grouped_fractional_and_negative_powers_normalize_conditions() {
    let x = Sym::var("x");
    let halves = Sym::Mul(vec![
        Sym::Pow(Box::new(x.clone()), Box::new(Sym::ratio(1, 2).unwrap())),
        Sym::Pow(Box::new(x.clone()), Box::new(Sym::ratio(1, 2).unwrap())),
    ]);
    let result = conditional_simplify(&halves).unwrap();
    assert_eq!(result.expr, x.clone());
    assert_eq!(result.conditions, vec![Condition::NonNegative(x.clone())]);

    let both = Sym::Mul(vec![
        Sym::div(x.clone(), x.clone()).unwrap(),
        Sym::pow(Sym::func("sqrt", x.clone()), Sym::int(2)),
    ]);
    let result = conditional_simplify(&both).unwrap();
    assert_eq!(result.expr, x.clone());
    assert_eq!(result.conditions, vec![Condition::Positive(x.clone())]);
    assert_eq!(
        result.conditions[0].check(&BTreeMap::from([("x".into(), 2.0)])),
        Some(true)
    );
    assert_eq!(
        result.conditions[0].check(&BTreeMap::from([("x".into(), 0.0)])),
        Some(false)
    );
    assert_eq!(result.conditions[0].check(&BTreeMap::new()), None);
}

#[test]
fn condition_count_is_bounded() {
    let terms = (0..33)
        .map(|index| {
            let variable = Sym::var(&format!("x{index}"));
            Sym::div(variable.clone(), variable).unwrap()
        })
        .collect();
    assert!(matches!(
        conditional_simplify(&Sym::Add(terms)),
        Err(CalcError::Resource { .. })
    ));
}

#[test]
fn additive_cancellation_keeps_source_domains() {
    let x = Sym::var("x");
    let reciprocal = Sym::Pow(Box::new(x.clone()), Box::new(Sym::int(-1)));
    let cancelled = Sym::Add(vec![
        reciprocal.clone(),
        Sym::Mul(vec![Sym::int(-1), reciprocal.clone()]),
    ]);
    let result = conditional_simplify(&cancelled).unwrap();
    assert_eq!(result.expr, Sym::int(0));
    assert_eq!(result.conditions, vec![Condition::NonZero(x.clone())]);
    let integral = integrate(&cancelled, "x").unwrap();
    assert_eq!(integral.expr, Sym::int(0));
    assert_eq!(integral.conditions, vec![Condition::NonZero(x.clone())]);

    let logarithm = Sym::Fun("ln".into(), Box::new(x.clone()));
    let cancelled = Sym::Add(vec![
        logarithm.clone(),
        Sym::Mul(vec![Sym::int(-1), logarithm]),
    ]);
    let result = conditional_simplify(&cancelled).unwrap();
    assert_eq!(result.expr, Sym::int(0));
    assert_eq!(result.conditions, vec![Condition::Positive(x)]);
}

#[test]
fn zero_products_collapse_only_with_expressible_domains() {
    let x = Sym::var("x");
    for (factor, expected) in [
        (
            Sym::Pow(Box::new(x.clone()), Box::new(Sym::int(-1))),
            Condition::NonZero(x.clone()),
        ),
        (
            Sym::Fun("ln".into(), Box::new(x.clone())),
            Condition::Positive(x.clone()),
        ),
        (
            Sym::Fun("sqrt".into(), Box::new(x.clone())),
            Condition::NonNegative(x.clone()),
        ),
    ] {
        let result = conditional_simplify(&Sym::Mul(vec![Sym::int(0), factor])).unwrap();
        assert_eq!(result.expr, Sym::int(0));
        assert_eq!(result.conditions, vec![expected]);
    }
    let unknown = conditional_simplify(&Sym::Mul(vec![
        Sym::int(0),
        Sym::Fun("unknown".into(), Box::new(x)),
    ]))
    .unwrap();
    assert!(matches!(unknown.expr, Sym::Mul(_)));
}

#[test]
fn condition_checks_and_core_arithmetic_do_not_lose_exactness() {
    let tiny = Sym::rational(BigInt::from(1), BigInt::from(1) << 2_000).unwrap();
    assert_eq!(
        Condition::NonZero(tiny.clone()).check(&BTreeMap::new()),
        Some(true)
    );
    assert_eq!(
        Condition::Positive(tiny).check(&BTreeMap::new()),
        Some(true)
    );

    let wide = Sym::bigint(BigInt::from(1) << 9_000);
    assert!(matches!(
        conditional_simplify(&Sym::Mul(vec![wide.clone(), wide])),
        Err(CalcError::Resource { .. })
    ));
}

#[test]
fn rational_power_integration_is_exact_and_conditional() {
    let x = Sym::var("x");
    let polynomial = Sym::add(
        Sym::pow(x.clone(), Sym::int(2)),
        Sym::add(Sym::mul(Sym::int(3), x.clone()), Sym::int(2)),
    );
    let antiderivative = integrate(&polynomial, "x").unwrap();
    assert!(antiderivative.conditions.is_empty());
    assert_eq!(
        antiderivative.expr.diff("x").unwrap().expand().unwrap(),
        polynomial.expand().unwrap()
    );

    let reciprocal = Sym::Pow(Box::new(x.clone()), Box::new(Sym::int(-1)));
    let antiderivative = integrate(&reciprocal, "x").unwrap();
    assert_eq!(antiderivative.expr.render(), "ln(abs(x))");
    assert_eq!(
        antiderivative.conditions,
        vec![Condition::NonZero(x.clone())]
    );

    let halves = Sym::Pow(Box::new(x.clone()), Box::new(Sym::ratio(1, 2).unwrap()));
    let antiderivative = integrate(&halves, "x").unwrap();
    assert_eq!(antiderivative.conditions, vec![Condition::NonNegative(x)]);

    let hidden_singularity = Sym::Mul(vec![
        Sym::Pow(Box::new(Sym::var("x")), Box::new(Sym::int(2))),
        Sym::Pow(Box::new(Sym::var("x")), Box::new(Sym::int(-1))),
    ]);
    let antiderivative = integrate(&hidden_singularity, "x").unwrap();
    assert_eq!(antiderivative.expr.render(), "(1/2)*x^2");
    assert_eq!(
        antiderivative.conditions,
        vec![Condition::NonZero(Sym::var("x"))]
    );
}

#[test]
fn definite_integration_checks_the_whole_interval() {
    let reciprocal = Sym::Pow(Box::new(Sym::var("x")), Box::new(Sym::int(-1)));
    let rational = |value| BigRational::from_integer(BigInt::from(value));
    let result = integrate_definite(&reciprocal, "x", &rational(1), &rational(2)).unwrap();
    assert_eq!(result.expr.render(), "ln(2)");
    assert!(result.conditions.is_empty());
    assert!(matches!(
        integrate_definite(&reciprocal, "x", &rational(-1), &rational(1)),
        Err(CalcError::Domain { .. })
    ));
    assert_eq!(
        integrate_definite(&reciprocal, "x", &rational(-2), &rational(-1))
            .unwrap()
            .expr
            .render(),
        "(-1)*ln(2)"
    );
}

#[test]
fn affine_elementary_integrands_are_exact_and_nonlinear_forms_fail_loudly() {
    let x = Sym::var("x");
    for integrand in [
        Sym::func(
            "sin",
            Sym::add(Sym::mul(Sym::int(2), x.clone()), Sym::int(1)),
        ),
        Sym::func("exp", Sym::mul(Sym::int(3), x.clone())),
        Sym::func("ln", x.clone()),
    ] {
        let antiderivative = integrate(&integrand, "x").unwrap();
        let derivative = antiderivative.expr.diff("x").unwrap();
        let difference = conditional_simplify(&Sym::sub(derivative, integrand)).unwrap();
        assert_eq!(difference.expr, Sym::int(0));
    }

    let logarithm = integrate(&Sym::func("ln", x.clone()), "x").unwrap();
    assert_eq!(logarithm.conditions, vec![Condition::Positive(x.clone())]);
    assert!(matches!(
        integrate(&Sym::func("sin", Sym::pow(x, Sym::int(2))), "x"),
        Err(CalcError::Unsupported {
            op: "integrate",
            ..
        })
    ));
}

#[test]
fn rational_limits_are_exact_and_preserve_source_domains() {
    let x = Sym::var("x");
    let expression = Sym::div(
        Sym::sub(Sym::pow(x.clone(), Sym::int(2)), Sym::int(1)),
        Sym::sub(x.clone(), Sym::int(1)),
    )
    .unwrap();
    let result = limit_rational(
        &expression,
        "x",
        &BigRational::from_integer(1.into()),
        LimitSide::Both,
    )
    .unwrap();
    assert_eq!(result.verdict, LimitVerdict::Finite(Sym::int(2)));
    assert_eq!(result.conditions.len(), 1);
    assert!(matches!(result.conditions[0], Condition::NonZero(_)));
}

#[test]
fn rational_limits_distinguish_sides_and_infinities() {
    let reciprocal = Sym::div(Sym::int(1), Sym::var("x")).unwrap();
    let zero = BigRational::zero();
    assert!(matches!(
        limit_rational(&reciprocal, "x", &zero, LimitSide::Both)
            .unwrap()
            .verdict,
        LimitVerdict::DoesNotExist { .. }
    ));
    assert_eq!(
        limit_rational(&reciprocal, "x", &zero, LimitSide::Left)
            .unwrap()
            .verdict,
        LimitVerdict::NegInf
    );
    assert_eq!(
        limit_rational(&reciprocal, "x", &zero, LimitSide::Right)
            .unwrap()
            .verdict,
        LimitVerdict::PosInf
    );
    let even_pole = Sym::pow(reciprocal, Sym::int(2));
    assert_eq!(
        limit_rational(&even_pole, "x", &zero, LimitSide::Both)
            .unwrap()
            .verdict,
        LimitVerdict::PosInf
    );
}

#[test]
fn continuous_limits_substitute_exactly_and_unsupported_limits_stay_unknown() {
    let x = Sym::var("x");
    let result = limit_rational(
        &Sym::func("sin", x.clone()),
        "x",
        &BigRational::zero(),
        LimitSide::Both,
    )
    .unwrap();
    assert_eq!(result.verdict, LimitVerdict::Finite(Sym::int(0)));

    let result = limit_rational(
        &Sym::func("sign", x),
        "x",
        &BigRational::zero(),
        LimitSide::Both,
    )
    .unwrap();
    assert!(matches!(result.verdict, LimitVerdict::Unknown { .. }));
}

#[test]
fn rational_taylor_series_is_exact_and_bounded() {
    let x = Sym::var("x");
    let geometric = Sym::div(Sym::int(1), Sym::sub(Sym::int(1), x.clone())).unwrap();
    let series = taylor_series_rational(&geometric, "x", &BigRational::zero(), 4).unwrap();
    assert_eq!(
        series.expr.exact_poly_coeffs("x").unwrap(),
        vec![BigRational::from_integer(1.into()); 5]
    );
    assert_eq!(series.conditions.len(), 1);

    let removable = Sym::div(
        Sym::sub(Sym::pow(x.clone(), Sym::int(2)), Sym::int(1)),
        Sym::sub(x, Sym::int(1)),
    )
    .unwrap();
    let series =
        taylor_series_rational(&removable, "x", &BigRational::from_integer(1.into()), 3).unwrap();
    assert_eq!(series.expr.render(), "x + 1");
    assert!(matches!(
        taylor_series_rational(
            &Sym::div(Sym::int(1), Sym::var("x")).unwrap(),
            "x",
            &BigRational::zero(),
            3,
        ),
        Err(CalcError::Unsupported { op: "series", .. })
    ));
    assert!(matches!(
        taylor_series_rational(&Sym::var("x"), "x", &BigRational::zero(), 13),
        Err(CalcError::Resource { .. })
    ));
    let excessive_degree = Sym::Pow(Box::new(Sym::var("x")), Box::new(Sym::int(65)));
    assert!(matches!(
        taylor_series_rational(&excessive_degree, "x", &BigRational::zero(), 1),
        Err(CalcError::Resource { .. })
    ));
    assert!(matches!(
        limit_rational(
            &excessive_degree,
            "x",
            &BigRational::zero(),
            LimitSide::Both,
        ),
        Err(CalcError::Resource { .. })
    ));
}

#[test]
fn derivative_taylor_series_and_finite_symbolic_folds_are_exact_and_bounded() {
    let x = Sym::var("x");
    let series =
        taylor_series_rational(&Sym::func("exp", x), "x", &BigRational::zero(), 4).unwrap();
    assert_eq!(
        series.expr.exact_poly_coeffs("x").unwrap(),
        vec![
            BigRational::from_integer(1.into()),
            BigRational::from_integer(1.into()),
            BigRational::new(1.into(), 2.into()),
            BigRational::new(1.into(), 6.into()),
            BigRational::new(1.into(), 24.into()),
        ]
    );
    assert!(series.conditions.is_empty());

    let index = Sym::var("k");
    assert_eq!(
        symbolic_sum(
            &Sym::pow(index.clone(), Sym::int(2)),
            "k",
            &1.into(),
            &4.into(),
        )
        .unwrap(),
        Sym::int(30)
    );
    assert_eq!(
        symbolic_product(&index, "k", &1.into(), &5.into()).unwrap(),
        Sym::int(120)
    );
    assert_eq!(
        symbolic_sum(&index, "k", &1.into(), &0.into()).unwrap(),
        Sym::int(0)
    );
    assert_eq!(
        symbolic_product(&index, "k", &1.into(), &0.into()).unwrap(),
        Sym::int(1)
    );
    assert!(matches!(
        symbolic_sum(&index, "k", &0.into(), &1_024.into()),
        Err(CalcError::Resource { .. })
    ));
}
