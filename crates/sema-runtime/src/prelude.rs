//! Prelude: free builtins (len/abs/min/max/casts/collection helpers), value
//! constructors (Some/Ok/Err), the verification/monitor DSL markers, journaled
//! action verbs (alert/flag/...), and the effect/stdlib namespaces
//! (log/path/sql/db/clock/csv/json + the effect roots). Namespace roots resolve
//! to `Value::Module`; their members arrive here as `Value::Builtin("ns.op")`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::json;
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

/// Curated free builtins.
const BUILTINS: &[&str] = &[
    "len",
    "abs",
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
        "abs" => Ok(num1(&args, |x| x.abs(), |i| i.abs())),
        "min" => min_max(interp, ctx, &args, span, false),
        "max" => min_max(interp, ctx, &args, span, true),
        "max_abs" => Ok(Value::Float(
            args.iter()
                .filter_map(|v| v.as_f64())
                .map(f64::abs)
                .fold(0.0, f64::max),
        )),
        "clamp" => {
            let x = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0);
            let lo = args.get(1).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let hi = args.get(2).and_then(|v| v.as_f64()).unwrap_or(1.0);
            Ok(Value::Float(x.clamp(lo, hi)))
        }
        "sum" => {
            let items = as_list(args.first());
            let mut acc = 0.0;
            let mut is_float = false;
            for v in &items {
                if matches!(v, Value::Float(_)) {
                    is_float = true;
                }
                acc += v.as_f64().unwrap_or(0.0);
            }
            Ok(if is_float {
                Value::Float(acc)
            } else {
                Value::Int(acc as i64)
            })
        }
        "range" => {
            let (lo, hi) = match args.len() {
                0 => (0, 0),
                1 => (0, args[0].as_f64().unwrap_or(0.0) as i64),
                _ => (
                    args[0].as_f64().unwrap_or(0.0) as i64,
                    args[1].as_f64().unwrap_or(0.0) as i64,
                ),
            };
            Ok(Value::list((lo..hi).map(Value::Int).collect()))
        }
        "round" => Ok(Value::Int(
            args.first().and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i64,
        )),
        // Stable non-negative content hash of a value's text (fnv1a) — for cache
        // keys, bucketing, filenames. Deterministic across runs.
        "hash" => {
            let s = args.first().map(|v| v.display()).unwrap_or_default();
            Ok(Value::Int((crate::util::fnv1a(s.as_bytes()) >> 1) as i64))
        }
        "floor" => Ok(Value::Int(
            args.first().and_then(|v| v.as_f64()).unwrap_or(0.0).floor() as i64,
        )),
        "ceil" => Ok(Value::Int(
            args.first().and_then(|v| v.as_f64()).unwrap_or(0.0).ceil() as i64,
        )),
        "sorted" => {
            let mut items = as_list(args.first());
            match classify_order(&items) {
                Ok(OrdKind::Text) => items.sort_by(|a, b| str_ref(a).cmp(&str_ref(b))),
                Ok(_) => items.sort_by(|a, b| {
                    a.as_f64()
                        .unwrap_or(0.0)
                        .partial_cmp(&b.as_f64().unwrap_or(0.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                }),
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
            let s = args.first().map(|v| v.display()).unwrap_or_default();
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
            match crate::tensor::from_value(&args.first().cloned().unwrap_or(Value::None)) {
                Some(t) => Ok(t),
                None => interp.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    "tensor(...) expects a rectangular nested list of numbers",
                ),
            }
        }
        "matmul" => interp.tensor_matmul(
            ctx,
            &args.first().cloned().unwrap_or(Value::None),
            &args.get(1).cloned().unwrap_or(Value::None),
            span,
        ),
        "dot" => {
            let a = crate::tensor::as_tensor(&args.first().cloned().unwrap_or(Value::None));
            let b = crate::tensor::as_tensor(&args.get(1).cloned().unwrap_or(Value::None));
            match (a, b) {
                (Some(a), Some(b)) if a.data.len() == b.data.len() => Ok(Value::Float(
                    a.data.iter().zip(b.data.iter()).map(|(x, y)| x * y).sum(),
                )),
                _ => interp.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    "dot() needs two equal-length vectors",
                ),
            }
        }
        "zeros" => Ok(fill_tensor(&args, 0.0)),
        "ones" => Ok(fill_tensor(&args, 1.0)),
        "eye" => {
            let n = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as usize;
            let mut data = vec![0.0; n * n];
            for i in 0..n {
                data[i * n + i] = 1.0;
            }
            Ok(crate::tensor::tensor(vec![n, n], data))
        }
        "arange" => {
            let n = args.first().and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
            Ok(crate::tensor::tensor(
                vec![n.max(0) as usize],
                (0..n).map(|i| i as f64).collect(),
            ))
        }
        "shape" => match crate::tensor::as_tensor(&args.first().cloned().unwrap_or(Value::None)) {
            Some(t) => Ok(Value::list(
                t.shape.iter().map(|d| Value::Int(*d as i64)).collect(),
            )),
            None => Ok(Value::list(Vec::new())),
        },
        "embed" => {
            let s = args.first().map(|v| v.display()).unwrap_or_default();
            let v = interp.embed_seam(&s);
            let n = v.len();
            Ok(crate::tensor::tensor(vec![n], v))
        }
        // Native speech-to-text (candle Whisper) when [models] stt is configured
        // (§5.43). Falls back to a typed error so callers can use the SDK path.
        "transcribe" => {
            let path = args.first().map(|v| v.display()).unwrap_or_default();
            match interp.transcribe_seam(&path) {
                Some(text) => Ok(Value::str(text)),
                None => interp.err_at(ctx, span, "SttError", "no native STT model configured ([models] stt) — use the SDK python path or set sema.toml"),
            }
        }
        // Streaming STT (§5.25): emit each 30 s window's transcript live and return
        // the list of segments — a long recording transcribes progressively.
        "transcribe_stream" => {
            use std::io::Write;
            let path = args.first().map(|v| v.display()).unwrap_or_default();
            let mut segs: Vec<Value> = Vec::new();
            let full = interp.transcribe_stream_seam(&path, |seg| {
                print!("{seg} ");
                let _ = std::io::stdout().flush();
                segs.push(Value::str(seg.to_string()));
            });
            match full {
                Some(_) => {
                    println!();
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
            let prompt = args.first().map(|v| v.display()).unwrap_or_default();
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
                Some(Value::List(l)) => l.borrow().iter().map(|v| v.display()).collect(),
                Some(v) => vec![v.display()],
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
            let prompt = args.first().map(|v| v.display()).unwrap_or_default();
            let max = args
                .get(1)
                .and_then(|v| v.as_f64())
                .map(|x| x as usize)
                .unwrap_or(128);
            let mut chunks: Vec<Value> = Vec::new();
            interp.agent_generate_stream(
                &prompt,
                max,
                || mock_completion(&prompt),
                |piece| {
                    print!("{piece}");
                    let _ = std::io::stdout().flush();
                    chunks.push(Value::str(piece.to_string()));
                },
            );
            println!();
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
            let path = args.first().map(|v| v.display()).unwrap_or_default();
            let q = args.get(1).map(|v| v.display()).unwrap_or_default();
            match interp.vqa_seam(&path, &q) {
                Some(text) => Ok(Value::str(text)),
                None => interp.err_at(ctx, span, "VqaError", "no native VQA model configured ([models] vqa) — use the SDK python path or set sema.toml"),
            }
        }
        // Native OCR (candle TrOCR) when [models] ocr is set (§5.43).
        "ocr" => {
            let path = args.first().map(|v| v.display()).unwrap_or_default();
            match interp.ocr_seam(&path) {
                Some(text) => Ok(Value::str(text)),
                None => interp.err_at(ctx, span, "OcrError", "no native OCR model configured ([models] ocr) — use the SDK python path or set sema.toml"),
            }
        }
        // Native image captioning (candle BLIP) when [models] vision is set (§5.43).
        "caption" => {
            let path = args.first().map(|v| v.display()).unwrap_or_default();
            match interp.caption_seam(&path) {
                Some(text) => Ok(Value::str(text)),
                None => interp.err_at(ctx, span, "VisionError", "no native vision model configured ([models] vision) — use the SDK python path or set sema.toml"),
            }
        }
        "mean" => {
            let d = tensor_data(args.first());
            Ok(Value::Float(if d.is_empty() {
                0.0
            } else {
                d.iter().sum::<f64>() / d.len() as f64
            }))
        }
        "print" => {
            let parts: Vec<String> = args.iter().map(|v| v.display()).collect();
            println!("{}", parts.join(" "));
            interp.journal.record(
                "print",
                &[("text", parts.join(" ").chars().take(200).collect())],
            );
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
            // dict([(k, v), ...]) or dict() -> empty.
            let mut map = BTreeMap::new();
            for pair in as_list(args.first()) {
                if let Value::Tuple(kv) = &pair {
                    if kv.len() == 2 {
                        map.insert(kv[0].display(), kv[1].clone());
                    }
                }
            }
            Ok(Value::Dict(Rc::new(RefCell::new(map))))
        }
        "int" | "i64" | "u64" => Ok(Value::Int(cast_int(args.first()))),
        "f64" | "float" => Ok(Value::Float(cast_float(args.first()))),
        // Reduced-precision float widths (§3.1): round through the real format so
        // the width is observable (f16(0.1) != 0.1, f8 saturates at ±448).
        "f32" => Ok(Value::Float(crate::numfmt::to_f32(cast_float(
            args.first(),
        )))),
        "f16" => Ok(Value::Float(crate::numfmt::to_f16(cast_float(
            args.first(),
        )))),
        "bf16" => Ok(Value::Float(crate::numfmt::to_bf16(cast_float(
            args.first(),
        )))),
        "f8" => Ok(Value::Float(crate::numfmt::to_f8_e4m3(cast_float(
            args.first(),
        )))),
        // Sized integer widths (§3.1): two's-complement wrap, like `as iN`/`as uN`
        // (i8(200) == -56, u8(300) == 44).
        "i8" => Ok(Value::Int(crate::numfmt::wrap_signed(
            cast_int(args.first()),
            8,
        ))),
        "i16" => Ok(Value::Int(crate::numfmt::wrap_signed(
            cast_int(args.first()),
            16,
        ))),
        "i32" => Ok(Value::Int(crate::numfmt::wrap_signed(
            cast_int(args.first()),
            32,
        ))),
        "u8" => Ok(Value::Int(crate::numfmt::wrap_unsigned(
            cast_int(args.first()),
            8,
        ))),
        "u16" => Ok(Value::Int(crate::numfmt::wrap_unsigned(
            cast_int(args.first()),
            16,
        ))),
        "u32" => Ok(Value::Int(crate::numfmt::wrap_unsigned(
            cast_int(args.first()),
            32,
        ))),
        "str" => Ok(Value::str(
            args.first().map(|v| v.display()).unwrap_or_default(),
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
            let p = args.first().map(|v| v.display()).unwrap_or_default();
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
            let s = args.first().map(|v| v.display()).unwrap_or_default();
            Ok(Value::list(
                util::tokens(&s).into_iter().map(Value::str).collect(),
            ))
        }
        "hash_text" => Ok(Value::str(util::hash_hex6(
            &args.first().map(|v| v.display()).unwrap_or_default(),
        ))),
        // Non-negative FNV-1a of the string as an int, so `hash_int(tok) % dim`
        // is a stable bucket across languages (§5.32 feature-hash embeddings).
        "hash_int" => {
            let s = args.first().map(|v| v.display()).unwrap_or_default();
            Ok(Value::Int(
                (util::fnv1a(s.as_bytes()) & (i64::MAX as u64)) as i64,
            ))
        }
        "slug" => {
            let s = args.first().map(|v| v.display()).unwrap_or_default();
            Ok(Value::str(util::tokens(&s).join("-")))
        }
        // Verification / monitor DSL markers: inert typed values.
        "statistical" | "best_effort" | "proved" | "checked" => Ok(Value::str(name.to_string())),
        "conformal_martingale" => Ok(Value::str("conformal_martingale")),
        // Journaled action verbs.
        "alert" | "quarantine" | "publish" | "replay" | "degrade" | "sample" | "ring" => {
            let detail = args.first().map(|v| v.display()).unwrap_or_default();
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
            println!("[{level}] {msg}{fields}");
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
            let q = args.first().map(|v| v.display()).unwrap_or_default();
            let head = q.trim_start().to_lowercase();
            Ok(Value::Bool(
                head.starts_with("select") || head.starts_with("with"),
            ))
        }
        ("sql", "has_parameter") => {
            let q = args.first().map(|v| v.display()).unwrap_or_default();
            let param = args.get(1).map(|v| v.display()).unwrap_or_default();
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
            if let Some(f) = math_fn(func) {
                let v = args.first().cloned().unwrap_or(Value::None);
                // Scalar domain check: a finite input yielding NaN/±inf is a
                // domain error (sqrt of a negative, log of a non-positive, asin
                // out of range, exp overflow). Surface it rather than propagate
                // NaN silently (§5.40) — matching Python's math domain errors.
                if matches!(v, Value::Int(_) | Value::Float(_)) {
                    if let Some(x) = v.as_f64() {
                        let y = f(x);
                        if x.is_finite() && !y.is_finite() {
                            return interp.err_at(
                                ctx,
                                span,
                                "ValueError",
                                &format!("math domain error: math.{func}({x})"),
                            );
                        }
                        return Ok(Value::Float(y));
                    }
                }
                return interp.tensor_map(&v, f).ok_or(()).or_else(|_| {
                    interp.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!("math.{func} expects a number or tensor"),
                    )
                });
            }
            match func {
                "matmul" | "zeros" | "ones" | "eye" | "arange" | "tensor" | "dot" | "mean"
                | "sum" => call_builtin(interp, ctx, func, args, kwargs, span),
                _ => interp.err_at(ctx, span, "NameError", &format!("unknown math.{func}")),
            }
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
            let key = args.first().map(|v| v.display()).unwrap_or_default();
            Ok(interp
                .config
                .values
                .get(&key)
                .map(|v| Value::str(v.clone()))
                .unwrap_or(Value::None))
        }
        ("config", "model") => {
            let cap = args.first().map(|v| v.display()).unwrap_or_default();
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
            let host = args.get(2).map(|v| v.display()).filter(|s| !s.is_empty()).unwrap_or_else(|| "127.0.0.1".to_string());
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
                map.insert(
                    "headers".into(),
                    Value::Dict(Rc::new(std::cell::RefCell::new(headers))),
                );
                let req = Value::Dict(Rc::new(std::cell::RefCell::new(map)));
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
                                .map(|v| v.display())
                                .unwrap_or_else(|| "application/json".to_string());
                            let rb = d.get("body").map(|v| v.display()).unwrap_or_default();
                            let mut hs: Vec<(String, String)> = Vec::new();
                            if let Some(Value::Dict(h)) = d.get("headers") {
                                for (k, v) in h.borrow().iter() {
                                    hs.push((k.clone(), v.display()));
                                }
                            }
                            (status, content_type, hs, rb)
                        }
                        Ok(v) => (
                            200u16,
                            "application/json".to_string(),
                            Vec::new(),
                            v.display(),
                        ),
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
            let path = args.first().map(|v| v.display()).unwrap_or_default();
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
                    let content = args.get(1).map(|v| v.display()).unwrap_or_default();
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
                    print!(
                        "{}",
                        args.iter()
                            .map(|v| v.display())
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                    Ok(Value::None)
                }
                "println" | "print_line" => {
                    println!(
                        "{}",
                        args.iter()
                            .map(|v| v.display())
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                    Ok(Value::None)
                }
                "eprint" | "error" => {
                    eprintln!(
                        "{}",
                        args.iter()
                            .map(|v| v.display())
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                    Ok(Value::None)
                }
                _ => interp.err_at(ctx, span, "NameError", &format!("unknown io.{op}")),
            }
        }
        // `clock.now` is the deterministic epoch (hermetic runs + VM parity);
        // `clock.wall_*`/`clock.mono_ms` read the real wall clock (§3.6).
        ("clock", op) => interp.clock_op(ctx, op, span),
        ("csv", "read_rows") => {
            let p = args.first().map(|v| v.display()).unwrap_or_default();
            read_csv(interp, &p)
        }
        ("json", "parse") | ("json", "read") | ("json", "items") => {
            let p = args.first().map(|v| v.display()).unwrap_or_default();
            let path = match interp.project_path(&p) {
                Ok(path) => path,
                Err(e) => return interp.err_at(ctx, span, "Denied", &e),
            };
            match std::fs::read_to_string(&path) {
                Ok(text) => Ok(json::parse(&text).unwrap_or(Value::None)),
                Err(_) => Ok(Value::None),
            }
        }
        // Serialize a value to a JSON string; `decode` parses a JSON string back
        // (the string counterparts of `parse`, which reads a file).
        ("json", "stringify") | ("json", "dumps") | ("json", "encode") => Ok(Value::str(
            json::to_json(&args.first().cloned().unwrap_or(Value::None)),
        )),
        ("json", "decode") | ("json", "loads") => {
            let s = args.first().map(|v| v.display()).unwrap_or_default();
            Ok(json::parse(&s).unwrap_or(Value::None))
        }
        // YAML config surface (LANGUAGE §5.15): `parse`/`read` load a file,
        // `decode`/`loads` parse a string — same value model as `json`, so both
        // feed the config overlay identically. Malformed YAML errors loudly.
        ("yaml", "parse") | ("yaml", "read") => {
            let p = args.first().map(|v| v.display()).unwrap_or_default();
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
            let s = args.first().map(|v| v.display()).unwrap_or_default();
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
        rows.push(Value::Dict(Rc::new(RefCell::new(map))));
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

/// Build a filled tensor from a shape list argument (`zeros([2,3])`).
fn fill_tensor(args: &[Value], v: f64) -> Value {
    let shape: Vec<usize> = match args.first() {
        Some(Value::List(items)) => items
            .borrow()
            .iter()
            .filter_map(|x| x.as_f64())
            .map(|n| n as usize)
            .collect(),
        Some(other) => match other.as_f64() {
            Some(n) => vec![n as usize],
            None => Vec::new(),
        },
        None => Vec::new(),
    };
    let n: usize = shape
        .iter()
        .product::<usize>()
        .max(if shape.is_empty() { 1 } else { 0 });
    crate::tensor::tensor(shape, vec![v; n])
}

/// Flatten a tensor / vector-ish value to its element data (for reductions).
fn tensor_data(v: Option<&Value>) -> Vec<f64> {
    match v.and_then(crate::tensor::as_tensor) {
        Some(t) => t.data.clone(),
        None => as_list(v).iter().filter_map(|x| x.as_f64()).collect(),
    }
}

/// Rust std elementwise math functions by name.
fn math_fn(name: &str) -> Option<fn(f64) -> f64> {
    Some(match name {
        "cos" => f64::cos,
        "sin" => f64::sin,
        "tan" => f64::tan,
        "acos" => f64::acos,
        "asin" => f64::asin,
        "atan" => f64::atan,
        "exp" => f64::exp,
        "ln" | "log" => f64::ln,
        "log2" => f64::log2,
        "log10" => f64::log10,
        "sqrt" => f64::sqrt,
        "abs" => f64::abs,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "round" => f64::round,
        "tanh" => f64::tanh,
        "sign" | "sgn" => f64::signum,
        _ => return None,
    })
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

fn num1(args: &[Value], ff: fn(f64) -> f64, fi: fn(i64) -> i64) -> Value {
    match args.first() {
        Some(Value::Int(i)) => Value::Int(fi(*i)),
        Some(v) => Value::Float(ff(v.as_f64().unwrap_or(0.0))),
        None => Value::Int(0),
    }
}

/// The orderable kind of a homogeneous sequence, for `sorted`/`min`/`max`.
#[derive(PartialEq, Clone, Copy)]
enum OrdKind {
    Empty,
    Numeric,
    Text,
}

/// Classify a sequence's element kind, or report the first incomparable pair —
/// numbers and strings don't order against each other (as in Python).
fn classify_order(items: &[Value]) -> Result<OrdKind, (String, String)> {
    let mut kind: Option<OrdKind> = None;
    for v in items {
        let k = match v {
            Value::Int(_) | Value::Float(_) | Value::Bool(_) => OrdKind::Numeric,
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
        Ok(OrdKind::Numeric) => Ok(fold_num(args, if want_max { f64::max } else { f64::min })),
        Err((x, y)) => interp.err_at(
            ctx,
            span,
            "TypeError",
            &format!("'<' not supported between instances of '{x}' and '{y}'"),
        ),
    }
}

fn fold_num(args: &[Value], f: fn(f64, f64) -> f64) -> Value {
    // min/max over either explicit args or a single list argument.
    let items: Vec<Value> = if args.len() == 1 {
        as_list(args.first())
    } else {
        args.to_vec()
    };
    let mut any_float = false;
    let mut acc: Option<f64> = None;
    for v in &items {
        if matches!(v, Value::Float(_)) {
            any_float = true;
        }
        if let Some(x) = v.as_f64() {
            acc = Some(match acc {
                Some(a) => f(a, x),
                None => x,
            });
        }
    }
    match acc {
        Some(a) if any_float => Value::Float(a),
        Some(a) => Value::Int(a as i64),
        None => Value::None,
    }
}

/// Deterministic mock completion for `generate`/`generate_stream` when no real
/// model is configured — a labelled, prompt-derived reply so streaming is
/// demonstrable and tests are stable without a model.
pub(crate) fn mock_completion(prompt: &str) -> String {
    let head: Vec<&str> = prompt.split_whitespace().take(12).collect();
    format!("(mock) Acknowledged: {}", head.join(" "))
}

fn cast_float(v: Option<&Value>) -> f64 {
    match v {
        // A string converts by trimming + parsing (`float("3.14")` == 3.14) —
        // the raw `as_f64` on a Str returns None and used to silently give 0.0.
        Some(Value::Str(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        Some(other) => other.as_f64().unwrap_or(0.0),
        None => 0.0,
    }
}

fn cast_int(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Int(i)) => *i,
        Some(Value::Float(f)) => *f as i64,
        Some(Value::Bool(b)) => *b as i64,
        Some(Value::Str(s)) => s
            .trim()
            .parse::<i64>()
            .unwrap_or_else(|_| util::longest_int(s).unwrap_or(0)),
        _ => 0,
    }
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
