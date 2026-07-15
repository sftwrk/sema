use std::cmp::Ordering;
use std::fmt;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, Zero};
use sema_core::ast::BinOp;

use crate::domains::DomainOpError;
use crate::value::Value;

pub(crate) const MAX_DECIMAL_PRECISION: u32 = 4_933;
const MAX_DECIMAL_EXPONENT: i32 = 10_000;
const MAX_POW_BITS: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DecimalRounding {
    HalfEven,
    HalfUp,
}

impl DecimalRounding {
    pub(crate) fn parse(value: &str) -> Result<Self, DomainOpError> {
        match value {
            "half_even" => Ok(Self::HalfEven),
            "half_up" => Ok(Self::HalfUp),
            _ => Err(DomainOpError::new(
                "ValueError",
                "decimal rounding must be 'half_even' or 'half_up'",
            )),
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::HalfEven => "half_even",
            Self::HalfUp => "half_up",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecimalVal {
    value: BigRational,
    precision: u32,
    rounding: DecimalRounding,
}

impl DecimalVal {
    pub(crate) fn new(
        input: &Value,
        precision: u32,
        rounding: DecimalRounding,
    ) -> Result<Self, DomainOpError> {
        validate_precision(precision)?;
        let value = match input {
            Value::Str(text) => parse_decimal(text)?,
            value => value
                .as_bigint()
                .map(BigRational::from_integer)
                .ok_or_else(|| {
                    DomainOpError::new(
                        "TypeError",
                        "decimal accepts only a decimal string or exact integer",
                    )
                })?,
        };
        Ok(Self {
            value,
            precision,
            rounding,
        })
    }

    pub(crate) fn checked_binary(&self, op: BinOp, right: &Self) -> Result<Self, DomainOpError> {
        self.require_context(right)?;
        let value = match op {
            BinOp::Add => &self.value + &right.value,
            BinOp::Sub => &self.value - &right.value,
            BinOp::Mul => &self.value * &right.value,
            BinOp::Div if right.value.is_zero() => {
                return Err(DomainOpError::new(
                    "DivisionByZero",
                    "decimal denominator is zero",
                ))
            }
            BinOp::Div => &self.value / &right.value,
            _ => {
                return Err(DomainOpError::new(
                    "TypeError",
                    format!("operator {op:?} is not defined for decimal values"),
                ))
            }
        };
        self.with_rounded(value)
    }

    pub(crate) fn with_context(
        &self,
        precision: u32,
        rounding: DecimalRounding,
    ) -> Result<Self, DomainOpError> {
        validate_precision(precision)?;
        Ok(Self {
            value: self.value.clone(),
            precision,
            rounding,
        })
    }

    pub(crate) fn checked_pow(&self, exponent: i64) -> Result<Self, DomainOpError> {
        if exponent < 0 && self.value.is_zero() {
            return Err(DomainOpError::new(
                "DivisionByZero",
                "zero decimal cannot be raised to a negative power",
            ));
        }
        let work_bits = self
            .value
            .numer()
            .bits()
            .max(self.value.denom().bits())
            .saturating_mul(exponent.unsigned_abs());
        if work_bits > MAX_POW_BITS {
            return Err(DomainOpError::new(
                "ResourceLimit",
                format!("decimal power exceeds the {MAX_POW_BITS}-bit work limit"),
            ));
        }
        let mut power = exponent.unsigned_abs();
        let mut factor = self.value.clone();
        let mut value = BigRational::one();
        while power != 0 {
            if power & 1 == 1 {
                value *= &factor;
            }
            power >>= 1;
            if power != 0 {
                factor = &factor * &factor;
            }
        }
        if exponent < 0 {
            value = value.recip();
        }
        self.with_rounded(value)
    }

    pub(crate) fn negated(&self) -> Self {
        Self {
            value: -&self.value,
            precision: self.precision,
            rounding: self.rounding,
        }
    }

    pub(crate) fn absolute(&self) -> Self {
        Self {
            value: self.value.abs(),
            precision: self.precision,
            rounding: self.rounding,
        }
    }

    pub(crate) fn same_number(&self, other: &Self) -> bool {
        self.value == other.value
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.value.is_zero()
    }

    pub(crate) fn is_integer(&self) -> bool {
        self.value.denom().is_one()
    }

    pub(crate) const fn precision(&self) -> u32 {
        self.precision
    }

    pub(crate) const fn rounding(&self) -> DecimalRounding {
        self.rounding
    }

    pub(crate) fn canonical(&self) -> String {
        canonical_decimal(&self.value)
    }

    fn require_context(&self, other: &Self) -> Result<(), DomainOpError> {
        if self.precision == other.precision && self.rounding == other.rounding {
            Ok(())
        } else {
            Err(DomainOpError::new(
                "DomainError",
                "decimal operands must have identical precision and rounding contexts",
            ))
        }
    }

    fn with_rounded(&self, value: BigRational) -> Result<Self, DomainOpError> {
        Ok(Self {
            value: round_significant(value, self.precision, self.rounding)?,
            precision: self.precision,
            rounding: self.rounding,
        })
    }
}

impl fmt::Display for DecimalVal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "decimal(\"{}\", precision={}, rounding=\"{}\")",
            self.canonical(),
            self.precision,
            self.rounding.name()
        )
    }
}

