//! Versioned, bounded, redaction-safe debugger observation ABI (RUNTIME RT-17).
#![cfg_attr(feature = "no-journal", allow(dead_code))]

use sema_core::ast::FnDef;
use sema_core::span::Span;
use sha2::{Digest, Sha256};

use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::Interp;

use crate::json;
use crate::value::Value;

pub(crate) const OBSERVATION_SCHEMA: &str = "sema.observation/v1";
pub(crate) const OBSERVATION_PAGE_SCHEMA: &str = "sema.debug.observations/v1";
pub(crate) const MAX_OBSERVATION_BATCH_RECORDS: usize = 256;
pub(crate) const MAX_OBSERVATION_LABEL_CHARS: usize = 512;
pub(crate) const MAX_OBSERVATION_REASON_CHARS: usize = 2_048;
const MAX_EXACT_JSON_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug)]
#[allow(dead_code)] // Exact v1 reserves every RT-17 record before later producer slices emit all variants.
pub(crate) enum ObservationRecord {
    Node {
        node_id: String,
        node_kind: &'static str,
        title: String,
        parent_id: Option<String>,
        role: Option<String>,
        attempt: u32,
    },
    Edge {
        from: String,
        to: String,
        edge_kind: &'static str,
    },
    Status {
        node_id: String,
        status: &'static str,
        reason: String,
    },
    Span {
        span_id: String,
        node_id: String,
        phase: &'static str,
        monotonic_ns: u64,
    },
    Decision {
        node_id: String,
        outcome: String,
    },
    Gate {
        node_id: String,
        outcome: String,
    },
    Budget {
        node_id: String,
        resource: &'static str,
        used: u64,
        limit: u64,
    },
    Artifact {
        node_id: String,
        digest: String,
    },
    Input {
        node_id: String,
        digest: String,
        complete: bool,
    },
    Gap {
        reason: String,
        lost_records: u64,
    },
}

#[derive(Clone, Debug)]
#[allow(dead_code)] // The first circuit slice emits metadata-only payloads; validators cover the other policies.
pub(crate) enum ObservationPayload {
    None,
    Digest(String),
    Redacted,
}

impl ObservationPayload {
    pub(crate) fn digest(bytes: &[u8]) -> Self {
        Self::Digest(sha256_hex(bytes))
    }

    fn json(&self) -> Result<String, String> {
        match self {
            Self::None => Ok("{\"policy\":\"none\",\"algorithm\":\"none\",\"sha256\":null}".into()),
            Self::Digest(digest) if valid_digest(digest) => Ok(format!(
                "{{\"policy\":\"sha256_digest\",\"algorithm\":\"sha256\",\"sha256\":\"{digest}\"}}"
            )),
            Self::Digest(_) => Err("observation payload digest must be lowercase SHA-256".into()),
            Self::Redacted => {
                Ok("{\"policy\":\"redacted\",\"algorithm\":\"none\",\"sha256\":null}".into())
            }
        }
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) struct ObservationV1<'a> {
    pub(crate) cursor: u64,
    pub(crate) run_id: &'a str,
    pub(crate) circuit_id: &'a str,
    pub(crate) source_link: Option<(&'a str, &'a str)>,
    pub(crate) payload: ObservationPayload,
    pub(crate) record: ObservationRecord,
}

impl ObservationV1<'_> {
    pub(crate) fn to_json(&self) -> Result<String, String> {
        validate_label(self.run_id, "run id", MAX_OBSERVATION_LABEL_CHARS)?;
        validate_label(self.circuit_id, "circuit id", MAX_OBSERVATION_LABEL_CHARS)?;
        if self.cursor == 0 || self.cursor > MAX_EXACT_JSON_INTEGER {
            return Err("observation cursor is outside the exact JSON integer range".into());
        }
        let (source_id, ast_node_id) = match self.source_link {
            Some((source, node))
                if valid_prefixed_digest(source, "source-")
                    && valid_prefixed_digest(node, "ast-") =>
            {
                (
                    format!("\"{}\"", json::escape(source)),
                    format!("\"{}\"", json::escape(node)),
                )
            }
            Some(_) => return Err("observation source and AST ids must be canonical".into()),
            None => ("null".into(), "null".into()),
        };
        match &self.record {
            ObservationRecord::Artifact { digest, .. }
            | ObservationRecord::Input { digest, .. } => match &self.payload {
                ObservationPayload::Digest(payload_digest) if payload_digest == digest => {}
                _ => {
                    return Err(
                        "artifact and input observations must carry their record digest".into(),
                    )
                }
            },
            _ => {}
        }
        let payload = self.payload.json()?;
        let record = self.record.json()?;
        Ok(format!(
            "{{\"schema\":\"{OBSERVATION_SCHEMA}\",\"cursor\":{},\"run_id\":\"{}\",\"circuit_id\":\"{}\",\"source_id\":{source_id},\"ast_node_id\":{ast_node_id},\"payload\":{},\"record\":{record}}}",
            self.cursor,
            json::escape(self.run_id),
            json::escape(self.circuit_id),
            payload,
        ))
    }
}

