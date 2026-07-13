//! Bounded symbolic algebra for equation blocks (LANGUAGE §5.31).
//!
//! Integer and rational constants stay exact through simplification,
//! differentiation, expansion, solving, and rational factorization. Decimal
//! inputs and evaluated elementary functions use a separate approximate lane.
//! This is deliberately not a general CAS: expansion, differentiation, degree,
//! and exact-power work are bounded and fail explicitly when a bound is hit.

use std::collections::BTreeMap;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use crate::value::MathError;

const MAX_DEPTH: usize = 128;
const MAX_DIFF_WORK: usize = 32_768;
const MAX_EXPAND_POWER: usize = 64;
const MAX_EXPAND_TERMS: usize = 4_096;
const MAX_EXPAND_WORK: usize = 32_768;
/// Shared per-component exact-scalar ceiling. Identical to the ordinary
/// runtime's `MAX_EXACT_INTEGER_BITS` so equations and ordinary code enforce
/// one resource contract (PRODUCTION-READINESS §2).
pub(crate) const MAX_EXACT_SCALAR_BITS: u64 = 16_384;
const MAX_POLY_DEGREE: usize = 64;

/// A symbolic expression. `Exact` is an arbitrary-precision rational;
/// `Approx` is an explicitly inexact IEEE-754 value. `Add`/`Mul` are flat
/// n-ary bags kept canonical by `simplify`.
#[derive(Clone, Debug, PartialEq)]
pub enum Sym {
    Exact(BigRational),
    Approx(f64),
    Var(String),
    Add(Vec<Sym>),
    Mul(Vec<Sym>),
    Pow(Box<Sym>, Box<Sym>),
    /// Checked formal unary function from the equation scientific slice.
    Fun(String, Box<Sym>),
}

#[derive(Clone)]
enum Scalar {
    Exact(BigRational),
    Approx(f64),
}

impl Scalar {
    fn from_sym(value: &Sym) -> Option<Self> {
        match value {
            Sym::Exact(value) => Some(Self::Exact(value.clone())),
            Sym::Approx(value) => Some(Self::Approx(*value)),
            _ => None,
        }
    }

    fn as_f64(&self) -> f64 {
        match self {
            Self::Exact(value) => rational_to_f64(value),
            Self::Approx(value) => *value,
        }
    }

    fn add(self, other: Self) -> Self {
        match (self, other) {
            (Self::Exact(a), Self::Exact(b)) => Self::Exact(a + b),
            (a, b) => Self::Approx(a.as_f64() + b.as_f64()),
        }
    }

    fn mul(self, other: Self) -> Self {
        match (self, other) {
            (Self::Exact(a), Self::Exact(b)) => Self::Exact(a * b),
            (a, b) => Self::Approx(a.as_f64() * b.as_f64()),
        }
    }

    fn is_zero(&self) -> bool {
        match self {
            Self::Exact(value) => value.is_zero(),
            Self::Approx(value) => *value == 0.0,
        }
    }

    fn is_one(&self) -> bool {
        match self {
            Self::Exact(value) => value.is_one(),
            Self::Approx(value) => *value == 1.0,
        }
    }

    fn into_sym(self) -> Sym {
        match self {
            Self::Exact(value) => Sym::Exact(value),
            Self::Approx(value) => Sym::Approx(value),
        }
    }
}

impl Sym {
    pub fn int(value: i64) -> Sym {
        Sym::Exact(BigRational::from_integer(BigInt::from(value)))
    }

    pub fn bigint(value: BigInt) -> Sym {
        Sym::Exact(BigRational::from_integer(value))
    }

    pub fn rational(numerator: BigInt, denominator: BigInt) -> Result<Sym, String> {
        if denominator.is_zero() {
            return Err("division by zero in exact rational constant".into());
        }
        Ok(Sym::Exact(BigRational::new(numerator, denominator)))
    }

    pub fn ratio(numerator: i64, denominator: i64) -> Result<Sym, String> {
        Self::rational(BigInt::from(numerator), BigInt::from(denominator))
    }

    pub fn approx(value: f64) -> Sym {
        Sym::Approx(value)
    }

    pub fn var(name: &str) -> Sym {
        Sym::Var(name.to_string())
    }

    pub fn add(a: Sym, b: Sym) -> Sym {
        Sym::Add(vec![a, b]).simplify()
    }

    /// Runtime arithmetic with bounded exact intermediates. Public CAS callers
    /// may still use `add` to construct formal expressions; equation execution
    /// uses this checked path so a computation cannot grow rationals past the
    /// scalar resource limit or turn a non-finite approximation into a symbol.
    pub fn checked_add(a: Sym, b: Sym) -> Result<Sym, MathError> {
        checked_binary(a, b, ExactBinary::Add)
    }

    pub fn sub(a: Sym, b: Sym) -> Sym {
        Sym::Add(vec![a, Sym::Mul(vec![Sym::int(-1), b])]).simplify()
    }

    pub fn checked_sub(a: Sym, b: Sym) -> Result<Sym, MathError> {
        checked_binary(a, b, ExactBinary::Sub)
    }

    pub fn mul(a: Sym, b: Sym) -> Sym {
        Sym::Mul(vec![a, b]).simplify()
    }

    pub fn checked_mul(a: Sym, b: Sym) -> Result<Sym, MathError> {
        checked_binary(a, b, ExactBinary::Mul)
    }

    pub fn div(a: Sym, b: Sym) -> Result<Sym, String> {
        let a = a.simplify();
        let b = b.simplify();
        if b.is_zero() {
            return Err("symbolic division by zero".into());
        }
        if let (Some(a), Some(b)) = (Scalar::from_sym(&a), Scalar::from_sym(&b)) {
            return Ok(match (a, b) {
                (Scalar::Exact(a), Scalar::Exact(b)) => Sym::Exact(a / b),
                (a, b) => Sym::Approx(a.as_f64() / b.as_f64()),
            });
        }
        Ok(Sym::Mul(vec![a, Sym::Pow(Box::new(b), Box::new(Sym::int(-1)))]).simplify())
    }

    pub fn checked_div(a: Sym, b: Sym) -> Result<Sym, MathError> {
        checked_binary(a, b, ExactBinary::Div)
    }

    pub fn pow(a: Sym, b: Sym) -> Sym {
        simplify_pow(a.simplify(), b.simplify())
    }

    pub fn checked_pow(a: Sym, b: Sym) -> Result<Sym, MathError> {
        validate_runtime_sym(&a)?;
        validate_runtime_sym(&b)?;
        let a = a.simplify();
        let b = b.simplify();
        if let (Sym::Exact(base), Sym::Exact(exponent)) = (&a, &b) {
            if exponent.denom().is_one() {
                return checked_exact_pow(base, exponent.numer()).map(Sym::Exact);
            }
            if let Some(degree) = exponent.denom().to_u32() {
                if let Some(root) = exact_nth_root(base, degree) {
                    return checked_exact_pow(&root, exponent.numer()).map(Sym::Exact);
                }
            }
        }
        if a.is_zero() && b.is_negative() {
            return Err(MathError::DomainError {
                msg: "zero cannot be raised to a negative power".into(),
            });
        }
        let result = simplify_pow(a, b);
        validate_runtime_sym(&result)?;
        Ok(result)
    }

