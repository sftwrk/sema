//! Certified totality for the exact fragment (LANGUAGE §3.6, D129).
//!
//! A def whose signature preamble carries `ensure total` claims: for every
//! argument satisfying the `require` clauses, evaluation terminates and
//! produces a value — no capability effects, no divergence, no unhandled
//! partiality from the guarded operation classes. The claim is verified by
//! `sema check` AND at load (same verdict, fail-closed): an unprovable claim
//! is a loud error, never a silent acceptance.
//!
//! The verified fragment is EXACT arithmetic (arbitrary-precision `int`,
//! `bool`, `str`, exact collections). Floats are excluded: Sema floats raise
//! typed errors on non-finite results (§ Numerics), so even `+` is partial
//! there. `/` is excluded even on ints (exact-rational-then-`f64` rounding can
//! raise on non-finite). `//`/`%`/`**`/indexing discharge their obligations
//! against `require` facts by normalized AST equality — and only over names
//! never assigned in the body, so a fact cannot be invalidated behind the
//! guard's back. Whitelisted mutating methods are fact-monotone (`append`
//! only grows `len`, dict insertion only adds keys), so facts survive them.
//!
//! Termination: `while` is rejected, `loop until` needs `max_iters`, `for`
//! and comprehensions need a provably finite iterable, recursion (self or
//! mutual) among claiming defs is rejected, and callees must themselves be
//! total: a claiming def, a whitelisted builtin, or an `equation` whose body
//! stays inside the exact math fragment (verified transitively; CAS/limits/
//! integrals/symbolic evaluation are rejected).
//!
//! What this does NOT claim (documented in §3.6): `ResourceLimit`/memory
//! exhaustion are operational faults outside the semantic claim (as in every
//! proof assistant's extracted code), `ensure` postconditions are runtime-
//! checked (a failure is a reported bug, not admitted partiality), and
//! dynamic type errors inside the body are the static type checker's
//! dimension, progressively closed as it grows.

use std::collections::{BTreeMap, BTreeSet};

use sema_core::ast::*;
use sema_core::math_ast::{self, EqItemKind, MathExpr, MathKind};
use sema_core::span::Span;

use crate::check::Diagnostic;

/// True when this expression is the `ensure total` claim payload.
pub fn is_total_claim(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Name(name) if name == "total")
}

/// True when this def's signature preamble claims totality.
pub fn claims_total(def: &FnDef) -> bool {
    callable_signature_preamble(&def.body)
        .iter()
        .any(|stmt| matches!(&stmt.kind, StmtKind::Ensure(e) if is_total_claim(e)))
}

/// Builtin callables that are total on every exact-fragment input.
/// Curated against `prelude.rs` implementations — extend only with a totality
/// argument in the D-log. `min`/`max` require two-plus positional arguments
/// (the one-argument collection forms raise on empty input).
const TOTAL_BUILTINS: &[&str] = &["len", "abs", "range", "bool", "str", "repr", "sum"];

/// Methods callable in total bodies. Chosen to be FACT-MONOTONE: they never
/// shrink `len(...)` and never remove dict keys, so discharged `require`
/// facts stay true across them.
const TOTAL_METHODS: &[&str] = &["append", "get", "keys", "values", "items"];

/// Exact-fragment scalar type names admissible in total signatures.
const EXACT_SCALARS: &[&str] = &["int", "Int", "ZZ", "bool", "str", "None"];

/// Collection constructors admissible in total signatures when their type
/// arguments are exact.
const EXACT_COLLECTIONS: &[&str] = &["list", "tuple", "dict", "set"];

pub fn verify_module(file: &str, src: &str, module: &Module, diags: &mut Vec<Diagnostic>) {
    let cx = ModuleCx::collect(module);
    // Body-position `ensure total` is meaningless (the claim is a signature
    // contract, §5.4) — reject it everywhere, even in non-claiming defs.
    for def in &cx.all_defs {
        reject_body_position_claims(file, src, def, diags);
    }
    // Any module-scope binding named `total` collides with the claim form
    // the same way a local would — reject every route (defs, imports,
    // structs/enums, models, suites, equations) whenever a claim exists.
    if !cx.claiming.is_empty() {
        for decl in &module.decls {
            let clash = match &decl.kind {
                DeclKind::Stmt(stmt) => matches!(
                    &stmt.kind,
                    StmtKind::Assign { target: AssignTarget::Name(n), .. } if n == "total"
                ),
                DeclKind::Def(d) | DeclKind::Provide(d) => d.name == "total",
                DeclKind::Agent(a) => a.callable.name == "total",
                DeclKind::Circuit(c) => c.callable.name == "total",
                DeclKind::Struct(s) => s.name == "total",
                DeclKind::Enum(e) => e.name == "total",
                DeclKind::Trait(s) | DeclKind::Suite(s) => s.name == "total",
                DeclKind::Model { name, .. } => name == "total",
                DeclKind::Equation(eq) => eq.name == "total",
                DeclKind::Import {
                    names,
                    alias,
                    module: path,
                    ..
                } => {
                    alias.as_deref() == Some("total")
                        || names
                            .iter()
                            .flatten()
                            .any(|(n, a)| a.as_deref().unwrap_or(n) == "total")
                        || (alias.is_none()
                            && names.is_none()
                            && path.last().is_some_and(|s| s == "total"))
                }
                _ => false,
            };
            if clash {
                diags.push(Diagnostic::new(
                    file,
                    src,
                    decl.span,
                    "a module-scope binding named `total` makes `ensure total` claims ambiguous — rename it".to_string(),
                ));
            }
        }
    }
    // §3.6 made the omitted row inferrable, so `ensure total` no longer has to
    // insist on the literal `!{}`: a row inference *proves* empty is the same
    // property the explicit token was standing in for. Computed once, and only
    // when some claiming def actually omits its row — the walk is not free, and
    // `verify_module` runs per module at load time as well as at check time.
    // Deliberately module-local, so `sema check` and the loader reach the same
    // verdict on the same file (a cross-module callee is then undetermined,
    // which refuses the claim rather than granting it).
    let inferred = cx
        .claiming
        .iter()
        .any(|def| matches!(def.effects, EffectRow::Inferred))
        .then(|| crate::typecheck::infer_effects(&[module]));
    for def in &cx.claiming {
        // `ensure total` is claimed by NAME — a binding called `total` in
        // scope would make the clause ambiguous (assertion on the variable
        // vs. the claim). Reject the collision instead of reinterpreting.
        if def.params.iter().any(|p| p.name == "total")
            || assigned_names(&def.body).contains("total")
        {
            diags.push(Diagnostic::new(
                file,
                src,
                def.span,
                format!(
                    "`ensure total` on `{}`: a binding named `total` is in scope, making the claim ambiguous — rename the binding",
                    def.name
                ),
            ));
            continue;
        }
        Verifier {
            file,
            src,
            cx: &cx,
            inferred: inferred.as_ref(),
            diags,
        }
        .verify_def(def);
    }
    // Reject recursion among claiming defs: any cycle in the call graph
    // restricted to claiming defs (self-loops included).
    reject_claiming_cycles(file, src, &cx, diags);
}

/// Module-level context shared by all verifications.
struct ModuleCx<'a> {
    all_defs: Vec<&'a FnDef>,
    claiming: Vec<&'a FnDef>,
    claiming_names: BTreeSet<&'a str>,
    equations: BTreeMap<&'a str, &'a math_ast::EquationDef>,
    structs: BTreeMap<&'a str, &'a StructDecl>,
    enums: BTreeMap<&'a str, &'a EnumDecl>,
    stream_defs: BTreeSet<&'a str>,
}