impl ObservationRecord {
    fn json(&self) -> Result<String, String> {
        match self {
            Self::Node {
                node_id,
                node_kind,
                title,
                parent_id,
                role,
                attempt,
            } => {
                validate_id(node_id, "node id")?;
                validate_enum(node_kind, NODE_KINDS, "node kind")?;
                validate_label(title, "node title", MAX_OBSERVATION_LABEL_CHARS)?;
                validate_optional_id(parent_id.as_deref(), "parent id")?;
                validate_optional_label(role.as_deref(), "role")?;
                if *attempt == 0 {
                    return Err("observation node attempt must be positive".into());
                }
                Ok(format!(
                    "{{\"type\":\"node\",\"node_id\":\"{}\",\"node_kind\":\"{node_kind}\",\"title\":\"{}\",\"parent_id\":{},\"role\":{},\"attempt\":{attempt}}}",
                    json::escape(node_id),
                    json::escape(title),
                    optional_json(parent_id.as_deref()),
                    optional_json(role.as_deref()),
                ))
            }
            Self::Edge {
                from,
                to,
                edge_kind,
            } => {
                validate_id(from, "edge source")?;
                validate_id(to, "edge target")?;
                validate_enum(edge_kind, EDGE_KINDS, "edge kind")?;
                Ok(format!(
                    "{{\"type\":\"edge\",\"from\":\"{}\",\"to\":\"{}\",\"edge_kind\":\"{edge_kind}\"}}",
                    json::escape(from),
                    json::escape(to),
                ))
            }
            Self::Status {
                node_id,
                status,
                reason,
            } => {
                validate_id(node_id, "status node")?;
                validate_enum(status, STATUSES, "status")?;
                validate_reason(reason)?;
                Ok(format!(
                    "{{\"type\":\"status\",\"node_id\":\"{}\",\"status\":\"{status}\",\"reason\":\"{}\"}}",
                    json::escape(node_id), json::escape(reason),
                ))
            }
            Self::Span {
                span_id,
                node_id,
                phase,
                monotonic_ns,
            } => {
                validate_id(span_id, "span id")?;
                validate_id(node_id, "span node")?;
                validate_enum(phase, &["start", "end"], "span phase")?;
                if *monotonic_ns > MAX_EXACT_JSON_INTEGER {
                    return Err(
                        "observation monotonic time is outside the exact JSON integer range".into(),
                    );
                }
                Ok(format!(
                    "{{\"type\":\"span\",\"span_id\":\"{}\",\"node_id\":\"{}\",\"phase\":\"{phase}\",\"monotonic_ns\":{monotonic_ns}}}",
                    json::escape(span_id), json::escape(node_id),
                ))
            }
            Self::Decision { node_id, outcome } => {
                validate_id(node_id, "decision node")?;
                if !valid_decision_outcome(outcome) {
                    return Err("observation decision outcome is unsupported".into());
                }
                Ok(format!(
                    "{{\"type\":\"decision\",\"node_id\":\"{}\",\"outcome\":\"{}\"}}",
                    json::escape(node_id),
                    json::escape(outcome),
                ))
            }
            Self::Gate { node_id, outcome } => {
                validate_id(node_id, "gate node")?;
                validate_enum(outcome, GATE_OUTCOMES, "gate outcome")?;
                Ok(format!(
                    "{{\"type\":\"gate\",\"node_id\":\"{}\",\"outcome\":\"{outcome}\"}}",
                    json::escape(node_id),
                ))
            }
            Self::Budget {
                node_id,
                resource,
                used,
                limit,
            } => {
                validate_id(node_id, "budget node")?;
                validate_enum(resource, BUDGET_RESOURCES, "budget resource")?;
                if *used > MAX_EXACT_JSON_INTEGER || *limit > MAX_EXACT_JSON_INTEGER {
                    return Err("observation budget is outside the exact JSON integer range".into());
                }
                Ok(format!(
                    "{{\"type\":\"budget\",\"node_id\":\"{}\",\"resource\":\"{resource}\",\"used\":{used},\"limit\":{limit}}}",
                    json::escape(node_id),
                ))
            }
            Self::Artifact { node_id, digest } => {
                validate_id(node_id, "artifact node")?;
                if !valid_digest(digest) {
                    return Err("artifact digest must be lowercase SHA-256".into());
                }
                Ok(format!(
                    "{{\"type\":\"artifact\",\"node_id\":\"{}\",\"digest\":\"{digest}\"}}",
                    json::escape(node_id),
                ))
            }
            Self::Input {
                node_id,
                digest,
                complete,
            } => {
                validate_id(node_id, "input node")?;
                if !valid_digest(digest) {
                    return Err("input digest must be lowercase SHA-256".into());
                }
                Ok(format!(
                    "{{\"type\":\"input\",\"node_id\":\"{}\",\"digest\":\"{digest}\",\"complete\":{complete}}}",
                    json::escape(node_id),
                ))
            }
            Self::Gap {
                reason,
                lost_records,
            } => {
                validate_reason(reason)?;
                if *lost_records == 0 || *lost_records > MAX_EXACT_JSON_INTEGER {
                    return Err(
                        "observation gap count must be a positive exact JSON integer".into(),
                    );
                }
                Ok(format!(
                    "{{\"type\":\"gap\",\"reason\":\"{}\",\"lost_records\":{lost_records}}}",
                    json::escape(reason),
                ))
            }
        }
    }
}

