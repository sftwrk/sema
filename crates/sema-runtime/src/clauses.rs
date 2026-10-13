//! Closed clause vocabularies (LANGUAGE §3.6, D152).
//!
//! The parser keeps statement position open: any `word args [kwargs] [: block]`
//! parses as a directive, so a typo is reported against the construct it sits
//! in rather than as a confusing syntax error. Semantically nothing is open:
//! every executable body and every declaration suite reads a closed set of
//! clauses, decided in one place — `sema_syntax::Directive::handling` for
//! bodies and `Directive::read_in_suite` / `SuiteKind::unread_reason` for
//! suites. This module walks a module's AST against that vocabulary plus the
//! per-clause argument shapes that need the AST.
//!
//! [`validate_module`] runs in `sema check` (every finding is an error) and
//! again at load (the first finding fails the load); [`validate_fragment`]
//! runs the same passes on every REPL snippet and live patch, so a clause
//! that would do nothing never reaches the runtime — on any path.

use std::collections::BTreeSet;

use sema_core::ast::*;
use sema_core::span::Span;
use sema_syntax::DirectiveHandling;

/// Every clause diagnostic of one module.
pub(crate) fn validate_module(module: &Module) -> Vec<(Span, String)> {
    validate(module, View::Module)
}

/// The budget and clause passes for a fragment admitted into a running
/// program — a REPL snippet or a live patch (`source` is its text, for the
/// location). The first finding is the error, typed like the load error.
/// A fragment refers to templates, contexts, and monitor targets the running
/// program declares, so those names are left to the runtime, which resolves
/// them loudly; every shape is checked here.
pub(crate) fn validate_fragment(module: &Module, source: &str) -> Result<(), String> {
    let budget = crate::budget::validate_module(module)
        .into_iter()
        .next()
        .map(|found| ("BudgetError", found));
    let clause = || {
        validate(module, View::Fragment)
            .into_iter()
            .next()
            .map(|found| ("ClauseError", found))
    };
    match budget.or_else(clause) {
        Some((kind, (span, message))) => {
            let (line, column) = sema_core::span::SourceMap::new(source).locate(span.start);
            Err(format!("{kind}: {message} [{line}:{column}]"))
        }
        None => Ok(()),
    }
}

fn validate(module: &Module, view: View) -> Vec<(Span, String)> {
    let mut v = Validator {
        module,
        view,
        errors: Vec::new(),
    };
    for decl in &module.decls {
        v.decl(decl);
    }
    v.errors
}

/// How much of the program the validator sees.
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    /// A whole module: every name it uses is declared or imported in it.
    Module,
    /// A REPL snippet or live patch: names may live in the running program.
    Fragment,
}

/// Which construct owns an executable body: decides whether the
/// model-callable clauses (`budget`, `use`) are read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// A plain `def`, `provide`, `test`, method, or top-level statement.
    Plain,
    /// A model-backed callable: `simulate def`, `def … by m`, `agent`,
    /// `simulate operator`. Reads `budget` and `use`.
    Model,
    /// A `circuit`. Reads `budget`.
    Circuit,
}

/// The construct whose body is being walked: decides which clause words
/// are read. `Supervise` is the direct body of a `supervise:` block only —
/// the supervisor reads its top-level lines, so a `restart` nested under an
/// `if` is unread. `Template` is a template body (nested blocks included):
/// `role`/`text` write to its message sink and nowhere else.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Plain,
    Supervise,
    Template,
}

impl Ctx {
    /// The context of a block nested under a statement of this one.
    fn nested(self) -> Self {
        match self {
            Self::Template => Self::Template,
            Self::Plain | Self::Supervise => Self::Plain,
        }
    }
}

struct Validator<'m> {
    module: &'m Module,
    view: View,
    errors: Vec<(Span, String)>,
}

fn owner_of(def: &FnDef) -> Owner {
    if def.simulate || def.by.is_some() {
        Owner::Model
    } else {
        Owner::Plain
    }
}

fn name_arg(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(name) => Some(name),
        _ => None,
    }
}

fn is_doc_string(stmt: &Stmt) -> bool {
    matches!(
        &stmt.kind,
        StmtKind::Expr(Expr {
            kind: ExprKind::Lit(Lit::Str(_)),
            ..
        })
    )
}

fn suggest(word: &str, vocabulary: &[&str]) -> String {
    crate::resolve::did_you_mean(word, vocabulary.iter().copied())
        .map(|best| format!(" — did you mean `{best}`?"))
        .unwrap_or_default()
}

