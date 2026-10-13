//! Prelude: free builtins (len/abs/min/max/casts/collection helpers), value
//! constructors (Some/Ok/Err), the verification/monitor DSL markers, journaled
//! action verbs (alert/flag/...), and the effect/stdlib namespaces
//! (log/path/sql/db/clock/csv/json + the effect roots). Namespace roots resolve
//! to `Value::Module`; their members arrive here as `Value::Builtin("ns.op")`.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use base64::Engine;
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{FromPrimitive, One, Signed, ToPrimitive, Zero};
use sema_core::ast::BinOp;
use sema_core::span::Span;
use sha2::{Digest, Sha256};

use crate::dict::{DictKey, DictVal};
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::json;
use crate::tensor::{MAX_TENSOR_ELEMENTS, MAX_TENSOR_RANK, MAX_TENSOR_REDUCTION_WORK};
use crate::util;
use crate::value::*;

const HTTP_HEADER_MAX_BYTES: usize = 64 << 10;
const HTTP_BODY_MAX_BYTES: usize = 8 << 20;
const HTTP_REQUEST_HEADER_MAX_COUNT: usize = 128;
const HTTP_RESPONSE_HEADER_MAX_COUNT: usize = 64;
const HTTP_HEADER_VALUE_MAX_BYTES: usize = 8 << 10;

const MAX_HASH_VALUE_BYTES: usize = 8 << 20;
const MAX_BINARY_BYTES: usize = 8 << 20;
const MAX_BINARY_ITEMS: usize = 2_000_000;

