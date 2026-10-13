//! Runtime values for the tier-0 interpreter (STATUS.md "Interpreter design
//! notes"). Everything is Rc-shared; lists/dicts/struct fields are interior-
//! mutable to match the surface language's `mut`/`.append` semantics.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{Signed, ToPrimitive, Zero};
use sema_core::ast::{AgentDecl, CircuitDecl, Expr, FnDef, SuiteKind};
use sema_math::Complex64;

use crate::dict::DictVal;
use crate::env::Env;

#[derive(Clone)]
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    /// Arbitrary-precision half of Sema's public `int` domain. Values that fit
    /// i64 are always canonicalized back to `Int`, preserving the hot path.
    BigInt(Rc<BigInt>),
    /// Canonical exact rational (`QQ`) with coprime numerator and positive
    /// denominator. Unlike `int`, this variant is preserved when the
    /// denominator is one so the public numeric domain remains observable.
    Rational(Rc<BigRational>),
    /// Public scientific scalar domains whose checked kernels live in
    /// `sema-math`. The tagged payload keeps `Value` pointer-sized as domains
    /// grow beyond complex numbers.
    Domain(Rc<crate::domains::DomainVal>),
    Float(f64),
    Str(Rc<String>),
    List(Rc<RefCell<Vec<Value>>>),
    Dict(Rc<RefCell<DictVal>>),
    Tuple(Rc<Vec<Value>>),
    /// Immutable, canonical, bounded mathematical set. Unlike `list`, this
    /// has extensional equality and never arises from implicit coercion.
    FiniteSet(Rc<crate::finite::FiniteSetVal>),
    /// Explicit strong-Kleene truth; `Unknown` has no implicit boolean value.
    Truth(crate::finite::TruthValue),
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
    /// Native n-dimensional dense tensor (§5.32): row-major typed data with a
    /// `shape`. Scalars are shape `[]`, vectors `[n]`, matrices `[r, c]`.
    Tensor(Rc<TensorVal>),
    /// Immutable canonical CSR matrix. Sparse storage survives equation/runtime
    /// crossings and can re-enter any sparse kernel without densification.
    SparseMatrix(Rc<sema_math::CsrMatrix>),
    /// Owned deferred task: join or successful owner exit executes it under
    /// captured authority; cancellation prevents pending work from starting.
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
    /// A callable `equation` (LANGUAGE §5.28), evaluated by the math engine.
    Equation(Rc<sema_core::math_ast::EquationDef>),
    /// A user-decorated callable (§5.53): calling it dispatches to
    /// `decorator(inner, [args], *dec_args)`; the decorator uses `call(inner,
    /// args)` to proceed. Chains for stacked decorators.
    Decorated(Rc<DecoratedVal>),
    /// Invocation-scoped decorator forwarding; never an ambient effect grant.
    Proceed(Rc<ProceedVal>),
    /// Immutable byte string (`bytes`, §3.1): physics snapshot frames and
    /// binary HTTP bodies travel as these without a base64 round trip.
    Bytes(Rc<Vec<u8>>),
    /// Opaque native physics engine handle (`import physics`, docs/PHYSICS.md).
    /// The engine itself is `Send` and may step on a background thread; this
    /// handle stays on the interpreter thread.
    Physics(Rc<crate::physics::PhysicsHandle>),
}

/// Exact-integer work is bounded so hostile source or exponentiation cannot
/// consume unbounded memory. This is a resource ceiling, not a numeric width.
pub const MAX_EXACT_INTEGER_BITS: u64 = 16_384;
/// Decimal digits needed to serialize any value admitted by the bit ceiling.
/// 30_103 / 100_000 is a safe rational upper bound for log10(2).
pub const MAX_EXACT_INTEGER_DECIMAL_DIGITS: usize =
    (MAX_EXACT_INTEGER_BITS as usize * 30_103).div_ceil(100_000);
pub const MAX_LIST_ELEMENTS: usize = 1_000_000;
pub const MAX_TENSOR_INDEX_COPY_ELEMENTS: usize = 100_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntegerLimitError {
    pub bits: u64,
    pub limit: u64,
}

impl fmt::Display for IntegerLimitError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "exact integer requires {} bits, exceeding the {}-bit resource limit",
            self.bits, self.limit
        )
    }
}

impl std::error::Error for IntegerLimitError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RationalError {
    DivisionByZero,
    Resource {
        component: &'static str,
        bits: u64,
        limit: u64,
    },
}

impl fmt::Display for RationalError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DivisionByZero => write!(formatter, "rational denominator cannot be zero"),
            Self::Resource {
                component,
                bits,
                limit,
            } => write!(
                formatter,
                "exact rational {component} requires {bits} bits, exceeding the {limit}-bit resource limit"
            ),
        }
    }
}

impl std::error::Error for RationalError {}

/// A function wrapped by a user-defined decorator (§5.53).
pub struct DecoratedVal {
    /// The next callable in the chain (a `Fn` or another `Decorated`).
    pub inner: Value,
    /// The decorator function `def d(fn, args, ...) -> any`.
    pub decorator: Value,
    /// Evaluated arguments from `@d(x, y)`, appended after `(inner, args)`.
    pub dec_args: Vec<Value>,
}

/// A decorator invocation's forwarding right. The row buffers are swapped
/// with exactly its owner's frame while proceeding, then restored on every
/// result path. Copies share revocation state, never extend the lifetime.
pub struct ProceedVal {
    pub inner: Value,
    pub owner: Rc<FnVal>,
    pub context: Rc<()>,
    pub frame: std::cell::Cell<ProceedFrame>,
    pub rows: RefCell<(Vec<String>, Vec<(String, Vec<String>)>)>,
}

#[derive(Clone, Copy)]
pub enum ProceedFrame {
    Pending,
    Active(usize),
    Suspended,
    Expired,
}

pub struct StructVal {
    pub ty: String,
    pub fields: RefCell<BTreeMap<String, Value>>,
}

#[derive(Clone)]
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
    pub policies: Vec<Rc<PolicyVal>>,
}

pub struct AgentVal {
    pub decl: Rc<AgentDecl>,
    pub module: String,
    /// Explicit delegated pool for a validated dynamic specification.
    pub dynamic_tools: Vec<Value>,
    /// Policy meet captured when `Agent.build` admitted the specification.
    pub policies: Vec<Rc<PolicyVal>>,
    pub completion: String,
    /// Admitted under an `Agent.build`/staged envelope: its `by` names the
    /// envelope's model (`model_admission=envelope`). A statically declared
    /// agent is never envelope-admitted — its `by` resolves like any other.
    pub envelope_admitted: bool,
    /// Precomputed comment-insensitive source/spec fingerprint.
    pub semantic_identity: String,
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
    pub semantic_identity: String,
    pub sandbox: String,
    pub tools: Vec<Value>,
    pub policies: Vec<Rc<PolicyVal>>,
    pub captured: Env,
}

#[derive(Clone)]
pub enum TaskState {
    /// Deferred work executes at join or successful owner exit under captured
    /// authority met with the current authority.
    Pending {
        expr: Expr,
        module: String,
        env: Env,
        row: Option<(Vec<String>, Vec<(String, Vec<String>)>)>,
        budgets: Vec<Rc<crate::budget::BudgetFrame>>,
        policies: Vec<Rc<PolicyVal>>,
        tainted: bool,
    },
    Running,
    Complete(Value),
    Failed(Value),
    Cancelled,
}

