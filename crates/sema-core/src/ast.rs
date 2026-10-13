//! AST for the Sema surface. Design rule: hard-keyword constructs and
//! everything the interpreter must execute get structured nodes; soft-keyword
//! suite items that are declarative configuration parse as spanned
//! `Stmt::Directive` items, validated per construct at lowering time. Every
//! node carries a span.

use crate::span::Span;

pub use sema_syntax::{CollectorMode, CollectorSpec, Directive, Membrane, Retention, SuiteKind};

/// A callable's declared effect row over this crate's [`Effect`] entries.
/// The three states — omitted, spelled out, wildcard — are
/// [`sema_syntax::EffectRow`]'s variants; see that type for why they cannot be
/// an `Option<Vec<_>>`.
pub type EffectRow = sema_syntax::EffectRow<Effect>;

#[derive(Debug, Clone)]
pub struct Module {
    pub decls: Vec<Decl>,
}

#[derive(Debug, Clone)]
pub struct Decl {
    pub span: Span,
    pub kind: DeclKind,
    /// `pub NAME = expr`: a module-level binding exported to importers
    /// (§5.18). Declarations (`pub def`, `pub struct`, …) carry their own
    /// marker; this is set only on a `DeclKind::Stmt` name binding.
    pub pub_binding: bool,
}

#[derive(Debug, Clone)]
pub enum DeclKind {
    /// `import a.b [as x]` / `from a.b import N [as M], ...`; `pub` re-export.
    Import {
        pub_: bool,
        module: Vec<String>,
        names: Option<Vec<(String, Option<String>)>>, // None = whole-module import
        alias: Option<String>,
        /// How the import reaches its target: through the package graph, or
        /// through the `native`/`ported` foreign membrane.
        membrane: Membrane,
    },
    Def(Box<FnDef>),
    /// A typed, capability-bearing model actor. Its function-shaped signature
    /// is kept in `callable`; the body is declarative agent configuration.
    Agent(Box<AgentDecl>),
    /// A durable orchestration. Its body is ordinary executable SEMA and the
    /// runtime derives work dependencies from calls, values, and task joins.
    Circuit(Box<CircuitDecl>),
    Struct(Box<StructDecl>),
    Enum(Box<EnumDecl>),
    Trait(Box<SuiteDecl>),
    Impl(Box<ImplDecl>),
    /// `model name = model(...)` or `name = model(...)`.
    Model {
        pub_: bool,
        name: String,
        args: CallArgs,
    },
    /// `assure bronze|silver|gold`.
    Assure {
        grade: String,
    },
    /// `policy attach Name`.
    PolicyAttach {
        name: String,
    },
    /// `test "name": block`.
    Test {
        name: String,
        body: Block,
    },
    /// `operator +(...)` / `simulate operator ...`.
    Operator(Box<OperatorDecl>),
    /// Bridge with mode, name, optional `from "path"`.
    Bridge(Box<BridgeDecl>),
    /// Any soft-keyword suite construct: policy/monitor/worker/event/
    /// subscriber/template/config/args/container/component/collector/
    /// context/protocol/supervise/service/scope... Head shape varies and is
    /// captured; the body is a Block of statements/directives.
    Suite(Box<SuiteDecl>),
    /// `provide name(params) -> type [lifetime singleton]: block` (§5.15).
    Provide(Box<FnDef>, ProvideLifetime),
    /// `equation name(params) [-> T]: math block` (LANGUAGE §5.28).
    Equation(Box<crate::math_ast::EquationDef>),
    /// `theorem name(params): math block` — a proposition elaborated to Lean 4
    /// (LANGUAGE D109). Shares the equation body grammar; see `TheoremDef`.
    Theorem(Box<crate::math_ast::TheoremDef>),
    /// Module-level constant binding or expression statement.
    Stmt(Stmt),
}

