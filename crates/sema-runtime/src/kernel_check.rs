//! Static kernel checks for `sema check` (LANGUAGE §5.28 "Native kernels").
//!
//! An API that requires a native kernel — `math.kernel(eq)` today, the
//! `physics` engines' energy/rate/right-hand-side arguments next — declares
//! which argument positions/keywords take an equation. When such an argument
//! is a bare name of an equation in view, the checker lowers that equation
//! with the kernel fragment checker and reports a `KernelError` at the call,
//! pointing at the offending construct, before anything runs.
//!
//! Native modules register their consumers with [`register_kernel_consumer`]
//! (or by appending to [`KERNEL_CONSUMERS`] when they live in this crate).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{LazyLock, Mutex};

use sema_core::ast::*;
use sema_core::math_ast::EquationDef;
use sema_core::span::SourceMap;

use crate::check::Diagnostic;

/// One kernel-requiring API: its dotted callee (`"math.kernel"`,
/// `"physics.network"`; `".pair"` = the `pair` method on any non-module
/// receiver) and which arguments must be kernel-able equations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelConsumer {
    pub callee: &'static str,
    pub positional: &'static [usize],
    pub keywords: &'static [&'static str],
}

/// Built-in kernel-requiring APIs.
pub const KERNEL_CONSUMERS: &[KernelConsumer] = &[
    KernelConsumer {
        callee: "math.kernel",
        positional: &[0],
        keywords: &[],
    },
    KernelConsumer {
        callee: "math.kernel_batch_f32",
        positional: &[0],
        keywords: &[],
    },
    // `import physics` (docs/PHYSICS.md): the network right-hand side and its
    // optional derived-output kernel compile through sema-kernel.
    KernelConsumer {
        callee: "physics.network",
        positional: &[],
        keywords: &["rhs", "outputs"],
    },
    // Particle boxes with an energy wall `U(h, ...)`.
    KernelConsumer {
        callee: "physics.sphere",
        positional: &[],
        keywords: &["wall"],
    },
    KernelConsumer {
        callee: "physics.slab",
        positional: &[],
        keywords: &["wall"],
    },
    // Particle handle methods (a callee starting with `.` matches that method
    // on any receiver that is not an imported module, e.g. `sim.pair(...,
    // energy=lj)`): pair and external energies (differentiated symbolically)
    // and drift velocities.
    KernelConsumer {
        callee: ".pair",
        positional: &[],
        keywords: &["energy"],
    },
    KernelConsumer {
        callee: ".external",
        positional: &[],
        keywords: &["energy"],
    },
    KernelConsumer {
        callee: ".drift",
        positional: &[],
        keywords: &["velocity"],
    },
];

static REGISTERED: LazyLock<Mutex<Vec<KernelConsumer>>> = LazyLock::new(|| Mutex::new(Vec::new()));

/// Register a kernel-requiring API (idempotent). Native modules call this once
/// at startup so `sema check` validates the equations passed to them.
pub fn register_kernel_consumer(consumer: KernelConsumer) {
    let mut registered = REGISTERED.lock().unwrap_or_else(|p| p.into_inner());
    if !registered.contains(&consumer) {
        registered.push(consumer);
    }
}

fn consumers() -> Vec<KernelConsumer> {
    let mut all = KERNEL_CONSUMERS.to_vec();
    all.extend(
        REGISTERED
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .copied(),
    );
    all
}

/// Dotted callee of a call expression after resolving import aliases:
/// `m.kernel` with `import math as m` → `math.kernel`; `kernel` with `from
/// math import kernel` → `math.kernel`.
fn callee_path(func: &Expr, aliases: &BTreeMap<String, String>) -> Option<String> {
    match &func.kind {
        ExprKind::Attr { obj, name } => match &obj.kind {
            ExprKind::Name(ns) => Some(format!(
                "{}.{name}",
                aliases.get(ns).map_or(ns.as_str(), String::as_str)
            )),
            _ => None,
        },
        ExprKind::Name(name) => aliases.get(name).cloned(),
        _ => None,
    }
}

fn import_aliases(module: &Module) -> BTreeMap<String, String> {
    let mut aliases = BTreeMap::new();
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
        let joined = path.join(".");
        match names {
            None => {
                if let Some(alias) = alias {
                    aliases.insert(alias.clone(), joined.clone());
                }
            }
            Some(names) => {
                for (name, rename) in names {
                    aliases.insert(
                        rename.clone().unwrap_or_else(|| name.clone()),
                        format!("{joined}.{name}"),
                    );
                }
            }
        }
    }
    aliases
}

/// Every executable body of a module (functions, circuits, impl items, tests).
fn bodies(module: &Module) -> Vec<&[Stmt]> {
    let mut out: Vec<&[Stmt]> = Vec::new();
    for decl in &module.decls {
        match &decl.kind {
            DeclKind::Def(def) => out.push(&def.body),
            DeclKind::Circuit(circuit) => out.push(&circuit.callable.body),
            DeclKind::Impl(imp) => out.push(&imp.items),
            DeclKind::Test { body, .. } => out.push(body),
            _ => {}
        }
    }
    out
}

/// Index of the project module an import path names: the module name
/// itself, or the name under a package prefix (`app.helper` → `helper`).
fn module_named(modules: &[(String, String, String, Module)], path: &str) -> Option<usize> {
    modules
        .iter()
        .position(|(name, ..)| name == path)
        .or_else(|| {
            modules
                .iter()
                .position(|(name, ..)| path.ends_with(&format!(".{name}")))
        })
}

/// Equations a module sees by bare name: its own declarations, then names
/// brought in by `from <module> import name [as alias]` — each mapped to the
/// declaring module. Mirrors how the runtime resolves a bare equation name.
type View = BTreeMap<String, (Rc<EquationDef>, usize)>;

