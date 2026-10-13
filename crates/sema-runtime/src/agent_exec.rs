//! Typed agent execution: derived authority, scoped budgets, completion, and
//! durable circuit leaf integration.

use std::rc::Rc;

use sema_core::ast::{Directive, Effect, EffectRow, Expr, ExprKind, FnDef, StmtKind};
use sema_core::budget::BudgetSite;
use sema_core::span::Span;

use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::{AgentVal, FnVal, Value};

fn replay_safe_effect(path: &str) -> bool {
    matches!(
        path,
        "model.invoke"
            | "model.embed"
            | "fs.read"
            | "db.read"
            | "observe.record"
            | "clock.read"
            | "random.draw"
            | "memory.read"
    )
}

pub(crate) struct DerivedAgent {
    pub effects: EffectRow,
    pub tools: Vec<Value>,
}

impl Interp {
    pub(crate) fn agent_mutates(&self, derived: &EffectRow) -> bool {
        self.agent_authority_mutates(derived, false)
    }

    pub(crate) fn agent_isolation_safe(&self, derived: &EffectRow) -> bool {
        !self.agent_authority_mutates(derived, true)
    }

    fn agent_authority_mutates(&self, derived: &EffectRow, private_memory: bool) -> bool {
        if !matches!(derived, EffectRow::Declared(row) if row.iter().all(|effect| replay_safe_effect(&effect.path.join("."))))
        {
            return true;
        }
        let mut provider = false;
        let provider_safe =
            |path: &str| replay_safe_effect(path) || private_memory && path == "memory.write";
        for capability in ["agent.execute", "generate", "chat"] {
            let Some((name, module)) = self.capability_providers.get(capability) else {
                continue;
            };
            provider = true;
            let Some(Value::Fn(function)) = self.menv(module).get(name) else {
                return true;
            };
            match &function.def.effects {
                EffectRow::Declared(row)
                    if row
                        .iter()
                        .all(|effect| provider_safe(&effect.path.join("."))) => {}
                EffectRow::Inferred => {
                    if !matches!(self.inferred_tools.get(&(module.clone(), function.def.span.start)), Some(EffectRow::Declared(row)) if row.iter().all(|effect| provider_safe(&effect.path.join("."))))
                    {
                        return true;
                    }
                }
                _ => return true,
            }
        }
        // External model authority is not an idempotence guarantee.
        self.config
            .models
            .get("generate")
            .is_some_and(|id| id != "unconfigured")
            || (!provider && !self.config.deterministic)
    }
    /// Isolation eligibility only reads static tool bindings. It must not run a
    /// selector, or try to read an invocation parameter before admission.
    pub(crate) fn static_agent_tool_bindings(&self, ctx: &Ctx, def: &FnDef) -> Option<Vec<Value>> {
        let binding = |expression: &Expr| -> Option<Value> {
            match &expression.kind {
                ExprKind::Name(name) if !def.params.iter().any(|param| &param.name == name) => {
                    ctx.env.get(name)
                }
                ExprKind::Attr { obj, name } => {
                    let ExprKind::Name(namespace) = &obj.kind else {
                        return None;
                    };
                    if def.params.iter().any(|param| &param.name == namespace) {
                        return None;
                    }
                    match ctx.env.get(namespace) {
                        Some(Value::Module(module)) => self.menv(&module).get(name),
                        Some(Value::Struct(namespace)) => {
                            namespace.fields.borrow().get(name).cloned()
                        }
                        _ => None,
                    }
                }
                _ => None,
            }
        };
        let mut tools = Vec::new();
        for statement in &def.body {
            let StmtKind::Directive {
                name: Directive::Use,
                args,
                ..
            } = &statement.kind
            else {
                continue;
            };
            if !matches!(args.first().map(|expression| &expression.kind), Some(ExprKind::Name(name)) if name == "tools")
            {
                continue;
            }
            let Some(selection) = args.get(1) else {
                continue;
            };
            if matches!(&selection.kind, ExprKind::Name(name) if name == "__agent_tools") {
                continue;
            }
            if let ExprKind::List(bindings) = &selection.kind {
                for expression in bindings {
                    tools.push(binding(expression)?);
                }
            } else {
                match binding(selection)? {
                    Value::List(values) => tools.extend(values.borrow().iter().cloned()),
                    tool => tools.push(tool),
                }
            }
        }
        Some(tools)
    }

