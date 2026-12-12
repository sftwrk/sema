use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::rc::Rc;

use num_bigint::BigInt;
use num_traits::{ToPrimitive, Zero};
use sema_core::ast::BinOp;
use sema_math::{
    canonical_unit, physical_constant as resolve_physical_constant, si_prefix_scale, AlgebraicReal,
    ApproxDomainError, Complex64, Interval64, IntervalError, Quantity64, Quaternion64, RealBall64,
    ScientificDomainError, SI_BASE_UNITS, SI_DERIVED_UNITS,
};

use crate::decimal::{DecimalRounding, DecimalVal};
use crate::value::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum DomainVal {
    Complex(Complex64),
    Algebraic(AlgebraicReal),
    Decimal(DecimalVal),
    Interval(Interval64),
    ModInt(ModIntVal),
    Quantity(QuantityVal),
    RealBall(RealBall64),
    Quaternion(Quaternion64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModIntVal {
    value: u64,
    modulus: u64,
}

impl ModIntVal {
    pub const fn value(self) -> u64 {
        self.value
    }

    pub const fn modulus(self) -> u64 {
        self.modulus
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DomainOpError {
    pub kind: &'static str,
    pub message: String,
}

impl DomainOpError {
    pub(crate) fn new(kind: &'static str, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

pub(crate) fn complex(real: f64, imag: f64) -> Result<Value, DomainOpError> {
    Complex64::new(real, imag)
        .map(|value| Value::Domain(Rc::new(DomainVal::Complex(value))))
        .map_err(map_approx_error)
}

pub(crate) fn interval(lower: f64, upper: f64) -> Result<Value, DomainOpError> {
    Interval64::new(lower, upper)
        .map(|value| Value::Domain(Rc::new(DomainVal::Interval(value))))
        .map_err(map_interval_error)
}

pub(crate) fn algebraic(
    coefficients: &Value,
    lower: &Value,
    upper: &Value,
) -> Result<Value, DomainOpError> {
    let coefficients = exact_integer_values(coefficients, "algebraic coefficients")?;
    let lower = exact_rational(lower, "algebraic lower bound")?;
    let upper = exact_rational(upper, "algebraic upper bound")?;
    AlgebraicReal::new(coefficients, lower, upper)
        .map(|value| Value::Domain(Rc::new(DomainVal::Algebraic(value))))
        .map_err(map_scientific_error)
}

pub(crate) fn real_ball(midpoint: f64, radius: f64) -> Result<Value, DomainOpError> {
    RealBall64::new(midpoint, radius)
        .map(|value| Value::Domain(Rc::new(DomainVal::RealBall(value))))
        .map_err(map_scientific_error)
}

pub(crate) fn real_ball_bounds(lower: f64, upper: f64) -> Result<Value, DomainOpError> {
    Interval64::new(lower, upper)
        .map_err(map_interval_error)
        .and_then(|enclosure| RealBall64::from_interval(enclosure).map_err(map_scientific_error))
        .map(real_ball_value)
}

/// A native quantity (§5.55): the SI value + dimension vector, and the unit
/// it prints in — its literal's or constructor's unit, the one `.to(u)`
/// chose, or `None` (a computed product prints in a canonical SI spelling).
/// Equality and ordering ignore the display unit: `1000m == 1km`.
#[derive(Clone, Debug)]
pub struct QuantityVal {
    pub q: Quantity64,
    pub unit: Option<Rc<str>>,
}

impl PartialEq for QuantityVal {
    fn eq(&self, other: &Self) -> bool {
        self.q == other.q
    }
}

impl std::ops::Deref for QuantityVal {
    type Target = Quantity64;
    fn deref(&self) -> &Quantity64 {
        &self.q
    }
}

impl QuantityVal {
    /// The unit spelling a value prints and serializes in.
    pub(crate) fn unit_text(&self) -> String {
        match &self.unit {
            Some(unit) => unit.to_string(),
            None => sema_core::units::display_unit(self.q.value_si(), self.q.dimensions()).1,
        }
    }
}

/// `Quantity(value, "unit")` and the literal `2.5nm`: the value prints in
/// the unit it was written in. A dimensionless unit (`"1"`, `rad`) yields a
/// plain float — dimensionless quantities do not exist (§5.55).
pub(crate) fn quantity(value: f64, unit: &str) -> Result<Value, DomainOpError> {
    let unit = unit.trim();
    Quantity64::new(value, unit)
        .map(|q| collapse(q, Some(Rc::from(unit))))
        .map_err(map_scientific_error)
}

/// The `QuantityVal` inside a value, if it is one.
pub(crate) fn as_quantity_val(value: &Value) -> Option<&QuantityVal> {
    match value {
        Value::Domain(domain) => match &**domain {
            DomainVal::Quantity(quantity) => Some(quantity),
            _ => None,
        },
        _ => None,
    }
}

/// `q.value_in("u")`: the magnitude in a unit of the same dimension.
pub(crate) fn quantity_value_in(value: &Value, unit: &str) -> Result<Value, DomainOpError> {
    let quantity = as_quantity_val(value)
        .ok_or_else(|| DomainOpError::new("TypeError", "value_in expects a quantity"))?;
    let (scale, dims) = resolve_unit(unit)?;
    require_same_dims("convert", quantity.dimensions(), dims)?;
    Ok(Value::Float(quantity.value_si() / scale))
}

/// `q.to_celsius()`: a temperature's magnitude on the affine Celsius scale.
pub(crate) fn quantity_to_celsius(value: &Value) -> Result<Value, DomainOpError> {
    let quantity = as_quantity_val(value)
        .ok_or_else(|| DomainOpError::new("TypeError", "to_celsius expects a quantity"))?;
    require_same_dims(
        "convert",
        quantity.dimensions(),
        sema_core::units::TEMPERATURE,
    )?;
    Ok(Value::Float(quantity.value_si() - 273.15))
}

fn resolve_unit(unit: &str) -> Result<(f64, [i16; 7]), DomainOpError> {
    sema_core::units::resolve(unit.trim()).map_err(|error| match error {
        sema_core::units::UnitError::Resource(message) => {
            DomainOpError::new("ResourceLimit", message)
        }
        other => DomainOpError::new("UnitError", other.to_string()),
    })
}

/// `cannot add length (m) to time (s)`: the one dimension-mismatch wording,
/// shared by arithmetic, comparison, conversion, and annotation checks.
pub(crate) fn dimension_mismatch(action: &str, left: [i16; 7], right: [i16; 7]) -> String {
    let left = sema_core::units::describe_dims(left);
    let right = sema_core::units::describe_dims(right);
    match action {
        "add" => format!("cannot add {right} to {left}"),
        "subtract" => format!("cannot subtract {right} from {left}"),
        "compare" => format!("cannot compare {left} with {right}"),
        "convert" => format!("cannot convert {left} to {right}"),
        other => format!("cannot {other} {left} and {right}"),
    }
}

fn require_same_dims(action: &str, left: [i16; 7], right: [i16; 7]) -> Result<(), DomainOpError> {
    if left == right {
        Ok(())
    } else {
        Err(DomainOpError::new(
            "DimensionError",
            dimension_mismatch(action, left, right),
        ))
    }
}

pub(crate) fn convert_quantity(value: &Value, unit: &str) -> Result<Value, DomainOpError> {
    let Value::Domain(value) = value else {
        return Err(DomainOpError::new(
            "TypeError",
            "convert expects a quantity",
        ));
    };
    let DomainVal::Quantity(value) = &**value else {
        return Err(DomainOpError::new(
            "TypeError",
            "convert expects a quantity",
        ));
    };
    // `q.to("um")` re-expresses the same quantity in `um`; the magnitude is
    // `q.value_in("um")`.
    let unit = unit.trim();
    let (_, dims) = resolve_unit(unit)?;
    require_same_dims("convert", value.dimensions(), dims)?;
    Ok(quantity_value(value.q, Some(Rc::from(unit))))
}

pub(crate) fn quantity_dimensions(value: &Value) -> Result<Value, DomainOpError> {
    Ok(Value::list(
        dimensions(value)?
            .into_iter()
            .map(|exponent| Value::Int(i64::from(exponent)))
            .collect(),
    ))
}

pub(crate) fn quantity_dimensions_match(
    left: &Value,
    right: &Value,
) -> Result<Value, DomainOpError> {
    Ok(Value::Bool(dimensions(left)? == dimensions(right)?))
}

pub(crate) fn simplify_unit(value: &Value) -> Result<Value, DomainOpError> {
    Ok(Value::str(canonical_unit(dimensions(value)?)))
}

pub(crate) fn unit_table(base: bool) -> Value {
    let definitions = if base {
        SI_BASE_UNITS
    } else {
        SI_DERIVED_UNITS
    };
    let values = definitions
        .iter()
        .map(|(name, dimensions)| {
            (
                (*name).to_string(),
                Value::list(
                    dimensions
                        .iter()
                        .map(|exponent| Value::Int(i64::from(*exponent)))
                        .collect(),
                ),
            )
        })
        .collect::<BTreeMap<_, _>>();
    Value::dict(values)
}

pub(crate) fn unit_prefix(prefix: &str) -> Result<Value, DomainOpError> {
    si_prefix_scale(prefix)
        .map(Value::Float)
        .map_err(map_scientific_error)
}

pub(crate) fn physical_constant(name: &str) -> Result<Value, DomainOpError> {
    let unit = sema_core::units::constant_named(name).map(|constant| Rc::from(constant.unit));
    resolve_physical_constant(name)
        .map(|q| quantity_value(q, unit))
        .map_err(map_scientific_error)
}

pub(crate) fn quantity_uncertainty(
    center: &Value,
    uncertainty: &Value,
) -> Result<Value, DomainOpError> {
    let unit = as_quantity_val(center).and_then(|value| value.unit.clone());
    let center = as_quantity(center)?;
    let uncertainty = as_quantity(uncertainty)?
        .absolute()
        .map_err(map_scientific_error)?;
    let lower = center
        .checked_sub(uncertainty)
        .map_err(map_scientific_error)?;
    let upper = center
        .checked_add(uncertainty)
        .map_err(map_scientific_error)?;
    Ok(Value::tuple(vec![
        quantity_value(lower, unit.clone()),
        quantity_value(upper, unit),
    ]))
}

fn dimensions(value: &Value) -> Result<[i16; 7], DomainOpError> {
    match value {
        Value::Str(unit) => Quantity64::new(1.0, unit)
            .map(|quantity| quantity.dimensions())
            .map_err(map_scientific_error),
        _ => as_quantity(value).map(Quantity64::dimensions),
    }
}

pub(crate) fn quaternion(w: f64, x: f64, y: f64, z: f64) -> Result<Value, DomainOpError> {
    Quaternion64::new(w, x, y, z)
        .map(quaternion_value)
        .map_err(map_approx_error)
}

pub(crate) fn modint(value: &Value, modulus: &Value) -> Result<Value, DomainOpError> {
    const MAX_MODULUS: u64 = 1_u64 << 63;
    let value = value
        .as_bigint()
        .ok_or_else(|| DomainOpError::new("TypeError", "modint value must be an exact integer"))?;
    let modulus = modulus.as_bigint().ok_or_else(|| {
        DomainOpError::new("TypeError", "modint modulus must be an exact integer")
    })?;
    let modulus = modulus
        .to_u64()
        .filter(|value| (2..=MAX_MODULUS).contains(value))
        .ok_or_else(|| {
            DomainOpError::new(
                "ValueError",
                format!("modint modulus must be in 2..={MAX_MODULUS}"),
            )
        })?;
    let modulus_big = BigInt::from(modulus);
    let reduced = ((value % &modulus_big) + &modulus_big) % &modulus_big;
    let residue = reduced.to_u64().ok_or_else(|| {
        DomainOpError::new(
            "OverflowError",
            "modint residue does not fit the u64 modulus",
        )
    })?;
    Ok(modint_value(ModIntVal {
        value: residue,
        modulus,
    }))
}

pub(crate) fn decimal(
    value: &Value,
    precision: u32,
    rounding: &str,
) -> Result<Value, DomainOpError> {
    let rounding = DecimalRounding::parse(rounding)?;
    match value {
        Value::Domain(value) => match &**value {
            DomainVal::Decimal(value) => value.with_context(precision, rounding).map(decimal_value),
            other => Err(DomainOpError::new(
                "TypeError",
                format!("decimal cannot convert {} values", type_name(other)),
            )),
        },
        value => DecimalVal::new(value, precision, rounding).map(decimal_value),
    }
}

pub(crate) fn decimal_context(value: &Value) -> Option<(u32, &'static str)> {
    let Value::Domain(value) = value else {
        return None;
    };
    let DomainVal::Decimal(value) = &**value else {
        return None;
    };
    Some((value.precision(), value.rounding().name()))
}

pub(crate) fn type_name(value: &DomainVal) -> &'static str {
    match value {
        DomainVal::Algebraic(_) => "algebraic",
        DomainVal::Complex(_) => "complex",
        DomainVal::Decimal(_) => "decimal",
        DomainVal::Interval(_) => "interval",
        DomainVal::ModInt(_) => "modint",
        DomainVal::Quantity(_) => "quantity",
        DomainVal::RealBall(_) => "real_ball",
        DomainVal::Quaternion(_) => "quaternion",
    }
}

pub(crate) fn display(value: &DomainVal) -> String {
    match value {
        DomainVal::Complex(value) => {
            format!("complex({:?}, {:?})", value.real(), value.imag())
        }
        DomainVal::Algebraic(value) => format!(
            "algebraic([{}], {}, {})",
            value
                .coefficients()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
            value.lower(),
            value.upper()
        ),
        DomainVal::Decimal(value) => value.to_string(),
        DomainVal::Interval(value) => {
            format!("interval({:?}, {:?})", value.lower(), value.upper())
        }
        DomainVal::Quaternion(value) => format!(
            "quaternion({:?}, {:?}, {:?}, {:?})",
            value.w(),
            value.x(),
            value.y(),
            value.z()
        ),
        DomainVal::ModInt(value) => {
            format!("modint({}, {})", value.value(), value.modulus())
        }
        DomainVal::Quantity(value) => {
            sema_core::units::display(value.value_si(), value.dimensions(), value.unit.as_deref())
        }
        DomainVal::RealBall(value) => {
            format!("real_ball_bounds({:?}, {:?})", value.lower(), value.upper())
        }
    }
}

pub(crate) fn truthy(value: &DomainVal) -> bool {
    match value {
        DomainVal::Complex(value) => value.real() != 0.0 || value.imag() != 0.0,
        DomainVal::Algebraic(value) => {
            value.compare_rational(&num_rational::BigRational::from_integer(BigInt::from(0)))
                != std::cmp::Ordering::Equal
        }
        DomainVal::Decimal(value) => !value.is_zero(),
        DomainVal::Interval(value) => value.lower() != 0.0 || value.upper() != 0.0,
        DomainVal::Quaternion(value) => {
            value.w() != 0.0 || value.x() != 0.0 || value.y() != 0.0 || value.z() != 0.0
        }
        DomainVal::ModInt(value) => value.value() != 0,
        DomainVal::Quantity(value) => value.value_si() != 0.0,
        DomainVal::RealBall(value) => value.lower() != 0.0 || value.upper() != 0.0,
    }
}

pub(crate) fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Domain(left), Value::Domain(right)) => match (&**left, &**right) {
            (DomainVal::Complex(left), DomainVal::Complex(right)) => left == right,
            (DomainVal::Algebraic(left), DomainVal::Algebraic(right)) => left == right,
            (DomainVal::Decimal(left), DomainVal::Decimal(right)) => left.same_number(right),
            (DomainVal::Interval(left), DomainVal::Interval(right)) => left == right,
            (DomainVal::Quaternion(left), DomainVal::Quaternion(right)) => left == right,
            (DomainVal::ModInt(left), DomainVal::ModInt(right)) => left == right,
            (DomainVal::Quantity(left), DomainVal::Quantity(right)) => left == right,
            (DomainVal::RealBall(left), DomainVal::RealBall(right)) => left == right,
            _ => false,
        },
        (Value::Domain(value), _) | (_, Value::Domain(value))
            if matches!(&**value, DomainVal::Complex(_)) =>
        {
            match (as_complex(left), as_complex(right)) {
                (Ok(left), Ok(right)) => left == right,
                _ => false,
            }
        }
        _ => matches!(compare(left, right), Some(Ok(Ordering::Equal))),
    }
}

pub(crate) fn negate(value: &DomainVal) -> Result<Value, DomainOpError> {
    match value {
        DomainVal::Algebraic(value) => value
            .negated()
            .map(|value| Value::Domain(Rc::new(DomainVal::Algebraic(value))))
            .map_err(map_scientific_error),
        DomainVal::Complex(value) => complex(-value.real(), -value.imag()),
        DomainVal::Decimal(value) => Ok(decimal_value(value.negated())),
        DomainVal::Interval(value) => interval(-value.upper(), -value.lower()),
        DomainVal::Quaternion(value) => quaternion(-value.w(), -value.x(), -value.y(), -value.z()),
        DomainVal::ModInt(value) => Ok(modint_value(ModIntVal {
            value: if value.value() == 0 {
                0
            } else {
                value.modulus() - value.value()
            },
            modulus: value.modulus(),
        })),
        DomainVal::Quantity(value) => value
            .negated()
            .map(|q| quantity_value(q, value.unit.clone()))
            .map_err(map_scientific_error),
        DomainVal::RealBall(value) => value
            .negated()
            .map(real_ball_value)
            .map_err(map_scientific_error),
    }
}

pub(crate) fn abs(value: &DomainVal) -> Result<Value, DomainOpError> {
    match value {
        DomainVal::Algebraic(value) => {
            match value.compare_rational(&num_rational::BigRational::from_integer(BigInt::from(0)))
            {
                std::cmp::Ordering::Less => value
                    .negated()
                    .map(|value| Value::Domain(Rc::new(DomainVal::Algebraic(value))))
                    .map_err(map_scientific_error),
                _ => Ok(Value::Domain(Rc::new(DomainVal::Algebraic(value.clone())))),
            }
        }
        DomainVal::Complex(value) => value.abs().map(Value::Float).map_err(map_approx_error),
        DomainVal::Decimal(value) => Ok(decimal_value(value.absolute())),
        DomainVal::Interval(value) => value
            .checked_abs()
            .map(interval_value)
            .map_err(map_interval_error),
        DomainVal::Quaternion(value) => value.norm().map(Value::Float).map_err(map_approx_error),
        DomainVal::ModInt(_) => Err(DomainOpError::new(
            "DomainError",
            "abs is not defined for residue classes",
        )),
        DomainVal::Quantity(value) => value
            .absolute()
            .map(|q| quantity_value(q, value.unit.clone()))
            .map_err(map_scientific_error),
        DomainVal::RealBall(value) => value
            .checked_abs()
            .map(real_ball_value)
            .map_err(map_scientific_error),
    }
}

pub(crate) fn attribute(value: &DomainVal, name: &str) -> Option<Result<Value, DomainOpError>> {
    match value {
        DomainVal::Algebraic(value) => match name {
            "degree" => Some(Ok(Value::Int(value.degree() as i64))),
            "coefficients" => Some(Ok(Value::list(
                value
                    .coefficients()
                    .iter()
                    .cloned()
                    .map(|coefficient| {
                        Value::integer(coefficient)
                            .expect("validated algebraic coefficients satisfy the integer limit")
                    })
                    .collect(),
            ))),
            "lower" => Some(rational_value(value.lower().clone())),
            "upper" => Some(rational_value(value.upper().clone())),
            "approx" => Some(
                value
                    .approximate()
                    .map(Value::Float)
                    .map_err(map_scientific_error),
            ),
            _ => None,
        },
        DomainVal::Complex(value) => match name {
            "re" => Some(Ok(Value::Float(value.real()))),
            "im" => Some(Ok(Value::Float(value.imag()))),
            "conj" => Some(complex(value.conjugate().real(), value.conjugate().imag())),
            "abs" => Some(value.abs().map(Value::Float).map_err(map_approx_error)),
            "arg" => Some(Ok(Value::Float(value.arg()))),
            _ => None,
        },
        DomainVal::Decimal(value) => match name {
            "precision" => Some(Ok(Value::Int(i64::from(value.precision())))),
            "rounding" => Some(Ok(Value::str(value.rounding().name()))),
            _ => None,
        },
        DomainVal::Interval(value) => match name {
            "lo" => Some(Ok(Value::Float(value.lower()))),
            "hi" => Some(Ok(Value::Float(value.upper()))),
            "mid" => Some(Ok(Value::Float(value.midpoint()))),
            "width" => Some(value.width().map(Value::Float).map_err(map_interval_error)),
            _ => None,
        },
        DomainVal::Quaternion(value) => match name {
            "w" => Some(Ok(Value::Float(value.w()))),
            "x" => Some(Ok(Value::Float(value.x()))),
            "y" => Some(Ok(Value::Float(value.y()))),
            "z" => Some(Ok(Value::Float(value.z()))),
            "conj" => Some(Ok(quaternion_value(value.conjugate()))),
            "norm" => Some(value.norm().map(Value::Float).map_err(map_approx_error)),
            "inverse" => Some(
                value
                    .inverse()
                    .map(quaternion_value)
                    .map_err(map_approx_error),
            ),
            "normalized" => Some(
                value
                    .normalized()
                    .map(quaternion_value)
                    .map_err(map_approx_error),
            ),
            _ => None,
        },
        DomainVal::ModInt(value) => match name {
            "value" => Some(modular_integer(value.value())),
            "modulus" => Some(modular_integer(value.modulus())),
            "inverse" => Some(modular_inverse(*value).map(modint_value)),
            _ => None,
        },
        DomainVal::Quantity(value) => match name {
            "value_si" => Some(Ok(Value::Float(value.value_si()))),
            "unit" => Some(Ok(Value::str(value.unit_text()))),
            "dimensions" => Some(Ok(Value::list(
                value
                    .dimensions()
                    .into_iter()
                    .map(|dimension| Value::Int(i64::from(dimension)))
                    .collect(),
            ))),
            _ => None,
        },
        DomainVal::RealBall(value) => match name {
            "lo" => Some(Ok(Value::Float(value.lower()))),
            "hi" => Some(Ok(Value::Float(value.upper()))),
            "mid" => Some(Ok(Value::Float(value.midpoint()))),
            "radius" => Some(
                value
                    .radius()
                    .map(Value::Float)
                    .map_err(map_scientific_error),
            ),
            _ => None,
        },
    }
}

pub(crate) fn binary(
    op: BinOp,
    left: &Value,
    right: &Value,
) -> Option<Result<Value, DomainOpError>> {
    if !matches!(left, Value::Domain(_)) && !matches!(right, Value::Domain(_)) {
        return None;
    }
    let result = if is_real_ball(left) || is_real_ball(right) {
        real_ball_binary(op, left, right)
    } else if is_quantity(left) || is_quantity(right) {
        quantity_binary(op, left, right)
    } else if is_algebraic(left) || is_algebraic(right) {
        algebraic_binary(op, left, right)
    } else if is_interval(left) || is_interval(right) {
        interval_binary(op, left, right)
    } else if is_decimal(left) || is_decimal(right) {
        decimal_binary(op, left, right)
    } else if is_modint(left) || is_modint(right) {
        modint_binary(op, left, right)
    } else if is_quaternion(left) || is_quaternion(right) {
        quaternion_binary(op, left, right)
    } else {
        complex_binary(op, left, right)
    };
    Some(result)
}

fn algebraic_binary(op: BinOp, left: &Value, right: &Value) -> Result<Value, DomainOpError> {
    let (algebraic, rational, algebraic_on_left) = match (left, right) {
        (Value::Domain(value), right) if matches!(&**value, DomainVal::Algebraic(_)) => {
            let DomainVal::Algebraic(algebraic) = &**value else {
                unreachable!("guarded algebraic domain")
            };
            (algebraic, exact_rational(right, "algebraic scalar")?, true)
        }
        (left, Value::Domain(value)) if matches!(&**value, DomainVal::Algebraic(_)) => {
            let DomainVal::Algebraic(algebraic) = &**value else {
                unreachable!("guarded algebraic domain")
            };
            (algebraic, exact_rational(left, "algebraic scalar")?, false)
        }
        _ => {
            return Err(DomainOpError::new(
                "UnsupportedError",
                "arithmetic between two algebraic roots requires a resultant kernel",
            ))
        }
    };
    let result = match (op, algebraic_on_left) {
        (BinOp::Add, _) => algebraic.translated(&rational),
        (BinOp::Sub, true) => algebraic.translated(&(-rational)),
        (BinOp::Sub, false) => algebraic
            .negated()
            .and_then(|value| value.translated(&rational)),
        (BinOp::Mul, _) => algebraic.scaled(&rational),
        (BinOp::Div, true) if !rational.is_zero() => algebraic.scaled(&rational.recip()),
        _ => {
            return Err(DomainOpError::new(
                "UnsupportedError",
                "algebraic arithmetic supports exact-rational +, -, *, and right-hand /",
            ))
        }
    };
    result
        .map(|value| Value::Domain(Rc::new(DomainVal::Algebraic(value))))
        .map_err(map_scientific_error)
}

fn real_ball_binary(op: BinOp, left: &Value, right: &Value) -> Result<Value, DomainOpError> {
    let left = as_real_ball(left)?;
    if op == BinOp::Pow {
        let exponent = right
            .as_i64_exact()
            .and_then(|value| i32::try_from(value).ok())
            .ok_or_else(|| {
                DomainOpError::new(
                    "TypeError",
                    "real-ball exponent must be an exact i32 integer",
                )
            })?;
        return left
            .checked_powi(exponent)
            .map(real_ball_value)
            .map_err(map_scientific_error);
    }
    let right = as_real_ball(right)?;
    let result = match op {
        BinOp::Add => left.checked_add(right),
        BinOp::Sub => left.checked_sub(right),
        BinOp::Mul => left.checked_mul(right),
        BinOp::Div => left.checked_div(right),
        _ => {
            return Err(DomainOpError::new(
                "UnsupportedError",
                "real-ball arithmetic supports +, -, *, /, and exact integer powers",
            ))
        }
    };
    result.map(real_ball_value).map_err(map_scientific_error)
}

fn quantity_binary(op: BinOp, left: &Value, right: &Value) -> Result<Value, DomainOpError> {
    if op == BinOp::Pow {
        let quantity = as_quantity(left)?;
        return quantity_pow(quantity, right).map(|q| collapse(q, None));
    }
    let (left_unit, right_unit) = (
        as_quantity_val(left).and_then(|value| value.unit.clone()),
        as_quantity_val(right).and_then(|value| value.unit.clone()),
    );
    let (result, unit) = match (as_quantity(left), as_quantity(right)) {
        (Ok(l), Ok(r)) => match op {
            // A sum keeps the unit of its left operand (`1.5s + 250ms` is `1.75 s`).
            BinOp::Add | BinOp::Sub => {
                let action = if op == BinOp::Add { "add" } else { "subtract" };
                require_same_dims(action, l.dimensions(), r.dimensions())?;
                let sum = if op == BinOp::Add {
                    l.checked_add(r)
                } else {
                    l.checked_sub(r)
                };
                (sum, left_unit.or(right_unit))
            }
            BinOp::Mul => (l.checked_mul(r), None),
            BinOp::Div => (l.checked_div(r), None),
            _ => {
                return Err(DomainOpError::new(
                    "UnsupportedError",
                    "quantity arithmetic supports +, -, *, /, comparisons, and powers",
                ))
            }
        },
        // Scaling by a plain number keeps the quantity's unit.
        (Ok(quantity), Err(_)) if matches!(op, BinOp::Mul | BinOp::Div) => {
            let scalar = finite_scalar(right, "quantity scalar")?;
            let factor = if op == BinOp::Div {
                if scalar == 0.0 {
                    return Err(DomainOpError::new(
                        "DivisionByZero",
                        "quantity division by zero",
                    ));
                }
                1.0 / scalar
            } else {
                scalar
            };
            (quantity.checked_scale(factor), left_unit)
        }
        (Err(_), Ok(quantity)) if op == BinOp::Mul => (
            quantity.checked_scale(finite_scalar(left, "quantity scalar")?),
            right_unit,
        ),
        (Err(_), Ok(quantity)) if op == BinOp::Div => {
            let scalar = finite_scalar(left, "quantity scalar")?;
            if quantity.value_si() == 0.0 {
                return Err(DomainOpError::new(
                    "DivisionByZero",
                    "quantity division by zero",
                ));
            }
            let mut dimensions = quantity.dimensions();
            for dimension in &mut dimensions {
                *dimension = dimension.checked_neg().ok_or_else(|| {
                    DomainOpError::new("ResourceLimit", "unit exponent exceeds i16 bounds")
                })?;
            }
            (
                Quantity64::from_si(scalar / quantity.value_si(), dimensions),
                None,
            )
        }
        (l, r) if matches!(op, BinOp::Add | BinOp::Sub) => {
            let quantity = l.or(r)?;
            let verb = if op == BinOp::Add { "add" } else { "subtract" };
            let preposition = if op == BinOp::Add { "to" } else { "from" };
            return Err(DomainOpError::new(
                "DimensionError",
                format!(
                    "cannot {verb} a plain number {preposition} {}; a number has no dimension (write `2 * 1s`, not `2 + 1s`, or compare magnitudes with `.value_in(\"s\")`)",
                    sema_core::units::describe_dims(quantity.dimensions())
                ),
            ));
        }
        _ => {
            return Err(DomainOpError::new(
                "UnsupportedError",
                "quantity arithmetic supports +, -, *, /, comparisons, and powers",
            ))
        }
    };
    result
        .map(|q| collapse(q, unit))
        .map_err(map_scientific_error)
}

/// `q ** n`: an integer power multiplies every exponent; a non-integer power
/// (`area ** 0.5`) is allowed only when every resulting exponent is integral.
fn quantity_pow(quantity: Quantity64, exponent: &Value) -> Result<Quantity64, DomainOpError> {
    if let Some(power) = exponent.as_i64_exact() {
        let power = i32::try_from(power).map_err(|_| {
            DomainOpError::new(
                "ResourceLimit",
                format!(
                    "quantity exponent exceeds the dimension exponent bound ±{}",
                    sema_core::units::MAX_EXPONENT
                ),
            )
        })?;
        return quantity.checked_pow(power).map_err(map_scientific_error);
    }
    let power = exponent
        .as_f64()
        .filter(|power| power.is_finite())
        .ok_or_else(|| {
            DomainOpError::new("TypeError", "a quantity exponent must be a finite number")
        })?;
    quantity_root(quantity, power, &format!("** {power}"))
}

fn quantity_root(
    quantity: Quantity64,
    power: f64,
    spelled: &str,
) -> Result<Quantity64, DomainOpError> {
    let mut dimensions = [0i16; 7];
    for (target, dimension) in dimensions.iter_mut().zip(quantity.dimensions()) {
        let scaled = f64::from(dimension) * power;
        let rounded = scaled.round();
        if (scaled - rounded).abs() > 1e-9 {
            return Err(DomainOpError::new(
                "DimensionError",
                format!(
                    "{spelled} of {} leaves a non-integral dimension exponent",
                    sema_core::units::describe_dims(quantity.dimensions())
                ),
            ));
        }
        if rounded.abs() > f64::from(sema_core::units::MAX_EXPONENT) {
            return Err(DomainOpError::new(
                "ResourceLimit",
                format!(
                    "{spelled} of {} exceeds the dimension exponent bound ±{}",
                    sema_core::units::describe_dims(quantity.dimensions()),
                    sema_core::units::MAX_EXPONENT
                ),
            ));
        }
        *target = rounded as i16;
    }
    let value = quantity.value_si().powf(power);
    if value.is_nan() {
        return Err(DomainOpError::new(
            "DomainError",
            format!("{spelled} of a negative quantity"),
        ));
    }
    Quantity64::from_si(value, dimensions).map_err(map_scientific_error)
}

/// A product or quotient whose dimensions cancel is a plain number (§5.55):
/// `90s / 1.5s` is `60.0`, not a dimensionless quantity.
fn collapse(value: Quantity64, unit: Option<Rc<str>>) -> Value {
    if value.dimensions() == sema_core::units::DIMENSIONLESS {
        Value::Float(value.value_si())
    } else {
        quantity_value(value, unit)
    }
}

pub(crate) fn is_quantity_val(value: &DomainVal) -> bool {
    matches!(value, DomainVal::Quantity(_))
}

/// The SI seconds of a time-dimensioned quantity value — how every
/// duration-valued clause (`time=`, `window=`, bridge `timeout`) reads its
/// argument.
pub(crate) fn duration_seconds(value: &Value) -> Option<f64> {
    match value {
        Value::Domain(domain) => match &**domain {
            DomainVal::Quantity(quantity) if quantity.dimensions() == sema_core::units::TIME => {
                Some(quantity.value_si())
            }
            _ => None,
        },
        _ => None,
    }
}

fn decimal_binary(op: BinOp, left: &Value, right: &Value) -> Result<Value, DomainOpError> {
    let left = as_decimal(left)?;
    if op == BinOp::Pow {
        let exponent = right.as_i64_exact().ok_or_else(|| {
            DomainOpError::new("TypeError", "decimal exponent must be an exact i64 integer")
        })?;
        return left.checked_pow(exponent).map(decimal_value);
    }
    left.checked_binary(op, as_decimal(right)?)
        .map(decimal_value)
}

fn quaternion_binary(op: BinOp, left: &Value, right: &Value) -> Result<Value, DomainOpError> {
    let left = as_quaternion(left)?;
    let right = as_quaternion(right)?;
    match op {
        BinOp::Add => quaternion(
            left.w() + right.w(),
            left.x() + right.x(),
            left.y() + right.y(),
            left.z() + right.z(),
        ),
        BinOp::Sub => quaternion(
            left.w() - right.w(),
            left.x() - right.x(),
            left.y() - right.y(),
            left.z() - right.z(),
        ),
        BinOp::Mul => left
            .hamilton_product(right)
            .map(quaternion_value)
            .map_err(map_approx_error),
        BinOp::Div => {
            let inverse = right.inverse().map_err(|error| match error {
                ApproxDomainError::ZeroMagnitude { .. } => {
                    DomainOpError::new("DivisionByZero", "quaternion denominator is zero")
                }
                error => map_approx_error(error),
            })?;
            left.hamilton_product(inverse)
                .map(quaternion_value)
                .map_err(map_approx_error)
        }
        _ => Err(DomainOpError::new(
            "TypeError",
            format!("operator {op:?} is not defined for quaternion values"),
        )),
    }
}

fn modint_binary(op: BinOp, left: &Value, right: &Value) -> Result<Value, DomainOpError> {
    if op == BinOp::Pow {
        let base = as_modint(left)?;
        let exponent = right.as_i64_exact().ok_or_else(|| {
            DomainOpError::new("TypeError", "modint exponent must be an exact i64 integer")
        })?;
        return modular_pow(base, exponent).map(modint_value);
    }
    let left = as_modint(left)?;
    let right = as_modint(right)?;
    if left.modulus() != right.modulus() {
        return Err(DomainOpError::new(
            "DomainError",
            "modint operands must have the same modulus",
        ));
    }
    let modulus = left.modulus() as u128;
    let value = match op {
        BinOp::Add => (left.value() as u128 + right.value() as u128) % modulus,
        BinOp::Sub => (left.value() as u128 + modulus - right.value() as u128) % modulus,
        BinOp::Mul => left.value() as u128 * right.value() as u128 % modulus,
        BinOp::Div => {
            if right.value() == 0 {
                return Err(DomainOpError::new(
                    "DivisionByZero",
                    "modint denominator is zero",
                ));
            }
            let inverse = modular_inverse(right)?;
            left.value() as u128 * inverse.value() as u128 % modulus
        }
        _ => {
            return Err(DomainOpError::new(
                "TypeError",
                format!("operator {op:?} is not defined for modint values"),
            ))
        }
    };
    Ok(modint_value(ModIntVal {
        value: value as u64,
        modulus: left.modulus(),
    }))
}

fn complex_binary(op: BinOp, left: &Value, right: &Value) -> Result<Value, DomainOpError> {
    (|| {
        let left = as_complex(left)?;
        let right = as_complex(right)?;
        let value = match op {
            BinOp::Add => left.checked_add(right),
            BinOp::Sub => left.checked_sub(right),
            BinOp::Mul => left.checked_mul(right),
            BinOp::Div => left.checked_div(right),
            _ => {
                return Err(DomainOpError::new(
                    "TypeError",
                    format!("operator {op:?} is not defined for complex values"),
                ))
            }
        }
        .map_err(map_approx_error)?;
        complex(value.real(), value.imag())
    })()
}

fn interval_binary(op: BinOp, left: &Value, right: &Value) -> Result<Value, DomainOpError> {
    if op == BinOp::Pow {
        let base = as_interval(left)?;
        let exponent = right.as_i64_exact().ok_or_else(|| {
            DomainOpError::new(
                "TypeError",
                "interval exponentiation requires an exact i32 exponent",
            )
        })?;
        let exponent = i32::try_from(exponent).map_err(|_| {
            DomainOpError::new(
                "ResourceLimit",
                "interval exponent exceeds the bounded i32 work domain",
            )
        })?;
        return base
            .checked_powi(exponent)
            .map(interval_value)
            .map_err(map_interval_error);
    }
    let left = as_interval(left)?;
    let right = as_interval(right)?;
    let value = match op {
        BinOp::Add => left.checked_add(right),
        BinOp::Sub => left.checked_sub(right),
        BinOp::Mul => left.checked_mul(right),
        BinOp::Div => left.checked_div(right),
        _ => {
            return Err(DomainOpError::new(
                "TypeError",
                format!("operator {op:?} is not defined for interval values"),
            ))
        }
    }
    .map_err(map_interval_error)?;
    Ok(interval_value(value))
}

/// `math.<name>` given a quantity it cannot take: the one DimensionError
/// wording for every math member except `sqrt` (D155).
pub(crate) fn quantity_math_error(name: &str, quantity: &Value) -> DomainOpError {
    dimensionless_math_error(
        name,
        as_quantity_val(quantity).map_or(sema_core::units::DIMENSIONLESS, |q| q.dimensions()),
    )
}

fn dimensionless_math_error(name: &str, dims: [i16; 7]) -> DomainOpError {
    DomainOpError::new(
        "DimensionError",
        format!(
            "math.{name} requires a dimensionless argument, got {}; divide by a reference quantity first (`math.{name}(x / 1nm)`)",
            sema_core::units::describe_dims(dims)
        ),
    )
}

pub(crate) fn math_unary(name: &str, value: &DomainVal) -> Result<Value, DomainOpError> {
    match value {
        DomainVal::Algebraic(_) => Err(DomainOpError::new(
            "DomainError",
            format!("math.{name} is not certified for algebraic values"),
        )),
        DomainVal::Complex(value) => {
            let result = match name {
                "sqrt" => value.sqrt(),
                "exp" => value.exp(),
                "log" | "ln" => value.log(),
                "sin" => value.sin(),
                "cos" => value.cos(),
                "tan" => value.tan(),
                _ => {
                    return Err(DomainOpError::new(
                        "DomainError",
                        format!("math.{name} is not defined for complex values"),
                    ))
                }
            }
            .map_err(map_approx_error)?;
            complex(result.real(), result.imag())
        }
        DomainVal::Decimal(_) => Err(DomainOpError::new(
            "DomainError",
            format!("math.{name} is not implemented for decimal values"),
        )),
        DomainVal::Interval(value) => {
            let result = match name {
                "sqrt" => value.checked_sqrt(),
                "exp" => value.checked_exp(),
                "log" | "ln" => value.checked_log(),
                _ => {
                    return Err(DomainOpError::new(
                        "DomainError",
                        format!("math.{name} is not certified for interval values"),
                    ))
                }
            }
            .map_err(map_interval_error)?;
            Ok(interval_value(result))
        }
        DomainVal::Quaternion(_) => Err(DomainOpError::new(
            "DomainError",
            format!("math.{name} is not defined for quaternion values"),
        )),
        DomainVal::ModInt(_) => Err(DomainOpError::new(
            "DomainError",
            format!("math.{name} is not defined for residue classes"),
        )),
        // sqrt halves every exponent (it must stay integral); every other
        // math function is transcendental and needs a dimensionless argument,
        // which is a plain number by construction.
        DomainVal::Quantity(value) if name == "sqrt" => {
            quantity_root(value.q, 0.5, "math.sqrt").map(|q| collapse(q, None))
        }
        DomainVal::Quantity(value) => Err(dimensionless_math_error(name, value.dimensions())),
        DomainVal::RealBall(value) => {
            let result = match name {
                "sqrt" => value.checked_sqrt(),
                "exp" => value.checked_exp(),
                "log" | "ln" => value.checked_log(),
                _ => {
                    return Err(DomainOpError::new(
                        "DomainError",
                        format!("math.{name} is not certified for real-ball values"),
                    ))
                }
            };
            result.map(real_ball_value).map_err(map_scientific_error)
        }
    }
}

pub(crate) fn rotate(value: &Value, vector: &Value) -> Result<Value, DomainOpError> {
    let quaternion = as_quaternion(value)?;
    let items = match vector {
        Value::List(items) => items.borrow().clone(),
        Value::Tuple(items) => items.to_vec(),
        other => {
            return Err(DomainOpError::new(
                "TypeError",
                format!(
                    "rotate expects a three-number vector, got {}",
                    other.type_name()
                ),
            ))
        }
    };
    if items.len() != 3 {
        return Err(DomainOpError::new(
            "ShapeError",
            format!(
                "rotate expects a length-3 vector, got length {}",
                items.len()
            ),
        ));
    }
    let component = |value: &Value| {
        value
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| {
                DomainOpError::new(
                    "DomainError",
                    "rotate vector components must be finite f64-representable numbers",
                )
            })
    };
    let vector = [
        component(&items[0])?,
        component(&items[1])?,
        component(&items[2])?,
    ];
    quaternion
        .rotate_vector(vector)
        .map(|values| Value::list(values.into_iter().map(Value::Float).collect()))
        .map_err(map_approx_error)
}

pub(crate) fn slerp(start: &Value, end: &Value, t: &Value) -> Result<Value, DomainOpError> {
    let start = as_quaternion(start)?;
    let end = as_quaternion(end)?;
    let t = t
        .as_f64()
        .filter(|value| value.is_finite())
        .ok_or_else(|| {
            DomainOpError::new(
                "DomainError",
                "slerp interpolation parameter must be a finite f64-representable number",
            )
        })?;
    start
        .slerp_shortest(end, t)
        .map(quaternion_value)
        .map_err(map_approx_error)
}

/// `==`/`!=` follow the comparison rule (D155): a quantity equals only a
/// quantity of the same dimension, so comparing across dimensions or against a
/// plain number is a `DimensionError`. Non-numeric operands (`None`, strings,
/// containers) stay structurally unequal.
pub(crate) fn check_quantity_equality(left: &Value, right: &Value) -> Result<(), DomainOpError> {
    let (quantity_left, quantity_right) = (is_quantity(left), is_quantity(right));
    let comparable = |value: &Value| is_quantity(value) || value.is_numeric_scalar();
    if !(quantity_left || quantity_right) || !comparable(left) || !comparable(right) {
        return Ok(());
    }
    match compare(left, right) {
        Some(Err(error)) if error.kind == "DimensionError" => Err(error),
        _ => Ok(()),
    }
}

pub(crate) fn compare(left: &Value, right: &Value) -> Option<Result<Ordering, DomainOpError>> {
    if is_quantity(left) || is_quantity(right) {
        return Some(match (as_quantity(left), as_quantity(right)) {
            (Ok(left), Ok(right)) if left.dimensions() == right.dimensions() => left
                .value_si()
                .partial_cmp(&right.value_si())
                .ok_or_else(|| DomainOpError::new("DomainError", "quantity is not ordered")),
            (Ok(left), Ok(right)) => Err(DomainOpError::new(
                "DimensionError",
                dimension_mismatch("compare", left.dimensions(), right.dimensions()),
            )),
            (quantity, other_quantity) => {
                let other = if is_quantity(left) { right } else { left };
                let dims = quantity
                    .or(other_quantity)
                    .map(Quantity64::dimensions)
                    .unwrap_or_default();
                if other.is_numeric_scalar() {
                    Err(DomainOpError::new(
                        "DimensionError",
                        format!(
                            "cannot compare {} with a plain number; compare against a quantity (`t < 2s`) or a converted magnitude (`t.value_in(\"s\") < 2`)",
                            sema_core::units::describe_dims(dims)
                        ),
                    ))
                } else {
                    Err(DomainOpError::new(
                        "TypeError",
                        format!("cannot compare a quantity with {}", other.type_name()),
                    ))
                }
            }
        });
    }
    match (left, right) {
        (Value::Domain(left), right)
            if matches!(&**left, DomainVal::Algebraic(_))
                && matches!(right, Value::Int(_) | Value::BigInt(_) | Value::Rational(_)) =>
        {
            let DomainVal::Algebraic(left) = &**left else {
                unreachable!("algebraic guard");
            };
            Some(
                exact_rational(right, "algebraic comparison operand")
                    .map(|right| left.compare_rational(&right)),
            )
        }
        (left, Value::Domain(right))
            if matches!(&**right, DomainVal::Algebraic(_))
                && matches!(left, Value::Int(_) | Value::BigInt(_) | Value::Rational(_)) =>
        {
            let DomainVal::Algebraic(right) = &**right else {
                unreachable!("algebraic guard");
            };
            Some(
                exact_rational(left, "algebraic comparison operand")
                    .map(|left| right.compare_rational(&left).reverse()),
            )
        }
        _ => None,
    }
}

pub(crate) fn contains(
    container: &DomainVal,
    candidate: &Value,
) -> Option<Result<bool, DomainOpError>> {
    match container {
        DomainVal::Interval(container) => Some(match candidate {
            Value::Domain(candidate) => match &**candidate {
                DomainVal::Interval(candidate) => Ok(container.contains_interval(*candidate)),
                _ => Err(DomainOpError::new(
                    "TypeError",
                    "interval membership accepts a finite real or interval",
                )),
            },
            candidate if candidate.is_numeric_scalar() => candidate
                .as_f64()
                .filter(|value| value.is_finite())
                .map(|value| container.contains(value))
                .ok_or_else(|| {
                    DomainOpError::new(
                        "DomainError",
                        "interval membership requires a finite f64-representable real",
                    )
                }),
            _ => Err(DomainOpError::new(
                "TypeError",
                "interval membership accepts a finite real or interval",
            )),
        }),
        DomainVal::RealBall(container) => Some(match candidate {
            Value::Domain(candidate) => match &**candidate {
                DomainVal::RealBall(candidate) => Ok(container.lower() <= candidate.lower()
                    && candidate.upper() <= container.upper()),
                _ => Err(DomainOpError::new(
                    "TypeError",
                    "real-ball membership accepts a finite real or real ball",
                )),
            },
            candidate if candidate.is_numeric_scalar() => candidate
                .as_f64()
                .filter(|value| value.is_finite())
                .map(|value| container.lower() <= value && value <= container.upper())
                .ok_or_else(|| {
                    DomainOpError::new(
                        "DomainError",
                        "real-ball membership requires a finite f64-representable real",
                    )
                }),
            _ => Err(DomainOpError::new(
                "TypeError",
                "real-ball membership accepts a finite real or real ball",
            )),
        }),
        _ => None,
    }
}

fn exact_integer_values(value: &Value, label: &str) -> Result<Vec<BigInt>, DomainOpError> {
    let values = match value {
        Value::List(values) => values.borrow().clone(),
        Value::Tuple(values) => values.as_ref().clone(),
        other => {
            return Err(DomainOpError::new(
                "TypeError",
                format!(
                    "{label} must be a list or tuple of exact integers, got {}",
                    other.type_name()
                ),
            ))
        }
    };
    values
        .iter()
        .map(|value| {
            value.as_bigint().ok_or_else(|| {
                DomainOpError::new("TypeError", format!("{label} must contain exact integers"))
            })
        })
        .collect()
}

fn exact_rational(value: &Value, label: &str) -> Result<num_rational::BigRational, DomainOpError> {
    match value {
        Value::Int(value) => Ok(num_rational::BigRational::from_integer(BigInt::from(
            *value,
        ))),
        Value::BigInt(value) => Ok(num_rational::BigRational::from_integer((**value).clone())),
        Value::Rational(value) => Ok((**value).clone()),
        other => Err(DomainOpError::new(
            "TypeError",
            format!(
                "{label} must be an exact int or rational, got {}",
                other.type_name()
            ),
        )),
    }
}

fn rational_value(value: num_rational::BigRational) -> Result<Value, DomainOpError> {
    Value::rational(value.numer().clone(), value.denom().clone())
        .map_err(|error| DomainOpError::new("ResourceLimit", error.to_string()))
}

fn finite_scalar(value: &Value, label: &str) -> Result<f64, DomainOpError> {
    value
        .as_f64()
        .filter(|value| value.is_finite())
        .ok_or_else(|| {
            DomainOpError::new(
                "DomainError",
                format!("{label} must be a finite f64-representable number"),
            )
        })
}

fn as_real_ball(value: &Value) -> Result<RealBall64, DomainOpError> {
    match value {
        Value::Domain(value) => match &**value {
            DomainVal::RealBall(value) => Ok(value.clone()),
            other => Err(DomainOpError::new(
                "TypeError",
                format!(
                    "real-ball arithmetic does not accept {} values",
                    type_name(other)
                ),
            )),
        },
        value if value.is_numeric_scalar() => {
            RealBall64::new(finite_scalar(value, "real-ball scalar")?, 0.0)
                .map_err(map_scientific_error)
        }
        other => Err(DomainOpError::new(
            "TypeError",
            format!("real-ball arithmetic does not accept {}", other.type_name()),
        )),
    }
}

fn as_quantity(value: &Value) -> Result<Quantity64, DomainOpError> {
    match value {
        Value::Domain(value) => match &**value {
            DomainVal::Quantity(value) => Ok(value.q),
            other => Err(DomainOpError::new(
                "TypeError",
                format!(
                    "quantity arithmetic does not accept {} values",
                    type_name(other)
                ),
            )),
        },
        other => Err(DomainOpError::new(
            "TypeError",
            format!("quantity arithmetic does not accept {}", other.type_name()),
        )),
    }
}

fn as_complex(value: &Value) -> Result<Complex64, DomainOpError> {
    match value {
        Value::Domain(value) => match &**value {
            DomainVal::Complex(value) => Ok(*value),
            other => Err(DomainOpError::new(
                "TypeError",
                format!(
                    "complex arithmetic does not accept {} values",
                    type_name(other)
                ),
            )),
        },
        value if value.is_numeric_scalar() => value
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| {
                DomainOpError::new(
                    "DomainError",
                    "complex arithmetic requires a finite f64-representable real operand",
                )
            })
            .and_then(|value| Complex64::from_real(value).map_err(map_approx_error)),
        value => Err(DomainOpError::new(
            "TypeError",
            format!("complex arithmetic does not accept {}", value.type_name()),
        )),
    }
}