fn sha256_value(value: &Value) -> Result<String, String> {
    let mut digest = Sha256::new();
    match value {
        Value::Str(text) if text.len() <= MAX_HASH_VALUE_BYTES => digest.update(text.as_bytes()),
        Value::Bytes(bytes) if bytes.len() <= MAX_HASH_VALUE_BYTES => {
            digest.update(bytes.as_slice())
        }
        Value::List(values) if values.borrow().len() <= MAX_HASH_VALUE_BYTES => {
            for value in values.borrow().iter() {
                let Value::Int(byte) = value else {
                    return Err("crypto.sha256 expects str, bytes, or list[int] bytes".into());
                };
                digest.update([u8::try_from(*byte)
                    .map_err(|_| "crypto.sha256 byte values must be in 0..255")?]);
            }
        }
        Value::Str(_) | Value::Bytes(_) | Value::List(_) => {
            return Err(format!(
                "crypto.sha256 input exceeds the {MAX_HASH_VALUE_BYTES}-byte limit"
            ))
        }
        _ => return Err("crypto.sha256 expects str, bytes, or list[int] bytes".into()),
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn decode_base64_record(
    args: &[Value],
    operation: &str,
    item_bytes: usize,
) -> Result<Vec<u8>, String> {
    if args.len() != 3 {
        return Err(format!(
            "binary.{operation} expects payload, expected_sha256, and max_items"
        ));
    }
    let Value::Str(payload) = &args[0] else {
        return Err(format!("binary.{operation} payload must be str"));
    };
    let Value::Str(expected_sha256) = &args[1] else {
        return Err(format!("binary.{operation} expected_sha256 must be str"));
    };
    let Value::Int(max_items) = &args[2] else {
        return Err(format!("binary.{operation} max_items must be int"));
    };
    let max_items = usize::try_from(*max_items)
        .ok()
        .filter(|count| *count <= MAX_BINARY_ITEMS)
        .ok_or_else(|| format!("binary.{operation} max_items must be in 0..={MAX_BINARY_ITEMS}"))?;
    let max_bytes = max_items
        .checked_mul(item_bytes)
        .ok_or_else(|| format!("binary.{operation} max_items overflows byte bounds"))?
        .min(MAX_BINARY_BYTES);
    if payload.len() > MAX_BINARY_BYTES {
        return Err(format!(
            "binary.{operation} encoded input exceeds the {MAX_BINARY_BYTES}-byte limit"
        ));
    }
    let decoded_upper_bound = payload
        .len()
        .checked_add(3)
        .and_then(|length| length.checked_div(4))
        .and_then(|groups| groups.checked_mul(3))
        .ok_or_else(|| format!("binary.{operation} encoded size overflow"))?;
    if decoded_upper_bound > max_bytes.saturating_add(2) {
        return Err(format!(
            "binary.{operation} decoded input exceeds the {max_bytes}-byte operation limit"
        ));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.as_bytes())
        .map_err(|error| format!("binary.{operation} invalid base64: {error}"))?;
    if bytes.len() > max_bytes || bytes.len() > MAX_BINARY_BYTES {
        return Err(format!(
            "binary.{operation} decoded input exceeds the {max_bytes}-byte operation limit"
        ));
    }
    if bytes.len() % item_bytes != 0 {
        return Err(format!(
            "binary.{operation} decoded byte length {} is not divisible by {item_bytes}",
            bytes.len()
        ));
    }
    if expected_sha256.len() != 64
        || !expected_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(format!(
            "binary.{operation} expected_sha256 must be 64 lowercase hexadecimal characters"
        ));
    }
    let digest = format!("{:x}", Sha256::digest(&bytes));
    if digest.as_str() != expected_sha256.as_str() {
        return Err(format!(
            "binary.{operation} decoded SHA-256 differs from the declared digest"
        ));
    }
    Ok(bytes)
}

fn decode_base64_value(args: &[Value], operation: &str) -> Result<Value, String> {
    match operation {
        "decode_bytes" => Ok(Value::list(
            decode_base64_record(args, operation, 1)?
                .into_iter()
                .map(|byte| Value::Int(i64::from(byte)))
                .collect(),
        )),
        "decode_u16_le" => Ok(Value::list(
            decode_base64_record(args, operation, 2)?
                .chunks_exact(2)
                .map(|bytes| Value::Int(i64::from(u16::from_le_bytes([bytes[0], bytes[1]]))))
                .collect(),
        )),
        "decode_f32_le" => {
            let values = decode_base64_record(args, operation, 4)?
                .chunks_exact(4)
                .map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
                .map(|value| {
                    if value.is_finite() {
                        Ok(Value::Float(f64::from(value)))
                    } else {
                        Err(format!("binary.{operation} decoded a non-finite float"))
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Value::list(values))
        }
        _ => Err(format!("unknown binary operation binary.{operation}")),
    }
}

fn cli_option_values(program_args: &[String], option: &str) -> Result<Vec<String>, String> {
    if program_args.len() > 1024 {
        return Err("program argument count exceeds the 1024-item limit".into());
    }
    let assignment = format!("{option}=");
    let mut values = Vec::new();
    let mut index = 0;
    while index < program_args.len() {
        let argument = &program_args[index];
        if argument == option {
            let Some(value) = program_args.get(index + 1) else {
                return Err(format!("{option} requires a value"));
            };
            if value.starts_with("--") {
                return Err(format!("{option} requires a value"));
            }
            values.push(value.clone());
            index += 2;
            continue;
        }
        if let Some(value) = argument.strip_prefix(&assignment) {
            if value.is_empty() {
                return Err(format!("{option} requires a value"));
            }
            values.push(value.to_string());
        }
        index += 1;
    }
    Ok(values)
}

pub(crate) fn cli_scalar(text: &str, template: &Value) -> Result<Value, String> {
    match template {
        Value::Int(_) => text
            .parse::<i64>()
            .map(Value::Int)
            .map_err(|_| format!("expected integer argument, got {text:?}")),
        Value::Float(_) => text
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .map(Value::Float)
            .ok_or_else(|| format!("expected finite float argument, got {text:?}")),
        Value::Bool(_) => match text {
            "true" | "1" => Ok(Value::Bool(true)),
            "false" | "0" => Ok(Value::Bool(false)),
            _ => Err(format!("expected boolean argument, got {text:?}")),
        },
        _ => Ok(Value::str(text)),
    }
}

pub(crate) fn cli_option(
    program_args: &[String],
    option: &str,
    default: Value,
) -> Result<Value, String> {
    let values = cli_option_values(program_args, option)?;
    if values.is_empty() {
        return Ok(default);
    }
    if let Value::List(defaults) = &default {
        let template = defaults.borrow().first().cloned().unwrap_or(Value::None);
        return Ok(Value::list(
            values
                .iter()
                .map(|value| cli_scalar(value, &template))
                .collect::<Result<Vec<_>, _>>()?,
        ));
    }
    if values.len() != 1 {
        return Err(format!("{option} may be provided only once"));
    }
    cli_scalar(&values[0], &default)
}

pub(crate) fn cli_typed_option(
    program_args: &[String],
    option: &str,
    missing: Value,
    template: &Value,
) -> Result<Value, String> {
    let values = cli_option_values(program_args, option)?;
    if values.is_empty() {
        return Ok(missing);
    }
    if values.len() != 1 {
        return Err(format!("{option} may be provided only once"));
    }
    cli_scalar(&values[0], template)
}

pub(crate) fn cli_collection_option(
    program_args: &[String],
    option: &str,
    element_template: &Value,
) -> Result<Value, String> {
    Ok(Value::list(
        cli_option_values(program_args, option)?
            .iter()
            .map(|value| cli_scalar(value, element_template))
            .collect::<Result<Vec<_>, _>>()?,
    ))
}

fn cli_flag(program_args: &[String], option: &str) -> Result<bool, String> {
    let count = program_args
        .iter()
        .filter(|argument| argument.as_str() == option)
        .count();
    if count > 1 {
        return Err(format!("{option} may be provided only once"));
    }
    if program_args
        .iter()
        .any(|argument| argument.starts_with(&format!("{option}=")))
    {
        return Err(format!("{option} does not accept a value"));
    }
    Ok(count == 1)
}
const HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Namespace roots that resolve to a module handle whose members dispatch here.
pub(crate) const NAMESPACES: &[&str] = &[
    "log",
    "path",
    "sql",
    "db",
    "clock",
    "csv",
    "json",
    "toml",
    "crypto",
    "yaml",
    "binary",
    "monitors",
    "fs",
    "net",
    "code",
    "proc",
    "observe",
    "simulation",
    "memory",
    "event",
    "env",
    "config",
    "package",
    "ui",
    "semantic",
    "protocol",
    "Agent",
    "Truth",
];

/// Standard-library *library* modules — pure/utility APIs (as opposed to the
/// effect capabilities in `!{...}` rows) that must be brought in with an
/// explicit `import` (§5.35). Kept out of the ambient namespace so a program's
/// library dependencies are declared, and an optimized implementation can be
/// swapped in behind the name.
pub const STDLIB_MODULES: &[&str] = &[
    "math", "lean", "smt", "cas", "latex", "io", "http", "stream", "skills", "mcp", "tools",
    "python", "physics",
];

pub fn is_stdlib_module(name: &str) -> bool {
    STDLIB_MODULES.contains(&name)
}

/// Exact rational constructor spellings (§3.1): free builtins that build the
/// public `QQ` value. Drives the `call_builtin` dispatch arm and is mirrored
/// row-for-row by `native_registry`.
pub(crate) const RATIONAL_CONSTRUCTOR_NAMES: &[&str] = &["QQ", "Rational", "rational", "to_QQ"];

/// Tensor/embedding builtins also reachable through the `math.` namespace
/// (§5.32): `math.zeros(...)` forwards to the free builtin of the same name.
pub(crate) const MATH_TENSOR_FORWARD_NAMES: &[&str] = &[
    "matmul", "zeros", "ones", "eye", "arange", "tensor", "dot", "mean", "sum",
];

/// Native-kernel members of the `math.` namespace (§5.28 "Native kernels").
pub(crate) const MATH_KERNEL_NAMES: &[&str] = &["kernel", "kernel_batch_f32"];

/// `math.` namespace constants (§5.32), resolved at attribute time — reading
/// `math.pi` yields the float directly, so constants never enter call dispatch.
pub(crate) const MATH_CONSTANTS: &[(&str, f64)] = &[
    ("pi", std::f64::consts::PI),
    ("e", std::f64::consts::E),
    ("tau", std::f64::consts::TAU),
    ("inf", f64::INFINITY),
    ("nan", f64::NAN),
];

/// Curated free builtins.
pub(crate) const BUILTINS: &[&str] = &[
    "len",
    "abs",
    "divmod",
    "min",
    "max",
    "prod",
    "argmin",
    "argmax",
    "max_abs",
    "clamp",
    "sum",
    "range",
    "round",
    "hash",
    "floor",
    "ceil",
    "sorted",
    "sort_by_score_desc",
    "unique",
    "flatten",
    "tokens",
    "words",
    "int",
    "Int",
    "ZZ",
    "QQ",
    "Rational",
    "rational",
    "complex",
    "Algebraic",
    "algebraic",
    "interval",
    "real_ball",
    "Quantity",
    "dimension",
    "dimension_check",
    "simplify_unit",
    "base_units",
    "derived_units",
    "unit_prefix",
    "quantity_uncertainty",
    "physical_constant",
    "quaternion",
    "modint",
    "Modular",
    "decimal",
    "machine_int",
    "to_machine_int",
    "BigInt",
    "to_ZZ",
    "to_QQ",
    "Real",
    "to_real",
    "Complex",
    "to_complex",
    "Interval",
    "to_interval",
    "Quaternion",
    "to_quaternion",
    "to_modular",
    "Decimal",
    "to_decimal",
    "DenseTensor",
    "to_dense_tensor",
    "SparseTensor",
    "to_sparse_tensor",
    "domain_of",
    "is_integer",
    "is_rational",
    "is_decimal",
    "is_algebraic",
    "is_real",
    "is_complex",
    "is_finite",
    "is_nan",
    "is_infinite",
    "is_exact",
    "is_symbolic",
    "is_tensor",
    "is_quantity",
    "rotate",
    "slerp",
    "i64",
    "i32",
    "f32",
    "f64",
    "float",
    "str",
    "bool",
    "f16",
    "bf16",
    "f8",
    "i8",
    "i16",
    "u8",
    "u16",
    "u32",
    "u64",
    "enumerate",
    "zip",
    "reversed",
    "map",
    "filter",
    "any",
    "all",
    "where",
    "dtype",
    "print",
    "dict",
    "set",
    "FiniteSet",
    "subset",
    "proper_subset",
    "superset",
    "union",
    "intersection",
    "set_difference",
    "symmetric_difference",
    "cartesian_product",
    "power_set",
    "indexed_union",
    "indexed_intersection",
    "indicator",
    "logical_not",
    "logical_and",
    "logical_or",
    "logical_xor",
    "implies",
    "iff",
    "forall",
    "exists",
    "exists_unique",
    "list",
    "bytes",
    "tensor",
    "matmul",
    "sparse",
    "sparse_matmul",
    "sparse_solve",
    "sparse_transpose",
    "sparse_lu",
    "sparse_lstsq",
    "sparse_eigs",
    "zeros",
    "ones",
    "eye",
    "arange",
    "full",
    "reshape",
    "squeeze",
    "unsqueeze",
    "transpose_axes",
    "broadcast_to",
    "broadcast_arrays",
    "concatenate",
    "concat",
    "stack",
    "batch",
    "split",
    "slice",
    "index",
    "gather",
    "scatter",
    "einsum",
    "tensordot",
    "contiguous",
    "to_device",
    "device",
    "to_dtype",
    "shape",
    "embed",
    "dot",
    "mean",
    "transcribe",
    "caption",
    "ocr",
    "vqa",
    "trace",
    "generate",
    "generate_stream",
    "transcribe_stream",
    "generate_batch",
    "image",
    "audio",
    "attachment",
    "attach",
    "content_text",
    "message",
    "compose",
    "call",
    "Some",
    "Ok",
    "Err",
    "option",
    "flag",
    "file_sha256",
    "json_read",
    "json_decode",
    "json_encode",
    "toml_read",
    "toml_decode",
    "sha256_value",
    "sha256_json_value",
    "sha256_file",
    "base64_decode_bytes",
    "base64_decode_u16_le",
    "base64_decode_f32_le",
    "hash_text",
    "hash_int",
    "slug",
    "statistical",
    "best_effort",
    "proved",
    "checked",
    "conformal_martingale",
    "alert",
    "quarantine",
    "publish",
    "replay",
    "degrade",
    "sample",
    "ring",
    "compile",
    "signal",
];

/// Whether `name` is a free builtin the prelude exposes at top level, as
/// opposed to a namespace handle. Effect inference needs the distinction: a
/// bare call to one of these resolves to the builtin table, not to nothing.
pub(crate) fn is_builtin(name: &str) -> bool {
    BUILTINS.contains(&name)
}

pub fn is_prelude_name(name: &str) -> bool {
    name == "None" || NAMESPACES.contains(&name) || BUILTINS.contains(&name)
}

/// Every name `is_prelude_name` accepts — the candidate list for "did you
/// mean" hints on an undefined name.
pub(crate) fn prelude_names() -> impl Iterator<Item = &'static str> {
    std::iter::once("None")
        .chain(NAMESPACES.iter().copied())
        .chain(BUILTINS.iter().copied())
}

pub fn prelude_value(name: &str) -> Value {
    if name == "None" {
        return Value::None;
    }
    if NAMESPACES.contains(&name) {
        return Value::Module(Rc::from(name));
    }
    Value::Builtin(Rc::from(name))
}

pub fn call_builtin(
    interp: &mut Interp,
    ctx: &Ctx,
    name: &str,
    args: Vec<Value>,
    kwargs: Vec<(String, Value)>,
    span: Span,
) -> ExecResult<Value> {
    if let Some((ns, op)) = name.split_once('.') {
        return call_namespaced(interp, ctx, ns, op, args, kwargs, span);
    }
    let signature = crate::native_registry::builtin_member(name).or_else(|| {
        (name.starts_with("signal[") && name.ends_with(']'))
            .then(|| crate::native_registry::builtin_member("signal"))
            .flatten()
    });
    let Some(signature) = signature else {
        return interp.err_at(ctx, span, "NameError", &format!("unknown builtin '{name}'"));
    };
    if let Err(message) =
        signature.validate_arguments(args.len(), kwargs.iter().map(|(name, _)| name.as_str()))
    {
        return interp.err_at(ctx, span, "TypeError", &message);
    }
    // Same authority as the namespaced path: one table, one entry point.
    let demand =
        crate::effect_demand::required_effects(&crate::effect_demand::Callee::Builtin { name });
    let demanded = demand.enforceable().first();
    if let Some(effect) = demanded {
        interp.check_effect_op(ctx, span, effect.path())?;
    }
    let operation_kind = demanded.map(|effect| {
        if effect.path().starts_with("model.") {
            "model"
        } else {
            "effect"
        }
    });
    let observation = if interp.journal.observations_enabled() && !interp.circuit_stack.is_empty() {
        match operation_kind {
            Some(node_kind) => interp.begin_operation_observation(
                &ctx.module,
                span,
                node_kind,
                name,
                &args,
                &kwargs,
            )?,
            None => None,
        }
    } else {
        None
    };
    let result = (|| {
        // Multimodal message builtins (§5.49): image/audio/attachment/message/compose.
        if let Some(result) = interp.multimodal_builtin(ctx, name, &args, span) {
            return result;
        }
        match name {
        "signal" => interp.err_at(
            ctx,
            span,
            "TypeError",
            "signal requires an explicit durable payload type, for example signal[int](\"approval\")",
        ),
        typed_signal
            if typed_signal.starts_with("signal[") && typed_signal.ends_with(']') =>
        {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "typed signal expects exactly one positional string id, got {}",
                        args.len()
                    ),
                );
            }
            let Value::Str(id) = &args[0] else {
                return interp.err_at(ctx, span, "TypeError", "signal id must be str");
            };
            let payload_source = &typed_signal["signal[".len()..typed_signal.len() - 1];
            let payload_type = match sema_core::parser::parse_type(payload_source) {
                Ok(payload_type) => payload_type,
                Err(error) => {
                    return interp.err_at(
                        ctx,
                        span,
                        "SignalSchemaError",
                        &format!("invalid signal payload schema: {}", error.message),
                    );
                }
            };
            if !crate::interop::signal_payload_type_supported(&payload_type) {
                return interp.err_at(
                    ctx,
                    span,
                    "SignalSchemaError",
                    "signal payloads must use durable scalar, list, tuple, dict, Option, or union types",
                );
            }
            let schema = payload_type.canonical();
            let schema_sha256 = crate::observation::sha256_hex(schema.as_bytes());
            let mut fields = BTreeMap::new();
            fields.insert("__signal_id".to_string(), Value::str(id.to_string()));
            fields.insert("__signal_schema".to_string(), Value::str(schema));
            fields.insert(
                "__signal_schema_sha256".to_string(),
                Value::str(schema_sha256),
            );
            Ok(Value::Struct(Rc::new(StructVal {
                ty: "Signal".to_string(),
                fields: std::cell::RefCell::new(fields),
            })))
        }
        "len" => match args.first() {
            Some(Value::List(_))
            | Some(Value::Dict(_))
            | Some(Value::Tuple(_))
            | Some(Value::Str(_))
            | Some(Value::FiniteSet(_))
            | Some(Value::Embedding(_)) => Ok(Value::Int(seq_len(args.first()) as i64)),
            Some(Value::Bytes(b)) => Ok(Value::Int(b.len() as i64)),
            Some(other) => interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!("object of type '{}' has no len()", other.type_name()),
            ),
            None => interp.err_at(
                ctx,
                span,
                "TypeError",
                "len() takes exactly one argument (0 given)",
            ),
        },
        "abs" if args.len() != 1 || !kwargs.is_empty() => interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!(
                "abs expects exactly one positional argument, got {}",
                args.len()
            ),
        ),
        "abs" => match args.first() {
            Some(Value::Int(value)) => match value.checked_abs() {
                Some(value) => Ok(Value::Int(value)),
                None => Ok(Value::integer(BigInt::from(*value).abs())
                    .expect("i64 absolute value fits the exact-integer ceiling")),
            },
            Some(Value::BigInt(value)) => match Value::integer(value.abs()) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
            },
            Some(Value::Rational(value)) => match Value::rational_value(value.abs()) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
            },
            Some(Value::Float(value)) => Ok(Value::Float(value.abs())),
            Some(Value::Tensor(tensor)) if tensor.dtype() == TensorDType::Complex => {
                let values = tensor.complexes().expect("dtype checked above");
                let mut output = Vec::with_capacity(values.len());
                for (index, value) in values.iter().enumerate() {
                    match value.abs() {
                        Ok(value) => output.push(value),
                        Err(error) => {
                            let (kind, message) = crate::tensor::complex_error_parts(error);
                            return interp.err_at(
                                ctx,
                                span,
                                kind,
                                &format!("complex tensor element {index}: {message}"),
                            );
                        }
                    }
                }
                Ok(crate::tensor::tensor(tensor.shape.clone(), output))
            }
            Some(Value::Domain(value)) => match crate::domains::abs(value) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            },
            Some(value) => interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!("abs expects a number, got {}", value.type_name()),
            ),
            None => interp.err_at(ctx, span, "TypeError", "abs expects one argument"),
        },
        constructor @ ("complex" | "Complex" | "to_complex") => {
            if !kwargs.is_empty()
                || args.len() > 2
                || (constructor == "to_complex" && args.is_empty())
            {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "{constructor} expects {} positional arguments, got {}",
                        if constructor == "to_complex" {
                            "one or two"
                        } else {
                            "zero to two"
                        },
                        args.len()
                    ),
                );
            }
            if args.is_empty() {
                return crate::domains::complex(0.0, 0.0).map_or_else(
                    |error| interp.err_at(ctx, span, error.kind, &error.message),
                    Ok,
                );
            }
            if args.len() == 1 && matches!(args[0], Value::Domain(_)) {
                return if args[0].type_name() == "complex" {
                    Ok(args[0].clone())
                } else {
                    interp.err_at(ctx, span, "TypeError", "complex cannot convert this domain")
                };
            }
            let component = |value: &Value| -> Result<f64, (&'static str, String)> {
                if !value.is_numeric_scalar() {
                    return Err((
                        "TypeError",
                        format!(
                            "complex components must be real numbers, got {}",
                            value.type_name()
                        ),
                    ));
                }
                value.as_f64().filter(|value| value.is_finite()).ok_or((
                    "DomainError",
                    "complex components must be finite and f64-representable".into(),
                ))
            };
            let real = match component(&args[0]) {
                Ok(value) => value,
                Err((kind, message)) => return interp.err_at(ctx, span, kind, &message),
            };
            let imag = match args.get(1).map(component).transpose() {
                Ok(value) => value.unwrap_or(0.0),
                Err((kind, message)) => return interp.err_at(ctx, span, kind, &message),
            };
            match crate::domains::complex(real, imag) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        constructor @ ("Algebraic" | "algebraic") => {
            if !kwargs.is_empty() || args.len() != 3 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "{constructor} expects coefficients, lower bound, and upper bound"
                    ),
                );
            }
            match crate::domains::algebraic(&args[0], &args[1], &args[2]) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        "interval" | "Interval" | "to_interval" => {
            if !kwargs.is_empty() || !matches!(args.len(), 1 | 2) {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "interval expects one or two positional arguments, got {}",
                        args.len()
                    ),
                );
            }
            if args.len() == 1 && matches!(args[0], Value::Domain(_)) {
                return if args[0].type_name() == "interval" {
                    Ok(args[0].clone())
                } else {
                    interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "interval cannot convert this domain",
                    )
                };
            }
            let endpoint = |value: &Value| {
                if !value.is_numeric_scalar() {
                    return Err((
                        "TypeError",
                        format!(
                            "interval endpoints must be real numbers, got {}",
                            value.type_name()
                        ),
                    ));
                }
                value.as_f64().filter(|value| value.is_finite()).ok_or((
                    "DomainError",
                    "interval endpoints must be finite and f64-representable".into(),
                ))
            };
            let lower = match endpoint(&args[0]) {
                Ok(value) => value,
                Err((kind, message)) => return interp.err_at(ctx, span, kind, &message),
            };
            let upper = match args.get(1).map(endpoint).transpose() {
                Ok(value) => value.unwrap_or(lower),
                Err((kind, message)) => return interp.err_at(ctx, span, kind, &message),
            };
            match crate::domains::interval(lower, upper) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        "real_ball" => {
            if !kwargs.is_empty() || !matches!(args.len(), 1 | 2) {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "real_ball expects a midpoint and optional radius",
                );
            }
            let scalar = |value: &Value, label| {
                value
                    .as_f64()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| {
                        (
                            "TypeError",
                            format!("real_ball {label} must be a finite real number"),
                        )
                    })
            };
            let midpoint = match scalar(&args[0], "midpoint") {
                Ok(value) => value,
                Err((kind, message)) => return interp.err_at(ctx, span, kind, &message),
            };
            let radius = match args.get(1).map(|value| scalar(value, "radius")).transpose() {
                Ok(value) => value.unwrap_or(0.0),
                Err((kind, message)) => return interp.err_at(ctx, span, kind, &message),
            };
            match crate::domains::real_ball(midpoint, radius) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        constructor @ "Quantity" => {
            if !kwargs.is_empty() || args.len() != 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{constructor} expects a finite value and unit name"),
                );
            }
            let Some(value) = args[0].as_f64().filter(|value| value.is_finite()) else {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{constructor} value must be a finite real number"),
                );
            };
            let Value::Str(unit) = &args[1] else {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{constructor} unit must be a string"),
                );
            };
            match crate::domains::quantity(value, unit) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        inspector @ ("dimension" | "simplify_unit") => {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{inspector} expects one quantity or unit name"),
                );
            }
            let result = if inspector == "dimension" {
                crate::domains::quantity_dimensions(&args[0])
            } else {
                crate::domains::simplify_unit(&args[0])
            };
            match result {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        comparator @ "dimension_check" => {
            if !kwargs.is_empty() || args.len() != 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{comparator} expects two quantities or unit names"),
                );
            }
            match crate::domains::quantity_dimensions_match(&args[0], &args[1]) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        table @ ("base_units" | "derived_units") => {
            if !kwargs.is_empty() || !args.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{table} expects no arguments"),
                );
            }
            Ok(crate::domains::unit_table(table == "base_units"))
        }
        resolver @ ("unit_prefix" | "physical_constant") => {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{resolver} expects one name"),
                );
            }
            let Value::Str(name) = &args[0] else {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{resolver} name must be a string"),
                );
            };
            let result = if resolver == "unit_prefix" {
                crate::domains::unit_prefix(name)
            } else {
                crate::domains::physical_constant(name)
            };
            match result {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        "quantity_uncertainty" => {
            if !kwargs.is_empty() || args.len() != 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "quantity_uncertainty expects a center and absolute quantity uncertainty",
                );
            }
            match crate::domains::quantity_uncertainty(&args[0], &args[1]) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        constructor @ ("quaternion" | "Quaternion" | "to_quaternion") => {
            if !kwargs.is_empty()
                || args.len() > 4
                || (constructor == "to_quaternion" && args.is_empty())
            {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "{constructor} expects {} positional arguments, got {}",
                        if constructor == "to_quaternion" {
                            "one to four"
                        } else {
                            "zero to four"
                        },
                        args.len()
                    ),
                );
            }
            if args.len() == 1 && matches!(args[0], Value::Domain(_)) {
                return if args[0].type_name() == "quaternion" {
                    Ok(args[0].clone())
                } else {
                    interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "quaternion cannot convert this domain",
                    )
                };
            }
            let mut components = [0.0; 4];
            for (index, value) in args.iter().enumerate() {
                if !value.is_numeric_scalar() {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!(
                            "quaternion components must be real numbers, got {}",
                            value.type_name()
                        ),
                    );
                }
                let Some(component) = value.as_f64().filter(|value| value.is_finite()) else {
                    return interp.err_at(
                        ctx,
                        span,
                        "DomainError",
                        "quaternion components must be finite and f64-representable",
                    );
                };
                components[index] = component;
            }
            match crate::domains::quaternion(
                components[0],
                components[1],
                components[2],
                components[3],
            ) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        constructor @ ("modint" | "Modular" | "to_modular") => {
            if !kwargs.is_empty() || args.len() != 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "{constructor} expects exactly two positional integers, got {}",
                        args.len()
                    ),
                );
            }
            match crate::domains::modint(&args[0], &args[1]) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        "decimal" | "Decimal" | "to_decimal" => {
            if args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "decimal expects exactly one positional value, got {}",
                        args.len()
                    ),
                );
            }
            let (mut precision, mut rounding) = crate::domains::decimal_context(&args[0])
                .map(|(precision, rounding)| (precision, rounding.to_string()))
                .unwrap_or((28, "half_even".to_string()));
            let mut seen_precision = false;
            let mut seen_rounding = false;
            for (name, value) in kwargs {
                match name.as_str() {
                    "precision" if !seen_precision => {
                        let Some(exact) = value
                            .as_u64_exact()
                            .and_then(|value| u32::try_from(value).ok())
                        else {
                            return interp.err_at(
                                ctx,
                                span,
                                "TypeError",
                                "decimal precision must be an exact u32 integer",
                            );
                        };
                        precision = exact;
                        seen_precision = true;
                    }
                    "rounding" if !seen_rounding => {
                        let Value::Str(name) = value else {
                            return interp.err_at(
                                ctx,
                                span,
                                "TypeError",
                                "decimal rounding must be a string",
                            );
                        };
                        rounding = name.to_string();
                        seen_rounding = true;
                    }
                    "precision" | "rounding" => {
                        return interp.err_at(ctx, span, "TypeError", "duplicate decimal keyword")
                    }
                    _ => return interp.err_at(ctx, span, "TypeError", "unknown decimal keyword"),
                }
            }
            match crate::domains::decimal(&args[0], precision, &rounding) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        "domain_of" => {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "domain_of expects exactly one positional value",
                );
            }
            Ok(Value::str(scientific_domain_name(&args[0])))
        }
        predicate
            @ ("is_integer"
            | "is_rational"
            | "is_decimal"
            | "is_algebraic"
            | "is_real"
            | "is_complex"
            | "is_finite"
            | "is_nan"
            | "is_infinite"
            | "is_exact"
            | "is_symbolic"
            | "is_tensor"
            | "is_quantity") =>
        {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{predicate} expects exactly one positional value"),
                );
            }
            Ok(Value::Bool(scientific_predicate(predicate, &args[0])))
        }
        "rotate" => {
            if !kwargs.is_empty() || args.len() != 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "rotate expects exactly two positional arguments, got {}",
                        args.len()
                    ),
                );
            }
            match crate::domains::rotate(&args[0], &args[1]) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        "slerp" => {
            if !kwargs.is_empty() || args.len() != 3 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "slerp expects exactly three positional arguments, got {}",
                        args.len()
                    ),
                );
            }
            match crate::domains::slerp(&args[0], &args[1], &args[2]) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
            }
        }
        "divmod" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "divmod expects exactly two positional numbers ({} given)",
                        args.len()
                    ),
                );
            }
            let (numerator, denominator) = (args[0].clone(), args[1].clone());
            if !numerator.is_numeric_scalar() || !denominator.is_numeric_scalar() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "divmod expects numbers, got {} and {}",
                        numerator.type_name(),
                        denominator.type_name()
                    ),
                );
            }
            let quotient = interp.binary_values(
                ctx,
                BinOp::FloorDiv,
                numerator.clone(),
                denominator.clone(),
                span,
            )?;
            let remainder = interp.binary_values(ctx, BinOp::Mod, numerator, denominator, span)?;
            Ok(Value::Tuple(std::rc::Rc::new(vec![quotient, remainder])))
        }
        "min" => min_max(interp, ctx, &args, &kwargs, span, false),
        "max" => min_max(interp, ctx, &args, &kwargs, span, true),
        "prod" => tensor_reduction_builtin(
            interp,
            ctx,
            &args,
            &kwargs,
            crate::tensor::TensorReduction::Product,
            span,
        ),
        "argmin" => tensor_reduction_builtin(
            interp,
            ctx,
            &args,
            &kwargs,
            crate::tensor::TensorReduction::ArgMin,
            span,
        ),
        "argmax" => tensor_reduction_builtin(
            interp,
            ctx,
            &args,
            &kwargs,
            crate::tensor::TensorReduction::ArgMax,
            span,
        ),
        "max_abs" => max_abs_values(interp, ctx, &args, &kwargs, span),
        "clamp" => clamp_value(interp, ctx, &args, &kwargs, span),
        "sum" => sum_builtin(interp, ctx, &args, &kwargs, span),
        "range" => {
            let (lo, hi) = match args.len() {
                0 => (0, 0),
                1 => match args[0].as_i64_exact() {
                    Some(value) => (0, value),
                    None => {
                        return interp.err_at(ctx, span, "ValueError", "range bound must fit i64")
                    }
                },
                _ => match (args[0].as_i64_exact(), args[1].as_i64_exact()) {
                    (Some(left), Some(right)) => (left, right),
                    _ => {
                        return interp.err_at(ctx, span, "ValueError", "range bounds must fit i64")
                    }
                },
            };
            if hi > lo && hi.saturating_sub(lo) as u64 > 1_000_000 {
                return interp.err_at(
                    ctx,
                    span,
                    "ResourceLimit",
                    "range exceeds the 1000000-item materialization limit",
                );
            }
            Ok(Value::list((lo..hi).map(Value::Int).collect()))
        }
        "round" => call_integer_round(interp, ctx, "round", &args, kwargs.len(), span),
        // Stable non-negative hash under the same identity relation dictionaries use.
        "hash" => {
            if args.len() != 1 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "hash() expects exactly one positional argument and no keyword arguments",
                );
            }
            let hash = match DictKey::stable_hash_value(&args[0]) {
                Ok(hash) => hash,
                Err(error) => return interp.dict_key_error(ctx, span, error),
            };
            Ok(Value::Int((hash >> 1) as i64))
        }
        "floor" => call_integer_round(interp, ctx, "floor", &args, kwargs.len(), span),
        "ceil" => call_integer_round(interp, ctx, "ceil", &args, kwargs.len(), span),
        "sorted" => {
            if args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "sorted() expects exactly one positional argument (the iterable)",
                );
            }
            let mut key_fn = None;
            let mut reverse = false;
            for (name, value) in &kwargs {
                match (name.as_str(), value) {
                    ("key", Value::None) => key_fn = None,
                    ("key", f) => key_fn = Some(f.clone()),
                    ("reverse", Value::Bool(flag)) => reverse = *flag,
                    ("reverse", other) => {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            &format!("sorted() reverse= must be a bool, got {}", other.type_name()),
                        )
                    }
                    (other, _) => {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            &format!("sorted() got an unexpected keyword argument `{other}` (accepted: key, reverse)"),
                        )
                    }
                }
            }
            let items = as_list(args.first());
            let keys = match &key_fn {
                Some(f) => {
                    let mut keys = Vec::with_capacity(items.len());
                    for item in &items {
                        keys.push(interp.call_value(ctx, f, vec![item.clone()], Vec::new(), span)?);
                    }
                    keys
                }
                None => items.clone(),
            };
            match sort_order(&keys, reverse) {
                Ok(order) => Ok(Value::list(order.into_iter().map(|i| items[i].clone()).collect())),
                Err((kind, message)) => interp.err_at(ctx, span, &kind, &message),
            }
        }
        "sort_by_score_desc" => {
            // Descending by `.score`, stable tie-break on ascending `.id` — a
            // deterministic total order (matches the GraphRAG spec's tie rule),
            // so the ordering is reproducible across runs.
            let mut items = as_list(args.first());
            items.sort_by(|a, b| {
                score_of(b)
                    .partial_cmp(&score_of(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| id_of(a).cmp(&id_of(b)))
            });
            Ok(Value::list(items))
        }
        "unique" => {
            let mut out: Vec<Value> = Vec::new();
            for v in as_list(args.first()) {
                if !out.iter().any(|x| x.eq_val(&v)) {
                    out.push(v);
                }
            }
            Ok(Value::list(out))
        }
        "flatten" => {
            if let [Value::Tensor(tensor)] = args.as_slice() {
                if !kwargs.is_empty() {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "flatten(Tensor) does not accept keyword arguments",
                    );
                }
                return tensor_transform_result(
                    interp,
                    ctx,
                    span,
                    crate::tensor_transform::flatten(tensor),
                );
            }
            let mut out = Vec::new();
            for v in as_list(args.first()) {
                match v {
                    Value::List(inner) => out.extend(inner.borrow().iter().cloned()),
                    other => out.push(other),
                }
            }
            Ok(Value::list(out))
        }
        "tokens" => {
            // Token count in the one unit every meter and budget uses (§5.54):
            // the loaded model's tokenizer, else ceil(bytes / 4).
            let s = args.first().map(Value::text).unwrap_or_default();
            Ok(Value::Int(interp.count_tokens(&s)))
        }
        "enumerate" => {
            let items = as_list(args.first());
            Ok(Value::list(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| Value::tuple(vec![Value::Int(i as i64), v]))
                    .collect(),
            ))
        }
        "zip" => {
            let cols: Vec<Vec<Value>> = args.iter().map(|a| as_list(Some(a))).collect();
            let n = cols.iter().map(|c| c.len()).min().unwrap_or(0);
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                out.push(Value::tuple(cols.iter().map(|c| c[i].clone()).collect()));
            }
            Ok(Value::list(out))
        }
        "reversed" => {
            let mut items = as_list(args.first());
            items.reverse();
            Ok(Value::list(items))
        }
        "map" => {
            let f = args.first().cloned().unwrap_or(Value::None);
            let input = args.get(1);
            let tensor_shape = match input {
                Some(Value::Tensor(tensor)) => Some(tensor.shape.clone()),
                _ => None,
            };
            let items = as_list(input);
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(interp.call_value(ctx, &f, vec![it], Vec::new(), span)?);
            }
            let Some(shape) = tensor_shape else {
                return Ok(Value::list(out));
            };
            let mapped = Value::list(out);
            let tensor = match crate::tensor::from_value(&mapped) {
                Ok(Value::Tensor(tensor)) => tensor,
                Ok(_) => unreachable!("tensor construction returns a tensor"),
                Err(error) => return interp.tensor_build_error(ctx, span, error),
            };
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::reshape(&tensor, shape),
            )
        }
        "filter" => {
            let f = args.first().cloned().unwrap_or(Value::None);
            let items = as_list(args.get(1));
            let mut out = Vec::new();
            for it in items {
                let value = interp.call_value(ctx, &f, vec![it.clone()], Vec::new(), span)?;
                if interp.checked_truth(ctx, span, &value)? {
                    out.push(it);
                }
            }
            Ok(Value::list(out))
        }
        "any" | "all" if matches!(args.first(), Some(Value::Tensor(_))) => {
            tensor_bool_reduction(interp, ctx, name == "all", &args, &kwargs, span)
        }
        "any" | "all" => {
            if args.len() != 1 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{name} expects exactly one iterable"),
                );
            }
            let values = as_list(args.first());
            if name == "all" {
                for value in &values {
                    if !interp.checked_truth(ctx, span, value)? {
                        return Ok(Value::Bool(false));
                    }
                }
                Ok(Value::Bool(true))
            } else {
                for value in &values {
                    if interp.checked_truth(ctx, span, value)? {
                        return Ok(Value::Bool(true));
                    }
                }
                Ok(Value::Bool(false))
            }
        }
        "where" => tensor_where(interp, ctx, &args, &kwargs, span),
        "dtype" => {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(ctx, span, "TypeError", "dtype expects exactly one Tensor");
            }
            match &args[0] {
                Value::Tensor(tensor) => Ok(Value::str(tensor.dtype().name())),
                _ => interp.err_at(ctx, span, "TypeError", "dtype expects a Tensor"),
            }
        }
        "compile" => interp.compile_staged(ctx, args, kwargs, span),
        // Native tensors (§5.32).
        "tensor" | "DenseTensor" | "to_dense_tensor" => {
            if args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "tensor expects exactly one positional argument, got {}",
                        args.len()
                    ),
                );
            }
            let requested_dtype = match kwargs.as_slice() {
                [] => None,
                [(name, Value::Str(value))] if name == "dtype" => Some(value.as_str()),
                [(name, _)] if name == "dtype" => {
                    return interp.err_at(ctx, span, "TypeError", "tensor dtype must be a string")
                }
                _ => {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "tensor accepts only one `dtype` keyword",
                    )
                }
            };
            match crate::tensor::from_value(&args[0]) {
                Ok(Value::Tensor(tensor)) => {
                    if let Some(dtype) = requested_dtype {
                        if dtype == "bool"
                            && tensor.is_empty()
                            && !matches!(&args[0], Value::Tensor(_))
                        {
                            return Ok(crate::tensor::bool_tensor(
                                tensor.shape.clone(),
                                Vec::new(),
                            ));
                        }
                        if dtype == "complex"
                            && tensor.is_empty()
                            && !matches!(&args[0], Value::Tensor(_))
                        {
                            return Ok(crate::tensor::complex_tensor(
                                tensor.shape.clone(),
                                Vec::new(),
                            ));
                        }
                        match dtype {
                            "f64" | "bool" | "complex" if dtype != tensor.dtype().name() => {
                                return interp.err_at(
                                    ctx,
                                    span,
                                    "DTypeError",
                                    &format!(
                                        "tensor payload has dtype {}, not {dtype}",
                                        tensor.dtype().name()
                                    ),
                                )
                            }
                            "f64" | "bool" | "complex" => {}
                            "i64" | "f32" | "f16" | "bf16" => {
                                return interp.err_at(
                                    ctx,
                                    span,
                                    "UnsupportedError",
                                    "tensor currently supports only f64, bool, and complex dtypes",
                                )
                            }
                            _ => {
                                return interp.err_at(
                                    ctx,
                                    span,
                                    "ValueError",
                                    "unknown tensor dtype",
                                )
                            }
                        }
                    }
                    Ok(Value::Tensor(tensor))
                }
                Ok(_) => unreachable!("tensor construction returns Tensor"),
                Err(crate::tensor::TensorBuildError::Shape(error)) => {
                    interp.err_at(ctx, span, "ShapeError", &error)
                }
                Err(crate::tensor::TensorBuildError::DType(error)) => {
                    interp.err_at(ctx, span, "DTypeError", &error)
                }
                Err(crate::tensor::TensorBuildError::Resource(error)) => {
                    interp.err_at(ctx, span, "ResourceLimit", &error)
                }
                Err(crate::tensor::TensorBuildError::Overflow(error)) => {
                    interp.err_at(ctx, span, "OverflowError", &error)
                }
            }
        }
        "SparseTensor" | "to_sparse_tensor" if args.len() == 1 => match &args[0] {
            Value::SparseMatrix(matrix) if kwargs.is_empty() => {
                Ok(Value::SparseMatrix(matrix.clone()))
            }
            Value::SparseMatrix(_) => {
                interp.err_at(ctx, span, "TypeError", "sparse conversion rejects keywords")
            }
            value => interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!("cannot convert {} to sparse_tensor", value.type_name()),
            ),
        },
        "SparseTensor" | "to_sparse_tensor" => {
            sparse_builtin(interp, ctx, "sparse", &args, &kwargs, span)
        }
        "sparse" | "sparse_matmul" | "sparse_solve" | "sparse_transpose" | "sparse_lu"
        | "sparse_lstsq" | "sparse_eigs" => {
            sparse_builtin(interp, ctx, name, &args, &kwargs, span)
        }
        "matmul" => {
            if !kwargs.is_empty() || args.len() != 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "matmul expects exactly two positional arguments, got {}",
                        args.len()
                    ),
                );
            }
            interp.tensor_matmul(ctx, &args[0], &args[1], span)
        }
        "dot" => {
            if !kwargs.is_empty() || args.len() != 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "dot expects exactly two positional arguments, got {}",
                        args.len()
                    ),
                );
            }
            let a = match crate::tensor::coerce_tensor(&args[0]) {
                Ok(tensor) => tensor,
                Err(error) => return interp.tensor_build_error(ctx, span, error),
            };
            let b = match crate::tensor::coerce_tensor(&args[1]) {
                Ok(tensor) => tensor,
                Err(error) => return interp.tensor_build_error(ctx, span, error),
            };
            if a.shape.len() == 1 && a.shape == b.shape {
                let a_data = match a.f64s() {
                    Some(data) => data,
                    None => {
                        return interp.err_at(ctx, span, "DTypeError", "dot requires f64 tensors")
                    }
                };
                let b_data = match b.f64s() {
                    Some(data) => data,
                    None => {
                        return interp.err_at(ctx, span, "DTypeError", "dot requires f64 tensors")
                    }
                };
                if a_data.len() > MAX_TENSOR_REDUCTION_WORK {
                    return interp.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        &format!(
                            "dot() requires {} reductions, exceeding the {MAX_TENSOR_REDUCTION_WORK}-operation limit",
                            a_data.len()
                        ),
                    );
                }
                let sum = match crate::tensor::checked_dot_sum(
                    a_data,
                    b_data,
                    a_data.len(),
                    |index| index,
                    |index| index,
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        let (kind, message) = crate::tensor::tensor_op_error_parts(error);
                        return interp.err_at(ctx, span, kind, &format!("dot() {message}"));
                    }
                };
                Ok(Value::Float(sum))
            } else {
                interp.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    "dot() needs two equal-length vectors",
                )
            }
        }
        "zeros" => fill_tensor(interp, ctx, &args, &kwargs, 0.0, span),
        "ones" => fill_tensor(interp, ctx, &args, &kwargs, 1.0, span),
        "eye" => eye_tensor(interp, ctx, &args, &kwargs, span),
        "arange" => arange_tensor(interp, ctx, &args, &kwargs, span),
        "full" | "reshape" | "squeeze" | "unsqueeze" | "transpose_axes"
        | "broadcast_to" | "broadcast_arrays" | "concatenate" | "concat" | "stack"
        | "batch" | "split" | "slice" | "index" | "gather" | "scatter" | "einsum"
        | "tensordot" | "contiguous" | "to_device" | "device" | "to_dtype" => {
            tensor_transform_builtin(interp, ctx, name, &args, &kwargs, span)
        }
        "shape" => {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "shape expects exactly one positional argument, got {}",
                        args.len()
                    ),
                );
            }
            let shape = match &args[0] {
                Value::Int(_)
                | Value::BigInt(_)
                | Value::Rational(_)
                | Value::Float(_)
                | Value::Sim(_) => Vec::new(),
                value => match crate::tensor::coerce_tensor(value) {
                    Ok(tensor) => tensor.shape.clone(),
                    Err(error) => return interp.tensor_build_error(ctx, span, error),
                },
            };
            Ok(Value::list(
                shape
                    .into_iter()
                    .map(|dimension| {
                        Value::integer(BigInt::from(dimension))
                            .expect("bounded tensor dimensions fit the exact integer domain")
                    })
                    .collect(),
            ))
        }
        "embed" => {
            let s = args.first().map(Value::text).unwrap_or_default();
            authorize_configured_model(interp, ctx, span, "embed", "embed")?;
            let v = match interp.embed_seam(&s) {
                Ok(values) => values,
                Err(error) => return interp.model_err_at(ctx, span, &error),
            };
            let n = v.len();
            match crate::tensor::try_tensor(vec![n], v) {
                Ok(value) => Ok(value),
                Err(error) => interp.tensor_build_error(ctx, span, error),
            }
        }
        // Native speech-to-text (candle Whisper) when [models] stt is configured
        // (§5.43). Falls back to a typed error so callers can use the SDK path.
        "transcribe" => {
            let path = model_input_route(interp, ctx, span, args.first(), "audio", "transcribe")?;
            authorize_configured_model(interp, ctx, span, "transcribe", "stt")?;
            match interp.transcribe_seam(path.provider_path(), path.backend_path()) {
                Ok(Some(text)) => Ok(Value::str(text)),
                Ok(None) => interp.err_at(ctx, span, "SttError", "no native STT model configured ([models] stt) — use the SDK python path or set sema.toml"),
                Err(error) => interp.model_err_at(ctx, span, &error),
            }
        }
        // Streaming STT (§5.25): emit each 30 s window's transcript live and return
        // the list of segments — a long recording transcribes progressively.
        "transcribe_stream" => {
            use std::io::Write;
            let path = model_input_route(interp, ctx, span, args.first(), "audio", "transcribe")?;
            authorize_configured_model(interp, ctx, span, "transcribe", "stt")?;
            let mut segs: Vec<Value> = Vec::new();
            let debug = interp.debug_protocol_active();
            let mut streamed = String::new();
            let full =
                interp.transcribe_stream_seam(path.provider_path(), path.backend_path(), |seg| {
                    if debug {
                        streamed.push_str(seg);
                        streamed.push(' ');
                    } else {
                        print!("{seg} ");
                        let _ = std::io::stdout().flush();
                    }
                    segs.push(Value::str(seg.to_string()));
                });
            if debug && !streamed.is_empty() {
                streamed.push('\n');
                interp.dbg_output("stdout", &streamed);
            }
            match full {
                Ok(Some(_)) => {
                    if !debug {
                        println!();
                    }
                    Ok(Value::list(segs))
                }
                Ok(None) => interp.err_at(
                    ctx,
                    span,
                    "SttError",
                    "no native STT model configured ([models] stt)",
                ),
                Err(error) => interp.model_err_at(ctx, span, &error),
            }
        }
        // Raw text generation through the config-registry seam (§5.43): real GGUF
        // model when configured, else a deterministic mock. `generate` returns the
        // whole completion; `generate_stream` streams it (§5.25) — printing each
        // piece live and returning the list of streamed chunks.
        "generate" => {
            let prompt = args.first().map(Value::text).unwrap_or_default();
            validate_model_prompt(interp, ctx, span, &prompt)?;
            let max = model_max_tokens(interp, ctx, span, args.get(1), 128)?;
            authorize_configured_model(interp, ctx, span, "generate", "generate")?;
            let out = interp.agent_generate_observed(ctx, span, &prompt, max, || {
                deterministic_completion(&prompt)
            })?;
            Ok(Value::str(out))
        }
        // Batched generation (§5.50): one warm local instance + concurrent remote
        // resources, distributed + order-preserving, managed automatically.
        "generate_batch" => {
            let prompts: Vec<String> = match args.first() {
                Some(Value::List(l)) => l.borrow().iter().map(Value::text).collect(),
                Some(v) => vec![v.text()],
                None => Vec::new(),
            };
            for prompt in &prompts {
                validate_model_prompt(interp, ctx, span, prompt)?;
            }
            let max = model_max_tokens(interp, ctx, span, args.get(1), 128)?;
            let outs = interp.generate_batch(ctx, span, &prompts, max)?;
            if let Some(breach) = interp.budget_overrun() {
                return Err(interp.breach_at(ctx, span, &breach));
            }
            Ok(Value::list(outs.into_iter().map(Value::str).collect()))
        }
        "generate_stream" => {
            use std::io::Write;
            let prompt = args.first().map(Value::text).unwrap_or_default();
            validate_model_prompt(interp, ctx, span, &prompt)?;
            let requested = model_max_tokens(interp, ctx, span, args.get(1), 128)?;
            authorize_configured_model(interp, ctx, span, "generate", "generate")?;
            let max = interp
                .preflight_model_call(&prompt, requested)
                .map_err(|breach| interp.breach_at(ctx, span, &breach))?;
            let mut chunks: Vec<Value> = Vec::new();
            let debug = interp.debug_protocol_active();
            let mut streamed = String::new();
            let generated = interp.agent_generate_stream(
                &prompt,
                max,
                || {
                    let text = deterministic_completion(&prompt);
                    if max < requested {
                        crate::budget::truncate_to_tokens(text, max)
                    } else {
                        text
                    }
                },
                |piece| {
                    if debug {
                        streamed.push_str(piece);
                    } else {
                        print!("{piece}");
                        let _ = std::io::stdout().flush();
                    }
                    chunks.push(Value::str(piece.to_string()));
                },
            );
            if let Err(error) = generated {
                return interp.model_err_at(ctx, span, &error);
            }
            if let Some(breach) = interp.budget_overrun() {
                return Err(interp.breach_at(ctx, span, &breach));
            }
            if debug {
                streamed.push('\n');
                interp.dbg_output("stdout", &streamed);
            } else {
                println!();
            }
            Ok(Value::list(chunks))
        }
        // `call(fn, args)` — invoke a callable with a list of positional args
        // (§5.53). The backbone of a decorator's `call(inner, args)` proceed step,
        // and generally useful for dynamic dispatch.
        "call" => {
            let f = args.first().cloned().unwrap_or(Value::None);
            let call_args = match args.get(1) {
                Some(Value::List(l)) => l.borrow().clone(),
                Some(Value::Tuple(t)) => t.to_vec(),
                Some(other) => vec![other.clone()],
                None => Vec::new(),
            };
            interp.call_value(ctx, &f, call_args, Vec::new(), span)
        }
        // The `trace` keyword (§5.48): the LLM-ready self-repair packet for the
        // most recent error (frames + reflected interfaces + docstrings). With an
        // error argument it captures that error's kind/message first.
        "trace" => {
            if let Some(Value::Error(e)) = args.first() {
                interp.last_error = Some(crate::trace::CapturedError {
                    kind: e.kind.clone(),
                    message: e.message.clone(),
                    frames: interp
                        .last_error
                        .as_ref()
                        .map(|c| c.frames.clone())
                        .unwrap_or_default(),
                    evidence: e.evidence.clone(),
                });
            }
            Ok(interp.build_trace())
        }
        // Native VQA (candle moondream) when [models] vqa is set (§5.43).
        "vqa" => {
            let path = model_input_route(interp, ctx, span, args.first(), "image", "vqa")?;
            authorize_configured_model(interp, ctx, span, "vqa", "vqa")?;
            let q = args.get(1).map(Value::text).unwrap_or_default();
            match interp.vqa_seam(path.provider_path(), path.backend_path(), &q) {
                Ok(Some(text)) => Ok(Value::str(text)),
                Ok(None) => interp.err_at(ctx, span, "VqaError", "no native VQA model configured ([models] vqa) — use the SDK python path or set sema.toml"),
                Err(error) => interp.model_err_at(ctx, span, &error),
            }
        }
        // Native OCR (candle TrOCR) when [models] ocr is set (§5.43).
        "ocr" => {
            let path = model_input_route(interp, ctx, span, args.first(), "image", "ocr")?;
            authorize_configured_model(interp, ctx, span, "ocr", "ocr")?;
            match interp.ocr_seam(path.provider_path(), path.backend_path()) {
                Ok(Some(text)) => Ok(Value::str(text)),
                Ok(None) => interp.err_at(ctx, span, "OcrError", "no native OCR model configured ([models] ocr) — use the SDK python path or set sema.toml"),
                Err(error) => interp.model_err_at(ctx, span, &error),
            }
        }
        // Native image captioning (candle BLIP) when [models] vision is set (§5.43).
        "caption" => {
            let path = model_input_route(interp, ctx, span, args.first(), "image", "caption")?;
            authorize_configured_model(interp, ctx, span, "caption", "vision")?;
            match interp.caption_seam(path.provider_path(), path.backend_path()) {
                Ok(Some(text)) => Ok(Value::str(text)),
                Ok(None) => interp.err_at(ctx, span, "VisionError", "no native vision model configured ([models] vision) — use the SDK python path or set sema.toml"),
                Err(error) => interp.model_err_at(ctx, span, &error),
            }
        }
        "mean" => mean_builtin(interp, ctx, &args, &kwargs, span),
        "print" => {
            let parts: Vec<String> = args.iter().map(|v| v.display()).collect();
            let text = parts.join(" ");
            if !interp.dbg_output("stdout", &format!("{text}\n")) {
                println!("{text}");
            }
            interp
                .journal
                .record("print", &[("text", text.chars().take(200).collect())]);
            Ok(Value::None)
        }
        "list" => Ok(Value::list(as_list(args.first()))),
        "bytes" => {
            if args.len() > 1 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "bytes takes at most one argument: bytes or a list of ints in 0..=255",
                );
            }
            match args.first() {
                None => Ok(Value::Bytes(Rc::new(Vec::new()))),
                Some(value) => match crate::byteseq::from_value(value, "bytes()") {
                    Ok(bytes) => Ok(Value::Bytes(bytes)),
                    Err((kind, message)) => interp.err_at(ctx, span, kind, &message),
                },
            }
        }
        "FiniteSet" => {
            if !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "FiniteSet does not accept keyword arguments",
                );
            }
            finite_result(interp, ctx, span, Value::finite_set(args))
        }
        "set" => {
            if args.len() > 1 || !kwargs.is_empty() {
                return interp.err_at(ctx, span, "TypeError", "set expects at most one iterable");
            }
            let values = match args.first() {
                None => Vec::new(),
                Some(Value::List(values)) => values.borrow().clone(),
                Some(Value::Tuple(values)) => values.to_vec(),
                Some(Value::FiniteSet(values)) => values.values().cloned().collect(),
                Some(value) => {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!(
                            "set expects an explicit iterable, got {}",
                            value.type_name()
                        ),
                    )
                }
            };
            finite_result(interp, ctx, span, Value::finite_set(values))
        }
        "subset"
        | "proper_subset"
        | "superset"
        | "union"
        | "intersection"
        | "set_difference"
        | "symmetric_difference"
        | "cartesian_product" => finite_binary_builtin(interp, ctx, name, &args, &kwargs, span),
        "power_set" => finite_unary_builtin(interp, ctx, name, &args, &kwargs, span),
        "indexed_union" | "indexed_intersection" => {
            indexed_set_builtin(interp, ctx, name, &args, &kwargs, span)
        }
        "indicator" => indicator_builtin(interp, ctx, &args, &kwargs, span),
        "logical_not" | "logical_and" | "logical_or" | "logical_xor" | "implies" | "iff" => {
            truth_builtin(interp, ctx, name, &args, &kwargs, span)
        }
        "forall" | "exists" | "exists_unique" => {
            quantifier_builtin(interp, ctx, name, &args, &kwargs, span)
        }
        "dict" => {
            if args.len() > 1 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "dict() expects at most one positional argument and no keyword arguments",
                );
            }
            // dict([(k, v), ...]) or dict() -> empty.
            let mut map = DictVal::new();
            for pair in as_list(args.first()) {
                let Value::Tuple(kv) = &pair else {
                    return interp.err_at(ctx, span, "TypeError", "dict entries must be pairs");
                };
                if kv.len() != 2 {
                    return interp.err_at(ctx, span, "TypeError", "dict entries must be pairs");
                }
                if let Err(error) = map.try_insert(kv[0].clone(), kv[1].clone()) {
                    return interp.dict_key_error(ctx, span, error);
                }
            }
            Ok(Value::Dict(Rc::new(std::cell::RefCell::new(map))))
        }
        constructor @ ("machine_int" | "to_machine_int") => {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{constructor} expects exactly one positional value"),
                );
            }
            let integer = match cast_exact_integer(args.first()) {
                Ok(value) => value,
                Err(error) => return interp.err_at(ctx, span, "ValueError", &error),
            };
            match integer.to_i64() {
                Some(value) => Ok(Value::Int(value)),
                None => interp.err_at(
                    ctx,
                    span,
                    "OverflowError",
                    "integer is outside the machine_int i64 domain",
                ),
            }
        }
        constructor @ ("ZZ" | "BigInt" | "to_ZZ") => {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{constructor} expects exactly one positional value"),
                );
            }
            match cast_exact_integer(args.first())
                .and_then(|value| Value::integer(value).map_err(|error| error.to_string()))
            {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, "ValueError", &error),
            }
        }
        "int" | "Int" => match cast_integer(args.first())
            .and_then(|value| Value::integer(value).map_err(|error| error.to_string()))
        {
            Ok(value) => Ok(value),
            Err(error) => interp.err_at(ctx, span, "ValueError", &error),
        },
        name if RATIONAL_CONSTRUCTOR_NAMES.contains(&name) => {
            if !kwargs.is_empty() || !matches!(args.len(), 1 | 2) {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "{name} expects one numeric value or two positional integer arguments"
                    ),
                );
            }
            if args.len() == 1 {
                let rational = match &args[0] {
                    Value::Int(value) => BigRational::from_integer(BigInt::from(*value)),
                    Value::BigInt(value) => BigRational::from_integer((**value).clone()),
                    Value::Rational(value) => (**value).clone(),
                    Value::Float(value) | Value::Sim(value) if value.is_finite() => {
                        BigRational::from_float(*value)
                            .expect("finite IEEE-754 values have an exact binary rational")
                    }
                    Value::Float(_) | Value::Sim(_) => {
                        return interp.err_at(
                            ctx,
                            span,
                            "DomainError",
                            "cannot convert a non-finite value to rational",
                        )
                    }
                    value => {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            &format!("cannot convert {} to rational", value.type_name()),
                        )
                    }
                };
                return match Value::rational_value(rational) {
                    Ok(value) => Ok(value),
                    Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
                };
            }
            let Some(numerator) = args[0].as_bigint() else {
                return interp.err_at(ctx, span, "TypeError", "rational numerator must be int");
            };
            let Some(denominator) = args[1].as_bigint() else {
                return interp.err_at(ctx, span, "TypeError", "rational denominator must be int");
            };
            match Value::rational(numerator, denominator) {
                Ok(value) => Ok(value),
                Err(RationalError::DivisionByZero) => interp.err_at(
                    ctx,
                    span,
                    "DivisionByZero",
                    "rational denominator cannot be zero",
                ),
                Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
            }
        }
        // Reduced-precision float widths (§3.1): round through the real format so
        // the width is observable (f16(0.1) != 0.1, f8 saturates at ±448).
        "Real" | "to_real" => {
            if !kwargs.is_empty() || args.len() != 1 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{name} expects exactly one positional value"),
                );
            }
            call_float_cast(interp, ctx, "f64", args.first(), span)
        }
        "f64" | "float" | "f32" | "f16" | "bf16" | "f8" => {
            call_float_cast(interp, ctx, name, args.first(), span)
        }
        // Sized integer widths (§3.1): two's-complement wrap, like `as iN`/`as uN`
        // (i8(200) == -56, u8(300) == 44).
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" => {
            let (signed, bits) = match name {
                "i8" => (true, 8),
                "i16" => (true, 16),
                "i32" => (true, 32),
                "i64" => (true, 64),
                "u8" => (false, 8),
                "u16" => (false, 16),
                "u32" => (false, 32),
                _ => (false, 64),
            };
            match cast_integer(args.first()) {
                Ok(value) => Ok(narrow_integer(value, bits, signed)),
                Err(error) => interp.err_at(ctx, span, "ValueError", &error),
            }
        }
        "str" => Ok(Value::str(
            args.first().map(Value::text).unwrap_or_default(),
        )),
        "bool" => Ok(Value::Bool(match args.first() {
            Some(value) => interp.checked_truth(ctx, span, value)?,
            None => false,
        })),
        "Some" => Ok(Value::some(args.into_iter().next().unwrap_or(Value::None))),
        "Ok" => Ok(Value::ok(args.into_iter().next().unwrap_or(Value::None))),
        "Err" => Ok(Value::err(args.into_iter().next().unwrap_or(Value::None))),
        // Native typed program arguments are populated only from tokens after
        // the runner's `--` boundary.
        "option" => {
            let option = args.first().map(Value::text).unwrap_or_default();
            if !option.starts_with("--") || option.len() == 2 {
                return interp.err_at(ctx, span, "ArgParseError", "option name must start with --");
            }
            let default = kwargs
                .into_iter()
                .find(|(key, _)| key == "default")
                .map(|(_, value)| value)
                .unwrap_or(Value::None);
            match cli_option(&interp.program_args, &option, default) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, "ArgParseError", &error),
            }
        }
        "flag" => {
            let option = args.first().map(Value::text).unwrap_or_default();
            if !option.starts_with("--") || option.len() == 2 {
                return interp.err_at(ctx, span, "ArgParseError", "flag name must start with --");
            }
            match cli_flag(&interp.program_args, &option) {
                Ok(value) => Ok(Value::Bool(value)),
                Err(error) => interp.err_at(ctx, span, "ArgParseError", &error),
            }
        }
        "json_read" => call_namespaced(interp, ctx, "json", "read", args, kwargs, span),
        "json_decode" => call_namespaced(interp, ctx, "json", "decode", args, kwargs, span),
        "json_encode" => call_namespaced(interp, ctx, "json", "encode", args, kwargs, span),
        "toml_read" => call_namespaced(interp, ctx, "toml", "read", args, kwargs, span),
        "toml_decode" => call_namespaced(interp, ctx, "toml", "decode", args, kwargs, span),
        "sha256_value" => call_namespaced(interp, ctx, "crypto", "sha256", args, kwargs, span),
        "sha256_json_value" => {
            call_namespaced(interp, ctx, "crypto", "sha256_json", args, kwargs, span)
        }
        "sha256_file" => {
            call_namespaced(interp, ctx, "crypto", "file_sha256", args, kwargs, span)
        }
        "base64_decode_bytes" => {
            call_namespaced(interp, ctx, "binary", "decode_bytes", args, kwargs, span)
        }
        "base64_decode_u16_le" => {
            call_namespaced(interp, ctx, "binary", "decode_u16_le", args, kwargs, span)
        }
        "base64_decode_f32_le" => {
            call_namespaced(interp, ctx, "binary", "decode_f32_le", args, kwargs, span)
        }
        "file_sha256" => {
            interp.check_effect_op(ctx, span, "fs.read")?;
            let p = args.first().map(Value::text).unwrap_or_default();
            let path = match interp.project_path(&p) {
                Ok(path) => path,
                Err(error) => return interp.err_at(ctx, span, "Denied", &error),
            };
            interp.check_project_path_scope(ctx, span, "fs.read", &path)?;
            let input = match crate::config::open_confined_project_input(&interp.root, &p, "hash") {
                Ok(input) => input,
                Err(error) => return interp.err_at(ctx, span, "Denied", &error),
            };
            match input.sha256_hex() {
                Ok(digest) => Ok(Value::str(digest)),
                Err(error) => interp.err_at(ctx, span, "FileHashError", &error),
            }
        }
        // Word tokenization (lowercased maximal [a-z0-9_-] runs) as a list —
        // matches Python `re.findall(r"[a-z0-9_-]+", text.lower())` for parity.
        "words" => {
            let s = args.first().map(Value::text).unwrap_or_default();
            Ok(Value::list(
                util::tokens(&s).into_iter().map(Value::str).collect(),
            ))
        }
        "hash_text" => Ok(Value::str(util::hash_hex6(
            &args.first().map(Value::text).unwrap_or_default(),
        ))),
        // Non-negative FNV-1a of the string as an int, so `hash_int(tok) % dim`
        // is a stable bucket across languages (§5.32 feature-hash embeddings).
        "hash_int" => {
            let s = args.first().map(Value::text).unwrap_or_default();
            Ok(Value::Int(
                (util::fnv1a(s.as_bytes()) & (i64::MAX as u64)) as i64,
            ))
        }
        "slug" => {
            let s = args.first().map(Value::text).unwrap_or_default();
            Ok(Value::str(util::tokens(&s).join("-")))
        }
        // Verification / monitor DSL markers: inert typed values.
        "statistical" | "best_effort" | "proved" | "checked" => Ok(Value::str(name.to_string())),
        "conformal_martingale" => Ok(Value::str("conformal_martingale")),
        // Journaled action verbs.
        "alert" | "quarantine" | "publish" | "replay" | "degrade" | "sample" | "ring" => {
            let detail = args.first().map(Value::text).unwrap_or_default();
            interp
                .journal
                .record(name, &[("detail", detail.chars().take(160).collect())]);
            let _ = kwargs;
            Ok(Value::None)
        }
        _ => interp.err_at(ctx, span, "NameError", &format!("unknown builtin '{name}'")),
    }
    })();
    let failure = match &result {
        Err(Flow::Error(error)) => Some(format!("{}: {}", error.kind(), error.message())),
        Err(_) => Some("non-local control flow escaped a builtin operation".to_string()),
        Ok(_) => None,
    };
    interp.finish_operation_observation(observation, failure.as_deref())?;
    result
}