/// A generic type parameter with optional trait bounds: `T` or `T: Ord + Eq`.
/// Erased at runtime (§5.29); bounds are declared contracts surfaced to
/// `sema check`, reflection, and docs (they name the traits `T` must satisfy).
#[derive(Debug, Clone)]
pub struct TypeParam {
    pub name: String,
    /// Trait names this parameter is bounded by (`[T: Ord + Eq]` → ["Ord","Eq"]).
    pub bounds: Vec<String>,
}

impl TypeParam {
    /// Render as source (`T` or `T: A + B`) for docs and diagnostics.
    pub fn render(&self) -> String {
        if self.bounds.is_empty() {
            self.name.clone()
        } else {
            format!("{}: {}", self.name, self.bounds.join(" + "))
        }
    }
}

#[derive(Debug, Clone)]
pub struct FnDef {
    pub span: Span,
    pub decorators: Vec<Decorator>,
    pub pub_: bool,
    pub simulate: bool,
    pub stream: bool,
    pub mut_: bool,
    pub name: String,
    /// Generic type parameters `def f[T, U: Ord](...)` — erased at runtime
    /// (§5.29); bounds are declared trait obligations (see `TypeParam`).
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    /// Effect row: `!{model.embed, fs.read("a/**")}`, the explicit pure `!{}`,
    /// the `!{*}` wildcard, or omitted (inferred, fail-closed).
    pub effects: EffectRow,
    pub by: Option<Expr>,
    /// `ported def f(...) from "path"` — the translated-source path. When set,
    /// the effect row is derived from the differential-tested port (INTEROP),
    /// so the row is not authored by hand (`sema check` exempts it, like
    /// `simulate`).
    pub from: Option<String>,
    pub body: Block,
    /// True for signature-only forms (trait/service method sigs).
    pub sig_only: bool,
}

#[derive(Debug, Clone)]
pub struct AgentDecl {
    pub callable: FnDef,
}

#[derive(Debug, Clone)]
pub struct CircuitDecl {
    pub callable: FnDef,
}

#[derive(Debug, Clone)]
pub struct Decorator {
    pub span: Span,
    pub name: Vec<String>,
    pub args: Option<CallArgs>,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub span: Span,
    pub name: String,
    pub ty: Option<Type>,
    pub default: Option<Expr>,
    pub kind: ParamKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    /// Ordinary positional/keyword parameter.
    Normal,
    /// `*args` — collects surplus positionals into a tuple.
    VarArgs,
    /// `**kwargs` — collects surplus keyword arguments into a dict.
    KwArgs,
}

#[derive(Debug, Clone)]
pub struct Effect {
    pub span: Span,
    /// e.g. ["model", "embed"] or ["clock"] or ["ffi", "call"]. The `!{*}`
    /// wildcard is not an entry: it is `EffectRow::Wildcard`, so no path here
    /// can ever be the old single-star sentinel path.
    pub path: Vec<String>,
    /// Effect instance arguments: `fs.read("assets/**")`.
    pub args: Vec<Expr>,
}

#[derive(Debug, Clone)]
pub struct StructDecl {
    pub pub_: bool,
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub traits: Vec<String>,
    pub items: Block,
    pub fields: Vec<FieldDecl>,
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub span: Span,
    pub name: String,
    pub ty: Type,
    pub sem: Option<String>,
    pub where_: Option<Expr>,
    pub coerce_by: Option<Vec<String>>,
    pub default: Option<Expr>,
    /// DI qualifier: `writer: ModelClient named "anomaly_writer"` (§5.15).
    pub named: Option<String>,
    /// Collector channel tail: `loss: f32 mode series retention ring(1_000)`
    /// (§5.16). Legal only on a `collector` field.
    pub collect: Option<CollectorSpec>,
}

/// How often a `provide` function's body runs (LANGUAGE §5.15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvideLifetime {
    /// No `lifetime` clause: every call runs the body, like any function.
    Transient,
    /// `lifetime singleton`: the first call's result is reused for the rest
    /// of the run; a later call with different arguments is an error.
    Singleton,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub pub_: bool,
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub traits: Vec<String>,
    pub variants: Vec<Variant>,
    pub items: Block,
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub span: Span,
    pub name: String,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone)]
