//! Rigorous finite closed intervals over binary64 endpoints.
//!
//! `Interval64` is an internal approximate domain: it encloses real values but
//! does not claim exact symbolic or arbitrary-precision interval semantics.
//! Algebraic endpoint operations are performed as exact rationals before being
//! converted back to verified outward-rounded `f64` bounds. Transcendental
//! kernels use rational remainder bounds rather than assuming system `libm`
//! functions are correctly rounded.

use std::error::Error;
use std::fmt;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};

const EXP_TAYLOR_TERMS: u32 = 20;
const LOG_SERIES_TERMS: u32 = 40;
const MAX_RANGE_REDUCTIONS: u32 = 2_048;

/// A typed failure from finite binary64 interval arithmetic.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum IntervalError {
    NonFiniteInput {
        operation: &'static str,
    },
    InvalidBounds {
        lower: f64,
        upper: f64,
    },
    ZeroInDenominator {
        operation: &'static str,
    },
    Domain {
        operation: &'static str,
        requirement: &'static str,
    },
    Overflow {
        operation: &'static str,
    },
    EnclosureFailure {
        operation: &'static str,
    },
}

impl fmt::Display for IntervalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteInput { operation } => {
                write!(f, "{operation}: input must be finite")
            }
            Self::InvalidBounds { lower, upper } => {
                write!(
                    f,
                    "Interval64::new: lower bound {lower} exceeds upper bound {upper}"
                )
            }
            Self::ZeroInDenominator { operation } => {
                write!(f, "{operation}: denominator interval contains zero")
            }
            Self::Domain {
                operation,
                requirement,
            } => write!(f, "{operation}: domain requires {requirement}"),
            Self::Overflow { operation } => {
                write!(f, "{operation}: no finite binary64 enclosure exists")
            }
            Self::EnclosureFailure { operation } => {
                write!(f, "{operation}: bounded enclosure construction failed")
            }
        }
    }
}

impl Error for IntervalError {}

/// The adjacent finite binary64 value below `value`.
///
/// Non-finite inputs and the finite boundary whose IEEE successor is infinite
/// are explicit typed errors.
pub fn checked_next_down(value: f64) -> Result<f64, IntervalError> {
    checked_adjacent("checked_next_down", value, f64::next_down)
}

/// The adjacent finite binary64 value above `value`.
///
/// Non-finite inputs and the finite boundary whose IEEE successor is infinite
/// are explicit typed errors.
pub fn checked_next_up(value: f64) -> Result<f64, IntervalError> {
    checked_adjacent("checked_next_up", value, f64::next_up)
}

fn checked_adjacent(
    operation: &'static str,
    value: f64,
    adjacent: fn(f64) -> f64,
) -> Result<f64, IntervalError> {
    if !value.is_finite() {
        return Err(IntervalError::NonFiniteInput { operation });
    }
    let result = adjacent(value);
    if result.is_finite() {
        Ok(result)
    } else {
        Err(IntervalError::Overflow { operation })
    }
}

/// A non-empty finite closed interval `[lower, upper]` over the real numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval64 {
    lower: f64,
    upper: f64,
}

impl Interval64 {
    pub fn new(lower: f64, upper: f64) -> Result<Self, IntervalError> {
        if !lower.is_finite() || !upper.is_finite() {
            return Err(IntervalError::NonFiniteInput {
                operation: "Interval64::new",
            });
        }
        if lower > upper {
            return Err(IntervalError::InvalidBounds { lower, upper });
        }
        Ok(Self::from_valid_bounds(lower, upper))
    }

    pub fn point(value: f64) -> Result<Self, IntervalError> {
        Self::new(value, value)
    }

    pub fn hull(self, rhs: Self) -> Self {
        Self::from_valid_bounds(self.lower.min(rhs.lower), self.upper.max(rhs.upper))
    }

    pub fn intersection(self, rhs: Self) -> Option<Self> {
        let lower = self.lower.max(rhs.lower);
        let upper = self.upper.min(rhs.upper);
        (lower <= upper).then(|| Self::from_valid_bounds(lower, upper))
    }

    pub const fn lower(self) -> f64 {
        self.lower
    }

    pub const fn upper(self) -> f64 {
        self.upper
    }

    /// The least finite binary64 upper bound on the interval's exact width.
    pub fn width(self) -> Result<f64, IntervalError> {
        let exact = rational(self.upper) - rational(self.lower);
        Ok(enclose_rational("Interval64::width", &exact)?.upper)
    }

