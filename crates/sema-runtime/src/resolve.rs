//! Static name resolution for `sema check` (§3.8, D-1).
//!
//! The interpreter resolves a bare name through exactly two places: the chain
//! of lexical frames (`Env`) and the prelude (`prelude::is_prelude_name`).
//! Anything else is a loud `NameError` at run time. This pass mirrors that
//! model before execution so the same mistakes surface from `sema check`:
//!
//! * **undefined names** — a read of a name no enclosing frame binds, the
//!   module does not declare or import, and the prelude does not supply;
//! * **unknown types** — an annotation naming no declared, imported, generic,
//!   or built-in type;
//! * **immutable rebinding** — the runtime's `Env::bind` rule: a plain
//!   `x = e` that reaches a binding some *other* statement froze.
//!
//! # The frame model
//!
//! Frames are created where the runtime creates them: a callable body (params,
//! locals, and — for methods — the receiver's fields plus `self`), a lambda, a
//! comprehension, each `match` arm, `with … as`/`with name = …`, an `expect`
//! body and each `except` arm. `if`/`for`/`while`/`loop until` bodies and
//! `with policy(…)`/`with pipeline(…)` share the enclosing frame.
//!
//! Reads are resolved against every name a frame binds *anywhere* (not flow
//! ordered), so only names no path can bind are reported. Rebinding is
//! flow-sensitive: each frame tracks, per name, the set of statements that may
//! have frozen it, branches merge, a `return` path drops out, and a loop body
//! is walked a second time with its own bindings carried around the back
//! edge — a statement re-running itself is a fresh binding, exactly as the
//! runtime decides by comparing declaration sites.
//!
//! # Deliberately out of scope
//!
//! Directive lines and their sub-blocks (`budget …`, `solve:`, `handle e:`,
//! monitor `on drifted:` reactions, …) belong to per-construct semantics this
//! pass does not model; their contents are neither resolved nor counted as
//! rebinding sites, and every name they mention is treated as possibly bound
//! in the enclosing frame (`solve: var x` really binds `x`). Agent bodies
//! (declarative configuration), bridges (foreign), and equation/theorem math
//! bodies are skipped for the same reason. A qualified type `a.B` and an
//! attribute `x.f` are not names: members are checked where the receiver's
//! type is known (`crate::typecheck`) and where a module surface is known
//! (`crate::check::import_visibility`).

use std::collections::{BTreeMap, BTreeSet};

use sema_core::ast::*;
use sema_core::math_ast::EqItemKind;
use sema_core::span::{SourceMap, Span};

use crate::builtin_types::BUILTIN_TYPES;
use crate::errors::ERROR_KINDS;
use crate::typecheck::Finding;

/// The receiver type inside a trait, `impl`, struct, or enum body.
const SELF_TYPE: &str = "Self";

/// A type declaration's own generic parameters plus `Self`.
fn type_body_params(params: &[TypeParam]) -> BTreeSet<String> {
    params
        .iter()
        .map(|param| param.name.clone())
        .chain(std::iter::once(SELF_TYPE.to_string()))
        .collect()
}

/// Common collection/string operations that are *methods* in Sema. A bare call
/// gets the runtime's method-form fix-it (`Interp::lookup_callee`).
const METHOD_OPS: &[&str] = &[
    "append", "push", "pop", "insert", "remove", "extend", "keys", "values", "items", "get", "map",
    "filter", "reduce", "contains", "sort", "reverse", "add", "union",
];

/// Nearest candidate within a small edit distance — the "did you mean" of
/// every resolution diagnostic. Short names tolerate one edit, longer ones
/// two; ties go to the lexicographically smallest candidate so the hint is
/// stable.
pub(crate) fn did_you_mean<'a>(
    name: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let cap = if name.chars().count() <= 3 { 1 } else { 2 };
    candidates
        .into_iter()
        .filter(|candidate| *candidate != name)
        .filter_map(|candidate| {
            crate::native_registry::bounded_edit_distance(name, candidate, cap)
                .map(|distance| (distance, candidate))
        })
        .min()
        .map(|(_, candidate)| candidate)
}

fn hint(suggestion: Option<&str>) -> String {
    suggestion
        .map(|best| format!(" — did you mean `{best}`?"))
        .unwrap_or_default()
}

/// Resolve one module against what it can see: its own declarations and
/// imports, the prelude, and — for receiver fields of `impl` methods — the
/// struct declarations of every module in view (`in_view`). `full_view` says
/// every module the program imports is in view; otherwise a method on an
/// imported type whose fields are unknown reads its bare names permissively.
pub(crate) fn check_module(
    module: &Module,
    src: &str,
    in_view: &[&Module],
    full_view: bool,
    math_names: &BTreeSet<String>,
) -> Vec<Finding> {
    let mut fields: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for view in in_view {
        for decl in &view.decls {
            if let DeclKind::Struct(value) = &decl.kind {
                fields
                    .entry(value.name.clone())
                    .or_default()
                    .extend(value.fields.iter().map(|field| field.name.clone()));
            }
        }
    }
    let all_fields: BTreeSet<String> = fields.values().flatten().cloned().collect();
    let imported: BTreeSet<String> = module
        .decls
        .iter()
        .filter_map(|decl| match &decl.kind {
            DeclKind::Import {
                names: Some(names), ..
            } => Some(names),
            _ => None,
        })
        .flatten()
        .map(|(name, alias)| alias.clone().unwrap_or_else(|| name.clone()))
        .collect();
    let scope = module_scope(module);
    let mut walker = Walker {
        globals: scope.declared.union(&scope.assigned).cloned().collect(),
        declared: scope.declared,
        types: scope.types,
        imported,
        math_names: math_names.clone(),
        fields,
        all_fields,
        full_view,
        open_body: false,
        rewalk: false,
        handlers: Vec::new(),
        map: SourceMap::new(src),
        frames: Vec::new(),
        type_params: Vec::new(),
        contract: false,
        findings: BTreeSet::new(),
    };
    walker.module(module);
    walker
        .findings
        .into_iter()
        .map(|((start, end), message)| (Span::new(start, end), message))
        .collect()
}

/// What a module binds at top level, before any function runs.
pub(crate) struct ModuleScope {
    /// Declarations and imports: bound by `Env::declare` at load, never frozen.
    pub(crate) declared: BTreeSet<String>,
    /// Names top-level statements assign; frozen at their sites unless `mut`.
    pub(crate) assigned: BTreeSet<String>,
    /// Type names the module declares or imports.
    pub(crate) types: BTreeSet<String>,
}

pub(crate) fn module_scope(module: &Module) -> ModuleScope {
    let mut values = BTreeSet::new();
    let mut assigned = BTreeSet::new();
    let mut types = BTreeSet::new();
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Import {
                module: path,
                names,
                alias,
                ..
            } => match names {
                Some(names) => {
                    for (name, alias) in names {
                        let bound = alias.clone().unwrap_or_else(|| name.clone());
                        values.insert(bound.clone());
                        types.insert(bound);
                    }
                }
                None => {
                    if let Some(bound) = alias.clone().or_else(|| path.last().cloned()) {
                        values.insert(bound);
                    }
                }
            },
            DeclKind::Def(def) | DeclKind::Provide(def, _) => {
                values.insert(def.name.clone());
            }
            DeclKind::Agent(agent) => {
                values.insert(agent.callable.name.clone());
            }
            DeclKind::Circuit(circuit) => {
                values.insert(circuit.callable.name.clone());
            }
            DeclKind::Struct(value) => {
                values.insert(value.name.clone());
                types.insert(value.name.clone());
            }
            DeclKind::Enum(value) => {
                values.insert(value.name.clone());
                types.insert(value.name.clone());
            }
            DeclKind::Trait(value) => {
                values.insert(value.name.clone());
                types.insert(value.name.clone());
            }
            DeclKind::Suite(suite) => {
                values.insert(suite.name.clone());
                types.insert(suite.name.clone());
                // Policy-embedded helpers are module bindings too
                // (`loader::register_suite`).
                if suite.kw == SuiteKind::Policy {
                    for statement in &suite.body {
                        if let StmtKind::Def(def) = &statement.kind {
                            values.insert(def.name.clone());
                        }
                    }
                }
            }
            DeclKind::Model { name, .. } => {
                values.insert(name.clone());
            }
            DeclKind::Bridge(bridge) => {
                values.insert(bridge.name.clone());
            }
            DeclKind::Equation(equation) => {
                values.insert(equation.name.clone());
            }
            DeclKind::Stmt(statement) => {
                frame_bindings(std::slice::from_ref(statement), &mut assigned);
            }
            DeclKind::Impl(_)
            | DeclKind::Theorem(_)
            | DeclKind::Assure { .. }
            | DeclKind::PolicyAttach { .. }
            | DeclKind::Test { .. }
            | DeclKind::Operator(_) => {}
        }
    }
    ModuleScope {
        declared: values,
        assigned,
        types,
    }
}

