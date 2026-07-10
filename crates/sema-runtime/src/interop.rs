//! Real foreign execution for declarative `bridge` blocks (§5.10 / §5.44).
//!
//! Replaces the tier-0 synthesize/kernel fallback for bridge-exposed defs with
//! genuine cross-language calls:
//!
//! - **`python.inline` / `python.isolated`** — run REAL Python through the
//!   persistent [`pybridge`](crate::pybridge) worker (a file `from "…py"` or an
//!   inline `begin python … end python` block).
//! - **`js.component`** — run REAL TypeScript/JavaScript through a persistent
//!   Node worker (Node ≥23 strips TS types natively).
//! - **`c.abi`** — call a REAL C symbol through `libloading`, building the shared
//!   library from the sibling `.c` when needed (see [`cabi`](crate::cabi)).
//!
//! Sema values marshal to JSON at the boundary (structs → objects, enums → their
//! variant name); the foreign return is coerced back to the def's declared type.
//! The caller's `require`/`ensure`/`check` then validate the crossing exactly as
//! before — the boundary is real, and still governed.
//!
//! Fallback is explicit, never silent (§5.40): if the foreign toolchain binary is
//! absent the crossing is journaled as `bridge.unavailable` and, outside
//! `SEMA_STRICT`, degrades to the synthesized result; a foreign runtime that
//! launches and then *fails* propagates its error.

use std::collections::BTreeMap;
use std::rc::Rc;

use num_traits::ToPrimitive;
use sema_core::ast::{BridgeDecl, FnDef, StmtKind, Type, TypeKind};
use sema_core::span::Span;

use crate::dict::DictVal;
use crate::errors::ExecResult;
use crate::interp::{type_last_name, Ctx, Interp};
use crate::value::Value;

/// What a bridge-exposed def needs to reach its real foreign implementation.
pub(crate) struct BridgeTarget {
    /// e.g. `python.inline`, `python.isolated`, `js.component`, `c.abi`.
    pub mode: String,
    /// `from "path"` — a source file relative to the project root.
    pub from: Option<String>,
    /// Inline `begin <lang> … end <lang>` source, if present.
    pub inline: Option<(String, String)>,
    /// `link "path" [sha256="…"]` for the C ABI.
    pub link: Option<(String, Option<String>)>,
    /// `symbol "name"` inside the expose def (C ABI).
    pub symbol: Option<String>,
    /// Stable id for module caching (module::bridge).
    pub cache_id: String,
}

impl Interp {
    /// Locate the bridge exposing `def` (matched by name *and* span so two
    /// bridges exposing the same fn name never collide). Returns None for a plain
    /// `ported def` (no bridge), letting the caller fall back.
    pub(crate) fn bridge_target_for(&self, name: &str, span: Span) -> Option<BridgeTarget> {
        for (bname, info) in &self.bridges {
            let decl = &info.decl;
            if !bridge_exposes(decl, name, span) {
                continue;
            }
            let inline = decl.items.iter().find_map(|s| match &s.kind {
                StmtKind::Foreign { lang, text } => Some((lang.clone(), text.clone())),
                _ => None,
            });
            let link =
                directive_str(decl, "link").map(|(path, kw)| (path, kw.get("sha256").cloned()));
            let symbol = expose_directive_str(decl, name, "symbol").map(|(s, _)| s);
            return Some(BridgeTarget {
                mode: decl.mode.clone(),
                from: decl.from.clone(),
                inline,
                link,
                symbol,
                cache_id: format!("{}::{bname}", info.module),
            });
        }
        None
    }

