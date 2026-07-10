//! Prelude: free builtins (len/abs/min/max/casts/collection helpers), value
//! constructors (Some/Ok/Err), the verification/monitor DSL markers, journaled
//! action verbs (alert/flag/...), and the effect/stdlib namespaces
//! (log/path/sql/db/clock/csv/json + the effect roots). Namespace roots resolve
//! to `Value::Module`; their members arrive here as `Value::Builtin("ns.op")`.

use std::collections::BTreeMap;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{FromPrimitive, One, Signed, ToPrimitive, Zero};
use sema_core::ast::BinOp;
use sema_core::span::Span;

use crate::dict::{DictKey, DictVal};
use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::json;
use crate::tensor::{MAX_TENSOR_ELEMENTS, MAX_TENSOR_RANK, MAX_TENSOR_REDUCTION_WORK};
use crate::util;
use crate::value::*;

/// Namespace roots that resolve to a module handle whose members dispatch here.
const NAMESPACES: &[&str] = &[
    "log", "path", "sql", "db", "clock", "csv", "json", "yaml", "monitors", "fs", "net", "code",
    "proc", "observe", "memory", "event", "env", "config", "package", "ui", "semantic", "protocol",
    "Agent",
];

/// Standard-library *library* modules — pure/utility APIs (as opposed to the
/// effect capabilities in `!{...}` rows) that must be brought in with an
/// explicit `import` (§5.35). Kept out of the ambient namespace so a program's
/// library dependencies are declared, and an optimized implementation can be
/// swapped in behind the name.
pub const STDLIB_MODULES: &[&str] = &[
    "math", "io", "http", "stream", "skills", "mcp", "tools", "python",
];

pub fn is_stdlib_module(name: &str) -> bool {
    STDLIB_MODULES.contains(&name)
}

/// Exact rational constructor spellings (§3.1): free builtins that build the
/// public `QQ` value. Drives the `call_builtin` dispatch arm and is mirrored
/// row-for-row by `native_registry`.
pub(crate) const RATIONAL_CONSTRUCTOR_NAMES: &[&str] = &["QQ", "Rational", "rational"];

/// Tensor/embedding builtins also reachable through the `math.` namespace
/// (§5.32): `math.zeros(...)` forwards to the free builtin of the same name.
pub(crate) const MATH_TENSOR_FORWARD_NAMES: &[&str] = &[
    "matmul", "zeros", "ones", "eye", "arange", "tensor", "dot", "mean", "sum",
];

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
const BUILTINS: &[&str] = &[
    "len",
    "abs",
    "divmod",
    "min",
    "max",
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
    "print",
    "dict",
    "set",
    "list",
    "tensor",
    "matmul",
    "zeros",
    "ones",
    "eye",
    "arange",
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
    "embed",
    "file_sha256",
    "hash_text",
    "hash_int",
    "slug",
    "statistical",
    "best_effort",
    "proved",
    "checked",
    "conformal_martingale",
    "alert",
    "flag",
    "quarantine",
    "publish",
    "replay",
    "degrade",
    "sample",
    "ring",
    "compile",
];

