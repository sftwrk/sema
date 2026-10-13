//! Native tool calling (LANGUAGE §5.41).
//!
//! Tool calling has always been an afterthought bolted onto models. In Sema a
//! **Sema function *is* a tool**: pass functions to `tools.run` and the runtime
//! introspects each one's name, parameters, and doc into a schema, drives the
//! agentic loop (model emits a call → execute the real function → feed the
//! result back → repeat until a final answer), and returns the answer + a trace.
//!
//! The wire protocol is the model-agnostic text form (`<tool_call>{...}</tool_call>`,
//! the open-source gold standard used by dentate) so it works on *any* model with
//! no native tool-calling API; provider-native formats (OpenAI/Anthropic) are an
//! adapter behind the same surface. Guardrails: bounded steps, unknown-tool and
//! tool-error recovery (logged, never crashing — §5.40), and tool-result
//! truncation so a huge result can't blow the context.

use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::ast::{ParamKind, Type};
use sema_core::span::Span;

use crate::errors::{ExecResult, Flow};
use crate::interp::{Ctx, Interp};
use crate::value::{FnVal, Value};

fn type_name(t: &Option<Type>) -> String {
    match t {
        Some(ty) => crate::interp::type_last_name(ty),
        None => "any".to_string(),
    }
}

/// Build a tool schema dict {name, description, parameters:[{name,type}]} from a
/// Sema function value. Returns (name, fn, schema).
fn tool_of(v: &Value) -> Option<(String, Rc<FnVal>, Value)> {
    let f = match v {
        Value::Fn(f) => f.clone(),
        _ => return None,
    };
    let def = &f.def;
    let params: Vec<Value> = def
        .params
        .iter()
        .filter(|p| matches!(p.kind, ParamKind::Normal) && p.name != "self")
        .map(|p| {
            let mut m: BTreeMap<String, Value> = BTreeMap::new();
            m.insert("name".into(), Value::str(p.name.clone()));
            m.insert("type".into(), Value::str(type_name(&p.ty)));
            Value::dict(m)
        })
        .collect();
    let mut schema: BTreeMap<String, Value> = BTreeMap::new();
    schema.insert("name".into(), Value::str(def.name.clone()));
    schema.insert("description".into(), Value::str(fn_doc(&f)));
    schema.insert("parameters".into(), Value::list(params));
    Some((def.name.clone(), f, Value::dict(schema)))
}

/// A function's description = a leading `sem "..."` descriptor if present.
fn fn_doc(f: &Rc<FnVal>) -> String {
    use sema_core::ast::StmtKind;
    for stmt in &f.def.body {
        match &stmt.kind {
            StmtKind::Sem { text, .. } => return text.clone(),
            _ => break,
        }
    }
    String::new()
}

/// Render the tool list into a system prompt (text protocol).
fn system_prompt(schemas: &[Value]) -> String {
    let mut s = String::from(
        "You can call tools. To call one, output EXACTLY <tool_call>{\"name\":\"<tool>\",\"arguments\":{...}}</tool_call> then stop. \
         You will receive <tool_result>...</tool_result>; then continue. Answer normally (no tool_call) when done.\nTools:\n",
    );
    for sc in schemas {
        if let Value::Dict(d) = sc {
            let d = d.borrow();
            let name = d.get("name").map(Value::text).unwrap_or_default();
            let desc = d.get("description").map(Value::text).unwrap_or_default();
            let params = d.get("parameters").map(Value::text).unwrap_or_default();
            s.push_str(&format!("- {name}({params}): {desc}\n"));
        }
    }
    s
}

