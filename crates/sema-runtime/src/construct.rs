//! Struct construction, field coercion (`coerce by`), invariant checks, zero
//! values for a type, and JSON->typed boundary parsing (`Type.parse`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use num_traits::ToPrimitive;
use sema_core::ast::*;
use sema_core::span::Span;

use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{type_last_name, Ctx, Interp};
use crate::value::*;

impl Interp {
    pub fn construct_struct(
        &mut self,
        ctx: &Ctx,
        name: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let (decl, module) = match self.structs.get(name) {
            Some(info) => (info.decl.clone(), info.module.clone()),
            None => return self.err_at(ctx, span, "NameError", &format!("unknown struct {name}")),
        };
        let mut fields = BTreeMap::new();
        // Positional args map to declared field order.
        for (i, f) in decl.fields.iter().enumerate() {
            if let Some(v) = args.get(i) {
                fields.insert(f.name.clone(), v.clone());
            }
        }
        for (k, v) in kwargs {
            fields.insert(k, v);
        }
        // Defaults for any missing fields.
        for f in &decl.fields {
            if !fields.contains_key(&f.name) {
                let v = match &f.default {
                    Some(d) => self.eval(ctx, d)?,
                    None => self.zero_value(&f.ty),
                };
                fields.insert(f.name.clone(), v);
            }
        }
        let val = Value::Struct(Rc::new(StructVal {
            ty: name.to_string(),
            fields: RefCell::new(fields),
        }));
        self.check_invariants(ctx, &decl, module.as_str(), &val, span)?;
        Ok(val)
    }

