//! Bounded scientific scalar domains missing from the machine-number fast path.
//! Algebraic reals carry an exact integer polynomial plus a Sturm-certified
//! isolating interval; real balls reuse the outward-rounded interval kernel;
//! quantities store SI-base values with a checked seven-axis dimension vector.

use std::cmp::Ordering;
use std::fmt;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

use crate::{checked_next_up, Interval64, IntervalError};

pub const MAX_ALGEBRAIC_DEGREE: usize = 32;
pub const MAX_ALGEBRAIC_COEFFICIENT_BITS: u64 = 16_384;
pub const MAX_ALGEBRAIC_REFINEMENT_STEPS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlgebraicReal {
    /// Integer coefficients in ascending order: c[0] + c[1]x + ... + c[n]x^n.
    coefficients: Vec<BigInt>,
    lower: BigRational,
    upper: BigRational,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RealBall64 {
    enclosure: Interval64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quantity64 {
    value_si: f64,
    dimensions: [i16; 7],
}

/// Seven SI base dimensions in the stored order: length, mass, time, electric
/// current, temperature, amount of substance, and luminous intensity.
pub const SI_BASE_UNITS: &[(&str, [i16; 7])] = &[
    ("m", [1, 0, 0, 0, 0, 0, 0]),
    ("kg", [0, 1, 0, 0, 0, 0, 0]),
    ("s", [0, 0, 1, 0, 0, 0, 0]),
    ("A", [0, 0, 0, 1, 0, 0, 0]),
    ("K", [0, 0, 0, 0, 1, 0, 0]),
    ("mol", [0, 0, 0, 0, 0, 1, 0]),
    ("cd", [0, 0, 0, 0, 0, 0, 1]),
];

/// Curated coherent SI derived units accepted by the bounded quantity domain.
pub const SI_DERIVED_UNITS: &[(&str, [i16; 7])] = &[
    ("rad", [0, 0, 0, 0, 0, 0, 0]),
    ("Hz", [0, 0, -1, 0, 0, 0, 0]),
    ("N", [1, 1, -2, 0, 0, 0, 0]),
    ("Pa", [-1, 1, -2, 0, 0, 0, 0]),
    ("J", [2, 1, -2, 0, 0, 0, 0]),
    ("W", [2, 1, -3, 0, 0, 0, 0]),
    ("C", [0, 0, 1, 1, 0, 0, 0]),
    ("V", [2, 1, -3, -1, 0, 0, 0]),
    ("ohm", [2, 1, -3, -2, 0, 0, 0]),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScientificDomainError {
    Domain(String),
    IncompatibleUnits { left: [i16; 7], right: [i16; 7] },
    NonFinite(String),
    Resource(String),
    UnknownUnit(String),
}

impl fmt::Display for ScientificDomainError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Domain(message) => write!(formatter, "DomainError: {message}"),
            Self::IncompatibleUnits { left, right } => {
                write!(
                    formatter,
                    "UnitError: incompatible dimensions {left:?} and {right:?}"
                )
            }
            Self::NonFinite(message) => write!(formatter, "NonFinite: {message}"),
            Self::Resource(message) => write!(formatter, "ResourceLimit: {message}"),
            Self::UnknownUnit(unit) => write!(formatter, "UnitError: unknown unit `{unit}`"),
        }
    }
}