pub(crate) fn call_namespaced(
    interp: &mut Interp,
    ctx: &Ctx,
    ns: &str,
    op: &str,
    args: Vec<Value>,
    kwargs: Vec<(String, Value)>,
    span: Span,
) -> ExecResult<Value> {
    let Some(signature) = crate::native_registry::namespace_member(ns, op) else {
        let message = if ns == "math" {
            format!("unknown math.{op}")
        } else {
            format!("unknown operation '{ns}.{op}' — not a recognized {ns} operation")
        };
        return interp.err_at(ctx, span, "NameError", &message);
    };
    if let Err(message) =
        signature.validate_arguments(args.len(), kwargs.iter().map(|(name, _)| name.as_str()))
    {
        return interp.err_at(ctx, span, "TypeError", &message);
    }
    // SQL and subprocess boundaries classify concrete resources themselves;
    // checking only the API verb here would discard scoped authority.
    let precise_resource_gate = ns == "db" || ns == "proc" || ns == "code" && op == "exec";
    // The one authority on what a call demands (`crate::effect_demand`). An
    // `Unknown` answer gates nothing here — `lean`/`smt`/`cas`/`skills`/`python`
    // bind their concrete resource downstream and run their own scoped gate.
    let demand =
        crate::effect_demand::required_effects(&crate::effect_demand::Callee::Namespaced {
            ns,
            op,
        });
    let demanded = demand.enforceable().first();
    if !precise_resource_gate {
        if let Some(effect) = demanded {
            if ns == "observe" && op == "record" {
                interp.check_effect_op_deferred(ctx, span, effect.path())?;
            } else {
                interp.check_effect_op(ctx, span, effect.path())?;
            }
        }
    }
    let operation_kind = crate::observation::namespaced_node_kind(ns, demanded.is_some());
    let observation = if interp.journal.observations_enabled() && !interp.circuit_stack.is_empty() {
        match operation_kind {
            Some(node_kind) => interp.begin_operation_observation(
                &ctx.module,
                span,
                node_kind,
                &format!("{ns}.{op}"),
                &args,
                &kwargs,
            )?,
            None => None,
        }
    } else {
        None
    };
    let result = (|| {
        match (ns, op) {
            ("Agent", "build") => interp.agent_build(ctx, args, kwargs, span),
            ("Truth", "unknown") => {
                if !kwargs.is_empty() || args.len() > 1 {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "Truth.unknown expects zero or one reason string",
                    );
                }
                let reason = match args.first() {
                    None => Rc::<str>::from("explicit unknown"),
                    Some(Value::Str(reason)) => Rc::from(reason.as_str()),
                    Some(value) => {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            &format!(
                                "Truth.unknown reason must be str, got {}",
                                value.type_name()
                            ),
                        )
                    }
                };
                match crate::finite::TruthValue::unknown(reason) {
                    Ok(value) => Ok(Value::Truth(value)),
                    Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
                }
            }
            ("Truth", "not" | "and" | "or" | "xor" | "implies" | "iff") => {
                truth_builtin(interp, ctx, &format!("logical_{op}"), &args, &kwargs, span)
            }
            ("log", level) => {
                let msg = args.first().map(|v| v.display()).unwrap_or_default();
                let mut fields = String::new();
                for (k, v) in &kwargs {
                    fields.push_str(&format!(" {k}={}", v.repr()));
                }
                let text = format!("[{level}] {msg}{fields}");
                if !interp.dbg_output("stdout", &format!("{text}\n")) {
                    println!("{text}");
                }
                interp.journal.record(
                    "log",
                    &[
                        ("level", level.to_string()),
                        ("msg", msg),
                        ("fields", fields),
                    ],
                );
                Ok(Value::None)
            }
            // Real path algebra, filesystem, environment, memory, process, network,
            // code, and terminal I/O (§3.6) — see native_ops.rs.
            ("path", op) => interp.path_op(ctx, op, args, span),
            ("fs", op) => interp.fs_op(ctx, op, args, span),
            ("env", op) => interp.env_op(ctx, op, args, span),
            ("memory", op) => interp.memory_op(ctx, op, args, span),
            ("lean", op) => interp.lean_op(ctx, op, args, kwargs, span),
            ("smt", op) => interp.smt_op(ctx, op, args, kwargs, span),
            ("cas", op) => interp.cas_op(ctx, op, args, kwargs, span),
            ("latex", op) => interp.latex_op(ctx, op, args, kwargs, span),
            // Native physics engines (docs/PHYSICS.md, D160).
            ("physics", op) => interp.physics_op(ctx, op, args, kwargs, span),
            ("proc", op) => interp.proc_op(ctx, op, args, span),
            ("code", op) => interp.code_op(ctx, op, args, span),
            ("ui", op) => interp.ui_op(ctx, op, args, span),
            // net_op enforces the per-endpoint policy (§5.8) on the resolved URL.
            ("net", op) => interp.net_op(ctx, op, args, span),
            ("sql", "read_only") => {
                let q = args.first().map(Value::text).unwrap_or_default();
                let head = q.trim_start().to_lowercase();
                Ok(Value::Bool(
                    head.starts_with("select") || head.starts_with("with"),
                ))
            }
            ("sql", "has_parameter") => {
                let q = args.first().map(Value::text).unwrap_or_default();
                let param = args.get(1).map(Value::text).unwrap_or_default();
                Ok(Value::Bool(q.contains(&format!("{{{param}}}"))))
            }
            ("db", op) => interp.db_op(ctx, op, args, span),
            // Session-type protocol runtime (§5.12): open/step/state/can.
            ("protocol", op) => interp.protocol_op(ctx, op, args, span),
            ("semantic", op) => {
                // The neurosymbolic verb surface (§5.30). Each verb
                // lowers to the semantic pipeline; the query/instruction comes from
                // the second positional arg or a well-known kwarg.
                let subject = args.first().cloned().unwrap_or(Value::None);
                let kw = |name: &str| {
                    kwargs
                        .iter()
                        .find(|(k, _)| k == name)
                        .map(|(_, v)| v.clone())
                };
                if matches!(op, "cluster" | "dedup") {
                    if args
                        .get(1)
                        .or_else(|| {
                            kwargs
                                .iter()
                                .find(|(name, _)| name == "threshold")
                                .map(|(_, value)| value)
                        })
                        .is_some_and(|value| value.as_f64().is_none())
                    {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            "semantic similarity threshold must be numeric",
                        );
                    }
                }
                let instruction = || {
                    kw("by")
                        .or_else(|| kw("criteria"))
                        .or_else(|| kw("instruction"))
                        .or_else(|| kw("pattern"))
                        .or_else(|| kw("question"))
                };
                let query = match op {
                    "choose" | "classify" => instruction(),
                    "filter" | "rank" | "map" | "extract" | "summarize" | "query" | "select" => {
                        args.get(1).cloned().or_else(instruction)
                    }
                    _ => None,
                }
                .unwrap_or_else(|| Value::str(""));
                let (canon, extra): (&str, Vec<Value>) = match op {
                    "filter" => ("filter", Vec::new()),
                    "rank" => ("rank", Vec::new()),
                    "map" => ("map", Vec::new()),
                    "extract" => ("extract", Vec::new()),
                    "summarize" => ("summarize", Vec::new()),
                    "unique" => ("unique", Vec::new()),
                    // Similarity clustering / near-duplicate removal (design ⑧). The
                    // threshold comes from `threshold=`, the 2nd positional arg, or the
                    // `[semantic] cluster_threshold` config default — never hardcoded.
                    "cluster" | "dedup" => {
                        let default = interp
                            .config
                            .values
                            .get("semantic.cluster_threshold")
                            .and_then(|v| v.parse::<f64>().ok())
                            .unwrap_or(0.9);
                        (
                            op,
                            vec![kw("threshold")
                                .or_else(|| args.get(1).cloned())
                                .unwrap_or(Value::Float(default))],
                        )
                    }
                    "correct" => ("correct", Vec::new()),
                    "query" => ("query", Vec::new()),
                    "translate" => (
                        "translate",
                        vec![kw("to")
                            .or_else(|| args.get(1).cloned())
                            .unwrap_or(Value::str("en"))],
                    ),
                    "choose" | "classify" => (
                        "classify",
                        vec![kw("options")
                            .or_else(|| args.get(1).cloned())
                            .unwrap_or(Value::list(Vec::new()))],
                    ),
                    "combine" => ("combine", vec![args.get(1).cloned().unwrap_or(Value::None)]),
                    "similar" => ("similar", vec![args.get(1).cloned().unwrap_or(Value::None)]),
                    "select" => ("select", Vec::new()),
                    other => {
                        return interp.err_at(
                            ctx,
                            span,
                            "NameError",
                            &format!("unknown semantic op 'semantic.{other}'"),
                        )
                    }
                };
                interp.semantic_op(ctx, canon, subject, query, extra, span)
            }
            ("math", "kernel") => interp.math_kernel(ctx, &args, kwargs.len(), span),
            ("math", "kernel_batch_f32") => {
                interp.math_kernel_batch_f32(ctx, &args, kwargs.len(), span)
            }
            // Rust std math, elementwise over scalars and tensors (§5.32).
            ("math", func) => {
                let scientific = math_fn(func).is_some()
                    || math_binary_fn(func).is_some()
                    || is_integer_math_fn(func)
                    || is_integer_round_fn(func);
                if scientific && !kwargs.is_empty() {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!("math.{func} does not accept keyword arguments"),
                    );
                }
                if math_rejects_quantity(func, args.len()) {
                    if let Some(quantity) = args.iter().find(|value| is_quantity(value)) {
                        let error = crate::domains::quantity_math_error(func, quantity);
                        return interp.err_at(ctx, span, error.kind, &error.message);
                    }
                }
                if is_integer_math_fn(func) {
                    return call_integer_math(interp, ctx, func, &args, span);
                }
                if is_integer_round_fn(func) {
                    return call_integer_round(interp, ctx, func, &args, kwargs.len(), span);
                }
                if func == "log" && args.len() != 1 {
                    if args.len() == 2 {
                        return call_binary_math(interp, ctx, func, &args, span);
                    }
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!("math.log expects one or two arguments, got {}", args.len()),
                    );
                }
                if func != "log" && math_binary_fn(func).is_some() {
                    return call_binary_math(interp, ctx, func, &args, span);
                }
                if let Some(f) = math_fn(func) {
                    if args.len() != 1 {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            &format!(
                                "math.{func} expects exactly one argument, got {}",
                                args.len()
                            ),
                        );
                    }
                    let v = args.first().cloned().unwrap_or(Value::None);
                    if let Value::Domain(value) = &v {
                        return match crate::domains::math_unary(func, value) {
                            Ok(value) => Ok(value),
                            Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
                        };
                    }
                    // Scalar domain check: a finite input yielding NaN/±inf is a
                    // domain error (sqrt of a negative, log of a non-positive, asin
                    // out of range, exp overflow). Surface it rather than propagate
                    // NaN silently (§5.40) — matching Python's math domain errors.
                    if v.is_numeric_scalar() {
                        if let Some(x) = v.as_f64() {
                            let y = f(x);
                            if (x.is_finite() && !y.is_finite()) || (!x.is_nan() && y.is_nan()) {
                                return interp.err_at(
                                    ctx,
                                    span,
                                    "DomainError",
                                    &format!("math domain error: math.{func}({x})"),
                                );
                            }
                            return Ok(Value::Float(y));
                        }
                        return interp.err_at(
                            ctx,
                            span,
                            "OverflowError",
                            &format!("math.{func} operand is outside the finite f64 range"),
                        );
                    }
                    if matches!(v, Value::Tensor(_) | Value::Embedding(_)) {
                        let tensor = match crate::tensor::coerce_tensor(&v) {
                            Ok(tensor) => tensor,
                            Err(error) => return interp.tensor_build_error(ctx, span, error),
                        };
                        if let Some(data) = tensor.complexes() {
                            let mut output = Vec::with_capacity(data.len());
                            for (index, input) in data.iter().copied().enumerate() {
                                let result = match func {
                                    "sqrt" => input.sqrt(),
                                    "exp" => input.exp(),
                                    "log" | "ln" => input.log(),
                                    "sin" => input.sin(),
                                    "cos" => input.cos(),
                                    "tan" => input.tan(),
                                    _ => {
                                        return interp.err_at(
                                            ctx,
                                            span,
                                            "DomainError",
                                            &format!(
                                                "math.{func} is not defined for complex tensors"
                                            ),
                                        )
                                    }
                                };
                                match result {
                                    Ok(value) => output.push(value),
                                    Err(error) => {
                                        let (kind, message) =
                                            crate::tensor::complex_error_parts(error);
                                        return interp.err_at(
                                            ctx,
                                            span,
                                            kind,
                                            &format!(
                                            "math.{func} complex tensor element {index}: {message}"
                                        ),
                                        );
                                    }
                                }
                            }
                            return Ok(crate::tensor::complex_tensor(tensor.shape.clone(), output));
                        }
                        let Some(data) = tensor.f64s() else {
                            return interp.err_at(
                                ctx,
                                span,
                                "DTypeError",
                                &format!("math.{func} requires an f64 tensor"),
                            );
                        };
                        let mut output = Vec::with_capacity(data.len());
                        for (index, input) in data.iter().copied().enumerate() {
                            let result = f(input);
                            if (input.is_finite() && !result.is_finite())
                                || (!input.is_nan() && result.is_nan())
                            {
                                return interp.err_at(
                                ctx,
                                span,
                                "DomainError",
                                &format!(
                                    "math domain error: math.{func} tensor element {index} ({input})"
                                ),
                            );
                            }
                            output.push(result);
                        }
                        return Ok(crate::tensor::tensor(tensor.shape.clone(), output));
                    }
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!("math.{func} expects a number or tensor"),
                    );
                }
                if MATH_TENSOR_FORWARD_NAMES.contains(&func) {
                    return call_builtin(interp, ctx, func, args, kwargs, span);
                }
                // `math.pi()` never reaches here: constants resolve to their value
                // at attribute time (calls.rs), so the call fails as "not callable".
                interp.err_at(ctx, span, "NameError", &format!("unknown math.{func}"))
            }
            // Native long-stream processing with compaction (§5.37).
            ("stream", op) => interp.stream_op(ctx, op, args, kwargs, span),
            // Native skills + MCP (§5.39).
            ("skills", op) => interp.skills_op(ctx, op, args, kwargs, span),
            ("mcp", op) => interp.mcp_op(ctx, op, args, span),
            // Native tool calling (§5.41).
            ("tools", op) => interp.tools_op(ctx, op, args, kwargs, span),
            // Sema -> Python bridge (§5.44): reuse Python libraries.
            ("python", op) => interp.python_op(ctx, op, args, kwargs, span),
            // Project config + smart defaults (§5.38): `config.get("section.key")`,
            // `config.model("embed")` (which model backs a capability).
            ("config", "get") => {
                let key = args.first().map(Value::text).unwrap_or_default();
                Ok(interp
                    .config
                    .values
                    .get(&key)
                    .map(|v| Value::str(v.clone()))
                    .unwrap_or(Value::None))
            }
            ("config", "model") => {
                let cap = args.first().map(Value::text).unwrap_or_default();
                Ok(interp
                    .config
                    .models
                    .get(&cap)
                    .map(|v| Value::str(v.clone()))
                    .unwrap_or(Value::None))
            }
            ("config", "temperature") => Ok(Value::Float(interp.config.temperature)),
            // HTTP server (§5.34): `http.serve(port, handler)`. Each request builds a
            // dict {method, path, query, body, headers}; `headers` keys are lowercased.
            // The handler returns EITHER a string (→ 200, application/json) OR a dict
            // {status?, content_type?, headers?, body?} for full control of the status
            // line, content type, and extra response headers (auth 401s, CORS, base64
            // JSON payloads such as a rendered PDF returned in a field, …).
            ("http", "serve") => {
                let port = args.first().and_then(|v| v.as_f64()).unwrap_or(8080.0) as u16;
                let handler = args.get(1).cloned().unwrap_or(Value::None);
                // Optional 3rd arg = bind host (default 127.0.0.1, safe for local dev;
                // pass "0.0.0.0" to serve inside a container). A plain argument, so the
                // CALLER owns any config/env read that chose it — this native op reads
                // no env, keeping effect governance honest.
                let host = args
                    .get(2)
                    .map(Value::text)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "127.0.0.1".to_string());
                let listener = match std::net::TcpListener::bind((host.as_str(), port)) {
                    Ok(l) => l,
                    Err(e) => {
                        return interp.err_at(
                            ctx,
                            span,
                            "IoError",
                            &format!("bind {host}:{port}: {e}"),
                        )
                    }
                };
                // `bind` has already put the socket in the listening state, so a
                // client that connects once it sees this line is queued, never
                // refused. Report the bound address (port 0 picks a free port),
                // after flushing the program's own output so lines stay ordered.
                let bound = listener
                    .local_addr()
                    .map_or_else(|_| format!("{host}:{port}"), |a| a.to_string());
                use std::io::Write as _;
                let _ = std::io::stdout().flush();
                eprintln!("[sema] http.serve listening on http://{bound}");
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    if stream
                        .set_write_timeout(Some(HTTP_REQUEST_TIMEOUT))
                        .is_err()
                    {
                        continue;
                    }
                    let (method, path, query, headers, body) = match read_request(&mut stream) {
                        Ok(request) => request,
                        Err(_) => {
                            let response = trusted_http_error(400, "{\"error\":\"bad request\"}");
                            let _ = stream.write_all(&response);
                            continue;
                        }
                    };
                    let mut map: std::collections::BTreeMap<String, Value> =
                        std::collections::BTreeMap::new();
                    map.insert("method".into(), Value::str(method));
                    map.insert("path".into(), Value::str(path));
                    map.insert("query".into(), Value::str(query));
                    map.insert("body".into(), Value::str(body));
                    map.insert("headers".into(), Value::dict(headers));
                    let req = Value::dict(map);
                    let (status, content_type, extra_headers, resp_body) = match interp.call_value(
                        ctx,
                        &handler,
                        vec![req],
                        Vec::new(),
                        span,
                    ) {
                        Ok(Value::Dict(d)) => {
                            let d = d.borrow();
                            // A `status` that is not a number is a handler
                            // bug. Defaulting it to 200 shipped an error body
                            // under a success code, so a monitored service
                            // looked healthy while every response was wrong.
                            let status = match d.get("status") {
                                None => 200,
                                Some(v) => match v.as_f64() {
                                    // Integral and in range, or it is a bug:
                                    // 200.9 truncating to 200 would let a
                                    // computed status quietly land on success.
                                    Some(x) if (100.0..=599.0).contains(&x) && x.fract() == 0.0 => {
                                        x as u16
                                    }
                                    _ => {
                                        eprintln!(
                                                "[sema] http handler returned a non-status `status`: {}",
                                                v.text()
                                            );
                                        500
                                    }
                                },
                            };
                            // A `bytes` body (a physics frame, an image)
                            // ships as-is and defaults to octet-stream.
                            let bytes_body = match d.get("body") {
                                Some(Value::Bytes(b)) => Some(Rc::clone(b)),
                                _ => None,
                            };
                            let content_type = d
                                .get("content_type")
                                .map(Value::text)
                                .filter(|t| !t.is_empty() || bytes_body.is_none())
                                .unwrap_or_else(|| {
                                    if bytes_body.is_some() {
                                        "application/octet-stream".to_string()
                                    } else {
                                        "application/json".to_string()
                                    }
                                });
                            // A handler returns text or `bytes` in `body`, or
                            // bytes as base64 in `body_b64` (the older form)
                            // for a PDF or an image, which cannot survive a
                            // UTF-8 string.
                            let mut status = status;
                            let rb = match d.get("body_b64").map(Value::text) {
                                Some(b64) if !b64.is_empty() => {
                                    match base64::engine::general_purpose::STANDARD
                                        .decode(b64.trim())
                                    {
                                        Ok(bytes) => bytes,
                                        Err(_) => {
                                            // An undecodable body used to ship
                                            // as a zero-byte 200 under the
                                            // handler's content type: a client
                                            // downloading a PDF got an empty
                                            // file and a success code.
                                            eprintln!(
                                                "[sema] handler returned an invalid base64 body"
                                            );
                                            status = 500;
                                            b"{\"error\":\"invalid response body\"}".to_vec()
                                        }
                                    }
                                }
                                _ => match &bytes_body {
                                    Some(b) => b.to_vec(),
                                    None => d
                                        .get("body")
                                        .map(Value::text)
                                        .unwrap_or_default()
                                        .into_bytes(),
                                },
                            };
                            let mut hs: Vec<(String, String)> = Vec::new();
                            if let Some(Value::Dict(h)) = d.get("headers") {
                                let header_map = h.borrow();
                                let headers =
                                    match header_map.string_entries() {
                                        Ok(headers) => headers,
                                        Err(_) => return interp.err_at(
                                            ctx,
                                            span,
                                            "TypeError",
                                            "HTTP response headers require string dictionary keys",
                                        ),
                                    };
                                for (k, v) in headers {
                                    hs.push((k.to_string(), v.text()));
                                }
                            }
                            (status, content_type, hs, rb)
                        }
                        // A bare `bytes` value is a 200 binary response.
                        Ok(Value::Bytes(b)) => (
                            200u16,
                            "application/octet-stream".to_string(),
                            Vec::new(),
                            b.to_vec(),
                        ),
                        // A handler must return a response dict. Anything
                        // else was stringified and shipped as a 200, so a
                        // handler that fell off the end returned "None" with
                        // a success code and a JSON content type.
                        Ok(v) => {
                            eprintln!(
                                "[sema] http handler returned {} instead of a response dict",
                                v.type_name()
                            );
                            (
                                500u16,
                                "application/json".to_string(),
                                Vec::new(),
                                b"{\"error\":\"handler returned a non-response value\"}".to_vec(),
                            )
                        }
                        // A handler that raises used to produce a bare 500
                        // with nothing written anywhere, which makes a live
                        // service undebuggable. Name it on the way out.
                        Err(err) => {
                            eprintln!("[sema] http handler failed: {err:?}");
                            (
                                500u16,
                                "application/json".to_string(),
                                Vec::new(),
                                b"{\"error\":\"handler failed\"}".to_vec(),
                            )
                        }
                    };
                    let resp = match build_http_response(
                        status,
                        &content_type,
                        &extra_headers,
                        &resp_body,
                    ) {
                        Ok(response) => response,
                        Err(error) => {
                            eprintln!("[sema] rejected unsafe HTTP response: {error}");
                            trusted_http_error(500, "{\"error\":\"invalid handler response\"}")
                        }
                    };
                    let _ = stream.write_all(&resp);
                }
                Ok(Value::None)
            }
            // IO stdlib binding (§5.32): a thin, honest surface over Rust std::fs /
            // std::io. Paths resolve relative to the project root.
            ("io", op) => {
                let path = args.first().map(Value::text).unwrap_or_default();
                let full = match interp.project_path(&path) {
                    Ok(path) => path,
                    Err(e) => return interp.err_at(ctx, span, "Denied", &e),
                };
                match op {
                    "read_file" | "read" | "lines" | "exists" => {
                        interp.check_project_path_scope(ctx, span, "fs.read", &full)?;
                    }
                    "write_file" | "write" => {
                        interp.check_project_path_scope(ctx, span, "fs.write", &full)?;
                    }
                    _ => {}
                }
                match op {
                    "read_file" | "read" => match std::fs::read_to_string(&full) {
                        Ok(s) => Ok(Value::str(s)),
                        Err(e) => Ok(Value::err(Value::error(
                            "IoError",
                            format!("read {path}: {e}"),
                        ))),
                    },
                    "write_file" | "write" => {
                        if let Some(reason) = interp.protected_write_reason(&full) {
                            return interp.err_at(ctx, span, "Denied", &reason);
                        }
                        let content = args.get(1).map(Value::text).unwrap_or_default();
                        if let Some(p) = full.parent() {
                            let _ = std::fs::create_dir_all(p);
                        }
                        match std::fs::write(&full, content) {
                            Ok(()) => Ok(Value::ok(Value::None)),
                            Err(e) => Ok(Value::err(Value::error(
                                "IoError",
                                format!("write {path}: {e}"),
                            ))),
                        }
                    }
                    // A missing or unreadable file is an error, not an empty
                    // file. Returning [] made "no such path" and "zero lines"
                    // indistinguishable, so a loop over a typo'd path did
                    // nothing and reported success. `read_file` on this same
                    // namespace has always raised.
                    "lines" => match std::fs::read_to_string(&full) {
                        Ok(s) => Ok(Value::list(s.lines().map(Value::str).collect())),
                        Err(e) => interp.err_at(
                            ctx,
                            span,
                            "IOError",
                            &format!("io.lines cannot read '{}': {e}", full.display()),
                        ),
                    },
                    "exists" => Ok(Value::Bool(full.exists())),
                    "print" => {
                        let text = args
                            .iter()
                            .map(|v| v.display())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if !interp.dbg_output("stdout", &text) {
                            print!("{text}");
                        }
                        Ok(Value::None)
                    }
                    "println" | "print_line" => {
                        let text = args
                            .iter()
                            .map(|v| v.display())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if !interp.dbg_output("stdout", &format!("{text}\n")) {
                            println!("{text}");
                        }
                        Ok(Value::None)
                    }
                    "eprint" | "error" => {
                        let text = args
                            .iter()
                            .map(|v| v.display())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if !interp.dbg_output("stderr", &format!("{text}\n")) {
                            eprintln!("{text}");
                        }
                        Ok(Value::None)
                    }
                    _ => interp.err_at(ctx, span, "NameError", &format!("unknown io.{op}")),
                }
            }
            // `clock.now` is the deterministic epoch (hermetic runs + VM parity);
            // `clock.wall_*`/`clock.mono_ms` read the real wall clock (§3.6);
            // `clock.sleep(duration)` blocks on it.
            ("clock", op) => interp.clock_op(ctx, op, &args, span),
            ("csv", "read_rows") => {
                let rel = args.first().map(Value::text).unwrap_or_default();
                let path = match interp.project_path(&rel) {
                    Ok(path) => path,
                    Err(error) => return interp.err_at(ctx, span, "Denied", &error),
                };
                interp.check_project_path_scope(ctx, span, "fs.read", &path)?;
                read_csv(interp, ctx, span, &path)
            }
            ("json", "parse") | ("json", "read") | ("json", "items") => {
                let p = args.first().map(Value::text).unwrap_or_default();
                let path = match interp.project_path(&p) {
                    Ok(path) => path,
                    Err(e) => return interp.err_at(ctx, span, "Denied", &e),
                };
                interp.check_project_path_scope(ctx, span, "fs.read", &path)?;
                let input =
                    match crate::config::open_confined_project_input(&interp.root, &p, "file") {
                        Ok(input) => input,
                        Err(error) => return interp.err_at(ctx, span, "IoError", &error),
                    };
                match input.read_to_string() {
                    Ok(text) => match json::parse(&text) {
                        Ok(value) => Ok(value),
                        Err(error) => interp.err_at(
                            ctx,
                            span,
                            "JsonError",
                            &format!("json {}: {error}", path.display()),
                        ),
                    },
                    Err(error) => interp.err_at(ctx, span, "IoError", &error),
                }
            }
            // Serialize a value to a JSON string; `decode` parses a JSON string back
            // (the string counterparts of `parse`, which reads a file).
            ("json", "stringify") | ("json", "dumps") | ("json", "encode") => {
                match json::try_to_json(&args.first().cloned().unwrap_or(Value::None)) {
                    Ok(encoded) => Ok(Value::str(encoded)),
                    Err(error) => interp.err_at(ctx, span, "JsonError", &error.to_string()),
                }
            }
            ("json", "decode") | ("json", "loads") => {
                let s = args.first().map(Value::text).unwrap_or_default();
                match json::parse(&s) {
                    Ok(value) => Ok(value),
                    Err(error) => interp.err_at(ctx, span, "JsonError", &format!("json: {error}")),
                }
            }
            ("toml", "parse") | ("toml", "read") => {
                let relative = args.first().map(Value::text).unwrap_or_default();
                let path = match interp.project_path(&relative) {
                    Ok(path) => path,
                    Err(error) => return interp.err_at(ctx, span, "Denied", &error),
                };
                interp.check_project_path_scope(ctx, span, "fs.read", &path)?;
                let input = match crate::config::open_confined_project_input(
                    &interp.root,
                    &relative,
                    "file",
                ) {
                    Ok(input) => input,
                    Err(error) => return interp.err_at(ctx, span, "IoError", &error),
                };
                match input.read_to_string() {
                    Ok(text) => match crate::toml_codec::parse(&text) {
                        Ok(value) => Ok(value),
                        Err(error) => interp.err_at(
                            ctx,
                            span,
                            "TomlError",
                            &format!("toml {}: {error}", path.display()),
                        ),
                    },
                    Err(error) => interp.err_at(ctx, span, "IoError", &error),
                }
            }
            ("toml", "decode") | ("toml", "loads") => {
                let text = args.first().map(Value::text).unwrap_or_default();
                match crate::toml_codec::parse(&text) {
                    Ok(value) => Ok(value),
                    Err(error) => interp.err_at(ctx, span, "TomlError", &format!("toml: {error}")),
                }
            }
            ("crypto", "sha256") => {
                match sha256_value(&args.first().cloned().unwrap_or(Value::None)) {
                    Ok(digest) => Ok(Value::str(digest)),
                    Err(error) => interp.err_at(ctx, span, "HashError", &error),
                }
            }
            ("crypto", "sha256_json") => {
                match json::try_to_json(&args.first().cloned().unwrap_or(Value::None)) {
                    Ok(encoded) => match sha256_value(&Value::str(encoded)) {
                        Ok(digest) => Ok(Value::str(digest)),
                        Err(error) => interp.err_at(ctx, span, "HashError", &error),
                    },
                    Err(error) => interp.err_at(ctx, span, "HashError", &error.to_string()),
                }
            }
            ("crypto", "file_sha256") => {
                interp.check_effect_op(ctx, span, "fs.read")?;
                let relative = args.first().map(Value::text).unwrap_or_default();
                let path = match interp.project_path(&relative) {
                    Ok(path) => path,
                    Err(error) => return interp.err_at(ctx, span, "Denied", &error),
                };
                interp.check_project_path_scope(ctx, span, "fs.read", &path)?;
                let input = match crate::config::open_confined_project_input(
                    &interp.root,
                    &relative,
                    "hash",
                ) {
                    Ok(input) => input,
                    Err(error) => return interp.err_at(ctx, span, "Denied", &error),
                };
                match input.sha256_hex() {
                    Ok(digest) => Ok(Value::str(digest)),
                    Err(error) => interp.err_at(ctx, span, "FileHashError", &error),
                }
            }
            ("binary", operation) => match decode_base64_value(&args, operation) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, "BinaryDecodeError", &error),
            },
            // YAML config surface (LANGUAGE §5.15): `parse`/`read` load a file,
            // `decode`/`loads` parse a string — same value model as `json`, so both
            // feed the config overlay identically. Malformed YAML errors loudly.
            ("yaml", "parse") | ("yaml", "read") => {
                let p = args.first().map(Value::text).unwrap_or_default();
                let path = match interp.project_path(&p) {
                    Ok(path) => path,
                    Err(e) => return interp.err_at(ctx, span, "Denied", &e),
                };
                interp.check_project_path_scope(ctx, span, "fs.read", &path)?;
                match std::fs::read_to_string(&path) {
                    Ok(text) => match crate::yaml::parse(&text) {
                        Ok(v) => Ok(v),
                        Err(e) => interp.err_at(
                            ctx,
                            span,
                            "ConfigError",
                            &format!("yaml {}: {e}", path.display()),
                        ),
                    },
                    Err(e) => interp.err_at(
                        ctx,
                        span,
                        "ConfigError",
                        &format!("yaml source not readable: {} ({e})", path.display()),
                    ),
                }
            }
            ("yaml", "decode") | ("yaml", "loads") => {
                let s = args.first().map(Value::text).unwrap_or_default();
                match crate::yaml::parse(&s) {
                    Ok(v) => Ok(v),
                    Err(e) => interp.err_at(ctx, span, "ConfigError", &format!("yaml: {e}")),
                }
            }
            // The remaining effect roots are recorded as journaled observations:
            // `observe.*` is telemetry (the journal IS the sink), `event.*` non-emit
            // hooks, `config.*` reload/watch, and `package.*`. Their real ops are the
            // recorded crossing; an unrecognized op is still a typo and errors (§3.6).
            ("observe" | "simulation" | "event" | "config" | "package", _) => {
                if ns == "observe" && op == "record" {
                    interp.journal.record_observe_boundary();
                } else {
                    interp
                        .journal
                        .record("effect", &[("op", format!("{ns}.{op}"))]);
                }
                if !args.is_empty() {
                    let details = args.iter().map(Value::repr).collect::<Vec<_>>().join(", ");
                    interp.journal.record(
                        "effect.payload",
                        &[("op", format!("{ns}.{op}")), ("arguments", details)],
                    );
                }
                Ok(Value::None)
            }
            _ => {
                // A call to an unrecognized operation is a typo: the real ops are
                // matched above, so reaching here means it does not exist (§3.6).
                // Dynamic namespaces (log/path/tools/…) have their own catch-alls
                // and never reach here. An unknown namespace used to journal a
                // fake effect and return None, so `frobnicate.doit()` "succeeded"
                // and the journal claimed an effect nothing performed.
                let known = NAMESPACES.contains(&ns) || is_stdlib_module(ns);
                interp.err_at(
                    ctx,
                    span,
                    "NameError",
                    &if known {
                        format!("unknown operation '{ns}.{op}' — not a recognized {ns} operation")
                    } else {
                        format!("unknown namespace '{ns}' in call '{ns}.{op}'")
                    },
                )
            }
        }
    })();
    let failure = match &result {
        Err(Flow::Error(error)) => Some(format!("{}: {}", error.kind(), error.message())),
        Err(_) => Some("non-local control flow escaped an effect operation".to_string()),
        Ok(_) => None,
    };
    interp.finish_operation_observation(observation, failure.as_deref())?;
    result
}