/// Parse the exact tool-call wire form. An answer with no protocol marker is a
/// final answer; once either marker appears, malformed framing/JSON/schema is a
/// protocol error and must never be laundered into a successful final answer.
fn parse_tool_call(text: &str) -> Result<Option<Value>, String> {
    const OPEN: &str = "<tool_call>";
    const CLOSE: &str = "</tool_call>";

    let text = text.trim();
    if !text.contains(OPEN) && !text.contains(CLOSE) {
        return Ok(None);
    }
    let body = text
        .strip_prefix(OPEN)
        .and_then(|rest| rest.strip_suffix(CLOSE))
        .ok_or_else(|| {
            "tool call must contain exactly one complete protocol envelope".to_string()
        })?;
    if body.contains(OPEN) || body.contains(CLOSE) {
        return Err("nested or repeated tool-call envelopes are invalid".to_string());
    }
    let call = crate::json::parse(body.trim())
        .map_err(|error| format!("tool call contains invalid JSON: {error}"))?;
    let Value::Dict(fields) = &call else {
        return Err("tool call payload must be an object".to_string());
    };
    let fields = fields.borrow();
    if fields.len() != 2 || !fields.contains_key("name") || !fields.contains_key("arguments") {
        return Err("tool call must contain exactly `name` and `arguments`".to_string());
    }
    match fields.get("name") {
        Some(Value::Str(name)) if !name.trim().is_empty() => {}
        _ => return Err("tool call `name` must be a non-empty string".to_string()),
    }
    if !matches!(fields.get("arguments"), Some(Value::Dict(_))) {
        return Err("tool call `arguments` must be an object".to_string());
    }
    crate::value::reject_rational_boundary(
        fields.get("arguments").expect("validated arguments field"),
        "model tool protocol",
    )?;
    crate::value::reject_typed_map_boundary(
        fields.get("arguments").expect("validated arguments field"),
        "model tool protocol",
    )?;
    drop(fields);
    Ok(Some(call))
}

fn dict_get(d: &Value, key: &str) -> Option<Value> {
    match d {
        Value::Dict(m) => m.borrow().get(key).cloned(),
        _ => None,
    }
}

