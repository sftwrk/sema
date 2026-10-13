//! Budgets (LANGUAGE §5.54 "Budgets", D150): the one validator for every
//! place a budget is written, and the accounting frames the runtime charges.
//!
//! The schema — five keys, which construct may consume which — is
//! `sema_core::budget`. This module adds what needs the AST and the runtime:
//!
//! * **Validation** ([`validate_module`]) runs in `sema check` and again at
//!   load, so a bad budget fails the same way whether or not the program was
//!   checked. Values are constant expressions: integer and duration literals,
//!   module-level immutable constants, and `+ - * // % **` over them.
//! * **Accounting** ([`BudgetFrame`]): a budget caps ONE invocation of the
//!   declaring construct including everything it transitively calls or
//!   spawns. Every active frame is charged and checked, so a nested cap is
//!   effectively `min(child declared, parent remaining)`. Checks run *before*
//!   the operation that would exceed a cap (a model call, an agent call, a
//!   spawn); `time` is checked cooperatively at every effect operation and
//!   model/agent call boundary — pure computation is not preempted.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Instant;

use sema_core::ast::{
    BinOp, Block, CallArgs, DeclKind, Directive, Expr, ExprKind, FnDef, Lit, Module, Param, Stmt,
    StmtKind, UnaryOp, WithHead,
};
use sema_core::budget::{key_error, BudgetKey, BudgetSite};
use sema_core::span::Span;

use crate::env::Env;
use crate::errors::{Flow, RtError};
use crate::interp::{Ctx, Interp};
use crate::value::{StructVal, Value};

/// The caps one budget declares. `None` = uncapped (an absent key).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BudgetSpec {
    pub model_calls: Option<u64>,
    pub tokens: Option<u64>,
    pub agent_calls: Option<u64>,
    pub spawn_depth: Option<u64>,
    /// Seconds.
    pub time: Option<f64>,
}

impl BudgetSpec {
    pub(crate) fn is_empty(&self) -> bool {
        *self == BudgetSpec::default()
    }

    pub(crate) fn count(&self, key: BudgetKey) -> Option<u64> {
        match key {
            BudgetKey::ModelCalls => self.model_calls,
            BudgetKey::Tokens => self.tokens,
            BudgetKey::AgentCalls => self.agent_calls,
            BudgetKey::SpawnDepth => self.spawn_depth,
            BudgetKey::Time => None,
        }
    }

    fn set(&mut self, key: BudgetKey, value: Const) {
        match (key, value) {
            (BudgetKey::Time, Const::Seconds(seconds)) => self.time = Some(seconds),
            (BudgetKey::ModelCalls, Const::Int(n)) => self.model_calls = Some(n as u64),
            (BudgetKey::Tokens, Const::Int(n)) => self.tokens = Some(n as u64),
            (BudgetKey::AgentCalls, Const::Int(n)) => self.agent_calls = Some(n as u64),
            (BudgetKey::SpawnDepth, Const::Int(n)) => self.spawn_depth = Some(n as u64),
            _ => unreachable!("value kind is checked against the key before set"),
        }
    }
}

/// A folded constant: an exact integer or a duration in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Const {
    Int(i128),
    Seconds(f64),
}

const CONSTANT_FORMS: &str =
    "integer and duration literals, module-level constants, and `+ - * // % **` over them";

/// Fold a constant expression. `resolve` maps a bare name to its constant
/// value (or `None` when the name is not a module-level constant).
pub(crate) fn fold(
    expr: &Expr,
    resolve: &mut dyn FnMut(&str) -> Option<Result<Const, String>>,
) -> Result<Const, String> {
    match &expr.kind {
        ExprKind::Lit(Lit::Int(value)) => Ok(Const::Int(i128::from(*value))),
        ExprKind::Lit(Lit::BigInt(_)) => Err("integer constant is too large".into()),
        ExprKind::Lit(Lit::Quantity { value, unit }) => {
            match sema_core::units::literal_unit(unit) {
                Ok((scale, dims)) if dims == sema_core::units::TIME => {
                    Ok(Const::Seconds(value * scale))
                }
                _ => Err(format!("`{value}{unit}` is not a duration")),
            }
        }
        ExprKind::Lit(Lit::Str(text)) => Err(string_duration_message(text)),
        ExprKind::Lit(Lit::Float(_)) => {
            Err("expected an integer or a duration, found a float".into())
        }
        ExprKind::Name(name) => resolve(name).unwrap_or_else(|| {
            Err(format!(
                "`{name}` is not a module-level constant; budget values are constant expressions ({CONSTANT_FORMS})"
            ))
        }),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => match fold(expr, resolve)? {
            Const::Int(value) => value
                .checked_neg()
                .map(Const::Int)
                .ok_or_else(|| "constant arithmetic overflowed".to_string()),
            Const::Seconds(value) => Ok(Const::Seconds(-value)),
        },
        ExprKind::Binary { op, left, right } => {
            let left = fold(left, resolve)?;
            let right = fold(right, resolve)?;
            combine(*op, left, right)
        }
        _ => Err(format!(
            "not a constant expression; budget values are {CONSTANT_FORMS}"
        )),
    }
}

fn combine(op: BinOp, left: Const, right: Const) -> Result<Const, String> {
    let overflow = || "constant arithmetic overflowed".to_string();
    Ok(match (left, right) {
        (Const::Int(a), Const::Int(b)) => Const::Int(match op {
            BinOp::Add => a.checked_add(b).ok_or_else(overflow)?,
            BinOp::Sub => a.checked_sub(b).ok_or_else(overflow)?,
            BinOp::Mul => a.checked_mul(b).ok_or_else(overflow)?,
            BinOp::FloorDiv | BinOp::Mod if b == 0 => {
                return Err("constant division by zero".into())
            }
            BinOp::FloorDiv => a.checked_div_euclid(b).ok_or_else(overflow)?,
            BinOp::Mod => a.checked_rem_euclid(b).ok_or_else(overflow)?,
            BinOp::Pow if b < 0 => {
                return Err("a negative exponent does not yield an integer constant".into())
            }
            BinOp::Pow => {
                let exponent = u32::try_from(b).map_err(|_| overflow())?;
                a.checked_pow(exponent).ok_or_else(overflow)?
            }
            BinOp::Div => return Err("use `//` for integer division in a budget".into()),
            _ => {
                return Err(format!(
                    "operator not allowed in a budget constant ({CONSTANT_FORMS})"
                ))
            }
        }),
        (Const::Seconds(a), Const::Seconds(b)) => Const::Seconds(match op {
            BinOp::Add => a + b,
            BinOp::Sub => a - b,
            _ => return Err("durations combine only with `+` and `-`".into()),
        }),
        (Const::Seconds(_), Const::Int(0)) if matches!(op, BinOp::Div | BinOp::FloorDiv) => {
            return Err("constant division by zero".into())
        }
        (Const::Seconds(a), Const::Int(b)) => Const::Seconds(match op {
            BinOp::Mul => a * b as f64,
            BinOp::Div => a / b as f64,
            BinOp::FloorDiv => {
                return Err("`//` floors integers; divide a duration with `/`".into())
            }
            _ => return Err("a duration scales only by `* n` or `/ n`".into()),
        }),
        (Const::Int(a), Const::Seconds(b)) if op == BinOp::Mul => Const::Seconds(a as f64 * b),
        _ => return Err("cannot combine an integer with a duration this way".into()),
    })
}

/// The fix-it for a budget value written as a string: a duration spelled as
/// a string gets the literal it meant; anything else is a type mismatch.
pub(crate) fn string_duration_message(text: &str) -> String {
    let trimmed = text.trim();
    let digits = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '_'))
        .unwrap_or(trimmed.len());
    let (number, unit) = trimmed.split_at(digits);
    let unit = unit.trim();
    let is_duration = matches!(
        sema_core::units::literal_unit(unit),
        Ok((_, dims)) if dims == sema_core::units::TIME
    );
    if !number.is_empty() && !unit.is_empty() && is_duration {
        format!("durations are quantity literals: write `{number}{unit}`, not `\"{text}\"`")
    } else {
        format!(
            "expected an integer or a duration literal such as `90s`, found the string \"{text}\""
        )
    }
}

/// The names a budget value may reference in one module: its immutable
/// top-level bindings `NAME = expr`. What is refused — `mut` bindings,
/// imported names, and parameters/locals that shadow a constant — is kept so
/// the error says why.
pub(crate) struct ModuleConstants<'m> {
    values: BTreeMap<&'m str, &'m Expr>,
    mutable: BTreeSet<&'m str>,
    imported: BTreeSet<&'m str>,
    /// Parameters and locals of the enclosing callables (innermost last),
    /// maintained by the clause walker.
    shadowing: std::cell::RefCell<Vec<BTreeSet<String>>>,
}