impl AlgebraicReal {
    pub fn new(
        mut coefficients: Vec<BigInt>,
        lower: BigRational,
        upper: BigRational,
    ) -> Result<Self, ScientificDomainError> {
        trim_integer_polynomial(&mut coefficients);
        if coefficients.len() < 2 {
            return Err(ScientificDomainError::Domain(
                "algebraic polynomial must have positive degree".into(),
            ));
        }
        if coefficients.len() - 1 > MAX_ALGEBRAIC_DEGREE {
            return Err(ScientificDomainError::Resource(format!(
                "algebraic degree exceeds {MAX_ALGEBRAIC_DEGREE}"
            )));
        }
        if coefficients
            .iter()
            .any(|coefficient| coefficient.bits() > MAX_ALGEBRAIC_COEFFICIENT_BITS)
        {
            return Err(ScientificDomainError::Resource(format!(
                "algebraic coefficient exceeds {MAX_ALGEBRAIC_COEFFICIENT_BITS} bits"
            )));
        }
        if lower >= upper {
            return Err(ScientificDomainError::Domain(
                "algebraic isolating interval must be ordered and non-empty".into(),
            ));
        }
        let polynomial = rational_polynomial(&coefficients);
        let lower_value = eval_polynomial(&polynomial, &lower);
        let upper_value = eval_polynomial(&polynomial, &upper);
        if lower_value.is_zero() || upper_value.is_zero() {
            return Err(ScientificDomainError::Domain(
                "algebraic isolating interval endpoints must not be roots".into(),
            ));
        }
        if lower_value.signum() == upper_value.signum() {
            return Err(ScientificDomainError::Domain(
                "algebraic interval endpoints must bracket a real root".into(),
            ));
        }
        if sturm_root_count(&polynomial, &lower, &upper) != 1 {
            return Err(ScientificDomainError::Domain(
                "algebraic interval must isolate exactly one distinct real root".into(),
            ));
        }
        normalize_polynomial_sign(&mut coefficients);
        Ok(Self {
            coefficients,
            lower,
            upper,
        })
    }

    pub fn coefficients(&self) -> &[BigInt] {
        &self.coefficients
    }

    pub fn lower(&self) -> &BigRational {
        &self.lower
    }

    pub fn upper(&self) -> &BigRational {
        &self.upper
    }

    pub fn degree(&self) -> usize {
        self.coefficients.len() - 1
    }

    pub fn approximate(&self) -> Result<f64, ScientificDomainError> {
        let midpoint = (&self.lower + &self.upper) / BigInt::from(2);
        midpoint.to_f64().ok_or_else(|| {
            ScientificDomainError::Resource("algebraic approximation exceeds f64 range".into())
        })
    }

    pub fn refined(&self, steps: usize) -> Result<Self, ScientificDomainError> {
        if steps > MAX_ALGEBRAIC_REFINEMENT_STEPS {
            return Err(ScientificDomainError::Resource(format!(
                "algebraic refinement exceeds {MAX_ALGEBRAIC_REFINEMENT_STEPS} steps"
            )));
        }
        let polynomial = rational_polynomial(&self.coefficients);
        let mut lower = self.lower.clone();
        let mut upper = self.upper.clone();
        let mut lower_sign = eval_polynomial(&polynomial, &lower).signum();
        for _ in 0..steps {
            let midpoint = (&lower + &upper) / BigInt::from(2);
            let value = eval_polynomial(&polynomial, &midpoint);
            if value.is_zero() {
                let epsilon = (&upper - &lower) / BigInt::from(4);
                lower = &midpoint - &epsilon;
                upper = &midpoint + epsilon;
                break;
            }
            if value.signum() == lower_sign {
                lower = midpoint;
                lower_sign = value.signum();
            } else {
                upper = midpoint;
            }
        }
        Self::new(self.coefficients.clone(), lower, upper)
    }

    pub fn compare_rational(&self, value: &BigRational) -> Ordering {
        if value <= &self.lower {
            return Ordering::Greater;
        }
        if value >= &self.upper {
            return Ordering::Less;
        }
        let polynomial = rational_polynomial(&self.coefficients);
        let at_value = eval_polynomial(&polynomial, value);
        if at_value.is_zero() {
            return Ordering::Equal;
        }
        let lower_sign = eval_polynomial(&polynomial, &self.lower).signum();
        if at_value.signum() == lower_sign {
            Ordering::Greater
        } else {
            Ordering::Less
        }
    }

    pub fn negated(&self) -> Result<Self, ScientificDomainError> {
        let mut coefficients = self.coefficients.clone();
        for (degree, coefficient) in coefficients.iter_mut().enumerate() {
            if degree % 2 == 1 {
                *coefficient = -coefficient.clone();
            }
        }
        Self::new(coefficients, -self.upper.clone(), -self.lower.clone())
    }