    /// Try to run a bridge-exposed def against its real foreign implementation.
    /// Returns `None` when `name` is not a bridge export (caller falls back to the
    /// kernel/synthesize path) or when the mode has no live backend yet.
    pub(crate) fn call_bridge(
        &mut self,
        ctx: &Ctx,
        name: &str,
        params: &[Value],
        def: &Rc<FnDef>,
    ) -> Option<ExecResult<Value>> {
        let target = self.bridge_target_for(name, def.span)?;
        let ret = def.ret.clone();
        let span = def.span;
        let outcome = if target.mode.starts_with("python") {
            self.py_bridge_call(ctx, &target, name, params, span)
        } else if target.mode.starts_with("js") || target.mode.starts_with("ts") {
            self.js_bridge_call(ctx, &target, name, params, span)
        } else if target.mode.starts_with("c") {
            if self.governed() {
                BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "GovernanceError",
                    "in-process C ABI calls are disabled for governed runs until the native bridge executes in an isolated worker",
                ))
            } else if self.debug_protocol_active() {
                BridgeOutcome::Error(self.flow_err(
                    ctx,
                    span,
                    "DebugUnsupported",
                    "in-process C ABI calls are disabled under DAP because native stdout cannot be framed safely",
                ))
            } else {
                self.c_bridge_call(ctx, &target, name, params, def, span)
            }
        } else {
            return None;
        };
        match outcome {
            BridgeOutcome::Value(v) => match ret.as_ref() {
                Some(ty) => match self.coerce_to_type(v, ty) {
                    Ok(value) => Some(Ok(value)),
                    Err(reason) => Some(self.err_at(
                        ctx,
                        span,
                        "BridgeTypeError",
                        &format!(
                            "bridge {name} returned an invalid {}: {reason}",
                            type_last_name(ty)
                        ),
                    )),
                },
                None => Some(Ok(v)),
            },
            BridgeOutcome::Error(e) => Some(Err(e)),
            // Toolchain unavailable: recoverable degradation (§5.40) — journaled,
            // never silent. Strict mode turns it into a hard error.
            BridgeOutcome::Unavailable(why) => {
                self.journal.record(
                    "bridge.unavailable",
                    &[("fn", name.to_string()), ("reason", why.clone())],
                );
                if self.strict {
                    Some(self.err_at(
                        ctx,
                        span,
                        "BridgeError",
                        &format!("bridge {name}: {why} (SEMA_STRICT)"),
                    ))
                } else {
                    None
                }
            }
        }
    }

    /// Coerce a JSON-shaped foreign return into the def's declared Sema type.
    pub(crate) fn coerce_to_type(&self, v: Value, ty: &Type) -> Result<Value, String> {
        let TypeKind::Named { path, args } = &ty.kind else {
            return match &ty.kind {
                TypeKind::None if matches!(v, Value::None) => Ok(v),
                TypeKind::None => Err(format!("expected None, got {}", v.type_name())),
                TypeKind::Tuple(types) => self.coerce_external_tuple(v, types),
                TypeKind::Fn { .. } => {
                    Err("foreign JSON cannot represent a Sema function value".to_string())
                }
                TypeKind::Named { .. } => unreachable!(),
            };
        };
        let name = path.last().cloned().unwrap_or_default();
        match name.as_str() {
            "any" | "Any" => Ok(v),
            "None" | "none" if matches!(&v, Value::None) => Ok(v),
            "None" | "none" => Err(format!("expected None, got {}", v.type_name())),
            "int" | "Int" | "ZZ" | "i64" | "i32" | "u64" | "u32" | "i16" | "u16" | "i8" | "u8" => {
                coerce_external_integer(v, &name)
            }
            "f32" | "f64" | "float" => match v {
                Value::Int(value) => Ok(Value::Float(value as f64)),
                Value::BigInt(value) => value
                    .to_f64()
                    .filter(|value| value.is_finite())
                    .map(Value::Float)
                    .ok_or_else(|| "exact int is outside the finite f64 range".to_string()),
                value @ Value::Float(_) => Ok(value),
                other => Err(format!("expected {name}, got {}", other.type_name())),
            },
            "f8" | "f16" | "bf16" => Err(format!(
                "foreign JSON codec does not yet implement explicit {name} rounding"
            )),
            "QQ" | "Rational" | "rational" => crate::calls::coerce_exact_rational(v),
            "Tensor" | "tensor" => match v {
                value @ Value::Tensor(_) => Ok(value),
                other => crate::tensor::from_value(&other)
                    .map_err(|_| format!("expected Tensor, got {}", other.type_name())),
            },
            "bool" => match v {
                value @ Value::Bool(_) => Ok(value),
                other => Err(format!("expected bool, got {}", other.type_name())),
            },
            "str" | "String" => match v {
                value @ Value::Str(_) => Ok(value),
                other => Err(format!("expected {name}, got {}", other.type_name())),
            },
            "list" | "List" | "set" | "Set" => {
                if args.len() > 1 {
                    return Err(format!("{name} expects at most one type argument"));
                }
                let inner = args.first();
                match v {
                    Value::List(items) => {
                        let (coerced, changed) = {
                            let values = items.borrow();
                            self.coerce_sequence_values(&values, inner)?
                        };
                        if changed {
                            Ok(Value::list(coerced))
                        } else {
                            Ok(Value::List(items))
                        }
                    }
                    Value::Tensor(tensor) => {
                        let values = tensor_list_values(&tensor.shape, &tensor.data)?;
                        let (coerced, _) = self.coerce_sequence_values(&values, inner)?;
                        Ok(Value::list(coerced))
                    }
                    other => return Err(format!("expected {name}, got {}", other.type_name())),
                }
            }
            "dict" | "Dict" | "Map" => {
                if !matches!(args.len(), 0 | 2) {
                    return Err(format!("{name} expects zero or two type arguments"));
                }
                let Value::Dict(original) = v else {
                    return Err(format!("expected {name}, got {}", v.type_name()));
                };
                let (coerced, changed) = {
                    let values = original.borrow();
                    let mut coerced = DictVal::new();
                    let mut changed = false;
                    for (key, value) in values.entries() {
                        let coerced_key = match args.first() {
                            Some(key_type) => self.coerce_to_type(key.clone(), key_type)?,
                            None => key.clone(),
                        };
                        let coerced_value = match args.get(1) {
                            Some(value_type) => self.coerce_to_type(value.clone(), value_type)?,
                            None => value.clone(),
                        };
                        changed |= !same_runtime_representation(key, &coerced_key)
                            || !same_runtime_representation(value, &coerced_value);
                        if coerced
                            .try_insert(coerced_key, coerced_value)
                            .map_err(|error| format!("invalid coerced dictionary key: {error}"))?
                            .is_some()
                        {
                            return Err("dictionary key collision after type coercion".to_string());
                        }
                    }
                    (coerced, changed)
                };
                if changed {
                    Ok(Value::Dict(Rc::new(std::cell::RefCell::new(coerced))))
                } else {
                    Ok(Value::Dict(original))
                }
            }
            "tuple" | "Tuple" => self.coerce_external_tuple(v, args),
            "Option" if args.len() != 1 => {
                Err("Option expects exactly one type argument".to_string())
            }
            "Option" => match v {
                Value::None => Ok(Value::None),
                inner => self.coerce_to_type(inner, &args[0]),
            },
            _ => {
                // Enum from its variant name (e.g. TS returns "low" -> RiskLevel.low).
                if let Some(info) = self.enums.get(&name) {
                    if let Value::Enum(value) = &v {
                        if value.enum_name == name
                            && value.payload.is_empty()
                            && info.variants.contains(&value.variant)
                        {
                            return Ok(v);
                        }
                        return Err(format!(
                            "expected a valid nullary {name} variant, got {}",
                            v.display()
                        ));
                    }
                    if let Value::Str(s) = &v {
                        let want = s.as_str();
                        if let Some(var) = info.variants.iter().find(|vn| vn.as_str() == want) {
                            return Ok(Value::enum_val(&name, var, Vec::new()));
                        }
                    }
                    return Err(format!(
                        "expected a valid {name} variant, got {}",
                        v.display()
                    ));
                }
                // Struct from a JSON object: coerce each declared field.
                if let Some(sinfo) = self.structs.get(&name) {
                    let original = match &v {
                        Value::Struct(value) if value.ty == name => Some(value.clone()),
                        _ => None,
                    };
                    let source = match &v {
                        Value::Dict(values) => values
                            .borrow()
                            .string_entries()
                            .map_err(|_| format!("{name} object requires string field keys"))?
                            .into_iter()
                            .map(|(key, value)| (key.to_string(), value.clone()))
                            .collect(),
                        Value::Struct(value) if value.ty == name => value.fields.borrow().clone(),
                        _ => return Err(format!("expected {name} object, got {}", v.type_name())),
                    };
                    if let Some(extra) = source.keys().find(|key| {
                        !sinfo
                            .decl
                            .fields
                            .iter()
                            .any(|field| field.name == key.as_str())
                    }) {
                        return Err(format!("unknown field `{extra}` for {name}"));
                    }
                    let mut fields = BTreeMap::new();
                    let mut changed = false;
                    for field in &sinfo.decl.fields {
                        let value = source.get(&field.name).ok_or_else(|| {
                            format!("missing required field `{}` for {name}", field.name)
                        })?;
                        let coerced = self.coerce_to_type(value.clone(), &field.ty)?;
                        changed |= !same_runtime_representation(value, &coerced);
                        fields.insert(field.name.clone(), coerced);
                    }
                    if !changed {
                        if let Some(original) = original {
                            return Ok(Value::Struct(original));
                        }
                    }
                    return Ok(Value::Struct(Rc::new(crate::value::StructVal {
                        ty: name.clone(),
                        fields: std::cell::RefCell::new(fields),
                    })));
                }
                Err(format!(
                    "unsupported foreign return type `{name}`; use an explicit supported codec"
                ))
            }
        }
    }

    fn coerce_sequence_values(
        &self,
        values: &[Value],
        inner: Option<&Type>,
    ) -> Result<(Vec<Value>, bool), String> {
        let mut coerced = Vec::with_capacity(values.len());
        let mut changed = false;
        for value in values {
            let next = match inner {
                Some(element_type) => self.coerce_to_type(value.clone(), element_type)?,
                None => value.clone(),
            };
            changed |= !same_runtime_representation(value, &next);
            coerced.push(next);
        }
        Ok((coerced, changed))
    }

    fn coerce_external_tuple(&self, value: Value, types: &[Type]) -> Result<Value, String> {
        let values = match value {
            Value::List(values) => values.borrow().clone(),
            Value::Tuple(values) => values.as_ref().clone(),
            other => return Err(format!("expected tuple, got {}", other.type_name())),
        };
        if !types.is_empty() && values.len() != types.len() {
            return Err(format!(
                "expected tuple of length {}, got {}",
                types.len(),
                values.len()
            ));
        }
        let values = if types.is_empty() {
            values
        } else {
            values
                .into_iter()
                .zip(types)
                .map(|(value, ty)| self.coerce_to_type(value, ty))
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(Value::tuple(values))
    }
}