impl<'a> ModuleCx<'a> {
    fn collect(module: &'a Module) -> ModuleCx<'a> {
        let mut cx = ModuleCx {
            all_defs: Vec::new(),
            claiming: Vec::new(),
            claiming_names: BTreeSet::new(),
            equations: BTreeMap::new(),
            structs: BTreeMap::new(),
            enums: BTreeMap::new(),
            stream_defs: BTreeSet::new(),
        };
        for decl in &module.decls {
            match &decl.kind {
                DeclKind::Def(def) => {
                    cx.all_defs.push(def);
                    if def.stream {
                        cx.stream_defs.insert(def.name.as_str());
                    }
                    if claims_total(def) {
                        cx.claiming.push(def);
                        cx.claiming_names.insert(def.name.as_str());
                    }
                }
                DeclKind::Equation(eq) => {
                    cx.equations.insert(eq.name.as_str(), eq);
                }
                DeclKind::Struct(s) => {
                    cx.structs.insert(s.name.as_str(), s);
                }
                DeclKind::Enum(e) => {
                    cx.enums.insert(e.name.as_str(), e);
                }
                _ => {}
            }
        }
        cx
    }
}

fn reject_body_position_claims(file: &str, src: &str, def: &FnDef, diags: &mut Vec<Diagnostic>) {
    let preamble = callable_signature_preamble_len(&def.body);
    walk_stmts(&def.body[preamble..], &mut |stmt| {
        if let StmtKind::Ensure(e) = &stmt.kind {
            if is_total_claim(e) {
                diags.push(Diagnostic::new(
                    file,
                    src,
                    stmt.span,
                    "`ensure total` is a signature contract (§5.4): move it into the leading clause block of the def".to_string(),
                ));
            }
        }
    });
}

fn reject_claiming_cycles(file: &str, src: &str, cx: &ModuleCx, diags: &mut Vec<Diagnostic>) {
    // Edges: claiming def -> called claiming def. DFS cycle detection.
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for def in &cx.claiming {
        let callees = collect_called_names(&def.body);
        edges.insert(
            def.name.clone(),
            callees
                .into_iter()
                .filter(|name| cx.claiming_names.contains(name.as_str()))
                .collect(),
        );
    }
    let mut done: BTreeSet<String> = BTreeSet::new();
    for def in &cx.claiming {
        let mut stack: Vec<&str> = Vec::new();
        if find_cycle(&def.name, &edges, &mut stack, &mut done) {
            diags.push(Diagnostic::new(
                file,
                src,
                def.span,
                format!(
                    "`ensure total` on `{}`: recursion among total defs is not in the v1 fragment (no termination measures yet, D129) — rewrite iteratively (`for` over `range`)",
                    def.name
                ),
            ));
        }
    }
}

fn find_cycle<'a>(
    node: &'a str,
    edges: &'a BTreeMap<String, BTreeSet<String>>,
    stack: &mut Vec<&'a str>,
    done: &mut BTreeSet<String>,
) -> bool {
    if stack.contains(&node) {
        return true;
    }
    if done.contains(node) {
        return false;
    }
    stack.push(node);
    let cyclic = edges
        .get(node)
        .map(|next| next.iter().any(|n| find_cycle(n, edges, stack, done)))
        .unwrap_or(false);
    stack.pop();
    done.insert(node.to_string());
    cyclic
}

fn collect_called_names(block: &[Stmt]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    walk_stmts(block, &mut |stmt| {
        walk_stmt_exprs(stmt, &mut |expr| {
            if let ExprKind::Call { func, .. } = &expr.kind {
                if let ExprKind::Name(name) = &func.kind {
                    out.insert(name.clone());
                }
            }
        });
    });
    out
}

/// A normalized `require` fact: `lhs <op> rhs` with both sides kept as AST.
struct Fact<'a> {
    op: BinOp,
    left: &'a Expr,
    right: &'a Expr,
}

struct Verifier<'a, 'd> {
    file: &'a str,
    src: &'a str,
    cx: &'a ModuleCx<'a>,
    /// Module-local effect inference, present only when some claiming def
    /// omitted its row.
    inferred: Option<&'a crate::effect_infer::EffectSummary>,
    diags: &'d mut Vec<Diagnostic>,
}

impl<'a, 'd> Verifier<'a, 'd> {
    fn err(&mut self, span: Span, message: String) {
        self.diags
            .push(Diagnostic::new(self.file, self.src, span, message));
    }

    fn verify_def(&mut self, def: &FnDef) {
        let claim = format!("`ensure total` on `{}`", def.name);
        // 1. Model-backed / generator / signature forms cannot be total.
        if def.simulate || def.by.is_some() {
            self.err(def.span, format!("{claim}: `simulate`/`by <model>` defs are model-backed (nondeterministic, `model.invoke`) and cannot claim totality"));
            return;
        }
        if def.stream {
            self.err(def.span, format!("{claim}: `stream` defs are generators; a generator's consumer, not its definition, determines termination"));
            return;
        }
        if def.from.is_some() || def.sig_only {
            self.err(
                def.span,
                format!("{claim}: ported/signature-only defs carry no verifiable body"),
            );
            return;
        }
        // 2. Empty effect row — declared, or proven empty by inference.
        match &def.effects {
            EffectRow::Declared(row) if row.is_empty() => {}
            // A non-empty row and the all-effects wildcard fail alike: both
            // claim capability, and capability is what totality rules out.
            EffectRow::Declared(_) | EffectRow::Wildcard(_) => {
                self.err(def.span, format!("{claim}: the effect row must be the deterministic core `!{{}}` — capability operations can block, fail, or diverge"));
                return;
            }
            // An omitted row is inferred (§3.6), and a row inference *proves*
            // empty is exactly the property `!{}` was standing in for — so it
            // satisfies the claim. Anything inference could not determine does
            // not: totality is a public claim, and an unproven row is not a
            // proof of purity.
            EffectRow::Inferred => match self.inferred.and_then(|rows| rows.row(0, def.span)) {
                Some(row) if row.is_provably_pure() => {}
                Some(crate::effect_infer::InferredRow::Row(row)) => {
                    self.err(def.span, format!(
                        "{claim}: inference derives the effect row `!{{{}}}` — capability operations can block, fail, or diverge",
                        row.iter().cloned().collect::<Vec<_>>().join(", ")
                    ));
                    return;
                }
                Some(crate::effect_infer::InferredRow::Unknown(reason, _)) => {
                    self.err(def.span, format!(
                        "{claim}: declare the explicit `!{{}}` row — inference cannot prove this body pure ({})",
                        crate::effect_infer::describe(*reason)
                    ));
                    return;
                }
                None => {
                    self.err(def.span, format!("{claim}: declare the explicit `!{{}}` row; totality is a public claim and its purity half was not inferred here"));
                    return;
                }
            },
        }
        // 3. Exact-fragment signature: every param and the return annotated.
        for param in &def.params {
            if param.kind != ParamKind::Normal {
                self.err(
                    param.span,
                    format!("{claim}: `*args`/`**kwargs` are not in the exact fragment"),
                );
                return;
            }
            match &param.ty {
                Some(ty) if self.exact_type(ty) => {}
                Some(ty) => {
                    self.err(ty.span, format!("{claim}: parameter `{}` has a non-exact type — the v1 fragment is arbitrary-precision `int`, `bool`, `str`, and exact collections (floats raise typed non-finite errors, §Numerics)", param.name));
                    return;
                }
                None => {
                    self.err(
                        param.span,
                        format!(
                            "{claim}: parameter `{}` needs an explicit exact type annotation",
                            param.name
                        ),
                    );
                    return;
                }
            }
        }
        match &def.ret {
            Some(ty) if self.exact_type(ty) => {}
            Some(ty) => {
                self.err(
                    ty.span,
                    format!("{claim}: the return type is not in the exact fragment"),
                );
                return;
            }
            None => {
                self.err(
                    def.span,
                    format!("{claim}: declare an explicit exact return type"),
                );
                return;
            }
        }
        // 4. Body verification with require-facts.
        let preamble_len = callable_signature_preamble_len(&def.body);
        let assigned = assigned_names(&def.body);
        let facts = collect_facts(&def.body[..preamble_len], &assigned);
        let finite = finite_locals(def, &self.cx.claiming_names, &assigned);
        let mut cx = BodyCx {
            claim: &claim,
            def,
            facts,
            assigned,
            finite,
        };
        for stmt in &def.body[preamble_len..] {
            self.verify_stmt(stmt, &mut cx);
        }
        for stmt in &def.body[..preamble_len] {
            // Preamble clause expressions are evaluated at the boundary too
            // (except the claim itself) — same fragment rules apply.
            match &stmt.kind {
                StmtKind::Ensure(e) if is_total_claim(e) => {}
                StmtKind::Require(e) | StmtKind::Ensure(e) | StmtKind::Check(e) => {
                    self.verify_expr(e, &mut cx)
                }
                _ => {}
            }
        }
    }

    fn exact_type(&self, ty: &Type) -> bool {
        self.exact_type_seen(ty, &mut BTreeSet::new())
    }

    /// Recursive exactness: user structs/enums qualify only when every field
    /// and every variant payload is itself exact. Recursive types are fine
    /// (values are finite in a strict language); the `seen` set terminates
    /// the walk.
    fn exact_type_seen(&self, ty: &Type, seen: &mut BTreeSet<String>) -> bool {
        match &ty.kind {
            TypeKind::None => true,
            TypeKind::Tuple(items) => items.iter().all(|t| self.exact_type_seen(t, seen)),
            TypeKind::Union(items) => items.iter().all(|ty| self.exact_type_seen(ty, seen)),
            TypeKind::Fn { .. } => false,
            TypeKind::Named { path, args } => {
                if path.len() != 1 {
                    return false;
                }
                let name = path[0].as_str();
                if EXACT_SCALARS.contains(&name) {
                    return args.is_empty();
                }
                if EXACT_COLLECTIONS.contains(&name) {
                    return args.iter().all(|t| self.exact_type_seen(t, seen));
                }
                if !args.is_empty() {
                    return false; // generic user types are not in the v1 fragment
                }
                if seen.contains(name) {
                    return true; // recursive mention already under validation
                }
                if let Some(s) = self.cx.structs.get(name) {
                    seen.insert(name.to_string());
                    return s.fields.iter().all(|f| self.exact_type_seen(&f.ty, seen));
                }
                if let Some(e) = self.cx.enums.get(name) {
                    seen.insert(name.to_string());
                    return e.variants.iter().all(|v| {
                        v.params.iter().all(|p| match &p.ty {
                            Some(t) => self.exact_type_seen(t, seen),
                            None => false,
                        })
                    });
                }
                false
            }
        }
    }

