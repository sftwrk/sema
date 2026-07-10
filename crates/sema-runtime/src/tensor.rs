//! Native n-dimensional tensors (LANGUAGE §5.32): a CPU dense-f64 backend with
//! NumPy/PyTorch-shaped elementwise ops, scalar broadcasting, matmul, reductions
//! and elementwise math — with dimension safety (mismatched shapes are a typed
//! `ShapeError`, never a silent misalignment). The representation is behind
//! `Value::Tensor`; a GPU/accelerated backend (candle/wgpu) swaps in under the
//! same ops (RUNTIME §2.2 discipline).

use std::rc::Rc;

use sema_core::ast::BinOp;
use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::*;

pub const MAX_TENSOR_ELEMENTS: usize = 1_000_000;
pub const MAX_TENSOR_RANK: usize = 128;
const MAX_MATMUL_SCALAR_PRODUCTS: usize = 10_000_000;
pub const MAX_TENSOR_REDUCTION_WORK: usize = 10_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TensorBuildError {
    Shape(String),
    Resource(String),
    Overflow(String),
}

pub enum TensorOpError {
    Domain(String),
    Overflow(String),
}

pub fn tensor(shape: Vec<usize>, data: Vec<f64>) -> Value {
    try_tensor(shape, data).expect("internal tensor constructor requires a valid bounded shape")
}

pub fn try_tensor(shape: Vec<usize>, data: Vec<f64>) -> Result<Value, TensorBuildError> {
    validate_shape_data(&shape, data.len())?;
    Ok(Value::Tensor(Rc::new(TensorVal { shape, data })))
}

pub fn checked_numel(shape: &[usize]) -> Result<usize, String> {
    let mut elements = 1_usize;
    for dimension in shape {
        if *dimension > MAX_TENSOR_ELEMENTS {
            return Err(format!(
                "tensor dimension {dimension} exceeds the {MAX_TENSOR_ELEMENTS}-element limit"
            ));
        }
        elements = elements
            .checked_mul(*dimension)
            .ok_or_else(|| "tensor shape product overflows usize".to_string())?;
        if elements > MAX_TENSOR_ELEMENTS {
            return Err(format!(
                "tensor exceeds the {MAX_TENSOR_ELEMENTS}-element limit"
            ));
        }
    }
    Ok(elements)
}

fn checked_matmul_work(dimensions: &[usize]) -> Result<(), String> {
    let mut products = 1_usize;
    for dimension in dimensions {
        products = products
            .checked_mul(*dimension)
            .ok_or_else(|| "matmul work estimate overflows usize".to_string())?;
    }
    if products > MAX_MATMUL_SCALAR_PRODUCTS {
        return Err(format!(
            "matmul requires {products} scalar products, exceeding the {MAX_MATMUL_SCALAR_PRODUCTS}-operation limit"
        ));
    }
    Ok(())
}

/// Build a tensor from a (possibly nested) list/number value, inferring shape.
/// Idempotent: a value that is already a tensor is returned unchanged.
/// IEEE NaN and infinity are valid tensor payloads; operations that have a
/// restricted real domain reject them at the operation boundary.
pub fn from_value(v: &Value) -> Result<Value, TensorBuildError> {
    if let Value::Tensor(tensor) = v {
        validate_tensor(tensor)?;
        return Ok(v.clone());
    }
    let mut shape = Vec::new();
    let mut data = Vec::new();
    let mut leaf_depth = None;
    flatten_into(v, &mut shape, &mut data, &mut leaf_depth, 0)?;
    let expected = checked_numel(&shape).map_err(TensorBuildError::Resource)?;
    if expected != data.len() {
        return Err(TensorBuildError::Shape(format!(
            "tensor shape requires {expected} elements, got {}",
            data.len()
        )));
    }
    try_tensor(shape, data)
}

fn flatten_into(
    v: &Value,
    shape: &mut Vec<usize>,
    data: &mut Vec<f64>,
    leaf_depth: &mut Option<usize>,
    depth: usize,
) -> Result<(), TensorBuildError> {
    match v {
        Value::List(items) => {
            let items = items.borrow();
            record_dimension(shape, depth, items.len())?;
            for it in items.iter() {
                flatten_into(it, shape, data, leaf_depth, depth + 1)?;
            }
            Ok(())
        }
        Value::Tuple(items) => {
            record_dimension(shape, depth, items.len())?;
            for it in items.iter() {
                flatten_into(it, shape, data, leaf_depth, depth + 1)?;
            }
            Ok(())
        }
        Value::Embedding(e) => {
            record_dimension(shape, depth, e.len())?;
            record_leaf_depth(leaf_depth, depth + 1)?;
            reserve_elements(data, e.len())?;
            data.extend(e.iter());
            Ok(())
        }
        other => match other.as_f64() {
            Some(n) => {
                record_leaf_depth(leaf_depth, depth)?;
                reserve_elements(data, 1)?;
                data.push(n);
                Ok(())
            }
            None if other.is_numeric_scalar() => Err(TensorBuildError::Overflow(format!(
                "tensor element is outside the finite f64 range: {}",
                other.display()
            ))),
            None => Err(TensorBuildError::Shape(format!(
                "tensor elements must be numeric, got {}",
                other.type_name()
            ))),
        },
    }
}

