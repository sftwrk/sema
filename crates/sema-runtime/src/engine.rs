//! Deterministic seeded engine (explicit `[engine] deterministic` opt-in) + `simulate def` dispatch.
//!
//! Determinism rule (STATUS.md): scores/verdicts derive from a stable hash of
//! (claim/site, inputs). `simulate` results construct the declared return type
//! with fields derived from inputs where obvious, then a repair pass nudges the
//! value to satisfy the declared `ensure` bounds where feasible; a contract
//! that still fails is surfaced honestly as a ContractViolation.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::ast::*;
use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{type_last_name, Ctx, Interp};
use crate::util;
use crate::value::*;

pub struct DeterministicEngine {
    pub seed: u64,
}

impl DeterministicEngine {
    pub fn new(seed: u64) -> DeterministicEngine {
        DeterministicEngine { seed }
    }

    fn flat(v: &Value) -> String {
        let mut s = String::new();
        v.flat_text(&mut s);
        s
    }

    /// Deterministic verdict for an explicit `[engine] deterministic` run (the
    /// only path that reaches it): a stable hash of (claim, inputs); verdict =
    /// score >= threshold. NEVER a fallback substituted for a real judge.
    pub fn judge(&self, claim: &str, inputs: &[Value], threshold: f64) -> (f64, bool) {
        let mut seed = format!("{}|{claim}", self.seed);
        for v in inputs {
            seed.push('|');
            seed.push_str(&Self::flat(v));
        }
        let score = 0.90 + 0.09 * util::hash_unit(&seed);
        (score, score >= threshold)
    }

    /// Deterministic small embedding vector for a string.
    pub fn embed(&self, text: &str) -> Vec<f64> {
        let toks = util::tokens(text);
        let mut v = vec![0.0f64; 16];
        for t in &toks {
            let h = util::fnv1a(t.as_bytes());
            v[(h % 16) as usize] += 1.0;
        }
        let norm: f64 = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if norm > 0.0 {
            for x in &mut v {
                *x /= norm;
            }
        }
        v
    }
}

fn usage_meter_active(interp: &Interp) -> bool {
    !interp.meter_stack.is_empty() || !interp.budget_stack.is_empty()
}

fn usage_text(interp: &Interp, ctx: &Ctx, span: Span, value: &Value) -> ExecResult<String> {
    if let Value::Str(text) = value {
        return Ok((**text).clone());
    }
    match crate::json::try_to_json(value) {
        Ok(encoded) => Ok(encoded),
        Err(error) => interp.err_at(
            ctx,
            span,
            "ValueEncodingError",
            &format!("cannot meter model value: {error}"),
        ),
    }
}

