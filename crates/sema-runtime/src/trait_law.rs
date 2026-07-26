//! Trait laws (§3.9) — the single definition of what `law <name>: <property>`
//! means, shared by static checking (`check.rs`), the loader's trait registry
//! (`loader.rs`), and the assurance engine (`assure.rs`).
//!
//! # Surface
//!
//! ```text
//! trait Ord (Eq):
//!     def compare(self, other: Self) -> int
//!     law reflexive: compare(a, a) == 0
//! ```
//!
//! The parser has no dedicated law node: the clause lands as the generic
//! `StmtKind::Directive { name: Directive::Law, args: [Name("reflexive")], body:
//! Some([Expr(...)]) }`. [`decode`] is the only place that shape is read, so
//! the three consumers cannot drift apart.
//!
//! # Binding convention
//!
//! A law is a **universally quantified property over the implementing type**.
//! `law reflexive: compare(a, a) == 0` has a free `a` and no binder, so the
//! convention has to be stated rather than inferred. Inside a law property:
//!
//! 1. A name that is a method of the trait — or of one of its supertraits — is
//!    a **method reference**, callable receiver-first: `compare(a, b)` means
//!    `a.compare(b)`. Writing `a.compare(b)` directly is equally valid, and is
//!    the only form available for a method taking `*args`/`**kwargs`.
//! 2. A name bound by a binder *inside* the property — a lambda parameter or a
//!    comprehension pattern — belongs to that binder, over exactly the
//!    subexpression the binder governs.
//! 3. A name that resolves in the **trait's declaring module** (a module-level
//!    binding, an import, or a prelude name) keeps that meaning. Laws are
//!    written next to the trait, so that is the scope their author was in.
//! 4. Every remaining free name is **implicitly universally quantified over
//!    `Self`**, the implementing type. Distinct names quantify independently:
//!    `law transitive: (less(a, b) and less(b, c)) ⇒ less(a, c)` draws `a`, `b`
//!    and `c` as three separate values.
//!
//! Rule 3 outranks rule 4 on purpose: a law that wants to mention a constant
//! must be able to name it. The cost is that a module-level binding shadows
//! quantification, which is why the order is documented here, in `docs/`, and
//! in the language reference rather than left to be discovered.
//!
//! # What a property may evaluate to
//!
//! A law property must be truth-valued: a `bool`, or a definite `Truth` from
//! Sema's three-valued connectives (`⇒`, `⇔`, `¬`). `Truth.unknown` is neither
//! a hold nor a refutation and is reported as such — a law that goes
//! indeterminate on concrete values is evidence of nothing. Anything else (an
//! `int`, a list, a lambda) is rejected at check time by [`validate`].
//!
//! # Strength of the evidence
//!
//! `sema assure` *property-tests* laws — it generates values and looks for a
//! counterexample. A law that passes means **no counterexample was found in the
//! generated cases**. That is falsification evidence, never a proof. No
//! diagnostic, report line, or doc comment may claim a law was "verified",
//! "proved", or "guaranteed".

use std::rc::Rc;

use sema_core::ast::{
    BinOp, Block, Directive, Expr, ExprKind, Lit, Pattern, PatternKind, Stmt, StmtKind, UnaryOp,
};
use sema_core::span::Span;

/// The directive the parser gives a `law` clause.
const LAW_DIRECTIVE: Directive = Directive::Law;

/// A `law` clause exactly as written. The two things that can be missing stay
/// `None` so [`validate`] can report each against its own span.
pub(crate) struct LawClause<'a> {
    /// Span of the whole clause line.
    pub span: Span,
    /// `law <name>` — `None` when the clause names nothing.
    pub name: Option<&'a str>,
    /// The single `: <property>` expression — `None` when the clause has no
    /// body, or a body that is not exactly one expression statement.
    pub property: Option<&'a Expr>,
}

/// Decode one statement as a law clause, or `None` if it is not a `law` line.
pub(crate) fn decode(statement: &Stmt) -> Option<LawClause<'_>> {
    let StmtKind::Directive {
        name, args, body, ..
    } = &statement.kind
    else {
        return None;
    };
    if name != &LAW_DIRECTIVE {
        return None;
    }
    let name = match args.as_slice() {
        [Expr {
            kind: ExprKind::Name(law),
            ..
        }] => Some(law.as_str()),
        _ => None,
    };
    let property = match body.as_deref() {
        Some(
            [Stmt {
                kind: StmtKind::Expr(property),
                ..
            }],
        ) => Some(property),
        _ => None,
    };
    Some(LawClause {
        span: statement.span,
        name,
        property,
    })
}

/// A law lifted out of a trait body and owned by the runtime trait registry.
/// The clause span is not carried: assurance reports laws by `(trait, law,
/// type)` label, and every span-anchored diagnostic about a law is raised by
/// [`validate`] at check time.
#[derive(Debug, Clone)]
pub struct TraitLaw {
    pub name: String,
    pub property: Expr,
}