/// Every name a block binds at its own frame level: assignments, loop and
/// destructuring patterns, nested `def`s, `:=` equation bindings, and every
/// name a directive mentions. Constructs that open a child frame contribute
/// nothing — their bindings are not visible here.
pub(crate) fn frame_bindings(block: &[Stmt], names: &mut BTreeSet<String>) {
    for statement in block {
        match &statement.kind {
            StmtKind::Assign { target, .. } => match target {
                AssignTarget::Name(name) => {
                    names.insert(name.clone());
                }
                AssignTarget::Pattern(pattern) => pattern_names(pattern, names),
                AssignTarget::Expr(_) => {}
            },
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    frame_bindings(body, names);
                }
                if let Some(body) = else_ {
                    frame_bindings(body, names);
                }
            }
            StmtKind::While { body, .. } | StmtKind::LoopUntil { body, .. } => {
                frame_bindings(body, names)
            }
            StmtKind::For { pattern, body, .. } => {
                pattern_names(pattern, names);
                frame_bindings(body, names);
            }
            StmtKind::With { head, body } if shares_frame(head) => frame_bindings(body, names),
            StmtKind::Def(def) => {
                names.insert(def.name.clone());
            }
            StmtKind::EquationBlock(items) => {
                for item in items {
                    if let EqItemKind::Define {
                        name, params: None, ..
                    } = &item.kind
                    {
                        names.insert(name.clone());
                    }
                }
            }
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if executes_in_frame(name) => frame_bindings(body, names),
            // `use tools|context|template <expr>`: the expression is resolved
            // (`Walker::stmt`), so it binds nothing in the frame.
            StmtKind::Directive {
                name: Directive::Use,
                ..
            } => {}
            StmtKind::Directive {
                name: Directive::Solve,
                args,
                body,
                ..
            } => {
                names.extend(solve_names(args, body.as_deref()));
            }
            _ => {}
        }
    }
}

/// Directive blocks whose statements the runtime executes in the enclosing
/// frame: `scope:` and `supervise …:`.
fn executes_in_frame(name: &Directive) -> bool {
    matches!(name, Directive::Scope | Directive::Supervise)
}

/// What a block may bind at its own frame level, by site — the frame state
/// a nested `def` can meet when it runs later. A name with any binding the
/// runtime never freezes (`mut`, a loop variable, a nested `def`) stays
/// free; otherwise it is frozen at every site that binds it. Directive
/// bindings are out of scope here as everywhere in this pass.
fn may_bind(block: &[Stmt]) -> State {
    fn collect(block: &[Stmt], into: &mut State) {
        let add = |into: &mut State, name: &str, bind: Bind| {
            into.entry(name.to_string()).or_default().merge(&bind)
        };
        for statement in block {
            match &statement.kind {
                StmtKind::Assign { mut_, target, .. } => {
                    let mut names = BTreeSet::new();
                    let site = match target {
                        AssignTarget::Name(name) => {
                            names.insert(name.clone());
                            statement.span
                        }
                        AssignTarget::Pattern(pattern) => {
                            pattern_names(pattern, &mut names);
                            pattern.span
                        }
                        AssignTarget::Expr(_) => continue,
                    };
                    for name in names {
                        let bind = if *mut_ {
                            Bind::free()
                        } else {
                            Bind::frozen(site)
                        };
                        add(into, &name, bind);
                    }
                }
                StmtKind::If { arms, else_ } => {
                    for (_, body) in arms {
                        collect(body, into);
                    }
                    if let Some(body) = else_ {
                        collect(body, into);
                    }
                }
                StmtKind::While { body, .. } | StmtKind::LoopUntil { body, .. } => {
                    collect(body, into)
                }
                StmtKind::For { pattern, body, .. } => {
                    let mut names = BTreeSet::new();
                    pattern_names(pattern, &mut names);
                    for name in names {
                        add(into, &name, Bind::free());
                    }
                    collect(body, into);
                }
                StmtKind::With { head, body } if shares_frame(head) => collect(body, into),
                StmtKind::Def(def) => add(into, &def.name, Bind::free()),
                StmtKind::EquationBlock(items) => {
                    for item in items {
                        if let EqItemKind::Define {
                            name, params: None, ..
                        } = &item.kind
                        {
                            add(into, name, Bind::frozen(item.span));
                        }
                    }
                }
                StmtKind::Directive {
                    name,
                    body: Some(body),
                    ..
                } if executes_in_frame(name) => collect(body, into),
                _ => {}
            }
        }
    }
    let mut state = State::new();
    collect(block, &mut state);
    for bind in state.values_mut() {
        if bind.free {
            bind.frozen.clear();
        }
    }
    state
}