const NODE_KINDS: &[&str] = &[
    "circuit", "agent", "task", "function", "tool", "model", "world", "proof", "effect", "retry",
    "fork", "merge", "decision", "gate", "artifact",
];
const EDGE_KINDS: &[&str] = &[
    "dependency",
    "ownership",
    "fork_member",
    "merge_member",
    "merge_target",
];
const STATUSES: &[&str] = &[
    "pending",
    "running",
    "awaiting_signal",
    "suspended",
    "complete",
    "failed",
    "cancelled",
];
const GATE_OUTCOMES: &[&str] = &["passed", "failed", "error"];
const BUDGET_RESOURCES: &[&str] = &["agents", "tokens", "model_calls", "time_ns", "restarts"];

pub(crate) fn stable_id(kind: &str, fields: &[&str]) -> String {
    let mut hash = Sha256::new();
    hash.update(b"sema.observation-id/v1\0");
    hash.update((kind.len() as u64).to_be_bytes());
    hash.update(kind.as_bytes());
    for field in fields {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field.as_bytes());
    }
    let digest = hash.finalize();
    let mut id = String::with_capacity(68);
    id.push_str("obs-");
    push_hex(&mut id, &digest);
    id
}

pub(crate) fn redacted_status(
    node_id: String,
    status: &'static str,
    raw_reason: &str,
) -> (ObservationPayload, ObservationRecord) {
    (
        ObservationPayload::digest(raw_reason.as_bytes()),
        ObservationRecord::Status {
            node_id,
            status,
            reason: "runtime detail retained only as a SHA-256 digest".into(),
        },
    )
}

pub(crate) struct OperationObservation {
    circuit_id: String,
    module: String,
    span: Span,
    node_id: String,
    span_id: String,
}

pub(crate) fn function_node_kind(def: &FnDef) -> &'static str {
    if def.effects.as_ref().is_some_and(|effects| {
        effects.iter().any(|effect| {
            effect.path.first().is_some_and(|root| {
                matches!(root.as_str(), "lean" | "proof" | "solver" | "smt" | "z3")
            })
        })
    }) {
        "proof"
    } else {
        "function"
    }
}

pub(crate) fn namespaced_node_kind(ns: &str, effectful: bool) -> Option<&'static str> {
    match ns {
        "model" | "semantic" => Some("model"),
        "simulation" => Some("world"),
        "lean" | "proof" | "solver" | "smt" | "z3" => Some("proof"),
        _ if effectful => Some("effect"),
        _ => None,
    }
}

pub(crate) fn work_input_digest(args: &[Value], kwargs: &[(String, Value)]) -> (String, bool) {
    let mut digest = Sha256::new();
    digest.update(b"sema.work-input/v1\0");
    digest.update((args.len() as u64).to_be_bytes());
    let mut complete = true;
    for value in args {
        hash_input_value(&mut digest, value, &mut complete);
    }
    let mut ordered = kwargs.iter().collect::<Vec<_>>();
    ordered.sort_unstable_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
    digest.update((ordered.len() as u64).to_be_bytes());
    for (name, value) in ordered {
        hash_bytes(&mut digest, name.as_bytes());
        hash_input_value(&mut digest, value, &mut complete);
    }
    (hex(&digest.finalize()), complete)
}

fn hash_input_value(digest: &mut Sha256, value: &Value, complete: &mut bool) {
    match json::try_to_json(value) {
        Ok(encoded) => {
            digest.update(b"value");
            hash_bytes(digest, encoded.as_bytes());
        }
        Err(_) => {
            *complete = false;
            digest.update(b"redacted-unsupported");
            hash_bytes(digest, value.type_name().as_bytes());
        }
    }
}

fn hash_bytes(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_be_bytes());
    digest.update(bytes);
}

impl Interp {
    pub(crate) fn begin_operation_observation(
        &mut self,
        module: &str,
        span: Span,
        node_kind: &'static str,
        title: &str,
        args: &[Value],
        kwargs: &[(String, Value)],
    ) -> ExecResult<Option<OperationObservation>> {
        if !self.journal.observations_enabled()
            || (self.circuit_stack.is_empty() && self.journal.parent_observation().is_none())
        {
            return Ok(None);
        }
        let (input_digest, complete) = work_input_digest(args, kwargs);
        self.begin_operation_observation_digest(
            module,
            span,
            node_kind,
            title,
            input_digest,
            complete,
        )
    }

    pub(crate) fn begin_model_observation(
        &mut self,
        module: &str,
        span: Span,
        prompt: &str,
        max_tokens: usize,
    ) -> ExecResult<Option<OperationObservation>> {
        if !self.journal.observations_enabled()
            || (self.circuit_stack.is_empty() && self.journal.parent_observation().is_none())
        {
            return Ok(None);
        }
        let mut digest = Sha256::new();
        digest.update(b"sema.model-input/v1\0");
        hash_bytes(&mut digest, prompt.as_bytes());
        digest.update((max_tokens as u64).to_be_bytes());
        self.begin_operation_observation_digest(
            module,
            span,
            "model",
            "model.generate",
            hex(&digest.finalize()),
            true,
        )
    }

