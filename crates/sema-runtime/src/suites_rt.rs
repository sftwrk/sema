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

use crate::errors::ExecResult;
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
}

/// A declared session-type protocol: a state machine (§5.12).
pub struct ProtocolDef {
    pub initial: String,
    pub transitions: BTreeMap<String, BTreeSet<String>>,
}

/// One collector field's buffer (§5.16).
pub struct CollectorField {
    pub mode: String, // series | set | bag | stack
    pub cap: usize,   // ring retention cap (0 = unbounded)
    pub values: Vec<Value>,
}

/// A declared collector: its fields + optional export destination.
pub struct CollectorState {
    pub fields: BTreeMap<String, CollectorField>,
    pub export_dest: Option<String>, // "local" | "wandb" | ...
    pub export_path: Option<String>,
}

const WARMUP: usize = 5;
const EPSILON: f64 = 0.5; // power-martingale betting parameter

impl Interp {
    // === registration (called from the loader) ==============================

    /// Register a `collector` declaration: parse each field's mode/retention from
    /// its source line and the collector-level `export` directive.
    pub(crate) fn register_collector(&mut self, decl: &SuiteDecl, module: &str) {
        let mut fields = BTreeMap::new();
        let mut export_dest = None;
        let mut export_path = None;
        for stmt in &decl.body {
            match &stmt.kind {
                StmtKind::Field(f) => {
                    // The `mode <x> retention <kind>(N)` tail isn't a distinct AST
                    // node, so read it from the field's source line.
                    let line = self.span_text(module, f.span);
                    let mode = word_after(&line, "mode").unwrap_or_else(|| "series".to_string());
                    let cap = retention_cap(&line);
                    fields.insert(
                        f.name.clone(),
                        CollectorField {
                            mode,
                            cap,
                            values: Vec::new(),
                        },
                    );
                }
                StmtKind::Directive {
                    name, args, kwargs, ..
                } if name == &Directive::Export => {
                    export_dest = args.first().and_then(|a| match &a.kind {
                        ExprKind::Name(n) => Some(n.clone()),
                        _ => None,
                    });
                    export_path = kwargs
                        .iter()
                        .find(|(k, _)| k == "path")
                        .map(|(_, e)| self.span_text(module, e.span).trim_matches('"').to_string());
                }
                _ => {}
            }
        }
        self.collectors.insert(
            decl.name.clone(),
            CollectorState {
                fields,
                export_dest,
                export_path,
            },
        );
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

    /// Buffer a tapped value into `Collector.field`, honoring mode + ring cap.
    pub(crate) fn collect_tap(&mut self, collector: &str, field: &str, v: &Value) {
        if let Some(cs) = self.collectors.get_mut(collector) {
            if let Some(cf) = cs.fields.get_mut(field) {
                // `set` mode de-duplicates; the others append.
                if cf.mode == "set" && cf.values.iter().any(|x| x.eq_val(v)) {
                    return;
                }
                cf.values.push(v.clone());
                if cf.cap > 0 && cf.values.len() > cf.cap {
                    let overflow = cf.values.len() - cf.cap;
                    cf.values.drain(0..overflow); // ring: keep the last `cap`
                }
            }
        }
    }

    /// Write each collector's buffered data to `.sema/collectors/<name>.json`
    /// (a real, inspectable artifact) at run end, recording the configured export
    /// destination. A networked sink (e.g. wandb) ships this same payload.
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
                    ("mode".to_string(), Value::str(&cf.mode)),
                    ("count".to_string(), Value::Int(cf.values.len() as i64)),
                    ("values".to_string(), Value::list(cf.values.clone())),
                ]);
                fields.insert(fname.clone(), Value::dict(field));
            }
            let dest = cs
                .export_dest
                .clone()
                .unwrap_or_else(|| "local".to_string());
            let path = cs.export_path.clone().unwrap_or_default();
            let document = Value::dict(BTreeMap::from([
                ("collector".to_string(), Value::str(name)),
                ("export".to_string(), Value::str(&dest)),
                ("export_path".to_string(), Value::str(&path)),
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
                &[("collector", name.clone()), ("dest", dest)],
            );
        }
    }

    // === monitor: conformal test martingale =================================

    /// Observe a monitored function's return value; update its test martingale
    /// and fire `on drifted:` / `on undecided:` reactions (§5.9).
    pub(crate) fn run_monitors(&mut self, fn_name: &str, result: &Value) -> ExecResult<()> {
        let Some(names) = self.monitors.get(fn_name).cloned() else {
            return Ok(());
        };
        for m in names {
            self.journal.record(
                "monitor.observe",
                &[("monitor", m.clone()), ("fn", fn_name.to_string())],
            );
            let alpha = self.monitor_alpha(&m);
            match scalarize(result) {
                None => {
                    // Unscoreable observation → the test can't decide.
                    self.journal
                        .record("monitor.undecided", &[("monitor", m.clone())]);
                    self.run_monitor_reaction(&m, "undecided")?;
                }
                Some(x) => {
                    let drifted = self.update_martingale(&m, x, alpha);
                    if drifted {
                        self.journal.decision(
                            "monitor.drift",
                            &[("monitor", m.clone()), ("verdict", "drifted".to_string())],
                        );
                        self.run_monitor_reaction(&m, "drifted")?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Update monitor `m`'s power martingale with a new score `x`. Returns true on
    /// the first crossing of the Ville threshold `1/alpha` (drift detected).
    fn update_martingale(&mut self, m: &str, x: f64, alpha: f64) -> bool {
        let run = self
            .monitor_state
            .entry(m.to_string())
            .or_insert_with(|| MonitorRun {
                scores: Vec::new(),
                m: 1.0,
                fired: false,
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
        let Some(info) = self.suites.get(monitor).cloned() else {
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
        let Some(info) = self.suites.get(monitor).cloned() else {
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

/// Project a value to a scalar for drift monitoring; None = unscoreable.
fn scalarize(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        Value::Str(s) => Some(s.chars().count() as f64),
        Value::List(l) => {
            let xs = l.borrow();
            let nums: Vec<f64> = xs.iter().filter_map(|x| x.as_f64()).collect();
            if nums.is_empty() {
                None
            } else {
                Some(nums.iter().sum::<f64>() / nums.len() as f64)
            }
        }
        _ => None,
    }
}

/// The word following `key` in a collector field's source line (`mode series`).
fn word_after(line: &str, key: &str) -> Option<String> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    toks.iter()
        .position(|t| *t == key)
        .and_then(|i| toks.get(i + 1))
        .map(|s| {
            s.trim_matches(|c: char| !c.is_alphanumeric() && c != '_')
                .to_string()
        })
}

/// Parse the ring/limit retention cap from `retention ring(100_000)`.
fn retention_cap(line: &str) -> usize {
    if let Some(i) = line.find("ring(").or_else(|| line.find("limit(")) {
        let rest = &line[i..];
        if let (Some(a), Some(b)) = (rest.find('('), rest.find(')')) {
            return rest[a + 1..b].replace('_', "").trim().parse().unwrap_or(0);
        }
    }
    0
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