/// Only solver output bindings escape its declarative block.
fn solve_names(args: &[Expr], body: Option<&[Stmt]>) -> BTreeSet<String> {
    if args
        .iter()
        .any(|e| matches!(&e.kind, ExprKind::Name(n) if n == "all"))
    {
        return BTreeSet::from(["solutions".to_string()]);
    }
    body.into_iter()
        .flatten()
        .filter_map(|s| match &s.kind {
            StmtKind::Directive {
                name: Directive::Var,
                args,
                ..
            } => match args.first().map(|e| &e.kind) {
                Some(ExprKind::Binary {
                    op: BinOp::In,
                    left,
                    ..
                }) => match &left.kind {
                    ExprKind::Name(name) => Some(name.clone()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn pattern_names(pattern: &Pattern, names: &mut BTreeSet<String>) {
    match &pattern.kind {
        PatternKind::Bind(name) => {
            names.insert(name.clone());
        }
        PatternKind::Regex(source) => names.extend(regex_captures(source)),
        PatternKind::Ctor { args, fields, .. } => {
            for argument in args {
                pattern_names(argument, names);
            }
            for (_, field) in fields {
                pattern_names(field, names);
            }
        }
        PatternKind::Tuple(items) | PatternKind::Or(items) => {
            for item in items {
                pattern_names(item, names);
            }
        }
        PatternKind::Wildcard | PatternKind::Literal(_) => {}
    }
}

/// The named groups of a regex pattern (`(?P<name>…)`), which a `case re"…"`
/// arm binds.
fn regex_captures(source: &str) -> Vec<String> {
    match crate::rex::compile(source) {
        Ok(regex) => regex
            .capture_types()
            .into_iter()
            .map(|(name, _)| name)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// `with policy(…)` and `with pipeline(…)` run their body in the enclosing
/// frame (`Interp::exec_with`); every other `with` opens a child frame.
pub(crate) fn shares_frame(head: &WithHead) -> bool {
    match head {
        WithHead::Policy(_) => true,
        WithHead::Expr { value, as_: None } => matches!(
            &value.kind,
            ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(name) if name == "pipeline")
        ),
        _ => false,
    }
}

/// The possible binding states of one name in one frame, merged over every
/// path that reaches the current program point.
#[derive(Clone, Default)]
struct Bind {
    /// Declaration sites of the immutable bindings it may hold.
    frozen: BTreeSet<(u32, u32)>,
    /// Whether it may hold a binding the runtime never freezes (`mut`, a
    /// parameter, a loop/pattern variable, a declaration).
    free: bool,
}

impl Bind {
    fn free() -> Self {
        Bind {
            frozen: BTreeSet::new(),
            free: true,
        }
    }

    fn frozen(site: Span) -> Self {
        Bind {
            frozen: BTreeSet::from([(site.start, site.end)]),
            free: false,
        }
    }

    fn merge(&mut self, other: &Bind) {
        self.frozen.extend(other.frozen.iter().copied());
        self.free |= other.free;
    }
}

type State = BTreeMap<String, Bind>;

fn merge_states(states: impl IntoIterator<Item = State>) -> Option<State> {
    let mut merged: Option<State> = None;
    for state in states {
        match &mut merged {
            None => merged = Some(state),
            Some(into) => {
                for (name, bind) in state {
                    into.entry(name).or_default().merge(&bind);
                }
            }
        }
    }
    merged
}

struct Frame {
    /// Everything the frame binds anywhere, for reads.
    names: BTreeSet<String>,
    /// Flow state at the current program point, for rebinding.
    state: State,
    /// What the frame's block may bind anywhere, by site (`may_bind`): the
    /// state a nested `def` running later can meet.
    may: State,
    /// A method frame whose receiver's fields are out of view (single-file
    /// check of an `impl`/trait default on an imported type): any bare name
    /// may be a field, so reads through it are not reported.
    open: bool,
}

impl Frame {
    /// A frame binding `names`, with `free` declared (never frozen).
    fn new(names: BTreeSet<String>, free: &BTreeSet<String>) -> Self {
        Frame {
            names,
            state: free
                .iter()
                .map(|name| (name.clone(), Bind::free()))
                .collect(),
            may: State::new(),
            open: false,
        }
    }
}

/// Whether control can fall out of the end of a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flow {
    Falls,
    Returns,
}

struct Walker {
    /// Every module-level value name (declared or assigned at top level).
    globals: BTreeSet<String>,
    /// Module-level names bound by declaration (never frozen).
    declared: BTreeSet<String>,
    types: BTreeSet<String>,
    /// Names the module imports by `from … import N` (values and types).
    imported: BTreeSet<String>,
    math_names: BTreeSet<String>,
    fields: BTreeMap<String, Vec<String>>,
    all_fields: BTreeSet<String>,
    /// Every module the program imports is in view, so receiver fields are
    /// complete (`check::imports_out_of_view`).
    full_view: bool,
    /// The next callable body opens an `open` frame (see `Frame::open`).
    open_body: bool,
    /// Inside the second pass of some enclosing loop: nested loops walk
    /// their body once (see `repeat`).
    rewalk: bool,
    /// Open `expect` bodies: the expect frame's index and the states an
    /// exception may leave it in, collected before each statement.
    handlers: Vec<(usize, Vec<State>)>,
    map: SourceMap,
    frames: Vec<Frame>,
    type_params: Vec<BTreeSet<String>>,
    /// Inside a contract clause, where `result`/`prompt` are bound.
    contract: bool,
    findings: BTreeSet<((u32, u32), String)>,
}

impl Walker {
    fn report(&mut self, span: Span, message: String) {
        self.findings.insert(((span.start, span.end), message));
    }

    fn line(&self, site: (u32, u32)) -> u32 {
        self.map.locate(site.0).0
    }

    // ---- module ------------------------------------------------------

    fn module(&mut self, module: &Module) {
        // A top-level name is one binding: a declaration (or import) and a
        // module-level assignment of the same name would silently replace
        // one with the other at load (`visibility::surface`).
        for collision in crate::visibility::surface(module).collisions {
            let line = self.line((collision.declaration.start, collision.declaration.end));
            self.report(collision.binding, collision.message(line));
        }
        // The module frame: declarations and imports are `declare`d (never
        // frozen) before anything runs; top-level statements then run in
        // order, freezing what they bind, which the walk below records.
        let names = self.globals.clone();
        let declared = self.declared.clone();
        self.frames.push(Frame::new(names, &declared));
        let top: Vec<&Stmt> = module
            .decls
            .iter()
            .filter_map(|decl| match &decl.kind {
                DeclKind::Stmt(statement) => Some(statement),
                _ => None,
            })
            .collect();
        for statement in top {
            self.stmt(statement);
        }
        for decl in &module.decls {
            self.decl(decl);
        }
        self.frames.pop();
    }

    fn decl(&mut self, decl: &Decl) {
        match &decl.kind {
            DeclKind::Def(def) | DeclKind::Provide(def, _) => self.callable(def, &[]),
            DeclKind::Circuit(circuit) => self.callable(&circuit.callable, &[]),
            DeclKind::Agent(agent) => self.callable(&agent.callable, &[]),
            DeclKind::Struct(value) => self.struct_decl(value),
            DeclKind::Enum(value) => self.enum_decl(value),
            DeclKind::Trait(value) => {
                let implicit: Vec<String> = std::iter::once("self".to_string())
                    .chain(self.all_fields.iter().cloned())
                    .collect();
                self.type_params
                    .push(BTreeSet::from([SELF_TYPE.to_string()]));
                for statement in &value.body {
                    if let StmtKind::Def(def) = &statement.kind {
                        // A default method reads the fields of whichever type
                        // conforms; with a module out of view those may be
                        // fields this pass cannot see.
                        self.open_body = !self.full_view;
                        self.callable(def, &implicit);
                    }
                }
                self.type_params.pop();
            }
            DeclKind::Impl(value) => {
                let (owner, qualified) = match &value.for_type.kind {
                    TypeKind::Named { path, .. } => {
                        (path.last().cloned().unwrap_or_default(), path.len() > 1)
                    }
                    _ => (String::new(), false),
                };
                // An `impl` on a type imported from a module out of view
                // (single-file check): its fields are unknown here.
                let out_of_view = !self.full_view
                    && !self.fields.contains_key(&owner)
                    && (qualified || self.imported.contains(&owner));
                let mut params: BTreeSet<String> = match &value.for_type.kind {
                    TypeKind::Named { args, .. } => args
                        .iter()
                        .filter_map(|argument| match &argument.kind {
                            TypeKind::Named { path, args }
                                if path.len() == 1 && args.is_empty() =>
                            {
                                Some(path[0].clone())
                            }
                            _ => None,
                        })
                        .collect(),
                    _ => BTreeSet::new(),
                };
                params.insert(SELF_TYPE.to_string());
                self.type_params.push(params);
                self.check_type(&value.for_type);
                let implicit: Vec<String> = std::iter::once("self".to_string())
                    .chain(self.fields.get(&owner).cloned().unwrap_or_default())
                    .collect();
                for statement in &value.items {
                    if let StmtKind::Def(def) = &statement.kind {
                        self.open_body = out_of_view;
                        self.callable(def, &implicit);
                    }
                }
                self.type_params.pop();
            }
            DeclKind::Operator(operator) => {
                for param in &operator.params {
                    if let Some(ty) = &param.ty {
                        self.check_type(ty);
                    }
                }
                if let Some(ret) = &operator.ret {
                    self.check_type(ret);
                }
                self.body(&operator.params, &[], &operator.body);
            }
            DeclKind::Suite(suite) => self.suite(suite),
            DeclKind::Test { body, .. } => self.body(&[], &[], body),
            DeclKind::Bridge(bridge) => {
                for item in &bridge.items {
                    match &item.kind {
                        StmtKind::Def(def) => self.callable(def, &[]),
                        StmtKind::Directive {
                            name: Directive::Expose,
                            body: Some(body),
                            ..
                        } => {
                            for item in body {
                                if let StmtKind::Def(def) = &item.kind {
                                    self.callable(def, &[]);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            DeclKind::Equation(def) => {
                for param in &def.params {
                    if let Some(ty) = &param.ty {
                        self.check_type(ty);
                    }
                }
                if let Some(ret) = &def.ret {
                    self.check_type(ret);
                }
                self.child(
                    def.params.iter().map(|param| param.name.clone()).collect(),
                    &[],
                    |walker| {
                        for param in &def.params {
                            if let Some(default) = &param.default {
                                walker.expr(default);
                            }
                        }
                    },
                );
                let variables = def.params.iter().map(|param| param.name.clone()).collect();
                self.math_items(&def.body, variables);
            }
            DeclKind::Import { .. }
            | DeclKind::Model { .. }
            | DeclKind::Assure { .. }
            | DeclKind::PolicyAttach { .. }
            | DeclKind::Theorem(_)
            | DeclKind::Stmt(_) => {}
        }
    }

    fn suite(&mut self, suite: &SuiteDecl) {
        if suite.kw == SuiteKind::Template {
            let params = suite
                .body
                .iter()
                .find_map(|s| match &s.kind {
                    StmtKind::Def(def) if def.name == "__head" => Some(def.params.as_slice()),
                    _ => None,
                })
                .unwrap_or(&[]);
            let free: BTreeSet<String> = params.iter().map(|p| p.name.clone()).collect();
            let mut names = free.clone();
            frame_bindings(&suite.body, &mut names);
            for statement in &suite.body {
                if let StmtKind::Directive {
                    name: Directive::Role,
                    body: Some(body),
                    ..
                } = &statement.kind
                {
                    frame_bindings(body, &mut names);
                }
            }
            names.remove("__head");
            self.frames.push(Frame::new(names, &free));
            for param in params {
                if let Some(ty) = &param.ty {
                    self.check_type(ty);
                }
                if let Some(default) = &param.default {
                    self.expr(default);
                }
            }
            for stmt in &suite.body {
                if !matches!(&stmt.kind, StmtKind::Def(def) if def.name == "__head") {
                    self.stmt(stmt);
                }
            }
            self.frames.pop();
            return;
        }
        // `service … at endpoints.<name>` names a configured endpoint
        // symbolically (`service::build_service_info` validates its shape);
        // it is never evaluated, so it is not a value expression.
        let mut implicit = vec!["self".to_string()];
        for statement in &suite.body {
            if let StmtKind::Field(field) = &statement.kind {
                self.check_type(&field.ty);
                implicit.push(field.name.clone());
            }
            if suite.kw == SuiteKind::Component {
                if let StmtKind::Directive {
                    name: Directive::Inject,
                    body: Some(body),
                    ..
                } = &statement.kind
                {
                    for statement in body {
                        if let StmtKind::Field(field) = &statement.kind {
                            self.check_type(&field.ty);
                            implicit.push(field.name.clone());
                        }
                    }
                }
            }
        }
        for statement in &suite.body {
            match &statement.kind {
                StmtKind::Def(def) => self.callable(def, &implicit),
                // A subscriber's `handle <event>:` runs in a child of the
                // module frame with the payload bound (`Interp::exec_emit`).
                StmtKind::Directive {
                    name: Directive::Handle,
                    args,
                    body: Some(body),
                    ..
                } if suite.kw == SuiteKind::Subscriber => {
                    let bound = match args.first().map(|arg| &arg.kind) {
                        Some(ExprKind::Name(name)) => name.clone(),
                        _ => "event".to_string(),
                    };
                    self.child(vec![bound], body, |_| {});
                }
                // A monitor's `on drifted:` / `on undecided:` reaction runs in
                // the module frame (`Interp::run_monitor_reaction`): only
                // module-level names are in scope, not the monitored call's.
                StmtKind::Directive {
                    name: Directive::On,
                    body: Some(body),
                    ..
                } if suite.kw == SuiteKind::Monitor => self.child(Vec::new(), body, |_| {}),
                StmtKind::Directive {
                    name: Directive::Slot,
                    kwargs,
                    ..
                } if suite.kw == SuiteKind::Context => {
                    for (_, value) in kwargs {
                        self.expr(value);
                    }
                }
                StmtKind::Directive {
                    name: Directive::Transition,
                    body: Some(body),
                    ..
                } if suite.kw == SuiteKind::Context => {
                    let params = body
                        .iter()
                        .find_map(|statement| match &statement.kind {
                            StmtKind::Def(head) if head.name == "__head" => {
                                Some(head.params.as_slice())
                            }
                            _ => None,
                        })
                        .unwrap_or(&[]);
                    let names = std::iter::once("self".to_string())
                        .chain(params.iter().map(|param| param.name.clone()))
                        .collect();
                    self.child(names, &[], |walker| {
                        for param in params {
                            if let Some(ty) = &param.ty { walker.check_type(ty); }
                            if let Some(default) = &param.default { walker.expr(default); }
                        }
                        for statement in body {
                            if !matches!(&statement.kind, StmtKind::Def(head) if head.name == "__head") { walker.stmt(statement); }
                        }
                    });
                }
                _ => {}
            }
        }
    }

    fn struct_decl(&mut self, value: &StructDecl) {
        self.type_params.push(type_body_params(&value.type_params));
        let field_names: Vec<String> = value
            .fields
            .iter()
            .map(|field| field.name.clone())
            .collect();
        let implicit: Vec<String> = ["self".to_string(), "value".to_string()]
            .into_iter()
            .chain(field_names.iter().cloned())
            .collect();
        for field in &value.fields {
            self.check_type(&field.ty);
        }
        self.with_frame(&implicit, |walker| {
            for field in &value.fields {
                if let Some(default) = &field.default {
                    walker.expr(default);
                }
                if let Some(predicate) = &field.where_ {
                    walker.expr(predicate);
                }
            }
            walker.item_contracts(&value.items);
        });
        let method_scope: Vec<String> = std::iter::once("self".to_string())
            .chain(field_names)
            .collect();
        for statement in &value.items {
            if let StmtKind::Def(def) = &statement.kind {
                self.callable(def, &method_scope);
            }
        }
        self.type_params.pop();
    }

    fn enum_decl(&mut self, value: &EnumDecl) {
        self.type_params.push(type_body_params(&value.type_params));
        for variant in &value.variants {
            for param in &variant.params {
                if let Some(ty) = &param.ty {
                    self.check_type(ty);
                }
                if let Some(default) = &param.default {
                    self.expr(default);
                }
            }
        }
        let implicit = ["self".to_string()];
        self.with_frame(&implicit, |walker| walker.item_contracts(&value.items));
        for statement in &value.items {
            if let StmtKind::Def(def) = &statement.kind {
                self.callable(def, &implicit);
            }
        }
        self.type_params.pop();
    }

    /// Contract clauses in a type body (`invariant …`), read with the
    /// receiver's names in scope.
    fn item_contracts(&mut self, items: &[Stmt]) {
        for statement in items {
            match &statement.kind {
                StmtKind::Invariant(e)
                | StmtKind::Require(e)
                | StmtKind::Ensure(e)
                | StmtKind::Check(e) => {
                    self.contract = true;
                    self.expr(e);
                    self.contract = false;
                }
                _ => {}
            }
        }
    }

    fn with_frame(&mut self, implicit: &[String], walk: impl FnOnce(&mut Self)) {
        let names: BTreeSet<String> = implicit.iter().cloned().collect();
        self.frames.push(Frame::new(names.clone(), &names));
        walk(self);
        self.frames.pop();
    }

    // ---- callables ---------------------------------------------------

    fn signature_types(&mut self, def: &FnDef) {
        for param in &def.params {
            if let Some(ty) = &param.ty {
                self.check_type(ty);
            }
        }
        if let Some(ret) = &def.ret {
            self.check_type(ret);
        }
    }

    /// A callable: its decorator arguments (evaluated where it is defined),
    /// its own generic parameters, signature types, and body in a fresh frame
    /// binding `implicit` (a method's receiver and fields).
    fn callable(&mut self, def: &FnDef, implicit: &[String]) {
        let open = std::mem::take(&mut self.open_body);
        for decorator in &def.decorators {
            let symbolic = matches!(decorator.name.as_slice(), [name]
                if crate::decorator::SYMBOLIC_DECORATORS.contains(&name.as_str()));
            if let (Some(args), false) = (&decorator.args, symbolic) {
                self.call_args(args);
            }
        }
        self.type_params.push(
            def.type_params
                .iter()
                .map(|param| param.name.clone())
                .collect(),
        );
        self.signature_types(def);
        self.open_body = open;
        self.body(&def.params, implicit, &def.body);
        self.type_params.pop();
    }

    fn body(&mut self, params: &[Param], implicit: &[String], body: &[Stmt]) {
        let mut free: BTreeSet<String> = implicit.iter().cloned().collect();
        free.extend(params.iter().map(|param| param.name.clone()));
        let mut names = free.clone();
        frame_bindings(body, &mut names);
        let mut frame = Frame::new(names, &free);
        frame.may = may_bind(body);
        frame.open = std::mem::take(&mut self.open_body);
        self.frames.push(frame);
        for param in params {
            if let Some(default) = &param.default {
                self.expr(default);
            }
        }
        self.block(body);
        self.frames.pop();
    }

    // ---- statements --------------------------------------------------

    fn block(&mut self, block: &[Stmt]) -> Flow {
        for statement in block {
            if self.stmt(statement) == Flow::Returns {
                return Flow::Returns;
            }
        }
        Flow::Falls
    }

    fn state(&mut self) -> &mut State {
        &mut self
            .frames
            .last_mut()
            .expect("a frame is always open")
            .state
    }

    fn snapshot(&self) -> State {
        self.frames
            .last()
            .expect("a frame is always open")
            .state
            .clone()
    }

    fn math_items(
        &mut self,
        items: &[sema_core::math_ast::EqItem],
        mut variables: BTreeSet<String>,
    ) {
        let mut functions = self.math_names.clone();
        functions.extend(items.iter().filter_map(|item| match &item.kind {
            EqItemKind::Define {
                name,
                params: Some(_),
                ..
            } => Some(name.clone()),
            _ => None,
        }));
        for item in items {
            match &item.kind {
                EqItemKind::Define {
                    name,
                    params: Some(params),
                    expr,
                } => {
                    for param in params {
                        if let Some(ty) = &param.ty {
                            self.check_type(ty);
                        }
                    }
                    let bound: Vec<String> =
                        params.iter().map(|param| param.name.clone()).collect();
                    self.math_expr(expr, &variables, &functions, &bound);
                    functions.insert(name.clone());
                }
                EqItemKind::Define {
                    name,
                    params: None,
                    expr,
                } => {
                    self.math_expr(expr, &variables, &functions, &[]);
                    variables.insert(name.clone());
                }
                EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
                    self.math_expr(expr, &variables, &functions, &[])
                }
            }
        }
    }

    fn math_expr(
        &mut self,
        expr: &sema_core::math_ast::MathExpr,
        variables: &BTreeSet<String>,
        functions: &BTreeSet<String>,
        bound: &[String],
    ) {
        use sema_core::math_ast::NameRole;
        sema_core::math_ast::visit_names(expr, bound, &mut |name, span, bound, role| {
            let native = match role {
                NameRole::Call => {
                    crate::native_registry::equation_member(name).is_some()
                        || sema_math::scientific_unary(name).is_some()
                        || matches!(
                            name,
                            "min"
                                | "max"
                                | "prove_identity"
                                | "sym"
                                | "diff"
                                | "partial"
                                | "expand"
                                | "factor"
                                | "subst"
                                | "Fix"
                                | "Reals"
                                | "R"
                        )
                }
                NameRole::Compose => sema_math::scientific_unary(name).is_some(),
                NameRole::Value => false,
            };
            if !bound
                && !variables.contains(name)
                && !functions.contains(name)
                && !sema_math::is_constant_name(name)
                && !native
                && (self.full_view || !self.imported.contains(name))
            {
                self.report(
                    span,
                    format!(
                        "undefined mathematical name `{name}`; quote symbolic variables as strings"
                    ),
                );
            }
        });
    }

    fn stmt(&mut self, statement: &Stmt) -> Flow {
        // An exception can leave an open `expect` body before any statement.
        let frames = &self.frames;
        for (index, states) in &mut self.handlers {
            if let Some(frame) = frames.get(*index) {
                states.push(frame.state.clone());
            }
        }
        match &statement.kind {
            StmtKind::Expr(e) | StmtKind::Yield(e) => self.expr(e),
            StmtKind::Assign {
                mut_,
                target,
                ty,
                value,
            } => {
                self.expr(value);
                if let Some(ty) = ty {
                    self.check_type(ty);
                }
                match target {
                    AssignTarget::Name(name) => self.bind(name, statement.span, *mut_),
                    AssignTarget::Pattern(pattern) => {
                        let mut names = BTreeSet::new();
                        pattern_names(pattern, &mut names);
                        for name in names {
                            self.bind(&name, pattern.span, *mut_);
                        }
                    }
                    AssignTarget::Expr(target) => self.expr(target),
                }
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
                return Flow::Returns;
            }
            StmtKind::Pass | StmtKind::Break | StmtKind::Continue => {}
            StmtKind::If { arms, else_ } => {
                let before = self.snapshot();
                let mut outs = Vec::new();
                for (cond, body) in arms {
                    self.expr(cond);
                    *self.state() = before.clone();
                    if self.block(body) == Flow::Falls {
                        outs.push(self.snapshot());
                    }
                }
                match else_ {
                    Some(body) => {
                        *self.state() = before.clone();
                        if self.block(body) == Flow::Falls {
                            outs.push(self.snapshot());
                        }
                    }
                    None => outs.push(before.clone()),
                }
                match merge_states(outs) {
                    Some(merged) => *self.state() = merged,
                    None => {
                        *self.state() = before;
                        return Flow::Returns;
                    }
                }
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.repeat(None, body);
            }
            StmtKind::LoopUntil {
                cond,
                max_iters,
                body,
            } => {
                if let Some(max) = max_iters {
                    self.expr(max);
                }
                self.repeat(None, body);
                self.expr(cond);
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                self.expr(iter);
                self.repeat(Some(pattern), body);
            }
            StmtKind::Match { scrutinee, arms } => {
                self.expr(scrutinee);
                for arm in arms {
                    let mut bound = BTreeSet::new();
                    pattern_names(&arm.pattern, &mut bound);
                    self.child(bound.into_iter().collect(), &arm.body, |walker| {
                        if let Some(guard) = &arm.guard {
                            walker.expr(guard);
                        }
                    });
                }
            }
            StmtKind::With { head, body } => {
                if shares_frame(head) {
                    if let WithHead::Policy(e) | WithHead::Expr { value: e, .. } = head {
                        self.with_head(e);
                    }
                    return self.block(body);
                }
                let bound = match head {
                    WithHead::Policy(_) => Vec::new(),
                    WithHead::Bind { name, value } => {
                        self.expr(value);
                        vec![name.last().cloned().unwrap_or_else(|| "it".to_string())]
                    }
                    WithHead::Expr { value, as_ } => {
                        self.with_head(value);
                        as_.iter().cloned().collect()
                    }
                };
                self.child(bound, body, |_| {});
            }
            StmtKind::Expect {
                head,
                body,
                excepts,
            } => self.expect(head, body, excepts),
            StmtKind::Emit { args, .. } => self.call_args(args),
            // `ensure total` is an interpreted claim, not an expression (D129).
            StmtKind::Ensure(e) if crate::totality::is_total_claim(e) => {}
            StmtKind::Require(e)
            | StmtKind::Ensure(e)
            | StmtKind::Invariant(e)
            | StmtKind::Check(e) => {
                self.contract = true;
                self.expr(e);
                self.contract = false;
            }
            StmtKind::Breakpoint { when } => {
                if let Some(when) = when {
                    self.expr(when);
                }
            }
            StmtKind::Def(def) => {
                // `ctx.env.declare`: a fresh local in this frame, never frozen.
                self.declare(&def.name);
                self.nested_callable(def);
            }
            StmtKind::Field(field) => self.check_type(&field.ty),
            StmtKind::Directive {
                name: Directive::Solve,
                args,
                body: Some(body),
                ..
            } => {
                let variables = solve_names(&[], Some(body));
                for item in body {
                    if let StmtKind::Directive {
                        name: Directive::Var,
                        args,
                        ..
                    } = &item.kind
                    {
                        if let Some(Expr {
                            kind: ExprKind::Binary { right, .. },
                            ..
                        }) = args.first()
                        {
                            self.expr(right);
                        }
                    }
                }
                self.child(variables.into_iter().collect(), &[], |walker| {
                    for item in body {
                        if let StmtKind::Directive {
                            name: Directive::Constraint,
                            args,
                            ..
                        } = &item.kind
                        {
                            for expr in args {
                                walker.expr(expr);
                            }
                        }
                    }
                });
                for name in solve_names(args, Some(body)) {
                    self.bind(&name, statement.span, false);
                }
            }
            StmtKind::Directive {
                name: Directive::Text,
                args,
                ..
            } => {
                for expr in args {
                    self.expr(expr);
                }
            }
            StmtKind::Directive {
                name: Directive::Role,
                body: Some(body),
                ..
            } => {
                self.block(body);
            }
            StmtKind::Directive {
                name: Directive::Replace,
                kwargs,
                ..
            } => {
                for (_, expr) in kwargs {
                    self.expr(expr);
                }
            }
            StmtKind::Directive {
                name,
                body: Some(body),
                ..
            } if executes_in_frame(name) => self.executable_directive(name, body),
            // `use tools [...]` / `use context Ctx.t(...)` / `use template
            // t(...)`: the word after `use` names the binding kind; the
            // expression after it is evaluated by the simulate/agent call.
            StmtKind::Directive {
                name: Directive::Use,
                args,
                ..
            } => {
                for value in args.iter().skip(1) {
                    self.expr(value);
                }
            }
            // `name := expr` flows out into the frame as an immutable binding
            // (`Interp::run_equation_block`, §3.8); the math itself is not
            // resolved here.
            StmtKind::EquationBlock(items) => {
                let variables = self
                    .frames
                    .iter()
                    .flat_map(|frame| frame.state.keys().cloned())
                    .collect();
                self.math_items(items, variables);
                for item in items {
                    if let EqItemKind::Define {
                        name, params: None, ..
                    } = &item.kind
                    {
                        self.bind(name, item.span, false);
                    }
                }
            }
            StmtKind::Sem { .. } | StmtKind::Foreign { .. } | StmtKind::Directive { .. } => {}
        }
        Flow::Falls
    }

    /// The body of a `scope:` or `supervise …:` block: ordinary statements the
    /// runtime executes in the enclosing frame (`Interp::exec_directive`,
    /// `exec_supervise`), plus — for `supervise` — the clauses it evaluates:
    /// `restart` arguments, the `fallback` value, and the `heal` gates.
    fn executable_directive(&mut self, name: &Directive, body: &[Stmt]) {
        if *name == Directive::Scope {
            self.block(body);
            return;
        }
        for statement in body {
            match &statement.kind {
                StmtKind::Directive {
                    name: Directive::Restart | Directive::Fallback,
                    args,
                    kwargs,
                    ..
                } => {
                    for value in args.iter().chain(kwargs.iter().map(|(_, value)| value)) {
                        self.expr(value);
                    }
                }
                StmtKind::Directive {
                    name: Directive::Heal,
                    body: Some(gates),
                    ..
                } => {
                    for gate in gates {
                        self.stmt(gate);
                    }
                }
                _ => {
                    self.stmt(statement);
                }
            }
        }
    }

    /// The value of a `with` head. `meter`, `budget(…)` and `pipeline(…)` are
    /// forms `Interp::exec_with` recognises by spelling, not names it looks
    /// up; only their arguments are expressions.
    fn with_head(&mut self, value: &Expr) {
        match &value.kind {
            ExprKind::Name(name) if name == "meter" => {}
            ExprKind::Call { func, args } if matches!(&func.kind, ExprKind::Name(name) if name == "budget" || name == "pipeline") => {
                self.call_args(args)
            }
            _ => self.expr(value),
        }
    }

    /// A loop body: walked once from the entry state, then again with its own
    /// bindings carried around the back edge, so a binding one iteration makes
    /// meets a *different* statement rebinding it in the next.
    ///
    /// Inside an enclosing loop's second pass, a nested loop walks its body
    /// once: its entry state only grew, so the back-edge rebinds its own
    /// second pass would find were already reported by the enclosing first
    /// pass. That keeps nested loops linear in depth instead of `2^depth`.
    fn repeat(&mut self, pattern: Option<&Pattern>, body: &[Stmt]) {
        let before = self.snapshot();
        let mut carried = before.clone();
        let outer = self.rewalk;
        let passes = if outer { 1 } else { 2 };
        for pass in 0..passes {
            self.rewalk = outer || pass == 1;
            *self.state() = carried.clone();
            if let Some(pattern) = pattern {
                let mut names = BTreeSet::new();
                pattern_names(pattern, &mut names);
                for name in names {
                    self.declare(&name);
                }
            }
            let after = match self.block(body) {
                Flow::Falls => self.snapshot(),
                Flow::Returns => carried.clone(),
            };
            carried = merge_states([before.clone(), after]).expect("two states");
        }
        self.rewalk = outer;
        *self.state() = carried;
    }

    fn expect(&mut self, head: &ExpectHead, body: &[Stmt], excepts: &[ExceptArm]) {
        let mut bound = BTreeSet::new();
        if let ExpectHead::Bind { name, .. } = head {
            bound.insert(name.clone());
        }
        let mut names = bound.clone();
        frame_bindings(body, &mut names);
        let mut frame = Frame::new(names, &bound);
        frame.may = may_bind(body);
        self.frames.push(frame);
        match head {
            ExpectHead::Bind { value, .. } | ExpectHead::Expr(value) => self.expr(value),
        }
        // An `except` arm runs after the body failed before one of its
        // statements — never from the body's exit state, which is reached
        // only when nothing failed (`stmt` collects these states).
        let entry = self.snapshot();
        self.handlers.push((self.frames.len() - 1, vec![entry]));
        self.block(body);
        let (_, states) = self.handlers.pop().expect("pushed above");
        let handler = merge_states(states).expect("the entry state");
        for arm in excepts {
            *self.state() = handler.clone();
            self.child(arm.as_.iter().cloned().collect(), &arm.body, |_| {});
        }
        self.frames.pop();
    }

    /// A nested `def` runs when called — after any binding its enclosing
    /// frames may still make — so its body meets each enclosing frame's state
    /// widened by what that frame may bind later (`Frame::may`). Open
    /// `expect` bodies do not see its statements: it does not run there.
    fn nested_callable(&mut self, def: &FnDef) {
        let saved: Vec<State> = self
            .frames
            .iter()
            .map(|frame| frame.state.clone())
            .collect();
        let handlers = std::mem::take(&mut self.handlers);
        for index in 0..self.frames.len() {
            let later: Vec<(String, Bind)> = self.frames[index]
                .may
                .iter()
                .filter(|(name, _)| !saved.iter().any(|state| state.contains_key(*name)))
                .map(|(name, bind)| (name.clone(), bind.clone()))
                .collect();
            self.frames[index].state.extend(later);
        }
        self.callable(def, &[]);
        for (frame, state) in self.frames.iter_mut().zip(saved) {
            frame.state = state;
        }
        self.handlers = handlers;
    }

    /// A child frame binding `bound` (declared, never frozen) around `body`;
    /// `prelude` runs inside it before the body.
    fn child(&mut self, bound: Vec<String>, body: &[Stmt], prelude: impl FnOnce(&mut Self)) {
        let bound: BTreeSet<String> = bound.into_iter().collect();
        let mut names = bound.clone();
        frame_bindings(body, &mut names);
        let mut frame = Frame::new(names, &bound);
        frame.may = may_bind(body);
        self.frames.push(frame);
        prelude(self);
        self.block(body);
        self.frames.pop();
    }

    /// `Env::declare`: create in the current frame if absent; an existing
    /// binding keeps its immutability marker.
    fn declare(&mut self, name: &str) {
        self.state()
            .entry(name.to_string())
            .or_insert_with(Bind::free);
    }

    /// `Env::bind`: update the nearest frame that may hold `name` — an error
    /// when another statement may have frozen it there — else create it in
    /// the current frame.
    fn bind(&mut self, name: &str, site: Span, mutable: bool) {
        let key = (site.start, site.end);
        let found = self
            .frames
            .iter()
            .rev()
            .find_map(|frame| frame.state.get(name))
            .cloned();
        match found {
            Some(bind) => {
                if let Some(&previous) = bind.frozen.iter().find(|&&previous| previous != key) {
                    let line = self.line(previous);
                    let message = if mutable {
                        format!(
                            "cannot rebind `{name}`: `mut` does not redeclare a name, and `{name}` was already bound immutably on line {line} — declare that first binding `mut {name} = ...`"
                        )
                    } else {
                        format!(
                            "cannot rebind `{name}`: it was bound immutably on line {line} (bindings are immutable by default, §3.8) — declare it `mut {name} = ...` there"
                        )
                    };
                    self.report(site, message);
                }
            }
            None => {
                let bind = if mutable {
                    Bind::free()
                } else {
                    Bind::frozen(site)
                };
                self.state().insert(name.to_string(), bind);
            }
        }
    }

    // ---- expressions -------------------------------------------------

    fn call_args(&mut self, args: &CallArgs) {
        for argument in &args.args {
            self.expr(argument);
        }
        for (_, argument) in &args.kwargs {
            self.expr(argument);
        }
    }

    fn expr(&mut self, expression: &Expr) {
        match &expression.kind {
            ExprKind::Name(name) => self.read(name, expression.span, false),
            ExprKind::Lit(_) | ExprKind::SqlString(_) => {}
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Expr { expr, .. } = part {
                        self.expr(expr);
                    }
                }
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
                for item in items {
                    self.expr(item);
                }
            }
            ExprKind::Dict(entries) => {
                for (key, value) in entries {
                    self.expr(key);
                    self.expr(value);
                }
            }
            ExprKind::Attr { obj, .. } => self.expr(obj),
            ExprKind::Index { obj, index } => {
                self.expr(obj);
                self.expr(index);
            }
            ExprKind::Slice {
                obj,
                start,
                stop,
                step,
            } => {
                self.expr(obj);
                for part in [start, stop, step].into_iter().flatten() {
                    self.expr(part);
                }
            }
            ExprKind::Call { func, args } => {
                match &func.kind {
                    ExprKind::Name(name) => self.read(name, func.span, true),
                    _ => self.expr(func),
                }
                self.call_args(args);
            }
            ExprKind::Unary { expr, .. }
            | ExprKind::Try(expr)
            | ExprKind::Spawn(expr)
            | ExprKind::Spread(expr)
            | ExprKind::ParallelComprehension(expr) => self.expr(expr),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Sim { left, right, with } => {
                self.expr(left);
                self.expr(right);
                for (_, value) in with {
                    self.expr(value);
                }
            }
            ExprKind::Tap { value, sink } => {
                self.expr(value);
                self.expr(sink);
            }
            ExprKind::SemIndex { obj, query } => {
                self.expr(obj);
                self.expr(query);
            }
            ExprKind::Cond { then, cond, else_ } => {
                self.expr(cond);
                self.expr(then);
                self.expr(else_);
            }
            ExprKind::Is {
                value,
                type_name,
                qualified,
                ..
            } => {
                self.expr(value);
                // `x is mod.Type` names a member of a module surface; like a
                // qualified annotation `a.B`, it is not a name in this scope.
                if !qualified {
                    self.check_type_name(type_name, expression.span);
                }
            }
            ExprKind::Lambda { params, body } => {
                for param in params {
                    if let Some(ty) = &param.ty {
                        self.check_type(ty);
                    }
                    if let Some(default) = &param.default {
                        self.expr(default);
                    }
                }
                let bound: BTreeSet<String> =
                    params.iter().map(|param| param.name.clone()).collect();
                self.frames.push(Frame::new(bound.clone(), &bound));
                self.expr(body);
                self.frames.pop();
            }
            ExprKind::Parallel {
                iterable,
                init,
                lambda,
                opts,
                ..
            } => {
                self.expr(iterable);
                if let Some(init) = init {
                    self.expr(init);
                }
                self.expr(lambda);
                // `on_error` carries its mode word, not an expression.
                for (key, value) in opts {
                    if key != "on_error" {
                        self.expr(value);
                    }
                }
            }
            ExprKind::Comprehension {
                key,
                value,
                pattern,
                iter,
                cond,
                ..
            } => {
                self.expr(iter);
                let mut bound = BTreeSet::new();
                pattern_names(pattern, &mut bound);
                self.frames.push(Frame::new(bound.clone(), &bound));
                self.expr(key);
                if let Some(value) = value {
                    self.expr(value);
                }
                if let Some(cond) = cond {
                    self.expr(cond);
                }
                self.frames.pop();
            }
            ExprKind::Validate { value, body } => {
                self.expr(value);
                self.child(vec!["value".to_string()], body, |_| {});
            }
            ExprKind::Semantics(args) => self.call_args(args),
            ExprKind::Inject { ty, .. } => self.check_type(ty),
        }
    }

    fn visible(&self, name: &str) -> bool {
        self.frames
            .iter()
            .any(|frame| frame.open || frame.names.contains(name))
            || self.globals.contains(name)
            || crate::prelude::is_prelude_name(name)
            || (self.contract && matches!(name, "result" | "prompt"))
    }

    fn read(&mut self, name: &str, span: Span, callee: bool) {
        if self.visible(name) {
            return;
        }
        // The type checker owns the Python-literal fix-it (`True` → `true`).
        if crate::interp::python_literal_fixit(name).is_some() {
            return;
        }
        let message = if crate::prelude::is_stdlib_module(name) {
            format!("module `{name}` used without import — add `import {name}` at the top")
        } else if callee && METHOD_OPS.contains(&name) {
            format!("`{name}` is a method, not a free function — call it as `x.{name}(...)`")
        } else {
            let candidates: BTreeSet<&str> = self
                .frames
                .iter()
                .flat_map(|frame| frame.names.iter().map(String::as_str))
                .chain(self.globals.iter().map(String::as_str))
                .collect();
            let suggestion = did_you_mean(name, candidates.iter().copied())
                .or_else(|| did_you_mean(name, crate::prelude::prelude_names()));
            format!("undefined name `{name}`{}", hint(suggestion))
        };
        self.report(span, message);
    }

    // ---- types -------------------------------------------------------

    fn check_type(&mut self, ty: &Type) {
        match &ty.kind {
            TypeKind::Named { path, args } => {
                if let [name] = path.as_slice() {
                    self.check_type_name(name, ty.span);
                    // `Quantity[m^2/s]`: the argument is a unit expression the
                    // parser already validated against the unit table (§5.55),
                    // not a type name.
                    if name == "Quantity" {
                        return;
                    }
                }
                for argument in args {
                    self.check_type(argument);
                }
            }
            TypeKind::Tuple(items) | TypeKind::Union(items) => {
                for item in items {
                    self.check_type(item);
                }
            }
            TypeKind::Fn { params, ret, .. } => {
                for param in params {
                    self.check_type(param);
                }
                self.check_type(ret);
            }
            TypeKind::None => {}
        }
    }

    fn check_type_name(&mut self, name: &str, span: Span) {
        let known = BUILTIN_TYPES.contains(&name)
            || ERROR_KINDS.contains(&name)
            || self.types.contains(name)
            || self.type_params.iter().any(|params| params.contains(name));
        if known {
            return;
        }
        let candidates: BTreeSet<&str> = BUILTIN_TYPES
            .iter()
            .chain(ERROR_KINDS)
            .copied()
            .chain(self.types.iter().map(String::as_str))
            .chain(self.type_params.iter().flatten().map(String::as_str))
            .collect();
        let suggestion = did_you_mean(name, candidates.iter().copied());
        self.report(span, format!("unknown type `{name}`{}", hint(suggestion)));
    }
}

#[cfg(test)]
mod tests {
    use crate::check::{check_file, check_project, Diagnostic, Severity};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    /// A scratch project with `files` under `src/`; removed on drop.
    struct Project(PathBuf);

    impl Project {
        fn new(files: &[(&str, &str)]) -> Self {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("sema-resolve-{}-{id}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::write(
                root.join("sema.toml"),
                format!("[package]\nname = \"resolve_{id}\"\nversion = \"0.1.0\"\n\n[engine]\ndeterministic = true\n"),
            )
            .unwrap();
            for (name, source) in files {
                std::fs::write(root.join("src").join(name), source).unwrap();
            }
            Project(root)
        }

        fn errors(diagnostics: Vec<Diagnostic>) -> Vec<String> {
            diagnostics
                .into_iter()
                .filter(|d| d.severity == Severity::Error)
                .map(|d| format!("{}:{}: {}", d.line, d.col, d.message))
                .collect()
        }

        /// Errors of `sema check <project>`.
        fn check(&self) -> Vec<String> {
            Self::errors(check_project(&self.0).expect("checks"))
        }

        /// Errors of `sema check src/<file>` (a one-module view).
        fn check_file(&self, file: &str) -> Vec<String> {
            Self::errors(check_file(&self.0.join("src").join(file)))
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn errors(main: &str) -> Vec<String> {
        Project::new(&[("main.sema", main)]).check()
    }

    fn assert_clean(main: &str) {
        let found = errors(main);
        assert!(found.is_empty(), "expected no errors, got {found:?}");
    }

    fn assert_error(main: &str, needle: &str) {
        let found = errors(main);
        assert!(
            found.iter().any(|message| message.contains(needle)),
            "expected an error containing {needle:?}, got {found:?}"
        );
    }

    #[test]
    fn raised_error_kinds_and_runtime_types_are_known_types() {
        assert_clean(
            "def f() -> Result[int, Denied] !{}:\n    return Ok(1)\n\n\
             def g(x: modint) -> bool !{}:\n    return x is modint\n\n\
             def h(t: Trace, b: real_ball, c: CasResult) -> Result[int, Unsatisfiable] !{}:\n    return Ok(1)\n",
        );
        assert_error(
            "def f(x: Frobnicator) -> int !{}:\n    return 1\n",
            "unknown type `Frobnicator`",
        );
    }

    #[test]
    fn except_arm_does_not_see_the_body_exit_state() {
        // The body's last binding is only reached when nothing failed.
        assert_clean(
            "def show(s: str) -> None !{observe.record}:\n    expect n = int(s):\n        print(n)\n        status = \"ok\"\n    except ValueError as e:\n        status = \"bad\"\n        print(status)\n",
        );
        // A binding followed by a statement that may fail still reaches it.
        assert_error(
            "def show(s: str) -> None !{observe.record}:\n    expect n = int(s):\n        status = \"ok\"\n        print(n)\n    except ValueError as e:\n        status = \"bad\"\n        print(status)\n",
            "cannot rebind `status`",
        );
    }

    #[test]
    fn solve_all_binds_solutions() {
        assert_clean(
            "def pairs() -> int !{}:\n    solve all:\n        var a in range(1, 6)\n        var b in range(1, 6)\n        constraint a + b == 6\n    return len(solutions)\n",
        );
        assert_error(
            "def pairs() -> int !{}:\n    solve:\n        var a in range(1, 6)\n        constraint a == 2\n    return len(solutions)\n",
            "undefined name `solutions`",
        );
    }

    #[test]
    fn service_endpoint_path_is_not_a_value() {
        let found = errors(
            "service Ranker at endpoints.ranker:\n    def score(c: int) -> int\n\nimpl Ranker:\n    def score(c: int) -> int !{}:\n        return c + 1\n",
        );
        assert!(
            !found.iter().any(|message| message.contains("endpoints")),
            "{found:?}"
        );
    }

    #[test]
    fn single_file_impl_on_an_imported_struct_reads_its_fields() {
        let project = Project::new(&[
            ("shapes.sema", "pub struct Point:\n    x: int\n    y: int\n"),
            (
                "main.sema",
                "from shapes import Point\n\nimpl Point:\n    def total(self) -> int !{}:\n        return x + y\n\ndef main() -> None !{observe.record}:\n    print(Point(x=1, y=2).total())\n",
            ),
        ]);
        assert_eq!(project.check_file("main.sema"), Vec::<String>::new());
        assert_eq!(project.check(), Vec::<String>::new());
        // With the struct in view, a name that is no field is still caught.
        let typo = Project::new(&[
            ("shapes.sema", "pub struct Point:\n    x: int\n    y: int\n"),
            (
                "main.sema",
                "from shapes import Point\n\nimpl Point:\n    def total(self) -> int !{}:\n        return x + zz\n\ndef main() -> None !{observe.record}:\n    print(Point(x=1, y=2).total())\n",
            ),
        ]);
        let found = typo.check();
        assert!(
            found.iter().any(|m| m.contains("undefined name `zz`")),
            "{found:?}"
        );
    }

    #[test]
    fn qualified_is_test_is_not_a_local_type_name() {
        let project = Project::new(&[
            ("util.sema", "pub struct Point:\n    x: int\n"),
            (
                "main.sema",
                "import util\n\ndef main() -> None !{observe.record}:\n    p = util.Point(x=1)\n    print(p is util.Point, p is not util.Point)\n",
            ),
        ]);
        assert_eq!(project.check(), Vec::<String>::new());
        assert_eq!(project.check_file("main.sema"), Vec::<String>::new());
        assert_error(
            "def f(x: int) -> bool !{}:\n    return x is Pointt\n",
            "unknown type `Pointt`",
        );
    }

    #[test]
    fn decorator_arguments_are_resolved_where_the_def_is() {
        let tag = "def tag(label: str) -> fn:\n    def wrap(f: fn, args: list) -> any:\n        return call(f, args)\n    return wrap\n\n";
        assert_error(
            &format!("{tag}@tag(undefined_label)\ndef f() -> int !{{}}:\n    return 1\n"),
            "undefined name `undefined_label`",
        );
        assert_clean(&format!(
            "{tag}LABEL = \"x\"\n\n@tag(LABEL)\ndef f() -> int !{{}}:\n    return 1\n"
        ));
    }

    #[test]
    fn symbolic_builtin_decorator_arguments_are_not_resolved() {
        assert_clean("@assure(gold)\ndef identity(x: int) -> int !{}:\n    ensure result == x\n    return x\n");
    }

    #[test]
    fn nested_def_meets_bindings_its_enclosing_frame_makes_later() {
        assert_error(
            "def main() -> None !{observe.record}:\n    def g() -> int !{}:\n        x = 2\n        return x\n    x = 1\n    print(g())\n",
            "cannot rebind `x`",
        );
        // A `mut` enclosing binding is shared, not frozen.
        assert_clean(
            "def main() -> None !{observe.record}:\n    def g() -> int !{}:\n        x = 2\n        return x\n    mut x = 1\n    print(g(), x)\n",
        );
        // A name the enclosing frame never binds stays the nested def's own.
        assert_clean(
            "def main() -> None !{observe.record}:\n    def g() -> int !{}:\n        y = 2\n        return y\n    print(g(), g())\n",
        );
    }

    #[test]
    fn equation_defines_bind_immutably() {
        assert_error(
            "def main() -> None !{observe.record}:\n    equation:\n        g := 2.0 * 3.0\n    g = 1.0\n    print(g)\n",
            "cannot rebind `g`",
        );
        assert_clean(
            "def main() -> None !{observe.record}:\n    equation:\n        g := 2.0 * 3.0\n    print(g)\n",
        );
    }

    #[test]
    fn deeply_nested_loops_check_in_polynomial_time() {
        // Each loop used to walk its body twice, so nesting cost `2^depth`.
        let depth = 25;
        let mut source = String::from("def f(n: int) -> int !{}:\n    mut total = 0\n");
        for level in 0..depth {
            let indent = "    ".repeat(level + 1);
            source.push_str(&format!("{indent}for i{level} in range(n):\n"));
            source.push_str(&format!("{indent}    v{level} = i{level} + 1\n"));
        }
        let indent = "    ".repeat(depth + 1);
        source.push_str(&format!("{indent}total = total + v{}\n", depth - 1));
        source.push_str("    return total\n");
        let started = std::time::Instant::now();
        let found = errors(&source);
        assert!(found.is_empty(), "{found:?}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "nested-loop check took {:?}",
            started.elapsed()
        );
        // The back edge is still modelled: a later binding meets an earlier
        // statement rebinding it on the next iteration.
        assert_error(
            "def f(n: int) -> int !{}:\n    for i in range(n):\n        for j in range(n):\n            if j > 0:\n                k = 1\n            k = 2\n    return 0\n",
            "cannot rebind `k`",
        );
    }

    #[test]
    fn a_declaration_and_a_module_binding_cannot_share_a_name() {
        assert_error(
            "pub def X() -> int !{}:\n    return 1\n\npub X = 5\n",
            "`X` is already declared on line 1",
        );
        assert_error(
            "X = 5\n\ndef X() -> int !{}:\n    return 1\n",
            "`X` is already declared on line 3",
        );
        let project = Project::new(&[
            (
                "lib.sema",
                "pub def X() -> int !{}:\n    return 1\n\npub X = 5\n",
            ),
            (
                "main.sema",
                "from lib import X\n\ndef main() -> int !{}:\n    return X()\n",
            ),
        ]);
        let error = match crate::run_project(&project.0) {
            Err(error) => error,
            Ok(outcome) => panic!("ran: {}", outcome.main_result.display()),
        };
        assert!(
            error.contains("DefinitionError") && error.contains("`X` is both declared"),
            "{error}"
        );
    }
}