    fn check_invariants(
        &mut self,
        ctx: &Ctx,
        decl: &StructDecl,
        module: &str,
        val: &Value,
        span: Span,
    ) -> ExecResult<()> {
        let scope = Ctx {
            module: module.to_string(),
            env: self.menv(module).child(),
        };
        if let Value::Struct(s) = val {
            for (k, v) in s.fields.borrow().iter() {
                scope.env.declare(k, v.clone());
            }
            scope.env.declare("self", val.clone());
        }
        for stmt in &decl.items {
            match &stmt.kind {
                StmtKind::Invariant(e) => {
                    if !self.eval_truth(&scope, e)? {
                        return self.err_at(
                            ctx,
                            span,
                            "ContractViolation",
                            &format!(
                                "{} invariant failed: {}",
                                decl.name,
                                self.span_text(&scope.module, e.span)
                            ),
                        );
                    }
                }
                StmtKind::Check(e) => self.run_check(&scope, e)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Default value for a declared type (empty collections, zeroed scalars,
    /// None for Option, first variant for a nullary enum).
    pub fn zero_value(&self, ty: &Type) -> Value {
        match &ty.kind {
            TypeKind::None => Value::None,
            TypeKind::Tuple(items) => {
                Value::tuple(items.iter().map(|t| self.zero_value(t)).collect())
            }
            TypeKind::Union(items) => items
                .first()
                .map(|item| self.zero_value(item))
                .unwrap_or(Value::None),
            TypeKind::Fn { .. } => Value::None,
            TypeKind::Named { path, args } => {
                let name = path.last().map(String::as_str).unwrap_or("");
                match name {
                    "int" | "Int" | "ZZ" | "i64" | "i32" | "u64" => Value::Int(0),
                    "QQ" | "Rational" | "rational" => {
                        Value::rational(num_bigint::BigInt::from(0), num_bigint::BigInt::from(1))
                            .expect("zero rational is within the exact resource ceiling")
                    }
                    "f32" | "f64" | "float" => Value::Float(0.0),
                    "bool" => Value::Bool(false),
                    "str" | "String" => Value::str(""),
                    "list" | "List" | "set" | "Set" => Value::list(Vec::new()),
                    "dict" | "Dict" | "map" | "Map" => Value::dict(BTreeMap::new()),
                    "Option" => Value::None,
                    "Sim" => Value::Sim(0.0),
                    "Embedding" => Value::Embedding(Rc::new(Vec::new())),
                    "Prompt" => Value::Prompt(Rc::new(PromptVal { lines: Vec::new() })),
                    _ => {
                        if let Some(info) = self.enums.get(name) {
                            if let Some(first) = info
                                .decl
                                .variants
                                .iter()
                                .find(|variant| variant.params.is_empty())
                            {
                                return Value::enum_val(name, &first.name, Vec::new());
                            }
                        }
                        if self.structs.contains_key(name) {
                            // Recursive placeholder struct with zeroed fields.
                            if let Some(sinfo) = self.structs.get(name) {
                                let mut fields = BTreeMap::new();
                                for f in &sinfo.decl.fields {
                                    // Guard against direct self-recursion.
                                    if type_last_name(&f.ty) == name {
                                        fields.insert(f.name.clone(), Value::None);
                                    } else {
                                        fields.insert(f.name.clone(), self.zero_value(&f.ty));
                                    }
                                }
                                return Value::Struct(Rc::new(StructVal {
                                    ty: name.to_string(),
                                    fields: RefCell::new(fields),
                                }));
                            }
                        }
                        let _ = args;
                        Value::None
                    }
                }
            }
        }
    }

    /// `SnapshotRow.parse(json_value)` — the typed boundary. Applies field
    /// `coerce by` and `where` clauses, then constructs; failures return an
    /// error `Flow` (so `?` propagates them as `Err(ContractViolation)`).
    pub fn parse_struct_json(&mut self, ctx: &Ctx, name: &str, raw: Value) -> Value {
        match self.try_parse_struct_json(ctx, name, raw) {
            Ok(v) => Value::ok(v),
            Err(Flow::Error(e)) => Value::err(e.value),
            Err(_) => Value::err(Value::error("ContractViolation", "parse aborted")),
        }
    }

    pub(crate) fn parse_struct_json_decl(
        &mut self,
        ctx: &Ctx,
        decl: Rc<StructDecl>,
        module: &str,
        raw: Value,
    ) -> Value {
        match self.try_parse_struct_json_decl(ctx, decl, module, raw) {
            Ok(v) => Value::ok(v),
            Err(Flow::Error(e)) => Value::err(e.value),
            Err(_) => Value::err(Value::error("ContractViolation", "parse aborted")),
        }
    }

    fn try_parse_struct_json(&mut self, ctx: &Ctx, name: &str, raw: Value) -> ExecResult<Value> {
        let (decl, module) = match self.structs.get(name) {
            Some(info) => (info.decl.clone(), info.module.clone()),
            None => {
                return Err(Flow::Error(RtError::new(
                    "NameError",
                    format!("unknown struct {name}"),
                )))
            }
        };
        self.try_parse_struct_json_decl(ctx, decl, &module, raw)
    }

    fn try_parse_struct_json_decl(
        &mut self,
        ctx: &Ctx,
        decl: Rc<StructDecl>,
        module: &str,
        raw: Value,
    ) -> ExecResult<Value> {
        let name = &decl.name;
        let src = match &raw {
            Value::Dict(map) => match map.borrow().string_entries() {
                Ok(entries) => entries
                    .into_iter()
                    .map(|(key, value)| (key.to_string(), value.clone()))
                    .collect(),
                Err(_) => {
                    return self.err_at(
                        ctx,
                        decl.fields
                            .first()
                            .map_or(Span::dummy(), |field| field.span),
                        "TypeError",
                        &format!("{name}.parse requires string field keys"),
                    )
                }
            },
            _ => BTreeMap::new(),
        };
        let scope = Ctx {
            module: module.to_string(),
            env: self.menv(module).child(),
        };
        let mut fields = BTreeMap::new();
        for f in &decl.fields {
            let mut v = src
                .get(&f.name)
                .cloned()
                .unwrap_or_else(|| self.zero_value(&f.ty));
            // coerce by <fn>: transform the raw scalar through a user function.
            if let Some(coerce) = &f.coerce_by {
                let fname = coerce.last().cloned().unwrap_or_default();
                if let Some(callee) = scope.env.get(&fname) {
                    v =
                        self.call_value(&scope, &callee, vec![raw_scalar(&v)], Vec::new(), f.span)?;
                }
            } else {
                v = self.coerce_scalar(&f.ty, v);
            }
            if let Some(w) = &f.where_ {
                let wscope = Ctx {
                    module: scope.module.clone(),
                    env: scope.env.child(),
                };
                wscope.env.declare("value", v.clone());
                if !self.eval_truth(&wscope, w)? {
                    return Err(Flow::Error(RtError::new(
                        "ContractViolation",
                        format!("{name}.{} failed its where-clause during parse", f.name),
                    )));
                }
            }
            fields.insert(f.name.clone(), v);
        }
        let val = Value::Struct(Rc::new(StructVal {
            ty: name.to_string(),
            fields: RefCell::new(fields),
        }));
        self.check_invariants(ctx, &decl, module, &val, f_span(&decl))?;
        Ok(val)
    }

    /// Light scalar coercion at typed boundaries (int<->float, str numbers).
    fn coerce_scalar(&self, ty: &Type, v: Value) -> Value {
        let name = type_last_name(ty);
        match (name.as_str(), &v) {
            ("i64" | "int" | "Int" | "ZZ" | "i32", Value::Float(f)) => Value::Int(*f as i64),
            ("int" | "Int" | "ZZ", Value::Str(s)) => Value::parse_integer(s.trim()).unwrap_or(v),
            ("i64" | "i32", Value::Str(s)) => s.trim().parse::<i64>().map(Value::Int).unwrap_or(v),
            ("f32" | "f64" | "float", Value::Int(i)) => Value::Float(*i as f64),
            ("f32" | "f64" | "float", Value::BigInt(i)) => i
                .to_f64()
                .filter(|value| value.is_finite())
                .map(Value::Float)
                .unwrap_or(v),
            ("f32" | "f64" | "float", Value::Str(s)) => {
                s.trim().parse::<f64>().map(Value::Float).unwrap_or(v)
            }
            _ => v,
        }
    }
}

fn raw_scalar(v: &Value) -> Value {
    v.clone()
}

fn f_span(decl: &StructDecl) -> Span {
    decl.fields.first().map(|f| f.span).unwrap_or(Span::dummy())
}