pub struct TaskVal {
    pub id: u64,
    pub identity: String,
    pub spawn_depth: u64,
    pub observed: std::cell::Cell<bool>,
    pub output_tainted: std::cell::Cell<bool>,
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
    /// The rest of the declared identity — `rev=`, `quant=`, `calibration=`,
    /// ... — journaled with every generation routed through the binding.
    pub identity: Vec<(String, String)>,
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
    /// The `justification "…"` clause, quoted in every denial this policy
    /// issues (§5.8). `None` for policies without one (and the Cortex root).
    pub justification: Option<String>,
}

impl PolicyVal {
    /// A denial message naming this policy: `policy <name> <detail>`, with the
    /// policy's justification appended when it has one.
    pub fn denial(&self, detail: &str) -> String {
        match &self.justification {
            Some(reason) => format!("policy {} {detail} — justification: {reason}", self.name),
            None => format!("policy {} {detail}", self.name),
        }
    }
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
    /// (§5.14/§5.48): each role block, the line count, its token count (the
    /// caller's [`crate::interp::Interp::count_tokens`], the one budget unit),
    /// and any composition warnings — so a wrong prompt is visible before the
    /// model call.
    pub fn debug_view(&self, tokens: i64) -> String {
        let mut s = String::from("# Composed prompt\n\n");
        s.push_str(&format!(
            "roles: {} · lines: {} · ~{tokens} tokens\n\n",
            self.roles().join(", "),
            self.lines.len(),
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
    pub kw: SuiteKind,
    pub name: String,
    pub module: String,
}

pub struct BridgeVal {
    pub name: String,
    pub module: String,
}

#[derive(Clone)]
pub struct ErrorVal {
    pub kind: String,
    pub message: String,
    pub evidence: Vec<Value>,
    /// Typed payload fields readable as attributes (`e.dimension` on a
    /// `BudgetExceeded`).
    pub fields: Vec<(String, Value)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TensorDType {
    F64,
    Bool,
    Complex,
}

impl TensorDType {
    pub fn name(self) -> &'static str {
        match self {
            Self::F64 => "f64",
            Self::Bool => "bool",
            Self::Complex => "complex",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TensorData {
    F64(Vec<f64>),
    Bool(Vec<u8>),
    Complex(Vec<Complex64>),
}

impl TensorData {
    pub fn len(&self) -> usize {
        match self {
            Self::F64(values) => values.len(),
            Self::Bool(values) => values.len(),
            Self::Complex(values) => values.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A dense typed tensor (row-major). The CPU representation; an accelerated
/// backend swaps in behind the same ops (§5.32, RUNTIME §2.2 discipline).
pub struct TensorVal {
    pub shape: Vec<usize>,
    pub data: TensorData,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TensorIndexError {
    OutOfBounds,
    ShapeOverflow,
    ShapeDataMismatch { expected: usize, got: usize },
    CopyLimit { elements: usize, limit: usize },
}

impl TensorVal {
    pub fn numel(&self) -> usize {
        self.shape
            .iter()
            .product::<usize>()
            .max(if self.shape.is_empty() { 1 } else { 0 })
    }
    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn dtype(&self) -> TensorDType {
        match &self.data {
            TensorData::F64(_) => TensorDType::F64,
            TensorData::Bool(_) => TensorDType::Bool,
            TensorData::Complex(_) => TensorDType::Complex,
        }
    }
    pub fn f64s(&self) -> Option<&[f64]> {
        match &self.data {
            TensorData::F64(values) => Some(values),
            TensorData::Bool(_) | TensorData::Complex(_) => None,
        }
    }
    pub fn bools(&self) -> Option<&[u8]> {
        match &self.data {
            TensorData::Bool(values) => Some(values),
            TensorData::F64(_) | TensorData::Complex(_) => None,
        }
    }
    pub fn complexes(&self) -> Option<&[Complex64]> {
        match &self.data {
            TensorData::Complex(values) => Some(values),
            TensorData::F64(_) | TensorData::Bool(_) => None,
        }
    }
    pub fn flat_values(&self) -> Vec<Value> {
        match &self.data {
            TensorData::F64(values) => values.iter().copied().map(Value::Float).collect(),
            TensorData::Bool(values) => values
                .iter()
                .map(|value| Value::Bool(*value != 0))
                .collect(),
            TensorData::Complex(values) => values
                .iter()
                .map(|value| Value::Domain(Rc::new(crate::domains::DomainVal::Complex(*value))))
                .collect(),
        }
    }
    pub fn index_axis0(&self, index: usize) -> Result<Value, TensorIndexError> {
        let first = *self.shape.first().ok_or(TensorIndexError::OutOfBounds)?;
        if index >= first {
            return Err(TensorIndexError::OutOfBounds);
        }
        let tail_shape = self.shape[1..].to_vec();
        let stride = if tail_shape.is_empty() {
            1
        } else {
            tail_shape
                .iter()
                .try_fold(1_usize, |size, dimension| size.checked_mul(*dimension))
                .ok_or(TensorIndexError::ShapeOverflow)?
        };
        let expected = first
            .checked_mul(stride)
            .ok_or(TensorIndexError::ShapeOverflow)?;
        if expected != self.data.len() {
            return Err(TensorIndexError::ShapeDataMismatch {
                expected,
                got: self.data.len(),
            });
        }
        if stride > MAX_TENSOR_INDEX_COPY_ELEMENTS {
            return Err(TensorIndexError::CopyLimit {
                elements: stride,
                limit: MAX_TENSOR_INDEX_COPY_ELEMENTS,
            });
        }
        let start = index
            .checked_mul(stride)
            .ok_or(TensorIndexError::ShapeOverflow)?;
        if tail_shape.is_empty() {
            return match &self.data {
                TensorData::F64(values) => values.get(start).copied().map(Value::Float).ok_or(
                    TensorIndexError::ShapeDataMismatch {
                        expected,
                        got: values.len(),
                    },
                ),
                TensorData::Bool(values) => values
                    .get(start)
                    .map(|value| Value::Bool(*value != 0))
                    .ok_or(TensorIndexError::ShapeDataMismatch {
                        expected,
                        got: values.len(),
                    }),
                TensorData::Complex(values) => values
                    .get(start)
                    .map(|value| Value::Domain(Rc::new(crate::domains::DomainVal::Complex(*value))))
                    .ok_or(TensorIndexError::ShapeDataMismatch {
                        expected,
                        got: values.len(),
                    }),
            };
        }
        let end = start
            .checked_add(stride)
            .ok_or(TensorIndexError::ShapeOverflow)?;
        let data = match &self.data {
            TensorData::F64(values) => TensorData::F64(
                values
                    .get(start..end)
                    .ok_or(TensorIndexError::ShapeDataMismatch {
                        expected,
                        got: values.len(),
                    })?
                    .to_vec(),
            ),
            TensorData::Bool(values) => TensorData::Bool(
                values
                    .get(start..end)
                    .ok_or(TensorIndexError::ShapeDataMismatch {
                        expected,
                        got: values.len(),
                    })?
                    .to_vec(),
            ),
            TensorData::Complex(values) => TensorData::Complex(
                values
                    .get(start..end)
                    .ok_or(TensorIndexError::ShapeDataMismatch {
                        expected,
                        got: values.len(),
                    })?
                    .to_vec(),
            ),
        };
        Ok(Value::Tensor(Rc::new(Self {
            shape: tail_shape,
            data,
        })))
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

#[derive(Clone, Copy, Debug)]
pub struct ValueRenderLimits {
    pub bytes: usize,
    pub depth: usize,
    pub nodes: usize,
}

pub const DEFAULT_VALUE_RENDER_LIMITS: ValueRenderLimits = ValueRenderLimits {
    bytes: 64 * 1024,
    depth: 128,
    nodes: 10_000,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValueRenderError {
    Bytes { limit: usize },
    Cycle,
    Depth { limit: usize },
    Nodes { limit: usize },
}

impl fmt::Display for ValueRenderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bytes { limit } => {
                write!(formatter, "value rendering exceeds the {limit}-byte limit")
            }
            Self::Cycle => write!(formatter, "value rendering encountered a reference cycle"),
            Self::Depth { limit } => {
                write!(
                    formatter,
                    "value rendering exceeds the {limit}-level depth limit"
                )
            }
            Self::Nodes { limit } => {
                write!(formatter, "value rendering exceeds the {limit}-node limit")
            }
        }
    }
}

impl std::error::Error for ValueRenderError {}

impl Value {
    /// Reject aggregate mutations that would introduce a reference cycle. All
    /// current render/clone/equality/codec surfaces operate on finite value
    /// trees, so mutation preserves that invariant instead of letting a later
    /// observer recurse until stack overflow.
    pub(crate) fn ensure_acyclic_child(
        destination: &Value,
        candidate: &Value,
    ) -> Result<(), &'static str> {
        const MAX_NODES: usize = 100_000;
        const MAX_DEPTH: usize = 128;

        let Some(target) = aggregate_identity(destination) else {
            return Err("cycle destination is not a mutable aggregate");
        };
        let mut seen = HashSet::new();
        let mut stack = vec![(candidate.clone(), 0usize)];
        let mut nodes = 0usize;
        while let Some((value, depth)) = stack.pop() {
            nodes += 1;
            if nodes > MAX_NODES {
                return Err("value graph exceeds the 100000-node mutation limit");
            }
            if depth > MAX_DEPTH {
                return Err("value graph exceeds the 128-level mutation limit");
            }
            if let Some(identity) = aggregate_identity(&value) {
                if identity == target {
                    return Err("aggregate mutation would create a reference cycle");
                }
                if !seen.insert(identity) {
                    continue;
                }
            }
            let next_depth = depth + 1;
            match value {
                Value::List(values) => stack.extend(
                    values
                        .borrow()
                        .iter()
                        .cloned()
                        .map(|value| (value, next_depth)),
                ),
                Value::Dict(values) => {
                    let values = values.borrow();
                    stack.extend(
                        values
                            .entries()
                            .flat_map(|(key, value)| [key.clone(), value.clone()])
                            .map(|value| (value, next_depth)),
                    );
                }
                Value::Tuple(values) => {
                    stack.extend(values.iter().cloned().map(|value| (value, next_depth)))
                }
                Value::Struct(value) => stack.extend(
                    value
                        .fields
                        .borrow()
                        .values()
                        .cloned()
                        .map(|value| (value, next_depth)),
                ),
                Value::Enum(value) => stack.extend(
                    value
                        .payload
                        .iter()
                        .cloned()
                        .map(|value| (value, next_depth)),
                ),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(Rc::new(s.into()))
    }
    pub fn integer(value: BigInt) -> Result<Value, IntegerLimitError> {
        let bits = value.bits();
        if bits > MAX_EXACT_INTEGER_BITS {
            return Err(IntegerLimitError {
                bits,
                limit: MAX_EXACT_INTEGER_BITS,
            });
        }
        Ok(match value.to_i64() {
            Some(value) => Value::Int(value),
            None => Value::BigInt(Rc::new(value)),
        })
    }
    pub fn parse_integer(value: &str) -> Result<Value, String> {
        let digits = value.strip_prefix(['-', '+']).unwrap_or(value).len();
        if digits > MAX_EXACT_INTEGER_DECIMAL_DIGITS {
            return Err(format!(
                "integer exceeds the {}-digit exact-integer limit",
                MAX_EXACT_INTEGER_DECIMAL_DIGITS
            ));
        }
        let parsed = value
            .parse::<BigInt>()
            .map_err(|_| format!("invalid integer '{value}'"))?;
        Value::integer(parsed).map_err(|error| error.to_string())
    }
    pub fn rational(numerator: BigInt, denominator: BigInt) -> Result<Value, RationalError> {
        if denominator.is_zero() {
            return Err(RationalError::DivisionByZero);
        }
        Self::rational_value(BigRational::new(numerator, denominator))
    }
    pub fn rational_value(value: BigRational) -> Result<Value, RationalError> {
        Self::check_rational(&value)?;
        debug_assert!(value.denom().is_positive());
        Ok(Value::Rational(Rc::new(value)))
    }
    pub fn check_rational(value: &BigRational) -> Result<(), RationalError> {
        for (component, integer) in [("numerator", value.numer()), ("denominator", value.denom())] {
            let bits = integer.bits();
            if bits > MAX_EXACT_INTEGER_BITS {
                return Err(RationalError::Resource {
                    component,
                    bits,
                    limit: MAX_EXACT_INTEGER_BITS,
                });
            }
        }
        Ok(())
    }
    pub fn as_bigint(&self) -> Option<BigInt> {
        match self {
            Value::Int(value) => Some(BigInt::from(*value)),
            Value::BigInt(value) => Some((**value).clone()),
            _ => None,
        }
    }
    /// Canonical exact representation of every finite scalar in Sema's shared
    /// numeric equality/hash domain. IEEE floats use their exact binary value,
    /// never their printed decimal approximation.
    pub fn as_exact_numeric_rational(&self) -> Option<BigRational> {
        match self {
            Value::Int(value) => Some(BigRational::from_integer(BigInt::from(*value))),
            Value::BigInt(value) => Some(BigRational::from_integer((**value).clone())),
            Value::Rational(value) => Some((**value).clone()),
            Value::Float(value) | Value::Sim(value) => BigRational::from_float(*value),
            _ => None,
        }
    }
    pub fn as_i64_exact(&self) -> Option<i64> {
        match self {
            Value::Int(value) => Some(*value),
            Value::BigInt(value) => value.to_i64(),
            _ => None,
        }
    }
    pub fn as_u64_exact(&self) -> Option<u64> {
        match self {
            Value::Int(value) => u64::try_from(*value).ok(),
            Value::BigInt(value) => value.to_u64(),
            _ => None,
        }
    }
    pub fn list(v: Vec<Value>) -> Value {
        Value::List(Rc::new(RefCell::new(v)))
    }
    pub fn dict(v: BTreeMap<String, Value>) -> Value {
        Self::try_dict(v).expect("internal dictionary exceeds runtime bounds")
    }
    pub fn try_dict(v: BTreeMap<String, Value>) -> Result<Value, crate::dict::DictKeyError> {
        Ok(Value::Dict(Rc::new(RefCell::new(
            DictVal::from_string_map(v)?,
        ))))
    }
    pub fn tuple(v: Vec<Value>) -> Value {
        Value::Tuple(Rc::new(v))
    }
    pub fn finite_set(v: Vec<Value>) -> Result<Value, crate::finite::FiniteError> {
        crate::finite::FiniteSetVal::new(v).map(|set| Value::FiniteSet(Rc::new(set)))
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
            fields: Vec::new(),
        }))
    }

    pub fn type_name(&self) -> String {
        match self {
            Value::None => "None".into(),
            Value::Bool(_) => "bool".into(),
            Value::Int(_) | Value::BigInt(_) => "int".into(),
            Value::Rational(_) => "rational".into(),
            Value::Domain(value) => crate::domains::type_name(value).into(),
            Value::Float(_) => "float".into(),
            Value::Str(_) => "str".into(),
            Value::List(_) => "list".into(),
            Value::Dict(_) => "dict".into(),
            Value::Tuple(_) => "tuple".into(),
            Value::FiniteSet(_) => "FiniteSet".into(),
            Value::Truth(_) => "Truth".into(),
            Value::Struct(s) => s.ty.clone(),
            Value::Enum(e) => e.enum_name.clone(),
            Value::Fn(_) | Value::Lambda(_) | Value::Builtin(_) | Value::Bound(_) => "fn".into(),
            Value::Model(_) => "Model".into(),
            Value::Policy(_) => "Policy".into(),
            Value::Sim(_) => "Sim".into(),
            Value::Embedding(_) => "Embedding".into(),
            Value::Tensor(_) => "Tensor".into(),
            Value::SparseMatrix(_) => "SparseMatrix".into(),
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
            Value::Equation(_) => "equation".into(),
            Value::Decorated(_) => "function".into(),
            Value::Proceed(value) => value.inner.type_name(),
            Value::Bytes(_) => "bytes".into(),
            Value::Physics(handle) => format!("physics.{}", handle.kind()),
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::None => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::BigInt(i) => !i.is_zero(),
            Value::Rational(value) => !value.is_zero(),
            Value::Domain(value) => crate::domains::truthy(value),
            Value::Float(f) => *f != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::Bytes(b) => !b.is_empty(),
            Value::List(l) => !l.borrow().is_empty(),
            Value::Dict(d) => !d.borrow().is_empty(),
            Value::Tuple(t) => !t.is_empty(),
            Value::FiniteSet(set) => set.len() != 0,
            Value::Truth(crate::finite::TruthValue::True) => true,
            Value::Truth(crate::finite::TruthValue::False) => false,
            Value::Truth(crate::finite::TruthValue::Unknown(_)) => false,
            Value::Sim(s) => *s >= 0.75,
            _ => true,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::BigInt(i) => i.to_f64().filter(|value| value.is_finite()),
            Value::Rational(value) => value.to_f64().filter(|value| value.is_finite()),
            Value::Float(f) => Some(*f),
            Value::Sim(s) => Some(*s),
            // Only rank-0 tensors are scalars. A one-element vector still has
            // rank one and must participate in exact-shape tensor dispatch.
            Value::Tensor(t) if t.shape.is_empty() => {
                t.f64s().and_then(|values| values.first().copied())
            }
            _ => None,
        }
    }

    pub fn is_numeric_scalar(&self) -> bool {
        matches!(
            self,
            Value::Int(_) | Value::BigInt(_) | Value::Rational(_) | Value::Float(_) | Value::Sim(_)
        )
    }

    /// Exact ordering for runtime scalar numbers. In particular, mixed
    /// integer/float comparisons do not round the integer through `f64`.
    pub fn numeric_cmp(&self, other: &Value) -> Option<Ordering> {
        match (self, other) {
            (Value::Int(left), Value::Int(right)) => Some(left.cmp(right)),
            (Value::BigInt(left), Value::BigInt(right)) => Some(left.cmp(right)),
            (Value::Int(left), Value::BigInt(right)) => Some(BigInt::from(*left).cmp(right)),
            (Value::BigInt(left), Value::Int(right)) => Some((**left).cmp(&BigInt::from(*right))),
            (Value::Rational(left), Value::Rational(right)) => Some(left.cmp(right)),
            (Value::Rational(left), Value::Int(right)) => Some(
                left.as_ref()
                    .cmp(&BigRational::from_integer(BigInt::from(*right))),
            ),
            (Value::Int(left), Value::Rational(right)) => {
                Some(BigRational::from_integer(BigInt::from(*left)).cmp(right))
            }
            (Value::Rational(left), Value::BigInt(right)) => Some(
                left.as_ref()
                    .cmp(&BigRational::from_integer((**right).clone())),
            ),
            (Value::BigInt(left), Value::Rational(right)) => {
                Some(BigRational::from_integer((**left).clone()).cmp(right))
            }
            (Value::Rational(rational), Value::Float(float) | Value::Sim(float)) => {
                rational_float_cmp(rational, *float)
            }
            (Value::Float(float) | Value::Sim(float), Value::Rational(rational)) => {
                rational_float_cmp(rational, *float).map(Ordering::reverse)
            }
            (Value::Int(integer), Value::Float(float) | Value::Sim(float)) => {
                int_float_cmp(*integer, *float)
            }
            (Value::Float(float) | Value::Sim(float), Value::Int(integer)) => {
                int_float_cmp(*integer, *float).map(Ordering::reverse)
            }
            (Value::BigInt(integer), Value::Float(float) | Value::Sim(float)) => {
                bigint_float_cmp(integer, *float)
            }
            (Value::Float(float) | Value::Sim(float), Value::BigInt(integer)) => {
                bigint_float_cmp(integer, *float).map(Ordering::reverse)
            }
            (Value::Float(left) | Value::Sim(left), Value::Float(right) | Value::Sim(right)) => {
                left.partial_cmp(right)
            }
            _ => None,
        }
    }

    pub fn deep_clone(&self) -> Value {
        match self {
            Value::List(l) => Value::list(l.borrow().iter().map(|v| v.deep_clone()).collect()),
            Value::Dict(d) => Value::Dict(Rc::new(RefCell::new(d.borrow().deep_clone()))),
            Value::Tuple(t) => Value::tuple(t.iter().map(|v| v.deep_clone()).collect()),
            Value::FiniteSet(set) => Value::FiniteSet(set.clone()),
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
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::Domain(_), _) | (_, Value::Domain(_)) => crate::domains::equal(self, other),
            (
                Value::Int(_)
                | Value::BigInt(_)
                | Value::Rational(_)
                | Value::Float(_)
                | Value::Sim(_),
                Value::Int(_)
                | Value::BigInt(_)
                | Value::Rational(_)
                | Value::Float(_)
                | Value::Sim(_),
            ) => self.numeric_cmp(other) == Some(Ordering::Equal),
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
            (Value::FiniteSet(a), Value::FiniteSet(b)) => a.len() == b.len() && a.subset_of(b),
            (Value::Truth(a), Value::Truth(b)) => a == b,
            (Value::Dict(a), Value::Dict(b)) => a.borrow().eq_values(&b.borrow()),
            (Value::Tensor(a), Value::Tensor(b)) => a.shape == b.shape && a.data == b.data,
            (Value::SparseMatrix(a), Value::SparseMatrix(b)) => a == b,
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

    /// Human display used by print/f-strings/log fields. Rendering is bounded;
    /// semantic consumers that need an exact string payload should use
    /// [`Value::try_text`] (or its compatibility wrapper [`Value::text`]).
    pub fn display(&self) -> String {
        self.try_display()
            .unwrap_or_else(|error| render_error_marker(&error))
    }

    pub fn try_display(&self) -> Result<String, ValueRenderError> {
        self.try_display_with_limits(DEFAULT_VALUE_RENDER_LIMITS)
    }

    /// Semantic text coercion. String payloads remain exact regardless of the
    /// diagnostic-render ceiling; non-strings retain bounded display semantics.
    /// Operations consuming large text must impose their own domain-specific
    /// byte/token limits instead of receiving a synthetic render marker.
    pub fn text(&self) -> String {
        self.try_text()
            .unwrap_or_else(|error| render_error_marker(&error))
    }

    pub fn try_text(&self) -> Result<String, ValueRenderError> {
        match self {
            Value::Str(value) => Ok((**value).clone()),
            _ => self.try_display(),
        }
    }

    pub fn try_display_with_limits(
        &self,
        limits: ValueRenderLimits,
    ) -> Result<String, ValueRenderError> {
        Renderer::render(self, false, limits)
    }

    /// Repr = display, but strings are quoted (for container elements).
    pub fn repr(&self) -> String {
        self.try_repr()
            .unwrap_or_else(|error| render_error_marker(&error))
    }

    pub fn try_repr(&self) -> Result<String, ValueRenderError> {
        Renderer::render(self, true, DEFAULT_VALUE_RENDER_LIMITS)
    }

    /// Flat text used for lexical similarity / mock derivations: all string
    /// content and identifiers inside the value.
    pub fn flat_text(&self, out: &mut String) {
        if let Err(error) = self.try_flat_text(out) {
            *out = render_error_marker(&error);
        }
    }

    pub fn try_flat_text(&self, out: &mut String) -> Result<(), ValueRenderError> {
        self.try_flat_text_with_limits(out, DEFAULT_VALUE_RENDER_LIMITS)
    }

    pub fn try_flat_text_with_limits(
        &self,
        out: &mut String,
        limits: ValueRenderLimits,
    ) -> Result<(), ValueRenderError> {
        let initial = std::mem::take(out);
        if initial.len() > limits.bytes {
            *out = initial;
            return Err(ValueRenderError::Bytes {
                limit: limits.bytes,
            });
        }
        let mut renderer = Renderer::with_output(initial, limits);
        let result = renderer.flat_value(self, 0);
        *out = renderer.output;
        result
    }
}

fn int_float_cmp(integer: i64, float: f64) -> Option<Ordering> {
    const I64_LOWER: f64 = -9_223_372_036_854_775_808.0;
    const I64_UPPER_EXCLUSIVE: f64 = 9_223_372_036_854_775_808.0;

    if float.is_nan() {
        return None;
    }
    if float >= I64_UPPER_EXCLUSIVE {
        return Some(Ordering::Less);
    }
    if float < I64_LOWER {
        return Some(Ordering::Greater);
    }
    let truncated = float.trunc() as i64;
    match integer.cmp(&truncated) {
        Ordering::Equal if float.fract() > 0.0 => Some(Ordering::Less),
        Ordering::Equal if float.fract() < 0.0 => Some(Ordering::Greater),
        ordering => Some(ordering),
    }
}

fn bigint_float_cmp(integer: &BigInt, float: f64) -> Option<Ordering> {
    if float.is_nan() {
        return None;
    }
    if float == f64::INFINITY {
        return Some(Ordering::Less);
    }
    if float == f64::NEG_INFINITY {
        return Some(Ordering::Greater);
    }
    let float = BigRational::from_float(float)?;
    Some(BigRational::from_integer(integer.clone()).cmp(&float))
}

fn rational_float_cmp(rational: &BigRational, float: f64) -> Option<Ordering> {
    if float.is_nan() {
        return None;
    }
    if float == f64::INFINITY {
        return Some(Ordering::Less);
    }
    if float == f64::NEG_INFINITY {
        return Some(Ordering::Greater);
    }
    Some(rational.cmp(&BigRational::from_float(float)?))
}

fn render_error_marker(error: &ValueRenderError) -> String {
    format!("<value-render-error: {error}>")
}

struct Renderer {
    output: String,
    limits: ValueRenderLimits,
    nodes: usize,
    active: HashSet<(u8, usize)>,
}

impl Renderer {
    fn render(
        value: &Value,
        repr: bool,
        limits: ValueRenderLimits,
    ) -> Result<String, ValueRenderError> {
        let mut renderer = Self::with_output(String::new(), limits);
        renderer.value(value, 0, repr)?;
        Ok(renderer.output)
    }

    fn with_output(output: String, limits: ValueRenderLimits) -> Self {
        Self {
            output,
            limits,
            nodes: 0,
            active: HashSet::new(),
        }
    }

    fn value(&mut self, value: &Value, depth: usize, repr: bool) -> Result<(), ValueRenderError> {
        self.enter_node(depth)?;
        let identity = aggregate_identity(value);
        if let Some(identity) = identity {
            if !self.active.insert(identity) {
                return Err(ValueRenderError::Cycle);
            }
        }
        let result = self.value_inner(value, depth, repr);
        if let Some(identity) = identity {
            self.active.remove(&identity);
        }
        result
    }

    fn value_inner(
        &mut self,
        value: &Value,
        depth: usize,
        repr: bool,
    ) -> Result<(), ValueRenderError> {
        match value {
            Value::None => self.push("None"),
            Value::Bool(value) => self.push(if *value { "true" } else { "false" }),
            Value::Int(value) => self.push(&value.to_string()),
            Value::BigInt(value) => self.push(&value.to_string()),
            Value::Rational(value) => {
                self.push(&value.numer().to_string())?;
                self.push("/")?;
                self.push(&value.denom().to_string())
            }
            Value::Domain(value) => self.push(&crate::domains::display(value)),
            Value::Float(value) => self.push(&display_float(*value, true)),
            Value::Str(value) if repr => self.quoted(value),
            Value::Str(value) => self.push(value),
            Value::List(values) => self.values(values.borrow().as_slice(), depth, "[", "]"),
            Value::Dict(values) => {
                self.push("{")?;
                for (index, (key, value)) in values.borrow().entries().enumerate() {
                    if index > 0 {
                        self.push(", ")?;
                    }
                    self.value(key, depth + 1, true)?;
                    self.push(": ")?;
                    self.value(value, depth + 1, true)?;
                }
                self.push("}")
            }
            Value::Tuple(values) => self.values(values, depth, "(", ")"),
            Value::FiniteSet(values) => {
                self.push("FiniteSet({")?;
                for (index, value) in values.values().enumerate() {
                    if index > 0 {
                        self.push(", ")?;
                    }
                    self.value(value, depth + 1, true)?;
                }
                self.push("})")
            }
            Value::Truth(value) => self.push(&value.display()),
            Value::Struct(value) => {
                self.push(&value.ty)?;
                self.push("(")?;
                for (index, (key, field)) in value.fields.borrow().iter().enumerate() {
                    if index > 0 {
                        self.push(", ")?;
                    }
                    self.push(key)?;
                    self.push("=")?;
                    self.value(field, depth + 1, true)?;
                }
                self.push(")")
            }
            Value::Enum(value) if value.payload.is_empty() => {
                self.push(&value.enum_name)?;
                self.push(".")?;
                self.push(&value.variant)
            }
            Value::Enum(value) => {
                self.push(&value.variant)?;
                self.push("(")?;
                for (index, item) in value.payload.iter().enumerate() {
                    if index > 0 {
                        self.push(", ")?;
                    }
                    self.value(item, depth + 1, true)?;
                }
                self.push(")")
            }
            Value::Bytes(value) => self.push(&crate::byteseq::render(value)),
            Value::Physics(handle) => self.push(&handle.describe()),
            Value::Fn(value) => self.wrapped("fn<", &value.def.name, ">"),
            Value::Lambda(_) => self.push("fn<lambda>"),
            Value::Builtin(value) => self.wrapped("fn<", value, ">"),
            Value::Bound(value) => self.wrapped("fn<.", &value.method, ">"),
            Value::Model(value) => {
                self.push("model<")?;
                self.push(&value.name)?;
                self.push(":")?;
                self.push(&value.role)?;
                self.push(">")
            }
            Value::Policy(value) => self.wrapped("policy<", &value.name, ">"),
            Value::Sim(value) => self.push(&format!("Sim(score={value:.3})")),
            Value::Embedding(value) => self.push(&format!("Embedding[{}]", value.len())),
            Value::Tensor(value) => self.tensor(value),
            Value::SparseMatrix(value) => self.push(&format!(
                "SparseMatrix[{}x{}](nnz={}, format=csr)",
                value.rows(),
                value.cols(),
                value.nnz()
            )),
            Value::Task(value) => {
                self.push(&format!("Task(id={}, status={})", value.id, value.status()))
            }
            Value::Agent(value) => self.wrapped("agent<", &value.decl.callable.name, ">"),
            Value::Circuit(value) => self.wrapped("circuit<", &value.decl.callable.name, ">"),
            Value::Code(value) => {
                self.push("Code<")?;
                self.push(&value.digest)?;
                self.push(":")?;
                self.push(&value.sandbox)?;
                self.push(">")
            }
            Value::Prompt(value) => self.prompt(value),
            Value::Type(value) => match &**value {
                TypeRef::Struct(name) | TypeRef::Enum(name) => self.push(name),
            },
            Value::Module(value) => self.wrapped("module<", value, ">"),
            Value::Suite(value) => {
                self.push(value.kw.as_str())?;
                self.push("<")?;
                self.push(&value.name)?;
                self.push(">")
            }
            Value::Bridge(value) => self.wrapped("bridge<", &value.name, ">"),
            Value::Error(value) => {
                self.push(&value.kind)?;
                self.push(": ")?;
                self.push(&value.message)
            }
            Value::Equation(value) => self.wrapped("equation<", &value.name, ">"),
            Value::Proceed(value) => self.value(&value.inner, depth + 1, false),
            Value::Decorated(value) => {
                self.push("fn<decorated ")?;
                self.value(&value.inner, depth + 1, false)?;
                self.push(">")
            }
        }
    }

    fn values(
        &mut self,
        values: &[Value],
        depth: usize,
        open: &str,
        close: &str,
    ) -> Result<(), ValueRenderError> {
        self.push(open)?;
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                self.push(", ")?;
            }
            self.value(value, depth + 1, true)?;
        }
        self.push(close)
    }

    fn tensor(&mut self, tensor: &TensorVal) -> Result<(), ValueRenderError> {
        self.push("Tensor[")?;
        if tensor.dtype() == TensorDType::Bool {
            self.push("bool; ")?;
        } else if tensor.dtype() == TensorDType::Complex {
            self.push("complex; ")?;
        }
        for (index, dimension) in tensor.shape.iter().enumerate() {
            if index > 0 {
                self.push(", ")?;
            }
            self.push(&dimension.to_string())?;
        }
        self.push("]([")?;
        match &tensor.data {
            TensorData::F64(values) => {
                for (index, value) in values.iter().take(8).enumerate() {
                    if index > 0 {
                        self.push(", ")?;
                    }
                    self.push(&display_float(*value, false))?;
                }
            }
            TensorData::Bool(values) => {
                for (index, value) in values.iter().take(8).enumerate() {
                    if index > 0 {
                        self.push(", ")?;
                    }
                    self.push(if *value == 0 { "false" } else { "true" })?;
                }
            }
            TensorData::Complex(values) => {
                for (index, value) in values.iter().take(8).enumerate() {
                    if index > 0 {
                        self.push(", ")?;
                    }
                    self.push(&format!("complex({}, {})", value.real(), value.imag()))?;
                }
            }
        }
        if tensor.len() > 8 {
            self.push(", …")?;
        }
        self.push("])")
    }

    fn prompt(&mut self, prompt: &PromptVal) -> Result<(), ValueRenderError> {
        for (index, (role, text)) in prompt.lines.iter().enumerate() {
            if index > 0 {
                self.push("\n")?;
            }
            self.push("[")?;
            self.push(role)?;
            self.push("] ")?;
            self.push(text)?;
        }
        Ok(())
    }

    fn wrapped(&mut self, open: &str, value: &str, close: &str) -> Result<(), ValueRenderError> {
        self.push(open)?;
        self.push(value)?;
        self.push(close)
    }

    fn quoted(&mut self, value: &str) -> Result<(), ValueRenderError> {
        self.push("\"")?;
        for character in value.chars() {
            match character {
                '"' => self.push("\\\"")?,
                '\\' => self.push("\\\\")?,
                '\n' => self.push("\\n")?,
                '\t' => self.push("\\t")?,
                '\r' => self.push("\\r")?,
                character if character.is_control() => {
                    self.push(&format!("\\u{{{:x}}}", character as u32))?;
                }
                character => {
                    let mut bytes = [0; 4];
                    self.push(character.encode_utf8(&mut bytes))?;
                }
            }
        }
        self.push("\"")
    }

    fn flat_value(&mut self, value: &Value, depth: usize) -> Result<(), ValueRenderError> {
        self.enter_node(depth)?;
        let identity = aggregate_identity(value);
        if let Some(identity) = identity {
            if !self.active.insert(identity) {
                return Err(ValueRenderError::Cycle);
            }
        }
        let result = match value {
            Value::Str(value) => self.flat_atom(value),
            Value::Int(value) => self.flat_atom(&value.to_string()),
            Value::BigInt(value) => self.flat_atom(&value.to_string()),
            Value::Rational(value) => {
                self.flat_atom(&format!("{}/{}", value.numer(), value.denom()))
            }
            Value::Domain(value) => self.flat_atom(&crate::domains::display(value)),
            Value::Float(value) => self.flat_atom(&value.to_string()),
            Value::List(values) => self.flat_values(values.borrow().as_slice(), depth),
            Value::Tuple(values) => self.flat_values(values, depth),
            Value::FiniteSet(values) => {
                for value in values.values() {
                    self.flat_value(value, depth + 1)?;
                }
                Ok(())
            }
            Value::Truth(value) => self.flat_atom(&value.display()),
            Value::Dict(values) => {
                for (key, value) in values.borrow().entries() {
                    self.flat_value(key, depth + 1)?;
                    self.flat_value(value, depth + 1)?;
                }
                Ok(())
            }
            Value::Struct(value) => {
                for (key, field) in value.fields.borrow().iter() {
                    self.flat_atom(key)?;
                    self.flat_value(field, depth + 1)?;
                }
                Ok(())
            }
            Value::Enum(value) => {
                self.flat_atom(&value.variant)?;
                self.flat_values(&value.payload, depth)
            }
            Value::Prompt(value) => {
                self.prompt(value)?;
                self.push(" ")
            }
            _ => Ok(()),
        };
        if let Some(identity) = identity {
            self.active.remove(&identity);
        }
        result
    }

    fn flat_values(&mut self, values: &[Value], depth: usize) -> Result<(), ValueRenderError> {
        for value in values {
            self.flat_value(value, depth + 1)?;
        }
        Ok(())
    }

    fn flat_atom(&mut self, value: &str) -> Result<(), ValueRenderError> {
        self.push(value)?;
        self.push(" ")
    }

    fn enter_node(&mut self, depth: usize) -> Result<(), ValueRenderError> {
        if depth > self.limits.depth {
            return Err(ValueRenderError::Depth {
                limit: self.limits.depth,
            });
        }
        self.nodes = self.nodes.checked_add(1).ok_or(ValueRenderError::Nodes {
            limit: self.limits.nodes,
        })?;
        if self.nodes > self.limits.nodes {
            return Err(ValueRenderError::Nodes {
                limit: self.limits.nodes,
            });
        }
        Ok(())
    }

    fn push(&mut self, value: &str) -> Result<(), ValueRenderError> {
        let bytes = self
            .output
            .len()
            .checked_add(value.len())
            .ok_or(ValueRenderError::Bytes {
                limit: self.limits.bytes,
            })?;
        if bytes > self.limits.bytes {
            return Err(ValueRenderError::Bytes {
                limit: self.limits.bytes,
            });
        }
        self.output.push_str(value);
        Ok(())
    }
}

fn display_float(value: f64, preserve_float_marker: bool) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        if preserve_float_marker {
            format!("{value:.1}")
        } else {
            format!("{value:.0}")
        }
    } else {
        value.to_string()
    }
}

pub(crate) fn aggregate_identity(value: &Value) -> Option<(u8, usize)> {
    match value {
        Value::List(value) => Some((0, Rc::as_ptr(value) as usize)),
        Value::Dict(value) => Some((1, Rc::as_ptr(value) as usize)),
        Value::Tuple(value) => Some((2, Rc::as_ptr(value) as usize)),
        Value::Struct(value) => Some((3, Rc::as_ptr(value) as usize)),
        Value::Enum(value) => Some((4, Rc::as_ptr(value) as usize)),
        _ => None,
    }
}

/// Fail closed before sending Sema-only exact rationals through a protocol that
/// has not negotiated the `$sema.*` codec. Callers must use an explicitly aware
/// bridge (the Python/JS workers) or convert to a record/string themselves.
pub(crate) fn reject_rational_boundary(value: &Value, boundary: &str) -> Result<(), String> {
    reject_extended_boundary(value, boundary, true)
}

/// Fail closed before sending public scientific-domain values through a
/// foreign worker whose codec only negotiates ordinary JSON and exact QQ.
pub(crate) fn reject_domain_boundary(value: &Value, boundary: &str) -> Result<(), String> {
    reject_extended_boundary(value, boundary, false)
}

fn reject_extended_boundary(
    value: &Value,
    boundary: &str,
    reject_rational: bool,
) -> Result<(), String> {
    const MAX_BOUNDARY_NODES: usize = 100_000;

    let mut stack = vec![value.clone()];
    let mut seen = HashSet::new();
    let mut nodes = 0_usize;
    while let Some(value) = stack.pop() {
        nodes = nodes
            .checked_add(1)
            .ok_or_else(|| format!("{boundary} value graph is too large"))?;
        if nodes > MAX_BOUNDARY_NODES {
            return Err(format!(
                "{boundary} value graph exceeds the {MAX_BOUNDARY_NODES}-node limit"
            ));
        }
        match value {
            Value::Rational(_) if reject_rational => {
                return Err(format!(
                    "{boundary} does not understand exact rational values; convert QQ explicitly to a numerator/denominator record or str"
                ))
            }
            Value::Domain(value) => {
                return Err(format!(
                    "{boundary} does not understand {} values; convert explicitly to a tagged record or str",
                    crate::domains::type_name(&value)
                ))
            }
            Value::Tensor(tensor) if tensor.dtype() == TensorDType::Complex => {
                return Err(format!(
                    "{boundary} does not understand complex Tensor values; convert explicitly to real/imag records"
                ))
            }
            _ => {}
        }
        if let Some(identity) = aggregate_identity(&value) {
            if !seen.insert(identity) {
                continue;
            }
        }
        match value {
            Value::List(values) => stack.extend(values.borrow().iter().cloned()),
            Value::Dict(values) => stack.extend(
                values
                    .borrow()
                    .entries()
                    .flat_map(|(key, value)| [key.clone(), value.clone()]),
            ),
            Value::Tuple(values) => stack.extend(values.iter().cloned()),
            Value::Struct(value) => stack.extend(value.fields.borrow().values().cloned()),
            Value::Enum(value) => stack.extend(value.payload.iter().cloned()),
            _ => {}
        }
    }
    Ok(())
}

/// Fail closed at object protocols whose key space is string-only. This check
/// is recursive so a typed map cannot be hidden inside an otherwise ordinary
/// request record and later stringified by an unaware host.
pub(crate) fn reject_typed_map_boundary(value: &Value, boundary: &str) -> Result<(), String> {
    const MAX_BOUNDARY_NODES: usize = 100_000;

    let mut stack = vec![value.clone()];
    let mut seen = HashSet::new();
    let mut nodes = 0_usize;
    while let Some(value) = stack.pop() {
        nodes = nodes
            .checked_add(1)
            .ok_or_else(|| format!("{boundary} value graph is too large"))?;
        if nodes > MAX_BOUNDARY_NODES {
            return Err(format!(
                "{boundary} value graph exceeds the {MAX_BOUNDARY_NODES}-node limit"
            ));
        }
        if let Some(identity) = aggregate_identity(&value) {
            if !seen.insert(identity) {
                continue;
            }
        }
        match value {
            Value::List(values) => stack.extend(values.borrow().iter().cloned()),
            Value::Dict(values) => {
                let values = values.borrow();
                if !values.is_string_only() {
                    return Err(format!(
                        "{boundary} accepts only string-keyed objects; convert typed dictionary keys explicitly"
                    ));
                }
                stack.extend(values.values().cloned());
            }
            Value::Tuple(values) => stack.extend(values.iter().cloned()),
            Value::Struct(value) => stack.extend(value.fields.borrow().values().cloned()),
            Value::Enum(value) => stack.extend(value.payload.iter().cloned()),
            _ => {}
        }
    }
    Ok(())
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.repr())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_rendering_preserves_normal_display_and_repr() {
        let value = Value::list(vec![
            Value::Int(1),
            Value::str("line\n\"quoted\""),
            Value::dict(BTreeMap::from([("key".to_string(), Value::Bool(true))])),
        ]);
        assert_eq!(
            value.try_display().unwrap(),
            r#"[1, "line\n\"quoted\"", {"key": true}]"#
        );
        assert_eq!(Value::Float(1.0).display(), "1.0");
    }

    #[test]
    fn bounded_rendering_rejects_cycles_and_marks_compatibility_output() {
        let value = Value::list(Vec::new());
        let Value::List(items) = &value else {
            unreachable!();
        };
        items.borrow_mut().push(value.clone());
        assert_eq!(value.try_display(), Err(ValueRenderError::Cycle));
        assert!(value.display().starts_with("<value-render-error:"));
        let mut flat = String::new();
        assert_eq!(value.try_flat_text(&mut flat), Err(ValueRenderError::Cycle));
    }

    #[test]
    fn semantic_text_preserves_long_ascii_and_unicode_strings() {
        for text in ["a".repeat(65_537), "λ".repeat(40_000)] {
            let value = Value::str(text.clone());
            assert_eq!(value.try_text().unwrap(), text);
            assert!(matches!(
                value.try_display(),
                Err(ValueRenderError::Bytes { .. })
            ));
        }
    }

    #[test]
    fn unaware_boundaries_reject_typed_maps_and_inspect_keys() {
        let mut typed = DictVal::new();
        typed
            .try_insert(
                Value::rational(BigInt::from(1), BigInt::from(2)).unwrap(),
                Value::str("value"),
            )
            .unwrap();
        let typed = Value::Dict(Rc::new(RefCell::new(typed)));
        assert!(reject_rational_boundary(&typed, "test boundary")
            .unwrap_err()
            .contains("exact rational"));
        assert!(
            reject_typed_map_boundary(&Value::list(vec![typed]), "test boundary")
                .unwrap_err()
                .contains("string-keyed")
        );

        let string_only = Value::dict(BTreeMap::from([("key".to_string(), Value::Int(1))]));
        assert!(reject_typed_map_boundary(&string_only, "test boundary").is_ok());
    }

    #[test]
    fn complex_tensors_fail_closed_at_unaware_json_boundaries() {
        let tensor =
            crate::tensor::complex_tensor(vec![1], vec![Complex64::new(1.0, -2.0).unwrap()]);
        let error = reject_domain_boundary(&tensor, "test boundary").unwrap_err();
        assert!(error.contains("complex Tensor"), "{error}");
        assert!(matches!(
            crate::json::try_to_json(&tensor),
            Err(crate::json::JsonEncodeError::Unsupported {
                type_name: "tensor"
            })
        ));
    }

    #[test]
    fn tensor_first_axis_indexing_preserves_dtype_and_reduces_rank() {
        let Value::Tensor(matrix) = crate::tensor::tensor(vec![2, 2], vec![1.0, 2.0, 3.0, 4.0])
        else {
            unreachable!();
        };
        let Value::Tensor(row) = matrix.index_axis0(1).unwrap() else {
            panic!("matrix index must return a rank-1 tensor");
        };
        assert_eq!(row.shape, vec![2]);
        assert_eq!(row.f64s(), Some([3.0, 4.0].as_slice()));
        assert_eq!(
            matrix.index_axis0(2).unwrap_err(),
            TensorIndexError::OutOfBounds
        );

        let Value::Tensor(flags) = crate::tensor::bool_tensor(vec![2], vec![0, 1]) else {
            unreachable!();
        };
        assert!(matches!(flags.index_axis0(1), Ok(Value::Bool(true))));

        let Value::Tensor(empty_row) = crate::tensor::tensor(vec![2, 0], Vec::new()) else {
            unreachable!();
        };
        let Value::Tensor(empty_row) = empty_row.index_axis0(1).unwrap() else {
            panic!("zero-width row must remain a tensor");
        };
        assert_eq!(empty_row.shape, vec![0]);
        assert_eq!(empty_row.f64s(), Some([].as_slice()));

        let Value::Tensor(empty_bool_plane) = crate::tensor::bool_tensor(vec![2, 0, 3], Vec::new())
        else {
            unreachable!();
        };
        let Value::Tensor(empty_bool_plane) = empty_bool_plane.index_axis0(0).unwrap() else {
            panic!("zero-sized bool plane must remain a tensor");
        };
        assert_eq!(empty_bool_plane.shape, vec![0, 3]);
        assert_eq!(empty_bool_plane.bools(), Some([].as_slice()));

        let Value::Tensor(empty_complex_plane) =
            crate::tensor::complex_tensor(vec![2, 0, 3], Vec::new())
        else {
            unreachable!();
        };
        let Value::Tensor(empty_complex_plane) = empty_complex_plane.index_axis0(1).unwrap() else {
            panic!("zero-sized complex plane must remain a tensor");
        };
        assert_eq!(empty_complex_plane.shape, vec![0, 3]);
        assert_eq!(empty_complex_plane.complexes(), Some([].as_slice()));

        let expected_limit = TensorIndexError::CopyLimit {
            elements: MAX_TENSOR_INDEX_COPY_ELEMENTS + 1,
            limit: MAX_TENSOR_INDEX_COPY_ELEMENTS,
        };
        for tensor in [
            TensorVal {
                shape: vec![2, MAX_TENSOR_INDEX_COPY_ELEMENTS + 1],
                data: TensorData::F64(vec![0.0; 2 * (MAX_TENSOR_INDEX_COPY_ELEMENTS + 1)]),
            },
            TensorVal {
                shape: vec![2, MAX_TENSOR_INDEX_COPY_ELEMENTS + 1],
                data: TensorData::Bool(vec![0; 2 * (MAX_TENSOR_INDEX_COPY_ELEMENTS + 1)]),
            },
            TensorVal {
                shape: vec![2, MAX_TENSOR_INDEX_COPY_ELEMENTS + 1],
                data: TensorData::Complex(vec![
                    Complex64::from_real(0.0).unwrap();
                    2 * (MAX_TENSOR_INDEX_COPY_ELEMENTS + 1)
                ]),
            },
        ] {
            assert_eq!(tensor.index_axis0(0).unwrap_err(), expected_limit);
        }

        let overflowing = TensorVal {
            shape: vec![2, usize::MAX],
            data: TensorData::F64(Vec::new()),
        };
        assert_eq!(
            overflowing.index_axis0(0).unwrap_err(),
            TensorIndexError::ShapeOverflow
        );
    }

    #[test]
    fn bounded_rendering_enforces_each_limit_and_allows_shared_dags() {
        let shared = Value::list(vec![Value::Int(1)]);
        assert_eq!(
            Value::list(vec![shared.clone(), shared])
                .try_display()
                .unwrap(),
            "[[1], [1]]"
        );

        let nested = Value::list(vec![Value::list(vec![Value::list(vec![])])]);
        assert!(matches!(
            nested.try_display_with_limits(ValueRenderLimits {
                bytes: 128,
                depth: 1,
                nodes: 16,
            }),
            Err(ValueRenderError::Depth { limit: 1 })
        ));
        assert!(matches!(
            Value::list(vec![Value::Int(1), Value::Int(2)]).try_display_with_limits(
                ValueRenderLimits {
                    bytes: 128,
                    depth: 8,
                    nodes: 2,
                }
            ),
            Err(ValueRenderError::Nodes { limit: 2 })
        ));
        assert!(matches!(
            Value::str("abcd").try_display_with_limits(ValueRenderLimits {
                bytes: 3,
                depth: 8,
                nodes: 8,
            }),
            Err(ValueRenderError::Bytes { limit: 3 })
        ));
    }
}
