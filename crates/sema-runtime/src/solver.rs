//! Neurosymbolic constraint solving (LANGUAGE §5.51) — a native `solve:` block
//! backed by a real finite-domain solver (backtracking search with forward
//! constraint checking). This is the concrete symbolic half of "neurosymbolic":
//! alongside `~=`/`semantics()` (neural) and the CAS (`equation`), a program can
//! *declare* variables over finite domains and constraints, and the runtime
//! searches for satisfying assignments.
//!
//! ```sema
//! solve:
//!     var x in range(1, 10)
//!     var y in range(1, 10)
//!     constraint x + y == 10
//!     constraint x < y
//! # binds x = 1, y = 9 into the enclosing scope (first solution)
//!
//! solve all:                     # binds `solutions` = list[dict] instead
//!     var q in range(0, 8)
//!     constraint q != 3
//! ```
//!
//! Every ACCEPTED solution emits a replayable certificate (per-variable domain
//! bounds + the full assignment) that is verified before the solution is bound
//! or collected: all constraints are re-evaluated in one fresh scope with the
//! complete assignment overlaid on the enclosing environment — an independent
//! full pass, distinct from the incremental forward checks of the search. A
//! replay failure raises a typed `SolveError` (fail closed). The verified
//! certificate is journaled as a `solve.certificate` record. Constraints are
//! therefore evaluated a search-dependent number of times plus exactly once
//! more per accepted solution: they must be deterministic in the bound
//! variables (this was already required for backtracking correctness).
//!
//! ORDER KEY (documented contract): `solve all` enumerates depth-first with
//! variables in DECLARATION order and each evaluated domain in its iteration
//! order, so `solutions` is sorted lexicographically by the tuple of domain
//! indices per variable, ascending; plain `solve` binds the first solution
//! under that same key.
//!
//! No parser change was needed: `solve:`/`var`/`constraint` parse as statement
//! directives (`var x in D` is `Binary{In, Name, D}`), interpreted here.

use sema_core::ast::*;
use sema_core::span::Span;

use crate::env::BindError;
use crate::errors::{ExecResult, Flow, RtError};
use crate::interp::{mentions_name, Ctx, Interp};
use crate::value::Value;

impl Interp {
    /// Execute a `solve` block: gather `var`/`constraint` directives, search, and
    /// bind the result into `ctx` — the first solution's variables, or (with
    /// `all`) a `solutions` list of dicts. Raises `Unsatisfiable` if none.
    pub(crate) fn exec_solve(
        &mut self,
        ctx: &Ctx,
        body: &Block,
        all: bool,
        span: Span,
    ) -> ExecResult<()> {
        // Collect variable domains and constraint expressions.
        let mut vars: Vec<(String, Vec<Value>)> = Vec::new();
        let mut constraints: Vec<Expr> = Vec::new();
        for stmt in body {
            let StmtKind::Directive { name, args, .. } = &stmt.kind else {
                continue;
            };
            match name {
                Directive::Var => {
                    // `var x in <domain>` parses as `Binary{In, Name(x), domain}`.
                    let Some(arg) = args.first() else { continue };
                    let ExprKind::Binary {
                        op: BinOp::In,
                        left,
                        right,
                    } = &arg.kind
                    else {
                        return self.err_at(
                            ctx,
                            arg.span,
                            "SolveError",
                            "expected `var <name> in <domain>`",
                        );
                    };
                    let ExprKind::Name(vname) = &left.kind else {
                        return self.err_at(
                            ctx,
                            left.span,
                            "SolveError",
                            "solve variable must be a name",
                        );
                    };
                    // `iter_values` evaluates the domain expr (list / range / tuple)
                    // into a Vec of candidate values.
                    let domain = self.iter_values(ctx, right, right.span)?;
                    vars.push((vname.clone(), domain));
                }
                Directive::Constraint => {
                    if let Some(e) = args.first() {
                        constraints.push(e.clone());
                    }
                }
                _ => {}
            }
        }
        if vars.is_empty() {
            return self.err_at(ctx, span, "SolveError", "`solve` needs at least one `var`");
        }

        // Precompute, per constraint, the index of the last variable it mentions,
        // so a constraint is checked as soon as all its variables are bound
        // (forward checking — prunes the search early).
        let names: Vec<String> = vars.iter().map(|(n, _)| n.clone()).collect();
        let checkpoints: Vec<(usize, Expr)> = constraints
            .iter()
            .map(|c| {
                let last = names
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| mentions_name(c, n))
                    .map(|(i, _)| i)
                    .max()
                    .unwrap_or(0);
                (last, c.clone())
            })
            .collect();

        let mut assignment: Vec<Value> = vec![Value::None; vars.len()];
        let mut solutions: Vec<Value> = Vec::new();
        self.backtrack(
            ctx,
            &vars,
            &checkpoints,
            0,
            &mut assignment,
            all,
            &mut solutions,
            span,
        )?;

