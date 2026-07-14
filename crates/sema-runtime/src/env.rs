//! Lexical scopes: a chain of Rc'd frames. Function calls get one local frame
//! whose parent is the defining module's frame (Python-style function scope).
//!
//! Variable lookup is the tree-walker's hottest path, so frames use a fast
//! FNV-style hasher (`FxBuildHasher`) instead of the std SipHash — short
//! identifier keys hash in a few multiplies rather than SipHash's setup, which
//! is a large win in tight loops. Determinism is unaffected (iteration order is
//! never observed; all dict/JSON output uses BTreeMap).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use crate::value::Value;

/// A minimal FxHash-style hasher: rotate-xor-multiply, byte-wise. Fast for the
/// short string keys used as variable names. Not for untrusted input (this is
/// an in-process symbol table, not a network-facing map).
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

const K: u64 = 0x51_7c_c1_b7_27_22_0a_95;

impl Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.hash;
        for &b in bytes {
            h = (h.rotate_left(5) ^ (b as u64)).wrapping_mul(K);
        }
        self.hash = h;
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.hash = (self.hash.rotate_left(5) ^ (i as u64)).wrapping_mul(K);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.hash
    }
}

type FxBuildHasher = BuildHasherDefault<FxHasher>;
type Frame = HashMap<String, Value, FxBuildHasher>;

#[derive(Clone)]
pub struct Env {
    frame: Rc<RefCell<Frame>>,
    parent: Option<Rc<Env>>,
}

fn frame() -> Rc<RefCell<Frame>> {
    Rc::new(RefCell::new(HashMap::default()))
}

impl Env {
    pub fn new() -> Env {
        Env {
            frame: frame(),
            parent: None,
        }
    }

    pub fn child(&self) -> Env {
        Env {
            frame: frame(),
            parent: Some(Rc::new(self.clone())),
        }
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        // Walk the parent chain iteratively (no per-frame recursion overhead).
        let mut cur = self;
        loop {
            if let Some(v) = cur.frame.borrow().get(name) {
                return Some(v.clone());
            }
            match &cur.parent {
                Some(p) => cur = p,
                None => return None,
            }
        }
    }

    /// Bind in the current frame (assignment semantics: update the nearest
    /// frame that already has the name, else create locally).
    pub fn set(&self, name: &str, value: Value) {
        if self.update(name, &value) {
            return;
        }
        self.frame.borrow_mut().insert(name.to_string(), value);
    }

    fn update(&self, name: &str, value: &Value) -> bool {
        let mut cur = self;
        loop {
            // Single hashed lookup: mutate in place if present.
            if let Some(slot) = cur.frame.borrow_mut().get_mut(name) {
                *slot = value.clone();
                return true;
            }
            match &cur.parent {
                Some(p) => cur = p,
                None => return false,
            }
        }
    }

    /// Always create/overwrite in the local frame (parameter binding).
    pub fn declare(&self, name: &str, value: Value) {
        self.frame.borrow_mut().insert(name.to_string(), value);
    }

    pub fn contains_local(&self, name: &str) -> bool {
        self.frame.borrow().contains_key(name)
    }

    /// The bindings in this frame only (not the parent chain) — the debugger's
    /// "Locals" scope for a call frame (§5.48).
    pub fn locals(&self) -> Vec<(String, Value)> {
        let mut out: Vec<(String, Value)> = self
            .frame
            .borrow()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

pub(crate) struct EnvSnapshot {
    frames: Vec<(Rc<RefCell<Frame>>, Frame)>,
    lists: Vec<(Rc<RefCell<Vec<Value>>>, Vec<Value>)>,
    dicts: Vec<(Rc<RefCell<crate::dict::DictVal>>, crate::dict::DictVal)>,
    structs: Vec<(Rc<crate::value::StructVal>, BTreeMap<String, Value>)>,
    models: Vec<(Rc<crate::value::ModelVal>, Option<Value>)>,
    tasks: Vec<(Rc<crate::value::TaskVal>, crate::value::TaskState)>,
}

impl EnvSnapshot {
    const MAX_NODES: usize = 1_000_000;

    pub(crate) fn capture<'a>(envs: impl IntoIterator<Item = &'a Env>) -> Result<Self, String> {
        let mut collector = SnapshotCollector::default();
        for env in envs {
            collector.capture_env(env)?;
        }
        Ok(Self {
            frames: collector.frames,
            lists: collector.lists,
            dicts: collector.dicts,
            structs: collector.structs,
            models: collector.models,
            tasks: collector.tasks,
        })
    }

    pub(crate) fn rollback(&self) {
        for (list, values) in &self.lists {
            *list.borrow_mut() = values.clone();
        }
        for (dict, values) in &self.dicts {
            *dict.borrow_mut() = values.clone();
        }
        for (structure, fields) in &self.structs {
            *structure.fields.borrow_mut() = fields.clone();
        }
        for (model, config) in &self.models {
            *model.config.borrow_mut() = config.clone();
        }
        for (task, state) in &self.tasks {
            *task.state.borrow_mut() = state.clone();
        }
        for (frame, values) in &self.frames {
            *frame.borrow_mut() = values.clone();
        }
    }

    pub(crate) fn counts(&self) -> (usize, usize) {
        (
            self.frames.len(),
            self.lists.len()
                + self.dicts.len()
                + self.structs.len()
                + self.models.len()
                + self.tasks.len(),
        )
    }
}

#[derive(Default)]
struct SnapshotCollector {
    nodes: usize,
    seen_frames: HashSet<usize>,
    seen_lists: HashSet<usize>,
    seen_dicts: HashSet<usize>,
    seen_structs: HashSet<usize>,
    seen_models: HashSet<usize>,
    seen_tasks: HashSet<usize>,
    frames: Vec<(Rc<RefCell<Frame>>, Frame)>,
    lists: Vec<(Rc<RefCell<Vec<Value>>>, Vec<Value>)>,
    dicts: Vec<(Rc<RefCell<crate::dict::DictVal>>, crate::dict::DictVal)>,
    structs: Vec<(Rc<crate::value::StructVal>, BTreeMap<String, Value>)>,
    models: Vec<(Rc<crate::value::ModelVal>, Option<Value>)>,
    tasks: Vec<(Rc<crate::value::TaskVal>, crate::value::TaskState)>,
}

impl SnapshotCollector {
    fn capture_env(&mut self, env: &Env) -> Result<(), String> {
        let identity = Rc::as_ptr(&env.frame) as usize;
        if !self.seen_frames.insert(identity) {
            return Ok(());
        }
        self.bump()?;
        let values = env.frame.borrow().clone();
        for value in values.values() {
            self.capture_value(value)?;
        }
        self.frames.push((env.frame.clone(), values));
        if let Some(parent) = &env.parent {
            self.capture_env(parent)?;
        }
        Ok(())
    }

