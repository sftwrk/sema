//! Typed agent execution: derived authority, scoped budgets, completion, and
//! durable circuit leaf integration.

use std::rc::Rc;

use sema_core::ast::{Effect, ExprKind, FnDef, StmtKind};
use sema_core::span::Span;

use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::{AgentVal, FnVal, Value};

impl Interp {
    pub(crate) fn derived_agent_effects(
        &mut self,
        ctx: &Ctx,
        def: &FnDef,
        dynamic_tools: &[Value],
    ) -> ExecResult<Vec<Effect>> {
        let mut effects = vec![Effect {
            span: def.span,
            path: vec!["model".to_string(), "invoke".to_string()],
            args: Vec::new(),
        }];
        let mut tools = dynamic_tools.to_vec();
        for stmt in &def.body {
            let StmtKind::Directive { name, args, .. } = &stmt.kind else {
                continue;
            };
            if name != "use"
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
        for tool in tools {
            let Value::Fn(tool) = tool else {
                return self.err_at(
                    ctx,
                    def.span,
                    "TypeError",
                    "agent tools must be ordinary SEMA functions",
                );
            };
            if let Some(row) = &tool.def.effects {
                for effect in row {
                    if !effects.iter().any(|known| known.path == effect.path) {
                        effects.push(effect.clone());
                    }
                }
            }
        }
        Ok(effects)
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
        let mut def = agent.decl.callable.clone();
        let agent_ctx = self.ctx(&agent.module);
        let (cap_calls, cap_tokens) = self.agent_budget_caps(&agent_ctx, &def)?;
        let effects = self.derived_agent_effects(&agent_ctx, &def, &agent.dynamic_tools)?;
        let mutating = effects.iter().any(|effect| {
            matches!(
                effect.path.join(".").as_str(),
                "fs.write" | "db.write" | "db.exec" | "net.send" | "proc.run" | "code.exec"
            )
        });
        let semantic_source = if agent.semantic_source.is_empty() {
            self.sources
                .get(&agent.module)
                .and_then(|source| source.get(def.span.start as usize..def.span.end as usize))
                .unwrap_or("")
                .to_string()
        } else {
            agent.semantic_source.clone()
        };
        let work_parent = self
            .current_work_parent
            .clone()
            .unwrap_or_else(|| "root".to_string());
        let leaf = match self.circuit_stack.last_mut() {
            Some(frame) => Some(
                frame
                    .begin_leaf(
                        span,
                        &def,
                        &args,
                        &semantic_source,
                        mutating,
                        &work_parent,
                        None,
                    )
                    .map_err(|message| {
                        if let Some(detail) = message.strip_prefix("NeedsReconciliation: ") {
                            Flow::Error(RtError::new("NeedsReconciliation", detail))
                        } else {
                            Flow::Error(RtError::new("CircuitError", message))
                        }
                    })?,
            ),
            None => None,
        };
        if let Some(crate::circuit::LeafStart::Memo { value, .. }) = leaf {
            let value = match &def.ret {
                Some(ty) => self
                    .coerce_to_type(value, ty)
                    .map_err(|reason| Flow::Error(RtError::new("AgentDecodeError", reason)))?,
                None => value,
            };
            return Ok(value);
        }
        let key = match leaf {
            Some(crate::circuit::LeafStart::Execute(key)) => Some(key),
            _ => None,
        };
        def.simulate = true;
        def.effects = Some(effects);
        def.body.push(sema_core::ast::Stmt {
            span: Span::dummy(),
            kind: StmtKind::Directive {
                name: "__agent_runtime".to_string(),
                args: Vec::new(),
                kwargs: Vec::new(),
                body: None,
            },
        });
        let captured = if agent.completion.is_empty() {
            None
        } else {
            let env = self.menv(&agent.module).child();
            env.declare("__agent_tools", Value::list(agent.dynamic_tools.clone()));
            Some(env)
        };
        let policy_count = self.policies.len();
        self.policies.extend(agent.policies.iter().cloned());
        self.budget_stack.push(crate::interp::BudgetFrame {
            acc: Interp::new_usage_acc(),
            cap_tokens,
            cap_calls,
        });
        let mut result = self.call_fn(
            &FnVal {
                def: Rc::new(def),
                module: agent.module.clone(),
                captured,
            },
            args,
            kwargs,
            Vec::new(),
        );
        let budget_error = self.budget_exceeded();
        self.budget_stack.pop();
        self.policies.truncate(policy_count);
        if let Some(reason) = budget_error {
            result = self.err_at(ctx, span, "BudgetExceeded", &reason);
        }
        if agent.completion == "non_empty" {
            let completion_truth = match &result {
                Ok(value) => Some(self.checked_truth(ctx, span, value)),
                Err(_) => None,
            };
            match completion_truth {
                Some(Ok(false)) => {
                    result = self.err_at(
                        ctx,
                        span,
                        "CompletionRejected",
                        "dynamic agent completion policy `non_empty` rejected the result",
                    );
                }
                Some(Err(error)) => result = Err(error),
                _ => {}
            }
        }
        if let (Some(frame), Some(key)) = (self.circuit_stack.last_mut(), key) {
            match &result {
                Ok(value) => {
                    frame.complete_leaf(&key, value).map_err(|message| {
                        Flow::Error(RtError::new("CircuitStoreError", message))
                    })?;
                }
                Err(Flow::Error(error)) => frame
                    .fail_leaf(&key, &error.message())
                    .map_err(|message| Flow::Error(RtError::new("CircuitStoreError", message)))?,
                Err(_) => frame
                    .fail_leaf(&key, "non-local control flow")
                    .map_err(|message| Flow::Error(RtError::new("CircuitStoreError", message)))?,
            }
        }
        result
    }

    fn agent_budget_caps(
        &mut self,
        ctx: &Ctx,
        def: &FnDef,
    ) -> ExecResult<(Option<i64>, Option<i64>)> {
        let mut calls = None;
        let mut tokens = None;
        for stmt in &def.body {
            let StmtKind::Directive { name, kwargs, .. } = &stmt.kind else {
                continue;
            };
            if name != "budget" {
                continue;
            }
            for (key, expr) in kwargs {
                let value = self.eval(ctx, expr)?.as_f64().map(|number| number as i64);
                match key.as_str() {
                    "model_calls" => calls = value,
                    "tokens" => tokens = value,
                    _ => {}
                }
            }
        }
        Ok((calls, tokens))
    }
}