    fn begin_operation_observation_digest(
        &mut self,
        module: &str,
        span: Span,
        node_kind: &'static str,
        title: &str,
        input_digest: String,
        complete: bool,
    ) -> ExecResult<Option<OperationObservation>> {
        let (circuit_id, circuit_node, identity_scope, started_ns) =
            if let Some(frame) = self.circuit_stack.last() {
                (
                    frame.run_id.clone(),
                    frame.observation_node_id(),
                    frame.run_id.clone(),
                    frame.observation_elapsed_ns(),
                )
            } else {
                let (parent_circuit_id, parent_node_id) = self
                    .journal
                    .parent_observation()
                    .expect("linked child observation context was checked");
                let run_id = self
                    .journal
                    .run_id()
                    .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?
                    .to_string();
                let elapsed = self.observation_started.elapsed().as_nanos();
                (
                    parent_circuit_id,
                    parent_node_id,
                    run_id,
                    elapsed.min(u128::from(u64::MAX)) as u64,
                )
            };
        self.observation_call_ordinal = self
            .observation_call_ordinal
            .checked_add(1)
            .filter(|ordinal| *ordinal <= MAX_EXACT_JSON_INTEGER)
            .ok_or_else(|| {
                Flow::Error(RtError::new(
                    "ObservationError",
                    "operation observation ordinal exhausted the exact JSON integer range",
                ))
            })?;
        let ordinal = self.observation_call_ordinal.to_string();
        let attempt = self
            .supervise_observations
            .iter()
            .rev()
            .find_map(|entry| entry.as_ref().map(|entry| entry.attempt))
            .unwrap_or(1);
        let attempt_label = attempt.to_string();
        let location = format!("{}:{}", span.start, span.end);
        let node_id = stable_id(
            "operation",
            &[
                &circuit_id,
                module,
                &location,
                node_kind,
                title,
                &identity_scope,
                &attempt_label,
                &ordinal,
            ],
        );
        let span_id = stable_id("span", &[&node_id]);
        let parent = self
            .observation_call_stack
            .last()
            .cloned()
            .unwrap_or(circuit_node);
        let records = vec![
            (
                ObservationPayload::None,
                ObservationRecord::Node {
                    node_id: node_id.clone(),
                    node_kind,
                    title: title.to_string(),
                    parent_id: Some(parent.clone()),
                    role: None,
                    attempt,
                },
            ),
            (
                ObservationPayload::None,
                ObservationRecord::Edge {
                    from: parent,
                    to: node_id.clone(),
                    edge_kind: "dependency",
                },
            ),
            (
                ObservationPayload::Digest(input_digest.clone()),
                ObservationRecord::Input {
                    node_id: node_id.clone(),
                    digest: input_digest,
                    complete,
                },
            ),
            (
                ObservationPayload::None,
                ObservationRecord::Span {
                    span_id: span_id.clone(),
                    node_id: node_id.clone(),
                    phase: "start",
                    monotonic_ns: started_ns,
                },
            ),
            (
                ObservationPayload::None,
                ObservationRecord::Status {
                    node_id: node_id.clone(),
                    status: "running",
                    reason: String::new(),
                },
            ),
        ];
        self.journal
            .record_observation_batch(&circuit_id, Some((module, span)), records)
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))?;
        self.observation_call_stack.push(node_id.clone());
        Ok(Some(OperationObservation {
            circuit_id,
            module: module.to_string(),
            span,
            node_id,
            span_id,
        }))
    }

    pub(crate) fn finish_operation_observation(
        &mut self,
        observation: Option<OperationObservation>,
        failure: Option<&str>,
    ) -> ExecResult<()> {
        let Some(observation) = observation else {
            return Ok(());
        };
        let popped = self.observation_call_stack.pop();
        if popped.as_deref() != Some(observation.node_id.as_str()) {
            self.observation_call_stack.clear();
            return Err(Flow::Error(RtError::new(
                "ObservationError",
                "operation observation stack lost nesting order",
            )));
        }
        let finished_ns = self
            .circuit_stack
            .last()
            .filter(|frame| frame.run_id == observation.circuit_id)
            .map_or_else(
                || {
                    self.observation_started
                        .elapsed()
                        .as_nanos()
                        .min(u128::from(u64::MAX)) as u64
                },
                |frame| frame.observation_elapsed_ns(),
            );
        let (payload, status) = failure.map_or_else(
            || {
                (
                    ObservationPayload::None,
                    ObservationRecord::Status {
                        node_id: observation.node_id.clone(),
                        status: "complete",
                        reason: String::new(),
                    },
                )
            },
            |reason| redacted_status(observation.node_id.clone(), "failed", reason),
        );
        self.journal
            .record_observations(
                &observation.circuit_id,
                Some((observation.module.as_str(), observation.span)),
                [
                    (payload, status),
                    (
                        ObservationPayload::None,
                        ObservationRecord::Span {
                            span_id: observation.span_id,
                            node_id: observation.node_id,
                            phase: "end",
                            monotonic_ns: finished_ns,
                        },
                    ),
                ],
            )
            .map_err(|message| Flow::Error(RtError::new("ObservationError", message)))
    }
}