    pub fn neg(a: Sym) -> Sym {
        Sym::Mul(vec![Sym::int(-1), a]).simplify()
    }

    pub fn func(name: &str, a: Sym) -> Sym {
        simplify_fun(name, a.simplify()).unwrap_or_else(|_| Sym::Fun(name.to_string(), Box::new(a)))
    }

    pub fn checked_func(name: &str, a: Sym) -> Result<Sym, String> {
        simplify_fun(name, a.simplify())
    }

    pub fn exact_value(&self) -> Option<&BigRational> {
        match self {
            Sym::Exact(value) => Some(value),
            _ => None,
        }
    }

    fn scalar(&self) -> Option<Scalar> {
        Scalar::from_sym(self)
    }

    fn is_zero(&self) -> bool {
        self.scalar().is_some_and(|value| value.is_zero())
    }

    fn is_negative(&self) -> bool {
        match self {
            Sym::Exact(value) => value.is_negative(),
            Sym::Approx(value) => *value < 0.0,
            _ => false,
        }
    }

    // ---- simplification ---------------------------------------------------

    pub fn simplify(&self) -> Sym {
        match self {
            Sym::Exact(_) | Sym::Approx(_) | Sym::Var(_) => self.clone(),
            Sym::Fun(name, a) => {
                let a = a.simplify();
                simplify_fun(name, a.clone())
                    .unwrap_or_else(|_| Sym::Fun(name.clone(), Box::new(a)))
            }
            Sym::Pow(base, exponent) => simplify_pow(base.simplify(), exponent.simplify()),
            Sym::Add(terms) => simplify_add(terms),
            Sym::Mul(factors) => simplify_mul(factors),
        }
    }

    // ---- calculus ---------------------------------------------------------

    /// Symbolic derivative w.r.t. `var`. Work and recursion are bounded; an
    /// unsupported function is an error rather than an unsound zero derivative.
    pub fn diff(&self, var: &str) -> Result<Sym, String> {
        let mut work = 0;
        Ok(diff(self, var, 0, &mut work)?.simplify())
    }

    // ---- algebra ----------------------------------------------------------

    /// Distribute products over sums within the documented expression budget.
    pub fn expand(&self) -> Result<Sym, String> {
        let mut work = 0;
        Ok(expand(self, 0, &mut work)?.simplify())
    }

    /// Substitute `var := value`.
    pub fn subst(&self, var: &str, value: &Sym) -> Sym {
        substitute_raw(self, var, value).simplify()
    }

    /// Checked substitution for public equation evaluation. Unlike `subst`,
    /// domain and resource failures are never retained as formal expressions.
    pub fn checked_subst(&self, var: &str, value: &Sym) -> Result<Sym, String> {
        validate_runtime_sym(value).map_err(|error| error.to_string())?;
        let result = substitute_raw(self, var, value);
        simplify_checked(&result)
    }

    /// Numeric evaluation given variable bindings. This is the explicit
    /// exact-to-f64 boundary used by numeric equation consumers.
    pub fn eval(&self, env: &BTreeMap<String, f64>) -> Option<f64> {
        match self {
            Sym::Exact(value) => Some(rational_to_f64(value)),
            Sym::Approx(value) => Some(*value),
            Sym::Var(name) => env.get(name).copied(),
            Sym::Add(terms) => terms.iter().map(|term| term.eval(env)).sum(),
            Sym::Mul(factors) => factors.iter().map(|factor| factor.eval(env)).product(),
            Sym::Pow(base, exponent) => Some(base.eval(env)?.powf(exponent.eval(env)?)),
            Sym::Fun(name, a) => eval_fun(name, a.eval(env)?),
        }
    }

    /// Exact coefficients `[c0, c1, ...]` for a bounded polynomial in `var`.
    pub fn exact_poly_coeffs(&self, var: &str) -> Result<Vec<BigRational>, String> {
        let expanded = self.expand()?;
        let mut coefficients = vec![BigRational::zero()];
        collect_poly(&expanded, var, &mut coefficients)?;
        while coefficients.len() > 1 && coefficients.last().is_some_and(Zero::is_zero) {
            coefficients.pop();
        }
        Ok(coefficients)
    }

    /// Solve `self = 0` over the reals for a bounded exact linear/quadratic.
    /// Irrational quadratic roots remain exact `sqrt` expressions.
    pub fn solve(&self, var: &str) -> Result<Vec<Sym>, String> {
        let coefficients = self.exact_poly_coeffs(var)?;
        match coefficients.len() {
            0 | 1 => {
                if coefficients.first().is_none_or(Zero::is_zero) {
                    Err("identically zero: infinitely many solutions".into())
                } else {
                    Ok(Vec::new())
                }
            }
            2 => Ok(vec![Sym::Exact(
                -coefficients[0].clone() / coefficients[1].clone(),
            )]),
            3 => solve_quadratic(&coefficients),
            _ => Err("only exact linear and quadratic solving is supported (§5.31)".into()),
        }
    }

    /// Factor a bounded exact univariate quadratic over the rationals. A
    /// quadratic without rational roots is returned in canonical expanded form.
    pub fn factor(&self, var: &str) -> Result<Sym, String> {
        let coefficients = self.exact_poly_coeffs(var)?;
        if coefficients.len() != 3 {
            return Ok(self.simplify());
        }
        let (a, b, c) = (&coefficients[2], &coefficients[1], &coefficients[0]);
        let discriminant = b * b - BigRational::from_integer(BigInt::from(4)) * a * c;
        let Some(root_discriminant) = exact_sqrt(&discriminant) else {
            return self.expand();
        };
        let denominator = BigRational::from_integer(BigInt::from(2)) * a;
        let root_a = (-b + &root_discriminant) / &denominator;
        let root_b = (-b - root_discriminant) / denominator;
        let mut factors = vec![
            Sym::sub(Sym::var(var), Sym::Exact(root_a)),
            Sym::sub(Sym::var(var), Sym::Exact(root_b)),
        ];
        if !a.is_one() {
            factors.push(Sym::Exact(a.clone()));
        }
        Ok(Sym::Mul(factors).simplify())
    }

    /// Render to a deterministic human-readable string.
    pub fn render(&self) -> String {
        render(self, 0)
    }
}

fn substitute_raw(expression: &Sym, var: &str, value: &Sym) -> Sym {
    match expression {
        Sym::Var(name) if name == var => value.clone(),
        Sym::Exact(_) | Sym::Approx(_) | Sym::Var(_) => expression.clone(),
        Sym::Add(terms) => Sym::Add(
            terms
                .iter()
                .map(|term| substitute_raw(term, var, value))
                .collect(),
        ),
        Sym::Mul(factors) => Sym::Mul(
            factors
                .iter()
                .map(|factor| substitute_raw(factor, var, value))
                .collect(),
        ),
        Sym::Pow(base, exponent) => Sym::Pow(
            Box::new(substitute_raw(base, var, value)),
            Box::new(substitute_raw(exponent, var, value)),
        ),
        Sym::Fun(name, argument) => {
            Sym::Fun(name.clone(), Box::new(substitute_raw(argument, var, value)))
        }
    }
}

