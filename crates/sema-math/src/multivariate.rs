//! Bounded exact multivariate polynomial algorithms.
//!
//! The public surface is deliberately finite: canonical normalization,
//! collection by one variable, multivariate resultants, Gröbner bases, and
//! normal forms over `QQ`. Every combinatorial lane has explicit variable,
//! degree, term, basis, pair, and work ceilings; unsupported transcendental or
//! approximate coefficients fail typed instead of falling back to strings.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, ToPrimitive, Zero};

use crate::symbolic::{checked_exact_add, checked_exact_mul, validate_exact};
use crate::Sym;

const MAX_VARIABLES: usize = 8;
const MAX_INPUT_POLYNOMIALS: usize = 16;
const MAX_DEGREE: usize = 64;
const MAX_TERMS: usize = 4_096;
const MAX_BASIS: usize = 32;
const MAX_PAIRS: usize = 2_048;
const MAX_REDUCTION_STEPS: usize = 32_768;
const MAX_RESULTANT_SIZE: usize = 12;
const MAX_RESULTANT_STATES: usize = 1 << MAX_RESULTANT_SIZE;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Monomial(Vec<u16>);

impl Monomial {
    fn zero(variables: usize) -> Self {
        Self(vec![0; variables])
    }

    fn degree(&self) -> usize {
        self.0.iter().map(|value| usize::from(*value)).sum()
    }