    /// Exact affine image `scale * self + offset`. The transformed minimal
    /// polynomial need not remain minimal, but it remains exact and the
    /// transformed interval is Sturm-validated before construction.
    pub fn affine(
        &self,
        scale: &BigRational,
        offset: &BigRational,
    ) -> Result<Self, ScientificDomainError> {
        if scale.is_zero() {
            return Err(ScientificDomainError::Domain(
                "algebraic affine scale must be non-zero".into(),
            ));
        }
        let mut transformed = vec![BigRational::zero(); self.coefficients.len()];
        for (degree, coefficient) in self.coefficients.iter().enumerate() {
            let denominator = rational_power(scale, degree);
            for target_degree in 0..=degree {
                let term = BigRational::from_integer(coefficient * binomial(degree, target_degree))
                    * rational_power(&(-offset.clone()), degree - target_degree)
                    / &denominator;
                transformed[target_degree] += term;
            }
        }
        let coefficients = integer_polynomial(transformed)?;
        let first = scale * &self.lower + offset;
        let second = scale * &self.upper + offset;
        let (lower, upper) = if first < second {
            (first, second)
        } else {
            (second, first)
        };
        Self::new(coefficients, lower, upper)
    }

    pub fn translated(&self, offset: &BigRational) -> Result<Self, ScientificDomainError> {
        self.affine(&BigRational::one(), offset)
    }

    pub fn scaled(&self, scale: &BigRational) -> Result<Self, ScientificDomainError> {
        self.affine(scale, &BigRational::zero())
    }
}

impl RealBall64 {
    pub fn new(midpoint: f64, radius: f64) -> Result<Self, ScientificDomainError> {
        if !midpoint.is_finite() || !radius.is_finite() {
            return Err(ScientificDomainError::NonFinite(
                "real-ball midpoint and radius must be finite".into(),
            ));
        }
        if radius < 0.0 {
            return Err(ScientificDomainError::Domain(
                "real-ball radius must be non-negative".into(),
            ));
        }
        let lower = midpoint - radius;
        let upper = midpoint + radius;
        if !lower.is_finite() || !upper.is_finite() {
            return Err(ScientificDomainError::NonFinite(
                "real-ball enclosure exceeds the finite f64 range".into(),
            ));
        }
        Self::from_interval(
            Interval64::new(lower.next_down(), upper.next_up()).map_err(map_interval)?,
        )
    }

    pub fn from_interval(enclosure: Interval64) -> Result<Self, ScientificDomainError> {
        Ok(Self { enclosure })
    }

    pub fn lower(self) -> f64 {
        self.enclosure.lower()
    }

    pub fn upper(self) -> f64 {
        self.enclosure.upper()
    }

    pub fn midpoint(self) -> f64 {
        self.enclosure.midpoint()
    }

    pub fn radius(self) -> Result<f64, ScientificDomainError> {
        let radius = self.enclosure.width().map_err(map_interval)? / 2.0;
        checked_next_up(radius).map_err(map_interval)
    }

    pub fn contains(self, value: f64) -> bool {
        self.enclosure.contains(value)
    }

    pub fn checked_add(self, other: Self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(
            self.enclosure
                .checked_add(other.enclosure)
                .map_err(map_interval)?,
        )
    }

    pub fn checked_sub(self, other: Self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(
            self.enclosure
                .checked_sub(other.enclosure)
                .map_err(map_interval)?,
        )
    }

    pub fn checked_mul(self, other: Self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(
            self.enclosure
                .checked_mul(other.enclosure)
                .map_err(map_interval)?,
        )
    }

    pub fn checked_div(self, other: Self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(
            self.enclosure
                .checked_div(other.enclosure)
                .map_err(map_interval)?,
        )
    }

    pub fn checked_sqrt(self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(self.enclosure.checked_sqrt().map_err(map_interval)?)
    }

    pub fn checked_exp(self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(self.enclosure.checked_exp().map_err(map_interval)?)
    }

    pub fn checked_log(self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(self.enclosure.checked_log().map_err(map_interval)?)
    }

    pub fn negated(self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(Interval64::new(-self.upper(), -self.lower()).map_err(map_interval)?)
    }

    pub fn checked_abs(self) -> Result<Self, ScientificDomainError> {
        Self::from_interval(self.enclosure.checked_abs().map_err(map_interval)?)
    }