fn record_leaf_depth(leaf_depth: &mut Option<usize>, depth: usize) -> Result<(), TensorBuildError> {
    match leaf_depth {
        Some(expected) if *expected != depth => Err(TensorBuildError::Shape(format!(
            "tensor leaves occur at depths {expected} and {depth}"
        ))),
        Some(_) => Ok(()),
        None => {
            *leaf_depth = Some(depth);
            Ok(())
        }
    }
}

fn record_dimension(
    shape: &mut Vec<usize>,
    depth: usize,
    dimension: usize,
) -> Result<(), TensorBuildError> {
    if depth >= MAX_TENSOR_RANK {
        return Err(TensorBuildError::Resource(format!(
            "tensor rank exceeds the {MAX_TENSOR_RANK}-dimension limit"
        )));
    }
    if shape.len() == depth {
        shape.push(dimension);
        checked_numel(shape).map_err(TensorBuildError::Resource)?;
    } else if shape[depth] != dimension {
        return Err(TensorBuildError::Shape(
            "tensor(...) requires a rectangular nested sequence".into(),
        ));
    }
    Ok(())
}

fn reserve_elements(data: &[f64], additional: usize) -> Result<(), TensorBuildError> {
    let elements = data
        .len()
        .checked_add(additional)
        .ok_or_else(|| TensorBuildError::Resource("tensor element count overflows usize".into()))?;
    if elements > MAX_TENSOR_ELEMENTS {
        return Err(TensorBuildError::Resource(format!(
            "tensor exceeds the {MAX_TENSOR_ELEMENTS}-element limit"
        )));
    }
    Ok(())
}

fn validate_tensor(tensor: &TensorVal) -> Result<(), TensorBuildError> {
    validate_shape_data(&tensor.shape, tensor.data.len())
}

fn validate_shape_data(shape: &[usize], data_len: usize) -> Result<(), TensorBuildError> {
    if shape.len() > MAX_TENSOR_RANK {
        return Err(TensorBuildError::Resource(format!(
            "tensor rank exceeds the {MAX_TENSOR_RANK}-dimension limit"
        )));
    }
    let expected = checked_numel(shape).map_err(TensorBuildError::Resource)?;
    if expected != data_len {
        return Err(TensorBuildError::Shape(format!(
            "tensor shape {shape:?} requires {expected} elements, got {data_len}",
        )));
    }
    Ok(())
}

pub fn coerce_tensor(value: &Value) -> Result<Rc<TensorVal>, TensorBuildError> {
    match value {
        Value::Tensor(tensor) => {
            validate_tensor(tensor)?;
            Ok(tensor.clone())
        }
        Value::Embedding(values) => {
            validate_shape_data(&[values.len()], values.len())?;
            Ok(Rc::new(TensorVal {
                shape: vec![values.len()],
                data: (**values).clone(),
            }))
        }
        Value::List(_) | Value::Tuple(_) => match from_value(value)? {
            Value::Tensor(tensor) => Ok(tensor),
            _ => unreachable!("tensor coercion returns a tensor"),
        },
        other => match other.as_f64() {
            Some(number) => Ok(Rc::new(TensorVal {
                shape: Vec::new(),
                data: vec![number],
            })),
            None if other.is_numeric_scalar() => Err(TensorBuildError::Overflow(format!(
                "tensor scalar is outside the finite f64 range: {}",
                other.display()
            ))),
            None => Err(TensorBuildError::Shape(format!(
                "expected a numeric scalar or tensor, got {}",
                other.type_name()
            ))),
        },
    }
}

impl Interp {
    pub(crate) fn tensor_build_error<T>(
        &self,
        ctx: &Ctx,
        span: Span,
        error: TensorBuildError,
    ) -> ExecResult<T> {
        match error {
            TensorBuildError::Shape(message) => self.err_at(ctx, span, "ShapeError", &message),
            TensorBuildError::Resource(message) => {
                self.err_at(ctx, span, "ResourceLimit", &message)
            }
            TensorBuildError::Overflow(message) => {
                self.err_at(ctx, span, "OverflowError", &message)
            }
        }
    }

