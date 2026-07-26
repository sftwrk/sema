//! The `trace` keyword (LANGUAGE §5.48) — debugging as a first-class concept for
//! humans *and* models. When an error is caught (`except`) or reaches the top,
//! the runtime captures it with its call frames. `trace()` then bundles that with
//! **reflection** over the involved functions (signatures, effect rows,
//! docstrings) into a self-describing packet: a human-readable report and an
//! LLM-ready Markdown "repair packet" so a model has everything it needs to
//! self-fix — the error, where it came from, the interfaces, and what was
//! expected — behind one keyword.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use sema_core::ast::*;

use crate::errors::RtError;
use crate::interp::Interp;
use crate::value::{StructVal, Value};

/// A caught error plus the call frames it unwound through.
#[derive(Debug, Clone)]
pub struct CapturedError {
    pub kind: String,
    pub message: String,
    pub frames: Vec<String>,
    pub evidence: Vec<Value>,
}

impl Interp {
    /// Record an error (with its frames) as the most recent one — the source the
    /// `trace` keyword reflects over.
    pub(crate) fn capture_error(&mut self, err: &RtError) {
        let (kind, message, evidence) = match &err.value {
            Value::Error(e) => (e.kind.clone(), e.message.clone(), e.evidence.clone()),
            other => (other.type_name(), other.display(), Vec::new()),
        };
        self.last_error = Some(CapturedError {
            kind,
            message,
            frames: err.trace.clone(),
            evidence,
        });
    }

    /// Reflect a function by name → its signature + docstring (for `:doc` and
    /// the trace packet). None if unknown.
    pub(crate) fn reflect(&self, name: &str) -> Option<String> {
        let def = self.find_fndef(name)?;
        let sig = signature(&def);
        match docstring(&def) {
            Some(d) if !d.trim().is_empty() => Some(format!("{sig}\n\n{}", d.trim())),
            _ => Some(sig),
        }
    }

    /// Find a top-level function definition by name (for reflection).
    pub(crate) fn find_fndef(&self, name: &str) -> Option<Rc<FnDef>> {
        for env in self.module_envs.values() {
            if let Some(Value::Fn(f)) = env.get(name) {
                return Some(f.def.clone());
            }
        }
        // Fall back to instance/impl methods.
        for methods in self.methods.values() {
            if let Some((def, _)) = methods.get(name) {
                return Some(def.clone());
            }
        }
        None
    }

    /// Build the `Trace` value from the last captured error + reflection.
    pub(crate) fn build_trace(&self) -> Value {
        let cap = self.last_error.clone().unwrap_or(CapturedError {
            kind: "None".into(),
            message: "no error captured".into(),
            frames: Vec::new(),
            evidence: Vec::new(),
        });

        // Reflect each frame: signature + effects + docstring.
        let mut interfaces: Vec<String> = Vec::new();
        let mut iface_values: Vec<Value> = Vec::new();
        for frame in &cap.frames {
            if let Some(def) = self.find_fndef(frame) {
                let sig = signature(&def);
                let doc = docstring(&def).unwrap_or_default();
                let block = if doc.is_empty() {
                    format!("- `{sig}`")
                } else {
                    format!("- `{sig}`\n  {}", first_line(&doc))
                };
                interfaces.push(block);
                iface_values.push(Value::str(sig));
            } else {
                interfaces.push(format!("- `{frame}` (no reflection)"));
                iface_values.push(Value::str(frame.clone()));
            }
        }

        let evidence: Vec<String> = cap.evidence.iter().map(|v| v.display()).collect();
        let report = render_report(&cap, &interfaces, &evidence);
        let markdown = render_markdown(&cap, &interfaces, &evidence);

        let frames_val = Value::list(cap.frames.iter().map(|f| Value::str(f.clone())).collect());
        let fields: BTreeMap<String, Value> = [
            ("kind".to_string(), Value::str(cap.kind.clone())),
            ("message".to_string(), Value::str(cap.message.clone())),
            ("frames".to_string(), frames_val),
            ("interfaces".to_string(), Value::list(iface_values)),
            ("report".to_string(), Value::str(report)),
            ("markdown".to_string(), Value::str(markdown)),
        ]
        .into_iter()
        .collect();

        Value::Struct(Rc::new(StructVal {
            ty: "Trace".to_string(),
            fields: RefCell::new(fields),
        }))
    }
}