    /// A finite representative guaranteed to lie inside the interval.
    pub fn midpoint(self) -> f64 {
        if self.lower == self.upper {
            return self.lower;
        }
        (self.lower * 0.5 + self.upper * 0.5).clamp(self.lower, self.upper)
    }

    pub fn contains(self, value: f64) -> bool {
        value.is_finite() && self.lower <= value && value <= self.upper
    }

    pub fn contains_interval(self, rhs: Self) -> bool {
        self.lower <= rhs.lower && rhs.upper <= self.upper
    }

    pub fn is_subset_of(self, rhs: Self) -> bool {
        rhs.contains_interval(self)
    }

    pub fn checked_add(self, rhs: Self) -> Result<Self, IntervalError> {
        enclose_rational_bounds(
            "Interval64::checked_add",
            rational(self.lower) + rational(rhs.lower),
            rational(self.upper) + rational(rhs.upper),
        )
    }

    pub fn checked_sub(self, rhs: Self) -> Result<Self, IntervalError> {
        enclose_rational_bounds(
            "Interval64::checked_sub",
            rational(self.lower) - rational(rhs.upper),
            rational(self.upper) - rational(rhs.lower),
        )
    }

    pub fn checked_mul(self, rhs: Self) -> Result<Self, IntervalError> {
        let left = [rational(self.lower), rational(self.upper)];
        let right = [rational(rhs.lower), rational(rhs.upper)];
        let products = [
            &left[0] * &right[0],
            &left[0] * &right[1],
            &left[1] * &right[0],
            &left[1] * &right[1],
        ];
        let [first, ..] = &products;
        let lower = products.iter().fold(first, std::cmp::min).clone();
        let upper = products.iter().fold(first, std::cmp::max).clone();
        enclose_rational_bounds("Interval64::checked_mul", lower, upper)
    }

    pub fn checked_div(self, rhs: Self) -> Result<Self, IntervalError> {
        if rhs.contains(0.0) {
            return Err(IntervalError::ZeroInDenominator {
                operation: "Interval64::checked_div",
            });
        }
        let left = [rational(self.lower), rational(self.upper)];
        let right = [rational(rhs.lower), rational(rhs.upper)];
        let quotients = [
            &left[0] / &right[0],
            &left[0] / &right[1],
            &left[1] / &right[0],
            &left[1] / &right[1],
        ];
        let [first, ..] = &quotients;
        let lower = quotients.iter().fold(first, std::cmp::min).clone();
        let upper = quotients.iter().fold(first, std::cmp::max).clone();
        enclose_rational_bounds("Interval64::checked_div", lower, upper)
    }

    pub fn checked_reciprocal(self) -> Result<Self, IntervalError> {
        if self.contains(0.0) {
            return Err(IntervalError::ZeroInDenominator {
                operation: "Interval64::checked_reciprocal",
            });
        }
        enclose_rational_bounds(
            "Interval64::checked_reciprocal",
            BigRational::one() / rational(self.upper),
            BigRational::one() / rational(self.lower),
        )
    }

    pub fn checked_square(self) -> Result<Self, IntervalError> {
        let lower = rational(self.lower);
        let upper = rational(self.upper);
        let lower_squared = &lower * &lower;
        let upper_squared = &upper * &upper;
        let (minimum, maximum) = if self.contains(0.0) {
            (BigRational::zero(), lower_squared.max(upper_squared))
        } else if self.lower > 0.0 {
            (lower_squared, upper_squared)
        } else {
            (upper_squared, lower_squared)
        };
        enclose_rational_bounds("Interval64::checked_square", minimum, maximum)
    }

    /// Integer exponentiation by bounded repeated squaring. Negative powers
    /// are defined only when the base interval excludes zero.
    pub fn checked_powi(self, exponent: i32) -> Result<Self, IntervalError> {
        if exponent == 0 {
            return Self::point(1.0);
        }
        let mut base = if exponent < 0 {
            self.checked_reciprocal()?
        } else {
            self
        };
        let mut power = exponent.unsigned_abs();
        let mut result = Self::point(1.0)?;
        while power > 0 {
            if power & 1 == 1 {
                result = result.checked_mul(base)?;
            }
            power >>= 1;
            if power > 0 {
                base = base.checked_square()?;
            }
        }
        Ok(result)
    }

    pub fn checked_abs(self) -> Result<Self, IntervalError> {
        if self.lower >= 0.0 {
            Ok(self)
        } else if self.upper <= 0.0 {
            Self::new(-self.upper, -self.lower)
        } else {
            Self::new(0.0, (-self.lower).max(self.upper))
        }
    }