    fn capture_value(&mut self, value: &Value) -> Result<(), String> {
        self.bump()?;
        match value {
            Value::List(values) => {
                let identity = Rc::as_ptr(values) as usize;
                if self.seen_lists.insert(identity) {
                    let snapshot = values.borrow().clone();
                    for value in &snapshot {
                        self.capture_value(value)?;
                    }
                    self.lists.push((values.clone(), snapshot));
                }
            }
            Value::Dict(values) => {
                let identity = Rc::as_ptr(values) as usize;
                if self.seen_dicts.insert(identity) {
                    let snapshot = values.borrow().clone();
                    let nested = snapshot
                        .entries()
                        .flat_map(|(key, value)| [key.clone(), value.clone()])
                        .collect::<Vec<_>>();
                    for value in &nested {
                        self.capture_value(value)?;
                    }
                    self.dicts.push((values.clone(), snapshot));
                }
            }
            Value::Tuple(values) => {
                for value in values.iter() {
                    self.capture_value(value)?;
                }
            }
            Value::Struct(value) => {
                let identity = Rc::as_ptr(value) as usize;
                if self.seen_structs.insert(identity) {
                    let fields = value.fields.borrow().clone();
                    for value in fields.values() {
                        self.capture_value(value)?;
                    }
                    self.structs.push((value.clone(), fields));
                }
            }
            Value::Enum(value) => {
                for value in &value.payload {
                    self.capture_value(value)?;
                }
            }
            Value::Fn(value) => {
                if let Some(captured) = &value.captured {
                    self.capture_env(captured)?;
                }
            }
            Value::Lambda(value) => self.capture_env(&value.env)?,
            Value::Bound(value) => self.capture_value(&value.recv)?,
            Value::Model(value) => {
                let identity = Rc::as_ptr(value) as usize;
                if self.seen_models.insert(identity) {
                    let config = value.config.borrow().clone();
                    if let Some(config) = &config {
                        self.capture_value(config)?;
                    }
                    self.models.push((value.clone(), config));
                }
            }
            Value::Task(value) => {
                let identity = Rc::as_ptr(value) as usize;
                if self.seen_tasks.insert(identity) {
                    let state = value.state.borrow().clone();
                    match &state {
                        crate::value::TaskState::Pending { env, .. } => self.capture_env(env)?,
                        crate::value::TaskState::Complete(value)
                        | crate::value::TaskState::Failed(value) => {
                            self.capture_value(value)?;
                        }
                        crate::value::TaskState::Running => {
                            return Err(
                                "retry rollback cannot snapshot reachable running task work"
                                    .to_string(),
                            );
                        }
                        crate::value::TaskState::Cancelled => {}
                    }
                    self.tasks.push((value.clone(), state));
                }
            }
            Value::Agent(value) => {
                for tool in &value.dynamic_tools {
                    self.capture_value(tool)?;
                }
            }
            Value::Code(value) => {
                self.capture_env(&value.captured)?;
                for tool in &value.tools {
                    self.capture_value(tool)?;
                }
            }
            Value::Error(value) => {
                for evidence in &value.evidence {
                    self.capture_value(evidence)?;
                }
            }
            Value::Decorated(value) => {
                self.capture_value(&value.inner)?;
                self.capture_value(&value.decorator)?;
                for argument in &value.dec_args {
                    self.capture_value(argument)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn bump(&mut self) -> Result<(), String> {
        self.nodes = self
            .nodes
            .checked_add(1)
            .ok_or_else(|| "retry snapshot node count overflowed".to_string())?;
        if self.nodes > EnvSnapshot::MAX_NODES {
            return Err(format!(
                "retry snapshot exceeds the {}-node limit",
                EnvSnapshot::MAX_NODES
            ));
        }
        Ok(())
    }
}

impl Default for Env {
    fn default() -> Self {
        Env::new()
    }
}
