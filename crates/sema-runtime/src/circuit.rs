//! Durable local circuit aggregate: bounded work accounting, content-keyed
//! agent leaves, atomic state, segmented event journals, and conservative
//! crash recovery. Scheduling remains owned by one interpreter; executor
//! adapters may perform model work elsewhere without owning run state.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use sema_core::ast::{ExprKind, FnDef, Lit, StmtKind, Type, TypeKind};
use sema_core::span::Span;

use crate::circuit_store::{atomic_write, new_run_id, safe_id};

#[cfg(test)]
thread_local! {
    pub(crate) static FAIL_NEXT_ARTIFACT_STORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
use crate::journal::{create_new_private_directory, secure_directory};
use crate::json;
use crate::util;
use crate::value::{TaskState, TaskVal, Value};
use crate::worktree::{WorkStatus, WorkTree};

thread_local! {
    static RESUME_RUN_ID: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[derive(Clone)]
struct ForkRequest {
    source_run_id: String,
    source_circuit: String,
    checkpoint: String,
    applied: bool,
}

thread_local! {
    static FORK_REQUEST: std::cell::RefCell<Option<ForkRequest>> = const { std::cell::RefCell::new(None) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CircuitCheckpoint {
    pub key: String,
    pub ordinal: u64,
    pub artifact_sha256: String,
    pub value_bytes: u64,
}

pub const STATUSES: &[&str] = &[
    "pending",
    "running",
    "awaiting_signal",
    "suspended",
    "complete",
    "failed",
    "cancelled",
];

pub(crate) struct CircuitFrame {
    pub run_id: String,
    pub symbol: String,
    dir: PathBuf,
    parent_run_id: Option<String>,
    fork_checkpoint: Option<String>,
    agent_limit: u64,
    spawn_depth_limit: u64,
    agents_used: u64,
    ordinal: u64,
    status: &'static str,
    stall_reason: String,
    stall_reason_sha256: String,
    tree: WorkTree,
    frontier: std::collections::BTreeMap<String, Vec<String>>,
    tasks: Vec<Rc<TaskVal>>,
    signals_consumed_this_execution: std::collections::BTreeSet<String>,
    observation_started: Option<Instant>,
    observation_decision_ordinal: u64,
    observation_gate_ordinal: u64,
    observation_supervise_ordinal: u64,
    observation_fanout_ordinal: u32,
    observation_work_nodes: std::collections::BTreeMap<String, String>,
}

pub(crate) enum LeafStart {
    Memo {
        key: String,
        value: Value,
        artifact_sha256: String,
    },
    Execute(String),
}

pub(crate) fn leaf_error_kind(message: &str) -> &'static str {
    if message.starts_with("NeedsReconciliation:") {
        "NeedsReconciliation"
    } else {
        "CircuitError"
    }
}

pub(crate) enum SignalPoll {
    Pending,
    Ready {
        value_json: String,
        value_sha256: String,
    },
}

pub(crate) struct CircuitAttemptSnapshot {
    agents_used: u64,
    ordinal: u64,
    status: &'static str,
    stall_reason: String,
    stall_reason_sha256: String,
    tree: WorkTree,
    frontier: std::collections::BTreeMap<String, Vec<String>>,
    tasks_len: usize,
    signals_consumed_this_execution: std::collections::BTreeSet<String>,
    memos: std::collections::BTreeSet<String>,
    signals: std::collections::BTreeSet<String>,
}

impl CircuitFrame {
    pub fn start(root: &Path, def: &FnDef, observations_enabled: bool) -> Result<Self, String> {
        let requested = RESUME_RUN_ID.with(|slot| slot.borrow().clone());
        let resuming = requested.is_some();
        let run_id = match requested {
            Some(id) if safe_id(&id) => id,
            Some(_) => return Err("invalid circuit run id".to_string()),
            None => new_run_id(&def.name),
        };
        let runs_dir = root.join(".sema/runs");
        let dir = runs_dir.join(&run_id);
        if resuming {
            let state = fs::read_to_string(dir.join("state.json"))
                .map_err(|_| format!("circuit run `{run_id}` does not exist"))?;
            if state.contains("\"status\":\"cancelled\"") {
                return Err(format!("circuit run `{run_id}` is cancelled"));
            }
            if state.contains("\"status\":\"failed\"") {
                return Err(format!("circuit run `{run_id}` failed and cannot resume"));
            }
            let symbol = format!("\"circuit\":\"{}\"", json::escape(&def.name));
            if !state.contains(&symbol) {
                return Err(format!(
                    "circuit run `{run_id}` belongs to a different circuit"
                ));
            }
        }
        private_directory(&runs_dir)?;
        private_directory(&dir)?;
        private_directory(&dir.join("journal"))?;
        private_directory(&dir.join("memos"))?;
        private_directory(&dir.join("artifacts"))?;
        private_directory(&dir.join("signals"))?;
        let fork = if resuming {
            None
        } else {
            FORK_REQUEST.with(|slot| {
                slot.borrow()
                    .as_ref()
                    .filter(|request| !request.applied && request.source_circuit == def.name)
                    .cloned()
            })
        };
        if let Some(request) = &fork {
            seed_fork_checkpoint(root, &request.source_run_id, &request.checkpoint, &dir)?;
            FORK_REQUEST.with(|slot| {
                if let Some(active) = slot.borrow_mut().as_mut() {
                    active.applied = true;
                }
            });
        }
        let frame = CircuitFrame {
            run_id,
            parent_run_id: fork.as_ref().map(|request| request.source_run_id.clone()),
            fork_checkpoint: fork.as_ref().map(|request| request.checkpoint.clone()),
            symbol: def.name.clone(),
            dir,
            agent_limit: budget(def, "agents").unwrap_or(1),
            spawn_depth_limit: budget(def, "spawn_depth").unwrap_or(0),
            agents_used: 0,
            ordinal: 0,
            status: "running",
            stall_reason: String::new(),
            stall_reason_sha256: String::new(),
            tree: WorkTree::default(),
            frontier: std::collections::BTreeMap::new(),
            tasks: Vec::new(),
            signals_consumed_this_execution: std::collections::BTreeSet::new(),
            observation_started: observations_enabled.then(Instant::now),
            observation_decision_ordinal: 0,
            observation_gate_ordinal: 0,
            observation_supervise_ordinal: 0,
            observation_fanout_ordinal: 0,
            observation_work_nodes: std::collections::BTreeMap::new(),
        };
        frame.persist()?;
        frame.event("circuit.started", &[])?;
        if let Some(request) = &fork {
            frame.event(
                "circuit.forked",
                &[
                    ("parent_run_id", request.source_run_id.clone()),
                    ("checkpoint", request.checkpoint.clone()),
                ],
            )?;
        }
        Ok(frame)
    }

    pub(crate) fn snapshot_attempt(&self) -> Result<CircuitAttemptSnapshot, String> {
        if self
            .tasks
            .iter()
            .any(|task| matches!(*task.state.borrow(), TaskState::Running))
        {
            return Err(
                "retry rollback cannot snapshot a circuit with running task work".to_string(),
            );
        }
        Ok(CircuitAttemptSnapshot {
            agents_used: self.agents_used,
            ordinal: self.ordinal,
            status: self.status,
            stall_reason: self.stall_reason.clone(),
            stall_reason_sha256: self.stall_reason_sha256.clone(),
            tree: self.tree.clone(),
            frontier: self.frontier.clone(),
            tasks_len: self.tasks.len(),
            signals_consumed_this_execution: self.signals_consumed_this_execution.clone(),
            memos: retry_directory_entries(&self.dir.join("memos"))?,
            signals: retry_directory_entries(&self.dir.join("signals"))?,
        })
    }

    pub(crate) fn rollback_attempt(
        &mut self,
        snapshot: &CircuitAttemptSnapshot,
    ) -> Result<(), String> {
        for task in self.tasks.iter().skip(snapshot.tasks_len) {
            *task.state.borrow_mut() = TaskState::Cancelled;
        }
        self.tasks.truncate(snapshot.tasks_len);
        remove_retry_entries(&self.dir.join("memos"), &snapshot.memos, |_| true)?;
        remove_retry_entries(&self.dir.join("signals"), &snapshot.signals, |name| {
            name.ends_with(".request.json") || name.ends_with(".consumed.json")
        })?;
        self.agents_used = snapshot.agents_used;
        self.ordinal = snapshot.ordinal;
        self.status = snapshot.status;
        self.stall_reason.clone_from(&snapshot.stall_reason);
        self.stall_reason_sha256
            .clone_from(&snapshot.stall_reason_sha256);
        self.tree = snapshot.tree.clone();
        self.frontier.clone_from(&snapshot.frontier);
        self.signals_consumed_this_execution
            .clone_from(&snapshot.signals_consumed_this_execution);
        self.persist()
    }

    pub fn check_spawn(&mut self, depth: u64) -> Result<(), String> {
        if depth > self.spawn_depth_limit {
            self.status = "failed";
            self.stall_reason = format!(
                "spawn depth {depth} exceeds limit {}",
                self.spawn_depth_limit
            );
            self.persist()?;
            return Err(self.stall_reason.clone());
        }
        self.event("task.spawned", &[("depth", depth.to_string())])
    }

    pub fn register_task(&mut self, task: Rc<TaskVal>, parent: String) -> Result<(), String> {
        let id = format!("task-{}", task.id);
        if !self.tree.graft(id.clone(), parent.clone(), Vec::new()) {
            return Err(format!("duplicate owned task {}", task.id));
        }
        self.tasks.push(task);
        self.event("task.owned", &[("id", id), ("parent", parent)])?;
        self.persist()
    }

    pub fn task_terminal(&mut self, task: &TaskVal) -> Result<(), String> {
        let status = match &*task.state.borrow() {
            TaskState::Complete(_) => WorkStatus::Complete,
            TaskState::Failed(_) => WorkStatus::Failed,
            TaskState::Cancelled => WorkStatus::Cancelled,
            TaskState::Pending { .. } => WorkStatus::Pending,
            TaskState::Running => WorkStatus::Running,
        };
        self.tree
            .set_status(&format!("task-{}", task.id), status, "");
        self.persist()
    }

    pub fn begin_leaf(
        &mut self,
        callsite: Span,
        agent: &FnDef,
        args: &[Value],
        semantic_source: &str,
        mutating: bool,
        parent: &str,
        dependencies: Option<Vec<String>>,
    ) -> Result<LeafStart, String> {
        self.agents_used += 1;
        if self.agents_used > self.agent_limit {
            self.status = "failed";
            self.stall_reason = format!(
                "agent count {} exceeds limit {}",
                self.agents_used, self.agent_limit
            );
            self.persist()?;
            return Err(self.stall_reason.clone());
        }
        self.ordinal += 1;
        let inputs = args.iter().map(Value::repr).collect::<Vec<_>>().join("|");
        let identity = format!(
            "{}|{}:{}|{}|{}|{}|{}",
            self.symbol,
            callsite.start,
            callsite.end,
            util::fnv1a(semantic_source.as_bytes()),
            util::fnv1a(inputs.as_bytes()),
            parent,
            self.ordinal,
        );
        let key = format!("{:016x}", util::fnv1a(identity.as_bytes()));
        let memo = self.dir.join("memos").join(format!("{key}.json"));
        let dependencies = dependencies.unwrap_or_else(|| self.frontier(parent));
        if !self
            .tree
            .graft(key.clone(), parent.to_string(), dependencies)
        {
            self.status = "suspended";
            self.stall_reason = format!("non-progressing decomposition repeated work key {key}");
            self.persist()?;
            return Err(self.stall_reason.clone());
        }
        if memo.exists() {
            let bytes = fs::read(&memo).map_err(|error| error.to_string())?;
            let artifact_sha256 = crate::observation::sha256_hex(&bytes);
            let text = std::str::from_utf8(&bytes)
                .map_err(|error| format!("invalid UTF-8 leaf memo {key}: {error}"))?;
            let artifact_dir = self.dir.join("artifacts");
            let artifact_path = artifact_dir.join(format!("{artifact_sha256}.json"));
            let artifact = match fs::read(&artifact_path) {
                Ok(artifact) => artifact,
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    let legacy_digest = format!("{:016x}", util::fnv1a(&bytes));
                    let legacy_path = artifact_dir.join(format!("{legacy_digest}.json"));
                    let legacy = fs::read(&legacy_path).map_err(|legacy_error| {
                        format!(
                            "leaf artifact migration failed: SHA-256 artifact {artifact_sha256} and legacy FNV-64 artifact {legacy_digest} are unavailable: {legacy_error}"
                        )
                    })?;
                    if legacy != bytes {
                        return Err(format!(
                            "leaf artifact migration failed: legacy FNV-64 artifact {legacy_digest} differs from memo {key}"
                        ));
                    }
                    atomic_write(&artifact_path, text).map_err(|migration_error| {
                        format!(
                            "leaf artifact migration failed while materializing SHA-256 artifact {artifact_sha256}: {migration_error}"
                        )
                    })?;
                    fs::remove_file(&legacy_path).map_err(|migration_error| {
                        format!(
                            "leaf artifact migration failed while retiring legacy FNV-64 artifact {legacy_digest}: {migration_error}"
                        )
                    })?;
                    legacy
                }
                Err(error) => {
                    return Err(format!(
                        "cannot read leaf artifact {artifact_sha256}: {error}"
                    ))
                }
            };
            if artifact != bytes {
                return Err(format!(
                    "leaf artifact {artifact_sha256} differs from memo {key}"
                ));
            }
            let value = json::parse(text).map_err(|e| format!("invalid leaf memo {key}: {e}"))?;
            self.event("work.memo_hit", &[("key", key.clone())])?;
            self.tree.set_status(&key, WorkStatus::Complete, "memoized");
            self.frontier.insert(parent.to_string(), vec![key.clone()]);
            return Ok(LeafStart::Memo {
                key,
                value,
                artifact_sha256,
            });
        }
        let started = self.dir.join("memos").join(format!("{key}.started"));
        if started.exists() && mutating {
            self.status = "suspended";
            self.stall_reason =
                format!("NeedsReconciliation: mutating leaf {key} started without completion");
            self.persist()?;
            self.event("work.reconciliation_required", &[("key", key.clone())])?;
            return Err(self.stall_reason.clone());
        }
        atomic_write(&started, &identity)?;
        self.tree.set_status(&key, WorkStatus::Running, "");
        self.event(
            "work.started",
            &[
                ("key", key.clone()),
                ("agent", agent.name.clone()),
                ("parent", parent.to_string()),
            ],
        )?;
        self.persist()?;
        Ok(LeafStart::Execute(key))
    }

    pub fn preflight_agents(&self, count: usize) -> Result<(), String> {
        let count = u64::try_from(count).map_err(|_| "agent count exceeds u64".to_string())?;
        let requested = self
            .agents_used
            .checked_add(count)
            .ok_or_else(|| "agent count overflowed".to_string())?;
        if requested > self.agent_limit {
            return Err(format!(
                "agent count {requested} exceeds limit {}",
                self.agent_limit
            ));
        }
        Ok(())
    }

    pub fn complete_leaf(&mut self, key: &str, value: &Value) -> Result<String, String> {
        let encoded = json::try_to_json(value).map_err(|error| error.to_string())?;
        let content_sha256 = crate::observation::sha256_hex(encoded.as_bytes());
        #[cfg(test)]
        if FAIL_NEXT_ARTIFACT_STORE.with(|flag| flag.replace(false)) {
            return Err("injected artifact store failure".to_string());
        }
        atomic_write(
            &self
                .dir
                .join("artifacts")
                .join(format!("{content_sha256}.json")),
            &encoded,
        )?;
        let memo = self.dir.join("memos").join(format!("{key}.json"));
        atomic_write(&memo, &encoded)?;
        let _ = fs::remove_file(self.dir.join("memos").join(format!("{key}.started")));
        self.tree.set_status(key, WorkStatus::Complete, "");
        if let Some(unit) = self.tree.units.iter().find(|unit| unit.id == key) {
            self.frontier
                .insert(unit.parent.clone(), vec![key.to_string()]);
        }
        self.event(
            "artifact.stored",
            &[
                ("digest", content_sha256.clone()),
                ("work", key.to_string()),
            ],
        )?;
        self.event("work.completed", &[("key", key.to_string())])?;
        self.persist()?;
        Ok(content_sha256)
    }

    pub fn fail_leaf(&mut self, key: &str, reason: &str) -> Result<(), String> {
        let _ = fs::remove_file(self.dir.join("memos").join(format!("{key}.started")));
        let digest = crate::observation::sha256_hex(reason.as_bytes());
        let redacted = "runtime detail retained only as a SHA-256 digest";
        self.tree.set_status(key, WorkStatus::Failed, redacted);
        self.event(
            "work.failed",
            &[
                ("key", key.to_string()),
                ("reason", redacted.to_string()),
                ("reason_sha256", digest),
            ],
        )
    }

    pub fn frontier(&self, parent: &str) -> Vec<String> {
        self.frontier.get(parent).cloned().unwrap_or_default()
    }

    pub(crate) fn observation_node_id(&self) -> String {
        crate::observation::stable_id("circuit", &[&self.run_id, &self.symbol])
    }

    pub(crate) fn observation_span_id(&self) -> String {
        crate::observation::stable_id("span", &[&self.run_id, "circuit"])
    }

    pub(crate) fn observation_elapsed_ns(&self) -> u64 {
        self.observation_started
            .expect("observation timing is enabled before it is read")
            .elapsed()
            .as_nanos()
            .min(i64::MAX as u128) as u64
    }

    pub(crate) fn observation_budget(&self) -> (u64, u64) {
        (self.agents_used, self.agent_limit)
    }

    pub(crate) fn observation_status(&self) -> (&'static str, &str) {
        (self.status, &self.stall_reason)
    }

    pub(crate) fn next_observation_gate(
        &mut self,
        module: &str,
        span: Span,
    ) -> Result<(String, String, String), String> {
        self.observation_gate_ordinal = self
            .observation_gate_ordinal
            .checked_add(1)
            .ok_or_else(|| "circuit observation gate ordinal overflowed".to_string())?;
        let location = format!("{}:{}", span.start, span.end);
        let ordinal = self.observation_gate_ordinal.to_string();
        Ok((
            self.run_id.clone(),
            self.observation_node_id(),
            crate::observation::stable_id("gate", &[&self.run_id, module, &location, &ordinal]),
        ))
    }

    pub(crate) fn next_observation_decision(
        &mut self,
        module: &str,
        span: Span,
    ) -> Result<(String, String, String, String), String> {
        self.observation_decision_ordinal = self
            .observation_decision_ordinal
            .checked_add(1)
            .ok_or_else(|| "circuit observation decision ordinal overflowed".to_string())?;
        let location = format!("{}:{}", span.start, span.end);
        let ordinal = self.observation_decision_ordinal.to_string();
        let node =
            crate::observation::stable_id("decision", &[&self.run_id, module, &location, &ordinal]);
        let decision_span = crate::observation::stable_id("span", &[&node, "decision"]);
        Ok((
            self.run_id.clone(),
            self.observation_node_id(),
            node,
            decision_span,
        ))
    }

    /// Reserve one per-circuit supervise-scope occurrence: deterministic,
    /// resume-stable ids for the scope node, its span, and the first attempt.
    pub(crate) fn next_observation_supervise(
        &mut self,
        module: &str,
        span: Span,
    ) -> Result<(String, String, String, String), String> {
        self.observation_supervise_ordinal = self
            .observation_supervise_ordinal
            .checked_add(1)
            .ok_or_else(|| "circuit observation supervise ordinal overflowed".to_string())?;
        let location = format!("{}:{}", span.start, span.end);
        let ordinal = self.observation_supervise_ordinal.to_string();
        let node = crate::observation::stable_id(
            "supervise",
            &[&self.run_id, module, &location, &ordinal],
        );
        let scope_span = crate::observation::stable_id("span", &[&node, "supervise"]);
        Ok((
            self.run_id.clone(),
            self.observation_node_id(),
            node,
            scope_span,
        ))
    }

    pub(crate) fn next_observation_fanout(&mut self) -> Result<u32, String> {
        self.observation_fanout_ordinal = self
            .observation_fanout_ordinal
            .checked_add(1)
            .ok_or_else(|| "circuit observation fan-out occurrence overflowed".to_string())?;
        Ok(self.observation_fanout_ordinal)
    }

    /// Register the typed observation node published for a grafted work key so
    /// later fan-out members can reference it as a dependency edge endpoint.
    pub(crate) fn register_observation_work_node(&mut self, key: &str, node_id: &str) {
        self.observation_work_nodes
            .insert(key.to_string(), node_id.to_string());
    }

    /// Observation node ids for the dependencies the `WorkTree` actually
    /// grafted for `key`, in graft order. Dependencies whose work never
    /// published a typed node (work outside the fan-out producer slice) are
    /// not projected: observation edges must reference declared nodes, and
    /// inventing an endpoint would fabricate topology.
    pub(crate) fn observed_dependency_nodes(&self, key: &str) -> Vec<String> {
        self.tree
            .units
            .iter()
            .find(|unit| unit.id == key)
            .map_or_else(Vec::new, |unit| {
                unit.dependencies
                    .iter()
                    .filter_map(|dependency| self.observation_work_nodes.get(dependency).cloned())
                    .collect()
            })
    }

    pub fn set_frontier(&mut self, parent: &str, work: Vec<String>) {
        self.frontier.insert(parent.to_string(), work);
    }

    pub(crate) fn poll_signal(
        &mut self,
        signal_id: &str,
        schema: &str,
        schema_sha256: &str,
    ) -> Result<SignalPoll, (String, String)> {
        validate_signal_id(signal_id).map_err(|message| ("SignalIdentityError".into(), message))?;
        if self.signals_consumed_this_execution.contains(signal_id) {
            return Err((
                "DuplicateSignal".into(),
                format!("signal `{signal_id}` was already consumed by this circuit execution"),
            ));
        }
        if self.tasks.iter().any(|task| {
            !matches!(
                *task.state.borrow(),
                TaskState::Complete(_) | TaskState::Failed(_) | TaskState::Cancelled
            )
        }) {
            return Err((
                "SignalOutstandingWork".into(),
                "a circuit may await a durable signal only after its owned tasks are terminal"
                    .into(),
            ));
        }
        let key = crate::observation::sha256_hex(signal_id.as_bytes());
        let request_path = self.dir.join("signals").join(format!("{key}.request.json"));
        let request = signal_request(&self.run_id, &self.symbol, signal_id, schema, schema_sha256);
        if request_path.exists() {
            let existing = read_bounded_text(&request_path, MAX_SIGNAL_RECORD_BYTES)
                .map_err(|message| ("SignalStoreError".into(), message))?;
            if existing != request {
                return Err((
                    "StaleSignal".into(),
                    format!(
                        "signal `{signal_id}` was requested under a different circuit or schema"
                    ),
                ));
            }
        } else {
            create_signal_record(&request_path, &request)
                .map_err(|message| ("SignalStoreError".into(), message))?;
            self.event(
                "signal.requested",
                &[
                    ("signal_id", signal_id.to_string()),
                    ("schema_sha256", schema_sha256.to_string()),
                ],
            )
            .map_err(|message| ("SignalStoreError".into(), message))?;
        }
        let delivery_path = self
            .dir
            .join("signals")
            .join(format!("{key}.delivery.json"));
        if !delivery_path.exists() {
            self.status = "awaiting_signal";
            self.stall_reason = "waiting for a durable typed signal".to_string();
            self.stall_reason_sha256 = crate::observation::sha256_hex(signal_id.as_bytes());
            self.persist()
                .map_err(|message| ("SignalStoreError".into(), message))?;
            return Ok(SignalPoll::Pending);
        }
        let delivery = read_signal_object(&delivery_path)
            .map_err(|message| ("SignalStoreError".into(), message))?;
        for (field, expected) in [
            ("version", SIGNAL_VERSION),
            ("run_id", self.run_id.as_str()),
            ("circuit", self.symbol.as_str()),
            ("signal_id", signal_id),
            ("schema", schema),
            ("schema_sha256", schema_sha256),
        ] {
            if signal_text_field(&delivery, field).as_deref() != Some(expected) {
                return Err((
                    "StaleSignal".into(),
                    format!("signal `{signal_id}` delivery has a mismatched `{field}`"),
                ));
            }
        }
        let value_json = signal_text_field(&delivery, "value_json").ok_or_else(|| {
            (
                "SignalStoreError".into(),
                format!("signal `{signal_id}` delivery has no value_json"),
            )
        })?;
        let value_sha256 = signal_text_field(&delivery, "value_sha256").ok_or_else(|| {
            (
                "SignalStoreError".into(),
                format!("signal `{signal_id}` delivery has no value_sha256"),
            )
        })?;
        if crate::observation::sha256_hex(value_json.as_bytes()) != value_sha256 {
            return Err((
                "SignalIntegrityError".into(),
                format!("signal `{signal_id}` content digest does not match its delivery"),
            ));
        }
        Ok(SignalPoll::Ready {
            value_json,
            value_sha256,
        })
    }

    pub(crate) fn acknowledge_signal(
        &mut self,
        signal_id: &str,
        schema_sha256: &str,
        value_sha256: &str,
    ) -> Result<(), String> {
        let key = crate::observation::sha256_hex(signal_id.as_bytes());
        let path = self
            .dir
            .join("signals")
            .join(format!("{key}.consumed.json"));
        let record = format!(
            "{{\"version\":\"{}\",\"run_id\":\"{}\",\"signal_id\":\"{}\",\"schema_sha256\":\"{}\",\"value_sha256\":\"{}\"}}\n",
            SIGNAL_VERSION,
            json::escape(&self.run_id),
            json::escape(signal_id),
            json::escape(schema_sha256),
            json::escape(value_sha256),
        );
        if path.exists() {
            if read_bounded_text(&path, MAX_SIGNAL_RECORD_BYTES)? != record {
                return Err(format!(
                    "signal `{signal_id}` was already consumed with different content"
                ));
            }
        } else {
            create_signal_record(&path, &record)?;
            self.event(
                "signal.received",
                &[
                    ("signal_id", signal_id.to_string()),
                    ("schema_sha256", schema_sha256.to_string()),
                    ("value_sha256", value_sha256.to_string()),
                ],
            )?;
        }
        self.status = "running";
        self.stall_reason.clear();
        self.stall_reason_sha256.clear();
        self.signals_consumed_this_execution
            .insert(signal_id.to_string());
        self.persist()
    }

    pub fn finish(&mut self, status: &'static str, reason: &str) -> Result<(), String> {
        debug_assert!(STATUSES.contains(&status));
        let mut cancelled = Vec::new();
        for task in &self.tasks {
            let mut state = task.state.borrow_mut();
            if matches!(*state, TaskState::Pending { .. }) {
                *state = TaskState::Cancelled;
                cancelled.push(task.id);
                self.tree.set_status(
                    &format!("task-{}", task.id),
                    WorkStatus::Cancelled,
                    "circuit exited",
                );
            }
        }
        for id in cancelled {
            self.event(
                "task.cancelled",
                &[
                    ("id", format!("task-{id}")),
                    ("reason", "circuit exited".to_string()),
                ],
            )?;
        }
        if status == "complete" && !self.tree.is_terminal() {
            self.status = "suspended";
            self.stall_reason = "owned work remains non-terminal".to_string();
            self.stall_reason_sha256.clear();
        } else {
            self.status = status;
            if reason.is_empty() {
                self.stall_reason.clear();
                self.stall_reason_sha256.clear();
            } else {
                self.stall_reason = "runtime detail retained only as a SHA-256 digest".to_string();
                self.stall_reason_sha256 = crate::observation::sha256_hex(reason.as_bytes());
            }
        }
        self.event(
            "circuit.finished",
            &[
                ("status", self.status.to_string()),
                ("reason", self.stall_reason.clone()),
                ("reason_sha256", self.stall_reason_sha256.clone()),
            ],
        )?;
        self.persist()
    }

    fn persist(&self) -> Result<(), String> {
        let parent_run_id = self
            .parent_run_id
            .as_ref()
            .map(|value| format!("\"{}\"", json::escape(value)))
            .unwrap_or_else(|| "null".to_string());
        let fork_checkpoint = self
            .fork_checkpoint
            .as_ref()
            .map(|value| format!("\"{}\"", json::escape(value)))
            .unwrap_or_else(|| "null".to_string());
        let state = format!(
            "{{\"run_id\":\"{}\",\"circuit\":\"{}\",\"status\":\"{}\",\"parent_run_id\":{},\"fork_checkpoint\":{},\"agents_used\":{},\"agent_limit\":{},\"spawn_depth_limit\":{},\"work_units\":{},\"stall_reason\":\"{}\",\"stall_reason_sha256\":\"{}\"}}\n",
            json::escape(&self.run_id),
            json::escape(&self.symbol),
            self.status,
            parent_run_id,
            fork_checkpoint,
            self.agents_used,
            self.agent_limit,
            self.spawn_depth_limit,
            self.tree.units.len(),
            json::escape(&self.stall_reason),
            self.stall_reason_sha256,
        );
        atomic_write(&self.dir.join("state.json"), &state)
    }

    fn event(&self, kind: &str, fields: &[(&str, String)]) -> Result<(), String> {
        let journal = self.dir.join("journal");
        let mut segment = fs::read_dir(&journal)
            .map_err(|error| error.to_string())?
            .flatten()
            .filter_map(|entry| {
                entry
                    .path()
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .and_then(|stem| stem.parse::<u32>().ok())
            })
            .max()
            .unwrap_or(0);
        let mut path = journal.join(format!("{segment:04}.jsonl"));
        if path.metadata().map(|meta| meta.len()).unwrap_or(0) >= 1_048_576 {
            segment += 1;
            path = journal.join(format!("{segment:04}.jsonl"));
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        let mut line = format!("{{\"kind\":\"{}\"", json::escape(kind));
        for (name, value) in fields {
            line.push_str(&format!(
                ",\"{}\":\"{}\"",
                json::escape(name),
                json::escape(value)
            ));
        }
        line.push_str("}\n");
        file.write_all(line.as_bytes()).map_err(|e| e.to_string())
    }
}

fn retry_directory_entries(path: &Path) -> Result<std::collections::BTreeSet<String>, String> {
    let mut names = std::collections::BTreeSet::new();
    for entry in fs::read_dir(path)
        .map_err(|error| format!("cannot snapshot retry store {}: {error}", path.display()))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        if !entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err(format!(
                "retry store {} contains a non-file entry",
                path.display()
            ));
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| format!("retry store {} has a non-UTF-8 entry", path.display()))?;
        if !names.insert(name) {
            return Err(format!(
                "retry store {} has duplicate entries",
                path.display()
            ));
        }
        if names.len() > 100_000 {
            return Err(format!(
                "retry store {} exceeds the 100000-entry limit",
                path.display()
            ));
        }
    }
    Ok(names)
}

fn remove_retry_entries(
    path: &Path,
    baseline: &std::collections::BTreeSet<String>,
    remove: impl Fn(&str) -> bool,
) -> Result<(), String> {
    for entry in fs::read_dir(path)
        .map_err(|error| format!("cannot roll back retry store {}: {error}", path.display()))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        if !entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err(format!(
                "retry store {} contains a non-file entry",
                path.display()
            ));
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| format!("retry store {} has a non-UTF-8 entry", path.display()))?;
        if !baseline.contains(&name) && remove(&name) {
            fs::remove_file(entry.path())
                .map_err(|error| format!("cannot roll back retry store entry `{name}`: {error}"))?;
        }
    }
    Ok(())
}