impl Validator<'_> {
    fn err(&mut self, span: Span, message: impl Into<String>) {
        self.errors.push((span, message.into()));
    }

    fn decl(&mut self, decl: &Decl) {
        if let DeclKind::Model { args, .. } = &decl.kind {
            for expr in args
                .args
                .iter()
                .chain(args.kwargs.iter().map(|(_, expr)| expr))
            {
                self.expression(expr, Owner::Plain, Ctx::Plain);
            }
        }
        match &decl.kind {
            DeclKind::Def(def) => self.callable(def, owner_of(def)),
            DeclKind::Provide(def, _) => self.callable(def, Owner::Plain),
            DeclKind::Agent(agent) => self.callable(&agent.callable, Owner::Model),
            DeclKind::Circuit(circuit) => self.callable(&circuit.callable, Owner::Circuit),
            DeclKind::Operator(op) => {
                let owner = if op.simulate || op.by.is_some() {
                    Owner::Model
                } else {
                    Owner::Plain
                };
                self.body(&op.body, true, owner, Ctx::Plain);
            }
            DeclKind::Test { body, .. } => self.body(body, true, Owner::Plain, Ctx::Plain),
            DeclKind::Stmt(stmt) => self.stmt(stmt, false, Owner::Plain, Ctx::Plain),
            DeclKind::Struct(decl) => self.items(&decl.items, "struct"),
            DeclKind::Enum(decl) => self.items(&decl.items, "enum"),
            DeclKind::Impl(decl) => self.items(&decl.items, "impl"),
            DeclKind::Suite(suite) => self.suite(suite, decl.span),
            DeclKind::Trait(suite) => self.trait_items(&suite.body),
            DeclKind::Bridge(bridge) => self.bridge_items(&bridge.items),
            _ => {}
        }
    }

    /// Methods, fields, and contracts of a type body. A directive-shaped
    /// line there is read by nothing (`law` belongs to a `trait`).
    fn items(&mut self, items: &[Stmt], owner: &str) {
        for item in items {
            match &item.kind {
                StmtKind::Def(def) => self.callable(def, owner_of(def)),
                StmtKind::Field(field) => self.field(field, false),
                StmtKind::Directive { name, .. } => self.err(
                    item.span,
                    format!("`{name}` in a `{owner}` body is read by nothing — a type body holds fields, methods, `sem`, and contracts{}", if *name == Directive::Law { " (`law` belongs to a `trait`)" } else { "" }),
                ),
                _ => {}
            }
        }
    }

    /// A `trait` body: method signatures, default methods, and `law`s.
    fn trait_items(&mut self, items: &[Stmt]) {
        for item in items {
            match &item.kind {
                StmtKind::Def(def) => self.callable(def, owner_of(def)),
                StmtKind::Directive { name: Directive::Law, .. } => {}
                StmtKind::Directive { name, .. } => self.err(
                    item.span,
                    format!("`{name}` in a `trait` body is read by nothing — a trait holds method signatures, default methods, and `law <name>: <property>`"),
                ),
                _ => {}
            }
        }
    }
    fn callable_metadata(&mut self, def: &FnDef, owner: Owner) {
        for param in &def.params {
            if let Some(default) = &param.default {
                self.expression(default, owner, Ctx::Plain);
            }
        }
        for decorator in &def.decorators {
            if let Some(args) = &decorator.args {
                for expr in args
                    .args
                    .iter()
                    .chain(args.kwargs.iter().map(|(_, expr)| expr))
                {
                    self.expression(expr, owner, Ctx::Plain);
                }
            }
        }
    }

    fn bridge_items(&mut self, items: &[Stmt]) {
        for item in items {
            match &item.kind {
                StmtKind::Def(def) => {
                    self.callable_metadata(def, Owner::Plain);
                    for statement in &def.body {
                        crate::totality::walk_stmt_exprs(statement, &mut |expr| {
                            if matches!(&expr.kind, ExprKind::Parallel { stream: true, .. }) {
                                self.err(expr.span, "`parallel stream` is not implemented; use ordinary parallel map or an explicit Stream producer");
                            }
                        });
                    }
                }
                StmtKind::Directive {
                    name: Directive::Expose,
                    body: Some(body),
                    ..
                } => self.bridge_items(body),
                _ => {}
            }
        }
    }

    fn callable(&mut self, def: &FnDef, owner: Owner) {
        self.callable_metadata(def, owner);
        if def.sig_only {
            return;
        }
        // A ported (`from "…"`) def is implemented by its source: its body is
        // contracts only, validated like any other (so `differential`, which
        // nothing reads, is rejected there too).
        if owner == Owner::Plain && def.from.is_none() {
            self.sem_only_body(def);
        }
        self.body(&def.body, true, owner, Ctx::Plain);
    }

    /// A plain `def` whose body is only `sem`/contracts runs nothing and
    /// returns `None` — the shape of a `simulate def` missing its keyword.
    fn sem_only_body(&mut self, def: &FnDef) {
        let has_sem = def
            .body
            .iter()
            .any(|s| matches!(s.kind, StmtKind::Sem { .. }));
        let returns_value = def.ret.as_ref().is_some_and(|ty| {
            !matches!(&ty.kind, TypeKind::Named { path, .. } if path.len() == 1 && path[0] == "None")
        });
        let inert = def.body.iter().all(|s| {
            is_doc_string(s)
                || matches!(
                    s.kind,
                    StmtKind::Sem { .. }
                        | StmtKind::Require(_)
                        | StmtKind::Ensure(_)
                        | StmtKind::Check(_)
                        | StmtKind::Invariant(_)
                )
        });
        if has_sem && inert && returns_value {
            self.err(
                def.span,
                format!(
                    "`def {}` has no executable statement: a body of only `sem` and contracts returns None — if a model implements it, write `simulate def {} … by <model>`",
                    def.name, def.name
                ),
            );
        }
    }

    fn expression(&mut self, expr: &Expr, owner: Owner, ctx: Ctx) {
        crate::totality::walk_expr(expr, &mut |expr| {
            if matches!(&expr.kind, ExprKind::Parallel { stream: true, .. }) {
                self.err(expr.span, "`parallel stream` is not implemented; use ordinary parallel map or an explicit Stream producer");
            }
            if let ExprKind::Validate { body, .. } = &expr.kind {
                self.body(body, false, owner, ctx.nested());
            }
        });
    }

    fn body(&mut self, block: &[Stmt], top: bool, owner: Owner, ctx: Ctx) {
        for stmt in block {
            self.stmt(stmt, top, owner, ctx);
        }
    }

    fn stmt(&mut self, stmt: &Stmt, top: bool, owner: Owner, ctx: Ctx) {
        let nested = ctx.nested();
        // Blocks inside expressions (`validate e:` bodies) run like any
        // nested block.
        crate::totality::walk_stmt_exprs(stmt, &mut |expr| {
            if matches!(&expr.kind, ExprKind::Parallel { stream: true, .. }) {
                self.err(expr.span, "`parallel stream` is not implemented; use ordinary parallel map or an explicit Stream producer");
            }
            if let ExprKind::Validate { body, .. } = &expr.kind {
                self.body(body, false, owner, nested);
            }
        });
        match &stmt.kind {
            StmtKind::Directive {
                name,
                args,
                kwargs,
                body,
            } => self.directive(
                stmt.span,
                name,
                args,
                kwargs,
                body.as_deref(),
                top,
                owner,
                ctx,
            ),
            StmtKind::If { arms, else_ } => {
                for (_, block) in arms {
                    self.body(block, false, owner, nested);
                }
                if let Some(block) = else_ {
                    self.body(block, false, owner, nested);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => self.body(body, false, owner, nested),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    self.body(&arm.body, false, owner, nested);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                self.body(body, false, owner, nested);
                for arm in excepts {
                    self.body(&arm.body, false, owner, nested);
                }
            }
            // A nested callable runs on its own: it owns its body.
            StmtKind::Def(def) => self.callable(def, owner_of(def)),
            StmtKind::Field(field) if field.collect.is_some() => self.field(field, false),
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn directive(
        &mut self,
        span: Span,
        name: &Directive,
        args: &[Expr],
        kwargs: &[(String, Expr)],
        body: Option<&[Stmt]>,
        top: bool,
        owner: Owner,
        ctx: Ctx,
    ) {
        if kwargs.iter().any(|(key, _)| key == "!") {
            self.err(span, inline_row_message(name));
        }
        match name.handling() {
            DirectiveHandling::Inert => {
                self.err(span, inert_message(name));
                return;
            }
            DirectiveHandling::Executed => match name {
                Directive::Role | Directive::Text if ctx != Ctx::Template => self.err(
                    span,
                    format!("`{name}` writes a `template`'s messages; outside a template body nothing reads it"),
                ),
                Directive::Supervise => {
                    if !kwargs.is_empty() {
                        self.err(
                            span,
                            "`supervise` takes only a label; its policy is clauses inside the block (`restart limit=N, window=D`, `heal attempts=N:`, `fallback <expr>`)",
                        );
                    }
                    if args.len() > 1 || args.first().is_some_and(|a| name_arg(a).is_none()) {
                        self.err(span, "`supervise` takes at most one label: `supervise <name>:`");
                    }
                    match body {
                        Some(block) => self.supervise_clauses(block),
                        None => self.err(span, "`supervise` takes a block: the work it supervises plus its `restart`/`heal`/`fallback` clauses"),
                    }
                }
                Directive::Scope => {
                    if !args.is_empty() || !kwargs.is_empty() {
                        self.err(span, "`scope` takes no arguments: `scope:` followed by a block");
                    }
                    if body.is_none() {
                        self.err(span, "`scope` takes a block");
                    }
                }
                Directive::Solve => {
                    if !kwargs.is_empty() || !matches!(args, [] | [Expr { kind: ExprKind::Name(_), .. }]) || args.first().and_then(name_arg).is_some_and(|word| word != "all") {
                        self.err(span, "`solve` is `solve:` (first solution) or `solve all:` (every solution)");
                    }
                    self.solve_body(span, body);
                    return;
                }
                _ => {}
            },
            DirectiveHandling::Clause => match name {
                Directive::Var | Directive::Constraint => self.err(
                    span,
                    format!("`{name}` is a `solve:` clause — outside that block nothing reads it"),
                ),
                Directive::Restart | Directive::Fallback | Directive::Heal if ctx != Ctx::Supervise => self.err(
                    span,
                    format!("`{name}` is a clause of a `supervise:` block (a direct line of it) — here nothing reads it"),
                ),
                // `restart`/`heal` option values are validated by
                // `crate::budget` (keys, kinds, `heal scope=`); the shapes here.
                Directive::Restart => {
                    if !args.is_empty() || body.is_some() {
                        self.err(span, "`restart` takes only options: `restart limit=N[, window=D]`");
                    }
                    if !kwargs.iter().any(|(key, _)| key == "limit") {
                        self.err(span, "`restart` needs `limit=N` (the restarts per supervise entry)");
                    }
                }
                Directive::Fallback => {
                    if args.len() != 1 || !kwargs.is_empty() || body.is_some() {
                        self.err(span, "`fallback` takes exactly one expression: `fallback <expr>` (returns from the enclosing callable)");
                    }
                }
                Directive::Rollout => self.err(
                    span,
                    "`rollout` stages are read only inside a `heal:` block — move it under `heal:`",
                ),
                Directive::Budget if owner == Owner::Plain => self.err(
                    span,
                    "`budget` caps a model-backed callable (agent, circuit, simulate def); in a plain def nothing reads it — cap a block with `with budget(...)`",
                ),
                Directive::Budget if !top => self.err(
                    span,
                    "`budget` must be a top-level clause of the agent/circuit/simulate body; nested, nothing reads it",
                ),
                Directive::Use if owner != Owner::Model => self.err(
                    span,
                    "`use` binds tools/context/template to a model-backed callable (agent, simulate def); here nothing reads it",
                ),
                Directive::Use if !top => self.err(
                    span,
                    "`use` must be a top-level clause of the agent/simulate body; nested, nothing reads it",
                ),
                Directive::Use => self.use_clause(span, args, kwargs, body),
                Directive::Heal => {
                    if !args.is_empty() {
                        self.err(span, "`heal` takes only options and a block: `heal attempts=N[, window=D]:`");
                    }
                    self.heal_body(span, body);
                    return;
                }
                _ => {}
            },
        }
        if let Some(block) = body {
            let inner = match name {
                Directive::Supervise => Ctx::Supervise,
                _ => ctx.nested(),
            };
            self.body(block, false, owner, inner);
        }
    }

    /// A `solve:` block: the solver reads `var <name> in <domain>` and
    /// `constraint <predicate>` lines, nothing else.
    fn solve_body(&mut self, span: Span, body: Option<&[Stmt]>) {
        let Some(block) = body else {
            self.err(span, "`solve` takes a block of `var <name> in <domain>` and `constraint <predicate>` lines");
            return;
        };
        let mut vars = 0;
        for stmt in block {
            match &stmt.kind {
                _ if is_doc_string(stmt) => {}
                StmtKind::Directive { name: Directive::Var, args, kwargs, body } => {
                    vars += 1;
                    let shaped = matches!(
                        args.as_slice(),
                        [Expr { kind: ExprKind::Binary { op: BinOp::In, left, .. }, .. }]
                            if matches!(left.kind, ExprKind::Name(_))
                    );
                    if !shaped || !kwargs.is_empty() || body.is_some() {
                        self.err(stmt.span, "a solve variable is `var <name> in <domain>`");
                    }
                }
                StmtKind::Directive { name: Directive::Constraint, args, kwargs, body } => {
                    if args.len() != 1 || !kwargs.is_empty() || body.is_some() {
                        self.err(stmt.span, "a solve constraint is `constraint <predicate>` (one boolean expression)");
                    }
                }
                _ => self.err(
                    stmt.span,
                    "a `solve:` block holds `var <name> in <domain>` and `constraint <predicate>` lines only; nothing reads anything else",
                ),
            }
        }
        if vars == 0 {
            self.err(span, "`solve` needs at least one `var <name> in <domain>`");
        }
    }

    /// A `heal:` block: the gauntlet reads `require <gate>` lines and one
    /// `rollout a -> b` stage list, nothing else.
    fn heal_body(&mut self, span: Span, body: Option<&[Stmt]>) {
        let Some(block) = body else {
            self.err(
                span,
                "`heal` takes a block of `require <gate>` lines (and an optional `rollout a -> b`)",
            );
            return;
        };
        let mut rollouts = 0;
        for stmt in block {
            match &stmt.kind {
                _ if is_doc_string(stmt) => {}
                StmtKind::Require(_) => {}
                StmtKind::Directive { name: Directive::Rollout, .. } => {
                    rollouts += 1;
                    if rollouts > 1 {
                        self.err(stmt.span, "a `heal:` block declares one `rollout` stage list (a second would replace the first)");
                    }
                }
                _ => self.err(
                    stmt.span,
                    "a `heal:` block holds `require <gate>` lines and a `rollout a -> b` stage list only; nothing reads anything else",
                ),
            }
        }
    }

    /// The direct clauses of a `supervise:` block: the supervisor keeps one
    /// `restart`, one `fallback`, and one `heal` (a second would silently
    /// replace the first).
    fn supervise_clauses(&mut self, block: &[Stmt]) {
        let mut seen = BTreeSet::new();
        for stmt in block {
            if let StmtKind::Directive {
                name: name @ (Directive::Restart | Directive::Fallback | Directive::Heal),
                ..
            } = &stmt.kind
            {
                if !seen.insert(name.as_str()) {
                    self.err(
                        stmt.span,
                        format!("a `supervise` block declares `{name}` once"),
                    );
                }
            }
        }
    }

    /// `use tools [f, g]`, `use context <Context>.<transition>(args)`, or
    /// `use template <template>(args)` on a model-backed callable. The
    /// expression's names are resolved by `crate::resolve`; the context,
    /// transition, and template are resolved here.
    fn use_clause(
        &mut self,
        span: Span,
        args: &[Expr],
        kwargs: &[(String, Expr)],
        body: Option<&[Stmt]>,
    ) {
        if !kwargs.is_empty() || body.is_some() {
            self.err(span, "`use` takes no options and no block");
        }
        let rest = args.get(1..).unwrap_or_default();
        match args.first().and_then(name_arg) {
            Some("tools") => {
                if !matches!(rest, [Expr { kind: ExprKind::List(items), .. }] if !items.is_empty()) {
                    self.err(span, "`use tools` takes a non-empty list of functions: `use tools [search, fetch]`");
                }
            }
            Some("context") => match rest {
                [Expr { kind: ExprKind::Call { func, .. }, .. }] => match &func.kind {
                    ExprKind::Attr { obj, name: transition } if name_arg(obj).is_some() => {
                        self.context_target(span, name_arg(obj).unwrap_or_default(), transition)
                    }
                    _ => self.err(span, USE_CONTEXT),
                },
                _ => self.err(span, USE_CONTEXT),
            },
            Some("template") => match rest {
                [Expr { kind: ExprKind::Call { func, .. }, .. }] if name_arg(func).is_some() => {
                    let template = name_arg(func).unwrap_or_default();
                    let local = self.local_suite(template);
                    if local.is_some_and(|suite| suite.kw != SuiteKind::Template)
                        || (local.is_none() && !self.external(template))
                    {
                        self.err(span, format!("`use template {template}`: no `template {template}` is declared or imported here"));
                    }
                }
                _ => self.err(span, "`use template` calls a declared template: `use template <name>(args)`"),
            },
            Some("protocol") => self.err(
                span,
                "`use protocol` is not implemented: no model call is bound to a protocol session; drive the session with `protocol.open`/`protocol.step`",
            ),
            _ => self.err(
                span,
                "`use` takes `tools [...]`, `context Ctx.transition(...)`, or `template t(...)`",
            ),
        }
    }

    /// `use context C.t(...)`: `C` is a context declared here (with a
    /// transition `on t(...)`) or imported.
    fn context_target(&mut self, span: Span, context: &str, transition: &str) {
        let Some(suite) = self.local_suite(context) else {
            if !self.external(context) {
                self.err(span, format!("`use context {context}.{transition}(...)`: no context `{context}` is declared or imported here"));
            }
            return;
        };
        if suite.kw != SuiteKind::Context {
            self.err(
                span,
                format!(
                    "`use context`: `{context}` is a `{}`, not a `context`",
                    suite.kw
                ),
            );
            return;
        }
        let declared = suite.body.iter().any(|stmt| match &stmt.kind {
            StmtKind::Directive {
                name: Directive::Transition,
                kwargs,
                ..
            } => kwargs.iter().any(|(key, value)| {
                key == "on"
                    && match &value.kind {
                        ExprKind::Call { func, .. } => name_arg(func) == Some(transition),
                        _ => name_arg(value) == Some(transition),
                    }
            }),
            _ => false,
        });
        if !declared {
            self.err(
                span,
                format!("context `{context}` has no transition `on {transition}(...)`"),
            );
        }
    }

    /// A suite (`template`, `context`, `event`, …) declared in this module.
    fn local_suite(&self, name: &str) -> Option<&SuiteDecl> {
        self.module.decls.iter().find_map(|decl| match &decl.kind {
            DeclKind::Suite(suite) if suite.name == name => Some(&**suite),
            _ => None,
        })
    }

    /// Whether `name` may be bound outside this module's own declarations:
    /// by an import (`from m import name [as alias]`, `import m [as alias]`),
    /// or — for a REPL snippet or live patch — by the running program.
    fn external(&self, name: &str) -> bool {
        self.view == View::Fragment
            || self.module.decls.iter().any(|decl| match &decl.kind {
                DeclKind::Import {
                    names: Some(names), ..
                } => names
                    .iter()
                    .any(|(imported, alias)| alias.as_deref().unwrap_or(imported) == name),
                DeclKind::Import {
                    module,
                    names: None,
                    alias,
                    ..
                } => match alias {
                    Some(alias) => alias == name,
                    None => {
                        module.first().is_some_and(|m| m == name)
                            || module.last().is_some_and(|m| m == name)
                    }
                },
                _ => false,
            })
    }

    /// A monitor watches a function, a subscriber an event: the `on` target
    /// is declared in this module or imported (`mod.f` through an imported
    /// module). An unresolved target would leave the declaration inert.
    fn on_target(&mut self, kind: SuiteKind, suite: &SuiteDecl, span: Span) {
        let Some(path) = &suite.on else { return };
        let what = if kind == SuiteKind::Monitor {
            "function"
        } else {
            "event"
        };
        let resolved = match path.as_slice() {
            [name] => {
                let local = self
                    .module
                    .decls
                    .iter()
                    .any(|decl| match (&decl.kind, kind) {
                        (DeclKind::Def(def) | DeclKind::Provide(def, _), SuiteKind::Monitor) => {
                            def.name == *name
                        }
                        (DeclKind::Agent(agent), SuiteKind::Monitor) => {
                            agent.callable.name == *name
                        }
                        (DeclKind::Circuit(circuit), SuiteKind::Monitor) => {
                            circuit.callable.name == *name
                        }
                        (DeclKind::Suite(event), SuiteKind::Subscriber) => {
                            event.kw == SuiteKind::Event && event.name == *name
                        }
                        _ => false,
                    });
                local || self.external(name)
            }
            [first, ..] => self.external(first),
            [] => false,
        };
        if !resolved {
            self.err(
                span,
                format!(
                    "{kind} `{}` watches `{}`, which is no {what} declared or imported here — nothing would ever trigger it",
                    suite.name,
                    path.join(".")
                ),
            );
        }
    }

    fn field(&mut self, field: &FieldDecl, collector: bool) {
        if let Some(default) = &field.default {
            self.expression(default, Owner::Plain, Ctx::Plain);
        }
        if field.collect.is_some() && !collector {
            self.err(
                field.span,
                format!(
                    "`mode`/`retention` describe a collector channel; on field `{}` outside a `collector` nothing reads them",
                    field.name
                ),
            );
        }
    }

    // ---- suites --------------------------------------------------------

    fn suite(&mut self, suite: &SuiteDecl, span: Span) {
        let kind = suite.kw;
        if let Some(at) = &suite.at {
            self.expression(at, Owner::Plain, Ctx::Plain);
        }
        for stmt in &suite.body {
            crate::totality::walk_stmt_exprs(stmt, &mut |expr| {
                if matches!(&expr.kind, ExprKind::Parallel { stream: true, .. }) {
                    self.err(expr.span, "`parallel stream` is not implemented; use ordinary parallel map or an explicit Stream producer");
                }
            });
        }
        if let Some(reason) = kind.unread_reason() {
            self.err(span, reason);
            return;
        }
        match kind {
            // `service` bodies are closed by `service::build_service_info`.
            SuiteKind::Service => return,
            SuiteKind::Trait => {
                self.trait_items(&suite.body);
                return;
            }
            SuiteKind::Template => {
                for stmt in &suite.body {
                    if let StmtKind::Def(def) = &stmt.kind {
                        if def.name == "__head" {
                            self.callable(def, Owner::Plain);
                            continue;
                        }
                    }
                    self.stmt(stmt, false, Owner::Plain, Ctx::Template);
                }
                return;
            }
            _ => {}
        }
        if matches!(kind, SuiteKind::Monitor | SuiteKind::Subscriber) {
            if suite.on.is_none() {
                let what = if kind == SuiteKind::Monitor {
                    "function"
                } else {
                    "Event"
                };
                self.err(span, format!("{kind} `{}` needs `on <{what}>`", suite.name));
            }
            self.on_target(kind, suite, span);
        }
        let mut seen = BTreeSet::new();
        let mut handles = 0;
        let states = self.context_states(suite);
        for stmt in &suite.body {
            match &stmt.kind {
                StmtKind::Sem { .. } => {}
                _ if is_doc_string(stmt) => {}
                StmtKind::Def(def)
                    if matches!(kind, SuiteKind::Policy | SuiteKind::Component) =>
                {
                    self.callable(def, owner_of(def))
                }
                StmtKind::Field(field)
                    if matches!(
                        kind,
                        SuiteKind::Event | SuiteKind::Collector | SuiteKind::Args | SuiteKind::Config
                    ) =>
                {
                    self.field(field, kind == SuiteKind::Collector)
                }
                StmtKind::Assign { .. } | StmtKind::Require(_) if kind == SuiteKind::Config => {}
                StmtKind::Assign { .. } if kind == SuiteKind::Args => {}
                // `tag: str = "x"` — a typed event field with its default.
                StmtKind::Assign {
                    target: AssignTarget::Name(_),
                    ty: Some(_),
                    ..
                } if kind == SuiteKind::Event => {}
                StmtKind::Directive {
                    name,
                    args,
                    kwargs,
                    body,
                } => {
                    if kwargs.iter().any(|(key, _)| key == "!")
                        && !(kind == SuiteKind::Subscriber && *name == Directive::Handle)
                    {
                        self.err(stmt.span, inline_row_message(name));
                    }
                    if name.read_in_suite(kind) {
                        if matches!(
                            name,
                            Directive::Capture | Directive::Test | Directive::Justification | Directive::Lifetime | Directive::State
                        ) && !seen.insert(name.as_str().to_string())
                        {
                            self.err(stmt.span, format!("a `{kind}` declares `{name}` once"));
                        }
                        if *name == Directive::Handle {
                            handles += 1;
                        }
                        self.suite_clause(kind, stmt.span, name, args, kwargs, body.as_deref(), &states);
                    } else if matches!(kind, SuiteKind::Config | SuiteKind::Args)
                        && body.is_some()
                        && name.is_config_group()
                    {
                        // A user-named nested group: same vocabulary inside.
                        let group = SuiteDecl {
                            kw: kind,
                            pub_: false,
                            name: name.as_str().to_string(),
                            on: None,
                            at: None,
                            body: body.clone().unwrap_or_default(),
                        };
                        self.suite(&group, stmt.span);
                    } else {
                        self.err(stmt.span, unread_suite_clause(kind, name));
                    }
                }
                _ => self.err(
                    stmt.span,
                    format!("this statement is not a `{kind}` clause; nothing in a `{kind}` declaration reads it"),
                ),
            }
        }
        if kind == SuiteKind::Subscriber && handles != 1 {
            self.err(
                span,
                format!(
                    "subscriber `{}` must declare exactly one `handle <name>:` block (found {handles})",
                    suite.name
                ),
            );
        }
        if kind == SuiteKind::Monitor {
            self.monitor_result(suite, span);
        }
    }

    fn context_states(&self, suite: &SuiteDecl) -> Option<Vec<String>> {
        if suite.kw != SuiteKind::Context {
            return None;
        }
        suite.body.iter().find_map(|stmt| match &stmt.kind {
            StmtKind::Directive {
                name: Directive::State,
                args,
                ..
            } => {
                let mut names = Vec::new();
                fn collect(expr: &Expr, out: &mut Vec<String>) -> bool {
                    match &expr.kind {
                        ExprKind::Name(name) => {
                            out.push(name.clone());
                            true
                        }
                        ExprKind::Binary { op, left, right }
                            if matches!(op, BinOp::BitOr | BinOp::SetUnion) =>
                        {
                            collect(left, out) && collect(right, out)
                        }
                        _ => false,
                    }
                }
                (args.len() == 1 && collect(&args[0], &mut names)).then_some(names)
            }
            _ => None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn suite_clause(
        &mut self,
        kind: SuiteKind,
        span: Span,
        name: &Directive,
        args: &[Expr],
        kwargs: &[(String, Expr)],
        body: Option<&[Stmt]>,
        states: &Option<Vec<String>>,
    ) {
        match (kind, name) {
            (SuiteKind::Policy, Directive::Allow | Directive::Forbid) => {
                let (pats, errors) = crate::loader::policy_rule(args, kwargs, body);
                if pats.is_empty() && errors.is_empty() {
                    self.err(span, format!("`{name}` names no effect: write `{name} fs.read(\"data/**\")` or `{name}:` followed by effect rows"));
                }
                for (at, message) in errors {
                    self.err(at, message);
                }
            }
            (SuiteKind::Policy, Directive::Examples) => {
                let Some(block) = body else {
                    self.err(span, "`examples:` takes a block of `allow:` / `deny:` example groups");
                    return;
                };
                for stmt in block {
                    match &stmt.kind {
                        StmtKind::Directive {
                            name: Directive::Allow | Directive::Deny,
                            body: Some(rows),
                            ..
                        } => {
                            for row in rows {
                                if !matches!(row.kind, StmtKind::Expr(_)) {
                                    self.err(row.span, "an example group holds example operations only");
                                }
                            }
                        }
                        _ => self.err(stmt.span, "`examples:` holds `allow:` and `deny:` example groups only"),
                    }
                }
            }
            (SuiteKind::Policy, Directive::Justification) => {
                if !matches!(args, [Expr { kind: ExprKind::Lit(Lit::Str(_)), .. }]) || !kwargs.is_empty() || body.is_some() {
                    self.err(span, "`justification` takes one string: the reason quoted in every denial");
                }
            }
            (SuiteKind::Monitor, Directive::Capture) => {
                if args.is_empty() || !kwargs.is_empty() || body.is_some() {
                    self.err(span, "`capture` takes a comma-separated list of channel expressions (parameters, `result`, or result fields)");
                }
            }
            (SuiteKind::Monitor, Directive::Test) => {
                let alpha = match args {
                    [Expr { kind: ExprKind::Call { func, args: call }, .. }]
                        if name_arg(func) == Some("conformal_martingale") && call.args.is_empty() =>
                    {
                        match call.kwargs.as_slice() {
                            [(key, value)] if key == "alpha" => match &value.kind {
                                ExprKind::Lit(Lit::Float(f)) => Some(*f),
                                _ => None,
                            },
                            [] => Some(DEFAULT_ALPHA),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                match alpha {
                    Some(a) if a > 0.0 && a <= 0.5 => {}
                    Some(_) => self.err(span, "monitor `alpha` must lie in (0, 0.5]"),
                    None => self.err(span, "the implemented monitor test is `test conformal_martingale(alpha=<float literal in (0, 0.5]>)`"),
                }
            }
            (SuiteKind::Monitor, Directive::On) => match args {
                [Expr { kind: ExprKind::Name(verdict), .. }] if matches!(verdict.as_str(), "drifted" | "undecided") && body.is_some() => {
                    for stmt in body.unwrap_or_default() {
                        self.stmt(stmt, false, Owner::Plain, Ctx::Plain);
                    }
                }
                _ => self.err(span, "a monitor reacts with `on drifted:` or `on undecided:` followed by a block; no other verdict exists"),
            },
            (SuiteKind::Subscriber, Directive::Handle) => {
                if args.len() > 1
                    || args.first().is_some_and(|a| name_arg(a).is_none())
                    || body.is_none()
                    || kwargs.iter().any(|(key, _)| key != "!")
                {
                    self.err(span, "`handle` takes an optional binding name, an optional effect row, and a block: `handle event !{fs.write(\"out/**\")}:`");
                }
                if let Some((_, Expr { kind: ExprKind::List(items), .. })) = kwargs.iter().find(|(key, _)| key == "!") {
                    for item in items {
                        let scoped = match &item.kind {
                            ExprKind::Name(_) => true,
                            ExprKind::Call { func, args } => {
                                name_arg(func).is_some()
                                    && args.kwargs.is_empty()
                                    && args.args.iter().all(|a| matches!(a.kind, ExprKind::Lit(Lit::Str(_))))
                            }
                            _ => false,
                        };
                        if !scoped {
                            self.err(item.span, "a handler row entry is an effect path, optionally scoped by string literals: `fs.write(\"out/**\")`");
                        }
                    }
                }
                for stmt in body.unwrap_or_default() {
                    self.stmt(stmt, false, Owner::Plain, Ctx::Plain);
                }
            }
            (SuiteKind::Context, Directive::State) => {
                if states.is_none() {
                    self.err(span, "`state` lists the context's states: `state idle | drafting | done` (the first is initial)");
                }
            }
            (SuiteKind::Context, Directive::Slot) => self.slot_shape(span, args, kwargs, 0),
            (SuiteKind::Context, Directive::Transition) => {
                let from = args.first().and_then(name_arg);
                let to = kwargs.iter().find(|(k, _)| k == "->").and_then(|(_, e)| name_arg(e));
                if from.is_none() || to.is_none() || !kwargs.iter().any(|(k, _)| k == "on") || body.is_none() {
                    self.err(span, "a context transition is `transition <from> -> <to> on <event>(params):` followed by a block");
                }
                if let Some(declared) = states {
                    for state in [from, to].into_iter().flatten() {
                        if !declared.iter().any(|s| s == state) {
                            self.err(span, format!("state `{state}` is not declared by this context's `state` clause"));
                        }
                    }
                }
                for stmt in body.unwrap_or_default() {
                    match &stmt.kind {
                        StmtKind::Def(head) if head.name == "__head" && head.sig_only => self.callable_metadata(head, Owner::Plain),
                        StmtKind::Directive {
                            name: Directive::Replace,
                            args,
                            kwargs,
                            ..
                        } => {
                            if args.first().and_then(name_arg) != Some("slot") {
                                self.err(stmt.span, "a transition rebinds a slot with `replace slot <name> = <expr>`");
                            } else {
                                self.slot_shape(stmt.span, args, kwargs, 1);
                            }
                        }
                        StmtKind::Ensure(_)
                        | StmtKind::Check(_)
                        | StmtKind::Sem { .. } => {}
                        _ => self.err(stmt.span, "a context transition body holds `replace slot …`, `ensure`, and `check` only"),
                    }
                }
            }
            (SuiteKind::Config, Directive::Source) => {}
            (SuiteKind::Container, Directive::Bind) => {
                if args.is_empty() {
                    self.err(span, "`bind <Type> [named \"x\"] [= provider] [lifetime singleton]`");
                }
                let mut rest = args.iter().skip(1);
                while let Some(word) = rest.next() {
                    match name_arg(word) {
                        Some("named") => {
                            if !matches!(rest.next().map(|e| &e.kind), Some(ExprKind::Lit(Lit::Str(_)))) {
                                self.err(span, "`named` takes a string qualifier");
                            }
                        }
                        Some("lifetime") => {
                            if rest.next().and_then(name_arg) != Some("singleton") {
                                self.err(span, LIFETIME_SINGLETON);
                            }
                        }
                        _ => self.err(span, "unexpected word in `bind`; expected `named \"x\"`, `= provider`, or `lifetime singleton`"),
                    }
                }
            }
            (SuiteKind::Container, Directive::Args) => {
                if !matches!(args, [Expr { kind: ExprKind::Name(_), .. }]) {
                    self.err(span, "`args <ArgsSuite>` names one `args` declaration");
                }
            }
            (SuiteKind::Container, Directive::Config) => {
                if !matches!(args, [Expr { kind: ExprKind::Name(_), .. }]) {
                    self.err(span, "`config <ConfigSuite>` names one `config` declaration");
                }
            }
            (SuiteKind::Component, Directive::Inject) => match body {
                Some(block) => {
                    for stmt in block {
                        if !matches!(stmt.kind, StmtKind::Field(_)) {
                            self.err(stmt.span, "an `inject:` block declares typed fields only (`cfg: LedgerConfig`)");
                        }
                    }
                }
                None => self.err(span, "`inject:` takes a block of typed fields"),
            },
            (SuiteKind::Component, Directive::Lifetime) => {
                if args.len() != 1 || args.first().and_then(name_arg) != Some("singleton") {
                    self.err(span, LIFETIME_SINGLETON);
                }
            }
            (SuiteKind::Collector, Directive::Export) => {
                if args.first().and_then(name_arg) != Some("local") || args.len() != 1 || !kwargs.is_empty() {
                    self.err(span, "the implemented collector export is `export local` (written to `.sema/collectors/<name>.json` at run end); other sinks and `path=` are not implemented");
                }
            }
            (SuiteKind::Protocol, Directive::Transition) => {
                if !kwargs.iter().any(|(k, _)| k == "to") {
                    self.err(span, "write a protocol transition as `<state>: <Payload> -> <next> | <other>`");
                }
            }
            _ => {}
        }
    }

    /// `slot <name> = <expr>` (or `replace slot <name> = <expr>`, after the
    /// `slot` word at `args[0]`): the parser reads `<name> = <expr>` as one
    /// keyword pair, so the shape is exactly `at` positional words and one
    /// pair. A `role <r>` before it (`slot base role system = e`) was never
    /// read — the slot holds whatever value the expression yields; message
    /// roles are a `template`'s.
    fn slot_shape(&mut self, span: Span, args: &[Expr], kwargs: &[(String, Expr)], at: usize) {
        if args.get(at + 1).and_then(name_arg) == Some("role") {
            self.err(span, "slot `role` is not read: a context slot holds the value its expression yields (a template's messages keep their own roles) — drop `role <r>`");
            return;
        }
        let pair =
            matches!(kwargs, [(key, _)] if key.chars().all(|c| c.is_alphanumeric() || c == '_'));
        if args.len() != at || !pair {
            self.err(span, "a context slot is `slot <name> = <expr>` (rebound in a transition by `replace slot <name> = <expr>`)");
        }
    }

    /// A monitor's channels against its (local) target. Without `capture` the
    /// whole result is scored, so a struct result — which has no scalar score
    /// — must name its channels. With `capture`, a bare name that is a field
    /// of the struct result abbreviates `result.<name>`, unless the name is
    /// also bound at the call (a parameter or local of the target, a module
    /// name, a builtin): that reading is ambiguous, and every call would fail
    /// with `MonitorError` after the target ran, so it is rejected here.
    fn monitor_result(&mut self, suite: &SuiteDecl, span: Span) {
        let Some(target) = suite.on.as_ref().and_then(|on| match on.as_slice() {
            [name] => Some(name),
            _ => None,
        }) else {
            return;
        };
        let Some(def) = self.module.decls.iter().find_map(|d| match &d.kind {
            DeclKind::Def(def) if &def.name == target => Some(def),
            _ => None,
        }) else {
            return;
        };
        let result_struct = match def.ret.as_ref().map(|ty| &ty.kind) {
            Some(TypeKind::Named { path, .. }) if path.len() == 1 => {
                self.module.decls.iter().find_map(|d| match &d.kind {
                    DeclKind::Struct(s) if s.name == path[0] => Some(s),
                    _ => None,
                })
            }
            _ => None,
        };
        let Some(result_struct) = result_struct else {
            return;
        };
        let captures = suite.body.iter().find_map(|stmt| match &stmt.kind {
            StmtKind::Directive {
                name: Directive::Capture,
                args,
                ..
            } => Some(args),
            _ => None,
        });
        let Some(captures) = captures else {
            self.err(
                span,
                format!(
                    "monitor `{}`: `{target}` returns struct `{}`, which has no scalar score — declare `capture` channels (result fields)",
                    suite.name, result_struct.name
                ),
            );
            return;
        };
        let scope = crate::resolve::module_scope(self.module);
        let mut bound: BTreeSet<String> = def.params.iter().map(|p| p.name.clone()).collect();
        crate::resolve::frame_bindings(&def.body, &mut bound);
        for channel in captures {
            let mut names = Vec::new();
            crate::totality::walk_expr(channel, &mut |node| {
                if let ExprKind::Name(name) = &node.kind {
                    names.push((node.span, name.clone()));
                }
            });
            for (at, name) in names {
                let is_field =
                    name != "result" && result_struct.fields.iter().any(|f| f.name == name);
                let at_call = bound.contains(&name)
                    || scope.declared.contains(&name)
                    || scope.assigned.contains(&name)
                    || crate::prelude::is_prelude_name(&name);
                if is_field && at_call {
                    self.err(
                        at,
                        format!(
                            "monitor `{}`: `{name}` in a capture channel is both a field of `{target}`'s result and a name in scope at the call (parameter, local, module name, or builtin) — write `result.{name}` for the field",
                            suite.name
                        ),
                    );
                }
            }
        }
    }
}

const DEFAULT_ALPHA: f64 = 0.01;

const USE_CONTEXT: &str = "`use context` drives a declared context's transition: `use context <Context>.<transition>(args)`";

const LIFETIME_SINGLETON: &str = "the implemented lifetime is `lifetime singleton` (the DI cache keeps one instance per run); `transient` and `scoped(...)` are not implemented";

fn inline_row_message(name: &Directive) -> String {
    format!("an inline effect row is read only on a subscriber's `handle <name> !{{...}}:`; on `{name}` nothing reads it")
}

/// The message for a directive nothing reads in an executable body.
fn inert_message(name: &Directive) -> String {
    match name {
        Directive::Repair => "`repair` is not implemented: no runtime path reads it; a simulate def's repair loop is driven by its `ensure` clauses (§5.5) — remove the line".to_string(),
        Directive::Differential => "`differential` is not implemented: no translation gate runs a ported def against its source — remove the line".to_string(),
        Directive::Custom(word) => {
            let vocabulary: Vec<&str> = Directive::ALL
                .iter()
                .filter(|directive| directive.in_def_body())
                .map(Directive::as_str)
                .chain(STATEMENT_KEYWORDS.iter().copied())
                .collect();
            format!(
                "unknown statement `{word}` — nothing reads it{}",
                suggest(word, &vocabulary)
            )
        }
        other => {
            let owners: Vec<&str> = SuiteKind::ALL
                .iter()
                .filter(|kind| other.read_in_suite(**kind) && **kind != SuiteKind::Template)
                .map(|kind| kind.as_str())
                .collect();
            if owners.is_empty() {
                format!("`{other}` is not a statement; in an executable body nothing reads it")
            } else {
                format!(
                    "`{other}` is a clause of `{}` declarations; in an executable body nothing reads it",
                    owners.join("`/`")
                )
            }
        }
    }
}

/// The message for a directive a suite kind does not read.
fn unread_suite_clause(kind: SuiteKind, name: &Directive) -> String {
    match (kind, name) {
        (SuiteKind::Policy, Directive::Deny) => "`deny` is not a policy rule — write `forbid` (the denied-example group `deny:` belongs inside `examples:`)".to_string(),
        (SuiteKind::Policy, Directive::Budget) => "policy `budget` rules are not supported: the governor cannot meter a policy scope — cap resources with a `budget` clause on the agent/circuit/simulate def or a `with budget(...)` block".to_string(),
        (SuiteKind::Monitor, Directive::Custom(word)) if word == "baseline" => "monitor `baseline` is not implemented: the martingale calibrates against the monitored stream's own history (§5.9) — remove the line".to_string(),
        (SuiteKind::Subscriber, Directive::Queue) => "subscriber `queue` is not implemented: events are delivered synchronously at the `emit`, in declaration order — remove the line".to_string(),
        (SuiteKind::Container, Directive::Expose) => "container `expose` is not implemented; a container is entered by decorating its entry point with `@Container`".to_string(),
        (SuiteKind::Context, Directive::Custom(word)) if word == "model" => "context `model` is not read: the model is the `by` binding of the simulate def that `use`s the context — remove the line".to_string(),
        _ => {
            let vocabulary: Vec<&str> = Directive::ALL
                .iter()
                .filter(|directive| directive.read_in_suite(kind))
                .map(Directive::as_str)
                .collect();
            let expected = if vocabulary.is_empty() {
                format!("a `{kind}` declaration holds fields and `sem` only")
            } else {
                format!("a `{kind}` declaration reads {}", vocabulary.iter().map(|w| format!("`{w}`")).collect::<Vec<_>>().join(", "))
            };
            format!(
                "`{name}` is not a `{kind}` clause — nothing reads it{} ({expected})",
                suggest(name.as_str(), &vocabulary)
            )
        }
    }
}

/// Keyword-led statements (not directives) a typo of an executable-body
/// line most likely meant, for the "did you mean" of an unknown word.
const STATEMENT_KEYWORDS: &[&str] = &[
    "require",
    "ensure",
    "check",
    "invariant",
    "sem",
    "emit",
    "expect",
    "breakpoint",
];
