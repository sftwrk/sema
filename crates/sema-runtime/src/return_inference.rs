//! Which `def`s may omit `-> T`, and why the rest may not (LANGUAGE §3.1).
//!
//! `-> T` is a real API contract on an exported symbol and a restatement of the
//! body on a module-private helper, so the two are separated: an exported `def`
//! must state its return type, a private one may leave it to the checker.
//! `FnDef.ret` has always been `Option<Type>`, so this is a checker rule and
//! not a grammar change.
//!
//! The inference engine itself lives in [`crate::typecheck`] — it needs the
//! whole-project registry and `infer_expr`, and the point of the exercise is to
//! reuse that lattice rather than grow a second one. This module owns the
//! *rules*: which defs are inferable, and how each refusal is worded. Keeping
//! both on one side of the wall is what stops the pass and its diagnostics from
//! drifting apart.
//!
//! # What is inferred
//!
//! The return type is the join of every point control leaves the body: each
//! `return <expr>`, each bare `return` (which yields `None`), and — when the
//! body can reach its own end — the implicit fall-off, which also yields
//! `None`. Two exits whose types are *certainly* incompatible are an error at
//! the later one, never a silent widening: an inferred type no caller can use
//! would make the feature actively harmful.
//!
//! # Decided edge cases
//!
//! * **No `return` at all** — the only exit is the fall-off, so the type is
//!   `None`. This is the 50 `-> None` procedures in the corpus.
//! * **Bare `return` mixed with `return <expr>`** — an error; so is a valued
//!   `return` in a body that can also fall off its end. Both spell the same
//!   fact: the function yields a value on one path and nothing on another.
//!   `Option[T]` and `T | None` are *distinct* types in this lattice (see
//!   `StaticType::conflicts_with`), so guessing which the author meant would be
//!   wrong half the time. They write it down.
//! * **Recursion** — a def in a cycle of un-annotated defs must declare its
//!   return type. Inferring it needs a fixed point over the type lattice, and
//!   the lattice has neither a bottom element nor a widening operator to reach
//!   one with; seeding the cycle with `any` instead would publish `any` for
//!   every member, which is the unusable answer inference exists to avoid.
//!   An annotation on any one member breaks the cycle, because a def that
//!   declares its type is not a candidate and therefore not an edge.
//! * **Generators** — `stream def`, or any body containing `yield`. A
//!   generator returns the `Stream[U]` it produces (§5.6), which is not what
//!   its `return`s or `yield`s evaluate to, so there is nothing here to unify.
//!   Required, not guessed.
//! * **Decorated defs** — a decorator *replaces* the call's result
//!   (`@timed @retry(3) def f` binds `f = timed(retry(f, ., 3))`, §5.53), so
//!   the body's type is not the caller's type. The signature keeps `any`,
//!   exactly as before: nothing new is claimed and nothing new is rejected.
//! * **No Sema body** — `sig_only`, `simulate`, `by <model>` and
//!   `ported ... from "..."` have no statements to read. Same treatment as a
//!   decorated def: `any`, silently, as before.
//!
//! Operators are outside all of this. They bind no importable name, so they are
//! never on a public surface and never *required* to annotate — which is
//! already true today — and their result flows through `operator_match`, not
//! through the function registry.

use std::collections::BTreeSet;

use sema_core::ast::{ExprKind, FnDef, MatchArm, PatternKind, Stmt, StmtKind};

/// What the checker may do with a `def` that omits `-> T`.
pub(crate) enum Inferability {
    /// Unify the body's exits into a return type.
    Infer,
    /// Nothing to read, or nothing the body's type would say about the call.
    /// The signature keeps `any`, as it did before inference existed.
    Opaque,
    /// The annotation is mandatory here.
    Required(Required),
}

/// Why an omitted `-> T` is an error rather than an inference request.
#[derive(Clone, Copy)]
pub(crate) enum Required {
    Public,
    Generator,
    Recursive,
}

/// Classify a top-level `def` that omits `-> T`. Recursion is decided by the
/// caller, which is the only side holding the module's call graph.
pub(crate) fn classify(def: &FnDef, public: bool) -> Inferability {
    if public {
        return Inferability::Required(Required::Public);
    }
    if def.sig_only
        || def.simulate
        || def.by.is_some()
        || def.from.is_some()
        || !def.decorators.is_empty()
    {
        return Inferability::Opaque;
    }
    match def.stream || yields(&def.body) {
        true => Inferability::Required(Required::Generator),
        false => Inferability::Infer,
    }
}

pub(crate) fn required_message(name: &str, reason: Required) -> String {
    match reason {
        Required::Public => format!(
            "`{name}` is part of this module's public surface; an exported function must state its return type (`-> T`). Only module-private defs infer it from the body"
        ),
        Required::Generator => format!(
            "`{name}` is a generator (`stream def`/`yield`); it returns the stream it produces, not what its body yields — state the return type (`-> Stream[T]`)"
        ),
        Required::Recursive => format!(
            "`{name}` is part of a recursive cycle; inferring its return type needs a fixed point the checker does not compute — state the return type (`-> T`). Annotating any one def in the cycle is enough"
        ),
    }
}

