//! Exact bounded polynomial proof data and normalization over `ZZ`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use num_bigint::BigInt;
use num_traits::ToPrimitive;
use sema_core::math_ast::{MathBin, MathExpr, MathKind, MathUnary};
use sha2::{Digest, Sha256};

pub(crate) type Monomial = Vec<(String, u16)>;
pub(crate) type Polynomial = BTreeMap<Monomial, i128>;

const MAX_DEGREE: u16 = 32;
const MAX_NODES: usize = 10_000;
const MAX_TERMS: usize = 4_096;
const MAX_VARIABLES: usize = 8;
pub const MAX_BEZOUT_INPUT_BITS: u64 = 4_096;
pub const MAX_BEZOUT_STEPS: usize = 10_000;
const BEZOUT_PROOF_ID_DOMAIN: &[u8] = b"sema.proof.bezout.certificate.v1\0";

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

fn digest_bigint(digest: &mut Sha256, label: &[u8], value: &BigInt) {
    digest_field(digest, label, &value.to_signed_bytes_be());
}

fn digest_field(digest: &mut Sha256, label: &[u8], value: &[u8]) {
    digest.update((label.len() as u64).to_be_bytes());
    digest.update(label);
    digest.update((value.len() as u64).to_be_bytes());
    digest.update(value);
}

/// Replayable exact `ZZ` certificate for Bézout's identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BezoutCertificate {
    pub version: u8,
    pub domain: String,
    pub left: BigInt,
    pub right: BigInt,
    pub gcd: BigInt,
    pub left_coefficient: BigInt,
    pub right_coefficient: BigInt,
}

impl BezoutCertificate {
    pub fn render(&self) -> String {
        format!(
            "{}:{}:{}*{}+{}*{}={}",
            self.domain,
            self.version,
            self.left,
            self.left_coefficient,
            self.right,
            self.right_coefficient,
            self.gcd
        )
    }

    pub fn proof_ref(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(BEZOUT_PROOF_ID_DOMAIN);
        digest_field(&mut digest, b"version", &[self.version]);
        digest_field(&mut digest, b"domain", self.domain.as_bytes());
        digest_bigint(&mut digest, b"left", &self.left);
        digest_bigint(&mut digest, b"right", &self.right);
        digest_bigint(&mut digest, b"gcd", &self.gcd);
        digest_bigint(&mut digest, b"left_coefficient", &self.left_coefficient);
        digest_bigint(&mut digest, b"right_coefficient", &self.right_coefficient);
        let mut hex = String::with_capacity(64);
        for byte in digest.finalize() {
            write!(&mut hex, "{byte:02x}").expect("writing SHA-256 hex to String cannot fail");
        }
        format!("sema:proof:bezout:v1:sha256:{hex}")
    }

    /// Previous stable FNV identifier retained only for migration. It is not
    /// a cryptographic proof identity and is never used for verification.
    pub fn legacy_proof_ref(&self) -> String {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in self.render().bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("sema:proof:bezout:v1:{hash:016x}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProofResult {
    Proved {
        proof_ref: String,
        certificate: PolynomialCertificate,
    },
    ProvedBezout {
        proof_ref: String,
        certificate: BezoutCertificate,
    },
    Disproved {
        counterexample: Vec<(String, i64)>,
    },
    Unknown {
        reason: String,
    },
}

pub(crate) fn validate_bezout_input(value: &BigInt) -> Result<(), String> {
    if value.bits() > MAX_BEZOUT_INPUT_BITS {
        Err(format!(
            "Bézout proof input exceeds the {MAX_BEZOUT_INPUT_BITS}-bit exact bound"
        ))
    } else {
        Ok(())
    }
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
        MathKind::BigInt(_) | MathKind::Decimal(_) => {
            constant(exact_literal_i128(&expression.kind)?)
        }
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
                let exponent = exact_literal_i128(&right.kind).map_err(|_| {
                    "polynomial proof requires a constant non-negative exponent".to_string()
                })?;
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

/// Exact `i128` value of an integer-valued literal (`Int`, canonical `BigInt`
/// text, or an integral `Decimal`/scientific literal). Values outside `i128`
/// or non-integral decimals are typed errors — never rounded.
fn exact_literal_i128(kind: &MathKind) -> Result<i128, String> {
    match kind {
        MathKind::Int(value) => Ok(i128::from(*value)),
        MathKind::BigInt(text) => crate::value::exact_integer_literal(text)
            .map_err(|error| error.to_string())?
            .to_i128()
            .ok_or_else(|| format!("integer literal {text} exceeds the exact i128 proof domain")),
        MathKind::Decimal(text) => {
            let value =
                crate::value::exact_decimal_literal(text).map_err(|error| error.to_string())?;
            if !value.is_integer() {
                return Err(format!(
                    "decimal literal '{text}' is not an exact integer coefficient"
                ));
            }
            value.to_integer().to_i128().ok_or_else(|| {
                format!("decimal literal '{text}' exceeds the exact i128 proof domain")
            })
        }
        _ => Err("expected an exact integer literal".into()),
    }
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