fn simplify_checked(expression: &Sym) -> Result<Sym, String> {
    let result = match expression {
        Sym::Exact(value) => {
            validate_exact(value, "symbolic substitution").map_err(|error| error.to_string())?;
            expression.clone()
        }
        Sym::Approx(value) if value.is_finite() => expression.clone(),
        Sym::Approx(value) => {
            return Err(format!(
                "symbolic substitution rejects non-finite approximate value {value}"
            ));
        }
        Sym::Var(_) => expression.clone(),
        Sym::Fun(name, argument) => simplify_fun(name, simplify_checked(argument)?)?,
        Sym::Pow(base, exponent) => {
            simplify_pow(simplify_checked(base)?, simplify_checked(exponent)?)
        }
        Sym::Add(terms) => simplify_add(
            &terms
                .iter()
                .map(simplify_checked)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Sym::Mul(factors) => simplify_mul(
            &factors
                .iter()
                .map(simplify_checked)
                .collect::<Result<Vec<_>, _>>()?,
        ),
    };
    validate_runtime_sym(&result).map_err(|error| error.to_string())?;
    Ok(result)
}

// ---- differentiation -----------------------------------------------------

fn diff(value: &Sym, var: &str, depth: usize, work: &mut usize) -> Result<Sym, String> {
    charge(work, 1, MAX_DIFF_WORK, "differentiation")?;
    if depth > MAX_DEPTH {
        return Err("symbolic differentiation recursion bound exceeded".into());
    }
    let result = match value {
        Sym::Exact(_) | Sym::Approx(_) => Sym::int(0),
        Sym::Var(name) => Sym::int(i64::from(name == var)),
        Sym::Add(terms) => Sym::Add(
            terms
                .iter()
                .map(|term| diff(term, var, depth + 1, work))
                .collect::<Result<_, _>>()?,
        ),
        Sym::Mul(factors) => {
            charge(
                work,
                factors.len().saturating_mul(factors.len()),
                MAX_DIFF_WORK,
                "differentiation",
            )?;
            let mut terms = Vec::with_capacity(factors.len());
            for (index, factor) in factors.iter().enumerate() {
                let mut product = Vec::with_capacity(factors.len());
                product.push(diff(factor, var, depth + 1, work)?);
                product.extend(
                    factors
                        .iter()
                        .enumerate()
                        .filter(|(other, _)| *other != index)
                        .map(|(_, value)| value.clone()),
                );
                terms.push(Sym::Mul(product));
            }
            Sym::Add(terms)
        }
        Sym::Pow(base, exponent) => {
            if let Some(exponent_value) = exponent.scalar() {
                Sym::Mul(vec![
                    exponent_value.clone().into_sym(),
                    Sym::Pow(
                        base.clone(),
                        Box::new(
                            exponent_value
                                .add(Scalar::Exact(-BigRational::one()))
                                .into_sym(),
                        ),
                    ),
                    diff(base, var, depth + 1, work)?,
                ])
            } else if let Some(base_value) = base.scalar() {
                let logarithm = Sym::checked_func("ln", base_value.into_sym())?;
                Sym::Mul(vec![
                    Sym::Pow(base.clone(), exponent.clone()),
                    logarithm,
                    diff(exponent, var, depth + 1, work)?,
                ])
            } else {
                Sym::Mul(vec![
                    Sym::Pow(base.clone(), exponent.clone()),
                    Sym::Add(vec![
                        Sym::Mul(vec![
                            diff(exponent, var, depth + 1, work)?,
                            Sym::Fun("ln".into(), base.clone()),
                        ]),
                        Sym::Mul(vec![
                            (**exponent).clone(),
                            diff(base, var, depth + 1, work)?,
                            Sym::Pow(base.clone(), Box::new(Sym::int(-1))),
                        ]),
                    ]),
                ])
            }
        }
        Sym::Fun(name, a) => {
            let outer = match name.as_str() {
                "sin" => Sym::Fun("cos".into(), a.clone()),
                "cos" => Sym::Mul(vec![Sym::int(-1), Sym::Fun("sin".into(), a.clone())]),
                "tan" => Sym::Pow(
                    Box::new(Sym::Fun("cos".into(), a.clone())),
                    Box::new(Sym::int(-2)),
                ),
                "asin" => Sym::Pow(
                    Box::new(Sym::sub(Sym::int(1), Sym::pow((**a).clone(), Sym::int(2)))),
                    Box::new(Sym::ratio(-1, 2)?),
                ),
                "acos" => Sym::neg(Sym::Pow(
                    Box::new(Sym::sub(Sym::int(1), Sym::pow((**a).clone(), Sym::int(2)))),
                    Box::new(Sym::ratio(-1, 2)?),
                )),
                "atan" => Sym::Pow(
                    Box::new(Sym::add(Sym::int(1), Sym::pow((**a).clone(), Sym::int(2)))),
                    Box::new(Sym::int(-1)),
                ),
                "sinh" => Sym::Fun("cosh".into(), a.clone()),
                "cosh" => Sym::Fun("sinh".into(), a.clone()),
                "tanh" => Sym::Pow(
                    Box::new(Sym::Fun("cosh".into(), a.clone())),
                    Box::new(Sym::int(-2)),
                ),
                "asinh" => Sym::Pow(
                    Box::new(Sym::add(Sym::int(1), Sym::pow((**a).clone(), Sym::int(2)))),
                    Box::new(Sym::ratio(-1, 2)?),
                ),
                "acosh" => Sym::Mul(vec![
                    Sym::Pow(
                        Box::new(Sym::sub((**a).clone(), Sym::int(1))),
                        Box::new(Sym::ratio(-1, 2)?),
                    ),
                    Sym::Pow(
                        Box::new(Sym::add((**a).clone(), Sym::int(1))),
                        Box::new(Sym::ratio(-1, 2)?),
                    ),
                ]),
                "atanh" => Sym::Pow(
                    Box::new(Sym::sub(Sym::int(1), Sym::pow((**a).clone(), Sym::int(2)))),
                    Box::new(Sym::int(-1)),
                ),
                "exp" => Sym::Fun("exp".into(), a.clone()),
                "exp2" => Sym::Mul(vec![
                    Sym::Fun("ln".into(), Box::new(Sym::int(2))),
                    Sym::Fun("exp2".into(), a.clone()),
                ]),
                "expm1" => Sym::Fun("exp".into(), a.clone()),
                "ln" => Sym::Pow(a.clone(), Box::new(Sym::int(-1))),
                "log2" => Sym::Pow(
                    Box::new(Sym::Mul(vec![
                        (**a).clone(),
                        Sym::Fun("ln".into(), Box::new(Sym::int(2))),
                    ])),
                    Box::new(Sym::int(-1)),
                ),
                "log10" => Sym::Pow(
                    Box::new(Sym::Mul(vec![
                        (**a).clone(),
                        Sym::Fun("ln".into(), Box::new(Sym::int(10))),
                    ])),
                    Box::new(Sym::int(-1)),
                ),
                "log1p" => Sym::Pow(
                    Box::new(Sym::add(Sym::int(1), (**a).clone())),
                    Box::new(Sym::int(-1)),
                ),
                "sqrt" => Sym::Mul(vec![
                    Sym::ratio(1, 2)?,
                    Sym::Pow(a.clone(), Box::new(Sym::ratio(-1, 2)?)),
                ]),
                "cbrt" => Sym::Mul(vec![
                    Sym::ratio(1, 3)?,
                    Sym::Pow(
                        Box::new(Sym::Fun("cbrt".into(), a.clone())),
                        Box::new(Sym::int(-2)),
                    ),
                ]),
                "recip" => Sym::neg(Sym::Pow(a.clone(), Box::new(Sym::int(-2)))),
                _ => return Err(format!("unsupported symbolic derivative for `{name}`")),
            };
            Sym::Mul(vec![outer, diff(a, var, depth + 1, work)?])
        }
    };
    Ok(result)
}

// ---- simplification helpers ---------------------------------------------

fn simplify_fun(name: &str, argument: Sym) -> Result<Sym, String> {
    let name = canonical_fun(name);
    match argument {
        Sym::Approx(value) => {
            let result = eval_fun(name, value)
                .ok_or_else(|| format!("unsupported elementary function `{name}`"))?;
            if !result.is_finite() {
                return Err(format!(
                    "{name} is outside the finite real domain at {value}"
                ));
            }
            Ok(Sym::Approx(result))
        }
        Sym::Exact(value) => simplify_exact_fun(name, value),
        other => Ok(Sym::Fun(name.to_string(), Box::new(other))),
    }
}

fn simplify_exact_fun(name: &str, value: BigRational) -> Result<Sym, String> {
    let one = BigRational::one();
    let minus_one = -one.clone();
    match name {
        "floor" => Ok(Sym::Exact(value.floor())),
        "ceil" => Ok(Sym::Exact(value.ceil())),
        "trunc" => Ok(Sym::Exact(value.trunc())),
        "round" => Ok(Sym::Exact(round_half_even_exact(&value))),
        "fract" => Ok(Sym::Exact(value.fract())),
        "sqrt" if value.is_negative() => Err("sqrt is undefined for negative real values".into()),
        "ln" | "log2" | "log10" if value <= BigRational::zero() => {
            Err(format!("{name} is undefined for non-positive real values"))
        }
        "log1p" if value <= minus_one => Err("log1p is undefined for values at or below -1".into()),
        "asin" | "acos" if value < minus_one || value > one => {
            Err(format!("{name} is undefined outside [-1, 1]"))
        }
        "acosh" if value < one => Err("acosh is undefined below 1".into()),
        "atanh" if value <= minus_one || value >= one => {
            Err("atanh is undefined outside (-1, 1)".into())
        }
        "recip" if value.is_zero() => Err("recip is undefined at zero".into()),
        "gamma" | "lgamma" if value.denom().is_one() && value <= BigRational::zero() => {
            Err(format!("{name} has a pole at non-positive integers"))
        }
        "sqrt" => Ok(exact_sqrt(&value).map_or_else(
            || Sym::Fun(name.into(), Box::new(Sym::Exact(value.clone()))),
            Sym::Exact,
        )),
        "abs" => Ok(Sym::Exact(value.abs())),
        "sign" => Ok(Sym::Exact(value.signum())),
        "recip" => Ok(Sym::Exact(value.recip())),
        "sin" | "tan" | "asin" | "atan" | "sinh" | "tanh" | "asinh" | "atanh" | "expm1"
        | "log1p" | "cbrt" | "degrees" | "radians" | "erf"
            if value.is_zero() =>
        {
            Ok(Sym::int(0))
        }
        "cos" | "cosh" | "exp" | "exp2" | "erfc" if value.is_zero() => Ok(Sym::int(1)),
        "acosh" if value.is_one() => Ok(Sym::int(0)),
        "ln" | "log2" | "log10" if value.is_one() => Ok(Sym::int(0)),
        "gamma" if value.is_one() => Ok(Sym::int(1)),
        "lgamma" if value.is_one() => Ok(Sym::int(0)),
        "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "sinh" | "cosh" | "tanh" | "asinh"
        | "acosh" | "atanh" | "exp" | "exp2" | "expm1" | "ln" | "log2" | "log10" | "log1p"
        | "cbrt" | "degrees" | "radians" | "erf" | "erfc" | "gamma" | "lgamma" => {
            Ok(Sym::Fun(name.into(), Box::new(Sym::Exact(value))))
        }
        _ => Err(format!("unsupported elementary function `{name}`")),
    }
}

fn simplify_pow(base: Sym, exponent: Sym) -> Sym {
    if let Some(exponent_value) = exponent.scalar() {
        if exponent_value.is_zero() && !potentially_undefined(&base) {
            return Sym::int(1);
        }
        if exponent_value.is_one() {
            return base;
        }
    }
    if let (Some(base_value), Some(exponent_value)) = (base.scalar(), exponent.scalar()) {
        if let Some(value) = scalar_pow(&base_value, &exponent_value) {
            return value.into_sym();
        }
    }
    Sym::Pow(Box::new(base), Box::new(exponent))
}

fn scalar_pow(base: &Scalar, exponent: &Scalar) -> Option<Scalar> {
    match (base, exponent) {
        (Scalar::Exact(base), Scalar::Exact(exponent)) => {
            if exponent.denom().is_one() {
                return checked_exact_pow(base, exponent.numer())
                    .ok()
                    .map(Scalar::Exact);
            }
            let degree = exponent.denom().to_u32()?;
            let root = exact_nth_root(base, degree)?;
            checked_exact_pow(&root, exponent.numer())
                .ok()
                .map(Scalar::Exact)
        }
        _ => {
            let result = base.as_f64().powf(exponent.as_f64());
            result.is_finite().then_some(Scalar::Approx(result))
        }
    }
}

#[derive(Clone, Copy)]
enum ExactBinary {
    Add,
    Sub,
    Mul,
    Div,
}

impl ExactBinary {
    fn name(self) -> &'static str {
        match self {
            Self::Add => "addition",
            Self::Sub => "subtraction",
            Self::Mul => "multiplication",
            Self::Div => "division",
        }
    }
}

