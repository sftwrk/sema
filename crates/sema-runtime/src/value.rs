//! Runtime values for the tier-0 interpreter (STATUS.md "Interpreter design
//! notes"). Everything is Rc-shared; lists/dicts/struct fields are interior-
//! mutable to match the surface language's `mut`/`.append` semantics.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use sema_core::ast::{AgentDecl, CircuitDecl, Expr, FnDef};

use crate::env::Env;

#[derive(Clone)]
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(Rc<String>),
    List(Rc<RefCell<Vec<Value>>>),
    Dict(Rc<RefCell<BTreeMap<String, Value>>>),
    Tuple(Rc<Vec<Value>>),
    Struct(Rc<StructVal>),
    Enum(Rc<EnumVal>),
    Fn(Rc<FnVal>),
    Lambda(Rc<LambdaVal>),
    Builtin(Rc<str>),
    /// Bound method: receiver + method name, dispatched by receiver shape.
    Bound(Rc<BoundVal>),
    Model(Rc<ModelVal>),
    Policy(Rc<PolicyVal>),
    /// Calibrated similarity score from `~=`.
    Sim(f64),
    Embedding(Rc<Vec<f64>>),
    /// Native n-dimensional dense f64 tensor (§5.32): row-major `data` with a
    /// `shape`. Scalars are shape `[]`, vectors `[n]`, matrices `[r, c]`.
    Tensor(Rc<TensorVal>),
    /// Owned, lazy task handle. The captured expression starts on `join`/
    /// `await`, may be cancelled before start, and records a typed terminal
    /// result instead of pretending an already-computed value is asynchronous.
    Task(Rc<TaskVal>),
    Agent(Rc<AgentVal>),
    Circuit(Rc<CircuitVal>),
    /// Runtime-admitted SEMA code. Admission validates structure and effect
    /// bounds; execution remains explicitly capability-gated.
    Code(Rc<CodeVal>),
    Prompt(Rc<PromptVal>),
    /// A struct/enum type object (constructor, variant namespace, `.parse`).
    Type(Rc<TypeRef>),
    /// Whole-module import (`native import x.y as z`) or prelude namespaces
    /// (log, path, sql, db, clock, json, monitors).
    Module(Rc<str>),
    /// Generic suite handle (worker/collector/container/component/context/...).
    Suite(Rc<SuiteVal>),
    /// Bridge object exposing foreign functions.
    Bridge(Rc<BridgeVal>),
    /// Typed error value (ContractViolation, SemanticsViolation, Denied, ...).
    Error(Rc<ErrorVal>),
    Duration(f64),
    /// A callable `equation` (LANGUAGE §5.28), evaluated by the math engine.
    Equation(Rc<sema_core::math_ast::EquationDef>),
    /// A user-decorated callable (§5.53): calling it dispatches to
    /// `decorator(inner, [args], *dec_args)`; the decorator uses `call(inner,
    /// args)` to proceed. Chains for stacked decorators.
    Decorated(Rc<DecoratedVal>),
}

/// A function wrapped by a user-defined decorator (§5.53).
pub struct DecoratedVal {
    /// The next callable in the chain (a `Fn` or another `Decorated`).
    pub inner: Value,
    /// The decorator function `def d(fn, args, ...) -> any`.
    pub decorator: Value,
    /// Evaluated arguments from `@d(x, y)`, appended after `(inner, args)`.
    pub dec_args: Vec<Value>,
}

pub struct StructVal {
    pub ty: String,
    pub fields: RefCell<BTreeMap<String, Value>>,
}

pub struct EnumVal {
    pub enum_name: String,
    pub variant: String,
    pub payload: Vec<Value>,
}

pub struct FnVal {
    pub def: Rc<FnDef>,
    /// Module the function was defined in (for name resolution).
    pub module: String,
    /// Captured lexical scope for a *nested* `def` (a closure, §5.29): when set,
    /// the call frame's parent is this env instead of the bare module scope, so
    /// the nested function sees the enclosing locals. `None` for top-level fns.
    pub captured: Option<crate::env::Env>,
}

pub struct AgentVal {
    pub decl: Rc<AgentDecl>,
    pub module: String,
    /// Explicit delegated pool for a validated dynamic specification.
    pub dynamic_tools: Vec<Value>,
    /// Policy meet captured when `Agent.build` admitted the specification.
    pub policies: Vec<Rc<PolicyVal>>,
    pub completion: String,
    pub validated: bool,
    /// Canonical source/spec identity for durable memo invalidation.
    pub semantic_source: String,
}

