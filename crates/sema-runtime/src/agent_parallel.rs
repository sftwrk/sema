//! Bounded isolated-session dispatcher for `parallel [agent(x) for x in xs]`.
//! Only static agents with read-only/disjoint effects take this path; dynamic,
//! mutating, or locally policy-scoped calls remain serialized.

use std::collections::BTreeMap;
use std::io;
use std::thread;

use sema_core::ast::{ComprehensionKind, EffectRow, Expr, ExprKind};
use sema_core::span::Span;

use crate::circuit::LeafStart;
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::loader::Session;
use crate::observation::{redacted_status, stable_id, ObservationPayload, ObservationRecord};
use crate::value::{AgentVal, Value};

const MAX_PARALLEL_TRANSPORT_BYTES: usize = 32 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    static PARALLEL_INPUT_ENCODINGS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static PARALLEL_TRANSPORT_LIMIT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn parallel_transport_limit() -> usize {
    #[cfg(test)]
    if let Some(limit) = PARALLEL_TRANSPORT_LIMIT.with(std::cell::Cell::get) {
        return limit;
    }
    MAX_PARALLEL_TRANSPORT_BYTES
}

fn reserve_parallel_transport_bytes(used: usize, additional: usize) -> Result<usize, String> {
    let total = used
        .checked_add(additional)
        .ok_or_else(|| "parallel agent transport byte count overflowed".to_string())?;
    let limit = parallel_transport_limit();
    if total > limit {
        return Err(format!(
            "parallel agent inputs exceed the {limit} byte transport limit"
        ));
    }
    Ok(total)
}

fn encode_parallel_input(input: &Value) -> Result<String, String> {
    #[cfg(test)]
    PARALLEL_INPUT_ENCODINGS.with(|count| count.set(count.get() + 1));
    crate::json::try_to_durable_json(input).map_err(|error| error.to_string())
}