impl Interp {
    pub(crate) fn tools_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        if kwargs
            .iter()
            .any(|(name, value)| name == "max_steps" && value.as_f64().is_none())
        {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                "tools.run max_steps must be numeric",
            );
        }
        let kw = |name: &str| {
            kwargs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        };
        match op {
            "schema" => {
                let list = as_list(args.first());
                let schemas: Vec<Value> = list
                    .iter()
                    .filter_map(|v| tool_of(v).map(|(_, _, s)| s))
                    .collect();
                Ok(Value::list(schemas))
            }
            "run" => {
                let request = args.first().map(Value::text).unwrap_or_default();
                let list = as_list(args.get(1));
                let max_steps = kw("max_steps")
                    .and_then(|v| v.as_f64())
                    .map(|f| f as usize)
                    .unwrap_or(8)
                    .clamp(1, 100);
                self.run_agent(ctx, &request, &list, Some(max_steps), span)
            }
            _ => self.err_at(ctx, span, "NameError", &format!("unknown tools.{op}")),
        }
    }

    /// The model↔tool loop. `max_steps` bounds the turns of an explicit
    /// `tools.run(..., max_steps=)`; a native `agent` passes `None` — its turns
    /// are bounded by its `model_calls` budget (each turn is one model call,
    /// pre-flighted), by a final answer, or by loop detection (§5.54).
    pub(crate) fn run_agent(
        &mut self,
        ctx: &Ctx,
        request: &str,
        tool_vals: &[Value],
        max_steps: Option<usize>,
        span: Span,
    ) -> ExecResult<Value> {
        // Build the tool table + schemas (dedup by name — a repeated tool is a
        // no-op, not an error).
        let mut by_name: BTreeMap<String, Rc<FnVal>> = BTreeMap::new();
        let mut schemas: Vec<Value> = Vec::new();
        for v in tool_vals {
            if let Some((name, f, schema)) = tool_of(v) {
                if by_name.insert(name.clone(), f).is_none() {
                    schemas.push(schema);
                }
            }
        }
        // Result-truncation budget: keep a tool result from blowing the context.
        let result_budget = self.config.stream_budget.saturating_mul(4).max(64);

        let mut messages: Vec<(String, String)> = vec![
            ("system".into(), system_prompt(&schemas)),
            ("user".into(), request.to_string()),
        ];
        let mut trace: Vec<Value> = Vec::new();
        let mut last_sig = String::new(); // (name+args) of the previous call
        let seed = self.engine.seed;
        crate::prelude::authorize_configured_model(self, ctx, span, "generate", "generate")?;

        let mut step = 0usize;
        while max_steps.is_none_or(|limit| step < limit) {
            // Generation seam (§5.43): a real GGUF model drives the turn when
            // configured; otherwise the deterministic mock policy.
            let prompt = flatten_prompt(&messages);
            let schemas_ref = &schemas;
            let messages_ref = &messages;
            let reply = self.agent_generate_observed(ctx, span, &prompt, 128, || {
                deterministic_agent_step(messages_ref, schemas_ref, seed)
            })?;
            match parse_tool_call(&reply) {
                Ok(None) => return Ok(agent_result(reply, step, trace, "final")),
                Err(reason) => {
                    self.journal
                        .record("tools.protocol_error", &[("reason", reason.clone())]);
                    return self.err_at(ctx, span, "ToolProtocolError", &reason);
                }
                Ok(Some(call)) => {
                    let name = dict_get(&call, "name")
                        .map(|v| v.text())
                        .unwrap_or_default();
                    let arg_obj = dict_get(&call, "arguments").unwrap_or(Value::None);
                    // Loop guard: identical tool+args twice in a row means the model
                    // is stuck — stop rather than spin (surfaced, per §5.40).
                    let sig = format!("{name}({})", arg_obj.display());
                    if sig == last_sig {
                        self.degrade(
                            ctx,
                            span,
                            "tools.loop",
                            &format!("model repeated the same call {sig}; stopping"),
                        )?;
                        return Ok(agent_result(
                            format!("stopped: repeated tool call {sig}"),
                            step,
                            trace,
                            "loop_detected",
                        ));
                    }
                    last_sig = sig;
                    messages.push(("assistant".into(), reply.clone()));

                    let result_text = match by_name.get(&name).cloned() {
                        None => {
                            self.degrade(
                                ctx,
                                span,
                                "tools.unknown",
                                &format!("model called unknown tool '{name}'"),
                            )?;
                            format!("error: unknown tool '{name}'")
                        }
                        Some(f) => {
                            let call_args = match order_args(&f, &arg_obj) {
                                Ok(args) => args,
                                Err(reason) => {
                                    self.journal.record(
                                        "tools.arguments_error",
                                        &[("tool", name.clone()), ("reason", reason.clone())],
                                    );
                                    return self.err_at(
                                        ctx,
                                        span,
                                        "ToolArgumentsError",
                                        &format!("tool '{name}': {reason}"),
                                    );
                                }
                            };
                            let observation = self.begin_operation_observation(
                                &ctx.module,
                                span,
                                "tool",
                                &name,
                                &call_args,
                                &[],
                            )?;
                            let call_result = (|| {
                                let value = self.call_fn(&f, call_args, Vec::new(), Vec::new())?;
                                if let Err(reason) = crate::value::reject_rational_boundary(
                                    &value,
                                    "model tool protocol",
                                ) {
                                    return self.err_at(
                                        ctx,
                                        span,
                                        "ToolResultTypeError",
                                        &format!("tool '{name}': {reason}"),
                                    );
                                }
                                if let Err(reason) = crate::value::reject_typed_map_boundary(
                                    &value,
                                    "model tool protocol",
                                ) {
                                    return self.err_at(
                                        ctx,
                                        span,
                                        "ToolResultTypeError",
                                        &format!("tool '{name}': {reason}"),
                                    );
                                }
                                Ok(value.text())
                            })();
                            let failure = match &call_result {
                                Err(Flow::Error(error)) => {
                                    Some(format!("{}: {}", error.kind(), error.message()))
                                }
                                Err(_) => {
                                    Some("non-local control flow escaped a tool call".to_string())
                                }
                                Ok(_) => None,
                            };
                            self.finish_operation_observation(observation, failure.as_deref())?;
                            match call_result {
                                Ok(text) => text,
                                Err(Flow::Error(error)) => {
                                    self.degrade(
                                        ctx,
                                        span,
                                        "tools.exec",
                                        &format!(
                                            "tool '{name}' failed: {}: {}",
                                            error.kind(),
                                            error.message()
                                        ),
                                    )?;
                                    format!("error: tool '{name}' failed: {}", error.message())
                                }
                                Err(other) => return Err(other),
                            }
                        }
                    };
                    // Truncate a huge tool result (char-safe) so it can't blow context.
                    let (result_text, truncated) = if result_text.len() > result_budget {
                        (
                            crate::stream::truncate_chars_pub(&result_text, result_budget)
                                + " …[truncated]",
                            true,
                        )
                    } else {
                        (result_text, false)
                    };
                    let mut t: BTreeMap<String, Value> = BTreeMap::new();
                    t.insert("tool".into(), Value::str(name));
                    t.insert("arguments".into(), arg_obj);
                    t.insert("result".into(), Value::str(result_text.clone()));
                    t.insert("truncated".into(), Value::Bool(truncated));
                    trace.push(Value::dict(t));
                    messages.push((
                        "user".into(),
                        format!("<tool_result>\n{result_text}\n</tool_result>"),
                    ));
                }
            }
            step += 1;
        }
        let max_steps = step;
        // Hit the step cap — surface it (never silently), return the best answer.
        self.degrade(
            ctx,
            span,
            "tools.step_limit",
            &format!("agent hit max_steps={max_steps} without a final answer"),
        )?;
        let last = messages.last().map(|(_, c)| c.clone()).unwrap_or_default();
        Ok(agent_result(last, max_steps, trace, "step_limit"))
    }
}

