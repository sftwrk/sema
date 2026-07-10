//! Exact bounded polynomial proof data and normalization over `ZZ`.

use std::collections::{BTreeMap, BTreeSet};

use sema_core::math_ast::{MathBin, MathExpr, MathKind, MathUnary};

pub(crate) type Monomial = Vec<(String, u16)>;
pub(crate) type Polynomial = BTreeMap<Monomial, i128>;

const MAX_SAFE_LITERAL: f64 = 9_007_199_254_740_991.0;
const MAX_DEGREE: u16 = 32;
const MAX_NODES: usize = 10_000;
const MAX_TERMS: usize = 4_096;
const MAX_VARIABLES: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolynomialTerm {
    pub coefficient: i128,
    pub powers: Vec<(String, u16)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolynomialCertificate {
    pub version: u8,
    pub domain: String,
    pub lhs: Vec<PolynomialTerm>,
    pub rhs: Vec<PolynomialTerm>,
}

impl PolynomialCertificate {
    pub fn render(&self) -> String {
        format!(
            "{}:{}:{}={}",
            self.domain,
            self.version,
            render_terms(&self.lhs),
            render_terms(&self.rhs)
        )
    }

    pub fn proof_ref(&self) -> String {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in self.render().bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("sema:proof:polynomial-identity:v1:{hash:016x}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProofResult {
    Proved {
        proof_ref: String,
        certificate: PolynomialCertificate,
    },
    Disproved {
        counterexample: Vec<(String, i64)>,
    },
    Unknown {
        reason: String,
    },
}

pub(crate) fn normalize(expression: &MathExpr) -> Result<Polynomial, String> {
    let mut budget = Budget::default();
    normalize_inner(expression, &mut budget)
}

pub(crate) fn terms(polynomial: &Polynomial) -> Vec<PolynomialTerm> {
    polynomial
        .iter()
        .map(|(powers, coefficient)| PolynomialTerm {
            coefficient: *coefficient,
            powers: powers.clone(),
        })
        .collect()
}

#[derive(Default)]
struct Budget {
    nodes: usize,
    variables: BTreeSet<String>,
}

fn normalize_inner(expression: &MathExpr, budget: &mut Budget) -> Result<Polynomial, String> {
    budget.nodes += 1;
    if budget.nodes > MAX_NODES {
        return Err(format!(
            "polynomial proof exceeds {MAX_NODES} expression nodes"
        ));
    }
    match &expression.kind {
        MathKind::Int(value) => constant(i128::from(*value)),
        MathKind::Num(value) => constant(exact_integer(*value)?),
        MathKind::Str(variable) => {
            budget.variables.insert(variable.clone());
            if budget.variables.len() > MAX_VARIABLES {
                return Err(format!(
                    "polynomial proof supports at most {MAX_VARIABLES} variables"
                ));
            }
            Ok(BTreeMap::from([(vec![(variable.clone(), 1)], 1)]))
        }
        MathKind::Unary {
            op: MathUnary::Neg,
            expr,
        } => multiply(constant(-1)?, normalize_inner(expr, budget)?),
        MathKind::Binary { op, left, right } => match op {
            MathBin::Add => add(
                normalize_inner(left, budget)?,
                normalize_inner(right, budget)?,
            ),
            MathBin::Sub => add(
                normalize_inner(left, budget)?,
                multiply(constant(-1)?, normalize_inner(right, budget)?)?,
            ),
            MathBin::Mul => multiply(
                normalize_inner(left, budget)?,
                normalize_inner(right, budget)?,
            ),
            MathBin::Pow => {
                let exponent = match &right.kind {
                    MathKind::Int(exponent) => i128::from(*exponent),
                    MathKind::Num(exponent) => exact_integer(*exponent)?,
                    _ => {
                        return Err(
                            "polynomial proof requires a constant non-negative exponent".into()
                        )
                    }
                };
                let exponent = u16::try_from(exponent)
                    .ok()
                    .filter(|exponent| *exponent <= MAX_DEGREE)
                    .ok_or_else(|| format!("polynomial exponent must be in 0..={MAX_DEGREE}"))?;
                power(normalize_inner(left, budget)?, exponent)
            }
            _ => Err(format!(
                "operator {op:?} is outside exact polynomial proofs"
            )),
        },
        MathKind::Call { func, args }
            if matches!(&func.kind, MathKind::Name(name) if name == "sym")
                && matches!(
                    args.as_slice(),
                    [MathExpr {
                        kind: MathKind::Str(_),
                        ..
                    }]
                ) =>
        {
            normalize_inner(&args[0], budget)
        }
        other => Err(format!(
            "construct {other:?} is outside exact polynomial proofs"
        )),
    }
}

fn exact_integer(value: f64) -> Result<i128, String> {
    if !value.is_finite() || value.fract() != 0.0 || value.abs() > MAX_SAFE_LITERAL {
        return Err(format!("coefficient {value} is not an exact safe integer"));
    }
    Ok(value as i128)
}

fn constant(value: i128) -> Result<Polynomial, String> {
    Ok(if value == 0 {
        Polynomial::new()
    } else {
        BTreeMap::from([(Vec::new(), value)])
    })
}

fn add(mut left: Polynomial, right: Polynomial) -> Result<Polynomial, String> {
    for (monomial, coefficient) in right {
        let value = left
            .get(&monomial)
            .copied()
            .unwrap_or(0)
            .checked_add(coefficient)
            .ok_or("polynomial coefficient addition overflow")?;
        if value == 0 {
            left.remove(&monomial);
        } else {
            left.insert(monomial, value);
        }
    }
    bounded(left)
}

fn multiply(left: Polynomial, right: Polynomial) -> Result<Polynomial, String> {
    if left.is_empty() || right.is_empty() {
        return Ok(Polynomial::new());
    }
    let mut result = Polynomial::new();
    for (left_monomial, left_coefficient) in left {
        for (right_monomial, right_coefficient) in &right {
            let monomial = multiply_monomials(&left_monomial, right_monomial)?;
            let coefficient = left_coefficient
                .checked_mul(*right_coefficient)
                .ok_or("polynomial coefficient multiplication overflow")?;
            let value = result
                .get(&monomial)
                .copied()
                .unwrap_or(0_i128)
                .checked_add(coefficient)
                .ok_or("polynomial coefficient addition overflow")?;
            if value == 0 {
                result.remove(&monomial);
            } else {
                result.insert(monomial, value);
            }
        }
        if result.len() > MAX_TERMS {
            return Err(format!(
                "polynomial proof exceeds {MAX_TERMS} canonical terms"
            ));
        }
    }
    bounded(result)
}

fn multiply_monomials(left: &Monomial, right: &Monomial) -> Result<Monomial, String> {
    let mut powers = BTreeMap::new();
    for (variable, exponent) in left.iter().chain(right) {
        let value = powers
            .get(variable)
            .copied()
            .unwrap_or(0_u16)
            .checked_add(*exponent)
            .ok_or("polynomial exponent overflow")?;
        powers.insert(variable.clone(), value);
    }
    let mut degree = 0_u16;
    for exponent in powers.values() {
        degree = degree
            .checked_add(*exponent)
            .ok_or("polynomial degree overflow")?;
        if degree > MAX_DEGREE {
            return Err(format!("polynomial degree exceeds {MAX_DEGREE}"));
        }
    }
    Ok(powers.into_iter().collect())
}

fn power(mut base: Polynomial, mut exponent: u16) -> Result<Polynomial, String> {
    let mut result = constant(1)?;
    while exponent > 0 {
        if exponent & 1 == 1 {
            result = multiply(result, base.clone())?;
        }
        exponent >>= 1;
        if exponent > 0 {
            base = multiply(base.clone(), base)?;
        }
    }
    Ok(result)
}

fn bounded(polynomial: Polynomial) -> Result<Polynomial, String> {
    if polynomial.len() > MAX_TERMS {
        Err(format!(
            "polynomial proof exceeds {MAX_TERMS} canonical terms"
        ))
    } else {
        Ok(polynomial)
    }
}

fn render_terms(terms: &[PolynomialTerm]) -> String {
    if terms.is_empty() {
        return "0".into();
    }
    terms
        .iter()
        .map(|term| {
            let powers = term
                .powers
                .iter()
                .map(|(variable, exponent)| format!("{variable}^{exponent}"))
                .collect::<Vec<_>>()
                .join("*");
            if powers.is_empty() {
                term.coefficient.to_string()
            } else {
                format!("{}*{powers}", term.coefficient)
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}
