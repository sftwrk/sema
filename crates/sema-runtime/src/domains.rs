use std::rc::Rc;

use num_bigint::BigInt;
use num_traits::ToPrimitive;
use sema_core::ast::BinOp;
use sema_math::{ApproxDomainError, Complex64, Interval64, IntervalError, Quaternion64};

use crate::decimal::{DecimalRounding, DecimalVal};
use crate::value::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum DomainVal {
    Complex(Complex64),
    Decimal(DecimalVal),
    Interval(Interval64),
    ModInt(ModIntVal),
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
    Ok(modint_value(ModIntVal {
        value: reduced
            .to_u64()
            .expect("nonnegative residue below u64 modulus"),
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
        DomainVal::Complex(_) => "complex",
        DomainVal::Decimal(_) => "decimal",
        DomainVal::Interval(_) => "interval",
        DomainVal::ModInt(_) => "modint",
        DomainVal::Quaternion(_) => "quaternion",
    }
}

pub(crate) fn display(value: &DomainVal) -> String {
    match value {
        DomainVal::Complex(value) => {
            format!("complex({:?}, {:?})", value.real(), value.imag())
        }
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
    }
}

pub(crate) fn truthy(value: &DomainVal) -> bool {
    match value {
        DomainVal::Complex(value) => value.real() != 0.0 || value.imag() != 0.0,
        DomainVal::Decimal(value) => !value.is_zero(),
        DomainVal::Interval(value) => value.lower() != 0.0 || value.upper() != 0.0,
        DomainVal::Quaternion(value) => {
            value.w() != 0.0 || value.x() != 0.0 || value.y() != 0.0 || value.z() != 0.0
        }
        DomainVal::ModInt(value) => value.value() != 0,
    }
}

pub(crate) fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Domain(left), Value::Domain(right)) => match (&**left, &**right) {
            (DomainVal::Complex(left), DomainVal::Complex(right)) => left == right,
            (DomainVal::Decimal(left), DomainVal::Decimal(right)) => left.same_number(right),
            (DomainVal::Interval(left), DomainVal::Interval(right)) => left == right,
            (DomainVal::Quaternion(left), DomainVal::Quaternion(right)) => left == right,
            (DomainVal::ModInt(left), DomainVal::ModInt(right)) => left == right,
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
        _ => false,
    }
}

pub(crate) fn negate(value: &DomainVal) -> Result<Value, DomainOpError> {
    match value {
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
    }
}

pub(crate) fn abs(value: &DomainVal) -> Result<Value, DomainOpError> {
    match value {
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
    }
}

pub(crate) fn attribute(value: &DomainVal, name: &str) -> Option<Result<Value, DomainOpError>> {
    match value {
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
    let result = if is_interval(left) || is_interval(right) {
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

pub(crate) fn math_unary(name: &str, value: &DomainVal) -> Result<Value, DomainOpError> {
    match value {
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

pub(crate) fn contains(
    container: &DomainVal,
    candidate: &Value,
) -> Option<Result<bool, DomainOpError>> {
    let DomainVal::Interval(container) = container else {
        return None;
    };
    Some(match candidate {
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
    })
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