fn checked_binary(left: Sym, right: Sym, operation: ExactBinary) -> Result<Sym, MathError> {
    validate_runtime_sym(&left)?;
    validate_runtime_sym(&right)?;
    if let (Some(left_scalar), Some(right_scalar)) =
        (Scalar::from_sym(&left), Scalar::from_sym(&right))
    {
        return checked_scalar_binary(left_scalar, right_scalar, operation);
    }
    let result = match operation {
        ExactBinary::Add => Sym::add(left, right),
        ExactBinary::Sub => Sym::sub(left, right),
        ExactBinary::Mul => Sym::mul(left, right),
        ExactBinary::Div => Sym::div(left, right).map_err(|msg| MathError::DomainError { msg })?,
    };
    validate_runtime_sym(&result)?;
    Ok(result)
}

fn checked_scalar_binary(
    left: Scalar,
    right: Scalar,
    operation: ExactBinary,
) -> Result<Sym, MathError> {
    if let (Scalar::Exact(left), Scalar::Exact(right)) = (&left, &right) {
        let result = match operation {
            ExactBinary::Add => checked_exact_add(left, right, operation.name())?,
            ExactBinary::Sub => checked_exact_add(left, &-right, operation.name())?,
            ExactBinary::Mul => checked_exact_mul(left, right, operation.name())?,
            ExactBinary::Div => checked_exact_div(left, right, operation.name())?,
        };
        return Ok(Sym::Exact(result));
    }
    let left = checked_approx_operand(&left, operation.name())?;
    let right = checked_approx_operand(&right, operation.name())?;
    if matches!(operation, ExactBinary::Div) && right == 0.0 {
        return Err(MathError::DomainError {
            msg: "symbolic division by zero".into(),
        });
    }
    let result = match operation {
        ExactBinary::Add => left + right,
        ExactBinary::Sub => left - right,
        ExactBinary::Mul => left * right,
        ExactBinary::Div => left / right,
    };
    if !result.is_finite() {
        return Err(MathError::DomainError {
            msg: format!(
                "symbolic {} produced a non-finite approximate result",
                operation.name()
            ),
        });
    }
    Ok(Sym::Approx(result))
}