/// Every well-formed law in a trait body. Malformed clauses are skipped: they
/// are reported as errors by [`validate`], and the runtime never guesses at
/// what a broken law was supposed to say.
pub fn declared(body: &Block) -> Vec<Rc<TraitLaw>> {
    body.iter()
        .filter_map(decode)
        .filter_map(|clause| {
            Some(Rc::new(TraitLaw {
                name: clause.name?.to_string(),
                property: clause.property?.clone(),
            }))
        })
        .collect()
}

/// Static well-formedness of every law in one trait body: a law needs a name
/// and a boolean-valued property.
///
/// `method_return` answers "what does trait method `m` declare as its return
/// type?" across the trait and its supertraits; it lets a law whose entire
/// property is a non-boolean method call be rejected outright. Everything else
/// stays conservative — `check.rs` reports certainties, not suspicions — so a
/// property whose type is not settled here is accepted and left to assurance.
pub(crate) fn validate(
    body: &Block,
    trait_name: &str,
    method_return: &impl Fn(&str) -> Option<String>,
    report: &mut impl FnMut(Span, String),
) {
    for clause in body.iter().filter_map(decode) {
        let Some(name) = clause.name else {
            report(
                clause.span,
                format!(
                    "trait `{trait_name}` has a `law` clause with no name — write `law <name>: <boolean property>`"
                ),
            );
            continue;
        };
        let Some(property) = clause.property else {
            report(
                clause.span,
                format!(
                    "law `{name}` in trait `{trait_name}` has no property — write `law {name}: <boolean expression>`"
                ),
            );
            continue;
        };
        // A whole law that is one identifier is not a property about `Self`,
        // whatever that identifier happens to hold.
        if let ExprKind::Name(bare) = &property.kind {
            report(
                property.span,
                format!(
                    "law `{name}` in trait `{trait_name}` is the bare identifier `{bare}`, not a property — a law must be a boolean expression over the implementing type"
                ),
            );
            continue;
        }
        require_boolean(property, method_return, &mut |span, actual| {
            report(
                span,
                format!(
                    "law `{name}` in trait `{trait_name}` must be a boolean expression, but this is {actual}"
                ),
            );
        });
    }
}

/// Report every position inside a law property that has to hold a boolean and
/// certainly does not: the property itself, both arms of `x if c else y`, and
/// the operands of `not`/`and`/`or`/`implies`/`iff`/`xor`. A position that is
/// itself wrong is reported once and not descended into, so one mistake yields
/// one diagnostic.
fn require_boolean(
    expr: &Expr,
    method_return: &impl Fn(&str) -> Option<String>,
    report: &mut impl FnMut(Span, String),
) {
    if let Some(actual) = certainly_not_boolean(expr, method_return) {
        report(expr.span, actual);
        return;
    }
    match &expr.kind {
        ExprKind::Cond { then, else_, .. } => {
            require_boolean(then, method_return, report);
            require_boolean(else_, method_return, report);
        }
        ExprKind::Unary {
            op: UnaryOp::Not | UnaryOp::TruthNot,
            expr,
        } => require_boolean(expr, method_return, report),
        ExprKind::Binary { op, left, right } if is_logical(*op) => {
            require_boolean(left, method_return, report);
            require_boolean(right, method_return, report);
        }
        _ => {}
    }
}

/// Describe an expression's value *only* when it certainly is not a boolean.
/// `None` means "not certainly wrong", which includes every expression whose
/// type this pass cannot settle.
fn certainly_not_boolean(
    expr: &Expr,
    method_return: &impl Fn(&str) -> Option<String>,
) -> Option<String> {
    match &expr.kind {
        ExprKind::Lit(Lit::Bool(_)) => None,
        ExprKind::Lit(Lit::Int(_) | Lit::BigInt(_)) => Some("an integer literal".into()),
        ExprKind::Lit(Lit::Float(_)) => Some("a float literal".into()),
        ExprKind::Lit(Lit::Str(_)) | ExprKind::FString(_) | ExprKind::SqlString(_) => {
            Some("a string".into())
        }
        ExprKind::Lit(Lit::NoneLit) => Some("`None`".into()),
        ExprKind::List(_) => Some("a list".into()),
        ExprKind::Tuple(_) => Some("a tuple".into()),
        ExprKind::Dict(_) => Some("a dict".into()),
        ExprKind::Set(_) => Some("a set".into()),
        ExprKind::Lambda { .. } => Some("a lambda".into()),
        ExprKind::Unary {
            op: UnaryOp::Neg, ..
        } => Some("a negated number".into()),
        ExprKind::Binary { op, .. } if is_value_producing(*op) => {
            Some(format!("an `{}` expression", operator_source(*op)))
        }
        ExprKind::Call { func, .. } => {
            let ExprKind::Name(callee) = &func.kind else {
                return None;
            };
            let declared = method_return(callee)?;
            (declared != "bool")
                .then(|| format!("a call to `{callee}`, which returns `{declared}`"))
        }
        _ => None,
    }
}