pub(crate) fn validate_value(value: &Value) -> Result<(), String> {
    exact_fields(
        value,
        &[
            "schema",
            "cursor",
            "run_id",
            "circuit_id",
            "source_id",
            "ast_node_id",
            "payload",
            "record",
        ],
        "observation",
    )?;
    require_string(value, "schema", OBSERVATION_SCHEMA)?;
    require_positive(value, "cursor")?;
    require_label(value, "run_id", MAX_OBSERVATION_LABEL_CHARS)?;
    require_label(value, "circuit_id", MAX_OBSERVATION_LABEL_CHARS)?;
    let source = field(value, "source_id")?;
    let node = field(value, "ast_node_id")?;
    match (source, node) {
        (Value::None, Value::None) => {}
        (Value::Str(source), Value::Str(node))
            if valid_prefixed_digest(&source, "source-")
                && valid_prefixed_digest(&node, "ast-") => {}
        _ => return Err("observation source and AST ids must be a canonical pair".into()),
    }
    let payload = field(value, "payload")?;
    validate_payload(&payload)?;
    let record = field(value, "record")?;
    validate_record(&record)?;
    if matches!(
        string_field(&record, "type")?.as_str(),
        "artifact" | "input"
    ) {
        match (field(&payload, "sha256")?, field(&record, "digest")?) {
            (Value::Str(payload_digest), Value::Str(record_digest))
                if payload_digest == record_digest => {}
            _ => {
                return Err(
                    "digest-bearing observation payload must match the record digest".into(),
                )
            }
        }
    }
    Ok(())
}

fn validate_payload(value: &Value) -> Result<(), String> {
    exact_fields(
        value,
        &["policy", "algorithm", "sha256"],
        "observation payload",
    )?;
    let policy = string_field(value, "policy")?;
    let algorithm = string_field(value, "algorithm")?;
    let digest = field(value, "sha256")?;
    match (policy.as_str(), algorithm.as_str(), digest) {
        ("none" | "redacted", "none", Value::None) => Ok(()),
        ("sha256_digest", "sha256", Value::Str(value)) if valid_digest(&value) => Ok(()),
        _ => Err("observation payload policy is inconsistent".into()),
    }
}