    /// An agent's derived authority as an effect row: `model.invoke` plus every
    /// effect its selected tools declare. A tool declaring `!{*}` makes the whole
    /// row a wildcard — the star subsumes every named entry, so nothing is left
    /// to enumerate beside it.
    pub(crate) fn derived_agent_effects(
        &mut self,
        ctx: &Ctx,
        def: &FnDef,
        dynamic_tools: &[Value],
    ) -> ExecResult<DerivedAgent> {
        let mut tools = dynamic_tools.to_vec();
        for stmt in &def.body {
            let StmtKind::Directive { name, args, .. } = &stmt.kind else {
                continue;
            };
            if name != &Directive::Use
                || !matches!(args.first().map(|expr| &expr.kind), Some(ExprKind::Name(name)) if name == "tools")
            {
                continue;
            }
            let Some(tool_expr) = args.get(1) else {
                continue;
            };
            if matches!(&tool_expr.kind, ExprKind::Name(name) if name == "__agent_tools") {
                continue;
            }
            let selected = match self.eval(ctx, tool_expr)? {
                Value::List(values) => values.borrow().clone(),
                value => vec![value],
            };
            tools.extend(selected);
        }
        self.derived_agent_effects_from_tools(ctx, def, tools)
    }

    /// Effect derivation from already selected bindings performs no user work.
    pub(crate) fn derived_agent_effects_from_tools(
        &self,
        ctx: &Ctx,
        def: &FnDef,
        tools: Vec<Value>,
    ) -> ExecResult<DerivedAgent> {
        let mut effects = vec![Effect {
            span: def.span,
            path: vec!["model".to_string(), "invoke".to_string()],
            args: Vec::new(),
        }];
        let mut wildcard: Option<Span> = None;
        for tool in &tools {
            let Value::Fn(tool) = tool else {
                return self.err_at(
                    ctx,
                    def.span,
                    "TypeError",
                    "agent tools must be ordinary SEMA functions",
                );
            };
            // A tool with a wildcard row grants every capability, so the whole
            // synthesized row collapses to a wildcard -- what the old star-path
            // effect entry used to express implicitly.
            let row = match &tool.def.effects {
                EffectRow::Inferred => self
                    .inferred_tools
                    .get(&(tool.module.clone(), tool.def.span.start))
                    .ok_or_else(|| {
                        Flow::Error(RtError::new(
                            "AgentSpecError",
                            "tool authority could not be inferred; declare its effect row",
                        ))
                    })?,
                row => row,
            };
            match row {
                EffectRow::Wildcard(span) => wildcard = wildcard.or(Some(*span)),
                EffectRow::Declared(row) => {
                    for effect in row {
                        if let Some(known) =
                            effects.iter_mut().find(|known| known.path == effect.path)
                        {
                            if known.args.is_empty() || effect.args.is_empty() {
                                known.args.clear();
                            } else {
                                known.args.extend(effect.args.iter().cloned());
                            }
                        } else {
                            effects.push(effect.clone());
                        }
                    }
                }
                EffectRow::Inferred => {
                    return self.err_at(
                        ctx,
                        def.span,
                        "AgentSpecError",
                        "tool authority remains unresolved",
                    )
                }
            }
        }
        if let Some(row) = self
            .inferred_tools
            .get(&(ctx.module.clone(), def.span.start))
        {
            match row {
                EffectRow::Declared(row) => {
                    for effect in row {
                        if !effects.iter().any(|known| known.path == effect.path) {
                            effects.push(effect.clone());
                        }
                    }
                }
                EffectRow::Wildcard(span) => wildcard = wildcard.or(Some(*span)),
                EffectRow::Inferred => {}
            }
        }
        Ok(DerivedAgent {
            effects: match wildcard {
                Some(span) => EffectRow::Wildcard(span),
                None => EffectRow::Declared(effects),
            },
            tools,
        })
    }