    fn verify_stmt(&mut self, stmt: &Stmt, cx: &mut BodyCx) {
        match &stmt.kind {
            StmtKind::Expr(e) | StmtKind::Return(Some(e)) => self.verify_expr(e, cx),
            StmtKind::Return(None) | StmtKind::Pass | StmtKind::Break | StmtKind::Continue => {}
            StmtKind::Assign { target, value, .. } => {
                self.verify_expr(value, cx);
                if let AssignTarget::Expr(t) = target {
                    match &t.kind {
                        // Write-position subscripts differ from reads:
                        // `d[k] = v` on a dict is pure INSERTION — total and
                        // fact-monotone (it can only add keys) — but ONLY
                        // when the key provably matches the dict's declared
                        // key type (typed dict keys reject mismatches at
                        // runtime). `xs[i] = v` on a sequence raises
                        // out-of-range and needs the same facts as a read.
                        ExprKind::Index { obj, index } => {
                            if !self.dict_insert_total(obj, index, cx) {
                                self.discharge_index(t.span, obj, index, cx);
                            }
                            self.verify_expr(obj, cx);
                            self.verify_expr(index, cx);
                        }
                        _ => self.verify_expr(t, cx),
                    }
                }
            }
            StmtKind::Yield(_) => {
                // Unreachable behind the `stream` rejection, kept as belt.
                self.err(stmt.span, format!("{}: `yield` is a generator construct", cx.claim));
            }
            StmtKind::If { arms, else_ } => {
                for (cond, block) in arms {
                    self.verify_expr(cond, cx);
                    for s in block {
                        self.verify_stmt(s, cx);
                    }
                }
                if let Some(block) = else_ {
                    for s in block {
                        self.verify_stmt(s, cx);
                    }
                }
            }
            StmtKind::While { .. } => self.err(
                stmt.span,
                format!("{}: `while` is unbounded — use `for` over a finite iterable or `loop until ... max_iters=N`", cx.claim),
            ),
            StmtKind::LoopUntil {
                cond,
                max_iters,
                body,
            } => {
                match max_iters {
                    Some(bound) => self.verify_expr(bound, cx),
                    None => self.err(
                        stmt.span,
                        format!("{}: `loop until` without `max_iters` is unbounded", cx.claim),
                    ),
                }
                self.verify_expr(cond, cx);
                for s in body {
                    self.verify_stmt(s, cx);
                }
            }
            StmtKind::For { iter, body, .. } => {
                if !self.finite_iterable(iter, cx) {
                    self.err(
                        iter.span,
                        format!("{}: cannot prove this iterable is finite — iterate a literal, `range(...)`, an exact-collection parameter, or a total callee's collection result", cx.claim),
                    );
                }
                self.verify_expr(iter, cx);
                for s in body {
                    self.verify_stmt(s, cx);
                }
            }
            StmtKind::Match { scrutinee, arms } => {
                self.verify_expr(scrutinee, cx);
                let exhaustive = arms.last().is_some_and(|arm| {
                    arm.guard.is_none()
                        && matches!(arm.pattern.kind, PatternKind::Wildcard | PatternKind::Bind(_))
                });
                if !exhaustive {
                    self.err(
                        stmt.span,
                        format!("{}: `match` needs a trailing irrefutable arm (`_` or a bare binding) — a fall-through raises at runtime", cx.claim),
                    );
                }
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.verify_expr(guard, cx);
                    }
                    for s in &arm.body {
                        self.verify_stmt(s, cx);
                    }
                }
            }
            StmtKind::With { head, body } => {
                match head {
                    WithHead::Policy(e) => self.verify_expr(e, cx),
                    WithHead::Bind { value, .. } | WithHead::Expr { value, .. } => {
                        self.verify_expr(value, cx)
                    }
                }
                for s in body {
                    self.verify_stmt(s, cx);
                }
            }
            StmtKind::Expect {
                head,
                body,
                excepts,
            } => {
                match head {
                    ExpectHead::Bind { value, .. } => self.verify_expr(value, cx),
                    ExpectHead::Expr(e) => self.verify_expr(e, cx),
                }
                for s in body {
                    self.verify_stmt(s, cx);
                }
                for arm in excepts {
                    for s in &arm.body {
                        self.verify_stmt(s, cx);
                    }
                }
            }
            StmtKind::Require(e) | StmtKind::Invariant(e) | StmtKind::Check(e) => {
                self.verify_expr(e, cx)
            }
            StmtKind::Ensure(e) => {
                // Body-position `ensure total` is rejected module-wide already.
                if !is_total_claim(e) {
                    self.verify_expr(e, cx);
                }
            }
            StmtKind::Sem { .. } | StmtKind::Breakpoint { .. } => {}
            StmtKind::EquationBlock(items) => {
                for item in items {
                    self.verify_eq_item(item, cx.claim);
                }
            }
            StmtKind::Emit { .. } => self.err(
                stmt.span,
                format!("{}: `emit` is an event effect", cx.claim),
            ),
            StmtKind::Field(_) | StmtKind::Def(_) | StmtKind::Foreign { .. } => self.err(
                stmt.span,
                format!("{}: nested definitions and foreign blocks are not in the v1 fragment", cx.claim),
            ),
            StmtKind::Directive { name, .. } => self.err(
                stmt.span,
                format!("{}: `{name}` directives are not in the total fragment", cx.claim),
            ),
        }
    }

    fn verify_expr(&mut self, expr: &Expr, cx: &mut BodyCx) {
        match &expr.kind {
            ExprKind::Lit(Lit::Float(_)) => self.err(
                expr.span,
                format!("{}: float literals are outside the exact fragment (float arithmetic raises typed non-finite errors, §Numerics)", cx.claim),
            ),
            ExprKind::Lit(_) | ExprKind::Name(_) => {}
            ExprKind::FString(parts) => {
                for part in parts {
                    if let FStringPart::Expr { expr, format } = part {
                        if format.is_some() {
                            self.err(
                                expr.span,
                                format!("{}: format specs can reject flags at runtime — format outside the total def or drop the spec", cx.claim),
                            );
                        }
                        self.verify_expr(expr, cx);
                    }
                }
            }
            ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
                for item in items {
                    self.verify_expr(item, cx);
                }
            }
            ExprKind::Dict(pairs) => {
                for (k, v) in pairs {
                    self.verify_expr(k, cx);
                    self.verify_expr(v, cx);
                }
            }
            ExprKind::Attr { obj, .. } => self.verify_expr(obj, cx),
            ExprKind::Index { obj, index } => {
                self.discharge_index(expr.span, obj, index, cx);
                self.verify_expr(obj, cx);
                self.verify_expr(index, cx);
            }
            ExprKind::Slice {
                obj,
                start,
                stop,
                step,
            } => {
                // Sequence slicing clamps like Python; a zero step raises.
                if let Some(step) = step {
                    if !matches!(&step.kind, ExprKind::Lit(Lit::Int(n)) if *n != 0) {
                        self.err(step.span, format!("{}: slice step must be a nonzero integer literal", cx.claim));
                    }
                }
                for part in [Some(obj), start.as_ref(), stop.as_ref(), step.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    self.verify_expr(part, cx);
                }
            }
            ExprKind::Call { func, args } => self.verify_call(expr.span, func, args, cx),
            ExprKind::Unary { op, expr: inner } => {
                match op {
                    UnaryOp::SemNot => self.err(
                        expr.span,
                        format!("{}: semantic negation is model-backed", cx.claim),
                    ),
                    UnaryOp::Not | UnaryOp::TruthNot | UnaryOp::Neg | UnaryOp::BitNot => {}
                }
                self.verify_expr(inner, cx);
            }
            ExprKind::Binary { op, left, right } => {
                self.verify_binary(expr.span, *op, left, right, cx);
                self.verify_expr(left, cx);
                self.verify_expr(right, cx);
            }
            ExprKind::Cond { then, cond, else_ } => {
                self.verify_expr(cond, cx);
                self.verify_expr(then, cx);
                self.verify_expr(else_, cx);
            }
            ExprKind::Is { value, .. } => self.verify_expr(value, cx),
            ExprKind::Comprehension {
                key,
                value,
                iter,
                cond,
                ..
            } => {
                if !self.finite_iterable(iter, cx) {
                    self.err(
                        iter.span,
                        format!("{}: cannot prove this comprehension's iterable is finite", cx.claim),
                    );
                }
                self.verify_expr(iter, cx);
                self.verify_expr(key, cx);
                if let Some(v) = value {
                    self.verify_expr(v, cx);
                }
                if let Some(c) = cond {
                    self.verify_expr(c, cx);
                }
            }
            ExprKind::Spread(inner) => self.verify_expr(inner, cx),
            ExprKind::Lambda { .. } => self.err(
                expr.span,
                format!("{}: higher-order values are not in the v1 fragment (row polymorphism is the documented gap, D129)", cx.claim),
            ),
            ExprKind::Sim { .. }
            | ExprKind::SemIndex { .. }
            | ExprKind::Semantics(_)
            | ExprKind::Validate { .. } => self.err(
                expr.span,
                format!("{}: semantic operations are model-backed", cx.claim),
            ),
            ExprKind::Tap { .. } => self.err(
                expr.span,
                format!("{}: collector taps are observation effects", cx.claim),
            ),
            ExprKind::Try(_) => self.err(
                expr.span,
                format!("{}: postfix `?` propagates a typed error — handle it or restructure", cx.claim),
            ),
            ExprKind::Parallel { .. }
            | ExprKind::ParallelComprehension(_)
            | ExprKind::Spawn(_) => self.err(
                expr.span,
                format!("{}: concurrency constructs are process effects", cx.claim),
            ),
            ExprKind::Inject { .. } => self.err(
                expr.span,
                format!("{}: dependency injection resolves at runtime", cx.claim),
            ),
            ExprKind::SqlString(_) => self.err(
                expr.span,
                format!("{}: sql templates target the db effect path", cx.claim),
            ),
        }
    }

    fn verify_call(&mut self, span: Span, func: &Expr, args: &CallArgs, cx: &mut BodyCx) {
        for arg in &args.args {
            self.verify_expr(arg, cx);
        }
        for (_, arg) in &args.kwargs {
            self.verify_expr(arg, cx);
        }
        match &func.kind {
            ExprKind::Name(name) => {
                if self.cx.claiming_names.contains(name.as_str()) {
                    return; // verified total def (cycles rejected separately)
                }
                if let Some(eq) = self.cx.equations.get(name.as_str()) {
                    let items: Vec<_> = eq.body.clone();
                    for item in &items {
                        self.verify_eq_item(item, cx.claim);
                    }
                    return;
                }
                if TOTAL_BUILTINS.contains(&name.as_str()) {
                    return;
                }
                if name == "min" || name == "max" {
                    if args.args.len() >= 2 {
                        return; // n-ary form is total; 1-arg collection form raises on empty
                    }
                    self.err(span, format!("{}: `{name}` over a collection raises on empty input — use the two-argument form or guard with `require len(...) > 0` and restructure", cx.claim));
                    return;
                }
                self.err(
                    span,
                    format!("{}: callee `{name}` is not verifiable — total defs may call other `ensure total` defs in this module, module `equation`s in the exact fragment, or the builtin whitelist ({})", cx.claim, TOTAL_BUILTINS.join(", ")),
                );
            }
            ExprKind::Attr { obj, name } => {
                if TOTAL_METHODS.contains(&name.as_str()) {
                    if name == "get" && args.args.len() != 2 {
                        self.err(
                            span,
                            format!(
                                "{}: `.get` needs an explicit default (two arguments) to be total",
                                cx.claim
                            ),
                        );
                    }
                    self.verify_expr(obj, cx);
                    return;
                }
                self.err(
                    span,
                    format!(
                        "{}: method `.{name}` is not in the fact-monotone whitelist ({})",
                        cx.claim,
                        TOTAL_METHODS.join(", ")
                    ),
                );
            }
            _ => self.err(
                span,
                format!("{}: computed callees are not in the v1 fragment", cx.claim),
            ),
        }
    }

    fn verify_binary(&mut self, span: Span, op: BinOp, left: &Expr, right: &Expr, cx: &mut BodyCx) {
        match op {
            BinOp::Div => self.err(
                span,
                format!("{}: `/` computes the exact rational then rounds through `f64` and can raise on non-finite results (§Numerics) — use `//` with a nonzero guard", cx.claim),
            ),
            BinOp::FloorDiv | BinOp::Mod => {
                if !self.discharged_nonzero(right, cx) {
                    self.err(
                        span,
                        format!("{}: divisor must be a nonzero integer literal or discharged by a `require` fact over never-assigned names (e.g. `require len(xs) > 0`)", cx.claim),
                    );
                }
            }
            BinOp::Pow | BinOp::Shl | BinOp::Shr => {
                if !self.discharged_nonneg(right, cx) {
                    self.err(
                        span,
                        format!("{}: the right operand of `{}` must be a non-negative integer literal or discharged by a `require` fact (negative values leave the exact fragment)", cx.claim, if op == BinOp::Pow { "**" } else { "shift" }),
                    );
                }
            }
            BinOp::SemLt | BinOp::SemGt | BinOp::SemLe | BinOp::SemGe | BinOp::SemNe
            | BinOp::SemIn | BinOp::SemAdd | BinOp::SemSub | BinOp::SemAnd | BinOp::SemOr
            | BinOp::SemXor => self.err(
                span,
                format!("{}: semantic operators are model-backed", cx.claim),
            ),
            _ => {
                let _ = (left, right);
            }
        }
    }

    /// `E // D`, `E % D`: D provably nonzero?
    fn discharged_nonzero(&self, divisor: &Expr, cx: &BodyCx) -> bool {
        if let ExprKind::Lit(Lit::Int(n)) = &divisor.kind {
            return *n != 0;
        }
        if !names_unassigned(divisor, &cx.assigned) {
            return false;
        }
        cx.facts.iter().any(|fact| {
            let (expr, op, bound) = match orient(fact, divisor) {
                Some(t) => t,
                None => return false,
            };
            let _ = expr;
            match op {
                BinOp::Gt => bound >= 0,
                BinOp::GtEq => bound >= 1,
                BinOp::NotEq => bound == 0,
                BinOp::Lt => bound <= 0,
                BinOp::LtEq => bound <= -1,
                _ => false,
            }
        })
    }

    /// Exponent / shift count provably >= 0?
    fn discharged_nonneg(&self, operand: &Expr, cx: &BodyCx) -> bool {
        if let ExprKind::Lit(Lit::Int(n)) = &operand.kind {
            return *n >= 0;
        }
        if !names_unassigned(operand, &cx.assigned) {
            return false;
        }
        cx.facts.iter().any(|fact| match orient(fact, operand) {
            Some((_, BinOp::Gt, bound)) => bound >= -1,
            Some((_, BinOp::GtEq, bound)) => bound >= 0,
            Some((_, BinOp::Eq, bound)) => bound >= 0,
            _ => false,
        })
    }

    /// `d[k] = v`: total insertion iff `d` is a `dict[K, _]`-annotated
    /// parameter and `k` provably has key type `K` — a matching literal, or
    /// a parameter annotated exactly `K`. Typed dict keys reject mismatched
    /// or unhashable keys at runtime, so anything weaker must fall back to
    /// the membership-fact path.
    fn dict_insert_total(&self, obj: &Expr, index: &Expr, cx: &BodyCx) -> bool {
        let ExprKind::Name(name) = &obj.kind else {
            return false;
        };
        let Some(param) = cx.def.params.iter().find(|p| &p.name == name) else {
            return false;
        };
        let key_ty = match &param.ty {
            Some(ty) => match &ty.kind {
                TypeKind::Named { path, args }
                    if path.len() == 1 && path[0] == "dict" && args.len() == 2 =>
                {
                    match &args[0].kind {
                        TypeKind::Named { path, args } if path.len() == 1 && args.is_empty() => {
                            path[0].as_str()
                        }
                        _ => return false,
                    }
                }
                _ => return false,
            },
            None => return false,
        };
        match &index.kind {
            ExprKind::Lit(Lit::Int(_)) => matches!(key_ty, "int" | "Int" | "ZZ"),
            ExprKind::Lit(Lit::Str(_)) => key_ty == "str",
            ExprKind::Lit(Lit::Bool(_)) => key_ty == "bool",
            ExprKind::Name(key_name) => cx.def.params.iter().any(|p| {
                &p.name == key_name
                    && matches!(&p.ty, Some(ty) if matches!(&ty.kind,
                        TypeKind::Named { path, args } if path.len() == 1
                            && args.is_empty() && path[0] == key_ty))
            }),
            _ => false,
        }
    }

    /// `obj[index]`: dict membership or list/str index-range facts. The
    /// container's kind comes from its parameter annotation — discharge is
    /// only possible for annotated, never-assigned containers.
    fn discharge_index(&mut self, span: Span, obj: &Expr, index: &Expr, cx: &mut BodyCx) {
        let container = match &obj.kind {
            ExprKind::Name(name) if !cx.assigned.contains(name) => {
                cx.def.params.iter().find(|p| &p.name == name)
            }
            _ => None,
        };
        let kind = container
            .and_then(|p| p.ty.as_ref())
            .and_then(|ty| match &ty.kind {
                TypeKind::Named { path, .. } if path.len() == 1 => Some(path[0].as_str()),
                _ => None,
            });
        let ok = match kind {
            Some("dict") => cx
                .facts
                .iter()
                .any(|f| f.op == BinOp::In && expr_eq(f.left, index) && expr_eq(f.right, obj)),
            Some("list") | Some("tuple") | Some("str") => {
                let len_of_obj = |e: &Expr| {
                    matches!(&e.kind, ExprKind::Call { func, args }
                    if matches!(&func.kind, ExprKind::Name(n) if n == "len")
                        && args.args.len() == 1 && expr_eq(&args.args[0], obj))
                };
                match &index.kind {
                    ExprKind::Lit(Lit::Int(n)) if *n >= 0 => cx.facts.iter().any(|f| {
                        // len(obj) > n  (or >= n+1)
                        len_of_obj(f.left)
                            && matches!((f.op, &f.right.kind), (BinOp::Gt, ExprKind::Lit(Lit::Int(b))) if *b >= *n)
                            || len_of_obj(f.left)
                                && matches!((f.op, &f.right.kind), (BinOp::GtEq, ExprKind::Lit(Lit::Int(b))) if *b >= *n + 1)
                    }),
                    ExprKind::Lit(Lit::Int(n)) => {
                        // negative literal -k: len(obj) >= k
                        let k = -*n;
                        cx.facts.iter().any(|f| {
                            len_of_obj(f.left)
                                && matches!((f.op, &f.right.kind), (BinOp::GtEq, ExprKind::Lit(Lit::Int(b))) if *b >= k)
                                || len_of_obj(f.left)
                                    && matches!((f.op, &f.right.kind), (BinOp::Gt, ExprKind::Lit(Lit::Int(b))) if *b >= k - 1)
                        })
                    }
                    _ => {
                        names_unassigned(index, &cx.assigned)
                            && self.fact_nonneg_index(index, cx)
                            && cx.facts.iter().any(|f| {
                                // index < len(obj)   |   len(obj) > index
                                (f.op == BinOp::Lt && expr_eq(f.left, index) && len_of_obj(f.right))
                                    || (f.op == BinOp::Gt && len_of_obj(f.left) && expr_eq(f.right, index))
                            })
                    }
                }
            }
            _ => false,
        };
        if !ok {
            self.err(
                span,
                format!("{}: indexing needs `require` facts over never-assigned names — dict: `require k in d`; sequence: `require i >= 0` and `require i < len(xs)` (or a literal index with `require len(xs) > N`)", cx.claim),
            );
        }
    }

    fn fact_nonneg_index(&self, index: &Expr, cx: &BodyCx) -> bool {
        cx.facts.iter().any(|fact| match orient(fact, index) {
            Some((_, BinOp::GtEq, bound)) => bound >= 0,
            Some((_, BinOp::Gt, bound)) => bound >= -1,
            _ => false,
        })
    }

    /// Positive finiteness proof for `for`/comprehension iterables.
    fn finite_iterable(&self, iter: &Expr, cx: &BodyCx) -> bool {
        match &iter.kind {
            ExprKind::List(_)
            | ExprKind::Tuple(_)
            | ExprKind::Set(_)
            | ExprKind::Dict(_)
            | ExprKind::Lit(Lit::Str(_))
            | ExprKind::Comprehension { .. } => true,
            ExprKind::Name(name) => {
                let param_collection = cx.def.params.iter().any(|p| {
                    &p.name == name
                        && !cx.assigned.contains(name)
                        && p.ty.as_ref().is_some_and(|ty| match &ty.kind {
                            TypeKind::Named { path, .. } if path.len() == 1 => {
                                EXACT_COLLECTIONS.contains(&path[0].as_str()) || path[0] == "str"
                            }
                            TypeKind::Tuple(_) => true,
                            _ => false,
                        })
                });
                param_collection || cx.finite.contains(name)
            }
            ExprKind::Call { func, args } => match &func.kind {
                ExprKind::Name(name) if name == "range" => true,
                ExprKind::Name(name) if self.cx.claiming_names.contains(name.as_str()) => {
                    // Total callee returning an exact collection.
                    self.cx
                        .claiming
                        .iter()
                        .find(|d| &d.name == name)
                        .and_then(|d| d.ret.as_ref())
                        .is_some_and(|ty| match &ty.kind {
                            TypeKind::Named { path, .. } if path.len() == 1 => {
                                EXACT_COLLECTIONS.contains(&path[0].as_str()) || path[0] == "str"
                            }
                            TypeKind::Tuple(_) => true,
                            _ => false,
                        })
                }
                ExprKind::Attr { obj, name }
                    if matches!(name.as_str(), "keys" | "values" | "items") =>
                {
                    args.args.is_empty() && self.finite_iterable(obj, cx)
                }
                _ => false,
            },
            ExprKind::Slice { obj, .. } => self.finite_iterable(obj, cx),
            _ => false,
        }
    }

    /// Equation bodies reachable from total defs: the exact math fragment.
    fn verify_eq_item(&mut self, item: &math_ast::EqItem, claim: &str) {
        match &item.kind {
            EqItemKind::Define { expr, .. } | EqItemKind::Return(expr) | EqItemKind::Expr(expr) => {
                self.verify_math(expr, claim)
            }
        }
    }

    fn verify_math(&mut self, expr: &MathExpr, claim: &str) {
        use math_ast::{BigOpKind, MathBin, MathUnary};
        match &expr.kind {
            MathKind::Int(_) | MathKind::BigInt(_) | MathKind::Decimal(_) | MathKind::Bool(_)
            | MathKind::Name(_) => {}
            MathKind::Str(_) => self.math_err(expr, claim, "symbolic variables enter CAS evaluation, which is not verified total"),
            MathKind::Infinity => self.math_err(expr, claim, "∞ is not a value of the exact fragment"),
            MathKind::List(items) | MathKind::Tuple(items) => {
                for item in items {
                    self.verify_math(item, claim);
                }
            }
            MathKind::Range { lo, hi } => {
                self.verify_math(lo, claim);
                self.verify_math(hi, claim);
            }
            MathKind::Unary { op, expr: inner } => {
                match op {
                    MathUnary::Neg | MathUnary::Not => self.verify_math(inner, claim),
                    _ => self.math_err(expr, claim, "this operator is outside the exact fragment"),
                }
            }
            MathKind::Binary { op, left, right } => {
                match op {
                    MathBin::Add | MathBin::Sub | MathBin::Mul
                    | MathBin::Eq | MathBin::Ne | MathBin::Lt | MathBin::Le
                    | MathBin::Gt | MathBin::Ge | MathBin::And | MathBin::Or => {}
                    MathBin::Div | MathBin::FloorDiv | MathBin::Mod => {
                        // All three raise on a zero divisor, and equations
                        // carry no `require` clauses to discharge against —
                        // demand a nonzero literal. Decimal text is checked
                        // on the mantissa only: `0e5` is still zero, so the
                        // exponent must not count as a nonzero digit.
                        let nonzero_mantissa = |text: &str| {
                            text.split(['e', 'E'])
                                .next()
                                .unwrap_or("")
                                .chars()
                                .any(|c| c.is_ascii_digit() && c != '0')
                        };
                        let literal_nonzero = matches!(&right.kind, MathKind::Int(n) if *n != 0)
                            || matches!(&right.kind, MathKind::BigInt(text) if nonzero_mantissa(text))
                            || matches!(&right.kind, MathKind::Decimal(text) if nonzero_mantissa(text));
                        if !literal_nonzero {
                            self.math_err(expr, claim, "equation division needs a nonzero literal divisor (equations carry no `require` clauses to discharge against)");
                        }
                    }
                    MathBin::Pow => {
                        if !matches!(&right.kind, MathKind::Int(n) if *n >= 0) {
                            self.math_err(expr, claim, "equation `^` needs a non-negative integer literal exponent");
                        }
                    }
                    _ => self.math_err(expr, claim, "this operator is outside the exact fragment"),
                }
                self.verify_math(left, claim);
                self.verify_math(right, claim);
            }
            MathKind::Abs(inner) => self.verify_math(inner, claim),
            MathKind::Factorial(inner) => {
                if !matches!(&inner.kind, MathKind::Int(n) if *n >= 0) {
                    self.math_err(expr, claim, "`!` needs a non-negative integer literal (negative factorial raises)");
                }
            }
            MathKind::BigOp { op, binder, body } => {
                let finite_binder = matches!(&binder.domain.kind, MathKind::Range { .. } | MathKind::List(_));
                if !matches!(op, BigOpKind::Sum | BigOpKind::Prod) || !finite_binder {
                    self.math_err(expr, claim, "only Σ/Π over a finite range/list binder are in the exact fragment");
                }
                self.verify_math(body, claim);
            }
            _ => self.math_err(
                expr,
                claim,
                "integrals, limits, derivatives, optimization, quantifiers, norms, sets, indexing, and kernel calls are not verified total (CAS/iterative kernels carry typed non-convergence outcomes)",
            ),
        }
    }

    fn math_err(&mut self, expr: &MathExpr, claim: &str, why: &str) {
        self.err(expr.span, format!("{claim}: {why}"));
    }
}

