//! The IR interpreter: the explicit `SEMA_KERNEL_BACKEND=interp` backend and
//! the backend of hosts without a Cranelift ISA. It is never a fallback for a
//! failed compilation. It evaluates the same nodes in the same order with the
//! same IEEE operations and function pointers as the JIT.

use crate::ir::{Node, Program};

pub(crate) fn run(program: &Program, scalars: &[f64], vectors: &[&[f64]], out: &mut [f64]) {
    let mut values: Vec<f64> = Vec::with_capacity(program.nodes.len());
    for node in &program.nodes {
        let v = |id: u32| values[id as usize];
        let value = match *node {
            Node::Const(x) => x,
            Node::Scalar(i) => scalars[i as usize],
            Node::Elem { vector, index } => vectors[vector as usize][index as usize],
            Node::Neg(a) => -v(a),
            Node::Add(x, y) => v(x) + v(y),
            Node::Sub(x, y) => v(x) - v(y),
            Node::Mul(x, y) => v(x) * v(y),
            Node::Div(x, y) => v(x) / v(y),
            Node::Sqrt(a) => v(a).sqrt(),
            Node::Abs(a) => v(a).abs(),
            Node::Floor(a) => v(a).floor(),
            Node::Ceil(a) => v(a).ceil(),
            Node::Trunc(a) => v(a).trunc(),
            Node::Nearest(a) => v(a).round_ties_even(),
            Node::Call1(f, a) => (f.f)(v(a)),
            Node::Call2(f, x, y) => (f.f)(v(x), v(y)),
        };
        values.push(value);
    }
    for (slot, &id) in program.outputs.iter().enumerate() {
        out[slot] = values[id as usize];
    }
}