fn agent_result(answer: String, steps: usize, trace: Vec<Value>, status: &str) -> Value {
    let mut m: BTreeMap<String, Value> = BTreeMap::new();
    m.insert("answer".into(), Value::str(answer));
    m.insert("steps".into(), Value::Int(steps as i64));
    m.insert("status".into(), Value::str(status.to_string()));
    m.insert("trace".into(), Value::list(trace));
    Value::dict(m)
}

/// Map a JSON arguments object onto positional parameters without inventing
/// missing values or silently ignoring misspelled/extra keys.
fn order_args(f: &Rc<FnVal>, arg_obj: &Value) -> Result<Vec<Value>, String> {
    let Value::Dict(values) = arg_obj else {
        return Err("arguments must be an object".to_string());
    };
    let values = values.borrow();
    let params: Vec<_> = f
        .def
        .params
        .iter()
        .filter(|param| matches!(param.kind, ParamKind::Normal) && param.name != "self")
        .collect();
    let entries = values
        .string_entries()
        .map_err(|_| "tool arguments require string dictionary keys".to_string())?;
    if let Some((key, _)) = entries
        .iter()
        .find(|(key, _)| !params.iter().any(|param| param.name == *key))
    {
        return Err(format!("unknown argument `{key}`"));
    }
    params
        .iter()
        .map(|param| {
            values
                .get(&param.name)
                .cloned()
                .ok_or_else(|| format!("missing required argument `{}`", param.name))
        })
        .collect()
}

fn as_list(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::List(l)) => l.borrow().clone(),
        Some(other) => vec![other.clone()],
        None => Vec::new(),
    }
}

/// Flatten the message list into a single prompt for a real model, ending with
/// an assistant cue.
fn flatten_prompt(messages: &[(String, String)]) -> String {
    let mut s = String::new();
    for (role, content) in messages {
        s.push_str(&format!("{role}: {content}\n"));
    }
    s.push_str("assistant: ");
    s
}