const SIGNAL_VERSION: &str = "sema.signal/v1";
const MAX_SIGNAL_ID_BYTES: usize = 256;
const MAX_SIGNAL_RECORD_BYTES: usize = 1024 * 1024;
const MAX_SIGNAL_VALUE_BYTES: usize = 256 * 1024;

fn validate_signal_id(signal_id: &str) -> Result<(), String> {
    if signal_id.is_empty()
        || signal_id.len() > MAX_SIGNAL_ID_BYTES
        || signal_id.chars().any(char::is_control)
    {
        return Err(format!(
            "signal id must contain 1..={MAX_SIGNAL_ID_BYTES} non-control UTF-8 bytes"
        ));
    }
    Ok(())
}

fn signal_request(
    run_id: &str,
    circuit: &str,
    signal_id: &str,
    schema: &str,
    schema_sha256: &str,
) -> String {
    format!(
        "{{\"version\":\"{}\",\"run_id\":\"{}\",\"circuit\":\"{}\",\"signal_id\":\"{}\",\"schema\":\"{}\",\"schema_sha256\":\"{}\"}}\n",
        SIGNAL_VERSION,
        json::escape(run_id),
        json::escape(circuit),
        json::escape(signal_id),
        json::escape(schema),
        json::escape(schema_sha256),
    )
}