    pub fn checked_powi(self, exponent: i32) -> Result<Self, ScientificDomainError> {
        const MAX_BALL_EXPONENT: u32 = 1_024;
        if exponent.unsigned_abs() > MAX_BALL_EXPONENT {
            return Err(ScientificDomainError::Resource(format!(
                "real-ball exponent exceeds {MAX_BALL_EXPONENT}"
            )));
        }
        if exponent == 0 {
            return Self::new(1.0, 0.0);
        }
        if exponent < 0 {
            let positive = exponent.checked_neg().ok_or_else(|| {
                ScientificDomainError::Resource("real-ball exponent cannot be negated".into())
            })?;
            return Self::new(1.0, 0.0)
                .and_then(|one| one.checked_div(self.checked_powi(positive)?));
        }
        let mut power = exponent as u32;
        let mut factor = self;
        let mut result = Self::new(1.0, 0.0)?;
        while power != 0 {
            if power & 1 == 1 {
                result = result.checked_mul(factor.clone())?;
            }
            power >>= 1;
            if power != 0 {
                factor = factor.clone().checked_mul(factor)?;
            }
        }
        Ok(result)
    }
}

impl Quantity64 {
    pub fn new(value: f64, unit: &str) -> Result<Self, ScientificDomainError> {
        if !value.is_finite() {
            return Err(ScientificDomainError::NonFinite(
                "quantity magnitude must be finite".into(),
            ));
        }
        let (scale, dimensions) = unit_definition(unit)?;
        let value_si = value * scale;
        if !value_si.is_finite() {
            return Err(ScientificDomainError::NonFinite(
                "quantity conversion exceeds the finite f64 range".into(),
            ));
        }
        Ok(Self {
            value_si,
            dimensions,
        })
    }

    pub fn from_si(value_si: f64, dimensions: [i16; 7]) -> Result<Self, ScientificDomainError> {
        if !value_si.is_finite() {
            return Err(ScientificDomainError::NonFinite(
                "quantity magnitude must be finite".into(),
            ));
        }
        Ok(Self {
            value_si,
            dimensions,
        })
    }

    pub fn value_si(self) -> f64 {
        self.value_si
    }

    pub fn dimensions(self) -> [i16; 7] {
        self.dimensions
    }

    pub fn converted(self, unit: &str) -> Result<f64, ScientificDomainError> {
        let (scale, dimensions) = unit_definition(unit)?;
        self.require_dimensions(dimensions)?;
        Ok(self.value_si / scale)
    }

    pub fn checked_add(self, other: Self) -> Result<Self, ScientificDomainError> {
        self.require_dimensions(other.dimensions)?;
        Self::from_si(self.value_si + other.value_si, self.dimensions)
    }

    pub fn checked_sub(self, other: Self) -> Result<Self, ScientificDomainError> {
        self.require_dimensions(other.dimensions)?;
        Self::from_si(self.value_si - other.value_si, self.dimensions)
    }

    pub fn checked_mul(self, other: Self) -> Result<Self, ScientificDomainError> {
        Self::from_si(
            self.value_si * other.value_si,
            combine_dimensions(self.dimensions, other.dimensions, i16::checked_add)?,
        )
    }

    pub fn checked_div(self, other: Self) -> Result<Self, ScientificDomainError> {
        if other.value_si == 0.0 {
            return Err(ScientificDomainError::Domain(
                "quantity division by zero".into(),
            ));
        }
        Self::from_si(
            self.value_si / other.value_si,
            combine_dimensions(self.dimensions, other.dimensions, i16::checked_sub)?,
        )
    }

    pub fn checked_scale(self, scalar: f64) -> Result<Self, ScientificDomainError> {
        Self::from_si(self.value_si * scalar, self.dimensions)
    }

    pub fn checked_pow(self, exponent: i32) -> Result<Self, ScientificDomainError> {
        let exponent_dimension = i16::try_from(exponent).map_err(|_| {
            ScientificDomainError::Resource("unit exponent exceeds i16 bounds".into())
        })?;
        let mut dimensions = self.dimensions;
        for dimension in &mut dimensions {
            *dimension = dimension.checked_mul(exponent_dimension).ok_or_else(|| {
                ScientificDomainError::Resource("unit exponent exceeds i16 bounds".into())
            })?;
        }
        Self::from_si(self.value_si.powi(exponent), dimensions)
    }

    pub fn negated(self) -> Result<Self, ScientificDomainError> {
        Self::from_si(-self.value_si, self.dimensions)
    }