fn tensor_list_values(shape: &[usize], data: &[f64]) -> Result<Vec<Value>, String> {
    if shape.is_empty() {
        return Err("expected list, got Tensor scalar".to_string());
    }
    Ok(tensor_axis_values(shape, data))
}

fn tensor_axis_values(shape: &[usize], data: &[f64]) -> Vec<Value> {
    if shape.len() == 1 {
        return data.iter().copied().map(Value::Float).collect();
    }
    let stride = shape[1..].iter().product::<usize>();
    (0..shape[0])
        .map(|index| {
            let start = index * stride;
            let end = start + stride;
            Value::list(tensor_axis_values(&shape[1..], &data[start..end]))
        })
        .collect()
}

fn same_runtime_representation(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::None, Value::None) => true,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        (Value::Int(left), Value::Int(right)) => left == right,
        (Value::BigInt(left), Value::BigInt(right)) => left == right,
        (Value::Rational(left), Value::Rational(right)) => left == right,
        (Value::Float(left), Value::Float(right)) => left.to_bits() == right.to_bits(),
        (Value::Str(left), Value::Str(right)) => left == right,
        (Value::List(left), Value::List(right)) => Rc::ptr_eq(left, right),
        (Value::Dict(left), Value::Dict(right)) => Rc::ptr_eq(left, right),
        (Value::Tuple(left), Value::Tuple(right)) => Rc::ptr_eq(left, right),
        (Value::Struct(left), Value::Struct(right)) => Rc::ptr_eq(left, right),
        (Value::Enum(left), Value::Enum(right)) => Rc::ptr_eq(left, right),
        (Value::Tensor(left), Value::Tensor(right)) => Rc::ptr_eq(left, right),
        _ => false,
    }
}