/// Per-def verification context.
struct BodyCx<'a> {
    claim: &'a str,
    def: &'a FnDef,
    facts: Vec<Fact<'a>>,
    assigned: BTreeSet<String>,
    finite: BTreeSet<String>,
}

/// Orient a comparison fact around `target`: returns (target, op, int bound)
/// with the operator flipped so the target reads on the left.
fn orient<'a>(fact: &Fact<'a>, target: &Expr) -> Option<(&'a Expr, BinOp, i64)> {
    let lit = |e: &Expr| match &e.kind {
        ExprKind::Lit(Lit::Int(n)) => Some(*n),
        _ => None,
    };
    if expr_eq(fact.left, target) {
        return lit(fact.right).map(|b| (fact.left, fact.op, b));
    }
    if expr_eq(fact.right, target) {
        let flipped = match fact.op {
            BinOp::Lt => BinOp::Gt,
            BinOp::LtEq => BinOp::GtEq,
            BinOp::Gt => BinOp::Lt,
            BinOp::GtEq => BinOp::LtEq,
            other => other,
        };
        return lit(fact.left).map(|b| (fact.right, flipped, b));
    }
    None
}

/// Collect preamble `require` facts, splitting `and`-conjunctions. Facts over
/// assigned names are dropped here so discharge can never consult them.
fn collect_facts<'a>(preamble: &'a [Stmt], assigned: &BTreeSet<String>) -> Vec<Fact<'a>> {
    let mut facts = Vec::new();
    for stmt in preamble {
        if let StmtKind::Require(expr) = &stmt.kind {
            collect_fact_expr(expr, assigned, &mut facts);
        }
    }
    facts
}