fn validate_record(value: &Value) -> Result<(), String> {
    let kind = string_field(value, "type")?;
    let fields = match kind.as_str() {
        "node" => &[
            "type",
            "node_id",
            "node_kind",
            "title",
            "parent_id",
            "role",
            "attempt",
        ][..],
        "edge" => &["type", "from", "to", "edge_kind"],
        "status" => &["type", "node_id", "status", "reason"],
        "span" => &["type", "span_id", "node_id", "phase", "monotonic_ns"],
        "decision" | "gate" => &["type", "node_id", "outcome"],
        "budget" => &["type", "node_id", "resource", "used", "limit"],
        "input" => &["type", "node_id", "digest", "complete"],
        "artifact" => &["type", "node_id", "digest"],
        "gap" => &["type", "reason", "lost_records"],
        _ => return Err("observation record has an unsupported type".into()),
    };
    exact_fields(value, fields, "observation record")?;
    match kind.as_str() {
        "node" => {
            require_id(value, "node_id")?;
            require_enum(value, "node_kind", NODE_KINDS)?;
            require_label(value, "title", MAX_OBSERVATION_LABEL_CHARS)?;
            require_optional_id(value, "parent_id")?;
            require_optional_label(value, "role")?;
            require_positive(value, "attempt")?;
        }
        "edge" => {
            require_id(value, "from")?;
            require_id(value, "to")?;
            require_enum(value, "edge_kind", EDGE_KINDS)?;
        }
        "status" => {
            require_id(value, "node_id")?;
            require_enum(value, "status", STATUSES)?;
            require_label_or_empty(value, "reason", MAX_OBSERVATION_REASON_CHARS)?;
        }
        "span" => {
            require_id(value, "span_id")?;
            require_id(value, "node_id")?;
            require_enum(value, "phase", &["start", "end"])?;
            require_nonnegative(value, "monotonic_ns")?;
        }
        "decision" => {
            require_id(value, "node_id")?;
            if !valid_decision_outcome(&string_field(value, "outcome")?) {
                return Err("observation decision outcome is unsupported".into());
            }
        }
        "gate" => {
            require_id(value, "node_id")?;
            require_enum(value, "outcome", GATE_OUTCOMES)?;
        }
        "budget" => {
            require_id(value, "node_id")?;
            require_enum(value, "resource", BUDGET_RESOURCES)?;
            require_nonnegative(value, "used")?;
            require_nonnegative(value, "limit")?;
        }
        "input" => {
            require_id(value, "node_id")?;
            if !valid_digest(&string_field(value, "digest")?) {
                return Err("observation input digest is invalid".into());
            }
            if !matches!(field(value, "complete")?, Value::Bool(_)) {
                return Err("observation input completeness must be boolean".into());
            }
        }
        "artifact" => {
            require_id(value, "node_id")?;
            if !valid_digest(&string_field(value, "digest")?) {
                return Err("observation artifact digest is invalid".into());
            }
        }
        "gap" => {
            require_label(value, "reason", MAX_OBSERVATION_REASON_CHARS)?;
            require_positive(value, "lost_records")?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn field(value: &Value, name: &str) -> Result<Value, String> {
    let Value::Dict(fields) = value else {
        return Err("observation value must be an object".into());
    };
    fields
        .borrow()
        .get(name)
        .cloned()
        .ok_or_else(|| format!("observation is missing field {name:?}"))
}

fn exact_fields(value: &Value, expected: &[&str], label: &str) -> Result<(), String> {
    let Value::Dict(fields) = value else {
        return Err(format!("{label} must be an object"));
    };
    let fields = fields.borrow();
    if fields.len() != expected.len() || expected.iter().any(|name| !fields.contains_key(name)) {
        return Err(format!("{label} has missing or unexpected fields"));
    }
    Ok(())
}

fn string_field(value: &Value, name: &str) -> Result<String, String> {
    match field(value, name)? {
        Value::Str(value) => Ok((*value).clone()),
        _ => Err(format!("observation field {name:?} must be a string")),
    }
}

fn require_string(value: &Value, name: &str, expected: &str) -> Result<(), String> {
    if string_field(value, name)? == expected {
        Ok(())
    } else {
        Err(format!("observation field {name:?} is unsupported"))
    }
}

fn require_label(value: &Value, name: &str, max: usize) -> Result<(), String> {
    validate_label(&string_field(value, name)?, name, max)
}

fn require_label_or_empty(value: &Value, name: &str, max: usize) -> Result<(), String> {
    let label = string_field(value, name)?;
    if label.is_empty() {
        Ok(())
    } else {
        validate_label(&label, name, max)
    }
}

fn require_optional_label(value: &Value, name: &str) -> Result<(), String> {
    match field(value, name)? {
        Value::None => Ok(()),
        Value::Str(value) => validate_label(&value, name, MAX_OBSERVATION_LABEL_CHARS),
        _ => Err(format!(
            "observation field {name:?} must be a string or null"
        )),
    }
}

fn require_id(value: &Value, name: &str) -> Result<(), String> {
    validate_id(&string_field(value, name)?, name)
}

fn require_optional_id(value: &Value, name: &str) -> Result<(), String> {
    match field(value, name)? {
        Value::None => Ok(()),
        Value::Str(value) => validate_id(&value, name),
        _ => Err(format!("observation field {name:?} must be an id or null")),
    }
}

fn require_enum(value: &Value, name: &str, allowed: &[&str]) -> Result<(), String> {
    validate_enum(&string_field(value, name)?, allowed, name)
}

fn require_positive(value: &Value, name: &str) -> Result<(), String> {
    match field(value, name)? {
        Value::Int(value) if value > 0 && value <= MAX_EXACT_JSON_INTEGER as i64 => Ok(()),
        _ => Err(format!(
            "observation field {name:?} must be a positive exact JSON integer"
        )),
    }
}

fn require_nonnegative(value: &Value, name: &str) -> Result<(), String> {
    match field(value, name)? {
        Value::Int(value) if (0..=MAX_EXACT_JSON_INTEGER as i64).contains(&value) => Ok(()),
        _ => Err(format!(
            "observation field {name:?} must be an exact non-negative JSON integer"
        )),
    }
}

fn validate_id(value: &str, label: &str) -> Result<(), String> {
    if value.starts_with("obs-") && valid_prefixed_digest(value, "obs-") {
        Ok(())
    } else {
        Err(format!("observation {label} must be a stable obs- id"))
    }
}

fn validate_optional_id(value: Option<&str>, label: &str) -> Result<(), String> {
    value.map_or(Ok(()), |value| validate_id(value, label))
}

fn validate_optional_label(value: Option<&str>, label: &str) -> Result<(), String> {
    value.map_or(Ok(()), |value| {
        validate_label(value, label, MAX_OBSERVATION_LABEL_CHARS)
    })
}

fn validate_reason(value: &str) -> Result<(), String> {
    if value.is_empty() {
        Ok(())
    } else {
        validate_label(value, "reason", MAX_OBSERVATION_REASON_CHARS)
    }
}

fn validate_label(value: &str, label: &str, max: usize) -> Result<(), String> {
    if value.is_empty() || value.chars().count() > max || value.chars().any(char::is_control) {
        Err(format!("observation {label} is invalid"))
    } else {
        Ok(())
    }
}

fn validate_enum(value: &str, allowed: &[&str], label: &str) -> Result<(), String> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!("observation {label} is unsupported"))
    }
}

fn optional_json(value: Option<&str>) -> String {
    value.map_or_else(
        || "null".into(),
        |value| format!("\"{}\"", json::escape(value)),
    )
}

fn valid_prefixed_digest(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(valid_digest)
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Decision outcomes are a closed grammar so no producer can smuggle free
/// text: fixed `if`/`match` dispositions, `{if,match}.arm:N` with a positive
/// canonical ordinal, and `{while,for}.{exit,break,return,error}:N` where `N`
/// is the canonical count of loop iterations the guard admitted before the
/// terminal disposition (zero is a real outcome: the guard never admitted).
fn valid_decision_outcome(value: &str) -> bool {
    if matches!(
        value,
        "if.else" | "if.none" | "if.error" | "match.none" | "match.error"
    ) {
        return true;
    }
    if let Some((kind, index)) = value.split_once(".arm:") {
        return matches!(kind, "if" | "match")
            && index
                .parse::<u64>()
                .is_ok_and(|parsed| parsed > 0 && parsed.to_string() == index);
    }
    let Some((prefix, count)) = value.rsplit_once(':') else {
        return false;
    };
    let Some((kind, disposition)) = prefix.split_once('.') else {
        return false;
    };
    matches!(kind, "while" | "for")
        && matches!(disposition, "exit" | "break" | "return" | "error")
        && count
            .parse::<u64>()
            .is_ok_and(|parsed| parsed.to_string() == count)
}

fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    push_hex(&mut output, bytes);
    output
}

