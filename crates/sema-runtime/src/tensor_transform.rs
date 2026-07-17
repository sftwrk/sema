//! Bounded shape/index/device transforms for the native dense tensor backend.
//!
//! `TensorVal` is always row-major contiguous CPU storage.  Operations here
//! preserve that invariant, allocate exactly one result buffer, and reject
//! unsupported devices instead of pretending that a transfer occurred.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use sema_math::Complex64;

use crate::tensor::{
    checked_numel, MAX_TENSOR_ELEMENTS, MAX_TENSOR_RANK, MAX_TENSOR_REDUCTION_WORK,
};
use crate::value::{TensorDType, TensorData, TensorVal, Value, MAX_TENSOR_INDEX_COPY_ELEMENTS};

const MAX_TENSOR_SPLITS: usize = 4_096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TensorTransformError {
    Shape(String),
    DType(String),
    Index(String),
    Resource(String),
    Value(String),
    Overflow(String),
}

pub(crate) fn reshape(
    tensor: &TensorVal,
    shape: Vec<usize>,
) -> Result<Value, TensorTransformError> {
    validate_rank(&shape)?;
    let elements = checked_numel(&shape).map_err(TensorTransformError::Resource)?;
    validate_tensor(tensor)?;
    if elements != tensor.data.len() {
        return Err(TensorTransformError::Shape(format!(
            "cannot reshape {} elements into shape {shape:?}",
            tensor.data.len()
        )));
    }
    Ok(tensor_value(shape, tensor.data.clone()))
}

pub(crate) fn flatten(tensor: &TensorVal) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    Ok(tensor_value(vec![tensor.data.len()], tensor.data.clone()))
}

pub(crate) fn squeeze(
    tensor: &TensorVal,
    axis: Option<i64>,
) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    let mut shape = tensor.shape.clone();
    if let Some(axis) = axis {
        let axis = normalize_axis(axis, shape.len(), false)?;
        if shape[axis] != 1 {
            return Err(TensorTransformError::Shape(format!(
                "cannot squeeze axis {axis} with size {}",
                shape[axis]
            )));
        }
        shape.remove(axis);
    } else {
        shape.retain(|dimension| *dimension != 1);
    }
    Ok(tensor_value(shape, tensor.data.clone()))
}

pub(crate) fn unsqueeze(tensor: &TensorVal, axis: i64) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    let axis = normalize_axis(axis, tensor.shape.len(), true)?;
    let mut shape = tensor.shape.clone();
    shape.insert(axis, 1);
    validate_rank(&shape)?;
    Ok(tensor_value(shape, tensor.data.clone()))
}

pub(crate) fn transpose(
    tensor: &TensorVal,
    axes: Option<&[i64]>,
) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    let rank = tensor.shape.len();
    let permutation = if let Some(axes) = axes {
        if axes.len() != rank {
            return Err(TensorTransformError::Shape(format!(
                "transpose permutation has {} axes for rank {rank}",
                axes.len()
            )));
        }
        let mut seen = vec![false; rank];
        let mut permutation = Vec::with_capacity(rank);
        for axis in axes {
            let axis = normalize_axis(*axis, rank, false)?;
            if seen[axis] {
                return Err(TensorTransformError::Shape(format!(
                    "transpose permutation repeats axis {axis}"
                )));
            }
            seen[axis] = true;
            permutation.push(axis);
        }
        permutation
    } else {
        (0..rank).rev().collect()
    };
    let shape = permutation
        .iter()
        .map(|axis| tensor.shape[*axis])
        .collect::<Vec<_>>();
    let strides = row_major_strides(&tensor.shape)?;
    remap(tensor, shape, |coordinates| {
        Ok(permutation
            .iter()
            .enumerate()
            .map(|(output_axis, source_axis)| coordinates[output_axis] * strides[*source_axis])
            .sum())
    })
}

pub(crate) fn broadcast_to(
    tensor: &TensorVal,
    shape: Vec<usize>,
) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    validate_rank(&shape)?;
    checked_numel(&shape).map_err(TensorTransformError::Resource)?;
    if shape.len() < tensor.shape.len() {
        return Err(TensorTransformError::Shape(format!(
            "cannot broadcast shape {:?} to lower-rank shape {shape:?}",
            tensor.shape
        )));
    }
    let offset = shape.len() - tensor.shape.len();
    for (source_axis, dimension) in tensor.shape.iter().enumerate() {
        let target = shape[offset + source_axis];
        if *dimension != 1 && *dimension != target {
            return Err(TensorTransformError::Shape(format!(
                "cannot broadcast shape {:?} to {shape:?}",
                tensor.shape
            )));
        }
    }
    let strides = row_major_strides(&tensor.shape)?;
    remap(tensor, shape, |coordinates| {
        Ok(tensor
            .shape
            .iter()
            .enumerate()
            .map(|(source_axis, dimension)| {
                let coordinate = if *dimension == 1 {
                    0
                } else {
                    coordinates[offset + source_axis]
                };
                coordinate * strides[source_axis]
            })
            .sum())
    })
}

