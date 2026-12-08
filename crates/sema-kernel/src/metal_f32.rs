//! Explicit approximate f32 batch execution, separate from the f64 kernel ABI.
//!
//! Equations are lowered by the canonical frontend. Inputs/constants are rounded
//! to f32 deliberately; no CPU fallback or f64-equivalence claim is made. Metal
//! work and retained buffers are bounded. Callers certify scientific error against
//! a separate reference; GPU throughput is not a physical-accuracy certificate.

use std::rc::Rc;

use sema_core::math_ast::EquationDef;
use sema_math::native::Resolver;

use crate::ir::{Node, Program};
use crate::KernelError;

pub const MAX_BATCH_ROWS: usize = 1 << 20;
pub const MAX_BATCH_BYTES: usize = 64 << 20;
const MAX_NODES: usize = 2048;
const MAX_LOWERING_WORK: usize = 65536;

/// Bounded canonical lowering before generating any Metal source or allocation.
pub fn lower(def: &Rc<EquationDef>, resolve: Resolver<'_>) -> Result<Program, KernelError> {
    crate::lower::lower_def_bounded(def, resolve, Some(MAX_LOWERING_WORK))
}

#[derive(Debug)]
pub struct BatchResult {
    pub values: Vec<f32>,
    pub columns: usize,
    pub device: String,
    pub wall_seconds: f64,
    pub gpu_seconds: Option<f64>,
    pub buffer_bytes: u64,
    pub device_allocated_bytes: u64,
    pub recommended_working_set_bytes: u64,
}

fn unsupported(program: &Program, detail: impl Into<String>) -> KernelError {
    KernelError::Codegen {
        equation: program.name.clone(),
        msg: detail.into(),
    }
}