// --- helpers ---------------------------------------------------------------

fn finite_result(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    result: Result<Value, crate::finite::FiniteError>,
) -> ExecResult<Value> {
    result.map_err(|error| {
        crate::errors::Flow::Error(crate::errors::RtError::new(
            error.kind,
            format!("{} [{}]", error.message, interp.locate(&ctx.module, span)),
        ))
    })
}

fn finite_set<'a>(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    value: &'a Value,
    operation: &str,
) -> ExecResult<&'a crate::finite::FiniteSetVal> {
    match value {
        Value::FiniteSet(value) => Ok(value),
        other => interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("{operation} expects FiniteSet, got {}", other.type_name()),
        ),
    }
}

fn exact_arity(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    name: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
    count: usize,
) -> ExecResult<()> {
    if args.len() == count && kwargs.is_empty() {
        Ok(())
    } else {
        interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("{name} expects exactly {count} positional argument(s)"),
        )
    }
}

fn finite_binary_builtin(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    exact_arity(interp, ctx, span, name, args, kwargs, 2)?;
    let left = finite_set(interp, ctx, span, &args[0], name)?;
    let right = finite_set(interp, ctx, span, &args[1], name)?;
    match name {
        "subset" => Ok(Value::Bool(left.subset_of(right))),
        "proper_subset" => Ok(Value::Bool(left.proper_subset_of(right))),
        "superset" => Ok(Value::Bool(right.subset_of(left))),
        "union" => finite_result(
            interp,
            ctx,
            span,
            left.union(right).map(|v| Value::FiniteSet(Rc::new(v))),
        ),
        "intersection" => finite_result(
            interp,
            ctx,
            span,
            left.intersection(right)
                .map(|v| Value::FiniteSet(Rc::new(v))),
        ),
        "set_difference" => finite_result(
            interp,
            ctx,
            span,
            left.difference(right).map(|v| Value::FiniteSet(Rc::new(v))),
        ),
        "symmetric_difference" => finite_result(
            interp,
            ctx,
            span,
            left.symmetric_difference(right)
                .map(|v| Value::FiniteSet(Rc::new(v))),
        ),
        "cartesian_product" => finite_result(
            interp,
            ctx,
            span,
            left.cartesian_product(right)
                .map(|v| Value::FiniteSet(Rc::new(v))),
        ),
        _ => unreachable!("validated finite binary builtin"),
    }
}

