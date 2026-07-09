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

use sema_core::ast::{BridgeDecl, FnDef, StmtKind, Type};
use sema_core::span::Span;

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
            let link = directive_str(decl, "link").map(|(path, kw)| (path, kw.get("sha256").cloned()));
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
            self.c_bridge_call(ctx, &target, name, params, span)
        } else {
            return None;
        };
        match outcome {
            BridgeOutcome::Value(v) => {
                let coerced = ret.as_ref().map(|t| self.coerce_to_type(v.clone(), t)).unwrap_or(v);
                Some(Ok(coerced))
            }
            BridgeOutcome::Error(e) => Some(Err(e)),
            // Toolchain unavailable: recoverable degradation (§5.40) — journaled,
            // never silent. Strict mode turns it into a hard error.
            BridgeOutcome::Unavailable(why) => {
                self.journal.record("bridge.unavailable", &[("fn", name.to_string()), ("reason", why.clone())]);
                if self.strict {
                    Some(self.err_at(ctx, span, "BridgeError", &format!("bridge {name}: {why} (SEMA_STRICT)")))
                } else {
                    None
                }
            }
        }
    }

    /// Coerce a JSON-shaped foreign return into the def's declared Sema type.
    pub(crate) fn coerce_to_type(&self, v: Value, ty: &Type) -> Value {
        let name = type_last_name(ty);
        match name.as_str() {
            "int" | "i64" | "i32" | "u64" | "u32" | "i16" | "u16" | "i8" | "u8" => match v {
                Value::Int(_) => v,
                other => Value::Int(other.as_f64().map(|f| f as i64).unwrap_or(0)),
            },
            "f32" | "f64" | "float" => Value::Float(v.as_f64().unwrap_or(0.0)),
            "bool" => Value::Bool(v.truthy()),
            "str" | "String" => match v {
                Value::Str(_) => v,
                other => Value::str(other.display()),
            },
            "list" | "List" | "set" | "Set" => {
                let inner = type_arg(ty, 0);
                match v {
                    Value::List(items) => {
                        let coerced: Vec<Value> = items
                            .borrow()
                            .iter()
                            .map(|e| match &inner {
                                Some(t) => self.coerce_to_type(e.clone(), t),
                                None => e.clone(),
                            })
                            .collect();
                        Value::list(coerced)
                    }
                    // A list field must always decode to a list; a non-array
                    // value (scalar/object/fn) becomes an empty list, never a
                    // non-iterable — no fabricated typed contents.
                    _ => Value::list(Vec::new()),
                }
            }
            "Option" => match v {
                Value::None => Value::None,
                inner => match type_arg(ty, 0) {
                    Some(t) => self.coerce_to_type(inner, &t),
                    None => inner,
                },
            },
            _ => {
                // Enum from its variant name (e.g. TS returns "low" -> RiskLevel.low).
                if let Some(info) = self.enums.get(&name) {
                    if let Value::Str(s) = &v {
                        let want = s.as_str();
                        if let Some(var) = info.variants.iter().find(|vn| vn.as_str() == want) {
                            return Value::enum_val(&name, var, Vec::new());
                        }
                        if let Some(var) = info.variants.iter().find(|vn| vn.eq_ignore_ascii_case(want)) {
                            return Value::enum_val(&name, var, Vec::new());
                        }
                    }
                    return v;
                }
                // Struct from a JSON object: coerce each declared field.
                if let Some(sinfo) = self.structs.get(&name) {
                    if let Value::Dict(d) = &v {
                        let d = d.borrow();
                        let mut fields = BTreeMap::new();
                        for f in &sinfo.decl.fields {
                            let fv = match d.get(&f.name) {
                                Some(x) => self.coerce_to_type(x.clone(), &f.ty),
                                None => self.zero_value(&f.ty),
                            };
                            fields.insert(f.name.clone(), fv);
                        }
                        return Value::Struct(Rc::new(crate::value::StructVal {
                            ty: name.clone(),
                            fields: std::cell::RefCell::new(fields),
                        }));
                    }
                }
                v
            }
        }
    }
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
                Err(e) => return BridgeOutcome::Error(self.flow_err(ctx, span, "BridgeError", &format!("cannot read {rel}: {e}"))),
            }
        } else {
            return BridgeOutcome::Error(self.flow_err(ctx, span, "BridgeError", &format!("python bridge {name}: no source (from/inline)")));
        };

        // Toolchain check first, so "no python3" is Unavailable, not an error.
        if let Err(e) = self.ensure_py() {
            return BridgeOutcome::Unavailable(e);
        }
        self.journal.record("bridge.call", &[("lang", "python".into()), ("fn", name.to_string())]);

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
        let req = format!(
            "{{\"op\":\"modcall\",\"id\":\"{}\",\"name\":\"{}\",\"args\":{}}}",
            crate::json::escape(&target.cache_id),
            crate::json::escape(name),
            marshal_json_args(params)
        );
        match self.py_request(ctx, &req, span) {
            Ok(v) => BridgeOutcome::Value(v),
            Err(f) => BridgeOutcome::Error(f),
        }
    }

    /// Build a `Flow` error value (helper: `err_at` returns `Err`, unwrap it).
    pub(crate) fn flow_err(&mut self, ctx: &Ctx, span: Span, kind: &str, msg: &str) -> crate::errors::Flow {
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
            StmtKind::Directive { name: dn, body: Some(body), .. } if dn == "expose" => {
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
        if let StmtKind::Directive { name, args, kwargs, .. } = &stmt.kind {
            if name == kw {
                let path = args.first().and_then(expr_string)?;
                let kvs = kwargs.iter().filter_map(|(k, e)| expr_string(e).map(|v| (k.clone(), v))).collect();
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
            StmtKind::Directive { name, body: Some(body), .. } if name == "expose" => {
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

// -- JSON marshalling (bridge-aware: struct -> object, enum -> variant) -------

/// Marshal a Sema value to a JSON string for a foreign worker. Unlike the
/// pybridge object-handle marshaller, this fully serializes structs/enums so the
/// foreign side receives plain data (a dict / string / list / number).
pub(crate) fn value_to_json(v: &Value) -> String {
    match v {
        Value::None => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => {
            if f.is_finite() {
                f.to_string()
            } else {
                "null".into()
            }
        }
        Value::Sim(s) => s.to_string(),
        Value::Str(s) => format!("\"{}\"", crate::json::escape(s)),
        Value::List(items) => {
            let parts: Vec<String> = items.borrow().iter().map(value_to_json).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Tuple(items) => {
            let parts: Vec<String> = items.iter().map(value_to_json).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Embedding(e) => {
            let parts: Vec<String> = e.iter().map(|x| x.to_string()).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Dict(d) => {
            let parts: Vec<String> = d
                .borrow()
                .iter()
                .map(|(k, v)| format!("\"{}\":{}", crate::json::escape(k), value_to_json(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Struct(s) => {
            let parts: Vec<String> = s
                .fields
                .borrow()
                .iter()
                .map(|(k, v)| format!("\"{}\":{}", crate::json::escape(k), value_to_json(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Enum(e) => format!("\"{}\"", crate::json::escape(&e.variant)),
        other => format!("\"{}\"", crate::json::escape(&other.display())),
    }
}

pub(crate) fn marshal_json_args(args: &[Value]) -> String {
    let parts: Vec<String> = args.iter().map(value_to_json).collect();
    format!("[{}]", parts.join(","))
}