fn validate_precision(precision: u32) -> Result<(), DomainOpError> {
    if (1..=MAX_DECIMAL_PRECISION).contains(&precision) {
        Ok(())
    } else {
        Err(DomainOpError::new(
            "ValueError",
            format!("decimal precision must be in 1..={MAX_DECIMAL_PRECISION}"),
        ))
    }
}

fn parse_decimal(text: &str) -> Result<BigRational, DomainOpError> {
    if text.is_empty() || text.len() > MAX_DECIMAL_PRECISION as usize + 16 {
        return Err(decimal_syntax_error());
    }
    let mut exponent_split = text.split(['e', 'E']);
    let mantissa = exponent_split.next().expect("split always yields one item");
    let exponent = exponent_split.next().unwrap_or("0");
    if exponent_split.next().is_some() {
        return Err(decimal_syntax_error());
    }
    let exponent = exponent
        .parse::<i32>()
        .ok()
        .filter(|value| value.unsigned_abs() <= MAX_DECIMAL_EXPONENT as u32)
        .ok_or_else(decimal_syntax_error)?;
    let (negative, mantissa) = match mantissa.as_bytes().first() {
        Some(b'-') => (true, &mantissa[1..]),
        Some(b'+') => (false, &mantissa[1..]),
        _ => (false, mantissa),
    };
    let mut point_split = mantissa.split('.');
    let whole = point_split.next().unwrap_or_default();
    let fraction = point_split.next().unwrap_or_default();
    if point_split.next().is_some()
        || whole.is_empty() && fraction.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|byte| byte.is_ascii_digit())
        || whole.len() + fraction.len() > MAX_DECIMAL_PRECISION as usize
    {
        return Err(decimal_syntax_error());
    }
    let digits = format!("{whole}{fraction}");
    let mut integer =
        BigInt::parse_bytes(digits.as_bytes(), 10).ok_or_else(decimal_syntax_error)?;
    if negative {
        integer = -integer;
    }
    let scale = i32::try_from(fraction.len())
        .expect("decimal digit bound fits i32")
        .checked_sub(exponent)
        .ok_or_else(|| DomainOpError::new("OverflowError", "decimal exponent overflow"))?;
    if scale.unsigned_abs() > MAX_DECIMAL_EXPONENT as u32 {
        return Err(DomainOpError::new(
            "OverflowError",
            "decimal adjusted exponent exceeds the bounded domain",
        ));
    }
    Ok(if scale >= 0 {
        BigRational::new(integer, pow10(scale as u32))
    } else {
        BigRational::from_integer(integer * pow10(scale.unsigned_abs()))
    })
}

