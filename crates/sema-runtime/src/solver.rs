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
//! No parser change was needed: `solve:`/`var`/`constraint` parse as statement
//! directives (`var x in D` is `Binary{In, Name, D}`), interpreted here.

use sema_core::ast::*;
use sema_core::span::Span;

use crate::errors::ExecResult;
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
            match name.as_str() {
                "var" => {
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
                "constraint" => {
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
        )?;

        if all {
            ctx.env.set("solutions", Value::list(solutions));
            Ok(())
        } else if let Some(Value::Dict(d)) = solutions.into_iter().next() {
            // Bind each solved variable into the enclosing scope.
            for (k, v) in d
                .borrow()
                .string_entries()
                .expect("solver assignments use string variable names")
            {
                ctx.env.set(k, v.clone());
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
    /// collected. Stops after the first solution unless `all`.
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
    ) -> ExecResult<bool> {
        if i == vars.len() {
            // Complete assignment → record it as a dict.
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
                    if !self.eval(&scope, expr)?.truthy() {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && self.backtrack(ctx, vars, checkpoints, i + 1, assignment, all, solutions)? {
                return Ok(true); // first solution found, unwind
            }
        }
        let _ = name;
        Ok(false)
    }
}