pub(crate) fn index(tensor: &TensorVal, indices: &[i64]) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    if indices.len() > tensor.shape.len() {
        return Err(TensorTransformError::Index(format!(
            "{} indices supplied for rank-{} tensor",
            indices.len(),
            tensor.shape.len()
        )));
    }
    let strides = row_major_strides(&tensor.shape)?;
    let mut start = 0_usize;
    for (axis, index) in indices.iter().enumerate() {
        start = start
            .checked_add(normalize_index(*index, tensor.shape[axis], axis)? * strides[axis])
            .ok_or_else(|| {
                TensorTransformError::Resource("tensor index offset overflowed".into())
            })?;
    }
    let shape = tensor.shape[indices.len()..].to_vec();
    let elements = checked_numel(&shape).map_err(TensorTransformError::Resource)?;
    if elements > MAX_TENSOR_INDEX_COPY_ELEMENTS {
        return Err(TensorTransformError::Resource(format!(
            "tensor index would copy {elements} elements, exceeding the {MAX_TENSOR_INDEX_COPY_ELEMENTS}-element limit"
        )));
    }
    if shape.is_empty() {
        return scalar_at(&tensor.data, start);
    }
    let end = start
        .checked_add(elements)
        .ok_or_else(|| TensorTransformError::Resource("tensor index range overflowed".into()))?;
    Ok(tensor_value(shape, clone_range(&tensor.data, start, end)?))
}

pub(crate) fn slice(
    tensor: &TensorVal,
    start: i64,
    stop: i64,
    step: i64,
    axis: i64,
) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    let axis = normalize_axis(axis, tensor.shape.len(), false)?;
    let positions = slice_positions(tensor.shape[axis], start, stop, step)?;
    gather_positions(tensor, &positions, axis)
}

pub(crate) fn gather(
    tensor: &TensorVal,
    indices: &[i64],
    axis: i64,
) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    let axis = normalize_axis(axis, tensor.shape.len(), false)?;
    let positions = indices
        .iter()
        .map(|index| normalize_index(*index, tensor.shape[axis], axis))
        .collect::<Result<Vec<_>, _>>()?;
    gather_positions(tensor, &positions, axis)
}

pub(crate) fn concatenate(
    tensors: &[Rc<TensorVal>],
    axis: i64,
) -> Result<Value, TensorTransformError> {
    let first = tensors.first().ok_or_else(|| {
        TensorTransformError::Value("concatenate needs at least one tensor".into())
    })?;
    validate_tensor(first)?;
    let rank = first.shape.len();
    let axis = normalize_axis(axis, rank, false)?;
    let dtype = first.dtype();
    let mut shape = first.shape.clone();
    shape[axis] = 0;
    let mut boundaries = Vec::with_capacity(tensors.len());
    for tensor in tensors {
        validate_tensor(tensor)?;
        if tensor.shape.len() != rank {
            return Err(TensorTransformError::Shape(
                "concatenate inputs must have equal rank".into(),
            ));
        }
        if tensor.dtype() != dtype {
            return Err(TensorTransformError::DType(
                "concatenate inputs must have one dtype".into(),
            ));
        }
        for source_axis in 0..rank {
            if source_axis != axis && tensor.shape[source_axis] != first.shape[source_axis] {
                return Err(TensorTransformError::Shape(format!(
                    "concatenate shape mismatch at axis {source_axis}"
                )));
            }
        }
        shape[axis] = shape[axis]
            .checked_add(tensor.shape[axis])
            .ok_or_else(|| TensorTransformError::Resource("concatenate axis overflowed".into()))?;
        boundaries.push(shape[axis]);
    }
    validate_rank(&shape)?;
    let elements = checked_numel(&shape).map_err(TensorTransformError::Resource)?;
    let source_strides = tensors
        .iter()
        .map(|tensor| row_major_strides(&tensor.shape))
        .collect::<Result<Vec<_>, _>>()?;
    remap_many(tensors, shape, elements, |coordinates| {
        let source = boundaries.partition_point(|boundary| *boundary <= coordinates[axis]);
        let previous = if source == 0 {
            0
        } else {
            boundaries[source - 1]
        };
        let mut offset = 0_usize;
        for source_axis in 0..rank {
            let coordinate = if source_axis == axis {
                coordinates[source_axis] - previous
            } else {
                coordinates[source_axis]
            };
            offset += coordinate * source_strides[source][source_axis];
        }
        Ok((source, offset))
    })
}