fn first_line(s: &str) -> String {
    s.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// A human-readable trace: the error, the call chain, and the reflected frames.
fn render_report(cap: &CapturedError, interfaces: &[String], evidence: &[String]) -> String {
    let mut s = format!("{}: {}\n", cap.kind, cap.message);
    if !cap.frames.is_empty() {
        s.push_str(&format!("  in: {}\n", cap.frames.join(" → ")));
    }
    if !evidence.is_empty() {
        s.push_str(&format!("  evidence: {}\n", evidence.join(", ")));
    }
    if !interfaces.is_empty() {
        s.push_str("  interfaces:\n");
        for i in interfaces {
            s.push_str(&format!("    {}\n", i.replace('\n', "\n    ")));
        }
    }
    s
}

/// An LLM-ready Markdown repair packet: everything a model needs to self-fix.
fn render_markdown(cap: &CapturedError, interfaces: &[String], evidence: &[String]) -> String {
    let mut s = String::from("## Error\n\n");
    s.push_str(&format!("**{}** — {}\n\n", cap.kind, cap.message));
    if !cap.frames.is_empty() {
        s.push_str("## Call frames (innermost last)\n\n");
        for f in &cap.frames {
            s.push_str(&format!("- `{f}`\n"));
        }
        s.push('\n');
    }
    if !evidence.is_empty() {
        s.push_str("## Evidence\n\n");
        for e in evidence {
            s.push_str(&format!("- `{e}`\n"));
        }
        s.push('\n');
    }
    if !interfaces.is_empty() {
        s.push_str("## Interfaces (reflected)\n\n");
        for i in interfaces {
            s.push_str(i);
            s.push('\n');
        }
        s.push('\n');
    }
    s.push_str("## Task\n\nUsing the interfaces and their contracts above, identify the root cause and propose the minimal fix.\n");
    s
}

// ---- shared reflection (mirrors sema doc) ---------------------------------

fn docstring(f: &FnDef) -> Option<String> {
    match f.body.first() {
        Some(Stmt {
            kind: StmtKind::Expr(e),
            ..
        }) => {
            if let ExprKind::Lit(Lit::Str(s)) = &e.kind {
                return Some(s.clone());
            }
            None
        }
        _ => None,
    }
}

fn signature(f: &FnDef) -> String {
    let mut s = String::new();
    if f.simulate {
        s.push_str("simulate ");
    }
    if f.stream {
        s.push_str("stream ");
    }
    s.push_str("def ");
    s.push_str(&f.name);
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| match &p.ty {
            Some(t) => format!("{}: {}", p.name, render_type(t)),
            None => p.name.clone(),
        })
        .collect();
    s.push_str(&format!("({})", params.join(", ")));
    if let Some(ret) = &f.ret {
        s.push_str(&format!(" -> {}", render_type(ret)));
    }
    match &f.effects {
        EffectRow::Inferred => {}
        EffectRow::Declared(effs) => {
            let items: Vec<String> = effs.iter().map(|e| e.path.join(".")).collect();
            s.push_str(&format!(" !{{{}}}", items.join(", ")));
        }
        // The wildcard row has no entries to join; it renders as it is written.
        EffectRow::Wildcard(_) => s.push_str(" !{*}"),
    }
    s
}

fn render_type(t: &Type) -> String {
    match &t.kind {
        TypeKind::Named { path, args } => {
            let base = path.join(".");
            if args.is_empty() {
                base
            } else {
                format!(
                    "{base}[{}]",
                    args.iter().map(render_type).collect::<Vec<_>>().join(", ")
                )
            }
        }
        TypeKind::Union(items) => items
            .iter()
            .map(render_type)
            .collect::<Vec<_>>()
            .join(" | "),
        TypeKind::Tuple(ts) => format!(
            "({})",
            ts.iter().map(render_type).collect::<Vec<_>>().join(", ")
        ),
        TypeKind::Fn { params, ret, .. } => format!(
            "({}) -> {}",
            params
                .iter()
                .map(render_type)
                .collect::<Vec<_>>()
                .join(", "),
            render_type(ret)
        ),
        TypeKind::None => "None".to_string(),
    }
}