fn push_hex(output: &mut String, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 15) as usize] as char);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_schema_and_redaction_policy_fail_closed() {
        let node = stable_id("node", &["run", "agent"]);
        let value = ObservationV1 {
            cursor: 3,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::digest(b"secret input"),
            record: ObservationRecord::Decision {
                node_id: node,
                outcome: "if.arm:1".into(),
            },
        };
        let encoded = value.to_json().unwrap();
        assert!(!encoded.contains("secret input"));
        let parsed = crate::json::parse(&encoded).unwrap();
        validate_value(&parsed).unwrap();
        let forged = encoded.replace("sha256_digest", "raw");
        assert!(validate_value(&crate::json::parse(&forged).unwrap()).is_err());
        let extra = encoded.replacen("{\"schema\"", "{\"extra\":true,\"schema\"", 1);
        assert!(validate_value(&crate::json::parse(&extra).unwrap()).is_err());

        let sentinel = "model-secret-sentinel";
        let (payload, record) =
            redacted_status(stable_id("node", &["failure"]), "failed", sentinel);
        let encoded = ObservationV1 {
            cursor: 4,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload,
            record,
        }
        .to_json()
        .unwrap();
        assert!(!encoded.contains(sentinel));
        assert!(encoded.contains("\"policy\":\"sha256_digest\""));
        assert!(encoded.contains(&hex(&Sha256::digest(sentinel.as_bytes()))));
        assert!(ObservationV1 {
            cursor: 5,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::Digest("not-a-digest".into()),
            record: ObservationRecord::Gap {
                reason: "invalid payload fixture".into(),
                lost_records: 1,
            },
        }
        .to_json()
        .is_err());
        assert!(ObservationV1 {
            cursor: 6,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::None,
            record: ObservationRecord::Decision {
                node_id: stable_id("decision", &["invalid"]),
                outcome: "if.arm:01".into(),
            },
        }
        .to_json()
        .is_err());
    }

    #[test]
    fn numeric_fields_stay_exact_for_browser_consumers() {
        let node = stable_id("node", &["numeric-boundary"]);
        let invalid = [
            ObservationV1 {
                cursor: MAX_EXACT_JSON_INTEGER + 1,
                run_id: "run-test",
                circuit_id: "circuit-test",
                source_link: None,
                payload: ObservationPayload::None,
                record: ObservationRecord::Gap {
                    reason: "cursor".into(),
                    lost_records: 1,
                },
            },
            ObservationV1 {
                cursor: 1,
                run_id: "run-test",
                circuit_id: "circuit-test",
                source_link: None,
                payload: ObservationPayload::None,
                record: ObservationRecord::Span {
                    span_id: stable_id("span", &["numeric-boundary"]),
                    node_id: node.clone(),
                    phase: "start",
                    monotonic_ns: MAX_EXACT_JSON_INTEGER + 1,
                },
            },
            ObservationV1 {
                cursor: 1,
                run_id: "run-test",
                circuit_id: "circuit-test",
                source_link: None,
                payload: ObservationPayload::None,
                record: ObservationRecord::Budget {
                    node_id: node,
                    resource: "tokens",
                    used: MAX_EXACT_JSON_INTEGER + 1,
                    limit: MAX_EXACT_JSON_INTEGER,
                },
            },
        ];
        assert!(invalid.iter().all(|value| value.to_json().is_err()));

        let gap = ObservationV1 {
            cursor: 1,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::None,
            record: ObservationRecord::Gap {
                reason: "event_too_large".into(),
                lost_records: 0,
            },
        };
        assert!(gap.to_json().is_err());

        let valid = ObservationV1 {
            cursor: 1,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::None,
            record: ObservationRecord::Gap {
                reason: "event_too_large".into(),
                lost_records: 1,
            },
        }
        .to_json()
        .unwrap();
        for forged in [
            valid.replace(
                "\"cursor\":1",
                &format!("\"cursor\":{}", MAX_EXACT_JSON_INTEGER + 1),
            ),
            valid.replace("\"lost_records\":1", "\"lost_records\":0"),
        ] {
            assert!(validate_value(&crate::json::parse(&forged).unwrap()).is_err());
        }
    }

    #[test]
    fn artifact_payload_must_carry_the_record_digest() {
        let node = stable_id("node", &["artifact"]);
        let digest = sha256_hex(b"artifact bytes");
        let coupled = ObservationV1 {
            cursor: 7,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::Digest(digest.clone()),
            record: ObservationRecord::Artifact {
                node_id: node.clone(),
                digest: digest.clone(),
            },
        }
        .to_json()
        .unwrap();
        validate_value(&crate::json::parse(&coupled).unwrap()).unwrap();
        let other = sha256_hex(b"different bytes");
        let forged = coupled.replace(
            &format!("\"sha256\":\"{digest}\""),
            &format!("\"sha256\":\"{other}\""),
        );
        assert!(validate_value(&crate::json::parse(&forged).unwrap()).is_err());
        assert!(ObservationV1 {
            cursor: 8,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::None,
            record: ObservationRecord::Artifact {
                node_id: node,
                digest
            },
        }
        .to_json()
        .is_err());
    }

    #[test]
    fn all_record_variants_serialize_under_one_schema() {
        let node = stable_id("node", &["a"]);
        let other = stable_id("node", &["b"]);
        let span = stable_id("span", &["a"]);
        let records = vec![
            ObservationRecord::Node {
                node_id: node.clone(),
                node_kind: "agent",
                title: "agent a".into(),
                parent_id: None,
                role: Some("worker".into()),
                attempt: 1,
            },
            ObservationRecord::Edge {
                from: node.clone(),
                to: other.clone(),
                edge_kind: "dependency",
            },
            ObservationRecord::Status {
                node_id: node.clone(),
                status: "running",
                reason: String::new(),
            },
            ObservationRecord::Span {
                span_id: span,
                node_id: node.clone(),
                phase: "start",
                monotonic_ns: 1,
            },
            ObservationRecord::Decision {
                node_id: node.clone(),
                outcome: "match.arm:1".into(),
            },
            ObservationRecord::Gate {
                node_id: node.clone(),
                outcome: "passed".into(),
            },
            ObservationRecord::Budget {
                node_id: node.clone(),
                resource: "agents",
                used: 1,
                limit: 2,
            },
            ObservationRecord::Artifact {
                node_id: node,
                digest: "a".repeat(64),
            },
            ObservationRecord::Gap {
                reason: "bounded loss".into(),
                lost_records: 2,
            },
        ];
        for (index, record) in records.into_iter().enumerate() {
            let payload = match &record {
                ObservationRecord::Artifact { digest, .. } => {
                    ObservationPayload::Digest(digest.clone())
                }
                _ => ObservationPayload::None,
            };
            let encoded = ObservationV1 {
                cursor: index as u64 + 1,
                run_id: "run",
                circuit_id: "circuit",
                source_link: None,
                payload,
                record,
            }
            .to_json()
            .unwrap();
            validate_value(&crate::json::parse(&encoded).unwrap()).unwrap();
        }
    }

    #[test]
    fn loop_decision_outcomes_use_a_closed_canonical_grammar() {
        let node = stable_id("decision", &["loop"]);
        for outcome in [
            "while.exit:0",
            "while.break:3",
            "while.return:1",
            "while.error:2",
            "for.exit:12",
            "for.break:0",
            "for.return:7",
            "for.error:0",
        ] {
            let encoded = ObservationV1 {
                cursor: 1,
                run_id: "run-test",
                circuit_id: "circuit-test",
                source_link: None,
                payload: ObservationPayload::None,
                record: ObservationRecord::Decision {
                    node_id: node.clone(),
                    outcome: outcome.into(),
                },
            }
            .to_json()
            .unwrap_or_else(|error| panic!("{outcome} must serialize: {error}"));
            validate_value(&crate::json::parse(&encoded).unwrap()).unwrap();
        }
        for outcome in [
            "while.exit",    // missing count
            "while.exit:01", // non-canonical count
            "while.exit:+1", // sign is not canonical
            "while.spin:1",  // unknown disposition
            "loop.exit:1",   // unknown loop kind
            "for.arm:1",     // arm grammar is if/match-only
            "while.error",   // loop errors carry the admitted count
            "for.exit:1:2",  // one count only
        ] {
            assert!(
                ObservationV1 {
                    cursor: 1,
                    run_id: "run-test",
                    circuit_id: "circuit-test",
                    source_link: None,
                    payload: ObservationPayload::None,
                    record: ObservationRecord::Decision {
                        node_id: node.clone(),
                        outcome: outcome.into(),
                    },
                }
                .to_json()
                .is_err(),
                "{outcome} must be rejected"
            );
        }
    }

    #[test]
    fn restart_budget_resource_is_exact() {
        let node = stable_id("task", &["supervise"]);
        let encoded = ObservationV1 {
            cursor: 2,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::None,
            record: ObservationRecord::Budget {
                node_id: node,
                resource: "restarts",
                used: 2,
                limit: 3,
            },
        }
        .to_json()
        .unwrap();
        assert!(encoded.contains("\"resource\":\"restarts\""));
        validate_value(&crate::json::parse(&encoded).unwrap()).unwrap();
        let forged = encoded.replace("\"restarts\"", "\"reboots\"");
        assert!(validate_value(&crate::json::parse(&forged).unwrap()).is_err());
    }

    #[test]
    fn dependency_edge_record_serializes_exactly() {
        let from = stable_id("node", &["from"]);
        let to = stable_id("node", &["to"]);
        let encoded = ObservationV1 {
            cursor: 7,
            run_id: "run-test",
            circuit_id: "circuit-test",
            source_link: None,
            payload: ObservationPayload::None,
            record: ObservationRecord::Edge {
                from: from.clone(),
                to: to.clone(),
                edge_kind: "dependency",
            },
        }
        .to_json()
        .unwrap();
        assert_eq!(
            encoded,
            format!(
                "{{\"schema\":\"sema.observation/v1\",\"cursor\":7,\"run_id\":\"run-test\",\"circuit_id\":\"circuit-test\",\"source_id\":null,\"ast_node_id\":null,\"payload\":{{\"policy\":\"none\",\"algorithm\":\"none\",\"sha256\":null}},\"record\":{{\"type\":\"edge\",\"from\":\"{from}\",\"to\":\"{to}\",\"edge_kind\":\"dependency\"}}}}"
            )
        );
        validate_value(&crate::json::parse(&encoded).unwrap()).unwrap();
    }
}