fn finite_unary_builtin(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    exact_arity(interp, ctx, span, name, args, kwargs, 1)?;
    let set = finite_set(interp, ctx, span, &args[0], name)?;
    finite_result(
        interp,
        ctx,
        span,
        set.power_set().map(|v| Value::FiniteSet(Rc::new(v))),
    )
}

fn set_family(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    value: &Value,
    operation: &str,
) -> ExecResult<Vec<Rc<crate::finite::FiniteSetVal>>> {
    let values: Vec<Value> = match value {
        Value::List(values) if values.borrow().len() <= crate::finite::MAX_FINITE_SET_ELEMENTS => {
            values.borrow().clone()
        }
        Value::Tuple(values) if values.len() <= crate::finite::MAX_FINITE_SET_ELEMENTS => {
            values.to_vec()
        }
        Value::FiniteSet(values) => values.values().cloned().collect(),
        Value::List(_) | Value::Tuple(_) => {
            return interp.err_at(
                ctx,
                span,
                "ResourceLimit",
                &format!("{operation} family exceeds the 4096-set limit"),
            )
        }
        other => {
            return interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!(
                    "{operation} expects an iterable family of FiniteSet, got {}",
                    other.type_name()
                ),
            )
        }
    };
    let sets = values
        .into_iter()
        .map(|value| match value {
            Value::FiniteSet(set) => Ok(set),
            other => interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!(
                    "{operation} family contains {}, expected FiniteSet",
                    other.type_name()
                ),
            ),
        })
        .collect::<ExecResult<Vec<_>>>()?;
    if sets
        .iter()
        .try_fold(0usize, |work, set| work.checked_add(set.len()))
        .is_none_or(|work| work > 1_000_000)
    {
        return interp.err_at(
            ctx,
            span,
            "ResourceLimit",
            &format!("{operation} exceeds the 1000000-element family-work limit"),
        );
    }
    Ok(sets)
}

fn indexed_set_builtin(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    exact_arity(interp, ctx, span, name, args, kwargs, 1)?;
    let family = set_family(interp, ctx, span, &args[0], name)?;
    if family.is_empty() && name == "indexed_intersection" {
        return interp.err_at(
            ctx,
            span,
            "UnknownUniverse",
            "indexed_intersection of an empty family needs an explicit universe",
        );
    }
    let mut acc = if name == "indexed_union" {
        crate::finite::FiniteSetVal::new(Vec::new()).expect("empty finite set")
    } else {
        (*family[0]).clone()
    };
    for set in family
        .iter()
        .skip(usize::from(name == "indexed_intersection"))
    {
        acc = if name == "indexed_union" {
            acc.union(set)
        } else {
            acc.intersection(set)
        }
        .map_err(|error| {
            crate::errors::Flow::Error(crate::errors::RtError::new(error.kind, error.message))
        })?;
    }
    Ok(Value::FiniteSet(Rc::new(acc)))
}

fn indicator_builtin(
    interp: &Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    exact_arity(interp, ctx, span, "indicator", args, kwargs, 2)?;
    let set = finite_set(interp, ctx, span, &args[0], "indicator")?;
    match set.contains(&args[1]) {
        Ok(found) => Ok(Value::Int(i64::from(found))),
        Err(error) => interp.err_at(ctx, span, error.kind, &error.message),
    }
}

fn truth_value(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    value: &Value,
) -> ExecResult<crate::finite::TruthValue> {
    match value {
        Value::Truth(value) => Ok(value.clone()),
        Value::Bool(value) => Ok(if *value {
            crate::finite::TruthValue::True
        } else {
            crate::finite::TruthValue::False
        }),
        other => interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!(
                "three-valued logic expects bool or Truth, got {}",
                other.type_name()
            ),
        ),
    }
}

fn truth_builtin(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    let unary = name == "logical_not";
    exact_arity(
        interp,
        ctx,
        span,
        name,
        args,
        kwargs,
        if unary { 1 } else { 2 },
    )?;
    let left = truth_value(interp, ctx, span, &args[0])?;
    let result = match name {
        "logical_not" => left.not(),
        "logical_and" => left.and(truth_value(interp, ctx, span, &args[1])?),
        "logical_or" => left.or(truth_value(interp, ctx, span, &args[1])?),
        "logical_xor" => left.xor(truth_value(interp, ctx, span, &args[1])?),
        "implies" | "logical_implies" => left.implies(truth_value(interp, ctx, span, &args[1])?),
        "iff" | "logical_iff" => left.iff(truth_value(interp, ctx, span, &args[1])?),
        _ => unreachable!("validated truth builtin"),
    };
    Ok(Value::Truth(result))
}

fn quantifier_builtin(
    interp: &mut Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    exact_arity(interp, ctx, span, name, args, kwargs, 2)?;
    let values = finite_set(interp, ctx, span, &args[0], name)?
        .values()
        .cloned()
        .collect::<Vec<_>>();
    let predicate = args[1].clone();
    let mut true_count = 0usize;
    let mut unknown = Option::<crate::finite::TruthValue>::None;
    for value in values {
        let predicate_value = interp.call_value(ctx, &predicate, vec![value], Vec::new(), span)?;
        match truth_value(interp, ctx, span, &predicate_value)? {
            crate::finite::TruthValue::True => true_count += 1,
            crate::finite::TruthValue::Unknown(reason) => {
                let next = crate::finite::TruthValue::Unknown(reason);
                unknown = Some(match unknown.take() {
                    Some(previous) => previous.and(next),
                    None => next,
                });
            }
            crate::finite::TruthValue::False if name == "forall" => {
                return Ok(Value::Truth(crate::finite::TruthValue::False))
            }
            crate::finite::TruthValue::False => {}
        }
        if name == "exists" && true_count != 0 {
            return Ok(Value::Truth(crate::finite::TruthValue::True));
        }
        if name == "exists_unique" && true_count > 1 {
            return Ok(Value::Truth(crate::finite::TruthValue::False));
        }
    }
    let result = match name {
        "forall" if unknown.is_none() => crate::finite::TruthValue::True,
        "forall" => unknown.unwrap(),
        "exists" if unknown.is_none() => crate::finite::TruthValue::False,
        "exists" => unknown.unwrap(),
        "exists_unique" if unknown.is_some() => unknown.unwrap(),
        "exists_unique" if true_count == 1 => crate::finite::TruthValue::True,
        "exists_unique" => crate::finite::TruthValue::False,
        _ => unreachable!("validated finite quantifier"),
    };
    Ok(Value::Truth(result))
}

fn validate_model_prompt(interp: &Interp, ctx: &Ctx, span: Span, prompt: &str) -> ExecResult<()> {
    if prompt.len() > crate::realmodel::MAX_PROMPT_BYTES {
        return interp.err_at(
            ctx,
            span,
            "ModelResourceError",
            &format!(
                "prompt is {} bytes; maximum is {}",
                prompt.len(),
                crate::realmodel::MAX_PROMPT_BYTES
            ),
        );
    }
    Ok(())
}

pub(crate) fn model_input_path(
    interp: &mut Interp,
    ctx: &Ctx,
    span: Span,
    value: Option<&Value>,
    kind: &str,
) -> ExecResult<crate::config::ConfinedProjectInput> {
    interp.check_effect_op(ctx, span, "fs.read")?;
    let raw = value.map(Value::text).unwrap_or_default();
    match crate::config::open_confined_project_input(&interp.root, &raw, kind) {
        Ok(input) => Ok(input),
        Err(error) => interp.model_err_at(ctx, span, &error),
    }
}

pub(crate) fn authorize_configured_model(
    interp: &mut Interp,
    ctx: &Ctx,
    span: Span,
    provider: &str,
    capability: &str,
) -> ExecResult<()> {
    if interp.capability_providers.contains_key(provider)
        && !interp.active_providers.contains(provider)
    {
        return Ok(());
    }
    let configured = (capability == "generate"
        && interp.config.values.contains_key("models.bundle"))
        || interp
            .config
            .values
            .get(&format!("models.{capability}"))
            .is_some_and(|model| !model.is_empty());
    if configured {
        if capability == "embed"
            && interp
                .config
                .values
                .get("models.embed")
                .is_some_and(|model| model == "builtin-hash-embed")
        {
            return Ok(());
        }
        if capability != "generate" {
            return interp.err_at(
                ctx,
                span,
                "ModelConfigError",
                &format!(
                    "models.{capability} repository IDs are disabled; install a manifest-bound capability"
                ),
            );
        }
        let requested = interp
            .config
            .values
            .get("models.bundle")
            .or_else(|| interp.config.values.get("models.generate"))
            .cloned()
            .ok_or_else(|| {
                crate::errors::Flow::Error(crate::errors::RtError::new(
                    "ModelConfigError",
                    "configured generation request has no artifact path",
                ))
            })?;
        let mut normalized = std::path::PathBuf::new();
        for component in std::path::Path::new(&requested).components() {
            match component {
                std::path::Component::Normal(part) => normalized.push(part),
                std::path::Component::CurDir => {}
                _ => {
                    return interp.err_at(
                        ctx,
                        span,
                        "ModelConfigError",
                        "model.load scope must be a confined project-relative artifact request",
                    )
                }
            }
        }
        let scope = normalized.to_string_lossy();
        // Scope denotes the configured, verified bundle manifest (including its
        // confined digest-bound dependencies), or the legacy GGUF request.
        interp.check_effect_op_scoped_resource(ctx, span, "model.load", &scope, &scope)?;
    }
    Ok(())
}

pub(crate) struct ModelInputRoute {
    provider_path: String,
    backend_path: String,
    _snapshot: Option<crate::config::ConfinedProjectInput>,
}

impl ModelInputRoute {
    pub(crate) fn provider_path(&self) -> &str {
        &self.provider_path
    }

    pub(crate) fn backend_path(&self) -> &str {
        &self.backend_path
    }
}

pub(crate) fn model_input_route(
    interp: &mut Interp,
    ctx: &Ctx,
    span: Span,
    value: Option<&Value>,
    kind: &str,
    provider: &str,
) -> ExecResult<ModelInputRoute> {
    let raw = value.map(Value::text).unwrap_or_default();
    if interp.capability_providers.contains_key(provider)
        && !interp.active_providers.contains(provider)
    {
        return Ok(ModelInputRoute {
            provider_path: raw.clone(),
            backend_path: raw,
            _snapshot: None,
        });
    }
    let snapshot = model_input_path(interp, ctx, span, value, kind)?;
    let provider_path = snapshot.provider_path().to_string();
    let backend_path = match snapshot.backend_path() {
        Ok(path) => path.to_string(),
        Err(error) => return interp.model_err_at(ctx, span, &error),
    };
    Ok(ModelInputRoute {
        provider_path,
        backend_path,
        _snapshot: Some(snapshot),
    })
}

fn model_max_tokens(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    value: Option<&Value>,
    default: usize,
) -> ExecResult<usize> {
    let Some(value) = value else {
        return Ok(default);
    };
    let parsed = match value {
        Value::Int(value) if *value >= 0 => usize::try_from(*value).ok(),
        Value::BigInt(value) if value.sign() != num_bigint::Sign::Minus => value.to_usize(),
        Value::Rational(value) if value.is_integer() && value.as_ref() >= &BigRational::zero() => {
            value.to_integer().to_usize()
        }
        Value::Float(value) if value.is_finite() && *value >= 0.0 && value.fract() == 0.0 => {
            value.to_usize()
        }
        _ => {
            return interp.err_at(
                ctx,
                span,
                "ModelArgumentError",
                "max_tokens must be a finite, integral, non-negative number",
            );
        }
    };
    let Some(parsed) = parsed else {
        return interp.err_at(
            ctx,
            span,
            "ModelResourceError",
            "max_tokens cannot be represented as a platform size",
        );
    };
    if parsed > crate::realmodel::MAX_GENERATION_TOKENS {
        return interp.err_at(
            ctx,
            span,
            "ModelResourceError",
            &format!(
                "max_tokens {parsed} exceeds {}",
                crate::realmodel::MAX_GENERATION_TOKENS
            ),
        );
    }
    Ok(parsed)
}

fn read_csv(
    interp: &mut Interp,
    ctx: &Ctx,
    span: Span,
    path: &std::path::Path,
) -> ExecResult<Value> {
    // Same rule as `io.lines`: an unreadable path is an error, not an empty
    // table. A typo'd CSV used to yield zero rows and a clean run.
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            return interp.err_at(
                ctx,
                span,
                "IOError",
                &format!("csv.read_rows cannot read '{}': {e}", path.display()),
            );
        }
    };
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let header: Vec<String> = match lines.next() {
        Some(h) => h.split(',').map(|s| s.trim().to_string()).collect(),
        None => return Ok(Value::list(Vec::new())),
    };
    let mut rows = Vec::new();
    for line in lines {
        let cells: Vec<&str> = line.split(',').collect();
        let mut map = BTreeMap::new();
        for (i, key) in header.iter().enumerate() {
            let raw = cells.get(i).map(|s| s.trim()).unwrap_or("");
            map.insert(key.clone(), scalarize(raw));
        }
        rows.push(Value::dict(map));
    }
    Ok(Value::list(rows))
}

fn scalarize(raw: &str) -> Value {
    if let Ok(i) = raw.parse::<i64>() {
        Value::Int(i)
    } else if let Ok(f) = raw.parse::<f64>() {
        Value::Float(f)
    } else {
        Value::str(raw.to_string())
    }
}

/// Read one HTTP request off the stream: request line, headers, and body
/// (bounded by Content-Length). Returns (method, path, query, headers, body);
/// path/query are percent-decoded and header names lowercased for
/// case-insensitive lookup. Reads across packets so a POST body split from its
/// headers is not lost (the original GET-only parser dropped it).
fn read_request(
    stream: &mut std::net::TcpStream,
) -> Result<
    (
        String,
        String,
        String,
        std::collections::BTreeMap<String, Value>,
        String,
    ),
    String,
> {
    let mut raw: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    let deadline = Instant::now() + HTTP_REQUEST_TIMEOUT;
    while header_end.is_none() {
        let n = read_http_chunk(stream, &mut tmp, deadline)?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&tmp[..n]);
        header_end = find_crlf2(&raw);
        if header_end.unwrap_or(raw.len()) > HTTP_HEADER_MAX_BYTES {
            return Err("HTTP request headers exceed the 64 KiB limit".into());
        }
    }
    let split = header_end.ok_or_else(|| "incomplete HTTP request headers".to_string())?;
    let head = std::str::from_utf8(&raw[..split])
        .map_err(|_| "HTTP request headers must be valid UTF-8".to_string())?;
    let (method, target, headers, content_length) = parse_http_head(head)?;
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    let mut body_bytes: Vec<u8> = raw[(split + 4)..].to_vec();
    while body_bytes.len() < content_length {
        let remaining = content_length - body_bytes.len();
        let chunk_len = remaining.min(tmp.len());
        let n = read_http_chunk(stream, &mut tmp[..chunk_len], deadline)?;
        if n == 0 {
            return Err("incomplete HTTP request body".into());
        }
        body_bytes.extend_from_slice(&tmp[..n]);
    }
    if body_bytes.len() > content_length {
        body_bytes.truncate(content_length);
    }
    let body = String::from_utf8_lossy(&body_bytes).to_string();
    Ok((method, url_decode(&path), url_decode(&query), headers, body))
}

fn read_http_chunk(
    stream: &mut std::net::TcpStream,
    buffer: &mut [u8],
    deadline: Instant,
) -> Result<usize, String> {
    use std::io::Read as _;
    let now = Instant::now();
    if now >= deadline {
        return Err("HTTP request deadline exceeded".into());
    }
    stream
        .set_read_timeout(Some(deadline.duration_since(now)))
        .map_err(|error| format!("cannot set HTTP read timeout: {error}"))?;
    stream
        .read(buffer)
        .map_err(|error| format!("cannot read HTTP request: {error}"))
}

fn parse_http_head(
    head: &str,
) -> Result<
    (
        String,
        String,
        std::collections::BTreeMap<String, Value>,
        usize,
    ),
    String,
> {
    let mut lines = head.split("\r\n");
    let mut request = lines
        .next()
        .ok_or_else(|| "missing HTTP request line".to_string())?
        .split_ascii_whitespace();
    let method = request.next().unwrap_or_default();
    let target = request.next().unwrap_or_default();
    let version = request.next().unwrap_or_default();
    if request.next().is_some()
        || !valid_http_header_name(method)
        || target.is_empty()
        || target.bytes().any(|byte| byte.is_ascii_control())
        || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
    {
        return Err("invalid HTTP request line".into());
    }
    let mut headers = std::collections::BTreeMap::new();
    let mut content_length = 0usize;
    for line in lines {
        if headers.len() >= HTTP_REQUEST_HEADER_MAX_COUNT {
            return Err("HTTP request has more than 128 headers".into());
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| "malformed HTTP request header".to_string())?;
        let value = value.trim_matches([' ', '\t']);
        if !valid_http_header_name(name) || !valid_http_header_value(value) {
            return Err("invalid HTTP request header".into());
        }
        let name = name.to_ascii_lowercase();
        if headers.contains_key(&name) {
            return Err("duplicate HTTP request header".into());
        }
        if name == "transfer-encoding" {
            return Err("HTTP transfer encoding is unsupported".into());
        }
        if name == "content-length" {
            content_length = value
                .parse::<usize>()
                .map_err(|_| "invalid HTTP Content-Length".to_string())?;
            if content_length > HTTP_BODY_MAX_BYTES {
                return Err("HTTP request body exceeds the 8 MiB limit".into());
            }
        }
        headers.insert(name, Value::str(value.to_string()));
    }
    Ok((
        method.to_string(),
        target.to_string(),
        headers,
        content_length,
    ))
}

fn valid_http_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn valid_http_header_value(value: &str) -> bool {
    value.len() <= HTTP_HEADER_VALUE_MAX_BYTES
        && !value.bytes().any(|byte| {
            byte == b'\r' || byte == b'\n' || (byte.is_ascii_control() && byte != b'\t')
        })
}

// The body is bytes, not text: a handler may return a PDF or an image, which is
// not valid UTF-8. Header fields stay `&str` because they must be ASCII anyway.
fn build_http_response(
    status: u16,
    content_type: &str,
    extra_headers: &[(String, String)],
    body: &[u8],
) -> Result<Vec<u8>, String> {
    if !(200..=599).contains(&status) {
        return Err("HTTP response status must be between 200 and 599".into());
    }
    if !valid_http_header_value(content_type) || content_type.is_empty() {
        return Err("invalid HTTP response content type".into());
    }
    if extra_headers.len() > HTTP_RESPONSE_HEADER_MAX_COUNT {
        return Err("HTTP response has more than 64 extra headers".into());
    }
    if body.len() > HTTP_BODY_MAX_BYTES {
        return Err("HTTP response body exceeds the 8 MiB limit".into());
    }
    let mut response = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
        http_reason(status),
        body.len(),
    );
    for (name, value) in extra_headers {
        if !valid_http_header_name(name) || !valid_http_header_value(value) {
            return Err("invalid HTTP response header".into());
        }
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "content-length" | "content-type" | "transfer-encoding" | "connection"
        ) {
            return Err("HTTP response header conflicts with server-owned framing".into());
        }
        response.push_str(name);
        response.push_str(": ");
        response.push_str(value);
        response.push_str("\r\n");
    }
    response.push_str("\r\n");
    let mut out = response.into_bytes();
    out.extend_from_slice(body);
    Ok(out)
}

fn trusted_http_error(status: u16, body: &str) -> Vec<u8> {
    build_http_response(status, "application/json", &[], body.as_bytes())
        .expect("trusted bounded HTTP error response must be valid")
}

