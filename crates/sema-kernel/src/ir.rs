//! The kernel IR: a straight-line, typed f64 expression DAG.
//!
//! There are no blocks, no phis and no mutation — every node is a pure f64
//! value computed from earlier nodes (the equation language has no
//! conditional, so control flow never arises). Node order is evaluation
//! order; both backends walk `nodes` front to back, so the JIT and the IR
//! interpreter perform exactly the interpreter's operations.

use std::fmt::Write as _;

use sema_math::native::{LaneParam, ResultShape};
use sha2::{Digest, Sha256};

pub type NodeId = u32;

/// A library function called through its Rust function pointer — the very
/// pointer the equation interpreter calls, so results agree bit-for-bit.
#[derive(Clone, Copy, Debug)]
pub struct Fn1 {
    pub name: &'static str,
    pub f: fn(f64) -> f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Fn2 {
    pub name: &'static str,
    pub f: fn(f64, f64) -> f64,
}

/// One IR operation. `Sqrt`/`Abs`/`Floor`/`Ceil`/`Trunc`/`Nearest` are exact
/// IEEE-754 operations (correctly rounded / exact by definition) and lower to
/// native instructions; every other library function is a `Call*`.
#[derive(Clone, Copy, Debug)]
pub enum Node {
    Const(f64),
    /// The `n`-th scalar parameter.
    Scalar(u32),
    /// Element `index` of the `vector`-th vector parameter.
    Elem {
        vector: u32,
        index: u32,
    },
    Neg(NodeId),
    Add(NodeId, NodeId),
    Sub(NodeId, NodeId),
    Mul(NodeId, NodeId),
    Div(NodeId, NodeId),
    Sqrt(NodeId),
    Abs(NodeId),
    Floor(NodeId),
    Ceil(NodeId),
    Trunc(NodeId),
    /// Round half to even (`round` in the f64 lane).
    Nearest(NodeId),
    Call1(Fn1, NodeId),
    Call2(Fn2, NodeId, NodeId),
}

impl Node {
    /// Operand ids, in order.
    pub fn operands(&self) -> [Option<NodeId>; 2] {
        match *self {
            Node::Const(_) | Node::Scalar(_) | Node::Elem { .. } => [None, None],
            Node::Neg(a)
            | Node::Sqrt(a)
            | Node::Abs(a)
            | Node::Floor(a)
            | Node::Ceil(a)
            | Node::Trunc(a)
            | Node::Nearest(a)
            | Node::Call1(_, a) => [Some(a), None],
            Node::Add(a, b)
            | Node::Sub(a, b)
            | Node::Mul(a, b)
            | Node::Div(a, b)
            | Node::Call2(_, a, b) => [Some(a), Some(b)],
        }
    }

    fn remap(self, map: &[NodeId]) -> Node {
        let m = |id: NodeId| map[id as usize];
        match self {
            Node::Const(_) | Node::Scalar(_) | Node::Elem { .. } => self,
            Node::Neg(a) => Node::Neg(m(a)),
            Node::Add(a, b) => Node::Add(m(a), m(b)),
            Node::Sub(a, b) => Node::Sub(m(a), m(b)),
            Node::Mul(a, b) => Node::Mul(m(a), m(b)),
            Node::Div(a, b) => Node::Div(m(a), m(b)),
            Node::Sqrt(a) => Node::Sqrt(m(a)),
            Node::Abs(a) => Node::Abs(m(a)),
            Node::Floor(a) => Node::Floor(m(a)),
            Node::Ceil(a) => Node::Ceil(m(a)),
            Node::Trunc(a) => Node::Trunc(m(a)),
            Node::Nearest(a) => Node::Nearest(m(a)),
            Node::Call1(f, a) => Node::Call1(f, m(a)),
            Node::Call2(f, a, b) => Node::Call2(f, m(a), m(b)),
        }
    }

    /// Canonical text, used for hash-consing and the semantic hash. Constants
    /// are keyed by their bit pattern, functions by canonical name.
    pub fn key(&self) -> String {
        match *self {
            Node::Const(x) => format!("c{:016x}", x.to_bits()),
            Node::Scalar(i) => format!("s{i}"),
            Node::Elem { vector, index } => format!("e{vector}.{index}"),
            Node::Neg(a) => format!("neg {a}"),
            Node::Add(a, b) => format!("add {a} {b}"),
            Node::Sub(a, b) => format!("sub {a} {b}"),
            Node::Mul(a, b) => format!("mul {a} {b}"),
            Node::Div(a, b) => format!("div {a} {b}"),
            Node::Sqrt(a) => format!("sqrt {a}"),
            Node::Abs(a) => format!("abs {a}"),
            Node::Floor(a) => format!("floor {a}"),
            Node::Ceil(a) => format!("ceil {a}"),
            Node::Trunc(a) => format!("trunc {a}"),
            Node::Nearest(a) => format!("nearest {a}"),
            Node::Call1(f, a) => format!("call1 {} {a}", f.name),
            Node::Call2(f, a, b) => format!("call2 {} {a} {b}", f.name),
        }
    }
}

/// A lowered, checked kernel: what both backends execute.
#[derive(Clone, Debug)]
pub struct Program {
    /// Source equation name (diagnostics only; not part of the hash).
    pub name: String,
    pub params: Vec<LaneParam>,
    pub scalar_count: usize,
    /// One past the largest constant index read from each vector parameter
    /// (including reads in unused definitions — the interpreter evaluates
    /// them and would fail on a short vector).
    pub min_vector_lens: Vec<usize>,
    pub nodes: Vec<Node>,
    pub outputs: Vec<NodeId>,
    pub shape: ResultShape,
}

impl Program {
    /// Drop nodes no output depends on and renumber. Every node is a pure,
    /// total f64 operation in the f64 lane, so removing an unused one cannot
    /// change any result.
    pub fn prune(mut self) -> Program {
        let mut live = vec![false; self.nodes.len()];
        for &out in &self.outputs {
            live[out as usize] = true;
        }
        for i in (0..self.nodes.len()).rev() {
            if live[i] {
                for op in self.nodes[i].operands().into_iter().flatten() {
                    live[op as usize] = true;
                }
            }
        }
        let mut map = vec![0; self.nodes.len()];
        let mut nodes = Vec::with_capacity(self.nodes.len());
        for (i, node) in self.nodes.iter().enumerate() {
            if live[i] {
                map[i] = nodes.len() as NodeId;
                nodes.push(node.remap(&map));
            }
        }
        self.outputs = self.outputs.iter().map(|o| map[*o as usize]).collect();
        self.nodes = nodes;
        self
    }

    /// SHA-256 over the canonical program text (signature lanes, vector
    /// bounds, result shape, nodes, outputs). Two equations with the same
    /// semantics share one compiled kernel; the name is deliberately excluded.
    pub fn semantic_hash(&self) -> String {
        let mut text = String::from("sema-kernel/1\n");
        for p in &self.params {
            text.push_str(match p {
                LaneParam::Scalar => "p f64\n",
                LaneParam::Vector => "p vec\n",
            });
        }
        let _ = writeln!(text, "min {:?}", self.min_vector_lens);
        let _ = writeln!(text, "shape {:?}", self.shape);
        for node in &self.nodes {
            text.push_str(&node.key());
            text.push('\n');
        }
        let _ = writeln!(text, "out {:?}", self.outputs);
        let digest = Sha256::digest(text.as_bytes());
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }
}