fn checked_approx_operand(value: &Scalar, operation: &str) -> Result<f64, MathError> {
    let value = value.as_f64();
    if value.is_finite() {
        Ok(value)
    } else {
        Err(MathError::DomainError {
            msg: format!("symbolic {operation} rejects non-finite approximate operands"),
        })
    }
}

pub(crate) fn checked_exact_add(
    left: &BigRational,
    right: &BigRational,
    operation: &str,
) -> Result<BigRational, MathError> {
    validate_exact(left, operation)?;
    validate_exact(right, operation)?;
    if left.is_zero() {
        return Ok(right.clone());
    }
    if right.is_zero() {
        return Ok(left.clone());
    }
    if left == &-right {
        return Ok(BigRational::zero());
    }
    let denominator_gcd = bigint_gcd(left.denom(), right.denom());
    let left_denominator = left.denom() / &denominator_gcd;
    let right_denominator = right.denom() / &denominator_gcd;
    let left_numerator =
        checked_component_mul(left.numer(), &right_denominator, "numerator", operation)?;
    let right_numerator =
        checked_component_mul(right.numer(), &left_denominator, "numerator", operation)?;
    let numerator = checked_component_add(&left_numerator, &right_numerator, operation)?;
    let reduction = bigint_gcd(&numerator, &denominator_gcd);
    let numerator = numerator / &reduction;
    let reduced_right_denominator = right.denom() / reduction;
    let denominator = checked_component_mul(
        &left_denominator,
        &reduced_right_denominator,
        "denominator",
        operation,
    )?;
    checked_exact_result(BigRational::new_raw(numerator, denominator), operation)
}

pub(crate) fn checked_exact_mul(
    left: &BigRational,
    right: &BigRational,
    operation: &str,
) -> Result<BigRational, MathError> {
    validate_exact(left, operation)?;
    validate_exact(right, operation)?;
    if left.is_zero() || right.is_zero() {
        return Ok(BigRational::zero());
    }
    let left_reduction = bigint_gcd(left.numer(), right.denom());
    let right_reduction = bigint_gcd(right.numer(), left.denom());
    let left_numerator = left.numer() / &left_reduction;
    let right_denominator = right.denom() / left_reduction;
    let right_numerator = right.numer() / &right_reduction;
    let left_denominator = left.denom() / right_reduction;
    let numerator =
        checked_component_mul(&left_numerator, &right_numerator, "numerator", operation)?;
    let denominator = checked_component_mul(
        &left_denominator,
        &right_denominator,
        "denominator",
        operation,
    )?;
    checked_exact_result(BigRational::new(numerator, denominator), operation)
}

pub(crate) fn checked_exact_div(
    left: &BigRational,
    right: &BigRational,
    operation: &str,
) -> Result<BigRational, MathError> {
    validate_exact(left, operation)?;
    validate_exact(right, operation)?;
    if right.is_zero() {
        return Err(MathError::DomainError {
            msg: "symbolic division by zero".into(),
        });
    }
    if left.is_zero() {
        return Ok(BigRational::zero());
    }
    let numerator_reduction = bigint_gcd(left.numer(), right.numer());
    let denominator_reduction = bigint_gcd(right.denom(), left.denom());
    let left_numerator = left.numer() / &numerator_reduction;
    let right_denominator = right.denom() / &denominator_reduction;
    let right_numerator = right.numer() / numerator_reduction;
    let left_denominator = left.denom() / denominator_reduction;
    let numerator =
        checked_component_mul(&left_numerator, &right_denominator, "numerator", operation)?;
    let denominator = checked_component_mul(
        &left_denominator,
        &right_numerator,
        "denominator",
        operation,
    )?;
    checked_exact_result(BigRational::new(numerator, denominator), operation)
}

fn checked_component_add(
    left: &BigInt,
    right: &BigInt,
    operation: &str,
) -> Result<BigInt, MathError> {
    let result = left + right;
    if result.bits() > MAX_EXACT_SCALAR_BITS {
        return Err(exact_component_limit(operation, "numerator", result.bits()));
    }
    Ok(result)
}

fn bigint_gcd(left: &BigInt, right: &BigInt) -> BigInt {
    let mut left = left.abs();
    let mut right = right.abs();
    while !right.is_zero() {
        let remainder = &left % &right;
        left = right;
        right = remainder;
    }
    left
}

fn checked_exact_result(result: BigRational, operation: &str) -> Result<BigRational, MathError> {
    validate_exact(&result, operation)?;
    Ok(result)
}

pub(crate) fn validate_exact(value: &BigRational, operation: &str) -> Result<(), MathError> {
    for (component, bits) in [
        ("numerator", value.numer().bits()),
        ("denominator", value.denom().bits()),
    ] {
        if bits > MAX_EXACT_SCALAR_BITS {
            return Err(exact_component_limit(operation, component, bits));
        }
    }
    Ok(())
}

pub(crate) fn validate_runtime_sym(value: &Sym) -> Result<(), MathError> {
    match value {
        Sym::Exact(value) => validate_exact(value, "operation"),
        Sym::Approx(value) if !value.is_finite() => Err(MathError::DomainError {
            msg: "symbolic arithmetic rejects non-finite approximate operands".into(),
        }),
        Sym::Approx(_) | Sym::Var(_) => Ok(()),
        Sym::Add(values) | Sym::Mul(values) => values.iter().try_for_each(validate_runtime_sym),
        Sym::Pow(base, exponent) => {
            validate_runtime_sym(base)?;
            validate_runtime_sym(exponent)
        }
        Sym::Fun(_, argument) => validate_runtime_sym(argument),
    }
}

