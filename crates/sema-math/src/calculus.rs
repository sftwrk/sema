//! Bounded symbolic calculus with explicit real-domain side conditions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use crate::symbolic::{
    checked_exact_add, checked_exact_div, checked_exact_mul, exact_integer, structural_key,
    validate_exact, validate_runtime_sym,
};
use crate::{MathError, Sym};

const MAX_CONDITIONS: usize = 32;
const MAX_DEPTH: usize = 64;
const MAX_WORK: usize = 32_768;
const MAX_RATIONAL_DEGREE: usize = 64;
pub const MAX_SERIES_ORDER: usize = 12;
pub const MAX_SYMBOLIC_FOLD_TERMS: usize = 1_024;

#[derive(Clone, Debug, PartialEq)]
pub enum CalcError {
    Unsupported { op: &'static str, reason: String },
    Resource { msg: String },
    Domain { msg: String },
}

impl fmt::Display for CalcError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported { op, reason } => write!(formatter, "{op} is unsupported: {reason}"),
            Self::Resource { msg } => write!(formatter, "resource limit: {msg}"),
            Self::Domain { msg } => write!(formatter, "domain error: {msg}"),
        }
    }
}

impl std::error::Error for CalcError {}

#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    NonZero(Sym),
    NonNegative(Sym),
    Positive(Sym),
}

impl Condition {
    pub fn render(&self) -> String {
        match self {
            Self::NonZero(value) => format!("{} != 0", value.render()),
            Self::NonNegative(value) => format!("{} >= 0", value.render()),
            Self::Positive(value) => format!("{} > 0", value.render()),
        }
    }