fn as_decimal(value: &Value) -> Result<&DecimalVal, DomainOpError> {
    match value {
        Value::Domain(value) => match &**value {
            DomainVal::Decimal(value) => Ok(value),
            other => Err(DomainOpError::new(
                "TypeError",
                format!(
                    "decimal arithmetic does not accept {} values",
                    type_name(other)
                ),
            )),
        },
        other => Err(DomainOpError::new(
            "TypeError",
            format!("decimal arithmetic does not accept {}", other.type_name()),
        )),
    }
}

fn as_interval(value: &Value) -> Result<Interval64, DomainOpError> {
    match value {
        Value::Domain(value) => match &**value {
            DomainVal::Interval(value) => Ok(*value),
            other => Err(DomainOpError::new(
                "TypeError",
                format!(
                    "interval arithmetic does not accept {} values",
                    type_name(other)
                ),
            )),
        },
        value if value.is_numeric_scalar() => value
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| {
                DomainOpError::new(
                    "DomainError",
                    "interval arithmetic requires a finite f64-representable real operand",
                )
            })
            .and_then(|value| Interval64::point(value).map_err(map_interval_error)),
        value => Err(DomainOpError::new(
            "TypeError",
            format!("interval arithmetic does not accept {}", value.type_name()),
        )),
    }
}