    pub fn absolute(self) -> Result<Self, ScientificDomainError> {
        Self::from_si(self.value_si.abs(), self.dimensions)
    }
    fn require_dimensions(self, expected: [i16; 7]) -> Result<(), ScientificDomainError> {
        if self.dimensions == expected {
            Ok(())
        } else {
            Err(ScientificDomainError::IncompatibleUnits {
                left: self.dimensions,
                right: expected,
            })
        }
    }
}

fn map_interval(error: IntervalError) -> ScientificDomainError {
    ScientificDomainError::Domain(error.to_string())
}

fn unit_definition(unit: &str) -> Result<(f64, [i16; 7]), ScientificDomainError> {
    let definition = match unit {
        "1" | "rad" => (1.0, [0, 0, 0, 0, 0, 0, 0]),
        "m" => (1.0, [1, 0, 0, 0, 0, 0, 0]),
        "km" => (1_000.0, [1, 0, 0, 0, 0, 0, 0]),
        "cm" => (0.01, [1, 0, 0, 0, 0, 0, 0]),
        "mm" => (0.001, [1, 0, 0, 0, 0, 0, 0]),
        "s" => (1.0, [0, 0, 1, 0, 0, 0, 0]),
        "min" => (60.0, [0, 0, 1, 0, 0, 0, 0]),
        "h" => (3_600.0, [0, 0, 1, 0, 0, 0, 0]),
        "kg" => (1.0, [0, 1, 0, 0, 0, 0, 0]),
        "g" => (0.001, [0, 1, 0, 0, 0, 0, 0]),
        "A" => (1.0, [0, 0, 0, 1, 0, 0, 0]),
        "K" => (1.0, [0, 0, 0, 0, 1, 0, 0]),
        "mol" => (1.0, [0, 0, 0, 0, 0, 1, 0]),
        "cd" => (1.0, [0, 0, 0, 0, 0, 0, 1]),
        "Hz" => (1.0, [0, 0, -1, 0, 0, 0, 0]),
        "N" => (1.0, [1, 1, -2, 0, 0, 0, 0]),
        "Pa" => (1.0, [-1, 1, -2, 0, 0, 0, 0]),
        "J" => (1.0, [2, 1, -2, 0, 0, 0, 0]),
        "W" => (1.0, [2, 1, -3, 0, 0, 0, 0]),
        "C" => (1.0, [0, 0, 1, 1, 0, 0, 0]),
        "V" => (1.0, [2, 1, -3, -1, 0, 0, 0]),
        "ohm" => (1.0, [2, 1, -3, -2, 0, 0, 0]),
        _ => return canonical_unit_definition(unit),
    };
    Ok(definition)
}

fn canonical_unit_definition(unit: &str) -> Result<(f64, [i16; 7]), ScientificDomainError> {
    const MAX_CANONICAL_UNIT_BYTES: usize = 128;
    if unit.is_empty() || unit.len() > MAX_CANONICAL_UNIT_BYTES {
        return Err(ScientificDomainError::UnknownUnit(unit.into()));
    }
    let mut dimensions = [0_i16; 7];
    let mut factors = 0_usize;
    for factor in unit.split('*') {
        factors += 1;
        if factors > SI_BASE_UNITS.len() {
            return Err(ScientificDomainError::Resource(format!(
                "unit expression exceeds {} factors",
                SI_BASE_UNITS.len()
            )));
        }
        let (name, exponent) = match factor.split_once('^') {
            Some((name, exponent)) => (
                name,
                exponent
                    .parse::<i16>()
                    .map_err(|_| ScientificDomainError::UnknownUnit(unit.into()))?,
            ),
            None => (factor, 1),
        };
        let factor_dimensions = SI_BASE_UNITS
            .iter()
            .chain(SI_DERIVED_UNITS)
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, dimensions)| *dimensions)
            .ok_or_else(|| ScientificDomainError::UnknownUnit(unit.into()))?;
        for (target, factor) in dimensions.iter_mut().zip(factor_dimensions) {
            let contribution = factor
                .checked_mul(exponent)
                .ok_or_else(|| ScientificDomainError::Resource("unit exponent overflow".into()))?;
            *target = target
                .checked_add(contribution)
                .ok_or_else(|| ScientificDomainError::Resource("unit exponent overflow".into()))?;
        }
    }
    Ok((1.0, dimensions))
}