    /// Elementwise arithmetic on tensors with scalar broadcasting and strict
    /// shape checking (§5.32). Returns None if neither operand is a tensor.
    pub fn tensor_binop(
        &self,
        op: BinOp,
        l: &Value,
        r: &Value,
        ctx: &Ctx,
        span: Span,
    ) -> Option<ExecResult<Value>> {
        let l_t = matches!(l, Value::Tensor(_));
        let r_t = matches!(r, Value::Tensor(_));
        if !l_t && !r_t {
            return None;
        }
        let f: fn(f64, f64) -> f64 = match op {
            BinOp::Add => |a, b| a + b,
            BinOp::Sub => |a, b| a - b,
            BinOp::Mul => |a, b| a * b,
            BinOp::Div => |a, b| a / b,
            BinOp::FloorDiv => |a, b| sema_math::python_float_divmod(a, b).0,
            BinOp::Mod => |a, b| sema_math::python_float_divmod(a, b).1,
            BinOp::Pow => |a, b| a.powf(b),
            _ => return None,
        };
        let a = match coerce_tensor(l) {
            Ok(tensor) => tensor,
            Err(error) => return Some(self.tensor_build_error(ctx, span, error)),
        };
        let b = match coerce_tensor(r) {
            Ok(tensor) => tensor,
            Err(error) => return Some(self.tensor_build_error(ctx, span, error)),
        };
        let output_shape = match (a.shape.as_slice(), b.shape.as_slice()) {
            ([], []) => Vec::new(),
            ([], _) => b.shape.clone(),
            (_, []) => a.shape.clone(),
            _ if a.shape == b.shape => a.shape.clone(),
            _ => {
                return Some(self.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    &format!(
                    "cannot elementwise-{} tensors of shape {} and {} — dimensions do not match",
                    op_word(op),
                    a.shape_str(),
                    b.shape_str()
                ),
                ))
            }
        };
        if matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod)
            && b.data.iter().any(|value| *value == 0.0)
        {
            return Some(self.err_at(ctx, span, "DivisionByZero", "tensor division by zero"));
        }
        let len = match checked_numel(&output_shape) {
            Ok(len) => len,
            Err(error) => return Some(self.err_at(ctx, span, "ResourceLimit", &error)),
        };
        let mut out = Vec::with_capacity(len);
        for index in 0..len {
            let left = if a.shape.is_empty() {
                a.data[0]
            } else {
                a.data[index]
            };
            let right = if b.shape.is_empty() {
                b.data[0]
            } else {
                b.data[index]
            };
            let result = f(left, right);
            if left.is_finite() && right.is_finite() && result.is_nan() {
                return Some(self.err_at(
                    ctx,
                    span,
                    "DomainError",
                    &format!("tensor element {index} produced NaN in real-domain arithmetic"),
                ));
            }
            if left.is_finite() && right.is_finite() && result.is_infinite() {
                return Some(self.err_at(
                    ctx,
                    span,
                    "OverflowError",
                    &format!("tensor element {index} exceeded the finite f64 range"),
                ));
            }
            out.push(result);
        }
        Some(Ok(tensor(output_shape, out)))
    }

    /// `matmul(a, b)` — 2-D matrix product (or matrix·vector), shape-checked.
    pub fn tensor_matmul(&self, ctx: &Ctx, a: &Value, b: &Value, span: Span) -> ExecResult<Value> {
        let at = match coerce_tensor(a) {
            Ok(tensor) => tensor,
            Err(error) => return self.tensor_build_error(ctx, span, error),
        };
        let bt = match coerce_tensor(b) {
            Ok(tensor) => tensor,
            Err(error) => return self.tensor_build_error(ctx, span, error),
        };
        match (at.shape.as_slice(), bt.shape.as_slice()) {
            ([m, k], [k2, n]) => {
                if k != k2 {
                    return self.err_at(ctx, span, "ShapeError", &format!(
                        "matmul: inner dimensions disagree — [{m}, {k}] x [{k2}, {n}] (transpose one operand?)"
                    ));
                }
                let (m, k, n) = (*m, *k, *n);
                let output_len = match checked_numel(&[m, n]) {
                    Ok(value) => value,
                    Err(error) => return self.err_at(ctx, span, "ResourceLimit", &error),
                };
                if let Err(error) = checked_matmul_work(&[m, k, n]) {
                    return self.err_at(ctx, span, "ResourceLimit", &error);
                }
                let mut out = vec![0.0; output_len];
                for i in 0..m {
                    for j in 0..n {
                        out[i * n + j] =
                            checked_dot_sum(&at.data, &bt.data, k, |p| i * k + p, |p| p * n + j)
                                .map_err(|message| {
                                    let (kind, message) = tensor_op_error_parts(message);
                                    crate::errors::Flow::Error(crate::errors::RtError::new(
                                        kind,
                                        format!("matmul output [{i}, {j}] {message}"),
                                    ))
                                })?;
                    }
                }
                Ok(tensor(vec![m, n], out))
            }
            ([m, k], [k2]) => {
                if k != k2 {
                    return self.err_at(
                        ctx,
                        span,
                        "ShapeError",
                        &format!("matmul: matrix cols {k} ≠ vector len {k2}"),
                    );
                }
                let (m, k) = (*m, *k);
                if let Err(error) = checked_numel(&[m]) {
                    return self.err_at(ctx, span, "ResourceLimit", &error);
                }
                if let Err(error) = checked_matmul_work(&[m, k]) {
                    return self.err_at(ctx, span, "ResourceLimit", &error);
                }
                let out: Vec<f64> = (0..m)
                    .map(|i| checked_dot_sum(&at.data, &bt.data, k, |p| i * k + p, |p| p))
                    .collect::<Result<_, _>>()
                    .map_err(|message| {
                        let (kind, message) = tensor_op_error_parts(message);
                        crate::errors::Flow::Error(crate::errors::RtError::new(
                            kind,
                            format!("matmul vector output {message}"),
                        ))
                    })?;
                Ok(tensor(vec![m], out))
            }
            (sa, sb) => self.err_at(
                ctx,
                span,
                "ShapeError",
                &format!(
                    "matmul supports 2-D (and matrix·vector) only; got ranks {} and {}",
                    sa.len(),
                    sb.len()
                ),
            ),
        }
    }
}

