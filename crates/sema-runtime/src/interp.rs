//! Tier-0 tree-walking interpreter core: state, expression evaluation, and
//! statement execution. Call machinery lives in calls.rs, value construction
//! in construct.rs, the mock model engine in engine.rs.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use sema_core::ast::*;
use sema_core::span::{SourceMap, Span};

use crate::engine::MockEngine;
use crate::env::Env;
use crate::errors::{rt_err, ExecResult, Flow, RtError};
use crate::journal::Journal;
use crate::rex;
use crate::value::*;

/// Deterministic "now" so run output never depends on wall clock
/// (2026-01-01T00:00:00Z).
pub const FIXED_EPOCH: i64 = 1_767_225_600;

pub struct StructInfo {
    pub decl: Rc<StructDecl>,
    pub module: String,
}

/// A `with budget(...)` scope: a usage accumulator plus optional hard caps.
pub struct BudgetFrame {
    pub acc: Rc<StructVal>,
    pub cap_tokens: Option<i64>,
    pub cap_calls: Option<i64>,
}

pub struct EnumInfo {
    pub variants: Vec<String>,
}

#[derive(Clone)]
pub struct SuiteInfo {
    pub decl: Rc<SuiteDecl>,
    pub module: String,
}

/// A declared `trait` (§3.9): its supertraits and its methods. Required methods
/// are signature-only (`sig_only`); default (provided) methods carry a body and
/// are grafted onto any conforming type that does not override them. Static
/// conformance (required-method coverage) is checked in `check.rs` off the AST;
/// this registry drives runtime default-method grafting.
pub struct TraitInfo {
    /// Supertrait names (`trait Ord (Eq):` → ["Eq"]).
    pub supertraits: Vec<String>,
    /// Every method declared in the trait body, required and default alike;
    /// `def.sig_only` distinguishes them.
    pub methods: Vec<Rc<FnDef>>,
    pub module: String,
}

impl TraitInfo {
    /// The default (provided) methods — those with an executable body.
    pub fn defaults(&self) -> impl Iterator<Item = &Rc<FnDef>> {
        self.methods.iter().filter(|m| !m.sig_only)
    }
}

pub struct BridgeInfo {
    pub decl: Rc<BridgeDecl>,
    pub module: String,
}

pub struct OperatorInfo {
    pub decl: Rc<OperatorDecl>,
    pub module: String,
    pub left: String,
    pub right: String,
}

/// Evaluation context: the module we are executing in plus the scope chain.
#[derive(Clone)]
pub struct Ctx {
    pub module: String,
    pub env: Env,
}

/// A semantic pipeline: pre-processors transform the query before inference,
/// post-processors transform/validate the output (§5.30). Each is a callable
/// `Value` (function/lambda). A post-processor returning a `Value::Error`
/// triggers a bounded repair loop.
#[derive(Clone)]
pub struct SemPipeline {
    pub pre: Vec<Value>,
    pub post: Vec<Value>,
}

pub struct Interp {
    pub root: PathBuf,
    pub pkg: String,
    pub sources: BTreeMap<String, String>,
    pub module_envs: BTreeMap<String, Env>,
    pub structs: BTreeMap<String, StructInfo>,
    pub enums: BTreeMap<String, EnumInfo>,
    pub suites: BTreeMap<String, SuiteInfo>,
    /// Declared traits by name (§3.9): supertraits + required/default methods.
    pub traits: BTreeMap<String, TraitInfo>,
    /// Type name -> the traits it declares conformance to (struct/enum header
    /// list plus every `impl Trait for Type`). Drives default-method grafting
    /// and the `sema check` conformance obligation.
    pub conformances: BTreeMap<String, Vec<String>>,
    pub bridges: BTreeMap<String, BridgeInfo>,
    pub operators: Vec<OperatorInfo>,
    /// monitored fn name -> monitor names (§5.9).
    pub monitors: BTreeMap<String, Vec<String>>,
    /// Live conformal test martingale per monitor (§5.9).
    pub monitor_state: BTreeMap<String, crate::suites_rt::MonitorRun>,
    /// Registered collectors: buffered tap values + export config (§5.16).
    pub collectors: BTreeMap<String, crate::suites_rt::CollectorState>,
    /// Registered protocols: session-type state machines (§5.12).
    pub protocols: BTreeMap<String, crate::suites_rt::ProtocolDef>,
    /// All `equation` declarations in the program (for cross-equation calls).
    pub equations: Vec<Rc<sema_core::math_ast::EquationDef>>,
    /// Struct/impl instance methods: type name -> method name -> (def, module).
    /// Backs `x.method()` dispatch and the semantic coercion protocol (§5.30).
    pub methods: BTreeMap<String, BTreeMap<String, (Rc<FnDef>, String)>>,
    pub journal: Journal,
    pub engine: MockEngine,
    /// Active policy stack (meet of all entries is enforced).
    pub policies: Vec<Rc<PolicyVal>>,
    /// Declared effect rows for the currently executing Sema call stack.
    pub effect_stack: Vec<Vec<String>>,
    /// Literal scope arguments retained for operations such as
    /// `code.exec("agent-sandbox")` whose authority is instance-specific.
    pub effect_scope_stack: Vec<Vec<(String, Vec<String>)>>,
    /// Active semantic-pipeline stack (pre/post processors, §5.30).
    pub pipelines: Vec<SemPipeline>,
    pub di_cache: BTreeMap<String, Value>,
    /// Template rendering sink: (current role, collected lines).
    pub template_sink: Option<(String, Vec<(String, String)>)>,
    /// Container in scope from the active `@Container` decorator, if any.
    pub active_container: Option<String>,
    pub depth: usize,
    /// Legacy compatibility flag; unknown callees still fail loudly.
    pub permissive: bool,
    /// Active usage meters (§3.6, design ⑦): a stack of accumulator structs, one
    /// per `with meter as u` scope. Every model call adds its usage to all frames,
    /// so `u.total_tokens`/`u.total_calls`/`u.cost` reflect the block's spend
    /// without threading `(result, usage)` tuples.
    pub meter_stack: Vec<Rc<StructVal>>,
    /// Active budget scopes: like meters, but with a hard cap that raises
    /// `BudgetExceeded` when a model call pushes spend past `cap_tokens`/`cap_calls`.
    pub budget_stack: Vec<BudgetFrame>,
    /// In-process key/value store backing the `memory` namespace (§3.6): a real
    /// per-run store so `memory.set`/`memory.get`/`memory.search` work instead of
    /// journaling and returning None.
    pub memory: BTreeMap<String, Value>,
    /// Real embedded SQLite database backing the `db` namespace (§3.6), opened
    /// lazily at `<root>/.sema/db.sqlite` on first use. `db.exec` runs statements,
    /// `db.query`/`db.read` return rows as dicts.
    pub db_conn: Option<rusqlite::Connection>,
    /// Project configuration + smart defaults (§5.38): engine params, stream
    /// compaction defaults, and the capability→model registry.
    pub config: crate::config::Config,
    /// Strict mode (`SEMA_STRICT=1`): recoverable degradations (a mis-estimated
    /// budget, a failed stream window) become hard errors instead of logged
    /// warnings. Off in production so the system self-heals; on in test/debug so
    /// nothing is masked (§5.40).
    pub strict: bool,
    /// Opt-in bytecode VM (§5.36): when set, compilable functions run on the VM
    /// instead of the tree-walker (identical semantics, less overhead).
    pub use_vm: bool,
    /// Per-function compilation cache, keyed by `Rc<FnDef>` identity. `None`
    /// means "tried, not compilable → tree-walk".
    pub chunks: std::collections::HashMap<usize, Option<Rc<crate::bytecode::Chunk>>>,
    /// Live MCP server sessions (§5.42): index = the handle returned to the
    /// program; `None` = closed. Children are killed on close / at program end.
    pub mcp_sessions: Vec<Option<crate::skills::McpSession>>,
    /// Real model backend behind the config registry (§5.43): drives the agent
    /// loop / compaction with a real GGUF model when configured + feature-linked,
    /// else a zero-cost stub that defers to the mock.
    pub real: crate::realmodel::RealBackend,
    /// Persistent Python worker (§5.44): a warm process reused across all
    /// `python.*` calls; holds object handles so Python classes are usable
    /// natively. Started lazily; killed on drop.
    pub py: Option<crate::pybridge::PyWorker>,
    /// Declarative `bridge` modules already loaded into a foreign worker
    /// (`module::bridge` cache ids), so a module's source loads exactly once.
    pub bridge_loaded: std::collections::BTreeSet<String>,
    /// Persistent Node worker for `js.component` bridges. Started lazily.
    pub js: Option<crate::jsbridge::JsWorker>,
    /// Loaded C ABI shared libraries by resolved path (`c.abi` bridges).
    pub c_libs: BTreeMap<String, std::rc::Rc<crate::cabi::CLib>>,
    /// The most recent caught/propagated error, with its call frames (§5.48).
    /// Backs the `trace` keyword: the LLM-ready self-repair packet.
    pub last_error: Option<crate::trace::CapturedError>,
    /// Debug session state when running under the DAP server (§5.48): breakpoints,
    /// the live frame stack, and stepping mode. `None` in normal runs (zero cost).
    pub dbg: Option<crate::dap::DebugState>,
    /// >0 while evaluating a contract (`require`/`ensure`/`check`). A function
    /// called during contract evaluation runs its body but skips its *own*
    /// contracts, so a self-referential property like `ensure f(x) == f(y)` does
    /// not infinitely recurse or re-check (§5.7).
    pub contract_depth: usize,
    /// User-registered capability providers (§5.52): capability name (embed /
    /// generate / transcribe / caption / ocr / vqa) → `(fn_name, module)` of the
    /// Sema function that implements it, from a `@provides("cap")` decorator. The
    /// config-registry seams consult this FIRST, so a user overrides any backend
    /// in Sema (the provider can call Python, a native binding, or an HTTP API).
    pub capability_providers: BTreeMap<String, (String, String)>,
    /// Capabilities currently served by their provider — a re-entrancy guard so a
    /// provider that itself calls the same capability falls through to the default
    /// backend instead of recursing into itself.
    pub active_providers: std::collections::BTreeSet<String>,
    /// Number of sealed Cortex root policies at the bottom of `policies`
    /// (program-immutable). `with policy`/`@Policy` push above these and can only
    /// shrink authority. 0 = ungoverned (bare `sema run`); see governor.rs.
    pub sealed_policies: usize,
    /// True when the sealed root is an admin posture (bypasses the taint watermark).
    pub root_admin: bool,
    /// Effects the sealed root grants only with approval; headless (no endpoint)
    /// they fail closed to deny (mirrors policy_bridge headless-deny).
    pub root_approval: Vec<String>,
    /// Command denylist from the active posture (checked in the proc/code sinks).
    pub root_denied_commands: Vec<String>,
    /// Cortex governor socket/URL for interactive approval + audit; None = headless.
    pub policy_endpoint: Option<String>,
    /// Per-frame taint watermark (§3.5, bounded): set when a model/net/ffi source
    /// runs in the frame; an exec/proc sink in a tainted governed frame is denied.
    pub frame_taint: Vec<bool>,
    /// Sealed root grants network egress (drives the L2 sandbox net rule).
    pub root_allow_net: bool,
    /// Sealed root grants filesystem writes (drives the L2 sandbox fs rule).
    pub root_allow_fs_write: bool,
    /// Monotonic id source for owned task handles in this interpreter run.
    pub next_task_id: u64,
    /// Active durable owner (nested circuits share the outer run aggregate).
    pub(crate) circuit_stack: Vec<crate::circuit::CircuitFrame>,
    /// Dynamic task nesting used to enforce the active circuit's depth bound.
    pub(crate) current_spawn_depth: u64,
    /// Work-tree parent for recursive task and agent grafting.
    pub(crate) current_work_parent: Option<String>,
}

