//! Durable local circuit aggregate: bounded work accounting, content-keyed
//! agent leaves, atomic state, segmented event journals, and conservative
//! crash recovery. Scheduling remains owned by one interpreter; executor
//! adapters may perform model work elsewhere without owning run state.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use sema_core::ast::{FnDef, Type, TypeKind};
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

/// The spend of a durable circuit run's budget, shared with its active
/// [`crate::budget::BudgetFrame`] so `state.json` always records it and a
/// resumed run continues the same invocation's budget (§5.54).
pub(crate) struct CircuitSpend {
    pub spend: Rc<crate::budget::Spend>,
    pub started: Instant,
    pub prior_seconds: f64,
}

/// Spend recorded by an earlier execution of a resumed run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RestoredSpend {
    pub model_calls: u64,
    pub tokens: u64,
    pub agent_calls: u64,
    pub seconds: f64,
}

pub(crate) struct CircuitFrame {
    pub run_id: String,
    pub symbol: String,
    dir: PathBuf,
    parent_run_id: Option<String>,
    fork_checkpoint: Option<String>,
    /// Spend restored from `state.json` when resuming.
    pub(crate) restored: RestoredSpend,
    spend: Option<CircuitSpend>,
    ordinal: u64,
    occurrences: std::collections::BTreeMap<String, u64>,
    semantic_identity: String,
    binding_calls: std::collections::BTreeMap<String, (Rc<CallSite>, bool)>,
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

#[derive(Clone)]
pub(crate) struct CallSite {
    site: String,
    parent: String,
    occurrence: u64,
    slot: String,
    pre_identity: String,
}

pub(crate) enum CallStart {
    Memo { leaf: LeafStart, tainted: bool },
    Execute(Rc<CallSite>),
}

pub(crate) enum LeafStart {
    Memo {
        key: String,
        value: Value,
        artifact_sha256: String,
    },
    Execute(String),
}

pub(crate) enum SignalPoll {
    Pending,
    Ready {
        value_json: String,
        value_sha256: String,
    },
}

pub(crate) struct CircuitAttemptSnapshot {
    ordinal: u64,
    occurrences: std::collections::BTreeMap<String, u64>,
    status: &'static str,
    stall_reason: String,
    stall_reason_sha256: String,
    tree: WorkTree,
    frontier: std::collections::BTreeMap<String, Vec<String>>,
    tasks_len: usize,
    signals_consumed_this_execution: std::collections::BTreeSet<String>,
    signals: std::collections::BTreeSet<String>,
}

impl CircuitFrame {
    pub fn start(
        root: &Path,
        def: &FnDef,
        observations_enabled: bool,
        semantic_identity: &str,
    ) -> Result<Self, String> {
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
            let expected = format!("\"semantic_identity\":\"{semantic_identity}\"");
            if !state.contains(&expected)
                || !state.contains(&format!(
                    "\"identity_schema\":\"{}\"",
                    crate::replay_identity::SCHEMA
                ))
            {
                return Err("NeedsReconciliation: incompatible or legacy run identity; refusing replay before effects".to_string());
            }
            if state.contains("\"status\":\"cancelled\"")
                || state.contains("\"status\":\"complete\"")
            {
                return Err(format!(
                    "circuit run `{run_id}` is terminal and cannot resume"
                ));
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
        private_directory(&dir.join("calls"))?;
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
            let source_dir = runs_dir.join(&request.source_run_id);
            let source_state = fs::read_to_string(source_dir.join("state.json"))
                .map_err(|error| error.to_string())?;
            if !source_state.contains(&format!(
                "\"identity_schema\":\"{}\"",
                crate::replay_identity::SCHEMA
            )) || !source_state
                .contains(&format!("\"semantic_identity\":\"{semantic_identity}\""))
            {
                return Err(
                    "NeedsReconciliation: fork source has incompatible semantics".to_string(),
                );
            }
            validate_fork_evidence(&source_dir)?;
            seed_fork_checkpoint(root, &request.source_run_id, &request.checkpoint, &dir)?;
            FORK_REQUEST.with(|slot| {
                if let Some(active) = slot.borrow_mut().as_mut() {
                    active.applied = true;
                }
            });
        }
        let restored = if resuming {
            restored_spend(&dir)?
        } else {
            RestoredSpend::default()
        };
        let frame = CircuitFrame {
            run_id,
            parent_run_id: fork.as_ref().map(|request| request.source_run_id.clone()),
            fork_checkpoint: fork.as_ref().map(|request| request.checkpoint.clone()),
            symbol: def.name.clone(),
            dir,
            restored,
            spend: None,
            ordinal: 0,
            occurrences: std::collections::BTreeMap::new(),
            binding_calls: std::collections::BTreeMap::new(),
            semantic_identity: semantic_identity.to_string(),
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
            ordinal: self.ordinal,
            occurrences: self.occurrences.clone(),
            status: self.status,
            stall_reason: self.stall_reason.clone(),
            stall_reason_sha256: self.stall_reason_sha256.clone(),
            tree: self.tree.clone(),
            frontier: self.frontier.clone(),
            tasks_len: self.tasks.len(),
            signals_consumed_this_execution: self.signals_consumed_this_execution.clone(),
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
        remove_retry_entries(&self.dir.join("signals"), &snapshot.signals, |name| {
            name.ends_with(".request.json") || name.ends_with(".consumed.json")
        })?;
        self.ordinal = snapshot.ordinal;
        self.occurrences.clone_from(&snapshot.occurrences);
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

    /// Journal a spawn; the depth cap is a budget check (§5.54).
    pub fn record_spawn(&mut self, depth: u64) -> Result<(), String> {
        self.event("task.spawned", &[("depth", depth.to_string())])
    }

    pub fn register_task(&mut self, task: Rc<TaskVal>, parent: String) -> Result<(), String> {
        let id = task.identity.clone();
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
        self.tree.set_status(&task.identity, status, "");
        self.persist()
    }

    /// Durable admission precedes defaults, injection, coercion or model work.
    /// The pre-binding record is independent of the eventual bound-input key.
    pub fn begin_call(
        &mut self,
        site: &str,
        parent: &str,
        pre_identity: String,
        mutating: bool,
    ) -> Result<CallStart, String> {
        self.ordinal += 1;
        let occurrence = self
            .occurrences
            .entry(format!("{parent}|{site}"))
            .or_default();
        *occurrence += 1;
        let call = CallSite {
            site: site.to_string(),
            parent: parent.to_string(),
            occurrence: *occurrence,
            slot: crate::observation::sha256_hex(
                format!("{parent}|{site}|{occurrence}").as_bytes(),
            ),
            pre_identity,
        };
        let path = self.dir.join("calls").join(format!("{}.json", call.slot));
        if path.exists() {
            let record = read_signal_object(&path)?;
            let previous = signal_text_field(&record, "pre_identity").ok_or_else(|| {
                "NeedsReconciliation: invalid call admission identity".to_string()
            })?;
            let Value::Dict(fields) = &record else {
                unreachable!()
            };
            let mutating = match fields.borrow().get("mutating") {
                Some(Value::Bool(value)) => *value,
                _ => {
                    return Err("NeedsReconciliation: invalid call admission authority".to_string())
                }
            };
            let tainted = match fields.borrow().get("tainted") {
                Some(Value::Bool(value)) => *value,
                _ => return Err("NeedsReconciliation: invalid call admission trust".to_string()),
            };
            let key = signal_text_field(&record, "memo_key");
            if let Some(key) = &key {
                if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err("NeedsReconciliation: invalid call admission memo key".to_string());
                }
            }
            if previous != call.pre_identity && mutating {
                return Err(format!(
                    "NeedsReconciliation: mutating call slot {} changed input or authority",
                    call.slot
                ));
            }
            if previous == call.pre_identity {
                if let Some(key) = key {
                    if self.dir.join("memos").join(format!("{key}.json")).exists() {
                        let digest = signal_text_field(&record, "artifact_sha256")
                            .ok_or_else(|| "NeedsReconciliation: completed call has no committed artifact identity".to_string())?;
                        let bytes = fs::read(self.dir.join("memos").join(format!("{key}.json")))
                            .map_err(|error| error.to_string())?;
                        if crate::observation::sha256_hex(&bytes) != digest {
                            return Err("NeedsReconciliation: completed memo differs from its committed artifact identity".to_string());
                        }
                        self.graft_leaf(&key, parent, None)?;
                        return self
                            .memo_leaf(key, parent)
                            .map(|leaf| CallStart::Memo { leaf, tainted });
                    }
                }
                if mutating {
                    return Err(format!("NeedsReconciliation: call slot {} began binding or work without verified completion", call.slot));
                }
            }
        }
        self.write_call(&call, None, mutating, true, None)?;
        self.event(
            "work.binding_started",
            &[("slot", call.slot.clone()), ("parent", parent.to_string())],
        )?;
        Ok(CallStart::Execute(Rc::new(call)))
    }

    fn write_call(
        &self,
        call: &CallSite,
        key: Option<&str>,
        mutating: bool,
        tainted: bool,
        digest: Option<&str>,
    ) -> Result<(), String> {
        let key = key
            .map(|key| format!("\"{key}\""))
            .unwrap_or_else(|| "null".to_string());
        let digest = digest
            .map(|digest| format!("\"{digest}\""))
            .unwrap_or_else(|| "null".to_string());
        atomic_write(&self.dir.join("calls").join(format!("{}.json", call.slot)),
            &format!("{{\"pre_identity\":\"{}\",\"memo_key\":{key},\"mutating\":{mutating},\"tainted\":{tainted},\"artifact_sha256\":{digest}}}\n", call.pre_identity))
    }

    fn graft_leaf(
        &mut self,
        key: &str,
        parent: &str,
        dependencies: Option<Vec<String>>,
    ) -> Result<(), String> {
        let dependencies = dependencies.unwrap_or_else(|| self.frontier(parent));
        if !self
            .tree
            .graft(key.to_string(), parent.to_string(), dependencies)
        {
            self.status = "suspended";
            self.stall_reason = format!("non-progressing decomposition repeated work key {key}");
            self.persist()?;
            return Err(self.stall_reason.clone());
        }
        Ok(())
    }

    fn memo_leaf(&mut self, key: String, parent: &str) -> Result<LeafStart, String> {
        let memo = self.dir.join("memos").join(format!("{key}.json"));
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
            let value =
                json::parse_durable(text).map_err(|e| format!("invalid leaf memo {key}: {e}"))?;
            self.event("work.memo_hit", &[("key", key.clone())])?;
            self.tree.set_status(&key, WorkStatus::Complete, "memoized");
            self.frontier.insert(parent.to_string(), vec![key.clone()]);
            return Ok(LeafStart::Memo {
                key,
                value,
                artifact_sha256,
            });
        }
        Err(format!("completed call lost its memo {key}"))
    }