fn create_signal_record(path: &Path, text: &str) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    file.sync_all()
        .map_err(|error| format!("cannot sync {}: {error}", path.display()))
}

fn read_bounded_text(path: &Path, limit: usize) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if bytes.len() > limit {
        return Err(format!(
            "{} exceeds the {limit}-byte signal record limit",
            path.display()
        ));
    }
    String::from_utf8(bytes).map_err(|error| format!("{} is not UTF-8: {error}", path.display()))
}

fn read_signal_object(path: &Path) -> Result<Value, String> {
    let text = read_bounded_text(path, MAX_SIGNAL_RECORD_BYTES)?;
    let value = json::parse(&text)?;
    if !matches!(value, Value::Dict(_)) {
        return Err(format!("{} is not a JSON object", path.display()));
    }
    Ok(value)
}

fn signal_text_field(value: &Value, field: &str) -> Option<String> {
    let Value::Dict(fields) = value else {
        return None;
    };
    fields.borrow().get(field).and_then(|value| match value {
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    })
}

fn private_directory(path: &Path) -> Result<(), String> {
    match create_new_private_directory(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err(format!(
                "cannot create private circuit directory {}: {error}",
                path.display()
            ))
        }
    }
    secure_directory(path)
}

pub fn list_checkpoints(root: &Path, run_id: &str) -> Result<Vec<CircuitCheckpoint>, String> {
    if !safe_id(run_id) {
        return Err("invalid circuit run id".to_string());
    }
    let dir = root.join(".sema/runs").join(run_id);
    secure_directory(&dir)?;
    secure_directory(&dir.join("journal"))?;
    secure_directory(&dir.join("memos"))?;
    secure_directory(&dir.join("artifacts"))?;
    let state = read_signal_object(&dir.join("state.json"))?;
    if signal_text_field(&state, "run_id").as_deref() != Some(run_id) {
        return Err(format!(
            "circuit run `{run_id}` has a mismatched state identity"
        ));
    }
    let mut segments = fs::read_dir(dir.join("journal"))
        .map_err(|error| format!("cannot enumerate circuit journal: {error}"))?
        .map(|entry| entry.map_err(|error| error.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    if segments.len() > 1_024 {
        return Err("circuit journal exceeds the 1024-segment checkpoint limit".to_string());
    }
    segments.sort_unstable_by_key(|entry| entry.file_name());
    let mut keys = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for segment in segments {
        let file_type = segment.file_type().map_err(|error| error.to_string())?;
        let name = segment.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| "circuit journal contains a non-UTF-8 name".to_string())?;
        if !file_type.is_file()
            || name.len() != 10
            || !name.ends_with(".jsonl")
            || !name[..4].bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(format!("unexpected circuit journal entry `{name}`"));
        }
        let text = read_bounded_text(&segment.path(), 64 * 1024 * 1024)?;
        for line in text.lines() {
            if line.len() > MAX_SIGNAL_RECORD_BYTES {
                return Err(format!(
                    "circuit journal segment `{name}` contains an oversized record"
                ));
            }
            let record = json::parse(line)
                .map_err(|error| format!("invalid circuit journal record in `{name}`: {error}"))?;
            if signal_text_field(&record, "kind").as_deref() != Some("work.completed") {
                continue;
            }
            let key = signal_text_field(&record, "key")
                .ok_or_else(|| format!("work.completed record in `{name}` has no key"))?;
            if !valid_checkpoint_key(&key) {
                return Err(format!("invalid checkpoint key `{key}` in `{name}`"));
            }
            if !seen.insert(key.clone()) {
                return Err(format!("duplicate completed checkpoint `{key}`"));
            }
            keys.push(key);
        }
    }
    keys.into_iter()
        .enumerate()
        .map(|(index, key)| {
            let memo_path = dir.join("memos").join(format!("{key}.json"));
            let bytes = fs::read(&memo_path)
                .map_err(|error| format!("cannot read checkpoint `{key}`: {error}"))?;
            if bytes.len() > 8 * 1024 * 1024 {
                return Err(format!("checkpoint `{key}` exceeds the 8 MiB value limit"));
            }
            let artifact_sha256 = crate::observation::sha256_hex(&bytes);
            let artifact_path = dir
                .join("artifacts")
                .join(format!("{artifact_sha256}.json"));
            let artifact = fs::read(&artifact_path).map_err(|error| {
                format!("checkpoint `{key}` artifact `{artifact_sha256}` is unavailable: {error}")
            })?;
            if artifact != bytes {
                return Err(format!(
                    "checkpoint `{key}` does not match artifact `{artifact_sha256}`"
                ));
            }
            json::parse(
                std::str::from_utf8(&bytes)
                    .map_err(|error| format!("checkpoint `{key}` is not UTF-8: {error}"))?,
            )
            .map_err(|error| format!("checkpoint `{key}` is invalid JSON: {error}"))?;
            Ok(CircuitCheckpoint {
                key,
                ordinal: index as u64 + 1,
                artifact_sha256,
                value_bytes: bytes.len() as u64,
            })
        })
        .collect()
}