fn collect_fact_expr<'a>(expr: &'a Expr, assigned: &BTreeSet<String>, out: &mut Vec<Fact<'a>>) {
    if let ExprKind::Binary { op, left, right } = &expr.kind {
        match op {
            BinOp::And => {
                collect_fact_expr(left, assigned, out);
                collect_fact_expr(right, assigned, out);
            }
            BinOp::Lt
            | BinOp::LtEq
            | BinOp::Gt
            | BinOp::GtEq
            | BinOp::Eq
            | BinOp::NotEq
            | BinOp::In => {
                if names_unassigned(left, assigned) && names_unassigned(right, assigned) {
                    out.push(Fact {
                        op: *op,
                        left,
                        right,
                    });
                }
            }
            _ => {}
        }
    }
}

/// Every name assigned anywhere in the body (assignment targets, `for`
/// patterns, `with ... as`, `expect ... as`, match bindings).
fn assigned_names(body: &[Stmt]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    walk_stmts(body, &mut |stmt| match &stmt.kind {
        StmtKind::Assign { target, .. } => match target {
            AssignTarget::Name(n) => {
                names.insert(n.clone());
            }
            AssignTarget::Pattern(pattern) => pattern_names(pattern, &mut names),
            AssignTarget::Expr(_) => {}
        },
        StmtKind::For { pattern, .. } => pattern_names(pattern, &mut names),
        StmtKind::With { head, .. } => match head {
            WithHead::Expr { as_: Some(n), .. } => {
                names.insert(n.clone());
            }
            WithHead::Bind { name, .. } => {
                // `with a.b = expr` mutates the root binding — mark the
                // root so facts over it can no longer discharge.
                if let Some(root) = name.first() {
                    names.insert(root.clone());
                }
            }
            _ => {}
        },
        StmtKind::Expect { head, excepts, .. } => {
            if let ExpectHead::Bind { name, .. } = head {
                names.insert(name.clone());
            }
            for arm in excepts {
                if let Some(n) = &arm.as_ {
                    names.insert(n.clone());
                }
            }
        }
        StmtKind::Match { arms, .. } => {
            for arm in arms {
                pattern_names(&arm.pattern, &mut names);
            }
        }
        _ => {}
    });
    names
}

