//! Circuit call boundary: durable ownership plus aggregate nested budgets.

use std::rc::Rc;

use sema_core::span::Span;

use crate::circuit::{CircuitFrame, CircuitSpend};
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::observation::{redacted_status, stable_id, ObservationPayload, ObservationRecord};
use crate::value::{CircuitVal, FnVal, Value};

pub(crate) struct CircuitDecisionObservation {
    circuit_id: String,
    circuit_node: String,
    decision_node: String,
    decision_span: String,
    started_ns: u64,
}

/// One live `supervise` scope under the active circuit: the published scope
/// node plus its currently open attempt. Kept on an explicit stack in the
/// interpreter so nested scopes pair by depth token and a scope leaked by an
/// aborted heal gauntlet is still closed at the next hook or circuit exit.
pub(crate) struct SuperviseObservation {
    circuit_id: String,
    scope_node: String,
    scope_span: String,
    module: String,
    span: Span,
    attempt_node: String,
    attempt_span: String,
    pub(crate) attempt: u32,
    attempt_open: bool,
    restart_limit: u64,
    restarts_used: u64,
}

const SUPERVISE_ABORT_REASON: &str = "supervise scope aborted before closure";

/// Loop error outcomes carry the admitted-iteration count after the
/// disposition (`while.error:3`), so suffix matching alone is not enough.
fn decision_failed(outcome: &str) -> bool {
    outcome.ends_with(".error") || outcome.contains(".error:")
}

/// The viewer validates this exact title against the outcome prefix; both
/// sides derive it from the same closed grammar.
fn decision_title(outcome: &str) -> &'static str {
    if outcome.starts_with("if.") {
        "if decision"
    } else if outcome.starts_with("while.") {
        "while decision"
    } else if outcome.starts_with("for.") {
        "for decision"
    } else {
        "match decision"
    }
}

impl Interp {
    pub(crate) fn begin_circuit_decision(
        &mut self,
        ctx: &Ctx,
        span: Span,
    ) -> ExecResult<Option<CircuitDecisionObservation>> {
        if !self.journal.observations_enabled() || self.circuit_stack.is_empty() {
            return Ok(None);
        }
        let started_ns = self
            .circuit_stack
            .last()
            .expect("active circuit was checked")
            .observation_elapsed_ns();
        let (circuit_id, circuit_node, decision_node, decision_span) = self
            .circuit_stack
            .last_mut()
            .expect("active circuit was checked")
            .next_observation_decision(&ctx.module, span)
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        Ok(Some(CircuitDecisionObservation {
            circuit_id,
            circuit_node,
            decision_node,
            decision_span,
            started_ns,
        }))
    }

    pub(crate) fn record_circuit_decision_arm(
        &mut self,
        ctx: &Ctx,
        span: Span,
        kind: &'static str,
        arm_index: usize,
        observation: Option<CircuitDecisionObservation>,
    ) -> ExecResult<()> {
        if observation.is_none() {
            return Ok(());
        }
        let ordinal = arm_index.checked_add(1).ok_or_else(|| {
            Flow::Error(RtError::new(
                "ObservationError",
                "decision arm index overflowed",
            ))
        })?;
        self.record_circuit_decision(ctx, span, &format!("{kind}.arm:{ordinal}"), observation)
    }

    /// One terminal loop outcome: `{kind}.{disposition}:{admitted}` where
    /// `admitted` is the number of iterations the guard genuinely admitted.
    /// Loops publish exactly one decision per statement execution, so a hot
    /// loop can never flood the journal with per-iteration records.
    pub(crate) fn record_circuit_loop_decision(
        &mut self,
        ctx: &Ctx,
        span: Span,
        kind: &'static str,
        disposition: &'static str,
        admitted: u64,
        observation: Option<CircuitDecisionObservation>,
    ) -> ExecResult<()> {
        if observation.is_none() {
            return Ok(());
        }
        self.record_circuit_decision(
            ctx,
            span,
            &format!("{kind}.{disposition}:{admitted}"),
            observation,
        )
    }

