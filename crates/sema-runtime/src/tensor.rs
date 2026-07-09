//! Native n-dimensional tensors (LANGUAGE §5.32): a CPU dense-f64 backend with
//! NumPy/PyTorch-shaped elementwise ops, scalar broadcasting, matmul, reductions
//! and elementwise math — with dimension safety (mismatched shapes are a typed
//! `ShapeError`, never a silent misalignment). The representation is behind
//! `Value::Tensor`; a GPU/accelerated backend (candle/wgpu) swaps in under the
//! same ops (RUNTIME §2.2 discipline).

use std::rc::Rc;

use sema_core::ast::BinOp;
use sema_core::span::Span;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::*;

pub fn tensor(shape: Vec<usize>, data: Vec<f64>) -> Value {
    Value::Tensor(Rc::new(TensorVal { shape, data }))
}

/// Build a tensor from a (possibly nested) list/number value, inferring shape.
/// Idempotent: a value that is already a tensor is returned unchanged.
pub fn from_value(v: &Value) -> Option<Value> {
    if matches!(v, Value::Tensor(_)) {
        return Some(v.clone());
    }
    let mut shape = Vec::new();
    let mut data = Vec::new();
    if !flatten_into(v, &mut shape, &mut data, 0) {
        return None;
    }
    Some(tensor(shape, data))
}

fn flatten_into(v: &Value, shape: &mut Vec<usize>, data: &mut Vec<f64>, depth: usize) -> bool {
    match v {
        Value::List(items) => {
            let items = items.borrow();
            if shape.len() == depth {
                shape.push(items.len());
            } else if shape[depth] != items.len() {
                return false; // ragged → not a valid tensor
            }
            for it in items.iter() {
                if !flatten_into(it, shape, data, depth + 1) {
                    return false;
                }
            }
            true
        }
        Value::Tuple(items) => {
            if shape.len() == depth {
                shape.push(items.len());
            } else if shape[depth] != items.len() {
                return false;
            }
            for it in items.iter() {
                if !flatten_into(it, shape, data, depth + 1) {
                    return false;
                }
            }
            true
        }
        Value::Embedding(e) => {
            if shape.len() == depth {
                shape.push(e.len());
            } else if shape[depth] != e.len() {
                return false;
            }
            data.extend(e.iter());
            true
        }
        other => match other.as_f64() {
            Some(n) => {
                data.push(n);
                true
            }
            None => false,
        },
    }
}

impl Interp {
    /// Elementwise `+ - * /` on tensors with scalar broadcasting and strict
    /// shape checking (§5.32). Returns None if neither operand is a tensor.
    pub fn tensor_binop(&self, op: BinOp, l: &Value, r: &Value, ctx: &Ctx, span: Span) -> Option<ExecResult<Value>> {
        let l_t = matches!(l, Value::Tensor(_));
        let r_t = matches!(r, Value::Tensor(_));
        if !l_t && !r_t {
            return None;
        }
        let f: fn(f64, f64) -> f64 = match op {
            BinOp::Add => |a, b| a + b,
            BinOp::Sub => |a, b| a - b,
            BinOp::Mul => |a, b| a * b,
            BinOp::Div => |a, b| a / b,
            BinOp::Mod => |a, b| a % b,
            BinOp::Pow => |a, b| a.powf(b),
            _ => return None,
        };
        // Scalar broadcasting.
        if let (Value::Tensor(t), Some(s)) = (l, r.as_f64()) {
            let out: Vec<f64> = t.data.iter().map(|x| f(*x, s)).collect();
            return Some(Ok(tensor(t.shape.clone(), out)));
        }
        if let (Some(s), Value::Tensor(t)) = (l.as_f64(), r) {
            let out: Vec<f64> = t.data.iter().map(|x| f(s, *x)).collect();
            return Some(Ok(tensor(t.shape.clone(), out)));
        }
        // Tensor ⊕ tensor: shapes must match exactly.
        if let (Value::Tensor(a), Value::Tensor(b)) = (l, r) {
            if a.shape != b.shape {
                return Some(self.err_at(
                    ctx,
                    span,
                    "ShapeError",
                    &format!(
                        "cannot elementwise-{} tensors of shape {} and {} — dimensions do not match",
                        op_word(op),
                        a.shape_str(),
                        b.shape_str()
                    ),
                ));
            }
            let out: Vec<f64> = a.data.iter().zip(b.data.iter()).map(|(x, y)| f(*x, *y)).collect();
            return Some(Ok(tensor(a.shape.clone(), out)));
        }
        // Tensor combined with a non-numeric, non-tensor operand.
        Some(self.err_at(ctx, span, "TypeError", "tensor operator requires a tensor or scalar operand"))
    }

    /// `matmul(a, b)` — 2-D matrix product (or matrix·vector), shape-checked.
    pub fn tensor_matmul(&self, ctx: &Ctx, a: &Value, b: &Value, span: Span) -> ExecResult<Value> {
        let (Some(at), Some(bt)) = (as_tensor(a), as_tensor(b)) else {
            return self.err_at(ctx, span, "TypeError", "matmul expects two tensors");
        };
        match (at.shape.as_slice(), bt.shape.as_slice()) {
            ([m, k], [k2, n]) => {
                if k != k2 {
                    return self.err_at(ctx, span, "ShapeError", &format!(
                        "matmul: inner dimensions disagree — [{m}, {k}] x [{k2}, {n}] (transpose one operand?)"
                    ));
                }
                let (m, k, n) = (*m, *k, *n);
                let mut out = vec![0.0; m * n];
                for i in 0..m {
                    for j in 0..n {
                        out[i * n + j] = (0..k).map(|p| at.data[i * k + p] * bt.data[p * n + j]).sum();
                    }
                }
                Ok(tensor(vec![m, n], out))
            }
            ([m, k], [k2]) => {
                if k != k2 {
                    return self.err_at(ctx, span, "ShapeError", &format!(
                        "matmul: matrix cols {k} ≠ vector len {k2}"
                    ));
                }
                let (m, k) = (*m, *k);
                let out: Vec<f64> = (0..m).map(|i| (0..k).map(|p| at.data[i * k + p] * bt.data[p]).sum()).collect();
                Ok(tensor(vec![m], out))
            }
            (sa, sb) => self.err_at(ctx, span, "ShapeError", &format!(
                "matmul supports 2-D (and matrix·vector) only; got ranks {} and {}",
                sa.len(), sb.len()
            )),
        }
    }

    /// Apply an elementwise unary math function to a tensor or scalar.
    pub fn tensor_map(&self, v: &Value, f: fn(f64) -> f64) -> Option<Value> {
        match v {
            Value::Tensor(t) => Some(tensor(t.shape.clone(), t.data.iter().map(|x| f(*x)).collect())),
            other => other.as_f64().map(|x| Value::Float(f(x))),
        }
    }
}

pub fn as_tensor(v: &Value) -> Option<Rc<TensorVal>> {
    match v {
        Value::Tensor(t) => Some(t.clone()),
        Value::Embedding(e) => Some(Rc::new(TensorVal { shape: vec![e.len()], data: (**e).clone() })),
        Value::List(_) | Value::Tuple(_) => match from_value(v) {
            Some(Value::Tensor(t)) => Some(t),
            _ => None,
        },
        other => other.as_f64().map(|n| Rc::new(TensorVal { shape: vec![], data: vec![n] })),
    }
}

fn op_word(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "subtract",
        BinOp::Mul => "multiply",
        BinOp::Div => "divide",
        _ => "combine",
    }
}