/// Two `return`s that cannot both inhabit one type, reported at the later one.
pub(crate) fn conflict_message(name: &str, earlier: &str, later: &str) -> String {
    format!(
        "cannot infer the return type of `{name}`: this returns `{later}` but an earlier return yields `{earlier}` — state the return type (`-> T`)"
    )
}

/// A bare `return` in a body that also returns a value. Reported at whichever
/// of the two comes second, which is where the disagreement becomes visible.
/// The comparison is syntactic on purpose: "returns nothing here" is a fact
/// about the code, not about how well the checker could type the other path.
pub(crate) fn mixed_return_message(name: &str, returned: &str) -> String {
    format!(
        "cannot infer the return type of `{name}`: it returns `{returned}` on one path and bare `return` (`None`) on another — state the return type (`-> Option[...]` or `-> {returned} | None`)"
    )
}

/// A valued `return` in a body that can also reach its own end. The implicit
/// exit has no span of its own, so this lands on the signature.
pub(crate) fn fall_off_message(name: &str, returned: &str) -> String {
    format!(
        "cannot infer the return type of `{name}`: it returns `{returned}` on one path and falls off its end (`None`) on another — state the return type (`-> {returned} | None`, `-> Option[...]`, or return on every path)"
    )
}

/// The top-level names this body calls, minus the ones its own parameters bind
/// (a parameter shadows the module binding, so `f` there is not this module's
/// `f`). Used to find recursive cycles, so over-collecting is the safe
/// direction: a call through a local that happens to share a def's name costs
/// an annotation, never a wrong inferred type.
pub(crate) fn callees(def: &FnDef) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    crate::totality::walk_stmts(&def.body, &mut |stmt| {
        crate::totality::walk_stmt_exprs(stmt, &mut |expr| {
            if let ExprKind::Call { func, .. } = &expr.kind {
                if let ExprKind::Name(name) = &func.kind {
                    out.insert(name.clone());
                }
            }
        });
    });
    for parameter in &def.params {
        out.remove(&parameter.name);
    }
    out
}

/// Whether control can reach the end of `block` and fall off it.
///
/// Accuracy matters in both directions here, unlike most conservative checks:
/// claiming a body always returns when it can fall through would drop the
/// implicit `None` from the join, and claiming the reverse would add a `None`
/// the function never produces. Constructs this cannot decide (loops, which may
/// run zero times) therefore report "falls through", which turns a valued
/// `return` into a demand for an annotation rather than a wrong type.
pub(crate) fn falls_through(block: &[Stmt]) -> bool {
    !block.iter().any(diverges)
}

/// Whether `stmt` guarantees control never reaches the statement after it.
fn diverges(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Return(_) => true,
        // `break`/`continue` leave the enclosing block but not the function;
        // the loop that catches them always reports "falls through", so this
        // stays a statement about *this* block, which is what callers ask.
        StmtKind::Break | StmtKind::Continue => true,
        StmtKind::If { arms, else_ } => match else_ {
            // Without an `else` the fall-through path is the missing branch.
            None => false,
            Some(fallback) => {
                !falls_through(fallback) && arms.iter().all(|(_, body)| !falls_through(body))
            }
        },
        // A `match` escapes only if it cannot fall off the side: some arm must
        // match every value, and every arm must itself diverge. Exhaustiveness
        // over a finite type is proved elsewhere and not reused, because it is
        // reported as a finding rather than answered as a predicate.
        StmtKind::Match { arms, .. } => {
            arms.iter().any(catch_all) && arms.iter().all(|arm| !falls_through(&arm.body))
        }
        // `with` runs its body exactly once.
        StmtKind::With { body, .. } => !falls_through(body),
        // `expect` runs the body; a raised error lands in one of the arms.
        StmtKind::Expect { body, excepts, .. } => {
            !falls_through(body) && excepts.iter().all(|arm| !falls_through(&arm.body))
        }
        _ => false,
    }
}

/// An unguarded arm that matches every value.
fn catch_all(arm: &MatchArm) -> bool {
    arm.guard.is_none()
        && matches!(
            arm.pattern.kind,
            PatternKind::Wildcard | PatternKind::Bind(_)
        )
}

/// Whether this body is a generator. Nested `def`s are separate functions, so
/// their `yield`s belong to them.
fn yields(block: &[Stmt]) -> bool {
    block.iter().any(|stmt| match &stmt.kind {
        StmtKind::Yield(_) => true,
        StmtKind::Def(_) => false,
        StmtKind::If { arms, else_ } => {
            arms.iter().any(|(_, body)| yields(body)) || else_.as_deref().is_some_and(yields)
        }
        StmtKind::While { body, .. }
        | StmtKind::LoopUntil { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::With { body, .. } => yields(body),
        StmtKind::Match { arms, .. } => arms.iter().any(|arm| yields(&arm.body)),
        StmtKind::Expect { body, excepts, .. } => {
            yields(body) || excepts.iter().any(|arm| yields(&arm.body))
        }
        StmtKind::Directive {
            body: Some(body), ..
        } => yields(body),
        _ => false,
    })
}
