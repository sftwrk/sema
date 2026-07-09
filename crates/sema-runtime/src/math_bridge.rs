//! Bridge between the runtime `Value` world and the `sema-math` equation engine
//! (LANGUAGE §5.28). Converts numeric values across the boundary, runs
//! `equation` calls and inline `equation:` blocks, and flows `:=` bindings back
//! into the runtime scope.

use std::rc::Rc;

use sema_core::math_ast::{EqItem, EqItemKind, EquationDef, MathExpr, MathKind};
use sema_math::{EvalCtx, ItemOutcome, MathValue};

use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::*;

/// Runtime value -> math value (numeric shapes only; anything else is None).
pub fn to_math(v: &Value) -> Option<MathValue> {
    match v {
        Value::Int(i) => Some(MathValue::Int(*i)),
        Value::Float(f) => Some(MathValue::Num(*f)),
        Value::Bool(b) => Some(MathValue::Bool(*b)),
        Value::Sim(s) => Some(MathValue::Num(*s)),
        Value::Duration(d) => Some(MathValue::Num(*d)),
        Value::List(items) => {
            let mut out = Vec::new();
            for it in items.borrow().iter() {
                out.push(to_math(it)?);
            }
            Some(MathValue::List(out))
        }
        Value::Tuple(items) => {
            let mut out = Vec::new();
            for it in items.iter() {
                out.push(to_math(it)?);
            }
            Some(MathValue::Tuple(out))
        }
        Value::Embedding(v) => Some(MathValue::Vector((**v).clone())),
        // Native tensors bridge to the equation engine as vectors/matrices.
        Value::Tensor(t) => match t.shape.as_slice() {
            [] | [_] => Some(MathValue::Vector(t.data.clone())),
            [r, c] => Some(MathValue::Matrix { rows: *r, cols: *c, data: t.data.clone() }),
            _ => None,
        },
        _ => None,
    }
}

/// Math value -> runtime value. `Approx` unwraps to its inner value (the
/// provenance is journaled, not carried into the runtime types).
pub fn from_math(v: MathValue) -> Value {
    match v {
        MathValue::Int(i) => Value::Int(i),
        MathValue::Num(n) => Value::Float(n),
        MathValue::Bool(b) => Value::Bool(b),
        // Equation-engine vectors/matrices return as native tensors (§5.32).
        MathValue::Vector(xs) => crate::tensor::tensor(vec![xs.len()], xs),
        MathValue::Matrix { rows, cols, data } => crate::tensor::tensor(vec![rows, cols], data),
        MathValue::List(items) | MathValue::Set(items) => {
            Value::list(items.into_iter().map(from_math).collect())
        }
        MathValue::Tuple(items) => Value::tuple(items.into_iter().map(from_math).collect()),
        MathValue::Approx { value, .. } => from_math(*value),
        // Symbolic results cross the boundary as their rendered form (§5.31).
        MathValue::Sym(_) => Value::str(v.display()),
        MathValue::Func(_) => Value::None,
    }
}

impl Interp {
    /// Build a math context with every program equation registered.
    fn math_ctx(&self) -> EvalCtx {
        let mut ctx = EvalCtx::new();
        for eq in &self.equations {
            ctx.register(eq);
        }
        ctx
    }

    /// Call an `equation` as a function (Value::Equation call site).
    pub fn call_equation(&mut self, def: &Rc<EquationDef>, args: Vec<Value>, span: sema_core::span::Span) -> ExecResult<Value> {
        let ctx = &self.ctx(&self.pkg.clone());
        let _ = ctx;
        let margs: Vec<MathValue> = args
            .iter()
            .map(to_math)
            .collect::<Option<_>>()
            .ok_or_else(|| Flow::Error(RtError::new("TypeError", "equation arguments must be numeric (scalars, vectors, matrices)")))?;
        let mut mctx = self.math_ctx();
        self.journal.record("equation.call", &[("fn", def.name.clone())]);
        match mctx.call(&def.name, margs) {
            Ok(v) => Ok(from_math(v)),
            Err(e) => Err(Flow::Error(RtError::new("MathError", format!("{e} [{}]", self.locate(&self.pkg, span))))),
        }
    }

