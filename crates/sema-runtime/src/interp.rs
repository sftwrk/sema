//! Tier-0 tree-walking interpreter core: state, expression evaluation, and
//! statement execution. Call machinery lives in calls.rs, value construction
//! in construct.rs, the mock model engine in engine.rs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use num_bigint::{BigInt, Sign};
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use sema_core::ast::*;
use sema_core::span::{SourceMap, Span};

use crate::dict::{DictKeyError, DictVal};
use crate::engine::DeterministicEngine;
use crate::env::Env;
use crate::errors::{rt_err, ExecResult, Flow, RtError};
use crate::journal::Journal;
use crate::rex;
use crate::value::*;

/// Deterministic "now" so run output never depends on wall clock
/// (2026-01-01T00:00:00Z).
pub const FIXED_EPOCH: i64 = 1_767_225_600;
/// Cap on retained non-aborting contract failures. `check` records on every
/// evaluation, so an unbounded list would grow without limit inside a hot loop
/// during an ordinary `sema run`. Assurance only needs "did any contract fail,
/// and why" — it drains before each `test` block and reports the first reason —
/// so a small cap preserves the whole signal at fixed cost.
const MAX_TRACKED_CONTRACT_FAILURES: usize = 8;
/// Bound retained definitions/chunks for transient nested and agent callables.
const MAX_CACHED_FUNCTIONS: usize = 4096;

pub struct StructInfo {
    pub decl: Rc<StructDecl>,
    pub module: String,
}

pub use crate::budget::BudgetFrame;

pub struct EnumInfo {
    pub decl: Rc<EnumDecl>,
    pub module: String,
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
    /// `law <name>: <property>` clauses from the trait body (§3.9). A law is a
    /// universally quantified property over the implementing type; `sema
    /// assure` property-tests each one against every conforming type declared
    /// in the project. See `trait_law` for the binding convention.
    pub laws: Vec<Rc<crate::trait_law::TraitLaw>>,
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
    pub source: Option<crate::bridge_source::BridgeSourceSnapshot>,
}

pub struct OperatorInfo {
    pub op: String,
    pub function: Rc<FnVal>,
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
    pub program_args: Vec<String>,
    pub sources: BTreeMap<String, String>,
    pub source_paths: BTreeMap<String, PathBuf>,
    pub module_envs: BTreeMap<String, Env>,
    pub structs: BTreeMap<String, StructInfo>,
    pub enums: BTreeMap<String, EnumInfo>,
    pub suites: BTreeMap<String, SuiteInfo>,
    /// Validated typed remote interfaces keyed by their language-level names.
    pub(crate) services: BTreeMap<String, crate::service::ServiceInfo>,
    /// Aggregate declarations used to derive transitive wire-schema artifacts.
    pub(crate) wire_catalog: crate::service::WireCatalog,
    /// Successful endpoint/schema handshakes cached for this interpreter run.
    pub(crate) service_handshakes: BTreeSet<String>,
    /// Monotonic per-run call identity used in remote correlation records.
    pub(crate) next_service_call_id: u64,
    /// Declared traits by name (§3.9): supertraits + required/default methods.
    pub traits: BTreeMap<String, TraitInfo>,
    /// Type name -> the traits it declares conformance to (struct/enum header
    /// list plus every `impl Trait for Type`). Drives default-method grafting
    /// and the `sema check` conformance obligation.
    pub conformances: BTreeMap<String, Vec<String>>,
    pub bridges: BTreeMap<String, BridgeInfo>,
    pub operators: Vec<OperatorInfo>,
    /// Defining module and declaration identity -> qualified monitor names.
    pub monitors: BTreeMap<String, BTreeMap<u32, Vec<String>>>,
    pub(crate) monitor_suites: BTreeMap<String, SuiteInfo>,
    /// Live conformal test martingale per monitor (§5.9).
    pub monitor_state: BTreeMap<String, crate::suites_rt::MonitorRun>,
    /// Registered collectors: buffered tap values + export config (§5.16).
    pub collectors: BTreeMap<String, crate::suites_rt::CollectorState>,
    /// Registered protocols: session-type state machines (§5.12).
    pub protocols: BTreeMap<String, crate::suites_rt::ProtocolDef>,
    /// All `equation` declarations in the program (for cross-equation calls).
    /// Mutated only through `push_equation`, which bumps `equations_generation`
    /// so the `math_ctx` table cache cannot go stale.
    pub(crate) equations: Vec<Rc<sema_core::math_ast::EquationDef>>,
    pub(crate) equation_homes: BTreeMap<usize, String>,
    pub(crate) equation_scopes: BTreeMap<String, BTreeMap<String, (String, String)>>,
    /// Bumped on every `equations` mutation; the validity token for
    /// `math_funcs`.
    pub(crate) equations_generation: u64,
    /// Equation table shared by every `EvalCtx`, tagged with the generation it
    /// was built from. See `Interp::math_ctx` for the full cache invariant.
    pub(crate) math_funcs: std::cell::RefCell<Option<(u64, crate::math_bridge::ModuleTables)>>,
    /// Native kernels for f64-lane equations called from Sema (§5.28 "Native
    /// kernels"), keyed by the `EquationDef` allocation and tagged with the
    /// equation generation the callees were resolved against. `None` = the
    /// equation is outside the kernel fragment (interpreted).
    pub(crate) equation_kernels: std::cell::RefCell<crate::math_bridge::EquationKernels>,
    /// Struct/impl instance methods: type name -> method name -> (def, module).
    /// Backs `x.method()` dispatch and the semantic coercion protocol (§5.30).
    pub methods: BTreeMap<String, BTreeMap<String, (Rc<FnDef>, String)>>,
    pub journal: Journal,
    pub engine: DeterministicEngine,
    /// Active policy stack (meet of all entries is enforced).
    pub policies: Vec<Rc<PolicyVal>>,
    /// Declared effect rows for the currently executing Sema call stack.
    pub effect_stack: Vec<Vec<String>>,
    /// Literal scope arguments retained for operations such as
    /// `code.exec("agent-sandbox")` whose authority is instance-specific.
    pub effect_scope_stack: Vec<Vec<(String, Vec<String>)>>,
    /// Identity of this effect stack; provider-owned stacks cannot reuse a
    /// decorator's forwarding frame indices.
    pub(crate) effect_context: Rc<()>,
    /// Active semantic-pipeline stack (pre/post processors, §5.30).
    pub pipelines: Vec<SemPipeline>,
    pub di_cache: BTreeMap<String, Value>,
    /// `provide … lifetime singleton` providers, keyed `module::name`: `None`
    /// until the first call, then that call's arguments and result (§5.15).
    #[allow(clippy::type_complexity)]
    pub singletons: BTreeMap<String, Option<(Vec<Value>, Vec<(String, Value)>, Value)>>,
    /// Module-scoped `policy attach P` lines (§5.8): every callable defined in
    /// the module runs under these, like a decorator on each declaration.
    pub module_policies: BTreeMap<String, Vec<Rc<PolicyVal>>>,
    /// Template rendering sink: (current role, collected lines).
    pub template_sink: Option<(String, Vec<(String, String)>)>,
    /// Container in scope from the active `@Container` decorator, if any.
    pub active_container: Option<String>,
    pub depth: usize,
    /// Active usage meters (§3.6, design ⑦): a stack of accumulator structs, one
    /// per `with meter as u` scope. Every model call adds its usage to all frames,
    /// so `u.total_tokens`/`u.total_calls`/`u.cost` reflect the block's spend
    /// without threading `(result, usage)` tuples.
    pub meter_stack: Vec<Rc<StructVal>>,
    /// Active budgets (§5.54): one frame per invocation of a budgeted
    /// construct or `with budget(...)` scope. Every frame is charged and
    /// pre-flighted, so nested caps compose as `min(child, parent remaining)`.
    /// Frames are shared so a spawned task re-installs its spawner's frames.
    pub budget_stack: Vec<Rc<BudgetFrame>>,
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
    /// I/O-free Lean selection inputs captured before project code can mutate
    /// PATH or process-environment pins. Toolchain lookup, hashing, and
    /// traversal happen lazily after `lean.check` authorization.
    pub(crate) lean_selection: crate::lean::LeanKernelSelection,
    /// Authenticated in-process Lean evidence identities. Weak references avoid
    /// treating an allocator-reused address as proof-origin metadata.
    pub(crate) lean_evidence: BTreeMap<usize, std::rc::Weak<StructVal>>,
    /// Authenticated in-process checked SMT result/proof identities. Weak
    /// references prevent allocator-address reuse from authenticating a forgery.
    pub(crate) smt_evidence: BTreeMap<usize, std::rc::Weak<StructVal>>,
    /// Authenticated in-process CAS result identities. These results remain
    /// explicitly unverified, but cannot be mutated into stronger evidence.
    pub(crate) cas_evidence: BTreeMap<usize, std::rc::Weak<StructVal>>,
    /// Strict mode (`SEMA_STRICT=1`): recoverable degradations (a mis-estimated
    /// budget, a failed stream window) become hard errors instead of logged
    /// warnings. Off in production so the system self-heals; on in test/debug so
    /// nothing is masked (§5.40).
    pub strict: bool,
    /// Verification executes programs repeatedly; keep their stdout/stderr in
    /// the journal without flooding the assurance report or mutation loop.
    pub(crate) suppress_program_output: bool,
    /// Contract verdicts that recorded a failure *without* aborting. `check`
    /// records and continues by design (see [`Interp::run_check`]), so a false
    /// `check` never reaches the caller as an `Err`. Assurance drains this to
    /// classify a `test` block that ran to completion yet falsified a contract;
    /// without it a failing `check` is indistinguishable from a clean run.
    pub(crate) contract_failures: Vec<String>,
    /// Opt-in bytecode VM (§5.36): when set, compilable functions run on the VM
    /// instead of the tree-walker (identical semantics, less overhead).
    pub use_vm: bool,
    /// Per-function compilation cache. Owning the definition prevents a recycled
    /// allocation address from selecting another function's bytecode or bail reason.
    pub(crate) chunks: std::collections::HashMap<usize, (Rc<FnDef>, crate::bytecode::CachedChunk)>,
    /// Per-function path counts used by run outcomes and execution evidence.
    pub(crate) execution_counters: crate::bytecode::ExecutionCounters,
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
    /// Persistent pinned SymPy CAS worker, started lazily after `proc.run`
    /// authorization and terminated with the interpreter.
    pub(crate) cas: Option<crate::cas_adapter::CasWorker>,
    /// Unforgeable in-process identities and scopes for live Python handles.
    pub(crate) py_objects: BTreeMap<usize, crate::pybridge::PyObjectAuthority>,
    /// Declarative `bridge` modules already loaded into a foreign worker
    /// (`module::bridge` cache ids), so a module's source loads exactly once.
    pub bridge_loaded: std::collections::BTreeSet<String>,
    /// Persistent Node worker for `js.component` bridges. Started lazily.
    pub js: Option<crate::jsbridge::JsWorker>,
    /// Loaded C ABI shared libraries by resolved path (`c.abi` bridges).
    pub c_libs: BTreeMap<String, std::rc::Rc<crate::cabi::CLib>>,
    /// Approval-bound C toolchain identities, cached only within this immutable
    /// project session so repeat calls perform no compiler discovery or hashing.
    pub(crate) c_compilers: BTreeMap<String, crate::cabi::CCompilerIdentity>,
    /// Private writable directories retained until every foreign worker drops.
    pub(crate) sandbox_scratch: Vec<crate::sandbox::SandboxScratch>,
    /// The most recent caught/propagated error, with its call frames (§5.48).
    /// Backs the `trace` keyword: the LLM-ready self-repair packet.
    pub last_error: Option<crate::trace::CapturedError>,
    /// Debug session state when running under the DAP server (§5.48): breakpoints,
    /// the live frame stack, and stepping mode. `None` in normal runs (zero cost).
    pub dbg: Option<crate::dap::DebugState>,
    /// Pre-session DAP guard used while project loading evaluates decorators and
    /// module-level statements. It buffers protocol output until `DebugState` is
    /// installed and keeps debug-only restrictions active throughout loading.
    pub(crate) debug_bootstrap: Option<crate::dap::DebugBootstrap>,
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
    /// A complete generation provider is one bounded protocol turn; it may not
    /// recursively invoke an unreserved capability/model inside that turn.
    pub(crate) complete_provider_boundary: bool,
    pub(crate) complete_verifiers: Option<Vec<crate::bounded_verifier::VerifierPermit>>,
    pub(crate) complete_verifier_turn: Option<crate::bounded_verifier::VerifierTurn>,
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
    pub(crate) task_owners: Vec<Vec<Rc<TaskVal>>>,
    pub(crate) task_spawn_counts: BTreeMap<(String, String), u64>,
    pub(crate) replay_sites: BTreeMap<(String, u32, u32), String>,
    pub(crate) inferred_tools: BTreeMap<(String, u32), EffectRow>,
    /// Active durable owner (nested circuits share the outer run aggregate).
    pub(crate) circuit_stack: Vec<crate::circuit::CircuitFrame>,
    /// Live `supervise` scopes under the active circuit, depth-token paired
    /// with their producer hooks (`None` = an entered scope that is not
    /// observed). Leaked entries are terminally closed at the next hook or
    /// at circuit exit.
    pub(crate) supervise_observations: Vec<Option<crate::circuit_exec::SuperviseObservation>>,
    /// Monotonic per-circuit operation identity used by typed observations.
    pub(crate) observation_call_ordinal: u64,
    /// Monotonic origin for linked child observations outside a local circuit.
    pub(crate) observation_started: Instant,
    /// Open function/tool/model/proof/effect nodes, enforcing nested edges.
    pub(crate) observation_call_stack: Vec<String>,
    /// Dynamic task nesting used to enforce the active circuit's depth bound.
    pub(crate) current_spawn_depth: u64,
    /// The model name an envelope-admitted (`Agent.build` / staged) agent is
    /// bound `by` while it runs: admission already validated it against the
    /// envelope's `allowed_models`, so it is not a module binding (D151).
    pub(crate) admitted_model: Option<String>,
    /// Restart and heal timestamps per `supervise` clause (module, clause
    /// span start): `window=` counts attempts in a sliding window across
    /// entries of the scope (§5.11).
    pub(crate) supervise_windows:
        std::collections::HashMap<(String, u32), std::collections::VecDeque<std::time::Instant>>,
    /// Work-tree parent for recursive task and agent grafting.
    pub(crate) current_work_parent: Option<String>,
    /// Modules whose `ensure total` claims passed load-time verification
    /// (§3.6, D129). Fail-closed: executing a claim from a module not in
    /// this set is a typed error, so no path (REPL, patches, bridges) can
    /// turn an unverified claim into a silent no-op.
    pub(crate) totality_verified: std::collections::BTreeSet<String>,
}

