//! Bounded isolated-session dispatcher for `parallel [agent(x) for x in xs]`.
//! Only static agents with read-only/disjoint effects take this path; dynamic,
//! mutating, or locally policy-scoped calls remain serialized.

use std::thread;

use sema_core::ast::{ComprehensionKind, Expr, ExprKind};
use sema_core::span::Span;

use crate::circuit::LeafStart;
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::loader::Session;
use crate::value::{AgentVal, Value};

impl Interp {
    pub(crate) fn try_isolated_agent_parallel_comprehension(
        &mut self,
        ctx: &Ctx,
        inner: &Expr,
        span: Span,
    ) -> Option<ExecResult<Value>> {
        if self.debug_protocol_active()
            || self.circuit_stack.is_empty()
            || self.policies.len() != self.sealed_policies
        {
            return None;
        }
        let ExprKind::Comprehension {
            kind,
            key,
            value,
            pattern,
            iter,
            cond,
        } = &inner.kind
        else {
            return None;
        };
        if !matches!(kind, ComprehensionKind::List) || value.is_some() || cond.is_some() {
            return None;
        }
        let ExprKind::Call { func, args } = &key.kind else {
            return None;
        };
        let ExprKind::Name(name) = &func.kind else {
            return None;
        };
        if args.args.len() != 1 || !args.kwargs.is_empty() {
            return None;
        }
        let Some(Value::Agent(agent)) = ctx.env.get(name) else {
            return None;
        };
        if !agent.semantic_source.is_empty() || !agent.dynamic_tools.is_empty() {
            return None;
        }
        let effects = match self.derived_agent_effects(ctx, &agent.decl.callable, &[]) {
            Ok(effects) => effects,
            Err(error) => return Some(Err(error)),
        };
        if !effects
            .iter()
            .all(|effect| parallel_safe(&effect.path.join(".")))
        {
            return None;
        }
        let agent = agent.clone();
        let argument = args.args[0].clone();
        Some((|| {
            let items = self.iter_values(ctx, iter, span)?;
            if items.is_empty() {
                return Ok(Value::list(Vec::new()));
            }
            let mut inputs = Vec::with_capacity(items.len());
            for item in items {
                let scope = Ctx {
                    module: ctx.module.clone(),
                    env: ctx.env.child(),
                };
                if !self.bind_pattern(&scope, pattern, &item)? {
                    return self.err_at(
                        ctx,
                        span,
                        "ParallelError",
                        "fan-out pattern did not match",
                    );
                }
                inputs.push(self.eval(&scope, &argument)?);
            }
            self.run_isolated_agent_jobs(ctx, &agent, key.span, inputs, span)
        })())
    }