fn pattern_names(pattern: &Pattern, out: &mut BTreeSet<String>) {
    match &pattern.kind {
        PatternKind::Bind(name) => {
            out.insert(name.clone());
        }
        PatternKind::Ctor { args, fields, .. } => {
            for p in args {
                pattern_names(p, out);
            }
            for (_, p) in fields {
                pattern_names(p, out);
            }
        }
        PatternKind::Tuple(items) | PatternKind::Or(items) => {
            for p in items {
                pattern_names(p, out);
            }
        }
        PatternKind::Wildcard | PatternKind::Literal(_) | PatternKind::Regex(_) => {}
    }
}

/// Locals provably bound to finite collections on every assignment.
fn finite_locals(
    def: &FnDef,
    claiming: &BTreeSet<&str>,
    assigned: &BTreeSet<String>,
) -> BTreeSet<String> {
    // One conservative pass: a local is finite when every `name = expr`
    // assignment to it has an obviously-finite RHS (literal collection,
    // comprehension, range call, slice of a finite thing). Names also
    // mutated through non-whitelisted paths never reach here because those
    // paths already fail verification.
    let mut finite = BTreeSet::new();
    let mut disqualified: BTreeSet<String> = BTreeSet::new();
    let _ = claiming;
    walk_stmts(&def.body, &mut |stmt| {
        if let StmtKind::Assign {
            target: AssignTarget::Name(name),
            value,
            ..
        } = &stmt.kind
        {
            let obviously_finite = matches!(
                &value.kind,
                ExprKind::List(_)
                    | ExprKind::Tuple(_)
                    | ExprKind::Set(_)
                    | ExprKind::Dict(_)
                    | ExprKind::Comprehension { .. }
                    | ExprKind::Lit(Lit::Str(_))
            ) || matches!(&value.kind, ExprKind::Call { func, .. }
                    if matches!(&func.kind, ExprKind::Name(n) if n == "range"));
            if obviously_finite && !disqualified.contains(name) {
                finite.insert(name.clone());
            } else {
                disqualified.insert(name.clone());
                finite.remove(name);
            }
        }
    });
    let _ = assigned;
    finite
}

/// Structural equality on the expression subset facts are built from.
fn expr_eq(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Name(x), ExprKind::Name(y)) => x == y,
        (ExprKind::Lit(Lit::Int(x)), ExprKind::Lit(Lit::Int(y))) => x == y,
        (ExprKind::Lit(Lit::Str(x)), ExprKind::Lit(Lit::Str(y))) => x == y,
        (ExprKind::Lit(Lit::Bool(x)), ExprKind::Lit(Lit::Bool(y))) => x == y,
        (ExprKind::Attr { obj: ao, name: an }, ExprKind::Attr { obj: bo, name: bn }) => {
            an == bn && expr_eq(ao, bo)
        }
        (ExprKind::Call { func: af, args: aa }, ExprKind::Call { func: bf, args: ba }) => {
            expr_eq(af, bf)
                && aa.args.len() == ba.args.len()
                && aa.kwargs.is_empty()
                && ba.kwargs.is_empty()
                && aa.args.iter().zip(&ba.args).all(|(x, y)| expr_eq(x, y))
        }
        (
            ExprKind::Binary {
                op: ao,
                left: al,
                right: ar,
            },
            ExprKind::Binary {
                op: bo,
                left: bl,
                right: br,
            },
        ) => ao == bo && expr_eq(al, bl) && expr_eq(ar, br),
        (ExprKind::Index { obj: ao, index: ai }, ExprKind::Index { obj: bo, index: bi }) => {
            expr_eq(ao, bo) && expr_eq(ai, bi)
        }
        _ => false,
    }
}

/// True when every free name in the expression is never assigned in the body.
fn names_unassigned(expr: &Expr, assigned: &BTreeSet<String>) -> bool {
    let mut ok = true;
    walk_expr(expr, &mut |e| {
        if let ExprKind::Name(name) = &e.kind {
            if assigned.contains(name) {
                ok = false;
            }
        }
    });
    ok
}