pub(crate) fn stack(tensors: &[Rc<TensorVal>], axis: i64) -> Result<Value, TensorTransformError> {
    let first = tensors
        .first()
        .ok_or_else(|| TensorTransformError::Value("stack needs at least one tensor".into()))?;
    validate_tensor(first)?;
    if tensors.len() > MAX_TENSOR_ELEMENTS {
        return Err(TensorTransformError::Resource(
            "stack input count exceeds tensor element limit".into(),
        ));
    }
    for tensor in tensors {
        validate_tensor(tensor)?;
        if tensor.shape != first.shape {
            return Err(TensorTransformError::Shape(
                "stack inputs must have identical shapes".into(),
            ));
        }
        if tensor.dtype() != first.dtype() {
            return Err(TensorTransformError::DType(
                "stack inputs must have one dtype".into(),
            ));
        }
    }
    let axis = normalize_axis(axis, first.shape.len(), true)?;
    let mut shape = first.shape.clone();
    shape.insert(axis, tensors.len());
    validate_rank(&shape)?;
    let elements = checked_numel(&shape).map_err(TensorTransformError::Resource)?;
    let source_strides = row_major_strides(&first.shape)?;
    remap_many(tensors, shape, elements, |coordinates| {
        let source = coordinates[axis];
        let mut offset = 0_usize;
        for output_axis in 0..coordinates.len() {
            if output_axis == axis {
                continue;
            }
            let source_axis = if output_axis < axis {
                output_axis
            } else {
                output_axis - 1
            };
            offset += coordinates[output_axis] * source_strides[source_axis];
        }
        Ok((source, offset))
    })
}

pub(crate) fn split(
    tensor: &TensorVal,
    sections: usize,
    axis: i64,
) -> Result<Vec<Value>, TensorTransformError> {
    validate_tensor(tensor)?;
    if sections == 0 || sections > MAX_TENSOR_SPLITS {
        return Err(TensorTransformError::Resource(format!(
            "split sections must be in 1..={MAX_TENSOR_SPLITS}"
        )));
    }
    let axis = normalize_axis(axis, tensor.shape.len(), false)?;
    let size = tensor.shape[axis];
    if size % sections != 0 {
        return Err(TensorTransformError::Shape(format!(
            "axis size {size} is not divisible by {sections} sections"
        )));
    }
    let width = size / sections;
    (0..sections)
        .map(|section| {
            let start = section * width;
            gather_positions(tensor, &(start..start + width).collect::<Vec<_>>(), axis)
        })
        .collect()
}

pub(crate) fn scatter(
    tensor: &TensorVal,
    indices: &[i64],
    updates: &TensorVal,
    axis: i64,
) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    validate_tensor(updates)?;
    let axis = normalize_axis(axis, tensor.shape.len(), false)?;
    let positions = indices
        .iter()
        .map(|index| normalize_index(*index, tensor.shape[axis], axis))
        .collect::<Result<Vec<_>, _>>()?;
    let mut expected = tensor.shape.clone();
    expected[axis] = positions.len();
    if updates.shape != expected {
        return Err(TensorTransformError::Shape(format!(
            "scatter updates have shape {:?}, expected {expected:?}",
            updates.shape
        )));
    }
    if updates.dtype() != tensor.dtype() {
        return Err(TensorTransformError::DType(
            "scatter tensor and updates must have one dtype".into(),
        ));
    }
    let target_strides = row_major_strides(&tensor.shape)?;
    let update_elements = checked_numel(&updates.shape).map_err(TensorTransformError::Resource)?;
    let mut coordinates = vec![0_usize; updates.shape.len()];
    let mut data = tensor.data.clone();
    macro_rules! scatter_values {
        ($target:expr, $source:expr) => {{
            for source_offset in 0..update_elements {
                let mut target_offset = 0_usize;
                for source_axis in 0..coordinates.len() {
                    let coordinate = if source_axis == axis {
                        positions[coordinates[source_axis]]
                    } else {
                        coordinates[source_axis]
                    };
                    target_offset += coordinate * target_strides[source_axis];
                }
                $target[target_offset] = $source[source_offset];
                advance_coordinates(&mut coordinates, &updates.shape);
            }
        }};
    }
    match (&mut data, &updates.data) {
        (TensorData::F64(target), TensorData::F64(source)) => scatter_values!(target, source),
        (TensorData::Bool(target), TensorData::Bool(source)) => scatter_values!(target, source),
        (TensorData::Complex(target), TensorData::Complex(source)) => {
            scatter_values!(target, source)
        }
        _ => unreachable!("scatter dtype equality was checked"),
    }
    Ok(tensor_value(tensor.shape.clone(), data))
}

