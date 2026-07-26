//! Native n-dimensional tensors (LANGUAGE §5.32): a typed dense CPU backend with
//! NumPy/PyTorch-shaped elementwise ops, scalar broadcasting, matmul, reductions
//! and elementwise math — with dimension safety (mismatched shapes are a typed
//! `ShapeError`, never a silent misalignment). The representation is behind
//! `Value::Tensor`; a GPU/accelerated backend (candle/wgpu) swaps in under the
//! same ops (RUNTIME §2.2 discipline).

use std::rc::Rc;

use sema_core::ast::BinOp;
use sema_core::span::Span;
use sema_math::{ApproxDomainError, Complex64};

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
    DType(String),
    Resource(String),
    Overflow(String),
}

pub enum TensorOpError {
    Domain(String),
    Overflow(String),
}

#[derive(Debug)]
pub enum TensorReductionError {
    Shape(String),
    DType(String),
    Domain(String),
    Resource(String),
    Overflow(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TensorReduction {
    Sum,
    Mean,
    Product,
    Min,
    Max,
    ArgMin,
    ArgMax,
}

#[derive(Debug)]
pub enum BroadcastError<E> {
    Shape(String),
    DType(String),
    Resource(String),
    Element(E),
}

pub fn tensor(shape: Vec<usize>, data: Vec<f64>) -> Value {
    try_tensor(shape, data).expect("internal tensor constructor requires a valid bounded shape")
}

pub fn try_tensor(shape: Vec<usize>, data: Vec<f64>) -> Result<Value, TensorBuildError> {
    validate_shape_data(&shape, data.len())?;
    Ok(Value::Tensor(Rc::new(TensorVal {
        shape,
        data: TensorData::F64(data),
    })))
}

pub fn bool_tensor(shape: Vec<usize>, data: Vec<u8>) -> Value {
    try_bool_tensor(shape, data)
        .expect("internal bool tensor constructor requires valid bounded 0/1 data")
}

pub fn try_bool_tensor(shape: Vec<usize>, data: Vec<u8>) -> Result<Value, TensorBuildError> {
    validate_shape_data(&shape, data.len())?;
    if data.iter().any(|value| *value > 1) {
        return Err(TensorBuildError::DType(
            "boolean tensor storage accepts only canonical 0/1 values".into(),
        ));
    }
    Ok(Value::Tensor(Rc::new(TensorVal {
        shape,
        data: TensorData::Bool(data),
    })))
}

pub fn complex_tensor(shape: Vec<usize>, data: Vec<Complex64>) -> Value {
    try_complex_tensor(shape, data)
        .expect("internal complex tensor constructor requires valid bounded data")
}

pub fn try_complex_tensor(
    shape: Vec<usize>,
    data: Vec<Complex64>,
) -> Result<Value, TensorBuildError> {
    validate_shape_data(&shape, data.len())?;
    Ok(Value::Tensor(Rc::new(TensorVal {
        shape,
        data: TensorData::Complex(data),
    })))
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

pub fn broadcast_shapes(left: &[usize], right: &[usize]) -> Result<Vec<usize>, String> {
    let rank = left.len().max(right.len());
    if rank > MAX_TENSOR_RANK {
        return Err(format!(
            "broadcast rank exceeds the {MAX_TENSOR_RANK}-dimension limit"
        ));
    }
    let mut shape = vec![1; rank];
    for offset in 0..rank {
        let left_dim = left
            .len()
            .checked_sub(offset + 1)
            .map_or(1, |index| left[index]);
        let right_dim = right
            .len()
            .checked_sub(offset + 1)
            .map_or(1, |index| right[index]);
        if left_dim != right_dim && left_dim != 1 && right_dim != 1 {
            return Err(format!(
                "cannot broadcast tensor shapes {left:?} and {right:?}"
            ));
        }
        shape[rank - offset - 1] = if left_dim == 1 { right_dim } else { left_dim };
    }
    Ok(shape)
}

pub fn broadcast_binary_f64<E>(
    left: &TensorVal,
    right: &TensorVal,
    operation: impl FnMut(usize, f64, f64) -> Result<f64, E>,
) -> Result<(Vec<usize>, Vec<f64>), BroadcastError<E>> {
    let left_data = left
        .f64s()
        .ok_or_else(|| BroadcastError::DType("left tensor must have dtype f64".to_string()))?;
    let right_data = right
        .f64s()
        .ok_or_else(|| BroadcastError::DType("right tensor must have dtype f64".to_string()))?;
    broadcast_binary_map(&left.shape, left_data, &right.shape, right_data, operation)
}

pub fn broadcast_binary_complex(
    left: &TensorVal,
    right: &TensorVal,
    operation: impl FnMut(usize, Complex64, Complex64) -> Result<Complex64, ApproxDomainError>,
) -> Result<(Vec<usize>, Vec<Complex64>), BroadcastError<ApproxDomainError>> {
    match (&left.data, &right.data) {
        (TensorData::Complex(left_data), TensorData::Complex(right_data)) => {
            broadcast_binary_map(&left.shape, left_data, &right.shape, right_data, operation)
        }
        (TensorData::Complex(left_data), TensorData::F64(right_data)) => broadcast_binary_map(
            &left.shape,
            left_data,
            &right.shape,
            right_data,
            promote_complex_right(operation),
        ),
        (TensorData::F64(left_data), TensorData::Complex(right_data)) => broadcast_binary_map(
            &left.shape,
            left_data,
            &right.shape,
            right_data,
            promote_complex_left(operation),
        ),
        _ => Err(BroadcastError::DType(format!(
            "complex arithmetic does not accept tensor dtypes {} and {}",
            left.dtype().name(),
            right.dtype().name()
        ))),
    }
}

fn promote_complex_left(
    mut operation: impl FnMut(usize, Complex64, Complex64) -> Result<Complex64, ApproxDomainError>,
) -> impl FnMut(usize, f64, Complex64) -> Result<Complex64, ApproxDomainError> {
    move |index, left, right| operation(index, Complex64::from_real(left)?, right)
}

fn promote_complex_right(
    mut operation: impl FnMut(usize, Complex64, Complex64) -> Result<Complex64, ApproxDomainError>,
) -> impl FnMut(usize, Complex64, f64) -> Result<Complex64, ApproxDomainError> {
    move |index, left, right| operation(index, left, Complex64::from_real(right)?)
}

fn broadcast_binary_map<L: Copy, R: Copy, O, E>(
    left_shape: &[usize],
    left_data: &[L],
    right_shape: &[usize],
    right_data: &[R],
    mut operation: impl FnMut(usize, L, R) -> Result<O, E>,
) -> Result<(Vec<usize>, Vec<O>), BroadcastError<E>> {
    let shape = broadcast_shapes(left_shape, right_shape).map_err(BroadcastError::Shape)?;
    let elements = checked_numel(&shape).map_err(BroadcastError::Resource)?;
    let left_strides = broadcast_strides(left_shape, &shape);
    let right_strides = broadcast_strides(right_shape, &shape);
    let mut coordinates = vec![0; shape.len()];
    let mut left_offset = 0;
    let mut right_offset = 0;
    let mut output = Vec::with_capacity(elements);
    for index in 0..elements {
        output.push(
            operation(index, left_data[left_offset], right_data[right_offset])
                .map_err(BroadcastError::Element)?,
        );
        for axis in (0..shape.len()).rev() {
            coordinates[axis] += 1;
            left_offset += left_strides[axis];
            right_offset += right_strides[axis];
            if coordinates[axis] < shape[axis] {
                break;
            }
            coordinates[axis] = 0;
            left_offset -= left_strides[axis] * shape[axis];
            right_offset -= right_strides[axis] * shape[axis];
        }
    }
    Ok((shape, output))
}

pub fn compare_tensors(
    left: &TensorVal,
    right: &TensorVal,
    operation: BinOp,
) -> Result<(Vec<usize>, Vec<u8>), BroadcastError<std::convert::Infallible>> {
    let compare_f64 = |left: f64, right: f64| match operation {
        BinOp::Eq => left == right,
        BinOp::NotEq => left != right,
        BinOp::Lt => left < right,
        BinOp::LtEq => left <= right,
        BinOp::Gt => left > right,
        BinOp::GtEq => left >= right,
        _ => unreachable!("comparison operation required"),
    };
    match (&left.data, &right.data) {
        (TensorData::F64(left_data), TensorData::F64(right_data)) => broadcast_binary_map(
            &left.shape,
            left_data,
            &right.shape,
            right_data,
            |_, left, right| Ok(u8::from(compare_f64(left, right))),
        ),
        (TensorData::Bool(left_data), TensorData::Bool(right_data)) => broadcast_binary_map(
            &left.shape,
            left_data,
            &right.shape,
            right_data,
            |_, left, right| {
                Ok(u8::from(match operation {
                    BinOp::Eq => left == right,
                    BinOp::NotEq => left != right,
                    BinOp::Lt => left < right,
                    BinOp::LtEq => left <= right,
                    BinOp::Gt => left > right,
                    BinOp::GtEq => left >= right,
                    _ => unreachable!("comparison operation required"),
                }))
            },
        ),
        _ => Err(BroadcastError::DType(format!(
            "cannot compare tensor dtypes {} and {}",
            left.dtype().name(),
            right.dtype().name()
        ))),
    }
}

pub fn where_tensor(
    condition: &TensorVal,
    when_true: &TensorVal,
    when_false: &TensorVal,
) -> Result<(Vec<usize>, TensorData), BroadcastError<std::convert::Infallible>> {
    let condition_data = condition
        .bools()
        .ok_or_else(|| BroadcastError::DType("where condition must have dtype bool".into()))?;
    let shape = broadcast_shapes(&condition.shape, &when_true.shape)
        .and_then(|shape| broadcast_shapes(&shape, &when_false.shape))
        .map_err(BroadcastError::Shape)?;
    let elements = checked_numel(&shape).map_err(BroadcastError::Resource)?;
    let condition_strides = broadcast_strides(&condition.shape, &shape);
    let true_strides = broadcast_strides(&when_true.shape, &shape);
    let false_strides = broadcast_strides(&when_false.shape, &shape);
    let mut coordinates = vec![0; shape.len()];
    let mut offsets = [0_usize; 3];
    macro_rules! select {
        ($true_data:expr, $false_data:expr, $variant:ident) => {{
            let mut output = Vec::with_capacity(elements);
            for _ in 0..elements {
                output.push(if condition_data[offsets[0]] != 0 {
                    $true_data[offsets[1]]
                } else {
                    $false_data[offsets[2]]
                });
                for axis in (0..shape.len()).rev() {
                    coordinates[axis] += 1;
                    offsets[0] += condition_strides[axis];
                    offsets[1] += true_strides[axis];
                    offsets[2] += false_strides[axis];
                    if coordinates[axis] < shape[axis] {
                        break;
                    }
                    coordinates[axis] = 0;
                    offsets[0] -= condition_strides[axis] * shape[axis];
                    offsets[1] -= true_strides[axis] * shape[axis];
                    offsets[2] -= false_strides[axis] * shape[axis];
                }
            }
            TensorData::$variant(output)
        }};
    }
    let output = match (&when_true.data, &when_false.data) {
        (TensorData::F64(left), TensorData::F64(right)) => select!(left, right, F64),
        (TensorData::Bool(left), TensorData::Bool(right)) => select!(left, right, Bool),
        (TensorData::Complex(left), TensorData::Complex(right)) => {
            select!(left, right, Complex)
        }
        _ => {
            return Err(BroadcastError::DType(format!(
                "where branches must have the same dtype, got {} and {}",
                when_true.dtype().name(),
                when_false.dtype().name()
            )))
        }
    };
    Ok((shape, output))
}

pub fn reduce_complex(
    tensor: &TensorVal,
    axis: Option<i64>,
    keepdims: bool,
    reduction: TensorReduction,
) -> Result<(Option<Vec<usize>>, Vec<Complex64>), TensorReductionError> {
    validate_tensor(tensor).map_err(|error| match error {
        TensorBuildError::Shape(message) => TensorReductionError::Shape(message),
        TensorBuildError::DType(message) => TensorReductionError::DType(message),
        TensorBuildError::Resource(message) => TensorReductionError::Resource(message),
        TensorBuildError::Overflow(message) => TensorReductionError::Overflow(message),
    })?;
    let data = tensor.complexes().ok_or_else(|| {
        TensorReductionError::DType(format!(
            "{} requires a tensor with dtype complex, got {}",
            reduction.name(),
            tensor.dtype().name()
        ))
    })?;
    if !matches!(
        reduction,
        TensorReduction::Sum | TensorReduction::Mean | TensorReduction::Product
    ) {
        return Err(TensorReductionError::DType(format!(
            "{} is not defined for complex tensors",
            reduction.name()
        )));
    }
    let reduce = |values: &[Complex64]| {
        if values.is_empty() {
            return match reduction {
                TensorReduction::Sum => Ok(Complex64::from_real(0.0).expect("zero is finite")),
                TensorReduction::Product => Ok(Complex64::from_real(1.0).expect("one is finite")),
                _ => Err(TensorReductionError::Domain(
                    "mean is undefined for an empty reduction".into(),
                )),
            };
        }
        let mut result = Complex64::from_real(if reduction == TensorReduction::Product {
            1.0
        } else {
            0.0
        })
        .expect("reduction identity is finite");
        for (index, value) in values.iter().copied().enumerate() {
            result = match reduction {
                TensorReduction::Sum | TensorReduction::Mean => result.checked_add(value),
                TensorReduction::Product => result.checked_mul(value),
                _ => unreachable!("complex reduction checked above"),
            }
            .map_err(|error| {
                TensorReductionError::Overflow(format!(
                    "complex {} overflowed at input {index}: {error}",
                    reduction.name()
                ))
            })?;
        }
        if reduction == TensorReduction::Mean {
            result = result
                .checked_div(
                    Complex64::from_real(values.len() as f64)
                        .expect("bounded tensor length is finite"),
                )
                .map_err(|error| {
                    TensorReductionError::Overflow(format!("complex mean overflowed: {error}"))
                })?;
        }
        Ok(result)
    };
    let Some(axis) = axis else {
        let shape = keepdims.then(|| vec![1; tensor.shape.len()]);
        return reduce(data).map(|value| (shape, vec![value]));
    };
    let rank = tensor.shape.len() as i64;
    let normalized = if axis < 0 { axis + rank } else { axis };
    if rank == 0 || normalized < 0 || normalized >= rank {
        return Err(TensorReductionError::Shape(format!(
            "axis {axis} is out of bounds for tensor rank {rank}"
        )));
    }
    let axis = normalized as usize;
    let axis_len = tensor.shape[axis];
    let shape = if keepdims {
        let mut shape = tensor.shape.clone();
        shape[axis] = 1;
        shape
    } else {
        let mut shape = tensor.shape.clone();
        shape.remove(axis);
        shape
    };
    checked_numel(&shape).map_err(TensorReductionError::Resource)?;
    let outer = checked_numel(&tensor.shape[..axis]).map_err(TensorReductionError::Overflow)?;
    let inner = checked_numel(&tensor.shape[axis + 1..]).map_err(TensorReductionError::Overflow)?;
    let output_len = outer.checked_mul(inner).ok_or_else(|| {
        TensorReductionError::Overflow("tensor reduction output size overflows usize".into())
    })?;
    let mut output = Vec::with_capacity(output_len);
    let mut slice = Vec::with_capacity(axis_len);
    for outer_index in 0..outer {
        for inner_index in 0..inner {
            slice.clear();
            for axis_index in 0..axis_len {
                slice.push(data[outer_index * axis_len * inner + axis_index * inner + inner_index]);
            }
            output.push(reduce(&slice)?);
        }
    }
    Ok((Some(shape), output))
}

pub fn reduce_bool(
    tensor: &TensorVal,
    axis: Option<i64>,
    keepdims: bool,
    all: bool,
) -> Result<(Option<Vec<usize>>, Vec<u8>), TensorReductionError> {
    validate_tensor(tensor).map_err(|error| match error {
        TensorBuildError::Shape(message) => TensorReductionError::Shape(message),
        TensorBuildError::DType(message) => TensorReductionError::DType(message),
        TensorBuildError::Resource(message) => TensorReductionError::Resource(message),
        TensorBuildError::Overflow(message) => TensorReductionError::Overflow(message),
    })?;
    let data = tensor.bools().ok_or_else(|| {
        TensorReductionError::DType(format!(
            "{} requires a tensor with dtype bool",
            if all { "all" } else { "any" }
        ))
    })?;
    let reduce = |values: &[u8]| {
        u8::from(if all {
            values.iter().all(|value| *value != 0)
        } else {
            values.iter().any(|value| *value != 0)
        })
    };
    let Some(axis) = axis else {
        return Ok((
            keepdims.then(|| vec![1; tensor.shape.len()]),
            vec![reduce(data)],
        ));
    };
    let rank = tensor.shape.len() as i64;
    let normalized = if axis < 0 { axis + rank } else { axis };
    if rank == 0 || normalized < 0 || normalized >= rank {
        return Err(TensorReductionError::Shape(format!(
            "axis {axis} is out of bounds for tensor rank {rank}"
        )));
    }
    let axis = normalized as usize;
    let axis_len = tensor.shape[axis];
    let mut shape = tensor.shape.clone();
    if keepdims {
        shape[axis] = 1;
    } else {
        shape.remove(axis);
    }
    checked_numel(&shape).map_err(TensorReductionError::Resource)?;
    let outer = checked_numel(&tensor.shape[..axis]).map_err(TensorReductionError::Overflow)?;
    let inner = checked_numel(&tensor.shape[axis + 1..]).map_err(TensorReductionError::Overflow)?;
    let output_len = outer.checked_mul(inner).ok_or_else(|| {
        TensorReductionError::Overflow("tensor reduction output size overflows usize".into())
    })?;
    let mut output = Vec::with_capacity(output_len);
    for outer_index in 0..outer {
        for inner_index in 0..inner {
            let value = if all {
                (0..axis_len).all(|axis_index| {
                    data[outer_index * axis_len * inner + axis_index * inner + inner_index] != 0
                })
            } else {
                (0..axis_len).any(|axis_index| {
                    data[outer_index * axis_len * inner + axis_index * inner + inner_index] != 0
                })
            };
            output.push(u8::from(value));
        }
    }
    Ok((Some(shape), output))
}

fn broadcast_strides(input: &[usize], output: &[usize]) -> Vec<usize> {
    if output.contains(&0) {
        return vec![0; output.len()];
    }
    let mut contiguous = vec![0; input.len()];
    let mut stride = 1;
    for axis in (0..input.len()).rev() {
        contiguous[axis] = stride;
        stride *= input[axis];
    }
    let padding = output.len() - input.len();
    output
        .iter()
        .enumerate()
        .map(|(axis, _)| {
            if axis < padding || input[axis - padding] == 1 {
                0
            } else {
                contiguous[axis - padding]
            }
        })
        .collect()
}

pub fn reduce_f64(
    tensor: &TensorVal,
    axis: Option<i64>,
    keepdims: bool,
    reduction: TensorReduction,
) -> Result<(Option<Vec<usize>>, Vec<f64>), TensorReductionError> {
    validate_tensor(tensor).map_err(|error| match error {
        TensorBuildError::Shape(message) => TensorReductionError::Shape(message),
        TensorBuildError::DType(message) => TensorReductionError::DType(message),
        TensorBuildError::Resource(message) => TensorReductionError::Resource(message),
        TensorBuildError::Overflow(message) => TensorReductionError::Overflow(message),
    })?;
    let data = tensor.f64s().ok_or_else(|| {
        TensorReductionError::DType(format!(
            "{} requires a tensor with dtype f64, got {}",
            reduction.name(),
            tensor.dtype().name()
        ))
    })?;
    let reduce = |values: &[f64]| {
        if values.is_empty() {
            return match reduction {
                TensorReduction::Sum => Ok(0.0),
                TensorReduction::Product => Ok(1.0),
                _ => Err(TensorReductionError::Domain(format!(
                    "{} is undefined for an empty reduction",
                    reduction.name()
                ))),
            };
        }
        for (index, value) in values.iter().copied().enumerate() {
            if !value.is_finite() {
                return Err(TensorReductionError::Domain(format!(
                    "reduction input {index} must be finite"
                )));
            }
        }
        match reduction {
            TensorReduction::Sum | TensorReduction::Mean => {
                let mut total = 0.0;
                for (index, value) in values.iter().copied().enumerate() {
                    total += value;
                    if !total.is_finite() {
                        return Err(TensorReductionError::Overflow(format!(
                            "reduction overflowed at input {index}"
                        )));
                    }
                }
                Ok(if reduction == TensorReduction::Mean {
                    total / values.len() as f64
                } else {
                    total
                })
            }
            TensorReduction::Product => {
                let mut product = 1.0;
                for (index, value) in values.iter().copied().enumerate() {
                    product *= value;
                    if !product.is_finite() {
                        return Err(TensorReductionError::Overflow(format!(
                            "product overflowed at input {index}"
                        )));
                    }
                }
                Ok(product)
            }
            TensorReduction::Min | TensorReduction::Max => Ok(values
                .iter()
                .copied()
                .reduce(|left, right| match reduction {
                    TensorReduction::Min => left.min(right),
                    _ => left.max(right),
                })
                .expect("non-empty reduction")),
            TensorReduction::ArgMin | TensorReduction::ArgMax => {
                let mut best = 0;
                for index in 1..values.len() {
                    let better = match reduction {
                        TensorReduction::ArgMin => values[index] < values[best],
                        _ => values[index] > values[best],
                    };
                    if better {
                        best = index;
                    }
                }
                Ok(best as f64)
            }
        }
    };
    let Some(axis) = axis else {
        let shape = keepdims.then(|| vec![1; tensor.shape.len()]);
        return reduce(data).map(|value| (shape, vec![value]));
    };
    let rank = tensor.shape.len() as i64;
    let normalized = if axis < 0 { axis + rank } else { axis };
    if rank == 0 || normalized < 0 || normalized >= rank {
        return Err(TensorReductionError::Shape(format!(
            "axis {axis} is out of bounds for tensor rank {rank}"
        )));
    }
    let axis = normalized as usize;
    let axis_len = tensor.shape[axis];
    let shape = if keepdims {
        let mut shape = tensor.shape.clone();
        shape[axis] = 1;
        shape
    } else {
        let mut shape = tensor.shape.clone();
        shape.remove(axis);
        shape
    };
    checked_numel(&shape).map_err(TensorReductionError::Resource)?;
    let outer = checked_numel(&tensor.shape[..axis]).map_err(TensorReductionError::Overflow)?;
    let inner = checked_numel(&tensor.shape[axis + 1..]).map_err(TensorReductionError::Overflow)?;
    let output_len = outer.checked_mul(inner).ok_or_else(|| {
        TensorReductionError::Overflow("tensor reduction output size overflows usize".into())
    })?;
    let mut output = Vec::with_capacity(output_len);
    let mut slice = Vec::with_capacity(axis_len);
    for outer_index in 0..outer {
        for inner_index in 0..inner {
            slice.clear();
            for axis_index in 0..axis_len {
                slice.push(data[outer_index * axis_len * inner + axis_index * inner + inner_index]);
            }
            output.push(reduce(&slice)?);
        }
    }
    Ok((Some(shape), output))
}

impl TensorReduction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Mean => "mean",
            Self::Product => "prod",
            Self::Min => "min",
            Self::Max => "max",
            Self::ArgMin => "argmin",
            Self::ArgMax => "argmax",
        }
    }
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
    let mut data = None;
    let mut leaf_depth = None;
    flatten_into(v, &mut shape, &mut data, &mut leaf_depth, 0)?;
    let expected = checked_numel(&shape).map_err(TensorBuildError::Resource)?;
    let data = data.unwrap_or_else(|| TensorData::F64(Vec::new()));
    let data_len = tensor_data_len(&data);
    if expected != data_len {
        return Err(TensorBuildError::Shape(format!(
            "tensor shape requires {expected} elements, got {}",
            data_len
        )));
    }
    match data {
        TensorData::F64(values) => try_tensor(shape, values),
        TensorData::Bool(values) => try_bool_tensor(shape, values),
        TensorData::Complex(values) => try_complex_tensor(shape, values),
    }
}