/// Depth-first statement walker (blocks of every compound form).
pub(crate) fn walk_stmts(block: &[Stmt], visit: &mut impl FnMut(&Stmt)) {
    for stmt in block {
        visit(stmt);
        match &stmt.kind {
            StmtKind::If { arms, else_ } => {
                for (_, b) in arms {
                    walk_stmts(b, visit);
                }
                if let Some(b) = else_ {
                    walk_stmts(b, visit);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => walk_stmts(body, visit),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    walk_stmts(&arm.body, visit);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                walk_stmts(body, visit);
                for arm in excepts {
                    walk_stmts(&arm.body, visit);
                }
            }
            StmtKind::Def(def) => walk_stmts(&def.body, visit),
            StmtKind::Directive { body: Some(b), .. } => walk_stmts(b, visit),
            _ => {}
        }
    }
}

/// Every sub-expression of a statement (shallow visit hook per expression
/// tree; `walk_expr` recurses inside each).
pub(crate) fn walk_stmt_exprs(stmt: &Stmt, visit: &mut impl FnMut(&Expr)) {
    let mut on = |e: &Expr| walk_expr(e, visit);
    match &stmt.kind {
        StmtKind::Expr(e)
        | StmtKind::Return(Some(e))
        | StmtKind::Yield(e)
        | StmtKind::Require(e)
        | StmtKind::Ensure(e)
        | StmtKind::Invariant(e)
        | StmtKind::Check(e) => on(e),
        StmtKind::Assign { value, .. } => on(value),
        StmtKind::If { arms, .. } => {
            for (cond, _) in arms {
                on(cond);
            }
        }
        StmtKind::While { cond, .. } => on(cond),
        StmtKind::LoopUntil {
            cond, max_iters, ..
        } => {
            on(cond);
            if let Some(m) = max_iters {
                on(m);
            }
        }
        StmtKind::For { iter, .. } => on(iter),
        StmtKind::Match { scrutinee, arms } => {
            on(scrutinee);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    on(g);
                }
            }
        }
        StmtKind::With { head, .. } => match head {
            WithHead::Policy(e) | WithHead::Expr { value: e, .. } => on(e),
            WithHead::Bind { value, .. } => on(value),
        },
        StmtKind::Expect { head, .. } => match head {
            ExpectHead::Bind { value, .. } => on(value),
            ExpectHead::Expr(e) => on(e),
        },
        StmtKind::Emit { args, .. } => {
            for e in &args.args {
                on(e);
            }
            for (_, e) in &args.kwargs {
                on(e);
            }
        }
        StmtKind::Directive { args, kwargs, .. } => {
            for e in args {
                on(e);
            }
            for (_, e) in kwargs {
                on(e);
            }
        }
        _ => {}
    }
}