    pub(crate) fn record_circuit_decision(
        &mut self,
        ctx: &Ctx,
        span: Span,
        outcome: &str,
        observation: Option<CircuitDecisionObservation>,
    ) -> ExecResult<()> {
        let Some(observation) = observation else {
            return Ok(());
        };
        let CircuitDecisionObservation {
            circuit_id,
            circuit_node,
            decision_node,
            decision_span,
            started_ns,
        } = observation;
        let finished_ns = self
            .circuit_stack
            .last()
            .expect("active circuit was checked")
            .observation_elapsed_ns();
        let failed = decision_failed(outcome);
        self.journal
            .record_observations(
                &circuit_id,
                Some((ctx.module.as_str(), span)),
                [
                    (
                        ObservationPayload::None,
                        ObservationRecord::Node {
                            node_id: decision_node.clone(),
                            node_kind: "decision",
                            title: decision_title(outcome).into(),
                            parent_id: Some(circuit_node.clone()),
                            role: None,
                            attempt: 1,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Edge {
                            from: circuit_node,
                            to: decision_node.clone(),
                            edge_kind: "ownership",
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Span {
                            span_id: decision_span.clone(),
                            node_id: decision_node.clone(),
                            phase: "start",
                            monotonic_ns: started_ns,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: decision_node.clone(),
                            status: if failed { "failed" } else { "complete" },
                            reason: if failed {
                                "decision evaluation did not complete".into()
                            } else {
                                String::new()
                            },
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Decision {
                            node_id: decision_node.clone(),
                            outcome: outcome.into(),
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Span {
                            span_id: decision_span,
                            node_id: decision_node,
                            phase: "end",
                            monotonic_ns: finished_ns,
                        },
                    ),
                ],
            )
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        Ok(())
    }

    pub(crate) fn record_circuit_require_gate(
        &mut self,
        ctx: &Ctx,
        span: Span,
        outcome: &'static str,
    ) -> ExecResult<()> {
        if !self.journal.observations_enabled() || self.circuit_stack.is_empty() {
            return Ok(());
        }
        let (circuit_id, circuit_node, gate_node) = self
            .circuit_stack
            .last_mut()
            .expect("active circuit was checked")
            .next_observation_gate(&ctx.module, span)
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        let status = if outcome == "passed" {
            "complete"
        } else {
            "failed"
        };
        let reason = if outcome == "passed" {
            String::new()
        } else {
            "contract gate did not pass".to_string()
        };
        self.journal
            .record_observations(
                &circuit_id,
                Some((ctx.module.as_str(), span)),
                [
                    (
                        ObservationPayload::None,
                        ObservationRecord::Node {
                            node_id: gate_node.clone(),
                            node_kind: "gate",
                            title: "require gate".into(),
                            parent_id: Some(circuit_node.clone()),
                            role: None,
                            attempt: 1,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Edge {
                            from: circuit_node,
                            to: gate_node.clone(),
                            edge_kind: "ownership",
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Gate {
                            node_id: gate_node.clone(),
                            outcome: outcome.into(),
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: gate_node,
                            status,
                            reason,
                        },
                    ),
                ],
            )
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        Ok(())
    }

    pub(crate) fn call_circuit_value(
        &mut self,
        _ctx: &Ctx,
        circuit: &Rc<CircuitVal>,
        args: Vec<Value>,
        kwargs: Vec<(String, Value)>,
        _span: Span,
    ) -> ExecResult<Value> {
        let def = circuit.decl.callable.clone();
        let owner = format!("circuit `{}`", def.name);
        let spec = self
            .declared_budget(
                sema_core::budget::BudgetSite::Circuit,
                &circuit.module,
                &owner,
                &def.body,
            )
            .map_err(|message| Flow::Error(RtError::new("BudgetError", message)))?;
        let fnval = FnVal {
            def: Rc::new(def.clone()),
            module: circuit.module.clone(),
            captured: None,
            policies: Vec::new(),
        };
        if !self.circuit_stack.is_empty() {
            // A nested circuit is one invocation under its parent's frames:
            // every key it declares — agent_calls and spawn_depth included —
            // is enforced as min(declared, parent remaining) (§5.54).
            if spec.is_empty() {
                return self.call_fn(&fnval, args, kwargs, Vec::new());
            }
            self.push_budget(spec, owner, None);
            let result = self.call_fn(&fnval, args, kwargs, Vec::new());
            self.budget_stack.pop();
            return result;
        }
        self.journal
            .run_id()
            .map_err(|message| Flow::Error(RtError::new("JournalUnavailable", message)))?;
        let (semantic_identity, sites) =
            crate::replay_identity::project(&self.sources, &self.config)
                .map_err(|message| Flow::Error(RtError::new("CircuitError", message)))?;
        self.replay_sites = sites;
        let frame = CircuitFrame::start(
            &self.root,
            &def,
            self.journal.observations_enabled(),
            &semantic_identity,
        )
        .map_err(|message| {
            if let Some(detail) = message.strip_prefix("NeedsReconciliation: ") {
                Flow::Error(RtError::new("NeedsReconciliation", detail))
            } else {
                Flow::Error(RtError::new("CircuitStoreError", message))
            }
        })?;
        let module_span = Some((circuit.module.as_str(), def.span));
        let observation_ids = self.journal.observations_enabled().then(|| {
            (
                frame.run_id.clone(),
                frame.observation_node_id(),
                frame.observation_span_id(),
            )
        });
        if let Some((circuit_id, circuit_node, circuit_span)) = &observation_ids {
            for record in [
                ObservationRecord::Node {
                    node_id: circuit_node.clone(),
                    node_kind: "circuit",
                    title: def.name.clone(),
                    parent_id: None,
                    role: None,
                    attempt: 1,
                },
                ObservationRecord::Status {
                    node_id: circuit_node.clone(),
                    status: "running",
                    reason: String::new(),
                },
                ObservationRecord::Span {
                    span_id: circuit_span.clone(),
                    node_id: circuit_node.clone(),
                    phase: "start",
                    monotonic_ns: 0,
                },
            ] {
                self.journal
                    .record_observation(&circuit_id, module_span, ObservationPayload::None, record)
                    .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
            }
        }
        self.journal.record(
            "circuit.run",
            &[
                ("run_id", frame.run_id.clone()),
                ("circuit", frame.symbol.clone()),
            ],
        );
        self.circuit_stack.push(frame);
        let acc = self.push_budget(spec, owner, None);
        {
            let restored = self.circuit_stack.last().expect("frame pushed").restored;
            let frame = self
                .budget_stack
                .last_mut()
                .and_then(Rc::get_mut)
                .expect("budget frame just pushed");
            {
                let mut fields = acc.fields.borrow_mut();
                fields.insert(
                    "total_calls".into(),
                    Value::Int(restored.model_calls as i64),
                );
                fields.insert("total_tokens".into(), Value::Int(restored.tokens as i64));
            }
            frame.spend.model_calls.set(restored.model_calls);
            frame.spend.tokens.set(restored.tokens);
            frame.spend.agent_calls.set(restored.agent_calls);
            frame.prior_seconds = restored.seconds;
            let spend = CircuitSpend {
                spend: frame.spend.clone(),
                started: frame.started,
                prior_seconds: restored.seconds,
            };
            self.circuit_stack
                .last_mut()
                .expect("frame pushed")
                .attach_spend(spend);
        }
        let supervise_watermark = self.supervise_observations.len();
        let mut result = self.call_fn(&fnval, args, kwargs, Vec::new());
        self.budget_stack.pop();
        // Topology closure backstop: a supervise scope leaked past its own
        // hooks (for example by an aborted heal gauntlet caught outside this
        // circuit's statements) is terminally closed here, while its frame is
        // still on the stack. An observation failure never masks the primary
        // circuit result error.
        if let Err(error) = self.close_leaked_supervise_observations(supervise_watermark) {
            result = result.and(Err(error));
        }
        let mut frame = self.circuit_stack.pop().expect("circuit frame was pushed");
        let (status, reason) = match &result {
            Ok(_) => ("complete", String::new()),
            Err(Flow::Error(error)) if error.suspension_kind() == Some("NeedsSignal") => {
                ("awaiting_signal", error.message())
            }
            Err(Flow::Error(error)) if error.suspension_kind() == Some("NeedsReconciliation") => {
                ("suspended", error.message())
            }
            Err(Flow::Error(error)) => ("failed", error.message()),
            Err(_) => ("failed", "non-local control flow".to_string()),
        };
        frame
            .finish(status, &reason)
            .map_err(|message| Flow::Error(RtError::new("CircuitStoreError", message)))?;
        if let Some((circuit_id, circuit_node, circuit_span)) = observation_ids {
            let spent = frame.spent();
            for (resource, used, limit) in [
                ("agent_calls", spent.agent_calls, spec.agent_calls),
                ("model_calls", spent.model_calls, spec.model_calls),
                ("tokens", spent.tokens, spec.tokens),
            ] {
                let Some(limit) = limit else { continue };
                self.journal
                    .record_observation(
                        &circuit_id,
                        module_span,
                        ObservationPayload::None,
                        ObservationRecord::Budget {
                            node_id: circuit_node.clone(),
                            resource,
                            used,
                            limit,
                        },
                    )
                    .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
            }
            let status = frame.observation_status().0;
            let (status_payload, status_record) = if reason.is_empty() {
                (
                    ObservationPayload::None,
                    ObservationRecord::Status {
                        node_id: circuit_node.clone(),
                        status,
                        reason: String::new(),
                    },
                )
            } else {
                redacted_status(circuit_node.clone(), status, &reason)
            };
            self.journal
                .record_observation(&circuit_id, module_span, status_payload, status_record)
                .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
            self.journal
                .record_observation(
                    &circuit_id,
                    module_span,
                    ObservationPayload::None,
                    ObservationRecord::Span {
                        span_id: circuit_span,
                        node_id: circuit_node,
                        phase: "end",
                        monotonic_ns: frame.observation_elapsed_ns(),
                    },
                )
                .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        }
        result
    }

    /// Reserve and publish one supervise scope plus its first attempt as one
    /// atomic batch, before any supervised work runs. Returns this scope's
    /// stack depth token; later hooks pass it back so nested and leaked
    /// scopes can never be confused. Scopes outside a circuit, with the
    /// journal off, or without any source anchor are not observed.
    pub(crate) fn begin_supervise_observation(
        &mut self,
        ctx: &Ctx,
        span: Option<Span>,
        restart_limit: i64,
    ) -> ExecResult<usize> {
        let depth = self.supervise_observations.len();
        if !self.journal.observations_enabled() || self.circuit_stack.is_empty() {
            self.supervise_observations.push(None);
            return Ok(depth);
        }
        let Some(span) = span else {
            // Neither a label expression nor a work statement: nothing
            // observable executes and there is no source anchor to link.
            self.supervise_observations.push(None);
            return Ok(depth);
        };
        let started_ns = self.circuit_observation_ns();
        let (circuit_id, circuit_node, scope_node, scope_span) = self
            .circuit_stack
            .last_mut()
            .expect("active circuit was checked")
            .next_observation_supervise(&ctx.module, span)
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        let attempt_node = stable_id("supervise-attempt", &[&scope_node, "1"]);
        let attempt_span = stable_id("span", &[&attempt_node]);
        self.journal
            .record_observations(
                &circuit_id,
                Some((ctx.module.as_str(), span)),
                [
                    (
                        ObservationPayload::None,
                        ObservationRecord::Node {
                            node_id: scope_node.clone(),
                            node_kind: "task",
                            title: "supervise scope".into(),
                            parent_id: Some(circuit_node.clone()),
                            role: None,
                            attempt: 1,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Edge {
                            from: circuit_node,
                            to: scope_node.clone(),
                            edge_kind: "ownership",
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Span {
                            span_id: scope_span.clone(),
                            node_id: scope_node.clone(),
                            phase: "start",
                            monotonic_ns: started_ns,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: scope_node.clone(),
                            status: "running",
                            reason: String::new(),
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Node {
                            node_id: attempt_node.clone(),
                            node_kind: "retry",
                            title: "supervise attempt".into(),
                            parent_id: Some(scope_node.clone()),
                            role: None,
                            attempt: 1,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Edge {
                            from: scope_node.clone(),
                            to: attempt_node.clone(),
                            edge_kind: "ownership",
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Span {
                            span_id: attempt_span.clone(),
                            node_id: attempt_node.clone(),
                            phase: "start",
                            monotonic_ns: started_ns,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: attempt_node.clone(),
                            status: "running",
                            reason: String::new(),
                        },
                    ),
                ],
            )
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        self.supervise_observations.push(Some(SuperviseObservation {
            circuit_id,
            scope_node,
            scope_span,
            module: ctx.module.clone(),
            span,
            attempt_node,
            attempt_span,
            attempt: 1,
            attempt_open: true,
            restart_limit: restart_limit.max(0) as u64,
            restarts_used: 0,
        }));
        Ok(depth)
    }

    /// Close the currently open attempt as failed. The raw error is retained
    /// only as a SHA-256 digest of the same `kind: message` text the raw
    /// journal's `supervise.failure` record carries, so the two streams stay
    /// cross-verifiable without serializing failure detail twice.
    pub(crate) fn record_supervise_attempt_failure(
        &mut self,
        depth: usize,
        error: &RtError,
    ) -> ExecResult<()> {
        self.close_leaked_supervise_observations(depth.saturating_add(1))?;
        let Some(Some(observation)) = self.supervise_observations.get_mut(depth) else {
            return Ok(());
        };
        if !observation.attempt_open {
            return Ok(());
        }
        observation.attempt_open = false;
        let circuit_id = observation.circuit_id.clone();
        let module = observation.module.clone();
        let span = observation.span;
        let attempt_node = observation.attempt_node.clone();
        let attempt_span = observation.attempt_span.clone();
        let finished_ns = self.circuit_observation_ns();
        let (payload, record) = redacted_status(
            attempt_node.clone(),
            "failed",
            &format!("{}: {}", error.kind(), error.message()),
        );
        self.journal
            .record_observations(
                &circuit_id,
                Some((module.as_str(), span)),
                [
                    (payload, record),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Span {
                            span_id: attempt_span,
                            node_id: attempt_node,
                            phase: "end",
                            monotonic_ns: finished_ns,
                        },
                    ),
                ],
            )
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        Ok(())
    }

    /// Open the next attempt after the scope decided to re-run its work.
    /// `restart` is true for a `restart limit=N` retry (it consumes restart
    /// budget); a live-heal re-run opens an attempt without consuming one.
    pub(crate) fn record_supervise_retry(&mut self, depth: usize, restart: bool) -> ExecResult<()> {
        self.close_leaked_supervise_observations(depth.saturating_add(1))?;
        let Some(Some(observation)) = self.supervise_observations.get_mut(depth) else {
            return Ok(());
        };
        let attempt = observation.attempt.checked_add(1).ok_or_else(|| {
            Flow::Error(RtError::new(
                "ObservationError",
                "supervise attempt ordinal overflowed",
            ))
        })?;
        observation.attempt = attempt;
        observation.restarts_used += u64::from(restart);
        let attempt_label = attempt.to_string();
        let attempt_node = stable_id(
            "supervise-attempt",
            &[&observation.scope_node, &attempt_label],
        );
        let attempt_span = stable_id("span", &[&attempt_node]);
        observation.attempt_node = attempt_node.clone();
        observation.attempt_span = attempt_span.clone();
        observation.attempt_open = true;
        let circuit_id = observation.circuit_id.clone();
        let scope_node = observation.scope_node.clone();
        let module = observation.module.clone();
        let span = observation.span;
        let started_ns = self.circuit_observation_ns();
        self.journal
            .record_observations(
                &circuit_id,
                Some((module.as_str(), span)),
                [
                    (
                        ObservationPayload::None,
                        ObservationRecord::Node {
                            node_id: attempt_node.clone(),
                            node_kind: "retry",
                            title: "supervise attempt".into(),
                            parent_id: Some(scope_node.clone()),
                            role: None,
                            attempt,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Edge {
                            from: scope_node,
                            to: attempt_node.clone(),
                            edge_kind: "ownership",
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Span {
                            span_id: attempt_span,
                            node_id: attempt_node.clone(),
                            phase: "start",
                            monotonic_ns: started_ns,
                        },
                    ),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Status {
                            node_id: attempt_node,
                            status: "running",
                            reason: String::new(),
                        },
                    ),
                ],
            )
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        Ok(())
    }

    /// Terminally close this scope and pop its stack entry. `failure` is the
    /// error after all attempts were exhausted (the scope's work genuinely
    /// failed even when a `fallback` later recovers the statement); `None`
    /// closes the scope complete, including non-local control-flow exits.
    pub(crate) fn finish_supervise_observation(
        &mut self,
        depth: usize,
        failure: Option<&RtError>,
    ) -> ExecResult<()> {
        self.close_leaked_supervise_observations(depth.saturating_add(1))?;
        let Some(slot) = self.supervise_observations.get_mut(depth) else {
            return Ok(());
        };
        let observation = slot.take();
        self.supervise_observations.truncate(depth);
        let Some(observation) = observation else {
            return Ok(());
        };
        let finished_ns = self.circuit_observation_ns();
        let mut records = Vec::with_capacity(5);
        if observation.attempt_open {
            if let Some(error) = failure {
                records.push(redacted_status(
                    observation.attempt_node.clone(),
                    "failed",
                    &format!("{}: {}", error.kind(), error.message()),
                ));
            } else {
                records.push((
                    ObservationPayload::None,
                    ObservationRecord::Status {
                        node_id: observation.attempt_node.clone(),
                        status: "complete",
                        reason: String::new(),
                    },
                ));
            }
            records.push((
                ObservationPayload::None,
                ObservationRecord::Span {
                    span_id: observation.attempt_span.clone(),
                    node_id: observation.attempt_node.clone(),
                    phase: "end",
                    monotonic_ns: finished_ns,
                },
            ));
        }
        if let Some(error) = failure {
            records.push(redacted_status(
                observation.scope_node.clone(),
                "failed",
                &format!("{}: {}", error.kind(), error.message()),
            ));
        } else {
            records.push((
                ObservationPayload::None,
                ObservationRecord::Status {
                    node_id: observation.scope_node.clone(),
                    status: "complete",
                    reason: String::new(),
                },
            ));
        }
        records.push((
            ObservationPayload::None,
            ObservationRecord::Budget {
                node_id: observation.scope_node.clone(),
                resource: "restarts",
                used: observation.restarts_used,
                limit: observation.restart_limit,
            },
        ));
        records.push((
            ObservationPayload::None,
            ObservationRecord::Span {
                span_id: observation.scope_span.clone(),
                node_id: observation.scope_node.clone(),
                phase: "end",
                monotonic_ns: finished_ns,
            },
        ));
        self.journal
            .record_observation_batch(
                &observation.circuit_id,
                Some((observation.module.as_str(), observation.span)),
                records,
            )
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        Ok(())
    }

    /// Close every scope at or above `from_depth` as aborted: their hooks
    /// were bypassed by an error path (only the heal-gauntlet infrastructure
    /// failure today), so publish honest terminal failure statuses with a
    /// fixed reason instead of leaving open nodes behind.
    pub(crate) fn close_leaked_supervise_observations(
        &mut self,
        from_depth: usize,
    ) -> ExecResult<()> {
        while self.supervise_observations.len() > from_depth {
            let Some(observation) = self
                .supervise_observations
                .pop()
                .expect("stack length was checked")
            else {
                continue;
            };
            let finished_ns = self.circuit_observation_ns();
            let mut records = Vec::with_capacity(5);
            if observation.attempt_open {
                records.push((
                    ObservationPayload::None,
                    ObservationRecord::Status {
                        node_id: observation.attempt_node.clone(),
                        status: "failed",
                        reason: SUPERVISE_ABORT_REASON.into(),
                    },
                ));
                records.push((
                    ObservationPayload::None,
                    ObservationRecord::Span {
                        span_id: observation.attempt_span.clone(),
                        node_id: observation.attempt_node.clone(),
                        phase: "end",
                        monotonic_ns: finished_ns,
                    },
                ));
            }
            records.push((
                ObservationPayload::None,
                ObservationRecord::Status {
                    node_id: observation.scope_node.clone(),
                    status: "failed",
                    reason: SUPERVISE_ABORT_REASON.into(),
                },
            ));
            records.push((
                ObservationPayload::None,
                ObservationRecord::Budget {
                    node_id: observation.scope_node.clone(),
                    resource: "restarts",
                    used: observation.restarts_used,
                    limit: observation.restart_limit,
                },
            ));
            records.push((
                ObservationPayload::None,
                ObservationRecord::Span {
                    span_id: observation.scope_span.clone(),
                    node_id: observation.scope_node.clone(),
                    phase: "end",
                    monotonic_ns: finished_ns,
                },
            ));
            self.journal
                .record_observation_batch(
                    &observation.circuit_id,
                    Some((observation.module.as_str(), observation.span)),
                    records,
                )
                .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        }
        Ok(())
    }
}
