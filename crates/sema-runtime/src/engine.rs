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

/// Dispatch a `simulate def` / `simulate operator` through the generation
/// seam. A `budget` clause caps this one invocation (§5.54): its frame is
/// active for the generation, the repair pass, and every contract check.
pub fn simulate_call(interp: &mut Interp, ctx: &Ctx, def: &Rc<FnDef>) -> ExecResult<Value> {
    if is_runtime_agent(def) {
        // A native agent's budget frame is owned by its call boundary.
        return simulate_call_inner(interp, ctx, def);
    }
    let owner = format!("simulate def `{}`", def.name);
    let spec = match interp.declared_budget(
        sema_core::budget::BudgetSite::Simulate,
        &ctx.module,
        &owner,
        &def.body,
    ) {
        Ok(spec) => spec,
        Err(message) => return interp.err_at(ctx, def.span, "BudgetError", &message),
    };
    if spec.is_empty() {
        return simulate_call_inner(interp, ctx, def);
    }
    interp.push_budget(spec, owner, None);
    let result = simulate_call_inner(interp, ctx, def);
    interp.budget_stack.pop();
    result
}

fn simulate_call_inner(interp: &mut Interp, ctx: &Ctx, def: &Rc<FnDef>) -> ExecResult<Value> {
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
    // Only authorized tokenizer preparation may perform read-only setup here;
    // the canonical planner executes no providers, inference or context work.
    if !is_runtime_agent(def)
        && crate::bounded_model_plan::completion_limit(interp, ctx, def)?.is_some()
    {
        interp.prepare_complete_backend(ctx, def.span)?;
    }
    let complete_plan = if is_runtime_agent(def) {
        None
    } else {
        crate::bounded_model_plan::CompletePlan::build(interp, ctx, def)?
    };
    if let Some(plan) = &complete_plan {
        plan.admit(interp, def)?;
    }
    let previous_verifiers = if let Some(plan) = &complete_plan {
        interp.complete_verifiers.replace(plan.verifier_permits())
    } else {
        None
    };
    let execution = (|| -> ExecResult<Value> {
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
        let binding = resolve_model_binding(interp, ctx, def)?;
        let mut fields = vec![("fn", def.name.clone())];
        fields.extend(
            binding
                .iter()
                .map(|(key, value)| (key.as_str(), value.clone())),
        );
        interp.journal.record("simulate", &fields);

        // Context owns its declared slots; an explicit template is ADDITIONAL
        // content, never implicitly deduplicated. Roles are stably canonicalized.
        let mut template: Option<String> = None;
        if let Some(plan) = &complete_plan {
            plan.execute_context(interp)?;
        } else {
            let mut messages = Vec::new();
            for stmt in signature {
                if let StmtKind::Directive {
                    name, args, kwargs, ..
                } = &stmt.kind
                {
                    if name == &Directive::Use {
                        let kind = args.first().and_then(|argument| match &argument.kind {
                            ExprKind::Name(name) => Some(name.as_str()),
                            _ => None,
                        });
                        match (kind, args.get(1)) {
                            (Some("context"), Some(second)) => {
                                if let ExprKind::Call {
                                    func,
                                    args: call_args,
                                } = &second.kind
                                {
                                    if let ExprKind::Attr {
                                        obj,
                                        name: transition,
                                    } = &func.kind
                                    {
                                        if let ExprKind::Name(context) = &obj.kind {
                                            let value = interp.run_context_transition(
                                                ctx, context, transition, call_args,
                                            )?;
                                            messages.extend(context_prompt_lines(
                                                interp,
                                                ctx,
                                                second.span,
                                                &value,
                                            )?);
                                        }
                                    }
                                }
                            }
                            (Some("template"), Some(call)) => match interp.eval(ctx, call)? {
                                Value::Prompt(prompt) => {
                                    interp.journal.record(
                                        "simulate.use",
                                        &[("fn", def.name.clone()), ("kind", "template".into())],
                                    );
                                    messages.extend(prompt.lines.iter().cloned());
                                }
                                other => {
                                    return interp.err_at(
                                        ctx,
                                        call.span,
                                        "TypeError",
                                        &format!(
                                            "use template must call a template (got {})",
                                            other.type_name()
                                        ),
                                    )
                                }
                            },
                            _ => {}
                        }
                    } else if name == &Directive::Budget {
                        let dimensions = kwargs
                            .iter()
                            .map(|(key, expression)| {
                                format!("{key}={}", interp.span_text(&ctx.module, expression.span))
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
            if !messages.is_empty() {
                messages.sort_by_key(|(role, _)| {
                    CANONICAL_ROLES
                        .iter()
                        .position(|known| known == role)
                        .unwrap_or(usize::MAX)
                });
                template = Some(PromptVal { lines: messages }.text());
            }
        }

        let ret = def.ret.as_ref();
        let ret_name = ret.map(type_last_name).unwrap_or_default();

        // Base value: when a real generation backend exists (a `@provides("generate")`
        // provider or a configured real model), `simulate` runs for real — the prompt
        // is rendered from the sem descriptor, the inputs, and the return schema, then
        // generated and decoded into the declared type. With no backend, `simulate`
        // fails loud (`SimulationUnavailable`) unless `[engine] deterministic` is set
        // — then the byte-identical schema-fill runs so the stdlib equivalence
        // tests stay reproducible (§5.5, D-log). Never a silent mock.
        let base = if let Some(plan) = &complete_plan {
            complete_generate(interp, ctx, def, plan)?
        } else {
            match agent_executor_generate(interp, ctx, def, &ret_name)? {
                Some(value) => value,
                None => {
                    match agent_tools_generate(interp, ctx, def, &ret_name, template.as_deref())? {
                        Some(value) => value,
                        None => match simulate_generate(
                            interp,
                            ctx,
                            def,
                            &ret_name,
                            template.as_deref(),
                        )? {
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
                                // The deterministic engine stands in for one model call:
                                // pre-flight it, clamp it to the completion ceiling, and
                                // charge it, exactly like a real one.
                                let (prompt, max_tokens) = render_simulate_prompt(
                                    interp,
                                    ctx,
                                    def,
                                    &ret_name,
                                    template.as_deref(),
                                )?;
                                let ceiling = if usage_meter_active(interp) {
                                    Some(
                                        interp.preflight_model_call(&prompt, max_tokens).map_err(
                                            |breach| interp.breach_at_call_site(&breach),
                                        )?,
                                    )
                                } else {
                                    None
                                };
                                let mut value = build_base_result(interp, ctx, def, &ret_name);
                                if let Some(ceiling) = ceiling {
                                    // A text fill is cut to the ceiling like a clamped
                                    // generation; a structured fill cannot be cut, so one
                                    // that does not fit is refused before anything is
                                    // charged.
                                    if let Value::Str(text) = &value {
                                        value = Value::str(crate::budget::truncate_to_tokens(
                                            (**text).clone(),
                                            ceiling,
                                        ));
                                    }
                                    let output = usage_text(interp, ctx, def.span, &value)?;
                                    if let Some(breach) = interp.completion_breach(&prompt, &output)
                                    {
                                        return Err(interp.breach_at_call_site(&breach));
                                    }
                                    interp.record_model_usage(&prompt, &output);
                                }
                                value
                            }
                        },
                    }
                }
            }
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
                            repair_for_ensure(interp, ctx, e, &result, complete_plan.is_some())?;
                            result = ctx.env.get("result").unwrap_or(result.clone());
                            if complete_plan.is_some() {
                                result = validate_complete_result(interp, ctx, def, result)?;
                                ctx.env.declare("result", result.clone());
                            }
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
                Ok(result)
            })();
            interp.contract_depth -= 1;
            result = postconditions?;
        }
        if let Some(plan) = &complete_plan {
            // Repairs retain their existing semantics, but cannot turn a bounded
            // complete result into an unbounded returned document.
            result = validate_complete_result(interp, ctx, def, result)?;
            ctx.env.declare("result", result.clone());
            let output = usage_text(interp, ctx, def.span, &result)?;
            enforce_complete_output(interp, ctx, def.span, plan, &output)?;
            interp
                .check_time_budget("returning complete document")
                .map_err(|breach| interp.breach_at_call_site(&breach))?;
        }
        Ok(result)
    })();
    if complete_plan.is_some() {
        interp.complete_verifiers = previous_verifiers;
    }
    execution
}

fn validate_complete_result(
    interp: &mut Interp,
    ctx: &Ctx,
    def: &FnDef,
    value: Value,
) -> ExecResult<Value> {
    let Some(ret) = &def.ret else {
        return interp.err_at(
            ctx,
            def.span,
            "SimulationFailed",
            "complete simulation requires a return type",
        );
    };
    let value = interp.coerce_to_type(value, ret).map_err(|reason| {
        crate::errors::Flow::Error(crate::errors::RtError::new(
            "SimulationFailed",
            format!("complete model output type mismatch: {reason}"),
        ))
    })?;
    interp.validate_complete_value(ctx, &value, def.span)?;
    Ok(value)
}

/// Prompt-valued context slots compose lexically, then by canonical role.
/// Other slots remain general context state; repeated prompt text is retained.
fn context_prompt_lines(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    value: &Value,
) -> ExecResult<Vec<(String, String)>> {
    let Value::Struct(context) = value else {
        return interp.err_at(
            ctx,
            span,
            "TypeError",
            "context transition did not return context slots",
        );
    };
    let mut lines = Vec::new();
    for (name, value) in context.fields.borrow().iter() {
        if !name.starts_with("slot_") {
            continue;
        }
        if let Value::Prompt(prompt) = value {
            lines.extend(prompt.lines.iter().cloned());
        }
    }
    Ok(lines)
}

fn enforce_complete_output(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    plan: &crate::bounded_model_plan::CompletePlan,
    output: &str,
) -> ExecResult<()> {
    if interp.count_complete_tokens(output)? > plan.completion_tokens() as u64 {
        return interp.err_at(ctx, span, "ModelCompletionCapExceeded",
            "backend or repair returned more than the admitted complete-output ceiling; output is rejected, never truncated");
    }
    Ok(())
}

fn complete_generate(
    interp: &mut Interp,
    ctx: &Ctx,
    def: &FnDef,
    plan: &crate::bounded_model_plan::CompletePlan,
) -> ExecResult<Value> {
    crate::prelude::authorize_configured_model(interp, ctx, def.span, "generate", "generate")?;
    interp.check_effect_op(ctx, def.span, "model.invoke")?;
    // Prechecks are retained. If some unanticipated effect spent budget, this
    // is a real post-admission BudgetExceeded, never an invalid-input filter.
    let ret_name = def.ret.as_ref().map(type_last_name).unwrap_or_default();
    if !has_generate_backend(interp) {
        if !interp.config.deterministic {
            return interp.err_at(
                ctx,
                def.span,
                "SimulationUnavailable",
                "complete-document generation requires a configured backend",
            );
        }
        plan.preflight_execution(interp)?;
        let value = build_base_result(interp, ctx, def, &ret_name);
        let output = usage_text(interp, ctx, def.span, &value)?;
        let completion_tokens = interp.count_complete_tokens(&output)?;
        interp.record_counted_model_usage(plan.prompt_tokens(), completion_tokens as i64);
        interp.record_complete_decision(
            "complete.generate",
            plan.model_identity(),
            plan.tokenizer_identity(),
            plan.prompt(),
            plan.prompt_tokens() as u64,
            plan.completion_tokens(),
            Some(&output),
            Some(completion_tokens),
            None,
            None,
            if completion_tokens > plan.completion_tokens() as u64 {
                "completion_cap"
            } else {
                "returned"
            },
            false,
            if completion_tokens > plan.completion_tokens() as u64 {
                "ModelCompletionCapExceeded"
            } else {
                ""
            },
        );
        if completion_tokens > plan.completion_tokens() as u64 {
            return interp.err_at(ctx, def.span, "ModelCompletionCapExceeded", "deterministic complete output exceeds the admitted ceiling; no truncation is permitted");
        }
        if let Some(breach) = interp.budget_overrun() {
            return Err(interp.breach_at_call_site(&breach));
        }
        return validate_complete_result(interp, ctx, def, value);
    }
    let text = interp.generate_complete_observed(ctx, def.span, plan)?;
    // A complete JSON document only. No extracting a prefix/fence/object out of
    // incomplete or trailing output; declared type decoding remains mandatory.
    let parsed = crate::json::parse(text.trim()).map_err(|error| {
        crate::errors::Flow::Error(crate::errors::RtError::new(
            "SimulationFailed",
            format!("complete model response is not exactly one JSON value: {error}"),
        ))
    })?;
    let value = validate_complete_result(interp, ctx, def, parsed)?;
    interp
        .journal
        .record("simulate.generated", &[("fn", def.name.clone())]);
    Ok(value)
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
    let model = resolve_model_binding(interp, ctx, def)?
        .into_iter()
        .find(|(key, _)| key == "model_id" || key == "model")
        .map(|(_, value)| value)
        .unwrap_or_default();
    let mut packet = BTreeMap::new();
    packet.insert("agent".to_string(), Value::str(def.name.clone()));
    packet.insert("model".to_string(), Value::str(model));
    packet.insert("return_type".to_string(), Value::str(ret_name));
    packet.insert("inputs".to_string(), Value::dict(inputs));
    let packet = Value::dict(packet);
    let packet_text = if usage_meter_active(interp) {
        let packet_text = usage_text(interp, ctx, def.span, &packet)?;
        interp
            .preflight_model_call(&packet_text, 512)
            .map_err(|breach| interp.breach_at_call_site(&breach))?;
        Some(packet_text)
    } else {
        None
    };
    let output = match interp.dispatch_provider("agent.execute", vec![packet.clone()]) {
        Ok(Some(output)) => output,
        Ok(None) => return Ok(None),
        Err(error) => return interp.model_err_at(ctx, def.span, &error),
    };
    if let Some(packet_text) = packet_text {
        let output_text = usage_text(interp, ctx, def.span, &output)?;
        interp.record_model_usage(&packet_text, &output_text);
        if let Some(breach) = interp.budget_overrun() {
            return Err(interp.breach_at_call_site(&breach));
        }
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

/// D-4: the identity `by X` binds — a declared `model` (name, id, and every
/// identity kwarg such as `rev=`/`calibration=`) or a `models.<capability>`
/// seam. Generation is routed through the runtime's generation seam and
/// journaled under this identity; an unbound name is a typed error.
pub(crate) fn resolve_model_binding(
    interp: &mut Interp,
    ctx: &Ctx,
    def: &FnDef,
) -> ExecResult<Vec<(String, String)>> {
    let Some(by) = def.by.as_ref() else {
        return Ok(vec![("model".into(), "unbound".into())]);
    };
    if let ExprKind::Attr { obj, name } = &by.kind {
        if matches!(&obj.kind, ExprKind::Name(seam) if seam == "models") {
            // A seam names a capability the runtime knows or `[models]`
            // configures — never a free-form label (D151).
            if !interp.config.models.contains_key(name) {
                return interp.err_at(
                    ctx,
                    by.span,
                    "ModelBindingError",
                    &format!(
                        "`{}()` is bound `by models.{name}`, but `{name}` is not a model capability; configure `[models] {name}` in sema.toml",
                        def.name
                    ),
                );
            }
            return Ok(vec![("model".into(), format!("models.{name}"))]);
        }
    }
    if let (ExprKind::Name(name), Some(admitted)) = (&by.kind, &interp.admitted_model) {
        if name == admitted {
            return Ok(vec![
                ("model".into(), name.clone()),
                ("model_admission".into(), "envelope".into()),
            ]);
        }
    }
    let rendered = match &by.kind {
        ExprKind::Name(name) => name.clone(),
        ExprKind::Attr { name, .. } => format!("….{name}"),
        _ => "<expression>".into(),
    };
    match interp.eval(ctx, by) {
        Ok(Value::Model(model)) => {
            let mut identity = vec![
                ("model".to_string(), model.name.clone()),
                ("model_id".to_string(), model.id.clone()),
            ];
            identity.extend(
                model
                    .identity
                    .iter()
                    .map(|(key, value)| (format!("model_{key}"), value.clone())),
            );
            Ok(identity)
        }
        Ok(other) => interp.err_at(
            ctx,
            by.span,
            "ModelBindingError",
            &format!(
                "`{}()` is bound `by` a {}, not a declared `model`",
                def.name,
                other.type_name()
            ),
        ),
        Err(_) => interp.err_at(
            ctx,
            by.span,
            "ModelBindingError",
            &format!(
                "`{}()` is bound `by {rendered}`, which is not a declared `model`",
                def.name,
            ),
        ),
    }
}

pub(crate) fn is_runtime_agent(def: &FnDef) -> bool {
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
pub(crate) fn has_generate_backend(interp: &Interp) -> bool {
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
/// descriptor, the rendered `use template` messages, input values, and a
/// compact return-schema hint follow for a real model. Returns the prompt and
/// the completion ceiling: the def's own `budget tokens=` when declared
/// (pre-flight then clamps it to what remains after the prompt), else the
/// documented default of 512 (§5.5).
pub(crate) fn render_simulate_prompt(
    interp: &Interp,
    ctx: &Ctx,
    def: &FnDef,
    ret_name: &str,
    template: Option<&str>,
) -> ExecResult<(String, usize)> {
    let mut p = format!("[sema:simulate fn={}]\n", def.name);
    for stmt in &def.body {
        if let StmtKind::Sem { text, .. } = &stmt.kind {
            p.push_str("intent: ");
            p.push_str(text);
            p.push('\n');
        }
    }
    if let Some(template) = template {
        p.push_str(template);
        p.push('\n');
    }
    for param in &def.params {
        if let Some(v) = ctx.env.get(&param.name) {
            let mut s = String::new();
            v.try_flat_text(&mut s).map_err(|error| {
                crate::errors::Flow::Error(crate::errors::RtError::new(
                    "ValueEncodingError",
                    format!("cannot render model input: {error}"),
                ))
            })?;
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
    let max_tokens = interp
        .declared_budget(
            if is_runtime_agent(def) {
                sema_core::budget::BudgetSite::Agent
            } else {
                sema_core::budget::BudgetSite::Simulate
            },
            &ctx.module,
            &def.name,
            &def.body,
        )
        .ok()
        .and_then(|spec| spec.tokens)
        .map_or(SIMULATE_DEFAULT_MAX_TOKENS, |tokens| {
            usize::try_from(tokens).unwrap_or(usize::MAX)
        });
    Ok((p, max_tokens))
}

/// Completion ceiling of a `simulate` call whose def declares no `tokens`.
const SIMULATE_DEFAULT_MAX_TOKENS: usize = 512;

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
    template: Option<&str>,
) -> ExecResult<Option<Value>> {
    if !has_generate_backend(interp) {
        return Ok(None);
    }
    let Some(ret_ty) = def.ret.as_ref() else {
        return Ok(None);
    };
    crate::prelude::authorize_configured_model(interp, ctx, def.span, "generate", "generate")?;
    let (prompt, max_tokens) = render_simulate_prompt(interp, ctx, def, ret_name, template)?;
    let text = interp.agent_generate_observed(ctx, def.span, &prompt, max_tokens, String::new)?;
    if text.trim().is_empty() {
        return interp.err_at(
            ctx,
            def.span,
            "SimulationFailed",
            &format!("simulate {}() backend produced no output", def.name),
        );
    }
    let Some(parsed) = crate::json::parse(text.trim())
        .ok()
        .or_else(|| extract_json(text.trim()).and_then(|json| crate::json::parse(json).ok()))
    else {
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
    template: Option<&str>,
) -> ExecResult<Option<Value>> {
    let mut tools = Vec::new();
    for stmt in &def.body {
        let StmtKind::Directive { name, args, .. } = &stmt.kind else {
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
    }
    if tools.is_empty() {
        return Ok(None);
    }
    // Turns are bounded by the `model_calls` budget (each turn is one
    // pre-flighted model call), a final answer, or loop detection — there is
    // no hidden step cap (§5.54).
    let (prompt, _) = render_simulate_prompt(interp, ctx, def, ret_name, template)?;
    let result = interp.run_agent(ctx, &prompt, &tools, None, def.span)?;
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
fn repair_for_ensure(
    interp: &mut Interp,
    ctx: &Ctx,
    e: &Expr,
    result: &Value,
    protect_inputs: bool,
) -> ExecResult<()> {
    match &e.kind {
        ExprKind::Binary {
            op: BinOp::And,
            left,
            right,
        } => {
            repair_for_ensure(interp, ctx, left, result, protect_inputs)?;
            let result = ctx.env.get("result").unwrap_or(result.clone());
            repair_for_ensure(interp, ctx, right, &result, protect_inputs)?;
        }
        // result.F == EXPR  /  EXPR == result.F
        ExprKind::Binary {
            op: BinOp::Eq,
            left,
            right,
        } => {
            if let Some(field) = result_field(left) {
                let v = interp.eval(ctx, right)?;
                let v = if protect_inputs { v.deep_clone() } else { v };
                set_result_field(interp, ctx, e.span, result, &field, v)?;
            } else if let Some(field) = result_field(right) {
                let v = interp.eval(ctx, left)?;
                let v = if protect_inputs { v.deep_clone() } else { v };
                set_result_field(interp, ctx, e.span, result, &field, v)?;
            } else if is_result(left) {
                // bare `result == EXPR`
                let v = interp.eval(ctx, right)?;
                ctx.env
                    .declare("result", if protect_inputs { v.deep_clone() } else { v });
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
                let item = if protect_inputs {
                    item.deep_clone()
                } else {
                    item
                };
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
                                let v = if protect_inputs { v.deep_clone() } else { v };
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
