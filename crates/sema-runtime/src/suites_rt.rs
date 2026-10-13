//! Runtime for three previously-partial suite constructs (§5.9/§5.12/§5.16):
//!
//! - **monitor** — a conformal test martingale over a monitored function's
//!   output; when it crosses the Ville threshold the `on drifted:` block runs,
//!   and an unscoreable observation runs `on undecided:`.
//! - **protocol** — a session-type state machine; `protocol.open/step/state/can`
//!   check that each transition is declared (illegal → `ProtocolViolation`).
//! - **collector** — the `|>` tap buffers values per field (mode + ring
//!   retention) and `flush_collectors` writes them to `.sema/collectors/`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use sema_core::ast::*;
use sema_core::span::Span;

use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::{StructVal, Value};

// ---------------------------------------------------------------------------
// State held on the Interp (see interp.rs fields).
// ---------------------------------------------------------------------------

/// One monitored function's live conformal test martingale (§5.9).
#[derive(Default)]
pub struct MonitorRun {
    pub scores: Vec<f64>, // past nonconformity scores (the exchangeability reference)
    pub m: f64,           // martingale value (starts at 1.0 after warmup)
    pub fired: bool,      // whether `on drifted:` has already run
    /// Running mean of an embedding channel; its score is the distance to it.
    pub centroid: Vec<f64>,
    pub seen: usize,
}

/// A declared session-type protocol: a state machine (§5.12).
pub struct ProtocolDef {
    pub initial: String,
    pub transitions: BTreeMap<String, BTreeSet<String>>,
}

/// One collector field's buffer (§5.16).
pub struct CollectorField {
    pub mode: CollectorMode,
    pub retention: Option<Retention>,
    /// Taps a `limit(N)` retention refused because the buffer was full.
    pub dropped: usize,
    pub values: Vec<Value>,
}

/// A declared collector: its fields. The only export is `export local`
/// (the run-end JSON artifact), so there is no destination to carry.
pub struct CollectorState {
    pub fields: BTreeMap<String, CollectorField>,
}

const WARMUP: usize = 5;
const EPSILON: f64 = 0.5; // power-martingale betting parameter

impl Interp {
    // === registration (called from the loader) ==============================

    /// Register a `collector` declaration: each field's parsed `mode` /
    /// `retention` (§5.16) and the collector-level `export local`.
    pub(crate) fn register_collector(&mut self, decl: &SuiteDecl, _module: &str) {
        let mut fields = BTreeMap::new();
        for stmt in &decl.body {
            match &stmt.kind {
                StmtKind::Field(f) => {
                    let spec = f.collect.unwrap_or(CollectorSpec {
                        mode: None,
                        retention: None,
                    });
                    fields.insert(
                        f.name.clone(),
                        CollectorField {
                            mode: spec.mode.unwrap_or(CollectorMode::Series),
                            retention: spec.retention,
                            dropped: 0,
                            values: Vec::new(),
                        },
                    );
                }
                _ => {}
            }
        }
        self.collectors
            .insert(decl.name.clone(), CollectorState { fields });
    }

    /// Register a `protocol` declaration: build the transition state machine from
    /// its `transition` lines (`from: Payload -> to1 | to2`).
    pub(crate) fn register_protocol(&mut self, decl: &SuiteDecl) {
        let mut transitions: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut initial: Option<String> = None;
        for stmt in &decl.body {
            if let StmtKind::Directive {
                name, args, kwargs, ..
            } = &stmt.kind
            {
                if name != &Directive::Transition {
                    continue;
                }
                let from = args.first().and_then(name_of);
                let tos: Vec<String> = kwargs
                    .iter()
                    .filter(|(k, _)| k == "to")
                    .filter_map(|(_, e)| name_of(e))
                    .collect();
                if let Some(from) = from {
                    if initial.is_none() {
                        initial = Some(from.clone());
                    }
                    transitions.entry(from).or_default().extend(tos);
                }
            }
        }
        self.protocols.insert(
            decl.name.clone(),
            ProtocolDef {
                initial: initial.unwrap_or_default(),
                transitions,
            },
        );
    }

    // === collector: tap buffering + export ==================================

