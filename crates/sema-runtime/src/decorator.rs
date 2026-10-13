//! User-defined decorators (LANGUAGE §5.53). Beyond the built-in aspect
//! decorators (`policy`/`container`), any Sema function can be a decorator: apply
//! it with `@name` (or `@name(args)`) to a `def`, and calling the decorated
//! function dispatches through it. A decorator is an ordinary function
//!
//! ```sema
//! def timed(fn, args) -> any !{clock}:
//!     start = clock.now()
//!     result = call(fn, args)          # proceed to the wrapped function
//!     log.info("timing", ms=clock.now() - start)
//!     return result
//!
//! def retry(fn, args, times: int) -> any !{}:   # a decorator with arguments
//!     mut last = none
//!     for _ in range(0, times):
//!         expect r = call(fn, args):
//!             return r
//!         except Error as e:
//!             last = e
//!     return last
//!
//! @timed
//! @retry(3)
//! def fetch(url: str) -> str !{net.connect}:
//!     ...
//! ```
//!
//! Stacked decorators nest bottom-up (as in Python): `@timed @retry(3) def f`
//! binds `f = timed(retry(f, ., 3))`. Aspect decorators (policy/container) stay on
//! the inner function and still apply.

use std::rc::Rc;

use sema_core::ast::*;

use crate::errors::ExecResult;
use crate::interp::{Ctx, Interp};
use crate::value::{DecoratedVal, Value};

/// Built-in decorators read by their own handlers (`@inject`, `@provides`,
/// `@assure`): their arguments are symbolic (`@assure(gold)`), never evaluated as
/// expressions, so neither the decorator chain nor `sema check` resolves them.
pub(crate) const SYMBOLIC_DECORATORS: [&str; 3] = ["inject", "provides", "assure"];

impl Interp {
    /// Wrap a callable `base` in a decorator chain for every `@name`/`@name(args)`
    /// decorator that resolves (in `ctx`) to a *function*. Native aspects are
    /// left for their own handlers; every other unresolved/wrong-kind decorator
    /// is a loud load error, because silently dropping a guard changes authority.
    /// Decorators nest bottom-up (last-listed is innermost). Shared by top-level,
    /// nested, and method definitions (§5.53).
    pub(crate) fn build_decorated(
        &mut self,
        mut base: Value,
        decorators: &[Decorator],
        ctx: &Ctx,
    ) -> ExecResult<Value> {
        for dec in decorators.iter().rev() {
            let dname = dec.name.last().cloned().unwrap_or_default();
            if dec.name.len() == 1 && SYMBOLIC_DECORATORS.contains(&dname.as_str()) {
                continue;
            }
            let Some(mut decorator) = dec.name.first().and_then(|name| ctx.env.get(name)) else {
                return self.err_at(
                    ctx,
                    dec.span,
                    "DecoratorError",
                    &format!("unknown decorator '@{}'", dec.name.join(".")),
                );
            };
            for attr in dec.name.iter().skip(1) {
                decorator = self.eval_attr(ctx, &decorator, attr, dec.span)?;
            }
            match &decorator {
                Value::Policy(_) => {
                    if dec.args.is_some() {
                        return self.err_at(
                            ctx,
                            dec.span,
                            "DecoratorError",
                            &format!(
                                "policy decorator '@{}' takes no arguments",
                                dec.name.join(".")
                            ),
                        );
                    }
                    continue;
                }
                Value::Suite(suite) if suite.kw == SuiteKind::Container => {
                    if dec.args.is_some() {
                        return self.err_at(
                            ctx,
                            dec.span,
                            "DecoratorError",
                            &format!(
                                "container decorator '@{}' takes no arguments",
                                dec.name.join(".")
                            ),
                        );
                    }
                    continue;
                }
                Value::Fn(_) | Value::Decorated(_) => {}
                _ => {
                    return self.err_at(
                        ctx,
                        dec.span,
                        "DecoratorError",
                        &format!(
                            "'@{}' resolves to {}, not a function, policy, or container",
                            dec.name.join("."),
                            decorator.type_name()
                        ),
                    )
                }
            }
            // Evaluate the decorator's own arguments (`@retry(3)`), if any.
            let dec_args = match &dec.args {
                Some(args) => {
                    if !args.kwargs.is_empty() {
                        return self.err_at(
                            ctx,
                            dec.span,
                            "DecoratorError",
                            &format!(
                                "decorator '@{}' does not support keyword arguments",
                                dec.name.join(".")
                            ),
                        );
                    }
                    args.args
                        .iter()
                        .map(|expr| self.eval(ctx, expr))
                        .collect::<ExecResult<Vec<_>>>()?
                }
                None => Vec::new(),
            };
            base = Value::Decorated(Rc::new(DecoratedVal {
                inner: base,
                decorator,
                dec_args,
            }));
        }
        Ok(base)
    }

