//! Extern dispatch: `ported def` bodies and bridge-exposed functions.
//!
//! A declarative `bridge` (§5.10) runs its REAL foreign implementation — Python,
//! TypeScript, or C — via [`crate::interop`] (`call_bridge`), then re-validates
//! the result with the caller's `ensure`/`check`. Only when a def is *not* a
//! bridge (a plain `ported def`), or the foreign toolchain is absent in a
//! non-strict run, do we fall back: a small set of well-known numeric kernels,
//! else `engine::synthesize_result` (journaled as a boundary crossing, never a
//! silent no-op).

use std::rc::Rc;

use sema_core::ast::FnDef;

use crate::engine;
use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::Value;

pub fn call_native(
    interp: &mut Interp,
    ctx: &Ctx,
    name: &str,
    params: &[Value],
    def: &Rc<FnDef>,
) -> ExecResult<Value> {
    interp.journal.record(
        "extern.call",
        &[
            ("fn", name.to_string()),
            ("arity", params.len().to_string()),
        ],
    );

    // Real cross-language execution for declarative `bridge` blocks: run the
    // actual Python / TypeScript / C behind the boundary (§5.10/§5.44). Returns
    // None when this def is a plain `ported def` or the foreign toolchain is
    // absent (non-strict) — then we fall back to the kernels / synthesis below.
    if let Some(res) = interp.call_bridge(ctx, name, params, def) {
        return res;
    }

    // Deterministic kernels for the few numeric bridge shapes the corpus uses
    // when no live foreign backend is available.
    if let Some(v) = builtin_kernel(name, params) {
        return Ok(v);
    }

    engine::synthesize_result(interp, ctx, def)
}

/// Deterministic real implementations for the small set of bridge kernels the
/// examples exercise numerically.
fn builtin_kernel(name: &str, params: &[Value]) -> Option<Value> {
    match name {
        "cosine_distance" => {
            let (a, b) = (as_vec(params.get(0)?), as_vec(params.get(1)?));
            let dot: f64 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
            let na: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt();
            let nb: f64 = b.iter().map(|x| x * x).sum::<f64>().sqrt();
            let cos = if na > 0.0 && nb > 0.0 {
                dot / (na * nb)
            } else {
                0.0
            };
            Some(Value::Float((1.0 - cos).clamp(0.0, 2.0)))
        }
        "haversine_km" => {
            let f = |i: usize| params.get(i).and_then(Value::as_f64).unwrap_or(0.0);
            let (lat1, lon1, lat2, lon2) = (f(0), f(1), f(2), f(3));
            let r = 6371.0_f64; // mean Earth radius (km)
            let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
            let dphi = (lat2 - lat1).to_radians();
            let dlmb = (lon2 - lon1).to_radians();
            let a = (dphi / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dlmb / 2.0).sin().powi(2);
            Some(Value::Float(2.0 * r * a.sqrt().asin()))
        }
        "normalize_title" => {
            let raw = params.first().map(|v| v.display()).unwrap_or_default();
            Some(Value::str(
                raw.split_whitespace().collect::<Vec<_>>().join(" "),
            ))
        }
        "trapezoid_profile" => {
            // Minimal nonnegative motion time-profile: [0, cruise, 0].
            let dist = params.first().and_then(Value::as_f64).unwrap_or(0.0).abs();
            let vmax = params
                .get(1)
                .and_then(Value::as_f64)
                .unwrap_or(1.0)
                .abs()
                .max(1.0);
            Some(Value::list(vec![
                Value::Float(0.0),
                Value::Float(dist / vmax),
                Value::Float(0.0),
            ]))
        }
        _ => None,
    }
}

fn as_vec(v: &Value) -> Vec<f64> {
    match v {
        Value::Embedding(e) => (**e).clone(),
        Value::List(items) => items.borrow().iter().filter_map(|x| x.as_f64()).collect(),
        _ => Vec::new(),
    }
}