        if all {
            bind_solved(ctx, "solutions", Value::list(solutions), span)?;
            Ok(())
        } else if let Some(Value::Dict(d)) = solutions.into_iter().next() {
            // Bind each solved variable into the enclosing scope.
            for (k, v) in d
                .borrow()
                .string_entries()
                .expect("solver assignments use string variable names")
            {
                bind_solved(ctx, k, v.clone(), span)?;
            }
            Ok(())
        } else {
            self.err_at(
                ctx,
                span,
                "Unsatisfiable",
                "no assignment satisfies the constraints",
            )
        }
    }

    /// Depth-first assignment with forward checking. Returns Ok; solutions are
    /// collected. Stops after the first solution unless `all`. Every accepted
    /// solution passes [`Interp::certify_solution`] before it is collected.
    #[allow(clippy::too_many_arguments)]
    fn backtrack(
        &mut self,
        ctx: &Ctx,
        vars: &[(String, Vec<Value>)],
        checkpoints: &[(usize, Expr)],
        i: usize,
        assignment: &mut [Value],
        all: bool,
        solutions: &mut Vec<Value>,
        span: Span,
    ) -> ExecResult<bool> {
        if i == vars.len() {
            // Complete assignment → certify by replay, then record as a dict.
            self.certify_solution(ctx, vars, checkpoints, assignment, span)?;
            let mut map = std::collections::BTreeMap::new();
            for (j, (name, _)) in vars.iter().enumerate() {
                map.insert(name.clone(), assignment[j].clone());
            }
            solutions.push(Value::dict(map));
            return Ok(!all); // stop if we only want the first
        }
        let (name, domain) = &vars[i];
        for val in domain {
            assignment[i] = val.clone();
            // Check every constraint whose last variable is exactly `i`.
            let mut ok = true;
            for (last, expr) in checkpoints {
                if *last == i {
                    // Evaluate the constraint in a scope with the bound vars.
                    let scope = Ctx {
                        module: ctx.module.clone(),
                        env: ctx.env.child(),
                    };
                    for (j, (vn, _)) in vars.iter().enumerate().take(i + 1) {
                        scope.env.declare(vn, assignment[j].clone());
                    }
                    if !self.eval_truth(&scope, expr)? {
                        ok = false;
                        break;
                    }
                }
            }
            if ok
                && self.backtrack(
                    ctx,
                    vars,
                    checkpoints,
                    i + 1,
                    assignment,
                    all,
                    solutions,
                    span,
                )?
            {
                return Ok(true); // first solution found, unwind
            }
        }
        let _ = name;
        Ok(false)
    }
    /// Replay one accepted solution as a certificate check: re-evaluate EVERY
    /// constraint in a single fresh scope with the complete assignment
    /// overlaid on the enclosing environment (the same scoping the search
    /// uses, so constraints may still reference outer names). This is an
    /// independent full pass — the search only checked each constraint at its
    /// forward-checking checkpoint. On success the certificate (domain bounds
    /// + assignment) is journaled; on failure the solve fails closed.
    fn certify_solution(
        &mut self,
        ctx: &Ctx,
        vars: &[(String, Vec<Value>)],
        checkpoints: &[(usize, Expr)],
        assignment: &[Value],
        span: Span,
    ) -> ExecResult<()> {
        let scope = Ctx {
            module: ctx.module.clone(),
            env: ctx.env.child(),
        };
        for (j, (name, _)) in vars.iter().enumerate() {
            scope.env.declare(name, assignment[j].clone());
        }
        for (_, expr) in checkpoints {
            if !self.eval_truth(&scope, expr)? {
                return self.err_at(
                    ctx,
                    span,
                    "SolveError",
                    "accepted solution failed certificate replay: a constraint did not hold \
                     under re-evaluation (solve constraints must be deterministic in the bound \
                     variables)",
                );
            }
        }
        // The record carries the FULL evaluated domain list while it fits the
        // per-variable bound, making the certificate replayable by
        // substitution; oversized domains are explicitly marked
        // `replayable=false` rather than silently elided.
        const MAX_JOURNALED_DOMAIN_VALUES: usize = 64;
        let mut replayable = true;
        let domains = vars
            .iter()
            .map(|(name, domain)| {
                let mut rendered: Vec<String> = domain
                    .iter()
                    .take(MAX_JOURNALED_DOMAIN_VALUES)
                    .map(clamp_display)
                    .collect();
                if domain.len() > MAX_JOURNALED_DOMAIN_VALUES {
                    replayable = false;
                    rendered.push(format!("…+{}", domain.len() - MAX_JOURNALED_DOMAIN_VALUES));
                }
                format!("{name}∈[{}]({})", rendered.join(" "), domain.len())
            })
            .collect::<Vec<_>>()
            .join(";");
        let bound = vars
            .iter()
            .zip(assignment.iter())
            .map(|((name, _), value)| format!("{name}={}", clamp_display(value)))
            .collect::<Vec<_>>()
            .join(",");
        self.journal.record(
            "solve.certificate",
            &[
                ("domains", domains),
                ("assignment", bound),
                ("verified", "true".into()),
                ("replayable", replayable.to_string()),
            ],
        );
        Ok(())
    }
}

/// Bounded single-value rendering for certificate journal fields.
fn clamp_display(value: &Value) -> String {
    value.display().chars().take(48).collect()
}

/// Bind a solver result into the enclosing scope under the same immutability
/// rule as an ordinary assignment (§3.8 D28). `solve:` writes into the caller's
/// scope, so without this it could overwrite a binding the user never declared
/// `mut` — a hole in the rule rather than an exemption from it. Re-running the
/// same `solve:` rebinds its own names, because the site span is unchanged.
fn bind_solved(ctx: &Ctx, name: &str, value: Value, span: Span) -> ExecResult<()> {
    match ctx.env.bind(name, value, false, span) {
        Ok(()) => Ok(()),
        Err(BindError::Immutable) => Err(Flow::Error(RtError::new(
            "ImmutableBindingError",
            format!(
                "`solve:` cannot rebind `{name}`: bindings are immutable by default — declare it as `mut {name} = ...`"
            ),
        ))),
    }
}