/// Exact rational power under the shared runtime resource policy: any
/// exponent whose magnitude fits `u32` is admitted when every component's
/// provable minimum result width stays within the 16,384-bit ceiling. This
/// mirrors `sema-runtime`'s `checked_rational_pow` so ordinary code and
/// equations share one exact-power contract.
pub(crate) fn checked_exact_pow(
    base: &BigRational,
    exponent: &BigInt,
) -> Result<BigRational, MathError> {
    if exponent.is_zero() {
        return Ok(BigRational::one());
    }
    if base.is_zero() {
        return if exponent.is_negative() {
            Err(MathError::DomainError {
                msg: "zero cannot be raised to a negative power".into(),
            })
        } else {
            Ok(BigRational::zero())
        };
    }
    if base.is_one() {
        return Ok(BigRational::one());
    }
    if base == &BigRational::from_integer(BigInt::from(-1)) {
        return Ok(if (exponent & BigInt::one()).is_zero() {
            BigRational::one()
        } else {
            -BigRational::one()
        });
    }
    let power = exponent.abs().to_u32().ok_or_else(|| MathError::ResourceLimit {
        msg: format!(
            "exact power exponent does not fit u32, exceeding the {MAX_EXACT_SCALAR_BITS}-bit resource limit"
        ),
    })?;
    let component_pow = |component: &BigInt, name: &str| -> Result<BigInt, MathError> {
        if component.is_zero() || component.abs().is_one() {
            return Ok(component.pow(power));
        }
        let minimum_bits = component
            .bits()
            .saturating_sub(1)
            .saturating_mul(u64::from(power))
            .saturating_add(1);
        if minimum_bits > MAX_EXACT_SCALAR_BITS {
            return Err(exact_component_limit("power", name, minimum_bits));
        }
        Ok(component.pow(power))
    };
    let numerator = component_pow(base.numer(), "numerator")?;
    let denominator = component_pow(base.denom(), "denominator")?;
    Ok(if exponent.is_negative() {
        BigRational::new(denominator, numerator)
    } else {
        BigRational::new(numerator, denominator)
    })
}

fn checked_component_mul(
    left: &BigInt,
    right: &BigInt,
    component: &str,
    operation: &str,
) -> Result<BigInt, MathError> {
    if left.is_zero() || right.is_zero() {
        return Ok(BigInt::zero());
    }
    let minimum_bits = left.bits().saturating_add(right.bits()).saturating_sub(1);
    if minimum_bits > MAX_EXACT_SCALAR_BITS {
        return Err(exact_component_limit(operation, component, minimum_bits));
    }
    let result = left * right;
    if result.bits() > MAX_EXACT_SCALAR_BITS {
        return Err(exact_component_limit(operation, component, result.bits()));
    }
    Ok(result)
}

fn exact_component_limit(operation: &str, component: &str, bits: u64) -> MathError {
    MathError::ResourceLimit {
        msg: format!(
            "exact {operation} {component} requires at least {bits} bits, exceeding the {MAX_EXACT_SCALAR_BITS}-bit resource limit"
        ),
    }
}

fn simplify_add(terms: &[Sym]) -> Sym {
    let mut flat = Vec::new();
    let mut constant = Scalar::Exact(BigRational::zero());
    let mut worklist: Vec<Sym> = terms.iter().map(Sym::simplify).collect();
    while let Some(term) = worklist.pop() {
        match term {
            Sym::Exact(value) => constant = constant.add(Scalar::Exact(value)),
            Sym::Approx(value) => constant = constant.add(Scalar::Approx(value)),
            Sym::Add(inner) => worklist.extend(inner),
            other => flat.push(other),
        }
    }
    let mut groups: BTreeMap<String, (Scalar, Sym)> = BTreeMap::new();
    for term in flat {
        let (coefficient, rest) = split_coefficient(&term);
        let key = structural_key(&rest);
        groups
            .entry(key)
            .and_modify(|group| group.0 = group.0.clone().add(coefficient.clone()))
            .or_insert((coefficient, rest));
    }
    let mut output = Vec::new();
    for (_, (coefficient, rest)) in groups {
        if coefficient.is_zero() {
            continue;
        }
        if rest.scalar().is_some_and(|value| value.is_one()) {
            output.push(coefficient.into_sym());
        } else if coefficient.is_one() {
            output.push(rest);
        } else {
            output.push(Sym::Mul(vec![coefficient.into_sym(), rest]).simplify());
        }
    }
    if !constant.is_zero() {
        output.push(constant.into_sym());
    }
    finalize(output, Sym::int(0), Sym::Add)
}

fn simplify_mul(factors: &[Sym]) -> Sym {
    let mut constant = Scalar::Exact(BigRational::one());
    let mut worklist: Vec<Sym> = factors.iter().map(Sym::simplify).collect();
    let mut atoms = Vec::new();
    while let Some(factor) = worklist.pop() {
        match factor {
            Sym::Exact(value) => constant = constant.mul(Scalar::Exact(value)),
            Sym::Approx(value) => constant = constant.mul(Scalar::Approx(value)),
            Sym::Mul(inner) => worklist.extend(inner),
            other => atoms.push(other),
        }
    }
    if constant.is_zero() && !atoms.iter().any(potentially_undefined) {
        return constant.into_sym();
    }
    let mut bases: BTreeMap<String, (Sym, Sym)> = BTreeMap::new();
    let mut domain_sensitive = Vec::new();
    for atom in atoms {
        let (base, exponent) = match atom {
            Sym::Pow(base, exponent) => (*base, *exponent),
            other => (other, Sym::int(1)),
        };
        if exact_integer(&exponent).is_none_or(|value| value < 0) {
            domain_sensitive.push(Sym::Pow(Box::new(base), Box::new(exponent)));
            continue;
        }
        let key = structural_key(&base);
        bases
            .entry(key)
            .and_modify(|(_, current)| {
                *current = Sym::Add(vec![current.clone(), exponent.clone()]).simplify()
            })
            .or_insert((base, exponent));
    }
    let mut output = domain_sensitive;
    for (_, (base, exponent)) in bases {
        let power = simplify_pow(base, exponent);
        if !power.scalar().is_some_and(|value| value.is_one()) {
            output.push(power);
        }
    }
    if !constant.is_one() {
        output.push(constant.into_sym());
    }
    finalize(output, Sym::int(1), Sym::Mul)
}

fn finalize(mut output: Vec<Sym>, identity: Sym, constructor: fn(Vec<Sym>) -> Sym) -> Sym {
    let is_add = matches!(constructor(Vec::new()), Sym::Add(_));
    if is_add {
        output.sort_by(|a, b| {
            total_degree(b)
                .cmp(&total_degree(a))
                .then(a.render().cmp(&b.render()))
        });
    } else {
        output.sort_by(|a, b| {
            let left = usize::from(a.scalar().is_none());
            let right = usize::from(b.scalar().is_none());
            left.cmp(&right).then(a.render().cmp(&b.render()))
        });
    }
    match output.len() {
        0 => identity,
        1 => output.pop().expect("length checked"),
        _ => constructor(output),
    }
}

fn total_degree(value: &Sym) -> i64 {
    match value {
        Sym::Exact(_) | Sym::Approx(_) => 0,
        Sym::Var(_) | Sym::Fun(_, _) => 1,
        Sym::Pow(base, exponent) => exact_integer(exponent)
            .and_then(|power| power.checked_mul(total_degree(base)))
            .unwrap_or(1),
        Sym::Mul(factors) => factors.iter().fold(0_i64, |degree, factor| {
            degree.saturating_add(total_degree(factor))
        }),
        Sym::Add(terms) => terms.iter().map(total_degree).max().unwrap_or(0),
    }
}