/// The default deterministic "model" for the agentic loop: after a tool_result,
/// give a final answer; on a fresh request, call the most relevant tool. A real
/// model (candle GGUF / a provider) replaces this; the loop is identical.
fn deterministic_agent_step(
    messages: &[(String, String)],
    schemas: &[Value],
    _seed: u64,
) -> String {
    let last = messages.last();
    if let Some((role, content)) = last {
        if role == "user" && content.contains("<tool_result>") {
            let inner = content
                .split("<tool_result>")
                .nth(1)
                .and_then(|s| s.split("</tool_result>").next())
                .unwrap_or("")
                .trim();
            return format!("Based on the tool result: {inner}");
        }
    }
    if schemas.is_empty() {
        return "I have no tools available to answer that.".to_string();
    }
    let request = messages
        .iter()
        .rev()
        .find(|(r, _)| r == "user")
        .map(|(_, c)| c.clone())
        .unwrap_or_default();
    let req_lower = request.to_lowercase();
    // Pick the tool whose name-word appears in the request, else the first tool.
    let chosen = schemas
        .iter()
        .find(|sc| {
            dict_get(sc, "name")
                .map(|n| req_lower.contains(&n.text().to_lowercase()))
                .unwrap_or(false)
        })
        .or_else(|| schemas.first())
        .unwrap();
    let name = dict_get(chosen, "name")
        .map(|v| v.text())
        .unwrap_or_default();
    // Fill string params with a salient token (last Capitalized word), numeric
    // with 0 — a deterministic proxy for a model's argument extraction.
    let proper = request
        .split_whitespace()
        .rev()
        .find(|w| w.chars().next().map(|c| c.is_uppercase()).unwrap_or(false))
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string())
        .unwrap_or_else(|| request.clone());
    let mut args = String::from("{");
    if let Some(Value::List(params)) = dict_get(chosen, "parameters") {
        for (i, p) in params.borrow().iter().enumerate() {
            let pname = dict_get(p, "name").map(|v| v.text()).unwrap_or_default();
            let ptype = dict_get(p, "type").map(|v| v.text()).unwrap_or_default();
            if i > 0 {
                args.push(',');
            }
            let val = if ptype.contains("int") || ptype.contains("f64") || ptype.contains("float") {
                "0".to_string()
            } else {
                format!("\"{}\"", proper.replace('"', ""))
            };
            args.push_str(&format!("\"{pname}\":{val}"));
        }
    }
    args.push('}');
    format!("<tool_call>{{\"name\":\"{name}\",\"arguments\":{args}}}</tool_call>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_protocol_distinguishes_final_answers_from_valid_calls() {
        assert!(parse_tool_call("ordinary final answer").unwrap().is_none());
        let call =
            parse_tool_call(r#"<tool_call>{"name":"lookup","arguments":{"key":"x"}}</tool_call>"#)
                .unwrap()
                .unwrap();
        assert_eq!(dict_get(&call, "name").unwrap().display(), "lookup");
    }

    #[test]
    fn malformed_tool_protocol_never_becomes_a_final_answer() {
        for invalid in [
            r#"<tool_call>{"name":"lookup","arguments":{}}"#,
            r#"prefix <tool_call>{"name":"lookup","arguments":{}}</tool_call>"#,
            r#"<tool_call>{bad}</tool_call>"#,
            r#"<tool_call>[]</tool_call>"#,
            r#"<tool_call>{"name":"","arguments":{}}</tool_call>"#,
            r#"<tool_call>{"name":"lookup","arguments":[]}</tool_call>"#,
            r#"<tool_call>{"name":"lookup","arguments":{},"extra":1}</tool_call>"#,
            r#"</tool_call>"#,
        ] {
            assert!(parse_tool_call(invalid).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn model_tool_protocol_rejects_sema_only_rational_envelopes() {
        let input = r#"<tool_call>{"name":"lookup","arguments":{"value":{"$sema.codec":1,"$sema.type":"rational","$sema.value":{"numerator":"1","denominator":"2"}}}}</tool_call>"#;
        let error = parse_tool_call(input).unwrap_err();
        assert!(
            error.contains("does not understand exact rational"),
            "{error}"
        );

        let input = r#"<tool_call>{"name":"lookup","arguments":{"$sema.codec":2,"$sema.type":"map","$sema.value":[[["int",1],"value"]]}}</tool_call>"#;
        let error = parse_tool_call(input).unwrap_err();
        assert!(error.contains("string-keyed"), "{error}");
    }
}