struct ParallelObservation {
    circuit_id: String,
    circuit_node: String,
    fork_node: String,
    merge_node: String,
    fork_span: String,
    merge_span: String,
    occurrence: u32,
}

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_AGENT_SPAWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn spawn_agent_thread<F, T>(builder: thread::Builder, work: F) -> io::Result<thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    #[cfg(test)]
    if FAIL_NEXT_AGENT_SPAWN.with(|flag| flag.replace(false)) {
        return Err(io::Error::other("injected isolated agent spawn failure"));
    }
    builder.spawn(work)
}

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
        if agent.envelope_admitted || !agent.dynamic_tools.is_empty() {
            return None;
        }
        // User-defined admission may run coercers/defaults outside the worker's
        // callable row. Keep those invocations on ordinary durable admission.
        if agent.decl.callable.params.iter().any(|parameter| {
            parameter.default.is_some() || parameter.ty.as_ref().is_some_and(|ty| {
                !matches!(&ty.kind, sema_core::ast::TypeKind::Named { path, args } if path.as_slice() == ["any"] && args.is_empty())
                    && !crate::interop::signal_payload_type_supported(ty)
            })
        }) {
            return None;
        }
        let defining = self.ctx(&agent.module);
        let Some(tools) = self.static_agent_tool_bindings(&defining, &agent.decl.callable) else {
            return None;
        };
        let derived =
            match self.derived_agent_effects_from_tools(&defining, &agent.decl.callable, tools) {
                Ok(derived) => derived.effects,
                Err(error) => return Some(Err(error)),
            };
        if !self.agent_isolation_safe(&derived) {
            return None;
        }
        let mutating = self.agent_mutates(&derived);
        // Only a spelled-out row can be shown parallel-safe. A wildcard grants
        // every capability and an inferred row declares none: both fail closed.
        let EffectRow::Declared(effects) = &derived else {
            return None;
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
            let parent_run_id = self
                .journal
                .run_id()
                .map_err(|message| Flow::Error(RtError::new("JournalUnavailable", message)))?
                .to_string();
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
            self.run_isolated_agent_jobs(
                ctx,
                &agent,
                key.span,
                inputs,
                span,
                parent_run_id,
                mutating,
            )
        })())
    }

    fn run_isolated_agent_jobs(
        &mut self,
        ctx: &Ctx,
        agent: &std::rc::Rc<AgentVal>,
        callsite: Span,
        inputs: Vec<Value>,
        span: Span,
        parent_run_id: String,
        mutating: bool,
    ) -> ExecResult<Value> {
        let def = agent.decl.callable.clone();
        let site = self
            .replay_sites
            .get(&(ctx.module.clone(), callsite.start, callsite.end))
            .cloned()
            .ok_or_else(|| {
                Flow::Error(RtError::new(
                    "NeedsReconciliation",
                    "parallel callsite has no structural identity",
                ))
            })?;
        let parent = self
            .current_work_parent
            .clone()
            .unwrap_or_else(|| "root".to_string());
        let predecessors = self
            .circuit_stack
            .last()
            .map(|frame| frame.frontier(&parent))
            .unwrap_or_default();
        let mut prepared = Vec::with_capacity(inputs.len());
        let mut transport_bytes = 0;
        for (index, input) in inputs.into_iter().enumerate() {
            let callee = self.ctx(&agent.module);
            let policy_count = self.push_callee_policies(&callee, &def);
            let identity = self.agent_replay_identity(agent, std::slice::from_ref(&input), &[]);
            self.policies.truncate(policy_count);
            let identity =
                identity.map_err(|message| Flow::Error(RtError::new("CircuitError", message)))?;
            let admitted = self
                .circuit_stack
                .last_mut()
                .expect("isolated fan-out requires a circuit")
                .begin_call(&site, &parent, identity, mutating);
            let leaf = match admitted {
                Ok(crate::circuit::CallStart::Memo { leaf, tainted }) => {
                    if tainted {
                        if let Some(frame) = self.frame_taint.last_mut() {
                            *frame = true;
                        }
                    }
                    Ok(leaf)
                }
                Ok(crate::circuit::CallStart::Execute(call)) => self
                    .circuit_stack
                    .last_mut()
                    .expect("durable owner")
                    .begin_leaf(
                        &call,
                        &def,
                        std::slice::from_ref(&input),
                        mutating,
                        Some(predecessors.clone()),
                    ),
                Err(message) => Err(message),
            };
            let leaf = match leaf {
                Ok(leaf) => leaf,
                Err(message) => {
                    self.fail_prepared_parallel_leaves(&prepared, &message);
                    let kind = if message.starts_with("NeedsReconciliation:") {
                        "NeedsReconciliation"
                    } else {
                        "CircuitError"
                    };
                    return Err(Flow::Error(RtError::new(kind, message)));
                }
            };
            let leaf = match leaf {
                LeafStart::Memo {
                    key,
                    value,
                    artifact_sha256,
                } => {
                    let value = match &def.ret {
                        Some(ty) => match self.coerce_to_type(value, ty) {
                            Ok(value) => value,
                            Err(reason) => {
                                self.fail_prepared_parallel_leaves(&prepared, &reason);
                                return Err(Flow::Error(RtError::new("AgentDecodeError", reason)));
                            }
                        },
                        None => value,
                    };
                    LeafStart::Memo {
                        key,
                        value,
                        artifact_sha256,
                    }
                }
                leaf => leaf,
            };
            let input_json = if let LeafStart::Execute(key) = &leaf {
                match encode_parallel_input(&input) {
                    Ok(input_json) => {
                        match reserve_parallel_transport_bytes(transport_bytes, input_json.len()) {
                            Ok(total) => {
                                transport_bytes = total;
                                Some(input_json)
                            }
                            Err(reason) => {
                                let _ = self
                                    .circuit_stack
                                    .last_mut()
                                    .expect("circuit remains active")
                                    .fail_leaf(key, &reason);
                                self.fail_prepared_parallel_leaves(&prepared, &reason);
                                return Err(Flow::Error(RtError::new("ResourceLimit", reason)));
                            }
                        }
                    }
                    Err(reason) => {
                        let _ = self
                            .circuit_stack
                            .last_mut()
                            .expect("circuit remains active")
                            .fail_leaf(key, &reason);
                        self.fail_prepared_parallel_leaves(&prepared, &reason);
                        return Err(Flow::Error(RtError::new("JsonError", reason)));
                    }
                }
            } else {
                None
            };
            prepared.push((index, leaf, input_json));
        }
        // Memo hits are free. Every executing member is one agent invocation;
        // before any member launches, each enclosing cap must have room for
        // all of them, and each member receives an even share of every
        // remainder, so the members together can never exceed a cap (§5.54).
        // Their actual spend is settled on return.
        let executing = prepared
            .iter()
            .filter(|(_, leaf, _)| matches!(leaf, LeafStart::Execute(_)))
            .count() as u64;
        let share = match self.reserve_parallel(executing) {
            Ok(share) => share,
            Err(breach) => {
                let error = self.breach_at(ctx, callsite, &breach);
                self.fail_prepared_parallel_leaves(&prepared, &breach.message());
                return Err(error);
            }
        };
        let observation = if self.journal.observations_enabled() {
            let frame = self
                .circuit_stack
                .last_mut()
                .expect("isolated fan-out requires a circuit");
            let circuit_id = frame.run_id.clone();
            let circuit_node = frame.observation_node_id();
            let occurrence = frame
                .next_observation_fanout()
                .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
            let callsite_key = format!("{}:{}", callsite.start, callsite.end);
            let occurrence_key = occurrence.to_string();
            let fork_node = stable_id(
                "fork",
                &[&circuit_id, &parent, &callsite_key, &occurrence_key],
            );
            let merge_node = stable_id(
                "merge",
                &[&circuit_id, &parent, &callsite_key, &occurrence_key],
            );
            Some(ParallelObservation {
                circuit_id,
                circuit_node,
                fork_span: stable_id("span", &[&fork_node]),
                merge_span: stable_id("span", &[&merge_node]),
                fork_node,
                merge_node,
                occurrence,
            })
        } else {
            None
        };
        if let Some(observation) = &observation {
            let started_ns = self.circuit_observation_ns();
            for record in [
                ObservationRecord::Node {
                    node_id: observation.fork_node.clone(),
                    node_kind: "fork",
                    title: format!("parallel {} fan-out", def.name),
                    parent_id: Some(observation.circuit_node.clone()),
                    role: None,
                    attempt: observation.occurrence,
                },
                ObservationRecord::Node {
                    node_id: observation.merge_node.clone(),
                    node_kind: "merge",
                    title: format!("parallel {} merge", def.name),
                    parent_id: Some(observation.circuit_node.clone()),
                    role: None,
                    attempt: observation.occurrence,
                },
                ObservationRecord::Edge {
                    from: observation.circuit_node.clone(),
                    to: observation.fork_node.clone(),
                    edge_kind: "ownership",
                },
                ObservationRecord::Edge {
                    from: observation.circuit_node.clone(),
                    to: observation.merge_node.clone(),
                    edge_kind: "ownership",
                },
                ObservationRecord::Edge {
                    from: observation.fork_node.clone(),
                    to: observation.merge_node.clone(),
                    edge_kind: "merge_target",
                },
                ObservationRecord::Status {
                    node_id: observation.fork_node.clone(),
                    status: "running",
                    reason: String::new(),
                },
                ObservationRecord::Status {
                    node_id: observation.merge_node.clone(),
                    status: "pending",
                    reason: String::new(),
                },
                ObservationRecord::Span {
                    span_id: observation.fork_span.clone(),
                    node_id: observation.fork_node.clone(),
                    phase: "start",
                    monotonic_ns: started_ns,
                },
            ] {
                self.record_parallel_observation(ctx, span, &observation.circuit_id, record)?;
            }
        }
        let mut results = vec![None; prepared.len()];
        let mut frontier = Vec::with_capacity(prepared.len());
        let mut jobs = Vec::new();
        let mut work_observations = observation.as_ref().map(|_| BTreeMap::new());
        for (index, leaf, input_json) in prepared {
            let key = match &leaf {
                LeafStart::Memo { key, .. } | LeafStart::Execute(key) => key,
            };
            if let Some(observation) = &observation {
                let occurrence = observation.occurrence.to_string();
                let member = index.to_string();
                let work_node = stable_id(
                    "agent",
                    &[&observation.circuit_id, key, &occurrence, &member],
                );
                let work_span = stable_id("span", &[&work_node]);
                work_observations
                    .as_mut()
                    .expect("observation work map exists when observations are enabled")
                    .insert(key.clone(), (work_node.clone(), work_span.clone()));
                let dependency_nodes = {
                    let frame = self
                        .circuit_stack
                        .last_mut()
                        .expect("isolated fan-out requires a circuit");
                    frame.register_observation_work_node(key, &work_node);
                    frame.observed_dependency_nodes(key)
                };
                // One member is one atomic producer batch: its declaration,
                // fork/merge membership, real grafted work dependencies, and
                // initial status/span land in one chained event or not at all.
                let mut records = Vec::with_capacity(6 + dependency_nodes.len());
                records.push((
                    ObservationPayload::None,
                    ObservationRecord::Node {
                        node_id: work_node.clone(),
                        node_kind: "agent",
                        title: format!("{} #{}", def.name, index + 1),
                        parent_id: Some(observation.fork_node.clone()),
                        role: Some(def.name.clone()),
                        attempt: observation.occurrence,
                    },
                ));
                records.push((
                    ObservationPayload::None,
                    ObservationRecord::Edge {
                        from: observation.fork_node.clone(),
                        to: work_node.clone(),
                        edge_kind: "fork_member",
                    },
                ));
                records.push((
                    ObservationPayload::None,
                    ObservationRecord::Edge {
                        from: work_node.clone(),
                        to: observation.merge_node.clone(),
                        edge_kind: "merge_member",
                    },
                ));
                for dependency_node in dependency_nodes {
                    records.push((
                        ObservationPayload::None,
                        ObservationRecord::Edge {
                            from: dependency_node,
                            to: work_node.clone(),
                            edge_kind: "dependency",
                        },
                    ));
                }
                let (input_digest, input_complete) = match input_json.as_deref() {
                    Some(encoded) => (crate::observation::sha256_hex(encoded.as_bytes()), true),
                    None => (
                        crate::observation::sha256_hex(
                            format!("memoized-work-key:{key}").as_bytes(),
                        ),
                        false,
                    ),
                };
                records.push((
                    ObservationPayload::Digest(input_digest.clone()),
                    ObservationRecord::Input {
                        node_id: work_node.clone(),
                        digest: input_digest,
                        complete: input_complete,
                    },
                ));
                records.push((
                    ObservationPayload::None,
                    ObservationRecord::Status {
                        node_id: work_node.clone(),
                        status: if matches!(&leaf, LeafStart::Memo { .. }) {
                            "complete"
                        } else {
                            "running"
                        },
                        reason: if matches!(&leaf, LeafStart::Memo { .. }) {
                            "memoized".into()
                        } else {
                            String::new()
                        },
                    },
                ));
                records.push((
                    ObservationPayload::None,
                    ObservationRecord::Span {
                        span_id: work_span,
                        node_id: work_node,
                        phase: "start",
                        monotonic_ns: self.circuit_observation_ns(),
                    },
                ));
                self.journal
                    .record_observation_batch(
                        &observation.circuit_id,
                        Some((ctx.module.as_str(), callsite)),
                        records,
                    )
                    .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
            }
            match leaf {
                LeafStart::Memo {
                    key,
                    value,
                    artifact_sha256,
                } => {
                    frontier.push(key.clone());
                    results[index] = Some(value);
                    let work = work_observations
                        .as_ref()
                        .and_then(|work| work.get(&key).cloned());
                    if let (Some((work_node, work_span)), Some(observation)) =
                        (work, observation.as_ref())
                    {
                        self.journal
                            .record_observations(
                                &observation.circuit_id,
                                Some((ctx.module.as_str(), callsite)),
                                [
                                    (
                                        ObservationPayload::Digest(artifact_sha256.clone()),
                                        ObservationRecord::Artifact {
                                            node_id: work_node.clone(),
                                            digest: artifact_sha256,
                                        },
                                    ),
                                    (
                                        ObservationPayload::None,
                                        ObservationRecord::Span {
                                            span_id: work_span,
                                            node_id: work_node,
                                            phase: "end",
                                            monotonic_ns: self.circuit_observation_ns(),
                                        },
                                    ),
                                ],
                            )
                            .map_err(|message| {
                                Flow::Error(RtError::new("ObservationError", message))
                            })?;
                    }
                }
                LeafStart::Execute(key) => {
                    frontier.push(key.clone());
                    jobs.push((
                        index,
                        key,
                        input_json.expect("executed parallel leaf has serialized input"),
                    ));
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
                // Parent-assigned observation identity: the member node was
                // declared (atomically, pre-spawn) in this parent's stream,
                // so the child can stamp an explicit join key on its own
                // observation events. Never invented when the member has no
                // declared node.
                let parent_observation = observation.as_ref().and_then(|observation| {
                    let (work_node, _) = work_observations.as_ref()?.get(&key)?;
                    Some((observation.circuit_id.clone(), work_node.clone()))
                });
                let builder = thread::Builder::new().name(format!("sema-agent-{track_id}"));
                match spawn_agent_thread(builder, move || {
                    let mut session = Session::load_child(
                        &root,
                        &child_parent_run_id,
                        &track_id,
                        parent_observation,
                    )?;
                    let mut result = session.call_json_within(&module, &name, &input_json, share);
                    if let Err(message) = session.close() {
                        let cause = crate::loader::SessionCause::from_value(&Value::error(
                            "JournalUnavailable",
                            message.clone(),
                        ));
                        if result.result.is_ok() {
                            result.result = Err((message, cause));
                        }
                    }
                    Ok(result)
                }) {
                    Ok(handle) => handles.push((index, key, handle)),
                    Err(error) => completed.push((
                        index,
                        key,
                        Err(format!("isolated agent worker spawn failed: {error}")),
                    )),
                }
            }
            for (index, key, handle) in handles {
                let outcome = handle
                    .join()
                    .unwrap_or_else(|_| Err("isolated agent worker panicked".to_string()));
                completed.push((index, key, outcome));
            }
        }

        // Settle ALL launched results before artifact/observation work can fail.
        for (_, _, outcome) in &completed {
            if let Ok(call) = outcome {
                self.charge_isolated_usage(call.model_calls, call.total_tokens, call.agent_calls);
            } else if outcome
                .as_ref()
                .is_err_and(|message| message == "isolated agent worker panicked")
            {
                // The worker could have spent its entire admitted share before
                // unwinding. Conservatively exhaust that finite reservation.
                self.charge_isolated_usage(
                    share.model_calls.unwrap_or(0) as i64,
                    share.tokens.unwrap_or(0) as i64,
                    share.agent_calls.unwrap_or(1),
                );
            }
        }
        let mut causes = Vec::new();
        let mut errors = Vec::new();
        for (index, key, outcome) in completed {
            match outcome {
                Ok(call) => {
                    let encoded = match call.result {
                        Ok(encoded) => encoded,
                        Err((message, cause)) => {
                            causes.push(cause.into_value());
                            errors.push((key, message));
                            continue;
                        }
                    };
                    match crate::json::parse_durable(&encoded) {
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
                            let artifact_sha256 = match self
                                .circuit_stack
                                .last_mut()
                                .expect("circuit remains active")
                                .complete_leaf(&key, &value, true)
                            {
                                Ok(digest) => digest,
                                Err(message) => {
                                    errors.push((key, format!("circuit store failure: {message}")));
                                    continue;
                                }
                            };
                            let work = work_observations
                                .as_ref()
                                .and_then(|work| work.get(&key).cloned());
                            if let (Some((work_node, work_span)), Some(observation)) =
                                (work, observation.as_ref())
                            {
                                self.journal
                                    .record_observations(
                                        &observation.circuit_id,
                                        Some((ctx.module.as_str(), callsite)),
                                        [
                                            (
                                                ObservationPayload::None,
                                                ObservationRecord::Status {
                                                    node_id: work_node.clone(),
                                                    status: "complete",
                                                    reason: String::new(),
                                                },
                                            ),
                                            (
                                                ObservationPayload::Digest(artifact_sha256.clone()),
                                                ObservationRecord::Artifact {
                                                    node_id: work_node.clone(),
                                                    digest: artifact_sha256,
                                                },
                                            ),
                                            (
                                                ObservationPayload::None,
                                                ObservationRecord::Span {
                                                    span_id: work_span,
                                                    node_id: work_node,
                                                    phase: "end",
                                                    monotonic_ns: self.circuit_observation_ns(),
                                                },
                                            ),
                                        ],
                                    )
                                    .map_err(|message| {
                                        Flow::Error(RtError::new("ObservationError", message))
                                    })?;
                            }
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
        if let Some(breach) = self.budget_overrun() {
            errors.push((String::new(), breach.message()));
        }
        if !errors.is_empty() {
            let mut store_errors = Vec::new();
            for (key, reason) in &errors {
                if !key.is_empty() {
                    let work = work_observations
                        .as_ref()
                        .and_then(|work| work.get(key).cloned());
                    if let (Some((work_node, work_span)), Some(observation)) =
                        (work, observation.as_ref())
                    {
                        let (payload, status) =
                            redacted_status(work_node.clone(), "failed", reason);
                        self.record_parallel_observation_with_payload(
                            ctx,
                            callsite,
                            &observation.circuit_id,
                            payload,
                            status,
                        )?;
                        self.record_parallel_observation(
                            ctx,
                            callsite,
                            &observation.circuit_id,
                            ObservationRecord::Span {
                                span_id: work_span,
                                node_id: work_node,
                                phase: "end",
                                monotonic_ns: self.circuit_observation_ns(),
                            },
                        )?;
                    }
                    if let Err(message) = self
                        .circuit_stack
                        .last_mut()
                        .expect("circuit remains active")
                        .fail_leaf(key, reason)
                    {
                        store_errors.push(format!("circuit store failure for {key}: {message}"));
                    }
                }
            }
            if let Some(observation) = &observation {
                let failed_ns = self.circuit_observation_ns();
                for record in [
                    ObservationRecord::Status {
                        node_id: observation.fork_node.clone(),
                        status: "failed",
                        reason: "one or more fan-out members failed".into(),
                    },
                    ObservationRecord::Span {
                        span_id: observation.fork_span.clone(),
                        node_id: observation.fork_node.clone(),
                        phase: "end",
                        monotonic_ns: failed_ns,
                    },
                    ObservationRecord::Status {
                        node_id: observation.merge_node.clone(),
                        status: "cancelled",
                        reason: "fan-out did not reach merge".into(),
                    },
                ] {
                    self.record_parallel_observation(ctx, span, &observation.circuit_id, record)?;
                }
            }
            errors.extend(
                store_errors
                    .into_iter()
                    .map(|reason| (String::new(), reason)),
            );
            let message = errors
                .into_iter()
                .map(|(_, reason)| reason)
                .collect::<Vec<_>>()
                .join("; ");
            return Err(Flow::Error(RtError::with_fields(
                "ParallelError",
                message,
                vec![("causes".to_string(), Value::list(causes))],
            )));
        }
        self.circuit_stack
            .last_mut()
            .expect("circuit remains active")
            .set_frontier(&parent, frontier);
        if let Some(observation) = observation {
            let finished_ns = self.circuit_observation_ns();
            for record in [
                ObservationRecord::Status {
                    node_id: observation.fork_node.clone(),
                    status: "complete",
                    reason: String::new(),
                },
                ObservationRecord::Span {
                    span_id: observation.fork_span,
                    node_id: observation.fork_node,
                    phase: "end",
                    monotonic_ns: finished_ns,
                },
                ObservationRecord::Status {
                    node_id: observation.merge_node.clone(),
                    status: "running",
                    reason: String::new(),
                },
                ObservationRecord::Span {
                    span_id: observation.merge_span.clone(),
                    node_id: observation.merge_node.clone(),
                    phase: "start",
                    monotonic_ns: finished_ns,
                },
                ObservationRecord::Status {
                    node_id: observation.merge_node.clone(),
                    status: "complete",
                    reason: String::new(),
                },
                ObservationRecord::Span {
                    span_id: observation.merge_span,
                    node_id: observation.merge_node,
                    phase: "end",
                    monotonic_ns: self.circuit_observation_ns(),
                },
            ] {
                self.record_parallel_observation(ctx, span, &observation.circuit_id, record)?;
            }
        }
        Ok(Value::list(
            results
                .into_iter()
                .map(|value| value.expect("every isolated job completed"))
                .collect(),
        ))
    }

    pub(crate) fn circuit_observation_ns(&self) -> u64 {
        self.circuit_stack
            .last()
            .map(|frame| frame.observation_elapsed_ns())
            .unwrap_or(0)
    }

    fn fail_prepared_parallel_leaves(
        &mut self,
        prepared: &[(usize, LeafStart, Option<String>)],
        reason: &str,
    ) {
        for (_, leaf, _) in prepared {
            if let LeafStart::Execute(key) = leaf {
                let _ = self
                    .circuit_stack
                    .last_mut()
                    .expect("circuit remains active")
                    .fail_leaf(key, reason);
            }
        }
    }

    fn record_parallel_observation(
        &mut self,
        ctx: &Ctx,
        span: Span,
        circuit_id: &str,
        record: ObservationRecord,
    ) -> ExecResult<()> {
        self.record_parallel_observation_with_payload(
            ctx,
            span,
            circuit_id,
            ObservationPayload::None,
            record,
        )
    }

    fn record_parallel_observation_with_payload(
        &mut self,
        ctx: &Ctx,
        span: Span,
        circuit_id: &str,
        payload: ObservationPayload,
        record: ObservationRecord,
    ) -> ExecResult<()> {
        self.journal
            .record_observation(
                circuit_id,
                Some((ctx.module.as_str(), span)),
                payload,
                record,
            )
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))
    }
}

fn parallel_safe(effect: &str) -> bool {
    matches!(
        effect,
        "model.invoke" | "model.embed" | "fs.read" | "db.read" | "net.connect" | "config.read"
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use crate::circuit::FAIL_NEXT_ARTIFACT_STORE;

    use super::{
        reserve_parallel_transport_bytes, FAIL_NEXT_AGENT_SPAWN, MAX_PARALLEL_TRANSPORT_BYTES,
        PARALLEL_INPUT_ENCODINGS, PARALLEL_TRANSPORT_LIMIT,
    };

    fn string_field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
        text.split(&format!("\"{name}\":\""))
            .nth(1)?
            .split('"')
            .next()
    }

    fn observation_segments(journal: &str) -> Vec<&str> {
        journal
            .lines()
            .flat_map(|line| line.split("\"schema\":\"sema.observation/v1\"").skip(1))
            .collect()
    }

    #[test]
    fn aggregate_parallel_transport_is_bounded() {
        assert_eq!(
            reserve_parallel_transport_bytes(MAX_PARALLEL_TRANSPORT_BYTES - 1, 1).unwrap(),
            MAX_PARALLEL_TRANSPORT_BYTES
        );
        assert!(
            reserve_parallel_transport_bytes(MAX_PARALLEL_TRANSPORT_BYTES, 1)
                .unwrap_err()
                .contains("transport limit")
        );
        assert!(reserve_parallel_transport_bytes(usize::MAX, 1)
            .unwrap_err()
            .contains("overflowed"));
    }

    fn parallel_project(prefix: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("{prefix}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            concat!(
                "@provides(\"agent.execute\")\n",
                "def execute(packet: dict[str, any]) -> str !{}:\n",
                "    return packet[\"inputs\"][\"input\"]\n",
                "model remote_model = model(\"remote_model\")\n",
                "agent worker(input: str) -> str by remote_model:\n",
                "    sem \"Return isolated work\"\n",
                "    budget model_calls=1, tokens=64\n",
                "circuit fan_out() -> list[str] !{model.invoke}:\n",
                "    budget agent_calls=2, spawn_depth=0, model_calls=2, tokens=256\n",
                "    return parallel [worker(input) for input in [\"a\", \"b\"]]\n",
                "def main() -> list[str] !{model.invoke}:\n",
                "    return fan_out()\n",
            ),
        )
        .unwrap();
        root
    }

    #[test]
    fn memoized_parallel_fork_encodes_no_transport_inputs() {
        let root = parallel_project("sema-agent-memo-transport");
        PARALLEL_INPUT_ENCODINGS.with(|count| count.set(0));
        crate::loader::run_project(&root).unwrap();
        assert_eq!(PARALLEL_INPUT_ENCODINGS.with(std::cell::Cell::get), 2);
        let run_id = crate::circuit_store::list_runs(&root)
            .unwrap()
            .pop()
            .unwrap();
        let checkpoint = crate::circuit::list_checkpoints(&root, &run_id)
            .unwrap()
            .pop()
            .unwrap();
        PARALLEL_INPUT_ENCODINGS.with(|count| count.set(0));
        crate::circuit::fork_project(&root, &run_id, &checkpoint.key).unwrap();
        assert_eq!(PARALLEL_INPUT_ENCODINGS.with(std::cell::Cell::get), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn transport_cap_retains_prepared_evidence_and_reenters_safe_work() {
        let root = parallel_project("sema-agent-transport-cap");
        PARALLEL_TRANSPORT_LIMIT.with(|limit| limit.set(Some(4)));
        let error = crate::loader::run_project(&root)
            .err()
            .expect("transport cap must fail the fan-out");
        PARALLEL_TRANSPORT_LIMIT.with(|limit| limit.set(None));
        assert!(error.contains("ResourceLimit"), "{error}");
        let run_id = crate::circuit_store::list_runs(&root)
            .unwrap()
            .pop()
            .unwrap();
        let circuit_dir = root.join(".sema/runs").join(&run_id);
        assert!(fs::read_dir(circuit_dir.join("memos"))
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().ends_with(".started")));
        let journal = fs::read_to_string(
            fs::read_dir(root.join(".sema/runs"))
                .unwrap()
                .flatten()
                .find_map(|entry| {
                    let path = entry.path().join("journal.jsonl");
                    path.exists().then_some(path)
                })
                .unwrap(),
        )
        .unwrap();
        assert!(journal.contains("\"status\":\"failed\""));
        assert!(journal.contains("\"phase\":\"end\""));
        let resumed = crate::circuit::resume_project(&root, &run_id).unwrap();
        assert_eq!(resumed.main_result.display(), "[\"a\", \"b\"]");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn injected_spawn_failure_closes_published_fanout_observations() {
        let root =
            std::env::temp_dir().join(format!("sema-agent-spawn-failure-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            concat!(
                "@provides(\"agent.execute\")\n",
                "def execute(packet: dict[str, any]) -> str !{}:\n",
                "    return packet[\"inputs\"][\"input\"]\n",
                "model remote_model = model(\"remote_model\")\n",
                "agent worker(input: str) -> str by remote_model:\n",
                "    sem \"Return isolated work\"\n",
                "    budget model_calls=1, tokens=64\n",
                "circuit fan_out(inputs: list[str]) -> list[str] !{model.invoke}:\n",
                "    budget agent_calls=2, spawn_depth=0, model_calls=2, tokens=256\n",
                "    return parallel [worker(input) for input in inputs]\n",
                "def main() -> list[str] !{model.invoke}:\n",
                "    return fan_out([\"first\", \"second\"])\n",
            ),
        )
        .unwrap();
        FAIL_NEXT_AGENT_SPAWN.with(|flag| flag.set(true));
        let error = crate::loader::run_project(&root)
            .err()
            .expect("injected worker spawn must fail the fan-out");
        assert!(
            error.contains("injected isolated agent spawn failure"),
            "{error}"
        );
        let journal = fs::read_dir(root.join(".sema/runs"))
            .unwrap()
            .flatten()
            .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
            .find(|text| text.contains("\"node_kind\":\"fork\""))
            .expect("parent journal must retain fan-out observations");
        let mut statuses = std::collections::BTreeMap::new();
        let mut spans = std::collections::BTreeMap::new();
        for segment in observation_segments(&journal) {
            let Some(record) = segment.split("\"record\":").nth(1) else {
                continue;
            };
            match string_field(record, "type") {
                Some("status") => {
                    statuses.insert(
                        string_field(record, "node_id").unwrap().to_string(),
                        string_field(record, "status").unwrap().to_string(),
                    );
                }
                Some("span") => {
                    spans.insert(
                        string_field(record, "span_id").unwrap().to_string(),
                        string_field(record, "phase").unwrap() == "end",
                    );
                }
                _ => {}
            }
        }
        assert!(!statuses.is_empty(), "published nodes must retain statuses");
        assert!(
            !spans.is_empty(),
            "published spans must retain lifecycle records"
        );
        assert!(statuses
            .values()
            .all(|status| !matches!(status.as_str(), "running" | "pending")));
        assert!(spans.values().all(|ended| *ended));
        let artifact_nodes: Vec<String> = observation_segments(&journal)
            .into_iter()
            .filter_map(|segment| segment.split("\"record\":").nth(1))
            .filter(|record| string_field(record, "type") == Some("artifact"))
            .map(|record| string_field(record, "node_id").unwrap().to_string())
            .collect();
        assert_eq!(
            artifact_nodes.len(),
            1,
            "exactly the surviving member stores an artifact"
        );
        assert!(
            artifact_nodes
                .iter()
                .all(|node| statuses.get(node).map(String::as_str) == Some("complete")),
            "artifact records may only reference completed nodes"
        );
    }

    #[test]
    fn injected_artifact_store_failure_publishes_no_artifact_observation() {
        let root = std::env::temp_dir().join(format!(
            "sema-agent-artifact-store-failure-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/main.sema"),
            concat!(
                "@provides(\"agent.execute\")\n",
                "def execute(packet: dict[str, any]) -> str !{}:\n",
                "    return packet[\"inputs\"][\"input\"]\n",
                "model remote_model = model(\"remote_model\")\n",
                "agent worker(input: str) -> str by remote_model:\n",
                "    sem \"Return isolated work\"\n",
                "    budget model_calls=1, tokens=64\n",
                "circuit fan_out() -> list[str] !{model.invoke}:\n",
                "    budget agent_calls=1, spawn_depth=0, model_calls=1, tokens=128\n",
                "    return parallel [worker(input) for input in [\"value\"]]\n",
                "def main() -> list[str] !{model.invoke}:\n",
                "    return fan_out()\n",
            ),
        )
        .unwrap();
        FAIL_NEXT_ARTIFACT_STORE.with(|flag| flag.set(true));
        let error = crate::loader::run_project(&root)
            .err()
            .expect("injected artifact store failure must fail the fan-out");
        assert!(error.contains("injected artifact store failure"), "{error}");
        let journal = fs::read_dir(root.join(".sema/runs"))
            .unwrap()
            .flatten()
            .filter_map(|entry| fs::read_to_string(entry.path().join("journal.jsonl")).ok())
            .find(|text| text.contains("\"node_kind\":\"fork\""))
            .expect("parent journal must retain failed fan-out observations");
        assert!(!observation_segments(&journal)
            .into_iter()
            .filter_map(|segment| segment.split("\"record\":").nth(1))
            .any(|record| string_field(record, "type") == Some("artifact")));
        let circuit_memos = fs::read_dir(root.join(".sema/runs"))
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("fan-out-"))
            .flat_map(|entry| {
                fs::read_dir(entry.path().join("memos"))
                    .into_iter()
                    .flatten()
            })
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".json"))
            .count();
        assert_eq!(
            circuit_memos, 0,
            "the single member's failed artifact store must not leave a committed memo"
        );
        let resumed = crate::loader::run_project(&root)
            .expect("rerun after an artifact store failure must re-execute cleanly");
        assert_eq!(resumed.main_result.display(), "[\"value\"]");
    }
}