    /// Buffer a tapped value into `Collector.field`, honoring its mode and
    /// retention: `set` skips a value equal to a recorded one, `last` keeps
    /// only the newest, `ring(N)` evicts the oldest past N, and `limit(N)`
    /// refuses taps once N are held (counted in the export's `dropped`).
    pub(crate) fn collect_tap(&mut self, collector: &str, field: &str, v: &Value) {
        let Some(cf) = self
            .collectors
            .get_mut(collector)
            .and_then(|cs| cs.fields.get_mut(field))
        else {
            return;
        };
        match cf.mode {
            CollectorMode::Set if cf.values.iter().any(|x| x.eq_val(v)) => return,
            CollectorMode::Last => cf.values.clear(),
            _ => {}
        }
        match cf.retention {
            Some(Retention::Limit(cap)) if cf.values.len() as u64 >= cap => {
                cf.dropped += 1;
                return;
            }
            _ => {}
        }
        cf.values.push(v.clone());
        if let Some(Retention::Ring(cap)) = cf.retention {
            let cap = usize::try_from(cap).unwrap_or(usize::MAX);
            if cf.values.len() > cap {
                let overflow = cf.values.len() - cap;
                cf.values.drain(0..overflow);
            }
        }
    }

    /// Write each collector's buffered data to `.sema/collectors/<name>.json`
    /// (a real, inspectable artifact) at run end — the `export local` sink, and
    /// the only one implemented (§5.16, D152).
    pub(crate) fn flush_collectors(&mut self) {
        if self.collectors.is_empty() {
            return;
        }
        let dir = self.root.join(".sema/collectors");
        let _ = std::fs::create_dir_all(&dir);
        for (name, cs) in &self.collectors {
            let mut fields = BTreeMap::new();
            for (fname, cf) in &cs.fields {
                let field = BTreeMap::from([
                    ("mode".to_string(), Value::str(cf.mode.as_str())),
                    ("dropped".to_string(), Value::Int(cf.dropped as i64)),
                    ("count".to_string(), Value::Int(cf.values.len() as i64)),
                    ("values".to_string(), Value::list(cf.values.clone())),
                ]);
                fields.insert(fname.clone(), Value::dict(field));
            }
            let document = Value::dict(BTreeMap::from([
                ("collector".to_string(), Value::str(name)),
                ("export".to_string(), Value::str("local")),
                ("fields".to_string(), Value::dict(fields)),
            ]));
            let doc = match crate::json::try_to_json(&document) {
                Ok(encoded) => encoded,
                Err(error) => {
                    self.journal.record(
                        "collector.export_failed",
                        &[("collector", name.clone()), ("error", error.to_string())],
                    );
                    continue;
                }
            };
            if let Err(error) = std::fs::write(dir.join(format!("{name}.json")), doc) {
                self.journal.record(
                    "collector.export_failed",
                    &[("collector", name.clone()), ("error", error.to_string())],
                );
                continue;
            }
            self.journal.record(
                "collector.export",
                &[("collector", name.clone()), ("dest", "local".to_string())],
            );
        }
    }

    // === monitor: conformal test martingale =================================