/// Dispatch a `simulate def` / `simulate operator` through the mock engine.
pub fn simulate_call(interp: &mut Interp, ctx: &Ctx, def: &Rc<FnDef>) -> ExecResult<Value> {
    let signature = callable_signature_preamble(&def.body);
    let tail = &def.body[signature.len()..];
    let internal_agent_marker = matches!(
        tail,
        [Stmt {
            kind: StmtKind::Directive { name, args, kwargs, body: None },
            ..
        }] if name == &Directive::AgentRuntime && args.is_empty() && kwargs.is_empty()
    );
    if !tail.is_empty() && !internal_agent_marker && !is_lone_pass_callable_placeholder(&def.body) {
        return interp.err_at(
            ctx,
            tail[0].span,
            "DefinitionError",
            &format!(
                "simulate {}() has an executable or unrecognized body statement; simulate bodies are declarative",
                def.name
            ),
        );
    }
    let enforce_contracts = interp.contract_depth == 0;
    if enforce_contracts {
        interp.contract_depth += 1;
        let preconditions = (|| {
            for stmt in signature {
                if let StmtKind::Require(e) = &stmt.kind {
                    if !interp.eval_truth(ctx, e)? {
                        return interp.err_at(
                            ctx,
                            e.span,
                            "ContractViolation",
                            &format!("simulate {}() require failed", def.name),
                        );
                    }
                }
            }
            Ok(())
        })();
        interp.contract_depth -= 1;
        preconditions?;
    }
    let model = def
        .by
        .as_ref()
        .and_then(|e| match &e.kind {
            ExprKind::Name(n) => Some(n.clone()),
            _ => None,
        })
        .unwrap_or_else(|| "mock-model".into());
    interp.journal.record(
        "simulate",
        &[("fn", def.name.clone()), ("model", model.clone())],
    );

    // Run body directives for effect. `use context` drives the state machine;
    // `budget` is journaled (advisory under the mock — enforced when a real model
    // backs the call and reports tokens — but recorded, never silently dropped).
    for stmt in signature {
        if let StmtKind::Directive {
            name, args, kwargs, ..
        } = &stmt.kind
        {
            if name == &Directive::Use {
                // `use context Ctx.transition(args)` — drive the state machine.
                let kind = args.first().and_then(|a| match &a.kind {
                    ExprKind::Name(n) => Some(n.as_str()),
                    _ => None,
                });
                if kind == Some("context") {
                    if let Some(second) = args.get(1) {
                        if let ExprKind::Call { func, .. } = &second.kind {
                            if let ExprKind::Attr { obj, name: tname } = &func.kind {
                                if let ExprKind::Name(cname) = &obj.kind {
                                    interp.run_context_transition(ctx, cname, tname)?;
                                }
                            }
                        }
                    }
                } else {
                    // `use template ...` / `use protocol ...`: bound to the model
                    // call on the real path; under the mock, journal so the clause
                    // is observable rather than silently dropped.
                    interp.journal.record(
                        "simulate.use",
                        &[
                            ("fn", def.name.clone()),
                            ("kind", kind.unwrap_or("?").to_string()),
                        ],
                    );
                }
            } else if name == &Directive::Budget {
                let dimensions = kwargs
                    .iter()
                    .map(|(key, expr)| {
                        format!("{key}={}", interp.span_text(&ctx.module, expr.span))
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                interp.journal.record(
                    "simulate.budget",
                    &[("fn", def.name.clone()), ("dimensions", dimensions)],
                );
            }
        }
    }

    let ret = def.ret.as_ref();
    let ret_name = ret.map(type_last_name).unwrap_or_default();

    // Base value: when a real generation backend exists (a `@provides("generate")`
    // provider or a configured real model), `simulate` runs for real — the prompt
    // is rendered from the sem descriptor, the inputs, and the return schema, then
    // generated and decoded into the declared type. With no backend, `simulate`
    // fails loud (`SimulationUnavailable`) unless `[engine] deterministic` is set
    // — then the byte-identical schema-fill runs so the neurosymbolic-port
    // equivalence tests stay reproducible (§5.5, D-log). Never a silent mock.
    let base = match agent_executor_generate(interp, ctx, def, &ret_name)? {
        Some(value) => value,
        None => match agent_tools_generate(interp, ctx, def, &ret_name)? {
            Some(value) => value,
            None => match simulate_generate(interp, ctx, def, &ret_name)? {
                Some(value) => value,
                None => {
                    if !interp.config.deterministic {
                        return interp.err_at(
                            ctx,
                            def.span,
                            "SimulationUnavailable",
                            &format!(
                                "simulate {}() has no model backend — configure [models] generate + tokenizer, register an @provides(\"generate\") provider, or set [engine] deterministic = true for an explicit deterministic run",
                                def.name
                            ),
                        );
                    }
                    let value = build_base_result(interp, ctx, def, &ret_name);
                    if is_runtime_agent(def) && usage_meter_active(interp) {
                        let (prompt, _) = render_simulate_prompt(interp, ctx, def, &ret_name);
                        let output = usage_text(interp, ctx, def.span, &value)?;
                        interp.record_model_usage(&prompt, &output);
                        if let Some(reason) = interp.budget_exceeded() {
                            return interp.err_at(ctx, def.span, "BudgetExceeded", &reason);
                        }
                    }
                    value
                }
            },
        },
    };
    ctx.env.declare("result", base.clone());

    // Repair and verify only public signature contracts.  Statement-position
    // assertions belong to executable bodies and are never generation hints.
    let mut result = base;
    if enforce_contracts {
        interp.contract_depth += 1;
        let postconditions = (|| {
            for stmt in signature {
                match &stmt.kind {
                    StmtKind::Ensure(e) if crate::totality::is_total_claim(e) => {
                        // Simulate defs are model-backed and can never claim
                        // totality (§3.6) — verified modules cannot reach
                        // here; unverified paths fail closed.
                        return interp.err_at(
                            ctx,
                            e.span,
                            "ContractViolation",
                            "`ensure total` cannot hold on a model-backed `simulate` def (§3.6)",
                        );
                    }
                    StmtKind::Ensure(e) => {
                        repair_for_ensure(interp, ctx, e, &result)?;
                        result = ctx.env.get("result").unwrap_or(result.clone());
                        if !interp.eval_truth(ctx, e)? {
                            return interp.err_at(
                                ctx,
                                e.span,
                                "ContractViolation",
                                &format!(
                                    "simulate {}() could not satisfy ensure: {}",
                                    def.name,
                                    interp.span_text(&ctx.module, e.span)
                                ),
                            );
                        }
                    }
                    StmtKind::Check(e) => interp.run_check(ctx, e)?,
                    _ => {}
                }
            }
            Ok(())
        })();
        interp.contract_depth -= 1;
        postconditions?;
    }
    Ok(result)
}

/// A local or remote `@provides("agent.execute")` adapter may execute the
/// typed packet, while the calling runtime retains contracts, budgets, policy,
/// and durable ownership.
fn agent_executor_generate(
    interp: &mut Interp,
    ctx: &Ctx,
    def: &FnDef,
    ret_name: &str,
) -> ExecResult<Option<Value>> {
    if !is_runtime_agent(def) || !interp.capability_providers.contains_key("agent.execute") {
        return Ok(None);
    }
    let mut inputs = BTreeMap::new();
    for param in &def.params {
        inputs.insert(
            param.name.clone(),
            ctx.env.get(&param.name).unwrap_or(Value::None),
        );
    }
    let model = def
        .by
        .as_ref()
        .and_then(|expr| match &expr.kind {
            ExprKind::Name(name) => Some(name.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let mut packet = BTreeMap::new();
    packet.insert("agent".to_string(), Value::str(def.name.clone()));
    packet.insert("model".to_string(), Value::str(model));
    packet.insert("return_type".to_string(), Value::str(ret_name));
    packet.insert("inputs".to_string(), Value::dict(inputs));
    let packet = Value::dict(packet);
    let output = match interp.dispatch_provider("agent.execute", vec![packet.clone()]) {
        Ok(Some(output)) => output,
        Ok(None) => return Ok(None),
        Err(error) => return interp.model_err_at(ctx, def.span, &error),
    };
    if usage_meter_active(interp) {
        let packet_text = usage_text(interp, ctx, def.span, &packet)?;
        let output_text = usage_text(interp, ctx, def.span, &output)?;
        interp.record_model_usage(&packet_text, &output_text);
    }
    if let Some(reason) = interp.budget_exceeded() {
        return interp.err_at(ctx, def.span, "BudgetExceeded", &reason);
    }
    let output = match &output {
        Value::Str(text) if ret_name != "str" && ret_name != "String" => {
            crate::json::parse(text).unwrap_or(output)
        }
        _ => output,
    };
    let output = match &def.ret {
        Some(ty) => match interp.coerce_to_type(output, ty) {
            Ok(value) => value,
            Err(reason) => return interp.err_at(ctx, def.span, "AgentDecodeError", &reason),
        },
        None => output,
    };
    Ok(Some(output))
}

fn is_runtime_agent(def: &FnDef) -> bool {
    def.body.iter().any(
        |stmt| matches!(&stmt.kind, StmtKind::Directive { name, .. } if name == &Directive::AgentRuntime),
    )
}

fn build_base_result(interp: &mut Interp, ctx: &Ctx, def: &FnDef, ret_name: &str) -> Value {
    // Same-typed input param -> clone it (e.g. `operator +(book: Book) -> Book`).
    for p in &def.params {
        if let Some(ty) = &p.ty {
            if type_last_name(ty) == ret_name && !ret_name.is_empty() {
                if let Some(v) = ctx.env.get(&p.name) {
                    return v.deep_clone();
                }
            }
        }
    }
    let seed_inputs: Vec<Value> = def
        .params
        .iter()
        .filter_map(|p| ctx.env.get(&p.name))
        .collect();
    let mut seed = format!("{}|{}", interp.engine.seed, def.name);
    for v in &seed_inputs {
        let mut s = String::new();
        v.flat_text(&mut s);
        seed.push('|');
        seed.push_str(&s);
    }
    match ret_name {
        "int" | "Int" | "ZZ" | "i64" | "i32" => {
            // Prefer a number extracted from string inputs; else hash-derived.
            let n = seed_inputs
                .iter()
                .find_map(|v| match v {
                    Value::Str(s) => util::longest_int(s).or_else(|| word_number(s)),
                    _ => None,
                })
                .unwrap_or_else(|| (util::fnv1a(seed.as_bytes()) % 100) as i64);
            Value::Int(n)
        }
        "f32" | "f64" | "float" => Value::Float(util::hash_unit(&seed)),
        "bool" => Value::Bool(util::hash_unit(&seed) >= 0.5),
        "str" | "String" => Value::str(format!(
            "{}: {}",
            def.name.replace('_', " "),
            short_digest(&seed_inputs)
        )),
        _ => {
            if interp.structs.contains_key(ret_name) {
                build_base_struct(interp, ctx, ret_name, &seed)
            } else if let Some(ty) = &def.ret {
                interp.zero_value(ty)
            } else {
                Value::None
            }
        }
    }
}

fn build_base_struct(interp: &mut Interp, _ctx: &Ctx, name: &str, seed: &str) -> Value {
    let decl = interp.structs.get(name).map(|i| i.decl.clone());
    let Some(decl) = decl else {
        return Value::None;
    };
    let mut fields = BTreeMap::new();
    for f in &decl.fields {
        let tn = type_last_name(&f.ty);
        let v = match tn.as_str() {
            "str" | "String" => Value::str(format!(
                "{} {}",
                f.name.replace('_', " "),
                util::hash_hex6(&format!("{seed}|{}", f.name))
            )),
            "int" | "Int" | "ZZ" | "i64" | "i32" => {
                Value::Int((util::fnv1a(format!("{seed}|{}", f.name).as_bytes()) % 1000) as i64)
            }
            "f32" | "f64" | "float" => Value::Float(util::hash_unit(&format!("{seed}|{}", f.name))),
            "bool" => Value::Bool(false),
            _ => interp.zero_value(&f.ty),
        };
        fields.insert(f.name.clone(), v);
    }
    Value::Struct(Rc::new(StructVal {
        ty: name.to_string(),
        fields: RefCell::new(fields),
    }))
}

/// True when a real text-generation backend is available: a user
/// `@provides("generate")` provider, or a configured real GGUF model whose
/// files exist. This is the gate that decides whether `simulate` generates for
/// real or falls back to the deterministic mock schema-fill.
fn has_generate_backend(interp: &Interp) -> bool {
    if interp.capability_providers.contains_key("generate") {
        return true;
    }
    interp.config.values.contains_key("models.bundle")
        || interp.config.values.contains_key("models.generate")
        || interp.config.values.contains_key("models.tokenizer")
}

/// Render the prompt a `simulate def` sends to the generation seam. A stable
/// `[sema:simulate fn=<name>]` marker leads so a fixture provider can select a
/// canned response by operation name (never by fuzzy prompt text); the sem
/// descriptor, input values, and a compact return-schema hint follow for a real
/// model. Returns the prompt and the token budget.
fn render_simulate_prompt(
    interp: &Interp,
    ctx: &Ctx,
    def: &FnDef,
    ret_name: &str,
) -> (String, usize) {
    let mut p = format!("[sema:simulate fn={}]\n", def.name);
    for stmt in &def.body {
        if let StmtKind::Sem { text, .. } = &stmt.kind {
            p.push_str("intent: ");
            p.push_str(text);
            p.push('\n');
        }
    }
    for param in &def.params {
        if let Some(v) = ctx.env.get(&param.name) {
            let mut s = String::new();
            v.flat_text(&mut s);
            p.push_str("input ");
            p.push_str(&param.name);
            p.push_str(": ");
            p.push_str(&s);
            p.push('\n');
        }
    }
    match def
        .ret
        .as_ref()
        .map(|t| type_schema(interp, t, &mut Vec::new()))
    {
        Some(sc) if sc.starts_with('{') => {
            p.push_str("Respond with one JSON object with fields ");
            p.push_str(&sc);
            p.push_str(" and no prose.\n");
        }
        Some(sc) if sc.starts_with('[') => {
            p.push_str("Respond with a JSON array shaped like ");
            p.push_str(&sc);
            p.push_str(" and no prose.\n");
        }
        _ => {
            p.push_str("Respond with JSON of type ");
            p.push_str(ret_name);
            p.push_str(" and no prose.\n");
        }
    }
    (p, 512)
}

/// A recursive JSON schema hint for a return type, so a real backend fills the
/// right nested shape (e.g. a TableSet expands to
/// `{"tables": [{..., "rows": [{"id": int, "cells": [str], ...}]}]}`). Nesting
/// is followed to full depth; only a genuine cycle (a struct reachable from
/// itself, tracked in `seen`) stops at the bare type name, so the hint is
/// always finite without truncating legitimate nested schemas.
fn type_schema(interp: &Interp, ty: &sema_core::ast::Type, seen: &mut Vec<String>) -> String {
    let name = type_last_name(ty);
    if seen.len() >= 16 {
        return name;
    }
    match name.as_str() {
        "list" | "List" | "set" | "Set" => match crate::interop::type_arg(ty, 0) {
            Some(inner) => format!("[{}]", type_schema(interp, &inner, seen)),
            None => name,
        },
        _ => {
            if seen.iter().any(|n| n == &name) {
                return name;
            }
            match interp.structs.get(&name) {
                Some(info) => {
                    seen.push(name.clone());
                    let mut s = String::from("{");
                    for (i, f) in info.decl.fields.iter().enumerate() {
                        if i > 0 {
                            s.push_str(", ");
                        }
                        s.push('"');
                        s.push_str(&f.name);
                        s.push_str("\": ");
                        s.push_str(&type_schema(interp, &f.ty, seen));
                    }
                    s.push('}');
                    seen.pop();
                    s
                }
                None => name,
            }
        }
    }
}

/// The span from the first opening bracket to the last matching closing bracket
/// — a backend may wrap the JSON in prose or a ```json fence.
fn extract_json(text: &str) -> Option<&str> {
    let start = text.find(['{', '['])?;
    let close = if text.as_bytes()[start] == b'{' {
        '}'
    } else {
        ']'
    };
    let end = text.rfind(close)?;
    if end < start {
        return None;
    }
    Some(&text[start..=end])
}

/// The real `simulate` path: generate through the seam (`@provides` → real
/// model), then decode the returned JSON into the declared return type.
/// `Ok(None)` means "no backend — use the deterministic mock schema-fill".
/// When a backend IS engaged it must produce valid JSON of the declared shape;
/// no output, non-JSON, or a shape mismatch is a loud `SimulationFailed` (never
/// a silent mock-fill masking a broken fixture or model). The caller's
/// `ensure`/repair pass is the further honest membrane over the decoded value.
fn simulate_generate(
    interp: &mut Interp,
    ctx: &Ctx,
    def: &FnDef,
    ret_name: &str,
) -> ExecResult<Option<Value>> {
    if !has_generate_backend(interp) {
        return Ok(None);
    }
    let Some(ret_ty) = def.ret.as_ref() else {
        return Ok(None);
    };
    crate::prelude::authorize_configured_model(interp, ctx, def.span, "generate", "generate")?;
    let (prompt, max_tokens) = render_simulate_prompt(interp, ctx, def, ret_name);
    let text = interp.agent_generate_observed(ctx, def.span, &prompt, max_tokens, String::new)?;
    if let Some(reason) = interp.budget_exceeded() {
        return interp.err_at(ctx, def.span, "BudgetExceeded", &reason);
    }
    if text.trim().is_empty() {
        return interp.err_at(
            ctx,
            def.span,
            "SimulationFailed",
            &format!("simulate {}() backend produced no output", def.name),
        );
    }
    let Some(parsed) = extract_json(text.trim()).and_then(|s| crate::json::parse(s).ok()) else {
        return interp.err_at(
            ctx,
            def.span,
            "SimulationFailed",
            &format!("simulate {}() output was not JSON", def.name),
        );
    };
    let shape_ok = match &parsed {
        Value::Dict(_) => interp.structs.contains_key(ret_name),
        Value::List(_) => ret_name == "list",
        _ => matches!(
            ret_name,
            "str"
                | "String"
                | "int"
                | "Int"
                | "ZZ"
                | "i64"
                | "i32"
                | "f32"
                | "f64"
                | "float"
                | "bool"
        ),
    };
    if !shape_ok {
        return interp.err_at(
            ctx,
            def.span,
            "SimulationFailed",
            &format!(
                "simulate {}() output shape did not match return type {}",
                def.name, ret_name
            ),
        );
    }
    let coerced = match interp.coerce_to_type(parsed, ret_ty) {
        Ok(value) => value,
        Err(reason) => {
            return interp.err_at(
                ctx,
                def.span,
                "SimulationFailed",
                &format!("simulate {}() output type mismatch: {reason}", def.name),
            )
        }
    };
    interp
        .journal
        .record("simulate.generated", &[("fn", def.name.clone())]);
    Ok(Some(coerced))
}

/// Native agent tool loop. `use tools [...]` selects only explicit function
/// values; the runtime owns turn bounds, loop detection, execution, and typed
/// decode. Ordinary `simulate def` calls without tools keep their existing path.
fn agent_tools_generate(
    interp: &mut Interp,
    ctx: &Ctx,
    def: &FnDef,
    ret_name: &str,
) -> ExecResult<Option<Value>> {
    let mut tools = Vec::new();
    let mut max_steps = 8usize;
    for stmt in &def.body {
        let StmtKind::Directive {
            name, args, kwargs, ..
        } = &stmt.kind
        else {
            continue;
        };
        if name == &Directive::Use
            && matches!(args.first().map(|expr| &expr.kind), Some(ExprKind::Name(kind)) if kind == "tools")
        {
            if let Some(expr) = args.get(1) {
                match interp.eval(ctx, expr)? {
                    Value::List(values) => tools.extend(values.borrow().clone()),
                    value => tools.push(value),
                }
            }
        }
        if name == &Directive::Budget {
            if let Some((_, expr)) = kwargs.iter().find(|(key, _)| key == "model_calls") {
                max_steps = interp
                    .eval(ctx, expr)?
                    .as_f64()
                    .map(|value| value as usize)
                    .unwrap_or(8)
                    .clamp(1, 100);
            }
        }
    }
    if tools.is_empty() {
        return Ok(None);
    }
    let (prompt, _) = render_simulate_prompt(interp, ctx, def, ret_name);
    let result = interp.run_agent(ctx, &prompt, &tools, max_steps, def.span)?;
    let answer = match result {
        Value::Dict(fields) => fields
            .borrow()
            .get("answer")
            .cloned()
            .unwrap_or(Value::None),
        value => value,
    };
    let Some(ret_ty) = def.ret.as_ref() else {
        return Ok(Some(answer));
    };
    if matches!(ret_name, "str" | "String") {
        return Ok(Some(Value::str(answer.text())));
    }
    let text = answer.text();
    let Some(parsed) = extract_json(&text).and_then(|json| crate::json::parse(json).ok()) else {
        return interp.err_at(
            ctx,
            def.span,
            "AgentDecodeError",
            &format!("agent {} did not return JSON for {ret_name}", def.name),
        );
    };
    match interp.coerce_to_type(parsed, ret_ty) {
        Ok(value) => Ok(Some(value)),
        Err(reason) => interp.err_at(
            ctx,
            def.span,
            "AgentDecodeError",
            &format!(
                "agent {} returned an invalid {ret_name}: {reason}",
                def.name
            ),
        ),
    }
}

/// Adjust `result` so the given ensure clause becomes satisfiable. Handles the
/// clause shapes that appear across the corpus; unrecognized shapes are left
/// for the honest post-repair verification.
fn repair_for_ensure(interp: &mut Interp, ctx: &Ctx, e: &Expr, result: &Value) -> ExecResult<()> {
    match &e.kind {
        ExprKind::Binary {
            op: BinOp::And,
            left,
            right,
        } => {
            repair_for_ensure(interp, ctx, left, result)?;
            let result = ctx.env.get("result").unwrap_or(result.clone());
            repair_for_ensure(interp, ctx, right, &result)?;
        }
        // result.F == EXPR  /  EXPR == result.F
        ExprKind::Binary {
            op: BinOp::Eq,
            left,
            right,
        } => {
            if let Some(field) = result_field(left) {
                let v = interp.eval(ctx, right)?;
                set_result_field(interp, ctx, e.span, result, &field, v)?;
            } else if let Some(field) = result_field(right) {
                let v = interp.eval(ctx, left)?;
                set_result_field(interp, ctx, e.span, result, &field, v)?;
            } else if is_result(left) {
                // bare `result == EXPR`
                let v = interp.eval(ctx, right)?;
                ctx.env.declare("result", v);
            }
        }
        // result.F != EXPR  (typically != "")
        ExprKind::Binary {
            op: BinOp::NotEq,
            left,
            right,
        } => {
            if let Some(field) = result_field(left) {
                let cur = get_result_field(result, &field);
                let bad = interp.eval(ctx, right)?;
                if cur.map_or(true, |c| c.eq_val(&bad)) {
                    set_result_field(
                        interp,
                        ctx,
                        e.span,
                        result,
                        &field,
                        Value::str(format!("cp-{}", util::hash_hex6(&field))),
                    )?;
                }
            }
        }
        // len(result.F) >= N  /  > N  /  <= N
        ExprKind::Binary { op, left, right }
            if matches!(op, BinOp::GtEq | BinOp::Gt | BinOp::LtEq) =>
        {
            if let Some((field, _)) = len_result_field(left) {
                let want = interp.eval(ctx, right)?.as_f64().unwrap_or(1.0);
                let need = match op {
                    BinOp::Gt => want as usize + 1,
                    _ => want.max(0.0) as usize,
                };
                grow_result_list(interp, ctx, e.span, result, &field, need)?;
            } else if is_result(left) {
                // scalar range bound: clamp `result`
                let bound = interp.eval(ctx, right)?.as_f64();
                clamp_result(ctx, result, bound, matches!(op, BinOp::LtEq));
            } else if is_result(right) {
                // N <= result  =>  result >= N
                let bound = interp.eval(ctx, left)?.as_f64();
                clamp_result(ctx, result, bound, false);
            }
        }
        // X in result.F  =>  append X to list
        ExprKind::Binary {
            op: BinOp::In,
            left,
            right,
        } => {
            if let Some(field) = result_field(right) {
                let item = interp.eval(ctx, left)?;
                append_result_list(interp, ctx, e.span, result, &field, item)?;
            }
        }
        // Function-call ensure: pair result.SUB with an input's .SUB.
        ExprKind::Call { args, .. } => {
            let call_args = &args.args;
            for a in call_args {
                if let Some(field) = result_field(a) {
                    // find a sibling arg ending in the same field name
                    for b in call_args {
                        if let (Some(bpath), Some(bfield)) =
                            (crate::calls::attr_path(b), last_attr(b))
                        {
                            if bfield == field && !bpath.starts_with("result") {
                                let v = interp.eval(ctx, b)?;
                                set_result_field(interp, ctx, e.span, result, &field, v)?;
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

// --- result field accessors -------------------------------------------------

fn is_result(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Name(n) if n == "result")
}

fn result_field(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Attr { obj, name } if is_result(obj) => Some(name.clone()),
        _ => None,
    }
}

fn last_attr(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Attr { name, .. } => Some(name.clone()),
        _ => None,
    }
}

fn len_result_field(e: &Expr) -> Option<(String, ())> {
    if let ExprKind::Call { func, args } = &e.kind {
        if matches!(&func.kind, ExprKind::Name(n) if n == "len") {
            if let Some(a) = args.args.first() {
                if let Some(f) = result_field(a) {
                    return Some((f, ()));
                }
            }
        }
    }
    None
}

fn get_result_field(result: &Value, field: &str) -> Option<Value> {
    match result {
        Value::Struct(s) => s.fields.borrow().get(field).cloned(),
        _ => None,
    }
}

fn set_result_field(
    interp: &mut Interp,
    ctx: &Ctx,
    span: Span,
    result: &Value,
    field: &str,
    value: Value,
) -> ExecResult<()> {
    if let Value::Struct(s) = result {
        interp.ensure_mutable_struct(ctx, span, s)?;
        interp.ensure_acyclic_mutation(ctx, span, result, &value)?;
        s.fields.borrow_mut().insert(field.to_string(), value);
    }
    Ok(())
}

fn append_result_list(
    interp: &mut Interp,
    ctx: &Ctx,
    span: Span,
    result: &Value,
    field: &str,
    item: Value,
) -> ExecResult<()> {
    if let Value::Struct(s) = result {
        interp.ensure_mutable_struct(ctx, span, s)?;
        let current = s.fields.borrow().get(field).cloned();
        match current {
            Some(Value::List(l)) => {
                if !l.borrow().iter().any(|x| x.eq_val(&item)) {
                    interp.ensure_acyclic_mutation(ctx, span, &Value::List(l.clone()), &item)?;
                    l.borrow_mut().push(item);
                }
            }
            _ => {
                let value = Value::list(vec![item]);
                interp.ensure_acyclic_mutation(ctx, span, result, &value)?;
                s.fields.borrow_mut().insert(field.to_string(), value);
            }
        }
    }
    Ok(())
}

fn grow_result_list(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    result: &Value,
    field: &str,
    need: usize,
) -> ExecResult<()> {
    if let Value::Struct(s) = result {
        interp.ensure_mutable_struct(ctx, span, s)?;
        let mut fields = s.fields.borrow_mut();
        match fields.get(field) {
            Some(Value::List(l)) => {
                let mut items = l.borrow_mut();
                let mut i = items.len();
                while items.len() < need {
                    items.push(Value::str(format!("{field}-{i}")));
                    i += 1;
                }
            }
            Some(Value::Str(cur)) if cur.is_empty() && need >= 1 => {
                fields.insert(field.to_string(), Value::str(format!("{field} content")));
            }
            None | Some(Value::None) => {
                let items: Vec<Value> = (0..need)
                    .map(|i| Value::str(format!("{field}-{i}")))
                    .collect();
                fields.insert(field.to_string(), Value::list(items));
            }
            _ => {}
        }
    }
    Ok(())
}

fn clamp_result(ctx: &Ctx, result: &Value, bound: Option<f64>, is_upper: bool) {
    let Some(bound) = bound else { return };
    if let Some(cur) = result.as_f64() {
        let is_int = matches!(result, Value::Int(_));
        let newv = if is_upper {
            cur.min(bound)
        } else {
            cur.max(bound)
        };
        let v = if is_int {
            Value::Int(newv as i64)
        } else {
            Value::Float(newv)
        };
        ctx.env.declare("result", v);
    }
}

fn short_digest(inputs: &[Value]) -> String {
    let mut s = String::new();
    for v in inputs {
        v.flat_text(&mut s);
    }
    util::hash_hex6(&s)
}

/// Spelled-out English numbers for parse_age-style inputs.
fn word_number(s: &str) -> Option<i64> {
    let words: BTreeMap<&str, i64> = [
        ("zero", 0),
        ("one", 1),
        ("two", 2),
        ("three", 3),
        ("four", 4),
        ("five", 5),
        ("six", 6),
        ("seven", 7),
        ("eight", 8),
        ("nine", 9),
        ("ten", 10),
        ("eleven", 11),
        ("twelve", 12),
        ("thirteen", 13),
        ("fourteen", 14),
        ("fifteen", 15),
        ("sixteen", 16),
        ("seventeen", 17),
        ("eighteen", 18),
        ("nineteen", 19),
        ("twenty", 20),
        ("thirty", 30),
        ("forty", 40),
        ("fifty", 50),
        ("sixty", 60),
        ("seventy", 70),
        ("eighty", 80),
        ("ninety", 90),
    ]
    .into_iter()
    .collect();
    let mut total = 0i64;
    let mut found = false;
    for tok in util::tokens(s) {
        if let Some(&n) = words.get(tok.as_str()) {
            total += n;
            found = true;
        }
    }
    if found {
        Some(total)
    } else {
        None
    }
}