pub fn is_prelude_name(name: &str) -> bool {
    name == "None" || NAMESPACES.contains(&name) || BUILTINS.contains(&name)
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
    if let Some(stub) = name.strip_prefix("__stub__.") {
        return Ok(extern_stub(interp, stub, args));
    }
    if let Some((ns, op)) = name.split_once('.') {
        return call_namespaced(interp, ctx, ns, op, args, kwargs, span);
    }
    if let Some(effect) = builtin_effect(name) {
        interp.check_effect_op(ctx, span, effect)?;
    }
    // Multimodal message builtins (§5.49): image/audio/attachment/message/compose.
    if let Some(result) = interp.multimodal_builtin(ctx, name, &args, span) {
        return result;
    }
    match name {
        "len" => match args.first() {
            Some(Value::List(_))
            | Some(Value::Dict(_))
            | Some(Value::Tuple(_))
            | Some(Value::Str(_)) => Ok(Value::Int(seq_len(args.first()) as i64)),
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
            Some(value) => interp.err_at(
                ctx,
                span,
                "TypeError",
                &format!("abs expects a number, got {}", value.type_name()),
            ),
            None => interp.err_at(ctx, span, "TypeError", "abs expects one argument"),
        },
        "divmod" => {
            if args.len() != 2 || !kwargs.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("divmod expects exactly two positional numbers ({} given)", args.len()),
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
            let quotient =
                interp.binary_values(ctx, BinOp::FloorDiv, numerator.clone(), denominator.clone(), span)?;
            let remainder = interp.binary_values(ctx, BinOp::Mod, numerator, denominator, span)?;
            Ok(Value::Tuple(std::rc::Rc::new(vec![quotient, remainder])))
        }
        "min" => min_max(interp, ctx, &args, span, false),
        "max" => min_max(interp, ctx, &args, span, true),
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
            let mut items = as_list(args.first());
            match classify_order(&items) {
                Ok(OrdKind::Text) => items.sort_by(|a, b| str_ref(a).cmp(&str_ref(b))),
                Ok(OrdKind::Bool) => items.sort_by_key(Value::truthy),
                Ok(_) => {
                    items.sort_by(|a, b| a.numeric_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                }
                Err((x, y)) => {
                    return interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!("'<' not supported between instances of '{x}' and '{y}'"),
                    )
                }
            }
            Ok(Value::list(items))
        }
        "sort_by_score_desc" => {
            // Descending by `.score`, stable tie-break on ascending `.id` — a
            // deterministic total order (matches the GraphRAG spec's tie rule),
            // so this native sort can replace hand-rolled comparators.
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
            // Token *count* (matches the `.tokens` attribute and `tokens(x) <= N`
            // budget checks across the corpus), a ~4-chars-per-token estimate.
            let s = args.first().map(Value::text).unwrap_or_default();
            Ok(Value::Int((s.len() as i64) / 4 + 1))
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
            let items = as_list(args.get(1));
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(interp.call_value(ctx, &f, vec![it], Vec::new(), span)?);
            }
            Ok(Value::list(out))
        }
        "filter" => {
            let f = args.first().cloned().unwrap_or(Value::None);
            let items = as_list(args.get(1));
            let mut out = Vec::new();
            for it in items {
                if interp
                    .call_value(ctx, &f, vec![it.clone()], Vec::new(), span)?
                    .truthy()
                {
                    out.push(it);
                }
            }
            Ok(Value::list(out))
        }
        "any" => Ok(Value::Bool(
            as_list(args.first()).iter().any(|v| v.truthy()),
        )),
        "all" => Ok(Value::Bool(
            as_list(args.first()).iter().all(|v| v.truthy()),
        )),
        "compile" => interp.compile_staged(ctx, args, kwargs, span),
        // Native tensors (§5.32).
        "tensor" => {
            if !kwargs.is_empty() || args.len() != 1 {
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
            match crate::tensor::from_value(&args[0]) {
                Ok(tensor) => Ok(tensor),
                Err(crate::tensor::TensorBuildError::Shape(error)) => {
                    interp.err_at(ctx, span, "ShapeError", &error)
                }
                Err(crate::tensor::TensorBuildError::Resource(error)) => {
                    interp.err_at(ctx, span, "ResourceLimit", &error)
                }
                Err(crate::tensor::TensorBuildError::Overflow(error)) => {
                    interp.err_at(ctx, span, "OverflowError", &error)
                }
            }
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
                if a.data.len() > MAX_TENSOR_REDUCTION_WORK {
                    return interp.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        &format!(
                            "dot() requires {} reductions, exceeding the {MAX_TENSOR_REDUCTION_WORK}-operation limit",
                            a.data.len()
                        ),
                    );
                }
                let sum = match crate::tensor::checked_dot_sum(
                    &a.data,
                    &b.data,
                    a.data.len(),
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
            let v = interp.embed_seam(&s);
            let n = v.len();
            match crate::tensor::try_tensor(vec![n], v) {
                Ok(value) => Ok(value),
                Err(error) => interp.tensor_build_error(ctx, span, error),
            }
        }
        // Native speech-to-text (candle Whisper) when [models] stt is configured
        // (§5.43). Falls back to a typed error so callers can use the SDK path.
        "transcribe" => {
            let path = args.first().map(Value::text).unwrap_or_default();
            match interp.transcribe_seam(&path) {
                Some(text) => Ok(Value::str(text)),
                None => interp.err_at(ctx, span, "SttError", "no native STT model configured ([models] stt) — use the SDK python path or set sema.toml"),
            }
        }
        // Streaming STT (§5.25): emit each 30 s window's transcript live and return
        // the list of segments — a long recording transcribes progressively.
        "transcribe_stream" => {
            use std::io::Write;
            let path = args.first().map(Value::text).unwrap_or_default();
            let mut segs: Vec<Value> = Vec::new();
            let debug = interp.debug_protocol_active();
            let mut streamed = String::new();
            let full = interp.transcribe_stream_seam(&path, |seg| {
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
                Some(_) => {
                    if !debug {
                        println!();
                    }
                    Ok(Value::list(segs))
                }
                None => interp.err_at(
                    ctx,
                    span,
                    "SttError",
                    "no native STT model configured ([models] stt)",
                ),
            }
        }
        // Raw text generation through the config-registry seam (§5.43): real GGUF
        // model when configured, else a deterministic mock. `generate` returns the
        // whole completion; `generate_stream` streams it (§5.25) — printing each
        // piece live and returning the list of streamed chunks.
        "generate" => {
            let prompt = args.first().map(Value::text).unwrap_or_default();
            let max = args
                .get(1)
                .and_then(|v| v.as_f64())
                .map(|x| x as usize)
                .unwrap_or(128);
            let out = interp.agent_generate(&prompt, max, || mock_completion(&prompt));
            // A `with budget(...)` scope that this call pushed over its cap fails
            // loudly (§3.6) rather than silently overspending.
            if let Some(reason) = interp.budget_exceeded() {
                return interp.err_at(ctx, span, "BudgetExceeded", &reason);
            }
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
            let max = args
                .get(1)
                .and_then(|v| v.as_f64())
                .map(|x| x as usize)
                .unwrap_or(128);
            let outs = interp.generate_batch(&prompts, max);
            Ok(Value::list(outs.into_iter().map(Value::str).collect()))
        }
        "generate_stream" => {
            use std::io::Write;
            let prompt = args.first().map(Value::text).unwrap_or_default();
            let max = args
                .get(1)
                .and_then(|v| v.as_f64())
                .map(|x| x as usize)
                .unwrap_or(128);
            let mut chunks: Vec<Value> = Vec::new();
            let debug = interp.debug_protocol_active();
            let mut streamed = String::new();
            interp.agent_generate_stream(
                &prompt,
                max,
                || mock_completion(&prompt),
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
            let path = args.first().map(Value::text).unwrap_or_default();
            let q = args.get(1).map(Value::text).unwrap_or_default();
            match interp.vqa_seam(&path, &q) {
                Some(text) => Ok(Value::str(text)),
                None => interp.err_at(ctx, span, "VqaError", "no native VQA model configured ([models] vqa) — use the SDK python path or set sema.toml"),
            }
        }
        // Native OCR (candle TrOCR) when [models] ocr is set (§5.43).
        "ocr" => {
            let path = args.first().map(Value::text).unwrap_or_default();
            match interp.ocr_seam(&path) {
                Some(text) => Ok(Value::str(text)),
                None => interp.err_at(ctx, span, "OcrError", "no native OCR model configured ([models] ocr) — use the SDK python path or set sema.toml"),
            }
        }
        // Native image captioning (candle BLIP) when [models] vision is set (§5.43).
        "caption" => {
            let path = args.first().map(Value::text).unwrap_or_default();
            match interp.caption_seam(&path) {
                Some(text) => Ok(Value::str(text)),
                None => interp.err_at(ctx, span, "VisionError", "no native vision model configured ([models] vision) — use the SDK python path or set sema.toml"),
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
        "set" => {
            let mut out: Vec<Value> = Vec::new();
            for v in as_list(args.first()) {
                if !out.iter().any(|x| x.eq_val(&v)) {
                    out.push(v);
                }
            }
            Ok(Value::list(out))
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
        "int" | "Int" | "ZZ" => match cast_integer(args.first())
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
        "bool" => Ok(Value::Bool(
            args.first().map(|v| v.truthy()).unwrap_or(false),
        )),
        "Some" => Ok(Value::some(args.into_iter().next().unwrap_or(Value::None))),
        "Ok" => Ok(Value::ok(args.into_iter().next().unwrap_or(Value::None))),
        "Err" => Ok(Value::err(args.into_iter().next().unwrap_or(Value::None))),
        // Args-declaration DSL markers (§5.15): `option("--x", default=D)` /
        // `flag("--x")`. In tier-0 there is no CLI, so an option resolves to
        // its declared `default` (or unset), a flag to false.
        "option" => Ok(kwargs
            .into_iter()
            .find(|(k, _)| k == "default")
            .map(|(_, v)| v)
            .unwrap_or(Value::None)),
        "flag" => Ok(Value::Bool(false)),
        "file_sha256" => {
            let p = args.first().map(Value::text).unwrap_or_default();
            let path = interp.root.join(&p);
            let hex = match std::fs::read(&path) {
                Ok(bytes) => util::sha256_hex(&bytes),
                Err(_) => format!("missing:{p}"),
            };
            Ok(Value::str(hex))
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
}

/// An undefined corpus helper called in permissive run mode. Journaled as a
/// boundary crossing; the return shape is guessed from the verb so pipelines
/// stay well-typed: read/fetch/load/list/query/collect -> empty list;
/// write/persist/submit/publish/send/sync/notice -> None (unit sink);
/// otherwise None.
fn extern_stub(interp: &mut Interp, name: &str, args: Vec<Value>) -> Value {
    interp.journal.record(
        "extern.stub",
        &[("fn", name.to_string()), ("arity", args.len().to_string())],
    );
    let parts: Vec<&str> = name.split('_').collect();
    let verb = parts.first().copied().unwrap_or(name);
    let reader = matches!(
        verb,
        "read" | "fetch" | "load" | "list" | "import" | "query" | "collect" | "labs" | "flatten"
    );
    if reader && parts.len() > 1 {
        let noun = &parts[1..];
        // `read_book` -> struct `Book` (singular typed value).
        let singular = pascal(noun, false);
        if interp.structs.contains_key(&singular) {
            return interp.zero_value(&named_type(&singular));
        }
        // `read_papers` / `fetch_agency_reports` -> list[Struct] (one element).
        let plural = pascal(noun, true);
        if interp.structs.contains_key(&plural) {
            return Value::list(vec![interp.zero_value(&named_type(&plural))]);
        }
    }
    if reader {
        Value::list(Vec::new())
    } else {
        Value::None
    }
}

/// PascalCase a noun phrase; `singularize` strips a trailing plural 's' from
/// the last word (`agency_reports` -> `AgencyReport`).
fn pascal(words: &[&str], singularize: bool) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        let w = if singularize && i + 1 == words.len() {
            w.strip_suffix('s').unwrap_or(w)
        } else {
            w
        };
        let mut chars = w.chars();
        if let Some(c) = chars.next() {
            out.extend(c.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

fn named_type(name: &str) -> sema_core::ast::Type {
    sema_core::ast::Type {
        span: Span::dummy(),
        kind: sema_core::ast::TypeKind::Named {
            path: vec![name.to_string()],
            args: Vec::new(),
        },
    }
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
    if let Some(effect) = namespaced_effect(ns, op) {
        interp.check_effect_op(ctx, span, effect)?;
    }
    match (ns, op) {
        ("Agent", "build") => interp.agent_build(ctx, args, kwargs, span),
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
            interp
                .journal
                .record("log", &[("level", level.to_string()), ("msg", msg)]);
            Ok(Value::None)
        }
        // Real path algebra, filesystem, environment, memory, process, network,
        // code, and terminal I/O (§3.6) — see native_ops.rs.
        ("path", op) => interp.path_op(ctx, op, args, span),
        ("fs", op) => interp.fs_op(ctx, op, args, span),
        ("env", op) => interp.env_op(ctx, op, args, span),
        ("memory", op) => interp.memory_op(ctx, op, args, span),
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
            // The SymbolicAI primitive surface, first-party (§5.30). Each verb
            // lowers to the semantic pipeline; the query/instruction comes from
            // the second positional arg or a well-known kwarg.
            let subject = args.first().cloned().unwrap_or(Value::None);
            let kw = |name: &str| {
                kwargs
                    .iter()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| v.clone())
            };
            let query = args
                .get(1)
                .cloned()
                .or_else(|| kw("by"))
                .or_else(|| kw("criteria"))
                .or_else(|| kw("instruction"))
                .or_else(|| kw("pattern"))
                .or_else(|| kw("question"))
                .unwrap_or(Value::str(""));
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
                    let mut output = Vec::with_capacity(tensor.data.len());
                    for (index, input) in tensor.data.iter().copied().enumerate() {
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
        ("skills", op) => interp.skills_op(ctx, op, args, span),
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
                    return interp.err_at(ctx, span, "IoError", &format!("bind {host}:{port}: {e}"))
                }
            };
            eprintln!("[sema] http.serve listening on http://{host}:{port}");
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let (method, path, query, headers, body) = read_request(&mut stream);
                let mut map: std::collections::BTreeMap<String, Value> =
                    std::collections::BTreeMap::new();
                map.insert("method".into(), Value::str(method));
                map.insert("path".into(), Value::str(path));
                map.insert("query".into(), Value::str(query));
                map.insert("body".into(), Value::str(body));
                map.insert("headers".into(), Value::dict(headers));
                let req = Value::dict(map);
                let (status, content_type, extra_headers, resp_body) =
                    match interp.call_value(ctx, &handler, vec![req], Vec::new(), span) {
                        Ok(Value::Dict(d)) => {
                            let d = d.borrow();
                            let status = d
                                .get("status")
                                .and_then(|v| v.as_f64())
                                .map(|x| x as u16)
                                .unwrap_or(200);
                            let content_type = d
                                .get("content_type")
                                .map(Value::text)
                                .unwrap_or_else(|| "application/json".to_string());
                            let rb = d.get("body").map(Value::text).unwrap_or_default();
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
                        Ok(v) => (200u16, "application/json".to_string(), Vec::new(), v.text()),
                        Err(_) => (
                            500u16,
                            "application/json".to_string(),
                            Vec::new(),
                            "{\"error\":\"handler failed\"}".to_string(),
                        ),
                    };
                let mut resp = format!(
                    "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    http_reason(status),
                    resp_body.as_bytes().len(),
                );
                for (k, v) in &extra_headers {
                    resp.push_str(&format!("{k}: {v}\r\n"));
                }
                resp.push_str("\r\n");
                resp.push_str(&resp_body);
                use std::io::Write as _;
                let _ = stream.write_all(resp.as_bytes());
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
                "lines" => match std::fs::read_to_string(&full) {
                    Ok(s) => Ok(Value::list(s.lines().map(Value::str).collect())),
                    Err(_) => Ok(Value::list(Vec::new())),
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
        // `clock.wall_*`/`clock.mono_ms` read the real wall clock (§3.6).
        ("clock", op) => interp.clock_op(ctx, op, span),
        ("csv", "read_rows") => {
            let p = args.first().map(Value::text).unwrap_or_default();
            read_csv(interp, &p)
        }
        ("json", "parse") | ("json", "read") | ("json", "items") => {
            let p = args.first().map(Value::text).unwrap_or_default();
            let path = match interp.project_path(&p) {
                Ok(path) => path,
                Err(e) => return interp.err_at(ctx, span, "Denied", &e),
            };
            match std::fs::read_to_string(&path) {
                Ok(text) => match json::parse(&text) {
                    Ok(value) => Ok(value),
                    Err(error) => interp.err_at(
                        ctx,
                        span,
                        "JsonError",
                        &format!("json {}: {error}", path.display()),
                    ),
                },
                Err(error) => interp.err_at(
                    ctx,
                    span,
                    "IoError",
                    &format!("json source not readable: {} ({error})", path.display()),
                ),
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
        // YAML config surface (LANGUAGE §5.15): `parse`/`read` load a file,
        // `decode`/`loads` parse a string — same value model as `json`, so both
        // feed the config overlay identically. Malformed YAML errors loudly.
        ("yaml", "parse") | ("yaml", "read") => {
            let p = args.first().map(Value::text).unwrap_or_default();
            let path = match interp.project_path(&p) {
                Ok(path) => path,
                Err(e) => return interp.err_at(ctx, span, "Denied", &e),
            };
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
        ("observe" | "event" | "config" | "package", _) => {
            if !effect_op_known(ns, op) {
                return interp.err_at(
                    ctx,
                    span,
                    "NameError",
                    &format!("unknown operation '{ns}.{op}' — not a recognized {ns} operation"),
                );
            }
            interp
                .journal
                .record("effect", &[("op", format!("{ns}.{op}"))]);
            Ok(Value::None)
        }
        _ => {
            // A call to an unrecognized operation on a known *library* namespace
            // (json/csv/http/sql/monitors) is a typo — its real ops are matched
            // above, so reaching here means the op does not exist. Error like any
            // unknown builtin rather than silently returning None (§3.6). Dynamic
            // namespaces (log/path/tools/…) have their own catch-alls and never
            // reach here; a genuinely-unknown namespace keeps the effect default.
            if NAMESPACES.contains(&ns) || is_stdlib_module(ns) {
                return interp.err_at(
                    ctx,
                    span,
                    "NameError",
                    &format!("unknown operation '{ns}.{op}' — not a recognized {ns} operation"),
                );
            }
            interp
                .journal
                .record("effect", &[("op", format!("{ns}.{op}"))]);
            Ok(Value::None)
        }
    }
}

// --- helpers ---------------------------------------------------------------

fn builtin_effect(name: &str) -> Option<&'static str> {
    match name {
        "embed" => Some("model.embed"),
        "generate" | "generate_batch" | "generate_stream" => Some("model.invoke"),
        _ => None,
    }
}

fn namespaced_effect(ns: &str, op: &str) -> Option<&'static str> {
    match ns {
        "log" => Some("observe.record"),
        "path" => match op {
            "exists" => Some("fs.read"),
            _ => None,
        },
        "fs" => match op {
            "read" | "read_text" | "read_json" | "list" | "exists" | "is_dir" | "is_file" => {
                Some("fs.read")
            }
            "write" | "write_text" | "append" | "remove" | "delete" | "mkdir" | "copy" | "move"
            | "rename" => Some("fs.write"),
            _ => None,
        },
        "env" => match op {
            "var" | "get" | "read" | "has" | "all" => Some("env.read"),
            "set" | "unset" => Some("env.write"),
            _ => None,
        },
        "memory" => match op {
            "get" | "recall" | "query" | "has" | "keys" | "list" | "search" => Some("memory.read"),
            "set" | "put" | "store" | "retain" | "delete" | "remove" | "forget" | "clear" => {
                Some("memory.write")
            }
            _ => None,
        },
        "proc" => match op {
            "run" | "spawn" | "exec" | "shell" => Some("proc.run"),
            _ => None,
        },
        "net" => match op {
            "connect" | "get" | "delete" | "head" | "post" | "put" | "patch" | "request"
            | "fetch" => Some("net.connect"),
            _ => None,
        },
        "http" => match op {
            "serve" => Some("net.listen"),
            _ => None,
        },
        "code" => match op {
            "exec" => Some("code.exec"),
            "patch" | "hotpatch" | "reload" | "revert" => Some("code.patch"),
            "gen" => Some("model.invoke"),
            _ => None,
        },
        "db" => match op {
            "query" | "read" | "select" | "count" => Some("db.read"),
            "exec" | "write" | "run" | "clear" | "drop" | "insert" => Some("db.write"),
            _ => None,
        },
        "ui" => match op {
            "render" | "show" | "print" | "display" | "update" => Some("ui.render"),
            "notify" | "alert" => Some("ui.notify"),
            "prompt" | "input" => Some("human.approve"),
            _ => None,
        },
        "io" => match op {
            "read_file" | "read" | "lines" | "exists" => Some("fs.read"),
            "write_file" | "write" => Some("fs.write"),
            "print" | "println" | "print_line" => Some("ui.render"),
            "eprint" | "error" => Some("ui.notify"),
            _ => None,
        },
        "csv" => match op {
            "read_rows" => Some("fs.read"),
            _ => None,
        },
        "json" => match op {
            "parse" | "read" | "items" => Some("fs.read"),
            _ => None,
        },
        "yaml" => match op {
            "parse" | "read" => Some("fs.read"),
            _ => None,
        },
        "clock" => match op {
            "wall_s" | "wall_now" | "wall_ms" | "mono_ms" => Some("clock.read"),
            _ => None,
        },
        "semantic" => match op {
            "similar" | "cluster" | "dedup" => Some("model.embed"),
            _ => Some("model.invoke"),
        },
        "observe" => Some("observe.record"),
        "event" => Some("event.emit"),
        "config" => Some("config.read"),
        "package" => Some("package.install"),
        "tools" | "skills" | "mcp" | "python" => Some("ffi.call"),
        _ => None,
    }
}

/// Whether `op` is a recognized operation on the effect namespace `ns` (§3.6).
/// Effect *rows* are open (you may declare any capability), but a *call* to an
/// operation must name a real one — this catches typos that would otherwise
/// silently journal an effect and return `None`. Each list is a superset of the
/// canonical §3.6 effect vocabulary for that namespace plus the standard callable
/// surface; an unrecognized op errors.
fn effect_op_known(ns: &str, op: &str) -> bool {
    let ops: &[&str] = match ns {
        "fs" => &[
            "read",
            "read_text",
            "read_bytes",
            "read_json",
            "read_csv",
            "write",
            "write_text",
            "write_bytes",
            "append",
            "exists",
            "list",
            "glob",
            "walk",
            "remove",
            "delete",
            "mkdir",
            "copy",
            "move",
            "rename",
            "stat",
            "size",
            "is_dir",
            "is_file",
            "touch",
        ],
        "net" => &[
            "connect", "listen", "get", "post", "put", "patch", "delete", "head", "request",
            "resolve", "ping", "download", "upload", "send", "receive",
        ],
        "code" => &[
            "exec", "patch", "gen", "eval", "format", "lint", "parse", "run", "compile",
        ],
        "proc" => &[
            "spawn", "run", "exec", "shell", "kill", "wait", "signal", "pid",
        ],
        "observe" => &[
            "record",
            "export",
            "emit",
            "metric",
            "gauge",
            "counter",
            "histogram",
            "span",
            "trace",
            "log",
            "event",
            "flush",
        ],
        "memory" => &[
            "query", "retain", "get", "set", "put", "delete", "remove", "search", "recall",
            "store", "list", "forget", "clear", "keys", "has",
        ],
        "event" => &["emit", "subscribe", "publish", "dispatch", "send"],
        "env" => &["var", "read", "get", "set", "has", "all", "unset"],
        "config" => &[
            "get",
            "model",
            "temperature",
            "reload",
            "watch",
            "set",
            "has",
            "all",
        ],
        "package" => &[
            "install",
            "remove",
            "uninstall",
            "list",
            "add",
            "update",
            "upgrade",
            "search",
        ],
        "ui" => &[
            "render", "show", "prompt", "alert", "notify", "update", "print", "display", "input",
        ],
        _ => return true, // unknown namespace: leave to the generic effect boundary
    };
    ops.contains(&op)
}

fn read_csv(interp: &Interp, rel: &str) -> ExecResult<Value> {
    let path = match interp.project_path(rel) {
        Ok(path) => path,
        Err(e) => return crate::errors::rt_err("Denied", e),
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return Ok(Value::list(Vec::new())),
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
) -> (
    String,
    String,
    String,
    std::collections::BTreeMap<String, Value>,
    String,
) {
    use std::io::Read as _;
    let mut raw: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    while header_end.is_none() {
        let n = stream.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&tmp[..n]);
        header_end = find_crlf2(&raw);
        if raw.len() > (1 << 20) {
            break;
        }
    }
    let split = header_end.unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut lines = head.split("\r\n");
    let line = lines.next().unwrap_or("");
    let mut it = line.split_whitespace();
    let method = it.next().unwrap_or("GET").to_string();
    let target = it.next().unwrap_or("/");
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    let mut headers: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    let mut content_length = 0usize;
    for h in lines {
        if let Some((k, v)) = h.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            }
            headers.insert(key, Value::str(val));
        }
    }
    let mut body_bytes: Vec<u8> = match header_end {
        Some(end) => raw[(end + 4)..].to_vec(),
        None => Vec::new(),
    };
    while body_bytes.len() < content_length {
        let n = stream.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        body_bytes.extend_from_slice(&tmp[..n]);
    }
    if body_bytes.len() > content_length {
        body_bytes.truncate(content_length);
    }
    let body = String::from_utf8_lossy(&body_bytes).to_string();
    (method, url_decode(&path), url_decode(&query), headers, body)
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
            if tensor.data.is_empty() {
                return interp.err_at(
                    ctx,
                    span,
                    "DomainError",
                    "max_abs is undefined for an empty tensor",
                );
            }
            reduction_work = match reduction_work.checked_add(tensor.data.len()) {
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
            for (index, value) in tensor.data.iter().copied().enumerate() {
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
        return Ok(crate::tensor::tensor(
            tensor.shape.clone(),
            tensor
                .data
                .iter()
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
        Value::Tensor(values) => Ok(values.data.iter().copied().map(Value::Float).collect()),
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
    let start = args
        .get(1)
        .cloned()
        .or_else(|| kwargs.first().map(|(_, value)| value.clone()))
        .unwrap_or(Value::Int(0));
    sum_numeric(interp, ctx, &items, start, span)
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

/// Binary scientific functions use scalar broadcast and otherwise require
/// identical tensor shapes. The dispatcher owns domain checks.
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
            Ok(crate::tensor::tensor(
                tensor.shape.clone(),
                tensor.data.iter().copied().map(round).collect(),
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
            if left.shape != right.shape {
                return interp.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    &format!(
                        "math.{name} requires equal tensor shapes, got {} and {}",
                        left.shape_str(),
                        right.shape_str()
                    ),
                );
            }
            let mut output = Vec::with_capacity(left.data.len());
            for (index, (a, b)) in left.data.iter().zip(&right.data).enumerate() {
                output.push(checked_binary_math(
                    interp,
                    ctx,
                    name,
                    *a,
                    *b,
                    function,
                    Some(index),
                    span,
                )?);
            }
            Ok(crate::tensor::tensor(left.shape.clone(), output))
        }
        (Some(tensor), None) => {
            let Some(scalar) = args[1].as_f64() else {
                return binary_math_type_error(interp, ctx, name, &args[1], span);
            };
            let mut output = Vec::with_capacity(tensor.data.len());
            for (index, value) in tensor.data.iter().copied().enumerate() {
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
            let mut output = Vec::with_capacity(tensor.data.len());
            for (index, value) in tensor.data.iter().copied().enumerate() {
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
        _ => 0,
    }
}

fn as_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::List(l)) => l.borrow().clone(),
        Some(Value::Tuple(t)) => t.to_vec(),
        Some(Value::Tensor(t)) => t.data.iter().map(|x| Value::Float(*x)).collect(),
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
    span: Span,
    want_max: bool,
) -> ExecResult<Value> {
    let items: Vec<Value> = if args.len() == 1 {
        as_list(args.first())
    } else {
        args.to_vec()
    };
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
pub(crate) fn mock_completion(prompt: &str) -> String {
    let head: Vec<&str> = prompt.split_whitespace().take(12).collect();
    format!("(mock) Acknowledged: {}", head.join(" "))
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