    /// Observe a monitored call (§5.9). Each `capture` channel is evaluated in
    /// the call's scope with `result` bound (a bare name, at any depth, that is
    /// a result field and bound nowhere else abbreviates `result.<name>`; one
    /// that is both is a `MonitorError`); without `capture` the whole
    /// result is the one channel. Every channel keeps its own conformal test
    /// martingale at `alpha / channels` (a union bound, so the monitor's
    /// false-alarm rate stays ≤ alpha). An absent (`None`) channel value makes
    /// the observation undecided; a value with no scalar score (a struct, a
    /// dict) is a typed `MonitorError` rather than a silent "undecided".
    pub(crate) fn run_monitors(
        &mut self,
        fn_name: &str,
        declaration: u32,
        result: &Value,
        call: &Ctx,
    ) -> ExecResult<()> {
        let Some(names) = self
            .monitors
            .get(&call.module)
            .and_then(|targets| targets.get(&declaration))
            .cloned()
        else {
            return Ok(());
        };
        for m in names {
            let policies_before = self.policies.len();
            if let Some(module) = self.monitor_suites.get(&m).map(|info| &info.module) {
                if let Some(attached) = self.module_policies.get(module) {
                    self.policies.extend(attached.iter().cloned());
                }
            }
            let observed = (|| {
                self.journal.record(
                    "monitor.observe",
                    &[
                        ("monitor", m.clone()),
                        ("fn", format!("{}::{fn_name}", call.module)),
                    ],
                );
                let alpha = self.monitor_alpha(&m);
                let channels = self.monitor_channels(&m, result, call)?;
                let k = channels.len().max(1) as f64;
                let mut undecided = false;
                let mut drifted = false;
                for (index, (label, value)) in channels.into_iter().enumerate() {
                    let key = format!("{m}#{index}");
                    let score = match &value {
                    Value::None => {
                        undecided = true;
                        continue;
                    }
                    Value::Embedding(vector) => self.centroid_distance(&key, vector),
                    other => match scalarize(other) {
                        Some(x) => x,
                        None => {
                            return Err(Flow::Error(RtError::new(
                                "MonitorError",
                                format!(
                                    "monitor {m}: channel `{label}` is a {}, which has no scalar score; capture a numeric, bool, str, or embedding field",
                                    other.type_name()
                                ),
                            )))
                        }
                    },
                };
                    drifted |= self.update_martingale(&key, score, alpha / k);
                }
                if drifted {
                    self.journal.decision(
                        "monitor.drift",
                        &[("monitor", m.clone()), ("verdict", "drifted".to_string())],
                    );
                    self.run_monitor_reaction(&m, "drifted")?;
                } else if undecided {
                    self.journal
                        .record("monitor.undecided", &[("monitor", m.clone())]);
                    self.run_monitor_reaction(&m, "undecided")?;
                }
                Ok(())
            })();
            self.policies.truncate(policies_before);
            observed?;
        }
        Ok(())
    }

    /// The `(label, value)` channels of one observation.
    fn monitor_channels(
        &mut self,
        monitor: &str,
        result: &Value,
        call: &Ctx,
    ) -> ExecResult<Vec<(String, Value)>> {
        let Some(info) = self.monitor_suites.get(monitor).cloned() else {
            return Ok(vec![("result".to_string(), result.clone())]);
        };
        let captures = info.decl.body.iter().find_map(|stmt| match &stmt.kind {
            StmtKind::Directive {
                name: Directive::Capture,
                args,
                ..
            } => Some(args.clone()),
            _ => None,
        });
        let Some(captures) = captures else {
            return Ok(vec![("result".to_string(), result.clone())]);
        };
        let scope = Ctx {
            module: call.module.clone(),
            env: call.env.child(),
        };
        scope.env.declare("result", result.clone());
        let mut out = Vec::with_capacity(captures.len());
        // A bare name in a channel expression — at any depth, so
        // `len(lab_findings)` too — that is a field of a struct result
        // abbreviates `result.<name>`. Collision rule: if that name is also
        // bound where the channel is evaluated (a parameter or local of the
        // call, a module name, a builtin), it is ambiguous and the monitor
        // fails with a typed `MonitorError` naming both readings, instead of
        // silently picking one; write `result.<name>` for the field.
        let fields: BTreeMap<String, Value> = match result {
            Value::Struct(record) => record.fields.borrow().clone(),
            _ => BTreeMap::new(),
        };
        // Channel expressions are spans of the monitor's own module.
        let at = Ctx {
            module: info.module.clone(),
            env: call.env.child(),
        };
        for expr in &captures {
            let mut names = Vec::new();
            crate::totality::walk_expr(expr, &mut |node| {
                if let ExprKind::Name(name) = &node.kind {
                    names.push((node.span, name.clone()));
                }
            });
            for (span, name) in names {
                let Some(field) = fields.get(&name) else {
                    continue;
                };
                if name == "result" || scope.env.contains_local(&name) {
                    continue; // already aliased by an earlier channel
                }
                // `crate::clauses` rejects this statically when the target is
                // declared next to the monitor; a target imported from
                // another module is caught here, at the capture.
                if call.env.get(&name).is_some() || crate::prelude::is_prelude_name(&name) {
                    return self.err_at(
                        &at,
                        span,
                        "MonitorError",
                        &format!(
                            "monitor {monitor}: `{name}` in a capture channel is both a field of the result and a name in scope at the call (parameter, local, module name, or builtin) — write `result.{name}` for the field"
                        ),
                    );
                }
                scope.env.declare(&name, field.clone());
            }
            let label = self.span_text(&info.module, expr.span);
            let value = self.eval(&scope, expr)?;
            out.push((label, value));
        }
        Ok(out)
    }