    pub fn check(&self, environment: &BTreeMap<String, f64>) -> Option<bool> {
        let expression = match self {
            Self::NonZero(value) | Self::NonNegative(value) | Self::Positive(value) => value,
        };
        if let Sym::Exact(value) = expression {
            return Some(match self {
                Self::NonZero(_) => !value.is_zero(),
                Self::NonNegative(_) => !value.is_negative(),
                Self::Positive(_) => value.is_positive(),
            });
        }
        let value = expression.eval(environment)?;
        if !value.is_finite() {
            return None;
        }
        Some(match self {
            Self::NonZero(_) => value != 0.0,
            Self::NonNegative(_) => value >= 0.0,
            Self::Positive(_) => value > 0.0,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CondSym {
    pub expr: Sym,
    pub conditions: Vec<Condition>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitSide {
    Both,
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LimitVerdict {
    Finite(Sym),
    PosInf,
    NegInf,
    DoesNotExist { reason: String },
    Unknown { reason: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct LimitResult {
    pub verdict: LimitVerdict,
    pub conditions: Vec<Condition>,
}

impl CondSym {
    pub fn render(&self) -> String {
        if self.conditions.is_empty() {
            return self.expr.render();
        }
        format!(
            "{} given {}",
            self.expr.render(),
            self.conditions
                .iter()
                .map(Condition::render)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

pub fn conditional_simplify(value: &Sym) -> Result<CondSym, CalcError> {
    validate_calc(value)?;
    let mut conditions = Vec::new();
    definedness(value, &mut conditions);
    let mut work = 0;
    let mut result = conditional(value, 0, &mut work)?;
    result.conditions.extend(conditions);
    result.conditions = normalize_conditions(result.conditions)?;
    validate_calc(&result.expr)?;
    Ok(result)
}

pub fn integrate(value: &Sym, variable: &str) -> Result<CondSym, CalcError> {
    validate_calc(value)?;
    let mut conditions = Vec::new();
    if !definedness(value, &mut conditions) {
        return Err(CalcError::Unsupported {
            op: "integrate",
            reason: "integrand has a domain that cannot be represented by side conditions".into(),
        });
    }
    let expanded = value.expand().map_err(|msg| CalcError::Resource { msg })?;
    let terms = match expanded {
        Sym::Add(terms) => terms,
        term => vec![term],
    };
    let mut integrated = Vec::with_capacity(terms.len());
    for term in terms {
        let result = integrate_term(&term, variable)?;
        integrated.push(result.expr);
        conditions.extend(result.conditions);
    }
    let result = CondSym {
        expr: Sym::Add(integrated).simplify(),
        conditions: normalize_conditions(conditions)?,
    };
    validate_calc(&result.expr)?;
    Ok(result)
}

pub fn integrate_definite(
    value: &Sym,
    variable: &str,
    lower: &BigRational,
    upper: &BigRational,
) -> Result<CondSym, CalcError> {
    let antiderivative = integrate(value, variable)?;
    for condition in &antiderivative.conditions {
        let valid = match condition {
            Condition::NonZero(Sym::Var(name)) if name == variable => {
                !lower.is_zero() && !upper.is_zero() && lower.is_negative() == upper.is_negative()
            }
            Condition::NonNegative(Sym::Var(name)) if name == variable => {
                !lower.is_negative() && !upper.is_negative()
            }
            Condition::Positive(Sym::Var(name)) if name == variable => {
                lower.is_positive() && upper.is_positive()
            }
            _ => false,
        };
        if !valid {
            return Err(CalcError::Domain {
                msg: format!(
                    "integration interval violates side condition {}",
                    condition.render()
                ),
            });
        }
    }
    let lower_value = antiderivative
        .expr
        .subst(variable, &Sym::Exact(lower.clone()));
    let upper_value = antiderivative
        .expr
        .subst(variable, &Sym::Exact(upper.clone()));
    Ok(CondSym {
        expr: Sym::checked_sub(upper_value, lower_value).map_err(calc_math_error)?,
        conditions: Vec::new(),
    })
}
/// Exact bounded inclusive symbolic summation over an integer index.
pub fn symbolic_sum(
    value: &Sym,
    variable: &str,
    lower: &BigInt,
    upper: &BigInt,
) -> Result<Sym, CalcError> {
    symbolic_fold(value, variable, lower, upper, false)
}

/// Exact bounded inclusive symbolic product over an integer index.
pub fn symbolic_product(
    value: &Sym,
    variable: &str,
    lower: &BigInt,
    upper: &BigInt,
) -> Result<Sym, CalcError> {
    symbolic_fold(value, variable, lower, upper, true)
}

fn symbolic_fold(
    value: &Sym,
    variable: &str,
    lower: &BigInt,
    upper: &BigInt,
    product: bool,
) -> Result<Sym, CalcError> {
    validate_calc(value)?;
    let lower = lower.to_i64().ok_or_else(|| CalcError::Resource {
        msg: "symbolic fold lower bound does not fit i64".into(),
    })?;
    let upper = upper.to_i64().ok_or_else(|| CalcError::Resource {
        msg: "symbolic fold upper bound does not fit i64".into(),
    })?;
    let count = if upper < lower {
        0
    } else {
        i128::from(upper) - i128::from(lower) + 1
    };
    if count > MAX_SYMBOLIC_FOLD_TERMS as i128 {
        return Err(CalcError::Resource {
            msg: format!("symbolic fold has {count} terms, exceeding {MAX_SYMBOLIC_FOLD_TERMS}"),
        });
    }
    let mut result = if product { Sym::int(1) } else { Sym::int(0) };
    for offset in 0..count {
        let index = lower
            .checked_add(offset as i64)
            .ok_or_else(|| CalcError::Resource {
                msg: "symbolic fold index overflow".into(),
            })?;
        let term = value
            .checked_subst(variable, &Sym::int(index))
            .map_err(|msg| CalcError::Domain { msg })?;
        result = if product {
            Sym::checked_mul(result, term)
        } else {
            Sym::checked_add(result, term)
        }
        .map_err(calc_math_error)?;
    }
    validate_calc(&result)?;
    Ok(result)
}

pub fn limit_rational(
    value: &Sym,
    variable: &str,
    point: &BigRational,
    side: LimitSide,
) -> Result<LimitResult, CalcError> {
    validate_calc(&Sym::Exact(point.clone()))?;
    let mut work = 0;
    let (numerator, denominator) = match rational_polynomial(value, variable, 0, &mut work) {
        Ok(value) => value,
        Err(CalcError::Unsupported { reason, .. }) => {
            return continuous_limit(value, variable, point, reason)
        }
        Err(error) => return Err(error),
    };
    let mut conditions = Vec::new();
    if !definedness(value, &mut conditions) {
        return Ok(LimitResult {
            verdict: LimitVerdict::Unknown {
                reason: "source domain is outside the representable real-condition fragment".into(),
            },
            conditions: Vec::new(),
        });
    }
    let conditions = normalize_conditions(conditions)?;
    if polynomial_is_zero(&denominator) {
        return Err(CalcError::Domain {
            msg: "rational limit has an identically zero denominator".into(),
        });
    }
    let numerator = translate_polynomial(&numerator, point, &mut work)?;
    let denominator = translate_polynomial(&denominator, point, &mut work)?;
    let numerator_order = first_nonzero(&numerator);
    let denominator_order = first_nonzero(&denominator).ok_or_else(|| CalcError::Domain {
        msg: "rational limit has an identically zero denominator".into(),
    })?;
    let verdict = match numerator_order {
        None => LimitVerdict::Finite(Sym::int(0)),
        Some(order) if order > denominator_order => LimitVerdict::Finite(Sym::int(0)),
        Some(order) if order == denominator_order => LimitVerdict::Finite(Sym::Exact({
            charge_calc(&mut work, 1, "limit leading coefficients")?;
            checked_exact_div(
                &numerator[order],
                &denominator[denominator_order],
                "limit leading coefficients",
            )
            .map_err(calc_math_error)?
        })),
        Some(order) => {
            let pole_order = denominator_order - order;
            charge_calc(&mut work, 1, "limit leading coefficients")?;
            let coefficient = checked_exact_div(
                &numerator[order],
                &denominator[denominator_order],
                "limit leading coefficients",
            )
            .map_err(calc_math_error)?;
            let right_positive = coefficient.is_positive();
            let left_positive = if pole_order % 2 == 0 {
                right_positive
            } else {
                !right_positive
            };
            match side {
                LimitSide::Right => infinity_verdict(right_positive),
                LimitSide::Left => infinity_verdict(left_positive),
                LimitSide::Both if left_positive == right_positive => {
                    infinity_verdict(right_positive)
                }
                LimitSide::Both => LimitVerdict::DoesNotExist {
                    reason: format!(
                        "left and right limits have opposite signs at {}",
                        Sym::Exact(point.clone()).render()
                    ),
                },
            }
        }
    };
    Ok(LimitResult {
        verdict,
        conditions,
    })
}

pub fn taylor_series_rational(
    value: &Sym,
    variable: &str,
    point: &BigRational,
    order: usize,
) -> Result<CondSym, CalcError> {
    if order > MAX_SERIES_ORDER {
        return Err(CalcError::Resource {
            msg: format!("series order {order} exceeds {MAX_SERIES_ORDER}"),
        });
    }
    validate_calc(&Sym::Exact(point.clone()))?;
    let mut work = 0;
    let (numerator, denominator) = match rational_polynomial(value, variable, 0, &mut work) {
        Ok(value) => value,
        Err(CalcError::Unsupported { .. }) => {
            return derivative_taylor_series(value, variable, point, order)
        }
        Err(error) => return Err(error),
    };
    let mut conditions = Vec::new();
    if !definedness(value, &mut conditions) {
        return Err(CalcError::Unsupported {
            op: "series",
            reason: "source domain is outside the representable real-condition fragment".into(),
        });
    }
    let mut numerator = translate_polynomial(&numerator, point, &mut work)?;
    let mut denominator = translate_polynomial(&denominator, point, &mut work)?;
    let numerator_order = first_nonzero(&numerator).unwrap_or(numerator.len());
    let denominator_order = first_nonzero(&denominator).ok_or_else(|| CalcError::Domain {
        msg: "rational series has an identically zero denominator".into(),
    })?;
    let common_order = numerator_order.min(denominator_order);
    numerator.drain(..common_order);
    denominator.drain(..common_order);
    if denominator.first().is_none_or(Zero::is_zero) {
        return Err(CalcError::Unsupported {
            op: "series",
            reason: "Laurent series at a pole is outside the bounded Taylor fragment".into(),
        });
    }
    let mut coefficients = Vec::with_capacity(order + 1);
    for degree in 0..=order {
        let mut remainder = numerator
            .get(degree)
            .cloned()
            .unwrap_or_else(BigRational::zero);
        let recurrence_terms = degree.min(denominator.len() - 1);
        charge_calc(
            &mut work,
            recurrence_terms
                .checked_mul(2)
                .and_then(|work| work.checked_add(1))
                .ok_or_else(|| CalcError::Resource {
                    msg: "series recurrence work overflow".into(),
                })?,
            "series recurrence",
        )?;
        for divisor_degree in 1..=recurrence_terms {
            let product = checked_exact_mul(
                &denominator[divisor_degree],
                &coefficients[degree - divisor_degree],
                "series recurrence",
            )
            .map_err(calc_math_error)?;
            remainder = checked_exact_add(&remainder, &-product, "series recurrence")
                .map_err(calc_math_error)?;
        }
        coefficients.push(
            checked_exact_div(&remainder, &denominator[0], "series recurrence")
                .map_err(calc_math_error)?,
        );
    }
    let offset = Sym::sub(Sym::var(variable), Sym::Exact(point.clone()));
    let mut terms = Vec::new();
    for (degree, coefficient) in coefficients.into_iter().enumerate() {
        if coefficient.is_zero() {
            continue;
        }
        let power = match degree {
            0 => Sym::int(1),
            1 => offset.clone(),
            _ => checked_pow(offset.clone(), Sym::bigint(BigInt::from(degree)))?,
        };
        terms.push(Sym::checked_mul(Sym::Exact(coefficient), power).map_err(calc_math_error)?);
    }
    let expr = Sym::Add(terms).simplify();
    validate_calc(&expr)?;
    Ok(CondSym {
        expr,
        conditions: normalize_conditions(conditions)?,
    })
}

type RationalPolynomial = (Vec<BigRational>, Vec<BigRational>);

fn infinity_verdict(positive: bool) -> LimitVerdict {
    if positive {
        LimitVerdict::PosInf
    } else {
        LimitVerdict::NegInf
    }
}

fn charge_calc(work: &mut usize, amount: usize, operation: &str) -> Result<(), CalcError> {
    *work = work
        .checked_add(amount)
        .ok_or_else(|| CalcError::Resource {
            msg: format!("{operation} work counter overflow"),
        })?;
    if *work > MAX_WORK {
        return Err(CalcError::Resource {
            msg: format!("{operation} exceeds {MAX_WORK} exact operations"),
        });
    }
    Ok(())
}

fn trim_polynomial(mut coefficients: Vec<BigRational>) -> Vec<BigRational> {
    while coefficients.len() > 1 && coefficients.last().is_some_and(Zero::is_zero) {
        coefficients.pop();
    }
    coefficients
}

fn polynomial_is_zero(coefficients: &[BigRational]) -> bool {
    coefficients.iter().all(Zero::is_zero)
}

fn first_nonzero(coefficients: &[BigRational]) -> Option<usize> {
    coefficients
        .iter()
        .position(|coefficient| !coefficient.is_zero())
}

fn polynomial_add(
    left: &[BigRational],
    right: &[BigRational],
    work: &mut usize,
) -> Result<Vec<BigRational>, CalcError> {
    let length = left.len().max(right.len());
    charge_calc(work, length, "rational-polynomial addition")?;
    let mut result = Vec::with_capacity(length);
    for index in 0..length {
        result.push(
            checked_exact_add(
                left.get(index).unwrap_or(&BigRational::zero()),
                right.get(index).unwrap_or(&BigRational::zero()),
                "rational-polynomial addition",
            )
            .map_err(calc_math_error)?,
        );
    }
    Ok(trim_polynomial(result))
}

fn polynomial_mul(
    left: &[BigRational],
    right: &[BigRational],
    work: &mut usize,
) -> Result<Vec<BigRational>, CalcError> {
    if polynomial_is_zero(left) || polynomial_is_zero(right) {
        return Ok(vec![BigRational::zero()]);
    }
    let degree = left
        .len()
        .checked_add(right.len())
        .and_then(|length| length.checked_sub(2))
        .ok_or_else(|| CalcError::Resource {
            msg: "rational-polynomial degree overflow".into(),
        })?;
    if degree > MAX_RATIONAL_DEGREE {
        return Err(CalcError::Resource {
            msg: format!("rational-polynomial degree {degree} exceeds {MAX_RATIONAL_DEGREE}"),
        });
    }
    charge_calc(
        work,
        left.len()
            .checked_mul(right.len())
            .and_then(|work| work.checked_mul(2))
            .ok_or_else(|| CalcError::Resource {
                msg: "rational-polynomial work overflow".into(),
            })?,
        "rational-polynomial multiplication",
    )?;
    let mut result = vec![BigRational::zero(); degree + 1];
    for (left_degree, left_coefficient) in left.iter().enumerate() {
        for (right_degree, right_coefficient) in right.iter().enumerate() {
            let product = checked_exact_mul(
                left_coefficient,
                right_coefficient,
                "rational-polynomial multiplication",
            )
            .map_err(calc_math_error)?;
            let index = left_degree + right_degree;
            result[index] = checked_exact_add(
                &result[index],
                &product,
                "rational-polynomial multiplication",
            )
            .map_err(calc_math_error)?;
        }
    }
    Ok(trim_polynomial(result))
}

fn polynomial_pow(
    base: &[BigRational],
    exponent: usize,
    work: &mut usize,
) -> Result<Vec<BigRational>, CalcError> {
    let mut result = vec![BigRational::one()];
    for _ in 0..exponent {
        result = polynomial_mul(&result, base, work)?;
    }
    Ok(result)
}

fn rational_polynomial(
    value: &Sym,
    variable: &str,
    depth: usize,
    work: &mut usize,
) -> Result<RationalPolynomial, CalcError> {
    charge_calc(work, 1, "rational-polynomial conversion")?;
    if depth > MAX_DEPTH {
        return Err(CalcError::Resource {
            msg: "rational-polynomial recursion bound exceeded".into(),
        });
    }
    let one = || vec![BigRational::one()];
    match value {
        Sym::Exact(value) => {
            validate_calc(&Sym::Exact(value.clone()))?;
            Ok((vec![value.clone()], one()))
        }
        Sym::Var(name) if name == variable => {
            Ok((vec![BigRational::zero(), BigRational::one()], one()))
        }
        Sym::Add(terms) => {
            let mut result = (vec![BigRational::zero()], one());
            for term in terms {
                let right = rational_polynomial(term, variable, depth + 1, work)?;
                result = (
                    polynomial_add(
                        &polynomial_mul(&result.0, &right.1, work)?,
                        &polynomial_mul(&right.0, &result.1, work)?,
                        work,
                    )?,
                    polynomial_mul(&result.1, &right.1, work)?,
                );
            }
            Ok(result)
        }
        Sym::Mul(factors) => {
            let mut result = (one(), one());
            for factor in factors {
                let right = rational_polynomial(factor, variable, depth + 1, work)?;
                result = (
                    polynomial_mul(&result.0, &right.0, work)?,
                    polynomial_mul(&result.1, &right.1, work)?,
                );
            }
            Ok(result)
        }
        Sym::Pow(base, exponent) => {
            let power = exact_integer(exponent).ok_or_else(|| CalcError::Unsupported {
                op: "rational",
                reason: format!("non-integer power `{}`", exponent.render()),
            })?;
            let magnitude = power
                .unsigned_abs()
                .to_usize()
                .ok_or_else(|| CalcError::Resource {
                    msg: "rational-polynomial exponent does not fit usize".into(),
                })?;
            if magnitude > MAX_RATIONAL_DEGREE {
                return Err(CalcError::Resource {
                    msg: format!(
                        "rational-polynomial exponent {magnitude} exceeds {MAX_RATIONAL_DEGREE}"
                    ),
                });
            }
            let (numerator, denominator) = rational_polynomial(base, variable, depth + 1, work)?;
            if power < 0 && polynomial_is_zero(&numerator) {
                return Err(CalcError::Domain {
                    msg: "zero denominator in rational expression".into(),
                });
            }
            let numerator = polynomial_pow(&numerator, magnitude, work)?;
            let denominator = polynomial_pow(&denominator, magnitude, work)?;
            Ok(if power < 0 {
                (denominator, numerator)
            } else {
                (numerator, denominator)
            })
        }
        other => Err(CalcError::Unsupported {
            op: "rational",
            reason: format!(
                "`{}` is outside exact univariate rational functions in `{variable}`",
                other.render()
            ),
        }),
    }
}

fn translate_polynomial(
    coefficients: &[BigRational],
    point: &BigRational,
    work: &mut usize,
) -> Result<Vec<BigRational>, CalcError> {
    let mut translated = vec![BigRational::zero()];
    for coefficient in coefficients.iter().rev() {
        charge_calc(
            work,
            translated
                .len()
                .checked_mul(3)
                .and_then(|work| work.checked_add(1))
                .ok_or_else(|| CalcError::Resource {
                    msg: "polynomial translation work overflow".into(),
                })?,
            "polynomial translation",
        )?;
        let mut next = vec![BigRational::zero(); translated.len() + 1];
        for (degree, value) in translated.iter().enumerate() {
            let constant = checked_exact_mul(value, point, "polynomial translation")
                .map_err(calc_math_error)?;
            next[degree] = checked_exact_add(&next[degree], &constant, "polynomial translation")
                .map_err(calc_math_error)?;
            next[degree + 1] =
                checked_exact_add(&next[degree + 1], value, "polynomial translation")
                    .map_err(calc_math_error)?;
        }
        next[0] = checked_exact_add(&next[0], coefficient, "polynomial translation")
            .map_err(calc_math_error)?;
        translated = trim_polynomial(next);
    }
    Ok(translated)
}

fn conditional(value: &Sym, depth: usize, work: &mut usize) -> Result<CondSym, CalcError> {
    *work = work.checked_add(1).ok_or_else(|| CalcError::Resource {
        msg: "conditional simplification work counter overflow".into(),
    })?;
    if *work > MAX_WORK || depth > MAX_DEPTH {
        return Err(CalcError::Resource {
            msg: "conditional simplification bound exceeded".into(),
        });
    }
    match value {
        Sym::Exact(_) | Sym::Approx(_) | Sym::Var(_) => Ok(CondSym {
            expr: value.clone(),
            conditions: Vec::new(),
        }),
        Sym::Add(terms) => {
            let simplify = terms.iter().all(|term| {
                let mut ignored = Vec::new();
                definedness(term, &mut ignored)
            });
            let terms = terms
                .iter()
                .map(|term| conditional(term, depth + 1, work))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(CondSym {
                expr: if simplify {
                    Sym::Add(terms.iter().map(|term| term.expr.clone()).collect()).simplify()
                } else {
                    Sym::Add(terms.iter().map(|term| term.expr.clone()).collect())
                },
                conditions: terms.into_iter().flat_map(|term| term.conditions).collect(),
            })
        }
        Sym::Mul(factors) => conditional_mul(factors, depth, work),
        Sym::Pow(base, exponent) => {
            let base = conditional(base, depth + 1, work)?;
            let exponent = conditional(exponent, depth + 1, work)?;
            let mut conditions = base.conditions;
            conditions.extend(exponent.conditions);
            if let Sym::Exact(power) = &exponent.expr {
                if power == &BigRational::from_integer(2.into()) {
                    if let Sym::Fun(name, argument) = &base.expr {
                        if name == "sqrt" {
                            conditions.push(Condition::NonNegative((**argument).clone()));
                            return Ok(CondSym {
                                expr: (**argument).clone(),
                                conditions,
                            });
                        }
                    }
                }
            }
            Ok(CondSym {
                expr: checked_pow(base.expr, exponent.expr)?,
                conditions,
            })
        }
        Sym::Fun(name, argument) => {
            let argument = conditional(argument, depth + 1, work)?;
            let mut conditions = argument.conditions;
            let expr = match (name.as_str(), &argument.expr) {
                ("sqrt", Sym::Pow(base, exponent)) if matches!(&**exponent, Sym::Exact(power) if power == &BigRational::from_integer(2.into())) => {
                    Sym::func("abs", (**base).clone())
                }
                ("ln", Sym::Fun(inner, value)) if inner == "exp" => (**value).clone(),
                ("exp", Sym::Fun(inner, value)) if inner == "ln" => {
                    conditions.push(Condition::Positive((**value).clone()));
                    (**value).clone()
                }
                _ => Sym::Fun(name.clone(), Box::new(argument.expr)).simplify(),
            };
            Ok(CondSym { expr, conditions })
        }
    }
}

fn conditional_mul(factors: &[Sym], depth: usize, work: &mut usize) -> Result<CondSym, CalcError> {
    struct Group {
        base: Sym,
        exponent: BigRational,
        negative: bool,
        fractional: bool,
    }

    let discardable = factors.iter().all(|factor| {
        let mut ignored = Vec::new();
        definedness(factor, &mut ignored)
    });
    let factors = factors
        .iter()
        .map(|factor| conditional(factor, depth + 1, work))
        .collect::<Result<Vec<_>, _>>()?;
    let mut conditions = factors
        .iter()
        .flat_map(|factor| factor.conditions.clone())
        .collect::<Vec<_>>();
    if discardable
        && factors
            .iter()
            .any(|factor| matches!(&factor.expr, Sym::Exact(value) if value.is_zero()))
    {
        return Ok(CondSym {
            expr: Sym::int(0),
            conditions,
        });
    }
    let mut groups = BTreeMap::<String, Group>::new();
    let mut ungrouped = Vec::new();
    for factor in factors.into_iter().map(|factor| factor.expr) {
        let (base, exponent) = match factor {
            Sym::Pow(base, exponent) => (*base, *exponent),
            other => (other, Sym::int(1)),
        };
        let Sym::Exact(exponent) = exponent else {
            ungrouped.push(Sym::Pow(Box::new(base), Box::new(exponent)));
            continue;
        };
        let key = structural_key(&base);
        let negative = exponent.is_negative();
        let fractional = !exponent.denom().is_one();
        if let Some(group) = groups.get_mut(&key) {
            group.exponent = checked_exact_add(&group.exponent, &exponent, "power grouping")
                .map_err(calc_math_error)?;
            group.negative |= negative;
            group.fractional |= fractional;
        } else {
            groups.insert(
                key,
                Group {
                    base,
                    exponent,
                    negative,
                    fractional,
                },
            );
        }
    }
    for group in groups.into_values() {
        if group.negative && !group.exponent.is_negative() {
            conditions.push(Condition::NonZero(group.base.clone()));
        }
        if group.fractional && group.exponent.denom().is_one() {
            conditions.push(Condition::NonNegative(group.base.clone()));
        }
        let power = checked_pow(group.base, Sym::Exact(group.exponent))?;
        if power != Sym::int(1) {
            ungrouped.push(power);
        }
    }
    Ok(CondSym {
        expr: Sym::Mul(ungrouped).simplify(),
        conditions,
    })
}

fn continuous_limit(
    value: &Sym,
    variable: &str,
    point: &BigRational,
    unsupported_reason: String,
) -> Result<LimitResult, CalcError> {
    if !continuous_fragment(value) {
        return Ok(LimitResult {
            verdict: LimitVerdict::Unknown {
                reason: unsupported_reason,
            },
            conditions: Vec::new(),
        });
    }
    let mut conditions = Vec::new();
    if !definedness(value, &mut conditions) {
        return Ok(LimitResult {
            verdict: LimitVerdict::Unknown {
                reason: "continuous limit has an unrepresentable real domain".into(),
            },
            conditions: Vec::new(),
        });
    }
    let point_symbol = Sym::Exact(point.clone());
    for condition in &conditions {
        let at_point = substitute_condition(condition, variable, &point_symbol);
        if at_point.check(&BTreeMap::new()) == Some(false) {
            return Ok(LimitResult {
                verdict: LimitVerdict::DoesNotExist {
                    reason: format!(
                        "function is outside its real domain at {} ({})",
                        point_symbol.render(),
                        at_point.render()
                    ),
                },
                conditions: normalize_conditions(conditions)?,
            });
        }
    }
    let result = value
        .checked_subst(variable, &point_symbol)
        .map_err(|msg| CalcError::Domain { msg })?;
    if depends_on(&result, variable) {
        return Ok(LimitResult {
            verdict: LimitVerdict::Unknown {
                reason: "substitution did not eliminate the limit variable".into(),
            },
            conditions: normalize_conditions(conditions)?,
        });
    }
    validate_calc(&result)?;
    Ok(LimitResult {
        verdict: LimitVerdict::Finite(result),
        conditions: normalize_conditions(conditions)?,
    })
}

fn continuous_fragment(value: &Sym) -> bool {
    match value {
        Sym::Exact(_) | Sym::Approx(_) | Sym::Var(_) => true,
        Sym::Add(values) | Sym::Mul(values) => values.iter().all(continuous_fragment),
        Sym::Pow(base, exponent) => {
            continuous_fragment(base) && matches!(&**exponent, Sym::Exact(_))
        }
        Sym::Fun(name, argument) => {
            continuous_fragment(argument)
                && matches!(
                    name.as_str(),
                    "sin"
                        | "cos"
                        | "atan"
                        | "sinh"
                        | "cosh"
                        | "tanh"
                        | "asinh"
                        | "exp"
                        | "exp2"
                        | "expm1"
                        | "cbrt"
                        | "abs"
                        | "degrees"
                        | "radians"
                        | "erf"
                        | "erfc"
                        | "ln"
                        | "log2"
                        | "log10"
                        | "sqrt"
                        | "recip"
                )
        }
    }
}

fn substitute_condition(condition: &Condition, variable: &str, value: &Sym) -> Condition {
    match condition {
        Condition::NonZero(expression) => Condition::NonZero(expression.subst(variable, value)),
        Condition::NonNegative(expression) => {
            Condition::NonNegative(expression.subst(variable, value))
        }
        Condition::Positive(expression) => Condition::Positive(expression.subst(variable, value)),
    }
}

fn derivative_taylor_series(
    value: &Sym,
    variable: &str,
    point: &BigRational,
    order: usize,
) -> Result<CondSym, CalcError> {
    validate_calc(value)?;
    let mut conditions = Vec::new();
    if !definedness(value, &mut conditions) {
        return Err(CalcError::Unsupported {
            op: "series",
            reason: "source domain is outside the representable real-condition fragment".into(),
        });
    }
    let point_symbol = Sym::Exact(point.clone());
    for condition in &conditions {
        let at_point = substitute_condition(condition, variable, &point_symbol);
        if at_point.check(&BTreeMap::new()) == Some(false) {
            return Err(CalcError::Domain {
                msg: format!(
                    "series point {} violates {}",
                    point_symbol.render(),
                    at_point.render()
                ),
            });
        }
    }
    let offset = Sym::sub(Sym::var(variable), point_symbol.clone());
    let mut derivative = value.clone();
    let mut factorial = BigInt::one();
    let mut terms = Vec::with_capacity(order + 1);
    for degree in 0..=order {
        let coefficient = derivative
            .checked_subst(variable, &point_symbol)
            .map_err(|msg| CalcError::Domain { msg })?;
        if depends_on(&coefficient, variable) {
            return Err(CalcError::Unsupported {
                op: "series",
                reason: "derivative substitution retained the expansion variable".into(),
            });
        }
        let scale = BigRational::new(BigInt::one(), factorial.clone());
        validate_exact(&scale, "Taylor factorial scale").map_err(calc_math_error)?;
        let coefficient = if scale.is_one() {
            coefficient
        } else {
            Sym::checked_mul(Sym::Exact(scale), coefficient).map_err(calc_math_error)?
        };
        let term = if degree == 0 {
            coefficient
        } else {
            let power = checked_pow(offset.clone(), Sym::int(degree as i64))?;
            Sym::checked_mul(coefficient, power).map_err(calc_math_error)?
        };
        terms.push(term);
        if degree < order {
            derivative = derivative
                .diff(variable)
                .map_err(|reason| CalcError::Unsupported {
                    op: "series",
                    reason,
                })?;
            factorial *= BigInt::from(degree + 1);
        }
    }
    let result = Sym::Add(terms).simplify();
    validate_calc(&result)?;
    Ok(CondSym {
        expr: result,
        conditions: normalize_conditions(conditions)?,
    })
}

fn integrate_elementary(term: &Sym, variable: &str) -> Result<Option<CondSym>, CalcError> {
    let factors = match term {
        Sym::Mul(factors) => factors.as_slice(),
        _ => std::slice::from_ref(term),
    };
    let mut independent = Vec::new();
    let mut dependent = None;
    for factor in factors {
        if depends_on(factor, variable) {
            if dependent.is_some() {
                return Ok(None);
            }
            dependent = Some(factor);
        } else {
            independent.push(factor.clone());
        }
    }
    let Some(dependent) = dependent else {
        return Ok(None);
    };
    let primitive = match dependent {
        Sym::Pow(base, exponent) => {
            let Sym::Exact(exponent) = &**exponent else {
                return Ok(None);
            };
            let Some(slope) = affine_slope(base, variable) else {
                return Ok(None);
            };
            if exponent == &-BigRational::one() {
                scale_by_exact(
                    Sym::func("ln", Sym::func("abs", (**base).clone())),
                    &slope,
                    "affine reciprocal integration",
                )?
            } else {
                let raised =
                    checked_exact_add(exponent, &BigRational::one(), "affine power integration")
                        .map_err(calc_math_error)?;
                let denominator = checked_exact_mul(&slope, &raised, "affine power integration")
                    .map_err(calc_math_error)?;
                scale_by_exact(
                    checked_pow((**base).clone(), Sym::Exact(raised))?,
                    &denominator,
                    "affine power integration",
                )?
            }
        }
        Sym::Fun(name, argument) => {
            let Some(slope) = affine_slope(argument, variable) else {
                return Ok(None);
            };
            match name.as_str() {
                "exp" => scale_by_exact(
                    Sym::func("exp", (**argument).clone()),
                    &slope,
                    "exponential integration",
                )?,
                "sin" => scale_by_exact(
                    Sym::func("cos", (**argument).clone()),
                    &-slope,
                    "sine integration",
                )?,
                "cos" => scale_by_exact(
                    Sym::func("sin", (**argument).clone()),
                    &slope,
                    "cosine integration",
                )?,
                "sinh" => scale_by_exact(
                    Sym::func("cosh", (**argument).clone()),
                    &slope,
                    "hyperbolic-sine integration",
                )?,
                "cosh" => scale_by_exact(
                    Sym::func("sinh", (**argument).clone()),
                    &slope,
                    "hyperbolic-cosine integration",
                )?,
                "ln" => {
                    let argument = (**argument).clone();
                    let body = Sym::checked_sub(
                        Sym::checked_mul(argument.clone(), Sym::func("ln", argument.clone()))
                            .map_err(calc_math_error)?,
                        argument,
                    )
                    .map_err(calc_math_error)?;
                    scale_by_exact(body, &slope, "logarithm integration")?
                }
                "sqrt" => {
                    let denominator = checked_exact_mul(
                        &slope,
                        &BigRational::new(BigInt::from(3), BigInt::from(2)),
                        "square-root integration",
                    )
                    .map_err(calc_math_error)?;
                    scale_by_exact(
                        checked_pow(
                            (**argument).clone(),
                            Sym::Exact(BigRational::new(BigInt::from(3), BigInt::from(2))),
                        )?,
                        &denominator,
                        "square-root integration",
                    )?
                }
                "recip" => scale_by_exact(
                    Sym::func("ln", Sym::func("abs", (**argument).clone())),
                    &slope,
                    "reciprocal integration",
                )?,
                _ => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    independent.push(primitive);
    Ok(Some(CondSym {
        expr: Sym::Mul(independent).simplify(),
        conditions: Vec::new(),
    }))
}

fn affine_slope(value: &Sym, variable: &str) -> Option<BigRational> {
    let coefficients = value.exact_poly_coeffs(variable).ok()?;
    if coefficients.len() != 2 || coefficients[1].is_zero() {
        return None;
    }
    Some(coefficients[1].clone())
}

fn scale_by_exact(value: Sym, denominator: &BigRational, context: &str) -> Result<Sym, CalcError> {
    let scale =
        checked_exact_div(&BigRational::one(), denominator, context).map_err(calc_math_error)?;
    Sym::checked_mul(Sym::Exact(scale), value).map_err(calc_math_error)
}

fn integrate_term(term: &Sym, variable: &str) -> Result<CondSym, CalcError> {
    if let Some(result) = integrate_elementary(term, variable)? {
        return Ok(result);
    }
    let factors = match term {
        Sym::Mul(factors) => factors.as_slice(),
        _ => std::slice::from_ref(term),
    };
    let mut coefficient = BigRational::one();
    let mut independent = Vec::new();
    let mut exponent = BigRational::zero();
    let mut negative = false;
    let mut fractional = false;
    for factor in factors {
        match factor {
            Sym::Exact(value) => {
                coefficient = checked_exact_mul(&coefficient, value, "integration coefficient")
                    .map_err(calc_math_error)?;
            }
            Sym::Var(name) if name == variable => {
                exponent =
                    checked_exact_add(&exponent, &BigRational::one(), "integration exponent")
                        .map_err(calc_math_error)?;
            }
            Sym::Pow(base, power)
                if matches!(&**base, Sym::Var(name) if name == variable)
                    && matches!(&**power, Sym::Exact(_)) =>
            {
                let Sym::Exact(power) = &**power else {
                    unreachable!("power pattern checked")
                };
                exponent = checked_exact_add(&exponent, power, "integration exponent")
                    .map_err(calc_math_error)?;
                negative |= power.is_negative();
                fractional |= !power.denom().is_one();
            }
            other if depends_on(other, variable) => {
                return Err(CalcError::Unsupported {
                    op: "integrate",
                    reason: format!(
                        "variable-dependent factor `{}` is outside the rational-power fragment",
                        other.render()
                    ),
                })
            }
            other => independent.push(other.clone()),
        }
    }
    let variable_symbol = Sym::var(variable);
    let mut conditions = Vec::new();
    if negative {
        conditions.push(Condition::NonZero(variable_symbol.clone()));
    }
    if fractional {
        conditions.push(Condition::NonNegative(variable_symbol.clone()));
    }
    let integrated_power = if exponent == -BigRational::one() {
        conditions.push(Condition::NonZero(variable_symbol.clone()));
        Sym::func("ln", Sym::func("abs", variable_symbol))
    } else {
        let raised = checked_exact_add(&exponent, &BigRational::one(), "integration exponent")
            .map_err(calc_math_error)?;
        coefficient = checked_exact_div(&coefficient, &raised, "integration coefficient")
            .map_err(calc_math_error)?;
        checked_pow(variable_symbol, Sym::Exact(raised))?
    };
    independent.push(integrated_power);
    if !coefficient.is_one() {
        independent.push(Sym::Exact(coefficient));
    }
    Ok(CondSym {
        expr: Sym::Mul(independent).simplify(),
        conditions,
    })
}

fn depends_on(value: &Sym, variable: &str) -> bool {
    match value {
        Sym::Exact(_) | Sym::Approx(_) => false,
        Sym::Var(name) => name == variable,
        Sym::Add(values) | Sym::Mul(values) => {
            values.iter().any(|value| depends_on(value, variable))
        }
        Sym::Pow(base, exponent) => depends_on(base, variable) || depends_on(exponent, variable),
        Sym::Fun(_, argument) => depends_on(argument, variable),
    }
}

fn definedness(value: &Sym, conditions: &mut Vec<Condition>) -> bool {
    match value {
        Sym::Exact(_) | Sym::Approx(_) | Sym::Var(_) => true,
        Sym::Add(values) | Sym::Mul(values) => {
            values.iter().all(|value| definedness(value, conditions))
        }
        Sym::Pow(base, exponent) => {
            if !definedness(base, conditions) || !definedness(exponent, conditions) {
                return false;
            }
            let Sym::Exact(power) = &**exponent else {
                return false;
            };
            if power.is_negative() {
                conditions.push(Condition::NonZero((**base).clone()));
            }
            if !power.denom().is_one() {
                conditions.push(Condition::NonNegative((**base).clone()));
            }
            true
        }
        Sym::Fun(name, argument) => {
            if !definedness(argument, conditions) {
                return false;
            }
            match (name.as_str(), &**argument) {
                ("ln", Sym::Fun(inner, value)) if inner == "exp" => {
                    let mut nested = Vec::new();
                    definedness(value, &mut nested)
                }
                ("sqrt", Sym::Pow(_, exponent)) if matches!(&**exponent, Sym::Exact(power) if power.denom().is_one() && !power.is_negative() && (power.numer() % BigInt::from(2)).is_zero()) => {
                    true
                }
                ("ln" | "log2" | "log10", _) => {
                    conditions.push(Condition::Positive((**argument).clone()));
                    true
                }
                ("sqrt", _) => {
                    conditions.push(Condition::NonNegative((**argument).clone()));
                    true
                }
                ("recip", _) => {
                    conditions.push(Condition::NonZero((**argument).clone()));
                    true
                }
                (name, _) => matches!(
                    name,
                    "sin"
                        | "cos"
                        | "atan"
                        | "sinh"
                        | "cosh"
                        | "tanh"
                        | "asinh"
                        | "exp"
                        | "exp2"
                        | "expm1"
                        | "cbrt"
                        | "abs"
                        | "sign"
                        | "degrees"
                        | "radians"
                        | "erf"
                        | "erfc"
                ),
            }
        }
    }
}

fn validate_calc(value: &Sym) -> Result<(), CalcError> {
    validate_runtime_sym(value).map_err(calc_math_error)
}

fn checked_pow(base: Sym, exponent: Sym) -> Result<Sym, CalcError> {
    Sym::checked_pow(base, exponent).map_err(calc_math_error)
}

fn calc_math_error(error: MathError) -> CalcError {
    match error {
        MathError::ResourceLimit { msg } => CalcError::Resource { msg },
        other => CalcError::Domain {
            msg: other.to_string(),
        },
    }
}

fn normalize_conditions(conditions: Vec<Condition>) -> Result<Vec<Condition>, CalcError> {
    let mut grouped = BTreeMap::<String, (Sym, BTreeSet<u8>)>::new();
    for condition in conditions {
        let (value, tag) = match condition {
            Condition::NonZero(value) => (value, 1),
            Condition::NonNegative(value) => (value, 2),
            Condition::Positive(value) => (value, 3),
        };
        grouped
            .entry(structural_key(&value))
            .or_insert_with(|| (value, BTreeSet::new()))
            .1
            .insert(tag);
    }
    if grouped.len() > MAX_CONDITIONS {
        return Err(CalcError::Resource {
            msg: format!("conditional result exceeds {MAX_CONDITIONS} side conditions"),
        });
    }
    Ok(grouped
        .into_values()
        .map(|(value, tags)| {
            if tags.contains(&3) || tags.contains(&1) && tags.contains(&2) {
                Condition::Positive(value)
            } else if tags.contains(&1) {
                Condition::NonZero(value)
            } else {
                Condition::NonNegative(value)
            }
        })
        .collect())
}