fn round_significant(
    value: BigRational,
    precision: u32,
    rounding: DecimalRounding,
) -> Result<BigRational, DomainOpError> {
    if value.is_zero() {
        return Ok(value);
    }
    let numerator = value.numer().abs();
    let denominator = value.denom();
    let mut order = i32::try_from(numerator.to_str_radix(10).len())
        .and_then(|left| {
            i32::try_from(denominator.to_str_radix(10).len()).map(|right| left - right + 1)
        })
        .map_err(|_| DomainOpError::new("ResourceLimit", "decimal magnitude is too large"))?;
    while !at_least_power10(&numerator, denominator, order - 1) {
        order -= 1;
    }
    while at_least_power10(&numerator, denominator, order) {
        order += 1;
    }
    let quantum = order - precision as i32;
    if quantum.unsigned_abs() > MAX_DECIMAL_EXPONENT as u32 {
        return Err(DomainOpError::new(
            "OverflowError",
            "decimal rounding exponent exceeds the bounded domain",
        ));
    }
    let (scaled_numerator, scaled_denominator) = if quantum >= 0 {
        (numerator, denominator * pow10(quantum as u32))
    } else {
        (
            numerator * pow10(quantum.unsigned_abs()),
            denominator.clone(),
        )
    };
    let quotient = &scaled_numerator / &scaled_denominator;
    let remainder = &scaled_numerator % &scaled_denominator;
    let twice_remainder = &remainder * 2_u8;
    let increment = match twice_remainder.cmp(&scaled_denominator) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => {
            rounding == DecimalRounding::HalfUp || (&quotient % 2_u8) == BigInt::one()
        }
    };
    let mut rounded = quotient + u8::from(increment);
    if value.is_negative() {
        rounded = -rounded;
    }
    Ok(if quantum >= 0 {
        BigRational::from_integer(rounded * pow10(quantum as u32))
    } else {
        BigRational::new(rounded, pow10(quantum.unsigned_abs()))
    })
}

fn at_least_power10(numerator: &BigInt, denominator: &BigInt, exponent: i32) -> bool {
    if exponent >= 0 {
        numerator >= &(denominator * pow10(exponent as u32))
    } else {
        &(numerator * pow10(exponent.unsigned_abs())) >= denominator
    }
}

fn canonical_decimal(value: &BigRational) -> String {
    if value.is_zero() {
        return "0".into();
    }
    let mut denominator = value.denom().clone();
    let mut twos = 0_u32;
    let mut fives = 0_u32;
    while (&denominator % 2_u8).is_zero() {
        denominator /= 2_u8;
        twos += 1;
    }
    while (&denominator % 5_u8).is_zero() {
        denominator /= 5_u8;
        fives += 1;
    }
    debug_assert!(denominator.is_one(), "decimal denominator invariant");
    let scale = twos.max(fives);
    let mut numerator = value.numer().clone();
    numerator *= BigInt::from(2_u8).pow(scale - twos);
    numerator *= BigInt::from(5_u8).pow(scale - fives);
    let negative = numerator.is_negative();
    let mut digits = numerator.abs().to_str_radix(10);
    if scale == 0 {
        return if negative {
            format!("-{digits}")
        } else {
            digits
        };
    }
    let scale = scale as usize;
    if digits.len() <= scale {
        digits.insert_str(0, &"0".repeat(scale + 1 - digits.len()));
    }
    digits.insert(digits.len() - scale, '.');
    if negative {
        digits.insert(0, '-');
    }
    digits
}

fn pow10(exponent: u32) -> BigInt {
    BigInt::from(10_u8).pow(exponent)
}

fn decimal_syntax_error() -> DomainOpError {
    DomainOpError::new("ValueError", "invalid bounded decimal string")
}