/// Depth-first expression walker.
pub(crate) fn walk_expr(expr: &Expr, visit: &mut impl FnMut(&Expr)) {
    visit(expr);
    match &expr.kind {
        ExprKind::FString(parts) => {
            for part in parts {
                if let FStringPart::Expr { expr, .. } = part {
                    walk_expr(expr, visit);
                }
            }
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Set(items) => {
            for e in items {
                walk_expr(e, visit);
            }
        }
        ExprKind::Dict(pairs) => {
            for (k, v) in pairs {
                walk_expr(k, visit);
                walk_expr(v, visit);
            }
        }
        ExprKind::Attr { obj, .. } => walk_expr(obj, visit),
        ExprKind::Index { obj, index } => {
            walk_expr(obj, visit);
            walk_expr(index, visit);
        }
        ExprKind::Slice {
            obj,
            start,
            stop,
            step,
        } => {
            walk_expr(obj, visit);
            for part in [start, stop, step].into_iter().flatten() {
                walk_expr(part, visit);
            }
        }
        ExprKind::Call { func, args } => {
            walk_expr(func, visit);
            for e in &args.args {
                walk_expr(e, visit);
            }
            for (_, e) in &args.kwargs {
                walk_expr(e, visit);
            }
        }
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::Try(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Spawn(inner)
        | ExprKind::ParallelComprehension(inner) => walk_expr(inner, visit),
        ExprKind::Binary { left, right, .. } => {
            walk_expr(left, visit);
            walk_expr(right, visit);
        }
        ExprKind::Sim { left, right, with } => {
            walk_expr(left, visit);
            walk_expr(right, visit);
            for (_, e) in with {
                walk_expr(e, visit);
            }
        }
        ExprKind::Tap { value, sink } => {
            walk_expr(value, visit);
            walk_expr(sink, visit);
        }
        ExprKind::Cond { then, cond, else_ } => {
            walk_expr(then, visit);
            walk_expr(cond, visit);
            walk_expr(else_, visit);
        }
        ExprKind::Is { value, .. } => walk_expr(value, visit),
        ExprKind::Lambda { body, .. } => walk_expr(body, visit),
        ExprKind::Parallel {
            iterable,
            init,
            lambda,
            by,
            opts,
            ..
        } => {
            walk_expr(iterable, visit);
            if let Some(e) = init {
                walk_expr(e, visit);
            }
            walk_expr(lambda, visit);
            if let Some(e) = by {
                walk_expr(e, visit);
            }
            for (_, e) in opts {
                walk_expr(e, visit);
            }
        }
        ExprKind::Comprehension {
            key,
            value,
            iter,
            cond,
            ..
        } => {
            walk_expr(key, visit);
            if let Some(e) = value {
                walk_expr(e, visit);
            }
            walk_expr(iter, visit);
            if let Some(e) = cond {
                walk_expr(e, visit);
            }
        }
        ExprKind::Validate { value, .. } => walk_expr(value, visit),
        ExprKind::Semantics(args) => {
            for e in &args.args {
                walk_expr(e, visit);
            }
            for (_, e) in &args.kwargs {
                walk_expr(e, visit);
            }
        }
        ExprKind::SemIndex { obj, query } => {
            walk_expr(obj, visit);
            walk_expr(query, visit);
        }
        ExprKind::Lit(_) | ExprKind::Name(_) | ExprKind::SqlString(_) | ExprKind::Inject { .. } => {
        }
    }
}

#[cfg(test)]
mod tests_support {
    use crate::check::check_file;

    pub fn diags(source: &str) -> Vec<String> {
        // Process id + atomic counter: parallel #[test] threads share the pid,
        // so a per-process counter keeps paths collision-free.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "sema-totality-{}-{}.sema",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&path, source).unwrap();
        let out = check_file(&path)
            .into_iter()
            .map(|d| format!("{}:{}", d.severity.label(), d.message))
            .collect();
        let _ = std::fs::remove_file(path);
        out
    }

    pub fn totality_errors(source: &str) -> Vec<String> {
        diags(source)
            .into_iter()
            .filter(|m| m.starts_with("error:") && m.contains("total"))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::totality_errors;

    #[test]
    fn iterative_exact_kernel_verifies() {
        let src = "def triangle(n: int) -> int !{}:\n    ensure total\n    acc = 0\n    for i in range(n):\n        acc = acc + i\n    return acc\n";
        assert!(
            totality_errors(src).is_empty(),
            "{:?}",
            totality_errors(src)
        );
    }

    #[test]
    fn guarded_floor_division_discharges() {
        let src = "def mean_floor(xs: list[int]) -> int !{}:\n    require len(xs) > 0\n    ensure total\n    return sum(xs) // len(xs)\n";
        assert!(
            totality_errors(src).is_empty(),
            "{:?}",
            totality_errors(src)
        );
    }

    #[test]
    fn unguarded_division_is_rejected() {
        let src =
            "def bad(xs: list[int]) -> int !{}:\n    ensure total\n    return sum(xs) // len(xs)\n";
        assert!(totality_errors(src).iter().any(|m| m.contains("divisor")));
    }

    #[test]
    fn true_division_is_always_rejected() {
        let src = "def bad(a: int, b: int) -> int !{}:\n    require b > 0\n    ensure total\n    return a / b\n";
        assert!(totality_errors(src).iter().any(|m| m.contains("`//`")));
    }

    #[test]
    fn fact_over_assigned_name_does_not_discharge() {
        let src = "def bad(n: int) -> int !{}:\n    require n > 0\n    ensure total\n    n = 0\n    return 10 // n\n";
        assert!(totality_errors(src).iter().any(|m| m.contains("divisor")));
    }

    #[test]
    fn guarded_sequence_indexing_discharges() {
        let src = "def pick(xs: list[int], i: int) -> int !{}:\n    require i >= 0\n    require i < len(xs)\n    ensure total\n    return xs[i]\n";
        assert!(
            totality_errors(src).is_empty(),
            "{:?}",
            totality_errors(src)
        );
    }

    #[test]
    fn unguarded_indexing_is_rejected() {
        let src =
            "def pick(xs: list[int], i: int) -> int !{}:\n    ensure total\n    return xs[i]\n";
        assert!(totality_errors(src).iter().any(|m| m.contains("indexing")));
    }

    #[test]
    fn while_and_unbounded_loop_until_are_rejected() {
        let src = "def spin(n: int) -> int !{}:\n    ensure total\n    while n > 0:\n        n = n - 1\n    return n\n";
        assert!(totality_errors(src)
            .iter()
            .any(|m| m.contains("`while` is unbounded")));
        let src2 = "def spin(n: int) -> int !{}:\n    ensure total\n    loop until n == 0:\n        n = n - 1\n    return n\n";
        assert!(totality_errors(src2)
            .iter()
            .any(|m| m.contains("max_iters")));
    }

    /// §3.6: the claim needs an *empty* row, not a *written* one. Inference
    /// proving the row empty is the same property `!{}` was standing in for, so
    /// it satisfies the claim; a row inference cannot prove does not.
    #[test]
    fn the_row_must_be_empty_declared_or_proven() {
        let omitted = "def f(n: int) -> int:\n    ensure total\n    return n\n";
        assert!(
            totality_errors(omitted).is_empty(),
            "{:?}",
            totality_errors(omitted)
        );
        let effectful = "def f(n: int) -> int !{fs.read}:\n    ensure total\n    return n\n";
        assert!(totality_errors(effectful)
            .iter()
            .any(|m| m.contains("deterministic core")));
        let unprovable =
            "def f(n: int, g: (int) -> int) -> int:\n    ensure total\n    return g(n)\n";
        assert!(
            totality_errors(unprovable)
                .iter()
                .any(|m| m.contains("cannot prove this body pure")),
            "{:?}",
            totality_errors(unprovable)
        );
    }

    #[test]
    fn float_signature_and_literal_are_rejected() {
        let src = "def f(x: float) -> float !{}:\n    ensure total\n    return x\n";
        assert!(totality_errors(src)
            .iter()
            .any(|m| m.contains("non-exact type")));
        let src2 = "def f(n: int) -> int !{}:\n    ensure total\n    return n + 1.5\n";
        assert!(totality_errors(src2)
            .iter()
            .any(|m| m.contains("float literals")));
    }

    #[test]
    fn exact_unions_verify_only_when_every_member_is_exact() {
        let exact =
            "def identity(x: int | str) -> int | str !{}:\n    ensure total\n    return x\n";
        assert!(
            totality_errors(exact).is_empty(),
            "{:?}",
            totality_errors(exact)
        );
        let mixed =
            "def identity(x: int | float) -> int | float !{}:\n    ensure total\n    return x\n";
        assert!(totality_errors(mixed)
            .iter()
            .any(|message| message.contains("non-exact type")));
    }

    #[test]
    fn self_and_mutual_recursion_are_rejected() {
        let src = "def fib(n: int) -> int !{}:\n    ensure total\n    if n < 2:\n        return n\n    return fib(n - 1) + fib(n - 2)\n";
        assert!(totality_errors(src).iter().any(|m| m.contains("recursion")));
        let src2 = "def a(n: int) -> int !{}:\n    ensure total\n    return b(n)\n\ndef b(n: int) -> int !{}:\n    ensure total\n    return a(n)\n";
        assert!(totality_errors(src2)
            .iter()
            .any(|m| m.contains("recursion")));
    }

    #[test]
    fn unknown_callee_is_rejected_and_total_composition_verifies() {
        let src = "def f(n: int) -> int !{}:\n    ensure total\n    return mystery(n)\n";
        assert!(totality_errors(src)
            .iter()
            .any(|m| m.contains("not verifiable")));
        let src2 = "def double(n: int) -> int !{}:\n    ensure total\n    return n * 2\n\ndef quad(n: int) -> int !{}:\n    ensure total\n    return double(double(n))\n";
        assert!(
            totality_errors(src2).is_empty(),
            "{:?}",
            totality_errors(src2)
        );
    }

    #[test]
    fn match_needs_irrefutable_tail() {
        let src = "def f(n: int) -> int !{}:\n    ensure total\n    match n:\n        case 0:\n            return 1\n    return 0\n";
        let errors = totality_errors(src);
        assert!(
            errors.iter().any(|m| m.contains("irrefutable")),
            "{errors:?}"
        );
    }

    #[test]
    fn body_position_claim_is_rejected() {
        let src = "def f(n: int) -> int !{}:\n    x = n\n    ensure total\n    return x\n";
        assert!(totality_errors(src)
            .iter()
            .any(|m| m.contains("signature contract")));
    }

    #[test]
    fn total_binding_collisions_are_rejected() {
        let src = "def f(total: int) -> int !{}:\n    ensure total\n    return total\n";
        assert!(totality_errors(src).iter().any(|m| m.contains("ambiguous")));
        let src2 = "total = 5\n\ndef f(n: int) -> int !{}:\n    ensure total\n    return n\n";
        assert!(totality_errors(src2)
            .iter()
            .any(|m| m.contains("module-scope binding")));
    }

    #[test]
    fn equation_exact_fragment_is_transitively_verified() {
        let src = "equation poly(x):\n    return 3 * x^2 + 2 * x + 1\n\ndef eval_poly(n: int) -> int !{}:\n    ensure total\n    return poly(n)\n";
        assert!(
            totality_errors(src).is_empty(),
            "{:?}",
            totality_errors(src)
        );
    }

    #[test]
    fn equation_cas_constructs_are_rejected() {
        let src = "equation area(a, b):\n    return lim(x -> 0) x\n\ndef f(n: int) -> int !{}:\n    ensure total\n    return area(n, n)\n";
        let errors = totality_errors(src);
        assert!(!errors.is_empty(), "CAS equation must not verify");
    }

    #[test]
    fn infinite_iterables_are_rejected() {
        let src = "def f(n: int) -> int !{}:\n    ensure total\n    for x in n:\n        pass\n    return 0\n";
        assert!(totality_errors(src).iter().any(|m| m.contains("finite")));
    }

    #[test]
    fn model_backed_constructs_are_rejected() {
        let src = "def f(n: int) -> int !{}:\n    ensure total\n    return semantic.rank([n])\n";
        assert!(!totality_errors(src).is_empty());
        let src2 = "simulate def f(n: int) -> int:\n    ensure total\n    sem \"double it\"\n";
        assert!(totality_errors(src2)
            .iter()
            .any(|m| m.contains("model-backed")));
    }

    #[test]
    fn lambda_and_higher_order_are_rejected() {
        let src = "def f(n: int) -> int !{}:\n    ensure total\n    g = x => x + 1\n    return 0\n";
        assert!(totality_errors(src)
            .iter()
            .any(|m| m.contains("higher-order")));
    }
}

#[cfg(test)]
mod dict_insertion_tests {
    use super::tests_support::totality_errors;

    #[test]
    fn typed_key_insertion_verifies() {
        let src = "def tally(counts: dict[str, int], key: str) -> int !{}:\n    ensure total\n    counts[key] = counts.get(key, 0) + 1\n    return counts.get(key, 0)\n";
        assert!(
            totality_errors(src).is_empty(),
            "{:?}",
            totality_errors(src)
        );
        let src2 = "def put(d: dict[int, str]) -> str !{}:\n    ensure total\n    d[3] = \"x\"\n    return d.get(3, \"\")\n";
        assert!(
            totality_errors(src2).is_empty(),
            "{:?}",
            totality_errors(src2)
        );
    }

    #[test]
    fn mismatched_or_dynamic_keys_are_rejected() {
        // str literal into dict[int, _] — typed keys reject at runtime.
        let src = "def put(d: dict[int, str]) -> int !{}:\n    ensure total\n    d[\"k\"] = \"x\"\n    return 0\n";
        assert!(!totality_errors(src).is_empty());
        // computed key expression — not provably the key type.
        let src2 = "def put(d: dict[int, str], ks: list[int]) -> int !{}:\n    require len(ks) > 0\n    ensure total\n    d[sum(ks)] = \"x\"\n    return 0\n";
        assert!(!totality_errors(src2).is_empty());
    }

    #[test]
    fn sequence_element_write_needs_facts() {
        let src =
            "def set0(xs: list[int]) -> int !{}:\n    ensure total\n    xs[0] = 1\n    return 0\n";
        assert!(totality_errors(src).iter().any(|m| m.contains("indexing")));
        let src2 = "def set0(xs: list[int]) -> int !{}:\n    require len(xs) > 0\n    ensure total\n    xs[0] = 1\n    return 0\n";
        assert!(
            totality_errors(src2).is_empty(),
            "{:?}",
            totality_errors(src2)
        );
    }
}