/// Index of the CRLF-CRLF terminator that ends the HTTP header block.
fn find_crlf2(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Reason phrase for the HTTP status codes an app handler is likely to set.
fn http_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(h), Some(l)) = (hi, lo) {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn max_abs_values(
    interp: &Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    if !kwargs.is_empty() || args.is_empty() {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            "max_abs expects one or more positional numeric arguments",
        );
    }
    let mut best = None;
    let mut reduction_work = 0_usize;
    for value in args {
        if matches!(value, Value::Tensor(_) | Value::Embedding(_)) {
            let tensor = match crate::tensor::coerce_tensor(value) {
                Ok(tensor) => tensor,
                Err(error) => return interp.tensor_build_error(ctx, span, error),
            };
            if tensor.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "DomainError",
                    "max_abs is undefined for an empty tensor",
                );
            }
            let Some(data) = tensor.f64s() else {
                return interp.err_at(ctx, span, "DTypeError", "max_abs requires f64 tensors");
            };
            reduction_work = match reduction_work.checked_add(data.len()) {
                Some(work) => work,
                None => {
                    return interp.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        "max_abs reduction work overflows usize",
                    )
                }
            };
            if reduction_work > MAX_TENSOR_REDUCTION_WORK {
                return interp.err_at(
                    ctx,
                    span,
                    "ResourceLimit",
                    &format!(
                        "max_abs requires {reduction_work} reductions, exceeding the {MAX_TENSOR_REDUCTION_WORK}-operation limit",
                    ),
                );
            }
            for (index, value) in data.iter().copied().enumerate() {
                if value.is_nan() {
                    return interp.err_at(
                        ctx,
                        span,
                        "DomainError",
                        &format!("max_abs cannot order NaN at tensor element {index}"),
                    );
                }
                update_max_abs(&mut best, Value::Float(value.abs()));
            }
            continue;
        }
        let absolute: Result<Value, String> = match value {
            Value::Int(value) => {
                Value::integer(BigInt::from(*value).abs()).map_err(|error| error.to_string())
            }
            Value::BigInt(value) => Value::integer(value.abs()).map_err(|error| error.to_string()),
            Value::Rational(value) => {
                Value::rational_value(value.abs()).map_err(|error| error.to_string())
            }
            Value::Float(value) | Value::Sim(value) => Ok(Value::Float(value.abs())),
            other => {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("max_abs expects numbers, got {}", other.type_name()),
                )
            }
        };
        let absolute = match absolute {
            Ok(value) => value,
            Err(error) => return interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
        };
        if absolute.numeric_cmp(&absolute).is_none() {
            return interp.err_at(ctx, span, "DomainError", "max_abs cannot order NaN");
        }
        update_max_abs(&mut best, absolute);
    }
    Ok(best.expect("non-empty max_abs arguments have a result"))
}

fn update_max_abs(best: &mut Option<Value>, candidate: Value) {
    if best.as_ref().map_or(true, |current| {
        candidate.numeric_cmp(current).is_some_and(|order| {
            order.is_gt()
                || order.is_eq() && numeric_domain_rank(&candidate) > numeric_domain_rank(current)
        })
    }) {
        *best = Some(candidate);
    }
}

fn scientific_domain_name(value: &Value) -> String {
    match value {
        Value::Int(_) => "machine_int".into(),
        Value::BigInt(_) => "ZZ".into(),
        Value::Rational(_) => "QQ".into(),
        Value::Float(_) | Value::Sim(_) => "real".into(),
        Value::Domain(value) => crate::domains::type_name(value).into(),
        Value::Tensor(_) => "dense_tensor".into(),
        Value::SparseMatrix(_) => "sparse_tensor".into(),
        Value::Equation(_) => "symbolic".into(),
        value => value.type_name(),
    }
}

fn algebraic_is_rational(value: &sema_math::AlgebraicReal) -> bool {
    value.degree() == 1
}

fn algebraic_is_integer(value: &sema_math::AlgebraicReal) -> bool {
    if value.degree() != 1 || value.coefficients()[1].is_zero() {
        return false;
    }
    BigRational::new(
        -value.coefficients()[0].clone(),
        value.coefficients()[1].clone(),
    )
    .denom()
    .is_one()
}

fn tensor_has(tensor: &TensorVal, predicate: fn(f64) -> bool) -> bool {
    match &tensor.data {
        TensorData::F64(values) => values.iter().copied().any(predicate),
        TensorData::Bool(_) => false,
        TensorData::Complex(values) => values
            .iter()
            .any(|value| predicate(value.real()) || predicate(value.imag())),
    }
}

fn value_is_finite(value: &Value) -> bool {
    match value {
        Value::Int(_) | Value::BigInt(_) | Value::Rational(_) | Value::Domain(_) => true,
        Value::Float(value) | Value::Sim(value) => value.is_finite(),
        Value::Tensor(tensor) => !tensor_has(tensor, |value| !value.is_finite()),
        Value::SparseMatrix(matrix) => matrix.values().iter().all(|value| value.is_finite()),
        _ => false,
    }
}

fn scientific_predicate(name: &str, value: &Value) -> bool {
    use crate::domains::DomainVal;

    match name {
        "is_integer" => match value {
            Value::Int(_) | Value::BigInt(_) => true,
            Value::Rational(value) => value.denom().is_one(),
            Value::Float(value) | Value::Sim(value) => value.is_finite() && value.fract() == 0.0,
            Value::Domain(value) => match &**value {
                DomainVal::Decimal(value) => value.is_integer(),
                DomainVal::Algebraic(value) => algebraic_is_integer(value),
                _ => false,
            },
            _ => false,
        },
        "is_rational" => match value {
            Value::Int(_) | Value::BigInt(_) | Value::Rational(_) => true,
            Value::Float(value) | Value::Sim(value) => value.is_finite(),
            Value::Domain(value) => match &**value {
                DomainVal::Decimal(_) => true,
                DomainVal::Algebraic(value) => algebraic_is_rational(value),
                _ => false,
            },
            _ => false,
        },
        "is_decimal" => {
            matches!(value, Value::Domain(domain) if matches!(&**domain, DomainVal::Decimal(_)))
        }
        "is_algebraic" => {
            matches!(value, Value::Domain(domain) if matches!(&**domain, DomainVal::Algebraic(_)))
        }
        "is_real" => match value {
            Value::Int(_)
            | Value::BigInt(_)
            | Value::Rational(_)
            | Value::Float(_)
            | Value::Sim(_) => true,
            Value::Domain(domain) => match &**domain {
                DomainVal::Complex(value) => value.imag() == 0.0,
                DomainVal::Algebraic(_)
                | DomainVal::Decimal(_)
                | DomainVal::Interval(_)
                | DomainVal::RealBall(_) => true,
                _ => false,
            },
            _ => false,
        },
        "is_complex" => {
            matches!(value, Value::Domain(domain) if matches!(&**domain, DomainVal::Complex(_)))
        }
        "is_finite" => value_is_finite(value),
        "is_nan" => match value {
            Value::Float(value) | Value::Sim(value) => value.is_nan(),
            Value::Tensor(tensor) => tensor_has(tensor, f64::is_nan),
            Value::SparseMatrix(matrix) => matrix.values().iter().any(|value| value.is_nan()),
            _ => false,
        },
        "is_infinite" => match value {
            Value::Float(value) | Value::Sim(value) => value.is_infinite(),
            Value::Tensor(tensor) => tensor_has(tensor, f64::is_infinite),
            Value::SparseMatrix(matrix) => matrix.values().iter().any(|value| value.is_infinite()),
            _ => false,
        },
        "is_exact" => match value {
            Value::Int(_) | Value::BigInt(_) | Value::Rational(_) => true,
            Value::Domain(domain) => matches!(
                &**domain,
                DomainVal::Algebraic(_)
                    | DomainVal::Decimal(_)
                    | DomainVal::Interval(_)
                    | DomainVal::ModInt(_)
            ),
            _ => false,
        },
        "is_symbolic" => matches!(value, Value::Equation(_)),
        "is_tensor" => matches!(value, Value::Tensor(_) | Value::SparseMatrix(_)),
        "is_quantity" => {
            matches!(value, Value::Domain(domain) if matches!(&**domain, DomainVal::Quantity(_)))
        }
        _ => unreachable!("domain predicate is registered"),
    }
}

fn numeric_domain_rank(value: &Value) -> u8 {
    match value {
        Value::Int(_) => 1,
        Value::BigInt(_) => 2,
        Value::Rational(_) => 3,
        Value::Float(_) | Value::Sim(_) => 4,
        _ => 0,
    }
}

fn clamp_value(
    interp: &Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    if !kwargs.is_empty() || args.len() != 3 {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!(
                "clamp expects exactly three positional arguments, got {}",
                args.len()
            ),
        );
    }
    let [value, lower, upper] = args else {
        unreachable!("clamp arity was validated")
    };
    if matches!(value, Value::Tensor(_) | Value::Embedding(_)) {
        if !lower.is_numeric_scalar() || !upper.is_numeric_scalar() {
            return interp.err_at(
                ctx,
                span,
                "TypeError",
                "clamp tensor bounds must be numeric scalars",
            );
        }
        let Some(bounds) = lower.numeric_cmp(upper) else {
            return interp.err_at(ctx, span, "DomainError", "clamp bounds cannot be NaN");
        };
        if bounds.is_gt() {
            return interp.err_at(
                ctx,
                span,
                "DomainError",
                "clamp lower bound exceeds upper bound",
            );
        }
        let (Some(lower), Some(upper)) = (lower.as_f64(), upper.as_f64()) else {
            return interp.err_at(
                ctx,
                span,
                "OverflowError",
                "clamp tensor bounds are outside the finite f64 range",
            );
        };
        if !lower.is_finite() || !upper.is_finite() {
            return interp.err_at(
                ctx,
                span,
                "OverflowError",
                "clamp tensor bounds are outside the finite f64 range",
            );
        }
        let tensor = match crate::tensor::coerce_tensor(value) {
            Ok(tensor) => tensor,
            Err(error) => return interp.tensor_build_error(ctx, span, error),
        };
        let Some(data) = tensor.f64s() else {
            return interp.err_at(ctx, span, "DTypeError", "clamp requires an f64 tensor");
        };
        return Ok(crate::tensor::tensor(
            tensor.shape.clone(),
            data.iter()
                .map(|value| {
                    if value.is_nan() {
                        *value
                    } else {
                        value.max(lower).min(upper)
                    }
                })
                .collect(),
        ));
    }
    let Some(bounds) = lower.numeric_cmp(upper) else {
        let error = if lower.is_numeric_scalar() && upper.is_numeric_scalar() {
            "DomainError"
        } else {
            "TypeError"
        };
        return interp.err_at(ctx, span, error, "clamp expects ordered numeric bounds");
    };
    if bounds.is_gt() {
        return interp.err_at(
            ctx,
            span,
            "DomainError",
            "clamp lower bound exceeds upper bound",
        );
    }
    if matches!(value, Value::Float(value) | Value::Sim(value) if value.is_nan()) {
        return Ok(value.clone());
    }
    let Some(lower_order) = value.numeric_cmp(lower) else {
        return interp.err_at(ctx, span, "TypeError", "clamp expects numeric values");
    };
    let Some(upper_order) = value.numeric_cmp(upper) else {
        return interp.err_at(ctx, span, "TypeError", "clamp expects numeric values");
    };
    Ok(if lower_order.is_lt() {
        lower.clone()
    } else if upper_order.is_gt() {
        upper.clone()
    } else {
        value.clone()
    })
}

fn iterable_values(value: &Value, name: &str) -> Result<Vec<Value>, String> {
    match value {
        Value::List(values) => Ok(values.borrow().clone()),
        Value::Tuple(values) => Ok(values.to_vec()),
        Value::Tensor(values) => Ok(values.flat_values()),
        Value::Embedding(values) => Ok(values.iter().copied().map(Value::Float).collect()),
        other => Err(format!(
            "{name} expects an iterable, got {}",
            other.type_name()
        )),
    }
}

fn sum_builtin(
    interp: &mut Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    if let Some(Value::Tensor(tensor)) = args.first() {
        if args.len() != 1 {
            return interp.err_at(
                ctx,
                span,
                "TypeError",
                "tensor sum does not accept a start value",
            );
        }
        return tensor_reduction(
            interp,
            ctx,
            tensor,
            kwargs,
            crate::tensor::TensorReduction::Sum,
            span,
        );
    }
    if !matches!(args.len(), 1 | 2) {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!(
                "sum expects an iterable and optional start, got {} arguments",
                args.len()
            ),
        );
    }
    if kwargs.iter().any(|(name, _)| name != "start") || kwargs.len() > 1 {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            "sum accepts only the `start` keyword",
        );
    }
    if args.len() == 2 && !kwargs.is_empty() {
        return interp.err_at(ctx, span, "TypeError", "sum received start more than once");
    }
    let items = match iterable_values(&args[0], "sum") {
        Ok(values) => values,
        Err(error) => return interp.err_at(ctx, span, "TypeError", &error),
    };
    let explicit_start = args
        .get(1)
        .cloned()
        .or_else(|| kwargs.first().map(|(_, value)| value.clone()));
    if items.iter().chain(explicit_start.as_ref()).any(is_quantity) {
        return sum_quantities(interp, ctx, &items, explicit_start, span);
    }
    sum_numeric(
        interp,
        ctx,
        &items,
        explicit_start.unwrap_or(Value::Int(0)),
        span,
    )
}

fn is_quantity(value: &Value) -> bool {
    crate::domains::as_quantity_val(value).is_some()
}

/// `sum` over quantities (§5.55): dimension-checked `+` from the first item
/// (or an explicit quantity `start`), so `sum([1s, 250ms])` is `1.25 s` and a
/// mixed-dimension list is a `DimensionError`.
fn sum_quantities(
    interp: &mut Interp,
    ctx: &Ctx,
    items: &[Value],
    start: Option<Value>,
    span: Span,
) -> ExecResult<Value> {
    let mut values = start.iter().chain(items);
    let Some(first) = values.next() else {
        return Ok(Value::Int(0));
    };
    let mut total = first.clone();
    for value in values {
        total = match crate::domains::binary(BinOp::Add, &total, value) {
            Some(Ok(sum)) => sum,
            Some(Err(error)) => return interp.err_at(ctx, span, error.kind, &error.message),
            None => {
                return interp.err_at(
                    ctx,
                    span,
                    "DimensionError",
                    "sum cannot mix quantities with plain numbers",
                )
            }
        };
    }
    Ok(total)
}

fn sum_numeric(
    interp: &mut Interp,
    ctx: &Ctx,
    items: &[Value],
    start: Value,
    span: Span,
) -> ExecResult<Value> {
    let mut exact = BigRational::zero();
    let mut approximate = None;
    let mut saw_rational = false;
    for value in std::iter::once(&start).chain(items) {
        match value {
            Value::Int(value) => {
                if let Some(sum) = &mut approximate {
                    *sum += *value as f64;
                } else {
                    exact += BigInt::from(*value);
                    check_exact_sum_limit(interp, ctx, span, &exact)?;
                }
            }
            Value::BigInt(value) => {
                if let Some(sum) = &mut approximate {
                    let Some(value) = value.to_f64().filter(|value| value.is_finite()) else {
                        return interp.err_at(
                            ctx,
                            span,
                            "OverflowError",
                            "sum cannot convert exact int to finite float",
                        );
                    };
                    *sum += value;
                } else {
                    exact += BigRational::from_integer((**value).clone());
                    check_exact_sum_limit(interp, ctx, span, &exact)?;
                }
            }
            Value::Rational(value) => {
                saw_rational = true;
                if let Some(sum) = &mut approximate {
                    let Some(value) = value.to_f64().filter(|value| value.is_finite()) else {
                        return interp.err_at(
                            ctx,
                            span,
                            "OverflowError",
                            "sum cannot convert exact rational to finite float",
                        );
                    };
                    *sum += value;
                } else {
                    exact += &**value;
                    check_exact_sum_limit(interp, ctx, span, &exact)?;
                }
            }
            Value::Float(value) | Value::Sim(value) => {
                if !value.is_finite() {
                    return interp.err_at(ctx, span, "DomainError", "sum requires finite values");
                }
                if approximate.is_none() {
                    let Some(value) = exact.to_f64().filter(|value| value.is_finite()) else {
                        return interp.err_at(
                            ctx,
                            span,
                            "OverflowError",
                            "sum cannot convert exact accumulator to finite float",
                        );
                    };
                    approximate = Some(value);
                }
                *approximate
                    .as_mut()
                    .expect("approximate sum is initialized") += value;
            }
            other => {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("sum expects numbers, got {}", other.type_name()),
                )
            }
        }
    }
    if let Some(value) = approximate {
        if value.is_finite() {
            Ok(Value::Float(value))
        } else {
            interp.err_at(
                ctx,
                span,
                "OverflowError",
                "sum result is outside finite f64",
            )
        }
    } else if saw_rational {
        Value::rational_value(exact)
            .map_err(|error| interp.flow_err(ctx, span, "ResourceLimit", &error.to_string()))
    } else {
        Value::integer(exact.to_integer())
            .map_err(|error| interp.flow_err(ctx, span, "ResourceLimit", &error.to_string()))
    }
}

fn mean_builtin(
    interp: &mut Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    if let Some(Value::Tensor(tensor)) = args.first() {
        if args.len() != 1 {
            return interp.err_at(ctx, span, "TypeError", "tensor mean expects one tensor");
        }
        return tensor_reduction(
            interp,
            ctx,
            tensor,
            kwargs,
            crate::tensor::TensorReduction::Mean,
            span,
        );
    }
    if !kwargs.is_empty() || args.len() != 1 {
        return interp.err_at(ctx, span, "TypeError", "mean expects exactly one iterable");
    }
    let items = match iterable_values(&args[0], "mean") {
        Ok(values) => values,
        Err(error) => return interp.err_at(ctx, span, "TypeError", &error),
    };
    if items.is_empty() {
        return interp.err_at(ctx, span, "DomainError", "mean of an empty iterable");
    }
    if items.iter().any(is_quantity) {
        let total = sum_quantities(interp, ctx, &items, None, span)?;
        let count = Value::Int(i64::try_from(items.len()).unwrap_or(i64::MAX));
        return match crate::domains::binary(BinOp::Div, &total, &count) {
            Some(Ok(mean)) => Ok(mean),
            Some(Err(error)) => interp.err_at(ctx, span, error.kind, &error.message),
            None => interp.err_at(ctx, span, "TypeError", "mean expects numbers"),
        };
    }
    match sum_numeric(interp, ctx, &items, Value::Int(0), span)? {
        Value::Int(value) => Value::rational(BigInt::from(value), BigInt::from(items.len()))
            .map_err(|error| interp.flow_err(ctx, span, "ResourceLimit", &error.to_string())),
        Value::BigInt(value) => Value::rational((*value).clone(), BigInt::from(items.len()))
            .map_err(|error| interp.flow_err(ctx, span, "ResourceLimit", &error.to_string())),
        Value::Rational(value) => {
            Value::rational_value((*value).clone() / BigInt::from(items.len()))
                .map_err(|error| interp.flow_err(ctx, span, "ResourceLimit", &error.to_string()))
        }
        Value::Float(value) => {
            let mean = value / items.len() as f64;
            if mean.is_finite() {
                Ok(Value::Float(mean))
            } else {
                interp.err_at(
                    ctx,
                    span,
                    "OverflowError",
                    "mean result is outside finite f64",
                )
            }
        }
        _ => unreachable!("sum_numeric returns a numeric scalar"),
    }
}

fn tensor_reduction_builtin(
    interp: &Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    reduction: crate::tensor::TensorReduction,
    span: Span,
) -> ExecResult<Value> {
    let [Value::Tensor(tensor)] = args else {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("{} expects exactly one Tensor", reduction.name()),
        );
    };
    tensor_reduction(interp, ctx, tensor, kwargs, reduction, span)
}

fn tensor_reduction(
    interp: &Interp,
    ctx: &Ctx,
    tensor: &TensorVal,
    kwargs: &[(String, Value)],
    reduction: crate::tensor::TensorReduction,
    span: Span,
) -> ExecResult<Value> {
    let (axis, keepdims) = tensor_reduction_options(interp, ctx, kwargs, span)?;
    if tensor.dtype() == TensorDType::Complex {
        return match crate::tensor::reduce_complex(tensor, axis, keepdims, reduction) {
            Ok((Some(shape), data)) => Ok(crate::tensor::complex_tensor(shape, data)),
            Ok((None, data)) => Ok(Value::Domain(
                crate::domains::DomainVal::Complex(data[0]).into(),
            )),
            Err(error) => tensor_reduction_error(interp, ctx, span, error),
        };
    }
    match crate::tensor::reduce_f64(tensor, axis, keepdims, reduction) {
        Ok((Some(shape), data)) => Ok(crate::tensor::tensor(shape, data)),
        Ok((None, data))
            if matches!(
                reduction,
                crate::tensor::TensorReduction::ArgMin | crate::tensor::TensorReduction::ArgMax
            ) =>
        {
            Ok(Value::Int(data[0] as i64))
        }
        Ok((None, data)) => Ok(Value::Float(data[0])),
        Err(error) => tensor_reduction_error(interp, ctx, span, error),
    }
}

fn tensor_reduction_error(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    error: crate::tensor::TensorReductionError,
) -> ExecResult<Value> {
    let (kind, message) = match error {
        crate::tensor::TensorReductionError::Shape(message) => ("ShapeError", message),
        crate::tensor::TensorReductionError::DType(message) => ("DTypeError", message),
        crate::tensor::TensorReductionError::Domain(message) => ("DomainError", message),
        crate::tensor::TensorReductionError::Resource(message) => ("ResourceLimit", message),
        crate::tensor::TensorReductionError::Overflow(message) => ("OverflowError", message),
    };
    interp.err_at(ctx, span, kind, &message)
}

fn tensor_reduction_options(
    interp: &Interp,
    ctx: &Ctx,
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<(Option<i64>, bool)> {
    let mut axis = None;
    let mut keepdims = false;
    let mut seen_keepdims = false;
    for (name, value) in kwargs {
        match name.as_str() {
            "axis" if axis.is_none() => {
                axis = match value {
                    Value::None => Some(None),
                    Value::Int(value) => Some(Some(*value)),
                    Value::BigInt(value) => value.to_i64().map(Some),
                    _ => None,
                };
                if axis.is_none() {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "tensor axis must be an integer or None",
                    );
                }
            }
            "keepdims" if !seen_keepdims => match value {
                Value::Bool(value) => {
                    keepdims = *value;
                    seen_keepdims = true;
                }
                _ => return interp.err_at(ctx, span, "TypeError", "keepdims must be bool"),
            },
            "axis" | "keepdims" => {
                return interp.err_at(ctx, span, "TypeError", "duplicate tensor reduction keyword")
            }
            _ => return interp.err_at(ctx, span, "TypeError", "unknown tensor reduction keyword"),
        }
    }
    Ok((axis.flatten(), keepdims))
}

fn tensor_bool_reduction(
    interp: &Interp,
    ctx: &Ctx,
    all: bool,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    let [Value::Tensor(tensor)] = args else {
        return interp.err_at(ctx, span, "TypeError", "any/all expects exactly one Tensor");
    };
    let (axis, keepdims) = tensor_reduction_options(interp, ctx, kwargs, span)?;
    match crate::tensor::reduce_bool(tensor, axis, keepdims, all) {
        Ok((Some(shape), data)) => Ok(crate::tensor::bool_tensor(shape, data)),
        Ok((None, data)) => Ok(Value::Bool(data[0] != 0)),
        Err(crate::tensor::TensorReductionError::Shape(message)) => {
            interp.err_at(ctx, span, "ShapeError", &message)
        }
        Err(crate::tensor::TensorReductionError::DType(message)) => {
            interp.err_at(ctx, span, "DTypeError", &message)
        }
        Err(crate::tensor::TensorReductionError::Domain(message)) => {
            interp.err_at(ctx, span, "DomainError", &message)
        }
        Err(crate::tensor::TensorReductionError::Resource(message)) => {
            interp.err_at(ctx, span, "ResourceLimit", &message)
        }
        Err(crate::tensor::TensorReductionError::Overflow(message)) => {
            interp.err_at(ctx, span, "OverflowError", &message)
        }
    }
}

fn sparse_builtin(
    interp: &mut Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    if !kwargs.is_empty() {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("{name} does not accept keyword arguments"),
        );
    }
    let expected = match name {
        "sparse" => (5, 5),
        "sparse_matmul" | "sparse_solve" | "sparse_lstsq" => (2, 2),
        "sparse_transpose" | "sparse_lu" => (1, 1),
        "sparse_eigs" => (1, 3),
        _ => unreachable!("sparse dispatcher only receives sparse builtins"),
    };
    if args.len() < expected.0 || args.len() > expected.1 {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!(
                "{name} expects {}..={} positional arguments, got {}",
                expected.0,
                expected.1,
                args.len()
            ),
        );
    }
    let math_args = args
        .iter()
        .map(crate::math_bridge::to_math)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            Flow::Error(RtError::new(
                "DTypeError",
                format!("{name} received a value outside the sparse numeric domain"),
            ))
        })?;
    let result = match name {
        "sparse" => sema_math::sparse_construct(&math_args),
        "sparse_matmul" => sema_math::sparse_matmul(&math_args[0], &math_args[1]),
        "sparse_solve" => sema_math::sparse_solve(&math_args[0], &math_args[1]),
        "sparse_transpose" => sema_math::sparse_transpose(&math_args[0]),
        "sparse_lu" => sema_math::sparse_lu(&math_args[0]),
        "sparse_lstsq" => sema_math::sparse_lstsq(&math_args[0], &math_args[1]),
        "sparse_eigs" => {
            let iterations = match args.get(1) {
                Some(value) => value
                    .as_i64_exact()
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or_else(|| {
                        Flow::Error(RtError::new(
                            "TypeError",
                            "sparse_eigs iterations must be an exact nonnegative integer",
                        ))
                    })?,
                None => 1_000,
            };
            let tolerance = match args.get(2) {
                Some(value) => value.as_f64().ok_or_else(|| {
                    Flow::Error(RtError::new(
                        "TypeError",
                        "sparse_eigs tolerance must be a finite float",
                    ))
                })?,
                None => 1e-10,
            };
            sema_math::sparse_eigs(&math_args[0], iterations, tolerance)
        }
        _ => unreachable!("sparse dispatcher only receives sparse builtins"),
    };
    crate::math_bridge::from_math_result(result)
}