fn as_quaternion(value: &Value) -> Result<Quaternion64, DomainOpError> {
    match value {
        Value::Domain(value) => match &**value {
            DomainVal::Quaternion(value) => Ok(*value),
            _ => Err(DomainOpError::new(
                "TypeError",
                format!(
                    "quaternion arithmetic does not accept {} values",
                    type_name(value)
                ),
            )),
        },
        other => Err(DomainOpError::new(
            "TypeError",
            format!(
                "quaternion arithmetic does not accept {}",
                other.type_name()
            ),
        )),
    }
}

fn as_modint(value: &Value) -> Result<ModIntVal, DomainOpError> {
    match value {
        Value::Domain(value) => match &**value {
            DomainVal::ModInt(value) => Ok(*value),
            other => Err(DomainOpError::new(
                "TypeError",
                format!(
                    "modint arithmetic does not accept {} values",
                    type_name(other)
                ),
            )),
        },
        other => Err(DomainOpError::new(
            "TypeError",
            format!("modint arithmetic does not accept {}", other.type_name()),
        )),
    }
}

fn modular_inverse(value: ModIntVal) -> Result<ModIntVal, DomainOpError> {
    let (mut old_r, mut r) = (value.value() as i128, value.modulus() as i128);
    let (mut old_s, mut s) = (1_i128, 0_i128);
    while r != 0 {
        let quotient = old_r / r;
        (old_r, r) = (r, old_r - quotient * r);
        (old_s, s) = (s, old_s - quotient * s);
    }
    if old_r != 1 {
        return Err(DomainOpError::new(
            "DomainError",
            format!(
                "{} has no multiplicative inverse modulo {}",
                value.value(),
                value.modulus()
            ),
        ));
    }
    Ok(ModIntVal {
        value: old_s.rem_euclid(value.modulus() as i128) as u64,
        modulus: value.modulus(),
    })
}