    fn checked_mul(&self, other: &Self) -> Result<Self, String> {
        let exponents = self
            .0
            .iter()
            .zip(&other.0)
            .map(|(left, right)| {
                left.checked_add(*right)
                    .ok_or_else(|| "multivariate exponent overflow".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let result = Self(exponents);
        if result.degree() > MAX_DEGREE {
            return Err(format!(
                "multivariate degree {} exceeds the {MAX_DEGREE} limit",
                result.degree()
            ));
        }
        Ok(result)
    }

    fn divides(&self, other: &Self) -> bool {
        self.0
            .iter()
            .zip(&other.0)
            .all(|(left, right)| left <= right)
    }

    fn quotient(other: &Self, divisor: &Self) -> Self {
        Self(
            other
                .0
                .iter()
                .zip(&divisor.0)
                .map(|(value, divided)| value - divided)
                .collect(),
        )
    }

    fn lcm(left: &Self, right: &Self) -> Self {
        Self(
            left.0
                .iter()
                .zip(&right.0)
                .map(|(a, b)| (*a).max(*b))
                .collect(),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Polynomial {
    variables: Vec<String>,
    terms: BTreeMap<Monomial, BigRational>,
}

impl Polynomial {
    fn zero(variables: &[String]) -> Self {
        Self {
            variables: variables.to_vec(),
            terms: BTreeMap::new(),
        }
    }

    fn one(variables: &[String]) -> Self {
        Self::constant(variables, BigRational::one())
    }

    fn constant(variables: &[String], value: BigRational) -> Self {
        let mut result = Self::zero(variables);
        if !value.is_zero() {
            result.terms.insert(Monomial::zero(variables.len()), value);
        }
        result
    }

    fn from_sym(value: &Sym, variables: &[String]) -> Result<Self, String> {
        if variables.len() > MAX_VARIABLES {
            return Err(format!(
                "multivariate variable count {} exceeds the {MAX_VARIABLES} limit",
                variables.len()
            ));
        }
        match value {
            Sym::Exact(value) => {
                validate_exact(value, "multivariate coefficient")
                    .map_err(|error| error.to_string())?;
                Ok(Self::constant(variables, value.clone()))
            }
            Sym::Approx(_) => Err(
                "multivariate exact polynomial algorithms reject approximate coefficients".into(),
            ),
            Sym::Var(name) => {
                let index = variables
                    .iter()
                    .position(|variable| variable == name)
                    .ok_or_else(|| {
                        format!(
                            "variable `{name}` is not declared in the multivariate variable order"
                        )
                    })?;
                let mut monomial = Monomial::zero(variables.len());
                monomial.0[index] = 1;
                let mut result = Self::zero(variables);
                result.terms.insert(monomial, BigRational::one());
                Ok(result)
            }
            Sym::Add(terms) => {
                let mut result = Self::zero(variables);
                for term in terms {
                    result = result.add(&Self::from_sym(term, variables)?)?;
                }
                Ok(result)
            }
            Sym::Mul(factors) => {
                let mut result = Self::one(variables);
                for factor in factors {
                    result = result.mul(&Self::from_sym(factor, variables)?)?;
                }
                Ok(result)
            }
            Sym::Pow(base, exponent) => {
                let exponent = exact_nonnegative_usize(exponent).ok_or_else(|| {
                    "multivariate polynomials require a nonnegative exact integer exponent"
                        .to_string()
                })?;
                if exponent > MAX_DEGREE {
                    return Err(format!(
                        "multivariate exponent {exponent} exceeds the {MAX_DEGREE} limit"
                    ));
                }
                Self::from_sym(base, variables)?.pow(exponent)
            }
            Sym::Fun(name, _) => Err(format!(
                "multivariate exact polynomials do not admit function `{name}`"
            )),
        }
    }

    fn add(&self, other: &Self) -> Result<Self, String> {
        self.ensure_same_ring(other)?;
        let mut result = self.clone();
        for (monomial, coefficient) in &other.terms {
            result.add_term(monomial.clone(), coefficient.clone())?;
        }
        result.check_size()?;
        Ok(result)
    }

    fn sub(&self, other: &Self) -> Result<Self, String> {
        self.ensure_same_ring(other)?;
        let mut result = self.clone();
        for (monomial, coefficient) in &other.terms {
            result.add_term(monomial.clone(), -coefficient.clone())?;
        }
        result.check_size()?;
        Ok(result)
    }

    fn mul(&self, other: &Self) -> Result<Self, String> {
        self.ensure_same_ring(other)?;
        let products = self
            .terms
            .len()
            .checked_mul(other.terms.len())
            .ok_or_else(|| "multivariate product work overflows usize".to_string())?;
        if products > MAX_TERMS * MAX_TERMS {
            return Err("multivariate product exceeds its aggregate work limit".into());
        }
        let mut result = Self::zero(&self.variables);
        for (left_monomial, left_coefficient) in &self.terms {
            for (right_monomial, right_coefficient) in &other.terms {
                let monomial = left_monomial.checked_mul(right_monomial)?;
                let coefficient = checked_exact_mul(
                    left_coefficient,
                    right_coefficient,
                    "multivariate coefficient product",
                )
                .map_err(|error| error.to_string())?;
                result.add_term(monomial, coefficient)?;
            }
        }
        result.check_size()?;
        Ok(result)
    }

    fn pow(&self, mut exponent: usize) -> Result<Self, String> {
        let mut base = self.clone();
        let mut result = Self::one(&self.variables);
        while exponent > 0 {
            if exponent & 1 == 1 {
                result = result.mul(&base)?;
            }
            exponent >>= 1;
            if exponent > 0 {
                base = base.mul(&base)?;
            }
        }
        Ok(result)
    }

    fn scale_shift(&self, coefficient: &BigRational, shift: &Monomial) -> Result<Self, String> {
        if coefficient.is_zero() || self.terms.is_empty() {
            return Ok(Self::zero(&self.variables));
        }
        let mut result = Self::zero(&self.variables);
        for (monomial, value) in &self.terms {
            let product = checked_exact_mul(value, coefficient, "multivariate reduction scale")
                .map_err(|error| error.to_string())?;
            result.add_term(monomial.checked_mul(shift)?, product)?;
        }
        result.check_size()?;
        Ok(result)
    }

    fn add_term(&mut self, monomial: Monomial, coefficient: BigRational) -> Result<(), String> {
        if coefficient.is_zero() {
            return Ok(());
        }
        validate_exact(&coefficient, "multivariate coefficient")
            .map_err(|error| error.to_string())?;
        let updated = if let Some(current) = self.terms.get(&monomial) {
            checked_exact_add(current, &coefficient, "multivariate coefficient sum")
                .map_err(|error| error.to_string())?
        } else {
            coefficient
        };
        if updated.is_zero() {
            self.terms.remove(&monomial);
        } else {
            self.terms.insert(monomial, updated);
        }
        if self.terms.len() > MAX_TERMS {
            return Err(format!(
                "multivariate term count {} exceeds the {MAX_TERMS} limit",
                self.terms.len()
            ));
        }
        Ok(())
    }

    fn check_size(&self) -> Result<(), String> {
        if self.terms.len() > MAX_TERMS {
            return Err(format!(
                "multivariate term count {} exceeds the {MAX_TERMS} limit",
                self.terms.len()
            ));
        }
        if let Some(degree) = self.terms.keys().map(Monomial::degree).max() {
            if degree > MAX_DEGREE {
                return Err(format!(
                    "multivariate degree {degree} exceeds the {MAX_DEGREE} limit"
                ));
            }
        }
        Ok(())
    }

    fn ensure_same_ring(&self, other: &Self) -> Result<(), String> {
        if self.variables != other.variables {
            return Err("multivariate polynomials use different variable orders".into());
        }
        Ok(())
    }

    fn leading(&self) -> Option<(&Monomial, &BigRational)> {
        self.terms.iter().next_back()
    }

    fn monic(mut self) -> Result<Self, String> {
        let Some((_, leading)) = self.leading() else {
            return Ok(self);
        };
        let leading = leading.clone();
        for coefficient in self.terms.values_mut() {
            *coefficient /= &leading;
            validate_exact(coefficient, "monic multivariate coefficient")
                .map_err(|error| error.to_string())?;
        }
        Ok(self)
    }

    fn coefficients_in(&self, variable: usize) -> Result<Vec<Self>, String> {
        let degree = self
            .terms
            .keys()
            .map(|monomial| usize::from(monomial.0[variable]))
            .max()
            .unwrap_or(0);
        let mut coefficients = (0..=degree)
            .map(|_| Self::zero(&self.variables))
            .collect::<Vec<_>>();
        for (monomial, value) in &self.terms {
            let exponent = usize::from(monomial.0[variable]);
            let mut coefficient_monomial = monomial.clone();
            coefficient_monomial.0[variable] = 0;
            coefficients[exponent].add_term(coefficient_monomial, value.clone())?;
        }
        Ok(coefficients)
    }

    fn to_sym(&self) -> Sym {
        if self.terms.is_empty() {
            return Sym::int(0);
        }
        let terms =
            self.terms
                .iter()
                .rev()
                .map(|(monomial, coefficient)| {
                    let mut factors = Vec::new();
                    if !coefficient.is_one() || monomial.degree() == 0 {
                        factors.push(Sym::Exact(coefficient.clone()));
                    }
                    for (variable, exponent) in self.variables.iter().zip(&monomial.0) {
                        match *exponent {
                            0 => {}
                            1 => factors.push(Sym::var(variable)),
                            power => factors
                                .push(Sym::pow(Sym::var(variable), Sym::int(i64::from(power)))),
                        }
                    }
                    match factors.len() {
                        0 => Sym::int(1),
                        1 => factors.pop().expect("one polynomial factor"),
                        _ => Sym::Mul(factors).simplify(),
                    }
                })
                .collect::<Vec<_>>();
        match terms.len() {
            0 => Sym::int(0),
            1 => terms.into_iter().next().expect("one polynomial term"),
            _ => Sym::Add(terms).simplify(),
        }
    }
}

fn exact_nonnegative_usize(value: &Sym) -> Option<usize> {
    let Sym::Exact(value) = value else {
        return None;
    };
    if !value.denom().is_one() || value.numer().sign() == num_bigint::Sign::Minus {
        return None;
    }
    value.numer().to_usize()
}

fn variables_in(value: &Sym, output: &mut BTreeSet<String>) {
    match value {
        Sym::Var(name) => {
            output.insert(name.clone());
        }
        Sym::Add(terms) | Sym::Mul(terms) => {
            for term in terms {
                variables_in(term, output);
            }
        }
        Sym::Pow(base, exponent) => {
            variables_in(base, output);
            variables_in(exponent, output);
        }
        Sym::Fun(_, argument) => variables_in(argument, output),
        Sym::Exact(_) | Sym::Approx(_) => {}
    }
}

fn inferred_variables(values: &[&Sym], first: Option<&str>) -> Result<Vec<String>, String> {
    let mut variables = BTreeSet::new();
    for value in values {
        variables_in(value, &mut variables);
    }
    let mut result = Vec::new();
    if let Some(first) = first {
        variables.remove(first);
        result.push(first.to_string());
    }
    result.extend(variables);
    if result.len() > MAX_VARIABLES {
        return Err(format!(
            "multivariate variable count {} exceeds the {MAX_VARIABLES} limit",
            result.len()
        ));
    }
    Ok(result)
}

fn reduce(mut value: Polynomial, basis: &[Polynomial]) -> Result<Polynomial, String> {
    let mut remainder = Polynomial::zero(&value.variables);
    let mut steps = 0usize;
    while let Some((leading_monomial, leading_coefficient)) = value.leading() {
        steps += 1;
        if steps > MAX_REDUCTION_STEPS {
            return Err(format!(
                "multivariate reduction exceeds the {MAX_REDUCTION_STEPS}-step limit"
            ));
        }
        let leading_monomial = leading_monomial.clone();
        let leading_coefficient = leading_coefficient.clone();
        let mut divided = false;
        for divisor in basis {
            let Some((divisor_monomial, divisor_coefficient)) = divisor.leading() else {
                continue;
            };
            if !divisor_monomial.divides(&leading_monomial) {
                continue;
            }
            let shift = Monomial::quotient(&leading_monomial, divisor_monomial);
            let scale = &leading_coefficient / divisor_coefficient;
            validate_exact(&scale, "multivariate reduction quotient")
                .map_err(|error| error.to_string())?;
            value = value.sub(&divisor.scale_shift(&scale, &shift)?)?;
            divided = true;
            break;
        }
        if !divided {
            value.terms.remove(&leading_monomial);
            remainder.add_term(leading_monomial, leading_coefficient)?;
        }
    }
    Ok(remainder)
}

fn s_polynomial(left: &Polynomial, right: &Polynomial) -> Result<Polynomial, String> {
    let (left_monomial, left_coefficient) = left
        .leading()
        .ok_or_else(|| "zero polynomial has no S-polynomial".to_string())?;
    let (right_monomial, right_coefficient) = right
        .leading()
        .ok_or_else(|| "zero polynomial has no S-polynomial".to_string())?;
    let lcm = Monomial::lcm(left_monomial, right_monomial);
    let left_shift = Monomial::quotient(&lcm, left_monomial);
    let right_shift = Monomial::quotient(&lcm, right_monomial);
    let left_scale = BigRational::one() / left_coefficient;
    let right_scale = BigRational::one() / right_coefficient;
    left.scale_shift(&left_scale, &left_shift)?
        .sub(&right.scale_shift(&right_scale, &right_shift)?)
}

/// Canonical exact multivariate polynomial normalization in sorted variable
/// order. Non-polynomial expressions fail rather than being partially rewritten.
pub fn normalize(value: &Sym) -> Result<Sym, String> {
    let variables = inferred_variables(&[value], None)?;
    Polynomial::from_sym(value, &variables).map(|polynomial| polynomial.to_sym())
}

/// Collect an expanded polynomial by powers of `variable`, preserving exact
/// symbolic polynomial coefficients in every other inferred variable.
pub fn collect(value: &Sym, variable: &str) -> Result<Sym, String> {
    let variables = inferred_variables(&[value], Some(variable))?;
    let polynomial = Polynomial::from_sym(value, &variables)?;
    let coefficients = polynomial.coefficients_in(0)?;
    let terms = coefficients
        .into_iter()
        .enumerate()
        .rev()
        .filter(|(_, coefficient)| !coefficient.terms.is_empty())
        .map(|(exponent, coefficient)| {
            let coefficient = coefficient.to_sym();
            match exponent {
                0 => coefficient,
                1 => Sym::mul(coefficient, Sym::var(variable)),
                exponent => Sym::mul(
                    coefficient,
                    Sym::pow(Sym::var(variable), Sym::int(exponent as i64)),
                ),
            }
        })
        .collect::<Vec<_>>();
    Ok(match <[Sym; 1]>::try_from(terms) {
        Ok([term]) => term,
        Err(terms) if terms.is_empty() => Sym::int(0),
        Err(terms) => Sym::Add(terms).simplify(),
    })
}

/// Exact multivariate resultant eliminating `variable`. Coefficients may be
/// polynomials in up to seven remaining variables. The Sylvester determinant is
/// evaluated over the polynomial ring with a bounded subset dynamic program.
pub fn resultant(left: &Sym, right: &Sym, variable: &str) -> Result<Sym, String> {
    let variables = inferred_variables(&[left, right], Some(variable))?;
    let left = Polynomial::from_sym(left, &variables)?;
    let right = Polynomial::from_sym(right, &variables)?;
    let left_coefficients = left.coefficients_in(0)?;
    let right_coefficients = right.coefficients_in(0)?;
    let left_degree = left_coefficients.len() - 1;
    let right_degree = right_coefficients.len() - 1;
    if left_degree == 0 {
        return left_coefficients[0]
            .pow(right_degree)
            .map(|result| result.to_sym());
    }
    if right_degree == 0 {
        return right_coefficients[0]
            .pow(left_degree)
            .map(|result| result.to_sym());
    }
    let size = left_degree + right_degree;
    if size > MAX_RESULTANT_SIZE {
        return Err(format!(
            "resultant Sylvester dimension {size} exceeds the {MAX_RESULTANT_SIZE} limit"
        ));
    }
    let mut matrix = vec![Polynomial::zero(&variables); size * size];
    for row in 0..right_degree {
        for index in 0..=left_degree {
            matrix[row * size + row + index] = left_coefficients[left_degree - index].clone();
        }
    }
    for offset in 0..left_degree {
        let row = right_degree + offset;
        for index in 0..=right_degree {
            matrix[row * size + offset + index] = right_coefficients[right_degree - index].clone();
        }
    }
    let states = 1usize << size;
    if states > MAX_RESULTANT_STATES {
        return Err("resultant subset state limit exceeded".into());
    }
    let mut determinant = vec![Polynomial::zero(&variables); states];
    determinant[0] = Polynomial::one(&variables);
    for mask in 0..states {
        let row = mask.count_ones() as usize;
        if row == size || determinant[mask].terms.is_empty() {
            continue;
        }
        for column in 0..size {
            if mask & (1 << column) != 0 {
                continue;
            }
            let entry = &matrix[row * size + column];
            if entry.terms.is_empty() {
                continue;
            }
            let inversions = (mask >> (column + 1)).count_ones();
            let mut term = determinant[mask].mul(entry)?;
            if inversions & 1 == 1 {
                term = term.scale_shift(
                    &BigRational::from_integer(BigInt::from(-1)),
                    &Monomial::zero(variables.len()),
                )?;
            }
            let next = mask | (1 << column);
            determinant[next] = determinant[next].add(&term)?;
        }
    }
    Ok(determinant[states - 1].to_sym())
}

/// Reduced Gröbner basis over `QQ` using lexicographic variable order and a
/// bounded Buchberger loop.
pub fn groebner(expressions: &[Sym], variables: &[String]) -> Result<Vec<Sym>, String> {
    if expressions.is_empty() || expressions.len() > MAX_INPUT_POLYNOMIALS {
        return Err(format!(
            "groebner requires 1..={MAX_INPUT_POLYNOMIALS} input polynomials"
        ));
    }
    if variables.is_empty() || variables.len() > MAX_VARIABLES {
        return Err(format!(
            "groebner requires 1..={MAX_VARIABLES} ordered variables"
        ));
    }
    if variables.iter().collect::<BTreeSet<_>>().len() != variables.len() {
        return Err("groebner variable order contains duplicates".into());
    }
    let mut basis = Vec::new();
    for expression in expressions {
        let polynomial = Polynomial::from_sym(expression, variables)?;
        let reduced = reduce(polynomial, &basis)?;
        if !reduced.terms.is_empty() {
            basis.push(reduced.monic()?);
        }
    }
    if basis.is_empty() {
        return Ok(vec![Sym::int(0)]);
    }
    let mut pairs = VecDeque::new();
    for left in 0..basis.len() {
        for right in left + 1..basis.len() {
            pairs.push_back((left, right));
        }
    }
    let mut processed = 0usize;
    while let Some((left, right)) = pairs.pop_front() {
        processed += 1;
        if processed > MAX_PAIRS {
            return Err(format!("groebner pair count exceeds the {MAX_PAIRS} limit"));
        }
        let remainder = reduce(s_polynomial(&basis[left], &basis[right])?, &basis)?;
        if remainder.terms.is_empty() {
            continue;
        }
        if basis.len() == MAX_BASIS {
            return Err(format!("groebner basis exceeds the {MAX_BASIS} limit"));
        }
        let new_index = basis.len();
        basis.push(remainder.monic()?);
        for previous in 0..new_index {
            pairs.push_back((previous, new_index));
        }
    }
    let mut minimal = Vec::new();
    for index in 0..basis.len() {
        let (leading, _) = basis[index]
            .leading()
            .ok_or_else(|| "groebner basis holds a zero polynomial".to_string())?;
        if basis.iter().enumerate().any(|(other_index, other)| {
            other_index != index
                && other.leading().is_some_and(|(other_leading, _)| {
                    other_leading.divides(leading)
                        && (other_leading != leading || other_index < index)
                })
        }) {
            continue;
        }
        minimal.push(basis[index].clone());
    }
    let mut reduced_basis = Vec::with_capacity(minimal.len());
    for index in 0..minimal.len() {
        let others = minimal
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, polynomial)| polynomial.clone())
            .collect::<Vec<_>>();
        let reduced = reduce(minimal[index].clone(), &others)?;
        if !reduced.terms.is_empty() {
            reduced_basis.push(reduced.monic()?);
        }
    }
    // Every reduced polynomial is nonzero, so each has a leading monomial.
    reduced_basis.sort_by(|left, right| {
        let right_leading = right.leading().map(|(monomial, _)| monomial);
        right_leading.cmp(&left.leading().map(|(monomial, _)| monomial))
    });
    reduced_basis.dedup();
    Ok(reduced_basis
        .into_iter()
        .map(|polynomial| polynomial.to_sym())
        .collect())
}

/// Remainder of one exact polynomial modulo a supplied ordered basis.
pub fn normal_form(expression: &Sym, basis: &[Sym], variables: &[String]) -> Result<Sym, String> {
    if basis.len() > MAX_BASIS {
        return Err(format!("normal-form basis exceeds the {MAX_BASIS} limit"));
    }
    let expression = Polynomial::from_sym(expression, variables)?;
    let basis = basis
        .iter()
        .map(|value| Polynomial::from_sym(value, variables))
        .collect::<Result<Vec<_>, _>>()?;
    reduce(expression, &basis).map(|remainder| remainder.to_sym())
}