pub struct CircuitVal {
    pub decl: Rc<CircuitDecl>,
    pub module: String,
}

pub enum CodeEntry {
    Function(Rc<FnDef>),
    Agent(Rc<AgentDecl>),
}

pub struct CodeVal {
    pub entry: CodeEntry,
    pub module: String,
    pub source: String,
    pub digest: String,
    pub sandbox: String,
    pub tools: Vec<Value>,
    pub policies: Vec<Rc<PolicyVal>>,
    pub captured: Env,
}

#[derive(Clone)]
pub enum TaskState {
    Pending {
        expr: Expr,
        module: String,
        env: Env,
    },
    Running,
    Complete(Value),
    Failed(Value),
    Cancelled,
}

pub struct TaskVal {
    pub id: u64,
    pub spawn_depth: u64,
    pub state: RefCell<TaskState>,
}

impl TaskVal {
    pub fn status(&self) -> &'static str {
        match &*self.state.borrow() {
            TaskState::Pending { .. } => "pending",
            TaskState::Running => "running",
            TaskState::Complete(_) => "complete",
            TaskState::Failed(_) => "failed",
            TaskState::Cancelled => "cancelled",
        }
    }
}

pub struct LambdaVal {
    pub params: Vec<String>,
    pub body: sema_core::ast::Expr,
    pub env: Env,
    pub module: String,
    /// Policy meet captured at creation (§4.2 closure pinning): re-applied when
    /// the lambda is invoked, so confinement travels with the closure.
    pub policies: Vec<Rc<PolicyVal>>,
}

pub struct BoundVal {
    pub recv: Value,
    pub method: String,
}

pub struct ModelVal {
    pub name: String,
    pub id: String,
    pub role: String,
    pub config: RefCell<Option<Value>>,
}

#[derive(Clone)]
pub struct EffectPat {
    pub path: String,
    pub args: Vec<String>,
    pub excepts: Vec<String>,
}

pub struct PolicyVal {
    pub name: String,
    pub allow: Vec<EffectPat>,
    pub forbid: Vec<EffectPat>,
    /// Worked conformance examples from an `examples:` block (§5.8): effects the
    /// policy must admit / must deny. Verified at load — no longer decorative.
    pub examples_allow: Vec<EffectPat>,
    pub examples_deny: Vec<EffectPat>,
}

pub struct PromptVal {
    pub lines: Vec<(String, String)>, // (role, text)
}

/// Canonical chat roles, in conventional order. Used to validate composed
/// prompts (§5.14): a well-formed prompt has roles in this order and no
/// duplicated singleton system block.
pub const CANONICAL_ROLES: &[&str] = &["system", "developer", "user", "assistant", "tool", "data"];