    pub fn begin_leaf(
        &mut self,
        call: &Rc<CallSite>,
        agent: &FnDef,
        args: &[Value],
        mutating: bool,
        dependencies: Option<Vec<String>>,
    ) -> Result<LeafStart, String> {
        let mut inputs = String::new();
        for argument in args {
            let encoded = json::try_to_durable_json(argument)
                .map_err(|error| format!("durable input cannot be encoded exactly: {error}"))?;
            inputs.push_str(&format!(
                "{}:{}:{encoded};",
                argument.type_name(),
                encoded.len()
            ));
        }
        let identity = format!(
            "{}|{}|{}|{}|{}|{}",
            self.symbol,
            call.site,
            call.pre_identity,
            crate::observation::sha256_hex(inputs.as_bytes()),
            call.parent,
            call.occurrence,
        );
        let key = crate::observation::sha256_hex(identity.as_bytes());
        // Input/semantic keys cannot hide an earlier mutation in the same slot.
        let slot = &call.slot;
        let slot_path = self.dir.join("memos").join(format!("{slot}.identity"));
        let slot_identity = format!("{key}\n{mutating}");
        match fs::read_to_string(&slot_path) {
            Ok(previous)
                if previous != slot_identity && (mutating || !previous.ends_with("\nfalse")) =>
            {
                self.status = "suspended";
                self.stall_reason = format!(
                    "NeedsReconciliation: mutating work slot {slot} changed input or semantics"
                );
                self.persist()?;
                self.event("work.reconciliation_required", &[("slot", slot.clone())])?;
                return Err(self.stall_reason.clone());
            }
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.to_string()),
            _ => {}
        }
        atomic_write(&slot_path, &slot_identity)?;
        self.write_call(call, Some(&key), mutating, true, None)?;
        self.binding_calls
            .insert(key.clone(), (Rc::clone(call), mutating));
        let parent = call.parent.as_str();
        let memo = self.dir.join("memos").join(format!("{key}.json"));
        self.graft_leaf(&key, parent, dependencies)?;
        if memo.exists() {
            return self.memo_leaf(key, parent);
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

    pub fn complete_leaf(
        &mut self,
        key: &str,
        value: &Value,
        tainted: bool,
    ) -> Result<String, String> {
        let encoded = json::try_to_durable_json(value).map_err(|error| error.to_string())?;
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
        if let Some((call, mutating)) = self.binding_calls.get(key) {
            self.write_call(call, Some(key), *mutating, tainted, Some(&content_sha256))?;
        }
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

    /// Attach the run's budget spend so `state.json` records it.
    pub(crate) fn attach_spend(&mut self, spend: CircuitSpend) {
        self.spend = Some(spend);
    }

    /// `(model_calls, tokens, agent_calls, seconds)` spent by this run so far.
    pub(crate) fn spent(&self) -> RestoredSpend {
        let Some(spend) = &self.spend else {
            return self.restored;
        };
        RestoredSpend {
            model_calls: spend.spend.model_calls.get(),
            tokens: spend.spend.tokens.get(),
            agent_calls: spend.spend.agent_calls.get(),
            seconds: spend.prior_seconds + spend.started.elapsed().as_secs_f64(),
        }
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
                if status == "complete" {
                    return Err(
                        "successful circuit exit contains undrained pending task work".to_string(),
                    );
                }
                *state = TaskState::Cancelled;
                cancelled.push(task.identity.clone());
                self.tree
                    .set_status(&task.identity, WorkStatus::Cancelled, "circuit exited");
            }
        }
        for id in cancelled {
            self.event(
                "task.cancelled",
                &[("id", id), ("reason", "circuit exited".to_string())],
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
        let spent = self.spent();
        let state = format!(
            "{{\"identity_schema\":\"{}\",\"semantic_identity\":\"{}\",\"run_id\":\"{}\",\"circuit\":\"{}\",\"status\":\"{}\",\"parent_run_id\":{},\"fork_checkpoint\":{},\"budget_spent\":{{\"model_calls\":{},\"tokens\":{},\"agent_calls\":{},\"time_ms\":{}}},\"work_units\":{},\"stall_reason\":\"{}\",\"stall_reason_sha256\":\"{}\"}}\n",
            crate::replay_identity::SCHEMA,
            self.semantic_identity,
            json::escape(&self.run_id),
            json::escape(&self.symbol),
            self.status,
            parent_run_id,
            fork_checkpoint,
            spent.model_calls,
            spent.tokens,
            spent.agent_calls,
            (spent.seconds * 1_000.0) as u64,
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
            json::parse_durable(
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
    let call_records: Vec<(std::ffi::OsString, String, Option<String>)> =
        fs::read_dir(source.join("calls"))
            .map_err(|error| error.to_string())?
            .map(|entry| {
                let entry = entry.map_err(|error| error.to_string())?;
                let record = read_signal_object(&entry.path())?;
                let key = signal_text_field(&record, "memo_key");
                let text = read_bounded_text(&entry.path(), MAX_SIGNAL_RECORD_BYTES)?;
                Ok((entry.file_name(), text, key))
            })
            .collect::<Result<_, String>>()?;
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
        for (name, text, key) in &call_records {
            if key.as_deref() == Some(entry.key.as_str()) {
                atomic_write(&destination.join("calls").join(name), text)?;
            }
        }
        if entry.key == checkpoint {
            return Ok(());
        }
    }
    Err(format!(
        "source run `{source_run_id}` lost checkpoint `{checkpoint}` during fork"
    ))
}

fn valid_checkpoint_key(key: &str) -> bool {
    matches!(key.len(), 16 | 64) && key.bytes().all(|byte| byte.is_ascii_hexdigit())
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

fn validate_fork_evidence(source: &Path) -> Result<(), String> {
    for entry in fs::read_dir(source.join("memos"))
        .map_err(|error| format!("NeedsReconciliation: {error}"))?
    {
        if entry
            .map_err(|error| format!("NeedsReconciliation: {error}"))?
            .path()
            .extension()
            .is_some_and(|extension| extension == "started")
        {
            return Err("NeedsReconciliation: fork source has uncertain work".to_string());
        }
    }
    for entry in fs::read_dir(source.join("calls"))
        .map_err(|error| format!("NeedsReconciliation: {error}"))?
    {
        let record = read_signal_object(&entry.map_err(|error| error.to_string())?.path())?;
        let Value::Dict(fields) = &record else {
            unreachable!()
        };
        let mutating = match fields.borrow().get("mutating") {
            Some(Value::Bool(mutating)) => *mutating,
            _ => {
                return Err(
                    "NeedsReconciliation: fork source has invalid call authority".to_string(),
                )
            }
        };
        if mutating && signal_text_field(&record, "artifact_sha256").is_none() {
            return Err("NeedsReconciliation: fork source has uncertain mutation during argument binding or execution".to_string());
        }
    }
    Ok(())
}

/// Reentry is checked before declaration registration or top-level effects.
pub(crate) fn validate_reentry(
    root: &Path,
    sources: &std::collections::BTreeMap<String, String>,
    config: &crate::config::Config,
) -> Result<(), String> {
    let resumed = RESUME_RUN_ID.with(|slot| slot.borrow().clone());
    let forked = FORK_REQUEST.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|request| request.source_run_id.clone())
    });
    let Some(run_id) = resumed.as_ref().or(forked.as_ref()) else {
        return Ok(());
    };
    let text = fs::read_to_string(root.join(".sema/runs").join(&run_id).join("state.json"))
        .map_err(|error| format!("CircuitStoreError: {error}"))?;
    let state = json::parse(&text)
        .map_err(|error| format!("NeedsReconciliation: invalid run state: {error}"))?;
    let Value::Dict(state) = state else {
        return Err("NeedsReconciliation: invalid run state".to_string());
    };
    let state = state.borrow();
    let text_field = |name: &str| {
        state.get(name).and_then(|value| match value {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        })
    };
    if resumed.is_some() && matches!(text_field("status"), Some("complete" | "cancelled")) {
        return Err("CircuitError: terminal circuit cannot resume".to_string());
    }
    let (identity, _) = crate::replay_identity::project(sources, config)?;
    if text_field("identity_schema") != Some(crate::replay_identity::SCHEMA)
        || text_field("semantic_identity") != Some(identity.as_str())
    {
        return Err("NeedsReconciliation: incompatible, changed, or legacy run semantics; refusing reentry before effects".to_string());
    }
    if forked.is_some() {
        validate_fork_evidence(&root.join(".sema/runs").join(run_id))?;
    }
    Ok(())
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

/// The spend an earlier execution of this run recorded in `state.json`, so a
/// resumed run continues the same invocation's budget (§5.54).
fn restored_spend(dir: &Path) -> Result<RestoredSpend, String> {
    let text = fs::read_to_string(dir.join("state.json")).map_err(|error| error.to_string())?;
    let state = json::parse(&text).map_err(|error| format!("invalid circuit state: {error}"))?;
    let Value::Dict(state) = state else {
        return Err("invalid circuit state: not an object".into());
    };
    let spent = state.borrow().get("budget_spent").cloned();
    let Some(Value::Dict(spent)) = spent else {
        // A run recorded before budgets were persisted spent nothing we know of.
        return Ok(RestoredSpend::default());
    };
    let spent = spent.borrow();
    let field = |name: &str| {
        spent
            .get(name)
            .and_then(|value| value.as_f64())
            .map_or(0.0, |value| value.max(0.0))
    };
    Ok(RestoredSpend {
        model_calls: field("model_calls") as u64,
        tokens: field("tokens") as u64,
        agent_calls: field("agent_calls") as u64,
        seconds: field("time_ms") / 1_000.0,
    })
}