pub fn checked_dot_sum(
    left: &[f64],
    right: &[f64],
    len: usize,
    left_index: impl Fn(usize) -> usize,
    right_index: impl Fn(usize) -> usize,
) -> Result<f64, TensorOpError> {
    let mut total = 0.0;
    for offset in 0..len {
        let a = left[left_index(offset)];
        let b = right[right_index(offset)];
        let product = a * b;
        if a.is_finite() && b.is_finite() && product.is_nan() {
            return Err(TensorOpError::Domain(format!("term {offset} produced NaN")));
        }
        if a.is_finite() && b.is_finite() && product.is_infinite() {
            return Err(TensorOpError::Overflow(format!(
                "term {offset} exceeded the finite f64 range"
            )));
        }
        let next = total + product;
        if total.is_finite() && product.is_finite() && next.is_nan() {
            return Err(TensorOpError::Domain(format!(
                "sum at term {offset} produced NaN"
            )));
        }
        if total.is_finite() && product.is_finite() && next.is_infinite() {
            return Err(TensorOpError::Overflow(format!(
                "sum at term {offset} exceeded the finite f64 range"
            )));
        }
        total = next;
    }
    Ok(total)
}

pub fn tensor_op_error_parts(error: TensorOpError) -> (&'static str, String) {
    match error {
        TensorOpError::Domain(message) => ("DomainError", message),
        TensorOpError::Overflow(message) => ("OverflowError", message),
    }
}

fn op_word(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "subtract",
        BinOp::Mul => "multiply",
        BinOp::Div => "divide",
        BinOp::FloorDiv => "floor-divide",
        _ => "combine",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use num_bigint::BigInt;

    #[test]
    fn constructor_enforces_shape_rank_and_element_limits() {
        let oversized = Value::Tensor(Rc::new(TensorVal {
            shape: vec![MAX_TENSOR_ELEMENTS + 1],
            data: Vec::new(),
        }));
        assert!(matches!(
            from_value(&oversized),
            Err(TensorBuildError::Resource(_))
        ));

        let huge = Value::BigInt(Rc::new(BigInt::from(1) << 20_000_usize));
        assert!(matches!(
            from_value(&huge),
            Err(TensorBuildError::Overflow(_))
        ));

        let mut too_deep = Value::Float(1.0);
        for _ in 0..=MAX_TENSOR_RANK {
            too_deep = Value::list(vec![too_deep]);
        }
        assert!(matches!(
            from_value(&too_deep),
            Err(TensorBuildError::Resource(_))
        ));

        let ragged = Value::list(vec![
            Value::list(vec![Value::Int(1)]),
            Value::list(vec![Value::Int(1), Value::Int(2)]),
        ]);
        assert!(matches!(
            from_value(&ragged),
            Err(TensorBuildError::Shape(_))
        ));

        let mixed_depth = Value::list(vec![Value::Int(1), Value::list(vec![Value::Int(2)])]);
        assert!(matches!(
            from_value(&mixed_depth),
            Err(TensorBuildError::Shape(_))
        ));
    }

    #[test]
    fn constructor_explicitly_preserves_ieee_non_finite_payloads() {
        let value = Value::list(vec![Value::Float(f64::NAN), Value::Float(f64::INFINITY)]);
        let Value::Tensor(tensor) = from_value(&value).unwrap() else {
            panic!("constructor did not return a tensor")
        };
        assert!(tensor.data[0].is_nan());
        assert_eq!(tensor.data[1], f64::INFINITY);
    }
}