    /// Rewrite each top-level function that carries user-defined decorators into a
    /// decorator chain, rebinding the name in the module env (§5.53).
    pub(crate) fn apply_decorators(
        &mut self,
        module_name: &str,
        module: &Module,
    ) -> ExecResult<()> {
        let env = self.menv(module_name);
        let ctx = self.ctx(module_name);
        for decl in &module.decls {
            let DeclKind::Def(def) = &decl.kind else {
                continue;
            };
            if def.decorators.is_empty() {
                continue;
            }
            let Some(value) = env.get(&def.name) else {
                continue;
            };
            let wrapped = self.build_decorated(value, &def.decorators, &ctx)?;
            // Only rebind when a wrapping decorator actually applied.
            if matches!(wrapped, Value::Decorated(_)) {
                env.set(&def.name, wrapped);
            }
        }
        Ok(())
    }
}

/// Resolve a `@inject(...)` decorator on `def` to `(param_index, type_name)`
/// pairs (managed singletons to fill). `name: Type` binds by parameter name; a
/// bare `Type` binds a trailing parameter positionally. Injected parameters MUST
/// be the trailing parameters of the signature (callers omit exactly them) —
/// anything else is a loud error. Returns an empty vec when `def` has no
/// `@inject`. (§5.53)
pub(crate) fn inject_targets(def: &FnDef) -> Result<Vec<(usize, String)>, String> {
    let decorators: Vec<_> = def
        .decorators
        .iter()
        .filter(|decorator| decorator.name.as_slice() == ["inject"])
        .collect();
    if decorators.is_empty() {
        return Ok(Vec::new());
    }
    if decorators.len() > 1 {
        return Err(format!("duplicate @inject on '{}'", def.name));
    }
    let dec = decorators[0];
    let Some(spec) = &dec.args else {
        return Err(format!(
            "@inject on '{}' needs at least one parameter or type",
            def.name
        ));
    };
    if spec.args.is_empty() && spec.kwargs.is_empty() {
        return Err(format!(
            "@inject on '{}' needs at least one parameter or type",
            def.name
        ));
    }
    let mut out: Vec<(usize, String)> = Vec::new();
    for (pname, tyexpr) in &spec.kwargs {
        let idx = def
            .params
            .iter()
            .position(|p| &p.name == pname)
            .ok_or_else(|| {
                format!(
                    "@inject names unknown parameter '{pname}' of '{}'",
                    def.name
                )
            })?;
        let ty = inject_type_name(tyexpr).ok_or_else(|| {
            format!(
                "@inject('{pname}: ...') on '{}' needs a type name",
                def.name
            )
        })?;
        out.push((idx, ty));
    }
    let pos = spec
        .args
        .iter()
        .map(|expr| {
            inject_type_name(expr)
                .ok_or_else(|| format!("@inject on '{}' needs type names", def.name))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !pos.is_empty() {
        let named: std::collections::BTreeSet<usize> = out.iter().map(|(i, _)| *i).collect();
        let free: Vec<usize> = (0..def.params.len())
            .filter(|i| !named.contains(i))
            .collect();
        if pos.len() > free.len() {
            return Err(format!(
                "@inject on '{}' names more targets than the function has parameters",
                def.name
            ));
        }
        let start = free.len().saturating_sub(pos.len());
        for (slot, ty) in free[start..].iter().zip(pos) {
            out.push((*slot, ty));
        }
    }
    out.sort_by_key(|(i, _)| *i);
    if !out.is_empty() {
        let expected = def.params.len() - out.len();
        if out.iter().enumerate().any(|(k, (i, _))| *i != expected + k) {
            return Err(format!(
                "@inject parameters of '{}' must be the trailing parameters of the signature",
                def.name
            ));
        }
    }
    Ok(out)
}

fn inject_type_name(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.clone()),
        _ => None,
    }
}
