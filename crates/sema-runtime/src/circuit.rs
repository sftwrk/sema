//! Durable local circuit aggregate: bounded work accounting, content-keyed
//! agent leaves, atomic state, segmented event journals, and conservative
//! crash recovery. Scheduling remains owned by one interpreter; executor
//! adapters may perform model work elsewhere without owning run state.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use sema_core::ast::{ExprKind, FnDef, Lit, StmtKind};
use sema_core::span::Span;

use crate::circuit_store::{atomic_write, new_run_id, safe_id};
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
    tree: WorkTree,
    frontier: std::collections::BTreeMap<String, Vec<String>>,
    tasks: Vec<Rc<TaskVal>>,
}

pub(crate) enum LeafStart {
    Memo(String, Value),
    Execute(String),
}

impl CircuitFrame {
    pub fn start(root: &Path, def: &FnDef) -> Result<Self, String> {
        let requested = RESUME_RUN_ID.with(|slot| slot.borrow().clone());
        let resuming = requested.is_some();
        let run_id = match requested {
            Some(id) if safe_id(&id) => id,
            Some(_) => return Err("invalid circuit run id".to_string()),
            None => new_run_id(&def.name),
        };
        let dir = root.join(".sema/runs").join(&run_id);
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
        fs::create_dir_all(dir.join("journal")).map_err(|e| e.to_string())?;
        fs::create_dir_all(dir.join("memos")).map_err(|e| e.to_string())?;
        fs::create_dir_all(dir.join("artifacts")).map_err(|e| e.to_string())?;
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
            tree: WorkTree::default(),
            frontier: std::collections::BTreeMap::new(),
            tasks: Vec::new(),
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
            let text = fs::read_to_string(&memo).map_err(|e| e.to_string())?;
            let value = json::parse(&text).map_err(|e| format!("invalid leaf memo {key}: {e}"))?;
            self.event("work.memo_hit", &[("key", key.clone())])?;
            self.tree.set_status(&key, WorkStatus::Complete, "memoized");
            self.frontier.insert(parent.to_string(), vec![key.clone()]);
            return Ok(LeafStart::Memo(key, value));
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

    pub fn complete_leaf(&mut self, key: &str, value: &Value) -> Result<(), String> {
        let encoded = json::try_to_json(value).map_err(|error| error.to_string())?;
        let memo = self.dir.join("memos").join(format!("{key}.json"));
        atomic_write(&memo, &encoded)?;
        let digest = format!("{:016x}", util::fnv1a(encoded.as_bytes()));
        atomic_write(
            &self.dir.join("artifacts").join(format!("{digest}.json")),
            &encoded,
        )?;
        let _ = fs::remove_file(self.dir.join("memos").join(format!("{key}.started")));
        self.tree.set_status(key, WorkStatus::Complete, "");
        if let Some(unit) = self.tree.units.iter().find(|unit| unit.id == key) {
            self.frontier
                .insert(unit.parent.clone(), vec![key.to_string()]);
        }
        self.event(
            "artifact.stored",
            &[("digest", digest), ("work", key.to_string())],
        )?;
        self.event("work.completed", &[("key", key.to_string())])?;
        self.persist()
    }

    pub fn fail_leaf(&mut self, key: &str, reason: &str) -> Result<(), String> {
        let _ = fs::remove_file(self.dir.join("memos").join(format!("{key}.started")));
        self.tree.set_status(key, WorkStatus::Failed, reason);
        self.event(
            "work.failed",
            &[("key", key.to_string()), ("reason", reason.to_string())],
        )
    }

    pub fn frontier(&self, parent: &str) -> Vec<String> {
        self.frontier.get(parent).cloned().unwrap_or_default()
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
        } else {
            self.status = status;
            self.stall_reason = reason.to_string();
        }
        self.event(
            "circuit.finished",
            &[
                ("status", self.status.to_string()),
                ("reason", self.stall_reason.clone()),
            ],
        )?;
        self.persist()
    }

    fn persist(&self) -> Result<(), String> {
        let state = format!(
            "{{\"run_id\":\"{}\",\"circuit\":\"{}\",\"status\":\"{}\",\"agents_used\":{},\"agent_limit\":{},\"spawn_depth_limit\":{},\"work_units\":{},\"stall_reason\":\"{}\"}}\n",
            json::escape(&self.run_id),
            json::escape(&self.symbol),
            self.status,
            self.agents_used,
            self.agent_limit,
            self.spawn_depth_limit,
            self.tree.units.len(),
            json::escape(&self.stall_reason),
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