pub(crate) fn module_constants(module: &Module) -> ModuleConstants<'_> {
    let mut values = BTreeMap::new();
    let mut mutable = BTreeSet::new();
    let mut imported = BTreeSet::new();
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Stmt(Stmt {
                kind:
                    StmtKind::Assign {
                        mut_,
                        target: sema_core::ast::AssignTarget::Name(name),
                        value,
                        ..
                    },
                ..
            }) => {
                if *mut_ {
                    mutable.insert(name.as_str());
                } else {
                    values.entry(name.as_str()).or_insert(value);
                }
            }
            DeclKind::Import {
                names: Some(names), ..
            } => {
                for (name, alias) in names {
                    imported.insert(alias.as_deref().unwrap_or(name));
                }
            }
            _ => {}
        }
    }
    ModuleConstants {
        values,
        mutable,
        imported,
        shadowing: Default::default(),
    }
}

/// Why a bare name in a budget value is not a module-level constant.
fn refused_name(name: &str, why: &str) -> String {
    format!("`{name}` {why}; budget values are constant expressions ({CONSTANT_FORMS})")
}

/// Fold `expr` against a module's AST constants (check and load).
pub(crate) fn fold_static(expr: &Expr, constants: &ModuleConstants<'_>) -> Result<Const, String> {
    fn resolve_in(
        name: &str,
        constants: &ModuleConstants<'_>,
        visiting: &mut BTreeSet<String>,
    ) -> Option<Result<Const, String>> {
        let Some(expr) = constants.values.get(name) else {
            if constants.mutable.contains(name) {
                return Some(Err(refused_name(
                    name,
                    "is a `mut` binding, not a constant",
                )));
            }
            if constants.imported.contains(name) {
                return Some(Err(refused_name(
                    name,
                    "is imported; only this module's own constants count (imports are excluded)",
                )));
            }
            return None;
        };
        if !visiting.insert(name.to_string()) {
            return Some(Err(format!(
                "constant `{name}` is defined in terms of itself"
            )));
        }
        let result = fold(expr, &mut |inner| resolve_in(inner, constants, visiting));
        visiting.remove(name);
        Some(result)
    }
    let mut visiting = BTreeSet::new();
    fold(expr, &mut |name| {
        // Only the clause's own names can be shadowed: a constant's
        // definition is folded in module scope.
        if constants
            .shadowing
            .borrow()
            .iter()
            .any(|scope| scope.contains(name))
        {
            return Some(Err(refused_name(
                name,
                "is shadowed by a parameter or local binding, not the module-level constant",
            )));
        }
        resolve_in(name, constants, &mut visiting)
    })
}

/// Check one folded value against its key and store it.
fn admit(key: BudgetKey, value: Const, spec: &mut BudgetSpec) -> Result<(), String> {
    match (key.is_duration(), value) {
        (true, Const::Seconds(seconds)) if seconds >= 0.0 && seconds.is_finite() => {}
        (true, Const::Seconds(_)) => {
            return Err(format!("`{key}` must be a non-negative duration"))
        }
        (true, Const::Int(n)) => {
            return Err(format!(
                "`{key}` takes a duration, not a bare number: write `{n}s` or `{n}ms`"
            ))
        }
        (false, Const::Int(n)) if (0..=i128::from(u64::MAX)).contains(&n) => {}
        (false, Const::Int(_)) => return Err(format!("`{key}` must be a non-negative integer")),
        (false, Const::Seconds(_)) => {
            return Err(format!("`{key}` counts {}, not a duration", key.counts()))
        }
    }
    spec.set(key, value);
    Ok(())
}

/// Validate one `budget k=v, ...` clause (or `budget(...)` call arguments).
/// Errors carry the most precise span available.
pub(crate) fn parse_clause(
    site: BudgetSite,
    clause_span: Span,
    args: &[Expr],
    kwargs: &[(String, Expr)],
    has_body: bool,
    fold_value: &mut dyn FnMut(&Expr) -> Result<Const, String>,
) -> Result<BudgetSpec, Vec<(Span, String)>> {
    let mut errors = Vec::new();
    if let Some(arg) = args.first() {
        errors.push((
            arg.span,
            "a budget takes only `key=value` pairs (LANGUAGE §5.54 Budgets)".to_string(),
        ));
    }
    if has_body {
        errors.push((clause_span, "a budget clause has no body".to_string()));
    }
    let mut spec = BudgetSpec::default();
    let mut seen = BTreeSet::new();
    for (name, expr) in kwargs {
        if let Some(message) = key_error(site, name) {
            errors.push((expr.span, message));
            continue;
        }
        let key = BudgetKey::parse(name).expect("key_error accepted a known key");
        if !seen.insert(key) {
            errors.push((expr.span, format!("budget repeats `{key}`")));
            continue;
        }
        if let Err(message) = fold_value(expr).and_then(|value| admit(key, value, &mut spec)) {
            errors.push((expr.span, format!("budget `{key}=`: {message}")));
        }
    }
    if errors.is_empty() {
        Ok(spec)
    } else {
        Err(errors)
    }
}

/// The budget clauses written directly in a construct's body.
pub(crate) fn budget_clauses(body: &[Stmt]) -> impl Iterator<Item = &Stmt> {
    body.iter().filter(
        |stmt| matches!(&stmt.kind, StmtKind::Directive { name, .. } if *name == Directive::Budget),
    )
}

/// Validate a construct's budget: at most one clause, every key legal for the
/// site, every value a constant of the right kind.
pub(crate) fn construct_budget(
    site: BudgetSite,
    owner: &str,
    body: &[Stmt],
    fold_value: &mut dyn FnMut(&Expr) -> Result<Const, String>,
) -> Result<BudgetSpec, Vec<(Span, String)>> {
    let mut clauses = budget_clauses(body);
    let Some(first) = clauses.next() else {
        return Ok(BudgetSpec::default());
    };
    let mut errors = Vec::new();
    for extra in clauses {
        errors.push((
            extra.span,
            format!(
                "{owner} declares a second `budget` line; merge every key into one `budget` clause"
            ),
        ));
    }
    let StmtKind::Directive {
        args, kwargs, body, ..
    } = &first.kind
    else {
        unreachable!("budget_clauses yields directives");
    };
    match parse_clause(site, first.span, args, kwargs, body.is_some(), fold_value) {
        Ok(spec) if errors.is_empty() => Ok(spec),
        Ok(_) => Err(errors),
        Err(mut clause_errors) => {
            errors.append(&mut clause_errors);
            Err(errors)
        }
    }
}

/// The budget site of a callable, if it is a budget-bearing construct.
pub(crate) fn callable_site(def: &FnDef) -> Option<BudgetSite> {
    (def.simulate || def.by.is_some()).then_some(BudgetSite::Simulate)
}

/// Every budget and duration-clause diagnostic of one module — top-level
/// constructs, `impl`/`trait` methods, and nested defs alike. `sema check`
/// reports them all; the loader fails on the first.
pub(crate) fn validate_module(module: &Module) -> Vec<(Span, String)> {
    let constants = module_constants(module);
    let mut errors = Vec::new();
    let mut walker = ClauseWalker {
        constants: &constants,
        errors: &mut errors,
    };
    for decl in &module.decls {
        walker.decl(&decl.kind);
    }
    errors
}

/// Walks every callable (validating its `budget` clause) and every
/// executable block for `with budget(...)` scopes and the duration-valued
/// `restart`/`heal` clauses of `supervise`.
struct ClauseWalker<'a, 'm> {
    constants: &'a ModuleConstants<'m>,
    errors: &'a mut Vec<(Span, String)>,
}

impl ClauseWalker<'_, '_> {
    fn decl(&mut self, decl: &DeclKind) {
        match decl {
            DeclKind::Def(def) | DeclKind::Provide(def, _) => self.def(def),
            DeclKind::Agent(agent) => self.callable(
                Some((
                    BudgetSite::Agent,
                    format!("agent `{}`", agent.callable.name),
                )),
                &agent.callable.params,
                &agent.callable.body,
            ),
            DeclKind::Circuit(circuit) => self.callable(
                Some((
                    BudgetSite::Circuit,
                    format!("circuit `{}`", circuit.callable.name),
                )),
                &circuit.callable.params,
                &circuit.callable.body,
            ),
            DeclKind::Struct(decl) => self.block(&decl.items),
            DeclKind::Enum(decl) => self.block(&decl.items),
            DeclKind::Impl(decl) => self.block(&decl.items),
            DeclKind::Trait(decl) | DeclKind::Suite(decl) => self.block(&decl.body),
            DeclKind::Operator(operator) => self.callable(
                (operator.simulate || operator.by.is_some())
                    .then(|| (BudgetSite::Simulate, format!("operator `{}`", operator.op))),
                &operator.params,
                &operator.body,
            ),
            DeclKind::Test { body, .. } => self.callable(None, &[], body),
            DeclKind::Stmt(stmt) => self.stmt(stmt),
            _ => {}
        }
    }