fn unary_intrinsic(program: &Program, name: &'static str) -> Result<&'static str, KernelError> {
    match name {
        "sin" | "cos" | "tan" | "exp" | "log2" | "log10" | "sinh" | "cosh" | "tanh" | "asin"
        | "acos" | "atan" => Ok(name),
        "ln" | "log" => Ok("log"),
        other => Err(unsupported(
            program,
            format!("unsupported Metal f32 intrinsic `{other}`"),
        )),
    }
}

fn binary_intrinsic(program: &Program, name: &'static str) -> Result<&'static str, KernelError> {
    match name {
        "pow" | "atan2" => Ok(name),
        other => Err(unsupported(
            program,
            format!("unsupported Metal f32 intrinsic `{other}`"),
        )),
    }
}

fn validate(program: &Program) -> Result<(), KernelError> {
    if !program.min_vector_lens.is_empty()
        || program.scalar_count == 0
        || program.params.len() != program.scalar_count
        || program
            .params
            .iter()
            .any(|lane| !matches!(lane, crate::LaneParam::Scalar))
    {
        return Err(unsupported(
            program,
            "Metal f32 batches require scalar f64 parameters; vector parameters are not supported",
        ));
    }
    if program.nodes.len() > MAX_NODES || program.outputs.is_empty() {
        return Err(unsupported(
            program,
            "Metal f32 kernel exceeds its node limit or has no output",
        ));
    }
    if program.shape.len() != program.outputs.len()
        || program
            .outputs
            .iter()
            .any(|id| *id as usize >= program.nodes.len())
    {
        return Err(unsupported(program, "invalid Metal output layout"));
    }
    for (index, node) in program.nodes.iter().enumerate() {
        if node
            .operands()
            .into_iter()
            .flatten()
            .any(|id| id as usize >= index)
            || matches!(*node, Node::Scalar(column) if column as usize >= program.scalar_count)
            || matches!(*node, Node::Elem { .. })
        {
            return Err(unsupported(program, "invalid Metal scalar-input DAG"));
        }
        // Validate descriptor names on cache hits too: raw public IR must never
        // inject delimiters into the canonical hash and borrow another shader.
        match *node {
            Node::Call1(function, _) => {
                unary_intrinsic(program, function.name)?;
            }
            Node::Call2(function, _, _) => {
                binary_intrinsic(program, function.name)?;
            }
            Node::Const(value) if !value.is_finite() || !(value as f32).is_finite() => {
                return Err(unsupported(
                    program,
                    "constant is not finite and representable as f32",
                ))
            }
            _ => {}
        }
    }
    Ok(())
}

/// Generate only supported scalar-input IR. Never reinterpret Rust call pointers.
pub fn source(program: &Program) -> Result<String, KernelError> {
    validate(program)?;
    let mut source = String::from("#include <metal_stdlib>\nusing namespace metal;\n#pragma clang fp contract(off)\nkernel void equation_batch(device const float* input [[buffer(0)]], device float* output [[buffer(1)]], uint row [[thread_position_in_grid]]) {\n");
    for (index, node) in program.nodes.iter().enumerate() {
        let expression = match *node {
            Node::Const(value) => {
                let value_f32 = value as f32;
                if !value.is_finite() || !value_f32.is_finite() {
                    return Err(unsupported(
                        program,
                        "constant is not finite and representable as f32",
                    ));
                }
                format!("as_type<float>(0x{:08x}u)", value_f32.to_bits())
            }
            Node::Scalar(column) => format!("input[row * {}u + {column}u]", program.scalar_count),
            Node::Elem { .. } => {
                return Err(unsupported(
                    program,
                    "vector element in scalar-only Metal batch",
                ))
            }
            Node::Neg(a) => format!("-v{a}"),
            Node::Add(a, b) => format!("v{a} + v{b}"),
            Node::Sub(a, b) => format!("v{a} - v{b}"),
            Node::Mul(a, b) => format!("v{a} * v{b}"),
            Node::Div(a, b) => format!("v{a} / v{b}"),
            Node::Sqrt(a) => format!("sqrt(v{a})"),
            Node::Abs(a) => format!("abs(v{a})"),
            Node::Floor(a) => format!("floor(v{a})"),
            Node::Ceil(a) => format!("ceil(v{a})"),
            Node::Trunc(a) => format!("trunc(v{a})"),
            Node::Nearest(a) => format!("rint(v{a})"),
            Node::Call1(function, a) => {
                let name = unary_intrinsic(program, function.name)?;
                format!("{name}(v{a})")
            }
            Node::Call2(function, a, b) => {
                let name = binary_intrinsic(program, function.name)?;
                format!("{name}(v{a}, v{b})")
            }
        };
        source.push_str(&format!("  float v{index} = {expression};\n"));
    }
    for (column, node) in program.outputs.iter().enumerate() {
        source.push_str(&format!(
            "  output[row * {}u + {column}u] = v{node};\n",
            program.outputs.len()
        ));
    }
    source.push_str("}\n");
    Ok(source)
}

pub fn execute(program: &Program, input: &[f32], rows: usize) -> Result<BatchResult, KernelError> {
    validate(program)?;
    let input_len = rows.checked_mul(program.scalar_count);
    let output_len = rows.checked_mul(program.outputs.len());
    let bytes = input_len
        .and_then(|n| output_len.and_then(|m| n.checked_add(m)))
        .and_then(|n| n.checked_mul(4));
    if rows == 0
        || rows > MAX_BATCH_ROWS
        || input_len != Some(input.len())
        || !bytes.is_some_and(|n| n <= MAX_BATCH_BYTES)
        || input.iter().any(|value| !value.is_finite())
    {
        return Err(KernelError::Shape {
            msg: "invalid/nonfinite Metal f32 batch or bounded storage exceeded".into(),
        });
    }
    #[cfg(target_os = "macos")]
    {
        let Some(output_len) = output_len else {
            return Err(KernelError::Shape {
                msg: "invalid/nonfinite Metal f32 batch or bounded storage exceeded".into(),
            });
        };
        platform::execute(program, input, rows, output_len)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(KernelError::Backend {
            msg: "Metal f32 batches require macOS and an available Metal device; no CPU fallback"
                .into(),
        })
    }
}

/// Availability is observable capability, never permission or a CPU fallback.
pub fn available() -> bool {
    #[cfg(target_os = "macos")]
    {
        metal::Device::system_default().is_some()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
mod platform;