pub fn fork_project(
    root: &Path,
    run_id: &str,
    checkpoint: &str,
) -> Result<crate::loader::RunOutcome, String> {
    if !valid_checkpoint_key(checkpoint) {
        return Err("invalid circuit checkpoint key".to_string());
    }
    let checkpoints = list_checkpoints(root, run_id)?;
    if !checkpoints.iter().any(|entry| entry.key == checkpoint) {
        return Err(format!(
            "circuit run `{run_id}` has no completed checkpoint `{checkpoint}`"
        ));
    }
    let state = read_signal_object(&root.join(".sema/runs").join(run_id).join("state.json"))?;
    let source_circuit = signal_text_field(&state, "circuit")
        .ok_or_else(|| format!("circuit run `{run_id}` has no circuit identity"))?;
    let request = ForkRequest {
        source_run_id: run_id.to_string(),
        source_circuit,
        checkpoint: checkpoint.to_string(),
        applied: false,
    };
    FORK_REQUEST.with(|slot| {
        let previous = slot.replace(Some(request));
        let result = crate::loader::run_project(root);
        let completed = slot.replace(previous);
        match (result, completed) {
            (Ok(outcome), Some(request)) if request.applied => Ok(outcome),
            (Ok(_), _) => Err(format!(
                "project did not execute source circuit `{run_id}` while forking"
            )),
            (Err(error), _) => Err(error),
        }
    })
}