fn coerce_external_integer(value: Value, ty: &str) -> Result<Value, String> {
    let value = match value {
        value @ (Value::Int(_) | Value::BigInt(_)) => value,
        Value::Float(value)
            if value.is_finite()
                && value.fract() == 0.0
                && value >= i64::MIN as f64
                && value < 9_223_372_036_854_775_808.0 =>
        {
            Value::Int(value as i64)
        }
        other => {
            return Err(format!(
                "expected exact integral {ty}, got {}",
                other.display()
            ))
        }
    };
    let valid = match ty {
        "int" | "Int" | "ZZ" => true,
        "i8" => value
            .as_i64_exact()
            .is_some_and(|value| i8::try_from(value).is_ok()),
        "u8" => value
            .as_u64_exact()
            .is_some_and(|value| u8::try_from(value).is_ok()),
        "i16" => value
            .as_i64_exact()
            .is_some_and(|value| i16::try_from(value).is_ok()),
        "u16" => value
            .as_u64_exact()
            .is_some_and(|value| u16::try_from(value).is_ok()),
        "i32" => value
            .as_i64_exact()
            .is_some_and(|value| i32::try_from(value).is_ok()),
        "u32" => value
            .as_u64_exact()
            .is_some_and(|value| u32::try_from(value).is_ok()),
        "u64" => value.as_u64_exact().is_some(),
        _ => value.as_i64_exact().is_some(),
    };
    valid
        .then_some(value.clone())
        .ok_or_else(|| format!("{} is outside the {ty} range", value.display()))
}