    fn run_isolated_agent_jobs(
        &mut self,
        ctx: &Ctx,
        agent: &std::rc::Rc<AgentVal>,
        callsite: Span,
        inputs: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        let def = agent.decl.callable.clone();
        let semantic_source = self
            .sources
            .get(&agent.module)
            .and_then(|source| source.get(def.span.start as usize..def.span.end as usize))
            .unwrap_or("")
            .to_string();
        let parent = self
            .current_work_parent
            .clone()
            .unwrap_or_else(|| "root".to_string());
        let predecessors = self
            .circuit_stack
            .last()
            .map(|frame| frame.frontier(&parent))
            .unwrap_or_default();
        let mut results = vec![None; inputs.len()];
        let mut frontier = Vec::with_capacity(inputs.len());
        let mut jobs = Vec::new();
        for (index, input) in inputs.into_iter().enumerate() {
            let leaf = self
                .circuit_stack
                .last_mut()
                .expect("isolated fan-out requires a circuit")
                .begin_leaf(
                    callsite,
                    &def,
                    std::slice::from_ref(&input),
                    &semantic_source,
                    false,
                    &parent,
                    Some(predecessors.clone()),
                )
                .map_err(|message| Flow::Error(RtError::new("CircuitError", message)))?;
            match leaf {
                LeafStart::Memo(key, value) => {
                    frontier.push(key);
                    let value = match &def.ret {
                        Some(ty) => self.coerce_to_type(value, ty).map_err(|reason| {
                            Flow::Error(RtError::new("AgentDecodeError", reason))
                        })?,
                        None => value,
                    };
                    results[index] = Some(value);
                }
                LeafStart::Execute(key) => {
                    frontier.push(key.clone());
                    let input_json = crate::json::try_to_json(&input).map_err(|error| {
                        Flow::Error(RtError::new("JsonError", error.to_string()))
                    })?;
                    jobs.push((index, key, input_json));
                }
            }
        }

        let parallelism = self
            .config
            .values
            .get("scheduler.max_agent_parallel")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or_else(|| {
                thread::available_parallelism()
                    .map(usize::from)
                    .unwrap_or(2)
            })
            .clamp(1, 64);
        let parent_run_id = self.journal.run_id().to_string();
        let mut completed = Vec::new();
        while !jobs.is_empty() {
            let take = jobs.len().min(parallelism);
            let batch = jobs.drain(..take).collect::<Vec<_>>();
            let mut handles = Vec::with_capacity(batch.len());
            for (index, key, input_json) in batch {
                let root = self.root.clone();
                let module = agent.module.clone();
                let name = def.name.clone();
                let child_parent_run_id = parent_run_id.clone();
                let track_id = key.clone();
                handles.push((
                    index,
                    key,
                    thread::spawn(move || {
                        let mut session =
                            Session::load_child(&root, &child_parent_run_id, &track_id)?;
                        let result = session.call_json(&module, &name, &input_json);
                        session.close()?;
                        result
                    }),
                ));
            }
            for (index, key, handle) in handles {
                let outcome = handle
                    .join()
                    .unwrap_or_else(|_| Err("isolated agent worker panicked".to_string()));
                completed.push((index, key, outcome));
            }
        }

        let mut errors = Vec::new();
        for (index, key, outcome) in completed {
            match outcome {
                Ok(call) => {
                    self.charge_isolated_usage(call.model_calls, call.total_tokens);
                    match crate::json::parse(&call.value_json) {
                        Ok(value) => {
                            let value = match &def.ret {
                                Some(ty) => match self.coerce_to_type(value, ty) {
                                    Ok(value) => value,
                                    Err(reason) => {
                                        errors.push((
                                            key,
                                            format!("invalid isolated result type: {reason}"),
                                        ));
                                        continue;
                                    }
                                },
                                None => value,
                            };
                            self.circuit_stack
                                .last_mut()
                                .expect("circuit remains active")
                                .complete_leaf(&key, &value)
                                .map_err(|message| {
                                    Flow::Error(RtError::new("CircuitStoreError", message))
                                })?;
                            results[index] = Some(value);
                        }
                        Err(error) => {
                            errors.push((key, format!("invalid isolated result: {error}")))
                        }
                    }
                }
                Err(error) => errors.push((key, error)),
            }
        }
        if let Some(reason) = self.budget_exceeded() {
            errors.push((String::new(), reason));
        }
        if !errors.is_empty() {
            for (key, reason) in &errors {
                if !key.is_empty() {
                    self.circuit_stack
                        .last_mut()
                        .expect("circuit remains active")
                        .fail_leaf(key, reason)
                        .map_err(|message| {
                            Flow::Error(RtError::new("CircuitStoreError", message))
                        })?;
                }
            }
            return self.err_at(
                ctx,
                span,
                "ParallelError",
                &errors
                    .into_iter()
                    .map(|(_, reason)| reason)
                    .collect::<Vec<_>>()
                    .join("; "),
            );
        }
        self.circuit_stack
            .last_mut()
            .expect("circuit remains active")
            .set_frontier(&parent, frontier);
        Ok(Value::list(
            results
                .into_iter()
                .map(|value| value.expect("every isolated job completed"))
                .collect(),
        ))
    }
}

fn parallel_safe(effect: &str) -> bool {
    matches!(
        effect,
        "model.invoke" | "model.embed" | "fs.read" | "db.read" | "net.connect" | "config.read"
    )
}