fn modular_pow(mut base: ModIntVal, exponent: i64) -> Result<ModIntVal, DomainOpError> {
    let mut power = exponent.unsigned_abs();
    if exponent < 0 {
        base = modular_inverse(base)?;
    }
    let modulus = base.modulus() as u128;
    let mut result = 1_u128;
    let mut factor = base.value() as u128;
    while power != 0 {
        if power & 1 == 1 {
            result = result * factor % modulus;
        }
        factor = factor * factor % modulus;
        power >>= 1;
    }
    Ok(ModIntVal {
        value: result as u64,
        modulus: base.modulus(),
    })
}

fn is_algebraic(value: &Value) -> bool {
    matches!(value, Value::Domain(value) if matches!(&**value, DomainVal::Algebraic(_)))
}

fn is_quantity(value: &Value) -> bool {
    matches!(value, Value::Domain(value) if matches!(&**value, DomainVal::Quantity(_)))
}

fn is_real_ball(value: &Value) -> bool {
    matches!(value, Value::Domain(value) if matches!(&**value, DomainVal::RealBall(_)))
}

fn is_interval(value: &Value) -> bool {
    matches!(value, Value::Domain(value) if matches!(&**value, DomainVal::Interval(_)))
}

fn is_decimal(value: &Value) -> bool {
    matches!(value, Value::Domain(value) if matches!(&**value, DomainVal::Decimal(_)))
}