fn module_view(
    modules: &[(String, String, String, Module)],
    own: &[BTreeMap<String, Rc<EquationDef>>],
    index: usize,
) -> View {
    let mut view = View::new();
    for decl in &modules[index].3.decls {
        let DeclKind::Import {
            module: path,
            names: Some(names),
            ..
        } = &decl.kind
        else {
            continue;
        };
        let Some(home) = module_named(modules, &path.join(".")) else {
            continue;
        };
        for (name, rename) in names {
            if let Some(def) = own[home].get(name) {
                view.insert(
                    rename.clone().unwrap_or_else(|| name.clone()),
                    (Rc::clone(def), home),
                );
            }
        }
    }
    for (name, def) in &own[index] {
        view.insert(name.clone(), (Rc::clone(def), index));
    }
    view
}

/// Names bound to modules by imports (`import helper`, `import a.b as c`,
/// `from pkg import helper` when `pkg.helper` is a project module): a call
/// `helper.pair(...)` is a module function, never a particle-handle method.
fn module_receivers(modules: &[(String, String, String, Module)], module: &Module) -> Vec<String> {
    let mut out = Vec::new();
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
        match names {
            None => {
                out.extend(alias.iter().cloned());
                out.extend(path.first().cloned());
                out.extend(path.last().cloned());
            }
            Some(names) => {
                let joined = path.join(".");
                for (name, rename) in names {
                    if module_named(modules, &format!("{joined}.{name}")).is_some() {
                        out.push(rename.clone().unwrap_or_else(|| name.clone()));
                    }
                }
            }
        }
    }
    out
}

/// `sema check` pass: kernel-requiring calls receive kernel-able equations.
///
/// Equation names resolve per module (own declarations first, then explicit
/// `from … import` names), both for the argument and for inlining, so a
/// same-named equation elsewhere in the project never stands in. A method
/// consumer (`.pair`, …) matches only a call on a non-module receiver.
pub(crate) fn check_modules(
    modules: &[(String, String, String, Module)],
    diags: &mut Vec<Diagnostic>,
) {
    let own: Vec<BTreeMap<String, Rc<EquationDef>>> = modules
        .iter()
        .map(|(_, _, _, module)| {
            module
                .decls
                .iter()
                .filter_map(|decl| match &decl.kind {
                    DeclKind::Equation(eq) => Some((eq.name.clone(), Rc::new((**eq).clone()))),
                    _ => None,
                })
                .collect()
        })
        .collect();
    if own.iter().all(BTreeMap::is_empty) {
        return;
    }
    let consumers = consumers();
    let views: Vec<View> = (0..modules.len())
        .map(|i| module_view(modules, &own, i))
        .collect();
    let tables: Vec<BTreeMap<String, Rc<sema_math::FuncVal>>> = views
        .iter()
        .map(|view| {
            view.iter()
                .map(|(name, (def, _))| (name.clone(), sema_math::func_val(def)))
                .collect()
        })
        .collect();
    for (index, (_, file, src, module)) in modules.iter().enumerate() {
        let aliases = import_aliases(module);
        let receivers = module_receivers(modules, module);
        for body in bodies(module) {
            crate::totality::walk_stmts(body, &mut |stmt| {
                crate::totality::walk_stmt_exprs(stmt, &mut |expr| {
                    let ExprKind::Call { func, args } = &expr.kind else {
                        return;
                    };
                    let Some(path) = callee_path(func, &aliases) else {
                        return;
                    };
                    let on_module = match &func.kind {
                        ExprKind::Attr { obj, .. } => {
                            matches!(&obj.kind, ExprKind::Name(ns) if receivers.contains(ns) || aliases.contains_key(ns))
                        }
                        _ => true,
                    };
                    let Some(consumer) = consumers.iter().find(|c| {
                        c.callee == path
                            || (c.callee.starts_with('.') && !on_module && path.ends_with(c.callee))
                    }) else {
                        return;
                    };
                    let positional = consumer.positional.iter().filter_map(|i| args.args.get(*i));
                    let keywords = args
                        .kwargs
                        .iter()
                        .filter(|(k, _)| consumer.keywords.contains(&k.as_str()))
                        .map(|(_, e)| e);
                    for arg in positional.chain(keywords) {
                        let ExprKind::Name(name) = &arg.kind else {
                            continue;
                        };
                        let Some((def, home)) = views[index].get(name) else {
                            continue;
                        };
                        // Inline nested equation calls in the declaring module's scope.
                        let table = &tables[*home];
                        let resolve = |n: &str| table.get(n).cloned();
                        let checked = if path == "math.kernel_batch_f32" {
                            sema_kernel::metal_f32::lower(def, &resolve).and_then(|program| {
                                sema_kernel::metal_f32::source(&program).map(|_| ())
                            })
                        } else {
                            sema_kernel::check(def, &resolve)
                        };
                        let Err(error) = checked else {
                            continue;
                        };
                        let mut message = format!(
                            "KernelError: `{path}` requires a kernel-able equation; {error}"
                        );
                        if let (Some(span), Some(owner)) = (error.span(), error.equation()) {
                            let owner_home = views[*home].get(owner).map_or(*home, |(_, i)| *i);
                            let (_, owner_file, owner_src, _) = &modules[owner_home];
                            let (line, col) = SourceMap::new(owner_src).locate(span.start);
                            message.push_str(&format!(" (at {owner_file}:{line}:{col})"));
                        }
                        diags.push(Diagnostic::new(file, src, arg.span, message));
                    }
                });
            });
        }
    }
}