fn tensor_transform_builtin(
    interp: &mut Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    match name {
        "full" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(ctx, span, "TypeError", "full expects shape and value");
            }
            let (shape, elements) = parse_tensor_shape(interp, ctx, &args[0], span)?;
            match &args[1] {
                Value::Bool(value) => Ok(crate::tensor::bool_tensor(
                    shape,
                    vec![u8::from(*value); elements],
                )),
                Value::Domain(value)
                    if matches!(&**value, crate::domains::DomainVal::Complex(_)) =>
                {
                    let crate::domains::DomainVal::Complex(value) = &**value else {
                        unreachable!("complex guard")
                    };
                    Ok(crate::tensor::complex_tensor(shape, vec![*value; elements]))
                }
                value => {
                    let Some(value) = value.as_f64().filter(|value| value.is_finite()) else {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            "full value must be a finite number, bool, or complex",
                        );
                    };
                    Ok(crate::tensor::tensor(shape, vec![value; elements]))
                }
            }
        }
        "reshape" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(ctx, span, "TypeError", "reshape expects Tensor and shape");
            }
            let tensor = require_tensor(interp, ctx, &args[0], "reshape", span)?;
            let (shape, _) = parse_tensor_shape(interp, ctx, &args[1], span)?;
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::reshape(&tensor, shape),
            )
        }
        "squeeze" => {
            if args.is_empty() || args.len() > 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "squeeze expects Tensor and optional axis",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "squeeze", span)?;
            let axis = tensor_axis(interp, ctx, args.get(1), kwargs, None, "squeeze", span)?;
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::squeeze(&tensor, axis),
            )
        }
        "unsqueeze" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(ctx, span, "TypeError", "unsqueeze expects Tensor and axis");
            }
            let tensor = require_tensor(interp, ctx, &args[0], "unsqueeze", span)?;
            let axis = exact_i64(interp, ctx, &args[1], "unsqueeze axis", span)?;
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::unsqueeze(&tensor, axis),
            )
        }
        "transpose_axes" => {
            if args.is_empty() || args.len() > 2 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "transpose_axes expects Tensor and optional axis permutation",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "transpose_axes", span)?;
            let axes = args
                .get(1)
                .map(|value| exact_i64_values(interp, ctx, value, "transpose axes", span))
                .transpose()?;
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::transpose(&tensor, axes.as_deref()),
            )
        }
        "broadcast_to" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "broadcast_to expects Tensor and shape",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "broadcast_to", span)?;
            let (shape, _) = parse_tensor_shape(interp, ctx, &args[1], span)?;
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::broadcast_to(&tensor, shape),
            )
        }
        "broadcast_arrays" => {
            if args.is_empty() || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "broadcast_arrays expects tensors or one tensor list",
                );
            }
            let tensors = if args.len() == 1 && matches!(&args[0], Value::List(_) | Value::Tuple(_))
            {
                tensor_values(interp, ctx, &args[0], "broadcast_arrays", span)?
            } else {
                args.iter()
                    .map(|value| require_tensor(interp, ctx, value, "broadcast_arrays", span))
                    .collect::<ExecResult<Vec<_>>>()?
            };
            let mut shape = Vec::new();
            for tensor in &tensors {
                shape = match crate::tensor::broadcast_shapes(&shape, &tensor.shape) {
                    Ok(shape) => shape,
                    Err(message) => return interp.err_at(ctx, span, "ShapeError", &message),
                };
            }
            let mut result = Vec::with_capacity(tensors.len());
            for tensor in tensors {
                result.push(tensor_transform_value(
                    interp,
                    ctx,
                    span,
                    crate::tensor_transform::broadcast_to(&tensor, shape.clone()),
                )?);
            }
            Ok(Value::list(result))
        }
        "concatenate" | "concat" | "stack" | "batch" => {
            if args.is_empty() || args.len() > 2 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{name} expects a tensor list and optional axis"),
                );
            }
            let tensors = tensor_values(interp, ctx, &args[0], name, span)?;
            let axis = tensor_axis(interp, ctx, args.get(1), kwargs, Some(0), name, span)?
                .expect("default axis is present");
            let result = if matches!(name, "stack" | "batch") {
                crate::tensor_transform::stack(&tensors, axis)
            } else {
                crate::tensor_transform::concatenate(&tensors, axis)
            };
            tensor_transform_result(interp, ctx, span, result)
        }
        "split" => {
            if args.len() < 2 || args.len() > 3 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "split expects Tensor, section count, and optional axis",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "split", span)?;
            let sections = exact_usize(interp, ctx, &args[1], "split sections", span)?;
            let axis = tensor_axis(interp, ctx, args.get(2), kwargs, Some(0), "split", span)?
                .expect("default axis is present");
            match crate::tensor_transform::split(&tensor, sections, axis) {
                Ok(values) => Ok(Value::list(values)),
                Err(error) => tensor_transform_error(interp, ctx, span, error),
            }
        }
        "slice" => {
            if args.len() < 3 || args.len() > 5 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "slice expects Tensor, start, stop, optional step, and optional axis",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "slice", span)?;
            let start = exact_i64(interp, ctx, &args[1], "slice start", span)?;
            let stop = exact_i64(interp, ctx, &args[2], "slice stop", span)?;
            let mut step = args
                .get(3)
                .map(|value| exact_i64(interp, ctx, value, "slice step", span))
                .transpose()?
                .unwrap_or(1);
            let mut axis = args
                .get(4)
                .map(|value| exact_i64(interp, ctx, value, "slice axis", span))
                .transpose()?
                .unwrap_or(0);
            for (key, value) in kwargs {
                match key.as_str() {
                    "step" if args.len() < 4 => {
                        step = exact_i64(interp, ctx, value, "slice step", span)?
                    }
                    "axis" if args.len() < 5 => {
                        axis = exact_i64(interp, ctx, value, "slice axis", span)?
                    }
                    "step" | "axis" => {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            &format!("slice received duplicate {key}"),
                        )
                    }
                    _ => {
                        return interp.err_at(
                            ctx,
                            span,
                            "TypeError",
                            "slice accepts only step and axis keywords",
                        )
                    }
                }
            }
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::slice(&tensor, start, stop, step, axis),
            )
        }
        "index" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "index expects Tensor and integer index or index list",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "index", span)?;
            let indices = exact_i64_values(interp, ctx, &args[1], "tensor indices", span)?;
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::index(&tensor, &indices),
            )
        }
        "gather" => {
            if args.len() < 2 || args.len() > 3 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "gather expects Tensor, indices, and optional axis",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "gather", span)?;
            let indices = exact_i64_values(interp, ctx, &args[1], "gather indices", span)?;
            let axis = tensor_axis(interp, ctx, args.get(2), kwargs, Some(0), "gather", span)?
                .expect("default axis is present");
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::gather(&tensor, &indices, axis),
            )
        }
        "scatter" => {
            if args.len() < 3 || args.len() > 4 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "scatter expects Tensor, indices, updates, and optional axis",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "scatter", span)?;
            let indices = exact_i64_values(interp, ctx, &args[1], "scatter indices", span)?;
            let updates = require_tensor(interp, ctx, &args[2], "scatter updates", span)?;
            let axis = tensor_axis(interp, ctx, args.get(3), kwargs, Some(0), "scatter", span)?
                .expect("default axis is present");
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::scatter(&tensor, &indices, &updates, axis),
            )
        }
        "einsum" => {
            if args.len() < 2 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "einsum expects a specification and one or two tensors",
                );
            }
            let Value::Str(specification) = &args[0] else {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "einsum specification must be a string",
                );
            };
            let operands = args[1..]
                .iter()
                .map(|value| require_tensor(interp, ctx, value, "einsum", span))
                .collect::<ExecResult<Vec<_>>>()?;
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::einsum(specification, &operands),
            )
        }
        "tensordot" => {
            if args.len() < 2 || args.len() > 3 {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "tensordot expects two tensors and optional axes",
                );
            }
            let left = require_tensor(interp, ctx, &args[0], "tensordot", span)?;
            let right = require_tensor(interp, ctx, &args[1], "tensordot", span)?;
            let mut axes = args
                .get(2)
                .map(|value| exact_usize(interp, ctx, value, "tensordot axes", span))
                .transpose()?
                .unwrap_or(2);
            for (key, value) in kwargs {
                if key != "axes" || args.len() == 3 {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "tensordot accepts one axes value",
                    );
                }
                axes = exact_usize(interp, ctx, value, "tensordot axes", span)?;
            }
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::tensordot(&left, &right, axes),
            )
        }
        "contiguous" => {
            if args.len() != 1 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "contiguous expects exactly one Tensor",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "contiguous", span)?;
            Ok(Value::Tensor(tensor))
        }
        "device" => {
            if args.len() != 1 || !kwargs.is_empty() {
                return interp.err_at(ctx, span, "TypeError", "device expects exactly one Tensor");
            }
            require_tensor(interp, ctx, &args[0], "device", span)?;
            Ok(Value::str("cpu"))
        }
        "to_device" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "to_device expects Tensor and device name",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "to_device", span)?;
            let Value::Str(device) = &args[1] else {
                return interp.err_at(ctx, span, "TypeError", "to_device name must be a string");
            };
            if !matches!(device.as_str(), "cpu" | "auto") {
                return interp.err_at(
                    ctx,
                    span,
                    "UnsupportedError",
                    "the deterministic native tensor backend supports only the CPU device",
                );
            }
            Ok(Value::Tensor(tensor))
        }
        "to_dtype" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    "to_dtype expects Tensor and dtype name",
                );
            }
            let tensor = require_tensor(interp, ctx, &args[0], "to_dtype", span)?;
            let Value::Str(dtype) = &args[1] else {
                return interp.err_at(ctx, span, "TypeError", "to_dtype name must be a string");
            };
            tensor_transform_result(
                interp,
                ctx,
                span,
                crate::tensor_transform::cast(&tensor, dtype),
            )
        }
        _ => unreachable!("tensor transform builtin is registered"),
    }
}

fn tensor_transform_result(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    result: Result<Value, crate::tensor_transform::TensorTransformError>,
) -> ExecResult<Value> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => tensor_transform_error(interp, ctx, span, error),
    }
}

fn tensor_transform_value(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    result: Result<Value, crate::tensor_transform::TensorTransformError>,
) -> ExecResult<Value> {
    tensor_transform_result(interp, ctx, span, result)
}

fn tensor_transform_error(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    error: crate::tensor_transform::TensorTransformError,
) -> ExecResult<Value> {
    let (kind, message) = match error {
        crate::tensor_transform::TensorTransformError::Shape(message) => ("ShapeError", message),
        crate::tensor_transform::TensorTransformError::DType(message) => ("DTypeError", message),
        crate::tensor_transform::TensorTransformError::Index(message) => ("IndexError", message),
        crate::tensor_transform::TensorTransformError::Resource(message) => {
            ("ResourceLimit", message)
        }
        crate::tensor_transform::TensorTransformError::Value(message) => ("ValueError", message),
        crate::tensor_transform::TensorTransformError::Overflow(message) => {
            ("OverflowError", message)
        }
    };
    interp.err_at(ctx, span, kind, &message)
}

fn require_tensor(
    interp: &Interp,
    ctx: &Ctx,
    value: &Value,
    operation: &str,
    span: Span,
) -> ExecResult<Rc<TensorVal>> {
    match value {
        Value::Tensor(tensor) => Ok(tensor.clone()),
        other => interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("{operation} expects a Tensor, got {}", other.type_name()),
        ),
    }
}

fn tensor_values(
    interp: &Interp,
    ctx: &Ctx,
    value: &Value,
    operation: &str,
    span: Span,
) -> ExecResult<Vec<Rc<TensorVal>>> {
    let values = match value {
        Value::List(values) => values.borrow().clone(),
        Value::Tuple(values) => values.to_vec(),
        other => {
            return interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!(
                    "{operation} expects a list of tensors, got {}",
                    other.type_name()
                ),
            )
        }
    };
    values
        .iter()
        .map(|value| require_tensor(interp, ctx, value, operation, span))
        .collect()
}

fn tensor_axis(
    interp: &Interp,
    ctx: &Ctx,
    positional: Option<&Value>,
    kwargs: &[(String, Value)],
    default: Option<i64>,
    operation: &str,
    span: Span,
) -> ExecResult<Option<i64>> {
    let mut axis = positional
        .map(|value| exact_i64(interp, ctx, value, &format!("{operation} axis"), span))
        .transpose()?
        .or(default);
    for (key, value) in kwargs {
        if key != "axis" || positional.is_some() {
            return interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!("{operation} accepts one axis value"),
            );
        }
        axis = Some(exact_i64(
            interp,
            ctx,
            value,
            &format!("{operation} axis"),
            span,
        )?);
    }
    Ok(axis)
}

fn exact_i64(
    interp: &Interp,
    ctx: &Ctx,
    value: &Value,
    label: &str,
    span: Span,
) -> ExecResult<i64> {
    value.as_i64_exact().map_or_else(
        || {
            interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!("{label} must be an exact i64 integer"),
            )
        },
        Ok,
    )
}

fn exact_usize(
    interp: &Interp,
    ctx: &Ctx,
    value: &Value,
    label: &str,
    span: Span,
) -> ExecResult<usize> {
    value
        .as_u64_exact()
        .and_then(|value| usize::try_from(value).ok())
        .map_or_else(
            || {
                interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("{label} must be an exact nonnegative integer"),
                )
            },
            Ok,
        )
}

fn exact_i64_values(
    interp: &Interp,
    ctx: &Ctx,
    value: &Value,
    label: &str,
    span: Span,
) -> ExecResult<Vec<i64>> {
    let values = match value {
        Value::List(values) => values.borrow().clone(),
        Value::Tuple(values) => values.to_vec(),
        scalar => vec![scalar.clone()],
    };
    values
        .iter()
        .map(|value| exact_i64(interp, ctx, value, label, span))
        .collect()
}

fn tensor_where(
    interp: &Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    if args.len() != 3 || !kwargs.is_empty() {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            "where expects condition, when_true, when_false",
        );
    }
    let mut tensors = Vec::with_capacity(3);
    for value in args {
        match crate::tensor::coerce_tensor(value) {
            Ok(tensor) => tensors.push(tensor),
            Err(error) => return interp.tensor_build_error(ctx, span, error),
        }
    }
    match crate::tensor::where_tensor(&tensors[0], &tensors[1], &tensors[2]) {
        Ok((shape, TensorData::F64(data))) => Ok(crate::tensor::tensor(shape, data)),
        Ok((shape, TensorData::Bool(data))) => Ok(crate::tensor::bool_tensor(shape, data)),
        Ok((shape, TensorData::Complex(data))) => Ok(crate::tensor::complex_tensor(shape, data)),
        Err(crate::tensor::BroadcastError::Shape(message)) => {
            interp.err_at(ctx, span, "ShapeError", &message)
        }
        Err(crate::tensor::BroadcastError::DType(message)) => {
            interp.err_at(ctx, span, "DTypeError", &message)
        }
        Err(crate::tensor::BroadcastError::Resource(message)) => {
            interp.err_at(ctx, span, "ResourceLimit", &message)
        }
        Err(crate::tensor::BroadcastError::Element(never)) => match never {},
    }
}

/// Build a filled tensor from one exact nonnegative shape argument.
fn fill_tensor(
    interp: &mut Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    value: f64,
    span: Span,
) -> ExecResult<Value> {
    if !kwargs.is_empty() || args.len() != 1 {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            "tensor fill expects exactly one shape",
        );
    }
    let (shape, elements) = parse_tensor_shape(interp, ctx, &args[0], span)?;
    Ok(crate::tensor::tensor(shape, vec![value; elements]))
}

fn eye_tensor(
    interp: &mut Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    if !kwargs.is_empty() || args.len() != 1 {
        return interp.err_at(ctx, span, "TypeError", "eye expects exactly one dimension");
    }
    let size = exact_dimension(interp, ctx, &args[0], 0, span)?;
    let elements = checked_tensor_elements(interp, ctx, &[size, size], span)?;
    let mut data = vec![0.0; elements];
    for index in 0..size {
        data[index * size + index] = 1.0;
    }
    Ok(crate::tensor::tensor(vec![size, size], data))
}

fn arange_tensor(
    interp: &mut Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
) -> ExecResult<Value> {
    if !kwargs.is_empty() || args.len() != 1 {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            "arange expects exactly one integer stop",
        );
    }
    let stop = match &args[0] {
        Value::Int(value) => BigInt::from(*value),
        Value::BigInt(value) => (**value).clone(),
        Value::Rational(value) if value.denom().is_one() => value.numer().clone(),
        other => {
            return interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!(
                    "arange stop must be an exact integer, got {}",
                    other.type_name()
                ),
            )
        }
    };
    let length = if stop.is_negative() {
        0
    } else {
        let Some(length) = stop.to_usize() else {
            return interp.err_at(ctx, span, "ResourceLimit", "arange stop exceeds usize");
        };
        if length > MAX_TENSOR_ELEMENTS {
            return interp.err_at(
                ctx,
                span,
                "ResourceLimit",
                &format!("arange exceeds the {MAX_TENSOR_ELEMENTS}-element limit"),
            );
        }
        length
    };
    Ok(crate::tensor::tensor(
        vec![length],
        (0..length).map(|value| value as f64).collect(),
    ))
}

fn parse_tensor_shape(
    interp: &mut Interp,
    ctx: &Ctx,
    value: &Value,
    span: Span,
) -> ExecResult<(Vec<usize>, usize)> {
    let values = match value {
        Value::List(values) => values.borrow().clone(),
        Value::Tuple(values) => values.to_vec(),
        scalar => vec![scalar.clone()],
    };
    if values.len() > MAX_TENSOR_RANK {
        return interp.err_at(
            ctx,
            span,
            "ResourceLimit",
            &format!("tensor rank exceeds the {MAX_TENSOR_RANK}-dimension limit"),
        );
    }
    let mut shape = Vec::with_capacity(values.len());
    for (index, value) in values.iter().enumerate() {
        shape.push(exact_dimension(interp, ctx, value, index, span)?);
    }
    let elements = checked_tensor_elements(interp, ctx, &shape, span)?;
    Ok((shape, elements))
}

fn exact_dimension(
    interp: &mut Interp,
    ctx: &Ctx,
    value: &Value,
    index: usize,
    span: Span,
) -> ExecResult<usize> {
    let integer = match value {
        Value::Int(value) => BigInt::from(*value),
        Value::BigInt(value) => (**value).clone(),
        Value::Rational(value) if value.denom().is_one() => value.numer().clone(),
        other => {
            return interp.err_at(
                ctx,
                span,
                "ShapeError",
                &format!(
                    "tensor dimension {index} must be an exact integer, got {}",
                    other.type_name()
                ),
            )
        }
    };
    if integer.is_negative() {
        return interp.err_at(
            ctx,
            span,
            "ShapeError",
            &format!("tensor dimension {index} cannot be negative"),
        );
    }
    integer.to_usize().ok_or_else(|| {
        interp.flow_err(
            ctx,
            span,
            "ResourceLimit",
            &format!("tensor dimension {index} exceeds usize"),
        )
    })
}

fn checked_tensor_elements(
    interp: &mut Interp,
    ctx: &Ctx,
    shape: &[usize],
    span: Span,
) -> ExecResult<usize> {
    match crate::tensor::checked_numel(shape) {
        Ok(elements) => Ok(elements),
        Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error),
    }
}

/// Unary elementwise kernels by public spelling — the authoritative runtime
/// dispatch table for `math.<name>(x)` (§5.32). `native_registry` mirrors every
/// spelling here; the registry consistency tests enforce both directions, so a
/// new entry must land in BOTH tables (the test fails loudly otherwise).
pub(crate) const UNARY_MATH_KERNELS: &[(&str, fn(f64) -> f64)] = &[
    ("cos", f64::cos),
    ("sin", f64::sin),
    ("tan", f64::tan),
    ("acos", f64::acos),
    ("asin", f64::asin),
    ("atan", f64::atan),
    ("cosh", f64::cosh),
    ("sinh", f64::sinh),
    ("tanh", f64::tanh),
    ("acosh", f64::acosh),
    ("asinh", f64::asinh),
    ("atanh", f64::atanh),
    ("exp", f64::exp),
    ("exp2", f64::exp2),
    ("expm1", f64::exp_m1),
    ("ln", f64::ln),
    ("log", f64::ln),
    ("log2", f64::log2),
    ("log10", f64::log10),
    ("log1p", f64::ln_1p),
    ("sqrt", f64::sqrt),
    ("cbrt", f64::cbrt),
    ("abs", f64::abs),
    ("fabs", f64::abs),
    ("fract", f64::fract),
    ("degrees", f64::to_degrees),
    ("rad2deg", f64::to_degrees),
    ("radians", f64::to_radians),
    ("deg2rad", f64::to_radians),
    ("recip", f64::recip),
    ("sign", f64::signum),
    ("sgn", f64::signum),
    ("erf", libm::erf),
    ("erfc", libm::erfc),
    ("gamma", libm::tgamma),
    ("lgamma", libm::lgamma),
];

/// Whether `math.<func>` with `argc` arguments rejects a quantity argument
/// with the shared DimensionError (D155): every scientific member except the
/// one-argument kernels, which `domains::math_unary` handles (`sqrt` halves
/// exponents; the rest need a dimensionless value). The checker reuses it.
pub(crate) fn math_rejects_quantity(func: &str, argc: usize) -> bool {
    let integer = is_integer_math_fn(func) || is_integer_round_fn(func);
    let scientific = integer || math_fn(func).is_some() || math_binary_fn(func).is_some();
    let unary = math_fn(func).is_some() && argc == 1 && !integer;
    scientific && !unary
}

/// Rust std elementwise math functions by name.
fn math_fn(name: &str) -> Option<fn(f64) -> f64> {
    UNARY_MATH_KERNELS
        .iter()
        .find(|(spelling, _)| *spelling == name)
        .map(|(_, kernel)| *kernel)
}

/// Binary scientific kernels by public spelling (scalar broadcast; identical
/// tensor shapes otherwise). The dispatcher owns domain checks. `log` also
/// appears in the unary table: one argument is `ln`, two are `log(x, base)`.
pub(crate) const BINARY_MATH_KERNELS: &[(&str, fn(f64, f64) -> f64)] = &[
    ("atan2", f64::atan2),
    ("hypot", f64::hypot),
    ("copysign", f64::copysign),
    ("pow", f64::powf),
    ("fmod", libm::fmod),
    ("remainder", libm::remainder),
    ("nextafter", libm::nextafter),
    ("log", f64::log),
];

/// Binary scientific functions use NumPy trailing-axis broadcast. The
/// dispatcher owns domain checks.
fn math_binary_fn(name: &str) -> Option<fn(f64, f64) -> f64> {
    BINARY_MATH_KERNELS
        .iter()
        .find(|(spelling, _)| *spelling == name)
        .map(|(_, kernel)| *kernel)
}

/// Scalar-exact integer rounding family (`math.floor(x)` returns a checked
/// integer for scalar input and an elementwise f64 tensor for tensor input).
pub(crate) const INTEGER_ROUND_NAMES: &[&str] = &["floor", "ceil", "trunc", "round"];

fn is_integer_round_fn(name: &str) -> bool {
    INTEGER_ROUND_NAMES.contains(&name)
}

fn call_integer_round(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    keyword_count: usize,
    span: Span,
) -> ExecResult<Value> {
    if keyword_count != 0 {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("{name} does not accept keyword arguments"),
        );
    }
    if args.len() != 1 {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("{name} expects exactly one argument, got {}", args.len()),
        );
    }
    let round = match name {
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "trunc" => f64::trunc,
        "round" => f64::round_ties_even,
        _ => unreachable!("integer rounding dispatcher checked the function name"),
    };
    match &args[0] {
        Value::Int(value) => Ok(Value::Int(*value)),
        Value::BigInt(value) => Ok(Value::BigInt(value.clone())),
        Value::Rational(value) => {
            let rounded = round_rational_integer(value, name);
            match Value::integer(rounded) {
                Ok(value) => Ok(value),
                Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
            }
        }
        Value::Float(value) => {
            if value.is_nan() {
                return interp.err_at(ctx, span, "DomainError", "cannot convert NaN to integer");
            }
            if !value.is_finite() {
                return interp.err_at(
                    ctx,
                    span,
                    "OverflowError",
                    "cannot convert infinity to integer",
                );
            }
            let rounded = round(*value);
            const I64_UPPER_EXCLUSIVE: f64 = 9_223_372_036_854_775_808.0;
            if rounded < i64::MIN as f64 || rounded >= I64_UPPER_EXCLUSIVE {
                return interp.err_at(
                    ctx,
                    span,
                    "OverflowError",
                    &format!("{name} result is outside the i64 domain"),
                );
            }
            Ok(Value::Int(rounded as i64))
        }
        Value::Tensor(_) | Value::Embedding(_) => {
            let tensor = match crate::tensor::coerce_tensor(&args[0]) {
                Ok(tensor) => tensor,
                Err(error) => return interp.tensor_build_error(ctx, span, error),
            };
            let Some(data) = tensor.f64s() else {
                return interp.err_at(
                    ctx,
                    span,
                    "DTypeError",
                    &format!("{name} requires an f64 tensor"),
                );
            };
            Ok(crate::tensor::tensor(
                tensor.shape.clone(),
                data.iter().copied().map(round).collect(),
            ))
        }
        value => interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!(
                "{name} expects a number or tensor, got {}",
                value.type_name()
            ),
        ),
    }
}