    pub(crate) fn call_agent_value(
        &mut self,
        ctx: &Ctx,
        agent: &Rc<AgentVal>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        let observation = self.begin_operation_observation(
            &ctx.module,
            span,
            "agent",
            &agent.decl.callable.name,
            &args,
            &kwargs,
        )?;
        let result = self.call_agent_value_inner(ctx, agent, args, kwargs, span);
        let failure = match &result {
            Err(Flow::Error(error)) => Some(format!("{}: {}", error.kind(), error.message())),
            Err(_) => Some("non-local control flow escaped an agent call".to_string()),
            Ok(_) => None,
        };
        self.finish_operation_observation(observation, failure.as_deref())?;
        result
    }

    fn call_agent_value_inner(
        &mut self,
        ctx: &Ctx,
        agent: &Rc<AgentVal>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        span: Span,
    ) -> ExecResult<Value> {
        use crate::circuit::{CallStart, LeafStart};
        let mut def = agent.decl.callable.clone();
        let owner = format!("agent `{}`", def.name);
        let spec = self
            .declared_budget(BudgetSite::Agent, &agent.module, &owner, &def.body)
            .map_err(|message| Flow::Error(RtError::new("BudgetError", message)))?;
        let bound_ctx = Ctx {
            module: agent.module.clone(),
            env: self.menv(&agent.module).child(),
        };
        let policy_count = self.policies.len();
        self.policies.extend(agent.policies.iter().cloned());
        self.push_callee_policies(&bound_ctx, &def);
        let binding_risk = self.agent_binding_mutates(agent, &args, &kwargs);
        let prospective = self
            .inferred_tools
            .get(&(agent.module.clone(), def.span.start));
        let initial_mutating =
            binding_risk || prospective.map_or(true, |row| self.agent_mutates(row));
        let admission = (|| {
            if self.circuit_stack.is_empty() {
                return Ok(None);
            }
            for (index, _) in crate::decorator::inject_targets(&def)
                .map_err(|message| Flow::Error(RtError::new("InjectError", message)))?
            {
                if index >= args.len()
                    && !kwargs.iter().any(|(key, _)| key == &def.params[index].name)
                {
                    return self.err_at(ctx, span, "AgentSpecError",
                        "durable agents require injected arguments explicitly; lazy provider acquisition has no faithful replay input");
                }
            }
            let site = self
                .replay_sites
                .get(&(ctx.module.clone(), span.start, span.end))
                .cloned()
                .ok_or_else(|| {
                    circuit_error(
                        "NeedsReconciliation: agent callsite has no structural identity"
                            .to_string(),
                    )
                })?;
            let parent = self
                .current_work_parent
                .as_deref()
                .unwrap_or("root")
                .to_string();
            let identity = self
                .agent_replay_identity(agent, &args, &kwargs)
                .map_err(circuit_error)?;
            self.circuit_stack
                .last_mut()
                .expect("durable owner")
                .begin_call(&site, &parent, identity, initial_mutating)
                .map(Some)
                .map_err(circuit_error)
        })();
        let call = match admission {
            Ok(Some(CallStart::Memo {
                leaf: LeafStart::Memo { value, .. },
                tainted,
            })) => {
                self.policies.truncate(policy_count);
                if tainted {
                    if let Some(frame) = self.frame_taint.last_mut() {
                        *frame = true;
                    }
                }
                return match &def.ret {
                    Some(ty) => self
                        .coerce_to_type(value, ty)
                        .map_err(|reason| Flow::Error(RtError::new("AgentDecodeError", reason))),
                    None => Ok(value),
                };
            }
            Ok(Some(CallStart::Execute(call))) => Some(call),
            Ok(None) => None,
            Ok(Some(CallStart::Memo { .. })) => unreachable!("memo admission is terminal"),
            Err(error) => {
                self.policies.truncate(policy_count);
                return Err(error);
            }
        };
        if let Err(breach) = self.charge_agent_calls(1) {
            self.policies.truncate(policy_count);
            return Err(self.breach_at(ctx, span, &breach));
        }
        let budgeted = !spec.is_empty();
        if budgeted {
            self.push_budget(spec, owner, None);
        }
        // Binding and selection are part of the same budgeted, policy-governed,
        // durably admitted invocation as the model body.
        self.task_owners.push(Vec::new());
        let preparation = (|| {
            let (args, kwargs) = self.inject_trailing(&bound_ctx, &def, args, kwargs)?;
            self.bind_params(
                &bound_ctx,
                &def.params,
                args.clone(),
                kwargs.clone(),
                &def.name,
            )?;
            let derived = self.derived_agent_effects(&bound_ctx, &def, &agent.dynamic_tools)?;
            let mut kwargs = kwargs;
            let mut position = 0;
            for param in &def.params {
                if param.kind == sema_core::ast::ParamKind::Normal {
                    if position >= args.len() && !kwargs.iter().any(|(key, _)| key == &param.name) {
                        kwargs.push((
                            param.name.clone(),
                            bound_ctx.env.get(&param.name).expect("bound default"),
                        ));
                    }
                    position += 1;
                }
            }
            let bound_inputs: Vec<Value> = def
                .params
                .iter()
                .map(|param| {
                    bound_ctx
                        .env
                        .get(&param.name)
                        .expect("bound agent parameter")
                })
                .collect();
            let mutating = initial_mutating || self.agent_mutates(&derived.effects);
            let leaf = match (&call, self.circuit_stack.last_mut()) {
                (Some(call), Some(frame)) => Some(
                    frame
                        .begin_leaf(call, &def, &bound_inputs, mutating, None)
                        .map_err(circuit_error)?,
                ),
                _ => None,
            };
            Ok((args, kwargs, derived, leaf))
        })();
        let (args, kwargs, derived, leaf) = match preparation {
            Ok(prepared) => prepared,
            Err(error) => {
                let result = self.finish_task_owner(Err(error));
                if budgeted {
                    self.budget_stack.pop();
                }
                self.policies.truncate(policy_count);
                return result;
            }
        };
        if let Some(LeafStart::Memo { value, .. }) = leaf {
            let result = match &def.ret {
                Some(ty) => self
                    .coerce_to_type(value, ty)
                    .map_err(|reason| Flow::Error(RtError::new("AgentDecodeError", reason))),
                None => Ok(value),
            };
            let result = self.finish_task_owner(result);
            if budgeted {
                self.budget_stack.pop();
            }
            self.policies.truncate(policy_count);
            return result;
        }
        let key = match leaf {
            Some(LeafStart::Execute(key)) => Some(key),
            _ => None,
        };
        def.simulate = true;
        def.effects = derived.effects;
        // Freeze the selected tool pool: the model body must not evaluate a
        // selector again or borrow a replacement function after admission.
        for statement in &mut def.body {
            if let StmtKind::Directive {
                name: Directive::Use,
                args,
                ..
            } = &mut statement.kind
            {
                if matches!(args.first().map(|expr| &expr.kind), Some(ExprKind::Name(name)) if name == "tools")
                {
                    args[1] = sema_core::ast::Expr {
                        span: Span::dummy(),
                        kind: ExprKind::Name("__agent_tools".to_string()),
                    };
                }
            }
        }
        def.body.push(sema_core::ast::Stmt {
            span: Span::dummy(),
            kind: StmtKind::Directive {
                name: Directive::AgentRuntime,
                args: Vec::new(),
                kwargs: Vec::new(),
                body: None,
            },
        });
        let captured = self.menv(&agent.module).child();
        captured.declare("__agent_tools", Value::list(derived.tools));
        let admitted_model = match (&def.by, agent.envelope_admitted) {
            (Some(by), true) => match &by.kind {
                ExprKind::Name(name) => Some(name.clone()),
                _ => None,
            },
            _ => None,
        };
        let previous_admitted = std::mem::replace(&mut self.admitted_model, admitted_model);
        let parent_before = self.current_work_parent.clone();
        if let Some(key) = &key {
            self.current_work_parent = Some(key.clone());
        }
        let mut result = self.call_fn(
            &FnVal {
                def: Rc::new(def),
                module: agent.module.clone(),
                captured: Some(captured),
                policies: Vec::new(),
            },
            args,
            kwargs,
            Vec::new(),
        );
        result = self.finish_task_owner(result);
        self.current_work_parent = parent_before;
        self.admitted_model = previous_admitted;
        if agent.completion == "non_empty" {
            match &result {
                Ok(value) => match self.checked_truth(ctx, span, value) {
                    Ok(false) => {
                        result = self.err_at(
                            ctx,
                            span,
                            "CompletionRejected",
                            "dynamic agent completion policy `non_empty` rejected the result",
                        )
                    }
                    Err(error) => result = Err(error),
                    _ => {}
                },
                _ => {}
            }
        }
        let tainted = self.frame_taint.last().copied().unwrap_or(false);
        let persisted = match (self.circuit_stack.last_mut(), key) {
            (Some(frame), Some(key)) => match &result {
                Ok(value) => frame.complete_leaf(&key, value, tainted).map(|_| ()),
                Err(Flow::Error(error)) => frame.fail_leaf(&key, &error.message()),
                Err(_) => frame.fail_leaf(&key, "non-local control flow"),
            },
            _ => Ok(()),
        };
        if budgeted {
            self.budget_stack.pop();
        }
        self.policies.truncate(policy_count);
        persisted.map_err(|message| Flow::Error(RtError::new("CircuitStoreError", message)))?;
        result
    }