/// The result of attempting a real foreign crossing.
pub(crate) enum BridgeOutcome {
    Value(Value),
    Error(crate::errors::Flow),
    /// The foreign toolchain (interpreter / node / compiler) is not installed.
    Unavailable(String),
}

impl Interp {
    /// Run a `python.inline` / `python.isolated` bridge export against the real
    /// persistent Python worker.
    pub(crate) fn py_bridge_call(
        &mut self,
        ctx: &Ctx,
        target: &BridgeTarget,
        name: &str,
        params: &[Value],
        span: Span,
    ) -> BridgeOutcome {
        // Source: an inline `begin python … end python` block, or a file `from "…"`.
        let code = if let Some((_lang, text)) = &target.inline {
            // Inline blocks keep their in-Sema indentation; dedent for `exec`.
            dedent(text)
        } else if let Some(rel) = &target.from {
            match std::fs::read_to_string(self.root.join(rel)) {
                Ok(s) => s,
                Err(e) => {
                    return BridgeOutcome::Error(self.flow_err(
                        ctx,
                        span,
                        "BridgeError",
                        &format!("cannot read {rel}: {e}"),
                    ))
                }
            }
        } else {
            return BridgeOutcome::Error(self.flow_err(
                ctx,
                span,
                "BridgeError",
                &format!("python bridge {name}: no source (from/inline)"),
            ));
        };

        // Toolchain check first. Ungoverned development may degrade explicitly;
        // governed execution treats any confinement/toolchain failure as fatal.
        if let Err(e) = self.ensure_py() {
            if self.governed() {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "GovernanceError", &e));
            }
            return BridgeOutcome::Unavailable(e);
        }
        self.journal.record(
            "bridge.call",
            &[("lang", "python".into()), ("fn", name.to_string())],
        );

        // Load the module once (worker also guards duplicate exec).
        if self.bridge_loaded.insert(target.cache_id.clone()) {
            let req = format!(
                "{{\"op\":\"defmodule\",\"id\":\"{}\",\"code\":\"{}\"}}",
                crate::json::escape(&target.cache_id),
                crate::json::escape(&code)
            );
            if let Err(f) = self.py_request(ctx, &req, span) {
                self.bridge_loaded.remove(&target.cache_id);
                return BridgeOutcome::Error(f);
            }
        }
        let encoded_args = match marshal_json_args(params) {
            Ok(encoded) => encoded,
            Err(error) => {
                return BridgeOutcome::Error(self.flow_err(ctx, span, "JsonError", &error))
            }
        };
        let req = format!(
            "{{\"op\":\"modcall\",\"id\":\"{}\",\"name\":\"{}\",\"args\":{}}}",
            crate::json::escape(&target.cache_id),
            crate::json::escape(name),
            encoded_args
        );
        match self.py_request(ctx, &req, span) {
            Ok(v) => BridgeOutcome::Value(v),
            Err(f) => BridgeOutcome::Error(f),
        }
    }

    /// Build a `Flow` error value (helper: `err_at` returns `Err`, unwrap it).
    pub(crate) fn flow_err(
        &mut self,
        ctx: &Ctx,
        span: Span,
        kind: &str,
        msg: &str,
    ) -> crate::errors::Flow {
        match self.err_at::<Value>(ctx, span, kind, msg) {
            Err(f) => f,
            Ok(_) => unreachable!("err_at always returns Err"),
        }
    }
}