fn round_rational_integer(value: &BigRational, name: &str) -> BigInt {
    let numerator = value.numer();
    let denominator = value.denom();
    let truncated = numerator / denominator;
    let remainder = numerator % denominator;
    match name {
        "floor" if numerator.is_negative() && !remainder.is_zero() => truncated - 1,
        "ceil" if numerator.is_positive() && !remainder.is_zero() => truncated + 1,
        "round" => {
            let floor = if numerator.is_negative() && !remainder.is_zero() {
                truncated - 1
            } else {
                truncated
            };
            let distance = numerator - &floor * denominator;
            match (&distance * BigInt::from(2)).cmp(denominator) {
                std::cmp::Ordering::Less => floor,
                std::cmp::Ordering::Greater => floor + 1,
                std::cmp::Ordering::Equal if (&floor & BigInt::one()).is_zero() => floor,
                std::cmp::Ordering::Equal => floor + 1,
            }
        }
        _ => truncated,
    }
}

fn call_binary_math(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    span: Span,
) -> ExecResult<Value> {
    if args.len() != 2 {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!(
                "math.{name} expects exactly two arguments, got {}",
                args.len()
            ),
        );
    }
    let function = math_binary_fn(name).unwrap();
    let left_tensor = match math_tensor(&args[0]) {
        Ok(tensor) => tensor,
        Err(error) => return interp.tensor_build_error(ctx, span, error),
    };
    let right_tensor = match math_tensor(&args[1]) {
        Ok(tensor) => tensor,
        Err(error) => return interp.tensor_build_error(ctx, span, error),
    };
    match (left_tensor, right_tensor) {
        (Some(left), Some(right)) => {
            match crate::tensor::broadcast_binary_f64(&left, &right, |index, a, b| {
                checked_binary_math(interp, ctx, name, a, b, function, Some(index), span)
            }) {
                Ok((shape, output)) => Ok(crate::tensor::tensor(shape, output)),
                Err(crate::tensor::BroadcastError::Shape(message)) => {
                    interp.err_at(ctx, span, "ShapeError", &format!("math.{name}: {message}"))
                }
                Err(crate::tensor::BroadcastError::DType(message)) => {
                    interp.err_at(ctx, span, "DTypeError", &message)
                }
                Err(crate::tensor::BroadcastError::Resource(message)) => {
                    interp.err_at(ctx, span, "ResourceLimit", &message)
                }
                Err(crate::tensor::BroadcastError::Element(error)) => Err(error),
            }
        }
        (Some(tensor), None) => {
            let Some(scalar) = args[1].as_f64() else {
                return binary_math_type_error(interp, ctx, name, &args[1], span);
            };
            let Some(data) = tensor.f64s() else {
                return interp.err_at(
                    ctx,
                    span,
                    "DTypeError",
                    &format!("math.{name} requires f64 tensors"),
                );
            };
            let mut output = Vec::with_capacity(data.len());
            for (index, value) in data.iter().copied().enumerate() {
                output.push(checked_binary_math(
                    interp,
                    ctx,
                    name,
                    value,
                    scalar,
                    function,
                    Some(index),
                    span,
                )?);
            }
            Ok(crate::tensor::tensor(tensor.shape.clone(), output))
        }
        (None, Some(tensor)) => {
            let Some(scalar) = args[0].as_f64() else {
                return binary_math_type_error(interp, ctx, name, &args[0], span);
            };
            let Some(data) = tensor.f64s() else {
                return interp.err_at(
                    ctx,
                    span,
                    "DTypeError",
                    &format!("math.{name} requires f64 tensors"),
                );
            };
            let mut output = Vec::with_capacity(data.len());
            for (index, value) in data.iter().copied().enumerate() {
                output.push(checked_binary_math(
                    interp,
                    ctx,
                    name,
                    scalar,
                    value,
                    function,
                    Some(index),
                    span,
                )?);
            }
            Ok(crate::tensor::tensor(tensor.shape.clone(), output))
        }
        (None, None) => {
            let (Some(left), Some(right)) = (args[0].as_f64(), args[1].as_f64()) else {
                let invalid = if args[0].as_f64().is_none() {
                    &args[0]
                } else {
                    &args[1]
                };
                return binary_math_type_error(interp, ctx, name, invalid, span);
            };
            checked_binary_math(interp, ctx, name, left, right, function, None, span)
                .map(Value::Float)
        }
    }
}

fn math_tensor(value: &Value) -> Result<Option<Rc<TensorVal>>, crate::tensor::TensorBuildError> {
    matches!(value, Value::Tensor(_) | Value::Embedding(_))
        .then(|| crate::tensor::coerce_tensor(value))
        .transpose()
}

fn binary_math_type_error<T>(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    value: &Value,
    span: Span,
) -> ExecResult<T> {
    interp.err_at(
        ctx,
        span,
        "TypeError",
        &format!(
            "math.{name} expects numbers or tensors, got {}",
            value.type_name()
        ),
    )
}

fn checked_binary_math(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    left: f64,
    right: f64,
    function: fn(f64, f64) -> f64,
    index: Option<usize>,
    span: Span,
) -> ExecResult<f64> {
    if matches!(name, "fmod" | "remainder") && right == 0.0 {
        let location = index
            .map(|index| format!(" at tensor element {index}"))
            .unwrap_or_default();
        return interp.err_at(
            ctx,
            span,
            "DivisionByZero",
            &format!("math.{name} divisor is zero{location}"),
        );
    }
    if name == "log" && (left <= 0.0 || right <= 0.0 || right == 1.0) {
        return binary_math_domain_error(interp, ctx, name, left, right, index, span);
    }
    let result = function(left, right);
    if (left.is_finite() && right.is_finite() && !result.is_finite())
        || (!left.is_nan() && !right.is_nan() && result.is_nan())
    {
        return binary_math_domain_error(interp, ctx, name, left, right, index, span);
    }
    Ok(result)
}

fn binary_math_domain_error<T>(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    left: f64,
    right: f64,
    index: Option<usize>,
    span: Span,
) -> ExecResult<T> {
    let location = index
        .map(|index| format!(" tensor element {index}"))
        .unwrap_or_default();
    interp.err_at(
        ctx,
        span,
        "DomainError",
        &format!("math domain error: math.{name}{location} ({left}, {right})"),
    )
}

/// Checked-i64 integer family (`math.factorial(n)`, …): loud domain/overflow
/// failures, never silent wraparound.
pub(crate) const INTEGER_MATH_NAMES: &[&str] =
    &["factorial", "comb", "perm", "gcd", "lcm", "isqrt"];

fn is_integer_math_fn(name: &str) -> bool {
    INTEGER_MATH_NAMES.contains(&name)
}

fn call_integer_math(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    args: &[Value],
    span: Span,
) -> ExecResult<Value> {
    let expected = match name {
        "factorial" | "isqrt" => Some((1, 1, "exactly one argument")),
        "comb" => Some((2, 2, "exactly two arguments")),
        "perm" => Some((1, 2, "one or two arguments")),
        "gcd" | "lcm" => None,
        _ => unreachable!("integer math dispatcher checked the function name"),
    };
    if let Some((min, max, wording)) = expected {
        if args.len() < min || args.len() > max {
            return interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!("math.{name} expects {wording}, got {}", args.len()),
            );
        }
    }
    let mut integers = Vec::with_capacity(args.len());
    for (index, value) in args.iter().enumerate() {
        let Value::Int(value) = value else {
            return interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!(
                    "math.{name} argument {index} must be int, got {}",
                    value.type_name()
                ),
            );
        };
        integers.push(*value);
    }
    let result = match name {
        "factorial" => checked_factorial(integers[0]),
        "comb" => checked_comb(integers[0], integers[1]),
        "perm" => checked_perm(integers[0], integers.get(1).copied()),
        "gcd" => checked_gcd(&integers),
        "lcm" => checked_lcm(&integers),
        "isqrt" => checked_isqrt(integers[0]),
        _ => unreachable!("integer math dispatcher checked the function name"),
    };
    match result {
        Ok(value) => Ok(Value::Int(value)),
        Err(IntegerMathError::Domain) => interp.err_at(
            ctx,
            span,
            "DomainError",
            &format!("math domain error: math.{name}"),
        ),
        Err(IntegerMathError::Overflow) => interp.err_at(
            ctx,
            span,
            "OverflowError",
            &format!("math.{name} result is outside the i64 domain"),
        ),
    }
}

#[derive(Clone, Copy)]
enum IntegerMathError {
    Domain,
    Overflow,
}

fn checked_factorial(value: i64) -> Result<i64, IntegerMathError> {
    if value < 0 {
        return Err(IntegerMathError::Domain);
    }
    if value > 20 {
        return Err(IntegerMathError::Overflow);
    }
    (2..=value).try_fold(1_i64, |result, factor| {
        result.checked_mul(factor).ok_or(IntegerMathError::Overflow)
    })
}

fn checked_comb(n: i64, k: i64) -> Result<i64, IntegerMathError> {
    if n < 0 || k < 0 {
        return Err(IntegerMathError::Domain);
    }
    if k > n {
        return Ok(0);
    }
    let k = k.min(n - k);
    if k > 33 {
        return Err(IntegerMathError::Overflow);
    }
    let mut result = 1_u64;
    for divisor in 1..=k as u64 {
        let numerator = (n - k) as u64 + divisor;
        let common = gcd_u64(result, divisor);
        let reduced_divisor = divisor / common;
        assert_eq!(numerator % reduced_divisor, 0);
        let factor = numerator / reduced_divisor;
        result = (result / common)
            .checked_mul(factor)
            .filter(|value| *value <= i64::MAX as u64)
            .ok_or(IntegerMathError::Overflow)?;
    }
    Ok(result as i64)
}

fn checked_perm(n: i64, k: Option<i64>) -> Result<i64, IntegerMathError> {
    let k = k.unwrap_or(n);
    if n < 0 || k < 0 {
        return Err(IntegerMathError::Domain);
    }
    if k > n {
        return Ok(0);
    }
    if k > 20 {
        return Err(IntegerMathError::Overflow);
    }
    (0..k).try_fold(1_i64, |result, offset| {
        result
            .checked_mul(n - offset)
            .ok_or(IntegerMathError::Overflow)
    })
}

fn checked_gcd(values: &[i64]) -> Result<i64, IntegerMathError> {
    let result = values
        .iter()
        .fold(0_u64, |result, value| gcd_u64(result, value.unsigned_abs()));
    i64::try_from(result).map_err(|_| IntegerMathError::Overflow)
}

fn checked_lcm(values: &[i64]) -> Result<i64, IntegerMathError> {
    if values.iter().any(|value| *value == 0) {
        return Ok(0);
    }
    let mut result = 1_u64;
    for value in values {
        let value = value.unsigned_abs();
        result = (result / gcd_u64(result, value))
            .checked_mul(value)
            .filter(|value| *value <= i64::MAX as u64)
            .ok_or(IntegerMathError::Overflow)?;
    }
    Ok(result as i64)
}

fn checked_isqrt(value: i64) -> Result<i64, IntegerMathError> {
    if value < 0 {
        return Err(IntegerMathError::Domain);
    }
    let value = value as u64;
    let mut low = 0_u64;
    let mut high = value.min(3_037_000_499);
    let mut root = 0_u64;
    while low <= high {
        let middle = low + (high - low) / 2;
        if middle == 0 || middle <= value / middle {
            root = middle;
            low = middle + 1;
        } else {
            high = middle - 1;
        }
    }
    Ok(root as i64)
}

fn gcd_u64(mut left: u64, mut right: u64) -> u64 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

fn seq_len(v: Option<&Value>) -> usize {
    match v {
        Some(Value::List(l)) => l.borrow().len(),
        Some(Value::Dict(d)) => d.borrow().len(),
        Some(Value::Tuple(t)) => t.len(),
        Some(Value::Str(s)) => s.chars().count(),
        Some(Value::FiniteSet(set)) => set.len(),
        Some(Value::Embedding(e)) => e.len(),
        _ => 0,
    }
}

fn as_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::List(l)) => l.borrow().clone(),
        Some(Value::Tuple(t)) => t.to_vec(),
        Some(Value::Bytes(b)) => b.iter().map(|byte| Value::Int(i64::from(*byte))).collect(),
        Some(Value::Tensor(t)) => t.flat_values(),
        Some(Value::FiniteSet(set)) => set.values().cloned().collect(),
        Some(other) => vec![other.clone()],
        None => Vec::new(),
    }
}

/// The orderable kind of a homogeneous sequence, for `sorted`/`min`/`max`.
#[derive(PartialEq, Clone, Copy)]
enum OrdKind {
    Empty,
    Numeric,
    Bool,
    Text,
}

/// The stable permutation that orders `keys` (ascending, or descending with
/// `reverse` while keeping equal keys in input order, as Python does), or a
/// typed error for keys that do not order against each other. Quantities
/// order by SI value within one dimension (§5.55).
fn sort_order(keys: &[Value], reverse: bool) -> Result<Vec<usize>, (String, String)> {
    use std::cmp::Ordering;
    let compare: Box<dyn Fn(&Value, &Value) -> Ordering> =
        if let Some(first) = keys.iter().find(|value| is_quantity(value)) {
            for key in keys {
                if let Some(Err(error)) = crate::domains::compare(key, first) {
                    return Err((error.kind.to_string(), error.message));
                }
            }
            Box::new(|a, b| match crate::domains::compare(a, b) {
                Some(Ok(ordering)) => ordering,
                _ => Ordering::Equal,
            })
        } else {
            match classify_order(keys) {
                Ok(OrdKind::Text) => Box::new(|a, b| str_ref(a).cmp(&str_ref(b))),
                Ok(OrdKind::Bool) => Box::new(|a, b| a.truthy().cmp(&b.truthy())),
                Ok(_) => Box::new(|a, b| a.numeric_cmp(b).unwrap_or(Ordering::Equal)),
                Err((x, y)) => {
                    return Err((
                        "TypeError".into(),
                        format!("'<' not supported between instances of '{x}' and '{y}'"),
                    ))
                }
            }
        };
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by(|&i, &j| {
        let ordering = compare(&keys[i], &keys[j]);
        if reverse {
            ordering.reverse()
        } else {
            ordering
        }
    });
    Ok(order)
}

/// Classify a sequence's element kind, or report the first incomparable pair —
/// numbers and strings don't order against each other (as in Python).
fn classify_order(items: &[Value]) -> Result<OrdKind, (String, String)> {
    let mut kind: Option<OrdKind> = None;
    for v in items {
        let k = match v {
            Value::Int(_)
            | Value::BigInt(_)
            | Value::Rational(_)
            | Value::Float(_)
            | Value::Sim(_) => OrdKind::Numeric,
            Value::Bool(_) => OrdKind::Bool,
            Value::Str(_) => OrdKind::Text,
            other => return Err(("orderable value".into(), other.type_name())),
        };
        match kind {
            None => kind = Some(k),
            Some(existing) if existing != k => {
                return Err((kind_name(existing), kind_name(k)));
            }
            _ => {}
        }
    }
    Ok(kind.unwrap_or(OrdKind::Empty))
}

fn kind_name(k: OrdKind) -> String {
    match k {
        OrdKind::Numeric => "number".into(),
        OrdKind::Bool => "bool".into(),
        OrdKind::Text => "str".into(),
        OrdKind::Empty => "empty".into(),
    }
}

fn str_ref(v: &Value) -> String {
    match v {
        Value::Str(s) => (**s).clone(),
        _ => String::new(),
    }
}

/// `min`/`max` over a list or explicit args: raises on empty (like Python) and
/// on mixed/unorderable types; orders numbers numerically and strings lexically.
fn min_max(
    interp: &mut Interp,
    ctx: &Ctx,
    args: &[Value],
    kwargs: &[(String, Value)],
    span: Span,
    want_max: bool,
) -> ExecResult<Value> {
    if let [Value::Tensor(tensor)] = args {
        return tensor_reduction(
            interp,
            ctx,
            tensor,
            kwargs,
            if want_max {
                crate::tensor::TensorReduction::Max
            } else {
                crate::tensor::TensorReduction::Min
            },
            span,
        );
    }
    if !kwargs.is_empty() {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            "min/max keywords require one Tensor",
        );
    }
    let items: Vec<Value> = if args.len() == 1 {
        as_list(args.first())
    } else {
        args.to_vec()
    };
    // Quantities order by SI value within one dimension (§5.55).
    if items.iter().any(is_quantity) {
        let mut best = items[0].clone();
        for item in &items[1..] {
            match crate::domains::compare(item, &best) {
                Some(Ok(ordering)) => {
                    if (want_max && ordering.is_gt()) || (!want_max && ordering.is_lt()) {
                        best = item.clone();
                    }
                }
                Some(Err(error)) => return interp.err_at(ctx, span, error.kind, &error.message),
                None => {
                    // Neither operand is a quantity: compare against a quantity
                    // of the sequence for the shared mixed-operand error.
                    let quantity = items
                        .iter()
                        .find(|value| is_quantity(value))
                        .unwrap_or(item);
                    let error = match crate::domains::compare(item, quantity) {
                        Some(Err(error)) => error,
                        _ => crate::domains::DomainOpError::new(
                            "TypeError",
                            format!("cannot compare a quantity with {}", item.type_name()),
                        ),
                    };
                    return interp.err_at(ctx, span, error.kind, &error.message);
                }
            }
        }
        return Ok(best);
    }
    match classify_order(&items) {
        Ok(OrdKind::Empty) => interp.err_at(
            ctx,
            span,
            "ValueError",
            &format!(
                "{}() arg is an empty sequence",
                if want_max { "max" } else { "min" }
            ),
        ),
        Ok(OrdKind::Text) => {
            let best = items.iter().cloned().reduce(|a, b| {
                let take_b = if want_max {
                    str_ref(&b) > str_ref(&a)
                } else {
                    str_ref(&b) < str_ref(&a)
                };
                if take_b {
                    b
                } else {
                    a
                }
            });
            Ok(best.unwrap_or(Value::None))
        }
        Ok(OrdKind::Bool) => {
            let best = items.iter().cloned().reduce(|left, right| {
                let take_right = right.truthy() == want_max && left.truthy() != want_max;
                if take_right {
                    right
                } else {
                    left
                }
            });
            Ok(best.unwrap_or(Value::None))
        }
        Ok(OrdKind::Numeric) => {
            let best = items.iter().cloned().reduce(|left, right| {
                let take_right = match right.numeric_cmp(&left) {
                    Some(ordering) if want_max => ordering.is_gt(),
                    Some(ordering) => ordering.is_lt(),
                    None => false,
                };
                if take_right {
                    right
                } else {
                    left
                }
            });
            Ok(best.unwrap_or(Value::None))
        }
        Err((x, y)) => interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("'<' not supported between instances of '{x}' and '{y}'"),
        ),
    }
}

/// Deterministic mock completion for `generate`/`generate_stream` when no real
/// model is configured — a labelled, prompt-derived reply so streaming is
/// demonstrable and tests are stable without a model.
pub(crate) fn deterministic_completion(prompt: &str) -> String {
    let head: Vec<&str> = prompt.split_whitespace().take(12).collect();
    format!("(deterministic) Acknowledged: {}", head.join(" "))
}

fn check_exact_sum_limit(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    value: &BigRational,
) -> ExecResult<()> {
    match Value::check_rational(value) {
        Ok(()) => Ok(()),
        Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
    }
}

fn cast_float(v: Option<&Value>) -> Result<f64, String> {
    match v {
        // A string converts by trimming + parsing (`float("3.14")` == 3.14) —
        // the raw `as_f64` on a Str returns None and must never silently give 0.
        Some(Value::Str(s)) => s
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("invalid float literal '{}'", s.trim())),
        Some(other) => other
            .as_f64()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("cannot convert {} to finite float", other.type_name())),
        None => Ok(0.0),
    }
}

fn call_float_cast(
    interp: &Interp,
    ctx: &Ctx,
    name: &str,
    value: Option<&Value>,
    span: Span,
) -> ExecResult<Value> {
    let value = match cast_float(value) {
        Ok(value) => value,
        Err(error) => return interp.err_at(ctx, span, "ValueError", &error),
    };
    let value = match name {
        "f32" => crate::numfmt::to_f32(value),
        "f16" => crate::numfmt::to_f16(value),
        "bf16" => crate::numfmt::to_bf16(value),
        "f8" => crate::numfmt::to_f8_e4m3(value),
        _ => value,
    };
    Ok(Value::Float(value))
}

fn cast_integer(v: Option<&Value>) -> Result<BigInt, String> {
    match v {
        Some(Value::Int(value)) => Ok(BigInt::from(*value)),
        Some(Value::BigInt(value)) => Ok((**value).clone()),
        Some(Value::Rational(value)) => Ok(value.numer() / value.denom()),
        Some(Value::Float(value)) if value.is_finite() => BigInt::from_f64(value.trunc())
            .ok_or_else(|| "float is outside the exact-integer resource domain".to_string()),
        Some(Value::Float(_)) => Err("cannot convert a non-finite float to int".into()),
        Some(Value::Bool(value)) => Ok(BigInt::from(*value)),
        Some(Value::Str(value)) => Value::parse_integer(value.trim())?
            .as_bigint()
            .ok_or_else(|| "integer parser produced a non-integer".to_string()),
        Some(value) => Err(format!("cannot convert {} to int", value.type_name())),
        None => Ok(BigInt::from(0)),
    }
}

fn cast_exact_integer(value: Option<&Value>) -> Result<BigInt, String> {
    match value {
        Some(Value::Int(value)) => Ok(BigInt::from(*value)),
        Some(Value::BigInt(value)) => Ok((**value).clone()),
        Some(Value::Rational(value)) if value.denom().is_one() => Ok(value.numer().clone()),
        Some(Value::Rational(_)) => Err("rational value is not an integer".into()),
        Some(Value::Float(value)) if value.is_finite() && value.fract() == 0.0 => {
            BigInt::from_f64(*value)
                .ok_or_else(|| "float is outside the exact-integer resource domain".to_string())
        }
        Some(Value::Float(_)) => Err("float value is not a finite integer".into()),
        Some(Value::Str(value)) => Value::parse_integer(value.trim())?
            .as_bigint()
            .ok_or_else(|| "integer parser produced a non-integer".to_string()),
        Some(value) => Err(format!(
            "cannot convert {} to an exact integer",
            value.type_name()
        )),
        None => Err("exact integer conversion expects one value".into()),
    }
}

fn narrow_integer(value: BigInt, bits: u32, signed: bool) -> Value {
    let modulus = BigInt::one() << bits;
    let mut narrowed = ((value % &modulus) + &modulus) % &modulus;
    if signed {
        let sign_bit = BigInt::one() << (bits - 1);
        if narrowed >= sign_bit {
            narrowed -= modulus;
        }
    }
    Value::integer(narrowed).expect("a fixed-width integer fits the exact-integer ceiling")
}

fn score_of(v: &Value) -> f64 {
    match v {
        Value::Struct(s) => s
            .fields
            .borrow()
            .get("score")
            .and_then(|x| x.as_f64())
            .unwrap_or(0.0),
        other => other.as_f64().unwrap_or(0.0),
    }
}

/// The `.id` field as an integer (for a stable sort tie-break); large sentinel
/// when absent so id-less items keep their relative order under equal scores.
fn id_of(v: &Value) -> i64 {
    match v {
        Value::Struct(s) => s
            .fields
            .borrow()
            .get("id")
            .and_then(|x| x.as_f64())
            .map(|f| f as i64)
            .unwrap_or(i64::MAX),
        _ => i64::MAX,
    }
}

#[cfg(test)]
mod http_security_tests {
    use super::{build_http_response, parse_http_head};

    #[test]
    fn request_framing_is_bounded_and_unambiguous() {
        assert!(parse_http_head("POST / HTTP/1.1\r\nContent-Length: 8388609").is_err());
        assert!(
            parse_http_head("POST / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 1").is_err()
        );
        assert!(parse_http_head("POST / HTTP/1.1\r\nTransfer-Encoding: chunked").is_err());
    }

    #[test]
    fn response_headers_cannot_split_or_override_framing() {
        assert!(build_http_response(200, "text/plain\r\nX-Injected: yes", &[], b"").is_err());
        assert!(build_http_response(
            200,
            "text/plain",
            &[("X-Test".into(), "ok\r\nX-Injected: yes".into())],
            b""
        )
        .is_err());
        assert!(build_http_response(
            200,
            "text/plain",
            &[("Content-Length".into(), "0".into())],
            b"body"
        )
        .is_err());
    }

    #[test]
    fn binary_bodies_survive_framing_intact() {
        // A PDF header is not valid UTF-8, so it can only round-trip if the body
        // is carried as bytes all the way to the socket.
        let body: Vec<u8> = vec![
            0x25, 0x50, 0x44, 0x46, 0x2d, 0x31, 0x2e, 0x37, 0x0a, 0x80, 0xff,
        ];
        let out = build_http_response(200, "application/pdf", &[], &body).expect("valid response");
        assert!(out.ends_with(&body));
        let head = String::from_utf8_lossy(&out);
        assert!(head.contains("Content-Length: 11"));
    }
}