fn seed_fork_checkpoint(
    root: &Path,
    source_run_id: &str,
    checkpoint: &str,
    destination: &Path,
) -> Result<(), String> {
    let source = root.join(".sema/runs").join(source_run_id);
    for entry in list_checkpoints(root, source_run_id)? {
        let memo_name = format!("{}.json", entry.key);
        let memo = fs::read(source.join("memos").join(&memo_name))
            .map_err(|error| format!("cannot read fork checkpoint `{}`: {error}", entry.key))?;
        if crate::observation::sha256_hex(&memo) != entry.artifact_sha256 {
            return Err(format!(
                "fork checkpoint `{}` changed after enumeration",
                entry.key
            ));
        }
        let artifact_name = format!("{}.json", entry.artifact_sha256);
        let artifact =
            fs::read(source.join("artifacts").join(&artifact_name)).map_err(|error| {
                format!(
                    "cannot read fork artifact `{}`: {error}",
                    entry.artifact_sha256
                )
            })?;
        if artifact != memo {
            return Err(format!(
                "fork checkpoint `{}` no longer matches its artifact",
                entry.key
            ));
        }
        let memo_text = std::str::from_utf8(&memo)
            .map_err(|error| format!("fork checkpoint `{}` is not UTF-8: {error}", entry.key))?;
        atomic_write(&destination.join("memos").join(&memo_name), memo_text)?;
        atomic_write(
            &destination.join("artifacts").join(&artifact_name),
            memo_text,
        )?;
        if entry.key == checkpoint {
            return Ok(());
        }
    }
    Err(format!(
        "source run `{source_run_id}` lost checkpoint `{checkpoint}` during fork"
    ))
}

