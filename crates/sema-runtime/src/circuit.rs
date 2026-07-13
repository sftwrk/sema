//! Durable local circuit aggregate: bounded work accounting, content-keyed
//! agent leaves, atomic state, segmented event journals, and conservative
//! crash recovery. Scheduling remains owned by one interpreter; executor
//! adapters may perform model work elsewhere without owning run state.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use sema_core::ast::{ExprKind, FnDef, Lit, StmtKind};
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
        let frame = CircuitFrame {
            run_id,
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
            observation_started: observations_enabled.then(Instant::now),
            observation_decision_ordinal: 0,
            observation_gate_ordinal: 0,
            observation_supervise_ordinal: 0,
            observation_fanout_ordinal: 0,
            observation_work_nodes: std::collections::BTreeMap::new(),
        };
        frame.persist()?;
        frame.event("circuit.started", &[])?;
        Ok(frame)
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
        let state = format!(
            "{{\"run_id\":\"{}\",\"circuit\":\"{}\",\"status\":\"{}\",\"agents_used\":{},\"agent_limit\":{},\"spawn_depth_limit\":{},\"work_units\":{},\"stall_reason\":\"{}\",\"stall_reason_sha256\":\"{}\"}}\n",
            json::escape(&self.run_id),
            json::escape(&self.symbol),
            self.status,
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