    fn agent_binding_mutates(
        &self,
        agent: &AgentVal,
        args: &[Value],
        kwargs: &[(String, Value)],
    ) -> bool {
        fn annotation_may_effect(ty: &sema_core::ast::Type) -> bool {
            use sema_core::ast::TypeKind;
            match &ty.kind {
                TypeKind::None => false,
                TypeKind::Tuple(items) | TypeKind::Union(items) => {
                    items.iter().any(annotation_may_effect)
                }
                TypeKind::Named { path, args } => {
                    !matches!(
                        path.last().map(String::as_str),
                        Some(
                            "any"
                                | "int"
                                | "i64"
                                | "float"
                                | "f64"
                                | "bool"
                                | "str"
                                | "bytes"
                                | "list"
                                | "dict"
                                | "tuple"
                                | "set"
                                | "Option"
                                | "Result"
                                | "Tensor"
                                | "Quantity"
                                | "duration"
                        )
                    ) || args.iter().any(annotation_may_effect)
                }
                TypeKind::Fn { .. } => true,
            }
        }
        let mut position = 0;
        for param in &agent.decl.callable.params {
            if param.ty.as_ref().is_some_and(annotation_may_effect) {
                return true;
            }
            if param.kind != sema_core::ast::ParamKind::Normal {
                continue;
            }
            let omitted =
                position >= args.len() && !kwargs.iter().any(|(name, _)| name == &param.name);
            position += 1;
            if omitted {
                if let Some(default) = &param.default {
                    match self
                        .inferred_tools
                        .get(&(agent.module.clone(), default.span.start))
                    {
                        Some(EffectRow::Declared(row))
                            if row
                                .iter()
                                .all(|effect| replay_safe_effect(&effect.path.join("."))) =>
                        {
                            if row.iter().any(|effect| effect.path == ["model", "invoke"])
                                && self.agent_mutates(&EffectRow::Declared(row.clone()))
                            {
                                return true;
                            }
                        }
                        _ => return true,
                    }
                }
            }
        }
        false
    }
}

fn circuit_error(message: String) -> Flow {
    match message.strip_prefix("NeedsReconciliation: ") {
        Some(detail) => Flow::Error(RtError::new("NeedsReconciliation", detail)),
        None => Flow::Error(RtError::new("CircuitError", message)),
    }
}