fn is_quaternion(value: &Value) -> bool {
    matches!(value, Value::Domain(value) if matches!(&**value, DomainVal::Quaternion(_)))
}

fn is_modint(value: &Value) -> bool {
    matches!(value, Value::Domain(value) if matches!(&**value, DomainVal::ModInt(_)))
}

fn quantity_value(value: Quantity64, unit: Option<Rc<str>>) -> Value {
    Value::Domain(Rc::new(DomainVal::Quantity(QuantityVal { q: value, unit })))
}

fn real_ball_value(value: RealBall64) -> Value {
    Value::Domain(Rc::new(DomainVal::RealBall(value)))
}

fn interval_value(value: Interval64) -> Value {
    Value::Domain(Rc::new(DomainVal::Interval(value)))
}

fn decimal_value(value: DecimalVal) -> Value {
    Value::Domain(Rc::new(DomainVal::Decimal(value)))
}

fn quaternion_value(value: Quaternion64) -> Value {
    Value::Domain(Rc::new(DomainVal::Quaternion(value)))
}

fn modint_value(value: ModIntVal) -> Value {
    Value::Domain(Rc::new(DomainVal::ModInt(value)))
}

fn modular_integer(value: u64) -> Result<Value, DomainOpError> {
    Value::integer(BigInt::from(value))
        .map_err(|error| DomainOpError::new("ResourceLimit", error.to_string()))
}