pub struct ImplDecl {
    pub trait_name: Option<String>,
    /// `impl Trait for Type:` or `impl Name:`.
    pub for_type: Type,
    pub items: Block,
}

#[derive(Debug, Clone)]
pub struct OperatorDecl {
    pub simulate: bool,
    pub op: String,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub effects: EffectRow,
    pub by: Option<Expr>,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct BridgeDecl {
    pub pub_: bool,
    pub mode: String,
    pub name: String,
    pub from: Option<String>,
    pub items: Block,
}

/// Generic soft-keyword suite: `kw name <head>: body`.
#[derive(Debug, Clone)]
pub struct SuiteDecl {
    pub kw: SuiteKind,
    pub pub_: bool,
    pub name: String,
    /// `on <qualified>` for monitors/subscribers; `at <expr>` for services;
    /// mode ident for bridges — stored as raw head expressions by role.
    pub on: Option<Vec<String>>,
    pub at: Option<Expr>,
    pub body: Block,
}

pub type Block = Vec<Stmt>;

#[derive(Debug, Clone)]
pub struct Stmt {
    pub span: Span,
    pub kind: StmtKind,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Expr(Expr),
    /// `target = expr` where target is a pattern (irrefutable destructure),
    /// name, attribute, or index expression. `mut_` for `mut x = ...`.
    Assign {
        mut_: bool,
        target: AssignTarget,
        ty: Option<Type>,
        value: Expr,
    },
    Return(Option<Expr>),
    Yield(Expr),
    Pass,
    Break,
    Continue,
    If {
        arms: Vec<(Expr, Block)>,
        else_: Option<Block>,
    },
    While {
        cond: Expr,
        body: Block,
    },
    /// `loop until <cond> [max_iters <n>]:` — run the body repeatedly until
    /// `cond` becomes true, bounded by `max_iters` (a do-until: the body runs,
    /// then the condition is checked). The declarative surface for a bounded
    /// agentic loop; the value-returning form is `std.agent_loop.loop_until`.
    LoopUntil {
        cond: Expr,
        max_iters: Option<Expr>,
        body: Block,
    },
    For {
        pattern: Pattern,
        iter: Expr,
        body: Block,
    },
    Match {
        scrutinee: Expr,
        arms: Vec<MatchArm>,
    },
    With {
        /// `with policy(expr):` | `with name = expr:` | `with expr [as x]:`
        head: WithHead,
        body: Block,
    },
    Expect {
        /// `expect <head>:` block, then `except E [as x]:` arms.
        head: ExpectHead,
        body: Block,
        excepts: Vec<ExceptArm>,
    },
    Emit {
        event: Vec<String>,
        args: CallArgs,
    },
    /// Contract clauses, legal in statement position and in decl bodies.
    Require(Expr),
    Ensure(Expr),
    Invariant(Expr),
    Check(Expr),
    /// Bare `sem "..."` doc-descriptor or `sem path = "..."`.
    Sem {
        target: Option<Vec<String>>,
        text: String,
    },
    /// `breakpoint [when expr]`.
    Breakpoint {
        when: Option<Expr>,
    },
    /// Inline `equation:` block; `:=` bindings flow into the enclosing
    /// scope (LANGUAGE §5.28).
    EquationBlock(Vec<crate::math_ast::EqItem>),
    /// Struct-style field declaration inside suite bodies (config/event/
    /// collector fields, protocol transitions parse as directives instead).
    Field(FieldDecl),
    /// Nested function definition inside suite bodies.
    Def(Box<FnDef>),
    /// Raw foreign block inside bridge bodies.
    Foreign {
        lang: String,
        text: String,
    },
    /// Any soft-keyword directive line or sub-suite:
    /// `lane best_effort`, `budget tokens=..., time=...`,
    /// `capture a, b`, `baseline "..."`, `test <expr>`, `on drifted: block`,
    /// `role user: block`, `text f"..."`, `allow effs [except ..] [where e]`,
    /// `expose ...`, `use template t(...)`, `restart kwargs`, `handle x: b`,
    /// `bind T = e`, `state a | b`, transitions, etc.
    Directive {
        name: Directive,
        /// Positional argument expressions (parsed loosely, spans kept).
        args: Vec<Expr>,
        /// `k=v` pairs after or among args.
        kwargs: Vec<(String, Expr)>,
        /// Optional `: block` suite.
        body: Option<Block>,
    },
}

/// One-past the leading callable-signature preamble.  LANGUAGE §5.4 gives
/// contracts two roles: leading clauses are boundary contracts, while clauses
/// after executable code are ordinary, path-local assertions.  Keep this
/// classification centralized so runtime enforcement, assurance, and static
/// checking cannot disagree.
pub fn callable_signature_preamble_len(body: &[Stmt]) -> usize {
    body.iter()
        .take_while(|statement| match &statement.kind {
            StmtKind::Require(_) | StmtKind::Ensure(_) | StmtKind::Check(_) => true,
            StmtKind::Sem { .. } => true,
            StmtKind::Expr(expression) => {
                matches!(&expression.kind, ExprKind::Lit(Lit::Str(_)))
            }
            StmtKind::Directive { name, .. } => name.in_preamble(),
            _ => false,
        })
        .count()
}

pub fn callable_signature_preamble(body: &[Stmt]) -> &[Stmt] {
    &body[..callable_signature_preamble_len(body)]
}

pub fn is_lone_pass_callable_placeholder(body: &[Stmt]) -> bool {
    matches!(
        body,
        [Stmt {
            kind: StmtKind::Pass,
            ..
        }]
    )
}

pub fn has_signature_ensure(body: &[Stmt]) -> bool {
    callable_signature_preamble(body)
        .iter()
        .any(|statement| matches!(statement.kind, StmtKind::Ensure(_)))
}

#[derive(Debug, Clone)]
pub enum AssignTarget {
    Name(String),
    /// Attribute or index path: parsed as expression, validated later.
    Expr(Expr),
    /// Irrefutable destructuring assignment pattern.
    Pattern(Pattern),
}

#[derive(Debug, Clone)]
pub enum WithHead {
    Policy(Expr),
    Bind { name: Vec<String>, value: Expr },
    Expr { value: Expr, as_: Option<String> },
}

#[derive(Debug, Clone)]
pub enum ExpectHead {
    /// `expect name = expr:` — bind on success.
    Bind { name: String, value: Expr },
    /// `expect expr:` (includes semantics(...) predicates).
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub struct ExceptArm {
    pub span: Span,
    pub error: Vec<String>,
    pub as_: Option<String>,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub span: Span,
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    pub span: Span,
    pub kind: PatternKind,
}

#[derive(Debug, Clone)]
pub enum PatternKind {
    Wildcard,
    Literal(Lit),
    /// Regex pattern with named captures: re"^ACH (?P<x>...)$".
    Regex(String),
    /// Binding name (lowercase ident).
    Bind(String),
    /// Enum variant or struct pattern: `Path.Variant(p1, p2)` /
    /// `Type(field=pat, ...)`.
    Ctor {
        path: Vec<String>,
        args: Vec<Pattern>,
        fields: Vec<(String, Pattern)>,
    },
    Tuple(Vec<Pattern>),
    Or(Vec<Pattern>),
}

#[derive(Debug, Clone)]
pub struct Type {
    pub span: Span,
    pub kind: TypeKind,
}

#[derive(Debug, Clone)]
pub enum TypeKind {
    /// `a.b.C[T, U]` — name path plus generic args.
    Named { path: Vec<String>, args: Vec<Type> },
    /// `(T, U)` tuple type.
    Tuple(Vec<Type>),
    /// `A | B` sum type. Nested sums are flattened by typed-IR lowering.
    Union(Vec<Type>),
    /// `(T, U) -> R !{row}` function type.
    Fn {
        params: Vec<Type>,
        ret: Box<Type>,
        effects: EffectRow,
    },
    /// `None` in `Option`-position annotations etc.
    None,
}

impl Type {
    /// Stable source spelling used by schema-bound runtime artifacts.
    pub fn canonical(&self) -> String {
        match &self.kind {
            TypeKind::Named { path, args } => {
                let name = path.join(".");
                if args.is_empty() {
                    name
                } else {
                    format!(
                        "{name}[{}]",
                        args.iter()
                            .map(Type::canonical)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                }
            }
            TypeKind::Tuple(items) => format!(
                "({})",
                items
                    .iter()
                    .map(Type::canonical)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            TypeKind::Union(items) => items
                .iter()
                .map(Type::canonical)
                .collect::<Vec<_>>()
                .join(" | "),
            TypeKind::Fn {
                params,
                ret,
                effects,
            } => {
                let params = params
                    .iter()
                    .map(Type::canonical)
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut rendered = format!("({params}) -> {}", ret.canonical());
                match effects {
                    EffectRow::Inferred => {}
                    EffectRow::Declared(effects) => {
                        rendered.push_str(" !{");
                        rendered.push_str(
                            &effects
                                .iter()
                                .map(|effect| effect.path.join("."))
                                .collect::<Vec<_>>()
                                .join(", "),
                        );
                        rendered.push('}');
                    }
                    // The wildcard renders as it is written; it has no entries
                    // to join, which is exactly why it is not one.
                    EffectRow::Wildcard(_) => rendered.push_str(" !{*}"),
                }
                rendered
            }
            TypeKind::None => "None".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub span: Span,
    pub kind: ExprKind,
}

#[derive(Debug, Clone)]
pub struct CallArgs {
    pub args: Vec<Expr>,
    pub kwargs: Vec<(String, Expr)>,
}

impl CallArgs {
    pub fn empty() -> Self {
        CallArgs {
            args: Vec::new(),
            kwargs: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Lit {
    Int(i64),
    BigInt(String),
    Float(f64),
    /// Quantity literal `250ms` (LANGUAGE §5.55): magnitude in `unit`. It is
    /// sugar for `Quantity(value, "unit")` — equivalently `value * Quantity(1,
    /// "unit")` — and evaluates to the same native quantity value.
    Quantity {
        value: f64,
        unit: String,
    },
    Str(String),
    Bool(bool),
    NoneLit,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Lit(Lit),
    /// Identifier or qualified path segment start; `a.b.c` parses as
    /// nested Attr for uniformity.
    Name(String),
    /// f"..." with alternating literal/expression parts.
    FString(Vec<FStringPart>),
    /// sql"..." template (raw; `validate` wraps it).
    SqlString(String),
    List(Vec<Expr>),
    Tuple(Vec<Expr>),
    /// Dict `{k: v, ...}` or set `{a, b}`.
    Dict(Vec<(Expr, Expr)>),
    Set(Vec<Expr>),
    Attr {
        obj: Box<Expr>,
        name: String,
    },
    Index {
        obj: Box<Expr>,
        index: Box<Expr>,
    },
    /// `obj[start:stop:step]` — any component may be omitted (§3.1). Python-style
    /// slicing over sequences (lists, strings, tuples).
    Slice {
        obj: Box<Expr>,
        start: Option<Box<Expr>>,
        stop: Option<Box<Expr>>,
        step: Option<Box<Expr>>,
    },
    Call {
        func: Box<Expr>,
        args: CallArgs,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// `a ~= b [with k=v, ...]`.
    Sim {
        left: Box<Expr>,
        right: Box<Expr>,
        with: Vec<(String, Expr)>,
    },
    /// `expr |> Collector.field(args)`.
    Tap {
        value: Box<Expr>,
        sink: Box<Expr>,
    },
    /// Postfix `?`.
    Try(Box<Expr>),
    /// `then if cond else else_` — Python-style conditional expression. Lower
    /// precedence than every binary operator, higher than lambda (§3.1).
    Cond {
        then: Box<Expr>,
        cond: Box<Expr>,
        else_: Box<Expr>,
    },
    /// `value is Type` / `value is not Type` — runtime type/trait-conformance
    /// test (§3.9 trait objects). `type_name` is a concrete type or a trait
    /// (the last segment of a dotted `mod.Type`, with `qualified` set); the
    /// result is `bool`.
    Is {
        value: Box<Expr>,
        type_name: String,
        qualified: bool,
        negated: bool,
    },
    /// `x => body` / `(a, b) => body`.
    Lambda {
        params: Vec<Param>,
        body: Box<Expr>,
    },
    /// `parallel xs <op> lambda [reduce init with lambda] [opts]` and
    /// `parallel stream xs map lambda [opts]`. `merge` is the written merge
    /// mode; `opts` holds `limit`/`chunk` (expressions validated at run time)
    /// and `on_error` (a `Name` of `fail_fast`/`collect`/`skip`).
    Parallel {
        stream: bool,
        iterable: Box<Expr>,
        op: String,
        init: Option<Box<Expr>>,
        lambda: Box<Expr>,
        merge: Option<String>,
        opts: Vec<(String, Expr)>,
    },
    /// `parallel [expr for pat in iter if cond]`.
    ParallelComprehension(Box<Expr>),
    /// `[expr for pat in iter if cond]` and dict/set forms.
    Comprehension {
        kind: ComprehensionKind,
        key: Box<Expr>,
        value: Option<Box<Expr>>,
        pattern: Pattern,
        iter: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    /// `spawn call(...)`.
    Spawn(Box<Expr>),
    /// `validate expr: block` — contract-checked template value.
    Validate {
        value: Box<Expr>,
        body: Block,
    },
    /// `semantics("...", args, k=v)` — kept distinct for α accounting.
    Semantics(CallArgs),
    /// `inject Type [named "x"]`.
    Inject {
        ty: Box<Type>,
        named: Option<String>,
    },
    /// `...expr` spread inside a list/set literal or call arguments (§5.29).
    Spread(Box<Expr>),
    /// `obj ~[ query ]` — semantic subscript: select/lookup by meaning through
    /// the semantic pipeline (§5.30). `model.invoke` effect.
    SemIndex {
        obj: Box<Expr>,
        query: Box<Expr>,
    },
}

#[derive(Debug, Clone)]
pub enum ComprehensionKind {
    List,
    Set,
    Dict,
}

#[derive(Debug, Clone)]
pub enum FStringPart {
    Lit(String),
    Expr {
        expr: Box<Expr>,
        /// Optional `{value:.2f}`-style format suffix, kept raw.
        format: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    /// `¬x` — explicit three-valued strong-Kleene negation.
    TruthNot,
    Neg,
    /// `~not x` — semantic (LLM-judged) negation (§5.30).
    SemNot,
    /// Bitwise NOT — `~` is the semantic sigil, so this is spelled `bitnot x`.
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Or,
    And,
    TruthOr,
    TruthAnd,
    TruthXor,
    Implies,
    Iff,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    In,
    NotIn,
    Subset,
    ProperSubset,
    Superset,
    SetUnion,
    SetIntersection,
    SetDifference,
    SymmetricDifference,
    BitOr,
    BitXor,
    BitAnd,
    Shl,
    Shr,
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    /// `**` — exponentiation (§5.29).
    Pow,
    /// `~<` / `~>` / `~<=` / `~>=` — semantic ordering (§5.30).
    SemLt,
    SemGt,
    SemLe,
    SemGe,
    /// `~!=` — semantic inequality.
    SemNe,
    /// `~in` — semantic membership.
    SemIn,
    /// `~+` — semantic combine; `~-` — semantic remove/difference.
    SemAdd,
    SemSub,
    /// `xor` — strict boolean exclusive-or.
    Xor,
    /// `~and` / `~or` / `~xor` — semantic (LLM-judged) logical gates (§5.30).
    SemAnd,
    SemOr,
    SemXor,
}