fn flatten_into(
    v: &Value,
    shape: &mut Vec<usize>,
    data: &mut Option<TensorData>,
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
            extend_f64(data, e)?;
            Ok(())
        }
        Value::Bool(value) => {
            record_leaf_depth(leaf_depth, depth)?;
            push_bool(data, *value)
        }
        Value::Domain(value) => match &**value {
            crate::domains::DomainVal::Complex(value) => {
                record_leaf_depth(leaf_depth, depth)?;
                push_complex(data, *value)
            }
            _ => Err(TensorBuildError::DType(format!(
                "tensor elements do not support the {} domain",
                crate::domains::type_name(value)
            ))),
        },
        other => match other.as_f64() {
            Some(n) => {
                record_leaf_depth(leaf_depth, depth)?;
                push_f64(data, n)
            }
            None if other.is_numeric_scalar() => Err(TensorBuildError::Overflow(format!(
                "tensor element is outside the finite f64 range: {}",
                other.display()
            ))),
            None => Err(TensorBuildError::DType(format!(
                "tensor elements must be uniformly numeric or bool, got {}",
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

fn reserve_elements(data_len: usize, additional: usize) -> Result<(), TensorBuildError> {
    let elements = data_len
        .checked_add(additional)
        .ok_or_else(|| TensorBuildError::Resource("tensor element count overflows usize".into()))?;
    if elements > MAX_TENSOR_ELEMENTS {
        return Err(TensorBuildError::Resource(format!(
            "tensor exceeds the {MAX_TENSOR_ELEMENTS}-element limit"
        )));
    }
    Ok(())
}

fn tensor_data_len(data: &TensorData) -> usize {
    match data {
        TensorData::F64(values) => values.len(),
        TensorData::Bool(values) => values.len(),
        TensorData::Complex(values) => values.len(),
    }
}

fn extend_f64(data: &mut Option<TensorData>, values: &[f64]) -> Result<(), TensorBuildError> {
    match data.get_or_insert_with(|| TensorData::F64(Vec::new())) {
        TensorData::F64(data) => {
            reserve_elements(data.len(), values.len())?;
            data.extend_from_slice(values);
            Ok(())
        }
        TensorData::Bool(_) => Err(TensorBuildError::DType(
            "tensor cannot mix bool and numeric elements".into(),
        )),
        TensorData::Complex(_) => Err(TensorBuildError::DType(
            "tensor cannot mix complex and real elements".into(),
        )),
    }
}

fn push_f64(data: &mut Option<TensorData>, value: f64) -> Result<(), TensorBuildError> {
    extend_f64(data, &[value])
}

fn push_bool(data: &mut Option<TensorData>, value: bool) -> Result<(), TensorBuildError> {
    match data.get_or_insert_with(|| TensorData::Bool(Vec::new())) {
        TensorData::Bool(data) => {
            reserve_elements(data.len(), 1)?;
            data.push(u8::from(value));
            Ok(())
        }
        TensorData::F64(_) => Err(TensorBuildError::DType(
            "tensor cannot mix bool and numeric elements".into(),
        )),
        TensorData::Complex(_) => Err(TensorBuildError::DType(
            "tensor cannot mix bool and complex elements".into(),
        )),
    }
}

fn push_complex(data: &mut Option<TensorData>, value: Complex64) -> Result<(), TensorBuildError> {
    match data.get_or_insert_with(|| TensorData::Complex(Vec::new())) {
        TensorData::Complex(data) => {
            reserve_elements(data.len(), 1)?;
            data.push(value);
            Ok(())
        }
        TensorData::F64(_) | TensorData::Bool(_) => Err(TensorBuildError::DType(
            "tensor cannot mix complex, real, or bool elements".into(),
        )),
    }
}

fn validate_tensor(tensor: &TensorVal) -> Result<(), TensorBuildError> {
    validate_shape_data(&tensor.shape, tensor.len())?;
    if tensor
        .bools()
        .is_some_and(|values| values.iter().any(|value| *value > 1))
    {
        return Err(TensorBuildError::DType(
            "boolean tensor storage contains a noncanonical value".into(),
        ));
    }
    if tensor.complexes().is_some_and(|values| {
        values
            .iter()
            .any(|value| !value.real().is_finite() || !value.imag().is_finite())
    }) {
        return Err(TensorBuildError::DType(
            "complex tensor storage contains a nonfinite component".into(),
        ));
    }
    Ok(())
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
                data: TensorData::F64((**values).clone()),
            }))
        }
        Value::Domain(value) => match &**value {
            crate::domains::DomainVal::Complex(value) => Ok(Rc::new(TensorVal {
                shape: Vec::new(),
                data: TensorData::Complex(vec![*value]),
            })),
            _ => Err(TensorBuildError::Shape(format!(
                "expected a numeric scalar or tensor, got {}",
                crate::domains::type_name(value)
            ))),
        },
        Value::List(_) | Value::Tuple(_) => match from_value(value)? {
            Value::Tensor(tensor) => Ok(tensor),
            _ => unreachable!("tensor coercion returns a tensor"),
        },
        other => match other.as_f64() {
            Some(number) => Ok(Rc::new(TensorVal {
                shape: Vec::new(),
                data: TensorData::F64(vec![number]),
            })),
            None if matches!(other, Value::Bool(_)) => Ok(Rc::new(TensorVal {
                shape: Vec::new(),
                data: TensorData::Bool(vec![u8::from(matches!(other, Value::Bool(true)))]),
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
            TensorBuildError::DType(message) => self.err_at(ctx, span, "DTypeError", &message),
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
        let comparison = matches!(
            op,
            BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq
        );
        if !comparison
            && !matches!(
                op,
                BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Div
                    | BinOp::FloorDiv
                    | BinOp::Mod
                    | BinOp::Pow
            )
        {
            return None;
        }
        let a = match coerce_tensor(l) {
            Ok(tensor) => tensor,
            Err(error) => return Some(self.tensor_build_error(ctx, span, error)),
        };
        let b = match coerce_tensor(r) {
            Ok(tensor) => tensor,
            Err(error) => return Some(self.tensor_build_error(ctx, span, error)),
        };
        if comparison {
            return Some(match compare_tensors(&a, &b, op) {
                Ok((shape, data)) => Ok(bool_tensor(shape, data)),
                Err(BroadcastError::Shape(message)) => {
                    self.err_at(ctx, span, "ShapeError", &message)
                }
                Err(BroadcastError::DType(message)) => {
                    self.err_at(ctx, span, "DTypeError", &message)
                }
                Err(BroadcastError::Resource(message)) => {
                    self.err_at(ctx, span, "ResourceLimit", &message)
                }
                Err(BroadcastError::Element(never)) => match never {},
            });
        }
        if a.dtype() == TensorDType::Complex || b.dtype() == TensorDType::Complex {
            if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div) {
                return Some(self.err_at(
                    ctx,
                    span,
                    "DTypeError",
                    &format!(
                        "operator {} is not defined for complex tensors",
                        op_word(op)
                    ),
                ));
            }
            let result = broadcast_binary_complex(&a, &b, |_, left, right| match op {
                BinOp::Add => left.checked_add(right),
                BinOp::Sub => left.checked_sub(right),
                BinOp::Mul => left.checked_mul(right),
                BinOp::Div => left.checked_div(right),
                _ => unreachable!("complex tensor operation checked above"),
            });
            return Some(match result {
                Ok((shape, data)) => Ok(complex_tensor(shape, data)),
                Err(BroadcastError::Shape(message)) => self.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    &format!("cannot elementwise-{} tensors: {message}", op_word(op)),
                ),
                Err(BroadcastError::DType(message)) => {
                    self.err_at(ctx, span, "DTypeError", &message)
                }
                Err(BroadcastError::Resource(message)) => {
                    self.err_at(ctx, span, "ResourceLimit", &message)
                }
                Err(BroadcastError::Element(error)) => {
                    let (kind, message) = complex_error_parts(error);
                    self.err_at(ctx, span, kind, &message)
                }
            });
        }
        let f: fn(f64, f64) -> f64 = match op {
            BinOp::Add => |a, b| a + b,
            BinOp::Sub => |a, b| a - b,
            BinOp::Mul => |a, b| a * b,
            BinOp::Div => |a, b| a / b,
            BinOp::FloorDiv => |a, b| sema_math::python_float_divmod(a, b).0,
            BinOp::Mod => |a, b| sema_math::python_float_divmod(a, b).1,
            BinOp::Pow => |a, b| a.powf(b),
            _ => unreachable!("arithmetic operation checked above"),
        };
        let result = broadcast_binary_f64(&a, &b, |index, left, right| {
            if matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod) && right == 0.0 {
                return Err((
                    "DivisionByZero",
                    format!("tensor element {index} divides by zero"),
                ));
            }
            let result = f(left, right);
            if left.is_finite() && right.is_finite() && result.is_nan() {
                return Err((
                    "DomainError",
                    format!("tensor element {index} produced NaN in real-domain arithmetic"),
                ));
            }
            if left.is_finite() && right.is_finite() && result.is_infinite() {
                return Err((
                    "OverflowError",
                    format!("tensor element {index} exceeded the finite f64 range"),
                ));
            }
            Ok(result)
        });
        let (output_shape, output) = match result {
            Ok(output) => output,
            Err(BroadcastError::Shape(message)) => {
                return Some(self.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    &format!("cannot elementwise-{} tensors: {message}", op_word(op)),
                ))
            }
            Err(BroadcastError::DType(message)) => {
                return Some(self.err_at(ctx, span, "DTypeError", &message))
            }
            Err(BroadcastError::Resource(message)) => {
                return Some(self.err_at(ctx, span, "ResourceLimit", &message))
            }
            Err(BroadcastError::Element((kind, message))) => {
                return Some(self.err_at(ctx, span, kind, &message))
            }
        };
        Some(Ok(tensor(output_shape, output)))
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
        let at_data = match at.f64s() {
            Some(data) => data,
            None => return self.err_at(ctx, span, "DTypeError", "matmul requires f64 tensors"),
        };
        let bt_data = match bt.f64s() {
            Some(data) => data,
            None => return self.err_at(ctx, span, "DTypeError", "matmul requires f64 tensors"),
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
                            checked_dot_sum(at_data, bt_data, k, |p| i * k + p, |p| p * n + j)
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
                    .map(|i| checked_dot_sum(at_data, bt_data, k, |p| i * k + p, |p| p))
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

pub fn negate_complex_tensor(tensor: &TensorVal) -> Result<Value, TensorBuildError> {
    let values = tensor.complexes().ok_or_else(|| {
        TensorBuildError::DType("unary complex negation requires dtype complex".into())
    })?;
    let values = values
        .iter()
        .map(|value| Complex64::new(-value.real(), -value.imag()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| TensorBuildError::Overflow(error.to_string()))?;
    try_complex_tensor(tensor.shape.clone(), values)
}

pub fn complex_error_parts(error: ApproxDomainError) -> (&'static str, String) {
    let kind = match error {
        ApproxDomainError::ZeroDenominator { .. } => "DivisionByZero",
        _ => "DomainError",
    };
    (kind, error.to_string())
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
        BinOp::Mod => "modulo",
        BinOp::Pow => "power",
        _ => "combine",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use num_bigint::BigInt;
    use std::ffi::OsString;
    use std::path::Path;
    use std::process::Command;

    /// Interpreter override that authorizes the NumPy oracle gates below.
    const PYTHON_VAR: &str = "SEMA_PYTHON";

    /// Set to `1` to turn an unconfigured machine's skip into a hard failure.
    const REQUIRE_PARITY_VAR: &str = "SEMA_REQUIRE_PYTHON_PARITY";

    /// Whether the operator demands parity evidence, which makes a skip a failure.
    fn require_parity() -> bool {
        std::env::var_os(REQUIRE_PARITY_VAR).is_some_and(|value| value == "1")
    }

    /// The one-line cause to print, or assert on, when nothing is configured.
    ///
    /// Mirrors `unconfigured_cause` in `tests/common/mod.rs`; it names the
    /// gate's own oracle so an operator reading a bare skip line knows which
    /// interpreter this file wants.
    fn unconfigured_cause() -> String {
        format!(
            "no oracle interpreter configured; set {PYTHON_VAR} to a Python interpreter that can run this NumPy gate"
        )
    }

    /// Resolve the operator-authorized NumPy oracle interpreter, or explain why
    /// this gate has none.
    ///
    /// Same policy as `tests/common/mod.rs` (no compiled-in default; configured
    /// but unusable fails hard; unconfigured skips unless parity is required),
    /// carried locally because a unit test inside the library cannot reach an
    /// integration-test module.
    fn numpy_oracle_python() -> Option<OsString> {
        /// Reading `numpy.__version__` — not merely importing — is what the
        /// oracle scripts do, so an installed-but-broken package is caught and
        /// named here instead of surfacing later as an unattributed traceback.
        const PROBE: &str =
            "import sys\nsys.stdout.write(sys.version)\nimport numpy\nnumpy.__version__\n";

        let Some(python) = std::env::var_os(PYTHON_VAR) else {
            eprintln!("skipped: {}", unconfigured_cause());
            return None;
        };
        // The interpreter's own error is never swallowed: it is the actionable
        // half of the panic, and this frame supplies the other half.
        let error = match Command::new(&python).args(["-c", PROBE]).output() {
            Ok(output) if output.status.success() => return Some(python),
            Ok(output) => format!(
                "{}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            Err(error) => format!("spawn failed: {error}"),
        };
        panic!(
            "oracle interpreter unusable: python={} selected_by={PYTHON_VAR} modules=[\"numpy\"]\n{error}",
            Path::new(&python).display()
        );
    }

    #[test]
    fn constructor_enforces_shape_rank_and_element_limits() {
        let oversized = Value::Tensor(Rc::new(TensorVal {
            shape: vec![MAX_TENSOR_ELEMENTS + 1],
            data: TensorData::F64(Vec::new()),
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
        let data = tensor.f64s().unwrap();
        assert!(data[0].is_nan());
        assert_eq!(data[1], f64::INFINITY);
    }

    #[test]
    fn broadcasting_aligns_trailing_axes_and_rejects_incompatible_shapes() {
        assert_eq!(broadcast_shapes(&[3, 1], &[1, 4]).unwrap(), [3, 4]);
        assert_eq!(broadcast_shapes(&[5, 3, 4], &[1, 4]).unwrap(), [5, 3, 4]);
        assert_eq!(broadcast_shapes(&[], &[2, 3]).unwrap(), [2, 3]);
        assert_eq!(broadcast_shapes(&[0, 3], &[1, 3]).unwrap(), [0, 3]);
        assert!(broadcast_shapes(&[2, 3], &[2]).is_err());

        let left = TensorVal {
            shape: vec![2, 1],
            data: TensorData::F64(vec![10.0, 20.0]),
        };
        let right = TensorVal {
            shape: vec![1, 3],
            data: TensorData::F64(vec![1.0, 2.0, 3.0]),
        };
        let (shape, data) = broadcast_binary_f64(&left, &right, |_, a, b| {
            Ok::<_, std::convert::Infallible>(a + b)
        })
        .unwrap();
        assert_eq!(shape, [2, 3]);
        assert_eq!(data, [11.0, 12.0, 13.0, 21.0, 22.0, 23.0]);
    }

    #[test]
    fn broadcasting_matches_numpy_for_240_seeded_cases() {
        const SCRIPT: &str = r#"
import numpy as np
shapes = [([], [3]), ([1], [3]), ([2, 1], [1, 3]), ([2, 3], [3]), ([1, 2, 1], [4, 1, 3]), ([0, 3], [1, 3])]
print("NUMPY\t" + np.__version__)
for i in range(240):
    ls, rs = shapes[i % len(shapes)]
    size = lambda s: int(np.prod(s, dtype=int)) if s else 1
    values = lambda n, phase: [((i * 17 + j * 13 + phase * 7) % 101 - 50) / 8.0 for j in range(n)]
    a = np.array(values(size(ls), 0)).reshape(ls)
    b = np.array(values(size(rs), 1)).reshape(rs)
    out = (a + b, a - b, a * b)[i % 3]
    print(",".join(map(str, out.shape)) + "|" + ",".join(map(repr, out.ravel().tolist())))
"#;
        let Some(python) = numpy_oracle_python() else {
            assert!(
                !require_parity(),
                "NumPy broadcasting parity required: {}",
                unconfigured_cause()
            );
            return;
        };
        let output = Command::new(python).args(["-c", SCRIPT]).output().unwrap();
        assert!(
            output.status.success(),
            "NumPy oracle failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let lines = String::from_utf8(output.stdout).unwrap();
        let mut rows = lines.lines();
        assert!(rows.next().unwrap().starts_with("NUMPY\t"));
        let shapes = [
            (vec![], vec![3]),
            (vec![1], vec![3]),
            (vec![2, 1], vec![1, 3]),
            (vec![2, 3], vec![3]),
            (vec![1, 2, 1], vec![4, 1, 3]),
            (vec![0, 3], vec![1, 3]),
        ];
        let mut case_count = 0;
        for (case, row) in rows.enumerate() {
            case_count += 1;
            let (left_shape, right_shape) = &shapes[case % shapes.len()];
            let values = |shape: &[usize], phase: usize| {
                let len = checked_numel(shape).unwrap();
                (0..len)
                    .map(|index| ((case * 17 + index * 13 + phase * 7) % 101) as f64 / 8.0 - 6.25)
                    .collect::<Vec<_>>()
            };
            let left = TensorVal {
                shape: left_shape.clone(),
                data: TensorData::F64(values(left_shape, 0)),
            };
            let right = TensorVal {
                shape: right_shape.clone(),
                data: TensorData::F64(values(right_shape, 1)),
            };
            let (shape, data) = broadcast_binary_f64(&left, &right, |_, a, b| {
                Ok::<_, std::convert::Infallible>(match case % 3 {
                    0 => a + b,
                    1 => a - b,
                    _ => a * b,
                })
            })
            .unwrap();
            let (shape_text, data_text) = row.split_once('|').unwrap();
            let expected_shape: Vec<usize> = if shape_text.is_empty() {
                Vec::new()
            } else {
                shape_text
                    .split(',')
                    .map(|value| value.parse().unwrap())
                    .collect()
            };
            let expected_data: Vec<f64> = if data_text.is_empty() {
                Vec::new()
            } else {
                data_text
                    .split(',')
                    .map(|value| value.parse().unwrap())
                    .collect()
            };
            assert_eq!(shape, expected_shape);
            assert_eq!(data, expected_data, "NumPy case {case}");
        }
        assert_eq!(case_count, 240);
    }

    #[test]
    fn reductions_match_numpy_for_360_seeded_cases() {
        const SCRIPT: &str = r#"
import numpy as np
print("NUMPY\t" + np.__version__)
ops = ["sum", "mean", "prod", "min", "max", "argmin", "argmax"]
shapes = [[2, 3], [2, 2, 3], [3], [1, 4]]
for i in range(360):
    empty = i % 24 in (0, 12)
    shape = [2, 0] if empty else shapes[i % len(shapes)]
    op = ("sum" if i % 24 == 0 else "prod") if empty else ops[i % len(ops)]
    axis = 1 if empty else [None, 0, -1][(i // 7) % 3]
    keepdims = (i // 3) % 2 == 1
    size = int(np.prod(shape, dtype=int)) if shape else 1
    values = [((i * 11 + j * 7) % 17 - 8) / 4.0 for j in range(size)]
    value = np.array(values).reshape(shape)
    out = getattr(np, op)(value, axis=axis, keepdims=keepdims)
    out = np.asarray(out)
    axis_text = "none" if axis is None else str(axis)
    print(op + ";" + axis_text + ";" + str(int(keepdims)) + "|" + ",".join(map(str, out.shape)) + "|" + ",".join(map(repr, out.ravel().tolist())))
"#;
        let Some(python) = numpy_oracle_python() else {
            assert!(
                !require_parity(),
                "NumPy reduction parity required: {}",
                unconfigured_cause()
            );
            return;
        };
        let output = Command::new(python).args(["-c", SCRIPT]).output().unwrap();
        assert!(
            output.status.success(),
            "NumPy reduction oracle failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let lines = String::from_utf8(output.stdout).unwrap();
        let mut rows = lines.lines();
        assert!(rows.next().unwrap().starts_with("NUMPY\t"));
        let operations = [
            TensorReduction::Sum,
            TensorReduction::Mean,
            TensorReduction::Product,
            TensorReduction::Min,
            TensorReduction::Max,
            TensorReduction::ArgMin,
            TensorReduction::ArgMax,
        ];
        let shapes = [vec![2, 3], vec![2, 2, 3], vec![3], vec![1, 4]];
        let mut case_count = 0;
        for (case, row) in rows.enumerate() {
            case_count += 1;
            let empty = case % 24 == 0 || case % 24 == 12;
            let shape = if empty {
                vec![2, 0]
            } else {
                shapes[case % shapes.len()].clone()
            };
            let reduction = if empty {
                if case % 24 == 0 {
                    TensorReduction::Sum
                } else {
                    TensorReduction::Product
                }
            } else {
                operations[case % operations.len()]
            };
            let axis = if empty {
                Some(1)
            } else {
                [None, Some(0), Some(-1)][(case / 7) % 3]
            };
            let keepdims = (case / 3) % 2 == 1;
            let data = (0..checked_numel(&shape).unwrap())
                .map(|index| ((case * 11 + index * 7) % 17) as f64 / 4.0 - 2.0)
                .collect::<Vec<_>>();
            let tensor = TensorVal {
                shape,
                data: TensorData::F64(data),
            };
            let (actual_shape, actual) = reduce_f64(&tensor, axis, keepdims, reduction).unwrap();
            let mut fields = row.split('|');
            let _contract = fields.next().unwrap();
            let shape_text = fields.next().unwrap();
            let data_text = fields.next().unwrap();
            let expected_shape: Vec<usize> = if shape_text.is_empty() {
                Vec::new()
            } else {
                shape_text
                    .split(',')
                    .map(|value| value.parse().unwrap())
                    .collect()
            };
            let expected: Vec<f64> = if data_text.is_empty() {
                Vec::new()
            } else {
                data_text
                    .split(',')
                    .map(|value| value.parse().unwrap())
                    .collect()
            };
            assert_eq!(
                actual_shape.unwrap_or_default(),
                expected_shape,
                "case {case}"
            );
            assert_eq!(actual.len(), expected.len(), "case {case}");
            for (left, right) in actual.iter().zip(expected) {
                let scale = 1.0_f64.max(left.abs()).max(right.abs());
                assert!(
                    (left - right).abs() <= 1e-14 * scale,
                    "case {case}: {left} != {right}"
                );
            }
        }
        assert_eq!(case_count, 360);
    }

    #[test]
    fn boolean_tensor_ops_match_numpy_for_360_seeded_cases() {
        const SCRIPT: &str = r#"
import numpy as np
print("NUMPY\t" + np.__version__)
pairs = [([], [3]), ([1], [3]), ([2, 1], [1, 3]), ([2, 3], [3]), ([1, 2, 1], [4, 1, 3]), ([0, 3], [1, 3])]
where_pairs = [([2, 1], [1, 3]), ([3], [2, 1]), ([], [2, 3]), ([1, 2, 1], [4, 1, 3]), ([0, 3], [1, 3])]
reduce_shapes = [[2, 3], [2, 2, 3], [3], [2, 0]]
size = lambda s: int(np.prod(s, dtype=int)) if s else 1
shape_text = lambda value: ",".join(map(str, np.asarray(value).shape))
for i in range(360):
    if i < 120:
        ls, rs = pairs[i % len(pairs)]
        if i % 2:
            a = np.array([(i + j * 3) % 5 < 2 for j in range(size(ls))], dtype=bool).reshape(ls)
            b = np.array([(i + j * 5) % 7 < 3 for j in range(size(rs))], dtype=bool).reshape(rs)
        else:
            a = np.array([((i * 17 + j * 13) % 101 - 50) / 8.0 for j in range(size(ls))]).reshape(ls)
            b = np.array([((i * 19 + j * 11) % 97 - 48) / 8.0 for j in range(size(rs))]).reshape(rs)
        out = (a == b, a != b, a < b, a <= b, a > b, a >= b)[i % 6]
        print("C|" + shape_text(out) + "|" + ",".join("1" if x else "0" for x in out.ravel().tolist()))
    elif i < 240:
        cs, vs = where_pairs[i % len(where_pairs)]
        condition = np.array([(i + j * 3) % 5 < 2 for j in range(size(cs))], dtype=bool).reshape(cs)
        if i % 2:
            values = np.array([(i + j * 11) % 6 < 3 for j in range(size(vs))], dtype=bool).reshape(vs)
            out = np.where(condition, values, i % 3 == 0)
            print("B|" + shape_text(out) + "|" + ",".join("1" if x else "0" for x in out.ravel().tolist()))
        else:
            values = np.array([((i * 7 + j * 5) % 41 - 20) / 4.0 for j in range(size(vs))]).reshape(vs)
            out = np.where(condition, values, -2.5)
            print("W|" + shape_text(out) + "|" + ",".join(map(repr, out.ravel().tolist())))
    else:
        shape = reduce_shapes[i % len(reduce_shapes)]
        axis = [None, 0, -1][(i // 5) % 3]
        keepdims = (i // 3) % 2 == 1
        all_op = i % 2 == 1
        values = np.array([(i + j * 7) % 4 != 0 for j in range(size(shape))], dtype=bool).reshape(shape)
        out = np.all(values, axis=axis, keepdims=keepdims) if all_op else np.any(values, axis=axis, keepdims=keepdims)
        print("R|" + shape_text(out) + "|" + ",".join("1" if x else "0" for x in np.asarray(out).ravel().tolist()))
"#;
        let Some(python) = numpy_oracle_python() else {
            assert!(
                !require_parity(),
                "NumPy boolean tensor parity required: {}",
                unconfigured_cause()
            );
            return;
        };
        let output = Command::new(python).args(["-c", SCRIPT]).output().unwrap();
        assert!(
            output.status.success(),
            "NumPy bool tensor oracle failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let lines = String::from_utf8(output.stdout).unwrap();
        let mut rows = lines.lines();
        assert_eq!(rows.next().unwrap(), "NUMPY\t2.4.6");
        let pairs = [
            (vec![], vec![3]),
            (vec![1], vec![3]),
            (vec![2, 1], vec![1, 3]),
            (vec![2, 3], vec![3]),
            (vec![1, 2, 1], vec![4, 1, 3]),
            (vec![0, 3], vec![1, 3]),
        ];
        let where_pairs = [
            (vec![2, 1], vec![1, 3]),
            (vec![3], vec![2, 1]),
            (vec![], vec![2, 3]),
            (vec![1, 2, 1], vec![4, 1, 3]),
            (vec![0, 3], vec![1, 3]),
        ];
        let reduction_shapes = [vec![2, 3], vec![2, 2, 3], vec![3], vec![2, 0]];
        for (case, row) in rows.enumerate() {
            let mut fields = row.split('|');
            let kind = fields.next().unwrap();
            let expected_shape = fields.next().unwrap();
            let expected_data = fields.next().unwrap();
            let expected_shape: Vec<usize> = if expected_shape.is_empty() {
                Vec::new()
            } else {
                expected_shape
                    .split(',')
                    .map(|value| value.parse().unwrap())
                    .collect()
            };
            if kind == "C" {
                let (left_shape, right_shape) = &pairs[case % pairs.len()];
                let numeric = |shape: &[usize], left: bool| {
                    TensorData::F64(
                        (0..checked_numel(shape).unwrap())
                            .map(|index| {
                                if left {
                                    ((case * 17 + index * 13) % 101) as f64 / 8.0 - 6.25
                                } else {
                                    ((case * 19 + index * 11) % 97) as f64 / 8.0 - 6.0
                                }
                            })
                            .collect(),
                    )
                };
                let boolean = |shape: &[usize], left: bool| {
                    TensorData::Bool(
                        (0..checked_numel(shape).unwrap())
                            .map(|index| {
                                u8::from(if left {
                                    (case + index * 3) % 5 < 2
                                } else {
                                    (case + index * 5) % 7 < 3
                                })
                            })
                            .collect(),
                    )
                };
                let left = TensorVal {
                    shape: left_shape.clone(),
                    data: if case % 2 == 1 {
                        boolean(left_shape, true)
                    } else {
                        numeric(left_shape, true)
                    },
                };
                let right = TensorVal {
                    shape: right_shape.clone(),
                    data: if case % 2 == 1 {
                        boolean(right_shape, false)
                    } else {
                        numeric(right_shape, false)
                    },
                };
                let operation = [
                    BinOp::Eq,
                    BinOp::NotEq,
                    BinOp::Lt,
                    BinOp::LtEq,
                    BinOp::Gt,
                    BinOp::GtEq,
                ][case % 6];
                let (shape, data) = compare_tensors(&left, &right, operation).unwrap();
                assert_eq!(shape, expected_shape, "case {case}");
                assert_eq!(data, parse_bool_oracle(expected_data), "case {case}");
            } else if matches!(kind, "W" | "B") {
                let (condition_shape, value_shape) = &where_pairs[case % where_pairs.len()];
                let condition = TensorVal {
                    shape: condition_shape.clone(),
                    data: TensorData::Bool(
                        (0..checked_numel(condition_shape).unwrap())
                            .map(|index| u8::from((case + index * 3) % 5 < 2))
                            .collect(),
                    ),
                };
                let (when_true, when_false) = if kind == "B" {
                    (
                        TensorVal {
                            shape: value_shape.clone(),
                            data: TensorData::Bool(
                                (0..checked_numel(value_shape).unwrap())
                                    .map(|index| u8::from((case + index * 11) % 6 < 3))
                                    .collect(),
                            ),
                        },
                        TensorVal {
                            shape: Vec::new(),
                            data: TensorData::Bool(vec![u8::from(case % 3 == 0)]),
                        },
                    )
                } else {
                    (
                        TensorVal {
                            shape: value_shape.clone(),
                            data: TensorData::F64(
                                (0..checked_numel(value_shape).unwrap())
                                    .map(|index| ((case * 7 + index * 5) % 41) as f64 / 4.0 - 5.0)
                                    .collect(),
                            ),
                        },
                        TensorVal {
                            shape: Vec::new(),
                            data: TensorData::F64(vec![-2.5]),
                        },
                    )
                };
                let (shape, data) = where_tensor(&condition, &when_true, &when_false).unwrap();
                assert_eq!(shape, expected_shape, "case {case}");
                if kind == "B" {
                    assert_eq!(
                        data,
                        TensorData::Bool(parse_bool_oracle(expected_data)),
                        "case {case}"
                    );
                } else {
                    let expected = if expected_data.is_empty() {
                        Vec::new()
                    } else {
                        expected_data
                            .split(',')
                            .map(|value| value.parse().unwrap())
                            .collect()
                    };
                    assert_eq!(data, TensorData::F64(expected), "case {case}");
                }
            } else {
                let shape = reduction_shapes[case % reduction_shapes.len()].clone();
                let tensor = TensorVal {
                    data: TensorData::Bool(
                        (0..checked_numel(&shape).unwrap())
                            .map(|index| u8::from((case + index * 7) % 4 != 0))
                            .collect(),
                    ),
                    shape,
                };
                let axis = [None, Some(0), Some(-1)][(case / 5) % 3];
                let keepdims = (case / 3) % 2 == 1;
                let (shape, data) = reduce_bool(&tensor, axis, keepdims, case % 2 == 1).unwrap();
                assert_eq!(shape.unwrap_or_default(), expected_shape, "case {case}");
                assert_eq!(data, parse_bool_oracle(expected_data), "case {case}");
            }
        }
        assert_eq!(lines.lines().count() - 1, 360);
    }

    fn parse_bool_oracle(text: &str) -> Vec<u8> {
        if text.is_empty() {
            Vec::new()
        } else {
            text.split(',')
                .map(|value| u8::from(value == "1"))
                .collect()
        }
    }
}