fn valid_checkpoint_key(key: &str) -> bool {
    key.len() == 16 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn deliver_signal(
    root: &Path,
    run_id: &str,
    signal_id: &str,
    value_json: &str,
    expected_schema_sha256: Option<&str>,
) -> Result<String, String> {
    if !safe_id(run_id) {
        return Err("invalid circuit run id".to_string());
    }
    validate_signal_id(signal_id)?;
    if value_json.len() > MAX_SIGNAL_VALUE_BYTES {
        return Err(format!(
            "signal value exceeds the {MAX_SIGNAL_VALUE_BYTES}-byte limit"
        ));
    }
    let dir = root.join(".sema/runs").join(run_id);
    secure_directory(&dir)?;
    secure_directory(&dir.join("signals"))?;
    let state = read_bounded_text(&dir.join("state.json"), MAX_SIGNAL_RECORD_BYTES)?;
    if !state.contains(&format!("\"run_id\":\"{}\"", json::escape(run_id))) {
        return Err(format!(
            "circuit run `{run_id}` has a mismatched state identity"
        ));
    }
    if !state.contains("\"status\":\"awaiting_signal\"") {
        return Err(format!(
            "circuit run `{run_id}` is not awaiting a signal; late delivery is rejected"
        ));
    }
    let key = crate::observation::sha256_hex(signal_id.as_bytes());
    let request_path = dir.join("signals").join(format!("{key}.request.json"));
    let request = read_signal_object(&request_path)
        .map_err(|error| format!("signal `{signal_id}` has no valid pending request: {error}"))?;
    for (field, expected) in [
        ("version", SIGNAL_VERSION),
        ("run_id", run_id),
        ("signal_id", signal_id),
    ] {
        if signal_text_field(&request, field).as_deref() != Some(expected) {
            return Err(format!(
                "signal `{signal_id}` request has a mismatched `{field}`"
            ));
        }
    }
    let circuit = signal_text_field(&request, "circuit")
        .ok_or_else(|| format!("signal `{signal_id}` request has no circuit identity"))?;
    let schema = signal_text_field(&request, "schema")
        .ok_or_else(|| format!("signal `{signal_id}` request has no schema"))?;
    let schema_sha256 = signal_text_field(&request, "schema_sha256")
        .ok_or_else(|| format!("signal `{signal_id}` request has no schema digest"))?;
    if crate::observation::sha256_hex(schema.as_bytes()) != schema_sha256 {
        return Err(format!(
            "signal `{signal_id}` request schema digest is invalid"
        ));
    }
    if let Some(expected) = expected_schema_sha256 {
        if expected != schema_sha256 {
            return Err(format!(
                "signal `{signal_id}` expects schema {schema_sha256}, not {expected}"
            ));
        }
    }
    let payload_type = sema_core::parser::parse_type(&schema)
        .map_err(|error| format!("signal `{signal_id}` schema is invalid: {}", error.message))?;
    let payload = json::parse(value_json)
        .map_err(|error| format!("signal `{signal_id}` value is invalid JSON: {error}"))?;
    if !signal_value_matches_type(&payload, &payload_type) {
        return Err(format!(
            "signal `{signal_id}` value does not match schema `{schema}`"
        ));
    }
    let canonical_value = json::try_to_json(&payload)
        .map_err(|error| format!("signal `{signal_id}` value is not durable: {error}"))?;
    if canonical_value.len() > MAX_SIGNAL_VALUE_BYTES {
        return Err(format!(
            "canonical signal value exceeds the {MAX_SIGNAL_VALUE_BYTES}-byte limit"
        ));
    }
    let value_sha256 = crate::observation::sha256_hex(canonical_value.as_bytes());
    let delivery_path = dir.join("signals").join(format!("{key}.delivery.json"));
    let consumed_path = dir.join("signals").join(format!("{key}.consumed.json"));
    if delivery_path.exists() || consumed_path.exists() {
        return Err(format!(
            "signal `{signal_id}` already has a delivery; duplicates are rejected"
        ));
    }
    let delivery = format!(
        "{{\"version\":\"{}\",\"run_id\":\"{}\",\"circuit\":\"{}\",\"signal_id\":\"{}\",\"schema\":\"{}\",\"schema_sha256\":\"{}\",\"value_json\":\"{}\",\"value_sha256\":\"{}\"}}\n",
        SIGNAL_VERSION,
        json::escape(run_id),
        json::escape(&circuit),
        json::escape(signal_id),
        json::escape(&schema),
        json::escape(&schema_sha256),
        json::escape(&canonical_value),
        json::escape(&value_sha256),
    );
    create_signal_record(&delivery_path, &delivery)?;
    Ok(value_sha256)
}

fn signal_value_matches_type(value: &Value, ty: &Type) -> bool {
    match &ty.kind {
        TypeKind::None => matches!(value, Value::None),
        TypeKind::Fn { .. } => false,
        TypeKind::Union(types) => types
            .iter()
            .any(|candidate| signal_value_matches_type(value, candidate)),
        TypeKind::Tuple(types) => match value {
            Value::Tuple(values) => signal_sequence_matches_type(values.as_slice(), types),
            Value::List(values) => signal_sequence_matches_type(&values.borrow(), types),
            _ => false,
        },
        TypeKind::Named { path, args } => {
            let name = path.last().map(String::as_str).unwrap_or_default();
            match name {
                "any" | "Any" => false,
                "None" | "none" => matches!(value, Value::None),
                "int" | "Int" | "ZZ" | "i64" | "i32" | "u64" | "u32" | "i16" | "u16" | "i8"
                | "u8" => {
                    matches!(value, Value::Int(_) | Value::BigInt(_))
                }
                "float" | "f64" | "f32" => {
                    matches!(value, Value::Int(_) | Value::BigInt(_) | Value::Float(_))
                }
                "bool" => matches!(value, Value::Bool(_)),
                "str" | "String" => matches!(value, Value::Str(_)),
                "list" | "List" => match value {
                    Value::List(values) if args.len() <= 1 => args.first().is_none_or(|ty| {
                        values
                            .borrow()
                            .iter()
                            .all(|value| signal_value_matches_type(value, ty))
                    }),
                    _ => false,
                },
                "tuple" | "Tuple" => match value {
                    Value::Tuple(values) => signal_sequence_matches_type(values, args),
                    Value::List(values) => signal_sequence_matches_type(&values.borrow(), args),
                    _ => false,
                },
                "Option" if args.len() == 1 => {
                    matches!(value, Value::None) || signal_value_matches_type(value, &args[0])
                }
                "dict" | "Dict" | "Map" if args.len() == 2 => match value {
                    Value::Dict(values) => {
                        let values = values.borrow();
                        let matches = values.entries().all(|(key, value)| {
                            signal_value_matches_type(key, &args[0])
                                && signal_value_matches_type(value, &args[1])
                        });
                        matches
                    }
                    _ => false,
                },
                _ => false,
            }
        }
    }
}

fn signal_sequence_matches_type(values: &[Value], types: &[Type]) -> bool {
    values.len() == types.len()
        && values
            .iter()
            .zip(types)
            .all(|(value, ty)| signal_value_matches_type(value, ty))
}

pub fn resume_project(root: &Path, run_id: &str) -> Result<crate::loader::RunOutcome, String> {
    if !safe_id(run_id) {
        return Err("invalid circuit run id".to_string());
    }
    RESUME_RUN_ID.with(|slot| {
        let previous = slot.replace(Some(run_id.to_string()));
        let result = crate::loader::run_project(root);
        slot.replace(previous);
        result
    })
}

pub(crate) fn budget(def: &FnDef, key: &str) -> Option<u64> {
    def.body.iter().find_map(|stmt| match &stmt.kind {
        StmtKind::Directive { name, kwargs, .. } if name == "budget" => kwargs
            .iter()
            .find(|(name, _)| name == key)
            .and_then(|(_, expr)| match expr.kind {
                ExprKind::Lit(Lit::Int(value)) if value >= 0 => Some(value as u64),
                _ => None,
            }),
        _ => None,
    })
}