    fn def(&mut self, def: &FnDef) {
        self.callable(
            callable_site(def).map(|site| (site, format!("`{}`", def.name))),
            &def.params,
            &def.body,
        );
    }

    /// One callable scope: its parameters and locals shadow module constants
    /// for every clause inside it (and inside nested defs).
    fn callable(&mut self, site: Option<(BudgetSite, String)>, params: &[Param], body: &Block) {
        let mut scope = crate::totality::assigned_names(body);
        scope.extend(params.iter().map(|param| param.name.clone()));
        self.constants.shadowing.borrow_mut().push(scope);
        if let Some((site, owner)) = site {
            let constants = self.constants;
            if let Err(mut found) =
                construct_budget(site, &owner, body, &mut |expr| fold_static(expr, constants))
            {
                self.errors.append(&mut found);
            }
        }
        self.block(body);
        self.constants.shadowing.borrow_mut().pop();
    }

    fn block(&mut self, block: &Block) {
        for stmt in block {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &Stmt) {
        // Blocks inside expressions (`validate e:` bodies) execute too.
        crate::totality::walk_stmt_exprs(stmt, &mut |expr| {
            if let ExprKind::Validate { body, .. } = &expr.kind {
                self.block(body);
            }
        });
        match &stmt.kind {
            StmtKind::With { head, body } => {
                if let WithHead::Expr { value, .. } = head {
                    if let Some(args) = with_budget_args(value) {
                        let constants = self.constants;
                        if let Err(mut found) = parse_clause(
                            BudgetSite::WithScope,
                            value.span,
                            &args.args,
                            &args.kwargs,
                            false,
                            &mut |expr| fold_static(expr, constants),
                        ) {
                            self.errors.append(&mut found);
                        }
                    }
                }
                self.block(body);
            }
            StmtKind::Directive {
                name, kwargs, body, ..
            } => {
                match name {
                    Directive::Restart => {
                        self.supervise_clause(stmt.span, "restart", kwargs, &["limit", "window"])
                    }
                    Directive::Heal => {
                        self.supervise_clause(stmt.span, "heal", kwargs, &["attempts", "window"])
                    }
                    _ => {}
                }
                if let Some(body) = body {
                    self.block(body);
                }
            }
            StmtKind::If { arms, else_ } => {
                for (_, block) in arms {
                    self.block(block);
                }
                if let Some(block) = else_ {
                    self.block(block);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. } => self.block(body),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    self.block(&arm.body);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                self.block(body);
                for arm in excepts {
                    self.block(&arm.body);
                }
            }
            StmtKind::Def(def) => self.def(def),
            _ => {}
        }
    }

    /// `restart limit=N, window=D` / `heal attempts=N, window=D`.
    fn supervise_clause(
        &mut self,
        span: Span,
        word: &str,
        kwargs: &[(String, Expr)],
        keys: &[&str],
    ) {
        let mut seen = BTreeSet::new();
        for (key, expr) in kwargs {
            if word == "heal" && key == "budget" {
                self.errors.push((
                    expr.span,
                    "`heal budget=` was renamed: write `heal attempts=N` (`budget` names resource caps, LANGUAGE §5.11)".into(),
                ));
                continue;
            }
            if word == "heal" && key == "scope" {
                self.errors.push((
                    expr.span,
                    "`heal scope=` is not implemented (nothing enforces it); `attempts=` and `window=` are".into(),
                ));
                continue;
            }
            if !keys.contains(&key.as_str()) {
                self.errors.push((
                    expr.span,
                    format!(
                        "`{word}` has no `{key}=` option; it takes {}",
                        keys.iter()
                            .map(|k| format!("`{k}=`"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                ));
                continue;
            }
            if !seen.insert(key.as_str()) {
                self.errors
                    .push((expr.span, format!("`{word}` repeats `{key}=`")));
                continue;
            }
            let folded = || fold_static(expr, self.constants);
            let problem = match key.as_str() {
                "window" => match folded() {
                    Ok(Const::Seconds(seconds)) if seconds > 0.0 => None,
                    Ok(Const::Seconds(_)) => Some("must be a positive duration".to_string()),
                    Ok(Const::Int(n)) => {
                        Some(format!("takes a duration, not a bare number: write `{n}s`"))
                    }
                    Err(message) => Some(message),
                },
                "limit" => match folded() {
                    Ok(Const::Int(n)) if n >= 0 => None,
                    Ok(_) => Some("must be a non-negative integer".to_string()),
                    Err(message) => Some(message),
                },
                "attempts" => match folded() {
                    Ok(Const::Int(n)) if n >= 1 => None,
                    Ok(_) => Some("must be a positive integer".to_string()),
                    Err(message) => Some(message),
                },
                // Unknown keys were reported above.
                _ => None,
            };
            if let Some(problem) = problem {
                self.errors
                    .push((expr.span, format!("`{word} {key}=` {problem}")));
            }
        }
        let _ = span;
    }
}

/// The arguments of a `with budget(...)` head.
pub(crate) fn with_budget_args(value: &Expr) -> Option<&CallArgs> {
    match &value.kind {
        ExprKind::Call { func, args } if matches!(&func.kind, ExprKind::Name(name) if name == "budget") => {
            Some(args)
        }
        _ => None,
    }
}

/// One estimator for every token count the runtime reports or enforces —
/// meters, budgets, `tokens(x)`, and `Prompt.tokens` — when no model tokenizer
/// is loaded: ceil(UTF-8 bytes / 4), so the empty string is 0 tokens.
pub(crate) fn estimate_tokens(text: &str) -> i64 {
    text.len().div_ceil(4) as i64
}

/// Cut `text` to at most `tokens` estimated tokens (on a char boundary) —
/// how the deterministic engine honours a budget-clamped `max_tokens`.
pub(crate) fn truncate_to_tokens(text: String, tokens: usize) -> String {
    let limit = tokens.saturating_mul(4);
    if text.len() <= limit {
        return text;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// What one budgeted invocation has spent — the enforced counters. Private to
/// the runtime: the `Usage` record a `with budget(...) as b` scope binds is a
/// read-only view of the same charges, so no program can reset its spend.
#[derive(Debug, Default)]
pub struct Spend {
    pub(crate) model_calls: Cell<u64>,
    pub(crate) tokens: Cell<u64>,
    pub(crate) agent_calls: Cell<u64>,
}

impl Spend {
    pub(crate) fn charge_model(&self, calls: u64, tokens: u64) {
        self.model_calls
            .set(self.model_calls.get().saturating_add(calls));
        self.tokens.set(self.tokens.get().saturating_add(tokens));
    }

    pub(crate) fn charge_agents(&self, count: u64) {
        self.agent_calls
            .set(self.agent_calls.get().saturating_add(count));
    }
}

/// An active budget: the caps of one invocation plus what it has spent.
pub struct BudgetFrame {
    /// The usage view (`Usage` record) a `with budget(...) as b` scope binds
    /// to `b`; enforcement reads [`BudgetFrame::spend`], never this record.
    pub acc: Rc<StructVal>,
    pub(crate) spec: BudgetSpec,
    /// The enforced spend (shared with a durable circuit frame so the run
    /// state can persist it).
    pub(crate) spend: Rc<Spend>,
    /// The task depth the declaring construct runs at — its depth 0.
    pub(crate) base_spawn_depth: u64,
    pub(crate) started: Instant,
    /// Seconds already spent by earlier executions of a resumed circuit run.
    pub(crate) prior_seconds: f64,
    /// `circuit \`triage\``, `agent \`writer\``, `with budget(...)`.
    pub(crate) owner: String,
}

impl BudgetFrame {
    fn spent(&self, key: BudgetKey) -> u64 {
        match key {
            BudgetKey::ModelCalls => self.spend.model_calls.get(),
            BudgetKey::Tokens => self.spend.tokens.get(),
            BudgetKey::AgentCalls => self.spend.agent_calls.get(),
            BudgetKey::SpawnDepth | BudgetKey::Time => 0,
        }
    }

    pub(crate) fn elapsed_seconds(&self) -> f64 {
        self.prior_seconds + self.started.elapsed().as_secs_f64()
    }
}

/// An amount in a breach report.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Amount {
    Count(u64),
    Seconds(f64),
}

impl Amount {
    fn value(self) -> Value {
        match self {
            Amount::Count(n) => Value::Int(n as i64),
            Amount::Seconds(seconds) => {
                crate::domains::quantity(seconds, "s").unwrap_or(Value::Float(seconds))
            }
        }
    }

    fn render(self) -> String {
        match self {
            Amount::Count(n) => n.to_string(),
            Amount::Seconds(seconds) => {
                sema_core::units::display(seconds, sema_core::units::TIME, None)
            }
        }
    }
}

/// A cap that the next operation would exceed.
#[derive(Clone, Debug)]
pub(crate) struct Breach {
    pub key: BudgetKey,
    pub limit: Amount,
    pub spent: Amount,
    pub owner: String,
    pub operation: &'static str,
}

impl Breach {
    pub(crate) fn message(&self) -> String {
        format!(
            "{} budget `{}={}` exhausted before {}: {} already spent",
            self.owner,
            self.key,
            self.limit.render(),
            self.operation,
            self.spent.render()
        )
    }

    /// `BudgetExceeded{dimension, limit, spent}` without a location; the
    /// caller locates it (see [`Interp::breach_at`]).
    fn error(&self, message: String) -> RtError {
        RtError::with_fields(
            "BudgetExceeded",
            message,
            vec![
                ("dimension".into(), Value::str(self.key.dimension())),
                ("limit".into(), self.limit.value()),
                ("spent".into(), self.spent.value()),
            ],
        )
    }
}

impl Interp {
    /// Push a budget frame for one invocation of `owner`. Returns the frame's
    /// usage accumulator.
    pub(crate) fn push_budget(
        &mut self,
        spec: BudgetSpec,
        owner: String,
        acc: Option<Rc<StructVal>>,
    ) -> Rc<StructVal> {
        let acc = acc.unwrap_or_else(Interp::new_usage_acc);
        self.budget_stack.push(Rc::new(BudgetFrame {
            acc: acc.clone(),
            spec,
            spend: Rc::new(Spend::default()),
            base_spawn_depth: self.current_spawn_depth,
            started: Instant::now(),
            prior_seconds: 0.0,
            owner,
        }));
        acc
    }

    /// A bare name in a budget or clause value at run time: only a plain
    /// immutable top-level binding of `module` (the rule `module_constants`
    /// applies statically) — never a `mut` binding, an import, or a
    /// parameter/local of `scope` shadowing the constant.
    fn budget_name(
        &self,
        module: &str,
        scope: Option<&Env>,
        name: &str,
    ) -> Option<Result<Const, String>> {
        let env = self.module_envs.get(module)?;
        if scope.is_some_and(|scope| scope.shadows(env, name)) {
            return Some(Err(refused_name(
                name,
                "is shadowed by a parameter or local binding, not the module-level constant",
            )));
        }
        if !env.binds_immutably(name) {
            return env.contains_local(name).then(|| {
                Err(refused_name(
                    name,
                    "is not an immutable module-level binding (`mut` bindings and imports are excluded)",
                ))
            });
        }
        Some(runtime_const(name, &env.get(name)?))
    }

    /// The budget a construct declares, folded at call time. Values were
    /// validated as constants at load; names resolve only to the module's
    /// immutable top-level bindings.
    pub(crate) fn declared_budget(
        &self,
        site: BudgetSite,
        module: &str,
        owner: &str,
        body: &[Stmt],
    ) -> Result<BudgetSpec, String> {
        let mut fold_value =
            |expr: &Expr| fold(expr, &mut |name| self.budget_name(module, None, name));
        construct_budget(site, owner, body, &mut fold_value).map_err(|errors| {
            errors
                .into_iter()
                .map(|(_, message)| message)
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    /// `with budget(...)` arguments, folded the same way; a local or
    /// parameter shadowing the named constant is refused.
    pub(crate) fn scoped_budget(&self, ctx: &Ctx, args: &CallArgs) -> Result<BudgetSpec, String> {
        let mut fold_value = |expr: &Expr| {
            fold(expr, &mut |name| {
                self.budget_name(&ctx.module, Some(&ctx.env), name)
            })
        };
        parse_clause(
            BudgetSite::WithScope,
            Span::dummy(),
            &args.args,
            &args.kwargs,
            false,
            &mut fold_value,
        )
        .map_err(|errors| {
            errors
                .into_iter()
                .map(|(_, message)| message)
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    /// Token count of `text`: the loaded model's tokenizer when there is one,
    /// else [`estimate_tokens`].
    pub(crate) fn count_tokens(&self, text: &str) -> i64 {
        self.canonical_token_count(text, false).0
    }

    /// Match inference encode(prompt, true), including request-only tokenizer
    /// postprocessing/special tokens. Plain text/completion counting stays false.
    pub(crate) fn count_model_prompt_tokens(&self, text: &str) -> i64 {
        self.canonical_token_count(text, true).0
    }

    fn canonical_token_count(&self, text: &str, _request: bool) -> (i64, Option<&str>) {
        #[cfg(feature = "real-model")]
        {
            let count = if _request {
                self.real.count_request_tokens(text)
            } else {
                self.real.count_tokens(text)
            };
            if let Some(count) = count {
                return (count as i64, self.real.tokenizer_identity());
            }
        }
        (estimate_tokens(text), None)
    }

    pub(crate) fn count_complete_tokens(&self, text: &str) -> crate::errors::ExecResult<u64> {
        self.complete_token_count(text, false)
    }

    pub(crate) fn count_complete_request_tokens(
        &self,
        text: &str,
    ) -> crate::errors::ExecResult<u64> {
        self.complete_token_count(text, true)
    }

    fn complete_token_count(&self, text: &str, request: bool) -> crate::errors::ExecResult<u64> {
        let (count, _identity) = self.canonical_token_count(text, request);
        #[cfg(feature = "real-model")]
        if self.real.tokenizer_identity().is_some() && _identity.is_none() {
            return Err(crate::errors::Flow::Error(crate::errors::RtError::new(
                "ModelResourceError", "prepared tokenizer could not count complete-request text; changing accounting units is forbidden")));
        }
        Ok(count.max(0) as u64)
    }

    fn complete_nested_model_breach(&self) -> Option<Breach> {
        let delegated = self.active_providers.contains("judge.bounded")
            && !self.active_providers.contains("generate")
            && self
                .complete_verifier_turn
                .as_ref()
                .is_some_and(|turn| turn.in_delegate);
        (self.complete_provider_boundary && !self.active_providers.is_empty() && !delegated).then(
            || Breach {
                key: BudgetKey::ModelCalls,
                limit: Amount::Count(0),
                spent: Amount::Count(0),
                owner: "complete-provider envelope".into(),
                operation: "an unreserved nested model call",
            },
        )
    }

    /// Read-only tokenizer initialization precedes pure planning. Weight loading
    /// and its model.load demand occur ONLY after successful edit admission.
    pub(crate) fn prepare_complete_backend(
        &mut self,
        ctx: &Ctx,
        span: sema_core::span::Span,
    ) -> crate::errors::ExecResult<()> {
        let native = ["models.bundle", "models.generate", "models.tokenizer"]
            .iter()
            .any(|key| self.config.values.contains_key(*key));
        if !native {
            return Ok(());
        }
        #[cfg(feature = "real-model")]
        {
            let root = std::fs::canonicalize(&self.root).map_err(|error| {
                crate::errors::Flow::Error(crate::errors::RtError::new(
                    "ModelResourceError",
                    format!("cannot resolve tokenizer project root: {error}"),
                ))
            })?;
            let config = self.config.clone();
            // Moving the backend preserves cached weights; no model is dropped.
            let mut backend =
                std::mem::replace(&mut self.real, crate::realmodel::RealBackend::new());
            let mut denied = None;
            let result = backend.prepare_complete_tokenizer(&root, &config, |path| {
                let Some(relative) = path.strip_prefix(&root).ok().and_then(|path| path.to_str())
                else {
                    denied = Some(crate::errors::Flow::Error(crate::errors::RtError::new(
                        "Denied",
                        "tokenizer read escaped the authorized project root",
                    )));
                    return Err("tokenizer read denied".into());
                };
                match self.check_effect_op_scoped_resource(ctx, span, "fs.read", relative, relative)
                {
                    Ok(()) => Ok(()),
                    Err(error) => {
                        denied = Some(error);
                        Err("tokenizer read denied".into())
                    }
                }
            });
            self.real = backend;
            if let Some(error) = denied {
                return Err(error);
            }
            if let Err(error) = result {
                return self.model_err_at(ctx, span, &error);
            }
            Ok(())
        }
        #[cfg(not(feature = "real-model"))]
        self.err_at(
            ctx,
            span,
            "ModelUnavailable",
            "native complete generation requires the real-model feature",
        )
    }

    /// Native generation has a fixed supported context ceiling. This is not a
    /// model metadata guess, aggregate budget, or output clamp. Independent
    /// generation providers do not inherit the local backend's context limit.
    pub(crate) fn admit_complete_native_context(
        &self,
        request: u64,
        completion: usize,
    ) -> crate::errors::ExecResult<()> {
        #[cfg(feature = "real-model")]
        if !self.capability_providers.contains_key("generate")
            && crate::engine::has_generate_backend(self)
        {
            let ceiling = sema_model::MAX_LOCAL_CONTEXT_TOKENS as u64;
            if request
                .checked_add(completion as u64)
                .is_none_or(|total| total > ceiling)
            {
                return Err(crate::errors::Flow::Error(crate::errors::RtError::with_fields(
                    "ResourceAdmissionRejected", "complete native request plus output reserve exceeds the supported local context ceiling",
                    vec![("prompt_tokens".into(), Value::Int(i64::try_from(request).unwrap_or(i64::MAX))),
                         ("completion_tokens".into(), Value::Int(completion as i64)),
                         ("context_tokens".into(), Value::Int(ceiling as i64))],
                )));
            }
        }
        #[cfg(not(feature = "real-model"))]
        let _ = (request, completion);
        Ok(())
    }

    /// Reserve the COMPLETE response, never a one-token teaser or an input-copy
    /// proxy. Every live frame participates; this check does not spend tokens.
    pub(crate) fn admit_complete_request(
        &self,
        prompt_tokens: u64,
        completion: usize,
    ) -> Result<(), Breach> {
        self.admit_complete_operation(1, prompt_tokens.saturating_add(completion as u64))
    }

    /// Whole-operation envelopes include every planned generation/verifier call.
    pub(crate) fn admit_complete_operation(&self, calls: u64, tokens: u64) -> Result<(), Breach> {
        if let Some(breach) = self.complete_nested_model_breach() {
            return Err(breach);
        }
        for frame in &self.budget_stack {
            self.check_frame_time(frame, "complete-document admission")?;
            for (key, needed) in [(BudgetKey::ModelCalls, calls), (BudgetKey::Tokens, tokens)] {
                if let Some(limit) = frame.spec.count(key) {
                    let spent = frame.spent(key);
                    if needed > limit.saturating_sub(spent) || spent > limit {
                        return Err(frame_breach(
                            frame,
                            key,
                            limit,
                            spent,
                            "complete-document admission",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// The planner is pure. Authorized tokenizer-only preparation precedes it;
    /// actual inference later reuses the exact prepared tokenizer object.
    pub(crate) fn complete_tokenizer_identity(&self) -> crate::errors::ExecResult<String> {
        let real_requested = ["models.bundle", "models.generate", "models.tokenizer"]
            .iter()
            .any(|key| self.config.values.contains_key(*key));
        #[cfg(feature = "real-model")]
        {
            if real_requested
                && !self.real.matches_generation(
                    self.config.model_bundle_identity.as_deref(),
                    self.config.legacy_model_paths.as_ref(),
                )
            {
                return Err(crate::errors::Flow::Error(crate::errors::RtError::new(
                    "RequestPlanningUnavailable", "configured generation tokenizer has not been prepared with the exact configured identity")));
            }
            if let Some(identity) = self.real.tokenizer_identity() {
                return Ok(format!("loaded-tokenizer:{identity}"));
            }
        }
        if real_requested {
            return Err(crate::errors::Flow::Error(crate::errors::RtError::new(
                "RequestPlanningUnavailable",
                "configured generation tokenizer is unavailable after read-only preparation",
            )));
        }
        Ok("utf8-byte-ceil-four:v1".into())
    }

    /// Pre-flight one model call: refuse it if any active frame would exceed
    /// `model_calls`, could not fit the prompt plus one completion token in
    /// `tokens`, or is out of `time`. Returns `max_tokens` clamped to the
    /// tightest remaining token budget.
    pub(crate) fn preflight_model_call(
        &self,
        prompt: &str,
        max_tokens: usize,
    ) -> Result<usize, Breach> {
        self.preflight_model_calls(
            1,
            self.count_model_prompt_tokens(prompt).max(0) as u64,
            max_tokens,
        )
    }

    /// Pre-flight `calls` model calls whose prompts total `prompt_tokens`;
    /// the returned per-call completion ceiling fits all of them.
    pub(crate) fn preflight_model_calls(
        &self,
        calls: u64,
        prompt_tokens: u64,
        max_tokens: usize,
    ) -> Result<usize, Breach> {
        if let Some(breach) = self.complete_nested_model_breach() {
            return Err(breach);
        }
        let mut ceiling = max_tokens;
        for frame in &self.budget_stack {
            self.check_frame_time(frame, "this model call")?;
            if let Some(limit) = frame.spec.model_calls {
                let spent = frame.spent(BudgetKey::ModelCalls);
                if spent.saturating_add(calls) > limit {
                    return Err(frame_breach(
                        frame,
                        BudgetKey::ModelCalls,
                        limit,
                        spent,
                        "this model call",
                    ));
                }
            }
            if let Some(limit) = frame.spec.tokens {
                let spent = frame.spent(BudgetKey::Tokens);
                let needed = spent.saturating_add(prompt_tokens).saturating_add(calls);
                if needed > limit {
                    return Err(frame_breach(
                        frame,
                        BudgetKey::Tokens,
                        limit,
                        spent,
                        "this model call",
                    ));
                }
                let per_call = (limit - spent - prompt_tokens) / calls.max(1);
                ceiling = ceiling.min(usize::try_from(per_call).unwrap_or(usize::MAX));
            }
        }
        Ok(ceiling)
    }

    /// Before charging a completion the caller produced itself (the
    /// deterministic engine): the first frame whose `tokens` cap the prompt
    /// plus `output` would exceed. Nothing has been charged yet, so the breach
    /// reports the spend before this call.
    pub(crate) fn completion_breach(&self, prompt: &str, output: &str) -> Option<Breach> {
        let needed = (self.count_model_prompt_tokens(prompt).max(0)
            + self.count_tokens(output).max(0)) as u64;
        self.budget_stack.iter().find_map(|frame| {
            let limit = frame.spec.tokens?;
            let spent = frame.spent(BudgetKey::Tokens);
            (spent.saturating_add(needed) > limit)
                .then(|| frame_breach(frame, BudgetKey::Tokens, limit, spent, "this model call"))
        })
    }

    /// After charging a call: a frame whose spend now exceeds a cap (a backend
    /// that ignored the clamped `max_tokens`).
    pub(crate) fn budget_overrun(&self) -> Option<Breach> {
        self.budget_stack.iter().find_map(|frame| {
            [BudgetKey::ModelCalls, BudgetKey::Tokens]
                .into_iter()
                .find_map(|key| {
                    let limit = frame.spec.count(key)?;
                    let spent = frame.spent(key);
                    (spent > limit)
                        .then(|| frame_breach(frame, key, limit, spent, "returning the result"))
                })
        })
    }

    /// Pre-flight `count` agent invocations against every frame's
    /// `agent_calls`, then charge them.
    pub(crate) fn charge_agent_calls(&mut self, count: u64) -> Result<(), Breach> {
        for frame in &self.budget_stack {
            self.check_frame_time(frame, "this agent call")?;
            if let Some(limit) = frame.spec.agent_calls {
                let spent = frame.spent(BudgetKey::AgentCalls);
                if spent.saturating_add(count) > limit {
                    return Err(frame_breach(
                        frame,
                        BudgetKey::AgentCalls,
                        limit,
                        spent,
                        "this agent call",
                    ));
                }
            }
        }
        for frame in &self.budget_stack {
            frame.spend.charge_agents(count);
        }
        Ok(())
    }

    /// Pre-flight a `spawn` creating a task at absolute depth `depth`.
    pub(crate) fn check_spawn_budget(&self, depth: u64) -> Result<(), Breach> {
        for frame in &self.budget_stack {
            if let Some(limit) = frame.spec.spawn_depth {
                let relative = depth.saturating_sub(frame.base_spawn_depth);
                if relative > limit {
                    return Err(Breach {
                        key: BudgetKey::SpawnDepth,
                        limit: Amount::Count(limit),
                        spent: Amount::Count(relative - 1),
                        owner: frame.owner.clone(),
                        operation: "this spawn",
                    });
                }
            }
        }
        Ok(())
    }

    /// The cooperative `time` check run at every effect operation.
    pub(crate) fn check_time_budget(&self, operation: &'static str) -> Result<(), Breach> {
        for frame in &self.budget_stack {
            self.check_frame_time(frame, operation)?;
        }
        Ok(())
    }

    fn check_frame_time(&self, frame: &BudgetFrame, operation: &'static str) -> Result<(), Breach> {
        if let Some(limit) = frame.spec.time {
            let elapsed = frame.elapsed_seconds();
            if elapsed > limit {
                return Err(Breach {
                    key: BudgetKey::Time,
                    limit: Amount::Seconds(limit),
                    spent: Amount::Seconds(elapsed),
                    owner: frame.owner.clone(),
                    operation,
                });
            }
        }
        Ok(())
    }

    /// A breach as a typed error located at the operation's call site.
    pub(crate) fn breach_at(&self, ctx: &Ctx, span: Span, breach: &Breach) -> Flow {
        Flow::Error(breach.error(format!(
            "{} [{}]",
            breach.message(),
            self.locate(&ctx.module, span)
        )))
    }

    /// A breach raised where only the declaration span is known (inside a
    /// `simulate` body): located by the nearest enclosing call expression.
    pub(crate) fn breach_at_call_site(&self, breach: &Breach) -> Flow {
        let mut error = breach.error(breach.message());
        error.pending_site = true;
        Flow::Error(error)
    }
}

fn frame_breach(
    frame: &BudgetFrame,
    key: BudgetKey,
    limit: u64,
    spent: u64,
    operation: &'static str,
) -> Breach {
    Breach {
        key,
        limit: Amount::Count(limit),
        spent: Amount::Count(spent),
        owner: frame.owner.clone(),
        operation,
    }
}

/// A module constant's runtime value as a budget constant.
fn runtime_const(name: &str, value: &Value) -> Result<Const, String> {
    if let Some(seconds) = crate::domains::duration_seconds(value) {
        return Ok(Const::Seconds(seconds));
    }
    match value {
        Value::Int(n) => Ok(Const::Int(i128::from(*n))),
        other => Err(format!(
            "`{name}` is a {}, not an integer or duration constant",
            other.type_name()
        )),
    }
}

/// Whether a body contains a `spawn` expression (AST walk, so a comment or a
/// string mentioning "spawn" cannot trip it).
pub(crate) fn body_spawns(body: &[Stmt]) -> bool {
    let mut found = false;
    crate::totality::walk_stmts(body, &mut |stmt| {
        crate::totality::walk_stmt_exprs(stmt, &mut |expr| {
            if matches!(expr.kind, ExprKind::Spawn(_)) {
                found = true;
            }
        });
    });
    found
}

/// What an agent/circuit/def can consume beyond its own model calls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Consumes {
    /// It (transitively) invokes an agent: a declared one, or one built at
    /// run time with `Agent.build`.
    pub agents: bool,
    /// It (transitively) evaluates a `spawn` or declares `agent.spawn`.
    pub spawns: bool,
}

/// A callable of the view: `(module, name)`.
pub(crate) type CallableKey = (String, String);

/// What a module-level name denotes for the call graph.
#[derive(Clone, PartialEq)]
enum Bound {
    Callable(CallableKey),
    /// A whole-module import (`import helpers`, `import app.helpers as h`).
    Module(Vec<String>),
}

/// Every module's top-level names that denote callables or modules: its own
/// defs/agents/circuits, then `from M import f [as g]` (followed through
/// re-exports) and `import M [as h]`.
fn module_scopes(
    view: &[(&str, &Module)],
    package: &str,
) -> BTreeMap<String, BTreeMap<String, Bound>> {
    let mut scopes: BTreeMap<String, BTreeMap<String, Bound>> = BTreeMap::new();
    for (name, module) in view {
        let scope = scopes.entry((*name).to_string()).or_default();
        for decl in &module.decls {
            let callable = match &decl.kind {
                DeclKind::Def(def) | DeclKind::Provide(def, _) => &def.name,
                DeclKind::Agent(agent) => &agent.callable.name,
                DeclKind::Circuit(circuit) => &circuit.callable.name,
                _ => continue,
            };
            scope.insert(
                callable.clone(),
                Bound::Callable(((*name).to_string(), callable.clone())),
            );
        }
    }
    // Imports resolve against the scopes built so far; a few rounds follow
    // re-export chains (`from a import f` in `b`, `from b import f` here).
    for _ in 0..8 {
        let mut changed = false;
        for (name, module) in view {
            for decl in &module.decls {
                let DeclKind::Import {
                    module: path,
                    names,
                    alias,
                    ..
                } = &decl.kind
                else {
                    continue;
                };
                let targets = import_targets(view, package, path);
                let mut bound = Vec::new();
                match names {
                    None => {
                        let local = alias
                            .clone()
                            .or_else(|| path.last().cloned())
                            .unwrap_or_default();
                        bound.push((
                            local,
                            Bound::Module(
                                targets
                                    .iter()
                                    .map(|(target, _)| (*target).to_string())
                                    .collect(),
                            ),
                        ));
                    }
                    Some(names) => {
                        for (original, local) in names {
                            let found = targets.iter().find_map(|(target, _)| {
                                match scopes.get(*target).and_then(|scope| scope.get(original)) {
                                    Some(Bound::Callable(key)) => Some(key.clone()),
                                    _ => None,
                                }
                            });
                            if let Some(key) = found {
                                bound.push((
                                    local.clone().unwrap_or_else(|| original.clone()),
                                    Bound::Callable(key),
                                ));
                            }
                        }
                    }
                }
                let scope = scopes.get_mut(*name).expect("one scope per module");
                for (local, value) in bound {
                    if !scope.contains_key(&local) {
                        scope.insert(local, value);
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    scopes
}

/// Whole-view consumption by resolved callable `(module, name)`: a direct
/// AST walk of every top-level `def`/`agent`/`circuit`, closed over the
/// scope-resolved reference graph. Any reference to a callable — a call, a
/// callable passed or bound as a value (`f = a`, `apply(a, x)`), a
/// `module.f` attribute, a `use tools [...]` entry — is an edge, so calling
/// it through a value cannot evade a cap; a local or parameter shadowing a
/// module name is not. A row declaring `agent.spawn` can spawn.
pub(crate) fn consumption(
    view: &[(&str, &Module)],
    package: &str,
) -> BTreeMap<CallableKey, Consumes> {
    let scopes = module_scopes(view, package);
    let mut agents: BTreeSet<CallableKey> = BTreeSet::new();
    let mut direct: BTreeMap<CallableKey, (Consumes, BTreeSet<CallableKey>)> = BTreeMap::new();
    for (module_name, module) in view {
        let scope = &scopes[*module_name];
        for decl in &module.decls {
            let def = match &decl.kind {
                DeclKind::Agent(agent) => {
                    agents.insert(((*module_name).to_string(), agent.callable.name.clone()));
                    &agent.callable
                }
                DeclKind::Circuit(circuit) => &circuit.callable,
                DeclKind::Def(def) | DeclKind::Provide(def, _) => def,
                _ => continue,
            };
            let mut locals = crate::totality::assigned_names(&def.body);
            locals.extend(def.params.iter().map(|param| param.name.clone()));
            let mut consumes = Consumes {
                agents: false,
                spawns: def
                    .effects
                    .effects()
                    .iter()
                    .any(|effect| effect.path.join(".") == "agent.spawn"),
            };
            let mut callees = BTreeSet::new();
            let module_scope = |name: &str| {
                if locals.contains(name) {
                    None
                } else {
                    scope.get(name)
                }
            };
            crate::totality::walk_stmts(&def.body, &mut |stmt| {
                crate::totality::walk_stmt_exprs(stmt, &mut |expr| match &expr.kind {
                    ExprKind::Spawn(_) => consumes.spawns = true,
                    ExprKind::Name(name) => {
                        if let Some(Bound::Callable(key)) = module_scope(name) {
                            callees.insert(key.clone());
                        }
                    }
                    ExprKind::Attr { obj, name } => match &obj.kind {
                        ExprKind::Name(head) if head == "Agent" && name == "build" => {
                            consumes.agents = true;
                        }
                        ExprKind::Name(head) => {
                            if let Some(Bound::Module(targets)) = module_scope(head) {
                                for target in targets {
                                    if let Some(Bound::Callable(key)) =
                                        scopes.get(target).and_then(|scope| scope.get(name))
                                    {
                                        callees.insert(key.clone());
                                    }
                                }
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                });
            });
            let entry = direct
                .entry(((*module_name).to_string(), def.name.clone()))
                .or_default();
            entry.0.agents |= consumes.agents;
            entry.0.spawns |= consumes.spawns;
            entry.1.extend(callees);
        }
    }
    for (consumes, callees) in direct.values_mut() {
        consumes.agents |= callees.iter().any(|callee| agents.contains(callee));
    }
    let mut result: BTreeMap<CallableKey, Consumes> = direct
        .iter()
        .map(|(key, (consumes, _))| (key.clone(), *consumes))
        .collect();
    loop {
        let mut changed = false;
        for (key, (_, callees)) in &direct {
            let mut merged = result[key];
            for callee in callees {
                if let Some(other) = result.get(callee) {
                    merged.agents |= other.agents;
                    merged.spawns |= other.spawns;
                }
            }
            if merged != result[key] {
                result.insert(key.clone(), merged);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    result
}

type BoundCallable<'m> = (String, &'m [Param], Option<&'m Expr>);

/// Every `def` nested (at any depth) in `block`, as a [`BoundCallable`].
fn nested<'m>(block: &'m [Stmt], out: &mut Vec<BoundCallable<'m>>) {
    for stmt in block {
        match &stmt.kind {
            StmtKind::Def(def) => {
                out.push((format!("`{}`", def.name), &def.params, def.by.as_ref()));
                nested(&def.body, out);
            }
            StmtKind::If { arms, else_ } => {
                for (_, body) in arms {
                    nested(body, out);
                }
                if let Some(body) = else_ {
                    nested(body, out);
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::LoopUntil { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => nested(body, out),
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    nested(&arm.body, out);
                }
            }
            StmtKind::Expect { body, excepts, .. } => {
                nested(body, out);
                for arm in excepts {
                    nested(&arm.body, out);
                }
            }
            StmtKind::Directive {
                body: Some(body), ..
            } => nested(body, out),
            _ => {}
        }
    }
}

/// Every callable of a module that can carry `by` or `budget`: top-level
/// defs/agents/operators, `impl`/`trait`/`struct` methods, and nested defs —
/// as `(owner label, parameters, by)`.
fn bound_callables(module: &Module) -> Vec<BoundCallable<'_>> {
    let mut out: Vec<BoundCallable<'_>> = Vec::new();
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(def) | DeclKind::Provide(def, _) => {
                out.push((format!("`{}`", def.name), &def.params, def.by.as_ref()));
                nested(&def.body, &mut out);
            }
            DeclKind::Agent(agent) => {
                let callable = &agent.callable;
                out.push((
                    format!("agent `{}`", callable.name),
                    &callable.params,
                    callable.by.as_ref(),
                ));
                nested(&callable.body, &mut out);
            }
            DeclKind::Circuit(circuit) => nested(&circuit.callable.body, &mut out),
            DeclKind::Operator(operator) => {
                out.push((
                    format!("operator `{}`", operator.op),
                    &operator.params,
                    operator.by.as_ref(),
                ));
                nested(&operator.body, &mut out);
            }
            DeclKind::Struct(decl) => nested(&decl.items, &mut out),
            DeclKind::Enum(decl) => nested(&decl.items, &mut out),
            DeclKind::Impl(decl) => nested(&decl.items, &mut out),
            DeclKind::Trait(decl) | DeclKind::Suite(decl) => nested(&decl.body, &mut out),
            DeclKind::Test { body, .. } => nested(body, &mut out),
            _ => {}
        }
    }
    out
}

/// The modules in `view` an import path names: the package-qualified or bare
/// dotted path, or the module stem (module ids are globally unique stems).
pub(crate) fn import_targets<'v>(
    view: &[(&'v str, &'v Module)],
    package: &str,
    path: &[String],
) -> Vec<(&'v str, &'v Module)> {
    let joined = path.join(".");
    let unqualified = match path.split_first() {
        Some((head, rest)) if head == package && !rest.is_empty() => rest.join("."),
        _ => joined.clone(),
    };
    let leaf = path.last().map(String::as_str).unwrap_or("");
    let exact: Vec<_> = view
        .iter()
        .filter(|(name, _)| *name == joined || *name == unqualified)
        .copied()
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    view.iter()
        .filter(|(name, _)| *name == leaf)
        .copied()
        .collect()
}

/// How `name` resolves as a model binding at module scope of `module`.
enum ModelName {
    Model,
    /// A module binding that is not a model (`function`, `agent`, ...).
    Other(&'static str),
    /// Imported from a module in view that does not declare it as a model.
    ImportedNonModel(String),
    /// Imported from a module out of view — unknowable here.
    OutOfView,
    Undeclared,
}

fn resolve_model_name(
    module: &Module,
    name: &str,
    view: &[(&str, &Module)],
    package: &str,
    full_view: bool,
    depth: usize,
) -> ModelName {
    let mut found = ModelName::Undeclared;
    for decl in &module.decls {
        let here = match &decl.kind {
            DeclKind::Model { name: model, .. } if model == name => ModelName::Model,
            DeclKind::Def(def) | DeclKind::Provide(def, _) if def.name == name => {
                ModelName::Other("function")
            }
            DeclKind::Agent(agent) if agent.callable.name == name => ModelName::Other("agent"),
            DeclKind::Circuit(circuit) if circuit.callable.name == name => {
                ModelName::Other("circuit")
            }
            DeclKind::Stmt(Stmt {
                kind:
                    StmtKind::Assign {
                        target: sema_core::ast::AssignTarget::Name(bound),
                        value,
                        ..
                    },
                ..
            }) if bound == name => {
                let origin = match &value.kind {
                    ExprKind::Name(origin) => Some(origin.as_str()),
                    ExprKind::Call { func, .. } => match &func.kind {
                        ExprKind::Attr { obj, name } if name == "with" => match &obj.kind {
                            ExprKind::Name(origin) => Some(origin.as_str()),
                            _ => None,
                        },
                        _ => None,
                    },
                    _ => None,
                };
                if depth < 8
                    && origin.is_some_and(|origin| {
                        origin != name
                            && matches!(
                                resolve_model_name(
                                    module,
                                    origin,
                                    view,
                                    package,
                                    full_view,
                                    depth + 1
                                ),
                                ModelName::Model | ModelName::OutOfView
                            )
                    })
                {
                    ModelName::Model
                } else {
                    ModelName::Other("module binding")
                }
            }
            DeclKind::Import {
                module: path,
                names: Some(names),
                ..
            } => {
                let Some((original, _)) = names
                    .iter()
                    .find(|(original, alias)| alias.as_deref().unwrap_or(original) == name)
                else {
                    continue;
                };
                let targets = import_targets(view, package, path);
                if targets.is_empty() {
                    if full_view {
                        ModelName::ImportedNonModel(path.join("."))
                    } else {
                        ModelName::OutOfView
                    }
                } else if depth < 8
                    && targets.iter().any(|(_, target)| {
                        matches!(
                            resolve_model_name(
                                target,
                                original,
                                view,
                                package,
                                full_view,
                                depth + 1
                            ),
                            ModelName::Model | ModelName::OutOfView
                        )
                    })
                {
                    ModelName::Model
                } else {
                    ModelName::ImportedNonModel(path.join("."))
                }
            }
            _ => continue,
        };
        // A later top-level binding of the same name wins, as at run time.
        found = here;
    }
    found
}

/// D-4: every `by X` resolves in its module's scope to a declared `model`,
/// a binding derived from a declared Model by alias or `.with(configuration)`,
/// or a `models.<capability>` seam. Parameters and non-model values still shadow
/// model declarations; runtime selection must produce an actual Model value.
pub(crate) fn by_bindings(
    module: &Module,
    view: &[(&str, &Module)],
    package: &str,
    full_view: bool,
    capabilities: &BTreeSet<String>,
) -> Vec<(Span, String)> {
    let declared: BTreeSet<&str> = view
        .iter()
        .flat_map(|(_, module)| module.decls.iter())
        .filter_map(|decl| match &decl.kind {
            DeclKind::Model { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    let mut errors = Vec::new();
    for (owner, params, by) in bound_callables(module) {
        let Some(by) = by else { continue };
        let problem = match &by.kind {
            ExprKind::Attr { obj, name } if matches!(&obj.kind, ExprKind::Name(seam) if seam == "models") => {
                (!capabilities.contains(name)).then(|| {
                    format!(
                        "{owner} `by models.{name}`: `{name}` is not a model capability; configure it in sema.toml (`[models] {name} = \"<id>\"`) or use one of {}",
                        capabilities.iter().map(|cap| format!("`{cap}`")).collect::<Vec<_>>().join(", ")
                    )
                })
            }
            ExprKind::Name(name) if params.iter().any(|param| param.name == *name) => Some(format!(
                "{owner} `by {name}`: `{name}` is a parameter here, not a declared model; rename it or the model"
            )),
            ExprKind::Name(name) => match resolve_model_name(module, name, view, package, full_view, 0) {
                ModelName::Model | ModelName::OutOfView => None,
                ModelName::Other(kind) => Some(format!(
                    "{owner} `by {name}`: `{name}` is a {kind} in this module, not a declared model"
                )),
                ModelName::ImportedNonModel(source) => Some(format!(
                    "{owner} `by {name}`: `{name}` is imported from `{source}`, which does not declare it as a `model`"
                )),
                ModelName::Undeclared if declared.contains(name.as_str()) => Some(format!(
                    "{owner} `by {name}`: `{name}` is not a declared model in this module; another module declares it — import it (`from <module> import {name}`)"
                )),
                ModelName::Undeclared => {
                    let hint = crate::resolve::did_you_mean(name, declared.iter().copied())
                        .map(|candidate| format!(" — did you mean `{candidate}`?"))
                        .unwrap_or_default();
                    Some(format!(
                        "{owner} `by {name}`: `{name}` is not a declared model; declare `model {name} = model(\"<id>\")` or bind a seam `by models.<capability>`{hint}"
                    ))
                }
            },
            _ => Some(format!(
                "{owner}: `by` must name a declared `model` binding or a `models.<capability>` seam"
            )),
        };
        if let Some(message) = problem {
            errors.push((by.span, message));
        }
    }
    errors
}

impl Interp {
    /// A clause value (`restart limit=`, `heal window=`) folded as a constant
    /// through the module's top-level bindings — the same rule as budgets.
    pub(crate) fn clause_const(&self, ctx: &Ctx, expr: &Expr) -> Result<Const, String> {
        fold(expr, &mut |name| {
            self.budget_name(&ctx.module, Some(&ctx.env), name)
        })
    }

    /// Sliding-window admission for `restart`/`heal` `window=` (§5.11): admit
    /// (and record) one more attempt iff fewer than `limit` attempts of this
    /// clause happened within the last `window` seconds.
    pub(crate) fn window_admits(&mut self, key: (String, u32), window: f64, limit: u64) -> bool {
        let now = Instant::now();
        let history = self.supervise_windows.entry(key).or_default();
        while history
            .front()
            .is_some_and(|at| now.duration_since(*at).as_secs_f64() > window)
        {
            history.pop_front();
        }
        if (history.len() as u64) < limit {
            history.push_back(now);
            true
        } else {
            false
        }
    }
}

impl BudgetSpec {
    /// Every key `envelope` caps must be capped no higher here — how a
    /// generated agent's budget is admitted under its envelope.
    pub(crate) fn within(&self, envelope: &BudgetSpec) -> Result<(), String> {
        for key in [
            BudgetKey::ModelCalls,
            BudgetKey::Tokens,
            BudgetKey::AgentCalls,
            BudgetKey::SpawnDepth,
        ] {
            if let Some(limit) = envelope.count(key) {
                match self.count(key) {
                    Some(value) if value <= limit => {}
                    Some(value) => {
                        return Err(format!(
                            "`{key}={value}` exceeds the envelope's `{key}={limit}`"
                        ))
                    }
                    None => {
                        return Err(format!(
                            "the envelope caps `{key}={limit}`; the spec must cap it too"
                        ))
                    }
                }
            }
        }
        if let Some(limit) = envelope.time {
            match self.time {
                Some(value) if value <= limit => {}
                _ => return Err("the spec's `time` must be capped within the envelope's".into()),
            }
        }
        Ok(())
    }

    /// The `budget k=v, ...` clause that declares exactly these caps.
    pub(crate) fn clause_kwargs(&self) -> Vec<(String, Expr)> {
        let lit = |kind: Lit| Expr {
            span: Span::dummy(),
            kind: ExprKind::Lit(kind),
        };
        let mut kwargs = Vec::new();
        for key in [
            BudgetKey::ModelCalls,
            BudgetKey::Tokens,
            BudgetKey::AgentCalls,
            BudgetKey::SpawnDepth,
        ] {
            if let Some(value) = self.count(key) {
                kwargs.push((
                    key.as_str().to_string(),
                    lit(Lit::Int(i64::try_from(value).unwrap_or(i64::MAX))),
                ));
            }
        }
        if let Some(seconds) = self.time {
            kwargs.push((
                "time".to_string(),
                lit(Lit::Quantity {
                    value: seconds,
                    unit: "s".into(),
                }),
            ));
        }
        kwargs
    }
}

/// Why `field` cannot be a field of a std.agents `Budget` record: the record
/// has exactly the budget keys; a retired spelling gets its replacement.
pub(crate) fn record_key_error(field: &str) -> Option<String> {
    key_error(BudgetSite::Record, field)
}

/// Read a std.agents `Budget` record (§5.54): `None` fields are uncapped; a
/// field outside the budget vocabulary is refused, never ignored.
pub(crate) fn record_budget(value: &Value) -> Result<BudgetSpec, String> {
    let Value::Struct(record) = value else {
        return Err(format!(
            "expected a `Budget` record, got {}",
            value.type_name()
        ));
    };
    if record.ty != "Budget" {
        return Err(format!("expected a `Budget` record, got {}", record.ty));
    }
    let fields = record.fields.borrow();
    if let Some(message) = fields.keys().find_map(|field| record_key_error(field)) {
        return Err(message);
    }
    let mut spec = BudgetSpec::default();
    for key in BudgetKey::ALL {
        let value = fields.get(key.as_str()).cloned().unwrap_or(Value::None);
        let folded = match (&value, key.is_duration()) {
            (Value::None, _) => continue,
            (Value::Int(n), false) => Const::Int(i128::from(*n)),
            (_, true) if crate::domains::duration_seconds(&value).is_some() => {
                Const::Seconds(crate::domains::duration_seconds(&value).expect("checked"))
            }
            (other, _) => {
                return Err(format!(
                    "Budget.{key} must be {}, got {}",
                    if key.is_duration() {
                        "a duration"
                    } else {
                        "an int"
                    },
                    other.type_name()
                ))
            }
        };
        admit(key, folded, &mut spec)?;
    }
    Ok(spec)
}

impl Interp {
    /// Reserve an isolated parallel fan-out of `members` agent invocations:
    /// refuse it unless every frame has room for one agent call and one model
    /// call per member, then return each member's even share of every
    /// remainder (§5.54).
    pub(crate) fn reserve_parallel(&self, members: u64) -> Result<BudgetSpec, Breach> {
        let mut share = BudgetSpec::default();
        if members == 0 {
            return Ok(share);
        }
        let tighten = |slot: &mut Option<u64>, value: u64| {
            *slot = Some(slot.map_or(value, |current| current.min(value)));
        };
        for frame in &self.budget_stack {
            self.check_frame_time(frame, "this parallel fan-out")?;
            for key in [
                BudgetKey::AgentCalls,
                BudgetKey::ModelCalls,
                BudgetKey::Tokens,
            ] {
                let Some(limit) = frame.spec.count(key) else {
                    continue;
                };
                let spent = frame.spent(key);
                let remaining = limit.saturating_sub(spent);
                if remaining < members {
                    return Err(frame_breach(
                        frame,
                        key,
                        limit,
                        spent,
                        "this parallel fan-out",
                    ));
                }
                let slot = match key {
                    BudgetKey::AgentCalls => &mut share.agent_calls,
                    BudgetKey::ModelCalls => &mut share.model_calls,
                    _ => &mut share.tokens,
                };
                tighten(slot, remaining / members);
            }
            if let Some(limit) = frame.spec.spawn_depth {
                let used = self
                    .current_spawn_depth
                    .saturating_sub(frame.base_spawn_depth);
                tighten(&mut share.spawn_depth, limit.saturating_sub(used));
            }
            if let Some(limit) = frame.spec.time {
                let remaining = (limit - frame.elapsed_seconds()).max(0.0);
                share.time = Some(
                    share
                        .time
                        .map_or(remaining, |current| current.min(remaining)),
                );
            }
        }
        Ok(share)
    }
}

/// The one rule for every millisecond-resolution duration clause — a
/// bridge's `timeout 5s` and a service's `budget time=250ms`: a duration
/// literal (or constant arithmetic folding to one) that is a whole number of
/// milliseconds within `1ms..=max`. A fractional millisecond is rejected,
/// never rounded, so `1.4ms` cannot silently become `1ms`. The error is the
/// predicate the caller prefixes with its clause (`` `timeout` ``).
pub(crate) fn duration_millis(
    expr: &Expr,
    max: std::time::Duration,
) -> Result<std::time::Duration, String> {
    let seconds = match fold(expr, &mut |_| None)? {
        Const::Seconds(seconds) => seconds,
        Const::Int(n) => {
            return Err(format!(
                "takes a duration, not a bare number: write `{n}ms` or `{n}s`"
            ))
        }
    };
    let millis = (seconds * 1_000.0).round();
    if !(1.0..=max.as_millis() as f64).contains(&millis)
        || (seconds * 1_000.0 - millis).abs() > 1e-9
    {
        return Err(format!(
            "must be a whole number of milliseconds from 1ms through {}ms",
            max.as_millis()
        ));
    }
    Ok(std::time::Duration::from_millis(millis as u64))
}