    /// Distance of an embedding to its channel's running centroid (before the
    /// centroid absorbs it): the nonconformity score of an embedding channel.
    fn centroid_distance(&mut self, key: &str, vector: &[f64]) -> f64 {
        let run = self
            .monitor_state
            .entry(key.to_string())
            .or_insert_with(|| MonitorRun {
                m: 1.0,
                ..MonitorRun::default()
            });
        if run.centroid.len() != vector.len() {
            run.centroid = vec![0.0; vector.len()];
            run.seen = 0;
        }
        let distance = if run.seen == 0 {
            0.0
        } else {
            run.centroid
                .iter()
                .zip(vector)
                .map(|(c, v)| (c - v) * (c - v))
                .sum::<f64>()
                .sqrt()
        };
        run.seen += 1;
        let n = run.seen as f64;
        for (c, v) in run.centroid.iter_mut().zip(vector) {
            *c += (v - *c) / n;
        }
        distance
    }

    /// Update monitor `m`'s power martingale with a new score `x`. Returns true on
    /// the first crossing of the Ville threshold `1/alpha` (drift detected).
    fn update_martingale(&mut self, m: &str, x: f64, alpha: f64) -> bool {
        let run = self
            .monitor_state
            .entry(m.to_string())
            .or_insert_with(|| MonitorRun {
                m: 1.0,
                ..MonitorRun::default()
            });
        let n = run.scores.len();
        if n >= WARMUP {
            // Randomized conformal p-value over the stream's own history (no
            // external calset needed): p = (#{s > x} + U·#{s == x}) / n. `U` is a
            // *deterministic* quasi-uniform tie-break (seeded, since RNG is banned
            // and determinism is required) — this keeps p ~ Uniform(0,1) under the
            // null, so a stable stream does not systematically decay the
            // martingale, while a surprising value (p ≈ 0) grows it fast.
            let gt = run.scores.iter().filter(|&&s| s > x).count() as f64;
            let eq = run
                .scores
                .iter()
                .filter(|&&s| (s - x).abs() < f64::EPSILON)
                .count() as f64;
            let u = crate::util::hash_unit(&format!("{n}|{x}"));
            let p = ((gt + u * eq) / n as f64).clamp(1e-9, 1.0);
            // Power martingale, betting parameter EPSILON: M *= ε · p^(ε−1).
            run.m *= EPSILON * p.powf(EPSILON - 1.0);
        }
        run.scores.push(x);
        let threshold = 1.0 / alpha;
        if run.m >= threshold && !run.fired {
            run.fired = true;
            return true;
        }
        false
    }

    /// The monitor's `test conformal_martingale(alpha=…)` significance level.
    fn monitor_alpha(&mut self, monitor: &str) -> f64 {
        let Some(info) = self.monitor_suites.get(monitor).cloned() else {
            return 0.01;
        };
        for stmt in &info.decl.body {
            if let StmtKind::Directive {
                name, args, kwargs, ..
            } = &stmt.kind
            {
                if name == &Directive::Test {
                    // `test conformal_martingale(alpha=0.01)` → the call's kwarg.
                    if let Some(ExprKind::Call { args: ca, .. }) = args.first().map(|a| &a.kind) {
                        if let Some((_, e)) = ca.kwargs.iter().find(|(k, _)| k == "alpha") {
                            if let Ok(v) = self.eval(&self.ctx(&info.module), e) {
                                if let Some(a) = v.as_f64() {
                                    return a.clamp(1e-6, 0.5);
                                }
                            }
                        }
                    }
                    let _ = kwargs;
                }
            }
        }
        0.01
    }