    /// Execute an inline `equation:` block: seed referenced numeric runtime
    /// vars, run each item, and flow `:=` bindings back into the runtime scope.
    pub fn run_equation_block(&mut self, ctx: &Ctx, items: &[EqItem]) -> ExecResult<()> {
        let mut mctx = self.math_ctx();
        // Seed numeric runtime variables that the block references.
        let mut names = Vec::new();
        for it in items {
            collect_item_names(it, &mut names);
        }
        names.sort();
        names.dedup();
        for n in &names {
            if let Some(v) = ctx.env.get(n) {
                if let Some(mv) = to_math(&v) {
                    mctx.set_var(n, mv);
                }
            }
        }
        for it in items {
            let outcome = mctx
                .run_item(it)
                .map_err(|e| Flow::Error(RtError::new("MathError", format!("{e}"))))?;
            if let ItemOutcome::Bound(name, val) = outcome {
                // `name := expr` flows outward into the runtime scope.
                if !matches!(val, MathValue::Bool(_)) || name_is_value_binding(it) {
                    ctx.env.set(&name, from_math(val));
                }
            }
        }
        self.journal.record("equation.block", &[("bindings", names.join(","))]);
        Ok(())
    }
}

// (the runtime never re-exports Block through this module)

/// A `Define` with no params binds a value (vs. a local function definition).
fn name_is_value_binding(it: &EqItem) -> bool {
    matches!(&it.kind, EqItemKind::Define { params: None, .. })
}

fn collect_item_names(it: &EqItem, out: &mut Vec<String>) {
    match &it.kind {
        EqItemKind::Define { expr, .. } | EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
            collect_expr_names(expr, out)
        }
    }
}

fn collect_expr_names(e: &MathExpr, out: &mut Vec<String>) {
    match &e.kind {
        MathKind::Name(n) => out.push(n.clone()),
        MathKind::Attr { obj, .. } => collect_expr_names(obj, out),
        MathKind::Index { obj, index } => {
            collect_expr_names(obj, out);
            collect_expr_names(index, out);
        }
        MathKind::Unary { expr, .. } => collect_expr_names(expr, out),
        MathKind::Binary { left, right, .. } => {
            collect_expr_names(left, out);
            collect_expr_names(right, out);
        }
        MathKind::Abs(x) | MathKind::Transpose(x) | MathKind::Factorial(x) => collect_expr_names(x, out),
        MathKind::Norm { expr, .. } => collect_expr_names(expr, out),
        MathKind::Inner(a, b) => {
            collect_expr_names(a, out);
            collect_expr_names(b, out);
        }
        MathKind::Call { func, args } => {
            collect_expr_names(func, out);
            for a in args {
                collect_expr_names(a, out);
            }
        }
        MathKind::List(items) | MathKind::Tuple(items) | MathKind::SetLit(items) => {
            for it in items {
                collect_expr_names(it, out);
            }
        }
        MathKind::BigOp { binder, body, .. } => {
            collect_expr_names(&binder.domain, out);
            collect_expr_names(body, out);
        }
        MathKind::SetBuilder { binder, pred } => {
            collect_expr_names(&binder.domain, out);
            collect_expr_names(pred, out);
        }
        MathKind::Quant { binder, pred, .. } => {
            collect_expr_names(&binder.domain, out);
            collect_expr_names(pred, out);
        }
        MathKind::Integral { lo, hi, body, .. } => {
            collect_expr_names(lo, out);
            collect_expr_names(hi, out);
            collect_expr_names(body, out);
        }
        MathKind::Limit { to, body, .. } => {
            collect_expr_names(to, out);
            collect_expr_names(body, out);
        }
        MathKind::Opt { binder, body, constraints, .. } => {
            if let Some(b) = binder {
                collect_expr_names(&b.domain, out);
            }
            collect_expr_names(body, out);
            for c in constraints {
                collect_expr_names(c, out);
            }
        }
        MathKind::Diff { target, .. } => collect_expr_names(target, out),
        MathKind::Range { lo, hi } | MathKind::Interval { lo, hi } => {
            collect_expr_names(lo, out);
            collect_expr_names(hi, out);
        }
        _ => {}
    }
}