// -- AST helpers -------------------------------------------------------------

fn bridge_exposes(decl: &BridgeDecl, name: &str, span: Span) -> bool {
    for stmt in &decl.items {
        match &stmt.kind {
            StmtKind::Def(d) if d.name == name && d.span == span => return true,
            StmtKind::Directive {
                name: dn,
                body: Some(body),
                ..
            } if dn == "expose" => {
                for inner in body {
                    if let StmtKind::Def(d) = &inner.kind {
                        if d.name == name && d.span == span {
                            return true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// A top-level directive `kw "path" [k="v"]` in the bridge body -> (first string
/// arg, kwargs-as-strings).
fn directive_str(decl: &BridgeDecl, kw: &str) -> Option<(String, BTreeMap<String, String>)> {
    for stmt in &decl.items {
        if let StmtKind::Directive {
            name, args, kwargs, ..
        } = &stmt.kind
        {
            if name == kw {
                let path = args.first().and_then(expr_string)?;
                let kvs = kwargs
                    .iter()
                    .filter_map(|(k, e)| expr_string(e).map(|v| (k.clone(), v)))
                    .collect();
                return Some((path, kvs));
            }
        }
    }
    None
}

/// A directive `kw "arg"` inside a specific expose def's body (e.g. `symbol`).
fn expose_directive_str(decl: &BridgeDecl, fn_name: &str, kw: &str) -> Option<(String, ())> {
    fn scan(body: &[sema_core::ast::Stmt], fn_name: &str, kw: &str) -> Option<String> {
        for s in body {
            if let StmtKind::Def(d) = &s.kind {
                if d.name == fn_name {
                    for inner in &d.body {
                        if let StmtKind::Directive { name, args, .. } = &inner.kind {
                            if name == kw {
                                return args.first().and_then(expr_string);
                            }
                        }
                    }
                }
            }
        }
        None
    }
    for stmt in &decl.items {
        match &stmt.kind {
            StmtKind::Def(_) => {
                if let Some(s) = scan(std::slice::from_ref(stmt), fn_name, kw) {
                    return Some((s, ()));
                }
            }
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if name == "expose" => {
                if let Some(s) = scan(body, fn_name, kw) {
                    return Some((s, ()));
                }
            }
            _ => {}
        }
    }
    None
}

fn expr_string(e: &sema_core::ast::Expr) -> Option<String> {
    use sema_core::ast::{ExprKind, FStringPart, Lit};
    match &e.kind {
        ExprKind::Lit(Lit::Str(s)) => Some(s.clone()),
        ExprKind::FString(parts) if parts.len() == 1 => match &parts[0] {
            FStringPart::Lit(s) => Some(s.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Strip the common leading whitespace from every line (like Python's
/// `textwrap.dedent`), so an indented inline `begin <lang> … end` block execs.
fn dedent(src: &str) -> String {
    let min = src
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    src.lines()
        .map(|l| if l.len() >= min { &l[min..] } else { l })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn type_arg(ty: &Type, i: usize) -> Option<Type> {
    match &ty.kind {
        sema_core::ast::TypeKind::Named { args, .. } => args.get(i).cloned(),
        _ => None,
    }
}

/// Canonical JSON mapping shared by ordinary serialization and every worker.
pub(crate) fn value_to_json(value: &Value) -> Result<String, String> {
    crate::json::try_to_json(value).map_err(|error| error.to_string())
}

pub(crate) fn marshal_json_args(args: &[Value]) -> Result<String, String> {
    value_to_json(&Value::list(args.to_vec()))
}