impl Interp {
    pub fn menv(&self, module: &str) -> Env {
        self.module_envs.get(module).cloned().unwrap_or_default()
    }

    pub fn ctx(&self, module: &str) -> Ctx {
        Ctx {
            module: module.to_string(),
            env: self.menv(module),
        }
    }

    /// Render `span` from a module source for error messages.
    pub fn span_text(&self, module: &str, span: Span) -> String {
        self.sources
            .get(module)
            .and_then(|src| src.get(span.start as usize..span.end as usize))
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    }

    pub fn locate(&self, module: &str, span: Span) -> String {
        match self.sources.get(module) {
            Some(src) => {
                let (line, col) = SourceMap::new(src).locate(span.start);
                format!("{module}.sema:{line}:{col}")
            }
            None => module.to_string(),
        }
    }

    pub fn err_at<T>(&self, ctx: &Ctx, span: Span, kind: &str, msg: &str) -> ExecResult<T> {
        rt_err(
            kind,
            format!("{} [{}]", msg, self.locate(&ctx.module, span)),
        )
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    pub fn eval(&mut self, ctx: &Ctx, e: &Expr) -> ExecResult<Value> {
        match &e.kind {
            ExprKind::Lit(l) => Ok(lit_value(l)),
            ExprKind::Name(n) => self.lookup(ctx, n, e.span),
            ExprKind::FString(parts) => self.eval_fstring(ctx, parts),
            ExprKind::SqlString(s) => Ok(Value::str(s.clone())),
            ExprKind::List(items) => Ok(Value::list(self.eval_seq(ctx, items)?)),
            ExprKind::Tuple(items) => {
                let mut out = Vec::new();
                for it in items {
                    out.push(self.eval(ctx, it)?);
                }
                Ok(Value::tuple(out))
            }
            ExprKind::Set(items) => {
                let mut out = Vec::new();
                for v in self.eval_seq(ctx, items)? {
                    if !out.iter().any(|x: &Value| x.eq_val(&v)) {
                        out.push(v);
                    }
                }
                Ok(Value::list(out))
            }
            ExprKind::Spread(_) => self.err_at(
                ctx,
                e.span,
                "SyntaxError",
                "'...' spread is only valid inside a list, set, or call",
            ),
            ExprKind::SemIndex { obj, query } => {
                let subject = self.eval(ctx, obj)?;
                let q = self.eval(ctx, query)?;
                self.semantic_op(ctx, "select", subject, q, Vec::new(), e.span)
            }
            ExprKind::Dict(pairs) => {
                let mut map = BTreeMap::new();
                for (k, v) in pairs {
                    let key = self.eval(ctx, k)?.display();
                    map.insert(key, self.eval(ctx, v)?);
                }
                Ok(Value::Dict(Rc::new(std::cell::RefCell::new(map))))
            }
            ExprKind::Attr { obj, name } => {
                let base = self.eval(ctx, obj)?;
                self.eval_attr(ctx, &base, name, e.span)
            }
            ExprKind::Index { obj, index } => {
                let base = self.eval(ctx, obj)?;
                let idx = self.eval(ctx, index)?;
                self.eval_index(ctx, &base, &idx, e.span)
            }
            ExprKind::Slice {
                obj,
                start,
                stop,
                step,
            } => {
                let base = self.eval(ctx, obj)?;
                let s = match start {
                    Some(x) => Some(self.eval(ctx, x)?),
                    None => None,
                };
                let e2 = match stop {
                    Some(x) => Some(self.eval(ctx, x)?),
                    None => None,
                };
                let st = match step {
                    Some(x) => Some(self.eval(ctx, x)?),
                    None => None,
                };
                self.eval_slice(ctx, &base, s.as_ref(), e2.as_ref(), st.as_ref(), e.span)
            }
            ExprKind::Call { func, args } => self.eval_call(ctx, func, args, e.span),
            ExprKind::Unary { op, expr } => {
                let v = self.eval(ctx, expr)?;
                match op {
                    UnaryOp::Not => Ok(Value::Bool(!v.truthy())),
                    UnaryOp::SemNot => {
                        self.semantic_op(ctx, "logic_not", v, Value::str(""), Vec::new(), e.span)
                    }
                    UnaryOp::BitNot => match v {
                        Value::Int(i) => Ok(Value::Int(!i)),
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        other => self.err_at(
                            ctx,
                            e.span,
                            "TypeError",
                            &format!("cannot bitnot {}", other.type_name()),
                        ),
                    },
                    UnaryOp::Neg => match v {
                        Value::Int(i) => Ok(Value::Int(-i)),
                        Value::Float(f) => Ok(Value::Float(-f)),
                        other => self.err_at(
                            ctx,
                            e.span,
                            "TypeError",
                            &format!("cannot negate {}", other.type_name()),
                        ),
                    },
                }
            }
            ExprKind::Binary { op, left, right } => self.eval_binary(ctx, *op, left, right, e.span),
            ExprKind::Sim { left, right, with } => {
                let l = self.eval(ctx, left)?;
                let r = self.eval(ctx, right)?;
                for (_, v) in with {
                    self.eval(ctx, v)?; // judge=... evaluated for effect
                }
                // `~=` is coercion-aware: cosine of the two semantic embeddings,
                // so a type that defines `embed` (an Image, a document) is
                // compared as vectors (§5.30).
                let score = self.semantic_similarity(ctx, &l, &r)?;
                Ok(Value::Sim(score))
            }
            ExprKind::Tap { value, sink } => {
                let v = self.eval(ctx, value)?;
                self.record_tap(ctx, sink, &v)?;
                Ok(v)
            }
            // `then if cond else else_` — only the taken branch is evaluated.
            ExprKind::Cond { then, cond, else_ } => {
                if self.eval(ctx, cond)?.truthy() {
                    self.eval(ctx, then)
                } else {
                    self.eval(ctx, else_)
                }
            }
            // `value is Type` / `value is not Type` — runtime type/conformance test.
            ExprKind::Is {
                value,
                type_name,
                negated,
            } => {
                let v = self.eval(ctx, value)?;
                let yes = self.value_conforms(&v, type_name);
                Ok(Value::Bool(if *negated { !yes } else { yes }))
            }
            ExprKind::Try(inner) => {
                let v = self.eval(ctx, inner)?;
                match &v {
                    Value::Enum(en) if en.enum_name == "Result" && en.variant == "Ok" => {
                        Ok(en.payload.first().cloned().unwrap_or(Value::None))
                    }
                    Value::Enum(en) if en.enum_name == "Result" && en.variant == "Err" => {
                        Err(Flow::Return(v.clone()))
                    }
                    Value::Enum(en) if en.enum_name == "Option" && en.variant == "Some" => {
                        Ok(en.payload.first().cloned().unwrap_or(Value::None))
                    }
                    Value::None => Err(Flow::Return(Value::None)),
                    _ => Ok(v),
                }
            }
            ExprKind::Lambda { params, body } => Ok(Value::Lambda(Rc::new(LambdaVal {
                params: params.iter().map(|p| p.name.clone()).collect(),
                body: (**body).clone(),
                env: ctx.env.clone(),
                module: ctx.module.clone(),
                policies: self.policies.clone(),
            }))),
            ExprKind::Parallel {
                iterable,
                op,
                init,
                lambda,
                ..
            } => self.eval_parallel(ctx, iterable, op, init.as_deref(), lambda, e.span),
            ExprKind::ParallelComprehension(inner) => {
                if let Some(result) =
                    self.try_isolated_agent_parallel_comprehension(ctx, inner, e.span)
                {
                    return result;
                }
                // fail_fast sequential execution; errors become ParallelError.
                match self.eval(ctx, inner) {
                    Ok(v) => Ok(v),
                    Err(Flow::Error(err)) => Err(Flow::Error(RtError::with_evidence(
                        "ParallelError",
                        format!("parallel batch aborted: {}", err.message()),
                        vec![err.value],
                    ))),
                    Err(other) => Err(other),
                }
            }
            ExprKind::Comprehension {
                kind,
                key,
                value,
                pattern,
                iter,
                cond,
            } => self.eval_comprehension(
                ctx,
                kind,
                key,
                value.as_deref(),
                pattern,
                iter,
                cond.as_deref(),
            ),
            ExprKind::Spawn(inner) => {
                self.check_effect_op(ctx, e.span, "agent.spawn")?;
                let spawn_depth = self.current_spawn_depth + 1;
                if let Some(frame) = self.circuit_stack.last_mut() {
                    frame
                        .check_spawn(spawn_depth)
                        .map_err(|message| Flow::Error(RtError::new("BudgetExceeded", message)))?;
                }
                let id = self.next_task_id;
                self.next_task_id += 1;
                let task = Rc::new(TaskVal {
                    id,
                    spawn_depth,
                    state: std::cell::RefCell::new(TaskState::Pending {
                        expr: (**inner).clone(),
                        module: ctx.module.clone(),
                        env: ctx.env.clone(),
                    }),
                });
                let parent = self
                    .current_work_parent
                    .clone()
                    .unwrap_or_else(|| "root".to_string());
                if let Some(frame) = self.circuit_stack.last_mut() {
                    frame
                        .register_task(task.clone(), parent)
                        .map_err(|message| {
                            Flow::Error(RtError::new("CircuitStoreError", message))
                        })?;
                }
                Ok(Value::Task(task))
            }
            ExprKind::Validate { value, body } => self.eval_validate(ctx, value, body),
            ExprKind::Semantics(args) => {
                let (verdict, _) = self.eval_semantics(ctx, args, "semantics")?;
                Ok(Value::Bool(verdict))
            }
            ExprKind::Inject { ty, named } => {
                let ty_name = type_last_name(ty);
                self.di_resolve(ctx, &ty_name, named.as_deref(), e.span)
            }
        }
    }

    pub fn lookup(&mut self, ctx: &Ctx, name: &str, span: Span) -> ExecResult<Value> {
        if let Some(v) = ctx.env.get(name) {
            return Ok(v);
        }
        if crate::prelude::is_prelude_name(name) {
            return Ok(crate::prelude::prelude_value(name));
        }
        // A stdlib library module used without an explicit import (§5.35): a
        // clear error, not a silent permissive stub.
        if crate::prelude::is_stdlib_module(name) {
            return self.err_at(
                ctx,
                span,
                "NameError",
                &format!("module '{name}' used without import — add `import {name}` at the top"),
            );
        }
        // Common Python-ism: capitalized booleans / null. Sema uses lowercase
        // `true`/`false` (keywords) and `None` (the Option empty variant), so
        // these are undefined names — surface a fix-it instead of a bare typo.
        if let Some(fix) = python_literal_fixit(name) {
            return self.err_at(ctx, span, "NameError", &fix);
        }
        // A bare undefined name used as a *value* is always a NameError — a typo
        // must not silently become a callable stub. Permissive-mode stubs are
        // created only for names in *call* position (`eval_call`), where the
        // corpus's illustrative helpers (read_book, fetch_*, ...) live.
        self.err_at(ctx, span, "NameError", &format!("undefined name '{name}'"))
    }

    /// True iff `v`'s runtime type is exactly `name` or conforms to trait `name`
    /// (transitively through supertraits) — the `is` operator's test (§3.9).
    pub fn value_conforms(&self, v: &Value, name: &str) -> bool {
        let tn = v.type_name();
        tn == name || self.type_conforms(&tn, name)
    }

    /// Whether concrete type `ty` conforms to trait `trait_name`, following the
    /// declared conformance set and supertrait chains.
    pub fn type_conforms(&self, ty: &str, trait_name: &str) -> bool {
        let mut seen: Vec<String> = Vec::new();
        let mut queue: Vec<String> = self.conformances.get(ty).cloned().unwrap_or_default();
        while let Some(t) = queue.pop() {
            if t == trait_name {
                return true;
            }
            if seen.contains(&t) {
                continue;
            }
            seen.push(t.clone());
            if let Some(info) = self.traits.get(&t) {
                for s in &info.supertraits {
                    queue.push(s.clone());
                }
            }
        }
        false
    }

    /// Resolve a name used in *call* position. Like `lookup`, with method-form
    /// diagnostics for common collection operations.
    pub(crate) fn lookup_callee(&mut self, ctx: &Ctx, name: &str, span: Span) -> ExecResult<Value> {
        if let Some(v) = ctx.env.get(name) {
            return Ok(v);
        }
        if crate::prelude::is_prelude_name(name) {
            return Ok(crate::prelude::prelude_value(name));
        }
        // Common collection/string operations are *methods* in Sema, not free
        // functions. Calling `append(xs, x)` used to silently become a no-op
        // stub — a hidden error. Surface it with the method form instead.
        const METHOD_OPS: &[&str] = &[
            "append", "push", "pop", "insert", "remove", "extend", "keys", "values", "items",
            "get", "map", "filter", "reduce", "contains", "sort", "reverse", "add", "union",
        ];
        if METHOD_OPS.contains(&name) {
            return self.err_at(
                ctx,
                span,
                "NameError",
                &format!("'{name}' is a method, not a free function — call it as `x.{name}(...)'"),
            );
        }
        self.lookup(ctx, name, span)
    }

    fn eval_fstring(&mut self, ctx: &Ctx, parts: &[FStringPart]) -> ExecResult<Value> {
        let mut out = String::new();
        for part in parts {
            match part {
                FStringPart::Lit(s) => out.push_str(s),
                FStringPart::Expr { expr, format } => {
                    let v = self.eval(ctx, expr)?;
                    out.push_str(&format_value(&v, format.as_deref()));
                }
            }
        }
        Ok(Value::str(out))
    }

    fn eval_binary(
        &mut self,
        ctx: &Ctx,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        span: Span,
    ) -> ExecResult<Value> {
        // Short-circuit boolean ops first.
        match op {
            BinOp::And => {
                let l = self.eval(ctx, left)?;
                if !l.truthy() {
                    return Ok(Value::Bool(false));
                }
                let r = self.eval(ctx, right)?;
                return Ok(Value::Bool(r.truthy()));
            }
            BinOp::Or => {
                let l = self.eval(ctx, left)?;
                if l.truthy() {
                    return Ok(Value::Bool(true));
                }
                let r = self.eval(ctx, right)?;
                return Ok(Value::Bool(r.truthy()));
            }
            _ => {}
        }
        let l = self.eval(ctx, left)?;
        let r = self.eval(ctx, right)?;
        self.binary_values(ctx, op, l, r, span)
    }

    pub fn binary_values(
        &mut self,
        ctx: &Ctx,
        op: BinOp,
        l: Value,
        r: Value,
        span: Span,
    ) -> ExecResult<Value> {
        use BinOp::*;
        // Native tensor arithmetic with dimension safety (§5.32) takes priority
        // when either operand is a tensor.
        if matches!(l, Value::Tensor(_)) || matches!(r, Value::Tensor(_)) {
            if let Some(res) = self.tensor_binop(op, &l, &r, ctx, span) {
                return res;
            }
        }
        match op {
            SemLt => return self.semantic_op(ctx, "compare_lt", l, Value::str(""), vec![r], span),
            SemGt => return self.semantic_op(ctx, "compare_gt", l, Value::str(""), vec![r], span),
            SemLe => return self.semantic_op(ctx, "compare_le", l, Value::str(""), vec![r], span),
            SemGe => return self.semantic_op(ctx, "compare_ge", l, Value::str(""), vec![r], span),
            SemNe => return self.semantic_op(ctx, "compare_ne", l, Value::str(""), vec![r], span),
            SemAdd => return self.semantic_op(ctx, "combine", l, Value::str(""), vec![r], span),
            SemSub => return self.semantic_op(ctx, "remove", l, Value::str(""), vec![r], span),
            SemIn => return self.semantic_op(ctx, "member", l, Value::str(""), vec![r], span),
            SemAnd => return self.semantic_op(ctx, "logic_and", l, Value::str(""), vec![r], span),
            SemOr => return self.semantic_op(ctx, "logic_or", l, Value::str(""), vec![r], span),
            SemXor => return self.semantic_op(ctx, "logic_xor", l, Value::str(""), vec![r], span),
            Xor => return Ok(Value::Bool(l.truthy() ^ r.truthy())),
            Eq => return Ok(Value::Bool(l.eq_val(&r))),
            NotEq => return Ok(Value::Bool(!l.eq_val(&r))),
            In | NotIn => {
                let found = match &r {
                    Value::List(items) => items.borrow().iter().any(|x| x.eq_val(&l)),
                    Value::Tuple(items) => items.iter().any(|x| x.eq_val(&l)),
                    Value::Dict(map) => map.borrow().contains_key(&l.display()),
                    Value::Str(s) => s.contains(&l.display()),
                    _ => false,
                };
                return Ok(Value::Bool(if matches!(op, In) { found } else { !found }));
            }
            Lt | LtEq | Gt | GtEq => {
                if let (Some(a), Some(b)) = (l.as_f64(), r.as_f64()) {
                    let res = match op {
                        Lt => a < b,
                        LtEq => a <= b,
                        Gt => a > b,
                        _ => a >= b,
                    };
                    return Ok(Value::Bool(res));
                }
                if let (Value::Str(a), Value::Str(b)) = (&l, &r) {
                    let res = match op {
                        Lt => a < b,
                        LtEq => a <= b,
                        Gt => a > b,
                        _ => a >= b,
                    };
                    return Ok(Value::Bool(res));
                }
                return self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!("cannot compare {} and {}", l.type_name(), r.type_name()),
                );
            }
            _ => {}
        }
        // User-defined operators on struct operands (Money +/-, Book +/- Paper).
        // The right-operand type is matched with numeric-alias normalization so a
        // declared `f64`/`i64` param matches a runtime `float`/`int` value.
        if let (Value::Struct(ls), op_str) = (&l, op_symbol(op)) {
            if !op_str.is_empty() {
                let rt = r.type_name();
                let hit = self.operators.iter().position(|o| {
                    o.decl.op == op_str && o.left == ls.ty && type_name_matches(&o.right, &rt)
                });
                if let Some(idx) = hit {
                    return self.call_operator(idx, l.clone(), r.clone());
                }
            }
        }
        match (op, &l, &r) {
            // Integer arithmetic is *checked*: overflow raises `OverflowError`
            // rather than silently wrapping — Sema surfaces errors, never hides
            // them (§5.40). Division-by-zero forms raise typed errors too.
            (Add, Value::Int(a), Value::Int(b)) => match a.checked_add(*b) {
                Some(v) => Ok(Value::Int(v)),
                None => self.err_at(ctx, span, "OverflowError", "integer addition overflow"),
            },
            (Sub, Value::Int(a), Value::Int(b)) => match a.checked_sub(*b) {
                Some(v) => Ok(Value::Int(v)),
                None => self.err_at(ctx, span, "OverflowError", "integer subtraction overflow"),
            },
            (Mul, Value::Int(a), Value::Int(b)) => match a.checked_mul(*b) {
                Some(v) => Ok(Value::Int(v)),
                None => self.err_at(
                    ctx,
                    span,
                    "OverflowError",
                    "integer multiplication overflow",
                ),
            },
            (Mod, Value::Int(a), Value::Int(b)) => {
                if *b == 0 {
                    self.err_at(ctx, span, "DivisionByZero", "modulo by zero")
                } else {
                    // Python-style floored modulo: the result takes the sign of
                    // the divisor (`-7 % 3 == 2`), not the C/Rust remainder.
                    let r = a % b;
                    let r = if r != 0 && (r < 0) != (*b < 0) {
                        r + b
                    } else {
                        r
                    };
                    Ok(Value::Int(r))
                }
            }
            // Exponentiation: integer power stays integer for non-negative
            // exponents (checked — overflow / huge exponent raises), else float.
            (Pow, Value::Int(a), Value::Int(b)) if *b >= 0 => {
                match u32::try_from(*b).ok().and_then(|e| a.checked_pow(e)) {
                    Some(v) => Ok(Value::Int(v)),
                    None => self.err_at(
                        ctx,
                        span,
                        "OverflowError",
                        "integer exponentiation overflow",
                    ),
                }
            }
            (Pow, _, _) => match (l.as_f64(), r.as_f64()) {
                (Some(a), Some(b)) => Ok(Value::Float(a.powf(b))),
                _ => self.err_at(ctx, span, "TypeError", "non-numeric exponentiation"),
            },
            (Add, Value::Str(a), Value::Str(b)) => Ok(Value::str(format!("{a}{b}"))),
            (Add, Value::List(a), Value::List(b)) => {
                let mut out = a.borrow().clone();
                out.extend(b.borrow().iter().cloned());
                Ok(Value::list(out))
            }
            // Sequence repetition (`[x] * n`, `n * [x]`, `"ab" * n`) — Pythonic
            // and much faster than an append loop for building filled buffers.
            (Mul, Value::List(a), Value::Int(n)) | (Mul, Value::Int(n), Value::List(a)) => {
                let src = a.borrow();
                let count = (*n).max(0) as usize;
                let mut out = Vec::with_capacity(src.len() * count);
                for _ in 0..count {
                    out.extend(src.iter().cloned());
                }
                Ok(Value::list(out))
            }
            (Mul, Value::Str(s), Value::Int(n)) | (Mul, Value::Int(n), Value::Str(s)) => {
                Ok(Value::str(s.repeat((*n).max(0) as usize)))
            }
            (Div, _, _) => {
                let (a, b) = (l.as_f64(), r.as_f64());
                match (a, b) {
                    (Some(_), Some(b0)) if b0 == 0.0 => {
                        self.err_at(ctx, span, "DivisionByZero", "division by zero")
                    }
                    (Some(a0), Some(b0)) => Ok(Value::Float(a0 / b0)),
                    _ => self.err_at(ctx, span, "TypeError", "non-numeric division"),
                }
            }
            (Add | Sub | Mul | Mod, _, _) => match (l.as_f64(), r.as_f64()) {
                (Some(a), Some(b)) => {
                    if matches!(op, Mod) && b == 0.0 {
                        return self.err_at(ctx, span, "DivisionByZero", "modulo by zero");
                    }
                    Ok(Value::Float(match op {
                        Add => a + b,
                        Sub => a - b,
                        Mul => a * b,
                        _ => {
                            // Floored modulo (Python-style), sign of the divisor.
                            let r = a % b;
                            if r != 0.0 && (r < 0.0) != (b < 0.0) {
                                r + b
                            } else {
                                r
                            }
                        }
                    }))
                }
                _ => self.err_at(
                    ctx,
                    span,
                    "TypeError",
                    &format!(
                        "unsupported operands for {op:?}: {} and {}",
                        l.type_name(),
                        r.type_name()
                    ),
                ),
            },
            (BitOr | BitXor | BitAnd, Value::Int(a), Value::Int(b)) => Ok(Value::Int(match op {
                BitOr => a | b,
                BitXor => a ^ b,
                _ => a & b,
            })),
            // Shifts guard the shift amount (0..64): a negative or too-large shift
            // raises rather than panicking (debug) / masking silently (release).
            (Shl | Shr, Value::Int(a), Value::Int(b)) => {
                let shifted = u32::try_from(*b).ok().and_then(|s| {
                    if matches!(op, Shl) {
                        a.checked_shl(s)
                    } else {
                        a.checked_shr(s)
                    }
                });
                match shifted {
                    Some(v) => Ok(Value::Int(v)),
                    None => {
                        self.err_at(ctx, span, "ValueError", "shift amount out of range (0..64)")
                    }
                }
            }
            _ => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!(
                    "unsupported operands for {op:?}: {} and {}",
                    l.type_name(),
                    r.type_name()
                ),
            ),
        }
    }

    /// The generation seam (§5.43): produce a model turn for the agent loop.
    /// Uses the real GGUF model when configured (`[models] generate`/`tokenizer`
    /// in sema.toml + the `real-model` feature), else the deterministic mock —
    /// every capability/modality plugs in here the same way. `mock` is the
    /// fallback closure so the caller keeps its deterministic behaviour.
    /// A fresh usage accumulator struct (all counters zero) — the value bound by
    /// a `with meter`/`with budget` scope and updated on each model call.
    pub(crate) fn new_usage_acc() -> Rc<StructVal> {
        let mut m = BTreeMap::new();
        m.insert("prompt_tokens".to_string(), Value::Int(0));
        m.insert("completion_tokens".to_string(), Value::Int(0));
        m.insert("total_tokens".to_string(), Value::Int(0));
        m.insert("total_calls".to_string(), Value::Int(0));
        m.insert("cost".to_string(), Value::Float(0.0));
        Rc::new(StructVal {
            ty: "Usage".to_string(),
            fields: std::cell::RefCell::new(m),
        })
    }

    /// Attribute one model call's usage to every active meter and budget frame
    /// (§3.6). Token counts are word counts of the prompt/output — deterministic
    /// so the meter is testable; a real backend reports exact tokens. Cost uses
    /// the `[pricing] per_token` config rate (default $1/1M).
    pub(crate) fn record_model_usage(&self, prompt: &str, output: &str) {
        if self.meter_stack.is_empty() && self.budget_stack.is_empty() {
            return;
        }
        let p = prompt.split_whitespace().count() as i64;
        let c = output.split_whitespace().count() as i64;
        let rate = self
            .config
            .values
            .get("pricing.per_token")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(1e-6);
        let bump = |acc: &Rc<StructVal>| {
            let mut f = acc.fields.borrow_mut();
            let add_int = |f: &mut BTreeMap<String, Value>, k: &str, d: i64| {
                let cur = f
                    .get(k)
                    .and_then(|v| v.as_f64())
                    .map(|x| x as i64)
                    .unwrap_or(0);
                f.insert(k.to_string(), Value::Int(cur + d));
            };
            add_int(&mut f, "prompt_tokens", p);
            add_int(&mut f, "completion_tokens", c);
            add_int(&mut f, "total_tokens", p + c);
            add_int(&mut f, "total_calls", 1);
            let cost =
                f.get("cost").and_then(|v| v.as_f64()).unwrap_or(0.0) + (p + c) as f64 * rate;
            f.insert("cost".to_string(), Value::Float(cost));
        };
        for acc in &self.meter_stack {
            bump(acc);
        }
        for bf in &self.budget_stack {
            bump(&bf.acc);
        }
    }

    /// Merge usage reported by an isolated child session into every enclosing
    /// meter and circuit budget without sharing the child's Rc value graph.
    pub(crate) fn charge_isolated_usage(&self, calls: i64, tokens: i64) {
        let rate = self
            .config
            .values
            .get("pricing.per_token")
            .and_then(|value| value.parse::<f64>().ok())
            .unwrap_or(1e-6);
        let bump = |acc: &Rc<StructVal>| {
            let mut fields = acc.fields.borrow_mut();
            for (name, delta) in [
                ("prompt_tokens", tokens),
                ("total_tokens", tokens),
                ("total_calls", calls),
            ] {
                let current = fields.get(name).and_then(Value::as_f64).unwrap_or(0.0) as i64;
                fields.insert(name.to_string(), Value::Int(current + delta));
            }
            let cost =
                fields.get("cost").and_then(Value::as_f64).unwrap_or(0.0) + tokens as f64 * rate;
            fields.insert("cost".to_string(), Value::Float(cost));
        };
        for acc in &self.meter_stack {
            bump(acc);
        }
        for budget in &self.budget_stack {
            bump(&budget.acc);
        }
    }

    /// If any active budget frame is over its cap, a human-readable reason.
    pub(crate) fn budget_exceeded(&self) -> Option<String> {
        for bf in &self.budget_stack {
            let f = bf.acc.fields.borrow();
            if let Some(cap) = bf.cap_tokens {
                let spent = f
                    .get("total_tokens")
                    .and_then(|v| v.as_f64())
                    .map(|x| x as i64)
                    .unwrap_or(0);
                if spent > cap {
                    return Some(format!("token budget exceeded: {spent} > {cap}"));
                }
            }
            if let Some(cap) = bf.cap_calls {
                let spent = f
                    .get("total_calls")
                    .and_then(|v| v.as_f64())
                    .map(|x| x as i64)
                    .unwrap_or(0);
                if spent > cap {
                    return Some(format!("call budget exceeded: {spent} > {cap}"));
                }
            }
        }
        None
    }

    pub(crate) fn agent_generate(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        mock: impl FnOnce() -> String,
    ) -> String {
        let out = self.agent_generate_inner(prompt, max_tokens, mock);
        self.record_model_usage(prompt, &out);
        // A model call is an AI-assisted decision point — journal which model,
        // the request size, and a bounded preview so the outcome is
        // reconstructable post-hoc (EU AI Act Art. 12; §6.5).
        let model = self
            .config
            .models
            .get("generate")
            .cloned()
            .unwrap_or_else(|| "builtin-mock".into());
        self.journal.decision(
            "model.invoke",
            &[
                ("model", model),
                ("seed", self.config.seed.to_string()),
                ("max_tokens", max_tokens.to_string()),
                ("prompt_preview", preview(prompt, 96)),
                ("output_preview", preview(&out, 96)),
            ],
        );
        out
    }

    /// The effective heal-apply mode: `SEMA_HEAL_LIVE` env (`1`/`live` →
    /// in-process, `persistent` → durable) overrides `[heal] apply` in config.
    pub(crate) fn heal_mode(&self) -> crate::config::HealApply {
        use crate::config::HealApply;
        match std::env::var("SEMA_HEAL_LIVE").ok().as_deref() {
            Some("persistent") | Some("persist") | Some("durable") => HealApply::Persistent,
            Some("") | None => self.config.heal_apply,
            Some(_) => HealApply::Live, // any other truthy value → in-process
        }
    }

    /// Whether the runtime may hot-swap its own running code (§5.11 frontier).
    /// Off by default — live self-modification is an explicit, loud opt-in.
    pub(crate) fn live_patch_enabled(&self) -> bool {
        self.heal_mode().allows_live()
    }

    /// Whether applied patches are written to the durable ledger + replayed at
    /// load (`persistent` mode). `live` alone is in-process/ephemeral.
    pub(crate) fn persist_enabled(&self) -> bool {
        self.heal_mode().persists()
    }

    /// Parse `source` and install its function/method definitions into the live
    /// `module`, replacing any existing ones — the runtime literally rewrites its
    /// own running code. A currently-executing call finishes on its old body; the
    /// next call resolves the new one (Erlang-style hot code swap). Returns the
    /// names installed. The caller owns the capability gate (`live_patch_enabled`).
    pub(crate) fn install_patch_source(
        &mut self,
        module: &str,
        source: &str,
    ) -> Result<Vec<String>, String> {
        let parsed = sema_core::parser::parse(source)
            .map_err(|e| format!("patch parse error: {}", e.message))?;
        let env = self
            .module_envs
            .get(module)
            .cloned()
            .ok_or_else(|| format!("no live module '{module}'"))?;
        let mut names = Vec::new();
        for decl in &parsed.decls {
            match &decl.kind {
                DeclKind::Def(def) => {
                    env.declare(
                        &def.name,
                        Value::Fn(Rc::new(FnVal {
                            def: Rc::new((**def).clone()),
                            module: module.to_string(),
                            captured: None,
                        })),
                    );
                    names.push(def.name.clone());
                }
                DeclKind::Struct(s) => {
                    for stmt in &s.items {
                        if let StmtKind::Def(d) = &stmt.kind {
                            self.register_method(&s.name, d, module);
                            names.push(format!("{}.{}", s.name, d.name));
                        }
                    }
                }
                DeclKind::Enum(e) => {
                    for stmt in &e.items {
                        if let StmtKind::Def(d) = &stmt.kind {
                            self.register_method(&e.name, d, module);
                            names.push(format!("{}.{}", e.name, d.name));
                        }
                    }
                }
                DeclKind::Impl(i) => {
                    let ty = type_last_name(&i.for_type);
                    for stmt in &i.items {
                        if let StmtKind::Def(d) = &stmt.kind {
                            self.register_method(&ty, d, module);
                            names.push(format!("{ty}.{}", d.name));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(names)
    }

    /// Install a patch into the running program and, in `persistent` mode, write
    /// it to the durable ledger (survives restarts). Returns the count installed.
    pub(crate) fn apply_live_patch(
        &mut self,
        module: &str,
        source: &str,
        reason: &str,
    ) -> Result<i64, String> {
        let names = self.install_patch_source(module, source)?;
        if !names.is_empty() && self.persist_enabled() {
            self.persist_patch(module, &names, source, reason);
        }
        Ok(names.len() as i64)
    }

    fn agent_generate_inner(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        mock: impl FnOnce() -> String,
    ) -> String {
        // A user-registered Sema provider wins (§5.52).
        if let Some(t) = self.provider_text(
            "generate",
            vec![Value::str(prompt), Value::Int(max_tokens as i64)],
        ) {
            return t;
        }
        let gguf = self
            .config
            .models
            .get("generate")
            .cloned()
            .unwrap_or_default();
        let tokenizer = self
            .config
            .models
            .get("tokenizer")
            .cloned()
            .unwrap_or_default();
        // Only attempt the real model if the config points at real files.
        let real_ready = !gguf.is_empty()
            && !tokenizer.is_empty()
            && self.root.join(&gguf).exists()
            && self.root.join(&tokenizer).exists();
        if real_ready {
            let g = self.root.join(&gguf).to_string_lossy().to_string();
            let t = self.root.join(&tokenizer).to_string_lossy().to_string();
            if let Some(out) = self.real.generate(&g, &t, prompt, max_tokens) {
                return out;
            }
        }
        mock()
    }

    /// Streaming generation seam (§5.25): like `agent_generate`, but `on_token`
    /// receives each decoded piece live so callers can show partial output. The
    /// real model streams token-by-token; the mock fallback streams word-by-word
    /// so behaviour is demonstrable + deterministic without a model.
    pub(crate) fn agent_generate_stream(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        mock: impl FnOnce() -> String,
        mut on_token: impl FnMut(&str),
    ) -> String {
        let gguf = self
            .config
            .models
            .get("generate")
            .cloned()
            .unwrap_or_default();
        let tokenizer = self
            .config
            .models
            .get("tokenizer")
            .cloned()
            .unwrap_or_default();
        let real_ready = !gguf.is_empty()
            && !tokenizer.is_empty()
            && self.root.join(&gguf).exists()
            && self.root.join(&tokenizer).exists();
        if real_ready {
            let g = self.root.join(&gguf).to_string_lossy().to_string();
            let t = self.root.join(&tokenizer).to_string_lossy().to_string();
            if let Some(out) = self
                .real
                .generate_stream(&g, &t, prompt, max_tokens, &mut on_token)
            {
                return out;
            }
        }
        // Mock path: split the deterministic output into whitespace-preserving
        // word chunks and emit them one at a time.
        let full = mock();
        for (i, word) in full.split_inclusive(' ').enumerate() {
            let _ = i;
            on_token(word);
        }
        full
    }

    /// The embedding seam (§5.43): embed text with the configured model. If
    /// `[models] embed` is a real model id (contains `/`, e.g. an HF repo) and
    /// the `real-model` feature is linked, use the real candle embedder; else the
    /// deterministic built-in hash embedder. Every embed path routes here.
    pub(crate) fn embed_seam(&mut self, text: &str) -> Vec<f64> {
        // A user-registered Sema provider wins (§5.52).
        if let Some(v) = self.provider_embed(text) {
            return v;
        }
        let id = self.config.models.get("embed").cloned().unwrap_or_default();
        if id.contains('/') {
            if let Some(v) = self.real.embed(&id, text) {
                return v;
            }
        }
        self.engine.embed(text)
    }

    /// The vision seam (§5.43): caption an image natively with candle BLIP when
    /// `[models] vision` is configured (an HF repo id) + the real-model feature.
    pub(crate) fn caption_seam(&mut self, image_path: &str) -> Option<String> {
        if let Some(t) = self.provider_text("caption", vec![Value::str(image_path)]) {
            return Some(t);
        }
        let id = self
            .config
            .models
            .get("vision")
            .cloned()
            .unwrap_or_default();
        if id.contains('/') {
            let p = self.root.join(image_path).to_string_lossy().to_string();
            return self.real.caption(&id, &p);
        }
        None
    }

    /// The OCR seam (§5.43): recognize text in an image natively with candle
    /// TrOCR when `[models] ocr` is an HF repo id + the real-model feature.
    pub(crate) fn ocr_seam(&mut self, image_path: &str) -> Option<String> {
        if let Some(t) = self.provider_text("ocr", vec![Value::str(image_path)]) {
            return Some(t);
        }
        let id = self.config.models.get("ocr").cloned().unwrap_or_default();
        if id.contains('/') {
            let p = self.root.join(image_path).to_string_lossy().to_string();
            return self.real.ocr(&id, &p);
        }
        None
    }

    /// The VQA seam (§5.43): answer a question about an image natively with candle
    /// moondream when `[models] vqa` is an HF repo id + the real-model feature.
    pub(crate) fn vqa_seam(&mut self, image_path: &str, question: &str) -> Option<String> {
        if let Some(t) =
            self.provider_text("vqa", vec![Value::str(image_path), Value::str(question)])
        {
            return Some(t);
        }
        let id = self.config.models.get("vqa").cloned().unwrap_or_default();
        if id.contains('/') {
            let p = self.root.join(image_path).to_string_lossy().to_string();
            return self.real.vqa(&id, &p, question);
        }
        None
    }

    /// The STT seam (§5.43): transcribe a WAV natively with candle Whisper when
    /// `[models] stt` is configured (an HF repo id) + the real-model feature.
    /// Returns None otherwise (caller can use the SDK's Python path).
    pub(crate) fn transcribe_seam(&mut self, wav_path: &str) -> Option<String> {
        if let Some(t) = self.provider_text("transcribe", vec![Value::str(wav_path)]) {
            return Some(t);
        }
        let id = self.config.models.get("stt").cloned().unwrap_or_default();
        if id.contains('/') || id.contains("whisper") {
            let abs = self.root.join(wav_path);
            let p = abs.to_string_lossy().to_string();
            return self.real.transcribe(&id, &p);
        }
        None
    }

    /// Streaming STT seam (§5.25): emit each 30 s window's transcript via
    /// `on_segment` as it decodes. Returns the full transcript, or None if no STT
    /// model is configured.
    pub(crate) fn transcribe_stream_seam(
        &mut self,
        wav_path: &str,
        on_segment: impl FnMut(&str),
    ) -> Option<String> {
        let id = self.config.models.get("stt").cloned().unwrap_or_default();
        if id.contains('/') || id.contains("whisper") {
            let p = self.root.join(wav_path).to_string_lossy().to_string();
            return self.real.transcribe_stream(&id, &p, on_segment);
        }
        None
    }

    /// Record a recoverable degradation. It is ALWAYS surfaced — journaled and
    /// printed to stderr — so nothing is ever silently swallowed. In strict mode
    /// it becomes a hard error instead, for debugging (§5.40). Returns Ok(()) in
    /// lenient mode (caller then applies its safe fallback), Err in strict mode.
    pub(crate) fn degrade(
        &mut self,
        ctx: &Ctx,
        span: Span,
        kind: &str,
        msg: &str,
    ) -> ExecResult<()> {
        // A degrade-and-recover is a governed decision: the system chose to
        // continue in a reduced mode rather than fail (Art. 12 traceability).
        self.journal.decision(
            "degrade",
            &[("kind", kind.to_string()), ("detail", msg.to_string())],
        );
        if self.strict {
            return self.err_at(
                ctx,
                span,
                "StrictDegrade",
                &format!("{kind}: {msg} (SEMA_STRICT)"),
            );
        }
        eprintln!("[sema:warn] {kind}: {msg} (recovered; set SEMA_STRICT=1 to fail hard)");
        Ok(())
    }

    /// Get the compiled chunk for a function, compiling on first call and
    /// caching the result (a chunk, or `None` if not VM-compilable). A name is
    /// treated as a global (resolved at runtime) if it is a prelude/stdlib name
    /// or lives in the function's module scope; anything else assigned in the
    /// body is a local slot.
    pub(crate) fn get_or_compile(
        &mut self,
        module: &str,
        def: &Rc<FnDef>,
    ) -> Option<Rc<crate::bytecode::Chunk>> {
        let key = Rc::as_ptr(def) as usize;
        if let Some(entry) = self.chunks.get(&key) {
            return entry.clone();
        }
        let menv = self.menv(module);
        let is_global = |n: &str| {
            crate::prelude::is_prelude_name(n)
                || crate::prelude::is_stdlib_module(n)
                || menv.get(n).is_some()
        };
        let compiled = crate::bytecode::try_compile(def, &is_global).map(Rc::new);
        self.chunks.insert(key, compiled.clone());
        compiled
    }

    /// Materialize a value's iteration elements (shared by the tree-walker's
    /// `for` and the bytecode VM's `GetIter`), so both iterate identically.
    pub(crate) fn vm_iter(&mut self, ctx: &Ctx, v: &Value, span: Span) -> ExecResult<Vec<Value>> {
        match v {
            Value::List(items) => Ok(items.borrow().clone()),
            Value::Tuple(items) => Ok(items.to_vec()),
            Value::Dict(map) => Ok(map.borrow().keys().map(|k| Value::str(k.clone())).collect()),
            Value::Str(s) => Ok(s.chars().map(|c| Value::str(c.to_string())).collect()),
            Value::Tensor(t) => Ok(t.data.iter().map(|x| Value::Float(*x)).collect()),
            _ => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("{} is not iterable", v.type_name()),
            ),
        }
    }

    /// `obj[idx] = val` for the VM's `StoreIndex` — the same semantics as the
    /// tree-walker's index-assignment branch.
    pub(crate) fn vm_set_index(
        &mut self,
        ctx: &Ctx,
        base: &Value,
        idx: &Value,
        val: Value,
        span: Span,
    ) -> ExecResult<()> {
        match (base, idx) {
            (Value::List(items), Value::Int(i)) => {
                let mut items = items.borrow_mut();
                let n = items.len() as i64;
                let real = if *i < 0 { n + i } else { *i };
                if real < 0 || real >= n {
                    return self.err_at(ctx, span, "IndexError", "assignment index out of range");
                }
                items[real as usize] = val;
                Ok(())
            }
            (Value::Dict(map), key) => {
                map.borrow_mut().insert(key.display(), val);
                Ok(())
            }
            _ => self.err_at(ctx, span, "TypeError", "unsupported index assignment"),
        }
    }

    /// `len(v)` for the VM's `Len` opcode.
    pub(crate) fn vm_len(&self, v: &Value) -> i64 {
        match v {
            Value::List(l) => l.borrow().len() as i64,
            Value::Tuple(t) => t.len() as i64,
            Value::Dict(m) => m.borrow().len() as i64,
            Value::Str(s) => s.chars().count() as i64,
            Value::Tensor(t) => t.data.len() as i64,
            _ => 0,
        }
    }

    /// `obj[start:stop:step]` over sequences, Python-style: negative indices count
    /// from the end, bounds are clamped, and a negative step reverses.
    pub(crate) fn eval_slice(
        &mut self,
        ctx: &Ctx,
        base: &Value,
        start: Option<&Value>,
        stop: Option<&Value>,
        step: Option<&Value>,
        span: Span,
    ) -> ExecResult<Value> {
        // Resolve the step (default 1; zero is an error).
        let step_i = match step {
            Some(Value::Int(s)) => *s,
            None => 1,
            Some(_) => return self.err_at(ctx, span, "TypeError", "slice step must be an integer"),
        };
        if step_i == 0 {
            return self.err_at(ctx, span, "ValueError", "slice step cannot be zero");
        }
        let to_i = |v: Option<&Value>| -> Result<Option<i64>, ()> {
            match v {
                Some(Value::Int(i)) => Ok(Some(*i)),
                None => Ok(None),
                Some(_) => Err(()),
            }
        };
        let (s_raw, e_raw) = match (to_i(start), to_i(stop)) {
            (Ok(a), Ok(b)) => (a, b),
            _ => return self.err_at(ctx, span, "TypeError", "slice indices must be integers"),
        };

        // Python slice-bounds resolution for a sequence of length `len`.
        fn bounds(len: i64, start: Option<i64>, stop: Option<i64>, step: i64) -> (i64, i64, i64) {
            let clamp = |i: i64, lo: i64, hi: i64| i.max(lo).min(hi);
            let norm = |i: i64| if i < 0 { i + len } else { i };
            if step > 0 {
                let s = start.map(|i| clamp(norm(i), 0, len)).unwrap_or(0);
                let e = stop.map(|i| clamp(norm(i), 0, len)).unwrap_or(len);
                (s, e, step)
            } else {
                let s = start
                    .map(|i| clamp(norm(i), -1, len - 1))
                    .unwrap_or(len - 1);
                let e = stop.map(|i| clamp(norm(i), -1, len - 1)).unwrap_or(-1);
                (s, e, step)
            }
        }
        let take = |len: i64| -> Vec<usize> {
            let (s, e, st) = bounds(len, s_raw, e_raw, step_i);
            let mut idxs = Vec::new();
            let mut i = s;
            if st > 0 {
                while i < e {
                    idxs.push(i as usize);
                    i += st;
                }
            } else {
                while i > e {
                    idxs.push(i as usize);
                    i += st;
                }
            }
            idxs
        };

        match base {
            Value::List(items) => {
                let items = items.borrow();
                let out: Vec<Value> = take(items.len() as i64)
                    .into_iter()
                    .map(|i| items[i].clone())
                    .collect();
                Ok(Value::list(out))
            }
            Value::Tuple(items) => {
                let out: Vec<Value> = take(items.len() as i64)
                    .into_iter()
                    .map(|i| items[i].clone())
                    .collect();
                Ok(Value::tuple(out))
            }
            Value::Str(s) => {
                let chars: Vec<char> = s.chars().collect();
                let out: String = take(chars.len() as i64)
                    .into_iter()
                    .map(|i| chars[i])
                    .collect();
                Ok(Value::str(out))
            }
            other => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("'{}' is not sliceable", other.type_name()),
            ),
        }
    }

    pub(crate) fn eval_index(
        &mut self,
        ctx: &Ctx,
        base: &Value,
        idx: &Value,
        span: Span,
    ) -> ExecResult<Value> {
        match (base, idx) {
            (Value::List(items), Value::Int(i)) => {
                let items = items.borrow();
                let n = items.len() as i64;
                let real = if *i < 0 { n + i } else { *i };
                items.get(real as usize).cloned().ok_or(()).or_else(|_| {
                    self.err_at(
                        ctx,
                        span,
                        "IndexError",
                        &format!("index {i} out of range (len {n})"),
                    )
                })
            }
            (Value::Tuple(items), Value::Int(i)) => {
                items.get(*i as usize).cloned().ok_or(()).or_else(|_| {
                    self.err_at(
                        ctx,
                        span,
                        "IndexError",
                        &format!("tuple index {i} out of range"),
                    )
                })
            }
            (Value::Dict(map), key) => {
                let k = key.display();
                map.borrow()
                    .get(&k)
                    .cloned()
                    .ok_or(())
                    .or_else(|_| self.err_at(ctx, span, "KeyError", &format!("missing key '{k}'")))
            }
            (Value::Str(s), Value::Int(i)) => {
                let chars: Vec<char> = s.chars().collect();
                let n = chars.len() as i64;
                let real = if *i < 0 { n + i } else { *i };
                chars
                    .get(real as usize)
                    .map(|c| Value::str(c.to_string()))
                    .ok_or(())
                    .or_else(|_| self.err_at(ctx, span, "IndexError", "string index out of range"))
            }
            _ => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("cannot index {}", base.type_name()),
            ),
        }
    }

    fn eval_parallel(
        &mut self,
        ctx: &Ctx,
        iterable: &Expr,
        op: &str,
        init: Option<&Expr>,
        lambda: &Expr,
        span: Span,
    ) -> ExecResult<Value> {
        let items = self.iter_values(ctx, iterable, span)?;
        let lam = self.eval(ctx, lambda)?;
        match op {
            "map" => {
                let mut out = Vec::new();
                for it in items {
                    out.push(self.call_value(ctx, &lam, vec![it], Vec::new(), span)?);
                }
                Ok(Value::list(out))
            }
            "filter" => {
                let mut out = Vec::new();
                for it in items {
                    if self
                        .call_value(ctx, &lam, vec![it.clone()], Vec::new(), span)?
                        .truthy()
                    {
                        out.push(it);
                    }
                }
                Ok(Value::list(out))
            }
            "find" => {
                for it in items {
                    if self
                        .call_value(ctx, &lam, vec![it.clone()], Vec::new(), span)?
                        .truthy()
                    {
                        return Ok(Value::some(it));
                    }
                }
                Ok(Value::None)
            }
            "any" | "all" => {
                let mut all_true = true;
                let mut any_true = false;
                for it in items {
                    let hit = self
                        .call_value(ctx, &lam, vec![it], Vec::new(), span)?
                        .truthy();
                    all_true &= hit;
                    any_true |= hit;
                }
                Ok(Value::Bool(if op == "any" { any_true } else { all_true }))
            }
            "reduce" => {
                let mut acc = match init {
                    Some(e) => self.eval(ctx, e)?,
                    None => Value::None,
                };
                for it in items {
                    acc = self.call_value(ctx, &lam, vec![acc, it], Vec::new(), span)?;
                }
                Ok(acc)
            }
            other => self.err_at(
                ctx,
                span,
                "RuntimeError",
                &format!("unsupported parallel op '{other}'"),
            ),
        }
    }

    fn eval_comprehension(
        &mut self,
        ctx: &Ctx,
        kind: &ComprehensionKind,
        key: &Expr,
        value: Option<&Expr>,
        pattern: &Pattern,
        iter: &Expr,
        cond: Option<&Expr>,
    ) -> ExecResult<Value> {
        let items = self.iter_values(ctx, iter, iter.span)?;
        let scope = Ctx {
            module: ctx.module.clone(),
            env: ctx.env.child(),
        };
        let mut list_out = Vec::new();
        let mut dict_out = BTreeMap::new();
        for it in items {
            if !self.bind_pattern(&scope, pattern, &it)? {
                continue;
            }
            if let Some(c) = cond {
                if !self.eval(&scope, c)?.truthy() {
                    continue;
                }
            }
            match kind {
                ComprehensionKind::Dict => {
                    let k = self.eval(&scope, key)?.display();
                    let v = match value {
                        Some(v) => self.eval(&scope, v)?,
                        None => Value::None,
                    };
                    dict_out.insert(k, v);
                }
                _ => {
                    let v = self.eval(&scope, key)?;
                    if matches!(kind, ComprehensionKind::Set)
                        && list_out.iter().any(|x: &Value| x.eq_val(&v))
                    {
                        continue;
                    }
                    list_out.push(v);
                }
            }
        }
        Ok(match kind {
            ComprehensionKind::Dict => Value::Dict(Rc::new(std::cell::RefCell::new(dict_out))),
            _ => Value::list(list_out),
        })
    }

    /// Evaluate a sequence of elements, flattening `...expr` spreads (§5.29).
    pub fn eval_seq(&mut self, ctx: &Ctx, items: &[Expr]) -> ExecResult<Vec<Value>> {
        let mut out = Vec::new();
        for it in items {
            if let ExprKind::Spread(inner) = &it.kind {
                let seq = self.iter_values(ctx, inner, it.span)?;
                out.extend(seq);
            } else {
                out.push(self.eval(ctx, it)?);
            }
        }
        Ok(out)
    }

    pub fn iter_values(&mut self, ctx: &Ctx, e: &Expr, span: Span) -> ExecResult<Vec<Value>> {
        let v = self.eval(ctx, e)?;
        match &v {
            Value::List(items) => Ok(items.borrow().clone()),
            Value::Tuple(items) => Ok(items.to_vec()),
            Value::Dict(map) => Ok(map.borrow().keys().map(|k| Value::str(k.clone())).collect()),
            Value::Str(s) => Ok(s.chars().map(|c| Value::str(c.to_string())).collect()),
            // A tensor iterates over its (flattened) elements as floats.
            Value::Tensor(t) => Ok(t.data.iter().map(|x| Value::Float(*x)).collect()),
            _ => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("{} is not iterable", v.type_name()),
            ),
        }
    }

    fn eval_validate(&mut self, ctx: &Ctx, value: &Expr, body: &Block) -> ExecResult<Value> {
        let v = self.eval(ctx, value)?;
        let scope = Ctx {
            module: ctx.module.clone(),
            env: ctx.env.child(),
        };
        scope.env.declare("value", v.clone());
        for stmt in body {
            match &stmt.kind {
                StmtKind::Sem { .. } => {}
                StmtKind::Ensure(e) | StmtKind::Require(e) => {
                    if !self.eval(&scope, e)?.truthy() {
                        return self.err_at(
                            &scope,
                            e.span,
                            "ContractViolation",
                            &format!(
                                "validate ensure failed: {}",
                                self.span_text(&scope.module, e.span)
                            ),
                        );
                    }
                }
                StmtKind::Check(e) => {
                    self.run_check(&scope, e)?;
                }
                other => {
                    let _ = other;
                    self.exec_stmt(&scope, stmt)?;
                }
            }
        }
        Ok(v)
    }

    /// `semantics(...)` / `check semantics(...)`: deterministic mock verdict.
    pub fn eval_semantics(
        &mut self,
        ctx: &Ctx,
        args: &CallArgs,
        role: &str,
    ) -> ExecResult<(bool, f64)> {
        let mut claim = String::new();
        let mut vals = Vec::new();
        for (i, a) in args.args.iter().enumerate() {
            let v = self.eval(ctx, a)?;
            if i == 0 {
                claim = v.display();
            } else {
                vals.push(v);
            }
        }
        let mut threshold = 0.75;
        for (k, v) in &args.kwargs {
            if k == "threshold" {
                if let Some(t) = self.eval(ctx, v)?.as_f64() {
                    threshold = t;
                }
            } else {
                let _ = self.eval(ctx, v)?; // judge=..., alpha=... evaluated for effect
            }
        }
        let (score, verdict) = self.engine.judge(&claim, &vals, threshold);
        self.journal.record(
            role,
            &[
                ("claim", claim.chars().take(120).collect()),
                ("score", format!("{score:.3}")),
                ("verdict", verdict.to_string()),
            ],
        );
        Ok((verdict, score))
    }

    pub fn run_check(&mut self, ctx: &Ctx, e: &Expr) -> ExecResult<()> {
        // `check` records; it never aborts execution (STATUS design note).
        match &e.kind {
            ExprKind::Semantics(args) => {
                let (verdict, _) = self.eval_semantics(ctx, args, "check")?;
                if !verdict {
                    self.journal.record(
                        "check.failed",
                        &[("expr", self.span_text(&ctx.module, e.span))],
                    );
                }
            }
            _ => {
                let ok = self.eval(ctx, e)?.truthy();
                self.journal.record(
                    "check",
                    &[
                        ("expr", self.span_text(&ctx.module, e.span)),
                        ("ok", ok.to_string()),
                    ],
                );
            }
        }
        Ok(())
    }

    fn record_tap(&mut self, ctx: &Ctx, sink: &Expr, v: &Value) -> ExecResult<()> {
        // `expr |> Collector.field(k=v...)`: record to the collector journal.
        let (target, kwargs) = match &sink.kind {
            ExprKind::Call { func, args } => {
                let mut kw = Vec::new();
                for (k, kv) in &args.kwargs {
                    kw.push((k.clone(), self.eval(ctx, kv)?));
                }
                (self.span_text(&ctx.module, func.span), kw)
            }
            _ => (self.span_text(&ctx.module, sink.span), Vec::new()),
        };
        let mut fields = vec![
            ("sink", target),
            ("value", v.display().chars().take(160).collect()),
        ];
        for (k, kv) in &kwargs {
            fields.push(("tag", format!("{k}={}", kv.display())));
        }
        let owned: Vec<(&str, String)> = fields.iter().map(|(k, s)| (*k, s.clone())).collect();
        self.journal.record("tap", &owned);
        // Buffer into the collector (§5.16): `Collector.field` → per-field store.
        if let Some((collector, field)) = fields[0].1.split_once('.') {
            self.collect_tap(collector.trim(), field.trim(), v);
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------

    pub fn exec_block(&mut self, ctx: &Ctx, block: &Block) -> ExecResult<()> {
        for stmt in block {
            self.exec_stmt(ctx, stmt)?;
        }
        Ok(())
    }

    pub fn exec_stmt(&mut self, ctx: &Ctx, stmt: &Stmt) -> ExecResult<()> {
        // Debugger step hook (§5.48): pauses on a breakpoint or step target. The
        // `is_some` guard keeps normal runs at zero cost.
        if self.dbg.is_some() {
            self.dbg_step(&ctx.module, stmt.span);
        }
        match &stmt.kind {
            StmtKind::Expr(e) => {
                self.eval(ctx, e)?;
                Ok(())
            }
            StmtKind::Assign { target, value, .. } => {
                let v = self.eval(ctx, value)?;
                self.assign(ctx, target, v, stmt.span)
            }
            StmtKind::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(ctx, e)?,
                    None => Value::None,
                };
                Err(Flow::Return(v))
            }
            StmtKind::Yield(e) => {
                // Streams execute eagerly in tier-0: yields accumulate into a
                // list bound to the reserved name __yields.
                let v = self.eval(ctx, e)?;
                if let Some(Value::List(items)) = ctx.env.get("__yields") {
                    items.borrow_mut().push(v);
                }
                Ok(())
            }
            StmtKind::Pass => Ok(()),
            StmtKind::Break => Err(Flow::Break),
            StmtKind::Continue => Err(Flow::Continue),
            StmtKind::If { arms, else_ } => {
                for (cond, body) in arms {
                    if self.eval(ctx, cond)?.truthy() {
                        return self.exec_block(ctx, body);
                    }
                }
                if let Some(body) = else_ {
                    return self.exec_block(ctx, body);
                }
                Ok(())
            }
            StmtKind::While { cond, body } => {
                let mut guard = 0usize;
                while self.eval(ctx, cond)?.truthy() {
                    guard += 1;
                    if guard > 1_000_000 {
                        return self.err_at(
                            ctx,
                            stmt.span,
                            "RuntimeError",
                            "while-loop iteration limit exceeded",
                        );
                    }
                    match self.exec_block(ctx, body) {
                        Ok(()) => {}
                        Err(Flow::Break) => break,
                        Err(Flow::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                Ok(())
            }
            StmtKind::LoopUntil {
                cond,
                max_iters,
                body,
            } => {
                // Do-until: run the body, then check `cond`; bounded by `max_iters`
                // (or the safety guard when unbounded).
                let cap = match max_iters {
                    Some(e) => self
                        .eval(ctx, e)?
                        .as_f64()
                        .map(|x| x as i64)
                        .unwrap_or(i64::MAX),
                    None => i64::MAX,
                };
                let mut i: i64 = 0;
                while i < cap {
                    match self.exec_block(ctx, body) {
                        Ok(()) | Err(Flow::Continue) => {}
                        Err(Flow::Break) => break,
                        Err(other) => return Err(other),
                    }
                    i += 1;
                    if self.eval(ctx, cond)?.truthy() {
                        break;
                    }
                    if i > 1_000_000 {
                        return self.err_at(
                            ctx,
                            stmt.span,
                            "RuntimeError",
                            "loop-until iteration limit exceeded",
                        );
                    }
                }
                Ok(())
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                let items = self.iter_values(ctx, iter, iter.span)?;
                for it in items {
                    if !self.bind_pattern(ctx, pattern, &it)? {
                        return self.err_at(
                            ctx,
                            pattern.span,
                            "TypeError",
                            "irrefutable for-pattern failed to match",
                        );
                    }
                    match self.exec_block(ctx, body) {
                        Ok(()) => {}
                        Err(Flow::Break) => break,
                        Err(Flow::Continue) => continue,
                        Err(other) => return Err(other),
                    }
                }
                Ok(())
            }
            StmtKind::Match { scrutinee, arms } => {
                let v = self.eval(ctx, scrutinee)?;
                for arm in arms {
                    let scope = Ctx {
                        module: ctx.module.clone(),
                        env: ctx.env.child(),
                    };
                    if self.bind_pattern(&scope, &arm.pattern, &v)? {
                        if let Some(guard) = &arm.guard {
                            if !self.eval(&scope, guard)?.truthy() {
                                continue;
                            }
                        }
                        return self.exec_block(&scope, &arm.body);
                    }
                }
                Ok(())
            }
            StmtKind::With { head, body } => self.exec_with(ctx, head, body),
            StmtKind::Expect {
                head,
                body,
                excepts,
            } => self.exec_expect(ctx, head, body, excepts),
            StmtKind::Emit { event, args } => self.exec_emit(ctx, event, args, stmt.span),
            StmtKind::Require(e) => {
                // Skip when already inside a contract's evaluation (§5.7): a
                // function invoked by a property must not re-check its own
                // precondition.
                if self.contract_depth > 0 {
                    return Ok(());
                }
                self.contract_depth += 1;
                let ok = self.eval(ctx, e).map(|v| v.truthy());
                self.contract_depth -= 1;
                if !ok? {
                    return self.err_at(
                        ctx,
                        e.span,
                        "ContractViolation",
                        &format!("require failed: {}", self.span_text(&ctx.module, e.span)),
                    );
                }
                Ok(())
            }
            StmtKind::Ensure(e) | StmtKind::Invariant(e) => {
                // Ensures reaching exec_stmt directly (outside call_fn deferral)
                // are evaluated in place.
                if !self.eval(ctx, e)?.truthy() {
                    return self.err_at(
                        ctx,
                        e.span,
                        "ContractViolation",
                        &format!("ensure failed: {}", self.span_text(&ctx.module, e.span)),
                    );
                }
                Ok(())
            }
            StmtKind::Check(e) => self.run_check(ctx, e),
            StmtKind::Sem { .. } => Ok(()),
            StmtKind::Breakpoint { .. } => Ok(()),
            StmtKind::EquationBlock(items) => self.run_equation_block(ctx, items),
            StmtKind::Field(_) => Ok(()),
            // A nested `def` binds a closure into the current scope (§5.29): it
            // captures the enclosing environment so it can see local variables,
            // and is callable by name for the rest of the block. User-defined
            // decorators wrap it just like a top-level def (§5.53).
            StmtKind::Def(f) => {
                let fv = Value::Fn(std::rc::Rc::new(FnVal {
                    def: std::rc::Rc::new((**f).clone()),
                    module: ctx.module.clone(),
                    captured: Some(ctx.env.clone()),
                }));
                let bound = if f.decorators.is_empty() {
                    fv
                } else {
                    self.build_decorated(fv, &f.decorators, ctx)
                };
                ctx.env.declare(&f.name, bound);
                Ok(())
            }
            StmtKind::Foreign { .. } => Ok(()),
            StmtKind::Directive {
                name,
                args,
                kwargs,
                body,
            } => self.exec_directive(ctx, name, args, kwargs, body.as_ref(), stmt.span),
        }
    }

    fn assign(&mut self, ctx: &Ctx, target: &AssignTarget, v: Value, span: Span) -> ExecResult<()> {
        match target {
            AssignTarget::Name(n) => {
                ctx.env.set(n, v);
                Ok(())
            }
            AssignTarget::Tuple(pats) => {
                let items: Vec<Value> = match &v {
                    Value::Tuple(t) => t.to_vec(),
                    Value::List(l) => l.borrow().clone(),
                    _ => {
                        return self.err_at(ctx, span, "TypeError", "cannot destructure non-tuple")
                    }
                };
                if items.len() != pats.len() {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!(
                            "destructure arity mismatch: {} vs {}",
                            pats.len(),
                            items.len()
                        ),
                    );
                }
                for (p, it) in pats.iter().zip(items) {
                    if !self.bind_pattern(ctx, p, &it)? {
                        return self.err_at(
                            ctx,
                            span,
                            "TypeError",
                            "irrefutable destructure failed",
                        );
                    }
                }
                Ok(())
            }
            AssignTarget::Expr(e) => match &e.kind {
                ExprKind::Index { obj, index } => {
                    let base = self.eval(ctx, obj)?;
                    let idx = self.eval(ctx, index)?;
                    match (&base, &idx) {
                        (Value::List(items), Value::Int(i)) => {
                            let mut items = items.borrow_mut();
                            let n = items.len() as i64;
                            let real = if *i < 0 { n + i } else { *i };
                            if real < 0 || real >= n {
                                return self.err_at(
                                    ctx,
                                    span,
                                    "IndexError",
                                    "assignment index out of range",
                                );
                            }
                            items[real as usize] = v;
                            Ok(())
                        }
                        (Value::Dict(map), key) => {
                            map.borrow_mut().insert(key.display(), v);
                            Ok(())
                        }
                        _ => self.err_at(ctx, span, "TypeError", "unsupported index assignment"),
                    }
                }
                ExprKind::Attr { obj, name } => {
                    let base = self.eval(ctx, obj)?;
                    match &base {
                        Value::Struct(s) => {
                            s.fields.borrow_mut().insert(name.clone(), v);
                            Ok(())
                        }
                        _ => {
                            self.err_at(ctx, span, "TypeError", "unsupported attribute assignment")
                        }
                    }
                }
                // Slice assignment `xs[a:b] = [...]` — replaces the range with the
                // RHS elements (may grow/shrink the list), Python-style. Only the
                // step-1 form is supported.
                ExprKind::Slice {
                    obj,
                    start,
                    stop,
                    step,
                } => {
                    if step.is_some() {
                        return self.err_at(
                            ctx,
                            span,
                            "ValueError",
                            "slice assignment with a step is not supported",
                        );
                    }
                    let base = self.eval(ctx, obj)?;
                    let Value::List(items) = &base else {
                        return self.err_at(
                            ctx,
                            span,
                            "TypeError",
                            "only lists support slice assignment",
                        );
                    };
                    let repl: Vec<Value> = match &v {
                        Value::List(l) => l.borrow().clone(),
                        Value::Tuple(t) => t.to_vec(),
                        _ => {
                            return self.err_at(
                                ctx,
                                span,
                                "TypeError",
                                "can only assign an iterable to a slice",
                            )
                        }
                    };
                    let s = match start {
                        Some(e) => Some(self.eval(ctx, e)?),
                        None => None,
                    };
                    let e2 = match stop {
                        Some(e) => Some(self.eval(ctx, e)?),
                        None => None,
                    };
                    let mut items = items.borrow_mut();
                    let len = items.len() as i64;
                    let norm = |i: i64| if i < 0 { (i + len).max(0) } else { i.min(len) };
                    let lo = s
                        .and_then(|x| x.as_f64().map(|f| f as i64))
                        .map(norm)
                        .unwrap_or(0) as usize;
                    let hi = e2
                        .and_then(|x| x.as_f64().map(|f| f as i64))
                        .map(norm)
                        .unwrap_or(len) as usize;
                    let hi = hi.max(lo);
                    items.splice(lo..hi, repl);
                    Ok(())
                }
                _ => self.err_at(ctx, span, "TypeError", "unsupported assignment target"),
            },
        }
    }

    // ------------------------------------------------------------------
    // Patterns
    // ------------------------------------------------------------------

    /// Attempt to match `v` against `pattern`, binding names into ctx.env.
    pub fn bind_pattern(&mut self, ctx: &Ctx, pattern: &Pattern, v: &Value) -> ExecResult<bool> {
        match &pattern.kind {
            PatternKind::Wildcard => Ok(true),
            PatternKind::Bind(name) => {
                ctx.env.declare(name, v.clone());
                Ok(true)
            }
            PatternKind::Literal(l) => Ok(lit_value(l).eq_val(v)),
            PatternKind::Regex(pat) => {
                let text = match v {
                    Value::Str(s) => s.to_string(),
                    other => other.display(),
                };
                let re = match rex::compile(pat) {
                    Ok(re) => re,
                    Err(e) => return self.err_at(ctx, pattern.span, "RegexError", &e),
                };
                match re.find(&text) {
                    Some(caps) => {
                        for cap in caps {
                            let val = match cap.conv {
                                rex::Conv::Int => Value::Int(cap.text.parse::<i64>().unwrap_or(0)),
                                rex::Conv::Str => Value::str(cap.text),
                            };
                            ctx.env.declare(&cap.name, val);
                        }
                        Ok(true)
                    }
                    None => Ok(false),
                }
            }
            PatternKind::Tuple(pats) => {
                let items: Vec<Value> = match v {
                    Value::Tuple(t) => t.to_vec(),
                    Value::List(l) => l.borrow().clone(),
                    _ => return Ok(false),
                };
                if items.len() != pats.len() {
                    return Ok(false);
                }
                for (p, it) in pats.iter().zip(items) {
                    if !self.bind_pattern(ctx, p, &it)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            PatternKind::Or(pats) => {
                for p in pats {
                    if self.bind_pattern(ctx, p, v)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            PatternKind::Ctor { path, args, fields } => self.match_ctor(ctx, path, args, fields, v),
        }
    }

    fn match_ctor(
        &mut self,
        ctx: &Ctx,
        path: &[String],
        args: &[Pattern],
        fields: &[(String, Pattern)],
        v: &Value,
    ) -> ExecResult<bool> {
        let last = path.last().map(String::as_str).unwrap_or("");
        match v {
            Value::Enum(en) => {
                // `Some(x)`, `Ok(v)`, `Currency.usd`, `Audience.scientific`.
                let variant_hit =
                    en.variant == last && (path.len() == 1 || path[path.len() - 2] == en.enum_name);
                if !variant_hit {
                    return Ok(false);
                }
                if args.len() > en.payload.len() {
                    return Ok(false);
                }
                for (p, pv) in args.iter().zip(en.payload.iter()) {
                    if !self.bind_pattern(ctx, p, pv)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Value::None => Ok(last == "None"),
            Value::Struct(s) => {
                if s.ty != last {
                    return Ok(false);
                }
                let map = s.fields.borrow().clone();
                for (fname, fpat) in fields {
                    match map.get(fname) {
                        Some(fv) => {
                            if !self.bind_pattern(ctx, fpat, fv)? {
                                return Ok(false);
                            }
                        }
                        None => return Ok(false),
                    }
                }
                // Positional struct patterns match fields in decl order.
                if !args.is_empty() {
                    if let Some(info) = self.structs.get(last) {
                        let order: Vec<String> =
                            info.decl.fields.iter().map(|f| f.name.clone()).collect();
                        for (p, fname) in args.iter().zip(order) {
                            let fv = map.get(&fname).cloned().unwrap_or(Value::None);
                            if !self.bind_pattern(ctx, p, &fv)? {
                                return Ok(false);
                            }
                        }
                    }
                }
                Ok(true)
            }
            Value::Error(e) => Ok(e.kind == last),
            _ => Ok(false),
        }
    }
}

// ----------------------------------------------------------------------
// Small helpers
// ----------------------------------------------------------------------

pub fn lit_value(l: &Lit) -> Value {
    match l {
        Lit::Int(i) => Value::Int(*i),
        Lit::Float(f) => Value::Float(*f),
        Lit::Str(s) => Value::str(s.clone()),
        Lit::Bool(b) => Value::Bool(*b),
        Lit::NoneLit => Value::None,
    }
}

pub fn op_symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        _ => "",
    }
}

/// Match a declared operand type name against a runtime `type_name()`, treating
/// numeric-width aliases as compatible (declared `f64`/`f32`/`f16` ↔ runtime
/// `float`; `i64`/`i32`/`u8` ↔ `int`) so overloaded operators like `Vec2 * f64`
/// dispatch on a runtime `Float`.
pub fn type_name_matches(declared: &str, runtime: &str) -> bool {
    fn norm(t: &str) -> &str {
        match t {
            "f64" | "f32" | "f16" | "bf16" | "f8" | "float" => "float",
            "i64" | "i32" | "i16" | "i8" | "u64" | "u32" | "u16" | "u8" | "int" => "int",
            other => other,
        }
    }
    declared == runtime || norm(declared) == norm(runtime)
}

pub fn type_last_name(ty: &Type) -> String {
    match &ty.kind {
        TypeKind::Named { path, .. } => path.last().cloned().unwrap_or_default(),
        _ => String::new(),
    }
}

/// Format a value under an f-string spec — a practical subset of Python's format
/// mini-language: `[[fill]align][0][width][.precision][type]` with types
/// `f/e/d/x/X/o/b/%/s`. Missing/empty spec → the value's plain display.
pub fn format_value(v: &Value, spec: Option<&str>) -> String {
    let spec = match spec {
        Some(s) if !s.is_empty() => s,
        _ => return v.display(),
    };
    let mut c: Vec<char> = spec.chars().collect();
    // [fill]align
    let mut fill = ' ';
    let mut align: Option<char> = None;
    if c.len() >= 2 && matches!(c[1], '<' | '>' | '^' | '=') {
        fill = c[0];
        align = Some(c[1]);
        c.drain(0..2);
    } else if matches!(c.first(), Some('<' | '>' | '^' | '=')) {
        align = Some(c.remove(0));
    }
    // sign / '#' are accepted and ignored (no-op for our subset).
    if matches!(c.first(), Some('+' | '-' | ' ')) {
        c.remove(0);
    }
    if c.first() == Some(&'#') {
        c.remove(0);
    }
    // '0' → zero-pad (numeric).
    if c.first() == Some(&'0') {
        c.remove(0);
        fill = '0';
        if align.is_none() {
            align = Some('>');
        }
    }
    let mut width = 0usize;
    while let Some(d) = c.first().and_then(|c| c.to_digit(10)) {
        width = width * 10 + d as usize;
        c.remove(0);
    }
    if c.first() == Some(&',') {
        c.remove(0);
    }
    let mut precision: Option<usize> = None;
    if c.first() == Some(&'.') {
        c.remove(0);
        let mut p = 0usize;
        while let Some(d) = c.first().and_then(|c| c.to_digit(10)) {
            p = p * 10 + d as usize;
            c.remove(0);
        }
        precision = Some(p);
    }
    let ty = c.first().copied();

    let (body, numeric) = match ty {
        Some('f') | Some('F') => (
            format!("{:.*}", precision.unwrap_or(6), v.as_f64().unwrap_or(0.0)),
            true,
        ),
        Some('e') => (
            format!("{:.*e}", precision.unwrap_or(6), v.as_f64().unwrap_or(0.0)),
            true,
        ),
        Some('%') => (
            format!(
                "{:.*}%",
                precision.unwrap_or(0),
                v.as_f64().unwrap_or(0.0) * 100.0
            ),
            true,
        ),
        Some('d') => (format!("{}", v.as_f64().unwrap_or(0.0) as i64), true),
        Some('x') => (format!("{:x}", v.as_f64().unwrap_or(0.0) as i64), true),
        Some('X') => (format!("{:X}", v.as_f64().unwrap_or(0.0) as i64), true),
        Some('o') => (format!("{:o}", v.as_f64().unwrap_or(0.0) as i64), true),
        Some('b') => (format!("{:b}", v.as_f64().unwrap_or(0.0) as i64), true),
        _ => {
            // Default/`s`: plain display, honouring a string precision (truncate).
            let mut s = v.display();
            if let Some(p) = precision {
                s = s.chars().take(p).collect();
            }
            (s, matches!(v, Value::Int(_) | Value::Float(_)))
        }
    };

    if body.chars().count() >= width {
        return body;
    }
    let pad = width - body.chars().count();
    // Default alignment: numbers right, everything else left.
    let a = align.unwrap_or(if numeric { '>' } else { '<' });
    let f: String = std::iter::repeat(fill).take(pad).collect();
    match a {
        '<' => format!("{body}{f}"),
        '^' => {
            let l: String = std::iter::repeat(fill).take(pad / 2).collect();
            let r: String = std::iter::repeat(fill).take(pad - pad / 2).collect();
            format!("{l}{body}{r}")
        }
        _ => format!("{f}{body}"), // '>' and '='
    }
}

/// A bounded, single-line preview of `s` for the audit journal — whitespace
/// collapsed, truncated to `max` chars with an ellipsis. Keeps decision records
/// reconstructable without dumping unbounded prompts/outputs.
pub fn preview(s: &str, max: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        let head: String = flat.chars().take(max).collect();
        format!("{head}…")
    }
}

/// Fix-it hint for common Python literal spellings that are undefined names in
/// Sema (§3.1): booleans are lowercase `true`/`false` keywords and the empty
/// value is `None`. Returns `Some(message)` for a recognized mistake, else
/// `None`. Shared by the runtime `lookup` and the `sema check` scan.
pub fn python_literal_fixit(name: &str) -> Option<String> {
    match name {
        "True" | "TRUE" => Some(format!(
            "`{name}` is undefined — Sema booleans are lowercase; use `true`"
        )),
        "False" | "FALSE" => Some(format!(
            "`{name}` is undefined — Sema booleans are lowercase; use `false`"
        )),
        "null" | "nil" | "NULL" | "None_" => Some(format!(
            "`{name}` is undefined — Sema's empty value is `None` (the Option variant)"
        )),
        _ => None,
    }
}

/// Does the expression mention `name` anywhere (used to defer result-
/// dependent ensure/check clauses)?
pub fn mentions_name(e: &Expr, name: &str) -> bool {
    match &e.kind {
        ExprKind::Name(n) => n == name,
        ExprKind::Lit(_) | ExprKind::SqlString(_) => false,
        ExprKind::FString(parts) => parts.iter().any(|p| match p {
            FStringPart::Expr { expr, .. } => mentions_name(expr, name),
            _ => false,
        }),
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            items.iter().any(|i| mentions_name(i, name))
        }
        ExprKind::Dict(pairs) => pairs
            .iter()
            .any(|(k, v)| mentions_name(k, name) || mentions_name(v, name)),
        ExprKind::Attr { obj, .. } => mentions_name(obj, name),
        ExprKind::Index { obj, index } => mentions_name(obj, name) || mentions_name(index, name),
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => {
            mentions_name(obj, name)
                || start.as_ref().is_some_and(|e| mentions_name(e, name))
                || stop.as_ref().is_some_and(|e| mentions_name(e, name))
                || step.as_ref().is_some_and(|e| mentions_name(e, name))
        }
        ExprKind::Call { func, args } => {
            mentions_name(func, name)
                || args.args.iter().any(|a| mentions_name(a, name))
                || args.kwargs.iter().any(|(_, a)| mentions_name(a, name))
        }
        ExprKind::Unary { expr, .. } => mentions_name(expr, name),
        ExprKind::Binary { left, right, .. } => {
            mentions_name(left, name) || mentions_name(right, name)
        }
        ExprKind::Sim { left, right, with } => {
            mentions_name(left, name)
                || mentions_name(right, name)
                || with.iter().any(|(_, e)| mentions_name(e, name))
        }
        ExprKind::Tap { value, sink } => mentions_name(value, name) || mentions_name(sink, name),
        ExprKind::Cond { then, cond, else_ } => {
            mentions_name(then, name) || mentions_name(cond, name) || mentions_name(else_, name)
        }
        ExprKind::Is { value, .. } => mentions_name(value, name),
        ExprKind::Try(inner)
        | ExprKind::ParallelComprehension(inner)
        | ExprKind::Spawn(inner)
        | ExprKind::Spread(inner) => mentions_name(inner, name),
        ExprKind::SemIndex { obj, query } => mentions_name(obj, name) || mentions_name(query, name),
        ExprKind::Lambda { body, .. } => mentions_name(body, name),
        ExprKind::Parallel {
            iterable,
            lambda,
            init,
            ..
        } => {
            mentions_name(iterable, name)
                || mentions_name(lambda, name)
                || init.as_ref().map_or(false, |i| mentions_name(i, name))
        }
        ExprKind::Comprehension {
            key,
            value,
            iter,
            cond,
            ..
        } => {
            mentions_name(key, name)
                || value.as_ref().map_or(false, |v| mentions_name(v, name))
                || mentions_name(iter, name)
                || cond.as_ref().map_or(false, |c| mentions_name(c, name))
        }
        ExprKind::Validate { value, .. } => mentions_name(value, name),
        ExprKind::Semantics(args) => {
            args.args.iter().any(|a| mentions_name(a, name))
                || args.kwargs.iter().any(|(_, a)| mentions_name(a, name))
        }
        ExprKind::Inject { .. } => false,
    }
}