/// True when discarding this factor can erase a real-domain singularity.
/// Total elementary functions may still collapse under multiplication by zero;
/// partial functions and negative/fractional powers must remain observable.
fn potentially_undefined(value: &Sym) -> bool {
    match value {
        Sym::Exact(_) | Sym::Approx(_) | Sym::Var(_) => false,
        Sym::Add(terms) => terms.iter().any(potentially_undefined),
        Sym::Mul(factors) => factors.iter().any(potentially_undefined),
        Sym::Pow(base, exponent) => {
            potentially_undefined(base) || exact_integer(exponent).is_none_or(|power| power < 0)
        }
        Sym::Fun(name, argument) => {
            potentially_undefined(argument)
                || !matches!(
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
                        | "sign"
                        | "degrees"
                        | "radians"
                        | "erf"
                        | "erfc"
                )
        }
    }
}

fn split_coefficient(value: &Sym) -> (Scalar, Sym) {
    match value {
        Sym::Exact(value) => (Scalar::Exact(value.clone()), Sym::int(1)),
        Sym::Approx(value) => (Scalar::Approx(*value), Sym::int(1)),
        Sym::Mul(factors) => {
            let mut coefficient = Scalar::Exact(BigRational::one());
            let mut rest = Vec::new();
            for factor in factors {
                if let Some(value) = factor.scalar() {
                    coefficient = coefficient.mul(value);
                } else {
                    rest.push(factor.clone());
                }
            }
            (coefficient, finalize(rest, Sym::int(1), Sym::Mul))
        }
        other => (Scalar::Exact(BigRational::one()), other.clone()),
    }
}

// ---- bounded expansion and exact polynomials ----------------------------

fn expand(value: &Sym, depth: usize, work: &mut usize) -> Result<Sym, String> {
    charge(work, 1, MAX_EXPAND_WORK, "expansion")?;
    if depth > MAX_DEPTH {
        return Err("symbolic expansion recursion bound exceeded".into());
    }
    match value {
        Sym::Add(terms) => Ok(Sym::Add(
            terms
                .iter()
                .map(|term| expand(term, depth + 1, work))
                .collect::<Result<_, _>>()?,
        )),
        Sym::Mul(factors) => {
            let mut product = vec![Sym::int(1)];
            for factor in factors {
                let expanded = expand(factor, depth + 1, work)?;
                let terms = match expanded {
                    Sym::Add(terms) => terms,
                    other => vec![other],
                };
                product = distribute(product, terms, work)?;
            }
            Ok(Sym::Add(product))
        }
        Sym::Pow(base, exponent) => {
            let base = expand(base, depth + 1, work)?;
            let exponent = expand(exponent, depth + 1, work)?;
            if let Sym::Pow(inner_base, inner_exponent) = &base {
                if let (Some(inner_power), Some(outer_power)) = (
                    exact_nonnegative_usize(inner_exponent),
                    exact_nonnegative_usize(&exponent),
                ) {
                    let combined = inner_power
                        .checked_mul(outer_power)
                        .ok_or_else(|| "symbolic expansion nested exponent overflow".to_string())?;
                    return Ok(Sym::Pow(
                        inner_base.clone(),
                        Box::new(Sym::bigint(BigInt::from(combined))),
                    ));
                }
            }
            if let (Sym::Add(terms), Some(power)) = (&base, exact_nonnegative_usize(&exponent)) {
                if power > MAX_EXPAND_POWER {
                    return Err(format!(
                        "symbolic expansion exponent {power} exceeds {MAX_EXPAND_POWER}"
                    ));
                }
                let mut product = vec![Sym::int(1)];
                for _ in 0..power {
                    product = distribute(product, terms.clone(), work)?;
                }
                return Ok(Sym::Add(product));
            }
            Ok(Sym::Pow(Box::new(base), Box::new(exponent)))
        }
        other => Ok(other.clone()),
    }
}

fn distribute(left: Vec<Sym>, right: Vec<Sym>, work: &mut usize) -> Result<Vec<Sym>, String> {
    let terms = left
        .len()
        .checked_mul(right.len())
        .ok_or_else(|| "symbolic expansion term count overflow".to_string())?;
    if terms > MAX_EXPAND_TERMS {
        return Err(format!(
            "symbolic expansion would create {terms} terms; limit is {MAX_EXPAND_TERMS}"
        ));
    }
    charge(work, terms, MAX_EXPAND_WORK, "expansion")?;
    let mut output = Vec::with_capacity(terms);
    for a in left {
        for b in &right {
            output.push(Sym::Mul(vec![a.clone(), b.clone()]));
        }
    }
    Ok(output)
}

fn collect_poly(value: &Sym, var: &str, coefficients: &mut Vec<BigRational>) -> Result<(), String> {
    if let Sym::Add(terms) = value {
        for term in terms {
            collect_poly(term, var, coefficients)?;
        }
        return Ok(());
    }
    let (degree, coefficient) = monomial(value, var)?;
    if degree > MAX_POLY_DEGREE {
        return Err(format!(
            "polynomial degree {degree} exceeds exact CAS limit {MAX_POLY_DEGREE}"
        ));
    }
    if coefficients.len() <= degree {
        coefficients.resize(degree + 1, BigRational::zero());
    }
    coefficients[degree] += coefficient;
    Ok(())
}

fn monomial(value: &Sym, var: &str) -> Result<(usize, BigRational), String> {
    match value {
        Sym::Exact(value) => Ok((0, value.clone())),
        Sym::Approx(_) => Err("exact polynomial operation rejects approximate coefficients".into()),
        Sym::Var(name) if name == var => Ok((1, BigRational::one())),
        Sym::Var(name) => Err(format!("`{name}` is not the target variable `{var}`")),
        Sym::Pow(base, exponent) => {
            if matches!(&**base, Sym::Var(name) if name == var) {
                let degree = exact_nonnegative_usize(exponent).ok_or_else(|| {
                    "polynomial exponent must be a non-negative integer".to_string()
                })?;
                Ok((degree, BigRational::one()))
            } else {
                Err("non-monomial power in exact polynomial".into())
            }
        }
        Sym::Mul(factors) => {
            let mut degree = 0usize;
            let mut coefficient = BigRational::one();
            for factor in factors {
                let (factor_degree, factor_coefficient) = monomial(factor, var)?;
                degree = degree
                    .checked_add(factor_degree)
                    .ok_or_else(|| "polynomial degree overflow".to_string())?;
                coefficient *= factor_coefficient;
            }
            Ok((degree, coefficient))
        }
        _ => Err("expression is not an exact univariate polynomial".into()),
    }
}