fn map_approx_error(error: ApproxDomainError) -> DomainOpError {
    let kind = match error {
        ApproxDomainError::ZeroDenominator { .. } => "DivisionByZero",
        ApproxDomainError::NonFiniteInput { .. }
        | ApproxDomainError::NonFiniteOutput { .. }
        | ApproxDomainError::ZeroMagnitude { .. }
        | ApproxDomainError::InvalidRadius { .. }
        | ApproxDomainError::InterpolationOutOfRange { .. }
        | _ => "DomainError",
    };
    DomainOpError::new(kind, error.to_string())
}

fn map_scientific_error(error: ScientificDomainError) -> DomainOpError {
    let kind = match &error {
        ScientificDomainError::IncompatibleUnits { .. } => "DimensionError",
        ScientificDomainError::UnknownUnit(_) | ScientificDomainError::InvalidUnit(_) => {
            "UnitError"
        }
        ScientificDomainError::NonFinite(_) | ScientificDomainError::Domain(_) => "DomainError",
        ScientificDomainError::Resource(_) => "ResourceLimit",
    };
    let message = error.to_string();
    let message = match message
        .strip_prefix(kind)
        .and_then(|rest| rest.strip_prefix(": "))
    {
        Some(rest) => rest.to_string(),
        None => message,
    };
    DomainOpError::new(kind, message)
}

fn map_interval_error(error: IntervalError) -> DomainOpError {
    let kind = match error {
        IntervalError::NonFiniteInput { .. } | IntervalError::Domain { .. } => "DomainError",
        IntervalError::InvalidBounds { .. } => "ValueError",
        IntervalError::ZeroInDenominator { .. } => "DivisionByZero",
        IntervalError::Overflow { .. } | IntervalError::EnclosureFailure { .. } | _ => {
            "OverflowError"
        }
    };
    DomainOpError::new(kind, error.to_string())
}
