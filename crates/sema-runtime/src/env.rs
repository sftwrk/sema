//! Lexical scopes: a chain of Rc'd frames. Function calls get one local frame
//! whose parent is the defining module's frame (Python-style function scope).
//!
//! Variable lookup is the tree-walker's hottest path, so frames use a fast
//! FNV-style hasher (`FxBuildHasher`) instead of the std SipHash — short
//! identifier keys hash in a few multiplies rather than SipHash's setup, which
//! is a large win in tight loops. Determinism is unaffected (iteration order is
//! never observed; all dict/JSON output uses BTreeMap).

use std::cell::RefCell;
use std::collections::HashMap;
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

impl Default for Env {
    fn default() -> Self {
        Env::new()
    }
}