/// Return one deterministic coherent SI spelling for a dimension vector.
pub fn canonical_unit(dimensions: [i16; 7]) -> String {
    if dimensions == [0; 7] {
        return "1".into();
    }
    if let Some((name, _)) = SI_DERIVED_UNITS
        .iter()
        .find(|(_, candidate)| *candidate == dimensions)
    {
        return (*name).into();
    }
    if let Some((name, _)) = SI_BASE_UNITS
        .iter()
        .find(|(_, candidate)| *candidate == dimensions)
    {
        return (*name).into();
    }
    let mut factors = Vec::with_capacity(7);
    for ((name, _), exponent) in SI_BASE_UNITS.iter().zip(dimensions) {
        if exponent == 1 {
            factors.push((*name).to_string());
        } else if exponent != 0 {
            factors.push(format!("{name}^{exponent}"));
        }
    }
    factors.join("*")
}

/// Resolve one explicit SI prefix to its decimal scale.
pub fn si_prefix_scale(prefix: &str) -> Result<f64, ScientificDomainError> {
    match prefix {
        "Q" => Ok(1e30),
        "R" => Ok(1e27),
        "Y" => Ok(1e24),
        "Z" => Ok(1e21),
        "E" => Ok(1e18),
        "P" => Ok(1e15),
        "T" => Ok(1e12),
        "G" => Ok(1e9),
        "M" => Ok(1e6),
        "k" => Ok(1e3),
        "h" => Ok(1e2),
        "da" => Ok(1e1),
        "" => Ok(1.0),
        "d" => Ok(1e-1),
        "c" => Ok(1e-2),
        "m" => Ok(1e-3),
        "u" | "µ" => Ok(1e-6),
        "n" => Ok(1e-9),
        "p" => Ok(1e-12),
        "f" => Ok(1e-15),
        "a" => Ok(1e-18),
        "z" => Ok(1e-21),
        "y" => Ok(1e-24),
        "r" => Ok(1e-27),
        "q" => Ok(1e-30),
        _ => Err(ScientificDomainError::Domain(format!(
            "unknown SI prefix `{prefix}`"
        ))),
    }
}

/// Resolve one pinned SI physical constant to its SI value and dimensions.
pub fn physical_constant(name: &str) -> Result<Quantity64, ScientificDomainError> {
    let (value_si, dimensions) = match name {
        "c" | "speed_of_light" => (299_792_458.0, [1, 0, -1, 0, 0, 0, 0]),
        "h" | "planck_constant" => (6.626_070_15e-34, [2, 1, -1, 0, 0, 0, 0]),
        "G" | "gravitational_constant" => (6.674_30e-11, [3, -1, -2, 0, 0, 0, 0]),
        "e" | "elementary_charge" => (1.602_176_634e-19, [0, 0, 1, 1, 0, 0, 0]),
        "k_B" | "boltzmann_constant" => (1.380_649e-23, [2, 1, -2, 0, -1, 0, 0]),
        "N_A" | "avogadro_constant" => (6.022_140_76e23, [0, 0, 0, 0, 0, -1, 0]),
        _ => {
            return Err(ScientificDomainError::Domain(format!(
                "unknown physical constant `{name}`"
            )))
        }
    };
    Quantity64::from_si(value_si, dimensions)
}

fn combine_dimensions(
    left: [i16; 7],
    right: [i16; 7],
    operation: fn(i16, i16) -> Option<i16>,
) -> Result<[i16; 7], ScientificDomainError> {
    let mut result = [0; 7];
    for index in 0..7 {
        result[index] = operation(left[index], right[index]).ok_or_else(|| {
            ScientificDomainError::Resource("unit exponent exceeds i16 bounds".into())
        })?;
    }
    Ok(result)
}

fn binomial(n: usize, k: usize) -> BigInt {
    let k = k.min(n - k);
    let mut result = BigInt::one();
    for index in 0..k {
        result = result * BigInt::from(n - index) / BigInt::from(index + 1);
    }
    result
}

fn rational_power(value: &BigRational, exponent: usize) -> BigRational {
    let mut result = BigRational::one();
    for _ in 0..exponent {
        result *= value;
    }
    result
}