    pub fn checked_sqrt(self) -> Result<Self, IntervalError> {
        if self.lower < 0.0 {
            return Err(IntervalError::Domain {
                operation: "Interval64::checked_sqrt",
                requirement: "lower >= 0",
            });
        }
        let lower = sqrt_point_bounds(self.lower)?;
        let upper = sqrt_point_bounds(self.upper)?;
        Self::new(lower.lower, upper.upper)
    }

    pub fn checked_exp(self) -> Result<Self, IntervalError> {
        let lower = exp_point_bounds(self.lower)?;
        let upper = exp_point_bounds(self.upper)?;
        Self::new(lower.lower, upper.upper)
    }

    pub fn checked_log(self) -> Result<Self, IntervalError> {
        if self.lower <= 0.0 {
            return Err(IntervalError::Domain {
                operation: "Interval64::checked_log",
                requirement: "lower > 0",
            });
        }
        let lower = log_point_bounds(self.lower)?;
        let upper = log_point_bounds(self.upper)?;
        Self::new(lower.lower, upper.upper)
    }

    fn from_valid_bounds(lower: f64, upper: f64) -> Self {
        Self {
            lower: if lower == 0.0 { -0.0 } else { lower },
            upper: if upper == 0.0 { 0.0 } else { upper },
        }
    }
}

impl fmt::Display for Interval64 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Interval64[{:.17e}, {:.17e}]", self.lower, self.upper)
    }
}

fn rational(value: f64) -> BigRational {
    BigRational::from_float(value).expect("finite f64 always has an exact rational value")
}

fn enclose_rational(
    operation: &'static str,
    exact: &BigRational,
) -> Result<Interval64, IntervalError> {
    let candidate = exact
        .to_f64()
        .filter(|value| value.is_finite())
        .ok_or(IntervalError::Overflow { operation })?;
    let candidate_exact = rational(candidate);
    let lower = if candidate_exact > *exact {
        checked_next_down(candidate).map_err(|_| IntervalError::Overflow { operation })?
    } else {
        candidate
    };
    let upper = if candidate_exact < *exact {
        checked_next_up(candidate).map_err(|_| IntervalError::Overflow { operation })?
    } else {
        candidate
    };
    let enclosure = Interval64::from_valid_bounds(lower, upper);
    if rational(enclosure.lower) <= *exact && *exact <= rational(enclosure.upper) {
        Ok(enclosure)
    } else {
        Err(IntervalError::EnclosureFailure { operation })
    }
}

fn enclose_rational_bounds(
    operation: &'static str,
    lower: BigRational,
    upper: BigRational,
) -> Result<Interval64, IntervalError> {
    debug_assert!(lower <= upper);
    let lower_enclosure = enclose_rational(operation, &lower)?;
    let upper_enclosure = enclose_rational(operation, &upper)?;
    Interval64::new(lower_enclosure.lower, upper_enclosure.upper)
}

fn sqrt_point_bounds(value: f64) -> Result<Interval64, IntervalError> {
    if value == 0.0 {
        return Interval64::point(0.0);
    }
    let operation = "Interval64::checked_sqrt";
    let exact = rational(value);
    let candidate = value.sqrt();
    if !candidate.is_finite() {
        return Err(IntervalError::EnclosureFailure { operation });
    }
    let mut lower = candidate;
    let mut upper = candidate;
    // The platform square root is only a seed. Exact rational squaring below
    // proves the returned endpoints; a seed farther than one ULP fails closed.
    if &rational(lower) * &rational(lower) > exact {
        lower =
            checked_next_down(lower).map_err(|_| IntervalError::EnclosureFailure { operation })?;
    }
    if &rational(upper) * &rational(upper) < exact {
        upper =
            checked_next_up(upper).map_err(|_| IntervalError::EnclosureFailure { operation })?;
    }
    if &rational(lower) * &rational(lower) <= exact && &rational(upper) * &rational(upper) >= exact
    {
        Interval64::new(lower, upper)
    } else {
        Err(IntervalError::EnclosureFailure { operation })
    }
}