impl PromptVal {
    pub fn text(&self) -> String {
        self.lines
            .iter()
            .map(|(r, t)| format!("[{r}] {t}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn tokens(&self) -> i64 {
        (self.text().len() as i64) / 4 + 1
    }

    /// The distinct roles present, in first-seen order.
    pub fn roles(&self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for (r, _) in &self.lines {
            if !seen.iter().any(|s| s == r) {
                seen.push(r.clone());
            }
        }
        seen
    }

    /// **Hard lints** — always composition bugs, regardless of whether this is a
    /// partial (builder) prompt or a fully-composed one. These are auto-flagged
    /// on every render (§5.14). Empty = clean.
    pub fn warnings(&self) -> Vec<String> {
        let mut w = Vec::new();
        // Unknown role names.
        for r in self.roles() {
            if !CANONICAL_ROLES.contains(&r.as_str()) {
                w.push(format!(
                    "unknown role '{r}' (expected one of: {})",
                    CANONICAL_ROLES.join(", ")
                ));
            }
        }
        // A `system` block re-opened after other roles is a duplicate/split
        // system prompt — a real composition bug even in a partial template.
        let sys_blocks = self.contiguous_blocks("system");
        if sys_blocks > 1 {
            w.push(format!("role 'system' appears in {sys_blocks} separate blocks — likely a duplicate or split system prompt"));
        }
        // Empty text lines (a `text ""` that silently contributes nothing).
        if self.lines.iter().any(|(_, t)| t.trim().is_empty()) {
            w.push("prompt contains an empty text line".to_string());
        }
        w
    }

    /// **Advisory notes** — apply to a *fully-composed* prompt (what actually
    /// goes to the model). A partial builder template legitimately has only some
    /// roles, so these are informational, not auto-flagged.
    pub fn notes(&self) -> Vec<String> {
        let mut n = Vec::new();
        // Role ordering vs the canonical order (misordered composition).
        let present: Vec<usize> = self
            .roles()
            .iter()
            .filter_map(|r| CANONICAL_ROLES.iter().position(|c| c == r))
            .collect();
        if present.windows(2).any(|p| p[0] > p[1]) {
            n.push(format!(
                "roles are out of canonical order (got: {})",
                self.roles().join(" → ")
            ));
        }
        // No user/data content: instructions but no task input.
        if !self.roles().iter().any(|r| r == "user" || r == "data") {
            n.push("no 'user' or 'data' role — context but no task input (fine for a system-only builder)".to_string());
        }
        n
    }

    /// Count of maximal contiguous runs of `role` in the line sequence.
    fn contiguous_blocks(&self, role: &str) -> usize {
        let mut blocks = 0;
        let mut in_block = false;
        for (r, _) in &self.lines {
            if r == role {
                if !in_block {
                    blocks += 1;
                    in_block = true;
                }
            } else {
                in_block = false;
            }
        }
        blocks
    }

    /// A structured, human- and LLM-readable render of the fully-composed prompt
    /// (§5.14/§5.48): each role block, the line count, token estimate, and any
    /// composition warnings — so a wrong prompt is visible before the model call.
    pub fn debug_view(&self) -> String {
        let mut s = String::from("# Composed prompt\n\n");
        s.push_str(&format!(
            "roles: {} · lines: {} · ~{} tokens\n\n",
            self.roles().join(", "),
            self.lines.len(),
            self.tokens()
        ));
        let mut cur = "";
        for (r, t) in &self.lines {
            if r != cur {
                s.push_str(&format!("\n## [{r}]\n"));
                cur = r;
            }
            s.push_str(&format!("- {t}\n"));
        }
        let warnings = self.warnings();
        let notes = self.notes();
        if warnings.is_empty() && notes.is_empty() {
            s.push_str("\n✓ no composition warnings\n");
        }
        if !warnings.is_empty() {
            s.push_str("\n## ⚠ warnings\n");
            for warn in warnings {
                s.push_str(&format!("- {warn}\n"));
            }
        }
        if !notes.is_empty() {
            s.push_str("\n## notes\n");
            for note in notes {
                s.push_str(&format!("- {note}\n"));
            }
        }
        s
    }
}

pub enum TypeRef {
    Struct(String),
    Enum(String),
}

pub struct SuiteVal {
    pub kw: String,
    pub name: String,
    pub module: String,
}

pub struct BridgeVal {
    pub name: String,
    pub module: String,
}

pub struct ErrorVal {
    pub kind: String,
    pub message: String,
    pub evidence: Vec<Value>,
}

/// A dense f64 tensor (row-major). The CPU representation; a GPU/accelerated
/// backend swaps in behind the same ops (§5.32, RUNTIME §2.2 discipline).
pub struct TensorVal {
    pub shape: Vec<usize>,
    pub data: Vec<f64>,
}

impl TensorVal {
    pub fn numel(&self) -> usize {
        self.shape
            .iter()
            .product::<usize>()
            .max(if self.shape.is_empty() { 1 } else { 0 })
    }
    pub fn shape_str(&self) -> String {
        format!(
            "[{}]",
            self.shape
                .iter()
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

impl Value {
    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(Rc::new(s.into()))
    }
    pub fn list(v: Vec<Value>) -> Value {
        Value::List(Rc::new(RefCell::new(v)))
    }
    pub fn tuple(v: Vec<Value>) -> Value {
        Value::Tuple(Rc::new(v))
    }
    pub fn enum_val(enum_name: &str, variant: &str, payload: Vec<Value>) -> Value {
        Value::Enum(Rc::new(EnumVal {
            enum_name: enum_name.to_string(),
            variant: variant.to_string(),
            payload,
        }))
    }
    pub fn some(v: Value) -> Value {
        Value::enum_val("Option", "Some", vec![v])
    }
    pub fn ok(v: Value) -> Value {
        Value::enum_val("Result", "Ok", vec![v])
    }
    pub fn err(v: Value) -> Value {
        Value::enum_val("Result", "Err", vec![v])
    }
    pub fn error(kind: &str, message: impl Into<String>) -> Value {
        Value::Error(Rc::new(ErrorVal {
            kind: kind.to_string(),
            message: message.into(),
            evidence: Vec::new(),
        }))
    }

    pub fn type_name(&self) -> String {
        match self {
            Value::None => "None".into(),
            Value::Bool(_) => "bool".into(),
            Value::Int(_) => "int".into(),
            Value::Float(_) => "float".into(),
            Value::Str(_) => "str".into(),
            Value::List(_) => "list".into(),
            Value::Dict(_) => "dict".into(),
            Value::Tuple(_) => "tuple".into(),
            Value::Struct(s) => s.ty.clone(),
            Value::Enum(e) => e.enum_name.clone(),
            Value::Fn(_) | Value::Lambda(_) | Value::Builtin(_) | Value::Bound(_) => "fn".into(),
            Value::Model(_) => "Model".into(),
            Value::Policy(_) => "Policy".into(),
            Value::Sim(_) => "Sim".into(),
            Value::Embedding(_) => "Embedding".into(),
            Value::Tensor(_) => "Tensor".into(),
            Value::Task(_) => "Task".into(),
            Value::Agent(_) => "Agent".into(),
            Value::Circuit(_) => "CircuitRun".into(),
            Value::Code(_) => "Code".into(),
            Value::Prompt(_) => "Prompt".into(),
            Value::Type(_) => "type".into(),
            Value::Module(_) => "module".into(),
            Value::Suite(s) => s.name.clone(),
            Value::Bridge(b) => b.name.clone(),
            Value::Error(e) => e.kind.clone(),
            Value::Duration(_) => "Duration".into(),
            Value::Equation(_) => "equation".into(),
            Value::Decorated(_) => "function".into(),
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::None => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::List(l) => !l.borrow().is_empty(),
            Value::Dict(d) => !d.borrow().is_empty(),
            Value::Tuple(t) => !t.is_empty(),
            Value::Sim(s) => *s >= 0.75,
            _ => true,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            Value::Sim(s) => Some(*s),
            // A rank-0 (or single-element) tensor coerces to its scalar.
            Value::Tensor(t) if t.data.len() == 1 => Some(t.data[0]),
            _ => None,
        }
    }

    pub fn deep_clone(&self) -> Value {
        match self {
            Value::List(l) => Value::list(l.borrow().iter().map(|v| v.deep_clone()).collect()),
            Value::Dict(d) => Value::Dict(Rc::new(RefCell::new(
                d.borrow()
                    .iter()
                    .map(|(k, v)| (k.clone(), v.deep_clone()))
                    .collect(),
            ))),
            Value::Tuple(t) => Value::tuple(t.iter().map(|v| v.deep_clone()).collect()),
            Value::Struct(s) => Value::Struct(Rc::new(StructVal {
                ty: s.ty.clone(),
                fields: RefCell::new(
                    s.fields
                        .borrow()
                        .iter()
                        .map(|(k, v)| (k.clone(), v.deep_clone()))
                        .collect(),
                ),
            })),
            other => other.clone(),
        }
    }

    /// Structural equality (used by `==`, pattern literals, membership).
    pub fn eq_val(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::None, Value::None) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Int(_), _) | (Value::Float(_), _) | (Value::Sim(_), _)
                if other.as_f64().is_some() =>
            {
                self.as_f64() == other.as_f64()
            }
            (Value::Enum(a), Value::Enum(b)) => {
                a.enum_name == b.enum_name
                    && a.variant == b.variant
                    && a.payload.len() == b.payload.len()
                    && a.payload
                        .iter()
                        .zip(b.payload.iter())
                        .all(|(x, y)| x.eq_val(y))
            }
            (Value::List(a), Value::List(b)) => {
                let (a, b) = (a.borrow(), b.borrow());
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq_val(y))
            }
            (Value::Tuple(a), Value::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq_val(y))
            }
            (Value::Struct(a), Value::Struct(b)) => {
                a.ty == b.ty && {
                    let (fa, fb) = (a.fields.borrow(), b.fields.borrow());
                    fa.len() == fb.len()
                        && fa
                            .iter()
                            .all(|(k, v)| fb.get(k).map_or(false, |w| v.eq_val(w)))
                }
            }
            _ => false,
        }
    }

    /// Human display used by print/f-strings/log fields.
    pub fn display(&self) -> String {
        match self {
            Value::None => "None".into(),
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => {
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    format!("{f:.1}")
                } else {
                    format!("{f}")
                }
            }
            Value::Str(s) => s.to_string(),
            Value::List(l) => {
                let items: Vec<String> = l.borrow().iter().map(|v| v.repr()).collect();
                format!("[{}]", items.join(", "))
            }
            Value::Dict(d) => {
                // String keys are quoted like string values (both render via
                // repr), so a dict reads back consistently: {"a": "b"}, not
                // {a: "b"}.
                let items: Vec<String> = d
                    .borrow()
                    .iter()
                    .map(|(k, v)| format!("\"{k}\": {}", v.repr()))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            Value::Tuple(t) => {
                let items: Vec<String> = t.iter().map(|v| v.repr()).collect();
                format!("({})", items.join(", "))
            }
            Value::Struct(s) => {
                let items: Vec<String> = s
                    .fields
                    .borrow()
                    .iter()
                    .map(|(k, v)| format!("{k}={}", v.repr()))
                    .collect();
                format!("{}({})", s.ty, items.join(", "))
            }
            Value::Enum(e) => {
                if e.payload.is_empty() {
                    format!("{}.{}", e.enum_name, e.variant)
                } else {
                    let items: Vec<String> = e.payload.iter().map(|v| v.repr()).collect();
                    format!("{}({})", e.variant, items.join(", "))
                }
            }
            Value::Sim(s) => format!("Sim(score={s:.3})"),
            Value::Embedding(v) => format!("Embedding[{}]", v.len()),
            Value::Tensor(t) => {
                let nums: Vec<String> = t
                    .data
                    .iter()
                    .take(8)
                    .map(|x| {
                        if x.fract() == 0.0 && x.abs() < 1e15 {
                            format!("{x:.0}")
                        } else {
                            format!("{x}")
                        }
                    })
                    .collect();
                let ell = if t.data.len() > 8 { ", …" } else { "" };
                format!("Tensor{}([{}{}])", t.shape_str(), nums.join(", "), ell)
            }
            Value::Model(m) => format!("model<{}:{}>", m.name, m.role),
            Value::Policy(p) => format!("policy<{}>", p.name),
            Value::Prompt(p) => p.text(),
            Value::Task(v) => format!("Task(id={}, status={})", v.id, v.status()),
            Value::Agent(v) => format!("agent<{}>", v.decl.callable.name),
            Value::Circuit(v) => format!("circuit<{}>", v.decl.callable.name),
            Value::Code(v) => format!("Code<{}:{}>", v.digest, v.sandbox),
            Value::Type(t) => match &**t {
                TypeRef::Struct(n) | TypeRef::Enum(n) => n.clone(),
            },
            Value::Module(m) => format!("module<{m}>"),
            Value::Suite(s) => format!("{}<{}>", s.kw, s.name),
            Value::Bridge(b) => format!("bridge<{}>", b.name),
            Value::Error(e) => format!("{}: {}", e.kind, e.message),
            Value::Fn(f) => format!("fn<{}>", f.def.name),
            Value::Lambda(_) => "fn<lambda>".into(),
            Value::Builtin(n) => format!("fn<{n}>"),
            Value::Bound(b) => format!("fn<.{}>", b.method),
            Value::Duration(s) => format!("{s}s"),
            Value::Equation(eq) => format!("equation<{}>", eq.name),
            Value::Decorated(d) => format!("fn<decorated {}>", d.inner.display()),
        }
    }

    /// Repr = display, but strings are quoted (for container elements).
    pub fn repr(&self) -> String {
        match self {
            Value::Str(s) => format!("\"{s}\""),
            other => other.display(),
        }
    }

    /// Flat text used for lexical similarity / mock derivations: all string
    /// content and identifiers inside the value.
    pub fn flat_text(&self, out: &mut String) {
        match self {
            Value::Str(s) => {
                out.push_str(s);
                out.push(' ');
            }
            Value::Int(i) => {
                out.push_str(&i.to_string());
                out.push(' ');
            }
            Value::Float(f) => {
                out.push_str(&f.to_string());
                out.push(' ');
            }
            Value::List(l) => {
                for v in l.borrow().iter() {
                    v.flat_text(out);
                }
            }
            Value::Tuple(t) => {
                for v in t.iter() {
                    v.flat_text(out);
                }
            }
            Value::Dict(d) => {
                for (k, v) in d.borrow().iter() {
                    out.push_str(k);
                    out.push(' ');
                    v.flat_text(out);
                }
            }
            Value::Struct(s) => {
                for (k, v) in s.fields.borrow().iter() {
                    out.push_str(k);
                    out.push(' ');
                    v.flat_text(out);
                }
            }
            Value::Enum(e) => {
                out.push_str(&e.variant);
                out.push(' ');
                for v in &e.payload {
                    v.flat_text(out);
                }
            }
            Value::Prompt(p) => {
                out.push_str(&p.text());
                out.push(' ');
            }
            _ => {}
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.repr())
    }
}