    /// Run a monitor's `on drifted:` / `on undecided:` reaction block.
    fn run_monitor_reaction(&mut self, monitor: &str, which: &str) -> ExecResult<()> {
        let Some(info) = self.monitor_suites.get(monitor).cloned() else {
            return Ok(());
        };
        let ctx = self.ctx(&info.module);
        for stmt in &info.decl.body {
            if let StmtKind::Directive {
                name,
                args,
                body: Some(body),
                ..
            } = &stmt.kind
            {
                if name == &Directive::On
                    && args.first().and_then(name_of).as_deref() == Some(which)
                {
                    self.exec_block(&ctx, body)?;
                }
            }
        }
        Ok(())
    }

    // === protocol: session-type transition checking =========================

    /// `protocol.<op>(...)`: open a session, step it (checked), or query it.
    pub(crate) fn protocol_op(
        &mut self,
        ctx: &Ctx,
        op: &str,
        args: Vec<Value>,
        span: Span,
    ) -> ExecResult<Value> {
        match op {
            "open" => {
                let name = args.first().map(|v| v.display()).unwrap_or_default();
                let Some(def) = self.protocols.get(&name) else {
                    return self.err_at(
                        ctx,
                        span,
                        "NameError",
                        &format!("unknown protocol '{name}'"),
                    );
                };
                Ok(session(&name, &def.initial))
            }
            "step" => {
                let (proto, state) = session_parts(args.first());
                let to = args.get(1).map(|v| v.display()).unwrap_or_default();
                let Some(def) = self.protocols.get(&proto) else {
                    return self.err_at(
                        ctx,
                        span,
                        "NameError",
                        &format!("unknown protocol '{proto}'"),
                    );
                };
                let ok = def
                    .transitions
                    .get(&state)
                    .map(|s| s.contains(&to))
                    .unwrap_or(false);
                if !ok {
                    return self.err_at(
                        ctx,
                        span,
                        "ProtocolViolation",
                        &format!("protocol {proto}: no transition {state} -> {to}"),
                    );
                }
                self.journal.record(
                    "protocol.step",
                    &[
                        ("protocol", proto.clone()),
                        ("from", state),
                        ("to", to.clone()),
                    ],
                );
                Ok(session(&proto, &to))
            }
            "state" => {
                let (_, state) = session_parts(args.first());
                Ok(Value::str(state))
            }
            "can" => {
                let (proto, state) = session_parts(args.first());
                let to = args.get(1).map(|v| v.display()).unwrap_or_default();
                let ok = self
                    .protocols
                    .get(&proto)
                    .and_then(|d| d.transitions.get(&state))
                    .map(|s| s.contains(&to))
                    .unwrap_or(false);
                Ok(Value::Bool(ok))
            }
            _ => self.err_at(
                ctx,
                span,
                "NameError",
                &format!("unknown operation 'protocol.{op}'"),
            ),
        }
    }
}

// --- helpers ---------------------------------------------------------------

fn name_of(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.clone()),
        _ => None,
    }
}

/// Project a value to a scalar for drift monitoring; None = unscoreable. A
/// list of numbers scores its mean; any other list scores its length.
fn scalarize(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        Value::Str(s) => Some(s.chars().count() as f64),
        Value::List(l) => {
            let xs = l.borrow();
            let nums: Vec<f64> = xs.iter().filter_map(|x| x.as_f64()).collect();
            if nums.is_empty() || nums.len() != xs.len() {
                Some(xs.len() as f64)
            } else {
                Some(nums.iter().sum::<f64>() / nums.len() as f64)
            }
        }
        _ => None,
    }
}

fn session(proto: &str, state: &str) -> Value {
    let mut m = BTreeMap::new();
    m.insert("protocol".to_string(), Value::str(proto));
    m.insert("state".to_string(), Value::str(state));
    Value::Struct(Rc::new(StructVal {
        ty: "Session".to_string(),
        fields: RefCell::new(m),
    }))
}

fn session_parts(v: Option<&Value>) -> (String, String) {
    if let Some(Value::Struct(s)) = v {
        let f = s.fields.borrow();
        let get = |k: &str| f.get(k).map(|v| v.display()).unwrap_or_default();
        return (get("protocol"), get("state"));
    }
    (String::new(), String::new())
}