fn integer_polynomial(
    mut coefficients: Vec<BigRational>,
) -> Result<Vec<BigInt>, ScientificDomainError> {
    trim_rational_polynomial(&mut coefficients);
    let mut denominator_lcm = BigInt::one();
    for coefficient in &coefficients {
        let denominator = coefficient.denom();
        denominator_lcm = (&denominator_lcm
            / bigint_gcd(denominator_lcm.clone(), denominator.clone()))
            * denominator;
        if denominator_lcm.bits() > MAX_ALGEBRAIC_COEFFICIENT_BITS {
            return Err(ScientificDomainError::Resource(
                "algebraic affine transform exceeds coefficient bounds".into(),
            ));
        }
    }
    let mut integers = coefficients
        .into_iter()
        .map(|coefficient| coefficient.numer() * (&denominator_lcm / coefficient.denom()))
        .collect::<Vec<_>>();
    let common = integers
        .iter()
        .cloned()
        .map(|value| value.abs())
        .fold(BigInt::zero(), bigint_gcd);
    if !common.is_zero() && !common.is_one() {
        for coefficient in &mut integers {
            *coefficient /= &common;
        }
    }
    Ok(integers)
}

fn bigint_gcd(mut left: BigInt, mut right: BigInt) -> BigInt {
    left = left.abs();
    right = right.abs();
    while !right.is_zero() {
        let remainder = &left % &right;
        left = right;
        right = remainder;
    }
    left
}

fn rational_polynomial(coefficients: &[BigInt]) -> Vec<BigRational> {
    coefficients
        .iter()
        .cloned()
        .map(BigRational::from_integer)
        .collect()
}

fn eval_polynomial(coefficients: &[BigRational], value: &BigRational) -> BigRational {
    coefficients
        .iter()
        .rev()
        .fold(BigRational::zero(), |result, coefficient| {
            result * value + coefficient
        })
}

fn derivative(coefficients: &[BigRational]) -> Vec<BigRational> {
    coefficients
        .iter()
        .enumerate()
        .skip(1)
        .map(|(degree, coefficient)| coefficient * BigInt::from(degree))
        .collect()
}

fn polynomial_remainder(
    mut dividend: Vec<BigRational>,
    divisor: &[BigRational],
) -> Vec<BigRational> {
    trim_rational_polynomial(&mut dividend);
    let divisor_degree = divisor.len() - 1;
    while !dividend.is_empty() && dividend.len() - 1 >= divisor_degree {
        let shift = dividend.len() - divisor.len();
        let factor = dividend.last().expect("non-empty") / divisor.last().expect("non-empty");
        for (index, coefficient) in divisor.iter().enumerate() {
            dividend[index + shift] -= &factor * coefficient;
        }
        trim_rational_polynomial(&mut dividend);
    }
    dividend
}

fn sturm_root_count(polynomial: &[BigRational], lower: &BigRational, upper: &BigRational) -> usize {
    let mut sequence = vec![polynomial.to_vec(), derivative(polynomial)];
    while !sequence.last().expect("derivative exists").is_empty() {
        let length = sequence.len();
        let mut remainder =
            polynomial_remainder(sequence[length - 2].clone(), &sequence[length - 1]);
        for coefficient in &mut remainder {
            *coefficient = -coefficient.clone();
        }
        if remainder.is_empty() {
            break;
        }
        sequence.push(remainder);
    }
    let lower_variations = sign_variations(&sequence, lower);
    let upper_variations = sign_variations(&sequence, upper);
    lower_variations.saturating_sub(upper_variations)
}

fn sign_variations(sequence: &[Vec<BigRational>], value: &BigRational) -> usize {
    let mut previous = None;
    let mut variations = 0;
    for polynomial in sequence {
        let sign = eval_polynomial(polynomial, value).signum();
        if sign.is_zero() {
            continue;
        }
        if previous.as_ref().is_some_and(|previous| previous != &sign) {
            variations += 1;
        }
        previous = Some(sign);
    }
    variations
}

fn trim_integer_polynomial(coefficients: &mut Vec<BigInt>) {
    while coefficients.last().is_some_and(BigInt::is_zero) {
        coefficients.pop();
    }
}

fn trim_rational_polynomial(coefficients: &mut Vec<BigRational>) {
    while coefficients.last().is_some_and(BigRational::is_zero) {
        coefficients.pop();
    }
}

fn normalize_polynomial_sign(coefficients: &mut [BigInt]) {
    if coefficients.last().is_some_and(BigInt::is_negative) {
        for coefficient in coefficients {
            *coefficient = -coefficient.clone();
        }
    }
}