/// Connectives whose operands must themselves be boolean. The semantic gates
/// `~and`/`~or`/`~xor` are excluded: they are LLM-judged over arbitrary values.
fn is_logical(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Or
            | BinOp::And
            | BinOp::TruthOr
            | BinOp::TruthAnd
            | BinOp::TruthXor
            | BinOp::Implies
            | BinOp::Iff
            | BinOp::Xor
    )
}

/// Binary operators that always produce a non-boolean value. Bitwise `& | ^`
/// are deliberately absent: they are legal on booleans, so flagging them would
/// turn a conservative check into a false positive.
fn is_value_producing(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::FloorDiv
            | BinOp::Mod
            | BinOp::Pow
            | BinOp::Shl
            | BinOp::Shr
            | BinOp::SetUnion
            | BinOp::SetIntersection
            | BinOp::SetDifference
            | BinOp::SymmetricDifference
            | BinOp::SemAdd
            | BinOp::SemSub
    )
}

/// Source spelling of the operators [`is_value_producing`] rejects, so the
/// diagnostic quotes what the author actually typed.
fn operator_source(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::FloorDiv => "//",
        BinOp::Mod => "%",
        BinOp::Pow => "**",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::SetUnion => "∪",
        BinOp::SetIntersection => "∩",
        BinOp::SetDifference => "∖",
        BinOp::SymmetricDifference => "△",
        BinOp::SemAdd => "~+",
        BinOp::SemSub => "~-",
        _ => "?",
    }
}

/// How the names of a law property are classified (rules 1–4 of the module doc).
pub(crate) struct FreeNames {
    /// Names to quantify over `Self`, in first-occurrence order.
    pub quantified: Vec<String>,
    /// Trait-method names the property mentions bare, i.e. receiver-first
    /// (`compare(a, b)`). Methods reached as `a.compare(b)` never appear here —
    /// there is no identifier to bind for them.
    pub methods: Vec<String>,
}

/// Classify every identifier in a law property.
///
/// `is_method` recognises rule 1 (trait and supertrait methods) and `resolves`
/// recognises rule 3 (names live in the trait's declaring module). Rule 2 is
/// applied here: a lambda parameter or comprehension binding shadows only the
/// occurrences that fall inside the subexpression it governs, which is decided
/// by span containment rather than by an exhaustive AST match — a new binder
/// form would therefore under-shadow, surfacing as a loud `NameError` instead
/// of a silent wrong answer.
pub(crate) fn free_names(
    property: &Expr,
    is_method: &impl Fn(&str) -> bool,
    resolves: &impl Fn(&str) -> bool,
) -> FreeNames {
    let mut scopes: Vec<(String, Span)> = Vec::new();
    crate::totality::walk_expr(property, &mut |expr| collect_scopes(expr, &mut scopes));

    let mut free = FreeNames {
        quantified: Vec::new(),
        methods: Vec::new(),
    };
    crate::totality::walk_expr(property, &mut |expr| {
        let ExprKind::Name(name) = &expr.kind else {
            return;
        };
        if is_method(name) {
            push_once(&mut free.methods, name);
            return;
        }
        let shadowed = scopes.iter().any(|(bound, span)| {
            bound == name && span.start <= expr.span.start && expr.span.end <= span.end
        });
        if shadowed || resolves(name) {
            return;
        }
        push_once(&mut free.quantified, name);
    });
    free
}

fn push_once(names: &mut Vec<String>, name: &str) {
    if !names.iter().any(|seen| seen == name) {
        names.push(name.to_string());
    }
}

/// Record `(bound name, governed span)` for the binder forms an expression can
/// introduce. A comprehension's `iter` is evaluated outside the binding, so the
/// pattern governs the element/key/value/condition spans only; a lambda's
/// parameter defaults sit before `=>` and thus outside the body span.
fn collect_scopes(expr: &Expr, scopes: &mut Vec<(String, Span)>) {
    match &expr.kind {
        ExprKind::Lambda { params, body } => {
            for param in params {
                scopes.push((param.name.clone(), body.span));
            }
        }
        ExprKind::Comprehension {
            key,
            value,
            pattern,
            cond,
            ..
        } => {
            let mut bound = Vec::new();
            pattern_names(pattern, &mut bound);
            let governed = [
                Some(key.span),
                value.as_ref().map(|v| v.span),
                cond.as_ref().map(|c| c.span),
            ];
            for name in bound {
                for span in governed.iter().flatten() {
                    scopes.push((name.clone(), *span));
                }
            }
        }
        _ => {}
    }
}

fn pattern_names(pattern: &Pattern, out: &mut Vec<String>) {
    match &pattern.kind {
        PatternKind::Bind(name) => out.push(name.clone()),
        PatternKind::Tuple(items) | PatternKind::Or(items) => {
            for item in items {
                pattern_names(item, out);
            }
        }
        PatternKind::Ctor { args, fields, .. } => {
            for item in args.iter().chain(fields.iter().map(|(_, item)| item)) {
                pattern_names(item, out);
            }
        }
        PatternKind::Wildcard | PatternKind::Literal(_) | PatternKind::Regex(_) => {}
    }
}