pub(crate) fn cast(tensor: &TensorVal, dtype: &str) -> Result<Value, TensorTransformError> {
    validate_tensor(tensor)?;
    let target = match dtype {
        "f64" => TensorDType::F64,
        "bool" => TensorDType::Bool,
        "complex" => TensorDType::Complex,
        _ => {
            return Err(TensorTransformError::Value(format!(
                "unknown tensor dtype '{dtype}'"
            )))
        }
    };
    if tensor.dtype() == target {
        return Ok(tensor_value(tensor.shape.clone(), tensor.data.clone()));
    }
    let data = match (&tensor.data, target) {
        (TensorData::Bool(values), TensorDType::F64) => {
            TensorData::F64(values.iter().map(|value| f64::from(*value)).collect())
        }
        (TensorData::Bool(values), TensorDType::Complex) => TensorData::Complex(
            values
                .iter()
                .map(|value| Complex64::from_real(f64::from(*value)).expect("0/1 is finite"))
                .collect(),
        ),
        (TensorData::F64(values), TensorDType::Bool) => {
            TensorData::Bool(values.iter().map(|value| u8::from(*value != 0.0)).collect())
        }
        (TensorData::F64(values), TensorDType::Complex) => TensorData::Complex(
            values
                .iter()
                .map(|value| {
                    Complex64::from_real(*value).map_err(|error| {
                        TensorTransformError::Overflow(format!(
                            "cannot convert non-finite f64 to complex: {error}"
                        ))
                    })
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        (TensorData::Complex(values), TensorDType::Bool) => TensorData::Bool(
            values
                .iter()
                .map(|value| u8::from(value.real() != 0.0 || value.imag() != 0.0))
                .collect(),
        ),
        (TensorData::Complex(values), TensorDType::F64) => TensorData::F64(
            values
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    if value.imag() == 0.0 {
                        Ok(value.real())
                    } else {
                        Err(TensorTransformError::DType(format!(
                            "complex element {index} has nonzero imaginary part"
                        )))
                    }
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        _ => unreachable!("equal dtypes returned above"),
    };
    Ok(tensor_value(tensor.shape.clone(), data))
}

pub(crate) fn tensordot(
    left: &TensorVal,
    right: &TensorVal,
    axes: usize,
) -> Result<Value, TensorTransformError> {
    validate_tensor(left)?;
    validate_tensor(right)?;
    if axes > left.shape.len() || axes > right.shape.len() {
        return Err(TensorTransformError::Shape(format!(
            "tensordot axes {axes} exceeds operand ranks"
        )));
    }
    let left_contract = &left.shape[left.shape.len() - axes..];
    let right_contract = &right.shape[..axes];
    if left_contract != right_contract {
        return Err(TensorTransformError::Shape(format!(
            "tensordot contracted shapes {left_contract:?} and {right_contract:?} differ"
        )));
    }
    let contract = checked_numel(left_contract).map_err(TensorTransformError::Resource)?;
    let left_outer = checked_numel(&left.shape[..left.shape.len() - axes])
        .map_err(TensorTransformError::Resource)?;
    let right_outer =
        checked_numel(&right.shape[axes..]).map_err(TensorTransformError::Resource)?;
    let work = left_outer
        .checked_mul(right_outer)
        .and_then(|value| value.checked_mul(contract))
        .ok_or_else(|| TensorTransformError::Resource("tensordot work overflowed".into()))?;
    if work > MAX_TENSOR_REDUCTION_WORK {
        return Err(TensorTransformError::Resource(format!(
            "tensordot requires {work} multiply-adds, exceeding {MAX_TENSOR_REDUCTION_WORK}"
        )));
    }
    let mut shape = left.shape[..left.shape.len() - axes].to_vec();
    shape.extend_from_slice(&right.shape[axes..]);
    let data = match (&left.data, &right.data) {
        (TensorData::F64(left), TensorData::F64(right)) => {
            let mut output = Vec::with_capacity(left_outer * right_outer);
            for left_index in 0..left_outer {
                for right_index in 0..right_outer {
                    let mut sum = 0.0;
                    for contract_index in 0..contract {
                        sum += left[left_index * contract + contract_index]
                            * right[contract_index * right_outer + right_index];
                        if !sum.is_finite() {
                            return Err(TensorTransformError::Overflow(
                                "tensordot produced a non-finite result".into(),
                            ));
                        }
                    }
                    output.push(sum);
                }
            }
            TensorData::F64(output)
        }
        (TensorData::Complex(left), TensorData::Complex(right)) => {
            let mut output = Vec::with_capacity(left_outer * right_outer);
            for left_index in 0..left_outer {
                for right_index in 0..right_outer {
                    let mut sum = Complex64::from_real(0.0).expect("zero is finite");
                    for contract_index in 0..contract {
                        sum = sum
                            .checked_add(
                                left[left_index * contract + contract_index]
                                    .checked_mul(right[contract_index * right_outer + right_index])
                                    .map_err(|error| {
                                        TensorTransformError::Overflow(error.to_string())
                                    })?,
                            )
                            .map_err(|error| TensorTransformError::Overflow(error.to_string()))?;
                    }
                    output.push(sum);
                }
            }
            TensorData::Complex(output)
        }
        _ => {
            return Err(TensorTransformError::DType(
                "tensordot requires matching f64 or complex tensors".into(),
            ))
        }
    };
    Ok(tensor_value(shape, data))
}

pub(crate) fn einsum(
    specification: &str,
    operands: &[Rc<TensorVal>],
) -> Result<Value, TensorTransformError> {
    if operands.is_empty() || operands.len() > 2 {
        return Err(TensorTransformError::Value(
            "einsum currently accepts one or two operands".into(),
        ));
    }
    let (inputs, output) = specification.split_once("->").ok_or_else(|| {
        TensorTransformError::Value("einsum specification requires explicit '->' output".into())
    })?;
    let input_labels = inputs.split(',').collect::<Vec<_>>();
    if input_labels.len() != operands.len() {
        return Err(TensorTransformError::Value(format!(
            "einsum specification names {} operands, got {}",
            input_labels.len(),
            operands.len()
        )));
    }
    let output_labels = parse_labels(output)?;
    if output_labels.iter().collect::<BTreeSet<_>>().len() != output_labels.len() {
        return Err(TensorTransformError::Value(
            "einsum output labels must be unique".into(),
        ));
    }
    let mut dimensions = BTreeMap::new();
    let mut parsed_inputs = Vec::with_capacity(operands.len());
    for (labels, tensor) in input_labels.iter().zip(operands) {
        validate_tensor(tensor)?;
        let labels = parse_labels(labels)?;
        if labels.len() != tensor.shape.len() {
            return Err(TensorTransformError::Shape(format!(
                "einsum labels '{}' do not match shape {:?}",
                labels.iter().collect::<String>(),
                tensor.shape
            )));
        }
        for (label, dimension) in labels.iter().zip(&tensor.shape) {
            if let Some(existing) = dimensions.insert(*label, *dimension) {
                if existing != *dimension {
                    return Err(TensorTransformError::Shape(format!(
                        "einsum label '{label}' has dimensions {existing} and {dimension}"
                    )));
                }
            }
        }
        parsed_inputs.push(labels);
    }
    for label in &output_labels {
        if !dimensions.contains_key(label) {
            return Err(TensorTransformError::Value(format!(
                "einsum output label '{label}' does not occur in an input"
            )));
        }
    }
    let output_set = output_labels.iter().copied().collect::<BTreeSet<_>>();
    let contract_labels = dimensions
        .keys()
        .filter(|label| !output_set.contains(label))
        .copied()
        .collect::<Vec<_>>();
    let output_shape = output_labels
        .iter()
        .map(|label| dimensions[label])
        .collect::<Vec<_>>();
    let contract_shape = contract_labels
        .iter()
        .map(|label| dimensions[label])
        .collect::<Vec<_>>();
    let output_elements = checked_numel(&output_shape).map_err(TensorTransformError::Resource)?;
    let contract_elements =
        checked_numel(&contract_shape).map_err(TensorTransformError::Resource)?;
    let work = output_elements
        .checked_mul(contract_elements)
        .and_then(|value| value.checked_mul(operands.len()))
        .ok_or_else(|| TensorTransformError::Resource("einsum work overflowed".into()))?;
    if work > MAX_TENSOR_REDUCTION_WORK {
        return Err(TensorTransformError::Resource(format!(
            "einsum requires {work} indexed operations, exceeding {MAX_TENSOR_REDUCTION_WORK}"
        )));
    }
    let strides = operands
        .iter()
        .map(|tensor| row_major_strides(&tensor.shape))
        .collect::<Result<Vec<_>, _>>()?;
    let mut label_coordinates = BTreeMap::new();
    let evaluate_offsets =
        |output_coordinates: &[usize],
         contract_coordinates: &[usize],
         label_coordinates: &mut BTreeMap<char, usize>| {
            label_coordinates.clear();
            label_coordinates.extend(
                output_labels
                    .iter()
                    .copied()
                    .zip(output_coordinates.iter().copied()),
            );
            label_coordinates.extend(
                contract_labels
                    .iter()
                    .copied()
                    .zip(contract_coordinates.iter().copied()),
            );
            parsed_inputs
                .iter()
                .enumerate()
                .map(|(operand, labels)| {
                    labels
                        .iter()
                        .enumerate()
                        .map(|(axis, label)| label_coordinates[label] * strides[operand][axis])
                        .sum::<usize>()
                })
                .collect::<Vec<_>>()
        };
    let data = match operands[0].dtype() {
        TensorDType::F64
            if operands
                .iter()
                .all(|operand| operand.dtype() == TensorDType::F64) =>
        {
            let sources = operands
                .iter()
                .map(|operand| operand.f64s().expect("dtype checked"))
                .collect::<Vec<_>>();
            let mut output = Vec::with_capacity(output_elements);
            let mut output_coordinates = vec![0_usize; output_shape.len()];
            for _ in 0..output_elements {
                let mut sum = 0.0;
                let mut contract_coordinates = vec![0_usize; contract_shape.len()];
                for _ in 0..contract_elements {
                    let offsets = evaluate_offsets(
                        &output_coordinates,
                        &contract_coordinates,
                        &mut label_coordinates,
                    );
                    let product = sources
                        .iter()
                        .zip(offsets)
                        .map(|(source, offset)| source[offset])
                        .product::<f64>();
                    sum += product;
                    if !sum.is_finite() {
                        return Err(TensorTransformError::Overflow(
                            "einsum produced a non-finite result".into(),
                        ));
                    }
                    advance_coordinates(&mut contract_coordinates, &contract_shape);
                }
                output.push(sum);
                advance_coordinates(&mut output_coordinates, &output_shape);
            }
            TensorData::F64(output)
        }
        TensorDType::Complex
            if operands
                .iter()
                .all(|operand| operand.dtype() == TensorDType::Complex) =>
        {
            let sources = operands
                .iter()
                .map(|operand| operand.complexes().expect("dtype checked"))
                .collect::<Vec<_>>();
            let mut output = Vec::with_capacity(output_elements);
            let mut output_coordinates = vec![0_usize; output_shape.len()];
            for _ in 0..output_elements {
                let mut sum = Complex64::from_real(0.0).expect("zero is finite");
                let mut contract_coordinates = vec![0_usize; contract_shape.len()];
                for _ in 0..contract_elements {
                    let offsets = evaluate_offsets(
                        &output_coordinates,
                        &contract_coordinates,
                        &mut label_coordinates,
                    );
                    let mut product = Complex64::from_real(1.0).expect("one is finite");
                    for (source, offset) in sources.iter().zip(offsets) {
                        product = product
                            .checked_mul(source[offset])
                            .map_err(|error| TensorTransformError::Overflow(error.to_string()))?;
                    }
                    sum = sum
                        .checked_add(product)
                        .map_err(|error| TensorTransformError::Overflow(error.to_string()))?;
                    advance_coordinates(&mut contract_coordinates, &contract_shape);
                }
                output.push(sum);
                advance_coordinates(&mut output_coordinates, &output_shape);
            }
            TensorData::Complex(output)
        }
        _ => {
            return Err(TensorTransformError::DType(
                "einsum operands must share f64 or complex dtype".into(),
            ))
        }
    };
    Ok(tensor_value(output_shape, data))
}

fn gather_positions(
    tensor: &TensorVal,
    positions: &[usize],
    axis: usize,
) -> Result<Value, TensorTransformError> {
    let mut shape = tensor.shape.clone();
    shape[axis] = positions.len();
    let strides = row_major_strides(&tensor.shape)?;
    remap(tensor, shape, |coordinates| {
        Ok(coordinates
            .iter()
            .enumerate()
            .map(|(source_axis, coordinate)| {
                let coordinate = if source_axis == axis {
                    positions[*coordinate]
                } else {
                    *coordinate
                };
                coordinate * strides[source_axis]
            })
            .sum())
    })
}

fn remap(
    tensor: &TensorVal,
    shape: Vec<usize>,
    mut source_offset: impl FnMut(&[usize]) -> Result<usize, TensorTransformError>,
) -> Result<Value, TensorTransformError> {
    let elements = checked_numel(&shape).map_err(TensorTransformError::Resource)?;
    let mut coordinates = vec![0_usize; shape.len()];
    macro_rules! remap_values {
        ($values:expr, $variant:ident) => {{
            let mut output = Vec::with_capacity(elements);
            for _ in 0..elements {
                let offset = source_offset(&coordinates)?;
                output.push(*$values.get(offset).ok_or_else(|| {
                    TensorTransformError::Shape("tensor storage does not match its shape".into())
                })?);
                advance_coordinates(&mut coordinates, &shape);
            }
            TensorData::$variant(output)
        }};
    }
    let data = match &tensor.data {
        TensorData::F64(values) => remap_values!(values, F64),
        TensorData::Bool(values) => remap_values!(values, Bool),
        TensorData::Complex(values) => remap_values!(values, Complex),
    };
    Ok(tensor_value(shape, data))
}

fn remap_many(
    tensors: &[Rc<TensorVal>],
    shape: Vec<usize>,
    elements: usize,
    mut source_offset: impl FnMut(&[usize]) -> Result<(usize, usize), TensorTransformError>,
) -> Result<Value, TensorTransformError> {
    let mut coordinates = vec![0_usize; shape.len()];
    macro_rules! remap_values {
        ($accessor:ident, $variant:ident) => {{
            let sources = tensors
                .iter()
                .map(|tensor| tensor.$accessor().expect("dtype equality checked"))
                .collect::<Vec<_>>();
            let mut output = Vec::with_capacity(elements);
            for _ in 0..elements {
                let (source, offset) = source_offset(&coordinates)?;
                output.push(*sources[source].get(offset).ok_or_else(|| {
                    TensorTransformError::Shape("tensor storage does not match its shape".into())
                })?);
                advance_coordinates(&mut coordinates, &shape);
            }
            TensorData::$variant(output)
        }};
    }
    let data = match tensors[0].dtype() {
        TensorDType::F64 => remap_values!(f64s, F64),
        TensorDType::Bool => remap_values!(bools, Bool),
        TensorDType::Complex => remap_values!(complexes, Complex),
    };
    Ok(tensor_value(shape, data))
}

fn scalar_at(data: &TensorData, index: usize) -> Result<Value, TensorTransformError> {
    match data {
        TensorData::F64(values) => values.get(index).copied().map(Value::Float).ok_or_else(|| {
            TensorTransformError::Index("tensor scalar index is out of bounds".into())
        }),
        TensorData::Bool(values) => values
            .get(index)
            .map(|value| Value::Bool(*value != 0))
            .ok_or_else(|| {
                TensorTransformError::Index("tensor scalar index is out of bounds".into())
            }),
        TensorData::Complex(values) => values
            .get(index)
            .map(|value| Value::Domain(Rc::new(crate::domains::DomainVal::Complex(*value))))
            .ok_or_else(|| {
                TensorTransformError::Index("tensor scalar index is out of bounds".into())
            }),
    }
}

fn clone_range(
    data: &TensorData,
    start: usize,
    end: usize,
) -> Result<TensorData, TensorTransformError> {
    macro_rules! range {
        ($values:expr, $variant:ident) => {
            TensorData::$variant(
                $values
                    .get(start..end)
                    .ok_or_else(|| {
                        TensorTransformError::Shape(
                            "tensor storage does not match its declared shape".into(),
                        )
                    })?
                    .to_vec(),
            )
        };
    }
    Ok(match data {
        TensorData::F64(values) => range!(values, F64),
        TensorData::Bool(values) => range!(values, Bool),
        TensorData::Complex(values) => range!(values, Complex),
    })
}

fn tensor_value(shape: Vec<usize>, data: TensorData) -> Value {
    Value::Tensor(Rc::new(TensorVal { shape, data }))
}

fn validate_tensor(tensor: &TensorVal) -> Result<(), TensorTransformError> {
    validate_rank(&tensor.shape)?;
    let expected = checked_numel(&tensor.shape).map_err(TensorTransformError::Resource)?;
    if expected != tensor.data.len() {
        return Err(TensorTransformError::Shape(format!(
            "tensor shape {:?} requires {expected} values, got {}",
            tensor.shape,
            tensor.data.len()
        )));
    }
    Ok(())
}

fn validate_rank(shape: &[usize]) -> Result<(), TensorTransformError> {
    if shape.len() > MAX_TENSOR_RANK {
        return Err(TensorTransformError::Resource(format!(
            "tensor rank {} exceeds {MAX_TENSOR_RANK}",
            shape.len()
        )));
    }
    Ok(())
}

fn row_major_strides(shape: &[usize]) -> Result<Vec<usize>, TensorTransformError> {
    let mut strides = vec![1_usize; shape.len()];
    let mut stride = 1_usize;
    for axis in (0..shape.len()).rev() {
        strides[axis] = stride;
        stride = stride
            .checked_mul(shape[axis])
            .ok_or_else(|| TensorTransformError::Resource("tensor stride overflowed".into()))?;
    }
    Ok(strides)
}

fn normalize_axis(axis: i64, rank: usize, insertion: bool) -> Result<usize, TensorTransformError> {
    let limit = rank + usize::from(insertion);
    let signed_limit = i64::try_from(limit)
        .map_err(|_| TensorTransformError::Resource("tensor rank exceeds i64".into()))?;
    let normalized = if axis < 0 { axis + signed_limit } else { axis };
    if normalized < 0 || normalized >= signed_limit {
        return Err(TensorTransformError::Shape(format!(
            "axis {axis} is out of bounds for {}rank {rank}",
            if insertion { "insertion into " } else { "" }
        )));
    }
    usize::try_from(normalized)
        .map_err(|_| TensorTransformError::Resource("normalized axis exceeds usize".into()))
}

fn normalize_index(
    index: i64,
    dimension: usize,
    axis: usize,
) -> Result<usize, TensorTransformError> {
    let dimension = i64::try_from(dimension)
        .map_err(|_| TensorTransformError::Resource("tensor dimension exceeds i64".into()))?;
    let normalized = if index < 0 { index + dimension } else { index };
    if normalized < 0 || normalized >= dimension {
        return Err(TensorTransformError::Index(format!(
            "index {index} is out of bounds for axis {axis} with size {dimension}"
        )));
    }
    usize::try_from(normalized)
        .map_err(|_| TensorTransformError::Resource("normalized index exceeds usize".into()))
}

fn slice_positions(
    dimension: usize,
    start: i64,
    stop: i64,
    step: i64,
) -> Result<Vec<usize>, TensorTransformError> {
    if step == 0 {
        return Err(TensorTransformError::Value(
            "tensor slice step cannot be zero".into(),
        ));
    }
    let dimension = i64::try_from(dimension)
        .map_err(|_| TensorTransformError::Resource("tensor dimension exceeds i64".into()))?;
    let normalize = |value: i64| if value < 0 { value + dimension } else { value };
    let mut position = normalize(start);
    let stop = normalize(stop);
    let mut positions = Vec::new();
    if step > 0 {
        position = position.clamp(0, dimension);
        let stop = stop.clamp(0, dimension);
        while position < stop {
            positions.push(position as usize);
            position = position.checked_add(step).ok_or_else(|| {
                TensorTransformError::Resource("tensor slice position overflowed".into())
            })?;
        }
    } else {
        position = position.clamp(-1, dimension - 1);
        let stop = stop.clamp(-1, dimension - 1);
        while position > stop {
            positions.push(position as usize);
            position = position.checked_add(step).ok_or_else(|| {
                TensorTransformError::Resource("tensor slice position overflowed".into())
            })?;
        }
    }
    Ok(positions)
}

fn parse_labels(labels: &str) -> Result<Vec<char>, TensorTransformError> {
    labels
        .chars()
        .map(|label| {
            if label.is_ascii_alphabetic() {
                Ok(label)
            } else {
                Err(TensorTransformError::Value(format!(
                    "einsum label '{label}' is not an ASCII letter"
                )))
            }
        })
        .collect()
}

fn advance_coordinates(coordinates: &mut [usize], shape: &[usize]) {
    for axis in (0..coordinates.len()).rev() {
        coordinates[axis] += 1;
        if coordinates[axis] < shape[axis] {
            return;
        }
        coordinates[axis] = 0;
    }
}