fn signal_type_expression(value: &Value) -> Option<String> {
    match value {
        Value::Builtin(name)
            if sema_core::parser::parse_type(name).is_ok()
                && !matches!(name.as_ref(), "signal" | "Signal") =>
        {
            Some(name.to_string())
        }
        Value::Tuple(items) if !items.is_empty() => items
            .iter()
            .map(signal_type_expression)
            .collect::<Option<Vec<_>>>()
            .map(|items| items.join(", ")),
        _ => None,
    }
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

    /// A verified `ensure total` clause is statically discharged — it never
    /// evaluates (`total` is not a runtime binding). Fail-closed: a claim
    /// reaching execution from a module that never passed load-time
    /// verification (REPL fragments, patched bodies, bridges) is a typed
    /// error, never a silent skip (§3.6, D129).
    pub(crate) fn totality_claim_guard(&self, ctx: &Ctx, span: Span) -> ExecResult<()> {
        if self.totality_verified.contains(&ctx.module) {
            return Ok(());
        }
        self.err_at(
            ctx,
            span,
            "ContractViolation",
            "`ensure total` reached execution without load-time verification (§3.6) — this path cannot certify totality",
        )
    }

    pub fn err_at<T>(&self, ctx: &Ctx, span: Span, kind: &str, msg: &str) -> ExecResult<T> {
        rt_err(
            kind,
            format!("{} [{}]", msg, self.locate(&ctx.module, span)),
        )
    }

    pub(crate) fn model_err_at<T>(&self, ctx: &Ctx, span: Span, error: &str) -> ExecResult<T> {
        let (kind, message) = error
            .split_once(": ")
            .filter(|(kind, _)| kind.starts_with("Model"))
            .unwrap_or(("ModelError", error));
        self.err_at(ctx, span, kind, message)
    }

    pub(crate) fn checked_truth(&self, ctx: &Ctx, span: Span, value: &Value) -> ExecResult<bool> {
        match value {
            Value::Struct(value) if self.is_lean_evidence(value) => self.err_at(
                ctx,
                span,
                "TypeError",
                "LeanCheckResult has no implicit truth value; inspect .accepted explicitly",
            ),
            Value::Struct(value) if self.is_smt_evidence(value) => self.err_at(
                ctx,
                span,
                "TypeError",
                "SMT evidence has no implicit truth value; inspect .accepted explicitly",
            ),
            Value::Struct(value) if self.is_cas_evidence(value) => self.err_at(
                ctx,
                span,
                "TypeError",
                "CAS evidence has no implicit truth value; inspect .verified explicitly",
            ),
            Value::Tensor(tensor) if tensor.dtype() == TensorDType::Bool => self.err_at(
                ctx,
                span,
                "DTypeError",
                "boolean Tensor truth value is ambiguous; use any(tensor) or all(tensor) explicitly",
            ),
            Value::Tensor(_) => self.err_at(
                ctx,
                span,
                "DTypeError",
                "Tensor truth value is ambiguous; compare it first, then use any(tensor) or all(tensor) explicitly",
            ),
            Value::Truth(_) => self.err_at(
                ctx,
                span,
                "TypeError",
                "Truth has no implicit bool value; compare with Truth.true/false/unknown or use logical_*",
            ),
            _ => Ok(value.truthy()),
        }
    }

    fn explicit_truth(
        &mut self,
        ctx: &Ctx,
        span: Span,
        value: &Value,
    ) -> ExecResult<crate::finite::TruthValue> {
        match value {
            Value::Truth(value) => Ok(value.clone()),
            Value::Bool(true) => Ok(crate::finite::TruthValue::True),
            Value::Bool(false) => Ok(crate::finite::TruthValue::False),
            other => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!(
                    "three-valued logic expects bool or Truth, got {}",
                    other.type_name()
                ),
            ),
        }
    }

    pub(crate) fn ensure_mutable_struct(
        &self,
        ctx: &Ctx,
        span: Span,
        value: &Rc<StructVal>,
    ) -> ExecResult<()> {
        if self.is_lean_evidence(value) {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                "LeanCheckResult is immutable proof evidence",
            );
        }
        if self.is_smt_evidence(value) {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                "SMT results and proof objects are immutable proof evidence",
            );
        }
        if self.is_cas_evidence(value) {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                "CasResult is immutable external evidence",
            );
        }
        if value.ty == "PyObject" {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                "Python object handles are immutable runtime capabilities",
            );
        }
        if self
            .budget_stack
            .iter()
            .any(|frame| Rc::ptr_eq(&frame.acc, value))
        {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                "a budget's usage record is a read-only view of its spend (LANGUAGE §5.54 Budgets)",
            );
        }
        Ok(())
    }

    pub(crate) fn eval_truth(&mut self, ctx: &Ctx, expr: &Expr) -> ExecResult<bool> {
        let value = self.eval(ctx, expr)?;
        self.checked_truth(ctx, expr.span, &value)
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    pub fn eval(&mut self, ctx: &Ctx, e: &Expr) -> ExecResult<Value> {
        match &e.kind {
            ExprKind::Lit(l) => Ok(lit_value(l)),
            ExprKind::Name(n) => self.lookup(ctx, n, e.span),
            ExprKind::FString(parts) => self.eval_fstring(ctx, parts, e.span),
            ExprKind::SqlString(s) => Ok(Value::str(s.clone())),
            ExprKind::List(items) => Ok(Value::list(self.eval_seq(ctx, items)?)),
            ExprKind::Tuple(items) => {
                let mut out = Vec::new();
                for it in items {
                    out.push(self.eval(ctx, it)?);
                }
                Ok(Value::tuple(out))
            }
            ExprKind::Set(items) => match Value::finite_set(self.eval_seq(ctx, items)?) {
                Ok(value) => Ok(value),
                Err(error) => self.err_at(ctx, e.span, error.kind, &error.message),
            },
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
                let mut map = DictVal::new();
                for (k, v) in pairs {
                    let key = self.eval(ctx, k)?;
                    let value = self.eval(ctx, v)?;
                    if let Err(error) = map.try_insert(key, value) {
                        return self.dict_key_error(ctx, k.span, error);
                    }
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
            ExprKind::Call { func, args } => match self.eval_call(ctx, func, args, e.span) {
                // A budget breach raised inside a `simulate` body knows only the
                // declaration; blame the call expression that invoked it (§5.54).
                Err(Flow::Error(mut error)) if error.pending_site => {
                    error.pending_site = false;
                    let location = self.locate(&ctx.module, e.span);
                    if let Value::Error(payload) = &error.value {
                        error.value = Value::Error(Rc::new(crate::value::ErrorVal {
                            kind: payload.kind.clone(),
                            message: format!("{} [{location}]", payload.message),
                            evidence: payload.evidence.clone(),
                            fields: payload.fields.clone(),
                        }));
                    }
                    Err(Flow::Error(error))
                }
                result => result,
            },
            ExprKind::Unary { op, expr } => {
                let v = self.eval(ctx, expr)?;
                match op {
                    UnaryOp::Not => Ok(Value::Bool(!self.checked_truth(ctx, e.span, &v)?)),
                    UnaryOp::TruthNot => {
                        Ok(Value::Truth(self.explicit_truth(ctx, e.span, &v)?.not()))
                    }
                    UnaryOp::SemNot => {
                        self.semantic_op(ctx, "logic_not", v, Value::str(""), Vec::new(), e.span)
                    }
                    UnaryOp::BitNot => match v {
                        Value::Int(i) => Ok(Value::Int(!i)),
                        Value::BigInt(i) => exact_integer_result(self, ctx, e.span, !(*i).clone()),
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        other => self.err_at(
                            ctx,
                            e.span,
                            "TypeError",
                            &format!("cannot bitnot {}", other.type_name()),
                        ),
                    },
                    UnaryOp::Neg => match v {
                        Value::Int(i) => match i.checked_neg() {
                            Some(value) => Ok(Value::Int(value)),
                            None => exact_integer_result(self, ctx, e.span, -BigInt::from(i)),
                        },
                        Value::BigInt(i) => exact_integer_result(self, ctx, e.span, -(*i).clone()),
                        Value::Rational(value) => {
                            exact_rational_result(self, ctx, e.span, -(*value).clone())
                        }
                        Value::Float(f) => Ok(Value::Float(-f)),
                        Value::Tensor(tensor) if tensor.dtype() == TensorDType::Complex => {
                            match crate::tensor::negate_complex_tensor(&tensor) {
                                Ok(value) => Ok(value),
                                Err(error) => self.tensor_build_error(ctx, e.span, error),
                            }
                        }
                        Value::Domain(value) => match crate::domains::negate(&value) {
                            Ok(value) => Ok(value),
                            Err(error) => self.err_at(ctx, e.span, error.kind, &error.message),
                        },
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
                if self.eval_truth(ctx, cond)? {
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
                ..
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
                        Err(Flow::Propagate(v.clone()))
                    }
                    Value::Enum(en) if en.enum_name == "Option" && en.variant == "Some" => {
                        Ok(en.payload.first().cloned().unwrap_or(Value::None))
                    }
                    Value::None => Err(Flow::Propagate(Value::None)),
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
                stream,
                iterable,
                op,
                init,
                lambda,
                opts,
                ..
            } => {
                if *stream {
                    return self.err_at(
                        ctx,
                        e.span,
                        "UnsupportedError",
                        "parallel stream is not implemented",
                    );
                }
                self.eval_parallel(ctx, iterable, op, init.as_deref(), lambda, opts, e.span)
            }
            ExprKind::ParallelComprehension(inner) => {
                if let Some(result) =
                    self.try_isolated_agent_parallel_comprehension(ctx, inner, e.span)
                {
                    return result;
                }
                // fail_fast sequential execution; errors become ParallelError.
                match self.eval(ctx, inner) {
                    Ok(v) => Ok(v),
                    Err(Flow::Error(err)) if err.suspension_kind().is_some() => {
                        Err(Flow::Error(err))
                    }
                    Err(Flow::Error(err)) => {
                        let cause = err.value;
                        let mut wrapped = RtError::with_evidence(
                            "ParallelError",
                            format!(
                                "parallel batch aborted: {}",
                                RtError::from_value(cause.clone()).message()
                            ),
                            vec![cause.clone()],
                        );
                        wrapped.add_field("causes", Value::list(vec![cause]));
                        Err(Flow::Error(wrapped))
                    }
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
                if let Err(breach) = self.check_spawn_budget(spawn_depth) {
                    return Err(self.breach_at(ctx, e.span, &breach));
                }
                if let Some(frame) = self.circuit_stack.last_mut() {
                    frame.record_spawn(spawn_depth).map_err(|message| {
                        Flow::Error(RtError::new("CircuitStoreError", message))
                    })?;
                }
                let id = self.next_task_id;
                self.next_task_id += 1;
                let parent = self
                    .current_work_parent
                    .clone()
                    .unwrap_or_else(|| "root".to_string());
                let site = self
                    .replay_sites
                    .get(&(ctx.module.clone(), e.span.start, e.span.end))
                    .ok_or_else(|| {
                        Flow::Error(RtError::new(
                            "TaskError",
                            "spawn has no structural source identity",
                        ))
                    })?;
                let occurrence = self
                    .task_spawn_counts
                    .entry((parent.clone(), site.clone()))
                    .or_default();
                *occurrence += 1;
                let identity = format!(
                    "task-{}",
                    crate::observation::sha256_hex(
                        format!("{parent}|{site}|{occurrence}").as_bytes()
                    )
                );
                let task = Rc::new(TaskVal {
                    id,
                    identity,
                    spawn_depth,
                    observed: std::cell::Cell::new(false),
                    output_tainted: std::cell::Cell::new(false),
                    state: std::cell::RefCell::new(TaskState::Pending {
                        expr: (**inner).clone(),
                        module: ctx.module.clone(),
                        env: ctx.env.clone(),
                        row: self
                            .effect_stack
                            .last()
                            .cloned()
                            .zip(self.effect_scope_stack.last().cloned()),
                        budgets: self.budget_stack.clone(),
                        policies: self.policies.clone(),
                        tainted: self.frame_taint.last().copied().unwrap_or(false),
                    }),
                });
                if let Some(owner) = self.task_owners.last_mut() {
                    owner.push(task.clone());
                } else {
                    return self.err_at(
                        ctx,
                        e.span,
                        "TaskError",
                        "spawn requires a callable owner",
                    );
                }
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
                let (verdict, _) = self.eval_semantics(ctx, args, "semantics", e.span)?;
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
        // A bare undefined name is always a NameError — a typo must never
        // silently become a callable stub or a fabricated value.
        self.err_at(ctx, span, "NameError", &format!("undefined name '{name}'"))
    }

    /// True iff `v`'s runtime type is exactly `name` or conforms to trait `name`
    /// (transitively through supertraits) — the `is` operator's test (§3.9).
    pub fn value_conforms(&self, v: &Value, name: &str) -> bool {
        let tn = v.type_name();
        tn == name
            || tn == "rational" && matches!(name, "QQ" | "Rational")
            || self.type_conforms(&tn, name)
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

    fn eval_fstring(&mut self, ctx: &Ctx, parts: &[FStringPart], span: Span) -> ExecResult<Value> {
        let mut out = String::new();
        for part in parts {
            match part {
                FStringPart::Lit(s) => {
                    if let Err(message) = push_format_output(&mut out, s) {
                        return self.err_at(ctx, span, "FormatError", &message);
                    }
                }
                FStringPart::Expr { expr, format } => {
                    let v = self.eval(ctx, expr)?;
                    match format_value(&v, format.as_deref()) {
                        Ok(formatted) => {
                            if let Err(message) = push_format_output(&mut out, &formatted) {
                                return self.err_at(ctx, span, "FormatError", &message);
                            }
                        }
                        Err(message) => {
                            return self.err_at(ctx, span, "FormatError", &message);
                        }
                    }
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
                if !self.checked_truth(ctx, left.span, &l)? {
                    return Ok(Value::Bool(false));
                }
                let r = self.eval(ctx, right)?;
                return Ok(Value::Bool(self.checked_truth(ctx, right.span, &r)?));
            }
            BinOp::Or => {
                let l = self.eval(ctx, left)?;
                if self.checked_truth(ctx, left.span, &l)? {
                    return Ok(Value::Bool(true));
                }
                let r = self.eval(ctx, right)?;
                return Ok(Value::Bool(self.checked_truth(ctx, right.span, &r)?));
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
            Xor => {
                let left = self.checked_truth(ctx, span, &l)?;
                let right = self.checked_truth(ctx, span, &r)?;
                return Ok(Value::Bool(left ^ right));
            }
            TruthAnd | TruthOr | TruthXor | Implies | Iff => {
                let left = self.explicit_truth(ctx, span, &l)?;
                let right = self.explicit_truth(ctx, span, &r)?;
                let result = match op {
                    TruthAnd => left.and(right),
                    TruthOr => left.or(right),
                    TruthXor => left.xor(right),
                    Implies => left.implies(right),
                    Iff => left.iff(right),
                    _ => unreachable!("three-valued operator was matched"),
                };
                return Ok(Value::Truth(result));
            }
            Subset | ProperSubset | Superset => {
                let (Value::FiniteSet(left), Value::FiniteSet(right)) = (&l, &r) else {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        &format!(
                            "set operator expects FiniteSet operands, got {} and {}",
                            l.type_name(),
                            r.type_name()
                        ),
                    );
                };
                return match op {
                    Subset => Ok(Value::Bool(left.subset_of(right))),
                    ProperSubset => Ok(Value::Bool(left.proper_subset_of(right))),
                    Superset => Ok(Value::Bool(right.subset_of(left))),
                    _ => unreachable!("finite-set operator was matched"),
                };
            }
            SetUnion | SetIntersection | SetDifference | SymmetricDifference => {
                let (Value::FiniteSet(left), Value::FiniteSet(right)) = (&l, &r) else {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "set operator expects FiniteSet operands",
                    );
                };
                return match op {
                    SetUnion => left.union(right),
                    SetIntersection => left.intersection(right),
                    SetDifference => left.difference(right),
                    SymmetricDifference => left.symmetric_difference(right),
                    _ => unreachable!("finite-set operator was matched"),
                }
                .map(|set| Value::FiniteSet(Rc::new(set)))
                .map_err(|error| Flow::Error(RtError::new(error.kind, error.message)));
            }
            Eq | NotEq => {
                if let Err(error) = crate::domains::check_quantity_equality(&l, &r) {
                    return self.err_at(ctx, span, error.kind, &error.message);
                }
                let equal = l.eq_val(&r);
                return Ok(Value::Bool(if matches!(op, Eq) { equal } else { !equal }));
            }
            In | NotIn => {
                if let Value::Domain(container) = &r {
                    if let Some(result) = crate::domains::contains(container, &l) {
                        let found = match result {
                            Ok(found) => found,
                            Err(error) => {
                                return self.err_at(ctx, span, error.kind, &error.message)
                            }
                        };
                        return Ok(Value::Bool(if matches!(op, In) { found } else { !found }));
                    }
                }
                if let Value::FiniteSet(container) = &r {
                    return match container.contains(&l) {
                        Ok(found) => Ok(Value::Bool(if matches!(op, In) { found } else { !found })),
                        Err(error) => self.err_at(ctx, span, error.kind, &error.message),
                    };
                }
                let found = match &r {
                    Value::List(items) => items.borrow().iter().any(|x| x.eq_val(&l)),
                    Value::Tuple(items) => items.iter().any(|x| x.eq_val(&l)),
                    Value::Dict(map) => match map.borrow().contains_value(&l) {
                        Ok(found) => found,
                        Err(error) => return self.dict_key_error(ctx, span, error),
                    },
                    Value::Str(s) => s.contains(&l.text()),
                    Value::Bytes(bytes) => match &l {
                        Value::Int(byte) => match u8::try_from(*byte) {
                            Ok(byte) => bytes.contains(&byte),
                            Err(_) => {
                                return self.err_at(
                                    ctx,
                                    span,
                                    "ValueError",
                                    &format!("byte must be in 0..=255, got {byte}"),
                                )
                            }
                        },
                        Value::Bytes(needle) => {
                            needle.is_empty()
                                || bytes
                                    .windows(needle.len())
                                    .any(|window| window == needle.as_slice())
                        }
                        other => {
                            return self.err_at(
                                ctx,
                                span,
                                "TypeError",
                                &format!(
                                    "'in <bytes>' requires an int or bytes left operand, got {}",
                                    other.type_name()
                                ),
                            )
                        }
                    },
                    _ => {
                        return self.err_at(
                            ctx,
                            span,
                            "TypeError",
                            &format!(
                                "right operand of '{}' is not a container: {}",
                                if matches!(op, In) { "in" } else { "not in" },
                                r.type_name()
                            ),
                        )
                    }
                };
                return Ok(Value::Bool(if matches!(op, In) { found } else { !found }));
            }
            Lt | LtEq | Gt | GtEq => {
                if let Some(ordering) = crate::domains::compare(&l, &r) {
                    let ordering = match ordering {
                        Ok(ordering) => ordering,
                        Err(error) => return self.err_at(ctx, span, error.kind, &error.message),
                    };
                    let result = match op {
                        Lt => ordering.is_lt(),
                        LtEq => !ordering.is_gt(),
                        Gt => ordering.is_gt(),
                        GtEq => !ordering.is_lt(),
                        _ => unreachable!("ordered comparison was matched"),
                    };
                    return Ok(Value::Bool(result));
                }
                if l.is_numeric_scalar() && r.is_numeric_scalar() {
                    let ordering = l.numeric_cmp(&r);
                    let res = match (op, ordering) {
                        (Lt, Some(ordering)) => ordering.is_lt(),
                        (LtEq, Some(ordering)) => !ordering.is_gt(),
                        (Gt, Some(ordering)) => ordering.is_gt(),
                        (GtEq, Some(ordering)) => !ordering.is_lt(),
                        _ => false,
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
                    o.op == op_str && o.left == ls.ty && type_name_matches(&o.right, &rt)
                });
                if let Some(idx) = hit {
                    return self.call_operator(idx, l.clone(), r.clone());
                }
            }
        }
        if let Some(result) = crate::domains::binary(op, &l, &r) {
            return match result {
                Ok(value) => Ok(value),
                Err(error) => self.err_at(ctx, span, error.kind, &error.message),
            };
        }
        if matches!(l, Value::Rational(_)) || matches!(r, Value::Rational(_)) {
            let approximate = matches!(l, Value::Float(_) | Value::Sim(_))
                || matches!(r, Value::Float(_) | Value::Sim(_));
            let result = if approximate {
                approximate_rational_binary(op, &l, &r)
            } else {
                exact_rational_binary(op, &l, &r)
            };
            if let Some(result) = result {
                return match result {
                    Ok(value) => Ok(value),
                    Err(RationalOpError::DivisionByZero) => {
                        self.err_at(ctx, span, "DivisionByZero", "rational division by zero")
                    }
                    Err(RationalOpError::NonIntegerExponent) => self.err_at(
                        ctx,
                        span,
                        "DomainError",
                        "an exact rational power requires an integer exponent",
                    ),
                    Err(RationalOpError::NonFiniteOperand) => self.err_at(
                        ctx,
                        span,
                        "DomainError",
                        "rational arithmetic requires finite approximate operands",
                    ),
                    Err(RationalOpError::Domain) => self.err_at(
                        ctx,
                        span,
                        "DomainError",
                        "rational exponentiation has no result in the real domain",
                    ),
                    Err(RationalOpError::Overflow) => self.err_at(
                        ctx,
                        span,
                        "OverflowError",
                        "rational mixed arithmetic is outside the finite f64 range",
                    ),
                    Err(RationalOpError::Resource(error)) => {
                        self.err_at(ctx, span, "ResourceLimit", &error.to_string())
                    }
                };
            }
        }
        if matches!(op, Div) {
            if let (Value::Int(left), Value::Int(right)) = (&l, &r) {
                if *right == 0 {
                    return self.err_at(ctx, span, "DivisionByZero", "division by zero");
                }
                const MAX_EXACT_F64_INTEGER: u64 = 1_u64 << 53;
                if left.unsigned_abs() <= MAX_EXACT_F64_INTEGER
                    && right.unsigned_abs() <= MAX_EXACT_F64_INTEGER
                {
                    return Ok(Value::Float(*left as f64 / *right as f64));
                }
            }
            if let (Some(left), Some(right)) = (l.as_bigint(), r.as_bigint()) {
                if right.is_zero() {
                    return self.err_at(ctx, span, "DivisionByZero", "division by zero");
                }
                let quotient = BigRational::new(left, right).to_f64();
                return match quotient.filter(|value| value.is_finite()) {
                    Some(value) => Ok(Value::Float(value)),
                    None => self.err_at(
                        ctx,
                        span,
                        "OverflowError",
                        "exact integer quotient is outside the finite f64 range",
                    ),
                };
            }
            let mixed_bigint_overflow = match (&l, &r) {
                (Value::BigInt(value), Value::Float(_))
                | (Value::Float(_), Value::BigInt(value)) => {
                    value.to_f64().is_none_or(|value| !value.is_finite())
                }
                _ => false,
            };
            if mixed_bigint_overflow {
                return self.err_at(
                    ctx,
                    span,
                    "OverflowError",
                    "exact integer operand is outside the finite f64 range",
                );
            }
        }
        if l.as_bigint().is_some() && r.as_bigint().is_some() && !matches!(op, Div) {
            if let Some(result) = exact_integer_binary(op, &l, &r) {
                return match result {
                    Ok(value) => Ok(value),
                    Err(ExactIntegerError::DivisionByZero) => {
                        self.err_at(ctx, span, "DivisionByZero", "integer division by zero")
                    }
                    Err(ExactIntegerError::InvalidShift) => self.err_at(
                        ctx,
                        span,
                        "ValueError",
                        "shift amount must be a non-negative bounded integer",
                    ),
                    Err(ExactIntegerError::Resource(error)) => {
                        self.err_at(ctx, span, "ResourceLimit", &error.to_string())
                    }
                };
            }
        }
        match (op, &l, &r) {
            (Pow, _, _) => {
                let (a, b) = match (l.as_f64(), r.as_f64()) {
                    (Some(a), Some(b)) => (a, b),
                    _ if l.is_numeric_scalar() && r.is_numeric_scalar() => {
                        return self.err_at(
                            ctx,
                            span,
                            "OverflowError",
                            "integer operand is outside the finite f64 exponentiation range",
                        )
                    }
                    _ => return self.err_at(ctx, span, "TypeError", "non-numeric exponentiation"),
                };
                if a == 0.0 && b < 0.0 {
                    return self.err_at(
                        ctx,
                        span,
                        "DivisionByZero",
                        "zero cannot be raised to a negative power",
                    );
                }
                let value = a.powf(b);
                if value.is_nan() {
                    self.err_at(
                        ctx,
                        span,
                        "DomainError",
                        "real exponentiation has no result in the real domain",
                    )
                } else if !value.is_finite() {
                    self.err_at(
                        ctx,
                        span,
                        "OverflowError",
                        "exponentiation result is outside the finite f64 range",
                    )
                } else {
                    Ok(Value::Float(value))
                }
            }
            (Add, Value::Str(a), Value::Str(b)) => Ok(Value::str(format!("{a}{b}"))),
            (Add, Value::Bytes(a), Value::Bytes(b)) => {
                let mut joined = Vec::with_capacity(a.len() + b.len());
                joined.extend_from_slice(a);
                joined.extend_from_slice(b);
                Ok(Value::Bytes(Rc::new(joined)))
            }
            (Add, Value::List(a), Value::List(b)) => {
                let left = a.borrow();
                let right = b.borrow();
                let Some(output_len) = left.len().checked_add(right.len()) else {
                    return self.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        "list concatenation size overflow",
                    );
                };
                if output_len > MAX_LIST_ELEMENTS {
                    return self.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        "list concatenation exceeds the 1000000-item limit",
                    );
                }
                let mut out = Vec::with_capacity(output_len);
                out.extend(left.iter().cloned());
                out.extend(right.iter().cloned());
                Ok(Value::list(out))
            }
            // Sequence repetition (`[x] * n`, `n * [x]`, `"ab" * n`) — Pythonic
            // and much faster than an append loop for building filled buffers.
            (Mul, Value::List(a), Value::Int(n)) | (Mul, Value::Int(n), Value::List(a)) => {
                let src = a.borrow();
                let count = (*n).max(0) as usize;
                let Some(output_len) = src.len().checked_mul(count) else {
                    return self.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        "list repetition size overflow",
                    );
                };
                if output_len > MAX_LIST_ELEMENTS {
                    return self.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        "list repetition exceeds the 1000000-item limit",
                    );
                }
                let mut out = Vec::with_capacity(output_len);
                for _ in 0..count {
                    out.extend(src.iter().cloned());
                }
                Ok(Value::list(out))
            }
            (Mul, Value::List(_), Value::BigInt(n)) | (Mul, Value::BigInt(n), Value::List(_))
                if n.sign() == Sign::Minus =>
            {
                Ok(Value::list(Vec::new()))
            }
            (Mul, Value::List(values), Value::BigInt(_))
            | (Mul, Value::BigInt(_), Value::List(values))
                if values.borrow().is_empty() =>
            {
                Ok(Value::list(Vec::new()))
            }
            (Mul, Value::List(_), Value::BigInt(_)) | (Mul, Value::BigInt(_), Value::List(_)) => {
                self.err_at(
                    ctx,
                    span,
                    "ResourceLimit",
                    "list repetition count exceeds the materialization limit",
                )
            }
            (Mul, Value::Str(s), Value::Int(n)) | (Mul, Value::Int(n), Value::Str(s)) => {
                let count = (*n).max(0) as usize;
                let Some(bytes) = s.len().checked_mul(count) else {
                    return self.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        "string repetition size overflow",
                    );
                };
                if bytes > 8 * 1024 * 1024 {
                    return self.err_at(
                        ctx,
                        span,
                        "ResourceLimit",
                        "string repetition exceeds the 8388608-byte limit",
                    );
                }
                Ok(Value::str(s.repeat(count)))
            }
            (Mul, Value::Str(_), Value::BigInt(n)) | (Mul, Value::BigInt(n), Value::Str(_))
                if n.sign() == Sign::Minus =>
            {
                Ok(Value::str(""))
            }
            (Mul, Value::Str(value), Value::BigInt(_))
            | (Mul, Value::BigInt(_), Value::Str(value))
                if value.is_empty() =>
            {
                Ok(Value::str(""))
            }
            (Mul, Value::Str(_), Value::BigInt(_)) | (Mul, Value::BigInt(_), Value::Str(_)) => self
                .err_at(
                    ctx,
                    span,
                    "ResourceLimit",
                    "string repetition count exceeds the materialization limit",
                ),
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
            (FloorDiv, _, _) => {
                let (a, b) = (l.as_f64(), r.as_f64());
                match (a, b) {
                    (Some(_), Some(0.0)) => {
                        self.err_at(ctx, span, "DivisionByZero", "floor division by zero")
                    }
                    (Some(a), Some(b)) => Ok(Value::Float(sema_math::python_float_divmod(a, b).0)),
                    _ => self.err_at(ctx, span, "TypeError", "non-numeric floor division"),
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
                        _ => sema_math::python_float_divmod(a, b).1,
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
    /// (§3.6, §5.54). The canonical tokenizer counts requests with inference
    /// special tokens and completions as plain text; both fall back to the
    /// shared byte estimator. Cost uses the `[pricing] per_token` config rate
    /// (default $1/1M).
    pub(crate) fn record_model_usage(&self, prompt: &str, output: &str) {
        if self.meter_stack.is_empty() && self.budget_stack.is_empty() {
            return;
        }
        let p = self.count_model_prompt_tokens(prompt);
        let c = self.count_tokens(output);
        self.record_counted_model_usage(p, c);
    }

    /// Counts from the canonical tokenizer may be reused by an immutable plan.
    pub(crate) fn record_counted_model_usage(&self, p: i64, c: i64) {
        if self.meter_stack.is_empty() && self.budget_stack.is_empty() {
            return;
        }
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
            bf.spend.charge_model(1, (p + c).max(0) as u64);
        }
    }

    fn generation_journal_identity(&self) -> (String, String, String) {
        if !self.active_providers.contains("generate") {
            if let Some((name, module)) = self.capability_providers.get("generate") {
                return (
                    format!("{module}.{name}"),
                    "sema-provider".into(),
                    format!("provider:{module}.{name}"),
                );
            }
        }
        #[cfg(feature = "real-model")]
        {
            if self.config.model_bundle_identity.is_some()
                || self.config.legacy_model_paths.is_some()
            {
                if let Some(identity) = self.real.loaded_model_identity() {
                    return (
                        "loaded-generation-artifacts".into(),
                        "candle-quantized-llama".into(),
                        identity.to_string(),
                    );
                }
            }
            if let Some(identity) = &self.config.model_bundle_identity {
                return (
                    "manifest-bound".into(),
                    "candle-quantized-llama".into(),
                    identity.clone(),
                );
            }
            if self.config.legacy_model_paths.is_some() {
                return (
                    "legacy-project-artifacts".into(),
                    "candle-quantized-llama".into(),
                    "legacy-unbound".into(),
                );
            }
        }
        (
            "builtin-mock".into(),
            "deterministic-mock".into(),
            "builtin-mock".into(),
        )
    }

    fn record_generation_decision(
        &mut self,
        mode: &str,
        verdict: &str,
        prompt: &str,
        output: &str,
        error: &str,
        max_tokens: usize,
    ) {
        let (model, backend, identity) = self.generation_journal_identity();
        self.journal.decision(
            "model.invoke",
            &[
                ("verdict", verdict.to_string()),
                ("mode", mode.to_string()),
                ("model", model),
                ("backend", backend),
                ("model_identity", identity),
                ("seed", self.config.seed.to_string()),
                ("max_tokens", max_tokens.to_string()),
                ("prompt_preview", preview(prompt, 96)),
                ("output_preview", preview(output, 96)),
                ("error", error.to_string()),
            ],
        );
    }

    /// Merge usage reported by an isolated child session into every enclosing
    /// meter and budget frame without sharing the child's Rc value graph.
    pub(crate) fn charge_isolated_usage(&self, calls: i64, tokens: i64, agent_calls: u64) {
        for frame in &self.budget_stack {
            frame.spend.charge_agents(agent_calls);
            frame
                .spend
                .charge_model(calls.max(0) as u64, tokens.max(0) as u64);
        }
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

    pub(crate) fn agent_generate(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        mock: impl FnOnce() -> String,
    ) -> Result<String, String> {
        let out = match self.agent_generate_inner(prompt, max_tokens, mock) {
            Ok(out) => out,
            Err(error) => {
                self.record_model_usage(prompt, "");
                self.record_generation_decision("single", "error", prompt, "", &error, max_tokens);
                return Err(error);
            }
        };
        self.record_model_usage(prompt, &out);
        self.record_generation_decision("single", "ok", prompt, &out, "", max_tokens);
        Ok(out)
    }

    /// The complete-document protocol does not clamp its promised reserve.
    /// It submits the admitted bytes/cap, charges actual usage even on protocol
    /// violations, and never substitutes a deterministic answer for a provider.
    pub(crate) fn generate_complete_observed(
        &mut self,
        ctx: &Ctx,
        span: Span,
        plan: &crate::bounded_model_plan::CompletePlan,
    ) -> ExecResult<String> {
        let prompt = plan.prompt();
        let completion = plan.completion_tokens();
        let tokenizer = self.complete_tokenizer_identity()?;
        plan.preflight_execution(self)?;
        let observation = self.begin_model_observation(&ctx.module, span, prompt, completion)?;
        let previous_boundary = self.complete_provider_boundary;
        self.complete_provider_boundary = true;
        let result = self.agent_generate_inner(prompt, completion, String::new);
        self.complete_provider_boundary = previous_boundary;
        let result = match result {
            Ok(output)
                if self.complete_tokenizer_identity().ok().as_deref()
                    != Some(tokenizer.as_str()) =>
            {
                self.record_counted_model_usage(plan.prompt_tokens(), 0);
                self.record_complete_decision(
                    "complete.generate",
                    plan.model_identity(),
                    &tokenizer,
                    prompt,
                    plan.prompt_tokens() as u64,
                    completion,
                    Some(&output),
                    None,
                    None,
                    None,
                    "tokenizer_changed",
                    false,
                    "ModelTokenizerChanged",
                );
                Err("ModelTokenizerChanged: provider changed the admitted tokenizer identity; completion usage is unavailable".to_string())
            }
            Ok(output) => match self.count_complete_tokens(&output) {
                Ok(tokens) => {
                    self.record_counted_model_usage(plan.prompt_tokens(), tokens as i64);
                    self.record_complete_decision(
                        "complete.generate",
                        plan.model_identity(),
                        &tokenizer,
                        prompt,
                        plan.prompt_tokens() as u64,
                        completion,
                        Some(&output),
                        Some(tokens),
                        None,
                        None,
                        if tokens > completion as u64 {
                            "completion_cap"
                        } else {
                            "returned"
                        },
                        false,
                        if tokens > completion as u64 {
                            "ModelCompletionCapExceeded"
                        } else {
                            ""
                        },
                    );
                    if tokens > completion as u64 {
                        Err("ModelCompletionCapExceeded: provider exceeded the admitted complete-output ceiling".to_string())
                    } else {
                        self.record_generation_decision(
                            "complete", "ok", prompt, &output, "", completion,
                        );
                        Ok(output)
                    }
                }
                Err(_) => {
                    self.record_counted_model_usage(plan.prompt_tokens(), 0);
                    self.record_complete_decision(
                        "complete.generate",
                        plan.model_identity(),
                        &tokenizer,
                        prompt,
                        plan.prompt_tokens() as u64,
                        completion,
                        Some(&output),
                        None,
                        None,
                        None,
                        "tokenization_error",
                        false,
                        "ModelResourceError",
                    );
                    Err("ModelResourceError: completion tokenization failed; completion usage is unavailable".to_string())
                }
            },
            Err(error) => {
                self.record_counted_model_usage(plan.prompt_tokens(), 0);
                self.record_complete_decision(
                    "complete.generate",
                    plan.model_identity(),
                    &tokenizer,
                    prompt,
                    plan.prompt_tokens() as u64,
                    completion,
                    None,
                    None,
                    None,
                    None,
                    "backend_error",
                    false,
                    error
                        .split_once(": ")
                        .map(|(kind, _)| kind)
                        .unwrap_or("ModelError"),
                );
                Err(error)
            }
        };
        if let Err(error) = &result {
            self.record_generation_decision("complete", "error", prompt, "", error, completion);
        }
        self.finish_operation_observation(observation, result.as_ref().err().map(String::as_str))?;
        let output = match result {
            Ok(output) => output,
            Err(error) => return self.model_err_at(ctx, span, &error),
        };
        if let Some(breach) = self.budget_overrun() {
            return Err(self.breach_at_call_site(&breach));
        }
        self.check_time_budget("returning complete model output")
            .map_err(|breach| self.breach_at_call_site(&breach))?;
        Ok(output)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record_complete_decision(
        &mut self,
        kind: &str,
        model_identity: &str,
        tokenizer: &str,
        request: &str,
        prompt_tokens: u64,
        cap: usize,
        response: Option<&str>,
        completion_tokens: Option<u64>,
        score: Option<f64>,
        verdict: Option<bool>,
        outcome: &str,
        delegated: bool,
        error_kind: &str,
    ) {
        if !self.journal.observations_enabled() {
            return;
        }
        let backend = if kind == "complete.verifier" && !delegated {
            self.capability_providers
                .get("judge.bounded")
                .map(|(name, module)| format!("provider:{module}.{name}"))
                .unwrap_or_default()
        } else {
            self.generation_journal_identity().2
        };
        self.journal.decision(
            kind,
            &[
                ("model_identity", model_identity.to_string()),
                ("backend_identity", backend),
                ("tokenizer_identity", tokenizer.to_string()),
                (
                    "request_sha256",
                    crate::observation::sha256_hex(request.as_bytes()),
                ),
                ("prompt_tokens", prompt_tokens.to_string()),
                ("max_tokens", cap.to_string()),
                (
                    "response_sha256",
                    response
                        .map(|text| crate::observation::sha256_hex(text.as_bytes()))
                        .unwrap_or_default(),
                ),
                (
                    "completion_tokens",
                    completion_tokens
                        .map(|tokens| tokens.to_string())
                        .unwrap_or_else(|| "unavailable".into()),
                ),
                (
                    "score",
                    score.map(|score| score.to_string()).unwrap_or_default(),
                ),
                (
                    "verdict",
                    verdict.map(|value| value.to_string()).unwrap_or_default(),
                ),
                ("outcome", outcome.to_string()),
                ("delegated", delegated.to_string()),
                ("model_calls", "1".into()),
                ("error_kind", error_kind.to_string()),
            ],
        );
    }

    /// The one budgeted generation entry point (§5.54): pre-flight every
    /// active budget (a refused call is a `BudgetExceeded` and no model runs),
    /// clamp `max_tokens` to the tightest remaining `tokens`, generate,
    /// charge, and fail if a backend ignored the clamp. A breach is blamed on
    /// the innermost call expression — the `generate(...)`, `agent(...)`, or
    /// `simulate def` call that asked for the model — never a declaration.
    pub(crate) fn agent_generate_observed(
        &mut self,
        ctx: &Ctx,
        span: Span,
        prompt: &str,
        max_tokens: usize,
        mock: impl FnOnce() -> String,
    ) -> ExecResult<String> {
        if self.active_providers.contains("judge.bounded") && self.complete_verifier_turn.is_some()
        {
            return self.generate_verifier_delegate(ctx, span, prompt, max_tokens);
        }
        let ceiling = self
            .preflight_model_call(prompt, max_tokens)
            .map_err(|breach| self.breach_at_call_site(&breach))?;
        let observation = self.begin_model_observation(&ctx.module, span, prompt, ceiling)?;
        // The deterministic engine stands in for a model that honours
        // `max_tokens`, so a budget clamp truncates its text too.
        let clamped = ceiling < max_tokens;
        let result = self.agent_generate(prompt, ceiling, || {
            let text = mock();
            if clamped {
                crate::budget::truncate_to_tokens(text, ceiling)
            } else {
                text
            }
        });
        self.finish_operation_observation(observation, result.as_ref().err().map(String::as_str))?;
        let output = match result {
            Ok(output) => output,
            Err(error) => return self.model_err_at(ctx, span, &error),
        };
        if let Some(breach) = self.budget_overrun() {
            return Err(self.breach_at_call_site(&breach));
        }
        Ok(output)
    }

    /// The effective heal-apply mode, parsed fail-closed during config loading.
    pub(crate) fn heal_mode(&self) -> crate::config::HealApply {
        self.config.heal_apply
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
        // The same budget and clause passes as `sema check` and the loader
        // (D152): a patched body cannot smuggle in a clause nothing reads.
        crate::clauses::validate_fragment(&parsed, source)
            .map_err(|error| format!("patch rejected: {error}"))?;
        // Certified totality (§3.6, D129): a hot-swapped body never re-runs
        // load-time verification, so a patch may not claim `ensure total` —
        // and it may not overwrite a def in a module whose verified claims
        // could then silently refer to the patched, unverified body. The
        // module-level verified set is dropped on patch install: subsequent
        // claim executions in this module fail closed.
        for decl in &parsed.decls {
            if let DeclKind::Def(def) = &decl.kind {
                if crate::totality::claims_total(def) {
                    return Err(format!(
                        "patch defines `{}` with `ensure total`: totality is verified at load and cannot be claimed by a live patch",
                        def.name
                    ));
                }
            }
        }
        self.totality_verified.remove(module);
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
                            policies: Vec::new(),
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

    /// Install a patch into the running program. Persistent mode validates and
    /// commits the durable record first, so a storage failure cannot leave an
    /// unrecorded in-memory rewrite. Returns the count installed.
    pub(crate) fn apply_live_patch(
        &mut self,
        module: &str,
        source: &str,
        reason: &str,
    ) -> Result<i64, String> {
        if self.persist_enabled() {
            let names = crate::ledger::patch_definition_names(source)?;
            self.persist_patch(module, &names, source, reason)?;
            let installed = self.install_patch_source(module, source)?;
            if installed != names {
                return Err(format!(
                    "persisted patch installed unexpected definitions: expected {names:?}, got {installed:?}"
                ));
            }
            return Ok(installed.len() as i64);
        }
        let names = self.install_patch_source(module, source)?;
        Ok(names.len() as i64)
    }

    /// Loud error when generation is invoked with no `@provides` provider, no
    /// configured real model, and no explicit deterministic opt-in. This is the
    /// no-silent-fallback contract: an absent backend fails typed, it NEVER
    /// fabricates model-like output.
    const NO_GENERATION_BACKEND: &str = "ModelUnavailable: no generation backend configured — set [models] generate + tokenizer to real model artifacts, register an @provides(\"generate\") provider, or set [engine] deterministic = true for an explicit deterministic run";

    pub(crate) fn agent_generate_inner(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        mock: impl FnOnce() -> String,
    ) -> Result<String, String> {
        // A user-registered Sema provider wins (§5.52).
        if let Some(t) = self.provider_text(
            "generate",
            vec![Value::str(prompt), Value::Int(max_tokens as i64)],
        )? {
            return Ok(t);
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
        let bundle_requested = self.config.values.contains_key("models.bundle");
        let real_requested = bundle_requested
            || self.config.values.contains_key("models.generate")
            || self.config.values.contains_key("models.tokenizer");
        if real_requested {
            if !bundle_requested && (gguf.is_empty() || tokenizer.is_empty()) {
                return Err("ModelConfigError: explicit real model requires both generate and tokenizer artifacts".into());
            }
            #[cfg(feature = "real-model")]
            {
                if bundle_requested {
                    let manifest = self.config.model_bundle.clone().ok_or_else(|| {
                        "ModelConfigError: validated model bundle path is unavailable".to_string()
                    })?;
                    let identity = self.config.model_bundle_identity.clone().ok_or_else(|| {
                        "ModelConfigError: validated model bundle identity is unavailable"
                            .to_string()
                    })?;
                    return self
                        .real
                        .generate_bundle(&self.root, &manifest, &identity, prompt, max_tokens)?
                        .ok_or_else(|| {
                            "ModelUnavailable: configured real-model backend is unavailable".into()
                        });
                }
                let (gguf, tokenizer) =
                    self.config.legacy_model_paths.clone().ok_or_else(|| {
                        "ModelConfigError: validated legacy model paths are unavailable".to_string()
                    })?;
                return self
                    .real
                    .generate_legacy_paths(&self.root, &gguf, &tokenizer, prompt, max_tokens)?
                    .ok_or_else(|| {
                        "ModelUnavailable: configured real-model backend is unavailable".into()
                    });
            }
            #[cfg(not(feature = "real-model"))]
            return Err("ModelUnavailable: configured real-model backend is unavailable".into());
        }
        if self.config.deterministic {
            Ok(mock())
        } else {
            Err(Self::NO_GENERATION_BACKEND.into())
        }
    }

    /// Streaming generation seam (§5.25): like `agent_generate`, but `on_token`
    /// receives each decoded piece live so callers can show partial output. The
    /// real model streams token-by-token; under an explicit `[engine]
    /// deterministic` run the deterministic engine streams word-by-word so
    /// behaviour is demonstrable. With neither configured, generation fails loud.
    pub(crate) fn agent_generate_stream(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        mock: impl FnOnce() -> String,
        mut on_token: impl FnMut(&str),
    ) -> Result<String, String> {
        let provider = self.provider_text(
            "generate",
            vec![Value::str(prompt), Value::Int(max_tokens as i64)],
        );
        match provider {
            Ok(Some(text)) => {
                on_token(&text);
                self.record_model_usage(prompt, &text);
                self.record_generation_decision("stream", "ok", prompt, &text, "", max_tokens);
                return Ok(text);
            }
            Ok(None) => {}
            Err(error) => {
                self.record_model_usage(prompt, "");
                self.record_generation_decision("stream", "error", prompt, "", &error, max_tokens);
                return Err(error);
            }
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
        let bundle_requested = self.config.values.contains_key("models.bundle");
        let real_requested = bundle_requested
            || self.config.values.contains_key("models.generate")
            || self.config.values.contains_key("models.tokenizer");
        if real_requested {
            if !bundle_requested && (gguf.is_empty() || tokenizer.is_empty()) {
                return Err("ModelConfigError: explicit real model requires both generate and tokenizer artifacts".into());
            }
            #[cfg(feature = "real-model")]
            let generated = {
                if bundle_requested {
                    let manifest = self.config.model_bundle.clone().ok_or_else(|| {
                        "ModelConfigError: validated model bundle path is unavailable".to_string()
                    })?;
                    let identity = self.config.model_bundle_identity.clone().ok_or_else(|| {
                        "ModelConfigError: validated model bundle identity is unavailable"
                            .to_string()
                    })?;
                    self.real.generate_bundle_stream(
                        &self.root,
                        &manifest,
                        &identity,
                        prompt,
                        max_tokens,
                        &mut on_token,
                    )
                } else {
                    let (gguf, tokenizer) =
                        self.config.legacy_model_paths.clone().ok_or_else(|| {
                            "ModelConfigError: validated legacy model paths are unavailable"
                                .to_string()
                        })?;
                    self.real.generate_legacy_paths_stream(
                        &self.root,
                        &gguf,
                        &tokenizer,
                        prompt,
                        max_tokens,
                        &mut on_token,
                    )
                }
            };
            #[cfg(not(feature = "real-model"))]
            let generated: Result<Option<String>, String> =
                Err("ModelUnavailable: configured real-model backend is unavailable".into());
            let out = match generated {
                Ok(Some(out)) => out,
                Ok(None) => {
                    return Err(
                        "ModelUnavailable: configured real-model backend is unavailable".into(),
                    );
                }
                Err(error) => {
                    self.record_model_usage(prompt, "");
                    self.record_generation_decision(
                        "stream", "error", prompt, "", &error, max_tokens,
                    );
                    return Err(error);
                }
            };
            self.record_model_usage(prompt, &out);
            self.record_generation_decision("stream", "ok", prompt, &out, "", max_tokens);
            return Ok(out);
        }
        if !self.config.deterministic {
            return Err(Self::NO_GENERATION_BACKEND.into());
        }
        // Deterministic path (explicit `[engine] deterministic`): split the
        // deterministic output into whitespace-preserving word chunks.
        let full = mock();
        for (i, word) in full.split_inclusive(' ').enumerate() {
            let _ = i;
            on_token(word);
        }
        self.record_model_usage(prompt, &full);
        self.record_generation_decision("stream", "ok", prompt, &full, "", max_tokens);
        Ok(full)
    }

    /// The embedding seam (§5.43): embed text with the configured model. If
    /// `[models] embed` is a real model id (contains `/`, e.g. an HF repo) and
    /// the `real-model` feature is linked, use the real candle embedder; else the
    /// deterministic built-in hash embedder. Every embed path routes here.
    pub(crate) fn embed_seam(&mut self, text: &str) -> Result<Vec<f64>, String> {
        // A user-registered Sema provider wins (§5.52).
        if let Some(v) = self.provider_embed(text)? {
            return Ok(v);
        }
        let id = self.config.models.get("embed").cloned().unwrap_or_default();
        if self.config.values.contains_key("models.embed") {
            if id == "builtin-hash-embed" {
                return Ok(self.engine.embed(text));
            }
            return self
                .real
                .embed(&id, text)?
                .ok_or_else(|| "ModelUnavailable: configured embed backend is unavailable".into());
        }
        Ok(self.engine.embed(text))
    }

    /// The vision seam (§5.43): caption an image natively with candle BLIP when
    /// `[models] vision` is configured (an HF repo id) + the real-model feature.
    pub(crate) fn caption_seam(
        &mut self,
        provider_path: &str,
        native_path: &str,
    ) -> Result<Option<String>, String> {
        if let Some(t) = self.provider_text("caption", vec![Value::str(provider_path)])? {
            return Ok(Some(t));
        }
        let id = self
            .config
            .models
            .get("vision")
            .cloned()
            .unwrap_or_default();
        if self.config.values.contains_key("models.vision") {
            return self
                .real
                .caption(&id, native_path)?
                .map(Some)
                .ok_or_else(|| {
                    "ModelUnavailable: configured vision backend is unavailable".into()
                });
        }
        Ok(None)
    }

    /// The OCR seam (§5.43): recognize text in an image natively with candle
    /// TrOCR when `[models] ocr` is an HF repo id + the real-model feature.
    pub(crate) fn ocr_seam(
        &mut self,
        provider_path: &str,
        native_path: &str,
    ) -> Result<Option<String>, String> {
        if let Some(t) = self.provider_text("ocr", vec![Value::str(provider_path)])? {
            return Ok(Some(t));
        }
        let id = self.config.models.get("ocr").cloned().unwrap_or_default();
        if self.config.values.contains_key("models.ocr") {
            return self
                .real
                .ocr(&id, native_path)?
                .map(Some)
                .ok_or_else(|| "ModelUnavailable: configured OCR backend is unavailable".into());
        }
        Ok(None)
    }

    /// The VQA seam (§5.43): answer a question about an image natively with candle
    /// moondream when `[models] vqa` is an HF repo id + the real-model feature.
    pub(crate) fn vqa_seam(
        &mut self,
        provider_path: &str,
        native_path: &str,
        question: &str,
    ) -> Result<Option<String>, String> {
        if let Some(t) =
            self.provider_text("vqa", vec![Value::str(provider_path), Value::str(question)])?
        {
            return Ok(Some(t));
        }
        let id = self.config.models.get("vqa").cloned().unwrap_or_default();
        if self.config.values.contains_key("models.vqa") {
            return self
                .real
                .vqa(&id, native_path, question)?
                .map(Some)
                .ok_or_else(|| "ModelUnavailable: configured VQA backend is unavailable".into());
        }
        Ok(None)
    }

    /// The STT seam (§5.43): transcribe a WAV natively with candle Whisper when
    /// `[models] stt` is configured (an HF repo id) + the real-model feature.
    /// Returns None otherwise (caller can use the SDK's Python path).
    pub(crate) fn transcribe_seam(
        &mut self,
        provider_path: &str,
        native_path: &str,
    ) -> Result<Option<String>, String> {
        if let Some(t) = self.provider_text("transcribe", vec![Value::str(provider_path)])? {
            return Ok(Some(t));
        }
        let id = self.config.models.get("stt").cloned().unwrap_or_default();
        if self.config.values.contains_key("models.stt") {
            return self
                .real
                .transcribe(&id, native_path)?
                .map(Some)
                .ok_or_else(|| "ModelUnavailable: configured STT backend is unavailable".into());
        }
        Ok(None)
    }

    /// Streaming STT seam (§5.25): emit each 30 s window's transcript via
    /// `on_segment` as it decodes. Returns the full transcript, or None if no STT
    /// model is configured.
    pub(crate) fn transcribe_stream_seam(
        &mut self,
        provider_path: &str,
        native_path: &str,
        mut on_segment: impl FnMut(&str),
    ) -> Result<Option<String>, String> {
        if let Some(text) = self.provider_text("transcribe", vec![Value::str(provider_path)])? {
            on_segment(&text);
            return Ok(Some(text));
        }
        let id = self.config.models.get("stt").cloned().unwrap_or_default();
        if self.config.values.contains_key("models.stt") {
            return self
                .real
                .transcribe_stream(&id, native_path, on_segment)?
                .map(Some)
                .ok_or_else(|| "ModelUnavailable: configured STT backend is unavailable".into());
        }
        Ok(None)
    }

    /// Record a recoverable degradation. It is ALWAYS surfaced — journaled and
    /// emitted through the active debugger or stderr — so nothing is silently
    /// swallowed. In strict mode it becomes a hard error instead (§5.40).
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
        let warning =
            format!("[sema:warn] {kind}: {msg} (recovered; set SEMA_STRICT=1 to fail hard)\n");
        if !self.dbg_output("stderr", &warning) {
            eprint!("{warning}");
        }
        Ok(())
    }

    /// Get or classify a function's VM chunk. The cache retains the exact
    /// compiler bail reason, so fallback execution is observable rather than a
    /// transparent `Option::None`.
    pub(crate) fn get_or_compile(
        &mut self,
        module: &str,
        def: &Rc<FnDef>,
    ) -> crate::bytecode::CachedChunk {
        let key = Rc::as_ptr(def) as usize;
        if let Some((_, entry)) = self.chunks.get(&key) {
            return entry.clone();
        }
        let menv = self.menv(module);
        let is_global = |name: &str| {
            crate::prelude::is_prelude_name(name)
                || crate::prelude::is_stdlib_module(name)
                || menv.get(name).is_some()
        };
        let cached = match crate::bytecode::try_compile(def, &is_global) {
            crate::bytecode::CompileOutcome::Bytecode(chunk) => {
                crate::bytecode::CachedChunk::Bytecode(Rc::new(chunk))
            }
            crate::bytecode::CompileOutcome::InterpreterOnly(reason) => {
                crate::bytecode::CachedChunk::InterpreterOnly(reason)
            }
        };
        if self.chunks.len() == MAX_CACHED_FUNCTIONS {
            // Active calls own their chunks independently; eviction cannot
            // invalidate a running frame or change callable semantics.
            self.chunks.clear();
        }
        self.chunks.insert(key, (Rc::clone(def), cached.clone()));
        cached
    }

    /// Materialize a value's iteration elements (shared by the tree-walker's
    /// `for` and the bytecode VM's `GetIter`), so both iterate identically.
    pub(crate) fn vm_iter(&mut self, ctx: &Ctx, v: &Value, span: Span) -> ExecResult<Vec<Value>> {
        match v {
            Value::List(items) => Ok(items.borrow().clone()),
            Value::Tuple(items) => Ok(items.to_vec()),
            Value::Dict(map) => Ok(map.borrow().keys().cloned().collect()),
            Value::Str(s) => Ok(s.chars().map(|c| Value::str(c.to_string())).collect()),
            Value::Bytes(bytes) => Ok(bytes
                .iter()
                .map(|byte| Value::Int(i64::from(*byte)))
                .collect()),
            Value::Tensor(t) => Ok(t.flat_values()),
            Value::FiniteSet(set) => Ok(set.values().cloned().collect()),
            _ => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("{} is not iterable", v.type_name()),
            ),
        }
    }

    pub(crate) fn ensure_acyclic_mutation(
        &mut self,
        ctx: &Ctx,
        span: Span,
        destination: &Value,
        candidate: &Value,
    ) -> ExecResult<()> {
        match Value::ensure_acyclic_child(destination, candidate) {
            Ok(()) => Ok(()),
            Err(message) => self.err_at(ctx, span, "CycleError", message),
        }
    }

    pub(crate) fn dict_key_error<T>(
        &mut self,
        ctx: &Ctx,
        span: Span,
        error: DictKeyError,
    ) -> ExecResult<T> {
        self.err_at(ctx, span, error.error_kind(), &error.to_string())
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
                self.ensure_acyclic_mutation(ctx, span, base, &val)?;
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
                self.ensure_acyclic_mutation(ctx, span, base, &val)?;
                match map.borrow_mut().try_insert(key.clone(), val) {
                    Ok(_) => Ok(()),
                    Err(error) => self.dict_key_error(ctx, span, error),
                }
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
            Value::Tensor(t) => t.len() as i64,
            Value::FiniteSet(set) => set.len() as i64,
            Value::Embedding(e) => e.len() as i64,
            _ => 0,
        }
    }

    fn tensor_transform_result(
        &self,
        ctx: &Ctx,
        span: Span,
        result: Result<Value, crate::tensor_transform::TensorTransformError>,
    ) -> ExecResult<Value> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => {
                let (kind, message) = match error {
                    crate::tensor_transform::TensorTransformError::Shape(message) => {
                        ("ShapeError", message)
                    }
                    crate::tensor_transform::TensorTransformError::DType(message) => {
                        ("DTypeError", message)
                    }
                    crate::tensor_transform::TensorTransformError::Index(message) => {
                        ("IndexError", message)
                    }
                    crate::tensor_transform::TensorTransformError::Resource(message) => {
                        ("ResourceLimit", message)
                    }
                    crate::tensor_transform::TensorTransformError::Value(message) => {
                        ("ValueError", message)
                    }
                    crate::tensor_transform::TensorTransformError::Overflow(message) => {
                        ("OverflowError", message)
                    }
                };
                self.err_at(ctx, span, kind, &message)
            }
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
            Value::Tensor(tensor) => {
                let indices = take(tensor.shape.first().copied().unwrap_or(0) as i64)
                    .into_iter()
                    .map(|index| index as i64)
                    .collect::<Vec<_>>();
                self.tensor_transform_result(
                    ctx,
                    span,
                    crate::tensor_transform::gather(tensor, &indices, 0),
                )
            }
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
            Value::Bytes(bytes) => {
                let out: Vec<u8> = take(bytes.len() as i64)
                    .into_iter()
                    .map(|i| bytes[i])
                    .collect();
                Ok(Value::Bytes(Rc::new(out)))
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
            (Value::Tensor(tensor), Value::Int(index)) => self.tensor_transform_result(
                ctx,
                span,
                crate::tensor_transform::index(tensor, &[*index]),
            ),
            (Value::Tensor(tensor), Value::Tuple(indices)) => {
                let mut decoded = Vec::with_capacity(indices.len());
                for index in indices.iter() {
                    let Some(index) = index.as_i64_exact() else {
                        return self.err_at(
                            ctx,
                            span,
                            "TypeError",
                            "tensor tuple indices must be exact i64 integers",
                        );
                    };
                    decoded.push(index);
                }
                self.tensor_transform_result(
                    ctx,
                    span,
                    crate::tensor_transform::index(tensor, &decoded),
                )
            }
            (Value::Tensor(tensor), Value::List(indices)) => {
                let indices = indices.borrow();
                let mut decoded = Vec::with_capacity(indices.len());
                for index in indices.iter() {
                    let Some(index) = index.as_i64_exact() else {
                        return self.err_at(
                            ctx,
                            span,
                            "TypeError",
                            "tensor gather indices must be exact i64 integers",
                        );
                    };
                    decoded.push(index);
                }
                self.tensor_transform_result(
                    ctx,
                    span,
                    crate::tensor_transform::gather(tensor, &decoded, 0),
                )
            }
            (Value::Dict(map), key) => {
                let value = match map.borrow().get_value(key) {
                    Ok(value) => value.cloned(),
                    Err(error) => return self.dict_key_error(ctx, span, error),
                };
                value.ok_or(()).or_else(|_| {
                    self.err_at(
                        ctx,
                        span,
                        "KeyError",
                        &format!("missing key {}", key.repr()),
                    )
                })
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
            (Value::Bytes(bytes), Value::Int(i)) => {
                let n = bytes.len() as i64;
                let real = if *i < 0 { n + i } else { *i };
                usize::try_from(real)
                    .ok()
                    .and_then(|real| bytes.get(real))
                    .map(|byte| Value::Int(i64::from(*byte)))
                    .ok_or(())
                    .or_else(|_| {
                        self.err_at(
                            ctx,
                            span,
                            "IndexError",
                            &format!("bytes index {i} out of range (len {n})"),
                        )
                    })
            }
            (Value::Builtin(base), type_argument)
                if matches!(
                    base.as_ref(),
                    "signal"
                        | "list"
                        | "List"
                        | "tuple"
                        | "Tuple"
                        | "dict"
                        | "Dict"
                        | "Map"
                        | "Option"
                ) =>
            {
                let Some(argument) = signal_type_expression(type_argument) else {
                    return self.err_at(
                        ctx,
                        span,
                        "TypeError",
                        "signal type arguments must be durable named types",
                    );
                };
                Ok(Value::Builtin(Rc::from(format!("{base}[{argument}]"))))
            }
            _ => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("cannot index {}", base.type_name()),
            ),
        }
    }

    /// `parallel xs <op> f [options]` (LANGUAGE §5.17, D153). The reference
    /// executor runs the items one after another, in input order, so every
    /// merge mode (`ordered`/`unordered`/`stable`) and every positive `limit`
    /// (concurrency bound) and `chunk` (batch size) is satisfied by
    /// construction; the bounds are still evaluated and must be positive
    /// integers. `on_error` picks the failure policy: `fail_fast` (default —
    /// the first failure aborts as a typed `ParallelError` wrapping it),
    /// `collect` (`map` only — one `Ok`/`Err` per item, in order), or `skip`
    /// (`map`/`filter` — a failing item is dropped and journaled as
    /// `parallel.skip`).
    #[allow(clippy::too_many_arguments)]
    fn eval_parallel(
        &mut self,
        ctx: &Ctx,
        iterable: &Expr,
        op: &str,
        init: Option<&Expr>,
        lambda: &Expr,
        opts: &[(String, Expr)],
        span: Span,
    ) -> ExecResult<Value> {
        let mut on_error = "fail_fast";
        for (key, expr) in opts {
            match key.as_str() {
                "limit" | "chunk" => match self.eval(ctx, expr)? {
                    Value::Int(n) if n >= 1 => {}
                    other => {
                        return self.err_at(
                            ctx,
                            expr.span,
                            "ValueError",
                            &format!(
                                "`parallel … {key} n` takes a positive integer, got {}",
                                other.display()
                            ),
                        )
                    }
                },
                "on_error" => {
                    if let ExprKind::Name(mode) = &expr.kind {
                        on_error = mode.as_str();
                    }
                }
                _ => {}
            }
        }
        let iterable_value = self.eval(ctx, iterable)?;
        let tensor_shape = match &iterable_value {
            Value::Tensor(tensor) => Some(tensor.shape.clone()),
            _ => None,
        };
        if tensor_shape.is_some() && on_error != "fail_fast" {
            return self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("`on_error {on_error}` changes the result's length or element type, so it cannot map over a tensor; iterate a list"),
            );
        }
        let items = self.iter_value(ctx, &iterable_value, span)?;
        let lam = self.eval(ctx, lambda)?;
        // One item's outcome: `Ok(Some(v))` keeps `v`, `Ok(None)` is a skipped
        // failure, and `Err` aborts the whole expression.
        let step =
            |interp: &mut Interp, args: Vec<Value>, predicate: bool| -> ExecResult<Option<Value>> {
                let outcome = interp
                    .call_value(ctx, &lam, args, Vec::new(), span)
                    .and_then(|value| {
                        if predicate {
                            interp.checked_truth(ctx, span, &value).map(Value::Bool)
                        } else {
                            Ok(value)
                        }
                    });
                match outcome {
                    Ok(value) if on_error == "collect" => Ok(Some(Value::ok(value))),
                    Ok(value) => Ok(Some(value)),
                    Err(Flow::Error(err)) => {
                        if err.suspension_kind().is_some() {
                            return Err(Flow::Error(err));
                        }
                        match on_error {
                            "collect" => Ok(Some(Value::err(err.value))),
                            "skip" => {
                                interp.journal.record(
                                    "parallel.skip",
                                    &[("op", op.to_string()), ("error", err.message())],
                                );
                                Ok(None)
                            }
                            _ => {
                                let mut failure = RtError::with_evidence(
                                    "ParallelError",
                                    format!("parallel {op} aborted: {}", err.message()),
                                    vec![err.value.clone()],
                                );
                                failure.add_field("causes", Value::list(vec![err.value]));
                                Err(Flow::Error(failure))
                            }
                        }
                    }
                    Err(other) => Err(other),
                }
            };
        match op {
            "map" => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    if let Some(value) = step(self, vec![it], false)? {
                        out.push(value);
                    }
                }
                let Some(shape) = tensor_shape else {
                    return Ok(Value::list(out));
                };
                let mapped = Value::list(out);
                let tensor = match crate::tensor::from_value(&mapped) {
                    Ok(Value::Tensor(tensor)) => tensor,
                    Ok(_) => unreachable!("tensor construction returns a tensor"),
                    Err(error) => return self.tensor_build_error(ctx, span, error),
                };
                Ok(Value::Tensor(Rc::new(TensorVal {
                    shape,
                    data: tensor.data.clone(),
                })))
            }
            "filter" => {
                let mut out = Vec::new();
                for it in items {
                    if let Some(Value::Bool(true)) = step(self, vec![it.clone()], true)? {
                        out.push(it);
                    }
                }
                Ok(Value::list(out))
            }
            "find" => {
                for it in items {
                    if let Some(Value::Bool(true)) = step(self, vec![it.clone()], true)? {
                        return Ok(Value::some(it));
                    }
                }
                Ok(Value::None)
            }
            "any" | "all" => {
                let mut all_true = true;
                let mut any_true = false;
                for it in items {
                    let hit = matches!(step(self, vec![it], true)?, Some(Value::Bool(true)));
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
                    if let Some(next) = step(self, vec![acc.clone(), it], false)? {
                        acc = next;
                    }
                }
                Ok(acc)
            }
            // The parser admits only the six operation words.
            other => unreachable!("parser rejects parallel op `{other}`"),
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
        if matches!(kind, ComprehensionKind::Set)
            && items.len() > crate::finite::MAX_FINITE_SET_ELEMENTS
        {
            return self.err_at(
                ctx,
                iter.span,
                "ResourceLimit",
                "set comprehension domain exceeds the 4096-element predicate-evaluation limit",
            );
        }
        let mut list_out = Vec::new();
        let mut dict_out = DictVal::new();
        for it in items {
            let scope = Ctx {
                module: ctx.module.clone(),
                env: ctx.env.child(),
            };
            if !self.bind_pattern(&scope, pattern, &it)? {
                continue;
            }
            if let Some(c) = cond {
                if !self.eval_truth(&scope, c)? {
                    continue;
                }
            }
            match kind {
                ComprehensionKind::Dict => {
                    let k = self.eval(&scope, key)?;
                    let v = match value {
                        Some(v) => self.eval(&scope, v)?,
                        None => Value::None,
                    };
                    if let Err(error) = dict_out.try_insert(k, v) {
                        return self.dict_key_error(ctx, key.span, error);
                    }
                }
                _ => {
                    let v = self.eval(&scope, key)?;
                    list_out.push(v);
                }
            }
        }
        Ok(match kind {
            ComprehensionKind::Dict => Value::Dict(Rc::new(std::cell::RefCell::new(dict_out))),
            ComprehensionKind::List => Value::list(list_out),
            ComprehensionKind::Set => match Value::finite_set(list_out) {
                Ok(value) => value,
                Err(error) => return self.err_at(ctx, iter.span, error.kind, &error.message),
            },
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
        let value = self.eval(ctx, e)?;
        self.iter_value(ctx, &value, span)
    }

    fn iter_value(&self, ctx: &Ctx, value: &Value, span: Span) -> ExecResult<Vec<Value>> {
        match value {
            Value::List(items) => Ok(items.borrow().clone()),
            Value::Tuple(items) => Ok(items.to_vec()),
            Value::Dict(map) => Ok(map.borrow().keys().cloned().collect()),
            Value::Str(text) => Ok(text
                .chars()
                .map(|character| Value::str(character.to_string()))
                .collect()),
            Value::Bytes(bytes) => Ok(bytes
                .iter()
                .map(|byte| Value::Int(i64::from(*byte)))
                .collect()),
            // A tensor iterates over its flattened, dtype-preserving elements.
            Value::Tensor(tensor) => Ok(tensor.flat_values()),
            Value::FiniteSet(set) => Ok(set.values().cloned().collect()),
            _ => self.err_at(
                ctx,
                span,
                "TypeError",
                &format!("{} is not iterable", value.type_name()),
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
                StmtKind::Ensure(e) if crate::totality::is_total_claim(e) => {
                    return self.err_at(
                        &scope,
                        e.span,
                        "ContractViolation",
                        "`ensure total` is a def signature contract (§3.6); it has no meaning in a validate block",
                    );
                }
                StmtKind::Ensure(e) | StmtKind::Require(e) => {
                    if !self.eval_truth(&scope, e)? {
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

    /// `semantics(...)` / `check semantics(...)`: resolve a semantic verdict from
    /// a real judge, an explicit deterministic run, or a loud error — never a
    /// fabricated pass. A `judge=` clause is honored, not discarded.
    pub fn eval_semantics(
        &mut self,
        ctx: &Ctx,
        args: &CallArgs,
        role: &str,
        span: Span,
    ) -> ExecResult<(bool, f64)> {
        let mut claim = String::new();
        let mut vals = Vec::new();
        for (i, a) in args.args.iter().enumerate() {
            let v = self.eval(ctx, a)?;
            if i == 0 {
                claim = v.text();
            } else {
                vals.push(v);
            }
        }
        let mut threshold = 0.75;
        let mut has_judge = false;
        let mut bounded_judge = None;
        for (k, v) in &args.kwargs {
            if k == "threshold" {
                if let Some(t) = self.eval(ctx, v)?.as_f64() {
                    threshold = t;
                }
            } else {
                if k == "judge" {
                    has_judge = true;
                }
                let evaluated = self.eval(ctx, v)?; // preserve original evaluation, once
                if k == "judge" {
                    if let Value::Model(model) = evaluated {
                        bounded_judge = Some(model);
                    }
                }
            }
        }
        let (verdict, score) = if self.complete_verifiers.is_some()
            || self.capability_providers.contains_key("judge.bounded")
        {
            self.bounded_semantic_verdict(
                ctx,
                span,
                &claim,
                &vals,
                threshold,
                bounded_judge.as_ref(),
            )?
        } else {
            self.semantic_verdict(ctx, span, &claim, &vals, threshold, has_judge)?
        };
        self.journal.record_at(
            role,
            &[
                ("claim", claim.chars().take(120).collect()),
                ("score", format!("{score:.3}")),
                ("verdict", verdict.to_string()),
            ],
            &ctx.module,
            span,
        );
        Ok((verdict, score))
    }

    /// Resolve a semantic verdict WITHOUT fabricating one (no-silent-mock
    /// contract). Precedence, fail-closed: an `@provides("judge")` provider, then
    /// an explicit `[engine] deterministic` run, else a loud typed error. A
    /// declared `judge=<model>` verifier needs the real-model backend or a
    /// provider; its verdict is NEVER invented.
    fn semantic_verdict(
        &mut self,
        ctx: &Ctx,
        span: Span,
        claim: &str,
        inputs: &[Value],
        threshold: f64,
        has_judge: bool,
    ) -> ExecResult<(bool, f64)> {
        let mut provider_args = vec![Value::str(claim)];
        provider_args.extend(inputs.iter().cloned());
        let provided = match self.provider_text("judge", provider_args) {
            Ok(text) => text,
            Err(error) => return self.model_err_at(ctx, span, &error),
        };
        if let Some(text) = provided {
            let lowered = text.trim().to_lowercase();
            let score = match lowered.as_str() {
                "true" | "yes" | "pass" | "supported" => Some(1.0),
                "false" | "no" | "fail" | "unsupported" => Some(0.0),
                _ => lowered
                    .split(|c: char| !c.is_ascii_digit() && c != '.')
                    .find_map(|piece| piece.parse::<f64>().ok())
                    .filter(|value| (0.0..=1.0).contains(value)),
            };
            let Some(score) = score else {
                return self.err_at(
                    ctx,
                    span,
                    "JudgeError",
                    "an @provides(\"judge\") provider must return a 0..1 score or a boolean verdict",
                );
            };
            return Ok((score >= threshold, score));
        }
        if self.config.deterministic {
            let (score, verdict) = self.engine.judge(claim, inputs, threshold);
            return Ok((verdict, score));
        }
        let hint = if has_judge {
            " — the declared judge=<model> verifier requires the real-model backend or an @provides(\"judge\") provider"
        } else {
            ""
        };
        self.err_at(
            ctx,
            span,
            "SemanticJudgeUnavailable",
            &format!(
                "no semantic judge configured{hint}; register an @provides(\"judge\") provider or set [engine] deterministic = true for an explicit deterministic run"
            ),
        )
    }

    pub fn run_check(&mut self, ctx: &Ctx, e: &Expr) -> ExecResult<()> {
        // `check` records; it never aborts execution (STATUS design note). The
        // journal is the durable evidence, but assurance cannot re-read it
        // mid-run, so every false verdict is also pushed to `contract_failures`
        // for the reporter to drain.
        match &e.kind {
            ExprKind::Semantics(args) => {
                let (verdict, _) = self.eval_semantics(ctx, args, "check", e.span)?;
                if !verdict {
                    let expr = self.span_text(&ctx.module, e.span);
                    self.journal.record_at(
                        "check.failed",
                        &[("expr", expr.clone())],
                        &ctx.module,
                        e.span,
                    );
                    self.record_contract_failure(format!(
                        "semantic check `{expr}` recorded ok=false"
                    ));
                }
            }
            _ => {
                let ok = self.eval_truth(ctx, e)?;
                let expr = self.span_text(&ctx.module, e.span);
                self.journal.record_at(
                    "check",
                    &[("expr", expr.clone()), ("ok", ok.to_string())],
                    &ctx.module,
                    e.span,
                );
                if !ok {
                    self.record_contract_failure(format!("check `{expr}` recorded ok=false"));
                }
            }
        }
        Ok(())
    }

    /// Retain a non-aborting contract failure for assurance, up to
    /// [`MAX_TRACKED_CONTRACT_FAILURES`]. Past the cap the failure is still
    /// journalled; only the in-memory copy is dropped, and the list stays
    /// non-empty, so "a contract failed" is never lost.
    fn record_contract_failure(&mut self, detail: String) {
        if self.contract_failures.len() < MAX_TRACKED_CONTRACT_FAILURES {
            self.contract_failures.push(detail);
        }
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
        // The bootstrap guard is also active while decorators/top-level code load.
        if self.debug_protocol_active() {
            self.dbg_step(&ctx.module, stmt.span)?;
        }
        match &stmt.kind {
            StmtKind::Expr(e) => {
                self.eval(ctx, e)?;
                Ok(())
            }
            StmtKind::Assign {
                target,
                ty,
                value,
                mut_,
            } => {
                let mut assigned = self.eval(ctx, value)?;
                if let Some(annotation) = ty {
                    assigned = self.coerce_binding_annotation(assigned, annotation)?;
                }
                self.assign_binding(ctx, target, assigned, stmt.span, *mut_)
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
                    let destination = Value::List(items.clone());
                    self.ensure_acyclic_mutation(ctx, stmt.span, &destination, &v)?;
                    items.borrow_mut().push(v);
                }
                Ok(())
            }
            StmtKind::Pass => Ok(()),
            StmtKind::Break => Err(Flow::Break),
            StmtKind::Continue => Err(Flow::Continue),
            StmtKind::If { arms, else_ } => {
                let decision = self.begin_circuit_decision(ctx, stmt.span)?;
                for (arm_index, (cond, body)) in arms.iter().enumerate() {
                    match self.eval_truth(ctx, cond) {
                        Ok(true) => {
                            self.record_circuit_decision_arm(
                                ctx, stmt.span, "if", arm_index, decision,
                            )?;
                            return self.exec_block(ctx, body);
                        }
                        Ok(false) => {}
                        Err(error) => {
                            self.record_circuit_decision(ctx, stmt.span, "if.error", decision)?;
                            return Err(error);
                        }
                    }
                }
                if let Some(body) = else_ {
                    self.record_circuit_decision(ctx, stmt.span, "if.else", decision)?;
                    return self.exec_block(ctx, body);
                }
                self.record_circuit_decision(ctx, stmt.span, "if.none", decision)?;
                Ok(())
            }
            StmtKind::While { cond, body } => {
                // Reserve the decision before the first guard evaluation; the
                // outcome is one terminal disposition plus the real count of
                // admitted iterations, never one record per iteration.
                let decision = self.begin_circuit_decision(ctx, stmt.span)?;
                let mut admitted = 0u64;
                loop {
                    match self.eval_truth(ctx, cond) {
                        Ok(true) => {}
                        Ok(false) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "while", "exit", admitted, decision,
                            )?;
                            return Ok(());
                        }
                        Err(error) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "while", "error", admitted, decision,
                            )?;
                            return Err(error);
                        }
                    }
                    admitted += 1;
                    if admitted > 1_000_000 {
                        self.record_circuit_loop_decision(
                            ctx, stmt.span, "while", "error", admitted, decision,
                        )?;
                        return self.err_at(
                            ctx,
                            stmt.span,
                            "RuntimeError",
                            "while-loop iteration limit exceeded",
                        );
                    }
                    match self.exec_block(ctx, body) {
                        Ok(()) => {}
                        Err(Flow::Break) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "while", "break", admitted, decision,
                            )?;
                            return Ok(());
                        }
                        Err(Flow::Continue) => continue,
                        Err(Flow::Error(error)) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "while", "error", admitted, decision,
                            )?;
                            return Err(Flow::Error(error));
                        }
                        Err(other) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "while", "return", admitted, decision,
                            )?;
                            return Err(other);
                        }
                    }
                }
            }
            StmtKind::LoopUntil {
                cond,
                max_iters,
                body,
            } => {
                let cap = match max_iters {
                    Some(e) => match self.eval(ctx, e)? {
                        Value::Int(n) if n >= 0 => n,
                        _ => {
                            return self.err_at(
                                ctx,
                                e.span,
                                "TypeError",
                                "max_iters must be a non-negative integer",
                            )
                        }
                    },
                    None => 1_000_000,
                };
                let mut i: i64 = 0;
                while i < cap {
                    match self.exec_block(ctx, body) {
                        Ok(()) | Err(Flow::Continue) => {}
                        Err(Flow::Break) => return Ok(()),
                        Err(other) => return Err(other),
                    }
                    i += 1;
                    if self.eval_truth(ctx, cond)? {
                        return Ok(());
                    }
                }
                Err(Flow::Error(RtError::with_fields(
                    "LoopExhausted",
                    "loop-until exhausted its iteration cap",
                    vec![
                        ("limit".to_string(), Value::Int(cap)),
                        ("iterations".to_string(), Value::Int(i)),
                    ],
                )))
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                // Reserve before the iterable (the loop's scrutinee) is
                // evaluated, mirroring if/match decision reservation.
                let decision = self.begin_circuit_decision(ctx, stmt.span)?;
                let items = match self.iter_values(ctx, iter, iter.span) {
                    Ok(items) => items,
                    Err(error) => {
                        self.record_circuit_loop_decision(
                            ctx, stmt.span, "for", "error", 0, decision,
                        )?;
                        return Err(error);
                    }
                };
                let mut admitted = 0u64;
                for it in items {
                    match self.bind_pattern_atomic(ctx, pattern, &it, None) {
                        Ok(true) => {}
                        Ok(false) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "for", "error", admitted, decision,
                            )?;
                            return self.err_at(
                                ctx,
                                pattern.span,
                                "TypeError",
                                "irrefutable for-pattern failed to match",
                            );
                        }
                        Err(error) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "for", "error", admitted, decision,
                            )?;
                            return Err(error);
                        }
                    }
                    admitted += 1;
                    match self.exec_block(ctx, body) {
                        Ok(()) => {}
                        Err(Flow::Break) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "for", "break", admitted, decision,
                            )?;
                            return Ok(());
                        }
                        Err(Flow::Continue) => continue,
                        Err(Flow::Error(error)) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "for", "error", admitted, decision,
                            )?;
                            return Err(Flow::Error(error));
                        }
                        Err(other) => {
                            self.record_circuit_loop_decision(
                                ctx, stmt.span, "for", "return", admitted, decision,
                            )?;
                            return Err(other);
                        }
                    }
                }
                self.record_circuit_loop_decision(
                    ctx, stmt.span, "for", "exit", admitted, decision,
                )?;
                Ok(())
            }
            StmtKind::Match { scrutinee, arms } => {
                let decision = self.begin_circuit_decision(ctx, stmt.span)?;
                let v = match self.eval(ctx, scrutinee) {
                    Ok(value) => value,
                    Err(error) => {
                        self.record_circuit_decision(ctx, stmt.span, "match.error", decision)?;
                        return Err(error);
                    }
                };
                for (arm_index, arm) in arms.iter().enumerate() {
                    let scope = Ctx {
                        module: ctx.module.clone(),
                        env: ctx.env.child(),
                    };
                    let matched = match self.bind_pattern(&scope, &arm.pattern, &v) {
                        Ok(matched) => matched,
                        Err(error) => {
                            self.record_circuit_decision(ctx, stmt.span, "match.error", decision)?;
                            return Err(error);
                        }
                    };
                    if matched {
                        if let Some(guard) = &arm.guard {
                            match self.eval_truth(&scope, guard) {
                                Ok(true) => {}
                                Ok(false) => continue,
                                Err(error) => {
                                    self.record_circuit_decision(
                                        ctx,
                                        stmt.span,
                                        "match.error",
                                        decision,
                                    )?;
                                    return Err(error);
                                }
                            }
                        }
                        self.record_circuit_decision_arm(
                            ctx, stmt.span, "match", arm_index, decision,
                        )?;
                        return self.exec_block(&scope, &arm.body);
                    }
                }
                self.record_circuit_decision(ctx, stmt.span, "match.none", decision)?;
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
                let ok = self.eval_truth(ctx, e);
                self.contract_depth -= 1;
                match ok {
                    Ok(true) => self.record_circuit_require_gate(ctx, e.span, "passed")?,
                    Ok(false) => {
                        self.record_circuit_require_gate(ctx, e.span, "failed")?;
                        return self.err_at(
                            ctx,
                            e.span,
                            "ContractViolation",
                            &format!("require failed: {}", self.span_text(&ctx.module, e.span)),
                        );
                    }
                    Err(error) => {
                        self.record_circuit_require_gate(ctx, e.span, "error")?;
                        return Err(error);
                    }
                }
                Ok(())
            }
            StmtKind::Ensure(e) if crate::totality::is_total_claim(e) => {
                // Statement-position claims never reach here from a verified
                // preamble (call_fn defers those) — this is a body/top-level
                // claim, which the checker rejects; fail loudly at runtime too.
                self.err_at(
                    ctx,
                    e.span,
                    "ContractViolation",
                    "`ensure total` is a def signature contract (§3.6): move it into the leading clause block",
                )
            }
            StmtKind::Ensure(e) | StmtKind::Invariant(e) => {
                // Ensures reaching exec_stmt directly (outside call_fn deferral)
                // are evaluated in place.
                if !self.eval_truth(ctx, e)? {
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
            // `breakpoint [when guard]` pauses an attached DAP session (§5.26);
            // without a debugger it is the documented no-op.
            StmtKind::Breakpoint { when } => {
                self.exec_breakpoint_stmt(ctx, when.as_ref(), stmt.span)
            }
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
                    policies: self.policies.clone(),
                }));
                let bound = if f.decorators.is_empty() {
                    fv
                } else {
                    self.build_decorated(fv, &f.decorators, ctx)?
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

    fn assign_binding(
        &mut self,
        ctx: &Ctx,
        target: &AssignTarget,
        v: Value,
        span: Span,
        mutable: bool,
    ) -> ExecResult<()> {
        match target {
            AssignTarget::Name(n) => {
                match ctx.env.bind(n, v, mutable, span) {
                    Ok(()) => Ok(()),
                    // §3.8 D28: bindings are immutable by default. `mut_` was
                    // parsed and read by nobody, so the documented modifier
                    // meant nothing and a rebind silently shadowed the value.
                    Err(crate::env::BindError::Immutable) => self.err_at(
                        ctx,
                        span,
                        "ImmutableBindingError",
                        &format!(
                            "cannot rebind `{n}`: bindings are immutable by default — declare it as `mut {n} = ...`"
                        ),
                    ),
                }
            }
            AssignTarget::Pattern(pattern) => {
                if self.bind_pattern_atomic(ctx, pattern, &v, Some(mutable))? {
                    Ok(())
                } else {
                    self.err_at(ctx, span, "TypeError", "irrefutable destructure failed")
                }
            }
            AssignTarget::Expr(e) => match &e.kind {
                ExprKind::Index { obj, index } => {
                    let base = self.eval(ctx, obj)?;
                    let idx = self.eval(ctx, index)?;
                    match (&base, &idx) {
                        (Value::List(items), Value::Int(i)) => {
                            self.ensure_acyclic_mutation(ctx, span, &base, &v)?;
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
                            self.ensure_acyclic_mutation(ctx, span, &base, &v)?;
                            match map.borrow_mut().try_insert(key.clone(), v) {
                                Ok(_) => Ok(()),
                                Err(error) => self.dict_key_error(ctx, span, error),
                            }
                        }
                        _ => self.err_at(ctx, span, "TypeError", "unsupported index assignment"),
                    }
                }
                ExprKind::Attr { obj, name } => {
                    let base = self.eval(ctx, obj)?;
                    match &base {
                        Value::Struct(s) => {
                            self.ensure_mutable_struct(ctx, span, s)?;
                            self.ensure_acyclic_mutation(ctx, span, &base, &v)?;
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
                    for value in &repl {
                        self.ensure_acyclic_mutation(ctx, span, &base, value)?;
                    }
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

    /// `binding` carries the immutability rule for a destructuring *assignment*
    /// (`(a, b) = ...`). Loop variables and match arms pass `None`: they rebind
    /// on every iteration by design and are never frozen.
    fn bind_pattern_atomic(
        &mut self,
        ctx: &Ctx,
        pattern: &Pattern,
        value: &Value,
        binding: Option<bool>,
    ) -> ExecResult<bool> {
        let scope = Ctx {
            module: ctx.module.clone(),
            env: ctx.env.child(),
        };
        if !self.bind_pattern(&scope, pattern, value)? {
            return Ok(false);
        }
        for (name, value) in scope.env.locals() {
            match binding {
                Some(mutable) => {
                    if ctx.env.bind(&name, value, mutable, pattern.span).is_err() {
                        return Err(Flow::Error(RtError::new(
                            "ImmutableBindingError",
                            format!(
                                "cannot rebind `{name}` by destructuring: bindings are immutable by default — declare it as `mut`"
                            ),
                        )));
                    }
                }
                // A pattern binding belongs to its construct, not to an
                // assignment, so the `mut` rule does not apply to it: reusing a
                // name as a loop variable in a later loop is ordinary code, not
                // a rebind. `declare` keeps it local, so it cannot reach out and
                // clobber a binding of the same name in an enclosing frame.
                None => ctx.env.declare(&name, value),
            }
        }
        Ok(true)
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
                    other => other.text(),
                };
                let re = match rex::compile(pat) {
                    Ok(re) => re,
                    Err(e) => return self.err_at(ctx, pattern.span, "RegexError", &e),
                };
                match re.find(&text) {
                    Some(caps) => {
                        for cap in caps {
                            let val = match cap.conv {
                                rex::Conv::Int => match Value::parse_integer(&cap.text) {
                                    Ok(value) => value,
                                    Err(error) => {
                                        return self.err_at(
                                            ctx,
                                            pattern.span,
                                            "ValueError",
                                            &format!("invalid integer regex capture: {error}"),
                                        )
                                    }
                                },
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
            PatternKind::Or(patterns) => {
                for pattern in patterns {
                    if self.bind_pattern_atomic(ctx, pattern, v, None)? {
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
                let variant_hit =
                    en.variant == last && (path.len() == 1 || path[path.len() - 2] == en.enum_name);
                if !variant_hit || args.len() > en.payload.len() {
                    return Ok(false);
                }
                let mut bindings = args
                    .iter()
                    .cloned()
                    .zip(en.payload.iter().cloned())
                    .collect::<Vec<_>>();
                if !fields.is_empty() {
                    let Some(variant) = self.enums.get(&en.enum_name).and_then(|info| {
                        info.decl
                            .variants
                            .iter()
                            .find(|item| item.name == en.variant)
                    }) else {
                        return Ok(false);
                    };
                    let mut claimed = variant
                        .params
                        .iter()
                        .take(args.len())
                        .map(|parameter| parameter.name.clone())
                        .collect::<BTreeSet<_>>();
                    for (name, pattern) in fields {
                        let Some((index, _)) = variant
                            .params
                            .iter()
                            .enumerate()
                            .find(|(_, parameter)| parameter.name == *name)
                        else {
                            return Ok(false);
                        };
                        if !claimed.insert(name.clone()) {
                            return Ok(false);
                        }
                        let Some(value) = en.payload.get(index) else {
                            return Ok(false);
                        };
                        bindings.push((pattern.clone(), value.clone()));
                    }
                }
                for (pattern, value) in bindings {
                    if !self.bind_pattern(ctx, &pattern, &value)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Value::None => Ok(last == "None"),
            Value::Struct(structure) => {
                if structure.ty != last || !args.is_empty() {
                    return Ok(false);
                }
                let values = structure.fields.borrow().clone();
                let mut seen = BTreeSet::new();
                for (name, pattern) in fields {
                    if !seen.insert(name) {
                        return Ok(false);
                    }
                    let Some(value) = values.get(name) else {
                        return Ok(false);
                    };
                    if !self.bind_pattern(ctx, pattern, value)? {
                        return Ok(false);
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
        Lit::BigInt(i) => Value::parse_integer(i).expect("lexer-validated exact integer literal"),
        Lit::Float(f) => Value::Float(*f),
        // The lexer admits only registered literal units whose SI value is
        // finite, so construction cannot fail.
        Lit::Quantity { value, unit } => {
            crate::domains::quantity(*value, unit).expect("lexer-validated quantity literal")
        }
        Lit::Str(s) => Value::str(s.clone()),
        Lit::Bool(b) => Value::Bool(*b),
        Lit::NoneLit => Value::None,
    }
}

#[derive(Debug)]
enum ExactIntegerError {
    DivisionByZero,
    InvalidShift,
    Resource(IntegerLimitError),
}

fn exact_integer_result(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    value: BigInt,
) -> ExecResult<Value> {
    match Value::integer(value) {
        Ok(value) => Ok(value),
        Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
    }
}

#[derive(Debug)]
enum RationalOpError {
    DivisionByZero,
    NonIntegerExponent,
    NonFiniteOperand,
    Domain,
    Overflow,
    Resource(RationalError),
}

fn exact_rational_result(
    interp: &Interp,
    ctx: &Ctx,
    span: Span,
    value: BigRational,
) -> ExecResult<Value> {
    match Value::rational_value(value) {
        Ok(value) => Ok(value),
        Err(error) => interp.err_at(ctx, span, "ResourceLimit", &error.to_string()),
    }
}

fn exact_rational_operand(value: &Value) -> Option<BigRational> {
    match value {
        Value::Int(value) => Some(BigRational::from_integer(BigInt::from(*value))),
        Value::BigInt(value) => Some(BigRational::from_integer((**value).clone())),
        Value::Rational(value) => Some((**value).clone()),
        _ => None,
    }
}

fn exact_rational_binary(
    op: BinOp,
    left: &Value,
    right: &Value,
) -> Option<Result<Value, RationalOpError>> {
    use BinOp::*;

    let left = exact_rational_operand(left)?;
    let right = exact_rational_operand(right)?;
    let finish = |value| Value::rational_value(value).map_err(RationalOpError::Resource);
    Some(match op {
        Add => finish(left + right),
        Sub => finish(left - right),
        Mul => finish(left * right),
        Div if right.is_zero() => Err(RationalOpError::DivisionByZero),
        Div => finish(left / right),
        FloorDiv | Mod if right.is_zero() => Err(RationalOpError::DivisionByZero),
        FloorDiv | Mod => {
            let quotient_value = &left / &right;
            let quotient = floor_rational(&quotient_value);
            if matches!(op, FloorDiv) {
                Value::integer(quotient).map_err(|error| {
                    RationalOpError::Resource(RationalError::Resource {
                        component: "quotient",
                        bits: error.bits,
                        limit: error.limit,
                    })
                })
            } else {
                finish(left - BigRational::from_integer(quotient) * right)
            }
        }
        Pow => {
            if !right.denom().is_one() {
                Err(RationalOpError::NonIntegerExponent)
            } else {
                checked_rational_pow(&left, right.numer()).and_then(|value| finish(value))
            }
        }
        _ => return None,
    })
}

fn approximate_rational_binary(
    op: BinOp,
    left: &Value,
    right: &Value,
) -> Option<Result<Value, RationalOpError>> {
    use BinOp::*;

    if !matches!(op, Add | Sub | Mul | Div | FloorDiv | Mod | Pow) {
        return None;
    }
    if !left.is_numeric_scalar() || !right.is_numeric_scalar() {
        return None;
    }
    let Some(left) = left.as_f64() else {
        return Some(Err(RationalOpError::Overflow));
    };
    let Some(right) = right.as_f64() else {
        return Some(Err(RationalOpError::Overflow));
    };
    if !left.is_finite() || !right.is_finite() {
        return Some(Err(RationalOpError::NonFiniteOperand));
    }
    if matches!(op, Div | FloorDiv | Mod) && right == 0.0 {
        return Some(Err(RationalOpError::DivisionByZero));
    }
    if matches!(op, Pow) && left == 0.0 && right < 0.0 {
        return Some(Err(RationalOpError::DivisionByZero));
    }
    let value = match op {
        Add => left + right,
        Sub => left - right,
        Mul => left * right,
        Div => left / right,
        FloorDiv => sema_math::python_float_divmod(left, right).0,
        Mod => sema_math::python_float_divmod(left, right).1,
        Pow => left.powf(right),
        _ => unreachable!("rational approximate operator was validated"),
    };
    Some(if value.is_nan() {
        Err(RationalOpError::Domain)
    } else if !value.is_finite() {
        Err(RationalOpError::Overflow)
    } else {
        Ok(Value::Float(value))
    })
}

fn floor_rational(value: &BigRational) -> BigInt {
    let quotient = value.numer() / value.denom();
    let remainder = value.numer() % value.denom();
    if value.is_negative() && !remainder.is_zero() {
        quotient - 1
    } else {
        quotient
    }
}

fn checked_rational_pow(
    base: &BigRational,
    exponent: &BigInt,
) -> Result<BigRational, RationalOpError> {
    if exponent.is_zero() {
        return Ok(BigRational::one());
    }
    if base.is_zero() && exponent.is_negative() {
        return Err(RationalOpError::DivisionByZero);
    }
    if base.is_zero() {
        return Ok(BigRational::zero());
    }
    if base.is_one() {
        return Ok(BigRational::one());
    }
    if base == &BigRational::from_integer(BigInt::from(-1)) {
        return Ok(if (exponent & BigInt::one()).is_zero() {
            BigRational::one()
        } else {
            -BigRational::one()
        });
    }
    let negative = exponent.is_negative();
    let magnitude = exponent.abs();
    let exponent = magnitude.to_u32().ok_or_else(rational_pow_resource_error)?;
    let component_pow = |component: &BigInt| -> Result<BigInt, RationalOpError> {
        if component.is_zero() || component.abs().is_one() {
            return Ok(component.pow(exponent));
        }
        let minimum_bits = component
            .bits()
            .saturating_sub(1)
            .saturating_mul(u64::from(exponent))
            .saturating_add(1);
        if minimum_bits > MAX_EXACT_INTEGER_BITS {
            return Err(RationalOpError::Resource(RationalError::Resource {
                component: "power component",
                bits: minimum_bits,
                limit: MAX_EXACT_INTEGER_BITS,
            }));
        }
        Ok(component.pow(exponent))
    };
    let numerator = component_pow(base.numer())?;
    let denominator = component_pow(base.denom())?;
    Ok(if negative {
        BigRational::new(denominator, numerator)
    } else {
        BigRational::new(numerator, denominator)
    })
}

fn rational_pow_resource_error() -> RationalOpError {
    RationalOpError::Resource(RationalError::Resource {
        component: "power exponent",
        bits: MAX_EXACT_INTEGER_BITS + 1,
        limit: MAX_EXACT_INTEGER_BITS,
    })
}

fn exact_integer_binary(
    op: BinOp,
    left: &Value,
    right: &Value,
) -> Option<Result<Value, ExactIntegerError>> {
    use BinOp::*;

    if let (Value::Int(left), Value::Int(right)) = (left, right) {
        let fast = match op {
            Add => left.checked_add(*right),
            Sub => left.checked_sub(*right),
            Mul => left.checked_mul(*right),
            Mod if *right != 0 => {
                return Some(Ok(Value::Int(
                    sema_math::python_i64_divmod(*left, *right)
                        .expect("non-zero divisor")
                        .1,
                )))
            }
            FloorDiv if *right != 0 => {
                if let Some((Some(quotient), _)) = sema_math::python_i64_divmod(*left, *right) {
                    return Some(Ok(Value::Int(quotient)));
                }
                None
            }
            Pow if *right >= 0 => u32::try_from(*right)
                .ok()
                .and_then(|exponent| left.checked_pow(exponent)),
            BitOr => return Some(Ok(Value::Int(*left | *right))),
            BitXor => return Some(Ok(Value::Int(*left ^ *right))),
            BitAnd => return Some(Ok(Value::Int(*left & *right))),
            Shr if (0..64).contains(right) => return Some(Ok(Value::Int(*left >> *right))),
            _ => None,
        };
        if let Some(value) = fast {
            return Some(Ok(Value::Int(value)));
        }
    }

    let left = left.as_bigint()?;
    let right = right.as_bigint()?;
    let finish = |value| Value::integer(value).map_err(ExactIntegerError::Resource);
    Some(match op {
        Add => finish(left + right),
        Sub => finish(left - right),
        Mul => finish(left * right),
        Mod | FloorDiv if right.is_zero() => Err(ExactIntegerError::DivisionByZero),
        Mod | FloorDiv => {
            let mut quotient = &left / &right;
            let mut remainder = &left % &right;
            if !remainder.is_zero() && remainder.sign() != right.sign() {
                quotient -= 1;
                remainder += &right;
            }
            finish(if matches!(op, Mod) {
                remainder
            } else {
                quotient
            })
        }
        Pow if right.is_negative() => return None,
        Pow => {
            if right.is_zero() || left.is_one() {
                return Some(Ok(Value::Int(1)));
            }
            if left.is_zero() {
                return Some(Ok(Value::Int(0)));
            }
            if left == -BigInt::one() {
                let odd = !(&right & BigInt::one()).is_zero();
                return Some(Ok(Value::Int(if odd { -1 } else { 1 })));
            }
            let exponent = match right.to_u32() {
                Some(exponent) => exponent,
                None => {
                    return Some(Err(ExactIntegerError::Resource(IntegerLimitError {
                        bits: MAX_EXACT_INTEGER_BITS + 1,
                        limit: MAX_EXACT_INTEGER_BITS,
                    })))
                }
            };
            let minimum_bits = left
                .bits()
                .saturating_sub(1)
                .saturating_mul(u64::from(exponent))
                .saturating_add(1);
            if minimum_bits > MAX_EXACT_INTEGER_BITS {
                Err(ExactIntegerError::Resource(IntegerLimitError {
                    bits: minimum_bits,
                    limit: MAX_EXACT_INTEGER_BITS,
                }))
            } else {
                finish(left.pow(exponent))
            }
        }
        BitOr => finish(left | right),
        BitXor => finish(left ^ right),
        BitAnd => finish(left & right),
        Shl | Shr if right.is_negative() => Err(ExactIntegerError::InvalidShift),
        Shl if left.is_zero() => finish(BigInt::zero()),
        Shl => {
            let shift = match right.to_u64() {
                Some(shift) => shift,
                None => return Some(Err(ExactIntegerError::InvalidShift)),
            };
            let bits = left.bits().saturating_add(shift);
            if bits > MAX_EXACT_INTEGER_BITS {
                Err(ExactIntegerError::Resource(IntegerLimitError {
                    bits,
                    limit: MAX_EXACT_INTEGER_BITS,
                }))
            } else {
                finish(left << shift as usize)
            }
        }
        Shr => match right.to_u64() {
            Some(shift) if shift <= left.bits() => finish(left >> shift as usize),
            _ if left.sign() == Sign::Minus => finish(BigInt::from(-1)),
            _ => finish(BigInt::zero()),
        },
        _ => return None,
    })
}

pub fn op_symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::FloorDiv => "//",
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
            "i64" | "i32" | "i16" | "i8" | "u64" | "u32" | "u16" | "u8" | "int" | "Int" | "ZZ" => {
                "int"
            }
            "QQ" | "Rational" | "rational" => "rational",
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
pub fn format_value(v: &Value, spec: Option<&str>) -> Result<String, String> {
    let spec = match spec {
        Some(s) if !s.is_empty() => s,
        _ => return bounded_format_text(v, None),
    };
    if spec.len() > MAX_FORMATTED_VALUE_BYTES {
        return Err(format!(
            "format spec exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit"
        ));
    }
    let chars: Vec<char> = spec.chars().collect();
    let mut cursor = 0_usize;
    // [fill]align
    let mut fill = ' ';
    let mut align: Option<char> = None;
    if matches!(chars.get(cursor + 1), Some('=')) || matches!(chars.get(cursor), Some('=')) {
        return Err("'=' format alignment is not implemented".into());
    }
    if matches!(chars.get(cursor + 1), Some('<' | '>' | '^')) {
        fill = chars[cursor];
        align = Some(chars[cursor + 1]);
        cursor += 2;
    } else if matches!(chars.get(cursor), Some('<' | '>' | '^')) {
        align = chars.get(cursor).copied();
        cursor += 1;
    }
    // Unsupported mini-language flags fail loudly instead of looking accepted
    // while changing no semantics.
    if matches!(chars.get(cursor), Some('+' | '-' | ' ')) {
        return Err("format sign flags are not implemented".into());
    }
    if chars.get(cursor) == Some(&'#') {
        return Err("alternate ('#') formatting is not implemented".into());
    }
    // '0' → zero-pad (numeric).
    if chars.get(cursor) == Some(&'0') {
        cursor += 1;
        fill = '0';
        if align.is_none() {
            align = Some('>');
        }
    }
    let width = parse_format_size(&chars, &mut cursor, "width")?;
    if chars.get(cursor) == Some(&',') {
        return Err("format digit grouping is not implemented".into());
    }
    let mut precision: Option<usize> = None;
    if chars.get(cursor) == Some(&'.') {
        cursor += 1;
        let precision_start = cursor;
        precision = Some(parse_format_size(&chars, &mut cursor, "precision")?);
        if cursor == precision_start {
            return Err("format precision requires at least one digit".into());
        }
    }
    let ty = chars.get(cursor).copied();
    if ty.is_some() {
        cursor += 1;
    }
    if cursor != chars.len() {
        return Err("format spec has unsupported trailing characters".into());
    }
    if !matches!(
        ty,
        None | Some('f' | 'F' | 'e' | 'd' | 'x' | 'X' | 'o' | 'b' | '%' | 's')
    ) {
        return Err(format!(
            "unsupported format type '{}'",
            ty.expect("format type was checked as present")
        ));
    }
    if precision.is_some() && matches!(ty, Some('d' | 'x' | 'X' | 'o' | 'b')) {
        return Err("precision is not supported for integer formatting".into());
    }
    let kind = ty
        .map(|value| format!("'{value}'"))
        .unwrap_or_else(|| "string".to_string());

    let numeric_float = || {
        v.as_f64().ok_or_else(|| {
            if v.is_numeric_scalar() {
                format!(
                    "{kind} formatting cannot represent {} as finite f64",
                    v.type_name()
                )
            } else {
                format!(
                    "{kind} formatting requires a numeric value, got {}",
                    v.type_name()
                )
            }
        })
    };
    let exact_integer = || match v {
        Value::Int(value) => Ok(BigInt::from(*value)),
        Value::BigInt(value) => Ok((**value).clone()),
        Value::Rational(value) if value.denom().is_one() => Ok(value.numer().clone()),
        _ => Err(format!(
            "{kind} formatting requires an exact integer, got {}",
            v.type_name()
        )),
    };
    let (body, numeric) = match ty {
        Some('f') | Some('F') => (
            format!("{:.*}", precision.unwrap_or(6), numeric_float()?),
            true,
        ),
        Some('e') => (
            format!("{:.*e}", precision.unwrap_or(6), numeric_float()?),
            true,
        ),
        Some('%') => (
            format!("{:.*}%", precision.unwrap_or(0), numeric_float()? * 100.0),
            true,
        ),
        Some('d') => (exact_integer()?.to_string(), true),
        Some('x') => (format!("{:x}", exact_integer()?), true),
        Some('X') => (format!("{:X}", exact_integer()?), true),
        Some('o') => (format!("{:o}", exact_integer()?), true),
        Some('b') => (format!("{:b}", exact_integer()?), true),
        None | Some('s') => {
            // Default/`s`: exact string text, honouring a precision (truncate).
            let s = bounded_format_text(v, precision)?;
            (
                s,
                matches!(
                    v,
                    Value::Int(_) | Value::BigInt(_) | Value::Rational(_) | Value::Float(_)
                ),
            )
        }
        _ => unreachable!("format type was validated above"),
    };

    if body.len() > MAX_FORMATTED_VALUE_BYTES {
        return Err(format!(
            "formatted value exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit"
        ));
    }
    if body.chars().count() >= width {
        return Ok(body);
    }
    let pad = width - body.chars().count();
    let padding_bytes = pad.checked_mul(fill.len_utf8()).ok_or_else(|| {
        format!("formatted value exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit")
    })?;
    let output_bytes = body.len().checked_add(padding_bytes).ok_or_else(|| {
        format!("formatted value exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit")
    })?;
    if output_bytes > MAX_FORMATTED_VALUE_BYTES {
        return Err(format!(
            "formatted value exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit"
        ));
    }
    // Default alignment: numbers right, everything else left.
    let a = align.unwrap_or(if numeric { '>' } else { '<' });
    let f: String = std::iter::repeat(fill).take(pad).collect();
    Ok(match a {
        '<' => format!("{body}{f}"),
        '^' => {
            let l: String = std::iter::repeat(fill).take(pad / 2).collect();
            let r: String = std::iter::repeat(fill).take(pad - pad / 2).collect();
            format!("{l}{body}{r}")
        }
        '>' if fill == '0' && numeric && matches!(body.as_bytes().first(), Some(b'-' | b'+')) => {
            format!("{}{f}{}", &body[..1], &body[1..])
        }
        _ => format!("{f}{body}"),
    })
}

/// Semantic strings may exceed the 64 KiB diagnostic renderer, but formatting
/// still needs a hard allocation ceiling shared with the foreign JSON codecs.
const MAX_FORMATTED_VALUE_BYTES: usize = 1024 * 1024;

fn parse_format_size(chars: &[char], cursor: &mut usize, component: &str) -> Result<usize, String> {
    let mut value = 0_usize;
    while let Some(digit) = chars.get(*cursor).and_then(|value| value.to_digit(10)) {
        value = value
            .checked_mul(10)
            .and_then(|value| value.checked_add(digit as usize))
            .ok_or_else(|| format!("format {component} is too large"))?;
        if value > MAX_FORMATTED_VALUE_BYTES {
            return Err(format!(
                "format {component} exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte output limit"
            ));
        }
        *cursor += 1;
    }
    Ok(value)
}

fn bounded_format_text(value: &Value, precision: Option<usize>) -> Result<String, String> {
    let text = match (value, precision) {
        (Value::Str(value), None) if value.len() > MAX_FORMATTED_VALUE_BYTES => {
            return Err(format!(
                "formatted value exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit"
            ));
        }
        (Value::Str(value), None) => (**value).clone(),
        (Value::Str(value), Some(limit)) => value.chars().take(limit).collect(),
        (_, None) => value.text(),
        (_, Some(limit)) => value.text().chars().take(limit).collect(),
    };
    if text.len() > MAX_FORMATTED_VALUE_BYTES {
        return Err(format!(
            "formatted value exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit"
        ));
    }
    Ok(text)
}

fn push_format_output(output: &mut String, value: &str) -> Result<(), String> {
    let bytes = output.len().checked_add(value.len()).ok_or_else(|| {
        format!("formatted value exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit")
    })?;
    if bytes > MAX_FORMATTED_VALUE_BYTES {
        return Err(format!(
            "formatted value exceeds the {MAX_FORMATTED_VALUE_BYTES}-byte limit"
        ));
    }
    output.push_str(value);
    Ok(())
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