fn solve_quadratic(coefficients: &[BigRational]) -> Result<Vec<Sym>, String> {
    let (a, b, c) = (&coefficients[2], &coefficients[1], &coefficients[0]);
    let discriminant = b * b - BigRational::from_integer(BigInt::from(4)) * a * c;
    if discriminant.is_negative() {
        return Err("no real roots (negative discriminant)".into());
    }
    let square_root = Sym::checked_func("sqrt", Sym::Exact(discriminant))?;
    let denominator = Sym::Exact(BigRational::from_integer(BigInt::from(2)) * a);
    let minus_b = Sym::Exact(-b.clone());
    let mut roots = vec![
        Sym::div(
            Sym::add(minus_b.clone(), square_root.clone()),
            denominator.clone(),
        )?,
        Sym::div(Sym::sub(minus_b, square_root), denominator)?,
    ];
    roots.sort_by_key(Sym::render);
    roots.dedup();
    Ok(roots)
}

fn exact_sqrt(value: &BigRational) -> Option<BigRational> {
    exact_nth_root(value, 2)
}

fn exact_nth_root(value: &BigRational, degree: u32) -> Option<BigRational> {
    if degree == 0 || value.is_negative() && degree % 2 == 0 {
        return None;
    }
    if degree == 1 {
        return Some(value.clone());
    }
    let numerator_abs = value.numer().abs();
    if degree > MAX_EXACT_SCALAR_BITS as u32
        && (!numerator_abs.is_zero() && !numerator_abs.is_one() || !value.denom().is_one())
    {
        return None;
    }
    let mut numerator = numerator_abs.nth_root(degree);
    if value.is_negative() {
        numerator = -numerator;
    }
    let denominator = value.denom().nth_root(degree);
    (&numerator.pow(degree) == value.numer() && &denominator.pow(degree) == value.denom())
        .then(|| BigRational::new(numerator, denominator))
}

pub(crate) fn exact_integer(value: &Sym) -> Option<i64> {
    match value {
        Sym::Exact(value) if value.denom().is_one() => value.numer().to_i64(),
        _ => None,
    }
}

fn exact_nonnegative_usize(value: &Sym) -> Option<usize> {
    exact_integer(value).and_then(|value| usize::try_from(value).ok())
}

fn charge(work: &mut usize, amount: usize, limit: usize, operation: &str) -> Result<(), String> {
    *work = work
        .checked_add(amount)
        .ok_or_else(|| format!("symbolic {operation} work counter overflow"))?;
    if *work > limit {
        return Err(format!(
            "symbolic {operation} work limit exceeded ({limit})"
        ));
    }
    Ok(())
}

pub(crate) fn rational_to_f64(value: &BigRational) -> f64 {
    value.to_f64().unwrap_or_else(|| {
        if value.is_negative() {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        }
    })
}

/// Exact nearest-integer rounding with ties to even, shared by numeric and
/// symbolic equation paths so substitution cannot change rounding semantics.
pub(crate) fn round_half_even_exact(value: &BigRational) -> BigRational {
    let floor = value.floor();
    let fraction = value - &floor;
    let half = BigRational::new(BigInt::one(), BigInt::from(2));
    let round_up =
        fraction > half || (fraction == half && !(floor.to_integer() % BigInt::from(2)).is_zero());
    if round_up {
        floor + BigRational::one()
    } else {
        floor
    }
}

fn eval_fun(name: &str, value: f64) -> Option<f64> {
    Some(match canonical_fun(name) {
        "sin" => value.sin(),
        "cos" => value.cos(),
        "tan" => value.tan(),
        "asin" => value.asin(),
        "acos" => value.acos(),
        "atan" => value.atan(),
        "sinh" => value.sinh(),
        "cosh" => value.cosh(),
        "tanh" => value.tanh(),
        "asinh" => value.asinh(),
        "acosh" => value.acosh(),
        "atanh" => value.atanh(),
        "exp" => value.exp(),
        "exp2" => value.exp2(),
        "expm1" => value.exp_m1(),
        "ln" => value.ln(),
        "log2" => value.log2(),
        "log10" => value.log10(),
        "log1p" => value.ln_1p(),
        "sqrt" => value.sqrt(),
        "cbrt" => value.cbrt(),
        "abs" => value.abs(),
        "sign" => value.signum(),
        "recip" => value.recip(),
        "degrees" => value.to_degrees(),
        "radians" => value.to_radians(),
        "erf" => libm::erf(value),
        "erfc" => libm::erfc(value),
        "gamma" => libm::tgamma(value),
        "lgamma" => libm::lgamma(value),
        "floor" => value.floor(),
        "ceil" => value.ceil(),
        "trunc" => value.trunc(),
        "round" => value.round_ties_even(),
        "fract" => value.fract(),
        _ => return None,
    })
}

fn canonical_fun(name: &str) -> &str {
    match name {
        "log" => "ln",
        "fabs" => "abs",
        "sgn" => "sign",
        "rad2deg" => "degrees",
        "deg2rad" => "radians",
        other => other,
    }
}

/// Unambiguous canonical key for algebraic grouping. Rendered source is not a
/// valid identity key because arbitrary symbol names may contain operators.
pub(crate) fn structural_key(value: &Sym) -> String {
    match value {
        Sym::Exact(value) => format!("E{}:{}", value.numer(), value.denom()),
        Sym::Approx(value) => format!("A{:016x}", value.to_bits()),
        Sym::Var(name) => format!("V{}:{name}", name.len()),
        Sym::Add(terms) => format!(
            "S{}:{}",
            terms.len(),
            terms
                .iter()
                .map(structural_key)
                .collect::<Vec<_>>()
                .join(";")
        ),
        Sym::Mul(factors) => format!(
            "M{}:{}",
            factors.len(),
            factors
                .iter()
                .map(structural_key)
                .collect::<Vec<_>>()
                .join(";")
        ),
        Sym::Pow(base, exponent) => {
            format!("P{}:{}", structural_key(base), structural_key(exponent))
        }
        Sym::Fun(name, argument) => {
            format!("F{}:{name}:{}", name.len(), structural_key(argument))
        }
    }
}

// ---- rendering -----------------------------------------------------------

fn render(value: &Sym, precedence: u8) -> String {
    match value {
        Sym::Exact(value) => render_exact(value, precedence),
        Sym::Approx(value) => format!("{value}"),
        Sym::Var(name) => name.clone(),
        Sym::Fun(name, a) => format!("{name}({})", render(a, 0)),
        Sym::Pow(base, exponent) => {
            let value = format!("{}^{}", render(base, 3), render(exponent, 3));
            parenthesize(value, precedence, 2)
        }
        Sym::Mul(factors) => {
            let parts: Vec<String> = factors.iter().map(|factor| render(factor, 2)).collect();
            parenthesize(parts.join("*"), precedence, 1)
        }
        Sym::Add(terms) => {
            let parts: Vec<String> = terms.iter().map(|term| render(term, 1)).collect();
            parenthesize(parts.join(" + "), precedence, 0)
        }
    }
}

fn render_exact(value: &BigRational, precedence: u8) -> String {
    let rendered = if value.denom().is_one() {
        value.numer().to_string()
    } else {
        format!("{}/{}", value.numer(), value.denom())
    };
    if precedence > 1 && (!value.denom().is_one() || value.is_negative()) {
        format!("({rendered})")
    } else {
        rendered
    }
}

fn parenthesize(value: String, outer: u8, inner: u8) -> String {
    if outer > inner {
        format!("({value})")
    } else {
        value
    }
}