fn exp_point_bounds(value: f64) -> Result<Interval64, IntervalError> {
    if value == 0.0 {
        return Interval64::point(1.0);
    }
    let operation = "Interval64::checked_exp";
    let mut reduced = rational(value);
    let one_eighth = BigRational::new(BigInt::one(), BigInt::from(8_u8));
    let mut reductions = 0;
    // exp(x) = exp(x / 2^k)^(2^k). Reducing to |x| <= 1/8 makes the
    // rational Taylor remainder small and monotone; the explicit cap exceeds
    // the largest reduction count needed by any finite binary64 input.
    while reduced.abs() > one_eighth {
        if reductions == MAX_RANGE_REDUCTIONS {
            return Err(IntervalError::EnclosureFailure { operation });
        }
        reduced /= BigInt::from(2_u8);
        reductions += 1;
    }

    let (lower, upper) = exp_reduced_bounds(&reduced);
    let mut enclosure = enclose_rational_bounds(operation, lower, upper)?;
    for _ in 0..reductions {
        if enclosure.lower == 0.0 && enclosure.upper.to_bits() == 1 {
            break;
        }
        enclosure = enclosure.checked_square().map_err(|error| match error {
            IntervalError::Overflow { .. } => IntervalError::Overflow { operation },
            _ => IntervalError::EnclosureFailure { operation },
        })?;
    }
    Ok(enclosure)
}

fn exp_reduced_bounds(value: &BigRational) -> (BigRational, BigRational) {
    let mut term = BigRational::one();
    let mut sum = BigRational::one();
    for index in 1..=EXP_TAYLOR_TERMS {
        term = term * value / BigInt::from(index);
        sum += &term;
    }
    let omitted = &term * value / BigInt::from(EXP_TAYLOR_TERMS + 1);
    if value.is_negative() {
        // On [-1/8, 0), decreasing alternating terms put exp(value) between
        // the even partial sum and the following odd partial sum.
        (sum.clone() + omitted, sum)
    } else {
        // Every later positive-term ratio is at most value/(N+2), so the
        // geometric tail bounds the complete Taylor remainder.
        let ratio = value / BigInt::from(EXP_TAYLOR_TERMS + 2);
        let tail_bound = omitted / (BigRational::one() - ratio);
        (sum.clone(), sum + tail_bound)
    }
}

fn log_point_bounds(value: f64) -> Result<Interval64, IntervalError> {
    let operation = "Interval64::checked_log";
    if value == 1.0 {
        return Interval64::point(0.0);
    }
    let exponent = floor_log2(value);
    let mantissa = rational(value) / power_of_two(exponent);
    let (mantissa_lower, mantissa_upper) = log_unit_bounds(&mantissa);
    let (ln_two_lower, ln_two_upper) = log_unit_bounds(&BigRational::from_integer(2.into()));
    let exponent = BigInt::from(exponent);
    let (lower, upper) = if exponent.is_negative() {
        (
            mantissa_lower + &ln_two_upper * &exponent,
            mantissa_upper + &ln_two_lower * &exponent,
        )
    } else {
        (
            mantissa_lower + &ln_two_lower * &exponent,
            mantissa_upper + &ln_two_upper * &exponent,
        )
    };
    enclose_rational_bounds(operation, lower, upper)
}

fn log_unit_bounds(value: &BigRational) -> (BigRational, BigRational) {
    // log(value) = 2 * (z + z^3/3 + ...), z=(value-1)/(value+1).
    // Range reduction keeps z in [0, 1/3]. The first omitted positive term,
    // divided by 1-z^2, bounds the remaining denominator-weighted series.
    let z = (value - BigRational::one()) / (value + BigRational::one());
    let z_squared = &z * &z;
    let mut power = z.clone();
    let mut sum = BigRational::zero();
    for index in 0..LOG_SERIES_TERMS {
        let denominator = BigInt::from(2 * index + 1);
        sum += &power * BigInt::from(2_u8) / denominator;
        power *= &z_squared;
    }
    let first_omitted = power * BigInt::from(2_u8) / BigInt::from(2 * LOG_SERIES_TERMS + 1);
    let tail_bound = first_omitted / (BigRational::one() - z_squared);
    (sum.clone(), sum + tail_bound)
}

fn floor_log2(value: f64) -> i32 {
    debug_assert!(value.is_finite() && value > 0.0);
    let bits = value.to_bits();
    let raw_exponent = ((bits >> 52) & 0x7ff) as i32;
    if raw_exponent != 0 {
        raw_exponent - 1023
    } else {
        let fraction = bits & ((1_u64 << 52) - 1);
        (63 - fraction.leading_zeros()) as i32 - 1074
    }
}

fn power_of_two(exponent: i32) -> BigRational {
    if exponent >= 0 {
        BigRational::from_integer(BigInt::one() << exponent as usize)
    } else {
        BigRational::new(
            BigInt::one(),
            BigInt::one() << exponent.unsigned_abs() as usize,
        )
    }
}
